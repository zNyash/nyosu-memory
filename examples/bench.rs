//! Times the reader on a running osu!.
//! Run it with osu! open: `cargo run --release --example bench`.

use std::time::{Duration, Instant};

use nyosu_memory::Osu;
use nyosu_memory::process::find::find_osu_pid;
use nyosu_memory::process::linux::LinuxMemory;

const ATTACH_RUNS: usize = 5;
const SCREEN_READS: usize = 10_000;
const BEATMAP_AND_OFFSETS_READS: usize = 1_000;

fn main() {
    let Some(pid) = find_osu_pid() else {
        eprintln!("osu! isn't running. Open it and try again.");
        return;
    };

    let mut attach_times = Vec::new();
    let mut osu = None;
    for _ in 0..ATTACH_RUNS {
        let memory = LinuxMemory::open(pid).expect("can't open osu!'s memory");
        let started = Instant::now();
        osu = Some(Osu::attach(memory).expect("can't attach"));
        attach_times.push(started.elapsed());
    }
    let mut osu = osu.expect("ATTACH_RUNS is above 0");

    let screen_time = time_each(SCREEN_READS, || {
        let _ = osu.screen();
    });
    let _ = osu.beatmap(); // the first read of a map waits 40 ms to double check it, so do it before timing
    let beatmap_and_offsets_time = time_each(BEATMAP_AND_OFFSETS_READS, || {
        let _ = osu.beatmap();
        let _ = osu.offsets();
    });

    println!("attach (median of {ATTACH_RUNS}):          {} ms", median(&mut attach_times).as_millis());
    println!("screen() per read:              {:.2} µs", micros(screen_time));
    println!("beatmap() + offsets() per read: {:.2} µs", micros(beatmap_and_offsets_time));
    println!("peak memory:                    {}", peak_memory());
}

/// Runs `work` `times` times and gives the median time of one run.
fn time_each(times: usize, mut work: impl FnMut()) -> Duration {
    let mut durations: Vec<Duration> = (0..times)
        .map(|_| {
            let started = Instant::now();
            work();
            started.elapsed()
        })
        .collect();
    median(&mut durations)
}

fn median(durations: &mut [Duration]) -> Duration {
    durations.sort();
    durations[durations.len() / 2]
}

fn micros(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000_000.0
}

/// The most memory this process ever used, from the `VmHWM` line of `/proc/self/status`.
fn peak_memory() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))
        .map(|value| value.trim().to_string())
        .unwrap_or_else(|| "unknown".to_string())
}
