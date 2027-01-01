//! The play on screen. Everything hangs off the ruleset, then gameplay, then the score.
//!
//! ```text
//! ruleset      = [ruleset slot]
//! gameplay     = [ruleset + 0x64]       score = [gameplay + 0x38]
//! hp bar       = [gameplay + 0x40]      accuracy object = [gameplay + 0x48]
//! score points = score + 0x78, or ruleset + 0xF8 when the score processor isn't 0
//! hit errors   = list at [score + 0x38]
//! ```

use crate::error::Error;
use crate::process::{ProcessMemory, f64_at, read_block, read_f64, read_i32, u32_at};
use crate::stable::dotnet::{List, read_list, read_pointer_or_none, string_or_empty};
use crate::stable::score::{
    HIT_ERRORS, HitCounts, Mode, PLAYER_NAME, combo_of, has_score_processor, hits_of, max_combo_of,
    mode_of, read_mods, read_score_block, stored_score_of,
};
use crate::stable::signatures::Slots;

const RULESET_GAMEPLAY: u64 = 0x64; // 100
const RULESET_SCORE_POINTS: u64 = 0xF8; // 248
const GAMEPLAY_SCORE: u64 = 0x38; // 56
const GAMEPLAY_HP_BAR: u64 = 0x40; // 64
const GAMEPLAY_ACCURACY: u64 = 0x48; // 72
const HP_BAR_BLOCK: usize = 0x24; // 36, the hp double ends here
const HP_BAR_SMOOTH: u64 = 0x14; // 20
const HP_BAR_HP: u64 = 0x1C; // 28
const ACCURACY_VALUE: u64 = 0xC; // 12
const PLAY_STATS_RETRIES: u64 = 0x8; // 8

/// Nobody has more hit errors than this in one play. More is garbage.
const HIT_ERROR_LIMIT: usize = 65_535;
/// A hit error further off than this, in ms, is garbage.
const MAX_HIT_ERROR_MS: i32 = 10_000;

/// The values of the play on screen. They only mean something while `Osu::screen()` is `Playing`.
#[derive(Debug, Clone, PartialEq)]
pub struct Gameplay {
    /// The player's name.
    pub player_name: String,
    /// The mode being played.
    pub mode: Mode,
    /// The mods on. ScoreV2 is in here too when it's on.
    pub mods: u32,
    /// The score, with ScoreV2 when it's on.
    pub score: i32,
    /// The accuracy osu! shows, from 0 to 100. It trails a bit behind the hits (up to about half a
    /// point right after a bad one) and can be 0 while the play loads. `hits.accuracy(mode, mods)` is
    /// the exact one.
    pub accuracy: f64,
    /// The health bar, from 0 to 200. At 0 the play has failed.
    pub hp: f64,
    /// The health bar as osu! draws it, smoothed out over time.
    pub smooth_hp: f64,
    /// The combo the play is on.
    pub combo: u16,
    /// The longest combo so far.
    pub max_combo: u16,
    /// The hits so far.
    pub hits: HitCounts,
    /// How many times the map was retried.
    pub retries: i32,
    /// How many hit errors there are so far. Read them with `Osu::hit_errors`.
    pub hit_error_count: usize,
}

impl Gameplay {
    /// Whether the play has failed (the health bar ran out).
    pub fn has_failed(&self) -> bool {
        self.hp <= 0.0
    }
}

/// The objects on the way to a play's values. Each one can be missing while osu! sets things up.
struct PlayObjects {
    ruleset: u64,
    score: u64,
    hp_bar: u64,
    accuracy: u64,
}

/// The ruleset object, the root of a play's values. `None` while osu! hasn't made one yet.
pub(crate) fn read_ruleset(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<u64>, Error> {
    let Some(slot) = slots.ruleset else {
        return Err(Error::SignatureNotFound("ruleset"));
    };
    read_pointer_or_none(memory, slot)
}

/// The play on screen, or `None` while there's no play (or osu! is still setting it up).
pub(crate) fn read_gameplay(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<Gameplay>, Error> {
    let Some(objects) = read_play_objects(memory, slots)? else {
        return Ok(None);
    };
    let block = read_score_block(memory, objects.score)?;
    let Some(mods) = read_mods(memory, &block)? else {
        return Ok(None);
    };
    let (smooth_hp, hp) = read_hp_bar(memory, objects.hp_bar)?;
    Ok(Some(Gameplay {
        player_name: string_or_empty(memory, u32_at(&block, PLAYER_NAME))?,
        mode: mode_of(&block),
        mods,
        score: read_score_points(memory, objects.ruleset, &block)?,
        accuracy: read_f64(memory, objects.accuracy + ACCURACY_VALUE)?,
        hp,
        smooth_hp,
        combo: combo_of(&block),
        max_combo: max_combo_of(&block),
        hits: hits_of(&block),
        retries: read_retries(memory, slots)?,
        hit_error_count: read_hit_error_count(memory, &block)?,
    }))
}

/// The hit errors from index `from` on, of the play on screen. Nothing while there's no play.
pub(crate) fn read_hit_errors(
    memory: &impl ProcessMemory,
    slots: &Slots,
    from: usize,
) -> Result<Vec<i32>, Error> {
    let Some(score) = read_score_object(memory, slots)? else {
        return Ok(Vec::new());
    };
    let block = read_score_block(memory, score)?;
    let Some(list) = read_hit_error_list(memory, &block)? else {
        return Ok(Vec::new());
    };
    let words = list.read_items(memory, from)?;
    let mut hit_errors = Vec::with_capacity(words.len());
    for word in words {
        hit_errors.push(checked_hit_error(word as i32)?);
    }
    Ok(hit_errors)
}

/// The score object of the play on screen (ruleset, then gameplay, then score). `None` while
/// there's no play.
fn read_score_object(memory: &impl ProcessMemory, slots: &Slots) -> Result<Option<u64>, Error> {
    let Some(ruleset) = read_ruleset(memory, slots)? else {
        return Ok(None);
    };
    let Some(gameplay) = read_pointer_or_none(memory, ruleset + RULESET_GAMEPLAY)? else {
        return Ok(None);
    };
    read_pointer_or_none(memory, gameplay + GAMEPLAY_SCORE)
}

/// The score points: the score object's own number, or the ScoreV2 one on the ruleset when the
/// score processor is set (ScoreV2 or spectating).
fn read_score_points(
    memory: &impl ProcessMemory,
    ruleset: u64,
    block: &[u8],
) -> Result<i32, Error> {
    if has_score_processor(block) {
        return Ok(read_i32(memory, ruleset + RULESET_SCORE_POINTS)?);
    }
    Ok(stored_score_of(block))
}

/// Walks down to the objects of the play. `None` as soon as one on the way is null.
fn read_play_objects(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<PlayObjects>, Error> {
    let Some(ruleset) = read_ruleset(memory, slots)? else {
        return Ok(None);
    };
    let Some(gameplay) = read_pointer_or_none(memory, ruleset + RULESET_GAMEPLAY)? else {
        return Ok(None);
    };
    let Some(score) = read_pointer_or_none(memory, gameplay + GAMEPLAY_SCORE)? else {
        return Ok(None);
    };
    let Some(hp_bar) = read_pointer_or_none(memory, gameplay + GAMEPLAY_HP_BAR)? else {
        return Ok(None);
    };
    let Some(accuracy) = read_pointer_or_none(memory, gameplay + GAMEPLAY_ACCURACY)? else {
        return Ok(None);
    };
    Ok(Some(PlayObjects {
        ruleset,
        score,
        hp_bar,
        accuracy,
    }))
}

/// The smooth health and the health, from the hp bar object.
fn read_hp_bar(memory: &impl ProcessMemory, hp_bar: u64) -> Result<(f64, f64), Error> {
    let block = read_block::<HP_BAR_BLOCK>(memory, hp_bar)?;
    Ok((f64_at(&block, HP_BAR_SMOOTH), f64_at(&block, HP_BAR_HP)))
}

/// How many retries the play stats slot holds. Its signature is the beatmap's, so a missing slot
/// counts as the beatmap signature missing.
fn read_retries(memory: &impl ProcessMemory, slots: &Slots) -> Result<i32, Error> {
    let Some(play_stats) = slots.play_stats else {
        return Err(Error::SignatureNotFound("beatmap"));
    };
    Ok(read_i32(memory, play_stats + PLAY_STATS_RETRIES)?)
}

/// The hit error list of the score, or `None` when there's no list yet.
fn read_hit_error_list(memory: &impl ProcessMemory, block: &[u8]) -> Result<Option<List>, Error> {
    let list = u32_at(block, HIT_ERRORS);
    if list == 0 {
        return Ok(None);
    }
    Ok(Some(read_list(memory, list as u64, HIT_ERROR_LIMIT)?))
}

fn read_hit_error_count(memory: &impl ProcessMemory, block: &[u8]) -> Result<usize, Error> {
    let Some(list) = read_hit_error_list(memory, block)? else {
        return Ok(0);
    };
    Ok(list.count())
}

/// A hit error that's within the range osu! can record. Anything else is garbage.
fn checked_hit_error(milliseconds: i32) -> Result<i32, Error> {
    if !(-MAX_HIT_ERROR_MS..=MAX_HIT_ERROR_MS).contains(&milliseconds) {
        return Err(Error::BadRead("hit error makes no sense"));
    }
    Ok(milliseconds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;
    use crate::stable::dotnet::put_dotnet_string;
    use crate::stable::score::{
        COMBO, GEKI, HITS_50, HITS_100, HITS_300, KATU, MAX_COMBO, MISS, MODE, MODS_OBJECT, SCORE,
        SCORE_BLOCK, SCORE_PROCESSOR, SCORE_V2,
    };

    const RULESET_SLOT: u64 = 0x1000;
    const RULESET: u64 = 0x2000;
    const GAMEPLAY: u64 = 0x3000;
    const SCORE_AT: u64 = 0x4000;
    const HP_BAR_AT: u64 = 0x5000;
    const ACCURACY_AT: u64 = 0x6000;
    const MODS_AT: u64 = 0x7000;
    const HIT_LIST: u64 = 0x8000;
    const HIT_ITEMS: u64 = 0x9000;
    const PLAY_STATS: u64 = 0xA000;
    const NAME_AT: u64 = 0xB000;

    fn slots() -> Slots {
        Slots {
            ruleset: Some(RULESET_SLOT),
            play_stats: Some(PLAY_STATS),
            ..Slots::default()
        }
    }

    /// Writes `value` into `bytes` at `at`, like a field of an object.
    fn set(bytes: &mut [u8], at: u64, value: &[u8]) {
        let start = at as usize;
        bytes[start..start + value.len()].copy_from_slice(value);
    }

    /// A hit error list at `HIT_LIST` with `values`. Only items from `first_readable` on are in
    /// memory, so reading an earlier one fails.
    fn put_hit_list(memory: &mut FakeMemory, values: &[i32], first_readable: usize) {
        memory.put(HIT_LIST, &[0u8; 16]);
        memory.put_u32(HIT_LIST + 4, HIT_ITEMS as u32);
        memory.put_u32(HIT_LIST + 0xC, values.len() as u32);
        memory.put(HIT_ITEMS, &[0u8; 8]);
        memory.put_u32(HIT_ITEMS + 4, 8);
        for (index, value) in values.iter().enumerate().skip(first_readable) {
            memory.put_u32(HIT_ITEMS + 8 + index as u64 * 4, *value as u32);
        }
    }

    /// A whole play: ruleset → gameplay → score, with the hp bar, accuracy, mods, name, retries and
    /// three hit errors. The values match `normal_play()`.
    fn fake_play() -> FakeMemory {
        let mut memory = FakeMemory::new();
        memory.put_u32(RULESET_SLOT, RULESET as u32);
        memory.put_u32(RULESET + RULESET_GAMEPLAY, GAMEPLAY as u32);
        memory.put_u32(RULESET + RULESET_SCORE_POINTS, 123_456);

        let mut gameplay = vec![0u8; 0x50];
        set(
            &mut gameplay,
            GAMEPLAY_SCORE,
            &(SCORE_AT as u32).to_le_bytes(),
        );
        set(
            &mut gameplay,
            GAMEPLAY_HP_BAR,
            &(HP_BAR_AT as u32).to_le_bytes(),
        );
        set(
            &mut gameplay,
            GAMEPLAY_ACCURACY,
            &(ACCURACY_AT as u32).to_le_bytes(),
        );
        memory.put(GAMEPLAY, &gameplay);

        let mut score = vec![0u8; SCORE_BLOCK];
        set(&mut score, PLAYER_NAME, &(NAME_AT as u32).to_le_bytes());
        set(&mut score, MODS_OBJECT, &(MODS_AT as u32).to_le_bytes());
        set(&mut score, HIT_ERRORS, &(HIT_LIST as u32).to_le_bytes());
        set(&mut score, MODE, &3i32.to_le_bytes());
        set(&mut score, SCORE, &123i32.to_le_bytes());
        set(&mut score, HITS_100, &1u16.to_le_bytes());
        set(&mut score, HITS_300, &2u16.to_le_bytes());
        set(&mut score, HITS_50, &0u16.to_le_bytes());
        set(&mut score, GEKI, &3u16.to_le_bytes());
        set(&mut score, KATU, &4u16.to_le_bytes());
        set(&mut score, MISS, &5u16.to_le_bytes());
        set(&mut score, COMBO, &6u16.to_le_bytes());
        set(&mut score, MAX_COMBO, &7u16.to_le_bytes());
        memory.put(SCORE_AT, &score);

        let mut hp_bar = vec![0u8; HP_BAR_BLOCK];
        set(&mut hp_bar, HP_BAR_SMOOTH, &0.5f64.to_le_bytes());
        set(&mut hp_bar, HP_BAR_HP, &0.25f64.to_le_bytes());
        memory.put(HP_BAR_AT, &hp_bar);

        let mut accuracy = vec![0u8; 0x14];
        set(&mut accuracy, ACCURACY_VALUE, &97.5f64.to_le_bytes());
        memory.put(ACCURACY_AT, &accuracy);

        // The two halves of the mods: 0b1010 ^ 0b0110 = 0b1100.
        let mut mods = vec![0u8; 0x10];
        set(&mut mods, 0x8, &0b1010u32.to_le_bytes());
        set(&mut mods, 0xC, &0b0110u32.to_le_bytes());
        memory.put(MODS_AT, &mods);

        memory.put_u32(PLAY_STATS + PLAY_STATS_RETRIES, 2);
        put_dotnet_string(&mut memory, NAME_AT, "Nyash");
        put_hit_list(&mut memory, &[5, -3, 12], 0);
        memory
    }

    fn normal_play() -> Gameplay {
        Gameplay {
            player_name: "Nyash".into(),
            mode: Mode::Mania,
            mods: 0b1100,
            score: 123,
            accuracy: 97.5,
            hp: 0.25,
            smooth_hp: 0.5,
            combo: 6,
            max_combo: 7,
            hits: HitCounts {
                geki: 3,
                hit_300: 2,
                katu: 4,
                hit_100: 1,
                hit_50: 0,
                miss: 5,
            },
            retries: 2,
            hit_error_count: 3,
        }
    }

    #[test]
    fn reads_a_whole_play() {
        let memory = fake_play();
        assert_eq!(
            read_gameplay(&memory, &slots()).unwrap(),
            Some(normal_play())
        );
    }

    #[test]
    fn no_ruleset_yet_means_no_play() {
        let mut memory = fake_play();
        memory.put_u32(RULESET_SLOT, 0);
        assert_eq!(read_gameplay(&memory, &slots()).unwrap(), None);
    }

    #[test]
    fn a_null_object_on_the_way_means_no_play() {
        for (object_field, name) in [
            (RULESET + RULESET_GAMEPLAY, "gameplay"),
            (GAMEPLAY + GAMEPLAY_SCORE, "score"),
            (GAMEPLAY + GAMEPLAY_HP_BAR, "hp bar"),
            (GAMEPLAY + GAMEPLAY_ACCURACY, "accuracy object"),
            (SCORE_AT + MODS_OBJECT, "mods object"),
        ] {
            let mut memory = fake_play();
            memory.put_u32(object_field, 0);
            assert_eq!(
                read_gameplay(&memory, &slots()).unwrap(),
                None,
                "null {name}"
            );
        }
    }

    #[test]
    fn scorev2_takes_the_score_from_the_ruleset_and_adds_the_flag() {
        let mut memory = fake_play();
        memory.put(SCORE_AT + SCORE_PROCESSOR, &1u32.to_le_bytes());

        let gameplay = read_gameplay(&memory, &slots()).unwrap().unwrap();

        assert_eq!(gameplay.score, 123_456);
        assert_eq!(gameplay.mods, 0b1100 | SCORE_V2);
    }

    #[test]
    fn a_missing_ruleset_signature_is_named() {
        let memory = fake_play();
        assert!(matches!(
            read_gameplay(&memory, &Slots::default()),
            Err(Error::SignatureNotFound("ruleset"))
        ));
    }

    #[test]
    fn a_missing_play_stats_signature_counts_as_the_beatmap_one() {
        let memory = fake_play();
        let slots = Slots {
            play_stats: None,
            ..slots()
        };
        assert!(matches!(
            read_gameplay(&memory, &slots),
            Err(Error::SignatureNotFound("beatmap"))
        ));
    }

    #[test]
    fn a_hit_error_count_past_the_limit_is_a_bad_read() {
        let mut memory = fake_play();
        memory.put_u32(HIT_LIST + 0xC, 65_536);
        assert!(matches!(
            read_gameplay(&memory, &slots()),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn hit_errors_come_back_from_index_from_on_only() {
        let mut memory = fake_play();
        // Item 0 is not in memory at all: reading it would fail, so only 1 and 2 may be read.
        put_hit_list(&mut memory, &[5, -3, 12], 1);

        assert_eq!(read_hit_errors(&memory, &slots(), 1).unwrap(), vec![-3, 12]);
    }

    #[test]
    fn hit_errors_from_the_end_on_is_empty() {
        let memory = fake_play();
        assert_eq!(
            read_hit_errors(&memory, &slots(), 3).unwrap(),
            Vec::<i32>::new()
        );
        assert_eq!(
            read_hit_errors(&memory, &slots(), 99).unwrap(),
            Vec::<i32>::new()
        );
    }

    #[test]
    fn hit_errors_with_no_play_are_empty() {
        let mut memory = fake_play();
        memory.put_u32(RULESET_SLOT, 0);
        assert_eq!(
            read_hit_errors(&memory, &slots(), 0).unwrap(),
            Vec::<i32>::new()
        );
    }

    #[test]
    fn a_hit_error_past_ten_seconds_is_a_bad_read() {
        let mut memory = fake_play();
        put_hit_list(&mut memory, &[5, 10_001], 0);
        assert!(matches!(
            read_hit_errors(&memory, &slots(), 0),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn a_hit_error_at_exactly_ten_seconds_is_fine() {
        let mut memory = fake_play();
        put_hit_list(&mut memory, &[-10_000, 10_000], 0);
        assert_eq!(
            read_hit_errors(&memory, &slots(), 0).unwrap(),
            vec![-10_000, 10_000]
        );
    }

    #[test]
    fn a_play_is_failed_when_the_hp_bar_is_empty() {
        let mut gameplay = normal_play();
        gameplay.hp = 0.0;
        assert!(gameplay.has_failed());
        gameplay.hp = 0.1;
        assert!(!gameplay.has_failed());
    }
}
