# Gameplay values

Everything tosu reads about a play in osu! stable, plus what offset-suggester needs to drop its own reader.
Addresses come from tosu `1d811dd` (`packages/tosu/src/memory/stable.ts`) and offset-suggester's `src/osu/mod.rs`.

Not included: audio velocity, tourney, chat, user profile, skin, other settings (not gameplay).

`[x]` = the 4 bytes at x. Everything is 32-bit little-endian.

## Public API (methods on `Osu`, types exported from `lib.rs`)

| Method | Returns |
|---|---|
| `gameplay()` | `Result<Option<Gameplay>, Error>` |
| `hit_errors(from: usize)` | `Result<Vec<i32>, Error>`, only the errors from index `from` on |
| `key_overlay()` | `Result<Option<Vec<OverlayKey>>, Error>` |
| `leaderboard()` | `Result<Option<Leaderboard>, Error>` |
| `result_screen()` | `Result<Option<ResultScreen>, Error>` |
| `play_time_ms()` | `Result<i32, Error>`, position in the song |
| `is_watching_replay()` | `Result<bool, Error>` |
| `is_replay_ui_hidden()` | `Result<bool, Error>`, false when there's no ruleset |
| `beatmap_details()` | `Result<Option<BeatmapDetails>, Error>` |
| `local_offset()` | `Result<Option<LocalOffset>, Error>`, cheap enough for every poll |

`Ok(None)` = there's nothing there now (no play, or osu! is still setting it up). A null pointer on the way to the
ruleset, gameplay, score, HP bar, accuracy or mods object is `None`, not an error. Implausible values are `Error::BadRead`.
The docs must say gameplay values only mean something while `screen()` is `Playing`, and results on `Results`.

`Beatmap`, `Offsets`, `Screen` and the existing methods don't change: osu-toolbox uses them.

## New signatures (`signatures.rs`)

| Name | Pattern | Slot |
|---|---|---|
| `ruleset` | `7D 15 A1 ?? ?? ?? ?? 85 C0` | `[match - 0xB] + 0x4` |
| `replay` | `55 8B EC 80 3D ?? ?? ?? ?? 00 75 26 80 3D` | `[match + 0x46]` |
| `play_time` | `5E 5F 5D C3 A1 ?? ?? ?? ?? 89 ?? 04` | `[match + 0x5]` |
| `play_stats` (no new pattern: the beatmap code) | | `[match - 0x33]` |

- New ones are `Option<u64>` and take the first match, like `config`. They join `update_with`, and the first three join
  `missing()`. All searched in the same single pass.
- `play_stats` comes from the match that proves itself as the beatmap code (`is_beatmap_code`), else the first match
  where it can be read.

## Where values live

```text
ruleset  = [ruleset slot]
gameplay = [ruleset + 0x64]
score    = [gameplay + 0x38]      hp bar = [gameplay + 0x40]      accuracy object = [gameplay + 0x48]

score object (the results screen and leaderboard entries use the same kind of object):
  +0x04 i64 online id    +0x1C mods object    +0x28 player name (string)    +0x38 hit error list
  +0x54 score processor  +0x64 i32 mode       +0x68 u16 max combo           +0x78 i32 score
  +0x88 u16 100s  +0x8A u16 300s  +0x8C u16 50s  +0x8E u16 geki  +0x90 u16 katu  +0x92 u16 miss
  +0x94 u16 combo        +0xA0 u64 date (.NET DateTime)
mods         = [mods object + 0x8] ^ [mods object + 0xC]        (osu! hides them by splitting in two)
               plus ScoreV2 (1 << 29) when score processor isn't 0
score points = score + 0x78, or ruleset + 0xF8 when score processor isn't 0 (ScoreV2 or spectating)
hp bar       +0x14 f64 smooth hp, +0x1C f64 hp
accuracy     = f64 at accuracy object + 0xC   (0 to 100)
retries      = i32 at play stats slot + 0x8
hit errors   = list at [score + 0x38]: items = [list + 0x4], count = i32 [list + 0xC],
               capacity = i32 [items + 0x4], error i = i32 at items + 0x8 + i * 4
results      = score object at [ruleset + 0x38]; its score is always +0x78, even with a score processor
key overlay  = [ruleset + 0xAC]; list = [overlay + 0x10]; items = [list + 0x4]; count = i32 [list + 0xC];
               key i = [items + 0x8 + i * 4]; +0x14 i32 presses, +0x1C u8 is pressed
leaderboard  = [[ruleset + 0x78] + 0x24]; your row = [leaderboard + 0x10];
               visible = u8 at [your row + 0x24] + 0x20; rows list = [leaderboard + 0x4] (same list layout)
row          score object = [row + 0x20] (null = no row), +0x08 name (string), +0x2C i32 position,
               +0x30 i32 score, +0x40 i32 team, +0x4B u8 is passing;
               user id = i32 at [score object + 0x48] + 0x70 (0 when that pointer is null)
replay       watching = u8 at replay slot is 1;  ui hidden = u8 at ruleset + 0x1D8 isn't 0, only while watching (it's 1 in normal plays too)
play time    = i32 at play time slot

beatmap object (the same one `beatmap.rs` reads):
  +0x18 artist  +0x24 title  +0x7C creator  +0xAC difficulty  (strings; null = empty text)
  +0x2C ar  +0x30 cs  +0x34 hp  +0x38 od  (f32)   +0xC8 i32 map id  +0xCC i32 set id
  +0x6C md5   +0x108 i32 local offset
```

## Types

- `Gameplay`: `player_name: String`, `mode: Mode`, `mods: u32`, `score: i32`, `accuracy: f64`, `hp: f64`,
  `smooth_hp: f64`, `combo: u16`, `max_combo: u16`, `hits: HitCounts`, `retries: i32`, `hit_error_count: usize`.
  Method `has_failed()` = `hp <= 0.0`.
- `HitCounts` (`Copy`): `geki`, `hit_300`, `katu`, `hit_100`, `hit_50`, `miss`, all `u16`.
  `accuracy(mode, mods) -> f64`, 0 to 100, and 100 with no hits:
  - Osu: `(300s*6 + 100s*2 + 50s) / (6 * (300s+100s+50s+miss))`
  - Taiko: `(300s*2 + 100s) / (2 * (300s+100s+miss))`
  - Catch: `(300s+100s+50s) / (300s+100s+50s+katu+miss)`
  - Mania: `((geki+300s)*6 + katu*4 + 100s*2 + 50s) / (6 * all)`; with ScoreV2 the weights are
    geki 305, 300s 300, katu 200, 100s 100, 50s 50, over `305 * all`
  - Unknown mode: same as Osu
- `Mode` (`Copy`, `non_exhaustive`): `Osu` 0, `Taiko` 1, `Catch` 2, `Mania` 3, `Unknown(i32)`.
- `OverlayKey` (`Copy`): `is_pressed: bool`, `presses: i32`. osu! order: K1, K2, M1, M2 (catch: left, right, dash).
- `Leaderboard`: `is_visible: bool`, `you: Option<LeaderboardRow>`, `rows: Vec<LeaderboardRow>`.
- `LeaderboardRow`: `name`, `user_id: i32`, `position: i32`, `score: i32`, `combo`, `max_combo`, `mods: u32`,
  `hits: HitCounts` (geki and katu are 0, like tosu), `team: i32`, `is_passing: bool`.
- `ResultScreen`: `online_id: i64`, `player_name`, `mode`, `mods`, `score`, `max_combo`, `hits`,
  `played_at: Option<SystemTime>` (ticks = date & 0x3FFF_FFFF_FFFF_FFFF, 100 ns each since year 1, Unix epoch is
  621_355_968_000_000_000; `None` when before the epoch).
- `BeatmapDetails`: `md5`, `artist`, `title`, `creator`, `difficulty`, `ar`, `cs`, `hp`, `od` (`f32`), `map_id`, `set_id`.
  Read the md5 again at the end; a different one means the map is changing, so `None`. OD outside 0 to 11 or not finite
  is a `BadRead`.
- `LocalOffset`: `md5: String`, `ms: i32`. An md5 that isn't 32 letters is a `BadRead`, which makes it try the next
  beatmap slot. Same md5-twice check.

## Limits (past them it's garbage: `BadRead`)

Hit errors: count 0 to 65,535 and at most the capacity; each one within ±10,000 ms. Key overlay: 0 to 32 keys.
Leaderboard: 0 to 200 rows. `hit_errors(from)` with `from >= count`, or no play, gives an empty list.

## Speed

Every `read` is a system call (about 0.7 µs), so read an object's fields in one block (`[u8; N]`) and pick them out
with small, well-named helpers. `hit_errors` reads all the new errors in one read. Target: `gameplay()` and
`local_offset()` under 20 µs, and attach no slower than about 60 ms.

## Failure counting

`Value` in `osu.rs` gets `Gameplay` (everything behind the ruleset slot), `Replay`, `PlayTime` and `LocalOffset`.
`beatmap_details` uses `Beatmap`. A missing slot is `Error::SignatureNotFound(name)`. Missing `play_stats` counts as
the `beatmap` signature missing.

## Files

One file per area: `stable/score.rs` (score object, `HitCounts`, `Mode`, mods), `stable/gameplay.rs` (ruleset walk,
gameplay, hit errors), `stable/key_overlay.rs`, `stable/leaderboard.rs`, `stable/result_screen.rs`, `stable/replay.rs`
(replay flags and play time), `stable/beatmap_details.rs` (details and local offset). The shared .NET list reader goes
in `dotnet.rs`. Each file opens with the same kind of `text` map as `beatmap.rs` and `offsets.rs`.
