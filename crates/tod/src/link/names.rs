use std::fs;
use std::io::{self, ErrorKind};

const KINDS: [&str; 4] = ["user", "mnt", "net", "pid"];

/// The calling process's own four namespace names, one a line, in the form of `/proc/self/ns`.
pub fn own() -> io::Result<Vec<u8>> {
    let mut names = String::new();
    for kind in KINDS {
        let name = fs::read_link(format!("/proc/self/ns/{kind}"))?.into_os_string();
        names.push_str(&name.into_string().map_err(|_| ErrorKind::InvalidData)?);
        names.push('\n');
    }
    Ok(names.into_bytes())
}

/// `all_differ` returns `true` where both texts hold the four names in their form and the two names of each kind
/// differ.
#[must_use]
pub fn all_differ(own: &[u8], other: &[u8]) -> bool {
    let pairs = numbers(own).zip(numbers(other));
    pairs.is_some_and(|(own, other)| own.iter().zip(other).all(|(own, other)| *own != other))
}

fn numbers(names: &[u8]) -> Option<[u64; 4]> {
    let mut lines = std::str::from_utf8(names).ok()?.split_inclusive('\n');
    let mut numbers = [0; 4];
    for (kind, number) in KINDS.iter().zip(&mut numbers) {
        let line = lines.next()?;
        let digits = line.strip_prefix(kind)?.strip_prefix(":[")?;
        *number = digits.strip_suffix("]\n")?.parse().ok()?;
        // `parse` also reads `+1` and `01` as 1.
        if line != format!("{kind}:[{number}]\n") {
            return None;
        }
    }
    lines.next().is_none().then_some(numbers)
}
