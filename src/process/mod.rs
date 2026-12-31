//! How the rest of the crate talks to another program's memory.

#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod find;
pub mod linux;

use std::io;

/// One stretch of addresses the program has mapped, from `start` up to (not including) `end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// The first address in the region.
    pub start: u64,
    /// The first address past the region.
    pub end: u64,
    /// Whether we're allowed to read it (the `r` in `/proc/<pid>/maps`).
    pub readable: bool,
}

/// Anything that can read another program's memory.
pub trait ProcessMemory {
    /// Fills `buffer` with the bytes starting at `address`. Fails if any of them can't be read.
    fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()>;

    /// Lists the program's memory regions.
    fn regions(&self) -> io::Result<Vec<Region>>;

    /// Whether the program is still running.
    fn is_alive(&self) -> bool;
}

/// Reads 4 bytes as an unsigned number, smallest byte first (little-endian).
pub fn read_u32(memory: &impl ProcessMemory, address: u64) -> io::Result<u32> {
    let mut bytes = [0u8; 4];
    memory.read(address, &mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

/// Reads 4 bytes as a number that can be negative.
pub fn read_i32(memory: &impl ProcessMemory, address: u64) -> io::Result<i32> {
    let mut bytes = [0u8; 4];
    memory.read(address, &mut bytes)?;
    Ok(i32::from_le_bytes(bytes))
}

/// Reads 8 bytes as a floating-point number.
pub fn read_f64(memory: &impl ProcessMemory, address: u64) -> io::Result<f64> {
    let mut bytes = [0u8; 8];
    memory.read(address, &mut bytes)?;
    Ok(f64::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::fake::FakeMemory;

    #[test]
    fn read_u32_is_little_endian() {
        let mut memory = FakeMemory::new();
        memory.put(0x1000, &[0x78, 0x56, 0x34, 0x12]);
        assert_eq!(read_u32(&memory, 0x1000).unwrap(), 0x1234_5678);
    }

    #[test]
    fn read_i32_handles_negative_numbers() {
        let mut memory = FakeMemory::new();
        memory.put_u32(0x1000, (-36i32) as u32);
        assert_eq!(read_i32(&memory, 0x1000).unwrap(), -36);
    }

    #[test]
    fn read_f64_round_trips() {
        let mut memory = FakeMemory::new();
        memory.put_f64(0x2000, -12.5);
        assert_eq!(read_f64(&memory, 0x2000).unwrap(), -12.5);
    }

    #[test]
    fn reading_unknown_memory_fails() {
        let memory = FakeMemory::new();
        assert!(read_u32(&memory, 0x9999).is_err());
    }
}
