//! `inotify` reports events for each watched path and, for watched directories, their immediate entries.
#![allow(
    dead_code,
    reason = "each test binary takes the part of the reader it needs"
)]

use std::path::{Path, PathBuf};

pub const MODIFY: u32 = 0x2;
pub const CLOSE_WRITE: u32 = 0x8;
pub const CLOSE_NOWRITE: u32 = 0x10;
pub const OPEN: u32 = 0x20;
/// `USES` covers reads, writes, opens, and closes of files opened for writing or read-only.
pub const USES: u32 = 0x1 | MODIFY | CLOSE_WRITE | CLOSE_NOWRITE | OPEN;
pub const MOVED_FROM: u32 = 0x40;
pub const MOVED_TO: u32 = 0x80;
pub const CREATE: u32 = 0x100;
pub const DELETE: u32 = 0x200;
pub const NAMES: u32 = MOVED_FROM | MOVED_TO | CREATE | DELETE;

/// `Event` holds the watched path, the event's mask, and the child name for directory-entry events.
pub type Event = (PathBuf, u32, String);

pub const IS_DIR: u32 = 0x4000_0000;
pub const Q_OVERFLOW: u32 = 0x4000;

/// `looked` lists the events of one open and close of the watched directory `dir` itself.
#[cfg(target_os = "linux")]
pub fn looked(dir: &Path) -> Vec<Event> {
    let event = |mask: u32| (dir.to_path_buf(), mask | IS_DIR, String::new());
    vec![event(OPEN), event(CLOSE_NOWRITE)]
}

/// Outside Linux, `looked` returns the empty event list that `during` returns there.
#[cfg(not(target_os = "linux"))]
pub fn looked(_: &Path) -> Vec<Event> {
    Vec::new()
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn inotify_init1(flags: std::ffi::c_int) -> std::ffi::c_int;
    fn inotify_add_watch(
        queue: std::ffi::c_int,
        path: *const std::ffi::c_char,
        mask: u32,
    ) -> std::ffi::c_int;
}

/// `during` creates `end`, watches `paths` for `mask`, runs `run`, opens `end`, and returns the events
/// queued before that open. It removes `end` by name.
#[cfg(target_os = "linux")]
pub fn during<T>(
    end: &Path,
    paths: &[PathBuf],
    mask: u32,
    run: impl FnOnce() -> T,
) -> (T, Vec<Event>) {
    use std::ffi::{CString, c_int};
    use std::fs::{self, File};
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    drop(File::create_new(end).expect("a new file that ends the reading"));
    // SAFETY: `inotify_init1` takes one integer and returns a new descriptor or -1.
    let queue = unsafe { inotify_init1(0) };
    assert!(queue >= 0, "an inotify instance");
    // SAFETY: `queue` is an open descriptor created above, and `file` is its only owner.
    let file = unsafe { File::from_raw_fd(queue) };
    let copy = file.try_clone().expect("a close-on-exec copy of the queue");
    drop(file);
    let mut file = copy;
    let queue = file.as_raw_fd();
    let watch = |path: &Path, mask: u32| {
        let name = CString::new(path.as_os_str().as_bytes()).expect("a path");
        // SAFETY: `name` is a NUL-terminated string that outlives the call.
        let watched = unsafe { inotify_add_watch(queue, name.as_ptr(), mask) };
        assert!(watched >= 0, "a watch on {}", path.display());
        watched
    };
    let watched: Vec<c_int> = paths.iter().map(|path| watch(path, mask)).collect();
    let last = watch(end, OPEN);
    let out = run();
    drop(File::open(end).expect("the end file opens"));
    let (mut seen, mut bytes) = (Vec::new(), [0_u8; 4096]);
    'queue: loop {
        let read = file.read(&mut bytes).expect("the queue reads");
        let mut at = 0;
        while at < read {
            let word = |from: usize| {
                let four = bytes[from..from + 4].try_into().expect("four bytes");
                u32::from_ne_bytes(four)
            };
            let (id, bits, len) = (word(at), word(at + 4), word(at + 12) as usize);
            let name = bytes[at + 16..at + 16 + len]
                .split(|byte| *byte == 0)
                .next();
            let name = String::from_utf8_lossy(name.unwrap_or_default()).into_owned();
            at += 16 + len;
            assert!(
                bits & Q_OVERFLOW == 0,
                "the inotify queue overflowed and lost events"
            );
            if id == last.cast_unsigned() {
                break 'queue;
            }
            let path = watched.iter().position(|wd| wd.cast_unsigned() == id);
            let path = path.map(|at| paths[at].clone()).unwrap_or_default();
            seen.push((path, bits, name));
        }
    }
    fs::remove_file(end).expect("the end file is removed");
    (out, seen)
}

/// Outside Linux, `during` runs `run` and returns an empty event list.
#[cfg(not(target_os = "linux"))]
pub fn during<T>(_: &Path, _: &[PathBuf], _: u32, run: impl FnOnce() -> T) -> (T, Vec<Event>) {
    (run(), Vec::new())
}

/// `descriptors_under` returns sorted target paths under `dir`, one per matching descriptor in the current
/// process. When `read_link` fails, `descriptors_under` skips the entry if both `read_link` and `symlink_metadata`
/// report it gone; otherwise, the function panics.
#[cfg(target_os = "linux")]
pub fn descriptors_under(dir: &Path) -> Vec<PathBuf> {
    use std::fs;
    use std::io::ErrorKind;
    let gone = |kind: ErrorKind| kind == ErrorKind::NotFound;
    let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
    let mut held = Vec::new();
    for entry in table {
        let entry = entry.expect("an entry");
        match fs::read_link(entry.path()) {
            Ok(target) if target.starts_with(dir) => held.push(target),
            Ok(_) => {}
            Err(error) => {
                let again = fs::symlink_metadata(entry.path()).map_err(|error| error.kind());
                let closed = gone(error.kind()) && again.is_err_and(gone);
                assert!(closed, "a descriptor's target reads: {error}");
            }
        }
    }
    held.sort();
    held
}
