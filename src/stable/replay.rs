//! Replays and the clock of the song.
//!
//! ```text
//! watching  = u8 at the replay slot (1 means a replay is playing)
//! ui hidden = u8 at [ruleset + 0x1D8] (not 0 means hidden, only in a replay)
//! play time = i32 at the play time slot, in ms into the song
//! ```

use crate::error::Error;
use crate::process::{ProcessMemory, read_block, read_i32};
use crate::stable::gameplay::read_ruleset;
use crate::stable::signatures::Slots;

const RULESET_UI_HIDDEN: u64 = 0x1D8; // 472
/// The replay flag is 1 while a replay is playing.
const WATCHING: u8 = 1;

/// Whether osu! is playing back a replay.
pub(crate) fn read_is_watching_replay(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<bool, Error> {
    let Some(slot) = slots.replay else {
        return Err(Error::SignatureNotFound("replay"));
    };
    let [flag] = read_block::<1>(memory, slot)?;
    Ok(flag == WATCHING)
}

/// Whether the replay's own UI is hidden. `false` when no replay is playing: the byte can be 1 in a
/// normal play too, where it means nothing.
pub(crate) fn read_is_replay_ui_hidden(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<bool, Error> {
    if !read_is_watching_replay(memory, slots)? {
        return Ok(false);
    }
    let Some(ruleset) = read_ruleset(memory, slots)? else {
        return Ok(false);
    };
    let [hidden] = read_block::<1>(memory, ruleset + RULESET_UI_HIDDEN)?;
    Ok(hidden != 0)
}

/// Where the song is, in ms.
pub(crate) fn read_play_time_ms(memory: &impl ProcessMemory, slots: &Slots) -> Result<i32, Error> {
    let Some(slot) = slots.play_time else {
        return Err(Error::SignatureNotFound("play_time"));
    };
    Ok(read_i32(memory, slot)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;

    const REPLAY_AT: u64 = 0x1000;
    const PLAY_TIME_AT: u64 = 0x1100;
    const RULESET_SLOT: u64 = 0x1200;
    const RULESET: u64 = 0x2000;

    fn slots() -> Slots {
        Slots {
            replay: Some(REPLAY_AT),
            play_time: Some(PLAY_TIME_AT),
            ruleset: Some(RULESET_SLOT),
            ..Slots::default()
        }
    }

    #[test]
    fn a_replay_flag_of_1_means_watching() {
        let mut memory = FakeMemory::new();
        memory.put(REPLAY_AT, &[1]);
        assert!(read_is_watching_replay(&memory, &slots()).unwrap());
    }

    #[test]
    fn any_other_replay_flag_means_not_watching() {
        for flag in [0u8, 2, 255] {
            let mut memory = FakeMemory::new();
            memory.put(REPLAY_AT, &[flag]);
            assert!(
                !read_is_watching_replay(&memory, &slots()).unwrap(),
                "{flag}"
            );
        }
    }

    #[test]
    fn a_missing_replay_signature_is_named() {
        let memory = FakeMemory::new();
        assert!(matches!(
            read_is_watching_replay(&memory, &Slots::default()),
            Err(Error::SignatureNotFound("replay"))
        ));
    }

    #[test]
    fn no_ruleset_means_the_replay_ui_is_not_hidden() {
        let mut memory = FakeMemory::new();
        memory.put(REPLAY_AT, &[1]);
        memory.put_u32(RULESET_SLOT, 0);
        assert!(!read_is_replay_ui_hidden(&memory, &slots()).unwrap());
    }

    /// Seen on the real game: the byte is 1 during a normal play too.
    #[test]
    fn the_replay_ui_is_never_hidden_in_a_normal_play() {
        let mut memory = FakeMemory::new();
        memory.put(REPLAY_AT, &[0]);
        memory.put_u32(RULESET_SLOT, RULESET as u32);
        memory.put(RULESET + 0x1D8, &[1]);
        assert!(!read_is_replay_ui_hidden(&memory, &slots()).unwrap());
    }

    #[test]
    fn the_replay_ui_is_hidden_when_its_byte_is_not_0() {
        for (byte, expected) in [(0u8, false), (1, true), (7, true)] {
            let mut memory = FakeMemory::new();
            memory.put(REPLAY_AT, &[1]);
            memory.put_u32(RULESET_SLOT, RULESET as u32);
            memory.put(RULESET + 0x1D8, &[byte]);
            assert_eq!(
                read_is_replay_ui_hidden(&memory, &slots()).unwrap(),
                expected,
                "{byte}"
            );
        }
    }

    #[test]
    fn the_play_time_is_the_number_in_the_slot() {
        let mut memory = FakeMemory::new();
        memory.put_u32(PLAY_TIME_AT, 12_345);
        assert_eq!(read_play_time_ms(&memory, &slots()).unwrap(), 12_345);
        memory.put_u32(PLAY_TIME_AT, (-36i32) as u32);
        assert_eq!(read_play_time_ms(&memory, &slots()).unwrap(), -36);
    }

    #[test]
    fn a_missing_play_time_signature_is_named() {
        let memory = FakeMemory::new();
        assert!(matches!(
            read_play_time_ms(&memory, &Slots::default()),
            Err(Error::SignatureNotFound("play_time"))
        ));
    }
}
