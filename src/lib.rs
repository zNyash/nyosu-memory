//! Reads values from a running osu! stable: the screen, the picked beatmap and the offsets.

pub mod process;
pub mod scan;

pub use process::{ProcessMemory, Region};
