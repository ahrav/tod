//! A descriptor with close-on-exec clear stays open across exec, so a child started from this process holds it.
//! `check` reads the process's own descriptor table once and refuses where a descriptor above 2 has
//! close-on-exec clear, and `child_runner`, under the feature `runner-child`, builds the child-process runner
//! behind that check. On Linux, `check` reads the table from `/proc/self/fd` and each descriptor's flags from
//! `/proc/self/fdinfo`, on the architectures whose close-on-exec bit this module knows; on every other target
//! `check` answers `Refusal::Unreadable`.

use std::fmt;

/// The close-on-exec bit of the `flags` line in `/proc/self/fdinfo/<fd>`, which the kernel prints in octal. The
/// bit is the architecture's `O_CLOEXEC`.
#[cfg(all(
    target_os = "linux",
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "arm",
        target_arch = "aarch64",
        target_arch = "riscv32",
        target_arch = "riscv64",
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64",
        target_arch = "mips",
        target_arch = "mips64"
    )
))]
const CLOSE_ON_EXEC: Option<u32> = Some(0o2_000_000);
#[cfg(all(
    target_os = "linux",
    any(target_arch = "sparc", target_arch = "sparc64")
))]
const CLOSE_ON_EXEC: Option<u32> = Some(0o20_000_000);
#[cfg(all(
    target_os = "linux",
    not(any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "arm",
        target_arch = "aarch64",
        target_arch = "riscv32",
        target_arch = "riscv64",
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64",
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "sparc",
        target_arch = "sparc64"
    ))
))]
const CLOSE_ON_EXEC: Option<u32> = None;

/// `inherited` reads at most this many bytes of each fdinfo record. The kernel prints the `pos` and `flags`
/// lines first, so they stand inside this head whatever lines of the descriptor's own type follow them.
#[cfg(target_os = "linux")]
const INFO_HEAD: u64 = 4096;

/// The reason `check` refused; `child_runner` returns it before it constructs the runner.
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

impl std::error::Error for Refusal {}

/// `check` reads the descriptor table once, at this construction. Before each submit, the host must close any
/// descriptor it opened after `check` with close-on-exec clear.
///
/// # Errors
///
/// `child_runner` propagates a `Refusal` from `check` before constructing the runner.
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

/// Each open descriptor above 2 whose close-on-exec bit is clear, in ascending order. `inherited` passes over a
/// descriptor whose fdinfo record and whose entry of `/proc/self/fd` are both gone by the read of its flags.
///
/// # Errors
///
/// `Refusal::Unreadable` stands for a table that could not be listed, an architecture whose close-on-exec bit
/// this module lacks, a listed descriptor whose flags could not be read, or a flags line that did not parse.
#[cfg(target_os = "linux")]
pub fn inherited() -> Result<Vec<u32>, Refusal> {
    let mask = CLOSE_ON_EXEC.ok_or(Refusal::Unreadable)?;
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
        let info = head(&format!("/proc/self/fdinfo/{fd}"));
        let listed = || std::fs::symlink_metadata(format!("/proc/self/fd/{fd}")).map(|_| ());
        if judged(info, listed, mask)? == Some(true) {
            open.push(fd);
        }
    }
    Ok(open)
}

/// The first `INFO_HEAD` bytes of the file at `path`.
#[cfg(target_os = "linux")]
fn head(path: &str) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(INFO_HEAD)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Judges one descriptor from the head of its fdinfo record: `Some(true)` where close-on-exec is clear,
/// `Some(false)` where it is set, and `None` where the record is gone and `listed` finds the descriptor's entry
/// gone too, so the descriptor closed. A record that is gone while `listed` finds the entry, or answers
/// anything else, refuses. `listed` reads the entry without following its link and opens no descriptor.
#[cfg(target_os = "linux")]
fn judged(
    info: std::io::Result<Vec<u8>>,
    listed: impl FnOnce() -> std::io::Result<()>,
    mask: u32,
) -> Result<Option<bool>, Refusal> {
    let gone = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
    let info = match info {
        Ok(info) => info,
        Err(error) if gone(&error) => {
            return match listed() {
                Err(error) if gone(&error) => Ok(None),
                _ => Err(Refusal::Unreadable),
            };
        }
        Err(_) => return Err(Refusal::Unreadable),
    };
    let text = std::str::from_utf8(&info).map_err(|_| Refusal::Unreadable)?;
    // A line cut at the head's end holds no whole value, so only complete lines count.
    let flags = text
        .split_inclusive('\n')
        .filter(|line| line.ends_with('\n'))
        .find_map(|line| line.strip_prefix("flags:"))
        .and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok())
        .ok_or(Refusal::Unreadable)?;
    Ok(Some(flags & mask == 0))
}

/// A target without the Linux process filesystem has no table that `inherited` reads.
///
/// # Errors
///
/// `Refusal::Unreadable` on every such target.
#[cfg(not(target_os = "linux"))]
pub const fn inherited() -> Result<Vec<u32>, Refusal> {
    Err(Refusal::Unreadable)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::io::{Error, ErrorKind};

    use super::{Refusal, judged};

    const MASK: u32 = 0o2_000_000;

    fn gone() -> std::io::Result<()> {
        Err(Error::from(ErrorKind::NotFound))
    }

    #[test]
    fn a_record_judges_its_flags_line() {
        let set = b"pos:\t0\nflags:\t02100002\nmnt_id:\t1\n".to_vec();
        let clear = b"pos:\t0\nflags:\t0100002\nmnt_id:\t1\n".to_vec();
        assert_eq!(judged(Ok(set), gone, MASK), Ok(Some(false)));
        assert_eq!(judged(Ok(clear), gone, MASK), Ok(Some(true)));
    }

    #[test]
    fn a_missing_record_passes_only_where_the_entry_is_gone_too() {
        let missing = || Err(Error::from(ErrorKind::NotFound));
        assert_eq!(judged(missing(), gone, MASK), Ok(None));
        assert_eq!(judged(missing(), || Ok(()), MASK), Err(Refusal::Unreadable));
        let denied = || Err(Error::from(ErrorKind::PermissionDenied));
        assert_eq!(judged(missing(), denied, MASK), Err(Refusal::Unreadable));
    }

    #[test]
    fn a_cut_or_absent_flags_line_refuses() {
        let cut = b"pos:\t0\nflags:\t0210".to_vec();
        let none = b"pos:\t0\nmnt_id:\t1\n".to_vec();
        let unread = Err(Error::from(ErrorKind::PermissionDenied));
        assert_eq!(judged(Ok(cut), gone, MASK), Err(Refusal::Unreadable));
        assert_eq!(judged(Ok(none), gone, MASK), Err(Refusal::Unreadable));
        assert_eq!(judged(unread, gone, MASK), Err(Refusal::Unreadable));
    }
}
