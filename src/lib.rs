//! Reads values from a running osu! stable: the screen, the picked beatmap and the offsets.

pub mod error;
mod osu;
pub mod process;
pub mod scan;
mod stable;

pub use error::Error;
pub use osu::Osu;
pub use process::{ProcessMemory, Region};
pub use stable::beatmap::Beatmap;
pub use stable::offsets::Offsets;
pub use stable::screen::Screen;

#[cfg(feature = "fake")]
pub use process::fake::FakeMemory;
