//! A descriptor with close-on-exec clear stays open across exec, so a child started from this process holds it.
//! The host lists descriptors in `/proc/thread-self/fd` and reads their flags from `/proc/thread-self/fdinfo`.
//! Before each submit, the host must close or set close-on-exec on every inheritable descriptor above 2.

use std::fmt;

/// The kernel prints `flags` in `/proc/thread-self/fdinfo/<fd>` in octal. This mask selects `O_CLOEXEC`.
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

/// `settled` makes at most this many fdinfo record reads for one listed number.
#[cfg(target_os = "linux")]
const READS: usize = 64;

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

/// Refuses the lowest descriptor returned by `inherited`.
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

/// Lists descriptor numbers above 2 whose fdinfo flags lack `O_CLOEXEC`, in ascending order.
///
/// # Errors
///
/// `Refusal::Unreadable` stands for a table that could not be listed, an architecture whose close-on-exec bit
/// this module lacks, a listed descriptor whose flags could not be read, or a flags line that did not parse.
#[cfg(target_os = "linux")]
pub fn inherited() -> Result<Vec<u32>, Refusal> {
    let mask = CLOSE_ON_EXEC.ok_or(Refusal::Unreadable)?;
    let entries = std::fs::read_dir("/proc/thread-self/fd").map_err(|_| Refusal::Unreadable)?;
    let names = entries.map(|entry| entry.map(|entry| entry.file_name()));
    let fds = listed_fds(names)?;
    let mut open = Vec::new();
    for fd in fds.into_iter().filter(|fd| *fd > 2) {
        let info = || head(&format!("/proc/thread-self/fdinfo/{fd}"));
        let listed = || std::fs::symlink_metadata(format!("/proc/thread-self/fd/{fd}")).map(|_| ());
        if settled(info, listed, mask)? == Some(true) {
            open.try_reserve(1).map_err(|_| Refusal::Unreadable)?;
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
    // A line cut at the head's end holds no whole value, so only complete lines count.
    let flags = info
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| line.ends_with(b"\n"))
        .find_map(|line| line.strip_prefix(b"flags:"))
        .and_then(|flags| std::str::from_utf8(flags).ok())
        .and_then(|flags| u32::from_str_radix(flags.trim(), 8).ok())
        .ok_or(Refusal::Unreadable)?;
    Ok(Some(flags & mask == 0))
}

#[cfg(target_os = "linux")]
fn settled(
    mut info: impl FnMut() -> std::io::Result<Vec<u8>>,
    mut listed: impl FnMut() -> std::io::Result<()>,
    mask: u32,
) -> Result<Option<bool>, Refusal> {
    for _ in 0..READS {
        let mut stood = false;
        match judged(info(), || listed().inspect(|()| stood = true), mask) {
            Err(Refusal::Unreadable) if stood => {}
            answer => return answer,
        }
    }
    Err(Refusal::Unreadable)
}

/// The listed descriptor numbers in ascending order.
#[cfg(target_os = "linux")]
fn listed_fds(
    names: impl Iterator<Item = std::io::Result<std::ffi::OsString>>,
) -> Result<Vec<u32>, Refusal> {
    let mut fds = Vec::new();
    for name in names {
        let name = name.map_err(|_| Refusal::Unreadable)?;
        let fd = name.to_str().and_then(|name| name.parse::<u32>().ok());
        fds.try_reserve(1).map_err(|_| Refusal::Unreadable)?;
        fds.push(fd.ok_or(Refusal::Unreadable)?);
    }
    if fds.is_empty() {
        return Err(Refusal::Unreadable);
    }
    fds.sort_unstable();
    Ok(fds)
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

    use super::{Refusal, judged, listed_fds, settled};

    const MASK: u32 = 0o2_000_000;
    const CLEAR: &[u8] = b"pos:\t0\nflags:\t0100002\nmnt_id:\t1\n";
    const SET: &[u8] = b"pos:\t0\nflags:\t02100002\nmnt_id:\t1\n";

    fn gone() -> std::io::Result<()> {
        Err(Error::from(ErrorKind::NotFound))
    }

    fn missing() -> std::io::Result<Vec<u8>> {
        Err(Error::from(ErrorKind::NotFound))
    }

    fn scripted(
        records: impl IntoIterator<Item = std::io::Result<Vec<u8>>>,
        entries: impl IntoIterator<Item = std::io::Result<()>>,
    ) -> (Result<Option<bool>, Refusal>, usize, usize) {
        let (mut records, mut entries) = (records.into_iter(), entries.into_iter());
        let (mut record_reads, mut entry_reads) = (0, 0);
        let answer = settled(
            || {
                record_reads += 1;
                records.next().expect("the script holds this record read")
            },
            || {
                entry_reads += 1;
                entries.next().expect("the script holds this entry read")
            },
            MASK,
        );
        (answer, record_reads, entry_reads)
    }

    #[test]
    fn a_number_that_changed_hands_is_judged_by_the_record_that_reads_next() {
        let once = scripted([missing(), Ok(CLEAR.to_vec())], [Ok(())]);
        assert_eq!(once, (Ok(Some(true)), 2, 1));
        let twice = scripted([missing(), missing(), Ok(SET.to_vec())], [Ok(()), Ok(())]);
        assert_eq!(twice, (Ok(Some(false)), 3, 2));
        let closed = scripted([missing(), missing()], [Ok(()), gone()]);
        assert_eq!(closed, (Ok(None), 2, 2));
    }

    #[test]
    fn a_number_that_changes_hands_at_every_read_refuses_at_the_bound() {
        let stands = || std::iter::repeat_with(|| Ok(()));
        let never = scripted(std::iter::repeat_with(missing).take(64), stands().take(64));
        assert_eq!(never, (Err(Refusal::Unreadable), 64, 64));
        let last = std::iter::repeat_with(missing)
            .take(63)
            .chain([Ok(CLEAR.to_vec())]);
        assert_eq!(scripted(last, stands()), (Ok(Some(true)), 64, 63));
        let set = std::iter::repeat_with(missing)
            .take(63)
            .chain([Ok(SET.to_vec())]);
        assert_eq!(scripted(set, stands()), (Ok(Some(false)), 64, 63));
        let denied = std::iter::repeat_with(missing)
            .take(63)
            .chain([Err(Error::from(ErrorKind::PermissionDenied))]);
        assert_eq!(
            scripted(denied, stands()),
            (Err(Refusal::Unreadable), 64, 63)
        );
        let closed = scripted(
            std::iter::repeat_with(missing).take(64),
            stands().take(63).chain([gone()]),
        );
        assert_eq!(closed, (Ok(None), 64, 64));
    }

    #[test]
    fn a_read_that_fails_another_way_refuses_as_unreadable_and_ends_the_reads() {
        let denied = || Error::from(ErrorKind::PermissionDenied);
        let none = b"pos:\t0\nmnt_id:\t1\n".to_vec();
        let record = scripted([Err(denied())], []);
        assert_eq!(record, (Err(Refusal::Unreadable), 1, 0));
        let entry = scripted([missing()], [Err(denied())]);
        assert_eq!(entry, (Err(Refusal::Unreadable), 1, 1));
        let lineless = scripted([missing(), Ok(none)], [Ok(())]);
        assert_eq!(lineless, (Err(Refusal::Unreadable), 2, 1));
        let later_record = scripted([missing(), Err(denied())], [Ok(())]);
        assert_eq!(later_record, (Err(Refusal::Unreadable), 2, 1));
        let later_entry = scripted([missing(), missing()], [Ok(()), Err(denied())]);
        assert_eq!(later_entry, (Err(Refusal::Unreadable), 2, 2));
    }

    #[test]
    fn a_record_that_reads_at_the_first_read_takes_one_round() {
        let clear = scripted([Ok(CLEAR.to_vec())], []);
        assert_eq!(clear, (Ok(Some(true)), 1, 0));
        let set = scripted([Ok(SET.to_vec())], []);
        assert_eq!(set, (Ok(Some(false)), 1, 0));
        let closed = scripted([missing()], [gone()]);
        assert_eq!(closed, (Ok(None), 1, 1));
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
    fn a_listing_reads_in_order_and_an_empty_one_refuses() {
        let names = ["7", "0", "12"].map(|name| Ok(name.into()));
        assert_eq!(listed_fds(names.into_iter()), Ok(vec![0, 7, 12]));
        assert_eq!(listed_fds(std::iter::empty()), Err(Refusal::Unreadable));
        let odd = [Ok("fd".into())];
        assert_eq!(listed_fds(odd.into_iter()), Err(Refusal::Unreadable));
    }

    #[test]
    fn a_listing_with_a_failed_item_among_its_names_refuses() {
        let denied = Err(Error::from(ErrorKind::PermissionDenied));
        let names = [Ok("3".into()), denied, Ok("5".into())];
        assert_eq!(listed_fds(names.into_iter()), Err(Refusal::Unreadable));
    }

    #[test]
    fn a_tail_that_is_not_text_leaves_the_flags_line_to_judge() {
        let mut set = b"pos:\t0\nflags:\t02100002\n".to_vec();
        set.extend([0xff, 0xfe, b'\n', 0xe2, 0x82]);
        assert_eq!(judged(Ok(set), gone, MASK), Ok(Some(false)));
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

    #[test]
    fn a_complete_flags_line_whose_value_is_no_octal_number_refuses() {
        let invalid = b"pos:\t0\nflags:\t02100008\nmnt_id:\t1\n".to_vec();
        assert_eq!(judged(Ok(invalid), gone, MASK), Err(Refusal::Unreadable));
    }

    #[test]
    fn a_refusal_names_its_descriptor() {
        assert_eq!(
            Refusal::Inherited(7).to_string(),
            "descriptor 7 is open with close-on-exec clear, and a child would hold it"
        );
        assert_eq!(
            Refusal::Unreadable.to_string(),
            "the descriptor table could not be read"
        );
    }
}
