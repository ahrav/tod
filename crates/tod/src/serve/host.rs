use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

use crate::stores::{self, PIECE};

pub const XFS: &str = "xfs";

/// `limit` returns `Some(UNLIMITED)` for the soft `Max file size` value `unlimited`.
pub const UNLIMITED: u64 = u64::MAX;

#[derive(Debug, Clone, Copy)]
pub struct HostFns {
    pub file_system: fn(&Path) -> Option<String>,
    pub umask: fn() -> Option<u32>,
    pub file_limit: fn() -> Option<u64>,
    pub sync: fn(&File) -> io::Result<()>,
    /// When `try_lock` returns `WouldBlock` on the data directory, `set_up` calls `pause` with `setup::LEASE_PAUSE`
    /// before retrying.
    pub pause: fn(std::time::Duration),
    pub sole: fn(&Path) -> io::Result<Option<File>>,
    pub advise: fn(&File) -> io::Result<bool>,
    /// `read_range` takes an offset and a length and returns the number of bytes it read.
    pub read_range: fn(&File, u64, u64) -> io::Result<u64>,
    pub leased: fn(&File) -> io::Result<bool>,
    /// `lease` opens the file of an `O_PATH` descriptor again and takes a write lease through that open.
    pub lease: fn(&File) -> io::Result<File>,
    pub tick: fn() -> io::Result<(i64, i64)>,
    pub read_pair: fn(&Path) -> Option<&'static str>,
}

impl HostFns {
    /// `system` gives `std::thread::sleep` as `pause`, which blocks the calling thread for at least the given
    /// duration.
    #[must_use]
    pub fn system() -> Self {
        Self {
            file_system,
            umask,
            file_limit,
            sync: File::sync_all,
            pause: std::thread::sleep,
            #[cfg(feature = "host-os")]
            sole: tod_host_os::cache::sole,
            #[cfg(feature = "host-os")]
            advise: tod_host_os::cache::drop_cached,
            #[cfg(feature = "host-os")]
            leased: tod_host_os::cache::leased,
            #[cfg(feature = "host-os")]
            tick: tod_host_os::cache::tick,
            #[cfg(feature = "host-os")]
            lease: tod_host_os::cache::lease,
            #[cfg(not(feature = "host-os"))]
            sole: |_| Ok(None),
            #[cfg(not(feature = "host-os"))]
            advise: |_| Ok(false),
            #[cfg(not(feature = "host-os"))]
            leased: |_| Ok(false),
            #[cfg(not(feature = "host-os"))]
            tick: || Err(io::ErrorKind::Unsupported.into()),
            #[cfg(not(feature = "host-os"))]
            lease: |_| Err(io::ErrorKind::Unsupported.into()),
            read_range,
            read_pair: tod_store_sqlite::read_pair,
        }
    }

    /// The caller must close all connections to files in `mains` across all threads in its process before calling
    /// `drop_logs`: closing a descriptor drops the process's record locks on that file.
    pub fn drop_logs(&self, mains: &[PathBuf]) -> Result<(), stores::Error> {
        self.drop_logs_advised(mains).map(drop)
    }

    /// Before calling `drop_logs_advised`, the caller must close all connections to files in `mains` across all threads
    /// in its process. Closing a descriptor drops the process's record locks on that file.
    pub fn drop_logs_advised(&self, mains: &[PathBuf]) -> Result<Vec<PathBuf>, stores::Error> {
        let read = tod_store_sqlite::read_held;
        #[cfg(feature = "host-os")]
        let lock = tod_host_os::cache::lock_index;
        #[cfg(not(feature = "host-os"))]
        let lock = |_: &File| Err(io::ErrorKind::Unsupported.into());
        stores::drop_logs_advised(mains, self.sole, self.advise, self.leased, read, lock)
    }

    /// `read_pairs` calls `read_pair` on each path of `mains` in order and stops at the first `Some(read)`. It returns
    /// that path and a refusal's text that names `read`.
    ///
    /// The caller must close all connections to files in `mains` across all threads in its process before calling
    /// `read_pairs`: `tod_store_sqlite::read_pair` opens and closes these files, and closing a descriptor drops the
    /// process's record locks on that file.
    #[must_use]
    pub fn read_pairs<'a>(&self, mains: &'a [PathBuf]) -> Option<(&'a PathBuf, String)> {
        mains.iter().find_map(|main| {
            let read = (self.read_pair)(main)?;
            let told = stores::Error::Told(main.clone(), read);
            Some((main, told.to_string()))
        })
    }
}

fn read_range(file: &File, offset: u64, length: u64) -> io::Result<u64> {
    let mut piece = vec![0; usize::try_from(length).map_or(PIECE, |length| length.min(PIECE))];
    let mut read = 0;
    while read < length {
        piece.truncate(usize::try_from(length - read).unwrap_or(PIECE));
        match file.read_at(&mut piece, offset + read)? {
            0 => break,
            some => read += some as u64,
        }
    }
    Ok(read)
}

/// `file_system` answers the file system type that `mount_type` finds for the directory's device in
/// `/proc/self/mountinfo`. It requires `dir` itself to be a directory. A symbolic link to a directory yields `None`.
#[must_use]
pub fn file_system(dir: &Path) -> Option<String> {
    let dir: PathBuf = dir.components().collect();
    let found = fs::symlink_metadata(dir)
        .ok()
        .filter(fs::Metadata::is_dir)?;
    let table = fs::read("/proc/self/mountinfo").ok()?;
    mount_type(&table, found.dev())
}

/// `mount_type` returns `Some(type)` only when at least one line of `table` matches `dev` and every matching
/// line supplies the same byte sequence for the file system type and that sequence forms a nonempty UTF-8 string.
#[must_use]
pub fn mount_type(table: &[u8], dev: u64) -> Option<String> {
    let major = ((dev >> 32) & 0xffff_f000) | ((dev >> 8) & 0xfff);
    let minor = ((dev >> 12) & 0xffff_ff00) | (dev & 0xff);
    let device = format!("{major}:{minor}");
    let mut found = None;
    for line in lines(table) {
        if line.split(|byte| *byte == b' ').nth(2) != Some(device.as_bytes()) {
            continue;
        }
        let at = line.windows(3).position(|window| window == b" - ")?;
        let behind = line[at + 3..].split(|byte| *byte == b' ').next();
        let kind = behind.filter(|kind| !kind.is_empty())?;
        if found.is_some_and(|found| found != kind) {
            return None;
        }
        found = Some(kind);
    }
    found
        .and_then(|kind| std::str::from_utf8(kind).ok())
        .map(str::to_owned)
}

fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    text.split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
}

#[must_use]
pub fn umask() -> Option<u32> {
    mask(&fs::read("/proc/self/status").ok()?)
}

/// `mask` uses only the first `Umask:` line. Its trimmed value must consist of one or more octal digits and
/// fit in a `u32`.
#[must_use]
pub fn mask(status: &[u8]) -> Option<u32> {
    let value = lines(status).find_map(|line| line.strip_prefix(b"Umask:"))?;
    let value = std::str::from_utf8(value).ok()?.trim();
    let octal = value.bytes().all(|digit| matches!(digit, b'0'..=b'7'));
    octal.then(|| u32::from_str_radix(value, 8).ok()).flatten()
}

#[must_use]
pub fn file_limit() -> Option<u64> {
    limit(&fs::read("/proc/self/limits").ok()?)
}

/// `limit` reads the first field after the `Max file size` prefix on the first matching line. `unlimited`
/// answers `UNLIMITED`, and one or more decimal digits that fit in a `u64` answer their value.
#[must_use]
pub fn limit(limits: &[u8]) -> Option<u64> {
    let row = lines(limits).find_map(|line| line.strip_prefix(b"Max file size"))?;
    let field = row
        .split(u8::is_ascii_whitespace)
        .find(|field| !field.is_empty())?;
    let soft = std::str::from_utf8(field).ok()?;
    if soft == "unlimited" {
        return Some(UNLIMITED);
    }
    let decimal = soft.bytes().all(|digit| digit.is_ascii_digit());
    decimal.then(|| soft.parse().ok()).flatten()
}
