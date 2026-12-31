<div align="center">

# nyosu-memory

My own osu! memory reader in Rust, written from scratch. It reads osu! stable on Linux (under Wine).

![License: MIT](https://img.shields.io/badge/license-MIT-blue)
![Platform: Linux](https://img.shields.io/badge/platform-Linux-lightgrey)

</div>

## What it reads

- **The screen you're on.** Every osu! screen has a name (`SongSelect`, `Playing`, `Results`...), and `is_song_select()` tells you if a map is being picked or shown there.
- **The picked beatmap:** its md5, its folder and its .osu file. It's `None` while the map is changing, or before you picked any.
- **The offsets:** local (ms, an `i32`) and global (ms, an `f64`, because that's how osu! stores it).

When osu! updates and a signature breaks, `missing_signatures()` tells you which one, and the rest keeps working.

## Using it

```rust
use nyosu_memory::Osu;

fn main() -> Result<(), nyosu_memory::Error> {
    let Some(mut osu) = Osu::find()? else {
        println!("osu! isn't open");
        return Ok(());
    };

    println!("screen: {:?}", osu.screen()?);
    if let Some(beatmap) = osu.beatmap()? {
        println!("beatmap: {}", beatmap.file);
    }
    let offsets = osu.offsets()?;
    println!("offsets: local {} ms, global {} ms", offsets.local_ms, offsets.global_ms);
    Ok(())
}
```

Want to see it on your own osu!? Open it and run `cargo run --release --example live`. It prints what osu! shows once a second.

## It only reads

It never writes to osu! and never attaches a debugger. It just reads `/proc/<pid>/mem`. So for osu! stable under Wine it needs no special permission: no sudo, no setcap, it works as your own user. That's because Wine lets any of your own processes read osu!'s memory, so this won't work the same on native programs.

## Numbers

Measured on 2026-12-31 on my machine, with osu! open (`cargo run --release --example bench`):

| What | Time |
|---|---|
| Attach (median of 5) | 1,203 ms |
| `screen()` | 1.47 µs per read |
| `beatmap()` + `offsets()` | 240 µs per read |
| Peak memory | ~3.9 MB |

Attach was 8,771 ms before, then I made the scanner jump straight to each signature's first byte instead of checking every byte. For comparison, tosu 4.27 found its patterns in about 1,129 ms on the same osu!, but it searches 15 signatures and this one searches 3.

I also tried a version with the `proc-maps` and `read-process-memory` crates against my hand-written `/proc` reader. They tied, so the hand-written one stayed.

## What's next

These are plans, not done yet:

- Gameplay values.
- A shared reader program, so several apps use one reader instead of each one scanning on its own. It'd stream to apps through small wrappers, for Rust and TypeScript.
- Windows, with a hand-written `windows.rs` beside `linux.rs`.

## License

MIT.
