//! Reading another program's memory on Linux, by hand, through two files in `/proc/<pid>/`.
//!
//! ```text
//! /proc/<pid>/maps   which addresses exist, one region per line
//! /proc/<pid>/mem    the whole memory as a file: position X in the file = address X
//! ```

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::FileExt;

use super::find::is_running;
use super::{ProcessMemory, Region};

/// osu!'s memory, opened through `/proc`.
pub struct LinuxMemory {
    pid: u32,
    mem: File,
}

impl LinuxMemory {
    /// Opens `/proc/<pid>/mem` read-only. Read-only for real: we never write to osu!.
    pub fn open(pid: u32) -> io::Result<Self> {
        let mem = File::open(format!("/proc/{pid}/mem"))?;
        Ok(Self { pid, mem })
    }
}

impl ProcessMemory for LinuxMemory {
    fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
        // read_exact_at = "read at this spot" in one go. No cursor to move first,
        // so we don't need `&mut self` and nothing can mess up the position between two reads.
        self.mem.read_exact_at(buffer, address)
    }

    fn regions(&self) -> io::Result<Vec<Region>> {
        let maps = fs::read_to_string(format!("/proc/{}/maps", self.pid))?;
        Ok(parse_maps(&maps))
    }

    fn is_alive(&self) -> bool {
        is_running(self.pid)
    }
}

/// Turns the maps text into regions. Lines that don't look right just get skipped.
fn parse_maps(text: &str) -> Vec<Region> {
    text.lines().filter_map(parse_maps_line).collect()
}

/// One line looks like `00400000-00452000 r-xp 00000000 08:02 173521 /osu!.exe`.
/// We only care about the first two words: start-end (in hex) and the permissions (`r` = readable).
fn parse_maps_line(line: &str) -> Option<Region> {
    let mut words = line.split_whitespace();
    let range = words.next()?;
    let permissions = words.next()?;
    let (start, end) = range.split_once('-')?;
    Some(Region {
        start: u64::from_str_radix(start, 16).ok()?,
        end: u64::from_str_radix(end, 16).ok()?,
        readable: permissions.starts_with('r'),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_maps_reads_start_end_and_readable() {
        let text = "00400000-00452000 r-xp 00000000 08:02 173521 /osu!.exe\n\
                    7f00-8000 ---p 00000000 00:00 0\n";
        assert_eq!(
            parse_maps(text),
            vec![
                Region {
                    start: 0x40_0000,
                    end: 0x45_2000,
                    readable: true
                },
                Region {
                    start: 0x7f00,
                    end: 0x8000,
                    readable: false
                },
            ]
        );
    }

    #[test]
    fn parse_maps_skips_broken_lines() {
        assert_eq!(parse_maps("garbage\n"), Vec::new());
    }

    #[test]
    fn reads_bytes_from_this_test_process() {
        let data = [1u8, 2, 3, 4];
        let memory = LinuxMemory::open(std::process::id()).unwrap();
        let mut buffer = [0u8; 4];

        memory.read(data.as_ptr() as u64, &mut buffer).unwrap();

        assert_eq!(buffer, data);
    }

    #[test]
    fn own_regions_include_a_readable_one() {
        let memory = LinuxMemory::open(std::process::id()).unwrap();
        let regions = memory.regions().unwrap();
        assert!(regions.iter().any(|region| region.readable));
    }
}
