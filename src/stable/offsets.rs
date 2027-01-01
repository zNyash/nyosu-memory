//! The two offsets: the beatmap's own (local) and the one in osu!'s settings (global).
//!
//! ```text
//! local    = [[beatmap slot] + 0x108]                       an i32 in the beatmap object
//! settings = [config slot]                                  osu!'s settings, a dictionary
//! table    = [settings + 0x8], count = [settings + 0x1C]
//! entry i  = table + 0x8 + i * 0x10                         16 bytes: key, value
//! key      = string at [entry]
//! global   = f64 at [[entry + 0x4] + 0x4]                   the value lives in a "bindable" object
//! ```

use crate::error::Error;
use crate::process::{ProcessMemory, read_f64, read_i32};
use crate::stable::beatmap::pick_beatmap;
use crate::stable::dotnet::{read_dotnet_string, read_pointer};
use crate::stable::signatures::Slots;

pub(crate) const LOCAL_OFFSET: u64 = 0x108; // 264, in the beatmap object

const SETTINGS_TABLE: u64 = 0x8; // 8
const SETTINGS_COUNT: u64 = 0x1C; // 28
/// The entries come after the array's header (type + length).
const ENTRIES_START: u64 = 0x8; // 8
const ENTRY_SIZE: u64 = 0x10; // 16
const ENTRY_KEY: u64 = 0x0; // 0
const ENTRY_VALUE: u64 = 0x4; // 4
const BINDABLE_VALUE: u64 = 0x4; // 4

/// osu! has a few hundred settings. Way more means we're reading garbage.
const MAX_CONFIG_ENTRIES: i32 = 512;
const OFFSET_KEY: &str = "Offset";
/// Nobody plays with a 10 second offset, so anything past that is a bad read.
const MAX_OFFSET_MS: f64 = 10_000.0;

/// Both offsets, in milliseconds. The global one is a float because osu! stores it as one
/// (and lazer has decimal offsets), so it's given back as is, not rounded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Offsets {
    /// The beatmap's own offset (local offset), saved for each map. 0 while no map is picked.
    pub local_ms: i32,
    /// The universal offset from osu!'s options (global offset).
    pub global_ms: f64,
}

/// Reads both offsets at once. `offset_index` is remembered between calls, see `read_global_offset`.
pub(crate) fn read_offsets(
    memory: &impl ProcessMemory,
    slots: &Slots,
    offset_index: &mut Option<u64>,
) -> Result<Offsets, Error> {
    Ok(Offsets {
        local_ms: read_local_offset(memory, slots)?,
        global_ms: read_global_offset(memory, slots, offset_index)?,
    })
}

/// The picked beatmap's own offset.
pub(crate) fn read_local_offset(memory: &impl ProcessMemory, slots: &Slots) -> Result<i32, Error> {
    let Some(picked) = pick_beatmap(memory, slots)? else {
        return Ok(0); // no map picked yet, so there's no local offset
    };
    // `?` turns the io error into our Error
    Ok(read_i32(memory, picked.object + LOCAL_OFFSET)?)
}

/// The global offset. Searching the whole settings table takes hundreds of reads, so
/// `offset_index` remembers where "Offset" was, and we only search again if it's not there anymore.
pub(crate) fn read_global_offset(
    memory: &impl ProcessMemory,
    slots: &Slots,
    offset_index: &mut Option<u64>,
) -> Result<f64, Error> {
    let Some(slot) = slots.config else {
        return Err(Error::SignatureNotFound("config"));
    };
    let settings = read_pointer(memory, slot)?;
    let table = read_pointer(memory, settings + SETTINGS_TABLE)?;
    let count = read_i32(memory, settings + SETTINGS_COUNT)?;
    if !(0..=MAX_CONFIG_ENTRIES).contains(&count) {
        return Err(Error::BadRead("the settings table size makes no sense"));
    }
    let count = count as u64;

    let still_there =
        offset_index.filter(|&index| index < count && is_offset_entry(memory, table, index));
    *offset_index =
        still_there.or_else(|| (0..count).find(|&index| is_offset_entry(memory, table, index)));
    let Some(index) = *offset_index else {
        return Err(Error::BadRead("no Offset setting"));
    };
    read_offset_value(memory, entry_address(table, index))
}

fn entry_address(table: u64, index: u64) -> u64 {
    table + ENTRIES_START + index * ENTRY_SIZE
}

/// An entry whose key doesn't read is an empty spot, the dictionary leaves those sometimes.
fn is_offset_entry(memory: &impl ProcessMemory, table: u64, index: u64) -> bool {
    let key = read_dotnet_string(memory, entry_address(table, index) + ENTRY_KEY);
    key.is_ok_and(|key| key == OFFSET_KEY)
}

fn read_offset_value(memory: &impl ProcessMemory, entry: u64) -> Result<f64, Error> {
    let bindable = read_pointer(memory, entry + ENTRY_VALUE)?;
    let value = read_f64(memory, bindable + BINDABLE_VALUE)?;
    if !value.is_finite() || value.abs() >= MAX_OFFSET_MS {
        return Err(Error::BadRead("the global offset makes no sense"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;
    use crate::stable::beatmap::read_beatmap;
    use crate::stable::dotnet::put_dotnet_string;

    const BEATMAP_SLOT: u64 = 0x1000;
    const CONFIG_SLOT: u64 = 0x1100;
    const BEATMAP_OBJECT: u64 = 0x2000;
    const SETTINGS: u64 = 0x2400;
    const TABLE: u64 = 0x3000;

    /// osu!'s settings: slot → settings object → table of 16-byte entries (key text, bindable).
    fn fake_osu_with_settings(entries: &[(&str, f64)], count: i32) -> FakeMemory {
        let mut memory = FakeMemory::new();
        memory.put_u32(CONFIG_SLOT, SETTINGS as u32);
        memory.put(SETTINGS, &[0u8; 0x20]);
        memory.put_u32(SETTINGS + SETTINGS_TABLE, TABLE as u32);
        memory.put_u32(SETTINGS + SETTINGS_COUNT, count as u32);
        for (index, (key, value)) in entries.iter().enumerate() {
            let entry = TABLE + ENTRIES_START + index as u64 * ENTRY_SIZE;
            let key_at = 0x4000 + index as u64 * 0x100;
            let bindable_at = 0x5000 + index as u64 * 0x100;
            memory.put(entry, &[0u8; 16]);
            memory.put_u32(entry, key_at as u32);
            memory.put_u32(entry + ENTRY_VALUE, bindable_at as u32);
            put_dotnet_string(&mut memory, key_at, key);
            memory.put_f64(bindable_at + BINDABLE_VALUE, *value);
        }
        memory
    }

    /// A beatmap object holding `offset`, with all zeros for its strings (no map in it).
    fn put_object_without_a_map(memory: &mut FakeMemory, slot: u64, object: u64, offset: i32) {
        memory.put_u32(slot, object as u32);
        memory.put(object, &[0u8; 0x120]);
        memory.put_u32(object + LOCAL_OFFSET, offset as u32);
    }

    /// A real beatmap object: the md5, folder and file strings, plus the local offset.
    fn put_local_offset(memory: &mut FakeMemory, offset: i32) {
        put_object_without_a_map(memory, BEATMAP_SLOT, BEATMAP_OBJECT, offset);
        for (field, string_at) in [(0x6C, 0x6000), (0x78, 0x6100), (0x90, 0x6200)] {
            memory.put_u32(BEATMAP_OBJECT + field, string_at);
            put_dotnet_string(memory, string_at as u64, "abc");
        }
    }

    const JUNK_SLOT: u64 = 0x1200;
    const JUNK_OBJECT: u64 = 0x7000;

    /// A false match first, then the real beatmap.
    fn junk_then_real_slots() -> Slots {
        Slots {
            beatmap: vec![JUNK_SLOT, BEATMAP_SLOT],
            screen: None,
            config: None,
            ..Slots::default()
        }
    }

    fn slots() -> Slots {
        Slots {
            beatmap: vec![BEATMAP_SLOT],
            screen: None,
            config: Some(CONFIG_SLOT),
            ..Slots::default()
        }
    }

    #[test]
    fn reads_the_local_offset() {
        let mut memory = FakeMemory::new();
        put_local_offset(&mut memory, -36);
        assert_eq!(read_local_offset(&memory, &slots()).unwrap(), -36);
    }

    #[test]
    fn finds_the_offset_key_among_settings() {
        let memory = fake_osu_with_settings(&[("Volume", 100.0), ("Offset", -12.0)], 2);
        assert_eq!(
            read_global_offset(&memory, &slots(), &mut None).unwrap(),
            -12.0
        );
    }

    #[test]
    fn searches_again_when_the_offset_setting_moved() {
        let memory = fake_osu_with_settings(&[("Volume", 100.0), ("Offset", -12.0)], 2);
        let mut offset_index = Some(0); // "Offset" used to be first
        assert_eq!(
            read_global_offset(&memory, &slots(), &mut offset_index).unwrap(),
            -12.0
        );
        assert_eq!(offset_index, Some(1));
    }

    #[test]
    fn a_remembered_index_past_the_end_of_the_table_is_not_used() {
        // The table shrank to 1 entry, and the second one is a leftover.
        let memory = fake_osu_with_settings(&[("Offset", -12.0), ("Offset", 99.0)], 1);
        assert_eq!(
            read_global_offset(&memory, &slots(), &mut Some(1)).unwrap(),
            -12.0
        );
    }

    #[test]
    fn keeps_the_global_offset_unrounded() {
        let memory = fake_osu_with_settings(&[("Offset", -12.5)], 1);
        assert_eq!(
            read_global_offset(&memory, &slots(), &mut None).unwrap(),
            -12.5
        );
    }

    #[test]
    fn an_implausible_config_size_is_a_bad_read() {
        let memory = fake_osu_with_settings(&[("Offset", -12.5)], 9999);
        assert!(matches!(
            read_global_offset(&memory, &slots(), &mut None),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn a_wild_offset_is_a_bad_read() {
        for wild in [50_000.0, f64::NAN] {
            let memory = fake_osu_with_settings(&[("Offset", wild)], 1);
            assert!(
                matches!(
                    read_global_offset(&memory, &slots(), &mut None),
                    Err(Error::BadRead(_))
                ),
                "{wild}"
            );
        }
    }

    #[test]
    fn a_missing_config_signature_names_it() {
        let memory = FakeMemory::new();
        let slots = Slots {
            beatmap: Vec::new(),
            screen: None,
            config: None,
            ..Slots::default()
        };
        assert!(matches!(
            read_global_offset(&memory, &slots, &mut None),
            Err(Error::SignatureNotFound("config"))
        ));
    }

    #[test]
    fn reads_both_offsets_together() {
        let mut memory = fake_osu_with_settings(&[("Offset", -12.5)], 1);
        put_local_offset(&mut memory, -36);
        assert_eq!(
            read_offsets(&memory, &slots(), &mut None).unwrap(),
            Offsets {
                local_ms: -36,
                global_ms: -12.5
            }
        );
    }

    #[test]
    fn the_local_offset_comes_from_the_same_slot_as_the_beatmap() {
        let mut memory = FakeMemory::new();
        put_object_without_a_map(&mut memory, JUNK_SLOT, JUNK_OBJECT, 1234);
        put_local_offset(&mut memory, 25);
        let slots = junk_then_real_slots();

        assert_eq!(read_local_offset(&memory, &slots).unwrap(), 25);
        assert!(read_beatmap(&memory, &slots).unwrap().is_some());
    }

    #[test]
    fn the_local_offset_skips_an_object_whose_strings_do_not_read() {
        let mut memory = FakeMemory::new();
        put_object_without_a_map(&mut memory, JUNK_SLOT, JUNK_OBJECT, 1234);
        memory.put_u32(JUNK_OBJECT + 0x6C, 0xDEAD); // an md5 pointer that leads nowhere
        put_local_offset(&mut memory, 25);

        assert_eq!(
            read_local_offset(&memory, &junk_then_real_slots()).unwrap(),
            25
        );
    }

    #[test]
    fn the_local_offset_is_zero_while_no_map_is_picked() {
        let mut memory = FakeMemory::new();
        put_object_without_a_map(&mut memory, BEATMAP_SLOT, BEATMAP_OBJECT, 0);

        assert_eq!(read_local_offset(&memory, &slots()).unwrap(), 0);
    }
}
