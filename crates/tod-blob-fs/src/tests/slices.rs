use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, OpenFlags};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash};

use super::directory_sync::posix_locks;
use super::scratch::Scratch;
use super::{compartment, created, fresh, made_store, numbered, open, synchronous};
use crate::file::{open_file, sidecar};
use crate::slices::{AGAIN, LONG, RANGE, SLICE};
use crate::write::FIRST_USE;
use crate::{Durability, FsBlobStore};

const LARGE: usize = 2_200_000;
const NO_PASS: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
const UNREAD: &str = "copy the compartment's log failed: I/O error, code 5";
const HELD: &str = "empty the compartment's log failed: busy error, code 5";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Call {
    Range { at: u64, length: u64 },
    Piece { at: u64, length: u64 },
    Log,
    Asked,
    Main { word: u32, frames: bool, held: bool },
    Full { word: u32, open: usize },
    Cut { word: u32 },
}

thread_local! {
    static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
    static MAIN: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
    static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    static FAILS: Cell<&'static str> = const { Cell::new("") };
    static PEER: RefCell<Option<Connection>> = const { RefCell::new(None) };
}

fn now() -> Instant {
    NOW.get().expect("the case sets the clock")
}

fn called(call: Call, by: &str) -> io::Result<()> {
    CALLS.with_borrow_mut(|calls| calls.push(call));
    match FAILS.get() == by {
        true => Err(io::Error::from_raw_os_error(5)),
        false => Ok(()),
    }
}

fn range(_: &File, at: u64, length: u64) -> io::Result<()> {
    NOW.set(Some(now() + Duration::from_millis(5)));
    called(Call::Range { at, length }, "range")
}

fn sync(file: &File) -> io::Result<()> {
    let main = MAIN.with_borrow(Clone::clone);
    if file.metadata()?.ino() != fs::metadata(&main)?.ino() {
        let log = fs::metadata(sidecar(&main, "-wal"));
        if log.is_ok_and(|log| {
            log.len() > 0 && file.metadata().is_ok_and(|file| file.ino() == log.ino())
        }) {
            called(Call::Log, "log")?;
        }
        return file.sync_all();
    }
    let held = PEER.with_borrow(|peer| peer.as_ref().is_some_and(held));
    let Stand { word, log, .. } = Stand::of(&main);
    let frames = log > 32;
    called(Call::Main { word, frames, held }, "sync")
}

fn held(peer: &Connection) -> bool {
    let sql = "PRAGMA main.wal_checkpoint(TRUNCATE)";
    let busy = peer.query_row(sql, [], |row| row.get::<_, i64>(0));
    busy.expect("a peer's truncating pass") == 1
}

fn calls() -> Vec<Call> {
    CALLS.take()
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stand {
    word: u32,
    frames: u32,
    mark: u32,
    log: u64,
    salts: [u8; 8],
}

impl Stand {
    fn of(main: &Path) -> Self {
        let mut index = [0; 136];
        if let Ok(file) = File::open(sidecar(main, "-shm")) {
            file.read_exact_at(&mut index, 0).expect("the index");
        }
        let word = |at: usize| u32::from_ne_bytes(index[at..at + 4].try_into().expect("a word"));
        Self {
            word: word(132),
            frames: word(16),
            mark: word(96),
            log: fs::metadata(sidecar(main, "-wal")).map_or(0, |log| log.len()),
            salts: index[32..40].try_into().expect("the salts"),
        }
    }

    fn unsynced(self) -> bool {
        self.word == 1 && self.mark >= 1_000
    }
}

fn plant(main: &Path, word: u32) {
    let index = File::options().write(true).open(sidecar(main, "-shm"));
    let planted = index.and_then(|index| index.write_all_at(&word.to_ne_bytes(), 132));
    planted.expect("plant the word");
}

fn bytes(main: &Path) -> [Vec<u8>; 3] {
    ["", "-wal", "-shm"].map(|end| fs::read(sidecar(main, end)).expect("a file of the store"))
}

fn at() -> CompartmentId {
    compartment(677)
}

struct Case {
    dir: Scratch,
    root: PathBuf,
    main: PathBuf,
    store: Option<FsBlobStore>,
    rows: Vec<Vec<u8>>,
}

impl Case {
    fn new(name: &str, durability: Durability) -> Self {
        let dir = fresh(name);
        let root = dir.join("root");
        made_store(&dir, &root, &[at()]);
        let main = created(&dir, &root, durability).path(at());
        NOW.set(Some(Instant::now()));
        MAIN.set(main.clone());
        FAILS.set("");
        PEER.set(None);
        let mut case = Self {
            dir,
            root,
            main,
            store: None,
            rows: Vec::new(),
        };
        case.store = Some(case.handle());
        assert_eq!(case.put(100), Ok(()), "{name}: the first put");
        calls();
        case
    }

    fn handle(&self) -> FsBlobStore {
        let mut store = open(&self.root).ranged(Some(range));
        (store.sync, store.clock) = (sync, now);
        store
    }

    fn store(&self) -> &FsBlobStore {
        self.store.as_ref().expect("the handle stands")
    }

    fn put(&mut self, len: usize) -> Result<(), (PortErrorKind, String)> {
        let row = numbered(self.rows.len(), len);
        let answer = self.store().put(at(), &row);
        let answer = answer.map(|hash| assert_eq!(hash, ContentHash::of(&row)));
        if !matches!(&answer, Err(error) if error.kind() == PortErrorKind::Unavailable) {
            self.rows.push(row);
        }
        answer.map_err(|error: PortError| (error.kind(), error.detail().to_owned()))
    }

    fn stand(&self) -> Stand {
        Stand::of(&self.main)
    }

    fn peer(&self) -> Connection {
        let peer = open_file(&self.main).expect("a peer's connection");
        peer.busy_timeout(Duration::ZERO).expect("no wait");
        assert_eq!(peer.set_db_config(NO_PASS, true), Ok(true));
        let read = peer.query_row("SELECT count(*) FROM meta", [], |row| row.get(0));
        assert_eq!(read, Ok(1), "the peer has the file open");
        peer
    }

    fn hook(&self, hook: impl for<'c> FnMut(AuthContext<'c>) -> Authorization + Send + 'static) {
        let mut state = self.store().lock();
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        entry.connection.authorizer(Some(hook)).expect("the hook");
    }

    fn reads_all(mut self) {
        drop(self.store.take());
        let store = open(&self.root);
        for row in &self.rows {
            let read = store.get(at(), &ContentHash::of(row));
            assert!(read == Ok(Some(row.clone())), "a row of {}", row.len());
        }
        assert_eq!(self.stand().word, 0, "the word behind the first use");
        drop(store);
        self.dir.finish();
    }
}

fn full(main: &Path) -> impl for<'c> FnMut(AuthContext<'c>) -> Authorization + Send + 'static {
    let main = main.to_path_buf();
    move |context: AuthContext<'_>| {
        if let AuthAction::Pragma {
            pragma_name: "wal_checkpoint",
            pragma_value: Some(mode @ ("FULL" | "TRUNCATE")),
        } = context.action
        {
            let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
            let names = table.map(|entry| fs::read_link(entry.expect("an entry").path()));
            let real = fs::canonicalize(&main).expect("the main file's path");
            let open = names.filter(|name| name.as_ref().is_ok_and(|name| *name == real));
            let (word, open) = (Stand::of(&main).word, open.count());
            let call = match mode {
                "FULL" => Call::Full { word, open },
                _ => Call::Cut { word },
            };
            CALLS.with_borrow_mut(|calls| calls.push(call));
        }
        Authorization::Allow
    }
}

fn ranges(turns: std::ops::Range<u64>) -> Vec<Call> {
    let range = |n| Call::Range {
        at: n * RANGE,
        length: RANGE,
    };
    turns.map(range).collect()
}

const fn main_synced(held: bool) -> Call {
    let (word, frames) = (1, true);
    Call::Main { word, frames, held }
}

fn filling(ranges: u64) -> usize {
    let mut case = Case::new("slices_filling", Durability::NoSync);
    assert_eq!(case.put(LARGE), Ok(()));
    let length = fs::metadata(&case.main).expect("the main file").len();
    drop(case.store.take());
    case.dir.finish();
    let left = (ranges * RANGE - length) / 512 * 508;
    LARGE + usize::try_from(left).expect("a length")
}

#[test]
fn a_long_copy_is_synced_by_ranges_between_the_puts_and_then_the_log_is_let_go() {
    assert_eq!(SLICE, Duration::from_millis(10));
    let long = filling(9);
    let mut case = Case::new("slices", Durability::Full);
    case.hook(full(&case.main));
    PEER.set(Some(case.peer()));
    assert_eq!(case.put(long), Ok(()));
    let copied = case.stand();
    assert!(copied.unsynced(), "{copied:?}");
    let length = fs::metadata(&case.main).expect("the main file").len();
    assert_eq!(length, 9 * RANGE, "whole ranges");
    let open = Call::Full { word: 1, open: 4 };
    assert_eq!(calls(), [open], "the engine's three and the store's own");
    assert_eq!(synchronous(case.store(), at()), 2, "the level");
    for turn in 0..4 {
        assert_eq!(case.put(100), Ok(()));
        let two = ranges(2 * turn..2 * turn + 2);
        assert_eq!(calls(), two, "10 ms at 5 ms a range");
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (1, copied.mark), "turn {turn}");
        assert!(stand.frames > copied.frames && stand.salts == copied.salts);
    }
    assert_eq!(case.put(100), Ok(()));
    let ended = calls();
    assert_eq!(ended[..1], ranges(8..9));
    assert_eq!(ended[1], main_synced(true), "the read stands at the sync");
    assert!(
        matches!(ended[2..], [Call::Full { word: 0, .. }]),
        "{ended:?}"
    );
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (0, stand.frames), "the last pass");
    PEER.set(None);
    assert_eq!(case.put(100), Ok(()));
    assert!(case.stand().frames < copied.frames, "the log starts anew");
    assert_eq!(calls(), []);
    case.reads_all();
}

fn sized(frames: i64) -> usize {
    let whole = |frames: i64| usize::try_from(frames).expect("a count") * 508;
    let mut case = Case::new("slices_sized", Durability::NoSync);
    case.store().lock().threshold = u64::from(u32::MAX);
    let before = case.stand().frames;
    let len = whole(frames - 100);
    assert_eq!(case.put(len), Ok(()));
    let left = frames - i64::from(case.stand().frames - before);
    drop(case.store.take());
    case.dir.finish();
    len + whole(left)
}

#[test]
fn a_copy_runs_from_4096_frames_and_again_from_1024() {
    let (first, again) = (sized(LONG), sized(AGAIN));
    for (short, name) in [(1, "slices_short"), (0, "slices_long")] {
        let mut case = Case::new(name, Durability::Full);
        let ahead = usize::try_from(case.stand().frames).expect("a count");
        assert_eq!(case.put(first - 508 * (ahead + short)), Ok(()));
        let stand = case.stand();
        let (word, left) = (u32::from(short == 0), LONG - i64::from(short == 1));
        assert_eq!(i64::from(stand.frames), left, "{name}");
        assert_eq!((stand.word, stand.mark), (word, stand.frames), "{name}");
        case.reads_all();
    }
    for (short, name) in [(1, "slices_once"), (0, "slices_again")] {
        let mut case = Case::new(name, Durability::Full);
        case.store.as_mut().expect("the handle").range = None;
        assert_eq!(case.put(LARGE), Ok(()));
        let copied = case.stand().frames;
        assert_eq!(case.put(again - 508 * short), Ok(()));
        let stand = case.stand();
        let (word, left) = (u32::from(short == 0), AGAIN - i64::from(short == 1));
        assert_eq!(i64::from(stand.frames - copied), left, "{name}");
        assert_eq!((stand.word, stand.mark), (word, stand.frames), "{name}");
        assert_eq!(calls(), [main_synced(false)], "{name}: no range function");
        assert_eq!(held(&case.peer()), short == 0, "{name}: the read anew");
        case.reads_all();
    }
}

#[test]
fn the_pass_at_the_bound_syncs_the_main_file_and_clears_the_word_first() {
    let mut case = Case::new("slices_bound", Durability::Full);
    assert_eq!(case.put(LARGE), Ok(()));
    let long = case.stand();
    assert!(long.unsynced(), "{long:?}");
    case.hook(full(&case.main));
    PEER.set(Some(case.peer()));
    case.store().lock().bound = long.log;
    assert_eq!(case.put(100), Ok(()));
    assert_eq!(calls(), [main_synced(true), Call::Cut { word: 0 }]);
    assert!(case.stand().log < long.log, "the pass cuts the log");
    PEER.set(None);
    case.reads_all();
}

#[test]
fn a_first_use_that_finds_the_word_gives_up_nothing_and_writes_nothing() {
    for (name, fails, adopts) in [
        ("slices_found", "", false),
        ("slices_found_failed", "range", false),
        ("slices_found_adopted", "", true),
    ] {
        let mut case = Case::new(name, Durability::Full);
        let peer = case.peer();
        let next = adopts.then(|| {
            assert!(!held(&peer) && case.stand().log == 0, "an empty log");
            let next = case.handle();
            let connection = open_file(&case.main).expect("a connection");
            next.adopt(at(), connection).expect("adopt it");
            next
        });
        assert_eq!(case.put(LARGE), Ok(()));
        FAILS.set(fails);
        let answer = case.put(100).map_err(|(kind, _)| kind);
        let failed = Err(PortErrorKind::OutcomeUnknown);
        assert_eq!(answer, if fails.is_empty() { Ok(()) } else { failed });
        FAILS.set("");
        case.closes_unsynced();
        let sql = "SELECT count(*) FROM blob";
        let marked = peer.query_row(sql, [], |row| row.get::<_, i64>(0));
        assert!(marked.is_ok(), "{name}: a read mark at the log's end");
        let laid = bytes(&case.main);
        assert!(laid[1].len() > LARGE, "{name}: the peer keeps the log");
        let next = next.unwrap_or_else(|| case.handle());
        let stored = ContentHash::of(&case.rows[0]);
        for answer in [
            next.get(at(), &stored).map(drop),
            next.put(at(), b"new").map(drop),
        ] {
            let error = answer.expect_err("the word stands");
            let told = (error.kind(), error.detail());
            assert_eq!(told, (PortErrorKind::Unavailable, HELD), "{name}");
        }
        assert_eq!(next.fault(), None, "{name}: the handle stays usable");
        assert!(bytes(&case.main) == laid, "{name}: beside the peer");
        drop(peer);
        drop(next);
        assert!(bytes(&case.main) == laid, "{name}: behind the last close");
        case.reads_all();
    }
}

#[test]
fn a_held_copy_writes_no_page_and_clears_the_word_and_a_nosync_store_makes_none() {
    let mut case = Case::new("slices_held", Durability::Full);
    let reader = case.peer();
    let snapshot = "BEGIN; SELECT count(*) FROM blob";
    reader.execute_batch(snapshot).expect("a reader's snapshot");
    let ahead = fs::read(&case.main).expect("the main file");
    case.hook(full(&case.main));
    assert_eq!(case.put(LARGE), Ok(()));
    let one = Call::Full { word: 1, open: 4 };
    assert_eq!(calls(), [one], "one pass, held");
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (0, 0), "{stand:?}");
    let behind = fs::read(&case.main).expect("the main file");
    assert!(behind == ahead, "a held copy writes no page");
    assert_eq!(synchronous(case.store(), at()), 2, "the level");
    reader.execute_batch("COMMIT").expect("the reader ends");
    assert_eq!(case.put(100), Ok(()));
    assert!(case.stand().unsynced(), "the next put copies");
    drop(reader);
    case.reads_all();
    let mut case = Case::new("slices_nosync", Durability::NoSync);
    case.hook(full(&case.main));
    assert_eq!(case.put(LARGE), Ok(()));
    let stand = case.stand();
    assert!(i64::from(stand.frames) >= LONG, "{stand:?}");
    assert_eq!((stand.word, stand.mark), (0, stand.frames), "a landed pass");
    assert_eq!(calls(), [Call::Full { word: 0, open: 1 }]);
    case.reads_all();
}

fn denied(
    name: &'static str,
    value: Option<&'static str>,
    copied: u32,
) -> impl for<'c> FnMut(AuthContext<'c>) -> Authorization + Send + 'static {
    move |context: AuthContext<'_>| match context.action {
        AuthAction::Pragma {
            pragma_name,
            pragma_value,
        } if (pragma_name, pragma_value) == (name, value)
            && MAIN.with_borrow(|main| Stand::of(main).mark >= copied) =>
        {
            Authorization::Deny
        }
        _ => Authorization::Allow,
    }
}

#[test]
fn a_copy_that_a_sibling_of_a_shared_cache_locks_is_held_and_leaves_the_handle_usable() {
    let mut case = Case::new("slices_locked", Durability::Full);
    case.store = Some(case.handle());
    let shared = || {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
        Connection::open_with_flags(&case.main, flags).expect("a connection on the cache")
    };
    let (mut adopted, sibling) = (shared(), shared());
    let quiet = adopted.execute_batch("PRAGMA wal_autocheckpoint = 0");
    quiet.expect("turn the engine's own pass off");
    let locking = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event
            && statement.sql() == "PRAGMA synchronous = OFF"
        {
            let read = sibling.execute_batch("BEGIN; SELECT count(*) FROM blob");
            read.expect("a sibling reads");
            CALLS.with_borrow_mut(|calls| calls.push(Call::Cut { word: 1 }));
        }
    };
    let codes = TraceEventCodes::SQLITE_TRACE_PROFILE;
    let traced = adopted.trace_v2(codes, Some(locking));
    traced.expect("a trace of each statement's end");
    let taken = case.store().adopt(at(), adopted);
    taken.expect("adopt the connection");
    assert_eq!(case.put(LARGE), Ok(()), "code 6 of the engine");
    assert_eq!(calls().len(), 1, "the sibling reads ahead of the copy");
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (0, 0), "{stand:?}");
    assert_eq!(synchronous(case.store(), at()), 2, "the level");
    assert_eq!(case.store().fault(), None, "the handle stays usable");
    case.reads_all();
}

#[test]
fn a_failure_quarantines_and_no_later_sync_clears_the_word_or_gives_up_the_log() {
    let code = |code: u32| format!("copy the compartment's log failed: other error, code {code}");
    for (name, detail) in [
        ("range", UNREAD.to_owned()),
        ("sync", UNREAD.to_owned()),
        ("bound", UNREAD.to_owned()),
        ("copy", code(23)),
        ("level", code(23)),
        ("word", code(0)),
    ] {
        let mut case = Case::new(&format!("slices_failed_{name}"), Durability::Full);
        let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
        match name {
            "copy" => case.hook(denied("wal_checkpoint", Some("FULL"), 0)),
            "level" => case.hook(denied("synchronous", None, 1_000)),
            _ => assert_eq!(case.put(LARGE), Ok(()), "{name}"),
        }
        let mut len = 100;
        match name {
            "copy" | "level" => len = LARGE,
            "bound" => case.store().lock().bound = 1,
            "word" => {
                fs::rename(&index, &aside).expect("the index leaves its name");
                case.store.as_mut().expect("the handle").range = None;
            }
            _ => {}
        }
        FAILS.set(if name == "bound" { "sync" } else { name });
        let puts = if name == "sync" { 4 } else { 0 };
        for _ in 0..puts {
            assert_eq!(case.put(len), Ok(()), "{name}: a slice");
        }
        let kind = match name {
            "bound" => PortErrorKind::Unavailable,
            _ => PortErrorKind::OutcomeUnknown,
        };
        assert_eq!(case.put(len), Err((kind, detail)), "{name}");
        assert!(case.store().fault().is_some(), "{name}: the quarantine");
        FAILS.set("");
        if name == "word" {
            fs::rename(&aside, &index).expect("the index is back");
        }
        calls();
        let peer = case.peer();
        assert!(name == "copy" || held(&peer), "{name}: the read stands");
        drop(peer);
        let laid = bytes(&case.main);
        drop(case.store.take());
        assert_eq!(calls(), [], "{name}: the close syncs nothing");
        assert_eq!(case.stand().word, 1, "{name}");
        assert!(bytes(&case.main) == laid, "{name}: the close");
        case.reads_all();
    }
}

#[test]
fn a_copy_that_cannot_write_the_word_first_gives_way_to_the_landed_pass() {
    for (name, word, end) in [
        ("slices_other", 1, None),
        ("slices_unnamed", 0, Some("-shm")),
        ("slices_moved", 0, Some("")),
    ] {
        let mut case = Case::new(name, Durability::Full);
        plant(&case.main, word);
        let aside = sidecar(&case.main, "-aside");
        let named = end.map(|end| sidecar(&case.main, end));
        if let Some(named) = &named {
            fs::rename(named, &aside).expect("the file leaves its name");
        }
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        if let Some(named) = &named {
            fs::rename(&aside, named).expect("the file is back");
        }
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (word, stand.frames), "{name}");
        assert!(!held(&case.peer()), "{name}: no read stands");
        assert_eq!(calls(), [], "{name}: the engine's own sync");
        case.reads_all();
    }
}

#[test]
fn from_half_the_bound_a_note_puts_nothing_off_and_the_pass_cuts_the_log() {
    for (name, durability, above, cuts) in [
        ("slices_half", Durability::Full, 0, true),
        ("slices_below_half", Durability::Full, 2, false),
        ("slices_half_nosync", Durability::NoSync, 0, false),
    ] {
        let mut case = Case::new(name, durability);
        case.store().lock().threshold = 1;
        case.store().arrivals();
        assert_eq!(case.put(100), Ok(()));
        let ahead = case.stand();
        assert_eq!(ahead.mark, 0, "{name}: put off");
        case.store().lock().bound = 2 * ahead.log + above;
        assert_eq!(case.put(100), Ok(()));
        let stand = case.stand();
        assert_eq!((stand.log == 0, stand.mark), (cuts, 0), "{name}");
        assert!(cuts || stand.frames > ahead.frames, "{name}: {stand:?}");
        case.reads_all();
    }
}

#[test]
fn the_end_of_a_handle_leaves_the_locks_of_the_handle_beside_it() {
    let mut case = Case::new("slices_locks", Durability::Full);
    drop(case.store.take());
    let (one, other) = (open(&case.root), open(&case.root));
    let row = numbered(9, LARGE);
    assert_eq!(one.put(at(), &row), Ok(ContentHash::of(&row)));
    let copied = one.lock().open[&at()].slices.is_some();
    assert!(copied, "a copy, with the store's own descriptor open");
    let mut state = other.lock();
    let opened = other.opened(&mut state, at()).expect("the file opens");
    assert!(opened.is_some(), "the compartment is open");
    drop(state);
    let locks = || ["", "-shm"].map(|end| posix_locks(&sidecar(&case.main, end)));
    let (shared, attached) = ("READ 1073741826 1073742335", "READ 128 128");
    let [main, index] = locks();
    assert_eq!(main, [shared]);
    assert!(index.iter().any(|lock| lock == attached), "{index:?}");
    drop(one);
    assert_eq!(locks(), [[shared], [attached]], "beside the other handle");
    drop(other);
    case.rows.push(row);
    case.reads_all();
}

fn lay(main: &Path, laid: &[Vec<u8>; 3]) {
    for (end, bytes) in ["", "-wal", "-shm"].into_iter().zip(laid) {
        let path = sidecar(main, end);
        fs::write(&path, bytes).expect("lay a file of the store");
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("its mode");
    }
}

fn piece(file: &File, at: u64, length: u64) -> io::Result<u64> {
    let main = MAIN.with_borrow(|main| fs::metadata(main))?;
    assert_eq!(file.metadata()?.ino(), main.ino(), "the main file");
    NOW.set(Some(now() + Duration::from_millis(5)));
    called(Call::Piece { at, length }, "piece").map(|()| length)
}

impl Case {
    fn long(name: &str) -> Self {
        let mut case = Self::new(name, Durability::Full);
        case.store().lock().threshold = u64::from(u32::MAX);
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        let stand = case.stand();
        assert!(i64::from(stand.frames) >= LONG, "{name}: {stand:?}");
        assert_eq!((stand.word, stand.mark), (0, 0), "{name}: no copy");
        case
    }

    fn reopened(&mut self, pieces: &[std::ops::Range<u64>]) {
        drop(self.store.take());
        let store = self.handle();
        store.read_behind_puts(self.main.clone(), pieces.to_vec(), piece);
        let mut state = store.lock();
        let opened = store.opened(&mut state, at()).expect("the file opens");
        assert!(opened.is_some(), "the compartment is open");
        drop(state);
        self.store = Some(store);
        self.hook(full(&self.main));
        calls();
    }

    fn beside(name: &str) -> (Self, FsBlobStore) {
        let mut case = Self::new(name, Durability::Full);
        let beside = case.handle();
        let row = &case.rows[0];
        let read = beside.get(at(), &ContentHash::of(row));
        assert_eq!(read, Ok(Some(row.clone())), "its first use");
        assert_eq!(case.put(LARGE), Ok(()));
        let copied = case.stand();
        assert!(copied.unsynced(), "{copied:?}");
        calls();
        (case, beside)
    }

    fn closes_unsynced(&mut self) {
        FAILS.set("sync");
        drop(self.store.take());
        FAILS.set("");
        assert_eq!(self.stand().word, 1, "the close");
    }

    fn get(&self) -> Result<(), PortError> {
        let row = &self.rows[0];
        let read = self.store().get(at(), &ContentHash::of(row))?;
        assert_eq!(read.as_ref(), Some(row));
        Ok(())
    }
}

fn asked(context: AuthContext<'_>) -> Authorization {
    if let AuthAction::Pragma {
        pragma_name: "wal_checkpoint",
        pragma_value: Some("NOOP"),
    } = context.action
    {
        CALLS.with_borrow_mut(|calls| calls.push(Call::Asked));
    }
    Authorization::Allow
}

#[test]
fn a_close_whose_reading_fails_runs_the_landed_pass() {
    let mut case = Case::long("close_unread");
    case.hook(denied("wal_checkpoint", Some("NOOP"), 0));
    drop(case.store.take());
    assert!(!sidecar(&case.main, "-wal").exists(), "the log leaves");
    case.reads_all();
}

#[test]
fn a_close_leaves_a_long_log_and_an_unsynced_copy_with_no_sync_and_no_pass() {
    let first = sized(LONG);
    for (name, durability, short, copies, stays) in [
        ("close_long", Durability::Full, 0, false, true),
        ("close_short", Durability::Full, 1, false, false),
        ("close_copied", Durability::Full, 0, true, true),
        ("close_long_nosync", Durability::NoSync, 0, false, false),
        ("close_short_nosync", Durability::NoSync, 1, false, false),
    ] {
        let mut case = Case::new(name, durability);
        if !copies {
            case.store().lock().threshold = u64::from(u32::MAX);
        }
        let ahead = usize::try_from(case.stand().frames).expect("a count");
        assert_eq!(case.put(first - 508 * (ahead + short)), Ok(()));
        let stand = case.stand();
        let left = LONG - i64::from(short == 1);
        assert_eq!(i64::from(stand.frames), left, "{name}");
        let copied = if copies { (1, stand.frames) } else { (0, 0) };
        assert_eq!((stand.word, stand.mark), copied, "{name}");
        case.hook(asked);
        calls();
        let laid = bytes(&case.main);
        drop(case.store.take());
        let counts = durability == Durability::Full && !copies;
        let asks = [Call::Asked];
        assert_eq!(
            calls(),
            asks[..usize::from(counts)],
            "{name}: no sync or range of the store"
        );
        assert_eq!(sidecar(&case.main, "-wal").exists(), stays, "{name}");
        assert!(!stays || bytes(&case.main) == laid, "{name}: every byte");
        if counts {
            lay(&case.main, &laid);
            case.reopened(std::slice::from_ref(&(0..4_096)));
            assert_eq!(case.get(), Ok(()), "{name}");
            let last = if stays {
                Call::Log
            } else {
                Call::Cut { word: 0 }
            };
            assert_eq!(calls(), [Call::Log, last], "{name}: the first use");
            if !stays {
                case.store().lock().threshold = 1;
                assert_eq!(case.put(100), Ok(()));
                let read = Call::Piece {
                    at: 0,
                    length: 4_096,
                };
                assert_eq!(calls(), [read], "{name}: a piece handed on");
                assert_eq!(case.put(100), Ok(()));
                let ran = calls();
                assert!(matches!(ran[..], [Call::Full { word: 0, .. }]), "{ran:?}");
            }
        }
        case.reads_all();
    }
}

#[test]
fn a_close_beside_another_handle_syncs_its_copy_ahead_of_that_handles_next_commit() {
    let (mut case, beside) = Case::beside("close_shared");
    let copied = case.stand();
    drop(case.store.take());
    assert_eq!(calls(), [main_synced(false)], "the store's own sync");
    let stand = case.stand();
    assert_eq!((stand.word, stand.salts), (0, copied.salts), "{stand:?}");
    case.store = Some(beside);
    assert_eq!(case.put(100), Ok(()));
    assert!(case.stand().salts != copied.salts, "the log starts anew");
    case.reads_all();

    let (mut case, beside) = Case::beside("close_shared_failed");
    FAILS.set("range");
    let failed = case.put(100).map_err(|(kind, _)| kind);
    assert_eq!(failed, Err(PortErrorKind::OutcomeUnknown));
    FAILS.set("");
    calls();
    drop(case.store.take());
    assert_eq!(calls(), [], "no sync behind a failed range");
    assert_eq!(case.stand().word, 1, "the word stands");
    drop(beside);
    case.reads_all();
}

#[test]
fn a_close_that_cannot_read_the_word_leaves_the_log() {
    let (mut case, beside) = Case::beside("close_unread_word");
    case.closes_unsynced();
    let laid = bytes(&case.main);
    let link = sidecar(&case.main, "-link");
    fs::hard_link(sidecar(&case.main, "-shm"), &link).expect("a second name of the index");
    drop(beside);
    fs::remove_file(&link).expect("one name again");
    assert!(bytes(&case.main) == laid, "behind the last close");
    case.reads_all();
}

#[test]
fn a_handle_that_closes_last_behind_the_unsynced_copy_of_another_leaves_the_log() {
    let (mut case, beside) = Case::beside("close_beside");
    case.closes_unsynced();
    let laid = bytes(&case.main);
    drop(beside);
    assert!(bytes(&case.main) == laid, "behind the last close");
    case.reads_all();
}

fn no_end(context: AuthContext<'_>) -> Authorization {
    match context.action {
        AuthAction::Transaction {
            operation: rusqlite::hooks::TransactionOperation::Begin,
        } => Authorization::Allow,
        AuthAction::Transaction { .. } => Authorization::Deny,
        _ => Authorization::Allow,
    }
}

#[test]
fn each_other_road_that_closes_a_handle_leaves_the_log() {
    for name in [
        "close_adopted",
        "close_refused",
        "close_unnamed",
        "close_retired",
    ] {
        let mut case = Case::new(name, Durability::Full);
        let mut adopted = None;
        if matches!(name, "close_adopted" | "close_refused") {
            assert!(!held(&case.peer()), "{name}: an empty log");
            let store = case.handle();
            let connection = open_file(&case.main).expect("a connection");
            let quiet = connection.execute_batch("PRAGMA wal_autocheckpoint = 0");
            quiet.expect("turn the engine's own pass off");
            store.adopt(at(), connection).expect("adopt it");
            store.lock().threshold = u64::from(u32::MAX);
            adopted = Some(store);
        }
        if name == "close_adopted" {
            case.store = adopted.take();
        }
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        let stand = case.stand();
        assert_eq!(stand.unsynced(), name != "close_adopted", "{name}");
        assert!(i64::from(stand.frames) >= LONG, "{name}: {stand:?}");
        let laid = bytes(&case.main);
        let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
        if adopted.is_some() {
            case.closes_unsynced();
            case.store = adopted;
            let refused = Err((PortErrorKind::Unavailable, HELD.to_owned()));
            assert_eq!(case.put(100), refused, "{name}: the word stands");
        }
        match name {
            "close_unnamed" | "close_refused" => {
                fs::rename(&index, &aside).expect("the index leaves its name");
                drop(case.store.take());
                fs::rename(&aside, &index).expect("the index is back");
            }
            "close_retired" => {
                case.hook(no_end);
                let refused = case.put(100).expect_err("the commit is denied");
                assert_eq!(refused.0, PortErrorKind::OutcomeUnknown);
                case.rows.pop();
                assert!(case.store().lock().open.is_empty(), "the connection leaves");
            }
            _ => drop(case.store.take()),
        }
        assert!(sidecar(&case.main, "-wal").exists(), "{name}: the log");
        assert!(bytes(&case.main)[..2] == laid[..2], "{name}: every byte");
        assert_eq!(case.stand().word, stand.word, "{name}: the word");
        case.reads_all();
    }
}

#[test]
fn a_close_empties_a_settled_log_and_one_restarted_behind_a_first_use() {
    let mut case = Case::new("close_settled", Durability::Full);
    case.store.as_mut().expect("the handle").range = None;
    for len in [LARGE, 100] {
        assert_eq!(case.put(len), Ok(()));
    }
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (0, stand.frames), "{stand:?}");
    assert!(i64::from(stand.frames) >= LONG, "{stand:?}");
    drop(case.store.take());
    assert!(!sidecar(&case.main, "-wal").exists(), "its pass");
    case.reads_all();

    let mut case = Case::long("close_restarted");
    case.reopened(&[]);
    let slices = (0..20).take_while(|_| {
        assert_eq!(case.put(100), Ok(()));
        case.stand().word == 1
    });
    assert!(slices.count() > 2, "the slices");
    assert_eq!(case.put(100), Ok(()));
    let stand = case.stand();
    assert!(i64::from(stand.frames) < LONG, "the log anew: {stand:?}");
    drop(case.store.take());
    assert!(!sidecar(&case.main, "-wal").exists(), "its pass");
    case.reads_all();
}

#[test]
fn a_first_use_of_a_long_log_syncs_it_again_and_leaves_it_to_the_slices() {
    for (name, killed, puts) in [
        ("used_closed_put", false, true),
        ("used_closed_get", false, false),
        ("used_killed_put", true, true),
        ("used_killed_get", true, false),
    ] {
        let mut case = if killed {
            let mut case = Case::new(name, Durability::Full);
            assert_eq!(case.put(LARGE), Ok(()));
            case
        } else {
            Case::long(name)
        };
        let laid = bytes(&case.main);
        let stood = case.stand();
        assert_eq!(stood.unsynced(), killed, "{name}: {stood:?}");
        drop(case.store.take());
        lay(&case.main, &laid);
        case.reopened(&[]);
        case.store().arrivals();
        let used = if puts { case.put(100) } else { Ok(()) };
        assert_eq!(used, Ok(()), "{name}");
        assert_eq!(case.get(), Ok(()), "{name}");
        for row in &case.rows {
            let read = case.store().get(at(), &ContentHash::of(row));
            assert!(
                read == Ok(Some(row.clone())),
                "{name}: a row of {}",
                row.len()
            );
        }
        assert_eq!(calls(), [Call::Log; 2], "{name}: two syncs and no pass");
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (0, 0), "{name}");
        assert_eq!(stand.frames > stood.frames, puts, "{name}: a put appends");
        let [main, log, _] = bytes(&case.main);
        assert!(main == laid[0], "{name}: the main file's bytes");
        assert!(log.starts_with(&laid[1]), "{name}: the log's bytes");
        NOW.set(Some(now() + Duration::from_millis(250)));
        assert_eq!(case.put(100), Ok(()));
        let copied = case.stand();
        assert!(copied.unsynced() && copied.salts == stood.salts, "{name}");
        assert!(matches!(calls()[..], [Call::Full { word: 1, .. }]));
        let slices = (0..20).take_while(|_| {
            assert_eq!(case.put(100), Ok(()));
            case.stand().word == 1
        });
        assert!(slices.count() > 2, "{name}: the slices");
        let ended = case.stand();
        assert_eq!((ended.word, ended.mark), (0, ended.frames), "{name}");
        assert_eq!(case.put(100), Ok(()));
        assert!(case.stand().salts != stood.salts, "{name}: the log anew");
        case.reads_all();
    }
}

#[test]
fn a_first_use_of_a_long_log_writes_each_of_its_bytes_again() {
    thread_local! {
        static WRITTEN: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }
    let mut case = Case::long("used_whole");
    let log = case.stand().log;
    case.reopened(&[]);
    case.hook(|context: AuthContext<'_>| {
        if matches!(context.action, AuthAction::Transaction { .. }) {
            let io = fs::read_to_string("/proc/thread-self/io").expect("the thread's I/O");
            let count = io.lines().find_map(|line| line.strip_prefix("wchar: "));
            let count = count.and_then(|count| count.parse().ok());
            WRITTEN.with_borrow_mut(|written| written.push(count.expect("a count")));
        }
        Authorization::Allow
    });
    assert_eq!(case.get(), Ok(()));
    let written = WRITTEN.take();
    assert_eq!(written.len(), 2, "one transaction");
    assert_eq!(written[1] - written[0], log, "the write-again");
    case.reads_all();
}

#[test]
fn a_first_use_of_a_log_that_a_live_index_counts_as_copied_cuts_it() {
    let mut case = Case::new("used_copied", Durability::Full);
    case.store.as_mut().expect("the handle").range = None;
    for len in [LARGE, 100] {
        assert_eq!(case.put(len), Ok(()));
    }
    let copied = case.stand();
    assert_eq!((copied.word, copied.mark), (0, copied.frames), "{copied:?}");
    assert!(i64::from(copied.frames) >= LONG, "{copied:?}");
    let peer = case.peer();
    case.reopened(&[]);
    assert_eq!(case.get(), Ok(()));
    assert_eq!(calls(), [Call::Log, Call::Cut { word: 0 }]);
    assert_eq!(case.stand().log, 0, "the pass cuts the log");
    drop(peer);
    case.reads_all();
}

#[test]
fn a_first_use_reads_the_word_again_behind_its_write_and_ahead_of_its_pass() {
    for (name, statement) in [
        ("used_begun", "BEGIN IMMEDIATE"),
        ("used_rolled", "ROLLBACK"),
    ] {
        let mut case = Case::long(name);
        let mut first = case.store.take();
        first.as_ref().expect("the handle").lock().threshold = 1;
        case.reopened(&[]);
        let row = numbered(case.rows.len(), 100);
        case.rows.push(row.clone());
        let mut copies = move || {
            if let Some(first) = first.take() {
                drop(first.put(at(), &row));
                FAILS.set("sync");
                drop(first);
                FAILS.set("");
            }
        };
        if statement == "ROLLBACK" {
            let ended = move |event: TraceEvent<'_>| {
                if matches!(event, TraceEvent::Profile(ran, _) if ran.sql() == statement) {
                    copies();
                }
            };
            let mut state = case.store().lock();
            let entry = state.open.get_mut(&at()).expect("the compartment is open");
            let codes = TraceEventCodes::SQLITE_TRACE_PROFILE;
            let traced = entry.connection.trace_v2(codes, Some(ended));
            traced.expect("a trace of each statement's end");
        } else {
            case.hook(move |context: AuthContext<'_>| {
                if matches!(context.action, AuthAction::Transaction { .. }) {
                    copies();
                }
                Authorization::Allow
            });
        }
        for turn in 0..2 {
            let told = case.get().map_err(|error| error.detail().to_owned());
            assert_eq!(told, Err(HELD.to_owned()), "{name}: the word stands");
            let synced = calls().iter().filter(|call| **call == Call::Log).count();
            assert_eq!(synced, 1 - turn, "{name}: the write-again");
        }
        assert_eq!(
            case.store().fault(),
            None,
            "{name}: the handle stays usable"
        );
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (1, stand.frames), "{name}");
        let laid = bytes(&case.main);
        assert!(laid[1].len() > LARGE, "{name}: the log");
        drop(case.store.take());
        assert!(bytes(&case.main) == laid, "{name}: behind the close");
        case.reads_all();
    }
}

#[test]
fn a_put_over_a_torn_commit_behind_a_long_log_is_admitted_and_one_torn_as_well_is_refused() {
    let frame = 24 + 512;
    for (name, marked, torn) in [
        ("torn_unmarked", false, false),
        ("torn_marked", true, false),
        ("torn_twice", true, true),
    ] {
        let mut case = Case::long(name);
        let end = usize::try_from(case.stand().log).expect("a length");
        let unfinished = ContentHash::of(&numbered(9, 20_000));
        assert_eq!(case.store().put(at(), &numbered(9, 20_000)), Ok(unfinished));
        drop(case.store.take());
        let log = sidecar(&case.main, "-wal");
        let mut first = fs::read(&log).expect("the log");
        if marked {
            first[end + 100] ^= 1;
        } else {
            first.truncate(first.len() - frame);
        }
        fs::write(&log, &first).expect("lay the first cut");
        case.reopened(&[]);
        case.store().arrivals();
        assert_eq!(case.put(100), Ok(()), "{name}");
        assert_eq!(calls(), [Call::Log; 2], "{name}: no pass");
        let live = 32 + frame * usize::try_from(case.stand().frames).expect("a count");
        let kept = case.stand().log == first.len() as u64;
        assert!(
            kept && end < live && live + 3 * frame < first.len(),
            "{name}"
        );
        drop(case.store.take());
        if torn {
            let mut second = fs::read(&log).expect("the log");
            second[live - frame + 16..live].copy_from_slice(&first[live - frame + 16..live]);
            fs::write(&log, &second).expect("lay the second cut");
            for _ in 0..2 {
                case.reopened(&[]);
                let refused = case.get().map_err(|error| error.kind());
                assert_eq!(refused, Err(PortErrorKind::Unavailable), "{name}");
                let fault = case.store().fault().map(|fault| fault.step);
                assert_eq!(fault, Some(FIRST_USE[4]), "{name}");
                drop(case.store.take());
                assert!(fs::read(&log).expect("the log") == second, "{name}");
            }
            case.rows.pop();
            second.truncate(end);
            fs::write(&log, &second).expect("lay the answered puts alone");
        } else {
            case.reopened(&[]);
            assert_eq!(case.get(), Ok(()), "{name}");
            assert_eq!(calls(), [Call::Log; 2], "{name}: no pass");
            assert_eq!(case.store().get(at(), &unfinished), Ok(None), "{name}");
        }
        case.reads_all();
    }
}

#[test]
fn a_first_use_of_a_long_log_beside_a_read_is_done_and_a_close_behind_it_keeps_every_byte() {
    let mut case = Case::long("used_read");
    let answered = usize::try_from(case.stand().log).expect("a length");
    assert_eq!(case.put(100), Ok(()));
    drop(case.store.take());
    let ahead = bytes(&case.main);
    assert!(ahead[1].len() > answered, "one commit more");
    let reader = case.peer();
    let snapshot = "BEGIN; SELECT count(*) FROM blob";
    reader.execute_batch(snapshot).expect("a reader's snapshot");
    case.reopened(&[]);
    assert_eq!(case.get(), Ok(()), "beside the read");
    assert_eq!(calls(), [Call::Log; 2], "no pass");
    drop(reader);
    drop(case.store.take());
    let mut laid = bytes(&case.main);
    assert!(laid[..2] == ahead[..2], "behind the close");
    assert_eq!(case.stand().word, 0);
    laid[1].truncate(answered);
    lay(&case.main, &laid);
    case.rows.pop();
    case.reads_all();

    let mut case = Case::long("used_unsynced");
    drop(case.store.take());
    let ahead = bytes(&case.main);
    case.reopened(&[]);
    FAILS.set("log");
    let refused = case.put(100).expect_err("the sync of the log fails");
    assert_eq!(refused.0, PortErrorKind::Unavailable);
    let fault = case.store().fault().expect("the quarantine");
    assert_eq!(fault.step, FIRST_USE[1]);
    FAILS.set("");
    drop(case.store.take());
    assert!(bytes(&case.main)[..2] == ahead[..2], "behind the close");
    case.reads_all();
}

#[test]
fn a_long_log_that_does_not_stand_as_it_was_written_is_refused_with_its_bytes_kept() {
    for (name, step) in [
        ("refused_index", FIRST_USE[2]),
        ("refused_block", FIRST_USE[3]),
        ("refused_commit", FIRST_USE[4]),
    ] {
        let mut case = Case::long(name);
        let end = usize::try_from(case.stand().log).expect("a length");
        for _ in 0..3 {
            assert_eq!(case.put(100), Ok(()));
        }
        drop(case.store.take());
        let peer = (name == "refused_index").then(|| case.peer());
        let mut log = fs::read(sidecar(&case.main, "-wal")).expect("the log");
        match name {
            "refused_block" => log[..4_096].fill(0),
            "refused_commit" => log[end + 100] ^= 1,
            _ => log[1_000] ^= 1,
        }
        fs::write(sidecar(&case.main, "-wal"), log).expect("lay the log");
        let ahead = bytes(&case.main);
        case.reopened(&[]);
        for answer in [case.get(), case.store().put(at(), b"new").map(drop)] {
            let kind = answer.map_err(|error| error.kind());
            assert_eq!(kind, Err(PortErrorKind::Unavailable), "{name}");
        }
        let fault = case.store().fault().map(|fault| fault.step);
        assert_eq!(fault, Some(step), "{name}");
        assert_eq!(calls(), [], "{name}: no sync and no pass");
        drop(case.store.take());
        drop(peer);
        assert!(bytes(&case.main)[..2] == ahead[..2], "{name}");
        case.dir.finish();
    }
}

#[test]
fn the_named_pieces_are_read_behind_the_puts_and_the_copy_begins_behind_the_last() {
    let ends = [8_192, 8_192 + RANGE, 8_192 + 2 * RANGE];
    let pieces = [
        0..4_096,
        ends[0]..ends[1],
        ends[1]..ends[2],
        ends[2]..ends[2] + 4_096,
    ];
    let read = |at, length| Call::Piece { at, length };
    let (one, two) = (read(0, 4_096), read(8_192, RANGE));
    for name in ["pieces", "pieces_failed", "pieces_bound"] {
        let mut case = Case::long(name);
        case.reopened(&pieces);
        assert_eq!(case.get(), Ok(()), "{name}");
        assert_eq!(calls(), [Call::Log; 2], "{name}: a first use reads none");
        if name == "pieces_failed" {
            FAILS.set("piece");
            assert_eq!(case.put(100), Ok(()), "{name}");
            let ran = calls();
            assert_eq!(ran[0], one, "{name}: {ran:?}");
            assert!(matches!(ran[1..], [Call::Full { word: 1, .. }]), "{ran:?}");
            assert_eq!(case.store().fault(), None, "{name}");
            FAILS.set("");
            assert_eq!(case.put(100), Ok(()), "{name}");
            let ran = calls();
            let ranged = |call: &Call| matches!(call, Call::Range { .. });
            assert!(
                ran.iter().all(ranged),
                "{name}: a slice and no piece: {ran:?}"
            );
            let slices = (0..20).take_while(|_| {
                assert_eq!(case.put(100), Ok(()));
                case.stand().word == 1
            });
            assert!(slices.count() > 2, "{name}: the slices");
            assert_eq!(case.stand().word, 0, "{name}: the end of the slices");
            assert_eq!(case.put(100), Ok(()));
            let read = |call: &Call| matches!(call, Call::Piece { .. });
            assert!(!calls().iter().any(read), "{name}: the rest is dropped");
            case.reads_all();
            continue;
        }
        assert_eq!(case.put(100), Ok(()));
        assert_eq!(calls(), [one, two], "{name}: 10 ms at 5 ms a piece");
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (0, 0), "{name}: no copy");
        if name == "pieces_bound" {
            case.store().lock().bound = stand.log / 7 * 4;
            assert_eq!(case.put(100), Ok(()));
            assert_eq!(calls(), [Call::Cut { word: 0 }], "{name}");
            assert!(case.stand().log < stand.log, "the pass cuts the log");
            assert_eq!(case.put(100), Ok(()));
            assert_eq!(calls(), [], "{name}: the pieces are dropped");
            case.reads_all();
            continue;
        }
        let repeat = case.store().put(at(), &case.rows[0]);
        assert_eq!(repeat, Ok(ContentHash::of(&case.rows[0])));
        assert_eq!(calls(), [], "a repeat commits nothing");
        assert_eq!(case.put(100), Ok(()));
        let ran = calls();
        let last = [read(8_192 + RANGE, RANGE), read(8_192 + 2 * RANGE, 4_096)];
        assert_eq!(ran[..2], last, "{ran:?}");
        assert!(matches!(ran[2..], [Call::Full { word: 1, .. }]), "{ran:?}");
        assert!(case.stand().unsynced(), "the copy behind the last piece");
        case.reads_all();
    }
}

impl Case {
    fn used(name: &str, more: usize, pieces: &[std::ops::Range<u64>]) -> (Self, u64) {
        let mut case = Self::long(name);
        assert_eq!(case.put(more), Ok(()), "{name}");
        case.reopened(pieces);
        assert_eq!(case.get(), Ok(()), "{name}: the first use");
        let bound = case.stand().log + 1;
        case.store().lock().bound = bound;
        calls();
        (case, bound)
    }

    fn ran(&mut self, len: usize) -> Vec<Call> {
        assert_eq!(self.put(len), Ok(()));
        calls()
    }
}

fn copies(ran: &[Call]) -> bool {
    matches!(ran, [Call::Full { word: 1, .. }])
}

fn slices(ran: &[Call]) -> bool {
    let range = |call: &Call| matches!(call, Call::Range { .. });
    !ran.is_empty() && ran.iter().all(range)
}

#[test]
fn past_the_bound_the_rounds_behind_a_first_use_run_in_slices_until_a_short_one_ends() {
    let (mut case, bound) = Case::used("cut_rounds", 3_000_000, &[]);
    assert!(copies(&case.ran(100)), "the first copy");
    for (round, len) in [LARGE, 600_000, 600_000].into_iter().enumerate() {
        let copied = case.stand();
        assert!(copied.unsynced() && copied.log >= bound, "{copied:?}");
        let mut ran = case.ran(len);
        while case.stand().mark == copied.mark {
            assert!(slices(&ran), "round {round}: {ran:?}");
            ran = case.ran(100);
        }
        let settled = matches!(
            ran[..],
            [.., Call::Main { word: 1, .. }, Call::Full { word: 1, .. }]
        );
        assert!(settled, "round {round}: {ran:?}");
        let next = i64::from(case.stand().mark - copied.mark);
        assert_eq!(next >= LONG, round == 0, "round {round}: {next} frames");
    }
    assert!(case.stand().log < bound / 4 * 7, "under the longer cut");
    assert_eq!(case.ran(100), [main_synced(false), Call::Cut { word: 0 }]);
    assert!(case.stand().log < bound, "the pass cuts the log");
    case.reads_all();
}

#[test]
fn each_landed_pass_behind_a_first_use_brings_the_cut_back_to_the_bound() {
    let pieces: Vec<_> = (0..8_u64).map(|n| n * 4_096..(n + 1) * 4_096).collect();
    let read = |n: u64| Call::Piece {
        at: n * 4_096,
        length: 4_096,
    };
    for name in ["cut_slices", "cut_pieces", "cut_unprepared"] {
        let named = if name == "cut_pieces" {
            &pieces[..]
        } else {
            &[]
        };
        let (mut case, bound) = Case::used(name, 100, named);
        let len = |bytes: u64| usize::try_from(bytes).expect("a length");
        let cut = Call::Cut { word: 0 };
        if name == "cut_unprepared" {
            let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
            fs::rename(&index, &aside).expect("the index leaves its name");
            assert_eq!(case.ran(100), [cut], "{name}: in the place of the copy");
            fs::rename(&aside, &index).expect("the index is back");
        } else {
            let first = case.ran(100);
            assert!(case.stand().log >= bound, "{name}: past the bound");
            let second = case.ran(len(bound / 4 * 3));
            assert!(case.stand().log >= bound / 4 * 7, "{name}: the longer cut");
            let third = case.ran(100);
            if name == "cut_pieces" {
                assert_eq!([first, second].concat(), [0, 1, 2, 3].map(read), "{name}");
                assert_eq!(third, [cut], "{name}: with pieces left");
            } else {
                assert!(copies(&first) && slices(&second), "{name}: {second:?}");
                assert_eq!(third, [main_synced(false), cut], "{name}: with slices left");
            }
        }
        assert!(case.stand().log < bound, "{name}: the pass cuts the log");
        assert!(copies(&case.ran(len(bound))), "{name}: a later copy");
        let log = case.stand().log;
        assert!((bound..bound / 4 * 7).contains(&log), "{name}: {log}");
        assert_eq!(
            case.ran(100),
            [main_synced(false), cut],
            "{name}: the bound"
        );
        case.reads_all();
    }
}

#[test]
fn a_held_pass_behind_a_first_use_leaves_the_longer_cut() {
    let (mut case, bound) = Case::used("cut_held", 100, &[]);
    let reader = case.peer();
    let snapshot = "BEGIN; SELECT count(*) FROM blob";
    reader.execute_batch(snapshot).expect("a reader's snapshot");
    let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
    for turn in 0..4 {
        if turn == 2 {
            fs::rename(&index, &aside).expect("the index leaves its name");
            let landed = [Call::Cut { word: 0 }];
            assert_eq!(case.ran(100), landed, "in the place of the copy");
            fs::rename(&aside, &index).expect("the index is back");
        } else {
            assert!(copies(&case.ran(100)), "turn {turn}: a held copy");
        }
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (0, 0), "turn {turn}: {stand:?}");
        assert!(stand.log >= bound, "turn {turn}: past the bound");
    }
    reader.execute_batch("COMMIT").expect("the reader ends");
    assert!(
        copies(&case.ran(100)) && case.stand().unsynced(),
        "the copy"
    );
    assert!(slices(&case.ran(100)), "no pass past the bound");
    drop(reader);
    case.reads_all();
}

#[test]
fn from_half_the_bound_a_note_puts_nothing_off_and_a_pass_cuts_while_the_cut_is_longer() {
    for (name, quarters) in [("cut_half", 5), ("cut_past", 3)] {
        let (mut case, log) = Case::used(name, 100, &[]);
        case.store().lock().bound = log / 4 * quarters;
        case.store().arrivals();
        assert!(copies(&case.ran(100)), "{name}: the note puts nothing off");
        let mut ran = case.ran(100);
        while case.stand().word == 1 {
            assert!(slices(&ran), "{name}: {ran:?}");
            case.store().arrivals();
            ran = case.ran(100);
        }
        let ended = [main_synced(false), Call::Cut { word: 0 }];
        assert!(ran.ends_with(&ended), "{name}: the last pass: {ran:?}");
        assert_eq!(case.stand().log, 0, "{name}: the pass cuts the log");
        case.reads_all();
    }
}

#[test]
fn one_piece_left_holds_the_copy_back_at_half_the_bound_and_the_engines_lock_stands() {
    let mut case = Case::long("pieces_half");
    case.reopened(&[0..4_096, 4_096..8_192, 8_192..12_288]);
    assert_eq!(case.get(), Ok(()));
    case.store().lock().bound = 2 * case.stand().log;
    let locks = posix_locks(&case.main);
    assert_eq!(locks, ["READ 1073741826 1073742335"]);
    calls();
    let read = |at| Call::Piece { at, length: 4_096 };
    assert_eq!(case.put(100), Ok(()));
    assert_eq!(calls(), [read(0), read(4_096)], "no pass");
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (0, 0), "no copy");
    assert_eq!(posix_locks(&case.main), locks, "behind the reads");
    assert_eq!(case.put(100), Ok(()));
    let ran = calls();
    assert_eq!(ran[0], read(8_192), "{ran:?}");
    assert!(matches!(ran[1..], [Call::Full { word: 1, .. }]), "{ran:?}");
    case.reads_all();
}

#[test]
fn a_put_reads_the_pieces_of_its_own_compartment_alone() {
    let mut case = Case::new("pieces_own", Durability::Full);
    let other = compartment(678);
    let beside = case.store().path(other);
    case.dir.made_database(beside.clone());
    assert!(case.store().put(other, b"one").is_ok());
    drop(case.store.take());
    MAIN.set(beside.clone());
    let store = case.handle();
    store.read_behind_puts(beside, vec![0..4_096, 4_096..8_192], piece);
    case.store = Some(store);
    calls();
    assert_eq!(case.put(100), Ok(()));
    assert_eq!(calls(), [], "no piece of the other compartment");
    assert!(case.store().put(other, b"two").is_ok());
    let read = |at| Call::Piece { at, length: 4_096 };
    assert_eq!(calls(), [read(0), read(4_096)]);
    MAIN.set(case.main.clone());
    case.reads_all();
}
