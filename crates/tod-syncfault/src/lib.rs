//! `LD_PRELOAD` loads this library into a workload process, where it intercepts the C library's file and sync
//! calls from the bundled SQLite engine and from Rust's `std`.
//!
//! The library numbers the `fsync` and `fdatasync` calls on tracked files and directories from 1 in each
//! process. The call numbered by `SYNCFAULT_FAIL` sets `errno` to `EIO` and returns -1 before invoking the
//! underlying sync. `sync.log` of the shadow directory holds one line for each call.
//!
//! When `config.around` is `None`, `SYNCFAULT_SHAPE` is `rest` and `SYNCFAULT_FAIL` is positive, each sync
//! call numbered above `SYNCFAULT_FAIL` fails if the `healed` marker is absent from the shadow directory.
//!
//! With a positive `SYNCFAULT_FAIL` and a nonempty `SYNCFAULT_FAIL_FILE`, the first sync call numbered
//! `SYNCFAULT_FAIL` or above whose file name ends with that suffix takes the fault, and `rest` counts from
//! that call's number.
//!
//! The shadow directory named by `SYNCFAULT_SHADOW` holds the image a power loss leaves. The driver enrolls
//! the root, and the library tracks each file created inside a tracked directory.
//!
//! - Data. Writes, truncations and allocations mark each affected system page dirty. A passed sync copies
//!   the file's dirty pages into the file's durable copy and sets that copy's length. With `SYNCFAULT_DATA`
//!   set to `drop`, a failed sync clears the file's dirty marks. With `keep`, the marks stay.
//! - Names. Each create, link, unlink, rename, mkdir and rmdir in a tracked directory waits in
//!   `pending.names`. With `SYNCFAULT_NAMES` set to `strict`, a passed sync of that directory makes them
//!   durable. With `journal`, any passed sync makes every waiting name durable. With `SYNCFAULT_NAMES_LOST`
//!   nonempty, a failed directory sync removes that directory's waiting names from `pending.names`.
//!
//! `SYNCFAULT_SKIP` numbers a sync call that returns 0 and covers nothing: the kernel's sync is left out and
//! the model keeps the file's dirty marks and the waiting names. `SYNCFAULT_CUT` numbers a sync call at which
//! the process ends, ahead of the call with `SYNCFAULT_SIDE` set to `ahead` and behind it otherwise, so the
//! shadow directory holds the image of a power loss at that instant.
//!
//! With `SYNCFAULT_BEFORE` and `SYNCFAULT_AFTER` set, those two programs run around sync call
//! `SYNCFAULT_FAIL`, which then returns the kernel's own answer. With `SYNCFAULT_AROUND` set to `truncate`,
//! they run around the first truncation of a main file behind sync call `SYNCFAULT_FAIL` instead: the
//! truncation a checkpoint makes between its copy and its sync of the main file.
//!
//! When `SYNCFAULT_SELFKILL` is nonempty, the library uses the normal sync result for the selected fault:
//! the kernel's own, or 0 where `SYNCFAULT_KERNEL` is `skip`. The library appends that result to the sync
//! log and raises `SIGKILL` on its own process, which ends inside the selected sync call. With
//! `SYNCFAULT_SELFKILL` set to `ahead`, the library sends `SIGKILL` before the underlying sync, so pages the
//! process wrote may still be dirty at exit.
//!
//! The gate stops one thread inside one call. `hold.arm` of the shadow directory names a thread id and a
//! kind. With `read`, the thread stops ahead of its next `pread` of a tracked file. With `copy`, it stops
//! ahead of its next `pwrite` to a tracked file that is no log, the first write of a checkpoint's copy. With
//! `rewrite`, it stops ahead of its next `pwrite` to a log. With `byte`, it stops ahead of its next `pread`
//! of one byte from a log, the read by which a store's open tells a log that holds bytes. With `touch`, it
//! stops ahead of its next `pwrite` to a log or its next `fsync` or `fdatasync` of a log. With `spool`, it
//! stops ahead of its next `pwrite` to the log `spool.db-wal`. With `fill`, it stops ahead of its next
//! `pwrite` of 24 bytes that ends ahead of a log's last byte, the write by which the engine fills in a frame
//! header at a commit where the log holds no frame behind the transaction's. The stopped
//! thread removes `hold.arm`, writes
//! `hold.reached` and goes on once `hold.release` stands.
//!
//! While the workload's step holds the word of `SYNCFAULT_QUIET`, sync calls run and are logged with the
//! number 0 and take no fault, so a step whose count of sync calls varies from run to run leaves the later
//! calls their numbers. A process that a workload starts logs its sync calls in `sync.child.log`.
//!
//! With `SYNCFAULT_EVENTS` set, the library numbers every write, truncation and sync of a tracked file from 1
//! in each process, ahead of the call, and `events.log` of the shadow directory holds one line for each. The
//! process ends ahead of the event numbered by `SYNCFAULT_CUT_EVENT`, so the shadow directory and the live
//! files hold the two ends of what a power loss at that instant leaves. The event numbered by
//! `SYNCFAULT_FAIL_EVENT`, where it is a truncation or a `pwrite`, sets `errno` to `EIO` and returns -1 ahead of
//! the underlying call, and its line of `events.log` ends with `FAIL`.
//!
//! When `SYNCFAULT_FAIL_TRUNCATION` is nonzero, each process counts from 1 the zero-length truncations of
//! tracked logs that reach `refused_truncation`. The truncation numbered `SYNCFAULT_FAIL_TRUNCATION` sets
//! `errno` to `EIO` and returns -1 ahead of the underlying call, and `sync.log` holds one line for it.
//!
//! When `SYNCFAULT_FAIL_HEADER` or `SYNCFAULT_CUT_HEADER` is nonzero, each process counts from 1 the 32-byte
//! `pwrite` calls at offset 0 of tracked logs that reach `refused_header`. The process ends ahead of the call
//! numbered `SYNCFAULT_CUT_HEADER`. Otherwise, on the call numbered `SYNCFAULT_FAIL_HEADER`, `refused_header`
//! sets `errno` to `EIO` and returns `true`.
//!
//! With `SYNCFAULT_CUT_LOG_WRITES` set to N, each process keeps one count of its `pwrite` calls to the
//! tracked WALs whose descriptor names end with `SYNCFAULT_CUT_LOG`. An unset or empty `SYNCFAULT_CUT_LOG`
//! selects every tracked WAL. A 32-byte `pwrite` at offset 0 of a selected WAL starts the count at zero.
//! The process ends ahead of the next sync or non-header `pwrite` on a selected WAL when the count is N,
//! and `sync.log` holds one line for the cut.
//!
//! With `SYNCFAULT_KERNEL` set to `skip`, the library models a read that bypasses the page cache. An open
//! of a tracked file with `O_DIRECT` drops the flag, and each `pread` through that descriptor first writes
//! the file's dirty pages into the durable copy, as the kernel writes a range back ahead of a direct read,
//! and then answers from the durable copy. A page that a failed sync left clean and unwritten therefore
//! reads as the device holds it. With `SYNCFAULT_DIRECT` set to `cache`, such a read answers from the live
//! file instead, as a file system does that serves a direct read from its page cache.
//!
//! The state lives in files, so a later process on the same shadow directory continues from it. The
//! tracking covers `write`, `pwrite`, `ftruncate`, `fallocate` and `posix_fallocate`. A bookkeeping error
//! aborts the process with its message.
//!
//! The library models a full volume. Each process numbers from 1 the writes and allocations of a tracked
//! file that end past the file's last 4,096-byte block. The library refuses the call whose number equals
//! `SYNCFAULT_FULL`: it sets `errno` to `ENOSPC` and returns -1 ahead of the underlying call. With
//! `SYNCFAULT_FULL_SHAPE` set to `rest`, the library also refuses writes and allocations numbered above a
//! nonzero `SYNCFAULT_FULL`. With `fit`, the library refuses the same calls as `rest`, and a refused write
//! first takes the bytes that lie inside the file's last block, so it returns a short count where such
//! bytes exist.
//!
//! Each process also numbers from 1 the creates, `mkdir`s, links and renames inside tracked directories.
//! The library refuses the name-making call whose number equals `SYNCFAULT_FULL_NAME`. Both `rest` and
//! `fit` extend the refusal to name-making calls numbered above a nonzero `SYNCFAULT_FULL_NAME`.
//! `full.log` of the shadow directory holds one line for each numbered call, and the file named by
//! `SYNCFAULT_NOTE` takes one line for each refused call, with the calling thread's id.
//!
//! When `SYNCFAULT_CLOCK` is nonempty, `clock.log` in the shadow directory records one line per numbered
//! event, one per return of a sync call on a tracked file or directory, and one per name removed from a
//! tracked directory: the process id, the kind, the file's name and the `CLOCK_MONOTONIC` reading in
//! nanoseconds.
//!
//! `SYNCFAULT_READS` names the read fault's control directory. Its file `arm` holds one line, `SUFFIX KIND
//! NTH SHAPE`. Each process numbers its `pread` calls through descriptors whose path ends with `SUFFIX`, and
//! a matching call starts a new count at 1 when `arm` differs from the line the process counted under. With
//! `SHAPE` set to `once`, call `NTH` takes the answer of `KIND` and the library renames `arm` to `spent`.
//! With `rest`, call `NTH` and every later call take it. `eio` sets `errno` to `EIO` and returns -1, and
//! `errno:N` sets `errno` to `N` and returns -1. `short` requests half the byte count and returns the
//! underlying `pread` result. `zero` returns 0. `cut` answers as `short`, and the next `pread` through that
//! descriptor at the offset where that result ended returns 0. `other` requests the byte count at the
//! offset one count below the call's offset, or one count above it for a call whose offset is smaller than
//! the count, and returns the underlying read result. `next` requests the byte count at the offset one count
//! above the call's offset and returns the underlying read result. `flip:K` returns the underlying read result and, where
//! that result exceeds `K`, inverts bit 1 of byte `K` of the caller's buffer. `log` in the directory holds one line for
//! each changed call: the process id, the file's name, the offset, the requested count, the call's number
//! and the answer. A fifth word `trace` in `arm` adds a line for each counted call that passes.
//! With `SUFFIX` set to `NAME@OFFSET`, the count covers the calls at byte `OFFSET` through descriptors whose
//! path ends with `NAME`. A `read` through a seekable descriptor counts as a `pread` at the descriptor's
//! position.
//!
//! A `KIND` that starts with `w:` selects `pwrite` calls through the matching descriptors, numbered in a
//! count of their own. `w:eio` sets `errno` to `EIO` and returns -1. `w:drop` returns the requested byte
//! count and leaves the file unchanged. `w:short` writes the first half of the bytes and returns the
//! underlying result. `w:other` writes the bytes at the offset one count below the call's offset, or one
//! count above it for a call whose offset is smaller than the count, and returns the underlying result.
//! `w:flip:K` writes the bytes with bit 1 of byte `K` inverted and returns the underlying result.
//!
//! A passed `posix_fadvise` with `POSIX_FADV_DONTNEED` on a tracked file writes the mark `evict.<id>` into the
//! shadow directory. The next writable open, or read-only open of a file whose name ends in `-wal`, applies
//! the mark: each system page without a dirty mark takes the durable copy's bytes, zeros past the copy's end,
//! and the live length stays. `advice.log` holds one line for each mark and one for each application with
//! the count of changed pages. With `SYNCFAULT_ADVICE` set to `keep`, the handler logs `kept` in `advice.log`
//! and returns. A log opened read-only is rewritten through a second descriptor; closing it releases the
//! process's record locks on the log.
//!
//! Each completed `flush` appends one tab-separated line to the shadow directory's `flush.log`.
//!
//! With `SYNCFAULT_FAIL_LENGTH` set to L, a sync call selected by `SYNCFAULT_FAIL_FILE` takes the fault only
//! when its file holds at least L bytes. `REFUSED_AT` records the event count when a sync call takes the
//! fault. With `SYNCFAULT_CUT_BEHIND` set to K > 0, the process exits after logging event `REFUSED_AT + K` as
//! `CUT` and before executing its underlying call.
#![allow(clippy::missing_safety_doc)]

use std::cell::Cell;
use std::ffi::{CStr, OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use libc::{c_char, c_int, c_uint, c_void, mode_t, off_t, size_t, ssize_t};

struct Config {
    shadow: PathBuf,
    /// The number of the sync call that fails; 0 fails none.
    fail: usize,
    /// When `fail_file` is set and `fail` is positive, the first sync call numbered `fail` or above whose
    /// file name ends with the suffix takes the fault.
    fail_file: Option<String>,
    /// When `drop` is true, a failed file sync clears the file's dirty marks.
    drop: bool,
    /// When `journal` is true, any passed sync makes every waiting name durable.
    journal: bool,
    /// When `lost_names` is true, a failed directory sync removes that directory's waiting names.
    lost_names: bool,
    /// The file the workload writes its current step into.
    step: Option<PathBuf>,
    /// When `crash` is true, the process exits inside the failed sync call.
    crash: bool,
    kernel: bool,
    rest: bool,
    /// The number of the sync call that is left out; 0 leaves none out.
    skip: usize,
    /// The number of the sync call at which the process ends; 0 ends at none.
    cut: usize,
    /// When `ahead` is true, the process ends before call `cut` runs.
    ahead: bool,
    /// When `events` is true, every write, truncation and sync of a tracked file is numbered and logged.
    events: bool,
    /// The number of the event ahead of which the process ends; 0 ends at none.
    cut_event: usize,
    /// `fail_event` selects the 1-based event at which `ftruncate` or `pwrite` fails with `EIO`; 0 disables
    /// event-based failure injection.
    fail_event: usize,
    /// `fail_truncation` selects the 1-based zero-length truncation of a tracked log that fails with `EIO`;
    /// 0 disables this failure injection.
    fail_truncation: usize,
    /// `fail_header` selects the 1-based 32-byte `pwrite` at offset 0 of a tracked log for `EIO` injection. A
    /// matching `cut_header` takes precedence; 0 disables the injection.
    fail_header: usize,
    /// `cut_header` selects the 1-based 32-byte `pwrite` at offset 0 of a tracked log ahead of which the
    /// process exits; 0 disables this exit.
    cut_header: usize,
    /// `cut_log_writes` is the count of `pwrite` calls to tracked logs, behind the process's latest write of a
    /// log header, at which the process exits before its next non-header `pwrite` or sync on a tracked log.
    cut_log_writes: Option<usize>,
    /// `cut_log` selects tracked WALs by descriptor-name suffix for the `pwrite` count; `-wal` selects every
    /// tracked WAL.
    cut_log: String,
    /// While the workload's step holds this word, sync calls take no number and no fault.
    quiet: Option<String>,
    /// When `cached` is true, a read through a descriptor opened with `O_DIRECT` answers from the live file.
    cached: bool,
    /// The log of this process's sync calls: `sync.child.log` for a process that a workload started.
    log: &'static str,
    /// When set, `around` disables failure injection. Its programs bracket call `fail`, which returns the
    /// kernel's result when `kernel` is true and 0 otherwise.
    around: Option<(PathBuf, PathBuf)>,
    /// When `truncation` is true, the programs of `around` bracket the first truncation of a main file
    /// behind call `fail`, and no sync call.
    truncation: bool,
    /// When `selfkill` is true, the library uses the normal sync result for the selected fault, logs that
    /// result, and ends the process by `SIGKILL` inside the call.
    selfkill: bool,
    /// When `selfkill_ahead` is true, the library sends `SIGKILL` before the underlying sync of the selected
    /// fault.
    selfkill_ahead: bool,
    full: usize,
    full_name: usize,
    full_rest: bool,
    full_fit: bool,
    full_file: Option<String>,
    note: Option<PathBuf>,
    clock: bool,
    page: u64,
}

static CONFIG: OnceLock<Option<Config>> = OnceLock::new();
static LOCK: Mutex<()> = Mutex::new(());
static CALLS: AtomicUsize = AtomicUsize::new(0);
/// The number of the sync call that took the fault of `SYNCFAULT_FAIL_FILE`; 0 while no call has taken it.
static AIMED: AtomicUsize = AtomicUsize::new(0);
/// The descriptors this process opened with `O_DIRECT` on tracked files, each with its file's identity.
static DIRECT: Mutex<Vec<(c_int, u64, u64)>> = Mutex::new(Vec::new());
static EVENTS: AtomicUsize = AtomicUsize::new(0);
static REFUSED_AT: AtomicUsize = AtomicUsize::new(0);
static LOSE_SEEN: AtomicUsize = AtomicUsize::new(0);

fn number_of(name: &str) -> usize {
    let text = std::env::var(name).unwrap_or_default();
    text.parse().unwrap_or(0)
}
static TRUNCATIONS: AtomicUsize = AtomicUsize::new(0);
static HEADERS: AtomicUsize = AtomicUsize::new(0);
/// 0 until the process writes a log header; from then on, 1 plus its count of `pwrite` calls to tracked logs
/// behind its latest header write.
static LOG_WRITES: AtomicUsize = AtomicUsize::new(0);
static ROOM: AtomicUsize = AtomicUsize::new(0);
static NAMES: AtomicUsize = AtomicUsize::new(0);
const BLOCK: u64 = 4096;

thread_local! {
    /// While `BUSY` is true, this thread forwards bookkeeping calls to the next symbol definition.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn load() -> Option<Config> {
    let shadow = PathBuf::from(std::env::var_os("SYNCFAULT_SHADOW")?);
    let text = |name: &str| std::env::var(name).unwrap_or_default();
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    Some(Config {
        shadow,
        fail: text("SYNCFAULT_FAIL").parse().unwrap_or(0),
        fail_file: Some(text("SYNCFAULT_FAIL_FILE")).filter(|suffix| !suffix.is_empty()),
        drop: text("SYNCFAULT_DATA") != "keep",
        journal: text("SYNCFAULT_NAMES") == "journal",
        lost_names: !text("SYNCFAULT_NAMES_LOST").is_empty(),
        step: std::env::var_os("SYNCFAULT_STEP").map(PathBuf::from),
        crash: text("SYNCFAULT_EXIT") == "crash",
        kernel: text("SYNCFAULT_KERNEL") != "skip",
        rest: text("SYNCFAULT_SHAPE") == "rest",
        truncation: text("SYNCFAULT_AROUND") == "truncate",
        skip: text("SYNCFAULT_SKIP").parse().unwrap_or(0),
        cut: text("SYNCFAULT_CUT").parse().unwrap_or(0),
        ahead: text("SYNCFAULT_SIDE") == "ahead",
        events: !text("SYNCFAULT_EVENTS").is_empty(),
        cut_event: text("SYNCFAULT_CUT_EVENT").parse().unwrap_or(0),
        fail_event: text("SYNCFAULT_FAIL_EVENT").parse().unwrap_or(0),
        fail_truncation: text("SYNCFAULT_FAIL_TRUNCATION").parse().unwrap_or(0),
        fail_header: text("SYNCFAULT_FAIL_HEADER").parse().unwrap_or(0),
        cut_header: text("SYNCFAULT_CUT_HEADER").parse().unwrap_or(0),
        cut_log_writes: text("SYNCFAULT_CUT_LOG_WRITES").parse().ok(),
        cut_log: Some(text("SYNCFAULT_CUT_LOG"))
            .filter(|suffix| !suffix.is_empty())
            .unwrap_or_else(|| "-wal".to_owned()),
        full: text("SYNCFAULT_FULL").parse().unwrap_or(0),
        full_name: text("SYNCFAULT_FULL_NAME").parse().unwrap_or(0),
        full_rest: matches!(text("SYNCFAULT_FULL_SHAPE").as_str(), "rest" | "fit"),
        full_fit: text("SYNCFAULT_FULL_SHAPE") == "fit",
        full_file: Some(text("SYNCFAULT_FULL_FILE")).filter(|suffix| !suffix.is_empty()),
        note: std::env::var_os("SYNCFAULT_NOTE").map(PathBuf::from),
        clock: !text("SYNCFAULT_CLOCK").is_empty(),
        quiet: Some(text("SYNCFAULT_QUIET")).filter(|word| !word.is_empty()),
        cached: text("SYNCFAULT_DIRECT") == "cache",
        log: if text("SYNCFAULT_ROLE") == "child" {
            "sync.child.log"
        } else {
            "sync.log"
        },
        around: std::env::var_os("SYNCFAULT_BEFORE")
            .zip(std::env::var_os("SYNCFAULT_AFTER"))
            .map(|(before, after)| (PathBuf::from(before), PathBuf::from(after))),
        selfkill: !text("SYNCFAULT_SELFKILL").is_empty(),
        selfkill_ahead: text("SYNCFAULT_SELFKILL") == "ahead",
        page: u64::try_from(page)
            .ok()
            .filter(|&page| page > 0)
            .unwrap_or(4096),
    })
}

/// Runs `body` as bookkeeping, one call at a time. Returns `None` where `SYNCFAULT_SHADOW` is unset or the
/// call came from the bookkeeping itself.
fn track<T>(body: impl FnOnce(&Config) -> T) -> Option<T> {
    if BUSY.try_with(|busy| busy.replace(true)).unwrap_or(true) {
        return None;
    }
    let out = CONFIG.get_or_init(load).as_ref().map(|config| {
        let _held = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        body(config)
    });
    let _ = BUSY.try_with(|busy| busy.set(false));
    out
}

/// The resolver looks up the next definition of an interposed symbol.
macro_rules! real {
    ($name:literal, $ty:ty) => {{
        static REAL: OnceLock<usize> = OnceLock::new();
        let address = *REAL.get_or_init(|| {
            let found =
                unsafe { libc::dlsym(libc::RTLD_NEXT, concat!($name, "\0").as_ptr().cast()) };
            assert!(!found.is_null(), concat!("the C library defines ", $name));
            found as usize
        });
        unsafe { std::mem::transmute::<usize, $ty>(address) }
    }};
}

fn fatal<T, E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> T + '_ {
    move |error| panic!("syncfault: {what}: {error}")
}

fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(format!(".{}", unsafe { libc::gettid() }));
    fs::write(&beside, text)?;
    fs::rename(&beside, path)
}

fn identity(fd: c_int) -> Option<(u64, u64, bool)> {
    let mut found = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(fd, found.as_mut_ptr()) } != 0 {
        return None;
    }
    let found = unsafe { found.assume_init() };
    let kind = found.st_mode & libc::S_IFMT;
    if kind != libc::S_IFREG && kind != libc::S_IFDIR {
        return None;
    }
    Some((found.st_dev, found.st_ino, kind == libc::S_IFDIR))
}

impl Config {
    fn id_path(&self, dev: u64, ino: u64) -> PathBuf {
        self.shadow.join(format!("ids/{dev}-{ino}"))
    }

    fn fid(&self, dev: u64, ino: u64) -> Option<u64> {
        let text = fs::read_to_string(self.id_path(dev, ino)).ok()?;
        text.trim().parse().ok()
    }

    fn fid_of_fd(&self, fd: c_int) -> Option<(u64, bool)> {
        let (dev, ino, dir) = identity(fd)?;
        Some((self.fid(dev, ino)?, dir))
    }

    fn fid_of_path(&self, path: &Path) -> Option<(u64, bool)> {
        let found = fs::symlink_metadata(path).ok()?;
        Some((self.fid(found.dev(), found.ino())?, found.is_dir()))
    }

    fn enroll(&self, dev: u64, ino: u64) -> u64 {
        let counter = self.shadow.join("next");
        let next: u64 = fs::read_to_string(&counter)
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(2);
        replace(&counter, &(next + 1).to_string()).unwrap_or_else(fatal("write the counter"));
        replace(&self.id_path(dev, ino), &next.to_string()).unwrap_or_else(fatal("write an id"));
        next
    }

    fn append(&self, name: &str, line: &str) {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.shadow.join(name))
            .unwrap_or_else(fatal("open a state file"));
        file.write_all(line.as_bytes())
            .unwrap_or_else(fatal("append to a state file"));
    }

    fn clock(&self, kind: &str, name: &str) {
        if !self.clock {
            return;
        }
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
        let nanos = i128::from(now.tv_sec) * 1_000_000_000 + i128::from(now.tv_nsec);
        let own = std::process::id();
        self.append("clock.log", &format!("{own}\t{kind}\t{name}\t{nanos}\n"));
    }

    fn dirty(&self, fid: u64, start: u64, end: u64) {
        let first = start / self.page * self.page;
        let last = end.div_ceil(self.page).saturating_mul(self.page);
        self.append(&format!("dirty/{fid}"), &format!("{first} {last}\n"));
    }

    fn step(&self) -> String {
        let read = self
            .step
            .as_ref()
            .and_then(|path| fs::read_to_string(path).ok());
        read.map_or_else(|| "-".to_owned(), |text| text.trim().to_owned())
    }

    /// With `SYNCFAULT_PLACES` set, `places` compares live files ending in `-wal` with their shadow copies at
    /// `BLOCK` granularity. For each call that covers a block it appends one tab-separated line to `places.log`
    /// of the shadow directory with these fields: the process id, the event number, the file's name, the first
    /// and last frame that `ranges` covers, the covered blocks, the blocks that differ, the differing blocks
    /// that the shadow copy holds whole, the whole blocks that differ at bytes 8 to 23 of frames alone, the
    /// 512-byte sectors of whole blocks that differ, the sectors that differ at bytes 8 to 23 of frames alone,
    /// and a list. The list names, for each of the first eight blocks of the ninth field, its offset, the frame
    /// whose bytes 8 to 23 differ, that frame's page number and commit mark, and the count of commit frames
    /// from that frame to the last frame. The count stops at the first frame whose salts differ from the log
    /// header's salts.
    /// `SYNCFAULT_LOSE` holds a name suffix, `nth` and `least`, separated by spaces. `places` considers listed
    /// blocks with a commit-frame count of at least `least` in files whose names end in the configured suffix.
    fn places(&self, fid: u64, fd: c_int, ranges: &str, length: u64) -> Option<(u64, Vec<u8>)> {
        let name = descriptor_name(fd);
        if std::env::var_os("SYNCFAULT_PLACES").is_none() || !name.ends_with("-wal") {
            return None;
        }
        let live = |buffer: &mut [u8], at: u64| {
            let mut have = 0;
            while have < buffer.len() {
                match read_through(fd, &mut buffer[have..], at + have as u64) {
                    Ok(more) if more > 0 => have += more,
                    _ => break,
                }
            }
            have
        };
        let mut head = [0_u8; 32];
        if live(&mut head, 0) != head.len() {
            return None;
        }
        let word = |bytes: &[u8], at: usize| {
            u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let frame = u64::from(word(&head, 8)) + 24;
        if frame == 24 {
            return None;
        }
        let copy = fs::File::open(self.shadow.join(format!("data/{fid}"))).ok();
        let durable = |buffer: &mut [u8], at: u64| {
            let mut have = 0;
            while let Some(copy) = copy.as_ref().filter(|_| have < buffer.len()) {
                match copy.read_at(&mut buffer[have..], at + have as u64) {
                    Ok(more) if more > 0 => have += more,
                    _ => break,
                }
            }
            have
        };
        let mut covered = std::collections::BTreeSet::new();
        let (mut low, mut high) = (u64::MAX, 0_u64);
        for range in ranges.lines() {
            let mut bounds = range.split(' ').filter_map(|text| text.parse::<u64>().ok());
            let (Some(at), Some(end)) = (bounds.next(), bounds.next()) else {
                continue;
            };
            let end = end.min(length);
            if at < end {
                (low, high) = (low.min(at), high.max(end));
                covered.extend(at / BLOCK..=(end - 1) / BLOCK);
            }
        }
        if covered.is_empty() {
            return None;
        }
        let frame_of = |at: u64| at.saturating_sub(32) / frame + 1;
        let words = |at: u64| at >= 32 && (8..24).contains(&((at - 32) % frame));
        let last = frame_of(high - 1);
        let (mut changed, mut whole, mut equal) = (0_u64, 0_u64, 0_u64);
        let (mut sectors, mut sectors_equal) = (0_u64, 0_u64);
        let mut found = String::new();
        let lose = std::env::var("SYNCFAULT_LOSE").ok();
        let mut lose = lose.as_deref().unwrap_or_default().split(' ');
        let suffix = lose.next().filter(|suffix| !suffix.is_empty());
        let mut number = || lose.next().and_then(|text| text.parse::<u64>().ok());
        let (nth, least) = (number().unwrap_or(1), number().unwrap_or(1));
        let aimed = suffix.is_some_and(|suffix| name.ends_with(suffix));
        let mut kept = None;
        let size = usize::try_from(BLOCK).unwrap_or(4096);
        let (mut new, mut old) = (vec![0_u8; size], vec![0_u8; size]);
        for block in &covered {
            let from = block * BLOCK;
            let (got, have) = (live(&mut new, from), durable(&mut old, from));
            if got == have && new[..got] == old[..have] {
                continue;
            }
            changed += 1;
            if got < size || have < size {
                continue;
            }
            whole += 1;
            let differ = |from: u64, new: &[u8], old: &[u8]| {
                let places = new.iter().zip(old).zip(from..);
                let mut places = places.filter(|((a, b), _)| a != b).map(|(_, at)| at);
                let first = places.clone().find(|at| words(*at));
                (places.all(words), first)
            };
            for (index, (a, b)) in new.chunks(512).zip(old.chunks(512)).enumerate() {
                if a != b {
                    sectors += 1;
                    sectors_equal += u64::from(differ(from + 512 * index as u64, a, b).0);
                }
            }
            if let (true, Some(at)) = differ(from, &new, &old) {
                equal += 1;
                if equal <= 8 {
                    let number = frame_of(at);
                    let mut mark = [0_u8; 16];
                    let (mut commits, mut own) = (0_u64, (0, 0));
                    for one in number..=last {
                        if live(&mut mark, 32 + (one - 1) * frame) != mark.len()
                            || mark[8..] != head[16..24]
                        {
                            break;
                        }
                        {
                            commits += u64::from(word(&mark, 4) != 0);
                            if one == number {
                                own = (word(&mark, 0), word(&mark, 4));
                            }
                        }
                    }
                    found.push_str(&format!(" {from}:{number}:{}:{}:{commits}", own.0, own.1));
                    let once = self.shadow.join("lost.log");
                    if aimed && commits >= least && kept.is_none() && !once.exists() {
                        let seen = LOSE_SEEN.fetch_add(1, Ordering::SeqCst) + 1;
                        if u64::try_from(seen).is_ok_and(|seen| seen == nth) {
                            kept = Some((from, old.clone()));
                            let event = EVENTS.load(Ordering::SeqCst);
                            let line = format!("{event}\t{name}\t{from}\t{number}\t{commits}\n");
                            self.append("lost.log", &line);
                        }
                    }
                }
            }
        }
        let (own, number) = (std::process::id(), EVENTS.load(Ordering::SeqCst));
        let (first, blocks) = (frame_of(low), covered.len());
        self.append(
            "places.log",
            &format!(
                "{own}\t{number}\t{name}\t{first}\t{last}\t{blocks}\t{changed}\t{whole}\t{equal}\t{sectors}\t{sectors_equal}\t{}\n",
                found.trim_start()
            ),
        );
        kept
    }

    fn flush(&self, fid: u64, fd: c_int) {
        let marks = self.shadow.join(format!("dirty/{fid}"));
        let ranges = fs::read_to_string(&marks).unwrap_or_default();
        // The bookkeeping reads through the caller's descriptor. Closing a second descriptor of the file would
        // release every POSIX lock this process holds on it, the engine's shared lock on a main file among them.
        let length = fs::metadata(format!("/proc/self/fd/{fd}"))
            .unwrap_or_else(fatal("read the live length"))
            .len();
        let kept = self.places(fid, fd, &ranges, length);
        let copy = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.shadow.join(format!("data/{fid}")))
            .unwrap_or_else(fatal("open the durable copy"));
        let mut buffer = vec![0_u8; 1 << 16];
        let mut old = vec![0_u8; 1 << 16];
        let (mut written, mut changed) = (0_u64, 0_u64);
        let block = usize::try_from(BLOCK).unwrap_or(4096);
        for range in ranges.lines() {
            let mut bounds = range.split(' ').filter_map(|text| text.parse::<u64>().ok());
            let (Some(mut at), Some(end)) = (bounds.next(), bounds.next()) else {
                panic!("syncfault: a dirty mark reads {range:?}");
            };
            let end = end.min(length);
            while at < end {
                let want =
                    usize::try_from(end - at).map_or(buffer.len(), |left| left.min(buffer.len()));
                let got = read_through(fd, &mut buffer[..want], at)
                    .unwrap_or_else(fatal("read a dirty page"));
                if got == 0 {
                    break;
                }
                let mut have = 0;
                while have < got {
                    let more = copy
                        .read_at(&mut old[have..got], at + have as u64)
                        .unwrap_or_else(fatal("read the durable copy"));
                    if more == 0 {
                        break;
                    }
                    have += more;
                }
                for (index, piece) in buffer[..got].chunks(block).enumerate() {
                    let from = index * block;
                    let same =
                        have >= from + piece.len() && old[from..from + piece.len()] == *piece;
                    written += 1;
                    changed += u64::from(!same);
                }
                copy.write_all_at(&buffer[..got], at)
                    .unwrap_or_else(fatal("write the durable copy"));
                at += got as u64;
            }
        }
        if let Some((at, earlier)) = kept {
            copy.write_all_at(&earlier, at)
                .unwrap_or_else(fatal("keep a block of the durable copy"));
        }
        let stood = copy.metadata().map(|found| found.len()).ok();
        if stood != Some(length) {
            copy.set_len(length)
                .unwrap_or_else(fatal("set the durable length"));
        }
        let _ = fs::remove_file(marks);
        let (own, name) = (std::process::id(), descriptor_name(fd));
        let (stood, number) = (stood.unwrap_or(0), EVENTS.load(Ordering::SeqCst));
        self.append(
            "flush.log",
            &format!("{own}\t{number}\t{name}\t{written}\t{changed}\t{stood}\t{length}\n"),
        );
    }
}

impl Config {
    fn added(&self, parent: u64, fid: u64, dir: bool, name: &OsStr) {
        let kind = if dir { 'D' } else { 'F' };
        let name = name.to_string_lossy();
        self.append(
            "pending.names",
            &format!("+\t{parent}\t{fid}\t{kind}\t{name}\n"),
        );
    }

    fn removed(&self, parent: u64, name: &OsStr) {
        let name = name.to_string_lossy();
        self.append("pending.names", &format!("-\t{parent}\t{name}\n"));
    }

    fn settle(&self, parent: Option<u64>) {
        let waiting = self.shadow.join("pending.names");
        let text = fs::read_to_string(&waiting).unwrap_or_default();
        let mut kept = String::new();
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let owner: u64 = fields
                .get(1)
                .and_then(|text| text.parse().ok())
                .unwrap_or_else(|| panic!("syncfault: a waiting name reads {line:?}"));
            if parent.is_some_and(|parent| parent != owner) {
                kept.push_str(line);
                kept.push('\n');
                continue;
            }
            let path = self.shadow.join(format!("names/{owner}"));
            let held = fs::read_to_string(&path).unwrap_or_default();
            let name = fields[fields.len() - 1];
            let mut entries: Vec<&str> = held
                .lines()
                .filter(|entry| entry.rsplit('\t').next() != Some(name))
                .collect();
            let entry;
            if fields[0] == "+" {
                entry = fields[2..].join("\t");
                entries.push(&entry);
            }
            let mut out = entries.join("\n");
            if !out.is_empty() {
                out.push('\n');
            }
            replace(&path, &out).unwrap_or_else(fatal("write the durable names"));
        }
        replace(&waiting, &kept).unwrap_or_else(fatal("write the waiting names"));
    }

    /// The second tab-separated field of a line of `pending.names` holds the directory whose sync the name awaits.
    fn forget(&self, parent: u64) {
        let waiting = self.shadow.join("pending.names");
        let text = fs::read_to_string(&waiting).unwrap_or_default();
        let owner = parent.to_string();
        let mut kept = String::new();
        for line in text.lines() {
            if line.split('\t').nth(1) != Some(owner.as_str()) {
                kept.push_str(line);
                kept.push('\n');
            }
        }
        replace(&waiting, &kept).unwrap_or_else(fatal("write the waiting names"));
    }
}

fn descriptor_name(fd: c_int) -> String {
    fs::read_link(format!("/proc/self/fd/{fd}")).map_or_else(
        |_| "?".to_owned(),
        |path| {
            let name = path.file_name().unwrap_or(path.as_os_str());
            name.to_string_lossy().into_owned()
        },
    )
}

/// `ends_inside` answers whether a write of 24 bytes at `at` ends ahead of the file's last byte.
fn ends_inside(fd: c_int, at: off_t) -> bool {
    // SAFETY: `stat` is plain data that `fstat` fills, and `fd` is the caller's descriptor.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    (unsafe { libc::fstat(fd, &raw mut stat) }) == 0 && at + 24 < stat.st_size
}

/// Numbers one write, truncation or sync of a tracked file ahead of the call and logs it. The process ends
/// here where the event is the one `SYNCFAULT_CUT_EVENT` numbers.
/// `event` numbers and logs tracked-file events. If a logged `ftruncate` or `pwrite` event matches
/// `SYNCFAULT_FAIL_EVENT` and continues past the cut check, `event` sets `errno` to `EIO` and returns true; the
/// caller then returns -1 before the underlying call.
fn event(fd: c_int, kind: &str, at: i64, count: u64) -> bool {
    let failed = track(|config| {
        if !config.events || !matches!(config.fid_of_fd(fd), Some((_, false))) {
            return false;
        }
        let number = EVENTS.fetch_add(1, Ordering::SeqCst) + 1;
        let refused = REFUSED_AT.load(Ordering::SeqCst);
        let behind = number_of("SYNCFAULT_CUT_BEHIND");
        let cut =
            number == config.cut_event || (refused > 0 && behind > 0 && number == refused + behind);
        let failed = number == config.fail_event && matches!(kind, "ftruncate" | "pwrite");
        let (name, step) = (descriptor_name(fd), config.step());
        config.clock(kind, &name);
        let mark = match (cut, failed) {
            (true, _) => "CUT",
            (false, true) => "FAIL",
            (false, false) => "-",
        };
        let own = std::process::id();
        config.append(
            "events.log",
            &format!("{own}\t{number}\t{kind}\t{name}\t{at}\t{count}\t{step}\t{mark}\n"),
        );
        if cut {
            unsafe { libc::_exit(0) };
        }
        failed
    });
    let failed = failed.unwrap_or(false);
    if failed {
        unsafe { *libc::__errno_location() = libc::EIO };
    }
    failed
}

fn sync(fd: c_int, kind: &str, real: unsafe extern "C" fn(c_int) -> c_int) -> c_int {
    gate(fd, "touch");
    cut_behind_log_writes(fd, kind, None);
    let _ = event(fd, kind, 0, 0);
    let tracked = track(|config| {
        let (fid, dir) = config.fid_of_fd(fd)?;
        // A call inside a quiet step takes the number 0, which names no fault, skip or cut.
        let quiet = config.quiet.as_ref();
        let quiet = quiet.is_some_and(|word| config.step().contains(word.as_str()));
        let number = if quiet {
            0
        } else {
            CALLS.fetch_add(1, Ordering::SeqCst) + 1
        };
        let hit = |target: usize| number > 0 && number == target;
        let what = if dir { "dir" } else { "file" };
        let record = |result: &str| {
            let (name, step) = (descriptor_name(fd), config.step());
            config.append(
                config.log,
                &format!("{number}\t{kind}\t{what}\t{name}\t{step}\t{result}\n"),
            );
        };
        if hit(config.cut) && config.ahead {
            record("CUT ahead");
            unsafe { libc::_exit(0) };
        }
        let fault = match &config.fail_file {
            None => hit(config.fail),
            Some(suffix) => {
                let long = || {
                    let at_least = u64::try_from(number_of("SYNCFAULT_FAIL_LENGTH")).unwrap_or(0);
                    let found = fs::metadata(format!("/proc/self/fd/{fd}"));
                    at_least == 0 || found.is_ok_and(|found| found.len() >= at_least)
                };
                config.fail > 0
                    && number >= config.fail
                    && descriptor_name(fd).ends_with(suffix.as_str())
                    && long()
                    && AIMED
                        .compare_exchange(0, number, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
            }
        };
        if fault {
            REFUSED_AT.store(EVENTS.load(Ordering::SeqCst), Ordering::SeqCst);
        }
        let from = match &config.fail_file {
            None => config.fail,
            Some(_) => AIMED.load(Ordering::SeqCst),
        };
        let selfkill = config.selfkill && fault;
        let around = config.around.as_ref();
        let around = around.filter(|_| fault && !config.truncation && !selfkill);
        let failed = config.around.is_none()
            && !selfkill
            && (fault
                || (config.rest
                    && from > 0
                    && number > from
                    && !config.shadow.join("healed").exists()));
        let skipped = !failed && hit(config.skip);
        if let Some((before, _)) = around {
            run(before);
        }
        if selfkill && config.selfkill_ahead {
            record("SIGKILL on itself ahead of the sync");
            unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        let answer = match (failed, skipped || !config.kernel) {
            (true, _) => -1,
            (false, false) => unsafe { real(fd) },
            (false, true) => 0,
        };
        let errno = unsafe { *libc::__errno_location() };
        if selfkill {
            record(if answer == 0 {
                "ok, then SIGKILL on itself"
            } else {
                "FAIL by the kernel, then SIGKILL on itself"
            });
            unsafe { libc::kill(libc::getpid(), libc::SIGKILL) };
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        if let Some((_, after)) = around {
            run(after);
        }
        let passed = answer == 0;
        if skipped {
            // A sync that is left out covers nothing: the marks and the waiting names stay.
        } else if dir {
            if passed {
                config.settle(if config.journal { None } else { Some(fid) });
            } else if config.lost_names {
                config.forget(fid);
            }
        } else if passed {
            config.flush(fid, fd);
            if config.journal {
                config.settle(None);
            }
        } else if config.drop {
            let _ = fs::remove_file(config.shadow.join(format!("dirty/{fid}")));
        }
        let result = match (failed, skipped, passed) {
            (true, ..) => "FAIL",
            (false, true, _) => "SKIP",
            (false, false, true) => "ok",
            (false, false, false) => "FAIL by the kernel",
        };
        record(result);
        config.clock(&format!("{kind} returned {result}"), &descriptor_name(fd));
        if (failed && config.crash) || hit(config.cut) {
            unsafe { libc::_exit(0) };
        }
        Some((answer, if failed { libc::EIO } else { errno }))
    });
    match tracked.flatten() {
        Some((answer, errno)) => {
            if answer != 0 {
                unsafe { *libc::__errno_location() = errno };
            }
            answer
        }
        None if untracked_skipped() => 0,
        None => unsafe { real(fd) },
    }
}

/// When `SYNCFAULT_UNTRACKED` is `skip` at first check, the wrapper simulates a successful sync on untracked
/// descriptors by returning 0.
fn untracked_skipped() -> bool {
    static SKIPPED: OnceLock<bool> = OnceLock::new();
    *SKIPPED.get_or_init(|| std::env::var("SYNCFAULT_UNTRACKED").is_ok_and(|word| word == "skip"))
}

/// Stops the calling thread where `hold.arm` names it and `kind`, until `hold.release` stands.
fn gate(fd: c_int, kind: &str) {
    if BUSY.try_with(|busy| busy.replace(true)).unwrap_or(true) {
        return;
    }
    if let Some(config) = CONFIG.get_or_init(load).as_ref() {
        let arm = config.shadow.join("hold.arm");
        let named = fs::read_to_string(&arm).unwrap_or_default();
        let mut fields = named.split_whitespace();
        let thread = fields.next();
        let own = i64::from(unsafe { libc::gettid() });
        let armed =
            thread == Some("any") || thread.and_then(|text| text.parse::<i64>().ok()) == Some(own);
        let log = || {
            let name = descriptor_name(fd);
            name.ends_with("-wal") || name.ends_with("-journal") || name.ends_with("-shm")
        };
        let fits = || match kind {
            "read" => true,
            "rewrite" | "byte" | "touch" | "fill" => descriptor_name(fd).ends_with("-wal"),
            "spool" => descriptor_name(fd) == "spool.db-wal",
            _ => !log(),
        };
        if armed
            && fields.next() == Some(kind)
            && matches!(config.fid_of_fd(fd), Some((_, false)))
            && fits()
        {
            let release = config.shadow.join("hold.release");
            let _ = fs::remove_file(&arm);
            fs::write(config.shadow.join("hold.reached"), descriptor_name(fd))
                .unwrap_or_else(fatal("write the gate's mark"));
            while !release.exists() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            let _ = fs::remove_file(release);
        }
    }
    let _ = BUSY.try_with(|busy| busy.set(false));
}

type ReadAt = unsafe extern "C" fn(c_int, *mut c_void, size_t, off_t) -> ssize_t;

struct Reads {
    /// `armed` identifies the `arm` contents associated with `count`. A failed read of `arm` clears both
    /// fields.
    armed: String,
    count: usize,
    /// A `cut` returns 0 at this descriptor and offset.
    tail: Option<(c_int, off_t)>,
}

static READS: Mutex<Reads> = Mutex::new(Reads {
    armed: String::new(),
    count: 0,
    tail: None,
});
static READS_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

/// `changed_read` logs and returns injected results, including a pending `cut` end-of-file result. A
/// returned -1 leaves the fault's error number in `errno`.
fn changed_read(
    fd: c_int,
    count: size_t,
    at: off_t,
    read: &dyn Fn(size_t, off_t) -> ssize_t,
    buffer: *mut c_void,
) -> Option<ssize_t> {
    let dir = READS_DIR
        .get_or_init(|| std::env::var_os("SYNCFAULT_READS").map(PathBuf::from))
        .as_ref()?;
    if BUSY.try_with(|busy| busy.replace(true)).unwrap_or(true) {
        return None;
    }
    let answer = selected_read(dir, fd, count, at, read, buffer);
    let _ = BUSY.try_with(|busy| busy.set(false));
    let (done, errno) = answer?;
    if done < 0 {
        unsafe { *libc::__errno_location() = errno };
    }
    Some(done)
}

fn selected_read(
    dir: &Path,
    fd: c_int,
    count: size_t,
    at: off_t,
    read: &dyn Fn(size_t, off_t) -> ssize_t,
    buffer: *mut c_void,
) -> Option<(ssize_t, c_int)> {
    let mut state = READS.lock().unwrap_or_else(PoisonError::into_inner);
    let own = std::process::id();
    let note = |number: usize, answer: &str| {
        let name = descriptor_name(fd);
        let line = format!("{own}\t{name}\t{at}\t{count}\t{number}\t{answer}\n");
        let log = OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("log"));
        let wrote = log.and_then(|mut log| log.write_all(line.as_bytes()));
        wrote.unwrap_or_else(fatal("append to the read fault's log"));
    };
    if state.tail == Some((fd, at)) {
        state.tail = None;
        note(state.count, "end 0");
        return Some((0, 0));
    }
    let Ok(text) = fs::read_to_string(dir.join("arm")) else {
        state.armed.clear();
        state.count = 0;
        return None;
    };
    let mut words = text.split_whitespace();
    let (suffix, kind) = (words.next()?, words.next()?);
    if kind.starts_with("w:") {
        return None;
    }
    let nth: usize = words.next()?.parse().ok()?;
    let rest = words.next()? == "rest";
    let path = fs::read_link(format!("/proc/self/fd/{fd}")).ok()?;
    let (suffix, offset) = match suffix.split_once('@') {
        Some((suffix, offset)) => (suffix, Some(offset.parse::<off_t>().ok()?)),
        None => (suffix, None),
    };
    if !path.to_string_lossy().ends_with(suffix) || offset.is_some_and(|offset| offset != at) {
        return None;
    }
    if state.armed != text {
        state.armed.clone_from(&text);
        state.count = 0;
        state.tail = None;
    }
    state.count += 1;
    let number = state.count;
    if number < nth || (number > nth && !rest) {
        if words.next() == Some("trace") {
            note(number, "pass");
        }
        return None;
    }
    if !rest {
        fs::rename(dir.join("arm"), dir.join("spent"))
            .unwrap_or_else(fatal("rename the read fault's arm"));
    }
    let failed = |errno: c_int| {
        note(number, &format!("errno {errno}"));
        Some((-1, errno))
    };
    match kind {
        "eio" => failed(libc::EIO),
        "zero" => {
            note(number, "end 0");
            Some((0, 0))
        }
        "short" | "cut" => {
            let got = read(count / 2, at);
            let errno = unsafe { *libc::__errno_location() };
            if kind == "cut" && got >= 0 {
                let read = off_t::try_from(got).unwrap_or(0);
                state.tail = Some((fd, at.saturating_add(read)));
            }
            note(number, &format!("{kind} {got}"));
            Some((got, errno))
        }
        "other" | "next" => {
            let span = off_t::try_from(count).ok()?;
            let from = if kind == "other" && at >= span {
                at - span
            } else {
                at + span
            };
            let got = read(count, from);
            let errno = unsafe { *libc::__errno_location() };
            note(number, &format!("{kind} {got}"));
            Some((got, errno))
        }
        flip if flip.starts_with("flip:") => {
            let index: usize = flip.strip_prefix("flip:")?.parse().ok()?;
            let got = read(count, at);
            let errno = unsafe { *libc::__errno_location() };
            if usize::try_from(got).is_ok_and(|got| index < got) {
                // SAFETY: The read above wrote `got` bytes into the caller's buffer, and `index` is below `got`.
                unsafe { *buffer.cast::<u8>().add(index) ^= 2 };
            }
            note(number, &format!("flip {got}"));
            Some((got, errno))
        }
        other => {
            let errno = other.strip_prefix("errno:")?.parse().ok()?;
            failed(errno)
        }
    }
}

/// `read_through` reads `buffer.len()` bytes at `at` through `fd` with the C library's own `pread64`. For a
/// descriptor opened for writing alone it opens the file a second time for the read.
fn read_through(fd: c_int, buffer: &mut [u8], at: u64) -> std::io::Result<usize> {
    let call = real!("pread64", ReadAt);
    let offset =
        off_t::try_from(at).map_err(|_| std::io::Error::from_raw_os_error(libc::EOVERFLOW))?;
    let done = unsafe { call(fd, buffer.as_mut_ptr().cast(), buffer.len(), offset) };
    match usize::try_from(done) {
        Ok(done) => Ok(done),
        Err(_) => {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::EBADF) {
                return Err(error);
            }
            fs::File::open(format!("/proc/self/fd/{fd}"))?.read_at(buffer, at)
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pread(
    fd: c_int,
    buffer: *mut c_void,
    count: size_t,
    at: off_t,
) -> ssize_t {
    gate(fd, "read");
    if count == 1 {
        gate(fd, "byte");
    }
    let call = real!("pread", ReadAt);
    // SAFETY: The caller supplies `buffer` as writable storage for `count` bytes.
    let part = |part: size_t, from: off_t| unsafe { call(fd, buffer, part, from) };
    if let Some(done) = changed_read(fd, count, at, &part, buffer) {
        return done;
    }
    if let Some(done) = direct_read(fd, buffer, count, at) {
        return done;
    }
    unsafe { call(fd, buffer, count, at) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pread64(
    fd: c_int,
    buffer: *mut c_void,
    count: size_t,
    at: off_t,
) -> ssize_t {
    gate(fd, "read");
    if count == 1 {
        gate(fd, "byte");
    }
    let call = real!("pread64", ReadAt);
    // SAFETY: The caller supplies `buffer` as writable storage for `count` bytes.
    let part = |part: size_t, from: off_t| unsafe { call(fd, buffer, part, from) };
    if let Some(done) = changed_read(fd, count, at, &part, buffer) {
        return done;
    }
    if let Some(done) = direct_read(fd, buffer, count, at) {
        return done;
    }
    unsafe { call(fd, buffer, count, at) }
}

type ReadFn = unsafe extern "C" fn(c_int, *mut c_void, size_t) -> ssize_t;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn read(fd: c_int, buffer: *mut c_void, count: size_t) -> ssize_t {
    let call = real!("read", ReadFn);
    if READS_DIR
        .get_or_init(|| std::env::var_os("SYNCFAULT_READS").map(PathBuf::from))
        .is_some()
    {
        let at = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
        let at_offset = real!("pread64", ReadAt);
        // SAFETY: The caller supplies `buffer` as writable storage for `count` bytes.
        let part = |part: size_t, from: off_t| unsafe {
            if from == at {
                return call(fd, buffer, part);
            }
            let got = at_offset(fd, buffer, part, from);
            if got > 0 {
                libc::lseek(fd, off_t::try_from(got).unwrap_or(0), libc::SEEK_CUR);
            }
            got
        };
        if at >= 0
            && let Some(done) = changed_read(fd, count, at, &part, buffer)
        {
            return done;
        }
    }
    unsafe { call(fd, buffer, count) }
}

/// Answers a `pread` through a descriptor that `opened` recorded as direct: the file's dirty pages go into
/// the durable copy, and the bytes come from that copy. Returns `None` for every other descriptor.
fn direct_read(fd: c_int, buffer: *mut c_void, count: size_t, at: off_t) -> Option<ssize_t> {
    let (dev, ino, _) = identity(fd)?;
    let listed = {
        let direct = DIRECT.lock().unwrap_or_else(PoisonError::into_inner);
        direct.contains(&(fd, dev, ino))
    };
    if !listed {
        return None;
    }
    track(|config| {
        if config.cached {
            return None;
        }
        let fid = config.fid(dev, ino)?;
        config.flush(fid, fd);
        let copy = fs::File::open(config.shadow.join(format!("data/{fid}")))
            .unwrap_or_else(fatal("open the durable copy"));
        // SAFETY: the caller of `pread` passes a buffer of `count` writable bytes.
        let into = unsafe { std::slice::from_raw_parts_mut(buffer.cast::<u8>(), count) };
        let (mut have, start) = (0, u64::try_from(at).unwrap_or(0));
        while have < count {
            let got = copy
                .read_at(&mut into[have..], start + have as u64)
                .unwrap_or_else(fatal("read the durable copy"));
            if got == 0 {
                break;
            }
            have += got;
        }
        Some(have as ssize_t)
    })
    .flatten()
}

fn run(program: &Path) {
    let status = std::process::Command::new(program)
        .env_remove("LD_PRELOAD")
        .status()
        .unwrap_or_else(fatal("start a program around the sync"));
    assert!(
        status.success(),
        "syncfault: {} ended with {status}",
        program.display()
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn fsync(fd: c_int) -> c_int {
    sync(
        fd,
        "fsync",
        real!("fsync", unsafe extern "C" fn(c_int) -> c_int),
    )
}

#[unsafe(no_mangle)]
pub extern "C" fn fdatasync(fd: c_int) -> c_int {
    sync(
        fd,
        "fdatasync",
        real!("fdatasync", unsafe extern "C" fn(c_int) -> c_int),
    )
}

fn wrote(fd: c_int, at: Option<u64>, count: u64) {
    track(|config| {
        let Some((fid, false)) = config.fid_of_fd(fd) else {
            return;
        };
        let end = at.map_or_else(
            || u64::try_from(unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) }).unwrap_or(u64::MAX),
            |at| at.saturating_add(count),
        );
        config.dirty(fid, end.saturating_sub(count), end);
    });
}

impl Config {
    fn filled(&self, class: &str, number: usize, call: (&str, &str, u64, u64), mark: &str) {
        let (kind, name, at, count) = call;
        let (own, thread, step) = (std::process::id(), unsafe { libc::gettid() }, self.step());
        self.append(
            "full.log",
            &format!(
                "{own}\t{thread}\t{class}\t{number}\t{kind}\t{name}\t{at}\t{count}\t{step}\t{mark}\n"
            ),
        );
        if let (Some(note), true) = (&self.note, mark != "-") {
            let line =
                format!("F\t{class}{number}\t{kind}\t{name}\t{at}\t{count}\t{mark}\t@{thread}\n");
            Self::noted(note, &line);
        }
    }

    fn noted(note: &Path, line: &str) {
        let file = OpenOptions::new().append(true).create(true).open(note);
        let mut file = file.unwrap_or_else(fatal("open the note file"));
        file.write_all(line.as_bytes())
            .unwrap_or_else(fatal("append to the note file"));
    }
}

fn answered(fd: c_int, kind: &str, at: off_t, count: size_t, done: ssize_t) -> ssize_t {
    let errno = unsafe { *libc::__errno_location() };
    let short = usize::try_from(done).is_ok_and(|done| done < count);
    if short || (done < 0 && errno == libc::ENOSPC) {
        track(|config| {
            if let Some(note) = &config.note {
                let mark = if short {
                    format!("SHORT:{done}")
                } else {
                    "FULL".to_owned()
                };
                let (name, thread) = (descriptor_name(fd), unsafe { libc::gettid() });
                let line = format!("F\tK\t{kind}\t{name}\t{at}\t{count}\t{mark}\t@{thread}\n");
                Config::noted(note, &line);
            }
        });
        unsafe { *libc::__errno_location() = errno };
    }
    done
}

fn room(fd: c_int, kind: &str, at: Option<u64>, count: u64) -> Option<u64> {
    track(|config| {
        if config.full == 0 || !matches!(config.fid_of_fd(fd), Some((_, false))) {
            return None;
        }
        let named = |suffix: &String| descriptor_name(fd).ends_with(suffix.as_str());
        if !config.full_file.as_ref().is_none_or(named) {
            return None;
        }
        let mut found = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe { libc::fstat(fd, found.as_mut_ptr()) } != 0 {
            return None;
        }
        let size = u64::try_from(unsafe { found.assume_init() }.st_size).unwrap_or(0);
        let at = at.unwrap_or_else(|| {
            let appends = unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_APPEND != 0;
            let here = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
            u64::try_from(here)
                .ok()
                .filter(|_| !appends)
                .unwrap_or(size)
        });
        let held = size.div_ceil(BLOCK).saturating_mul(BLOCK);
        if at.saturating_add(count) <= held {
            return None;
        }
        let number = ROOM.fetch_add(1, Ordering::SeqCst) + 1;
        let refused = number == config.full || (config.full_rest && number > config.full);
        let fits = if config.full_fit {
            held.saturating_sub(at)
        } else {
            0
        };
        let mark = match (refused, fits) {
            (false, _) => "-",
            (true, 0) => "FULL",
            (true, _) => "FITS",
        };
        config.filled("W", number, (kind, &descriptor_name(fd), at, count), mark);
        refused.then_some(fits)
    })
    .flatten()
}

fn name_room(kind: &str, entry: &Entry) -> bool {
    let refused = track(|config| {
        if config.full_name == 0 {
            return false;
        }
        let number = NAMES.fetch_add(1, Ordering::SeqCst) + 1;
        let refused = number == config.full_name || (config.full_rest && number > config.full_name);
        let name = entry.name.to_string_lossy();
        let mark = if refused { "FULL" } else { "-" };
        config.filled("N", number, (kind, &name, 0, 0), mark);
        refused
    });
    let refused = refused.unwrap_or(false);
    if refused {
        unsafe { *libc::__errno_location() = libc::ENOSPC };
    }
    refused
}

fn taken(fd: c_int, kind: &str, at: Option<u64>, count: size_t) -> Result<size_t, ssize_t> {
    match room(fd, kind, at, count as u64) {
        None => Ok(count),
        Some(0) => {
            unsafe { *libc::__errno_location() = libc::ENOSPC };
            Err(-1)
        }
        Some(fits) => Ok(usize::try_from(fits).unwrap_or(count).min(count)),
    }
}

fn cut(fd: c_int, start: u64, end: u64) {
    track(|config| {
        if let Some((fid, false)) = config.fid_of_fd(fd) {
            config.dirty(fid, start, end);
        }
    });
}

type WriteFn = unsafe extern "C" fn(c_int, *const c_void, size_t) -> ssize_t;
type WriteAt = unsafe extern "C" fn(c_int, *const c_void, size_t, off_t) -> ssize_t;
type Truncate = unsafe extern "C" fn(c_int, off_t) -> c_int;

static WRITES: Mutex<(String, usize)> = Mutex::new((String::new(), 0));

fn changed_write(
    fd: c_int,
    bytes: &[u8],
    at: off_t,
    write: &dyn Fn(&[u8], off_t) -> ssize_t,
) -> Option<ssize_t> {
    let dir = READS_DIR
        .get_or_init(|| std::env::var_os("SYNCFAULT_READS").map(PathBuf::from))
        .as_ref()?;
    if BUSY.try_with(|busy| busy.replace(true)).unwrap_or(true) {
        return None;
    }
    let answer = selected_write(dir, fd, bytes, at, write);
    let _ = BUSY.try_with(|busy| busy.set(false));
    let (done, errno) = answer?;
    if done < 0 {
        unsafe { *libc::__errno_location() = errno };
    }
    Some(done)
}

fn selected_write(
    dir: &Path,
    fd: c_int,
    bytes: &[u8],
    at: off_t,
    write: &dyn Fn(&[u8], off_t) -> ssize_t,
) -> Option<(ssize_t, c_int)> {
    let mut state = WRITES.lock().unwrap_or_else(PoisonError::into_inner);
    let text = fs::read_to_string(dir.join("arm")).ok()?;
    let mut words = text.split_whitespace();
    let (suffix, kind) = (words.next()?, words.next()?);
    let kind = kind.strip_prefix("w:")?;
    let nth: usize = words.next()?.parse().ok()?;
    let rest = words.next()? == "rest";
    let path = fs::read_link(format!("/proc/self/fd/{fd}")).ok()?;
    let (suffix, offset) = match suffix.split_once('@') {
        Some((suffix, offset)) => (suffix, Some(offset.parse::<off_t>().ok()?)),
        None => (suffix, None),
    };
    if !path.to_string_lossy().ends_with(suffix) || offset.is_some_and(|offset| offset != at) {
        return None;
    }
    if state.0 != text {
        state.0.clone_from(&text);
        state.1 = 0;
    }
    state.1 += 1;
    let (number, count) = (state.1, bytes.len());
    let note = |answer: &str| {
        let (own, name) = (std::process::id(), descriptor_name(fd));
        let line = format!("{own}\t{name}\t{at}\t{count}\t{number}\t{answer}\n");
        let log = OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("log"));
        let wrote = log.and_then(|mut log| log.write_all(line.as_bytes()));
        wrote.unwrap_or_else(fatal("append to the write fault's log"));
    };
    if number < nth || (number > nth && !rest) {
        if words.next() == Some("trace") {
            note("pass");
        }
        return None;
    }
    if !rest {
        fs::rename(dir.join("arm"), dir.join("spent"))
            .unwrap_or_else(fatal("rename the write fault's arm"));
    }
    let through = |bytes: &[u8], to: off_t, word: &str| {
        let got = write(bytes, to);
        let errno = unsafe { *libc::__errno_location() };
        note(&format!("{word} {got}"));
        Some((got, errno))
    };
    match kind {
        "eio" => {
            note("errno 5");
            Some((-1, libc::EIO))
        }
        "drop" => {
            note("drop");
            Some((ssize_t::try_from(count).ok()?, 0))
        }
        "short" => through(&bytes[..count / 2], at, "short"),
        "other" => {
            let span = off_t::try_from(count).ok()?;
            let to = if at >= span { at - span } else { at + span };
            through(bytes, to, "other")
        }
        flip => {
            let index: usize = flip.strip_prefix("flip:")?.parse().ok()?;
            let mut changed = bytes.to_vec();
            if let Some(byte) = changed.get_mut(index) {
                *byte ^= 2;
            }
            through(&changed, at, "flip")
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn write(fd: c_int, buffer: *const c_void, count: size_t) -> ssize_t {
    let _ = event(fd, "write", -1, count as u64);
    let count = match taken(fd, "write", None, count) {
        Ok(count) => count,
        Err(answer) => return answer,
    };
    let done = {
        let call = real!("write", WriteFn);
        unsafe { call(fd, buffer, count) }
    };
    let done = answered(fd, "write", -1, count, done);
    if let Ok(done @ 1..) = u64::try_from(done) {
        wrote(fd, None, done);
    }
    done
}

fn wrote_at(done: ssize_t, fd: c_int, at: off_t) -> ssize_t {
    if let (Ok(done @ 1..), Ok(at)) = (u64::try_from(done), u64::try_from(at)) {
        wrote(fd, Some(at), done);
    }
    done
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pwrite(
    fd: c_int,
    buffer: *const c_void,
    count: size_t,
    at: off_t,
) -> ssize_t {
    gate(fd, "copy");
    gate(fd, "rewrite");
    gate(fd, "touch");
    gate(fd, "spool");
    if count == 24 && ends_inside(fd, at) {
        gate(fd, "fill");
    }
    cut_behind_log_writes(fd, "pwrite", Some((at, count)));
    if count > 0 {
        let call = real!("pwrite", WriteAt);
        // SAFETY: The caller supplies `buffer` as `count` readable bytes, and `count` is above 0.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), count) };
        let part =
            |bytes: &[u8], to: off_t| unsafe { call(fd, bytes.as_ptr().cast(), bytes.len(), to) };
        if let Some(done) = changed_write(fd, bytes, at, &part) {
            return done;
        }
    }
    if event(fd, "pwrite", at, count as u64) || refused_header(fd, at, count) {
        return -1;
    }
    let count = match taken(fd, "pwrite", u64::try_from(at).ok(), count) {
        Ok(count) => count,
        Err(answer) => return answer,
    };
    wrote_at(
        {
            let call = real!("pwrite", WriteAt);
            answered(fd, "pwrite", at, count, unsafe {
                call(fd, buffer, count, at)
            })
        },
        fd,
        at,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn pwrite64(
    fd: c_int,
    buffer: *const c_void,
    count: size_t,
    at: off_t,
) -> ssize_t {
    gate(fd, "copy");
    gate(fd, "rewrite");
    gate(fd, "touch");
    gate(fd, "spool");
    if count == 24 && ends_inside(fd, at) {
        gate(fd, "fill");
    }
    cut_behind_log_writes(fd, "pwrite", Some((at, count)));
    if count > 0 {
        let call = real!("pwrite64", WriteAt);
        // SAFETY: The caller supplies `buffer` as `count` readable bytes, and `count` is above 0.
        let bytes = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), count) };
        let part =
            |bytes: &[u8], to: off_t| unsafe { call(fd, bytes.as_ptr().cast(), bytes.len(), to) };
        if let Some(done) = changed_write(fd, bytes, at, &part) {
            return done;
        }
    }
    if event(fd, "pwrite", at, count as u64) || refused_header(fd, at, count) {
        return -1;
    }
    let count = match taken(fd, "pwrite", u64::try_from(at).ok(), count) {
        Ok(count) => count,
        Err(answer) => return answer,
    };
    wrote_at(
        {
            let call = real!("pwrite64", WriteAt);
            answered(fd, "pwrite", at, count, unsafe {
                call(fd, buffer, count, at)
            })
        },
        fd,
        at,
    )
}

fn truncated(done: c_int, fd: c_int, length: off_t) -> c_int {
    if let (0, Ok(length)) = (done, u64::try_from(length)) {
        cut(fd, length, u64::MAX);
    }
    done
}

static BRACKETED: AtomicUsize = AtomicUsize::new(0);

/// Runs `call`, the truncation of `fd`, between the two programs of `around` where this is the first
/// truncation of a main file behind sync call `fail`, and logs the kernel's answer.
fn bracketed(fd: c_int, call: impl FnOnce() -> c_int) -> c_int {
    let chosen = track(|config| {
        let (before, after) = config.around.as_ref().filter(|_| config.truncation)?;
        let name = descriptor_name(fd);
        let main = !name.ends_with("-wal") && !name.ends_with("-journal");
        let due = CALLS.load(Ordering::SeqCst) == config.fail && main;
        let first = due && matches!(config.fid_of_fd(fd), Some((_, false)));
        (first && BRACKETED.swap(1, Ordering::SeqCst) == 0).then(|| (before.clone(), after.clone()))
    });
    let Some((before, after)) = chosen.flatten() else {
        return call();
    };
    run(&before);
    let done = call();
    let errno = unsafe { *libc::__errno_location() };
    run(&after);
    track(|config| {
        let result = if done == 0 {
            "ok"
        } else {
            "FAIL by the kernel"
        };
        let (name, step) = (descriptor_name(fd), config.step());
        config.append(
            "sync.log",
            &format!("-\tftruncate\tfile\t{name}\t{step}\t{result}\n"),
        );
    });
    unsafe { *libc::__errno_location() = errno };
    done
}

/// At the count `SYNCFAULT_CUT_LOG_WRITES` the process exits before its next sync or non-header `pwrite` of
/// a tracked log. A header `pwrite` restarts the count.
fn cut_behind_log_writes(fd: c_int, kind: &str, write: Option<(off_t, size_t)>) {
    track(|config| {
        let Some(wanted) = config.cut_log_writes else {
            return;
        };
        let name = descriptor_name(fd);
        let selected = name.ends_with("-wal") && name.ends_with(config.cut_log.as_str());
        if !selected || !matches!(config.fid_of_fd(fd), Some((_, false))) {
            return;
        }
        if write == Some((0, 32)) {
            LOG_WRITES.store(1, Ordering::SeqCst);
            return;
        }
        let seen = LOG_WRITES.load(Ordering::SeqCst);
        if seen == 0 {
            return;
        }
        if seen - 1 == wanted {
            let step = config.step();
            config.append(
                "sync.log",
                &format!("-\t{kind}\tfile\t{name}\t{step}\tCUT ahead\n"),
            );
            unsafe { libc::_exit(0) };
        }
        if write.is_some() {
            LOG_WRITES.store(seen + 1, Ordering::SeqCst);
        }
    });
}

fn refused_header(fd: c_int, at: off_t, count: size_t) -> bool {
    let refused = track(|config| {
        let name = descriptor_name(fd);
        let log = name.ends_with("-wal") && matches!(config.fid_of_fd(fd), Some((_, false)));
        let numbered = config.fail_header != 0 || config.cut_header != 0;
        if !numbered || at != 0 || count != 32 || !log {
            return false;
        }
        let number = HEADERS.fetch_add(1, Ordering::SeqCst) + 1;
        let cut = number == config.cut_header;
        if !cut && number != config.fail_header {
            return false;
        }
        let (step, result) = (config.step(), if cut { "CUT ahead" } else { "FAIL" });
        config.append(
            "sync.log",
            &format!("-\tpwrite\tfile\t{name}\t{step}\t{result}\n"),
        );
        if cut {
            unsafe { libc::_exit(0) };
        }
        true
    });
    let refused = refused.unwrap_or(false);
    if refused {
        unsafe { *libc::__errno_location() = libc::EIO };
    }
    refused
}

fn refused_truncation(fd: c_int, length: off_t) -> bool {
    let refused = track(|config| {
        let name = descriptor_name(fd);
        let log = name.ends_with("-wal") && matches!(config.fid_of_fd(fd), Some((_, false)));
        if config.fail_truncation == 0 || length != 0 || !log {
            return false;
        }
        let number = TRUNCATIONS.fetch_add(1, Ordering::SeqCst) + 1;
        if number != config.fail_truncation {
            return false;
        }
        let step = config.step();
        config.append(
            "sync.log",
            &format!("-\tftruncate\tfile\t{name}\t{step}\tFAIL\n"),
        );
        true
    });
    let refused = refused.unwrap_or(false);
    if refused {
        unsafe { *libc::__errno_location() = libc::EIO };
    }
    refused
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ftruncate(fd: c_int, length: off_t) -> c_int {
    if event(fd, "ftruncate", length, 0) || refused_truncation(fd, length) {
        return -1;
    }
    truncated(
        bracketed(fd, || {
            let call = real!("ftruncate", Truncate);
            unsafe { call(fd, length) }
        }),
        fd,
        length,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ftruncate64(fd: c_int, length: off_t) -> c_int {
    if event(fd, "ftruncate", length, 0) || refused_truncation(fd, length) {
        return -1;
    }
    truncated(
        bracketed(fd, || {
            let call = real!("ftruncate64", Truncate);
            unsafe { call(fd, length) }
        }),
        fd,
        length,
    )
}

fn allocated(done: c_int, fd: c_int, at: off_t, length: off_t) -> c_int {
    if let (0, Ok(at), Ok(length)) = (done, u64::try_from(at), u64::try_from(length)) {
        cut(fd, at, at.saturating_add(length));
    }
    done
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fallocate(fd: c_int, mode: c_int, at: off_t, length: off_t) -> c_int {
    type Real = unsafe extern "C" fn(c_int, c_int, off_t, off_t) -> c_int;
    let span = (u64::try_from(at).ok(), u64::try_from(length).unwrap_or(0));
    if room(fd, "fallocate", span.0, span.1).is_some() {
        unsafe { *libc::__errno_location() = libc::ENOSPC };
        return -1;
    }
    allocated(
        {
            let call = real!("fallocate", Real);
            unsafe { call(fd, mode, at, length) }
        },
        fd,
        at,
        length,
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_fallocate(fd: c_int, at: off_t, length: off_t) -> c_int {
    type Real = unsafe extern "C" fn(c_int, off_t, off_t) -> c_int;
    let span = (u64::try_from(at).ok(), u64::try_from(length).unwrap_or(0));
    if room(fd, "fallocate", span.0, span.1).is_some() {
        return libc::ENOSPC;
    }
    allocated(
        {
            let call = real!("posix_fallocate", Real);
            unsafe { call(fd, at, length) }
        },
        fd,
        at,
        length,
    )
}

fn place(at: c_int, path: *const c_char) -> Option<(PathBuf, OsString)> {
    if path.is_null() {
        return None;
    }
    let path = Path::new(OsStr::from_bytes(
        unsafe { CStr::from_ptr(path) }.to_bytes(),
    ));
    let full = if path.is_absolute() || at == libc::AT_FDCWD {
        path.to_owned()
    } else {
        PathBuf::from(format!("/proc/self/fd/{at}")).join(path)
    };
    let name = full.file_name()?.to_owned();
    let parent = match full.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_owned(),
        _ => PathBuf::from("."),
    };
    Some((parent, name))
}

struct Entry {
    parent: u64,
    path: PathBuf,
    name: OsString,
    held: Option<(u64, bool)>,
    stood: bool,
}

fn entry(at: c_int, path: *const c_char) -> Option<Entry> {
    track(|config| {
        let (parent, name) = place(at, path)?;
        let (owner, true) = config.fid_of_path(&fs::canonicalize(&parent).ok()?)? else {
            return None;
        };
        let path = parent.join(&name);
        Some(Entry {
            parent: owner,
            held: config.fid_of_path(&path),
            stood: fs::symlink_metadata(&path).is_ok(),
            path,
            name,
        })
    })
    .flatten()
}

fn made(entry: &Entry) {
    track(|config| {
        if let Ok(found) = fs::symlink_metadata(&entry.path) {
            let fid = config.enroll(found.dev(), found.ino());
            config.added(entry.parent, fid, found.is_dir(), &entry.name);
        }
    });
}

fn gone(entry: &Entry) {
    track(|config| {
        config.clock("unlink", &entry.name.to_string_lossy());
        config.removed(entry.parent, &entry.name);
    });
}

/// The flags of the real call: where the library models the page cache, an open drops `O_DIRECT`.
fn plain(flags: c_int) -> c_int {
    let modeled = CONFIG.get_or_init(load).as_ref();
    if modeled.is_some_and(|config| !config.kernel) {
        flags & !libc::O_DIRECT
    } else {
        flags
    }
}

fn opened(
    at: c_int,
    path: *const c_char,
    flags: c_int,
    call: impl FnOnce(c_int) -> c_int,
) -> c_int {
    let before = if flags & (libc::O_CREAT | libc::O_TRUNC) == 0 {
        None
    } else {
        entry(at, path)
    };
    let makes = |entry: &Entry| flags & libc::O_CREAT != 0 && !entry.stood;
    if before
        .as_ref()
        .is_some_and(|entry| makes(entry) && name_room("create", entry))
    {
        return -1;
    }
    let fd = call(plain(flags));
    if let (Some(entry), true) = (before, fd >= 0) {
        if !entry.stood {
            made(&entry);
        } else if flags & libc::O_TRUNC != 0 {
            cut(fd, 0, u64::MAX);
        }
    }
    if fd >= 0 {
        // A descriptor's number names a new file once its earlier file is closed. The list's lock is
        // free during `track`, whose own opens come back through this function.
        let listed = || DIRECT.lock().unwrap_or_else(PoisonError::into_inner);
        listed().retain(|held| held.0 != fd);
        let modeled = flags != plain(flags);
        let tracked = modeled && track(|config| config.fid_of_fd(fd).is_some()).unwrap_or(false);
        if let (true, Some((dev, ino, false))) = (tracked, identity(fd)) {
            listed().push((fd, dev, ino));
        }
        evict(fd, flags);
    }
    fd
}

type Advise = unsafe extern "C" fn(c_int, off_t, off_t, c_int) -> c_int;

fn advised(fd: c_int, advice: c_int) {
    if advice != libc::POSIX_FADV_DONTNEED {
        return;
    }
    track(|config| {
        let Some((fid, false)) = config.fid_of_fd(fd) else {
            return;
        };
        let (own, name) = (std::process::id(), descriptor_name(fd));
        if std::env::var("SYNCFAULT_ADVICE").as_deref() == Ok("keep") {
            config.append("advice.log", &format!("{own}\t{name}\tkept\n"));
            return;
        }
        fs::write(config.shadow.join(format!("evict.{fid}")), "")
            .unwrap_or_else(fatal("write the eviction mark"));
        config.append("advice.log", &format!("{own}\t{name}\tmarked\n"));
    });
}

fn evict(fd: c_int, flags: c_int) {
    track(|config| {
        let Some((fid, false)) = config.fid_of_fd(fd) else {
            return;
        };
        let mark = config.shadow.join(format!("evict.{fid}"));
        if !mark.exists() {
            return;
        }
        let name = descriptor_name(fd);
        let second = if flags & libc::O_ACCMODE != libc::O_RDONLY {
            None
        } else if name.ends_with("-wal") {
            let opened = OpenOptions::new()
                .write(true)
                .open(format!("/proc/self/fd/{fd}"));
            Some(opened.unwrap_or_else(fatal("open the log for the eviction")))
        } else {
            return;
        };
        let through = second.as_ref().map_or(fd, std::os::fd::AsRawFd::as_raw_fd);
        let marks = fs::read_to_string(config.shadow.join(format!("dirty/{fid}")));
        let dirty: Vec<(u64, u64)> = marks
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let mut bounds = line.split(' ').filter_map(|text| text.parse::<u64>().ok());
                Some((bounds.next()?, bounds.next()?))
            })
            .collect();
        let length = fs::metadata(format!("/proc/self/fd/{fd}"))
            .unwrap_or_else(fatal("read the live length"))
            .len();
        let copy = fs::File::open(config.shadow.join(format!("data/{fid}"))).ok();
        let span = usize::try_from(config.page).unwrap_or(4096);
        let (mut held, mut live) = (vec![0_u8; span], vec![0_u8; span]);
        let (mut at, mut changed) = (0_u64, 0_usize);
        let write = real!("pwrite64", WriteAt);
        while at < length {
            let end = at.saturating_add(config.page).min(length);
            let want = usize::try_from(end - at).unwrap_or(span);
            let clean = !dirty.iter().any(|&(first, last)| first < end && at < last);
            if clean {
                held[..want].fill(0);
                let mut have = 0;
                while let Some(copy) = copy.as_ref().filter(|_| have < want) {
                    let got = copy
                        .read_at(&mut held[have..want], at + have as u64)
                        .unwrap_or_else(fatal("read the durable copy"));
                    if got == 0 {
                        break;
                    }
                    have += got;
                }
                let got = read_through(fd, &mut live[..want], at)
                    .unwrap_or_else(fatal("read a clean page"));
                if got != want || live[..want] != held[..want] {
                    let to = off_t::try_from(at).unwrap_or_else(fatal("a page's offset"));
                    // SAFETY: `held` holds `want` readable bytes, and `through` stays open across the call.
                    let done = unsafe { write(through, held.as_ptr().cast(), want, to) };
                    assert!(
                        usize::try_from(done) == Ok(want),
                        "syncfault: the eviction wrote {done} of {want} bytes"
                    );
                    changed += 1;
                }
            }
            at = end;
        }
        let _ = fs::remove_file(mark);
        let own = std::process::id();
        config.append(
            "advice.log",
            &format!("{own}\t{name}\tevicted\t{changed}\t{length}\n"),
        );
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_fadvise(
    fd: c_int,
    at: off_t,
    length: off_t,
    advice: c_int,
) -> c_int {
    let call = real!("posix_fadvise", Advise);
    let answer = unsafe { call(fd, at, length, advice) };
    if answer == 0 {
        advised(fd, advice);
    }
    answer
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_fadvise64(
    fd: c_int,
    at: off_t,
    length: off_t,
    advice: c_int,
) -> c_int {
    let call = real!("posix_fadvise64", Advise);
    let answer = unsafe { call(fd, at, length, advice) };
    if answer == 0 {
        advised(fd, advice);
    }
    answer
}

type Open = unsafe extern "C" fn(*const c_char, c_int, c_uint) -> c_int;
type OpenAt = unsafe extern "C" fn(c_int, *const c_char, c_int, c_uint) -> c_int;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn open(path: *const c_char, flags: c_int, mut rest: ...) -> c_int {
    let mode = unsafe { rest.next_arg::<c_uint>() };
    opened(libc::AT_FDCWD, path, flags, |flags| {
        let call = real!("open", Open);
        unsafe { call(path, flags, mode) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn open64(path: *const c_char, flags: c_int, mut rest: ...) -> c_int {
    let mode = unsafe { rest.next_arg::<c_uint>() };
    opened(libc::AT_FDCWD, path, flags, |flags| {
        let call = real!("open64", Open);
        unsafe { call(path, flags, mode) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openat(
    at: c_int,
    path: *const c_char,
    flags: c_int,
    mut rest: ...
) -> c_int {
    let mode = unsafe { rest.next_arg::<c_uint>() };
    opened(at, path, flags, |flags| {
        let call = real!("openat", OpenAt);
        unsafe { call(at, path, flags, mode) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn openat64(
    at: c_int,
    path: *const c_char,
    flags: c_int,
    mut rest: ...
) -> c_int {
    let mode = unsafe { rest.next_arg::<c_uint>() };
    opened(at, path, flags, |flags| {
        let call = real!("openat64", OpenAt);
        unsafe { call(at, path, flags, mode) }
    })
}

type Control = unsafe extern "C" fn(c_int, c_int, usize) -> c_int;

/// With `SYNCFAULT_NO_LEASE` set, `no_lease` returns true for an `F_SETLEASE` command whose argument is not
/// `F_UNLCK` and sets `errno` to `EINVAL`.
fn no_lease(command: c_int, argument: usize) -> bool {
    let asked = command == libc::F_SETLEASE && argument != libc::F_UNLCK as usize;
    let refused = asked && std::env::var_os("SYNCFAULT_NO_LEASE").is_some();
    if refused {
        unsafe { *libc::__errno_location() = libc::EINVAL };
    }
    refused
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fcntl(fd: c_int, command: c_int, mut rest: ...) -> c_int {
    let argument = unsafe { rest.next_arg::<usize>() };
    if no_lease(command, argument) {
        return -1;
    }
    let call = real!("fcntl", Control);
    unsafe { call(fd, command, argument) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn fcntl64(fd: c_int, command: c_int, mut rest: ...) -> c_int {
    let argument = unsafe { rest.next_arg::<usize>() };
    if no_lease(command, argument) {
        return -1;
    }
    let call = real!("fcntl64", Control);
    unsafe { call(fd, command, argument) }
}

fn dropped(at: c_int, path: *const c_char, call: impl FnOnce() -> c_int) -> c_int {
    let before = entry(at, path);
    let done = call();
    if let (Some(entry), 0) = (before, done) {
        gone(&entry);
    }
    done
}

fn created(at: c_int, path: *const c_char, call: impl FnOnce() -> c_int) -> c_int {
    let before = entry(at, path);
    if before
        .as_ref()
        .is_some_and(|entry| name_room("mkdir", entry))
    {
        return -1;
    }
    let done = call();
    if let (Some(entry), 0) = (before, done) {
        made(&entry);
    }
    done
}

fn linked(at: c_int, path: *const c_char, call: impl FnOnce() -> c_int) -> c_int {
    let before = entry(at, path);
    if before
        .as_ref()
        .is_some_and(|entry| name_room("link", entry))
    {
        return -1;
    }
    let done = call();
    if let (Some(entry), 0) = (before, done) {
        track(|config| {
            if let Some((fid, dir)) = config.fid_of_path(&entry.path) {
                config.added(entry.parent, fid, dir, &entry.name);
            }
        });
    }
    done
}

fn moved(
    from: (c_int, *const c_char),
    to: (c_int, *const c_char),
    call: impl FnOnce() -> c_int,
) -> c_int {
    let (old, new) = (entry(from.0, from.1), entry(to.0, to.1));
    if new.as_ref().is_some_and(|entry| name_room("rename", entry)) {
        return -1;
    }
    let done = call();
    if done == 0 {
        if let Some(old) = &old {
            gone(old);
        }
        if let (Some(new), Some((fid, dir))) = (new, old.and_then(|old| old.held)) {
            track(|config| config.added(new.parent, fid, dir, &new.name));
        }
    }
    done
}

type OnePath = unsafe extern "C" fn(*const c_char) -> c_int;
type TwoPaths = unsafe extern "C" fn(*const c_char, *const c_char) -> c_int;
type PathMode = unsafe extern "C" fn(*const c_char, mode_t) -> c_int;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unlink(path: *const c_char) -> c_int {
    dropped(libc::AT_FDCWD, path, || {
        let call = real!("unlink", OnePath);
        unsafe { call(path) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rmdir(path: *const c_char) -> c_int {
    dropped(libc::AT_FDCWD, path, || {
        let call = real!("rmdir", OnePath);
        unsafe { call(path) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn unlinkat(at: c_int, path: *const c_char, flags: c_int) -> c_int {
    type Real = unsafe extern "C" fn(c_int, *const c_char, c_int) -> c_int;
    dropped(at, path, || {
        let call = real!("unlinkat", Real);
        unsafe { call(at, path, flags) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkdir(path: *const c_char, mode: mode_t) -> c_int {
    created(libc::AT_FDCWD, path, || {
        let call = real!("mkdir", PathMode);
        unsafe { call(path, mode) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn mkdirat(at: c_int, path: *const c_char, mode: mode_t) -> c_int {
    type Real = unsafe extern "C" fn(c_int, *const c_char, mode_t) -> c_int;
    created(at, path, || {
        let call = real!("mkdirat", Real);
        unsafe { call(at, path, mode) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn link(old: *const c_char, new: *const c_char) -> c_int {
    linked(libc::AT_FDCWD, new, || {
        let call = real!("link", TwoPaths);
        unsafe { call(old, new) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn linkat(
    from: c_int,
    old: *const c_char,
    to: c_int,
    new: *const c_char,
    flags: c_int,
) -> c_int {
    type Real = unsafe extern "C" fn(c_int, *const c_char, c_int, *const c_char, c_int) -> c_int;
    linked(to, new, || {
        let call = real!("linkat", Real);
        unsafe { call(from, old, to, new, flags) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rename(old: *const c_char, new: *const c_char) -> c_int {
    let at = libc::AT_FDCWD;
    moved((at, old), (at, new), || {
        let call = real!("rename", TwoPaths);
        unsafe { call(old, new) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn renameat(
    from: c_int,
    old: *const c_char,
    to: c_int,
    new: *const c_char,
) -> c_int {
    type Real = unsafe extern "C" fn(c_int, *const c_char, c_int, *const c_char) -> c_int;
    moved((from, old), (to, new), || {
        let call = real!("renameat", Real);
        unsafe { call(from, old, to, new) }
    })
}
