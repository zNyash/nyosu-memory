//! Finding the osu! process. On Linux (Wine) and on Windows it's the same Windows program,
//! `osu!.exe`, so the same rule picks it on both.

use std::fs;
#[cfg(any(windows, test))]
use std::io;
#[cfg(any(windows, test))]
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const OSU_NAME: &str = "osu!.exe";

/// What we need to know about one running `osu!.exe` to pick the right one.
struct OsuProcess {
    pid: u32,
    /// Bytes of memory in use.
    memory: u64,
    /// lazer is also called `osu!.exe` on Windows, but it's a different game.
    is_lazer: bool,
    /// The folder of the install it runs from, if the system told us.
    folder: Option<PathBuf>,
}

/// The pid (process id) of the running osu!, if there is one.
///
/// Wine's helper programs can share the name, so the one using the most memory wins.
pub fn find_osu_pid() -> Option<u32> {
    biggest_stable(running_osus())
}

/// Like `find_osu_pid`, but only an osu! running from the `install` folder.
pub fn find_osu_pid_in(install: &Path) -> Option<u32> {
    biggest_stable_in(running_osus(), install)
}

/// Whether a program with this pid is still running.
pub fn is_running(pid: u32) -> bool {
    let Ok(mut system) = System::new() else {
        return false;
    };
    let pid = Pid::from_u32(pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    system.process(pid).is_some()
}

fn biggest_stable(processes: Vec<OsuProcess>) -> Option<u32> {
    processes
        .into_iter()
        .filter(|process| !process.is_lazer)
        .max_by_key(|process| process.memory)
        .map(|process| process.pid)
}

fn biggest_stable_in(processes: Vec<OsuProcess>, install: &Path) -> Option<u32> {
    let install = fs::canonicalize(install).ok()?;
    let from_this_install = processes
        .into_iter()
        .filter(|process| runs_from(process, &install))
        .collect();
    biggest_stable(from_this_install)
}

/// Whether the process's folder is `install` (already resolved), after resolving links.
fn runs_from(process: &OsuProcess, install: &Path) -> bool {
    let Some(folder) = &process.folder else {
        return false;
    };
    let Ok(folder) = fs::canonicalize(folder) else {
        return false;
    };
    folder == install
}

/// Every running `osu!.exe`, lazer included.
fn running_osus() -> Vec<OsuProcess> {
    let Ok(mut system) = System::new() else {
        return Vec::new();
    };
    // Without `without_tasks` Linux also lists every thread, which takes 36 ms instead of 10.
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_memory().without_tasks(),
    );
    let osu_pids: Vec<Pid> = system
        .processes()
        .values()
        .filter(|process| is_named_osu(process))
        .map(Process::pid)
        .collect();
    // Folders are only asked for osu! itself, so we don't pay for them on every program.
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&osu_pids),
        true,
        ProcessRefreshKind::nothing()
            .with_cwd(UpdateKind::Always)
            .with_exe(UpdateKind::Always)
            .without_tasks(),
    );
    osu_pids
        .iter()
        .filter_map(|&pid| system.process(pid))
        .map(describe_osu)
        .collect()
}

fn is_named_osu(process: &Process) -> bool {
    process.name().eq_ignore_ascii_case(OSU_NAME)
}

fn describe_osu(process: &Process) -> OsuProcess {
    OsuProcess {
        pid: process.pid().as_u32(),
        memory: process.memory(),
        is_lazer: is_lazer(process),
        folder: install_folder(process),
    }
}

/// Under Wine the program is Wine's own, so the folder osu! runs in is what tells installs apart.
#[cfg(target_os = "linux")]
fn install_folder(process: &Process) -> Option<PathBuf> {
    process.cwd().map(Path::to_path_buf)
}

#[cfg(windows)]
fn install_folder(process: &Process) -> Option<PathBuf> {
    process.exe()?.parent().map(Path::to_path_buf)
}

/// lazer doesn't run under Wine.
#[cfg(target_os = "linux")]
fn is_lazer(_process: &Process) -> bool {
    false
}

/// stable is 32-bit and lazer is 64-bit. If we can't tell, we keep it in the list.
#[cfg(windows)]
fn is_lazer(process: &Process) -> bool {
    let Some(exe) = process.exe() else {
        return false;
    };
    is_64_bit_program(exe).unwrap_or(false)
}

/// Reads what machine a `.exe` is for, from the start of the file:
/// the 4 bytes at 0x3C say where `PE\0\0` is, and the 2 bytes after that are the machine.
#[cfg(any(windows, test))]
fn is_64_bit_program(exe: &Path) -> io::Result<bool> {
    const PE_HEADER_POSITION_AT: u64 = 0x3C;
    const X86_64_MACHINE: u16 = 0x8664;

    let mut file = fs::File::open(exe)?;
    let mut position = [0u8; 4];
    file.seek(SeekFrom::Start(PE_HEADER_POSITION_AT))?;
    file.read_exact(&mut position)?;

    let mut header = [0u8; 6];
    file.seek(SeekFrom::Start(u64::from(u32::from_le_bytes(position))))?;
    file.read_exact(&mut header)?;
    let [b'P', b'E', 0, 0, low, high] = header else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a Windows program",
        ));
    };
    Ok(u16::from_le_bytes([low, high]) == X86_64_MACHINE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::process::{Child, Command};
    use std::thread;
    use std::time::Duration;
    use tempfile::TempDir;

    fn stable(pid: u32, memory: u64, folder: Option<&Path>) -> OsuProcess {
        OsuProcess {
            pid,
            memory,
            is_lazer: false,
            folder: folder.map(Path::to_path_buf),
        }
    }

    fn lazer(pid: u32, memory: u64) -> OsuProcess {
        OsuProcess {
            is_lazer: true,
            ..stable(pid, memory, None)
        }
    }

    #[test]
    fn the_biggest_osu_wins() {
        let processes = vec![stable(1, 10, None), stable(2, 900, None)];
        assert_eq!(biggest_stable(processes), Some(2));
    }

    #[test]
    fn skips_the_bigger_osu_when_it_is_lazer() {
        let processes = vec![stable(1, 10, None), lazer(2, 900)];
        assert_eq!(biggest_stable(processes), Some(1));
    }

    #[test]
    fn only_lazer_open_means_no_osu() {
        assert_eq!(biggest_stable(vec![lazer(1, 10)]), None);
    }

    #[test]
    fn picks_the_osu_of_the_given_install() {
        let wanted = TempDir::new().unwrap();
        let other = TempDir::new().unwrap();
        let processes = vec![
            stable(1, 900, Some(other.path())),
            stable(2, 10, Some(wanted.path())),
        ];
        assert_eq!(biggest_stable_in(processes, wanted.path()), Some(2));
    }

    #[test]
    fn an_osu_with_an_unknown_folder_is_not_this_install() {
        let install = TempDir::new().unwrap();
        let processes = vec![stable(1, 10, None)];
        assert_eq!(biggest_stable_in(processes, install.path()), None);
    }

    /// Just enough of a `.exe` to say what machine it's for.
    fn put_exe(folder: &Path, name: &str, machine: u16) -> PathBuf {
        let mut bytes = vec![0u8; 0x86];
        bytes[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        let exe = folder.join(name);
        fs::write(&exe, bytes).unwrap();
        exe
    }

    #[test]
    fn tells_64_bit_programs_apart() {
        let folder = TempDir::new().unwrap();
        let x64 = put_exe(folder.path(), "x64.exe", 0x8664);
        let x86 = put_exe(folder.path(), "x86.exe", 0x014C);
        let too_short = folder.path().join("short.exe");
        fs::write(&too_short, [0u8; 10]).unwrap();

        assert!(is_64_bit_program(&x64).unwrap());
        assert!(!is_64_bit_program(&x86).unwrap());
        assert!(is_64_bit_program(&too_short).is_err());
    }

    #[cfg(target_os = "linux")]
    const SLEEP_EXE: &str = "/bin/sleep";
    #[cfg(target_os = "linux")]
    const SLEEP_ARGS: [&str; 1] = ["30"];
    #[cfg(windows)]
    const SLEEP_EXE: &str = r"C:\Windows\System32\PING.EXE";
    #[cfg(windows)]
    const SLEEP_ARGS: [&str; 3] = ["-n", "30", "127.0.0.1"];

    /// How often to start a program again when it is "busy": the file was just written, and another
    /// thread starting a program at that moment can hold a copy of the open file for a short while.
    const SPAWN_ATTEMPTS: u32 = 20;
    /// How many times to look for a program that has ended, 50 ms apart (5 seconds).
    const GONE_CHECKS: u32 = 100;

    fn spawn_retrying_when_busy(command: &mut Command) -> Child {
        for _ in 1..SPAWN_ATTEMPTS {
            match command.spawn() {
                Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy => {
                    thread::sleep(Duration::from_millis(25));
                }
                other => return other.unwrap(),
            }
        }
        command.spawn().unwrap()
    }

    /// A copy of a long-running program under the name `osu!.exe`, running from `folder`.
    fn spawn_fake_osu(folder: &Path) -> Child {
        let fake_osu = folder.join(OSU_NAME);
        fs::copy(SLEEP_EXE, &fake_osu).unwrap();
        spawn_retrying_when_busy(Command::new(&fake_osu).args(SLEEP_ARGS).current_dir(folder))
    }

    /// Windows can still list a program for a moment after it ended.
    fn wait_until_gone(pid: u32) -> bool {
        for _ in 0..GONE_CHECKS {
            if !is_running(pid) {
                return true;
            }
            thread::sleep(Duration::from_millis(50));
        }
        false
    }

    // Only ever looks for our own child's pid: the real osu! may be open while the tests run.
    #[test]
    fn a_program_named_osu_is_listed_while_it_runs() {
        let folder = TempDir::new().unwrap();
        let mut child = spawn_fake_osu(folder.path());
        let pid = child.id();

        let listed = running_osus().into_iter().find(|osu| osu.pid == pid);
        let running = is_running(pid);
        child.kill().unwrap();
        child.wait().unwrap();

        let listed_folder = listed.expect("our osu!.exe is listed").folder.unwrap();
        assert_eq!(
            fs::canonicalize(listed_folder).unwrap(),
            fs::canonicalize(folder.path()).unwrap()
        );
        assert!(running);
        assert!(wait_until_gone(pid));
    }
}
