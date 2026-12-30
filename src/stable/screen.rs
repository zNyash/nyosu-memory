//! Which screen osu! is on.

use crate::error::Error;
use crate::process::{ProcessMemory, read_u32};
use crate::stable::signatures::Slots;

/// The screens apps care about. Everything that isn't a song select is `Elsewhere`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    SongSelect,
    Elsewhere,
}

// osu!'s own numbers for its screens (the ones we care about).
const EDITOR_SONG_SELECT: u32 = 4;
const SOLO_SONG_SELECT: u32 = 5;
const MULTIPLAYER_ROOM: u32 = 12;
const MULTIPLAYER_SONG_SELECT: u32 = 13;

const SONG_SELECTS: [u32; 4] = [
    EDITOR_SONG_SELECT,
    SOLO_SONG_SELECT,
    MULTIPLAYER_ROOM,
    MULTIPLAYER_SONG_SELECT,
];

/// screen number = [screen slot], one read.
pub(crate) fn read_screen(memory: &impl ProcessMemory, slots: &Slots) -> Result<Screen, Error> {
    let Some(slot) = slots.screen else {
        return Err(Error::SignatureNotFound("screen"));
    };
    let number = read_u32(memory, slot)?;
    Ok(screen_from_number(number))
}

fn screen_from_number(number: u32) -> Screen {
    if SONG_SELECTS.contains(&number) {
        Screen::SongSelect
    } else {
        Screen::Elsewhere
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;
    use crate::stable::signatures::Slots;

    fn slots_with_screen_at(slot: u64) -> Slots {
        Slots { beatmap: Vec::new(), screen: Some(slot), config: None }
    }

    #[test]
    fn song_select_numbers_are_song_select() {
        let mut memory = FakeMemory::new();
        for (number, expected) in [
            (4, Screen::SongSelect),
            (5, Screen::SongSelect),
            (12, Screen::SongSelect),
            (13, Screen::SongSelect),
            (0, Screen::Elsewhere),
            (2, Screen::Elsewhere),
            (7, Screen::Elsewhere),
        ] {
            memory.put_u32(0x8000, number);
            assert_eq!(read_screen(&memory, &slots_with_screen_at(0x8000)).unwrap(), expected, "screen {number}");
        }
    }

    #[test]
    fn reading_the_screen_without_its_signature_names_it() {
        let memory = FakeMemory::new();
        let slots = Slots { beatmap: Vec::new(), screen: None, config: None };
        assert!(matches!(read_screen(&memory, &slots), Err(Error::SignatureNotFound("screen"))));
    }
}
