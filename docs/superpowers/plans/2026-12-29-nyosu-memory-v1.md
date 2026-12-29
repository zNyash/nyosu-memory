# nyosu-memory version 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust library that reads the screen, the picked beatmap and the offsets from a running osu! stable on Linux.

**Architecture:** One crate, layers as folders. `process/` hides "read bytes at an address / list regions" behind the `ProcessMemory` trait (Linux version + test fake), `scan.rs` finds signatures, `stable/` holds one plain function per value, and `Osu` in `osu.rs` is what apps call.

**Tech Stack:** Rust 1.101, edition 2024, std only (plus `tempfile` for tests). Task 10 adds `proc-maps` 0.6 and `read-process-memory` 0.3 for comparison.

**Spec:** `docs/superpowers/specs/2026-12-29-nyosu-memory-v1-design.md`

**This is a learning project.** Nyash reads every line. Each task opens with a **Concept** block: explain it to Nyash in plain words (with a small picture or example) *before* writing the code, then point at the lines where the concept shows up. Nyash knows Rust basics; traits, generics, lifetimes, error handling and binary parsing are being relearned. Nyash can't read hex yet: write the decimal next to every hex offset (`0x6C // 108`).

## Global Constraints

- Linux only for now, but nothing outside `process/linux.rs` and `process/find.rs` may touch `/proc`, so Windows is one more file later.
- Read-only. Never write to osu!, never attach a debugger, never `ptrace`.
- No `unsafe`. No macros that generate readers. Nothing copied from osu-toolbox's `crates/osu-memory` or rosu-memory: they are references for values only.
- osu! stable is 32-bit: pointers are 4 bytes, little-endian, all code below 4 GB (`1 << 32`).
- Offsets in hex like tosu, decimal in a comment.
- Names say what things do; small functions; plain `if`s, no chains of ternaries or clever one-liners. Load the `rust-best-practices` skill before writing code.
- Test-first for every task (`superpowers:test-driven-development`). Tests never touch Nyash's real osu! or `~/Games/osu!`; live tests are `#[ignore]`d.
- Every task that touches speed reports numbers (Task 10 has the benchmark).
- Commits without a `Co-Authored-By` line.

## Review Focus

1. **osu! still loading:** pointers are 0 and strings unset. Expect `Error::BadRead`, never a panic. Pinned in Task 7 (`beatmap_is_none_while_the_slot_is_null`).
2. **osu! closed between two calls:** expect `Error::NotRunning`, and `Osu::find()` works again later. Pinned in Task 9 (`calls_say_not_running_once_osu_is_gone`).
3. **A signature that matches several places**, the first being junk. Expect the next valid match to win. Pinned in Task 6 (`screen_skips_a_match_whose_number_is_not_a_screen`).
4. **A pattern split across two scan chunks.** Expect it to be found. Pinned in Task 4 (`finds_a_match_that_crosses_a_chunk_boundary`).
5. **Garbage that looks like a string:** a length of millions. Expect a bad read, not a huge allocation. Pinned in Task 5 (`a_string_longer_than_512_is_a_bad_read`).

---

## File Structure

```
Cargo.toml
src/
  lib.rs              re-exports: Osu, Screen, Beatmap, Offsets, Error, ProcessMemory, Region
  error.rs            Error
  osu.rs              Osu: find, find_in, screen, beatmap, offsets, missing_signatures
  process/
    mod.rs            ProcessMemory trait, Region, read_u32 / read_i32 / read_f64
    fake.rs           FakeMemory (cfg(any(test, feature = "fake")))
    find.rs           finding the osu! process in /proc
    linux.rs          LinuxMemory: /proc/<pid>/maps + /proc/<pid>/mem
  scan.rs             Pattern, find_patterns
  stable/
    mod.rs
    dotnet.rs         read_pointer, read_dotnet_string
    signatures.rs     the three patterns, Slots, find_slots
    screen.rs         Screen, read_screen
    beatmap.rs        Beatmap, read_beatmap, settled_beatmap
    offsets.rs        Offsets, read_local_offset, read_global_offset
examples/
  live.rs             prints the values from a running osu!
  bench.rs            Task 10's timing
tests/
  live.rs             #[ignore]d checks against a running osu!
README.md
```

---

### Task 1: The crate, the memory interface and the fake

**Concept (explain first):** a *trait* is a promise of abilities ("anything that can read bytes at an address and list its regions"). Code written against the trait works with any type that keeps the promise: the real Linux reader, a Windows one later, or a fake that's just a `HashMap` of bytes for tests. Then little-endian again: `u32::from_le_bytes([0x78, 0x56, 0x34, 0x12]) == 0x12345678`.

**Files:**
- Create: `Cargo.toml`, `src/lib.rs`, `src/process/mod.rs`, `src/process/fake.rs`

**Interfaces:**
- Produces:
  - `pub struct Region { pub start: u64, pub end: u64, pub readable: bool }` (`end` exclusive), `#[derive(Debug, Clone, PartialEq, Eq)]`
  - `pub trait ProcessMemory { fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()>; fn regions(&self) -> io::Result<Vec<Region>>; fn is_alive(&self) -> bool; }`
  - `pub fn read_u32(memory: &impl ProcessMemory, address: u64) -> io::Result<u32>`, `read_i32 -> io::Result<i32>`, `read_f64 -> io::Result<f64>` (little-endian)
  - `pub struct FakeMemory` with `new() -> Self`, `put(&mut self, address: u64, bytes: &[u8])`, `put_u32(&mut self, address: u64, value: u32)`, `put_f64(&mut self, address: u64, value: f64)`, `set_alive(&mut self, alive: bool)`. `regions()` returns one readable region per `put`. Reading any byte never put is `io::ErrorKind::InvalidInput`. Alive by default.

- [ ] **Step 1:** `cargo init --lib --name nyosu-memory`, edition 2024, `rust-version = "1.101"`, license MIT, feature `fake = []`, dev-dependency `tempfile = "3.27"`.
- [ ] **Step 2: Write the failing tests** in `src/process/mod.rs`:

```rust
#[test]
fn read_u32_is_little_endian() {
    let mut memory = FakeMemory::new();
    memory.put(0x1000, &[0x78, 0x56, 0x34, 0x12]);
    assert_eq!(read_u32(&memory, 0x1000).unwrap(), 0x1234_5678);
}
#[test]
fn read_i32_handles_negative_numbers() { /* put_u32(0x1000, (-36i32) as u32) → read_i32 == -36 */ }
#[test]
fn read_f64_round_trips() { /* put_f64(0x2000, -12.5) → read_f64 == -12.5 */ }
#[test]
fn reading_unknown_memory_fails() { /* read_u32 at 0x9999 on an empty fake is Err */ }
```
- [ ] **Step 3:** Run `cargo test`. Expected: FAIL, the items don't exist.
- [ ] **Step 4:** Implement the trait, `Region`, the three read functions and `FakeMemory` (bytes in a `HashMap<u64, u8>`, regions in a `Vec<Region>`).
- [ ] **Step 5:** Run `cargo test`. Expected: 4 passed.
- [ ] **Step 6:** Commit: `Add the memory interface and a fake for tests`.

---

### Task 2: Finding osu! in /proc

**Concept:** on Linux every running program is a numbered folder in `/proc` (the number is its pid, the process id). `/proc/<pid>/comm` holds its name, the `VmRSS:` line in `/proc/<pid>/status` its memory use in kB, and `/proc/<pid>/cwd` is a link to the folder it runs in. Show Nyash their own osu! with `cat /proc/<pid>/comm`. The real game is the biggest `osu!.exe`, because Wine helpers can share the name.

**Files:**
- Create: `src/process/find.rs`

**Interfaces:**
- Produces:
  - `pub fn find_osu_pid() -> Option<u32>`: the biggest `osu!.exe` in `/proc`.
  - `pub fn find_osu_pid_in(install: &Path) -> Option<u32>`: the biggest whose `cwd` (canonicalized) equals `install` (canonicalized).
  - Testable cores taking the proc root: `fn osu_pids_biggest_first(proc_root: &Path) -> Vec<u32>`, `fn runs_in(proc_root: &Path, pid: u32, install: &Path) -> bool`.
  - `pub fn is_running(pid: u32) -> bool` (`/proc/<pid>` exists).

- [ ] **Step 1: Write the failing tests** with a fake proc folder made in a `tempfile::TempDir` (folders `1/`, `2/`, `3/` with `comm` and `status` files, and a `cwd` symlink):

```rust
#[test]
fn osu_pids_come_biggest_first() { /* 1: osu!.exe 10 kB, 2: osu!.exe 900000 kB, 3: firefox → [2, 1] */ }
#[test]
fn name_match_ignores_case_and_the_trailing_newline() { /* comm "OSU!.EXE\n" counts */ }
#[test]
fn non_number_folders_are_skipped() { /* a "self" folder doesn't break it */ }
#[test]
fn runs_in_compares_the_working_folder() { /* cwd symlink → install dir: true; → other dir: false */ }
```
- [ ] **Step 2:** Run `cargo test find`. Expected: FAIL.
- [ ] **Step 3:** Implement. A process that disappears mid-listing (unreadable files) is skipped, not an error.
- [ ] **Step 4:** Run `cargo test find`. Expected: 4 passed.
- [ ] **Step 5:** Commit: `Find the osu! process in /proc`.

---

### Task 3: Reading process memory by hand

**Concept:** `/proc/<pid>/maps` lists the memory regions, one line each, like `00400000-00452000 r-xp 00000000 08:02 173521 /osu!.exe`. That's start and end in hex, then permissions (`r` = readable). `/proc/<pid>/mem` is that process's memory *as a file*: read N bytes at position X and you get the bytes at address X. Explain why `read_exact_at` (read at a position, "pread") beats seek-then-read: no shared cursor to move, so `&self` is enough.

**Files:**
- Create: `src/process/linux.rs`

**Interfaces:**
- Consumes: `ProcessMemory`, `Region` (Task 1), `is_running` (Task 2).
- Produces:
  - `pub struct LinuxMemory` with `pub fn open(pid: u32) -> io::Result<Self>` (opens `/proc/<pid>/mem` read-only)
  - `impl ProcessMemory for LinuxMemory` (`read` uses `std::os::unix::fs::FileExt::read_exact_at`; `regions` reads and parses maps; `is_alive` uses `is_running`)
  - `fn parse_maps(text: &str) -> Vec<Region>`: skips lines it can't parse.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn parse_maps_reads_start_end_and_readable() {
    let text = "00400000-00452000 r-xp 00000000 08:02 173521 /osu!.exe\n\
                7f00-8000 ---p 00000000 00:00 0\n";
    assert_eq!(parse_maps(text), vec![
        Region { start: 0x40_0000, end: 0x45_2000, readable: true },
        Region { start: 0x7f00, end: 0x8000, readable: false },
    ]);
}
#[test]
fn parse_maps_skips_broken_lines() { /* "garbage\n" → empty */ }
#[test]
fn reads_bytes_from_this_test_process() {
    let data = [1u8, 2, 3, 4];
    let memory = LinuxMemory::open(std::process::id()).unwrap();
    let mut buffer = [0u8; 4];
    memory.read(data.as_ptr() as u64, &mut buffer).unwrap();
    assert_eq!(buffer, data);
}
#[test]
fn own_regions_include_a_readable_one() { /* regions() of this process is non-empty with a readable region */ }
```
- [ ] **Step 2:** Run `cargo test linux`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test linux`. Expected: 4 passed. (Reading the test's own memory is allowed without any permission.)
- [ ] **Step 5:** Commit: `Read process memory through /proc by hand`.

---

### Task 4: Signatures

**Concept:** a signature is a byte pattern with `??` for "any byte". Searching means sliding it over memory and checking each position. Memory is read in chunks (1 MiB, "mebibyte"), and a match can sit across two chunks. Draw it: chunk 1 ends with `F8 01 74`, chunk 2 starts with `04 83 65`. So each chunk overlaps the previous one by `pattern length - 1` bytes.

**Files:**
- Create: `src/scan.rs`

**Interfaces:**
- Consumes: `ProcessMemory`, `Region`.
- Produces:
  - `pub struct Pattern` with `pub fn parse(text: &str) -> Result<Pattern, PatternError>` (space-separated hex bytes or `??`; empty or non-hex is an error) and `pub fn len(&self) -> usize`
  - `pub fn find_patterns(memory: &impl ProcessMemory, patterns: &[&Pattern], max_matches: usize, below: u64) -> io::Result<Vec<Vec<u64>>>`: one pass over readable regions under `below`, one result list per pattern in the same order, each in address order and at most `max_matches` long. A region that fails to read is skipped.
  - `fn find_patterns_in_chunks(..., chunk_size: usize)`: what `find_patterns` calls with `1 << 20`, so tests can use tiny chunks.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn parse_reads_bytes_and_wildcards() { /* "F8 ?? 74" parses, len 3 */ }
#[test]
fn parse_rejects_bad_text() { /* "", "ZZ", "F" are Err */ }
#[test]
fn finds_a_pattern_with_a_wildcard() { /* memory at 0x1000: 00 F8 AA 74 → "F8 ?? 74" matches [0x1001] */ }
#[test]
fn finds_a_match_that_crosses_a_chunk_boundary() { /* chunk_size 8, match at bytes 6..10 → found */ }
#[test]
fn stops_at_max_matches() { /* 5 copies, max 2 → 2 addresses */ }
#[test]
fn ignores_regions_above_the_limit() { /* match at 0x1_0000_0000, below = 1 << 32 → none */ }
#[test]
fn searches_several_patterns_in_one_pass() { /* two patterns → two lists in order */ }
```
- [ ] **Step 2:** Run `cargo test scan`. Expected: FAIL.
- [ ] **Step 3:** Implement. Plain loops; no SIMD tricks yet (Task 10 measures whether it's needed).
- [ ] **Step 4:** Run `cargo test scan`. Expected: 7 passed.
- [ ] **Step 5:** Commit: `Search memory for signatures`.

---

### Task 5: Pointers, .NET strings and the error type

**Concept:** a pointer is just 4 bytes we *decide* to treat as an address (quiz #3). 0 means "nothing there yet". A .NET string is an object: at +4 its length in letters, at +8 the letters in UTF-16 (2 bytes each, so "ab" is `61 00 62 00`). A field that "holds a string" really holds a pointer to that object, which is one more hop. Then Rust errors: an `enum` of what can go wrong, so apps can `match` on it.

**Files:**
- Create: `src/error.rs`, `src/stable/mod.rs`, `src/stable/dotnet.rs`

**Interfaces:**
- Produces:
  - `pub enum Error { NotRunning, SignatureNotFound(&'static str), BadRead(&'static str), Io(io::Error) }` with `Display`, `std::error::Error` and `From<io::Error>` (hand-written, no `thiserror`).
  - `pub(crate) fn read_pointer(memory: &impl ProcessMemory, address: u64) -> Result<u64, Error>`: 0 is `BadRead("null pointer")`.
  - `pub(crate) fn read_dotnet_string(memory: &impl ProcessMemory, field: u64) -> Result<String, Error>`: hop through the field, length at `0x4 // 4`, letters at `0x8 // 8`; a length over 512 is `BadRead("string too long")`; invalid UTF-16 is `BadRead`.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn read_pointer_follows_four_bytes() { /* put_u32(0x10, 0x3000) → 0x3000 */ }
#[test]
fn a_null_pointer_is_a_bad_read() { /* put_u32(0x10, 0) → Err(BadRead(_)) */ }
#[test]
fn reads_a_dotnet_string() { /* field 0x10 → 0x500; 0x504 = 2; 0x508 = 61 00 62 00 → "ab" */ }
#[test]
fn a_string_longer_than_512_is_a_bad_read() { /* length 5_000_000 → Err(BadRead(_)), no allocation */ }
#[test]
fn an_empty_string_is_fine() { /* length 0 → "" */ }
```
- [ ] **Step 2:** Run `cargo test dotnet`. Expected: FAIL.
- [ ] **Step 3:** Implement. Check the length *before* allocating the buffer.
- [ ] **Step 4:** Run `cargo test dotnet`. Expected: 5 passed.
- [ ] **Step 5:** Commit: `Read pointers and .NET strings`.

---

### Task 6: The signatures and the screen

**Concept:** the anchor and "the address written N bytes before". At `match - 4` (screen) the code holds a fixed address, the *slot*, and the slot holds the screen number. Read the slot address once at find time; then each screen read is a single read. Go back to the `A1 78 56 34 12` example. Also why we try several matches: a short pattern can appear in unrelated code, so we keep the first that gives a sane value.

**Files:**
- Create: `src/stable/signatures.rs`, `src/stable/screen.rs`

**Interfaces:**
- Consumes: `find_patterns`, `Pattern`, `read_u32`, `Error`.
- Produces:
  - Constants: `BEATMAP_CODE = "F8 01 74 04 83 65"`, `BEATMAP_SLOT_BEFORE: u64 = 0xC // 12`; `SCREEN_CODE = "48 83 F8 04 73 1E"`, `SCREEN_SLOT_BEFORE: u64 = 0x4 // 4`; `CONFIG_CODE = "8D 45 EC 50 8B 0D ?? ?? ?? ?? 8B D7 39 09 E8 ?? ?? ?? ?? 85 C0 74 ?? 8B 4D EC"`, `CONFIG_SLOT_AFTER: u64 = 0x6 // 6`; `MAX_MATCHES: usize = 24`; `LAST_SCREEN: u32 = 30`.
  - `pub(crate) struct Slots { pub beatmap: Vec<u64>, pub screen: Option<u64>, pub config: Option<u64> }` and `impl Slots { pub fn missing(&self) -> Vec<&'static str> }`, with names `"beatmap"`, `"screen"`, `"config"`.
  - `pub(crate) fn find_slots(memory: &impl ProcessMemory) -> io::Result<Slots>`: one `find_patterns` call (`below = 1 << 32`). Beatmap: for every match, slot = `read_u32(match - 12)`; keep the slot if `read_u32(slot)` also succeeds (the slot itself is readable memory; its value may still be 0 while osu! loads), in match order. Screen: the first match whose slot holds a number `<= 30`. Config: `read_u32(first match + 6)`.
  - `pub enum Screen { SongSelect, Elsewhere }`, `pub(crate) fn read_screen(memory, slots: &Slots) -> Result<Screen, Error>`: 4, 5, 12 and 13 are `SongSelect`; no screen slot is `SignatureNotFound("screen")`.

- [ ] **Step 1: Write the failing tests** (fake memory laid out like osu!: code bytes in one region, slots and objects in another):

```rust
#[test]
fn finds_the_screen_slot_four_bytes_before_the_code() { /* code at 0x1000, 0xFFC holds 0x8000 → screen == Some(0x8000) */ }
#[test]
fn screen_skips_a_match_whose_number_is_not_a_screen() { /* first match's slot holds 9999, second's holds 5 → second */ }
#[test]
fn a_missing_signature_only_misses_itself() { /* no config code → missing() == ["config"], screen still found */ }
#[test]
fn song_select_numbers_are_song_select() { /* 4, 5, 12, 13 → SongSelect; 0, 2, 7 → Elsewhere */ }
#[test]
fn reading_the_screen_without_its_signature_names_it() { /* Err(SignatureNotFound("screen")) */ }
```
- [ ] **Step 2:** Run `cargo test stable`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test stable`. Expected: 5 passed.
- [ ] **Step 5:** Commit: `Find osu!'s signatures and read the screen`.

---

### Task 7: The beatmap

**Concept:** the full route: beatmap slot → hop → beatmap object → +108 → hop → string. Then "torn reads": osu! keeps running while we read, so a read can catch it halfway through switching maps (md5 of the new map, folder of the old one). The fix: a new beatmap only counts once two reads 40 ms apart agree.

**Files:**
- Create: `src/stable/beatmap.rs`

**Interfaces:**
- Consumes: `Slots`, `read_pointer`, `read_dotnet_string`, `Error`.
- Produces:
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Beatmap { pub md5: String, pub folder: String, pub file: String }`
  - Constants: `MD5: u64 = 0x6C // 108`, `FOLDER: u64 = 0x78 // 120`, `FILE: u64 = 0x90 // 144`, `SETTLE: Duration = 40 ms`.
  - `pub(crate) fn read_beatmap(memory, slots: &Slots) -> Result<Beatmap, Error>`: tries each beatmap slot in order and returns the first that reads; none is `SignatureNotFound("beatmap")`; all failing returns the last error.
  - `pub(crate) fn settled_beatmap(memory, slots, last: Option<&Beatmap>, pause: impl FnOnce()) -> Result<Option<Beatmap>, Error>`: same as `last` → `Some` right away; new → `pause()`, read again, equal → `Some`, different → `None`.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn reads_md5_folder_and_file() { /* full fake route → Beatmap { md5: "abc", folder: "1 A - B", file: "A - B [Hard].osu" } */ }
#[test]
fn beatmap_is_none_while_the_slot_is_null() { /* slot holds 0 → Err(BadRead(_)) from read_beatmap */ }
#[test]
fn a_known_beatmap_needs_no_second_read() { /* last == current → Some, pause not called */ }
#[test]
fn a_new_beatmap_counts_when_two_reads_agree() { /* pause called once → Some */ }
#[test]
fn a_beatmap_changing_mid_read_is_not_settled() { /* pause changes the md5 → None */ }
```
- [ ] **Step 2:** Run `cargo test beatmap`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test beatmap`. Expected: 5 passed.
- [ ] **Step 5:** Commit: `Read the picked beatmap`.

---

### Task 8: The offsets

**Concept:** objects inside objects. The local offset is one number in the beatmap object. The global offset sits in osu!'s settings, a *dictionary* (a list of key → value pairs, like a phone book) stored as a table of 16-byte entries: the key text, then a pointer to a small "bindable" object holding the value as an `f64` (8-byte floating-point number). We walk the table until the key is `"Offset"`.

**Files:**
- Create: `src/stable/offsets.rs`

**Interfaces:**
- Consumes: `Slots`, `read_pointer`, `read_dotnet_string`, `read_i32`, `read_f64`, `read_u32`, `Error`.
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq)] pub struct Offsets { pub local_ms: i32, pub global_ms: f64 }`
  - Constants: `LOCAL_OFFSET: u64 = 0x108 // 264`; `CONFIG_TABLE: u64 = 0x8 // 8`; `CONFIG_COUNT: u64 = 0x1C // 28`; `MAX_CONFIG_ENTRIES: i32 = 512`; `ENTRIES_START: u64 = 0x8 // 8`; `ENTRY_SIZE: u64 = 0x10 // 16`; `ENTRY_VALUE: u64 = 0x4 // 4`; `BINDABLE_VALUE: u64 = 0x4 // 4`; `OFFSET_KEY = "Offset"`; `MAX_OFFSET_MS: f64 = 10_000.0`.
  - `pub(crate) fn read_local_offset(memory, slots) -> Result<i32, Error>`: beatmap slot → hop → object, `read_i32(object + 0x108)`; same slot-trying rule as Task 7.
  - `pub(crate) fn read_global_offset(memory, slots) -> Result<f64, Error>`: config slot → hop → manager; table = `read_u32(manager + 0x8)`, count = `read_i32(manager + 0x1C)` (outside 0..=512 is `BadRead`); entry *i* at `table + 0x8 + i * 0x10`; key = `read_dotnet_string(entry)`; on `"Offset"`: bindable = `read_pointer(entry + 0x4)`, value = `read_f64(bindable + 0x4)`, not finite or `abs() >= 10_000` is `BadRead`. Key not found is `BadRead("no Offset setting")`. Returned as is, not rounded.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test]
fn reads_the_local_offset() { /* object + 0x108 holds -36 → -36 */ }
#[test]
fn finds_the_offset_key_among_settings() { /* entries "Volume", "Offset" → value -12.5 */ }
#[test]
fn keeps_the_global_offset_unrounded() { /* -12.5 stays -12.5 */ }
#[test]
fn an_implausible_config_size_is_a_bad_read() { /* count 9999 → BadRead */ }
#[test]
fn a_wild_offset_is_a_bad_read() { /* 50_000.0 and NaN → BadRead */ }
#[test]
fn a_missing_config_signature_names_it() { /* Slots.config None → SignatureNotFound("config") */ }
```
- [ ] **Step 2:** Run `cargo test offsets`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test offsets`. Expected: 6 passed.
- [ ] **Step 5:** Commit: `Read the local and global offsets`.

---

### Task 9: `Osu`, the API apps use

**Concept:** wrapping it all in one type that holds the state (the slots, the last settled beatmap, a counter of failed reads), and generics: `Osu<M: ProcessMemory>` works with the Linux reader in apps and the fake in tests. Also when to search again: on 20 failed reads in a row (osu! may have been loading when we searched).

**Files:**
- Create: `src/osu.rs`; Modify: `src/lib.rs`

**Interfaces:**
- Consumes: everything above.
- Produces (re-exported from `lib.rs`: `Osu`, `Screen`, `Beatmap`, `Offsets`, `Error`, `ProcessMemory`, `Region`, and `FakeMemory` under the `fake` feature):
  - `pub struct Osu<M: ProcessMemory = LinuxMemory>`
  - `impl Osu<LinuxMemory> { pub fn find() -> Result<Option<Self>, Error>; pub fn find_in(install: &Path) -> Result<Option<Self>, Error> }`: `Ok(None)` when no osu! is running.
  - `impl<M: ProcessMemory> Osu<M> { pub fn attach(memory: M) -> Result<Self, Error>; pub fn screen(&mut self) -> Result<Screen, Error>; pub fn beatmap(&mut self) -> Result<Option<Beatmap>, Error>; pub fn offsets(&mut self) -> Result<Offsets, Error>; pub fn missing_signatures(&self) -> Vec<&'static str> }`
  - Rules: every call first checks `is_alive()` (gone → `Error::NotRunning`). `beatmap()` uses `settled_beatmap` with a real 40 ms sleep. `RESCAN_AFTER_FAILURES: u32 = 20`: the 20th failed read in a row runs `find_slots` again and resets the counter; a success resets it too.

- [ ] **Step 1: Write the failing tests** (in `src/osu.rs`, against `FakeMemory`):

```rust
#[test]
fn attach_finds_the_slots_and_reads_the_screen() { /* → SongSelect */ }
#[test]
fn calls_say_not_running_once_osu_is_gone() { /* set_alive(false) → Err(NotRunning) for all three calls */ }
#[test]
fn missing_signatures_lists_only_the_broken_ones() { /* no config code → ["config"] and screen() still works */ }
#[test]
fn searches_again_after_twenty_failed_reads() { /* slot null at attach; fix memory; after 20 failures the next call succeeds */ }
```
- [ ] **Step 2:** Run `cargo test osu`. Expected: FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cargo test`. Expected: all tests pass.
- [ ] **Step 5:** Write `examples/live.rs`: finds osu! (exit with a message if not running) and prints the screen, beatmap and offsets once a second. Write `tests/live.rs` with one `#[ignore]` test: `Osu::find()` is `Some` and `screen()` is `Ok`.
- [ ] **Step 6:** **With Nyash:** they open osu! (offline is fine), run `cargo run --example live`, go to song select, pick maps, change the offset. Values match what the game shows.
- [ ] **Step 7:** Commit: `Add Osu, the API apps use, and a live example`.

---

### Task 10: The crates way, and the numbers

**Concept:** why people use `proc-maps` and `read-process-memory`: they already handle Linux, Windows and macOS, and `read-process-memory` uses `process_vm_readv` (one system call that reads straight from the other process, without going through a file). Measure instead of guessing.

**Files:**
- Create: `src/process/crates.rs` (behind a `crates` feature), `examples/bench.rs`; Modify: `Cargo.toml`, `src/process/mod.rs`

**Interfaces:**
- Produces: `pub struct CratesMemory` with `open(pid: u32) -> io::Result<Self>` and `impl ProcessMemory`.

- [ ] **Step 1:** Add optional dependencies `proc-maps = "0.6"` and `read-process-memory = "0.3"` under feature `crates`. Run the Task 3 tests against `CratesMemory` too (same assertions, reading the test's own memory). Expected: pass.
- [ ] **Step 2:** Implement `CratesMemory`.
- [ ] **Step 3:** Write `examples/bench.rs`: with osu! running, for each backend time `find_slots` (5 runs, median), 10,000 `screen()` reads (median per read), and 1,000 `beatmap()` + `offsets()` reads; print peak memory of the process (`VmHWM` from `/proc/self/status`).
- [ ] **Step 4:** **With Nyash:** run `cargo run --release --example bench --features crates` with osu! open. Show the numbers in a small table. Nyash picks which backend stays; remove the other, or keep both if they want the comparison in the repo.
- [ ] **Step 5:** Commit: `Compare /proc by hand with the crates`.

---

### Task 11: README

**Files:**
- Create: `README.md`

- [ ] **Step 1:** Write it in Nyash's voice (`nyash-voice` skill): what it is, what version 1 reads, a short example using `Osu`, the benchmark table from Task 10, that it's read-only, that it needs no special permission for stable under Wine, and what's next (gameplay values, the shared reader, Windows).
- [ ] **Step 2:** Run `cargo test && cargo clippy -- -D warnings && cargo doc --no-deps`. Expected: all clean.
- [ ] **Step 3:** Commit: `Add the README`.
