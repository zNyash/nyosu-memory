//! The results screen: the score of the play you just finished. Read it on `Screen::Results`.
//!
//! ```text
//! results   = score object at [ruleset + 0x38]
//! played at = the date at score + 0xA0 (a .NET DateTime: ticks of 100 ns since year 1)
//! ```

use std::time::{Duration, SystemTime};

use crate::error::Error;
use crate::process::{ProcessMemory, u32_at};
use crate::stable::dotnet::{read_pointer_or_none, string_or_empty};
use crate::stable::gameplay::read_ruleset;
use crate::stable::score::{
    HitCounts, Mode, PLAYER_NAME, date_of, hits_of, max_combo_of, mode_of, online_id_of, read_mods,
    read_score_block, stored_score_of,
};
use crate::stable::signatures::Slots;

const RULESET_RESULTS: u64 = 0x38; // 56

/// Ticks (100 ns each) in a second.
const TICKS_PER_SECOND: u64 = 10_000_000;
/// The ticks from 0001-01-01 (where .NET starts counting) to 1970-01-01 (the Unix epoch).
const UNIX_EPOCH_TICKS: u64 = 621_355_968_000_000_000;
/// The top two bits of a .NET DateTime say whether it's UTC or local. Only the rest is the time.
const TICKS_MASK: u64 = 0x3FFF_FFFF_FFFF_FFFF;

/// The play you just finished, as the results screen shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultScreen {
    /// The score's id on osu!'s servers.
    pub online_id: i64,
    /// The player's name.
    pub player_name: String,
    /// The mode that was played.
    pub mode: Mode,
    /// The mods that were on. ScoreV2 is in here too when it was on.
    pub mods: u32,
    /// The final score.
    pub score: i32,
    /// The longest combo of the play.
    pub max_combo: u16,
    /// The hits of the play.
    pub hits: HitCounts,
    /// When the play was saved. `None` if osu! stored a date before 1970.
    pub played_at: Option<SystemTime>,
}

/// The results of the last play, or `None` while osu! hasn't made them yet.
pub(crate) fn read_result_screen(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<ResultScreen>, Error> {
    let Some(ruleset) = read_ruleset(memory, slots)? else {
        return Ok(None);
    };
    let Some(score) = read_pointer_or_none(memory, ruleset + RULESET_RESULTS)? else {
        return Ok(None);
    };
    let block = read_score_block(memory, score)?;
    let Some(mods) = read_mods(memory, &block)? else {
        return Ok(None);
    };
    Ok(Some(ResultScreen {
        online_id: online_id_of(&block),
        player_name: string_or_empty(memory, u32_at(&block, PLAYER_NAME))?,
        mode: mode_of(&block),
        mods,
        score: stored_score_of(&block),
        max_combo: max_combo_of(&block),
        hits: hits_of(&block),
        played_at: system_time_from_dotnet_date(date_of(&block)),
    }))
}

/// Turns a .NET DateTime (its ticks since year 1, plus the kind in the top bits) into a
/// `SystemTime`. `None` when it's before 1970.
pub(crate) fn system_time_from_dotnet_date(date: u64) -> Option<SystemTime> {
    let ticks = date & TICKS_MASK;
    let ticks_after_epoch = ticks.checked_sub(UNIX_EPOCH_TICKS)?;
    let seconds = ticks_after_epoch / TICKS_PER_SECOND;
    let nanos = u32::try_from((ticks_after_epoch % TICKS_PER_SECOND) * 100).ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::new(seconds, nanos))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;
    use crate::stable::dotnet::put_dotnet_string;
    use crate::stable::score::{
        COMBO, DATE, GEKI, HITS_300, MAX_COMBO, MISS, MODE, MODS_OBJECT, ONLINE_ID, SCORE,
        SCORE_BLOCK,
    };

    const RULESET_SLOT: u64 = 0x1000;
    const RULESET: u64 = 0x2000;
    const SCORE_AT: u64 = 0x3000;
    const MODS_AT: u64 = 0x4000;
    const NAME_AT: u64 = 0x5000;

    fn slots() -> Slots {
        Slots {
            ruleset: Some(RULESET_SLOT),
            ..Slots::default()
        }
    }

    /// Ticks for 2027-01-01 00:00:00 UTC, which is 1_798_761_600 seconds after the epoch.
    const NEW_YEAR_2027_TICKS: u64 = UNIX_EPOCH_TICKS + 1_798_761_600 * TICKS_PER_SECOND;

    fn put_results(memory: &mut FakeMemory, date: u64) {
        memory.put_u32(RULESET_SLOT, RULESET as u32);
        memory.put_u32(RULESET + RULESET_RESULTS, SCORE_AT as u32);
        let mut score = vec![0u8; SCORE_BLOCK];
        let set = |bytes: &mut Vec<u8>, at: u64, value: &[u8]| {
            bytes[at as usize..at as usize + value.len()].copy_from_slice(value);
        };
        set(&mut score, ONLINE_ID, &42i64.to_le_bytes());
        set(&mut score, PLAYER_NAME, &(NAME_AT as u32).to_le_bytes());
        set(&mut score, MODS_OBJECT, &(MODS_AT as u32).to_le_bytes());
        set(&mut score, MODE, &2i32.to_le_bytes());
        set(&mut score, SCORE, &999i32.to_le_bytes());
        set(&mut score, MAX_COMBO, &88u16.to_le_bytes());
        set(&mut score, COMBO, &5u16.to_le_bytes());
        set(&mut score, HITS_300, &100u16.to_le_bytes());
        set(&mut score, GEKI, &4u16.to_le_bytes());
        set(&mut score, MISS, &1u16.to_le_bytes());
        set(&mut score, DATE, &date.to_le_bytes());
        memory.put(SCORE_AT, &score);
        // The two halves of the mods: 0b1010 ^ 0b0110 = 0b1100.
        let mut mods = vec![0u8; 0x10];
        mods[8..12].copy_from_slice(&0b1010u32.to_le_bytes());
        mods[12..16].copy_from_slice(&0b0110u32.to_le_bytes());
        memory.put(MODS_AT, &mods);
        put_dotnet_string(memory, NAME_AT, "Nyash");
    }

    #[test]
    fn reads_the_results_of_the_last_play() {
        let mut memory = FakeMemory::new();
        put_results(&mut memory, NEW_YEAR_2027_TICKS);

        let result = read_result_screen(&memory, &slots()).unwrap().unwrap();

        assert_eq!(result.online_id, 42);
        assert_eq!(result.player_name, "Nyash");
        assert_eq!(result.mode, Mode::Catch);
        assert_eq!(result.mods, 0b1100);
        assert_eq!(result.score, 999);
        assert_eq!(result.max_combo, 88);
        assert_eq!(
            result.hits,
            HitCounts {
                geki: 4,
                hit_300: 100,
                katu: 0,
                hit_100: 0,
                hit_50: 0,
                miss: 1,
            }
        );
        assert_eq!(
            result.played_at,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_761_600))
        );
    }

    #[test]
    fn no_results_yet_is_none() {
        let mut memory = FakeMemory::new();
        put_results(&mut memory, NEW_YEAR_2027_TICKS);
        memory.put_u32(RULESET + RULESET_RESULTS, 0);
        assert_eq!(read_result_screen(&memory, &slots()).unwrap(), None);

        memory.put_u32(RULESET_SLOT, 0);
        assert_eq!(read_result_screen(&memory, &slots()).unwrap(), None);
    }

    #[test]
    fn the_epoch_itself_is_the_unix_epoch() {
        assert_eq!(
            system_time_from_dotnet_date(UNIX_EPOCH_TICKS),
            Some(SystemTime::UNIX_EPOCH)
        );
    }

    #[test]
    fn a_tick_is_100_nanoseconds() {
        assert_eq!(
            system_time_from_dotnet_date(UNIX_EPOCH_TICKS + 1),
            Some(SystemTime::UNIX_EPOCH + Duration::from_nanos(100))
        );
        assert_eq!(
            system_time_from_dotnet_date(UNIX_EPOCH_TICKS + TICKS_PER_SECOND + 5),
            Some(SystemTime::UNIX_EPOCH + Duration::new(1, 500))
        );
    }

    #[test]
    fn dates_before_1970_are_none() {
        assert_eq!(system_time_from_dotnet_date(0), None);
        assert_eq!(system_time_from_dotnet_date(UNIX_EPOCH_TICKS - 1), None);
    }

    #[test]
    fn the_kind_bits_at_the_top_are_ignored() {
        let utc = UNIX_EPOCH_TICKS | (1 << 62);
        assert_eq!(
            system_time_from_dotnet_date(utc),
            Some(SystemTime::UNIX_EPOCH)
        );
    }
}
