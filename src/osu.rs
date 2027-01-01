//! `Osu`: the one thing apps use. It finds the signatures once, then reads values on demand.

use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::error::Error;
use crate::process::ProcessMemory;
use crate::process::find::{find_osu_pid, find_osu_pid_in};
use crate::process::live::LiveMemory;
use crate::stable::beatmap::{Beatmap, settled_beatmap};
use crate::stable::beatmap_details::{
    BeatmapDetails, LocalOffset, read_beatmap_details, read_picked_local_offset,
};
use crate::stable::gameplay::{Gameplay, read_gameplay, read_hit_errors};
use crate::stable::key_overlay::{OverlayKey, read_key_overlay};
use crate::stable::leaderboard::{Leaderboard, read_leaderboard};
use crate::stable::offsets::{Offsets, read_offsets};
use crate::stable::replay::{read_is_replay_ui_hidden, read_is_watching_replay, read_play_time_ms};
use crate::stable::result_screen::{ResultScreen, read_result_screen};
use crate::stable::screen::{Screen, read_screen};
use crate::stable::signatures::{Slots, find_slots};

/// How long to wait before the second read of a new beatmap.
const PAUSE_BEFORE_SECOND_BEATMAP_READ: Duration = Duration::from_millis(40);
/// osu! may still have been loading when we searched, so after this many failed reads in a row
/// we search again.
const RESCAN_AFTER_FAILURES: u32 = 20;
/// A signature that stays missing makes the wait double each time, up to here.
const MAX_RESCAN_AFTER_FAILURES: u32 = 640;

/// A running osu! stable. Ask it for the screen, the beatmap or the offsets whenever you want.
///
/// `M` is where the memory comes from: the real game by default, `FakeMemory` in tests.
pub struct Osu<M: ProcessMemory = LiveMemory> {
    memory: M,
    slots: Slots,
    last_beatmap: Option<Beatmap>,
    /// Where "Offset" was in osu!'s settings, so we don't search them on every read.
    offset_index: Option<u64>,
    failures: Failures,
}

/// The things apps can ask for. Each one counts its own failed reads.
#[derive(Debug, Clone, Copy)]
enum Value {
    Screen,
    Beatmap,
    Offsets,
    /// Everything behind the ruleset: the play, its hit errors, overlay, leaderboard and results.
    Gameplay,
    Replay,
    PlayTime,
    LocalOffset,
}

impl Value {
    /// Whether a signature this value needs was never found.
    fn is_missing_a_signature(self, slots: &Slots) -> bool {
        match self {
            Value::Screen => slots.screen.is_none(),
            Value::Beatmap => slots.beatmap.is_empty(),
            Value::Offsets => slots.beatmap.is_empty() || slots.config.is_none(),
            // The play stats slot comes from the beatmap code, so a missing one counts as the
            // beatmap signature being missing.
            Value::Gameplay => slots.ruleset.is_none() || slots.play_stats.is_none(),
            Value::Replay => slots.replay.is_none(),
            Value::PlayTime => slots.play_time.is_none(),
            Value::LocalOffset => slots.beatmap.is_empty(),
        }
    }
}

/// One counter per value, so a good screen read doesn't hide a broken offsets read.
#[derive(Default)]
struct Failures {
    screen: FailureCounter,
    beatmap: FailureCounter,
    offsets: FailureCounter,
    gameplay: FailureCounter,
    replay: FailureCounter,
    play_time: FailureCounter,
    local_offset: FailureCounter,
}

impl Failures {
    fn counter_of(&mut self, value: Value) -> &mut FailureCounter {
        match value {
            Value::Screen => &mut self.screen,
            Value::Beatmap => &mut self.beatmap,
            Value::Offsets => &mut self.offsets,
            Value::Gameplay => &mut self.gameplay,
            Value::Replay => &mut self.replay,
            Value::PlayTime => &mut self.play_time,
            Value::LocalOffset => &mut self.local_offset,
        }
    }
}

/// How many reads of one value failed in a row, and how many it takes to search again.
struct FailureCounter {
    in_a_row: u32,
    rescan_at: u32,
}

impl Default for FailureCounter {
    fn default() -> Self {
        Self {
            in_a_row: 0,
            rescan_at: RESCAN_AFTER_FAILURES,
        }
    }
}

impl FailureCounter {
    /// A good read starts everything over.
    fn good_read(&mut self) {
        *self = Self::default();
    }

    /// Counts one failed read. `true` means it's time to search again.
    fn failed_read(&mut self) -> bool {
        self.in_a_row += 1;
        if self.in_a_row < self.rescan_at {
            return false;
        }
        self.in_a_row = 0;
        true
    }

    /// Searching didn't help, so wait twice as long before blocking on another search.
    fn wait_longer(&mut self) {
        self.rescan_at = (self.rescan_at * 2).min(MAX_RESCAN_AFTER_FAILURES);
    }
}

impl Osu<LiveMemory> {
    /// Finds the running osu! and attaches to it. `Ok(None)` means osu! isn't open.
    pub fn find() -> Result<Option<Self>, Error> {
        attach_to_pid(find_osu_pid())
    }

    /// Same as `find`, but only takes an osu! running from `install`
    /// (for when you have more than one).
    pub fn find_in(install: &Path) -> Result<Option<Self>, Error> {
        attach_to_pid(find_osu_pid_in(install))
    }
}

fn attach_to_pid(pid: Option<u32>) -> Result<Option<Osu>, Error> {
    let Some(pid) = pid else {
        return Ok(None);
    };
    let memory = LiveMemory::open(pid)?;
    Ok(Some(Osu::attach(memory)?))
}

impl<M: ProcessMemory> Osu<M> {
    /// Searches the memory for the signatures (about 60 ms on the real game) and keeps the slots.
    pub fn attach(memory: M) -> Result<Self, Error> {
        if !memory.is_alive() {
            return Err(Error::NotRunning);
        }
        let slots = find_slots(&memory)?;
        Ok(Self {
            memory,
            slots,
            last_beatmap: None,
            offset_index: None,
            failures: Failures::default(),
        })
    }

    /// Which screen osu! is on.
    pub fn screen(&mut self) -> Result<Screen, Error> {
        self.read(Value::Screen, read_screen)
    }

    /// The picked beatmap. `None` means there's nothing to show right now (the map is changing, or
    /// no map is picked yet since osu! opened): ask again in a moment.
    ///
    /// A beatmap we haven't seen yet is read twice, 40 ms apart, so this call can take that long.
    pub fn beatmap(&mut self) -> Result<Option<Beatmap>, Error> {
        // Take it out so the closure can borrow it while `self.read` borrows `self` mutably.
        let last = self.last_beatmap.take();
        let result = self.read(Value::Beatmap, |memory, slots| {
            settled_beatmap(memory, slots, last.as_ref(), || {
                thread::sleep(PAUSE_BEFORE_SECOND_BEATMAP_READ)
            })
        });
        self.last_beatmap = match &result {
            Ok(Some(beatmap)) => Some(beatmap.clone()),
            _ => last, // nothing new settled, so keep remembering the old one
        };
        result
    }

    /// The picked beatmap's local offset and the global offset.
    pub fn offsets(&mut self) -> Result<Offsets, Error> {
        let mut offset_index = self.offset_index;
        let result = self.read(Value::Offsets, |memory, slots| {
            read_offsets(memory, slots, &mut offset_index)
        });
        self.offset_index = offset_index;
        result
    }

    /// The values of the play on screen: score, accuracy, health, combo, hits and mods.
    /// They only mean something while `screen()` is `Playing`. `None` means there's no play yet.
    pub fn gameplay(&mut self) -> Result<Option<Gameplay>, Error> {
        self.read(Value::Gameplay, read_gameplay)
    }

    /// The hit errors of the play on screen from index `from` on, in ms (negative is early).
    /// Only meaningful while `screen()` is `Playing`. Nothing when there's no play, or `from` is
    /// past the last error.
    pub fn hit_errors(&mut self, from: usize) -> Result<Vec<i32>, Error> {
        self.read(Value::Gameplay, |memory, slots| {
            read_hit_errors(memory, slots, from)
        })
    }

    /// The keys of the key overlay in osu!'s order: K1, K2, M1, M2 (catch: left, right, dash).
    /// Only meaningful while `screen()` is `Playing`. `None` when there's no play.
    pub fn key_overlay(&mut self) -> Result<Option<Vec<OverlayKey>>, Error> {
        self.read(Value::Gameplay, read_key_overlay)
    }

    /// The leaderboard of the play on screen: your row, every row and whether it's showing.
    /// Only meaningful while `screen()` is `Playing`. `None` when there's no play.
    pub fn leaderboard(&mut self) -> Result<Option<Leaderboard>, Error> {
        self.read(Value::Gameplay, read_leaderboard)
    }

    /// The score of the play you just finished. Only meaningful on `Screen::Results`.
    /// `None` when osu! hasn't made the results yet.
    pub fn result_screen(&mut self) -> Result<Option<ResultScreen>, Error> {
        self.read(Value::Gameplay, read_result_screen)
    }

    /// Where the song is, in ms. Only meaningful while `screen()` is `Playing`.
    pub fn play_time_ms(&mut self) -> Result<i32, Error> {
        self.read(Value::PlayTime, read_play_time_ms)
    }

    /// Whether osu! is playing back a replay.
    pub fn is_watching_replay(&mut self) -> Result<bool, Error> {
        self.read(Value::Replay, read_is_watching_replay)
    }

    /// Whether the replay's UI is hidden. `false` when you're not watching a replay.
    pub fn is_replay_ui_hidden(&mut self) -> Result<bool, Error> {
        self.read(Value::Gameplay, read_is_replay_ui_hidden)
    }

    /// The picked beatmap's details: its artist, title, difficulty and so on. `None` while no map is
    /// picked, or it's changing.
    pub fn beatmap_details(&mut self) -> Result<Option<BeatmapDetails>, Error> {
        self.read(Value::Beatmap, read_beatmap_details)
    }

    /// The picked beatmap's own offset, with the md5 it belongs to. `None` while no map is picked,
    /// or it's changing. Cheap enough to call on every poll.
    pub fn local_offset(&mut self) -> Result<Option<LocalOffset>, Error> {
        self.read(Value::LocalOffset, read_picked_local_offset)
    }

    /// The signatures we couldn't find, like `["config"]`. Empty means everything works.
    pub fn missing_signatures(&self) -> Vec<&'static str> {
        self.slots.missing()
    }

    /// Every read goes through here: read, then count the failures. A good read already proves
    /// osu! is open, so we only ask after a failed one (asking costs way more than reading).
    fn read<T>(
        &mut self,
        value: Value,
        read_value: impl FnOnce(&M, &Slots) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let result = read_value(&self.memory, &self.slots);
        if result.is_ok() {
            self.failures.counter_of(value).good_read();
            return result;
        }
        if !self.memory.is_alive() {
            return Err(Error::NotRunning); // it closed, so this failure doesn't count
        }
        self.count_failure_and_maybe_rescan(value);
        result
    }

    fn count_failure_and_maybe_rescan(&mut self, value: Value) {
        if !self.failures.counter_of(value).failed_read() {
            return;
        }
        // A search that fails keeps the old slots, and we try again later.
        if let Ok(found) = find_slots(&self.memory) {
            self.slots.update_with(found);
        }
        if value.is_missing_a_signature(&self.slots) {
            self.failures.counter_of(value).wait_longer();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::Region;
    use crate::process::fake::FakeMemory;
    use crate::stable::dotnet::put_dotnet_string;
    use std::cell::Cell;
    use std::io;

    const SCREEN_CODE_AT: u64 = 0x1000;
    const BEATMAP_CODE_AT: u64 = 0x1100;
    const CONFIG_CODE_AT: u64 = 0x1200;
    const SCREEN_SLOT: u64 = 0x8000;
    const BEATMAP_SLOT: u64 = 0x8100;
    const CONFIG_SLOT: u64 = 0x8200;
    const BEATMAP_OBJECT: u64 = 0x9000;
    const SETTINGS: u64 = 0xA000;
    const TABLE: u64 = 0xB000;

    /// The screen code with the slot written 4 bytes before it, like the real game.
    fn put_screen(memory: &mut FakeMemory, screen: u32) {
        let mut bytes = (SCREEN_SLOT as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0x48, 0x83, 0xF8, 0x04, 0x73, 0x1E]);
        memory.put(SCREEN_CODE_AT - 4, &bytes);
        memory.put_u32(SCREEN_SLOT, screen);
    }

    /// The beatmap code (slot 12 bytes before it), the object and its three strings and local offset.
    fn put_beatmap(memory: &mut FakeMemory) {
        let mut bytes = (BEATMAP_SLOT as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0xCC; 8]);
        bytes.extend_from_slice(&[0xF8, 0x01, 0x74, 0x04, 0x83, 0x65]);
        memory.put(BEATMAP_CODE_AT - 12, &bytes);
        memory.put_u32(BEATMAP_SLOT, BEATMAP_OBJECT as u32);
        let mut object = vec![0u8; 0x120];
        object[0x6C..0x70].copy_from_slice(&0xC000u32.to_le_bytes());
        object[0x78..0x7C].copy_from_slice(&0xC100u32.to_le_bytes());
        object[0x90..0x94].copy_from_slice(&0xC200u32.to_le_bytes());
        object[0x108..0x10C].copy_from_slice(&(-36i32).to_le_bytes());
        memory.put(BEATMAP_OBJECT, &object);
        put_dotnet_string(memory, 0xC000, "abc");
        put_dotnet_string(memory, 0xC100, "1 A - B");
        put_dotnet_string(memory, 0xC200, "A - B [Hard].osu");
    }

    /// The config code (slot 6 bytes in) and a settings table with one entry: "Offset" = -12.5.
    fn put_config(memory: &mut FakeMemory) {
        let mut code = vec![0x8D, 0x45, 0xEC, 0x50, 0x8B, 0x0D];
        code.extend_from_slice(&(CONFIG_SLOT as u32).to_le_bytes());
        code.extend_from_slice(&[
            0x8B, 0xD7, 0x39, 0x09, 0xE8, 0, 0, 0, 0, 0x85, 0xC0, 0x74, 0, 0x8B, 0x4D, 0xEC,
        ]);
        memory.put(CONFIG_CODE_AT, &code);
        memory.put_u32(CONFIG_SLOT, SETTINGS as u32);
        let mut settings = vec![0u8; 0x20];
        settings[0x8..0xC].copy_from_slice(&(TABLE as u32).to_le_bytes());
        settings[0x1C..0x20].copy_from_slice(&1u32.to_le_bytes());
        memory.put(SETTINGS, &settings);
        let mut entry = vec![0u8; 0x10];
        entry[0..4].copy_from_slice(&0xD000u32.to_le_bytes());
        entry[4..8].copy_from_slice(&0xD100u32.to_le_bytes());
        memory.put(TABLE + 0x8, &entry);
        put_dotnet_string(memory, 0xD000, "Offset");
        memory.put_f64(0xD100 + 0x4, -12.5);
    }

    fn fake_osu() -> FakeMemory {
        let mut memory = FakeMemory::new();
        put_screen(&mut memory, 5);
        put_beatmap(&mut memory);
        put_config(&mut memory);
        memory
    }

    #[test]
    fn attach_finds_the_slots_and_reads_the_screen() {
        let mut osu = Osu::attach(fake_osu()).unwrap();
        assert_eq!(osu.screen().unwrap(), Screen::SongSelect);
    }

    #[test]
    fn reads_the_beatmap_and_offsets() {
        let mut osu = Osu::attach(fake_osu()).unwrap();
        let beatmap = osu.beatmap().unwrap().unwrap();
        assert_eq!(beatmap.file, "A - B [Hard].osu");
        assert_eq!(
            osu.offsets().unwrap(),
            Offsets {
                local_ms: -36,
                global_ms: -12.5
            }
        );
    }

    #[test]
    fn calls_say_not_running_once_osu_is_gone() {
        let mut osu = Osu::attach(fake_osu()).unwrap();
        osu.memory.set_alive(false);
        assert!(matches!(osu.screen(), Err(Error::NotRunning)));
        assert!(matches!(osu.beatmap(), Err(Error::NotRunning)));
        assert!(matches!(osu.offsets(), Err(Error::NotRunning)));
    }

    /// Counts the reads, and how often someone asks whether osu! is still open.
    struct CountingMemory {
        memory: FakeMemory,
        reads: Cell<u32>,
        alive_checks: Cell<u32>,
    }

    impl CountingMemory {
        fn new(memory: FakeMemory) -> Self {
            Self {
                memory,
                reads: Cell::new(0),
                alive_checks: Cell::new(0),
            }
        }
    }

    impl ProcessMemory for CountingMemory {
        fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
            self.reads.set(self.reads.get() + 1);
            self.memory.read(address, buffer)
        }
        fn regions(&self) -> io::Result<Vec<Region>> {
            self.memory.regions()
        }
        fn is_alive(&self) -> bool {
            self.alive_checks.set(self.alive_checks.get() + 1);
            self.memory.is_alive()
        }
    }

    #[test]
    fn a_good_read_does_not_check_if_osu_is_open() {
        let mut osu = Osu::attach(CountingMemory::new(fake_osu())).unwrap();
        let checks_after_attach = osu.memory.alive_checks.get();

        for _ in 0..10 {
            osu.screen().unwrap();
        }

        assert_eq!(osu.memory.alive_checks.get(), checks_after_attach);
    }

    /// Puts `count` other settings in the table before "Offset".
    fn put_settings_before_offset(memory: &mut FakeMemory, count: u32) {
        let entry_at = |index: u32| TABLE + 0x8 + index as u64 * 0x10;
        put_dotnet_string(memory, 0xD200, "Volume");
        for index in 0..count {
            memory.put_u32(entry_at(index), 0xD200);
        }
        memory.put_u32(entry_at(count), 0xD000);
        memory.put_u32(entry_at(count) + 0x4, 0xD100);
        memory.put_u32(SETTINGS + 0x1C, count + 1);
    }

    #[test]
    fn only_the_first_offsets_read_searches_the_settings() {
        let mut memory = fake_osu();
        put_settings_before_offset(&mut memory, 200);
        let mut osu = Osu::attach(CountingMemory::new(memory)).unwrap();
        let first = osu.offsets().unwrap();

        osu.memory.reads.set(0);
        assert_eq!(osu.offsets().unwrap(), first);

        let reads = osu.memory.reads.get();
        assert!(reads < 30, "the second read took {reads} reads");
    }

    #[test]
    fn attaching_to_a_closed_osu_says_not_running() {
        let mut memory = fake_osu();
        memory.set_alive(false);
        assert!(matches!(Osu::attach(memory), Err(Error::NotRunning)));
    }

    #[test]
    fn missing_signatures_lists_only_the_broken_ones() {
        let mut memory = FakeMemory::new();
        put_screen(&mut memory, 5);
        put_beatmap(&mut memory);
        let mut osu = Osu::attach(memory).unwrap();
        assert_eq!(
            osu.missing_signatures(),
            vec!["config", "ruleset", "replay", "play_time"]
        );
        assert_eq!(osu.screen().unwrap(), Screen::SongSelect);
    }

    #[test]
    fn one_missing_signature_does_not_break_the_others() {
        // fake_osu has no ruleset, replay or play time signature, and everything else works.
        let mut osu = Osu::attach(fake_osu()).unwrap();

        assert!(matches!(
            osu.gameplay(),
            Err(Error::SignatureNotFound("ruleset"))
        ));
        assert!(matches!(
            osu.hit_errors(0),
            Err(Error::SignatureNotFound("ruleset"))
        ));
        assert!(matches!(
            osu.is_watching_replay(),
            Err(Error::SignatureNotFound("replay"))
        ));
        assert!(matches!(
            osu.play_time_ms(),
            Err(Error::SignatureNotFound("play_time"))
        ));
        assert_eq!(osu.screen().unwrap(), Screen::SongSelect);
        assert!(osu.offsets().is_ok());
        assert!(osu.beatmap().unwrap().is_some());
    }

    #[test]
    fn searches_again_after_twenty_failed_reads() {
        let mut memory = fake_osu();
        put_screen(&mut memory, 9999); // still loading: the slot doesn't hold a screen yet
        let mut osu = Osu::attach(memory).unwrap();
        osu.memory.put_u32(SCREEN_SLOT, 5); // now it's loaded, but we searched too early

        for _ in 0..RESCAN_AFTER_FAILURES {
            assert!(osu.screen().is_err());
        }
        assert_eq!(osu.screen().unwrap(), Screen::SongSelect);
    }

    #[test]
    fn no_map_picked_yet_is_not_a_failure() {
        let mut osu = Osu::attach(fake_osu()).unwrap();
        osu.memory.put(BEATMAP_OBJECT, &[0u8; 0x120]); // osu! just opened: the beatmap object is empty

        for _ in 0..RESCAN_AFTER_FAILURES + 5 {
            assert_eq!(osu.beatmap().unwrap(), None);
        }
        assert_eq!(osu.failures.beatmap.in_a_row, 0);
    }

    #[test]
    fn a_good_read_resets_the_failure_count() {
        let mut osu = Osu::attach(fake_osu()).unwrap();
        osu.failures.screen.in_a_row = RESCAN_AFTER_FAILURES - 1;
        osu.screen().unwrap();
        assert_eq!(osu.failures.screen.in_a_row, 0);
    }

    fn fake_osu_without_config() -> FakeMemory {
        let mut memory = FakeMemory::new();
        put_screen(&mut memory, 5);
        put_beatmap(&mut memory);
        memory
    }

    #[test]
    fn a_missing_config_is_searched_again_even_while_the_screen_reads_fine() {
        let mut osu = Osu::attach(fake_osu_without_config()).unwrap();
        put_config(&mut osu.memory); // it was there all along, we just searched too early

        for _ in 0..RESCAN_AFTER_FAILURES {
            assert!(osu.screen().is_ok());
            assert!(osu.offsets().is_err());
        }
        assert!(osu.offsets().is_ok());
    }

    #[test]
    fn a_rescan_that_finds_less_keeps_the_old_slots() {
        let mut osu = Osu::attach(fake_osu()).unwrap();
        // The next search finds nothing: both codes are gone and the screen number is junk.
        osu.memory.put(BEATMAP_CODE_AT, &[0u8; 6]);
        osu.memory.put(CONFIG_CODE_AT, &[0u8; 32]);
        osu.memory.put_u32(SCREEN_SLOT, 9999);
        osu.memory.put_u32(BEATMAP_SLOT, 0); // makes beatmap() fail, which starts the search

        for _ in 0..RESCAN_AFTER_FAILURES {
            assert!(osu.beatmap().is_err());
        }

        assert_eq!(
            osu.missing_signatures(),
            vec!["ruleset", "replay", "play_time"]
        );
    }

    #[test]
    fn a_signature_that_stays_missing_waits_longer_before_the_next_rescan() {
        let mut osu = Osu::attach(fake_osu_without_config()).unwrap();
        for _ in 0..RESCAN_AFTER_FAILURES {
            assert!(osu.offsets().is_err()); // the last one searches again and finds nothing
        }
        put_config(&mut osu.memory);

        for call in 1..=RESCAN_AFTER_FAILURES * 2 {
            assert!(
                osu.offsets().is_err(),
                "searched again too early, before call {call}"
            );
        }
        assert!(osu.offsets().is_ok());
    }

    #[test]
    fn the_wait_before_a_rescan_stops_growing_at_640() {
        let mut counter = FailureCounter::default();
        for _ in 0..10 {
            counter.wait_longer();
        }
        assert_eq!(counter.rescan_at, 640);
    }
}
