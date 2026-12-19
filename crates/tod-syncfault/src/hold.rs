//! `tod-solehold` measures proofs that one process alone holds a store's file.
//!
//! A store's file is an engine file in write-ahead-log mode: the main file, its log (`-wal`) and the log's
//! shared index (`-shm`). Each command runs in a process of its own.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, DeliveryKey, EventKind, ScopeId, SourceId, Subject, SubjectId, SubjectKind,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

const AT: u64 = 1_700_000_000_000;
/// The first of the engine's lock bytes in a main file: the pending byte. The reserved byte and the 510
/// bytes of the shared range follow it.
const PENDING: i64 = 0x4000_0000;
const MAIN_LOCKS: i64 = 512;
/// The engine's eight log locks start at byte 120 of an index file.
const INDEX_LOCKS: i64 = 120;
/// A process holds a read lock on byte 128 of an index file while it has the index open.
const INDEX_OPEN: i64 = 128;
const INDEX_SPAN: i64 = INDEX_OPEN - INDEX_LOCKS + 1;
const NO_CHECKPOINT: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let texts: Vec<&str> = args.iter().map(String::as_str).collect();
    match texts.as_slice() {
        ["make", store, dir, count] => make(store, Path::new(dir), count.parse().expect("a count")),
        ["holder", file, state] => holder(Path::new(file), state),
        ["prove", candidate, file, rest @ ..] => prove(candidate, Path::new(file), rest),
        ["cached", file] => {
            for path in [
                sidecar(Path::new(file), "-wal"),
                sidecar(Path::new(file), "-shm"),
            ] {
                println!("{}", cached(&path));
            }
            ExitCode::SUCCESS
        }
        ["fill", file, bytes, state] => fill(Path::new(file), bytes.parse().expect("bytes"), state),
        ["advise", file, rounds, state] => {
            advise_rounds(Path::new(file), rounds.parse().expect("rounds"), state)
        }
        ["locks", file] => {
            print!("{}", locks(Path::new(file)));
            ExitCode::SUCCESS
        }
        ["check", file] => {
            let checked = engine(Path::new(file)).and_then(|connection| {
                connection.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0))
            });
            say(&format!("CHECK {checked:?}"));
            ExitCode::SUCCESS
        }
        ["watch", dir, stop] => watch(Path::new(dir), Path::new(stop)),
        _ => {
            eprintln!(
                "usage: tod-solehold make STORE DIR COUNT | holder FILE STATE | prove CANDIDATE FILE \
                 [--self] [--hold all|files] [--through] [--leased-open] [--gate PATH] [--open STORE DIR] | \
                 cached FILE | fill FILE BYTES clean|dirty | advise FILE ROUNDS clean|dirty | locks FILE | \
                 check FILE | watch DIR STOP"
            );
            ExitCode::from(2)
        }
    }
}

fn sidecar(main: &Path, suffix: &str) -> PathBuf {
    let mut name = main.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn now() -> u128 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.expect("a clock behind 1970").as_nanos()
}

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{line}")
        .and_then(|()| out.flush())
        .expect("write a line");
}

fn wait_for_line() -> String {
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    line.trim().to_owned()
}

fn scope() -> ScopeId {
    ScopeId::mint(Timestamp::from_millis(AT), 1).expect("an id time inside the id range")
}

fn subject(draw: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    let scope = scope();
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn body(n: u64) -> Vec<u8> {
    let turn = usize::try_from(n).unwrap_or(0);
    let mut bytes: Vec<u8> = (0..3_000)
        .map(|at| ((at * 31 + turn * 7) % 251) as u8)
        .collect();
    for (byte, stamp) in bytes.iter_mut().zip(n.to_le_bytes()) {
        *byte = stamp;
    }
    bytes
}

enum Held {
    Records(SqliteStore),
    Blobs(FsBlobStore),
    Spool(IntakeSpool),
}

/// `held` creates the store under `dir` where its directory is absent and opens it where it stands.
fn held(store: &str, dir: &Path) -> Result<Held, String> {
    let text = |error: &dyn std::fmt::Debug| format!("{error:?}");
    match store {
        "records" => {
            let (path, clock) = (
                dir.join("records"),
                Arc::new(tod_store_sqlite::system_clock),
            );
            let found = if path.exists() {
                SqliteStore::open(&path, clock)
            } else {
                SqliteStore::create(&path, clock)
            };
            let found = found.map_err(|error| text(&error))?;
            match found.fault() {
                Some(fault) => Err(text(&fault)),
                None => Ok(Held::Records(found)),
            }
        }
        "spool" => {
            let path = dir.join("spool");
            let found = if path.exists() {
                IntakeSpool::open(&path)
            } else {
                IntakeSpool::create(&path, Timestamp::from_millis(AT))
            };
            found.map(Held::Spool).map_err(|error| text(&error))
        }
        _ => {
            let path = dir.join("blobs");
            let found = if path.exists() {
                FsBlobStore::open(&path)
            } else {
                FsBlobStore::create(&path, Durability::Full)
            };
            found.map(Held::Blobs).map_err(|error| text(&error))
        }
    }
}

impl Held {
    fn put(&self, n: u64) -> Result<(), String> {
        let text = |error: &dyn std::fmt::Debug| format!("{error:?}");
        match self {
            Self::Records(store) => {
                let put = Transaction::new().put(subject(u128::from(n) + 1), Expect::Absent);
                store.commit(put).map_err(|error| text(&error))
            }
            Self::Blobs(store) => {
                let put = store.put(CompartmentId::of(scope()), &body(n));
                put.map(|_| ()).map_err(|error| text(&error))
            }
            Self::Spool(store) => {
                let kind = EventKind::new("note").expect("a valid kind");
                let key = DeliveryKey::new(&format!("p{n}")).expect("a valid key");
                let arrival = Arrival::new(key, kind, Vec::new(), body(n));
                let source = SourceId::new("feed").expect("a valid source");
                let put = store.append(&source, &arrival);
                put.map(|_| ()).map_err(|error| text(&error))
            }
        }
    }
}

fn main_file(store: &str, dir: &Path) -> PathBuf {
    match store {
        "records" => dir.join("records").join(tod_store_sqlite::FILE_NAME),
        "spool" => dir.join("spool").join(tod_intake_spool::FILE_NAME),
        _ => {
            let entries = fs::read_dir(dir.join("blobs")).expect("list the blob store's root");
            let mut files = entries.flatten().map(|entry| entry.path());
            let found = files.find(|path| path.extension().is_some_and(|ext| ext == "db"));
            found.expect("a compartment's file")
        }
    }
}

/// `make` puts `count` times into the store and prints `READY`. A line on its input closes the store's
/// handle; a kill leaves the store as the dead process held it.
fn make(store: &str, dir: &Path, count: u64) -> ExitCode {
    let held = held(store, dir).expect("the store through its adapter");
    for n in 0..count {
        held.put(n).expect("a put");
    }
    say(&format!("FILE {}", main_file(store, dir).display()));
    say("READY");
    let _ = wait_for_line();
    drop(held);
    ExitCode::SUCCESS
}

const COUNT: &str = "SELECT count(*) FROM main.sqlite_schema";

fn count(connection: &Connection) -> rusqlite::Result<i64> {
    connection.query_row(COUNT, [], |row| row.get(0))
}

/// `touch` commits one row written again with its own value, which appends frames to the log and changes
/// no value.
fn touch(connection: &Connection) -> rusqlite::Result<()> {
    let table: String = connection.query_row(
        "SELECT name FROM main.sqlite_schema WHERE type = 'table' AND name IN ('meta', 'base')",
        [],
        |row| row.get(0),
    )?;
    connection.execute_batch(&format!("UPDATE main.{table} SET id = id"))
}

fn engine(file: &Path) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(file, flags)?;
    let wait = std::env::var("SOLEHOLD_BUSY_MS").ok();
    let wait = wait.and_then(|text| text.parse().ok()).unwrap_or(0);
    connection.busy_timeout(Duration::from_millis(wait))?;
    Ok(connection)
}

/// `holder` opens `file` through the engine, reaches `state` and prints `READY`. Then each line of its
/// input is one act: `read` runs a read, `touch` commits a write, `quit` closes the connection and ends.
fn holder(file: &Path, state: &str) -> ExitCode {
    if state == "reader" {
        let _open = File::open(file).expect("open the file to read");
        say(&format!("READY {}", now()));
        let _ = wait_for_line();
        return ExitCode::SUCCESS;
    }
    let connection = engine(file).expect("open the file through the engine");
    let reached = match state {
        "unread" => Ok(()),
        "idle" => count(&connection).map(|_| ()),
        "read" => {
            let begun = connection.execute_batch("BEGIN");
            begun.and_then(|()| count(&connection)).map(|_| ())
        }
        "write" => {
            let begun = connection.execute_batch("BEGIN IMMEDIATE");
            begun.and_then(|()| touch(&connection))
        }
        "wrote" => touch(&connection),
        "exclusive" => {
            let set = connection.execute_batch("PRAGMA main.locking_mode = EXCLUSIVE");
            set.and_then(|()| count(&connection)).map(|_| ())
        }
        "unlocked" | "unlocked-both" => count(&connection).map(|_| {
            // The kernel releases a process's record locks on a file when the process closes any
            // descriptor of that file.
            drop(File::open(file));
            if state == "unlocked-both" {
                drop(File::open(sidecar(file, "-shm")));
            }
        }),
        other => panic!("no state {other}"),
    };
    match reached {
        Ok(()) => say(&format!("READY {}", now())),
        Err(error) => {
            say(&format!("REFUSED {} {error}", now()));
            return ExitCode::from(5);
        }
    }
    loop {
        let line = wait_for_line();
        if let Some(sql) = line.strip_prefix("sql ") {
            say(&format!("SQL {:?}", connection.execute_batch(sql)));
            continue;
        }
        match line.as_str() {
            "read" => match count(&connection) {
                Ok(_) => say(&format!("READ ok {}", now())),
                Err(error) => say(&format!("READ refused {} {error}", now())),
            },
            "touch" => match touch(&connection) {
                Ok(()) => say(&format!("TOUCH ok {}", now())),
                Err(error) => say(&format!("TOUCH refused {} {error}", now())),
            },
            "quit" => {
                let closed = connection.close().is_ok();
                say(&format!("CLOSED {closed}"));
                return ExitCode::SUCCESS;
            }
            _ => return ExitCode::SUCCESS,
        }
    }
}

fn errno<T>(answer: libc::c_int, value: T) -> std::io::Result<T> {
    if answer == -1 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(value)
    }
}

fn range(kind: libc::c_int, start: i64, length: i64) -> libc::flock {
    libc::flock {
        l_type: kind as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: start,
        l_len: length,
        l_pid: 0,
    }
}

/// `set_lock` takes or releases a lock on `length` bytes from `start` and answers at once. With `ofd` the
/// open file description owns the lock; without it the process does.
fn set_lock(
    file: &File,
    ofd: bool,
    kind: libc::c_int,
    start: i64,
    length: i64,
) -> std::io::Result<()> {
    let lock = range(kind, start, length);
    let command = if ofd {
        libc::F_OFD_SETLK
    } else {
        libc::F_SETLK
    };
    // SAFETY: `file` is an open descriptor and `lock` is a valid `flock` for the call's length.
    errno(unsafe { libc::fcntl(file.as_raw_fd(), command, &lock) }, ())
}

/// `holder_of` answers the process id of one holder of a lock that a write lock on the bytes would meet,
/// and `None` where the kernel names no such lock.
fn holder_of(file: &File, start: i64, length: i64) -> std::io::Result<Option<i32>> {
    let mut lock = range(libc::F_WRLCK, start, length);
    // SAFETY: `file` is an open descriptor and `lock` is a valid `flock` that the kernel writes to.
    errno(
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) },
        (),
    )?;
    Ok((libc::c_int::from(lock.l_type) != libc::F_UNLCK).then_some(lock.l_pid))
}

/// The kernel grants a write lease only if `file` refers to the file's sole open file description across
/// all processes.
fn set_lease(file: &File, kind: libc::c_int) -> std::io::Result<()> {
    // SAFETY: `file` is an open descriptor, and the command takes an integer argument.
    errno(
        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, kind) },
        (),
    )
}

/// `ignore_lease_breaks` keeps the process alive when another open breaks its lease: the kernel then
/// sends `SIGIO`, whose default act ends the process.
fn ignore_lease_breaks() {
    // SAFETY: `SIG_IGN` is a valid disposition for `SIGIO`, and no handler of this process is replaced.
    unsafe { libc::signal(libc::SIGIO, libc::SIG_IGN) };
}

/// `advise` asks the kernel to release the cached pages of the whole file and answers the call's time in
/// nanoseconds and its error number.
fn advise(file: &File) -> (u128, i32) {
    let begun = Instant::now();
    // SAFETY: `file` is an open descriptor; offset 0 with length 0 names the whole file.
    let answer = unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
    (begun.elapsed().as_nanos(), answer)
}

/// `resident` answers one flag for each page of the file: whether the page stands in the page cache.
fn resident(file: &File) -> std::io::Result<Vec<bool>> {
    let length = usize::try_from(file.metadata()?.len()).unwrap_or(usize::MAX);
    if length == 0 {
        return Ok(Vec::new());
    }
    let mut flags = vec![0_u8; length.div_ceil(4_096)];
    // SAFETY: the mapping covers `length` bytes of an open file with no access rights, `flags` holds one
    // byte for each page of it, and the mapping is removed before the function returns.
    unsafe {
        let none = libc::PROT_NONE;
        let at = libc::mmap(
            std::ptr::null_mut(),
            length,
            none,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        );
        if at == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        let read = libc::mincore(at, length, flags.as_mut_ptr());
        let read = errno(read, ());
        libc::munmap(at, length);
        read?;
    }
    Ok(flags.into_iter().map(|flag| flag & 1 == 1).collect())
}

#[repr(C)]
struct CacheRange {
    offset: u64,
    length: u64,
}

/// The counts `cachestat` fills: cached, dirty, under write-back, evicted and recently evicted pages.
#[repr(C)]
#[derive(Default)]
struct CacheCounts([u64; 5]);

fn cache_counts(file: &File) -> std::io::Result<[u64; 5]> {
    const CACHESTAT: libc::c_long = 451;
    let whole = CacheRange {
        offset: 0,
        length: 0,
    };
    let mut counts = CacheCounts::default();
    // SAFETY: `file` is an open descriptor, `whole` and `counts` have the layout of the kernel's
    // `cachestat_range` and `cachestat`, and the flags argument is 0.
    let answer = unsafe { libc::syscall(CACHESTAT, file.as_raw_fd(), &whole, &mut counts, 0_u32) };
    errno(answer as libc::c_int, counts.0)
}

/// What a passed proof keeps: open files with their locks or leases, and an engine connection.
#[derive(Default)]
struct Hold {
    files: Vec<File>,
    leased: Vec<(&'static str, File)>,
    engine: Option<Connection>,
}

struct Proof {
    pass: bool,
    detail: String,
    hold: Hold,
}

fn refuse(detail: impl Into<String>) -> Proof {
    Proof {
        pass: false,
        detail: detail.into(),
        hold: Hold::default(),
    }
}

fn pass(detail: impl Into<String>, hold: Hold) -> Proof {
    Proof {
        pass: true,
        detail: detail.into(),
        hold,
    }
}

fn log_len(main: &Path) -> u64 {
    fs::metadata(sidecar(main, "-wal")).map_or(0, |found| found.len())
}

const PROBE: OpenFlags = OpenFlags::SQLITE_OPEN_NO_MUTEX
    .union(OpenFlags::SQLITE_OPEN_PRIVATE_CACHE)
    .union(OpenFlags::SQLITE_OPEN_NOFOLLOW);

fn exclusive(main: &Path, query_only: bool, read_back: bool) -> rusqlite::Result<Connection> {
    let connection = Connection::open_with_flags(main, PROBE | OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    connection.busy_timeout(Duration::ZERO)?;
    if query_only {
        connection.query_row("PRAGMA page_size", [], |row| row.get::<_, i64>(0))?;
    }
    connection.set_db_config(NO_CHECKPOINT, true)?;
    connection.execute_batch("PRAGMA main.locking_mode = EXCLUSIVE")?;
    if query_only {
        connection.execute_batch("PRAGMA query_only = ON")?;
    }
    count(&connection)?;
    if read_back {
        let mode: String =
            connection.query_row("PRAGMA main.locking_mode = NORMAL", [], |row| row.get(0))?;
        if mode != "exclusive" {
            return Err(rusqlite::Error::InvalidParameterName(format!(
                "locking mode {mode}"
            )));
        }
    }
    Ok(connection)
}

/// The form of the record store's `clean_empty_log`: it acts where the log is an empty regular file with
/// one name, and then requires the exclusive connection.
fn empty_log_form(main: &Path) -> Proof {
    let wal = sidecar(main, "-wal");
    let empty = || {
        fs::symlink_metadata(&wal)
            .is_ok_and(|log| log.is_file() && log.nlink() == 1 && log.len() == 0)
    };
    if !empty() {
        return refuse("the log is absent or holds bytes");
    }
    match exclusive(main, false, true) {
        Ok(connection) if empty() => {
            let hold = Hold {
                engine: Some(connection),
                ..Hold::default()
            };
            pass("exclusive over an empty log", hold)
        }
        Ok(_) => refuse("the log gained bytes"),
        Err(error) => refuse(error.to_string()),
    }
}

fn exclusive_form(main: &Path) -> Proof {
    match exclusive(main, false, true) {
        Ok(connection) => pass(
            "exclusive",
            Hold {
                engine: Some(connection),
                ..Hold::default()
            },
        ),
        Err(error) => refuse(error.to_string()),
    }
}

/// The form of the spool's `check_quiescent` under its caller's lock of the directory: an exclusive
/// connection where the log holds bytes, and an immutable read-only connection where it holds none.
fn quiescent_form(main: &Path) -> Proof {
    let dir = main.parent().expect("the store's directory");
    let live = File::open(dir).expect("open the store's directory");
    if live.try_lock().is_err() {
        return refuse("the directory's lock is held");
    }
    let filled = log_len(main) != 0;
    let checked = if filled {
        exclusive(main, true, false)
    } else {
        let uri = format!("file:{}?immutable=1", main.display());
        let flags = PROBE | OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
        Connection::open_with_flags(uri, flags).and_then(|found| count(&found).map(|_| found))
    };
    match checked {
        Ok(connection) if filled => {
            let hold = Hold {
                files: vec![live],
                engine: Some(connection),
                ..Hold::default()
            };
            pass("exclusive, the log holds bytes", hold)
        }
        Ok(_) => pass(
            "immutable, the log is empty",
            Hold {
                files: vec![live],
                ..Hold::default()
            },
        ),
        Err(error) => refuse(error.to_string()),
    }
}

fn writable(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).open(path)
}

/// Write locks on the engine's lock bytes of the main file and, where an index stands, of the index,
/// taken by this process with no engine connection. The answer names each file's result.
fn lock_form(main: &Path, ofd: bool) -> Proof {
    let file = writable(main).expect("open the main file");
    let on_main = set_lock(&file, ofd, libc::F_WRLCK, PENDING, MAIN_LOCKS);
    let index = writable(&sidecar(main, "-shm")).ok();
    let on_index = index
        .as_ref()
        .map(|index| set_lock(index, ofd, libc::F_WRLCK, INDEX_LOCKS, INDEX_SPAN));
    let word = |taken: &std::io::Result<()>| if taken.is_ok() { "free" } else { "held" };
    let index_word = on_index.as_ref().map_or("absent", word);
    let detail = format!("main={} index={index_word}", word(&on_main));
    let passed = on_main.is_ok() && on_index.is_none_or(|taken| taken.is_ok());
    let hold = Hold {
        files: std::iter::once(file).chain(index).collect(),
        ..Hold::default()
    };
    Proof {
        pass: passed,
        detail,
        hold,
    }
}

/// A query of the same bytes that takes no lock.
fn query_form(main: &Path) -> Proof {
    let file = File::open(main).expect("open the main file");
    let on_main = holder_of(&file, PENDING, MAIN_LOCKS).expect("query the main file's locks");
    let index = File::open(sidecar(main, "-shm")).ok();
    let on_index =
        index.map(|index| holder_of(&index, INDEX_LOCKS, INDEX_SPAN).expect("query the index"));
    let word = |held: Option<i32>| held.map_or("free".to_owned(), |pid| format!("pid{pid}"));
    let index_word = on_index.map_or("absent".to_owned(), word);
    let detail = format!("main={} index={index_word}", word(on_main));
    let passed = on_main.is_none() && on_index.flatten().is_none();
    Proof {
        pass: passed,
        detail,
        hold: Hold::default(),
    }
}

/// An exclusive advisory lock on the store's directory, the form of the service's lease on its data
/// directory and of the spool's lock on its own.
fn directory_form(main: &Path) -> Proof {
    let dir =
        File::open(main.parent().expect("the store's directory")).expect("open the directory");
    match dir.try_lock() {
        Ok(()) => pass(
            "the directory's lock",
            Hold {
                files: vec![dir],
                ..Hold::default()
            },
        ),
        Err(_) => refuse("the directory's lock is held"),
    }
}

/// A write lease on each of the store's files that stands.
fn lease_form(main: &Path) -> Proof {
    if std::env::var_os("SOLEHOLD_SIGIO").is_none() {
        ignore_lease_breaks();
    }
    let mut hold = Hold::default();
    for (name, path) in [
        ("main", main.to_path_buf()),
        ("log", sidecar(main, "-wal")),
        ("index", sidecar(main, "-shm")),
    ] {
        let file = match writable(&path).or_else(|_| File::open(&path)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return refuse(format!("{name}: {error}")),
        };
        if let Err(error) = set_lease(&file, libc::F_WRLCK) {
            return refuse(format!("{name}: {error}"));
        }
        hold.leased.push((name, file));
    }
    pass(format!("{} leases", hold.leased.len()), hold)
}

/// With `--through`, `lease-locks` keeps the `main` and `index` descriptors open across lease release to
/// preserve their byte-range locks.
fn lease_lock_form(main: &Path) -> Proof {
    let leases = lease_form(main);
    if !leases.pass {
        return leases;
    }
    for (name, file) in &leases.hold.leased {
        let taken = match *name {
            "main" => set_lock(file, false, libc::F_WRLCK, PENDING, MAIN_LOCKS),
            "index" => set_lock(file, false, libc::F_WRLCK, INDEX_LOCKS, INDEX_SPAN),
            _ => Ok(()),
        };
        if let Err(error) = taken {
            return refuse(format!("{name}'s lock bytes: {error}"));
        }
    }
    pass(format!("{} and the lock bytes", leases.detail), leases.hold)
}

fn run(candidate: &str, main: &Path) -> Proof {
    match candidate {
        "empty-log" => empty_log_form(main),
        "exclusive" => exclusive_form(main),
        "quiescent" => quiescent_form(main),
        "locks" => lock_form(main, false),
        "locks-ofd" => lock_form(main, true),
        "query" => query_form(main),
        "directory" => directory_form(main),
        "lease" => lease_form(main),
        "lease-locks" => lease_lock_form(main),
        other => panic!("no candidate {other}"),
    }
}

/// `gate` writes `<path>.<stage>` and waits until `<path>.<stage>.go` stands.
fn gate(path: Option<&Path>, stage: &str) {
    let Some(path) = path else {
        return;
    };
    let reached = sidecar(path, &format!(".{stage}"));
    fs::write(&reached, b"").expect("write the gate's file");
    let go = sidecar(&reached, ".go");
    while !go.exists() {
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// `evict` calls the advice on the log and on the index and prints each file's cached pages before and
/// behind it.
fn evict(main: &Path, hold: &Hold) {
    for (name, path) in [
        ("log", sidecar(main, "-wal")),
        ("index", sidecar(main, "-shm")),
    ] {
        let leased = hold.leased.iter().find(|(role, _)| *role == name);
        let file = match leased {
            Some((_, file)) => file.try_clone(),
            None => File::open(&path),
        };
        let Ok(file) = file else {
            say(&format!("ADVICE {name} absent"));
            continue;
        };
        let before = cached_file(&file);
        let (nanos, answer) = advise(&file);
        let behind = cached_file(&file);
        say(&format!(
            "ADVICE {name} ns={nanos} errno={answer} before[{before}] behind[{behind}]"
        ));
    }
}

/// `prove` runs one candidate as a starting process does. It ends with status 3 where the proof refuses.
/// `--self` opens an engine connection of this process first. `--hold all` keeps what the proof holds
/// across the advice, `--hold files` keeps its files and closes its engine connection, and the default
/// releases both first. `--through` keeps the files across the adapter's open as well. `--gate PATH`
/// stops behind the proof, behind the advice and behind the open until the gate's file stands.
fn prove(candidate: &str, main: &Path, rest: &[&str]) -> ExitCode {
    let has = |flag: &str| rest.contains(&flag);
    let value = |flag: &str| {
        rest.iter()
            .position(|word| *word == flag)
            .map(|at| rest[at + 1])
    };
    let gate_path = value("--gate").map(PathBuf::from);
    let open = rest
        .iter()
        .position(|word| *word == "--open")
        .map(|at| (rest[at + 1], rest[at + 2]));
    let own = has("--self").then(|| {
        let connection = engine(main).expect("this process's own connection");
        count(&connection).expect("this process's own read");
        connection
    });
    let begun = Instant::now();
    let Proof {
        pass,
        detail,
        mut hold,
    } = run(candidate, main);
    let verdict = if pass { "pass" } else { "refuse" };
    say(&format!(
        "PROOF {verdict} ns={} t={} {detail}",
        begun.elapsed().as_nanos(),
        now()
    ));
    if !pass {
        return ExitCode::from(3);
    }
    match value("--hold") {
        Some("all") => {}
        Some("files") => hold.engine = None,
        _ => hold = Hold::default(),
    }
    say(&format!(
        "HELD t={} files={} engine={}",
        now(),
        hold.files.len() + hold.leased.len(),
        hold.engine.is_some()
    ));
    gate(gate_path.as_deref(), "proved");
    say(&format!("LEASES behind-the-gate {}", own_leases()));
    evict(main, &hold);
    say(&format!("ADVISED t={}", now()));
    gate(gate_path.as_deref(), "advised");
    hold.engine = None;
    if !has("--through") {
        hold.files.clear();
    } else if candidate == "lease-locks" {
        for (name, file) in hold.leased.drain(..) {
            let given = set_lease(&file, libc::F_UNLCK);
            say(&format!("UNLEASED {name} {given:?}"));
            if name != "log" {
                hold.files.push(file);
            }
        }
    }
    if !has("--leased-open") {
        hold.leased.clear();
    }
    say(&format!("RELEASED t={}", now()));
    if let Some((store, dir)) = open {
        let begun = Instant::now();
        match held(store, Path::new(dir)) {
            Ok(store) => {
                say(&format!(
                    "OPEN ok ns={} t={}",
                    begun.elapsed().as_nanos(),
                    now()
                ));
                say(&format!("LEASES behind-the-open {}", own_leases()));
                if has("--through") && candidate.ends_with("locks") {
                    // The engine's shared lock replaced this process's write lock on the shared range and
                    // on the index's open byte. The bytes the idle connection does not hold are released.
                    let freed = hold
                        .files
                        .first()
                        .map(|file| set_lock(file, false, libc::F_UNLCK, PENDING, 2));
                    let index = hold
                        .files
                        .get(1)
                        .map(|file| set_lock(file, false, libc::F_UNLCK, INDEX_LOCKS, 8));
                    say(&format!("HANDED main={freed:?} index={index:?}"));
                }
                print!("{}", locks(main));
                let begun = Instant::now();
                let put = store.put(1_000_000 + u64::from(std::process::id()));
                say(&format!("PUT {put:?} ns={}", begun.elapsed().as_nanos()));
                say(&format!("LEASES behind-the-put {}", own_leases()));
                hold.leased.clear();
                print!("{}", locks(main));
                gate(gate_path.as_deref(), "opened");
            }
            Err(error) => say(&format!(
                "OPEN refused ns={} {error}",
                begun.elapsed().as_nanos()
            )),
        }
    }
    drop(own);
    ExitCode::SUCCESS
}

/// `cached` answers one line for a file: its bytes, its pages, the pages in the page cache with their
/// ranges, and the kernel's counts of cached, dirty and written-back pages.
fn cached(path: &Path) -> String {
    File::open(path).map_or("absent".to_owned(), |file| cached_file(&file))
}

fn cached_file(file: &File) -> String {
    let bytes = file.metadata().map_or(0, |found| found.len());
    let flags = resident(file).unwrap_or_default();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for (at, _) in flags.iter().enumerate().filter(|(_, held)| **held) {
        match ranges.last_mut() {
            Some((_, end)) if *end + 1 == at => *end = at,
            _ => ranges.push((at, at)),
        }
    }
    let shown: Vec<String> = ranges
        .iter()
        .take(6)
        .map(|(from, to)| format!("{from}-{to}"))
        .collect();
    let counts = cache_counts(file).map_or("unread".to_owned(), |counts| {
        format!(
            "cache={} dirty={} writeback={}",
            counts[0], counts[1], counts[2]
        )
    });
    let held = flags.iter().filter(|held| **held).count();
    format!(
        "bytes={bytes} pages={} resident={held} ranges={} {counts}",
        flags.len(),
        shown.join(",")
    )
}

/// `fill` writes `bytes` bytes to `file`. `clean` syncs the file, so its pages stand clean in the page
/// cache; `dirty` leaves them unsynced.
fn fill(path: &Path, bytes: u64, state: &str) -> ExitCode {
    let file = File::create(path).expect("create the file");
    let piece = vec![0x5a_u8; 1 << 20];
    let mut at = 0;
    while at < bytes {
        let length = usize::try_from((bytes - at).min(1 << 20)).unwrap_or(1 << 20);
        file.write_all_at(&piece[..length], at)
            .expect("write a piece");
        at += length as u64;
    }
    if state == "clean" {
        file.sync_all().expect("sync the file");
    }
    say(&cached(path));
    ExitCode::SUCCESS
}

/// `advise_rounds` times the advice on `file` `rounds` times. Before each round `clean` reads the whole
/// file, which brings its pages into the page cache, and `dirty` writes it again with no sync.
fn advise_rounds(path: &Path, rounds: u32, state: &str) -> ExitCode {
    let bytes = fs::metadata(path).expect("the file's metadata").len();
    for round in 0..rounds {
        if state == "dirty" {
            let _ = fill(path, bytes, "dirty");
        } else {
            let mut whole = Vec::new();
            File::open(path)
                .and_then(|mut file| file.read_to_end(&mut whole))
                .expect("read the file");
        }
        let file = File::open(path).expect("open the file");
        let before = cached(path);
        let (nanos, answer) = advise(&file);
        say(&format!(
            "ROUND {round} ns={nanos} errno={answer} before[{before}] behind[{}]",
            cached(path)
        ));
    }
    ExitCode::SUCCESS
}

/// `locks` answers the lines of the kernel's lock table that name the inode of the main file, of its log
/// or of its index, each behind the file's role.
fn locks(main: &Path) -> String {
    let table = fs::read_to_string("/proc/locks").unwrap_or_default();
    let mut lines = String::new();
    for (name, path) in [
        ("main", main.to_path_buf()),
        ("log", sidecar(main, "-wal")),
        ("index", sidecar(main, "-shm")),
        (
            "directory",
            main.parent().map(Path::to_path_buf).unwrap_or_default(),
        ),
    ] {
        let Ok(found) = fs::metadata(&path) else {
            continue;
        };
        let inode = format!(":{} ", found.ino());
        for line in table.lines().filter(|line| line.contains(&inode)) {
            let fields: Vec<&str> = line.split_whitespace().skip(1).collect();
            lines.push_str(&format!("LOCK {name} {}\n", fields.join(" ")));
        }
    }
    lines
}

fn own_leases() -> usize {
    let table = fs::read_to_string("/proc/locks").unwrap_or_default();
    let owner = format!(" {} ", std::process::id());
    let leased = |line: &&str| line.contains(" LEASE ") && line.contains(&owner);
    table.lines().filter(leased).count()
}

fn logs_under(dir: &Path, into: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            logs_under(&path, into);
        } else if path.to_string_lossy().ends_with("-wal")
            || path.to_string_lossy().ends_with("-shm")
        {
            into.push(path);
        }
    }
}

/// `watch` reads the size of every log and index under `dir` until `stop` stands and prints the largest
/// size each store's files reached, by the name of the file's directory and its suffix.
fn watch(dir: &Path, stop: &Path) -> ExitCode {
    let mut largest: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    while !stop.exists() {
        let mut found = Vec::new();
        logs_under(dir, &mut found);
        for path in found {
            let size = fs::metadata(&path).map_or(0, |entry| entry.len());
            let parent = path.parent().and_then(Path::file_name).unwrap_or_default();
            let name = path.to_string_lossy();
            let key = format!("{} {}", parent.to_string_lossy(), &name[name.len() - 4..]);
            let held = largest.entry(key).or_default();
            *held = (*held).max(size);
        }
        std::thread::sleep(Duration::from_micros(500));
    }
    for (key, size) in largest {
        say(&format!("LARGEST {key} {size}"));
    }
    ExitCode::SUCCESS
}
