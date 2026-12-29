//! A pretend program's memory for tests: only the bytes you put in exist.

use std::collections::HashMap;
use std::io;

use super::{ProcessMemory, Region};

/// Memory made of the bytes a test puts in, one region per `put`.
pub struct FakeMemory {
    bytes: HashMap<u64, u8>,
    regions: Vec<Region>,
    alive: bool,
}

impl FakeMemory {
    /// Empty memory that says the program is running.
    pub fn new() -> Self {
        Self {
            bytes: HashMap::new(),
            regions: Vec::new(),
            alive: true,
        }
    }

    /// Writes `bytes` starting at `address`, as one readable region.
    pub fn put(&mut self, address: u64, bytes: &[u8]) {
        for (index, byte) in bytes.iter().enumerate() {
            self.bytes.insert(address + index as u64, *byte);
        }
        self.regions.push(Region {
            start: address,
            end: address + bytes.len() as u64,
            readable: true,
        });
    }

    /// Writes a 4-byte number, smallest byte first.
    pub fn put_u32(&mut self, address: u64, value: u32) {
        self.put(address, &value.to_le_bytes());
    }

    /// Writes an 8-byte floating-point number, smallest byte first.
    pub fn put_f64(&mut self, address: u64, value: f64) {
        self.put(address, &value.to_le_bytes());
    }

    /// Pretends the program started or quit.
    pub fn set_alive(&mut self, alive: bool) {
        self.alive = alive;
    }
}

impl Default for FakeMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessMemory for FakeMemory {
    fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
        for (index, slot) in buffer.iter_mut().enumerate() {
            let byte_address = address + index as u64;
            let Some(byte) = self.bytes.get(&byte_address) else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("nothing was put at {byte_address:#x}"),
                ));
            };
            *slot = *byte;
        }
        Ok(())
    }

    fn regions(&self) -> io::Result<Vec<Region>> {
        Ok(self.regions.clone())
    }

    fn is_alive(&self) -> bool {
        self.alive
    }
}
