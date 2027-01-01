//! The picked beatmap's details and its local offset. Both read the beatmap object in one block.
//!
//! ```text
//! beatmap object (the same one beatmap.rs reads):
//!   +0x18 artist  +0x24 title  +0x7C creator  +0xAC difficulty   (strings; null = empty text)
//!   +0x2C ar  +0x30 cs  +0x34 hp  +0x38 od   (f32)
//!   +0xC8 i32 map id  +0xCC i32 set id
//!   +0x6C md5   +0x108 i32 local offset
//! ```
//!
//! osu! keeps running while we read, so the md5 is read again at the end. A different one means
//! the map is changing, and the answer is `None`.

use std::ops::RangeInclusive;

use crate::error::Error;
use crate::process::{ProcessMemory, f32_at, i32_at, read_block, u32_at};
use crate::stable::beatmap::{MD5, first_beatmap_object};
use crate::stable::dotnet::{read_pointer_or_none, read_string_at, string_or_empty};
use crate::stable::offsets::LOCAL_OFFSET;
use crate::stable::signatures::Slots;

const ARTIST: u64 = 0x18; // 24
const TITLE: u64 = 0x24; // 36
const AR: u64 = 0x2C; // 44
const CS: u64 = 0x30; // 48
const HP: u64 = 0x34; // 52
const OD: u64 = 0x38; // 56
const CREATOR: u64 = 0x7C; // 124
const DIFFICULTY: u64 = 0xAC; // 172
const MAP_ID: u64 = 0xC8; // 200
const SET_ID: u64 = 0xCC; // 204

/// The whole beatmap object, up to and including the local offset (the last field).
const OBJECT_BLOCK: usize = 0x10C; // 268
/// osu! only allows overall difficulty from 0 to 11. NaN is outside this range too.
const OD_RANGE: RangeInclusive<f32> = 0.0..=11.0;

/// The details of the picked beatmap.
#[derive(Debug, Clone, PartialEq)]
pub struct BeatmapDetails {
    /// The md5 of the .osu file.
    pub md5: String,
    /// The song's artist.
    pub artist: String,
    /// The song's title.
    pub title: String,
    /// The mapper's name.
    pub creator: String,
    /// The difficulty's name.
    pub difficulty: String,
    /// Approach rate.
    pub ar: f32,
    /// Circle size.
    pub cs: f32,
    /// HP drain rate.
    pub hp: f32,
    /// Overall difficulty, from 0 to 11.
    pub od: f32,
    /// The beatmap id on the osu! website.
    pub map_id: i32,
    /// The beatmapset id on the osu! website.
    pub set_id: i32,
}

/// The picked beatmap's own offset, with the md5 it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalOffset {
    /// The md5 of the .osu file this offset is saved for.
    pub md5: String,
    /// The local offset in ms.
    pub ms: i32,
}

/// The details of the picked beatmap, or `None` while no map is picked (or it's changing).
pub(crate) fn read_beatmap_details(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<BeatmapDetails>, Error> {
    first_beatmap_object(memory, slots, read_details)
}

/// The local offset of the picked beatmap, or `None` while no map is picked (or it's changing).
pub(crate) fn read_picked_local_offset(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<LocalOffset>, Error> {
    first_beatmap_object(memory, slots, read_local_offset_of)
}

fn read_details(memory: &impl ProcessMemory, object: u64) -> Result<Option<BeatmapDetails>, Error> {
    let block = read_block::<OBJECT_BLOCK>(memory, object)?;
    let Some(md5) = read_md5(memory, &block)? else {
        return Ok(None); // the object is empty: no map picked yet
    };
    let od = f32_at(&block, OD);
    if !OD_RANGE.contains(&od) {
        return Err(Error::BadRead("the overall difficulty makes no sense"));
    }
    let details = BeatmapDetails {
        artist: string_or_empty(memory, u32_at(&block, ARTIST))?,
        title: string_or_empty(memory, u32_at(&block, TITLE))?,
        creator: string_or_empty(memory, u32_at(&block, CREATOR))?,
        difficulty: string_or_empty(memory, u32_at(&block, DIFFICULTY))?,
        ar: f32_at(&block, AR),
        cs: f32_at(&block, CS),
        hp: f32_at(&block, HP),
        od,
        map_id: i32_at(&block, MAP_ID),
        set_id: i32_at(&block, SET_ID),
        md5,
    };
    if !md5_is_still(memory, object, &details.md5)? {
        return Ok(None);
    }
    Ok(Some(details))
}

fn read_local_offset_of(
    memory: &impl ProcessMemory,
    object: u64,
) -> Result<Option<LocalOffset>, Error> {
    let block = read_block::<OBJECT_BLOCK>(memory, object)?;
    let Some(md5) = read_md5(memory, &block)? else {
        return Ok(None);
    };
    // Not an md5: this object is junk, so the caller tries the next beatmap slot.
    if !is_md5(&md5) {
        return Err(Error::BadRead("the md5 isn't 32 letters"));
    }
    let ms = i32_at(&block, LOCAL_OFFSET);
    if !md5_is_still(memory, object, &md5)? {
        return Ok(None);
    }
    Ok(Some(LocalOffset { md5, ms }))
}

/// The md5 text of the beatmap object, or `None` while the pointer to it is null.
fn read_md5(memory: &impl ProcessMemory, block: &[u8]) -> Result<Option<String>, Error> {
    let pointer = u32_at(block, MD5);
    if pointer == 0 {
        return Ok(None);
    }
    Ok(Some(read_string_at(memory, pointer as u64)?))
}

/// Whether the object still has this md5. A null pointer now means the map is gone, so `false`.
fn md5_is_still(memory: &impl ProcessMemory, object: u64, md5: &str) -> Result<bool, Error> {
    let Some(pointer) = read_pointer_or_none(memory, object + MD5)? else {
        return Ok(false);
    };
    Ok(read_string_at(memory, pointer)? == md5)
}

/// An md5 is 32 hex digits.
fn is_md5(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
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
    const STRINGS: u64 = 0x3000;
    const JUNK_SLOT: u64 = 0x1100;
    const JUNK_OBJECT: u64 = 0x7000;
    const JUNK_STRINGS: u64 = 0x8000;

    const MD5_A: &str = "0123456789abcdef0123456789abcdef";
    const MD5_B: &str = "fedcba9876543210fedcba9876543210";

    fn set(bytes: &mut [u8], at: u64, value: &[u8]) {
        let start = at as usize;
        bytes[start..start + value.len()].copy_from_slice(value);
    }

    /// A beatmap slot holding `object`, with the object's fields and strings (at `strings`) set to
    /// a real map. The difficulty is left null, so it reads as empty text.
    fn put_map(memory: &mut FakeMemory, slot: u64, object: u64, strings: u64, md5: &str) {
        memory.put_u32(slot, object as u32);
        let mut block = vec![0u8; OBJECT_BLOCK];
        set(&mut block, MD5, &(strings as u32).to_le_bytes());
        set(
            &mut block,
            ARTIST,
            &((strings + 0x100) as u32).to_le_bytes(),
        );
        set(&mut block, TITLE, &((strings + 0x200) as u32).to_le_bytes());
        set(
            &mut block,
            CREATOR,
            &((strings + 0x300) as u32).to_le_bytes(),
        );
        set(&mut block, AR, &9.0f32.to_le_bytes());
        set(&mut block, CS, &4.0f32.to_le_bytes());
        set(&mut block, HP, &6.0f32.to_le_bytes());
        set(&mut block, OD, &8.5f32.to_le_bytes());
        set(&mut block, MAP_ID, &1234i32.to_le_bytes());
        set(&mut block, SET_ID, &5678i32.to_le_bytes());
        set(&mut block, LOCAL_OFFSET, &(-36i32).to_le_bytes());
        memory.put(object, &block);
        put_dotnet_string(memory, strings, md5);
        put_dotnet_string(memory, strings + 0x100, "Artist");
        put_dotnet_string(memory, strings + 0x200, "Title");
        put_dotnet_string(memory, strings + 0x300, "Mapper");
    }

    fn fake_map(md5: &str) -> FakeMemory {
        let mut memory = FakeMemory::new();
        put_map(&mut memory, SLOT, OBJECT, STRINGS, md5);
        memory
    }

    fn slots() -> Slots {
        Slots {
            beatmap: vec![SLOT],
            ..Slots::default()
        }
    }

    /// Memory that reads `before` until the md5 text has been read once, then reads `after`. That
    /// is what osu! looks like when it switches maps in the middle of a read.
    struct SwitchingAfterMd5 {
        before: FakeMemory,
        after: FakeMemory,
        md5_letters: u64,
        md5_was_read: Cell<bool>,
    }

    impl ProcessMemory for SwitchingAfterMd5 {
        fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
            let source = if self.md5_was_read.get() {
                &self.after
            } else {
                &self.before
            };
            if address == self.md5_letters {
                self.md5_was_read.set(true);
            }
            source.read(address, buffer)
        }
        fn regions(&self) -> io::Result<Vec<Region>> {
            self.before.regions()
        }
        fn is_alive(&self) -> bool {
            true
        }
    }

    /// A memory where the md5 changes right after its first read.
    fn switching_map() -> SwitchingAfterMd5 {
        SwitchingAfterMd5 {
            before: fake_map(MD5_A),
            after: fake_map(MD5_B),
            md5_letters: STRINGS + 8,
            md5_was_read: Cell::new(false),
        }
    }

    #[test]
    fn reads_the_details_of_the_picked_beatmap() {
        let memory = fake_map(MD5_A);
        assert_eq!(
            read_beatmap_details(&memory, &slots()).unwrap(),
            Some(BeatmapDetails {
                md5: MD5_A.into(),
                artist: "Artist".into(),
                title: "Title".into(),
                creator: "Mapper".into(),
                difficulty: String::new(),
                ar: 9.0,
                cs: 4.0,
                hp: 6.0,
                od: 8.5,
                map_id: 1234,
                set_id: 5678,
            })
        );
    }

    #[test]
    fn an_empty_beatmap_object_means_no_details_yet() {
        let mut memory = FakeMemory::new();
        memory.put_u32(SLOT, OBJECT as u32);
        memory.put(OBJECT, &[0u8; OBJECT_BLOCK]);
        assert_eq!(read_beatmap_details(&memory, &slots()).unwrap(), None);
    }

    #[test]
    fn an_overall_difficulty_out_of_range_is_a_bad_read() {
        for od in [12.0f32, -0.5, f32::NAN] {
            let mut memory = fake_map(MD5_A);
            memory.put(OBJECT + OD, &od.to_le_bytes());
            assert!(
                matches!(
                    read_beatmap_details(&memory, &slots()),
                    Err(Error::BadRead(_))
                ),
                "od {od}"
            );
        }
    }

    #[test]
    fn details_are_none_when_the_md5_changes_mid_read() {
        let memory = switching_map();
        assert_eq!(read_beatmap_details(&memory, &slots()).unwrap(), None);
    }

    #[test]
    fn details_without_any_beatmap_slot_name_it() {
        let memory = FakeMemory::new();
        assert!(matches!(
            read_beatmap_details(&memory, &Slots::default()),
            Err(Error::SignatureNotFound("beatmap"))
        ));
    }

    #[test]
    fn reads_the_local_offset_with_its_md5() {
        let memory = fake_map(MD5_A);
        assert_eq!(
            read_picked_local_offset(&memory, &slots()).unwrap(),
            Some(LocalOffset {
                md5: MD5_A.into(),
                ms: -36,
            })
        );
    }

    #[test]
    fn no_map_picked_means_no_local_offset() {
        let mut memory = FakeMemory::new();
        memory.put_u32(SLOT, OBJECT as u32);
        memory.put(OBJECT, &[0u8; OBJECT_BLOCK]);
        assert_eq!(read_picked_local_offset(&memory, &slots()).unwrap(), None);
    }

    #[test]
    fn an_md5_that_is_not_32_letters_is_a_bad_read_and_the_next_slot_is_tried() {
        let mut memory = FakeMemory::new();
        put_map(
            &mut memory,
            JUNK_SLOT,
            JUNK_OBJECT,
            JUNK_STRINGS,
            "0123456789abcdef0123456789abcde",
        );
        put_map(&mut memory, SLOT, OBJECT, STRINGS, MD5_A);
        let slots = Slots {
            beatmap: vec![JUNK_SLOT, SLOT],
            ..Slots::default()
        };

        assert_eq!(
            read_picked_local_offset(&memory, &slots).unwrap(),
            Some(LocalOffset {
                md5: MD5_A.into(),
                ms: -36,
            })
        );
    }

    #[test]
    fn a_local_offset_with_no_good_md5_gives_the_bad_read() {
        let mut memory = FakeMemory::new();
        put_map(&mut memory, SLOT, OBJECT, STRINGS, "not an md5");
        assert!(matches!(
            read_picked_local_offset(&memory, &slots()),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn the_local_offset_is_none_when_the_md5_changes_mid_read() {
        let memory = switching_map();
        assert_eq!(read_picked_local_offset(&memory, &slots()).unwrap(), None);
    }
}
