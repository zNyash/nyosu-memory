//! Reads values from a running osu! stable: the screen, the picked beatmap and the offsets.

#![warn(missing_docs)]

mod error;
mod osu;
mod process;
mod scan;
mod stable;

pub use error::Error;
pub use osu::Osu;
pub use process::linux::LinuxMemory;
pub use process::{ProcessMemory, Region};
pub use stable::beatmap::Beatmap;
pub use stable::offsets::Offsets;
pub use stable::screen::Screen;

#[cfg(feature = "fake")]
pub use process::fake::FakeMemory;
