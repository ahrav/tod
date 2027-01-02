use std::fs;
use std::io::{self, ErrorKind, Write};
use std::num::NonZeroU32;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const KINDS: [&str; 4] = ["user", "mnt", "net", "pid"];

/// The calling process's own four namespace names in the form of `/proc/self/ns`, one a line. Behind them stand
/// `root:[<device>:<inode>]` of its own `/`, `keys:absent` where no call on keys exists, and `run:bare` where its
/// `/run` is `bare`.
#[cfg(feature = "host-os")]
pub fn own() -> io::Result<Vec<u8>> {
    let (keys, run) = (tod_host_os::keys::absent(), bare("/run".as_ref()));
    over(figures("/".as_ref())?, keys, run)
}

/// `bare` returns `true` where `run` lists and holds no name but `user`, which `ProtectHome=tmpfs` makes below `/run`.
#[must_use]
pub fn bare(run: &Path) -> bool {
    let user = |held: io::Result<fs::DirEntry>| held.is_ok_and(|held| held.file_name() == "user");
    fs::read_dir(run).is_ok_and(|mut held| held.all(user))
}

/// The lines that `own` gives in a unit on `root` whose filter and covers hold. `expected` fails where `root` is the
/// caller's own `/`.
pub fn expected(root: &Path) -> io::Result<Vec<u8>> {
    let found = figures(root)?;
    if found == figures("/".as_ref())? {
        return Err(ErrorKind::InvalidInput.into());
    }
    over(found, true, true)
}

fn figures(dir: &Path) -> io::Result<[u64; 2]> {
    fs::metadata(dir).map(|found| [found.dev(), found.ino()])
}

fn over([device, inode]: [u64; 2], absent: bool, bare: bool) -> io::Result<Vec<u8>> {
    let mut names = Vec::new();
    for kind in KINDS {
        let name = fs::read_link(format!("/proc/self/ns/{kind}"))?;
        writeln!(names, "{}", name.display())?;
    }
    writeln!(names, "root:[{device}:{inode}]")?;
    writeln!(names, "keys:{}", if absent { "absent" } else { "open" })?;
    writeln!(names, "run:{}", if bare { "bare" } else { "held" })?;
    Ok(names)
}

/// `admits` returns `true` where both texts hold the four names in their form, the two names of each kind differ and the
/// lines behind them are one text.
#[must_use]
pub fn admits(expected: &[u8], link: &[u8]) -> bool {
    let pairs = read(expected).zip(read(link));
    pairs.is_some_and(|((own, wanted), (link, found))| {
        wanted == found && own.iter().zip(link).all(|(own, link)| *own != link)
    })
}

/// In `/proc/self/status` the `NStgid` line holds the reader's process id in each process namespace from that of the
/// procfs down to the reader's own, so one value means that the procfs belongs to the reader's own namespace.
#[must_use]
pub fn own_table(status: &str) -> bool {
    let line = status.lines().find_map(|line| line.strip_prefix("NStgid:"));
    let mut ids = line.unwrap_or_default().split_whitespace();
    let first = ids.next().map(str::parse::<NonZeroU32>);
    matches!(first, Some(Ok(_))) && ids.next().is_none()
}

/// `no_capability` returns `true` when the `CapPrm` and `CapEff` fields in `/proc/self/status` each contain one
/// hexadecimal number and both numbers are zero.
#[must_use]
pub fn no_capability(status: &str) -> bool {
    ["CapPrm:", "CapEff:"].iter().all(|name| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        let mut sets = line.unwrap_or_default().split_whitespace();
        let zero = |set: &str| set.bytes().all(|digit| digit == b'0');
        sets.next().is_some_and(zero) && sets.next().is_none()
    })
}

fn read(names: &[u8]) -> Option<([u64; 4], &str)> {
    let mut rest = std::str::from_utf8(names).ok()?;
    let mut numbers = [0; 4];
    for (kind, number) in KINDS.iter().zip(&mut numbers) {
        let (line, behind) = rest.split_once('\n')?;
        rest = behind;
        let digits = line.strip_prefix(kind)?.strip_prefix(":[")?;
        let digits = digits.strip_suffix(']')?;
        *number = digits.parse().ok()?;
        // `parse` also reads `+1` and `01` as 1.
        if digits != number.to_string() {
            return None;
        }
    }
    Some((numbers, rest))
}
