//! Finding the osu! process in `/proc`, where Linux shows every running program as a folder.
//!
//! ```text
//! /proc/8796/comm     → "osu!.exe"             its name
//! /proc/8796/status   → "VmRSS:  633948 kB"    how much memory it uses
//! /proc/8796/cwd      → ~/Games/osu!           the folder it runs in (a link)
//! ```

use std::cmp::Reverse;
use std::fs;
use std::path::Path;

const PROC: &str = "/proc";
const OSU_NAME: &str = "osu!.exe";

/// The pid (process id) of the running osu!, if there is one.
///
/// Wine's helper programs can share the name, so the one using the most memory wins.
pub fn find_osu_pid() -> Option<u32> {
    osu_pids_biggest_first(Path::new(PROC)).first().copied()
}

/// Like `find_osu_pid`, but only an osu! running from the `install` folder.
pub fn find_osu_pid_in(install: &Path) -> Option<u32> {
    let proc_root = Path::new(PROC);
    osu_pids_biggest_first(proc_root)
        .into_iter()
        .find(|pid| runs_in(proc_root, *pid, install))
}

/// Whether a program with this pid is still running.
pub fn is_running(pid: u32) -> bool {
    Path::new(PROC).join(pid.to_string()).exists()
}

/// Every process named `osu!.exe`, the one using the most memory first.
///
/// A process that quits while we look (its files vanish) is just skipped.
fn osu_pids_biggest_first(proc_root: &Path) -> Vec<u32> {
    let Ok(entries) = fs::read_dir(proc_root) else {
        return Vec::new();
    };
    let mut found: Vec<(u32, u64)> = Vec::new(); // (pid, memory in kB)
    for entry in entries.flatten() {
        let Some(pid) = pid_from_folder_name(&entry.file_name().to_string_lossy()) else {
            continue; // not a process: /proc also holds folders like "self" and "sys"
        };
        if !is_named_osu(proc_root, pid) {
            continue;
        }
        let memory_kb = memory_use_kb(proc_root, pid).unwrap_or(0);
        found.push((pid, memory_kb));
    }
    found.sort_by_key(|(_, memory_kb)| Reverse(*memory_kb)); // biggest first
    found.into_iter().map(|(pid, _)| pid).collect()
}

/// `"8796"` becomes `Some(8796)`; `"self"` becomes `None`.
fn pid_from_folder_name(name: &str) -> Option<u32> {
    name.parse().ok()
}

fn is_named_osu(proc_root: &Path, pid: u32) -> bool {
    let comm = proc_root.join(pid.to_string()).join("comm");
    match fs::read_to_string(comm) {
        Ok(name) => name.trim().eq_ignore_ascii_case(OSU_NAME),
        Err(_) => false,
    }
}

/// Reads the `VmRSS:  633948 kB` line from `/proc/<pid>/status`.
fn memory_use_kb(proc_root: &Path, pid: u32) -> Option<u64> {
    let status = fs::read_to_string(proc_root.join(pid.to_string()).join("status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.trim().trim_end_matches("kB").trim().parse().ok();
        }
    }
    None
}

/// Whether the process's working folder is `install`, after resolving links on both sides.
fn runs_in(proc_root: &Path, pid: u32, install: &Path) -> bool {
    let Ok(working_folder) = fs::canonicalize(proc_root.join(pid.to_string()).join("cwd")) else {
        return false;
    };
    let Ok(install) = fs::canonicalize(install) else {
        return false;
    };
    working_folder == install
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    /// Makes `/proc/<pid>/` with a `comm` (name) and a `status` (memory use) file.
    fn fake_process(proc_root: &Path, pid: u32, name: &str, memory_kb: u64) {
        let folder = proc_root.join(pid.to_string());
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("comm"), format!("{name}\n")).unwrap();
        fs::write(
            folder.join("status"),
            format!("Name:\t{name}\nVmRSS:\t  {memory_kb} kB\n"),
        )
        .unwrap();
    }

    #[test]
    fn osu_pids_come_biggest_first() {
        let proc_root = TempDir::new().unwrap();
        fake_process(proc_root.path(), 1, "osu!.exe", 10);
        fake_process(proc_root.path(), 2, "osu!.exe", 900_000);
        fake_process(proc_root.path(), 3, "firefox", 2_000_000);

        assert_eq!(osu_pids_biggest_first(proc_root.path()), vec![2, 1]);
    }

    #[test]
    fn name_match_ignores_case_and_the_trailing_newline() {
        let proc_root = TempDir::new().unwrap();
        fake_process(proc_root.path(), 7, "OSU!.EXE", 10);

        assert_eq!(osu_pids_biggest_first(proc_root.path()), vec![7]);
    }

    #[test]
    fn non_number_folders_are_skipped() {
        let proc_root = TempDir::new().unwrap();
        fs::create_dir(proc_root.path().join("self")).unwrap();
        fake_process(proc_root.path(), 4, "osu!.exe", 10);

        assert_eq!(osu_pids_biggest_first(proc_root.path()), vec![4]);
    }

    #[test]
    fn runs_in_compares_the_working_folder() {
        let proc_root = TempDir::new().unwrap();
        let install = TempDir::new().unwrap();
        let elsewhere = TempDir::new().unwrap();
        fake_process(proc_root.path(), 5, "osu!.exe", 10);
        symlink(install.path(), proc_root.path().join("5").join("cwd")).unwrap();

        assert!(runs_in(proc_root.path(), 5, install.path()));
        assert!(!runs_in(proc_root.path(), 5, elsewhere.path()));
    }
}
