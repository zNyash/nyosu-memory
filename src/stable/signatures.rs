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
const RULESET_CODE: &str = "7D 15 A1 ?? ?? ?? ?? 85 C0";
const RULESET_SLOT_BEFORE: u64 = 0xB; // 11
const RULESET_SLOT_OFFSET: u64 = 0x4; // 4, the ruleset slot is the address written before the code plus this
const REPLAY_CODE: &str = "55 8B EC 80 3D ?? ?? ?? ?? 00 75 26 80 3D";
const REPLAY_SLOT_AFTER: u64 = 0x46; // 70
const PLAY_TIME_CODE: &str = "5E 5F 5D C3 A1 ?? ?? ?? ?? 89 ?? 04";
const PLAY_TIME_SLOT_AFTER: u64 = 0x5; // 5
/// The play stats slot is written before the beatmap code, in the same spot the beatmap reads from.
const PLAY_STATS_SLOT_BEFORE: u64 = 0x33; // 51

/// A short pattern can show up in unrelated code too, so we look at a few matches.
const MAX_MATCHES: usize = 24;
/// The highest known screen is 23; 30 leaves room for new ones.
const MAX_SCREEN_NUMBER: u32 = 30;
/// osu! stable is 32-bit, so its code can't be above 4 GB.
const BELOW_4_GB: u64 = 1 << 32;

/// Where each value's slot is. Each one is found on its own, so one broken signature
/// (after an osu! update) doesn't take the others down with it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Slots {
    /// Every candidate, in match order. The beatmap reader uses the first one that leads to a
    /// real beatmap.
    pub beatmap: Vec<u64>,
    pub screen: Option<u64>,
    pub config: Option<u64>,
    /// The address of the ruleset pointer. The ruleset is the root of a play's values.
    pub ruleset: Option<u64>,
    /// The address of osu!'s replay flag.
    pub replay: Option<u64>,
    /// The address of the play time in the song, in milliseconds.
    pub play_time: Option<u64>,
    /// The address of the play stats. It comes from the beatmap code, so it's read from the same matches.
    pub play_stats: Option<u64>,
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
        if found.ruleset.is_some() {
            self.ruleset = found.ruleset;
        }
        if found.replay.is_some() {
            self.replay = found.replay;
        }
        if found.play_time.is_some() {
            self.play_time = found.play_time;
        }
        if found.play_stats.is_some() {
            self.play_stats = found.play_stats;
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
        if self.ruleset.is_none() {
            missing.push("ruleset");
        }
        if self.replay.is_none() {
            missing.push("replay");
        }
        if self.play_time.is_none() {
            missing.push("play_time");
        }
        missing
    }
}

/// Searches osu! for all signatures in one pass and works out their slots.
pub(crate) fn find_slots(memory: &impl ProcessMemory) -> io::Result<Slots> {
    let beatmap = known_pattern(BEATMAP_CODE);
    let screen = known_pattern(SCREEN_CODE);
    let config = known_pattern(CONFIG_CODE);
    let ruleset = known_pattern(RULESET_CODE);
    let replay = known_pattern(REPLAY_CODE);
    let play_time = known_pattern(PLAY_TIME_CODE);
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
            is_the_one: &|_| true, // only the first match is ever used, see `slot_after`
        },
        Search {
            pattern: &ruleset,
            is_the_one: &|_| true,
        },
        Search {
            pattern: &replay,
            is_the_one: &|_| true,
        },
        Search {
            pattern: &play_time,
            is_the_one: &|_| true,
        },
    ];
    let matches = find_patterns(memory, &searches, MAX_MATCHES, BELOW_4_GB)?;
    Ok(Slots {
        beatmap: beatmap_slots(memory, &matches[0]),
        screen: screen_slot(memory, &matches[1]),
        config: slot_after(memory, &matches[2], CONFIG_SLOT_AFTER),
        ruleset: ruleset_slot(memory, &matches[3]),
        replay: slot_after(memory, &matches[4], REPLAY_SLOT_AFTER),
        play_time: slot_after(memory, &matches[5], PLAY_TIME_SLOT_AFTER),
        play_stats: play_stats_slot(memory, &matches[0]),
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

/// slot = the 4 bytes `distance` past the first match. Only the first match is ever used.
fn slot_after(memory: &impl ProcessMemory, matches: &[u64], distance: u64) -> Option<u64> {
    let first = matches.first()?;
    let slot = read_u32(memory, first + distance).ok()?;
    Some(slot as u64)
}

/// ruleset slot = [ruleset code - 0xB] + 0x4. Only the first match is ever used.
fn ruleset_slot(memory: &impl ProcessMemory, matches: &[u64]) -> Option<u64> {
    let first = matches.first()?;
    let written = slot_written_before(memory, *first, RULESET_SLOT_BEFORE)?;
    Some(written + RULESET_SLOT_OFFSET)
}

/// play stats slot = [beatmap code - 0x33]. The match that proves itself as the beatmap code is
/// the last one (the search stops there), so it's tried first. Otherwise the first match whose
/// slot reads.
fn play_stats_slot(memory: &impl ProcessMemory, beatmap_matches: &[u64]) -> Option<u64> {
    if let Some(&last) = beatmap_matches.last()
        && is_beatmap_code(memory, last)
        && let Some(slot) = play_stats_behind(memory, last)
    {
        return Some(slot);
    }
    beatmap_matches
        .iter()
        .find_map(|&match_address| play_stats_behind(memory, match_address))
}

/// The play stats slot this beatmap code leads to, only if the slot itself reads.
fn play_stats_behind(memory: &impl ProcessMemory, match_address: u64) -> Option<u64> {
    let slot = slot_written_before(memory, match_address, PLAY_STATS_SLOT_BEFORE)?;
    read_u32(memory, slot).ok()?;
    Some(slot)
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

        assert_eq!(
            slots.missing(),
            vec!["config", "ruleset", "replay", "play_time"]
        );
        assert_eq!(slots.screen, Some(0x8000));
        assert_eq!(slots.beatmap, vec![0xA000]);
    }

    const RULESET_BYTES: [u8; 9] = [0x7D, 0x15, 0xA1, 0, 0, 0, 0, 0x85, 0xC0];
    const REPLAY_BYTES: [u8; 14] = [
        0x55, 0x8B, 0xEC, 0x80, 0x3D, 0, 0, 0, 0, 0x00, 0x75, 0x26, 0x80, 0x3D,
    ];
    const PLAY_TIME_BYTES: [u8; 12] = [0x5E, 0x5F, 0x5D, 0xC3, 0xA1, 0, 0, 0, 0, 0x89, 0, 0x04];

    #[test]
    fn finds_the_ruleset_slot_four_bytes_past_the_address_written_before_the_code() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &RULESET_BYTES, 0xB, 0x8000);

        assert_eq!(find_slots(&memory).unwrap().ruleset, Some(0x8004));
    }

    #[test]
    fn finds_the_replay_slot_0x46_bytes_after_the_code_start() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &REPLAY_BYTES);
        memory.put_u32(0x1000 + 0x46, 0x8100);

        assert_eq!(find_slots(&memory).unwrap().replay, Some(0x8100));
    }

    #[test]
    fn finds_the_play_time_slot_five_bytes_after_the_code_start() {
        let mut memory = FakeMemory::new();
        let mut code = PLAY_TIME_BYTES;
        code[5..9].copy_from_slice(&0x8200u32.to_le_bytes());
        memory.put(0x1000, &code);

        assert_eq!(find_slots(&memory).unwrap().play_time, Some(0x8200));
    }

    #[test]
    fn a_missing_new_signature_leaves_the_others_found() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &RULESET_BYTES, 0xB, 0x8000);
        let mut code = PLAY_TIME_BYTES;
        code[5..9].copy_from_slice(&0x8200u32.to_le_bytes());
        memory.put(0x2000, &code);

        let slots = find_slots(&memory).unwrap();

        assert_eq!(slots.replay, None);
        assert_eq!(slots.ruleset, Some(0x8004));
        assert_eq!(slots.play_time, Some(0x8200));
        assert!(slots.missing().contains(&"replay"));
    }

    #[test]
    fn play_stats_comes_from_the_match_that_proves_itself_as_the_beatmap_code() {
        let mut memory = FakeMemory::new();
        // No map picked yet, so this match doesn't prove itself. Its play stats slot does read.
        put_code(&mut memory, 0x1000, &BEATMAP_BYTES, 12, 0xB000);
        memory.put_u32(0xB000, 0);
        memory.put_u32(0x1000 - 0x33, 0x9100);
        memory.put_u32(0x9100, 0);
        // The real one: a whole map is picked.
        put_code(&mut memory, 0x2000, &BEATMAP_BYTES, 12, 0xA000);
        memory.put_u32(0xA000, 0x9000);
        put_whole_map(&mut memory, 0x9000);
        memory.put_u32(0x2000 - 0x33, 0x9200);
        memory.put_u32(0x9200, 0);

        assert_eq!(find_slots(&memory).unwrap().play_stats, Some(0x9200));
    }

    #[test]
    fn play_stats_falls_back_to_the_first_match_whose_slot_reads() {
        let mut memory = FakeMemory::new();
        // The first match's play stats slot points at memory that isn't there.
        put_code(&mut memory, 0x1000, &BEATMAP_BYTES, 12, 0xB000);
        memory.put_u32(0xB000, 0);
        memory.put_u32(0x1000 - 0x33, 0x9100);
        // The second one reads fine, and nothing proves itself.
        put_code(&mut memory, 0x3000, &BEATMAP_BYTES, 12, 0xC000);
        memory.put_u32(0xC000, 0);
        memory.put_u32(0x3000 - 0x33, 0x9300);
        memory.put_u32(0x9300, 0);

        assert_eq!(find_slots(&memory).unwrap().play_stats, Some(0x9300));
    }

    #[test]
    fn play_stats_is_none_when_no_match_has_a_readable_slot() {
        let mut memory = FakeMemory::new();
        put_code(&mut memory, 0x1000, &BEATMAP_BYTES, 12, 0xB000);
        memory.put_u32(0xB000, 0);

        assert_eq!(find_slots(&memory).unwrap().play_stats, None);
    }

    #[test]
    fn update_with_keeps_the_old_slots_a_new_search_did_not_find() {
        let mut slots = Slots {
            beatmap: vec![1],
            screen: Some(2),
            config: Some(3),
            ruleset: Some(4),
            replay: Some(5),
            play_time: None,
            play_stats: Some(6),
        };
        let found = Slots {
            beatmap: Vec::new(),
            screen: None,
            config: Some(30),
            ruleset: None,
            replay: Some(50),
            play_time: Some(70),
            play_stats: None,
        };

        slots.update_with(found);

        assert_eq!(slots.beatmap, vec![1]);
        assert_eq!(slots.screen, Some(2));
        assert_eq!(slots.config, Some(30));
        assert_eq!(slots.ruleset, Some(4));
        assert_eq!(slots.replay, Some(50));
        assert_eq!(slots.play_time, Some(70));
        assert_eq!(slots.play_stats, Some(6));
    }

    #[test]
    fn missing_names_the_ruleset_replay_and_play_time_signatures() {
        assert_eq!(
            Slots::default().missing(),
            vec![
                "beatmap",
                "screen",
                "config",
                "ruleset",
                "replay",
                "play_time"
            ]
        );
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
