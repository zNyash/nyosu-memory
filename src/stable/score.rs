//! The score object: the numbers of one play. The gameplay, the results screen and each leaderboard
//! row all hold one of these, so its layout lives here once.
//!
//! ```text
//! score object (read in one block, see `read_score_block`):
//!   +0x04 i64 online id    +0x1C mods object     +0x28 player name (string)  +0x38 hit error list
//!   +0x48 user object      +0x54 score processor +0x64 i32 mode              +0x68 u16 max combo
//!   +0x78 i32 score        +0x88 u16 100s        +0x8A u16 300s              +0x8C u16 50s
//!   +0x8E u16 geki         +0x90 u16 katu        +0x92 u16 miss              +0x94 u16 combo
//!   +0xA0 u64 date (.NET DateTime)
//!
//! mods = [mods object + 0x8] ^ [mods object + 0xC]   (osu! hides them by splitting in two)
//!        plus ScoreV2 when the score processor isn't 0
//! ```

use crate::error::Error;
use crate::process::{ProcessMemory, i32_at, i64_at, read_block, u16_at, u32_at, u64_at};

/// Where each field sits in the score object (tosu's values).
pub(crate) const ONLINE_ID: u64 = 0x04; // 4
pub(crate) const MODS_OBJECT: u64 = 0x1C; // 28
pub(crate) const PLAYER_NAME: u64 = 0x28; // 40
pub(crate) const HIT_ERRORS: u64 = 0x38; // 56
pub(crate) const USER_OBJECT: u64 = 0x48; // 72
pub(crate) const SCORE_PROCESSOR: u64 = 0x54; // 84
pub(crate) const MODE: u64 = 0x64; // 100
pub(crate) const MAX_COMBO: u64 = 0x68; // 104
pub(crate) const SCORE: u64 = 0x78; // 120
pub(crate) const HITS_100: u64 = 0x88; // 136
pub(crate) const HITS_300: u64 = 0x8A; // 138
pub(crate) const HITS_50: u64 = 0x8C; // 140
pub(crate) const GEKI: u64 = 0x8E; // 142
pub(crate) const KATU: u64 = 0x90; // 144
pub(crate) const MISS: u64 = 0x92; // 146
pub(crate) const COMBO: u64 = 0x94; // 148
pub(crate) const DATE: u64 = 0xA0; // 160

/// The whole score object, from the first field to the date.
pub(crate) const SCORE_BLOCK: usize = 0xA8; // 168

/// The mods object holds the two halves of the mods in its 8th and 12th bytes.
pub(crate) const MODS_BLOCK: usize = 0x10; // 16
pub(crate) const MODS_FIRST_HALF: u64 = 0x8; // 8
pub(crate) const MODS_SECOND_HALF: u64 = 0xC; // 12

/// ScoreV2 isn't in the mods object. osu! shows it through the score processor instead.
pub(crate) const SCORE_V2: u32 = 1 << 29;

/// Which game mode a play was. The numbers are osu!'s own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive] // osu! could add a mode later, and adding it here then won't break apps
pub enum Mode {
    /// osu!standard (0).
    Osu,
    /// osu!taiko (1).
    Taiko,
    /// osu!catch (2).
    Catch,
    /// osu!mania (3).
    Mania,
    /// A mode number we don't have a name for. Keeps the number.
    Unknown(i32),
}

impl Mode {
    /// The mode for osu!'s mode number.
    fn from_number(number: i32) -> Mode {
        match number {
            0 => Mode::Osu,
            1 => Mode::Taiko,
            2 => Mode::Catch,
            3 => Mode::Mania,
            other => Mode::Unknown(other),
        }
    }
}

/// How many hits of each kind a play got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitCounts {
    /// Geki: the perfect hits in mania (also called max 300s).
    pub geki: u16,
    /// 300s: the perfect hits.
    pub hit_300: u16,
    /// Katu: the 200s in mania, and the missed droplets in catch.
    pub katu: u16,
    /// 100s: the good hits.
    pub hit_100: u16,
    /// 50s: the okay hits.
    pub hit_50: u16,
    /// Misses.
    pub miss: u16,
}

impl HitCounts {
    /// How accurate the play was, from 0 to 100, counted the way osu! counts it for `mode`.
    /// `mods` only matters in mania, where ScoreV2 changes the weights. No hits at all is 100.
    pub fn accuracy(self, mode: Mode, mods: u32) -> f64 {
        match mode {
            Mode::Taiko => self.taiko_accuracy(),
            Mode::Catch => self.catch_accuracy(),
            Mode::Mania => self.mania_accuracy(mods & SCORE_V2 != 0),
            Mode::Osu | Mode::Unknown(_) => self.osu_accuracy(),
        }
    }

    fn osu_accuracy(self) -> f64 {
        let hits = self.all_judged();
        let points = self.hit_300 as f64 * 6.0 + self.hit_100 as f64 * 2.0 + self.hit_50 as f64;
        percent_of(points, 6.0 * hits)
    }

    fn taiko_accuracy(self) -> f64 {
        let hits = self.hit_300 as f64 + self.hit_100 as f64 + self.miss as f64;
        let points = self.hit_300 as f64 * 2.0 + self.hit_100 as f64;
        percent_of(points, 2.0 * hits)
    }

    fn catch_accuracy(self) -> f64 {
        let caught = self.hit_300 as f64 + self.hit_100 as f64 + self.hit_50 as f64;
        let all = caught + self.katu as f64 + self.miss as f64;
        percent_of(caught, all)
    }

    fn mania_accuracy(self, is_score_v2: bool) -> f64 {
        let all = self.geki as f64 + self.katu as f64 + self.all_judged();
        if is_score_v2 {
            let points = self.geki as f64 * 305.0
                + self.hit_300 as f64 * 300.0
                + self.katu as f64 * 200.0
                + self.hit_100 as f64 * 100.0
                + self.hit_50 as f64 * 50.0;
            return percent_of(points, 305.0 * all);
        }
        let points = (self.geki as f64 + self.hit_300 as f64) * 6.0
            + self.katu as f64 * 4.0
            + self.hit_100 as f64 * 2.0
            + self.hit_50 as f64;
        percent_of(points, 6.0 * all)
    }

    /// The 300s, 100s, 50s and misses: the hits osu! counts for standard.
    fn all_judged(self) -> f64 {
        self.hit_300 as f64 + self.hit_100 as f64 + self.hit_50 as f64 + self.miss as f64
    }
}

/// `points` as a percentage of `max_points`. Nothing to score yet counts as 100.
fn percent_of(points: f64, max_points: f64) -> f64 {
    if max_points == 0.0 {
        return 100.0;
    }
    100.0 * points / max_points
}

/// Reads the whole score object at `score` in one read.
pub(crate) fn read_score_block(
    memory: &impl ProcessMemory,
    score: u64,
) -> Result<[u8; SCORE_BLOCK], Error> {
    Ok(read_block::<SCORE_BLOCK>(memory, score)?)
}

/// The mods of the play, or `None` while the mods object isn't there yet.
pub(crate) fn read_mods(memory: &impl ProcessMemory, block: &[u8]) -> Result<Option<u32>, Error> {
    let mods_object = u32_at(block, MODS_OBJECT);
    if mods_object == 0 {
        return Ok(None);
    }
    let halves = read_block::<MODS_BLOCK>(memory, mods_object as u64)?;
    let mut mods = u32_at(&halves, MODS_FIRST_HALF) ^ u32_at(&halves, MODS_SECOND_HALF);
    if has_score_processor(block) {
        mods |= SCORE_V2;
    }
    Ok(Some(mods))
}

/// Whether the score processor is set. It's set for ScoreV2 and when spectating.
pub(crate) fn has_score_processor(block: &[u8]) -> bool {
    u32_at(block, SCORE_PROCESSOR) != 0
}

/// The mode of the play.
pub(crate) fn mode_of(block: &[u8]) -> Mode {
    Mode::from_number(i32_at(block, MODE))
}

/// The hit counts, as they are in the score object (geki and katu included).
pub(crate) fn hits_of(block: &[u8]) -> HitCounts {
    HitCounts {
        geki: u16_at(block, GEKI),
        hit_300: u16_at(block, HITS_300),
        katu: u16_at(block, KATU),
        hit_100: u16_at(block, HITS_100),
        hit_50: u16_at(block, HITS_50),
        miss: u16_at(block, MISS),
    }
}

/// The combo the play is on.
pub(crate) fn combo_of(block: &[u8]) -> u16 {
    u16_at(block, COMBO)
}

/// The longest combo of the play.
pub(crate) fn max_combo_of(block: &[u8]) -> u16 {
    u16_at(block, MAX_COMBO)
}

/// The score as the score object stores it (the ScoreV2 score comes from elsewhere, see gameplay).
pub(crate) fn stored_score_of(block: &[u8]) -> i32 {
    i32_at(block, SCORE)
}

/// The score's id on osu!'s servers.
pub(crate) fn online_id_of(block: &[u8]) -> i64 {
    i64_at(block, ONLINE_ID)
}

/// The date the play was saved, as a .NET DateTime (its top two bits say the kind, not the time).
pub(crate) fn date_of(block: &[u8]) -> u64 {
    u64_at(block, DATE)
}

/// The pointer to the user object of the play (0 when it's null).
pub(crate) fn user_pointer_of(block: &[u8]) -> u32 {
    u32_at(block, USER_OBJECT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    fn hits(hit_300: u16, hit_100: u16, hit_50: u16, miss: u16) -> HitCounts {
        HitCounts {
            geki: 0,
            hit_300,
            katu: 0,
            hit_100,
            hit_50,
            miss,
        }
    }

    #[test]
    fn osu_accuracy_weights_300s_100s_and_50s() {
        // (3*6 + 1*2 + 1) / (6 * 6) = 21 / 36
        let accuracy = hits(3, 1, 1, 1).accuracy(Mode::Osu, 0);
        assert_close(accuracy, 100.0 * 21.0 / 36.0);
    }

    #[test]
    fn taiko_accuracy_ignores_50s() {
        // (3*2 + 1) / (2 * (3 + 1 + 1)) = 7 / 10
        let accuracy = hits(3, 1, 5, 1).accuracy(Mode::Taiko, 0);
        assert_close(accuracy, 70.0);
    }

    #[test]
    fn catch_accuracy_counts_katu_as_a_miss_in_the_total() {
        let counts = HitCounts {
            katu: 1,
            ..hits(3, 1, 1, 1)
        };
        // 5 caught out of 5 + katu + miss = 7
        assert_close(counts.accuracy(Mode::Catch, 0), 100.0 * 5.0 / 7.0);
    }

    #[test]
    fn mania_accuracy_weights_geki_and_katu() {
        let counts = HitCounts {
            geki: 1,
            katu: 1,
            ..hits(2, 1, 1, 1)
        };
        // points (1+2)*6 + 1*4 + 1*2 + 1 = 25, max 6 * 7 = 42
        assert_close(counts.accuracy(Mode::Mania, 0), 100.0 * 25.0 / 42.0);
    }

    #[test]
    fn mania_with_scorev2_uses_its_own_weights() {
        let counts = HitCounts {
            geki: 1,
            katu: 1,
            ..hits(2, 1, 1, 1)
        };
        // points 305 + 2*300 + 200 + 100 + 50 = 1255, max 305 * 7 = 2135
        let accuracy = counts.accuracy(Mode::Mania, SCORE_V2);
        assert_close(accuracy, 100.0 * 1255.0 / 2135.0);
    }

    #[test]
    fn an_unknown_mode_counts_like_osu() {
        let counts = hits(3, 1, 1, 1);
        assert_eq!(
            counts.accuracy(Mode::Unknown(9), 0),
            counts.accuracy(Mode::Osu, 0)
        );
    }

    #[test]
    fn no_hits_at_all_is_100_percent_in_every_mode() {
        let none = hits(0, 0, 0, 0);
        for mode in [Mode::Osu, Mode::Taiko, Mode::Catch, Mode::Mania] {
            assert_eq!(none.accuracy(mode, 0), 100.0, "{mode:?}");
        }
    }

    #[test]
    fn mode_numbers_map_to_modes() {
        assert_eq!(Mode::from_number(0), Mode::Osu);
        assert_eq!(Mode::from_number(1), Mode::Taiko);
        assert_eq!(Mode::from_number(2), Mode::Catch);
        assert_eq!(Mode::from_number(3), Mode::Mania);
        assert_eq!(Mode::from_number(7), Mode::Unknown(7));
    }

    /// A score object with its processor and mods object set, and the mods' two halves at `mods_at`.
    fn put_mods(memory: &mut FakeMemory, score_at: u64, processor: u32, mods_at: u64) {
        let mut score = vec![0u8; SCORE_BLOCK];
        score[MODS_OBJECT as usize..MODS_OBJECT as usize + 4]
            .copy_from_slice(&(mods_at as u32).to_le_bytes());
        score[SCORE_PROCESSOR as usize..SCORE_PROCESSOR as usize + 4]
            .copy_from_slice(&processor.to_le_bytes());
        memory.put(score_at, &score);
        let mut mods = vec![0u8; MODS_BLOCK];
        mods[MODS_FIRST_HALF as usize..MODS_FIRST_HALF as usize + 4]
            .copy_from_slice(&0b1010u32.to_le_bytes());
        mods[MODS_SECOND_HALF as usize..MODS_SECOND_HALF as usize + 4]
            .copy_from_slice(&0b0110u32.to_le_bytes());
        memory.put(mods_at, &mods);
    }

    #[test]
    fn mods_are_the_two_halves_xored_together() {
        let mut memory = FakeMemory::new();
        put_mods(&mut memory, 0x6000, 0, 0x7000);
        let block = read_score_block(&memory, 0x6000).unwrap();

        assert_eq!(read_mods(&memory, &block).unwrap(), Some(0b1100));
    }

    #[test]
    fn a_score_processor_adds_scorev2_to_the_mods() {
        let mut memory = FakeMemory::new();
        put_mods(&mut memory, 0x6000, 1, 0x7000);
        let block = read_score_block(&memory, 0x6000).unwrap();

        assert_eq!(read_mods(&memory, &block).unwrap(), Some(0b1100 | SCORE_V2));
    }

    #[test]
    fn a_null_mods_object_means_no_mods_yet() {
        let mut memory = FakeMemory::new();
        memory.put(0x6000, &[0u8; SCORE_BLOCK]);
        let block = read_score_block(&memory, 0x6000).unwrap();

        assert_eq!(read_mods(&memory, &block).unwrap(), None);
    }

    #[test]
    fn reads_the_hit_counts_and_combos_from_the_block() {
        let mut block = [0u8; SCORE_BLOCK];
        block[HITS_100 as usize..HITS_100 as usize + 2].copy_from_slice(&1u16.to_le_bytes());
        block[HITS_300 as usize..HITS_300 as usize + 2].copy_from_slice(&300u16.to_le_bytes());
        block[HITS_50 as usize..HITS_50 as usize + 2].copy_from_slice(&5u16.to_le_bytes());
        block[GEKI as usize..GEKI as usize + 2].copy_from_slice(&7u16.to_le_bytes());
        block[KATU as usize..KATU as usize + 2].copy_from_slice(&8u16.to_le_bytes());
        block[MISS as usize..MISS as usize + 2].copy_from_slice(&9u16.to_le_bytes());
        block[COMBO as usize..COMBO as usize + 2].copy_from_slice(&42u16.to_le_bytes());
        block[MAX_COMBO as usize..MAX_COMBO as usize + 2].copy_from_slice(&99u16.to_le_bytes());

        assert_eq!(
            hits_of(&block),
            HitCounts {
                geki: 7,
                hit_300: 300,
                katu: 8,
                hit_100: 1,
                hit_50: 5,
                miss: 9,
            }
        );
        assert_eq!(combo_of(&block), 42);
        assert_eq!(max_combo_of(&block), 99);
    }
}
