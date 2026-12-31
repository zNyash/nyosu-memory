//! osu!'s three signatures, and the slots (fixed addresses) they lead to.
//!
//! The code that uses a value has the value's address baked into it. So we find the code (the
//! signature), read the address next to it (the slot) once, and from then on read the slot directly.
//! `[x]` below means "the 4 bytes at x".

use std::io;

use crate::process::{ProcessMemory, read_u32};
use crate::scan::{Pattern, Search, find_patterns};
use crate::stable::beatmap::leads_to_a_beatmap;

/// All from tosu (`packages/tosu/src/memory/stable.ts`).
const BEATMAP_CODE: &str = "F8 01 74 04 83 65";
const BEATMAP_SLOT_BEFORE: u64 = 0xC; // 12
const SCREEN_CODE: &str = "48 83 F8 04 73 1E";
const SCREEN_SLOT_BEFORE: u64 = 0x4; // 4
const CONFIG_CODE: &str =
    "8D 45 EC 50 8B 0D ?? ?? ?? ?? 8B D7 39 09 E8 ?? ?? ?? ?? 85 C0 74 ?? 8B 4D EC";
const CONFIG_SLOT_AFTER: u64 = 0x6; // 6

/// A short pattern can show up in unrelated code too, so we look at a few matches.
const MAX_MATCHES: usize = 24;
/// The highest known screen is 23; 30 leaves room for new ones.
const MAX_SCREEN_NUMBER: u32 = 30;
/// osu! stable is 32-bit, so its code can't be above 4 GB.
const BELOW_4_GB: u64 = 1 << 32;

/// Where each value's slot is. Each one is found on its own, so one broken signature
/// (after an osu! update) doesn't take the others down with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Slots {
    /// Every candidate, in match order. The beatmap reader uses the first one that leads to a
    /// real beatmap.
    pub beatmap: Vec<u64>,
    pub screen: Option<u64>,
    pub config: Option<u64>,
}

impl Slots {
    /// Takes what a new search found, and keeps the old slots for what it didn't find.
    pub fn update_with(&mut self, found: Slots) {
        if !found.beatmap.is_empty() {
            self.beatmap = found.beatmap;
        }
        if found.screen.is_some() {
            self.screen = found.screen;
        }
        if found.config.is_some() {
            self.config = found.config;
        }
    }

    /// The names of the signatures we couldn't find, like `["config"]`.
    pub fn missing(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self.beatmap.is_empty() {
            missing.push("beatmap");
        }
        if self.screen.is_none() {
            missing.push("screen");
        }
        if self.config.is_none() {
            missing.push("config");
        }
        missing
    }
}

/// Searches osu! for all three signatures in one pass and works out their slots.
pub(crate) fn find_slots(memory: &impl ProcessMemory) -> io::Result<Slots> {
    let beatmap = known_pattern(BEATMAP_CODE);
    let screen = known_pattern(SCREEN_CODE);
    let config = known_pattern(CONFIG_CODE);
    // Each search stops at the first match that proves itself, so we don't read all of osu!.
    let searches = [
        Search {
            pattern: &beatmap,
            is_the_one: &|match_address| is_beatmap_code(memory, match_address),
        },
        Search {
            pattern: &screen,
            is_the_one: &|match_address| screen_slot_behind(memory, match_address).is_some(),
        },
        Search {
            pattern: &config,
            is_the_one: &|_| true, // only the first match is ever used, see `config_slot`
        },
    ];
    let matches = find_patterns(memory, &searches, MAX_MATCHES, BELOW_4_GB)?;
    Ok(Slots {
        beatmap: beatmap_slots(memory, &matches[0]),
        screen: screen_slot(memory, &matches[1]),
        config: config_slot(memory, &matches[2]),
    })
}

/// The patterns are written right here in this file, so a typo breaks every test straight away.
fn known_pattern(text: &str) -> Pattern {
    Pattern::parse(text).expect("the signatures in this file are valid patterns")
}

/// slot = [beatmap code - 0xC]. Keep every slot we can actually read; it can still hold 0 while
/// osu! loads, and that's fine.
fn beatmap_slots(memory: &impl ProcessMemory, matches: &[u64]) -> Vec<u64> {
    let mut slots = Vec::new();
    for &match_address in matches {
        let Some(slot) = slot_written_before(memory, match_address, BEATMAP_SLOT_BEFORE) else {
            continue;
        };
        if read_u32(memory, slot).is_ok() {
            slots.push(slot);
        }
    }
    slots
}

/// Whether this code leads to a whole beatmap right now. Never true while no map is picked.
fn is_beatmap_code(memory: &impl ProcessMemory, match_address: u64) -> bool {
    let Some(slot) = slot_written_before(memory, match_address, BEATMAP_SLOT_BEFORE) else {
        return false;
    };
    leads_to_a_beatmap(memory, slot)
}

/// slot = [screen code - 0x4], screen number = [slot]. The first slot holding a real screen number wins.
fn screen_slot(memory: &impl ProcessMemory, matches: &[u64]) -> Option<u64> {
    matches
        .iter()
        .find_map(|&match_address| screen_slot_behind(memory, match_address))
}

/// The slot this code leads to, only if it holds a real screen number.
fn screen_slot_behind(memory: &impl ProcessMemory, match_address: u64) -> Option<u64> {
    let slot = slot_written_before(memory, match_address, SCREEN_SLOT_BEFORE)?;
    let number = read_u32(memory, slot).ok()?;
    if number > MAX_SCREEN_NUMBER {
        return None;
    }
    Some(slot)
}

/// slot = [config code + 0x6].
fn config_slot(memory: &impl ProcessMemory, matches: &[u64]) -> Option<u64> {
    let first = matches.first()?;
    let slot = read_u32(memory, first + CONFIG_SLOT_AFTER).ok()?;
    Some(slot as u64)
}

/// Reads the 4-byte address written `distance` bytes before the match.
fn slot_written_before(
    memory: &impl ProcessMemory,
    match_address: u64,
    distance: u64,
) -> Option<u64> {
    let address = match_address.checked_sub(distance)?; // a match right at the start of memory has nothing before it
    let slot = read_u32(memory, address).ok()?;
    Some(slot as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;
    use crate::stable::dotnet::put_dotnet_string;

    const SCREEN_BYTES: [u8; 6] = [0x48, 0x83, 0xF8, 0x04, 0x73, 0x1E];
    const BEATMAP_BYTES: [u8; 6] = [0xF8, 0x01, 0x74, 0x04, 0x83, 0x65];

    /// Puts `code` at `code_at`, with the 4-byte `slot` address written `slot_before` bytes earlier.
    fn put_code(memory: &mut FakeMemory, code_at: u64, code: &[u8], slot_before: u64, slot: u32) {
        let start = code_at - slot_before;
        let mut bytes = vec![0xCC; slot_before as usize];
        bytes[..4].copy_from_slice(&slot.to_le_bytes());
        bytes.extend_from_slice(code);
        memory.put(start, &bytes);
    }

    #[test]
    fn finds_the_screen_slot_four_bytes_before_the_code() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &SCREEN_BYTES, 4, 0x8000);
        memory.put_u32(0x8000, 5);

        let slots = find_slots(&memory).unwrap();

        assert_eq!(slots.screen, Some(0x8000));
    }

    #[test]
    fn screen_skips_a_match_whose_number_is_not_a_screen() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &SCREEN_BYTES, 4, 0x8000);
        memory.put_u32(0x8000, 9999); // not a screen number: unrelated code that looks the same
        put_code(&mut memory, 0x2000, &SCREEN_BYTES, 4, 0x9000);
        memory.put_u32(0x9000, 5);

        let slots = find_slots(&memory).unwrap();

        assert_eq!(slots.screen, Some(0x9000));
    }

    #[test]
    fn a_missing_signature_only_misses_itself() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &SCREEN_BYTES, 4, 0x8000);
        memory.put_u32(0x8000, 5);
        put_code(&mut memory, 0x2000, &BEATMAP_BYTES, 12, 0xA000);
        memory.put_u32(0xA000, 0); // osu! still loading: readable, but no beatmap yet

        let slots = find_slots(&memory).unwrap();

        assert_eq!(slots.missing(), vec!["config"]);
        assert_eq!(slots.screen, Some(0x8000));
        assert_eq!(slots.beatmap, vec![0xA000]);
    }

    /// A beatmap object at `object` with a whole map in it.
    fn put_whole_map(memory: &mut FakeMemory, object: u32) {
        let mut bytes = vec![0u8; 0x100];
        for (field, string_at) in [(0x6C, 0xC000u32), (0x78, 0xC100), (0x90, 0xC200)] {
            bytes[field..field + 4].copy_from_slice(&string_at.to_le_bytes());
        }
        memory.put(object as u64, &bytes);
        put_dotnet_string(memory, 0xC000, "abc");
        put_dotnet_string(memory, 0xC100, "1 A - B");
        put_dotnet_string(memory, 0xC200, "A - B [Hard].osu");
    }

    #[test]
    fn keeps_every_beatmap_slot_while_no_map_is_picked() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &BEATMAP_BYTES, 12, 0xA000);
        memory.put_u32(0xA000, 0);
        put_code(&mut memory, 0x2000, &BEATMAP_BYTES, 12, 0xB000);
        memory.put_u32(0xB000, 0);

        let slots = find_slots(&memory).unwrap();

        assert_eq!(slots.beatmap, vec![0xA000, 0xB000]);
    }

    #[test]
    fn stops_at_the_slot_with_a_real_beatmap() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &BEATMAP_BYTES, 12, 0xA000);
        memory.put_u32(0xA000, 0x9000);
        put_whole_map(&mut memory, 0x9000);
        put_code(&mut memory, 0x2000, &BEATMAP_BYTES, 12, 0xB000);
        memory.put_u32(0xB000, 0);

        let slots = find_slots(&memory).unwrap();

        assert_eq!(slots.beatmap, vec![0xA000]);
    }
}
