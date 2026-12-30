//! Which screen osu! is on.

use crate::error::Error;
use crate::process::{ProcessMemory, read_u32};
use crate::stable::signatures::Slots;

/// The screen osu! is on. The numbers are osu!'s own (tosu calls them `GameState`).
///
/// The options panel isn't a screen: it slides over whatever screen you're on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive] // osu! could add screens, and adding one here then won't break apps
pub enum Screen {
    MainMenu,              // 0
    Editor,                // 1
    Playing,               // 2
    Exiting,               // 3, the goodbye screen when you close osu!
    EditorSongSelect,      // 4, picking a map to edit
    SongSelect,            // 5
    Drawings,              // 6, tournament drawings
    Results,               // 7, the ranking panel after a play
    Updating,              // 8
    Busy,                  // 9
    MultiplayerLobby,      // 11, the list of rooms
    MultiplayerRoom,       // 12, inside a room
    MultiplayerSongSelect, // 13, the host picking a map
    MultiplayerResults,    // 14
    OsuDirect,             // 15
    OffsetWizard,          // 16
    TagCoopResults,        // 17
    TeamResults,           // 18
    ImportingBeatmaps,     // 19
    PackageUpdater,        // 20
    Benchmark,             // 21
    Tournament,            // 22
    Charts,                // 23
    /// A number we don't have a name for (osu! itself calls 10 "unknown").
    Unknown(u32),
}

impl Screen {
    /// Whether you can pick a map here: solo, editor and multiplayer song select, and the
    /// multiplayer room (it shows the room's map).
    pub fn is_song_select(self) -> bool {
        matches!(
            self,
            Screen::SongSelect
                | Screen::EditorSongSelect
                | Screen::MultiplayerRoom
                | Screen::MultiplayerSongSelect
        )
    }
}

/// screen number = [screen slot], one read.
pub(crate) fn read_screen(memory: &impl ProcessMemory, slots: &Slots) -> Result<Screen, Error> {
    let Some(slot) = slots.screen else {
        return Err(Error::SignatureNotFound("screen"));
    };
    let number = read_u32(memory, slot)?;
    Ok(screen_from_number(number))
}

fn screen_from_number(number: u32) -> Screen {
    match number {
        0 => Screen::MainMenu,
        1 => Screen::Editor,
        2 => Screen::Playing,
        3 => Screen::Exiting,
        4 => Screen::EditorSongSelect,
        5 => Screen::SongSelect,
        6 => Screen::Drawings,
        7 => Screen::Results,
        8 => Screen::Updating,
        9 => Screen::Busy,
        11 => Screen::MultiplayerLobby,
        12 => Screen::MultiplayerRoom,
        13 => Screen::MultiplayerSongSelect,
        14 => Screen::MultiplayerResults,
        15 => Screen::OsuDirect,
        16 => Screen::OffsetWizard,
        17 => Screen::TagCoopResults,
        18 => Screen::TeamResults,
        19 => Screen::ImportingBeatmaps,
        20 => Screen::PackageUpdater,
        21 => Screen::Benchmark,
        22 => Screen::Tournament,
        23 => Screen::Charts,
        other => Screen::Unknown(other),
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

    fn screen_for(number: u32) -> Screen {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x8000, number);
        read_screen(&memory, &slots_with_screen_at(0x8000)).unwrap()
    }

    #[test]
    fn every_known_number_has_its_own_screen() {
        let known = [
            (0, Screen::MainMenu),
            (1, Screen::Editor),
            (2, Screen::Playing),
            (3, Screen::Exiting),
            (4, Screen::EditorSongSelect),
            (5, Screen::SongSelect),
            (6, Screen::Drawings),
            (7, Screen::Results),
            (8, Screen::Updating),
            (9, Screen::Busy),
            (11, Screen::MultiplayerLobby),
            (12, Screen::MultiplayerRoom),
            (13, Screen::MultiplayerSongSelect),
            (14, Screen::MultiplayerResults),
            (15, Screen::OsuDirect),
            (16, Screen::OffsetWizard),
            (17, Screen::TagCoopResults),
            (18, Screen::TeamResults),
            (19, Screen::ImportingBeatmaps),
            (20, Screen::PackageUpdater),
            (21, Screen::Benchmark),
            (22, Screen::Tournament),
            (23, Screen::Charts),
        ];
        for (number, expected) in known {
            assert_eq!(screen_for(number), expected, "screen {number}");
        }
    }

    #[test]
    fn unknown_numbers_keep_the_number() {
        assert_eq!(screen_for(10), Screen::Unknown(10)); // osu! itself calls 10 "unknown"
        assert_eq!(screen_for(24), Screen::Unknown(24));
    }

    #[test]
    fn song_selects_are_the_screens_where_you_pick_a_map() {
        for number in 0..=24 {
            let expected = [4, 5, 12, 13].contains(&number);
            assert_eq!(screen_for(number).is_song_select(), expected, "screen {number}");
        }
    }

    #[test]
    fn reading_the_screen_without_its_signature_names_it() {
        let memory = FakeMemory::new();
        let slots = Slots { beatmap: Vec::new(), screen: None, config: None };
        assert!(matches!(read_screen(&memory, &slots), Err(Error::SignatureNotFound("screen"))));
    }
}
