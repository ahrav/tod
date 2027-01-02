//! `Identity` pairs a process id with the process's start time to detect reuse of the id.

use std::fs;

/// `started` is field 22 of `/proc/<pid>/stat`: the process's start in clock ticks since the system's boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Identity {
    pid: u32,
    started: u64,
}

impl Identity {
    /// `of` identifies the process holding `pid` at lookup, including an exited process awaiting collection.
    #[track_caller]
    pub fn of(pid: u32) -> Self {
        let started = start_time(pid);
        let started = started.unwrap_or_else(|| panic!("a process stands under the id {pid}"));
        Self { pid, started }
    }

    pub fn at(pid: u32, started: u64) -> Self {
        Self { pid, started }
    }

    pub fn pid(self) -> u32 {
        self.pid
    }

    pub fn started(self) -> u64 {
        self.started
    }

    /// `gone` returns `true` once the process is collected: its id is free, or names a process of another start
    /// time.
    pub fn gone(self) -> bool {
        start_time(self.pid) != Some(self.started)
    }
}

/// `start_time` returns `None` if reading `/proc/<pid>/stat` fails with `ENOENT` or `ESRCH`; other read errors
/// cause a panic.
pub fn start_time(pid: u32) -> Option<u64> {
    let stat = match fs::read(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat,
        Err(error) if matches!(error.raw_os_error(), Some(2 | 3)) => return None,
        Err(error) => panic!("/proc/{pid}/stat reads: {error}"),
    };
    let close = stat.iter().rposition(|byte| *byte == b')');
    let close = close.expect("a stat line names its command in parentheses");
    let started = std::str::from_utf8(&stat[close + 1..])
        .ok()
        .and_then(|fields| fields.split_ascii_whitespace().nth(19))
        .and_then(|field| field.parse().ok());
    Some(started.expect("a stat line holds its start time as field 22"))
}
