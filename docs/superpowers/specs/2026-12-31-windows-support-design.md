# Windows support and a faster signature search: design

Status: approved by Nyash (2026-12-31).

## Why

osu-toolbox ships on Windows, so it can't switch to nyosu-memory until this crate works there too.
osu-toolbox and offset-suggester already work on both systems with the same few crates, so this does
the same. The part worth writing ourselves is the signature search, because that's what makes attaching slow.

## Goals

- `Osu::find()`, `find_in()`, `screen()`, `beatmap()` and `offsets()` work the same on Linux and Windows.
- Finding osu! and reading its memory go through the crates the other projects use.
- Attaching gets faster than today's 1,386 ms.

## Non-goals

macOS, lazer, gameplay values, the background program, and switching osu-toolbox (its own change, later).

## Approaches

- **The crates the other projects use (picked by Nyash):** `sysinfo` finds the process, `proc-maps` lists
  the regions, `read-process-memory` reads the bytes. No `unsafe` in this repo and little to maintain.
- **By hand on each system:** faster at finding osu! (2.8 ms vs about 10 ms, measured on Linux with 390
  processes), but that happens once per attach, and Windows would need `unsafe`.
- **Crates for reading, our own finder:** saves the same 7 ms and still needs `unsafe` on Windows.

## Design

```
src/
  scan.rs           ours, made faster
  process/
    mod.rs          ProcessMemory, Region, the typed reads (unchanged)
    find.rs         finds osu! with sysinfo (replaces the /proc version)
    live.rs         LiveMemory: reads osu! through the two crates (replaces linux.rs)
    fake.rs         unchanged
```

### LiveMemory

Replaces `LinuxMemory` in the public API, on both systems. That breaks the name, which is fine: the crate
isn't published and no app uses it yet.

### Finding osu!

- Same rule as today: every process named `osu!.exe`, ignoring case, and the one using the most memory wins.
  `sysinfo` also lists every thread on Linux unless told not to, so we turn that off (36 ms down to 10 ms).
- `find_in(folder)` compares the working folder on Linux, as today, and the folder `osu!.exe` is in on
  Windows. Both sides are resolved first.
- **Windows skips a 64-bit `osu!.exe`**, because that's lazer. The start of the `.exe` file says whether it's
  32 or 64-bit, so this needs no Windows calls. If the file can't be read, the process stays in the list.

### Checking that osu! is still open

Today every read checks this first. With `sysinfo` one check takes 34 µs, and a whole `screen()` takes 1.5 µs.
So the check moves to after a failed read: a good read already proves osu! is open. Apps still get
`Error::NotRunning` when it closes.

### The signature search

Three changes, each benched alone, and only the ones that help stay:

1. Jump between candidates with `memchr`, like the other projects, instead of our own loop.
2. Search for the pattern's longest run of fixed bytes with `memmem` (same crate), which already looks for the
   rarest bytes first, so there are fewer false stops.
3. Stop searching for a signature once a match leads to a valid value, instead of collecting up to 24. tosu
   also stops early, at the first match. A signature whose matches are all invalid still searches everything.

The buffer is also reused for all regions instead of being made again for each one.

### Errors

New `Error::AccessDenied`, for when the system won't let us read osu!. On Windows that usually means osu! runs
as admin and the app doesn't, and the message says so. osu-toolbox already shows this case to people.

## Testing

- Test-first. The existing scanner tests stay, plus one that checks the faster search finds the same matches
  as checking every byte.
- The rules for picking osu! run on made-up process lists. `LiveMemory` runs against the test process itself.
- **GitHub Actions** (new), on each PR: clippy with warnings as errors and the tests, on Linux and Windows, plus
  fmt on Linux. It has to stay fast: osu-toolbox's Windows job takes 5 and a half minutes, but it has 935
  packages in its lockfile and this crate has 16 plus the new ones.
- **A real Windows PC:** Nyash sends `live.exe` to a friend through Discord, before osu-toolbox switches. Not
  needed to merge. GitHub builds that file only when asked, so it doesn't slow the PRs. It has to run with a
  double click: nothing to install, and the window stays open until Enter so the friend can read an error.

## Performance

`examples/bench.rs` with osu! open, before and after each step. Finding osu! gets about 7 ms slower and the
search has to win that back with room to spare. If any read gets more than 10% slower, stop and show Nyash.

## Docs

The README stays untouched (Nyash). It gets updated once every planned change is done.

## Left to the builder

Private names and the crate versions.
