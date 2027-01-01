//! How the rest of the crate talks to another program's memory.

#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod find;
pub mod live;

use std::io;

/// One stretch of addresses the program has mapped, from `start` up to (not including) `end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// The first address in the region.
    pub start: u64,
    /// The first address past the region.
    pub end: u64,
    /// Whether the system lets us read it.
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

/// Reads `N` bytes in one system call. Read a whole object this way, then pick its fields out with
/// the `*_at` helpers, instead of one read per field.
pub fn read_block<const N: usize>(
    memory: &impl ProcessMemory,
    address: u64,
) -> io::Result<[u8; N]> {
    let mut bytes = [0u8; N];
    memory.read(address, &mut bytes)?;
    Ok(bytes)
}

/// Copies `N` bytes out of a block read earlier, starting at `at` (the offset in the block).
fn bytes_at<const N: usize>(block: &[u8], at: u64) -> [u8; N] {
    let start = at as usize;
    let mut bytes = [0u8; N];
    bytes.copy_from_slice(&block[start..start + N]);
    bytes
}

/// The byte at `at` in a block read earlier.
pub fn u8_at(block: &[u8], at: u64) -> u8 {
    let [byte] = bytes_at(block, at);
    byte
}

/// The 2-byte unsigned number at `at` in a block.
pub fn u16_at(block: &[u8], at: u64) -> u16 {
    u16::from_le_bytes(bytes_at(block, at))
}

/// The 4-byte unsigned number at `at` in a block.
pub fn u32_at(block: &[u8], at: u64) -> u32 {
    u32::from_le_bytes(bytes_at(block, at))
}

/// The 4-byte signed number at `at` in a block.
pub fn i32_at(block: &[u8], at: u64) -> i32 {
    i32::from_le_bytes(bytes_at(block, at))
}

/// The 8-byte unsigned number at `at` in a block.
pub fn u64_at(block: &[u8], at: u64) -> u64 {
    u64::from_le_bytes(bytes_at(block, at))
}

/// The 8-byte signed number at `at` in a block.
pub fn i64_at(block: &[u8], at: u64) -> i64 {
    i64::from_le_bytes(bytes_at(block, at))
}

/// The 4-byte floating-point number at `at` in a block.
pub fn f32_at(block: &[u8], at: u64) -> f32 {
    f32::from_le_bytes(bytes_at(block, at))
}

/// The 8-byte floating-point number at `at` in a block.
pub fn f64_at(block: &[u8], at: u64) -> f64 {
    f64::from_le_bytes(bytes_at(block, at))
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

    #[test]
    fn read_block_reads_exactly_the_bytes_asked_for() {
        let mut memory = FakeMemory::new();
        memory.put(0x3000, &[1, 2, 3, 4, 5]);
        assert_eq!(read_block::<3>(&memory, 0x3001).unwrap(), [2, 3, 4]);
    }

    #[test]
    fn read_block_fails_if_any_byte_is_unreadable() {
        let mut memory = FakeMemory::new();
        memory.put(0x3000, &[1, 2]);
        assert!(read_block::<4>(&memory, 0x3000).is_err());
    }

    #[test]
    fn picks_each_number_type_out_of_a_block() {
        let mut block = [0u8; 32];
        block[0..4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        block[4..8].copy_from_slice(&(-36i32).to_le_bytes());
        block[8..16].copy_from_slice(&(-7i64).to_le_bytes());
        block[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
        block[24..28].copy_from_slice(&1.5f32.to_le_bytes());
        block[28..30].copy_from_slice(&0xABCDu16.to_le_bytes());

        assert_eq!(u8_at(&block, 0), 0x78);
        assert_eq!(u16_at(&block, 0), 0x5678);
        assert_eq!(u32_at(&block, 0), 0x1234_5678);
        assert_eq!(i32_at(&block, 4), -36);
        assert_eq!(i64_at(&block, 8), -7);
        assert_eq!(u64_at(&block, 16), u64::MAX);
        assert_eq!(f32_at(&block, 24), 1.5);
        assert_eq!(u16_at(&block, 28), 0xABCD);
    }

    #[test]
    fn picks_an_eight_byte_float_out_of_a_block() {
        let mut block = [0u8; 8];
        block.copy_from_slice(&(-12.25f64).to_le_bytes());
        assert_eq!(f64_at(&block, 0), -12.25);
    }
}
