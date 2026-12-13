//! A descriptor with close-on-exec clear stays open across exec, so a child that the binary starts would hold
//! it. Before the binary builds the child-process runner, which starts its children, it reads its own descriptor
//! table and refuses where a descriptor above 2 has close-on-exec clear. On Linux the table is read from
//! `/proc/self/fd` and each descriptor's flags from `/proc/self/fdinfo`; on every other target the check passes.

use std::fmt;

/// The close-on-exec bit of the `flags` line in `/proc/self/fdinfo/<fd>`, in octal as the line prints it.
#[cfg(target_os = "linux")]
const CLOSE_ON_EXEC: u32 = 0o2_000_000;

/// Why the binary refused to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The descriptor stands open with close-on-exec clear, so a child would hold it.
    Inherited(u32),
    /// The descriptor table could not be read.
    Unreadable,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inherited(fd) => write!(
                f,
                "descriptor {fd} is open with close-on-exec clear, and a child would hold it"
            ),
            Self::Unreadable => f.write_str("the descriptor table could not be read"),
        }
    }
}

/// The binary's one way to build the child-process runner: the descriptor check, then the runner over `launch`.
///
/// # Errors
///
/// The refusal of `check`, with no runner built.
#[cfg(feature = "runner-child")]
pub fn child_runner(
    launch: tod_runner_child::Launch,
) -> Result<tod_runner_child::ChildRunner, Refusal> {
    check()?;
    Ok(tod_runner_child::ChildRunner::new(launch))
}

/// Refuses the lowest open descriptor above 2 whose close-on-exec bit is clear.
///
/// # Errors
///
/// The first refusal of `inherited`, or `Refusal::Inherited` with the lowest descriptor it lists.
pub fn check() -> Result<(), Refusal> {
    match inherited()?.first() {
        Some(&fd) => Err(Refusal::Inherited(fd)),
        None => Ok(()),
    }
}

/// Each open descriptor above 2 whose close-on-exec bit is clear, in ascending order. A descriptor that closes
/// between the listing and the read of its flags is passed over.
///
/// # Errors
///
/// `Refusal::Unreadable` stands for a table that could not be listed or a flags line that did not parse.
#[cfg(target_os = "linux")]
pub fn inherited() -> Result<Vec<u32>, Refusal> {
    let entries = std::fs::read_dir("/proc/self/fd").map_err(|_| Refusal::Unreadable)?;
    let mut fds = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| Refusal::Unreadable)?;
        let name = entry.file_name();
        let fd = name.to_str().and_then(|name| name.parse::<u32>().ok());
        fds.push(fd.ok_or(Refusal::Unreadable)?);
    }
    fds.sort_unstable();
    let mut open = Vec::new();
    for fd in fds.into_iter().filter(|fd| *fd > 2) {
        let info = match std::fs::read_to_string(format!("/proc/self/fdinfo/{fd}")) {
            Ok(info) => info,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(Refusal::Unreadable),
        };
        let flags = info
            .lines()
            .find_map(|line| line.strip_prefix("flags:"))
            .and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok())
            .ok_or(Refusal::Unreadable)?;
        if flags & CLOSE_ON_EXEC == 0 {
            open.push(fd);
        }
    }
    Ok(open)
}

/// A target with no process filesystem lists no descriptor.
///
/// # Errors
///
/// None on this target.
#[cfg(not(target_os = "linux"))]
pub const fn inherited() -> Result<Vec<u32>, Refusal> {
    Ok(Vec::new())
}
