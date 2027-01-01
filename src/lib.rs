//! Reads values from a running osu! stable: the screen, the picked beatmap and the offsets.

#![warn(missing_docs)]
#![forbid(unsafe_code)]

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("nyosu-memory only works on Linux and Windows");

mod error;
mod osu;
mod process;
mod scan;
mod stable;

pub use error::Error;
pub use osu::Osu;
pub use process::live::LiveMemory;
pub use process::{ProcessMemory, Region};
pub use stable::beatmap::Beatmap;
pub use stable::beatmap_details::{BeatmapDetails, LocalOffset};
pub use stable::gameplay::Gameplay;
pub use stable::key_overlay::OverlayKey;
pub use stable::leaderboard::{Leaderboard, LeaderboardRow};
pub use stable::offsets::Offsets;
pub use stable::result_screen::ResultScreen;
pub use stable::score::{HitCounts, Mode};
pub use stable::screen::Screen;

#[cfg(feature = "fake")]
pub use process::fake::FakeMemory;
