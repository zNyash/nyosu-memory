//! Reads values from a running osu! stable: the screen, the picked beatmap and the offsets.

pub mod error;
pub mod process;
pub mod scan;
// Nothing outside tests uses these yet, `Osu` does in Task 9. Remove this line then.
#[cfg_attr(not(test), expect(dead_code, reason = "used by Osu from Task 9 on"))]
mod stable;

pub use error::Error;
pub use process::{ProcessMemory, Region};
pub use stable::screen::Screen;
