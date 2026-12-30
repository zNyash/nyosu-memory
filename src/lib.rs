//! Reads values from a running osu! stable: the screen, the picked beatmap and the offsets.

pub mod error;
pub mod process;
pub mod scan;
// Nothing outside tests uses these yet, Task 6 does. Remove this line then.
#[cfg_attr(not(test), expect(dead_code, reason = "used from Task 6 on"))]
mod stable;

pub use error::Error;
pub use process::{ProcessMemory, Region};
