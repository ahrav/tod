use std::fs;
use std::io::{self, Write};
use std::num::NonZeroU32;

const KINDS: [&str; 4] = ["user", "mnt", "net", "pid"];

/// The calling process's own four namespace names, one a line, in the form of `/proc/self/ns`.
pub fn own() -> io::Result<Vec<u8>> {
    let mut names = Vec::new();
    for kind in KINDS {
        let name = fs::read_link(format!("/proc/self/ns/{kind}"))?;
        writeln!(names, "{}", name.display())?;
    }
    Ok(names)
}

/// `all_differ` returns `true` where both texts hold the four names in their form and the two names of each kind
/// differ.
#[must_use]
pub fn all_differ(own: &[u8], other: &[u8]) -> bool {
    let pairs = numbers(own).zip(numbers(other));
    pairs.is_some_and(|(own, other)| own.iter().zip(other).all(|(own, other)| *own != other))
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

fn numbers(names: &[u8]) -> Option<[u64; 4]> {
    let mut lines = std::str::from_utf8(names).ok()?.split_inclusive('\n');
    let mut numbers = [0; 4];
    for (kind, number) in KINDS.iter().zip(&mut numbers) {
        let line = lines.next()?;
        let digits = line.strip_prefix(kind)?.strip_prefix(":[")?;
        let digits = digits.strip_suffix("]\n")?;
        *number = digits.parse().ok()?;
        // `parse` also reads `+1` and `01` as 1.
        if digits != number.to_string() {
            return None;
        }
    }
    lines.next().is_none().then_some(numbers)
}
