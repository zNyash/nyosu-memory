# nyosu-memory version 1: design

Status: draft for Nyash's approval (2026-12-29).

## Why

Nyash's osu! tools (osu-toolbox, osu-analyzer, offset-suggester, HoverAim) each read osu!'s memory their
own way, or lean on tosu. nyosu-memory is meant to be the one reader they all share. It is also a learning
project: Nyash writes it from scratch, piece by piece, and has to understand every line. Every plan step
explains its concept before its code, and readability beats cleverness everywhere.

## Goals (version 1)

Read from a running osu! **stable** on **Linux** (Wine), as a Rust library:

1. **Find osu!:** the real game process among everything called `osu!.exe`, optionally the one belonging
   to a given install folder.
2. **The screen:** song select (solo, multiplayer room, multiplayer song select, editor song select) or
   elsewhere.
3. **The picked beatmap** on song select: md5, folder name, `.osu` file name, once the selection settles.
4. **Offsets:** the current beatmap's local offset and the global offset from osu!'s settings.

Version 1 is done when osu-toolbox could drop its `crates/osu-memory` and use this crate instead.

## Non-goals (version 1)

- Gameplay values (clock, hits, combo, misses, mods): version 2.
- The shared background reader: version 2 (see "Later").
- Windows: version 2, but the code is shaped for it now.
- osu! lazer.
- A tosu-compatible websocket or overlays: tosu keeps doing those.
- Publishing on crates.io: only once it replaces toolbox's crate.

## Anti-goals (a failure even if it works)

- **Writing to osu!, injecting, attaching a debugger.** Read-only, like tosu.
- **Slowing osu! down.** The signature search runs once per osu! launch, never in a loop. Reads are a
  few pointer hops.
- **Code Nyash can't follow:** no `unsafe`, no macros that generate readers (rosu-memory's style), no
  copying from osu-toolbox's crate or rosu-memory. They are references for signatures, offsets and edge
  cases only.

## Constraints

- Linux, osu! stable under Wine. On Nyash's machine osu! runs inside Steam's pressure-vessel sandbox
  (started by yawl). The game is the biggest `osu!.exe` process; `srt-bwrap` and `pv-adverb` are the
  sandbox around it, and Wine helpers may also be named `osu!.exe`.
- No special permission is needed: Wine marks its processes readable by any process of the same user
  (`PR_SET_PTRACER_ANY`), even with `ptrace_scope` = 1. Verified on 2026-12-29.
- osu! stable is a 32-bit .NET program: pointers are 4 bytes, little-endian, and all its code sits below
  4 GB. Its code is generated when it runs (JIT), so signatures are searched in process memory, not in
  the `.exe` file.
- .NET strings: the field holds a pointer to a string object, which has a 4-byte length at +4 and UTF-16
  text (2 bytes per letter) from +8. A null pointer or a length above 512 letters means "not set yet" or a
  wrong address, and is a bad read, not a crash.
- Never test against Nyash's real game folder or a logged-in osu!. Tests use a fake memory and saved
  snapshots.
- Rust best practices (the `rust-best-practices` skill). Names say what things do; small functions, plain
  `if`s.

## Approaches considered

**Package layout.**
- **A. One crate, layers as folders (picked).** One `Cargo.toml`, easy to read top to bottom while
  learning. Layers are kept apart by review, not by the compiler. Becomes a workspace when the shared
  reader arrives.
- B. A workspace of 4–5 crates from day one. The compiler enforces the layers, but it's a lot of Cargo
  setup for about 1,500 lines, and learning time goes to Cargo instead of memory reading.

**How values are read.**
- **1. One plain function per value (picked).** Each function writes its pointer hops out, so the route is
  visible where you read it. Five values, so little repetition.
- 2. A table of pointer paths plus one generic walker. Adding a value is one line, but the hops are hidden
  in the walker. Revisit in version 2, when gameplay brings 20+ values.

**How apps get data.**
- **Library first (picked for version 1),** called by each app when it wants a value. A shared background
  reader built on the same library comes in version 2. Apps call the same functions either way.

## Design

### Layers

```
src/
  lib.rs            the public API apps use
  process/
    mod.rs          the ProcessMemory trait: read N bytes at an address, list memory regions
    find.rs         find the osu! process in /proc
    linux.rs        ProcessMemory for Linux
    fake.rs         ProcessMemory in memory, for tests (behind a `fake` feature, so apps can test too)
  scan.rs           signatures: parse "F8 01 74 ?? 83 65", search the regions for them
  stable/
    signatures.rs   the patterns and where each one's address sits
    screen.rs       the screen
    beatmap.rs      the picked beatmap
    offsets.rs      local and global offset
    dotnet.rs       reading a .NET string
```

Everything above `process/` only sees the `ProcessMemory` trait, so osu! logic is tested against the fake,
and Windows later is one more file beside `linux.rs`.

### Reading process memory, by hand first

Step one reads Linux process memory with the standard library only, so Nyash sees how it works:

- the process list: the numbered folders in `/proc`, with the name in `/proc/<pid>/comm` and memory use in
  `/proc/<pid>/status`;
- the regions: parsing `/proc/<pid>/maps` (start, end, permissions);
- the bytes: opening `/proc/<pid>/mem` as a file, seeking to the address and reading.

Once that works and is understood, the same trait gets a second Linux version built on the `proc-maps`
and `read-process-memory` crates (the common ones, from the rbspy profiler authors). Both are benchmarked
(time per read and for a full signature search), and one is kept. The numbers and the reason go in the
README. Which one to keep is decided then, with the numbers in hand.

### Finding osu!

The real game is the `osu!.exe` process using the most memory. To pick the one for a given install, compare
`/proc/<pid>/cwd` with the install folder (what osu-toolbox does). If osu! isn't running, the API says
so; it is not an error.

### Signatures

All from tosu (`packages/tosu/src/memory/stable.ts`), as osu-toolbox also uses them:

| What | Pattern | The address we want |
|---|---|---|
| Current beatmap | `F8 01 74 04 83 65` | written 12 bytes before the match |
| Screen | `48 83 F8 04 73 1E` | written 4 bytes before the match |
| Config (for global offset) | `8D 45 EC 50 8B 0D ?? ?? ?? ?? 8B D7 39 09 E8 ?? ?? ?? ?? 85 C0 74 ?? 8B 4D EC` | written 6 bytes in |

- A pattern can match more than once. Try up to 24 matches and keep the first that leads somewhere valid
  (a readable beatmap pointer, a screen number between 0 and 30).
- Search only readable regions below 4 GB, in one pass for all patterns, reading in large chunks so a match
  that spans two chunks isn't missed.
- The search runs once when osu! is found and again only if osu! restarts, or if reads keep failing (osu!
  may still be loading; toolbox searches again after 20 empty looks in a row).

### Values

Each value is one function that writes its route out. Offsets are written in hex like tosu, with the
decimal in a comment (`0x6C // 108`).

- **Screen:** read the 4-byte number at the screen address. 4, 5, 12 and 13 are the song selects; anything
  else is "elsewhere".
- **Beatmap:** the beatmap pointer → the beatmap object, then strings at md5 `0x6C` (108), folder
  `0x78` (120), file `0x90` (144). A new beatmap only counts once two reads 40 ms apart agree, because osu!
  can be mid-change during a read.
- **Local offset:** a 4-byte integer at `0x108` (264) in the beatmap object.
- **Null pointers:** any hop that lands on 0 is a bad read (osu! hasn't filled that object yet).
- **Global offset:** config address → config manager (two hops). Its entry table is at +8 and its entry
  count at `0x1C` (28); a count outside 0–512 is a bad read. Entries start 8 bytes into the table and are
  16 bytes each: the key string, then at +4 the setting object (a "bindable"). Find the key `"Offset"`,
  then read the 8-byte floating-point number (`f64`) at +4 in the bindable and return it as is, in
  milliseconds, not rounded: lazer's offsets have decimals, so apps get the same type for both later.
  Values that aren't finite or are outside ±10,000 ms are a bad read.

### Public API (shape, names may change in the plan)

```rust
let mut osu = Osu::find()?;            // Ok(None) when osu! isn't running
let mut osu = Osu::find_in(osu_dir)?;  // the same, for one install folder
let screen = osu.screen()?;            // Screen::MainMenu / SongSelect / Playing / ... / Unknown(n)
let beatmap = osu.beatmap()?;          // Option<Beatmap { md5, folder, file }>
let offsets = osu.offsets()?;          // Offsets { local_ms: i32, global_ms: f64 }
```

Values come out typed, never as raw numbers. If osu! closes, calls return a "not running" error, and
`Osu::find()` can be called again; the reader never panics on a bad read.

### Errors

One error type with a few cases apps can act on: osu! not running, signature not found (osu! still
loading, or an update broke it), a read failed.

Signatures are independent: each value only needs its own. If one is missing, that value's call returns
"signature not found" with the signature's name, and every other value keeps working (a broken config
signature doesn't stop the screen or the beatmap). `osu.missing_signatures()` lists the names, so an app
can show which ones broke, keep a default for those values, and the fix is easy to target. Bad reads are expected (osu! moves things around) and are
handled, never unwrapped.

### Testing

- Test-first for every piece (`superpowers:test-driven-development`).
- osu! logic runs against the fake memory: a few bytes placed at chosen addresses, shaped like the real
  game.
- Process reading is tested against a child process the test starts itself, never against osu!.
- A few tests against a live osu! exist but are `#[ignore]`d, for Nyash to run by hand with osu! open.

### Performance

Measured and reported before/after in each plan step that touches it:
- the signature search (time, memory used) on Nyash's osu! (~1 GB);
- one read of each value (time, number of syscalls);
- `/proc` by hand vs the crates.
Target: reading all four values costs well under a millisecond, and nothing runs in the background.

## Later (not version 1)

- **The shared reader (version 2):** its own installed program that reads osu! and serves every app over a
  socket. The first app that needs it starts it; it quits about 30 s after the last app leaves. Apps keep
  calling the same functions. `setcap` only matters for lazer (native, not Wine), and then the installer
  runs it.
- **Gameplay values (version 2),** and maybe the pointer-path table then.
- **Windows (version 2):** a `windows.rs` beside `linux.rs`, named pipes instead of a Unix socket for the
  shared reader.
- **A dev command to find values:** snapshot osu!'s memory, change something in game, snapshot again and
  list what changed (Cheat Engine's first step). Built for fun and to learn. Only with osu! offline.

## Left to the builder

- Exact type and function names, module-private helpers.
- The error type's exact shape.
- Chunk size for the signature search (measure).
- The README's wording (in Nyash's voice).
