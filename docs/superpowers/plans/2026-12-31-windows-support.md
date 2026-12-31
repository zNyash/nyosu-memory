# Windows support and a faster signature search: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** nyosu-memory works the same on Linux and Windows, and attaches faster than it does today.

**Architecture:** Finding osu! and reading its memory move to the crates osu-toolbox uses, behind the `ProcessMemory` trait that's already there. The osu! logic in `stable/` barely changes. `scan.rs` stays ours and gets faster.

**Tech Stack:** Rust 1.101, edition 2024, `sysinfo` 0.40.5 (`default-features = false, features = ["system"]`), `proc-maps` 0.6, `read-process-memory` 0.3, `memchr` 2.8, `tempfile` (tests).

**Spec:** `docs/superpowers/specs/2026-12-31-windows-support-design.md`

## Global Constraints

- Linux and Windows only. No macOS, no lazer.
- No `unsafe` in this repo: `#![forbid(unsafe_code)]` in `lib.rs`.
- Read-only: never write to osu!, never attach a debugger.
- Readable at a glance: names say what things do, small functions, plain `if`s. Load `rust-best-practices` first.
- Test-first. Tests never touch the real osu! or `~/Games/osu!`. The benchmark may read a running osu!.
- Every task ends with all of these clean: `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --all-features`, and `cargo check --target x86_64-pc-windows-gnu --all-targets` (this machine can check Windows code but not link it).
- **Don't touch `README.md` at all** (Nyash, 2026-12-31). It gets updated once every planned change is done.
- Work on branch `windows-support`. No `Co-Authored-By` lines. Never push.

## Review Focus

1. **Lazer open beside stable on Windows:** stable must win even if lazer uses more memory. Pinned in Task 1 (`skips_the_bigger_osu_when_it_is_lazer`).
2. **osu! closes between two reads:** apps get `NotRunning`, not a raw system error. Pinned in Task 2 (`calls_say_not_running_once_osu_is_gone`).
3. **osu! runs as admin and the app doesn't:** `AccessDenied`, not "osu! isn't open". Pinned in Task 2 (`a_refused_read_is_access_denied`).
4. **The first match for a signature is junk:** the search goes on to the real one. Pinned in Task 3 (`keeps_searching_past_a_match_that_is_not_the_one`).
5. **osu! still loading, or no map picked:** no match can prove itself, so every candidate is kept, as today. Pinned in Task 3 (`keeps_every_beatmap_slot_while_no_map_is_picked`).

## File Structure

```
Cargo.toml               the four crates
src/lib.rs               forbid unsafe, LiveMemory instead of LinuxMemory, compile_error! on other systems
src/error.rs             + AccessDenied
src/osu.rs               the "still open?" check moves after a failed read
src/scan.rs              faster search
src/process/find.rs      rewritten on sysinfo
src/process/live.rs      new: LiveMemory
src/process/linux.rs     deleted
src/process/fake.rs      a closed fake program can't be read
src/stable/signatures.rs says when a match is the right one
src/stable/beatmap.rs    + leads_to_a_beatmap
examples/live.rs         waits for Enter before closing
.github/workflows/ci.yml new
```

---

### Task 1: Find and read osu! through the crates

**Files:** Modify `Cargo.toml`, `src/lib.rs`, `src/osu.rs`, `src/process/mod.rs`. Rewrite `src/process/find.rs`. Create `src/process/live.rs`. Delete `src/process/linux.rs`.

**Interfaces:**
- Produces: `pub struct LiveMemory`, `LiveMemory::open(pid: u32) -> io::Result<Self>`, implementing `ProcessMemory`. `Osu<M: ProcessMemory = LiveMemory>`.
- Keeps: `find_osu_pid() -> Option<u32>`, `find_osu_pid_in(install: &Path) -> Option<u32>`, `is_running(pid: u32) -> bool`.

- [ ] **Step 1: Save the "before" numbers.** With osu! open, run `cargo run --release --example bench` three times and write the middle result in the ledger. If osu! isn't open, ask Nyash to open it. Don't open it yourself.

- [ ] **Step 2: Write the failing tests in `find.rs`,** against these private pieces:

```rust
struct OsuProcess { pid: u32, memory: u64, is_lazer: bool, folder: Option<PathBuf> }
fn biggest_stable(processes: Vec<OsuProcess>) -> Option<u32>
fn biggest_stable_in(processes: Vec<OsuProcess>, install: &Path) -> Option<u32>
fn is_64_bit_program(exe: &Path) -> io::Result<bool>
fn running_osus() -> Vec<OsuProcess>   // every osu!.exe, lazer included
```

| Test | Asserts |
|---|---|
| `the_biggest_osu_wins` | pid 1 with 10 bytes, pid 2 with 900 → `Some(2)` |
| `skips_the_bigger_osu_when_it_is_lazer` | pid 1 stable with 10, pid 2 lazer with 900 → `Some(1)` |
| `only_lazer_open_means_no_osu` | one lazer → `None` |
| `picks_the_osu_of_the_given_install` | two real temp folders, the smaller process in the wanted one → that pid |
| `an_osu_with_an_unknown_folder_is_not_this_install` | `folder: None` → `None` |
| `tells_64_bit_programs_apart` | temp files with `0x80` as a u32 at `0x3C` (60), `PE\0\0` at `0x80` (128), then the machine as a u16 at `0x84` (132): `0x8664` → `true`, `0x014C` → `false`; a 10-byte file → `Err` |
| `a_program_named_osu_is_listed_while_it_runs` | copy `/bin/sleep` (Linux) or `C:\Windows\System32\PING.EXE` (Windows) to `<temp>/osu!.exe`, start it with that folder as its working folder: `running_osus()` has its pid, with `folder` resolving to `<temp>`, and `is_running(pid)` is true. Kill it and wait: within 5 s `is_running(pid)` is false |

  Copy the spawn helpers from osu-toolbox's `crates/osu-memory/src/process.rs` tests (retry while the file is busy, `ping -n 30 127.0.0.1`). Look for the pid in the list, never call `find_osu_pid()`: Nyash's real osu! may be open. On Windows `PING.EXE` is 64-bit, so it counts as lazer, which is why the test checks the unfiltered list.

- [ ] **Step 3: Write the failing tests in `live.rs`,** on both systems, with no `cfg`: `reads_a_number_from_its_own_memory` (a `static` u32 `0x1234_5678`, read through `read_u32` at its address) and `lists_the_region_holding_it` (a readable region contains that address). This is the memory test Windows never had in toolbox.

- [ ] **Step 4: Run `cargo test`.** Expected: it fails to compile because the new pieces don't exist.

- [ ] **Step 5: Implement `find.rs`.** List processes with `ProcessRefreshKind::nothing().with_memory().without_tasks()` (without that last one Linux takes 36 ms, not 10). Name match ignores case. Then refresh only the osu! pids to get `cwd` (Linux) or `exe` (Windows). `folder` is `cwd` on Linux and the exe's parent on Windows, compared after `fs::canonicalize` on both sides. `is_lazer` is always `false` on Linux; on Windows it's `is_64_bit_program(exe).unwrap_or(false)`.

- [ ] **Step 6: Implement `live.rs`:** bytes through `read_process_memory::CopyAddress`, regions through `proc_maps::get_process_maps`, `is_alive` through `is_running`. Swap it in for `LinuxMemory` in `osu.rs` and `lib.rs`, delete `linux.rs`, add `#![forbid(unsafe_code)]`, and a `compile_error!("nyosu-memory only works on Linux and Windows")` for other systems. Reword the `Region::readable` doc, which mentions `/proc`.

- [ ] **Step 7: Run the four checks from Global Constraints.** Expected: all clean.

- [ ] **Step 8: Commit:** `Find and read osu! through sysinfo, proc-maps and read-process-memory`

---

### Task 2: Check that osu! is open only when a read fails

**Files:** Modify `src/osu.rs`, `src/error.rs`, `src/process/fake.rs`.

**Interfaces:**
- Produces: `Error::AccessDenied`. `From<io::Error>` turns `io::ErrorKind::PermissionDenied` into it, and everything else into `Error::Io` as today.

- [ ] **Step 1: Write the failing tests.**

| Test | Where | Asserts |
|---|---|---|
| `a_refused_read_is_access_denied` | `error.rs` | `Error::from(io::Error::from(io::ErrorKind::PermissionDenied))` is `AccessDenied` |
| `other_io_errors_stay_io` | `error.rs` | the same with `InvalidInput` is `Io` |
| `a_closed_program_cannot_be_read` | `fake.rs` | `put_u32`, then `set_alive(false)`: `read_u32` fails |
| `a_good_read_does_not_check_if_osu_is_open` | `osu.rs` | a test memory wrapping `FakeMemory` that counts `is_alive` calls in a `Cell<u32>`: after `attach`, ten good `screen()` calls add 0 |

  `calls_say_not_running_once_osu_is_gone` stays as it is and must still pass.

- [ ] **Step 2: Run `cargo test`.** Expected: `AccessDenied` doesn't exist yet; once it does, the other new tests fail.

- [ ] **Step 3: Implement.** `Osu::read` reads first. On an error it asks `is_alive()`: closed gives `Error::NotRunning` and counts no failure; open counts the failure as today. `attach` keeps its check at the start. `AccessDenied` displays as: `the system won't let us read osu!, is it running as admin?`

- [ ] **Step 4: Run the four checks.** Expected: all clean.

- [ ] **Step 5: Bench with osu! open.** Expected: no read more than 10% slower than Step 1 of Task 1. If one is, stop and show Nyash.

- [ ] **Step 6: Commit:** `Check that osu! is open only after a failed read`

---

### Task 3: A faster signature search

**Files:** Modify `src/scan.rs`, `src/stable/signatures.rs`, `src/stable/beatmap.rs`.

**Interfaces:**
- Produces, in `scan.rs`:

```rust
/// One signature to look for, and how to tell that a match is the right one.
pub struct Search<'a> {
    pub pattern: &'a Pattern,
    /// Gets a match's address. `true` stops looking for this pattern.
    pub is_the_one: &'a dyn Fn(u64) -> bool,
}
pub fn find_patterns(memory: &impl ProcessMemory, searches: &[Search], max_matches: usize, below_address: u64) -> io::Result<Vec<Vec<u64>>>
```

- Produces, in `beatmap.rs`: `pub(crate) fn leads_to_a_beatmap(memory: &impl ProcessMemory, slot: u64) -> bool`, true only when a whole map reads fine (an empty object is `false`).

Bench after each change (three runs, middle one), and write every number in the ledger. A change that doesn't make attach faster gets reverted. `finds_the_same_matches_as_checking_every_byte` has to pass after every one.

- [ ] **Step 1: One buffer for all regions** instead of a new one in each `search_region`. Test, bench, commit: `Reuse one buffer for the whole search`

- [ ] **Step 2: `memchr`** instead of `.iter().position(...)` in `find_in_chunk`. Test, bench, commit: `Jump between candidates with memchr`

- [ ] **Step 3: Write the failing test for the longest run:** `longest_fixed_run` on `"8B ?? 8B D7 39 ?? E8"` gives `Some((2, vec![0x8B, 0xD7, 0x39]))` (where it starts, its bytes), and `None` for `"?? ??"`. On a tie the first run wins.

- [ ] **Step 4: Search for that run with `memchr::memmem::Finder`,** built once per pattern per search, not once per chunk. After a hit, go on from the next byte, because matches can overlap. It replaces `first_fixed_byte` and its two tests. Test, bench, commit: `Search for each signature's longest fixed run`

- [ ] **Step 5: Write the failing early stop tests.**

| Test | Where | Asserts |
|---|---|---|
| `stops_a_pattern_at_the_one` | `scan.rs` | three matches, `is_the_one` true for the second → the first two addresses only |
| `keeps_searching_past_a_match_that_is_not_the_one` | `scan.rs` | two matches in two regions, `is_the_one` true only for the second → both |
| `stops_reading_once_every_pattern_is_done` | `scan.rs` | a memory that counts reads: the one is in the first of two regions → the second is never read |
| `keeps_every_beatmap_slot_while_no_map_is_picked` | `signatures.rs` | two beatmap codes whose slots hold 0 → both slots kept |
| `stops_at_the_slot_with_a_real_beatmap` | `signatures.rs` | the first of two beatmap codes leads to a whole map → only its slot |

- [ ] **Step 6: Implement the early stop.** Screen: the slot holds a number up to `MAX_SCREEN_NUMBER`. Beatmap: `leads_to_a_beatmap`. Config: the first match, because that's the only one `config_slot` uses. The limit of 24 stays. Existing scanner tests pass an `is_the_one` that always says `false`. Test, bench, commit: `Stop searching once a signature leads to a real value`

- [ ] **Step 7: Run the four checks, then compare with the "before" numbers.** Expected: attach clearly under them, and no read more than 10% slower. If not, stop and show Nyash.

---

### Task 4: CI and the file for the friend

**Files:** Create `.github/workflows/ci.yml`. Modify `examples/live.rs`.

- [ ] **Step 1: Make `live.rs` work with a double click.** When it can't go on (osu! isn't open, or attaching failed), it prints why, then `Press Enter to close.`, and waits for a line. Check it with osu! closed: `echo | cargo run --example live` prints both and exits.

- [ ] **Step 2: Write `ci.yml`.**
  - Runs on `pull_request` (ignoring `**.md`, `docs/**`, `branding/**`) and `workflow_dispatch`. `permissions: contents: read`. A new push cancels the older run. `timeout-minutes: 10`.
  - Job `check` on `windows-latest` and `ubuntu-24.04`: checkout, `rustup update stable --no-self-update && rustup default stable`, `cargo fmt --check` (Linux only), then `cargo clippy --all-targets --all-features --locked -- -D warnings` and `cargo test --all-features --locked`. No cache step: saving it took 65 s of toolbox's Windows job, and this crate has few packages.
  - Job `live-exe`, only on `workflow_dispatch`, on `windows-latest`: `cargo build --release --example live --locked` with `RUSTFLAGS: -C target-feature=+crt-static` (so the friend doesn't need Microsoft's C++ runtime installed), then upload `target/release/examples/live.exe`.

- [ ] **Step 3: Run the four checks and commit:** `Add CI for Linux and Windows`

- [ ] **Step 4: Stop.** Nyash reviews, then opens the PR. The Windows tests run there for the first time, so expect to fix something. After the merge, Nyash starts the workflow by hand on GitHub, downloads `live.exe` and sends it to the friend.
