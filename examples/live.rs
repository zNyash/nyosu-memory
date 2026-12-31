//! Prints what osu! shows, once a second. Run it with osu! open: `cargo run --release --example live`.

use std::thread;
use std::time::{Duration, Instant};

use nyosu_memory::Osu;

fn main() {
    let started = Instant::now();
    let mut osu = match Osu::find() {
        Ok(Some(osu)) => osu,
        Ok(None) => {
            eprintln!("osu! isn't running. Open it and try again.");
            return;
        }
        Err(error) => {
            eprintln!("Couldn't attach to osu!: {error}");
            return;
        }
    };
    println!(
        "Attached in {} ms. Missing signatures: {:?}",
        started.elapsed().as_millis(),
        osu.missing_signatures()
    );
    println!("Ctrl+C to stop.\n");

    loop {
        match osu.screen() {
            Ok(screen) => println!("screen:  {screen:?}"),
            Err(error) => println!("screen:  {error}"),
        }
        match osu.beatmap() {
            Ok(Some(beatmap)) => println!("beatmap: {} ({})", beatmap.file, beatmap.md5),
            Ok(None) => println!("beatmap: nothing yet (changing, or no map picked)"),
            Err(error) => println!("beatmap: {error}"),
        }
        match osu.offsets() {
            Ok(offsets) => {
                println!(
                    "offsets: local {} ms, global {} ms",
                    offsets.local_ms, offsets.global_ms
                )
            }
            Err(error) => println!("offsets: {error}"),
        }
        println!();
        thread::sleep(Duration::from_secs(1));
    }
}
