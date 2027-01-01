//! Prints what osu! shows, once a second. Run it with osu! open: `cargo run --release --example live`.

use std::io;
use std::thread;
use std::time::{Duration, Instant};

use nyosu_memory::{Osu, OverlayKey, Screen};

/// How many of the newest hit errors to print.
const NEWEST_HIT_ERRORS: usize = 5;

fn main() {
    let started = Instant::now();
    let mut osu = match Osu::find() {
        Ok(Some(osu)) => osu,
        Ok(None) => {
            wait_for_enter_after("osu! isn't running. Open it and try again.");
            return;
        }
        Err(error) => {
            wait_for_enter_after(&format!("Couldn't attach to osu!: {error}"));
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
        let screen = osu.screen();
        match &screen {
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
        print_map_details(&mut osu);
        match &screen {
            Ok(Screen::Playing) => print_play(&mut osu),
            Ok(Screen::Results) => print_results(&mut osu),
            _ => {}
        }
        println!();
        thread::sleep(Duration::from_secs(1));
    }
}

/// The picked map's details and its own offset.
fn print_map_details(osu: &mut Osu) {
    match osu.beatmap_details() {
        Ok(Some(details)) => println!(
            "details: {} - {} [{}] by {}, AR {} CS {} HP {} OD {} (map {}, set {})",
            details.artist,
            details.title,
            details.difficulty,
            details.creator,
            details.ar,
            details.cs,
            details.hp,
            details.od,
            details.map_id,
            details.set_id
        ),
        Ok(None) => println!("details: nothing yet"),
        Err(error) => println!("details: {error}"),
    }
    match osu.local_offset() {
        Ok(Some(offset)) => println!("local:   {} ms for {}", offset.ms, offset.md5),
        Ok(None) => println!("local:   nothing yet"),
        Err(error) => println!("local:   {error}"),
    }
}

/// The play on screen: its numbers, the newest hit errors, the key overlay, the replay flags and
/// the leaderboard. Only while the screen is Playing.
fn print_play(osu: &mut Osu) {
    match osu.gameplay() {
        Ok(Some(play)) => {
            println!(
                "play:    {} {:?} score {}, acc {:.2}%, combo {} (max {}), hp {:.1} (smooth {:.1}), mods {:#x}",
                play.player_name,
                play.mode,
                play.score,
                play.accuracy,
                play.combo,
                play.max_combo,
                play.hp,
                play.smooth_hp,
                play.mods
            );
            println!(
                "hits:    geki {} 300 {} katu {} 100 {} 50 {} miss {}, retries {}",
                play.hits.geki,
                play.hits.hit_300,
                play.hits.katu,
                play.hits.hit_100,
                play.hits.hit_50,
                play.hits.miss,
                play.retries
            );
            print_newest_hit_errors(osu, play.hit_error_count);
        }
        Ok(None) => println!("play:    nothing yet"),
        Err(error) => println!("play:    {error}"),
    }
    match osu.key_overlay() {
        Ok(Some(keys)) => println!("keys:    {}", describe_keys(&keys)),
        Ok(None) => println!("keys:    nothing yet"),
        Err(error) => println!("keys:    {error}"),
    }
    match osu.is_watching_replay() {
        Ok(watching) => println!(
            "replay:  watching {watching}, UI hidden {:?}",
            osu.is_replay_ui_hidden().ok()
        ),
        Err(error) => println!("replay:  {error}"),
    }
    match osu.leaderboard() {
        Ok(Some(board)) => println!(
            "board:   {} rows, visible {}, you at {:?}",
            board.rows.len(),
            board.is_visible,
            board.you.map(|row| row.position)
        ),
        Ok(None) => println!("board:   nothing yet"),
        Err(error) => println!("board:   {error}"),
    }
    match osu.play_time_ms() {
        Ok(ms) => println!("song:    {ms} ms in"),
        Err(error) => println!("song:    {error}"),
    }
}

/// The last few hit errors, in ms (negative is early).
fn print_newest_hit_errors(osu: &mut Osu, hit_error_count: usize) {
    let from = hit_error_count.saturating_sub(NEWEST_HIT_ERRORS);
    match osu.hit_errors(from) {
        Ok(errors) => {
            println!("errors:  {errors:?} (newest {NEWEST_HIT_ERRORS} of {hit_error_count})")
        }
        Err(error) => println!("errors:  {error}"),
    }
}

/// The key overlay in one line. A key that's held down has a `*` after its press count.
fn describe_keys(keys: &[OverlayKey]) -> String {
    let mut parts = Vec::new();
    for key in keys {
        let held = if key.is_pressed { "*" } else { "" };
        parts.push(format!("{}{held}", key.presses));
    }
    parts.join("  ")
}

/// The ranking of the play you just finished. Only on the Results screen.
fn print_results(osu: &mut Osu) {
    match osu.result_screen() {
        Ok(Some(result)) => println!(
            "results: {} {:?} score {}, max combo {}, mods {:#x}, 300 {} 100 {} 50 {} miss {}, played {:?}",
            result.player_name,
            result.mode,
            result.score,
            result.max_combo,
            result.mods,
            result.hits.hit_300,
            result.hits.hit_100,
            result.hits.hit_50,
            result.hits.miss,
            result.played_at
        ),
        Ok(None) => println!("results: nothing yet"),
        Err(error) => println!("results: {error}"),
    }
}

/// A double click opens a window that closes together with the program, so say why we can't go on
/// and wait until it's read.
fn wait_for_enter_after(reason: &str) {
    eprintln!("{reason}");
    eprintln!("Press Enter to close.");
    let _ = io::stdin().read_line(&mut String::new()); // nothing to do if this fails, we're closing
}
