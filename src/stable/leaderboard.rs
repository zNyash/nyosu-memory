//! The leaderboard of the play on screen: your own row, the rows of everyone in the board, and
//! whether the board is showing.
//!
//! ```text
//! holder   = [ruleset + 0x78]          board    = [holder + 0x24]
//! your row = [board + 0x10]            panel    = [your row + 0x24]
//! visible  = u8 at [panel] + 0x20      rows     = list at [board + 0x4]
//! row      +0x08 name (string)   +0x20 score object (null = no row)   +0x2C i32 position
//!          +0x30 i32 score      +0x40 i32 team                        +0x4B u8 is passing
//! user id  = i32 at [score object + 0x48] + 0x70 (0 when that pointer is null)
//! ```

use crate::error::Error;
use crate::process::{ProcessMemory, i32_at, read_block, read_i32, read_u32, u8_at, u32_at};
use crate::stable::dotnet::{read_list, read_pointer_or_none, string_or_empty};
use crate::stable::gameplay::read_ruleset;
use crate::stable::score::{
    HitCounts, combo_of, hits_of, max_combo_of, read_mods, read_score_block, user_pointer_of,
};
use crate::stable::signatures::Slots;

const RULESET_LEADERBOARD: u64 = 0x78; // 120
const HOLDER_BOARD: u64 = 0x24; // 36
const BOARD_YOUR_ROW: u64 = 0x10; // 16
const BOARD_ROWS: u64 = 0x4; // 4
const ROW_BLOCK: usize = 0x4C; // 76, up to and including the passing byte
const ROW_NAME: u64 = 0x08; // 8
const ROW_SCORE_OBJECT: u64 = 0x20; // 32
const ROW_PANEL: u64 = 0x24; // 36
const ROW_POSITION: u64 = 0x2C; // 44
const ROW_SCORE: u64 = 0x30; // 48
const ROW_TEAM: u64 = 0x40; // 64
const ROW_IS_PASSING: u64 = 0x4B; // 75
const PANEL_VISIBLE: u64 = 0x20; // 32
const USER_ID: u64 = 0x70; // 112

/// A board never has more rows than this. More is garbage.
const MAX_ROWS: usize = 200;

/// The leaderboard of the play on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Leaderboard {
    /// Whether the board is showing on screen.
    pub is_visible: bool,
    /// Your own row, if you're on the board.
    pub you: Option<LeaderboardRow>,
    /// Every row on the board.
    pub rows: Vec<LeaderboardRow>,
}

/// One row of the leaderboard.
#[derive(Debug, Clone, PartialEq)]
pub struct LeaderboardRow {
    /// The player's name.
    pub name: String,
    /// The player's user id (0 when osu! doesn't know it yet).
    pub user_id: i32,
    /// The place on the board, starting at 1.
    pub position: i32,
    /// The score of this row.
    pub score: i32,
    /// The current combo of the player.
    pub combo: u16,
    /// The longest combo of the player.
    pub max_combo: u16,
    /// The mods the player is on. ScoreV2 is in here too when it's on.
    pub mods: u32,
    /// The player's hits. Geki and katu are always 0 here, like tosu reports them.
    pub hits: HitCounts,
    /// The team number (0 when there are no teams).
    pub team: i32,
    /// Whether the player is passing the map.
    pub is_passing: bool,
}

/// The leaderboard of the play on screen, or `None` while there's no play.
pub(crate) fn read_leaderboard(
    memory: &impl ProcessMemory,
    slots: &Slots,
) -> Result<Option<Leaderboard>, Error> {
    let Some(ruleset) = read_ruleset(memory, slots)? else {
        return Ok(None);
    };
    let Some(holder) = read_pointer_or_none(memory, ruleset + RULESET_LEADERBOARD)? else {
        return Ok(None);
    };
    let Some(board) = read_pointer_or_none(memory, holder + HOLDER_BOARD)? else {
        return Ok(None);
    };
    let your_row = read_u32(memory, board + BOARD_YOUR_ROW)?;
    Ok(Some(Leaderboard {
        is_visible: is_panel_visible(memory, your_row)?,
        you: read_row(memory, your_row)?,
        rows: read_rows(memory, board)?,
    }))
}

/// Whether the panel of your row is showing. No row means no panel, so `false`.
fn is_panel_visible(memory: &impl ProcessMemory, your_row: u32) -> Result<bool, Error> {
    if your_row == 0 {
        return Ok(false);
    }
    let Some(panel) = read_pointer_or_none(memory, your_row as u64 + ROW_PANEL)? else {
        return Ok(false);
    };
    let [visible] = read_block::<1>(memory, panel + PANEL_VISIBLE)?;
    Ok(visible != 0)
}

/// Every row of the board that has a score object. Rows without one are skipped.
fn read_rows(memory: &impl ProcessMemory, board: u64) -> Result<Vec<LeaderboardRow>, Error> {
    let Some(list) = read_pointer_or_none(memory, board + BOARD_ROWS)? else {
        return Ok(Vec::new());
    };
    let row_pointers = read_list(memory, list, MAX_ROWS)?.read_items(memory, 0)?;
    let mut rows = Vec::with_capacity(row_pointers.len());
    for pointer in row_pointers {
        if let Some(row) = read_row(memory, pointer)? {
            rows.push(row);
        }
    }
    Ok(rows)
}

/// One row, or `None` when the pointer is null or the row has no score object.
fn read_row(memory: &impl ProcessMemory, row: u32) -> Result<Option<LeaderboardRow>, Error> {
    if row == 0 {
        return Ok(None);
    }
    let block = read_block::<ROW_BLOCK>(memory, row as u64)?;
    let score = u32_at(&block, ROW_SCORE_OBJECT);
    if score == 0 {
        return Ok(None);
    }
    let score_block = read_score_block(memory, score as u64)?;
    let hits = hits_of(&score_block);
    Ok(Some(LeaderboardRow {
        name: string_or_empty(memory, u32_at(&block, ROW_NAME))?,
        user_id: read_user_id(memory, &score_block)?,
        position: i32_at(&block, ROW_POSITION),
        score: i32_at(&block, ROW_SCORE),
        combo: combo_of(&score_block),
        max_combo: max_combo_of(&score_block),
        mods: read_mods(memory, &score_block)?.unwrap_or(0),
        hits: HitCounts {
            geki: 0,
            katu: 0,
            ..hits
        },
        team: i32_at(&block, ROW_TEAM),
        is_passing: u8_at(&block, ROW_IS_PASSING) != 0,
    }))
}

/// The user id of the row's player, or 0 when there's no user object yet.
fn read_user_id(memory: &impl ProcessMemory, score_block: &[u8]) -> Result<i32, Error> {
    let user = user_pointer_of(score_block);
    if user == 0 {
        return Ok(0);
    }
    Ok(read_i32(memory, user as u64 + USER_ID)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;
    use crate::stable::dotnet::put_dotnet_string;
    use crate::stable::score::{
        COMBO, GEKI, HITS_300, KATU, MAX_COMBO, MISS, MODS_OBJECT, SCORE_BLOCK, USER_OBJECT,
    };

    const RULESET_SLOT: u64 = 0x1000;
    const RULESET: u64 = 0x2000;
    const HOLDER: u64 = 0x3000;
    const BOARD: u64 = 0x3100;
    const ROWS: u64 = 0x3200;
    const ROWS_ARRAY: u64 = 0x3300;
    const PANEL: u64 = 0x3400;
    const ROW_YOU: u64 = 0x4000;
    const ROW_OTHER: u64 = 0x4100;
    const ROW_NO_SCORE: u64 = 0x4200;
    const SCORE_YOU: u64 = 0x5000;
    const SCORE_OTHER: u64 = 0x5100;
    const MODS_AT: u64 = 0x6000;
    const USER_YOU: u64 = 0x7000;

    fn slots() -> Slots {
        Slots {
            ruleset: Some(RULESET_SLOT),
            ..Slots::default()
        }
    }

    /// A score object at `at`, with a combo, some hits, mods and a user object (0 for none).
    fn put_score(memory: &mut FakeMemory, at: u64, user: u64) {
        let mut score = vec![0u8; SCORE_BLOCK];
        let set = |bytes: &mut Vec<u8>, field: u64, value: &[u8]| {
            bytes[field as usize..field as usize + value.len()].copy_from_slice(value);
        };
        set(&mut score, MODS_OBJECT, &(MODS_AT as u32).to_le_bytes());
        set(&mut score, USER_OBJECT, &(user as u32).to_le_bytes());
        set(&mut score, COMBO, &12u16.to_le_bytes());
        set(&mut score, MAX_COMBO, &30u16.to_le_bytes());
        set(&mut score, HITS_300, &100u16.to_le_bytes());
        set(&mut score, GEKI, &9u16.to_le_bytes());
        set(&mut score, KATU, &9u16.to_le_bytes());
        set(&mut score, MISS, &2u16.to_le_bytes());
        memory.put(at, &score);
    }

    /// A row at `at` for a score object at `score_at` (0 for no row). Its name is at `at + 0x80`.
    fn put_row(memory: &mut FakeMemory, at: u64, name: &str, score_at: u64, position: i32) {
        let mut row = vec![0u8; ROW_BLOCK];
        let name_at = at + 0x80;
        row[ROW_NAME as usize..ROW_NAME as usize + 4]
            .copy_from_slice(&(name_at as u32).to_le_bytes());
        row[ROW_SCORE_OBJECT as usize..ROW_SCORE_OBJECT as usize + 4]
            .copy_from_slice(&(score_at as u32).to_le_bytes());
        row[ROW_POSITION as usize..ROW_POSITION as usize + 4]
            .copy_from_slice(&position.to_le_bytes());
        row[ROW_SCORE as usize..ROW_SCORE as usize + 4].copy_from_slice(&50_000i32.to_le_bytes());
        row[ROW_IS_PASSING as usize] = 1;
        memory.put(at, &row);
        put_dotnet_string(memory, name_at, name);
    }

    /// A whole board: you (visible panel, user 777), one other player without a user object, and
    /// a row with no score object, which is skipped.
    fn fake_board() -> FakeMemory {
        let mut memory = FakeMemory::new();
        memory.put_u32(RULESET_SLOT, RULESET as u32);
        memory.put_u32(RULESET + RULESET_LEADERBOARD, HOLDER as u32);
        memory.put_u32(HOLDER + HOLDER_BOARD, BOARD as u32);
        memory.put(BOARD, &[0u8; 0x14]);
        memory.put_u32(BOARD + BOARD_YOUR_ROW, ROW_YOU as u32);
        memory.put_u32(BOARD + BOARD_ROWS, ROWS as u32);

        memory.put(ROWS, &[0u8; 16]);
        memory.put_u32(ROWS + 4, ROWS_ARRAY as u32);
        memory.put_u32(ROWS + 0xC, 3);
        memory.put(ROWS_ARRAY, &[0u8; 8]);
        memory.put_u32(ROWS_ARRAY + 4, 4);
        memory.put_u32(ROWS_ARRAY + 8, ROW_YOU as u32);
        memory.put_u32(ROWS_ARRAY + 12, ROW_OTHER as u32);
        memory.put_u32(ROWS_ARRAY + 16, ROW_NO_SCORE as u32);

        put_row(&mut memory, ROW_YOU, "Nyash", SCORE_YOU, 1);
        put_row(&mut memory, ROW_OTHER, "Other", SCORE_OTHER, 2);
        put_row(&mut memory, ROW_NO_SCORE, "Ghost", 0, 3);
        put_score(&mut memory, SCORE_YOU, USER_YOU);
        put_score(&mut memory, SCORE_OTHER, 0);
        memory.put_u32(USER_YOU + USER_ID, 777);

        // The two halves of the mods: 0b1010 ^ 0b0110 = 0b1100.
        let mut mods = vec![0u8; 0x10];
        mods[8..12].copy_from_slice(&0b1010u32.to_le_bytes());
        mods[12..16].copy_from_slice(&0b0110u32.to_le_bytes());
        memory.put(MODS_AT, &mods);

        memory.put_u32(ROW_YOU + ROW_PANEL, PANEL as u32);
        memory.put(PANEL + PANEL_VISIBLE, &[1]);
        memory
    }

    fn row(name: &str, user_id: i32, position: i32) -> LeaderboardRow {
        LeaderboardRow {
            name: name.into(),
            user_id,
            position,
            score: 50_000,
            combo: 12,
            max_combo: 30,
            mods: 0b1100,
            hits: HitCounts {
                geki: 0,
                hit_300: 100,
                katu: 0,
                hit_100: 0,
                hit_50: 0,
                miss: 2,
            },
            team: 0,
            is_passing: true,
        }
    }

    #[test]
    fn reads_your_row_the_visible_flag_and_the_rows_with_a_score() {
        let memory = fake_board();
        let board = read_leaderboard(&memory, &slots()).unwrap().unwrap();

        assert!(board.is_visible);
        assert_eq!(board.you, Some(row("Nyash", 777, 1)));
        assert_eq!(board.rows, vec![row("Nyash", 777, 1), row("Other", 0, 2)]);
    }

    #[test]
    fn a_hidden_panel_is_not_visible() {
        let mut memory = fake_board();
        memory.put(PANEL + PANEL_VISIBLE, &[0]);
        let board = read_leaderboard(&memory, &slots()).unwrap().unwrap();
        assert!(!board.is_visible);
    }

    #[test]
    fn without_your_row_you_are_none_and_nothing_is_visible() {
        let mut memory = fake_board();
        memory.put_u32(BOARD + BOARD_YOUR_ROW, 0);
        let board = read_leaderboard(&memory, &slots()).unwrap().unwrap();
        assert_eq!(board.you, None);
        assert!(!board.is_visible);
        assert_eq!(board.rows.len(), 2);
    }

    #[test]
    fn a_missing_link_on_the_way_means_no_board() {
        for (field, name) in [
            (RULESET + RULESET_LEADERBOARD, "holder"),
            (HOLDER + HOLDER_BOARD, "board"),
        ] {
            let mut memory = fake_board();
            memory.put_u32(field, 0);
            assert_eq!(
                read_leaderboard(&memory, &slots()).unwrap(),
                None,
                "null {name}"
            );
        }
        let mut no_play = fake_board();
        no_play.put_u32(RULESET_SLOT, 0);
        assert_eq!(read_leaderboard(&no_play, &slots()).unwrap(), None);
    }

    #[test]
    fn more_than_200_rows_is_a_bad_read() {
        let mut memory = fake_board();
        memory.put_u32(ROWS + 0xC, 201);
        assert!(matches!(
            read_leaderboard(&memory, &slots()),
            Err(Error::BadRead(_))
        ));
    }

    #[test]
    fn a_missing_ruleset_signature_is_named() {
        let memory = fake_board();
        assert!(matches!(
            read_leaderboard(&memory, &Slots::default()),
            Err(Error::SignatureNotFound("ruleset"))
        ));
    }
}
