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
    /// The main menu (0).
    MainMenu,
    /// The editor, with a map open (1).
    Editor,
    /// In a play, solo or multiplayer (2).
    Playing,
    /// The goodbye screen when you close osu! (3).
    Exiting,
    /// Picking a map to edit (4).
    EditorSongSelect,
    /// Solo song select (5).
    SongSelect,
    /// Tournament drawings (6).
    Drawings,
    /// The ranking panel after a play (7).
    Results,
    /// osu! is updating itself (8).
    Updating,
    /// osu!'s busy screen (9).
    Busy,
    /// The multiplayer lobby, the list of rooms (11).
    MultiplayerLobby,
    /// Inside a multiplayer room (12).
    MultiplayerRoom,
    /// The host picking a map in multiplayer (13).
    MultiplayerSongSelect,
    /// The ranking panel after a multiplayer play (14).
    MultiplayerResults,
    /// osu!direct, the in-game map downloader (15).
    OsuDirect,
    /// The offset wizard (16).
    OffsetWizard,
    /// Results of a tag co-op play (17).
    TagCoopResults,
    /// Results of a team play (18).
    TeamResults,
    /// osu! is importing beatmaps (19).
    ImportingBeatmaps,
    /// The package updater (20).
    PackageUpdater,
    /// osu!'s benchmark (21).
    Benchmark,
    /// The tournament client (22).
    Tournament,
    /// The charts screen (23).
    Charts,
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
        Slots {
            beatmap: Vec::new(),
            screen: Some(slot),
            config: None,
            ..Slots::default()
        }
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
            assert_eq!(
                screen_for(number).is_song_select(),
                expected,
                "screen {number}"
            );
        }
    }

    #[test]
    fn reading_the_screen_without_its_signature_names_it() {
        let memory = FakeMemory::new();
        let slots = Slots {
            beatmap: Vec::new(),
            screen: None,
            config: None,
            ..Slots::default()
        };
        assert!(matches!(
            read_screen(&memory, &slots),
            Err(Error::SignatureNotFound("screen"))
        ));
    }
}
