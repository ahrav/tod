use std::fs::{self, File};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub const XFS: &str = "xfs";

#[derive(Debug, Clone, Copy)]
pub struct HostFns {
    pub file_system: fn(&Path) -> Option<String>,
    pub umask: fn() -> Option<u32>,
    pub sync: fn(&File) -> io::Result<()>,
}

impl HostFns {
    #[must_use]
    pub fn system() -> Self {
        Self {
            file_system,
            umask,
            sync: File::sync_all,
        }
    }
}

/// `file_system` requires `dir` itself to be a directory. A symbolic link to a directory yields `None`.
#[must_use]
pub fn file_system(dir: &Path) -> Option<String> {
    let found = fs::symlink_metadata(dir)
        .ok()
        .filter(fs::Metadata::is_dir)?;
    let table = fs::read("/proc/self/mountinfo").ok()?;
    mount_type(&table, found.dev())
}

/// `mount_type` returns `Some(type)` only when at least one line of `table` matches `dev` and every matching
/// line supplies the same nonempty file system type.
#[must_use]
pub fn mount_type(table: &[u8], dev: u64) -> Option<String> {
    let table = String::from_utf8_lossy(table);
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
    let device = format!("{major}:{minor}");
    let mut found = None;
    for line in table.lines() {
        if line.split(' ').nth(2) != Some(device.as_str()) {
            continue;
        }
        let (_, behind) = line.split_once(" - ")?;
        let kind = behind.split(' ').next().filter(|kind| !kind.is_empty())?;
        if found.is_some_and(|found| found != kind) {
            return None;
        }
        found = Some(kind);
    }
    found.map(str::to_owned)
}

#[must_use]
pub fn umask() -> Option<u32> {
    mask(&fs::read("/proc/self/status").ok()?)
}

/// `mask` uses only the first `Umask:` line. Its trimmed value must consist of one or more octal digits and
/// fit in a `u32`.
#[must_use]
pub fn mask(status: &[u8]) -> Option<u32> {
    let status = String::from_utf8_lossy(status);
    let value = status
        .lines()
        .find_map(|line| line.strip_prefix("Umask:"))?
        .trim();
    let octal = value.bytes().all(|digit| matches!(digit, b'0'..=b'7'));
    octal.then(|| u32::from_str_radix(value, 8).ok()).flatten()
}
