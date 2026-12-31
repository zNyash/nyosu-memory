//! Reading a running program's memory. `read-process-memory` gets the bytes and `proc-maps` lists
//! the regions, and both pick the right system calls for Linux and for Windows.

use std::io;

use read_process_memory::{CopyAddress, Pid, ProcessHandle};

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
        let system_pid = to_system_pid(pid)?;
        let handle = ProcessHandle::try_from(system_pid)?;
        Ok(Self { pid, handle })
    }
}

impl ProcessMemory for LiveMemory {
    fn read(&self, address: u64, buffer: &mut [u8]) -> io::Result<()> {
        let address = usize::try_from(address).map_err(|_| out_of_range("address"))?;
        self.handle.copy_address(address, buffer)
    }

    fn regions(&self) -> io::Result<Vec<Region>> {
        let maps = proc_maps::get_process_maps(to_system_pid(self.pid)?)?;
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

/// Asks Linux for permission now, by opening the program's memory file and closing it again.
/// Without this we'd only get the "no" while searching, and the search skips whatever it can't read,
/// so you'd see "signatures not found" instead of "access denied".
#[cfg(target_os = "linux")]
fn check_we_may_read(pid: u32) -> io::Result<()> {
    std::fs::File::open(format!("/proc/{pid}/mem"))?;
    Ok(())
}

/// Nothing to check: on Windows, `ProcessHandle::try_from` already asks for permission.
#[cfg(windows)]
fn check_we_may_read(_pid: u32) -> io::Result<()> {
    Ok(())
}

/// Converts our pid to the number type the crates want: `i32` on Linux, `u32` on Windows.
fn to_system_pid(pid: u32) -> io::Result<Pid> {
    Pid::try_from(pid).map_err(|_| out_of_range("pid"))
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
