//! Reading a running program's memory. `read-process-memory` gets the bytes and `proc-maps` lists
//! the regions, and both pick the right system calls for Linux and for Windows.

use std::io;

use read_process_memory::{CopyAddress, ProcessHandle};

use super::find::is_running;
use super::{ProcessMemory, Region};

/// The memory of a running program, like osu!. We only ever read it, never write.
pub struct LiveMemory {
    pid: u32,
    handle: ProcessHandle,
}

impl LiveMemory {
    /// Opens the program with this pid for reading.
    pub fn open(pid: u32) -> io::Result<Self> {
        check_we_may_read(pid)?;
        let handle = ProcessHandle::try_from(library_pid(pid)?)?;
        Ok(Self { pid, handle })
    }
}

impl ProcessMemory for LiveMemory {
    fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
        let address = usize::try_from(address).map_err(|_| out_of_range("address"))?;
        self.handle.copy_address(address, buffer)
    }

    fn regions(&self) -> io::Result<Vec<Region>> {
        let maps = proc_maps::get_process_maps(library_pid(self.pid)?)?;
        Ok(maps
            .iter()
            .map(|map| Region {
                start: map.start() as u64,
                end: (map.start() + map.size()) as u64,
                readable: map.is_read(),
            })
            .collect())
    }

    fn is_alive(&self) -> bool {
        is_running(self.pid)
    }
}

/// Linux only says no at the first read, and the search skips reads that fail, so without this a
/// refusal would look like "couldn't find the signatures". Opening `mem` asks the same permission.
#[cfg(target_os = "linux")]
fn check_we_may_read(pid: u32) -> io::Result<()> {
    std::fs::File::open(format!("/proc/{pid}/mem"))?;
    Ok(())
}

/// Windows already says no when the program is opened.
#[cfg(windows)]
fn check_we_may_read(_pid: u32) -> io::Result<()> {
    Ok(())
}

/// The crates want the pid as the system's own number type, which differs between Linux and Windows.
fn library_pid(pid: u32) -> io::Result<read_process_memory::Pid> {
    read_process_memory::Pid::try_from(pid).map_err(|_| out_of_range("pid"))
}

fn out_of_range(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("{what} out of range"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::read_u32;

    static KNOWN_VALUE: u32 = 0x1234_5678;

    fn known_value_address() -> u64 {
        &raw const KNOWN_VALUE as u64
    }

    fn own_memory() -> LiveMemory {
        LiveMemory::open(std::process::id()).unwrap()
    }

    #[test]
    fn reads_a_number_from_its_own_memory() {
        let value = read_u32(&own_memory(), known_value_address()).unwrap();
        assert_eq!(value, KNOWN_VALUE);
    }

    // pid 1 belongs to the system, so a normal user isn't allowed to read it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_we_may_not_read_is_refused_right_away() {
        let refusal = LiveMemory::open(1).err().map(|error| error.kind());
        assert_eq!(refusal, Some(io::ErrorKind::PermissionDenied));
    }

    #[test]
    fn lists_the_region_holding_it() {
        let address = known_value_address();
        let regions = own_memory().regions().unwrap();
        assert!(
            regions.iter().any(|region| {
                region.readable && region.start <= address && address < region.end
            })
        );
    }
}
