//! The beatmap picked in song select.
//!
//! ```text
//! beatmap object = [beatmap slot]
//! md5            = string at [object + 0x6C]
//! folder         = string at [object + 0x78]
//! file           = string at [object + 0x90]
//! ```

use crate::error::Error;
use crate::process::{ProcessMemory, read_u32};
use crate::stable::dotnet::{read_dotnet_string, read_pointer};
use crate::stable::signatures::Slots;

/// Where each field sits in osu!'s beatmap object (tosu's values).
pub(crate) const MD5: u64 = 0x6C; // 108
const FOLDER: u64 = 0x78; // 120
const FILE: u64 = 0x90; // 144

/// The picked beatmap: its md5 (osu!'s id for the file), its folder in Songs, and its .osu file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Beatmap {
    /// The md5 of the .osu file, like `"d41d8cd98f00b204e9800998ecf8427e"`.
    pub md5: String,
    /// The map's folder inside Songs.
    pub folder: String,
    /// The .osu file's name inside that folder.
    pub file: String,
}

/// The beatmap object everything is read from, with the map that's in it.
pub(crate) struct PickedBeatmap {
    pub object: u64,
    pub beatmap: Beatmap,
}

/// The picked beatmap. `None` means no map is picked yet (osu! just opened).
pub(crate) fn read_beatmap(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<Beatmap>, Error> {
    let picked = pick_beatmap(memory, slots)?;
    Ok(picked.map(|picked| picked.beatmap))
}

/// Tries each beatmap slot in order and takes the first one with a map that reads fine.
/// `None` means the objects are there but empty. All failing gives back the last error;
/// no slots at all is `SignatureNotFound`.
pub(crate) fn pick_beatmap(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<PickedBeatmap>, Error> {
    first_beatmap_object(memory, slots, |memory, object| {
        let Some(beatmap) = read_beatmap_fields(memory, object)? else {
            return Ok(None);
        };
        Ok(Some(PickedBeatmap { object, beatmap }))
    })
}

/// Tries each beatmap slot in order, and gives back the first object `read_object` reads fine.
/// `Ok(None)` from `read_object` means the object is empty (no map picked yet). The same rules
/// as `pick_beatmap`: an empty object beats an error, and with nothing readable the last error wins.
pub(crate) fn first_beatmap_object<M: ProcessMemory, T>(
    memory: &M,
    slots: &Slots,
    read_object: impl Fn(&M, u64) -> Result<Option<T>, Error>,
) -> Result<Option<T>, Error> {
    let mut found_an_empty_object = false;
    let mut last_error = Error::SignatureNotFound("beatmap");
    for &slot in &slots.beatmap {
        let object = match read_pointer(memory, slot) {
            Ok(object) => object,
            Err(error) => {
                last_error = error;
                continue;
            }
        };
        match read_object(memory, object) {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => found_an_empty_object = true,
            Err(error) => last_error = error,
        }
    }
    if found_an_empty_object {
        return Ok(None);
    }
    Err(last_error)
}

/// Whether a whole map reads fine behind this slot. An empty object is `false`: no map is picked
/// yet, so it can't prove anything.
pub(crate) fn leads_to_a_beatmap(memory: &impl ProcessMemory, slot: u64) -> bool {
    matches!(read_beatmap_behind(memory, slot), Ok(Some(_)))
}

fn read_beatmap_behind(
    memory: &impl ProcessMemory,
    slot: u64,
) -> Result<Option<PickedBeatmap>, Error> {
    let object = read_pointer(memory, slot)?;
    let Some(beatmap) = read_beatmap_fields(memory, object)? else {
        return Ok(None);
    };
    Ok(Some(PickedBeatmap { object, beatmap }))
}

fn read_beatmap_fields(memory: &impl ProcessMemory, object: u64) -> Result<Option<Beatmap>, Error> {
    // Right after osu! opens, the beatmap object is there but empty, so the md5 points nowhere.
    if read_u32(memory, object + MD5)? == 0 {
        return Ok(None);
    }
    Ok(Some(Beatmap {
        md5: read_dotnet_string(memory, object + MD5)?,
        folder: read_dotnet_string(memory, object + FOLDER)?,
        file: read_dotnet_string(memory, object + FILE)?,
    }))
}

/// Reads the beatmap, but only trusts a new one once two reads `pause` apart agree.
///
/// osu! keeps running while we read, so one read can catch it halfway through switching maps
/// (the new map's md5 with the old map's folder). `None` means "nothing to show right now, ask
/// again": either the map is still changing or no map is picked yet.
pub(crate) fn settled_beatmap(
    memory: &impl ProcessMemory,
    slots: &Slots,
    already_known: Option<&Beatmap>,
    pause: impl FnOnce(),
) -> Result<Option<Beatmap>, Error> {
    let Some(current) = read_beatmap(memory, slots)? else {
        return Ok(None); // no map picked yet, nothing to double check
    };
    if already_known == Some(&current) {
        return Ok(Some(current)); // same map as last time, nothing to double check
    }
    pause();
    let again = read_beatmap(memory, slots)?;
    if again.as_ref() == Some(&current) {
        Ok(Some(current))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;
    use crate::process::{ProcessMemory, Region};
    use crate::stable::dotnet::put_dotnet_string;
    use std::cell::Cell;
    use std::io;

    const SLOT: u64 = 0x1000;
    const OBJECT: u64 = 0x2000;

    /// The whole route: slot → beatmap object → three fields → three strings.
    fn fake_osu_with_beatmap(md5: &str, folder: &str, file: &str) -> FakeMemory {
        let mut memory = FakeMemory::new();
        memory.put_u32(SLOT, OBJECT as u32);
        let mut object = vec![0u8; 0x100];
        for (field, string_at) in [(MD5, 0x3000u32), (FOLDER, 0x4000), (FILE, 0x5000)] {
            let field = field as usize;
            object[field..field + 4].copy_from_slice(&string_at.to_le_bytes());
        }
        memory.put(OBJECT, &object);
        put_dotnet_string(&mut memory, 0x3000, md5);
        put_dotnet_string(&mut memory, 0x4000, folder);
        put_dotnet_string(&mut memory, 0x5000, file);
        memory
    }

    fn slots() -> Slots {
        Slots {
            beatmap: vec![SLOT],
            screen: None,
            config: None,
            ..Slots::default()
        }
    }

    fn hard_beatmap() -> Beatmap {
        Beatmap {
            md5: "abc".into(),
            folder: "1 A - B".into(),
            file: "A - B [Hard].osu".into(),
        }
    }

    #[test]
    fn reads_md5_folder_and_file() {
        let memory = fake_osu_with_beatmap("abc", "1 A - B", "A - B [Hard].osu");
        assert_eq!(
            read_beatmap(&memory, &slots()).unwrap(),
            Some(hard_beatmap())
        );
    }

    #[test]
    fn a_null_slot_is_a_bad_read() {
        let mut memory = FakeMemory::new();
        memory.put_u32(SLOT, 0); // osu! still loading
        assert!(matches!(
            read_beatmap(&memory, &slots()),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn an_empty_beatmap_object_means_no_map_picked_yet() {
        let mut memory = FakeMemory::new();
        memory.put_u32(SLOT, OBJECT as u32);
        memory.put(OBJECT, &[0u8; 0x100]); // what osu! has right after it opens: no strings yet
        let paused = Cell::new(false);

        let settled = settled_beatmap(&memory, &slots(), None, || paused.set(true)).unwrap();

        assert_eq!(settled, None);
        assert!(!paused.get(), "nothing to double check, so no 40 ms wait");
    }

    #[test]
    fn a_known_beatmap_needs_no_second_read() {
        let memory = fake_osu_with_beatmap("abc", "1 A - B", "A - B [Hard].osu");
        let paused = Cell::new(false);

        let settled = settled_beatmap(&memory, &slots(), Some(&hard_beatmap()), || {
            paused.set(true)
        })
        .unwrap();

        assert_eq!(settled, Some(hard_beatmap()));
        assert!(!paused.get());
    }

    #[test]
    fn a_new_beatmap_counts_when_two_reads_agree() {
        let memory = fake_osu_with_beatmap("abc", "1 A - B", "A - B [Hard].osu");
        let paused = Cell::new(false);

        let settled = settled_beatmap(&memory, &slots(), None, || paused.set(true)).unwrap();

        assert_eq!(settled, Some(hard_beatmap()));
        assert!(paused.get());
    }

    /// Memory that switches to another beatmap when told to, like osu! changing maps mid-read.
    struct SwitchingMemory {
        before: FakeMemory,
        after: FakeMemory,
        switched: Cell<bool>,
    }

    impl ProcessMemory for SwitchingMemory {
        fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
            if self.switched.get() {
                self.after.read(address, buffer)
            } else {
                self.before.read(address, buffer)
            }
        }
        fn regions(&self) -> io::Result<Vec<Region>> {
            self.before.regions()
        }
        fn is_alive(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_beatmap_changing_mid_read_is_not_settled() {
        let memory = SwitchingMemory {
            before: fake_osu_with_beatmap("abc", "1 A - B", "A - B [Hard].osu"),
            after: fake_osu_with_beatmap("def", "2 C - D", "C - D [Easy].osu"),
            switched: Cell::new(false),
        };

        let settled =
            settled_beatmap(&memory, &slots(), None, || memory.switched.set(true)).unwrap();

        assert_eq!(settled, None);
    }
}
