use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
use crate::slices::{AGAIN, LONG, PAST, RANGE, SLICE, judged};
use crate::write::{FIRST_USE, NO_CHECKPOINT_ON_CLOSE as NO_PASS, Pass};
use crate::{Durability, FsBlobStore};

const LARGE: usize = 2_200_000;
const UNREAD: &str = "copy the compartment's log failed: I/O error, code 5";
const HELD: &str = "empty the compartment's log failed: busy error, code 5";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Call {
    Range { at: u64, length: u64 },
    Piece { at: u64, length: u64 },
    Log,
    Asked,
    Main { word: u32, frames: bool, held: bool },
    Full { word: u32, open: usize, off: bool },
    Cut { word: u32, off: bool },
    Close { word: u32, frames: bool },
}

thread_local! {
    static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
    static MAIN: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
    static CALLS: RefCell<Vec<Call>> = const { RefCell::new(Vec::new()) };
    static FAILS: Cell<&'static str> = const { Cell::new("") };
    static PEER: RefCell<Option<Connection>> = const { RefCell::new(None) };
    static LOST: Cell<bool> = const { Cell::new(false) };
    static SETTER: RefCell<Option<FsBlobStore>> = const { RefCell::new(None) };
}

fn now() -> Instant {
    NOW.get().expect("the case sets the clock")
}

fn failing(fails: bool) -> io::Result<()> {
    match LOST.take() || fails {
        true => Err(io::Error::from_raw_os_error(5)),
        false => Ok(()),
    }
}

fn called(call: Call, by: &str) -> io::Result<()> {
    CALLS.with_borrow_mut(|calls| calls.push(call));
    failing(FAILS.get() == by)
}

fn range(file: &File, at: u64, length: u64) -> io::Result<()> {
    let main = MAIN.with_borrow(|main| fs::metadata(main))?;
    assert_eq!(file.metadata()?.ino(), main.ino(), "the main file");
    if at == PAST {
        assert_eq!(length, 1, "one byte behind every page");
        return failing(false);
    }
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
            let again = CALLS.with_borrow(|calls| calls.contains(&Call::Log));
            called(Call::Log, if again { "log2" } else { "log" })?;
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
        LOST.set(false);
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

    fn opened_beside(&self, of: CompartmentId) -> FsBlobStore {
        let beside = open(&self.root);
        let mut state = beside.lock();
        let opened = beside.opened(&mut state, of).expect("the file opens");
        assert!(opened.is_some(), "the compartment is open");
        drop(state);
        beside
    }

    fn traced(&self, of: CompartmentId) {
        let main = self.store().path(of);
        let closing = move |event: TraceEvent<'_>| {
            if let TraceEvent::Close(_) = event {
                let Stand { word, log, .. } = Stand::of(&main);
                let frames = log > 32;
                CALLS.with_borrow_mut(|calls| calls.push(Call::Close { word, frames }));
            }
        };
        let mut state = self.store().lock();
        let entry = state.open.get_mut(&of).expect("the compartment is open");
        let codes = TraceEventCodes::SQLITE_TRACE_CLOSE;
        let traced = entry.connection.trace_v2(codes, Some(closing));
        traced.expect("a trace of the close");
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
    let mut off = false;
    move |context: AuthContext<'_>| {
        let AuthAction::Pragma {
            pragma_name,
            pragma_value: Some(value),
        } = context.action
        else {
            return Authorization::Allow;
        };
        if pragma_name == "synchronous" {
            off = value == "OFF";
        }
        if pragma_name == "wal_checkpoint" && ["FULL", "TRUNCATE"].contains(&value) {
            let table = fs::read_dir("/proc/self/fd").expect("the descriptor table");
            let names = table.map(|entry| fs::read_link(entry.expect("an entry").path()));
            let real = fs::canonicalize(&main).expect("the main file's path");
            let open = names.filter(|name| name.as_ref().is_ok_and(|name| *name == real));
            let (word, open) = (Stand::of(&main).word, open.count());
            let call = match value {
                "FULL" => Call::Full { word, open, off },
                _ => Call::Cut { word, off },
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

const fn cut() -> Call {
    let (word, off) = (0, false);
    Call::Cut { word, off }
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
    assert_eq!((LONG, AGAIN, RANGE), (4_096, 1_024, 262_144));
    const { assert!(PAST > 512_u64 << 32 && PAST < 4_096_u64 << 32) };
    let long = filling(9);
    let mut case = Case::new("slices", Durability::Full);
    case.hook(full(&case.main));
    PEER.set(Some(case.peer()));
    assert_eq!(case.put(long), Ok(()));
    let copied = case.stand();
    assert!(copied.unsynced(), "{copied:?}");
    let length = fs::metadata(&case.main).expect("the main file").len();
    assert_eq!(length, 9 * RANGE, "whole ranges");
    let (word, open, off) = (1, 4, true);
    let copy = Call::Full { word, open, off };
    assert_eq!(calls(), [copy], "the engine's three and the store's own");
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
    let last = |call: &Call| matches!(call, Call::Full { word: 0, off, .. } if !off);
    assert!(ended.len() == 3 && last(&ended[2]), "{ended:?}");
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (0, stand.frames), "the last pass");
    PEER.set(None);
    assert_eq!(case.put(100), Ok(()));
    assert!(case.stand().frames < copied.frames, "the log starts anew");
    assert_eq!(calls(), []);
    case.reads_all();
}

#[test]
fn a_long_batch_between_two_slices_begins_no_second_copy() {
    let mut case = Case::new("slices_over", Durability::Full);
    PEER.set(Some(case.peer()));
    assert_eq!(case.put(LARGE), Ok(()));
    let copied = case.stand();
    assert!(copied.unsynced(), "{copied:?}");
    assert_eq!(case.put(LARGE), Ok(()));
    assert_eq!(calls(), ranges(0..2), "one slice");
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (1, copied.mark), "{stand:?}");
    assert_eq!(stand.salts, copied.salts, "the batch appends");
    assert!(i64::from(stand.frames - stand.mark) >= LONG, "{stand:?}");
    for turn in 1..4 {
        assert_eq!(case.put(100), Ok(()));
        assert_eq!(calls(), ranges(2 * turn..2 * turn + 2), "turn {turn}");
    }
    case.store().arrivals();
    assert_eq!(case.put(100), Ok(()));
    let ended = [ranges(8..9), vec![main_synced(true)]].concat();
    assert_eq!(calls(), ended, "the first copy's sync");
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (1, stand.frames), "a second copy");
    PEER.set(None);
    case.reads_all();
}

#[test]
fn each_pass_but_a_copy_runs_at_the_stores_level() {
    use std::sync::{Arc, Mutex};

    let mut case = Case::new("slices_levels", Durability::Full);
    case.store.as_mut().expect("the handle").range = None;
    let passes = Arc::new(Mutex::new(Vec::new()));
    let (seen, mut level) = (Arc::clone(&passes), "2".to_owned());
    case.hook(move |context: AuthContext<'_>| {
        if let AuthAction::Pragma {
            pragma_name,
            pragma_value: Some(value),
        } = context.action
        {
            match (pragma_name, value) {
                ("synchronous", set) => level = set.to_owned(),
                ("wal_checkpoint", "FULL" | "TRUNCATE") => {
                    let mut seen = seen.lock().expect("the passes");
                    seen.push([value.to_owned(), level.clone()]);
                }
                _ => {}
            }
        }
        Authorization::Allow
    });
    let ran = || std::mem::take(&mut *passes.lock().expect("the passes"));
    assert_eq!(case.put(LARGE), Ok(()));
    assert!(case.stand().unsynced(), "a copy");
    assert_eq!(ran(), [["FULL", "OFF"]], "the copy");
    assert_eq!(case.put(100), Ok(()));
    assert_eq!(ran(), [["FULL", "2"]], "the pass that ends the round");
    assert_eq!(case.put(LARGE / 2), Ok(()));
    assert_eq!(ran(), [["FULL", "2"]], "a pass short of a copy");
    let length = case.stand().log;
    let mut state = case.store().lock();
    (state.bound, state.threshold) = (length, 1);
    drop(state);
    assert_eq!(case.put(100), Ok(()));
    let (cut, whole) = (["TRUNCATE", "2"], ["FULL", "2"]);
    assert_eq!(ran(), [cut, whole], "at the bound, and behind that cut");
    case.store().lock().bound = 2 * case.stand().log;
    assert_eq!(case.put(100), Ok(()));
    assert_eq!(ran(), [cut], "from half the bound on, one pass");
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
        let whole = [main_synced(false); 2];
        assert_eq!(calls(), whole, "{name}: ahead of the commit and behind it");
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
    assert_eq!(calls(), [main_synced(true), cut()]);
    assert!(case.stand().log < long.log, "the pass cuts the log");
    PEER.set(None);
    case.reads_all();
}

#[test]
fn a_connection_that_turned_its_put_back_syncs_its_copy_ahead_of_its_close() {
    use rusqlite::hooks::TransactionOperation::{Rollback, Unknown};

    for (name, stuck) in [("slices_stuck", true), ("slices_turned_back", false)] {
        let mut case = Case::new(name, Durability::Full);
        assert_eq!(case.put(LARGE), Ok(()));
        assert!(case.stand().unsynced(), "{name}: a copy");
        case.hook(move |context: AuthContext<'_>| match context.action {
            AuthAction::Transaction { operation }
                if operation == Unknown || (stuck && operation == Rollback) =>
            {
                Authorization::Deny
            }
            _ => Authorization::Allow,
        });
        case.traced(at());
        let beside = case.opened_beside(at());
        let answer = case.put(100).map_err(|(kind, _)| kind);
        assert_eq!(answer, Err(PortErrorKind::OutcomeUnknown), "no COMMIT");
        case.rows.pop();
        let closed = case.store().lock().open.is_empty();
        assert_eq!(closed, stuck, "{name}: the put closes a stuck connection");
        drop(case.store.take());
        let (word, frames) = (0, true);
        let ended = [main_synced(false), Call::Close { word, frames }];
        assert_eq!(calls(), ended, "{name}");
        drop(beside);
        case.reads_all();
    }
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
        if fails.is_empty() {
            case.closes_unsynced(adopts);
        } else {
            let beside = case.opened_beside(at());
            drop(case.store.take());
            assert_eq!(case.stand().word, 1, "{name}: no sync behind the failure");
            drop(beside);
        }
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
fn a_handle_refused_over_the_word_works_again_behind_the_setters_sync() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut case = Case::new("slices_refused", Durability::Full);
    let peer = case.peer();
    assert!(!held(&peer) && case.stand().log == 0, "an empty log");
    let next = case.handle();
    let connection = open_file(&case.main).expect("a connection");
    next.adopt(at(), connection).expect("adopt it");
    drop(peer);
    case.store.as_mut().expect("the handle").range = None;
    assert_eq!(case.put(LARGE), Ok(()));
    let stored = ContentHash::of(&case.rows[1]);
    let begun = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&begun);
    let hook = move |context: AuthContext<'_>| {
        if let AuthAction::Transaction { .. } = context.action {
            counted.fetch_add(1, Ordering::SeqCst);
        }
        Authorization::Allow
    };
    let mut state = next.lock();
    let entry = state.open.get_mut(&at()).expect("the compartment is open");
    entry.connection.authorizer(Some(hook)).expect("the hook");
    drop(state);
    let read = || {
        let read = next.get(at(), &stored);
        let read = read.map(|row| row.is_some());
        read.map_err(|error| error.detail().to_owned())
    };
    assert_eq!(read(), Err(HELD.to_owned()), "the setter's copy");
    assert_eq!(begun.load(Ordering::SeqCst), 0, "no transaction");
    assert_eq!(case.put(100), Ok(()));
    assert_eq!(case.stand().word, 0, "the setter's sync");
    assert_eq!(read(), Ok(true), "the same handle");
    let close = next.lock().open[&at()].connection.db_config(NO_PASS);
    assert_eq!(close, Ok(false), "its close copies, as at its admission");
    drop(next);
    case.reads_all();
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
    let (word, open, off) = (1, 4, true);
    let one = Call::Full { word, open, off };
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
    let (word, open, off) = (0, 1, false);
    assert_eq!(calls(), [Call::Full { word, open, off }]);
    assert_eq!(synchronous(case.store(), at()), 1, "the level");
    case.reads_all();
}

#[test]
fn a_copy_beside_a_held_write_lock_writes_no_page_and_leaves_the_mark() {
    let mut case = Case::new("slices_write_lock", Durability::Full);
    let ahead = fs::read(&case.main).expect("the main file");
    PEER.set(Some(case.peer()));
    case.hook(|context: AuthContext<'_>| {
        if let AuthAction::Pragma {
            pragma_name: "wal_checkpoint",
            pragma_value: Some("FULL"),
        } = context.action
        {
            let locked = PEER.with_borrow(|peer| {
                let peer = peer.as_ref().expect("the peer");
                peer.execute_batch("BEGIN IMMEDIATE")
            });
            locked.expect("the write lock behind the commit");
            let (word, off) = (MAIN.with_borrow(|main| Stand::of(main)).word, true);
            CALLS.with_borrow_mut(|calls| calls.push(Call::Cut { word, off }));
        }
        Authorization::Allow
    });
    assert_eq!(case.put(LARGE), Ok(()));
    let (word, off) = (1, true);
    assert_eq!(calls(), [Call::Cut { word, off }], "one copy, turned away");
    let stand = case.stand();
    assert!(i64::from(stand.frames) >= LONG, "{stand:?}");
    assert_eq!((stand.word, stand.mark), (0, 0), "{stand:?}");
    assert!(fs::read(&case.main).expect("the main file") == ahead);
    assert_eq!(case.store().fault(), None, "a usable handle");
    PEER.set(None);
    case.hook(|_: AuthContext<'_>| Authorization::Allow);
    assert_eq!(case.put(100), Ok(()));
    assert!(case.stand().unsynced(), "the next put copies");
    case.reads_all();
}

fn answered(
    answer: Authorization,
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
            answer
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
            let (word, off) = (1, true);
            CALLS.with_borrow_mut(|calls| calls.push(Call::Cut { word, off }));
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
    let rows = [
        ("range", "range", UNREAD.to_owned()),
        ("sync", "sync", UNREAD.to_owned()),
        ("bound", "sync", UNREAD.to_owned()),
        ("copy", "", code(23)),
        ("level", "", code(23)),
        ("unrestored", "", code(0)),
        ("word", "", code(0)),
        ("bound_word", "", code(0)),
    ];
    let shared = rows.clone().map(|row| (row, true));
    let alone = rows.map(|row| (row, false));
    for ((name, fails, detail), shares) in alone.into_iter().chain(shared) {
        let mut case = Case::new(&format!("slices_failed_{name}"), Durability::Full);
        let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
        let (deny, ignore) = (Authorization::Deny, Authorization::Ignore);
        let mut len = LARGE;
        match name {
            "copy" => case.hook(answered(deny, "wal_checkpoint", Some("FULL"), 0)),
            "level" => case.hook(answered(deny, "synchronous", None, 1_000)),
            "unrestored" => case.hook(answered(ignore, "synchronous", Some("2"), 1_000)),
            _ => {
                assert_eq!(case.put(len), Ok(()), "{name}");
                len = 100;
            }
        }
        let (bound, word) = (name.starts_with("bound"), name.ends_with("word"));
        if bound {
            case.store().lock().bound = 1;
        }
        if word {
            fs::rename(&index, &aside).expect("the index leaves its name");
            case.store.as_mut().expect("the handle").range = None;
        }
        FAILS.set(fails);
        let puts = if name == "sync" { 4 } else { 0 };
        for _ in 0..puts {
            assert_eq!(case.put(len), Ok(()), "{name}: a slice");
        }
        let kind = match bound {
            true => PortErrorKind::Unavailable,
            false => PortErrorKind::OutcomeUnknown,
        };
        assert_eq!(case.put(len), Err((kind, detail)), "{name}");
        assert!(case.store().fault().is_some(), "{name}: the quarantine");
        FAILS.set("");
        if word {
            fs::rename(&aside, &index).expect("the index is back");
        }
        if name == "unrestored" {
            assert_eq!(synchronous(case.store(), at()), 0, "the level at OFF");
        }
        calls();
        let peer = case.peer();
        assert!(name == "copy" || held(&peer), "{name}: the read stands");
        drop(peer);
        case.closes_failed(name, shares);
        case.reads_all();
    }
}

#[test]
fn a_copy_that_cannot_write_the_word_first_gives_way_to_the_landed_pass() {
    for (name, word, end, rounds) in [
        ("slices_other", 1, None, 0),
        ("slices_unnamed", 0, Some("-shm"), 0),
        ("slices_moved", 0, Some(""), 0),
        ("slices_replaced", 0, Some(""), 0),
        ("slices_replaced_later", 0, Some(""), 1),
    ] {
        let mut case = Case::new(name, Durability::Full);
        case.store.as_mut().expect("the handle").range = None;
        for _ in 0..rounds {
            assert_eq!(case.put(LARGE), Ok(()), "{name}");
            assert!(case.stand().unsynced(), "{name}: a round ahead");
            assert_eq!(case.put(100), Ok(()), "{name}");
        }
        calls();
        plant(&case.main, word);
        let aside = sidecar(&case.main, "-aside");
        let named = end.map(|end| sidecar(&case.main, end));
        if let Some(named) = &named {
            fs::rename(named, &aside).expect("the file leaves its name");
        }
        if name.starts_with("slices_replaced") {
            fs::copy(&aside, &case.main).expect("another file of the store");
        }
        case.hook(|context: AuthContext<'_>| {
            let AuthAction::Pragma {
                pragma_name: "synchronous",
                pragma_value: Some("OFF"),
            } = context.action
            else {
                return Authorization::Allow;
            };
            let (word, off) = (0, true);
            CALLS.with_borrow_mut(|calls| calls.push(Call::Cut { word, off }));
            Authorization::Allow
        });
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        assert_eq!(synchronous(case.store(), at()), 2, "{name}: the level");
        case.hook(|_: AuthContext<'_>| Authorization::Allow);
        if let Some(named) = &named {
            fs::rename(&aside, named).expect("the file is back");
        }
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (word, stand.frames), "{name}");
        assert!(!held(&case.peer()), "{name}: no read stands");
        assert_eq!(calls(), [], "{name}: no level at OFF, no sync of its own");
        plant(&case.main, 0);
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        assert!(case.stand().unsynced(), "{name}: the handle copies again");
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
    let fails: crate::SyncRange = |_, at, _| match at {
        PAST => Ok(()),
        _ => Err(io::Error::from_raw_os_error(5)),
    };
    for (name, range) in [("slices_locks", None), ("slices_locks_failed", Some(fails))] {
        let mut case = Case::new(name, Durability::Full);
        drop(case.store.take());
        let (one, other) = (open(&case.root).ranged(range), open(&case.root));
        let row = numbered(9, LARGE);
        assert_eq!(one.put(at(), &row), Ok(ContentHash::of(&row)));
        let copied = one.lock().open[&at()].slices.is_some();
        assert!(copied, "a copy, with the store's own descriptor open");
        let mut state = other.lock();
        let opened = other.opened(&mut state, at()).expect("the file opens");
        assert!(opened.is_some(), "the compartment is open");
        drop(state);
        if range.is_some() {
            let failed = one.put(at(), b"a row").map_err(|error| error.kind());
            assert_eq!(failed, Err(PortErrorKind::OutcomeUnknown), "the range");
            case.rows.push(b"a row".to_vec());
        }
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
}

#[test]
fn a_whole_copy_that_answers_held_or_busy_ends_as_a_failed_one() {
    let failed = |told: &str| format!("copy the compartment's log failed: {told}");
    let private = OpenFlags::SQLITE_OPEN_PRIVATE_CACHE;
    let sharing = OpenFlags::SQLITE_OPEN_SHARED_CACHE;
    let rows = [
        ("slices_interrupted", private, failed("other error, code 0")),
        ("slices_schema", sharing, failed("busy error, code 262")),
    ];
    let shared = rows.clone().map(|row| (row, true));
    let alone = rows.map(|row| (row, false));
    for ((name, cache, detail), shares) in alone.into_iter().chain(shared) {
        let mut case = Case::new(name, Durability::Full);
        case.store = Some(case.handle());
        let connected = || {
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | cache;
            Connection::open_with_flags(&case.main, flags).expect("a connection")
        };
        let marked = || {
            let (word, off) = (1, true);
            CALLS.with_borrow_mut(|calls| calls.push(Call::Cut { word, off }));
        };
        let mut adopted = connected();
        let quiet = adopted.execute_batch("PRAGMA wal_autocheckpoint = 0");
        quiet.expect("turn the engine's own pass off");
        if name == "slices_interrupted" {
            let (main, mut fired) = (case.main.clone(), false);
            let interrupts = move || {
                let fires = !fired && Stand::of(&main).unsynced();
                fired |= fires;
                fires.then(marked).is_some()
            };
            let set = adopted.progress_handler(1, Some(interrupts));
            set.expect("the caller's progress handler");
        } else {
            let (main, sibling) = (case.main.clone(), connected());
            let locking = move |event: TraceEvent<'_>| {
                if let TraceEvent::Profile(statement, _) = event
                    && statement.sql() == "PRAGMA main.wal_checkpoint(FULL)"
                    && Stand::of(&main).unsynced()
                {
                    let locks = sibling.execute_batch("BEGIN; CREATE TABLE other (id)");
                    locks.expect("a sibling locks the schema");
                    marked();
                }
            };
            let codes = TraceEventCodes::SQLITE_TRACE_PROFILE;
            let traced = adopted.trace_v2(codes, Some(locking));
            traced.expect("a trace of each statement's end");
        }
        let taken = case.store().adopt(at(), adopted);
        taken.expect("adopt the connection");
        let put = case.put(LARGE);
        assert_eq!(put, Err((PortErrorKind::OutcomeUnknown, detail)), "{name}");
        assert_eq!(calls().len(), 1, "{name}: once, behind the mark's move");
        assert!(case.store().fault().is_some(), "{name}: the quarantine");
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (1, stand.frames), "{name}");
        let mut state = case.store().lock();
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        let none = None::<fn(TraceEvent<'_>)>;
        let ended = entry.connection.trace_v2(TraceEventCodes::empty(), none);
        ended.expect("the sibling closes with the trace that owns it");
        drop(state);
        assert!(held(&case.peer()), "{name}: the read stands");
        case.closes_failed(name, shares);
        case.reads_all();
    }
}

#[test]
fn a_first_use_over_a_word_that_does_not_read_gives_up_nothing_and_quarantines() {
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut case = Case::new("slices_unread", Durability::Full);
    let peer = case.peer();
    assert_eq!(case.put(LARGE), Ok(()));
    drop(case.store.take());
    plant(&case.main, 1);
    let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
    let whole = fs::read(&index).expect("the index");
    let stand = case.stand();
    assert_eq!(stand.mark, stand.frames, "every frame counts as copied");
    fs::rename(&index, &aside).expect("the index leaves its name");
    let mut options = File::options();
    let short = options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&index);
    let laid = short.and_then(|short| short.write_all_at(&whole[..132], 0));
    laid.expect("an index that ends ahead of the word");
    let laid = bytes(&case.main);
    let next = case.handle();
    let stored = ContentHash::of(&case.rows[0]);
    let error = next.get(at(), &stored).expect_err("the word does not read");
    let detail = "compare the log with the engine's index failed: other error, code 0";
    let told = (error.kind(), error.detail());
    assert_eq!(told, (PortErrorKind::Unavailable, detail));
    assert!(next.fault().is_some(), "the quarantine");
    assert!(bytes(&case.main) == laid, "beside the peer");
    drop(peer);
    drop(next);
    assert!(bytes(&case.main) == laid, "behind the last close");
    fs::rename(&aside, &index).expect("the index is back");
    assert_eq!(case.stand().word, 1);
    case.reads_all();
}

#[test]
fn a_sync_or_a_clearing_that_first_fails_at_the_close_keeps_the_log_and_the_word() {
    for (name, fails) in [("sync", "sync"), ("word", "")] {
        let mut case = Case::new(&format!("slices_close_{name}"), Durability::Full);
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        assert!(case.stand().unsynced(), "{name}: a copy");
        let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
        let beside = case.opened_beside(at());
        let laid = bytes(&case.main);
        if name == "word" {
            fs::rename(&index, &aside).expect("the index leaves its name");
        }
        FAILS.set(fails);
        drop(case.store.take());
        FAILS.set("");
        if name == "word" {
            fs::rename(&aside, &index).expect("the index is back");
        }
        assert_eq!(calls().len(), 1, "{name}: the close syncs once");
        drop(beside);
        assert_eq!(case.stand().word, 1, "{name}");
        assert!(bytes(&case.main) == laid, "{name}: the three files");
        case.reads_all();
    }
}

#[test]
fn a_failed_compartment_leaves_the_sync_of_another_ones_copy_to_the_close() {
    let mut case = Case::new("slices_beside", Durability::Full);
    let beside = compartment(678);
    let other = case.dir.made_database(case.store().path(beside));
    let row = numbered(678, LARGE);
    let stored = case.store().put(beside, &row);
    assert_eq!(stored, Ok(ContentHash::of(&row)));
    assert!(Stand::of(&other).unsynced(), "a copy of the other one");
    assert_eq!(case.put(LARGE), Ok(()));
    FAILS.set("range");
    let failed = case.put(100).map_err(|(kind, _)| kind);
    assert_eq!(failed, Err(PortErrorKind::OutcomeUnknown));
    FAILS.set("");
    case.traced(beside);
    let second = [at(), beside].map(|of| case.opened_beside(of));
    calls();
    MAIN.set(other);
    drop(case.store.take());
    let (word, frames) = (0, true);
    assert_eq!(calls(), [main_synced(false), Call::Close { word, frames }]);
    assert_eq!(case.stand().word, 1, "the failed one keeps its word");
    MAIN.set(case.main.clone());
    drop(second);
    let next = open(&case.root);
    let read = next.get(beside, &ContentHash::of(&row));
    assert!(read == Ok(Some(row)), "the other one's payload");
    drop(next);
    case.reads_all();
}

#[test]
fn a_round_that_ends_under_a_fresh_note_runs_its_last_pass_and_cuts_from_half_on() {
    for (name, half) in [("slices_noted_half", true), ("slices_noted", false)] {
        let mut case = Case::new(name, Durability::Full);
        if half {
            case.store().arrivals();
            assert_eq!(case.put(LARGE), Ok(()));
            let ahead = case.stand();
            assert_eq!((ahead.word, ahead.mark), (0, 0), "{name}: put off");
            case.store().lock().bound = 2 * ahead.log;
        } else {
            assert_eq!(case.put(LARGE), Ok(()));
        }
        while !case.stand().unsynced() {
            case.store().arrivals();
            assert_eq!(case.put(100), Ok(()));
        }
        case.hook(full(&case.main));
        calls();
        while case.stand().word == 1 {
            case.store().arrivals();
            assert_eq!(case.put(100), Ok(()));
        }
        let ran = calls();
        let ended = &ran[ran.len() - 2..];
        let stand = case.stand();
        assert_eq!(ended[0], main_synced(false), "{name}");
        if half {
            assert_eq!((ended[1], stand.log), (cut(), 0), "{name}");
        } else {
            let pass = matches!(ended[1], Call::Full { word: 0, off, .. } if !off);
            assert!(pass, "{name}: {ended:?}");
            assert_eq!(stand.mark, stand.frames, "{name}");
        }
        case.reads_all();
    }
}

#[test]
fn a_page_that_writeback_lost_answers_no_read_and_enters_no_commit() {
    let rows = [
        ("slices_lost_read", true, true),
        ("slices_lost_put", true, false),
        ("slices_lost_read_whole", false, true),
        ("slices_lost_put_whole", false, false),
    ];
    let shared = rows.map(|row| (row, true));
    let alone = rows.map(|row| (row, false));
    for ((name, ranged, reads), shares) in alone.into_iter().chain(shared) {
        let mut case = Case::new(name, Durability::Full);
        if !ranged {
            case.store.as_mut().expect("the handle").range = None;
        }
        let old = fs::read(&case.main).expect("the main file ahead of the copy");
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        let copied = case.stand();
        assert!(copied.unsynced(), "{name}: {copied:?}");
        let main = File::options().write(true).open(&case.main);
        let laid = main.and_then(|main| main.write_all_at(&old, 0));
        laid.expect("the volume's older pages");
        let state = case.store().lock();
        let freed = state.open[&at()].connection.release_memory();
        freed.expect("the connection holds no page");
        drop(state);
        let stored = ContentHash::of(&case.rows[1]);
        let sql = "SELECT count(*) FROM blob WHERE hash = ?1";
        let hash = [&stored.as_bytes()[..]];
        let found = case.peer().query_row(sql, hash, |row| row.get::<_, i64>(0));
        assert_eq!(
            found,
            Ok(0),
            "{name}: the control, a page that lacks the row"
        );
        LOST.set(true);
        let lost = Err((PortErrorKind::Unavailable, UNREAD.to_owned()));
        let told = |error: PortError| (error.kind(), error.detail().to_owned());
        let read = |case: &Case| case.store().get(at(), &stored).map(drop).map_err(told);
        let first = if reads { read(&case) } else { case.put(100) };
        assert_eq!(first, lost, "{name}");
        assert!(!LOST.get(), "{name}: the system tells the error once");
        assert!(case.store().fault().is_some(), "{name}: the quarantine");
        let kind = Err(PortErrorKind::Unavailable);
        assert_eq!(read(&case).map_err(|(kind, _)| kind), kind, "{name}");
        let within = case.store().get_within(at(), &stored, 1 << 30);
        let within = within.map(drop).map_err(|error| error.kind());
        assert_eq!(within, kind, "{name}: a bounded read");
        assert_eq!(case.put(100).map_err(|(kind, _)| kind), kind, "{name}");
        assert_eq!(case.stand(), copied, "{name}: no frame, no clearing");
        assert!(held(&case.peer()), "{name}: the read stands");
        calls();
        case.closes_failed(name, shares);
        assert_eq!(case.stand(), copied, "{name}: the close");
        case.reads_all();
    }
}

#[test]
fn a_first_use_that_a_copy_overtakes_at_its_begin_cuts_no_log_and_waits_for_a_new_handle() {
    use rusqlite::hooks::TransactionOperation::Begin;

    for (name, adopts) in [
        ("slices_overtaken", false),
        ("slices_overtaken_adopted", true),
    ] {
        let mut case = Case::new(name, Durability::Full);
        let next = case.handle();
        if adopts {
            assert!(!held(&case.peer()) && case.stand().log == 0, "an empty log");
            let connection = open_file(&case.main).expect("a connection");
            next.adopt(at(), connection).expect("adopt it");
            assert_eq!(case.put(100), Ok(()), "{name}: a log of one row");
        }
        let row = numbered(case.rows.len(), LARGE);
        let (copied, main) = (row.clone(), case.main.clone());
        let hook = move |context: AuthContext<'_>| {
            match context.action {
                AuthAction::Transaction { operation: Begin } => {
                    if let Some(setter) = SETTER.take() {
                        let stored = setter.put(at(), &copied);
                        assert_eq!(stored, Ok(ContentHash::of(&copied)));
                        assert!(Stand::of(&main).unsynced(), "a copy");
                        FAILS.set("sync");
                        drop(setter);
                        FAILS.set("");
                        calls();
                    }
                }
                AuthAction::Pragma {
                    pragma_name: "wal_checkpoint",
                    ..
                } => {
                    let (word, off) = (Stand::of(&main).word, false);
                    CALLS.with_borrow_mut(|calls| calls.push(Call::Cut { word, off }));
                }
                _ => {}
            }
            Authorization::Allow
        };
        let mut state = next.lock();
        let entry = next.opened(&mut state, at()).expect("the file opens");
        let entry = entry.expect("the compartment is open");
        entry.connection.authorizer(Some(hook)).expect("the hook");
        let live = entry.connection.db_config(NO_PASS);
        assert_eq!(live, Ok(!adopts), "{name}: the close at its admission");
        drop(state);
        SETTER.set(case.store.take());
        case.rows.push(row);
        for (turn, ran) in [("behind its lock", &[Call::Log][..]), ("ahead of it", &[])] {
            let read = next.get(at(), &ContentHash::of(&case.rows[0]));
            let error = read.expect_err("the word stands");
            let told = (error.kind(), error.detail());
            assert_eq!(told, (PortErrorKind::Unavailable, HELD), "{name}: {turn}");
            assert_eq!(calls(), ran, "{name}: {turn}, no pass");
            assert_eq!(next.fault(), None, "{name}: {turn}, a usable handle");
            let close = next.lock().open[&at()].connection.db_config(NO_PASS);
            assert_eq!(close, Ok(true), "{name}: {turn}, a close with no pass");
        }
        assert!(
            SETTER.take().is_none(),
            "{name}: the setter copied and ended"
        );
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (1, stand.frames), "{name}");
        let laid = bytes(&case.main);
        assert!(laid[1].len() > LARGE, "{name}: the log");
        drop(next);
        assert!(bytes(&case.main) == laid, "{name}: behind the last close");
        case.reads_all();
    }
}

#[test]
fn a_busy_first_use_over_a_word_that_does_not_read_holds_its_close() {
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut case = Case::new("slices_unread_busy", Durability::Full);
    let peer = case.peer();
    assert!(!held(&peer) && case.stand().log == 0, "an empty log");
    let next = case.handle();
    let connection = open_file(&case.main).expect("a connection");
    connection.busy_timeout(Duration::ZERO).expect("no wait");
    next.adopt(at(), connection).expect("adopt it");
    let close = || next.lock().open[&at()].connection.db_config(NO_PASS);
    assert_eq!(close(), Ok(false), "its close copies, as at its admission");
    assert_eq!(case.put(LARGE), Ok(()));
    FAILS.set("sync");
    drop(case.store.take());
    FAILS.set("");
    let stand = case.stand();
    assert_eq!((stand.word, stand.mark), (1, stand.frames), "{stand:?}");
    let (index, aside) = (sidecar(&case.main, "-shm"), sidecar(&case.main, "-aside"));
    let whole = fs::read(&index).expect("the index");
    fs::rename(&index, &aside).expect("the index leaves its name");
    let mut options = File::options();
    let options = options.write(true).create_new(true).mode(0o600);
    let short = options.open(&index);
    let laid = short.and_then(|short| short.write_all_at(&whole[..132], 0));
    laid.expect("an index that ends ahead of the word");
    let laid = bytes(&case.main);
    let locked = peer.execute_batch("BEGIN IMMEDIATE");
    locked.expect("a peer holds the write lock");
    let read = next.get(at(), &ContentHash::of(&case.rows[0]));
    let error = read.expect_err("the write lock is held");
    let told = (error.kind(), error.detail());
    assert_eq!(told, (PortErrorKind::Unavailable, HELD));
    assert_eq!(next.fault(), None, "a usable handle");
    assert_eq!(close(), Ok(true), "a close with no pass");
    drop(peer);
    drop(next);
    assert!(bytes(&case.main) == laid, "behind the last close");
    fs::rename(&aside, &index).expect("the index is back");
    case.reads_all();
}

#[test]
fn a_copy_counts_as_held_only_where_the_answer_and_the_mark_both_say_so() {
    use rusqlite::{Error, ffi};

    let coded = |code| Error::SqliteFailure(ffi::Error::new(code), None);
    let whole = || Ok(Pass::Whole(9, 9));
    for (n, (copied, restored, unmoved, told)) in [
        (whole(), Ok(2), false, Ok(true)),
        (Ok(Pass::Held), Ok(2), true, Ok(false)),
        (Ok(Pass::Held), Ok(2), false, Err(0)),
        (Err(coded(262)), Ok(2), true, Ok(false)),
        (Err(coded(262)), Ok(2), false, Err(0)),
        (Err(coded(5)), Ok(2), true, Ok(false)),
        (Err(coded(5)), Ok(2), false, Err(0)),
        (Err(coded(10)), Ok(2), true, Err(10)),
        (whole(), Err(coded(262)), false, Err(262)),
        (Ok(Pass::Held), Err(coded(5)), true, Err(5)),
        (whole(), Ok(0), false, Err(0)),
        (Ok(Pass::Held), Ok(0), true, Err(0)),
    ]
    .into_iter()
    .enumerate()
    {
        let judged = judged(copied, restored, 2, || unmoved);
        assert_eq!(judged.map_err(|fault| fault.code), told, "row {n}");
    }
}

#[test]
fn a_put_at_the_bound_reads_half_of_it_against_the_log_that_it_cut() {
    let mut case = Case::new("slices_cut_once", Durability::Full);
    case.store().lock().threshold = 1;
    case.store().arrivals();
    assert_eq!(case.put(600_000), Ok(()));
    let ahead = case.stand();
    assert_eq!(ahead.mark, 0, "put off");
    case.store().lock().bound = ahead.log;
    case.hook(full(&case.main));
    assert_eq!(case.put(100), Ok(()));
    assert_eq!(calls(), [cut()], "the pass at the bound alone");
    let stand = case.stand();
    assert_eq!(stand.mark, 0, "the note puts the next one off");
    assert!(stand.frames > 0 && stand.log > 0, "{stand:?}");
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

    fn closes_failed(&mut self, name: &str, shares: bool) {
        let beside = shares.then(|| self.opened_beside(at()));
        let laid = bytes(&self.main);
        drop(self.store.take());
        assert_eq!(calls(), [], "{name}: the close syncs nothing");
        assert_eq!(self.stand().word, 1, "{name}");
        assert!(bytes(&self.main) == laid, "{name}: the close");
        drop(beside);
        assert!(bytes(&self.main) == laid, "{name}: the last close");
    }

    fn unnamed<T>(&mut self, step: impl FnOnce(&mut Self) -> T) -> T {
        let (index, aside) = (sidecar(&self.main, "-shm"), sidecar(&self.main, "-aside"));
        fs::rename(&index, &aside).expect("the index leaves its name");
        let done = step(self);
        fs::rename(&aside, &index).expect("the index is back");
        done
    }

    fn fills(&mut self, first: usize, short: usize) {
        let ahead = usize::try_from(self.stand().frames).expect("a count");
        assert_eq!(self.put(first - 508 * (ahead + short)), Ok(()));
    }

    fn settled(name: &str) -> Self {
        let mut case = Self::new(name, Durability::Full);
        case.store.as_mut().expect("the handle").range = None;
        for len in [LARGE, 100] {
            assert_eq!(case.put(len), Ok(()));
        }
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (0, stand.frames), "{stand:?}");
        assert!(i64::from(stand.frames) >= LONG, "{stand:?}");
        case
    }

    fn sliced(&mut self, first: Vec<Call>, left: impl Fn(Stand) -> bool) -> (usize, Vec<Call>) {
        let (mut turns, mut ran) = (0, first);
        while left(self.stand()) {
            assert!(slices(&ran) && turns < 40, "turn {turns}: {ran:?}");
            ran = self.ran(100);
            turns += 1;
        }
        (turns, ran)
    }

    fn closes_unsynced(&mut self, shares: bool) {
        let laid = bytes(&self.main);
        calls();
        FAILS.set(if shares { "sync" } else { "" });
        drop(self.store.take());
        FAILS.set("");
        let failed = [main_synced(false)];
        let ran = &failed[..usize::from(shares)];
        assert_eq!(calls(), ran, "a close beside another handle: {shares}");
        assert_eq!(self.stand().word, 1, "the close");
        assert!(bytes(&self.main) == laid, "the log and every other byte");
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
fn a_close_whose_reading_fails_leaves_the_log() {
    let mut case = Case::long("close_unread");
    case.hook(answered(
        Authorization::Deny,
        "wal_checkpoint",
        Some("NOOP"),
        0,
    ));
    let laid = bytes(&case.main);
    drop(case.store.take());
    assert!(bytes(&case.main) == laid, "behind the close");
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
        case.fills(first, short);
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
            let last = if stays { Call::Log } else { cut() };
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
                let landed = matches!(ran[..], [Call::Full { word: 0, off, .. }] if !off);
                assert!(landed, "{ran:?}");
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
    case.closes_unsynced(true);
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
    case.closes_unsynced(true);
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
        if adopted.is_some() {
            case.closes_unsynced(true);
            case.store = adopted;
            let refused = Err((PortErrorKind::Unavailable, HELD.to_owned()));
            assert_eq!(case.put(100), refused, "{name}: the word stands");
        }
        match name {
            "close_unnamed" | "close_refused" => case.unnamed(|case| drop(case.store.take())),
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
    let mut case = Case::settled("close_settled");
    drop(case.store.take());
    assert!(!sidecar(&case.main, "-wal").exists(), "its pass");
    case.reads_all();

    let mut case = Case::long("close_restarted");
    case.reopened(&[]);
    assert!(copies(&case.ran(100)[2..]), "behind two syncs of the log");
    let first = case.ran(100);
    let (turns, _) = case.sliced(first, |stand| stand.word == 1);
    assert!(turns > 2, "the slices");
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
        assert!(copies(&calls()), "{name}");
        let first = case.ran(100);
        let (turns, _) = case.sliced(first, |stand| stand.word == 1);
        assert!(turns > 2, "{name}: the slices");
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
    let mut case = Case::settled("used_copied");
    let peer = case.peer();
    case.reopened(&[]);
    assert_eq!(case.get(), Ok(()));
    assert_eq!(calls(), [Call::Log, cut()]);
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
fn a_copy_behind_the_second_reading_is_synced_by_its_owners_close_ahead_of_the_first_uses_pass() {
    let mut case = Case::new("used_passed", Durability::Full);
    let next = case.handle();
    let row = numbered(case.rows.len(), LARGE);
    let (copied, mut passes) = (row.clone(), full(&case.main));
    SETTER.set(case.store.replace(next));
    let mut state = case.store().lock();
    let opened = case.store().opened(&mut state, at());
    assert!(opened.expect("the file opens").is_some());
    drop(state);
    case.hook(move |context: AuthContext<'_>| {
        if let AuthAction::Pragma {
            pragma_name: "wal_checkpoint",
            pragma_value: Some("TRUNCATE"),
        } = context.action
            && let Some(setter) = SETTER.take()
        {
            assert_eq!(setter.put(at(), &copied), Ok(ContentHash::of(&copied)));
            let stand = MAIN.with_borrow(|main| Stand::of(main));
            assert!(stand.unsynced(), "a copy: {stand:?}");
            calls();
            drop(setter);
        }
        passes(context)
    });
    case.rows.push(row);
    assert_eq!(case.get(), Ok(()), "the first use");
    assert_eq!(calls(), [main_synced(false), cut()]);
    assert_eq!(case.stand().log, 0, "the pass cuts the log");
    case.reads_all();
}

#[test]
fn a_handle_refused_over_the_word_works_again_behind_the_setters_close() {
    let mut case = Case::new("close_beside_refused", Durability::Full);
    assert_eq!(case.put(LARGE), Ok(()));
    assert!(case.stand().unsynced(), "a copy");
    let next = case.handle();
    let setter = case.store.replace(next);
    let refused = case.get().map_err(|error| error.detail().to_owned());
    assert_eq!(refused, Err(HELD.to_owned()), "the setter's copy");
    calls();
    drop(setter);
    assert_eq!(calls(), [main_synced(false)], "the setter's close");
    assert_eq!(case.stand().word, 0, "the setter's sync");
    assert_eq!(case.get(), Ok(()), "the same handle");
    assert_eq!(case.stand().log, 0, "its first use cuts a copied log");
    case.reads_all();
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
            let laid = bytes(&case.main);
            for _ in 0..2 {
                case.reopened(&[]);
                let refused = case.get().map_err(|error| error.kind());
                assert_eq!(refused, Err(PortErrorKind::Unavailable), "{name}");
                let fault = case.store().fault().map(|fault| fault.step);
                assert_eq!(fault, Some(FIRST_USE[4]), "{name}");
                drop(case.store.take());
                assert!(bytes(&case.main)[..2] == laid[..2], "{name}: both files");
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

    let mut case = Case::long("used_unsynced_last");
    drop(case.store.take());
    let ahead = bytes(&case.main);
    case.reopened(&[]);
    FAILS.set("log2");
    let refused = case.put(100).expect_err("the last sync of the log fails");
    FAILS.set("");
    assert_eq!(refused.0, PortErrorKind::Unavailable);
    assert_eq!(calls(), [Call::Log; 2], "the write-again's sync passed");
    let fault = case.store().fault().expect("the quarantine");
    assert_eq!(fault.step, FIRST_USE[1]);
    let used = case.store().lock().open[&at()].used;
    assert!(!used, "the first use stays owed");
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
    for name in ["pieces", "pieces_failed", "pieces_moved", "pieces_bound"] {
        let mut case = Case::long(name);
        case.reopened(&pieces);
        assert_eq!(case.get(), Ok(()), "{name}");
        assert_eq!(calls(), [Call::Log; 2], "{name}: a first use reads none");
        if name == "pieces_moved" {
            let aside = sidecar(&case.main, "-aside");
            fs::rename(&case.main, &aside).expect("the main file leaves its name");
            fs::copy(&aside, &case.main).expect("another file of the store");
            let ran = case.ran(100);
            let landed = matches!(ran[..], [Call::Full { word: 0, off, .. }] if !off);
            assert!(landed, "{name}: no piece and the due pass: {ran:?}");
            fs::rename(&aside, &case.main).expect("the main file is back");
            assert_eq!(case.ran(100), [], "{name}: the pieces are dropped");
            case.reads_all();
            continue;
        }
        if name == "pieces_failed" {
            FAILS.set("piece");
            assert_eq!(case.put(100), Ok(()), "{name}");
            let ran = calls();
            assert_eq!(ran[0], one, "{name}: {ran:?}");
            assert!(matches!(ran[1..], [Call::Full { word: 1, .. }]), "{ran:?}");
            assert_eq!(case.store().fault(), None, "{name}");
            FAILS.set("");
            assert_eq!(case.put(100), Ok(()), "{name}");
            let first = calls();
            assert!(slices(&first), "{name}: a slice and no piece: {first:?}");
            let (turns, _) = case.sliced(first, |stand| stand.word == 1);
            assert!(turns > 3, "{name}: the slices");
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
            assert_eq!(calls(), [cut()], "{name}");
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

    fn reads_other(&mut self, of: CompartmentId, rows: &[&[u8]]) {
        drop(self.store.take());
        let store = open(&self.root);
        for row in rows {
            let read = store.get(of, &ContentHash::of(row));
            assert!(read == Ok(Some(row.to_vec())), "a row of the other one");
        }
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
        let first = case.ran(len);
        let (turns, ran) = case.sliced(first, |stand| stand.mark == copied.mark);
        assert!(turns > 2, "round {round}: the slices");
        let (_, ended) = ran.split_at(ran.len() - 2);
        assert_eq!(ended[0], main_synced(false), "round {round}: {ran:?}");
        assert!(copies(&ended[1..]), "round {round}: {ran:?}");
        let next = i64::from(case.stand().mark - copied.mark);
        assert_eq!(next >= LONG, round == 0, "round {round}: {next} frames");
    }
    assert!(case.stand().log < bound / 4 * 7, "under the longer cut");
    assert_eq!(case.ran(100), [main_synced(false), cut()]);
    assert!(case.stand().log < bound, "the pass cuts the log");
    case.reads_all();
}

#[test]
fn a_round_whose_count_fails_keeps_the_longer_cut() {
    let (mut case, bound) = Case::used("cut_uncounted", 3_000_000, &[]);
    assert!(copies(&case.ran(100)), "the first copy");
    let mut passes = full(&case.main);
    case.hook(move |context: AuthContext<'_>| {
        let counts = AuthAction::Pragma {
            pragma_name: "wal_checkpoint",
            pragma_value: Some("NOOP"),
        };
        if context.action == counts && MAIN.with_borrow(|main| Stand::of(main)).word == 1 {
            return Authorization::Deny;
        }
        passes(context)
    });
    for round in 0..2 {
        let mark = case.stand().mark;
        let first = case.ran(600_000);
        let (turns, _) = case.sliced(first, |stand| stand.mark == mark);
        assert!(turns > 2, "round {round}: the slices");
        let next = i64::from(case.stand().mark - mark);
        assert!(
            (AGAIN..LONG).contains(&next),
            "round {round}: {next} frames"
        );
    }
    let copied = case.stand();
    assert!(copied.unsynced(), "{copied:?}");
    assert!((bound..bound / 4 * 7).contains(&copied.log), "{copied:?}");
    let ran = case.ran(100);
    assert!(slices(&ran), "no pass at the bound: {ran:?}");
    case.reads_all();
}

#[test]
fn a_short_round_whose_count_fails_at_its_settle_keeps_the_longer_cut() {
    let (mut case, bound) = Case::used("cut_unsettled", 3_000_000, &[]);
    assert!(copies(&case.ran(100)), "the first copy");
    let round = |case: &mut Case| {
        let mark = case.stand().mark;
        let first = case.ran(600_000);
        let (_, ran) = case.sliced(first, |stand| stand.mark == mark);
        let next = i64::from(case.stand().mark - mark);
        assert!((AGAIN..LONG).contains(&next), "{next} frames");
        ran
    };
    round(&mut case);
    let mut passes = full(&case.main);
    case.hook(move |context: AuthContext<'_>| {
        let counts = AuthAction::Pragma {
            pragma_name: "wal_checkpoint",
            pragma_value: Some("NOOP"),
        };
        let settles = CALLS.with_borrow(|calls| calls.last() == Some(&main_synced(false)));
        if context.action == counts && settles {
            asked(context);
            return Authorization::Deny;
        }
        passes(context)
    });
    let ran = round(&mut case);
    let (_, ended) = ran.split_at(ran.len() - 3);
    let denied = [main_synced(false), Call::Asked];
    assert_eq!(ended[..2], denied, "the count at the settle");
    assert!(copies(&ended[2..]), "the next copy: {ran:?}");
    let copied = case.stand();
    assert!(copied.unsynced(), "{copied:?}");
    assert!((bound..bound / 4 * 7).contains(&copied.log), "{copied:?}");
    let ran = case.ran(100);
    assert!(slices(&ran), "no pass at the bound: {ran:?}");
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
        let cut = cut();
        if name == "cut_unprepared" {
            let ran = case.unnamed(|case| case.ran(100));
            assert_eq!(ran, [cut], "{name}: in the place of the copy");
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
    let (mut passes, mut copied) = (full(&case.main), false);
    case.hook(move |context: AuthContext<'_>| {
        if let AuthAction::Pragma {
            pragma_name: "wal_checkpoint",
            pragma_value: Some(value),
        } = context.action
        {
            copied |= value == "FULL";
            if copied && value == "NOOP" {
                asked(context);
                return Authorization::Deny;
            }
        }
        passes(context)
    });
    let ran = case.ran(100);
    assert!(copies(&ran[..1]) && ran[1..] == [Call::Asked], "{ran:?}");
    assert_eq!(case.store().fault(), None, "the last count is denied");
    case.hook(full(&case.main));
    for turn in 0..4 {
        if turn == 2 {
            let ran = case.unnamed(|case| case.ran(100));
            assert_eq!(ran, [cut()], "in the place of the copy");
        } else {
            assert!(copies(&case.ran(100)), "turn {turn}: a held copy");
        }
        let stand = case.stand();
        assert_eq!((stand.word, stand.mark), (0, 0), "turn {turn}: {stand:?}");
        assert!(stand.log >= bound, "turn {turn}: past the bound");
        assert_eq!(case.store().pass_held(), [], "turn {turn}: the commit");
    }
    let length = case.stand().log;
    let mut state = case.store().lock();
    state.bound = length / 7 * 4;
    let entry = state.open.get_mut(&at()).expect("the compartment is open");
    entry.wait = Some(Duration::ZERO);
    drop(state);
    let refused = case.put(100).map_err(|(kind, _)| kind);
    assert_eq!(refused, Err(PortErrorKind::Unavailable), "the longer cut");
    assert_eq!(calls(), [cut()], "one pass ahead of the write");
    assert_eq!(case.store().pass_held(), [at()], "the held pass");
    case.store().lock().bound = bound;
    reader.execute_batch("COMMIT").expect("the reader ends");
    assert!(
        copies(&case.ran(100)) && case.stand().unsynced(),
        "the copy"
    );
    assert_eq!(case.store().pass_held(), [], "the next commit");
    assert!(slices(&case.ran(100)), "no pass past the bound");
    drop(reader);
    case.reads_all();
}

#[test]
fn a_failed_write_under_the_longer_cut_ends_the_handle_and_its_close_leaves_the_log() {
    for (name, reads, shares) in [
        ("cut_lost_put", false, false),
        ("cut_lost_put_shared", false, true),
        ("cut_lost_read", true, false),
        ("cut_lost_read_shared", true, true),
    ] {
        let (mut case, bound) = Case::used(name, 100, &[]);
        assert!(copies(&case.ran(100)), "{name}: the copy");
        assert!(slices(&case.ran(100)), "{name}: a slice past the bound");
        let copied = case.stand();
        assert!(
            copied.unsynced() && copied.log >= bound,
            "{name}: {copied:?}"
        );
        LOST.set(true);
        let told = |error: PortError| (error.kind(), error.detail().to_owned());
        let first = if reads {
            case.get().map_err(told)
        } else {
            case.put(100)
        };
        let lost = Err((PortErrorKind::Unavailable, UNREAD.to_owned()));
        assert_eq!(first, lost, "{name}");
        assert!(!LOST.get(), "{name}: the system tells the error once");
        let again = case.get().map_err(|error| error.kind());
        assert_eq!(
            again,
            Err(PortErrorKind::Unavailable),
            "{name}: a later read"
        );
        assert_eq!(case.stand(), copied, "{name}: no frame, no clearing");
        calls();
        case.closes_failed(name, shares);
        assert_eq!(case.stand(), copied, "{name}: behind the last close");
        case.reads_all();
    }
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
        let ended = [main_synced(false), cut()];
        assert!(ran.ends_with(&ended), "{name}: the last pass: {ran:?}");
        assert_eq!(case.stand().log, 0, "{name}: the pass cuts the log");
        let bound = case.store().lock().bound;
        NOW.set(Some(now() + Duration::from_millis(250)));
        let long = usize::try_from(bound).expect("a length").max(LARGE);
        assert!(copies(&case.ran(long)), "{name}: a later copy");
        let log = case.stand().log;
        assert!((bound..bound / 4 * 7).contains(&log), "{name}: {log}");
        assert_eq!(case.ran(100), ended, "{name}: the cut is the bound again");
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
    case.reads_other(other, &[b"one", b"two"]);
    case.reads_all();
}

#[test]
fn the_longer_cut_of_one_compartment_leaves_the_bound_to_another() {
    let (mut case, bound) = Case::used("cut_two", 100, &[]);
    let other = compartment(678);
    let main = case.store().path(other);
    case.dir.made_database(main.clone());
    let put = |case: &Case, row: Vec<u8>| {
        assert_eq!(case.store().put(other, &row), Ok(ContentHash::of(&row)));
        Stand::of(&main).log
    };
    let long = usize::try_from(bound).expect("a length");
    assert!(put(&case, numbered(0, long)) >= bound, "past the bound");
    assert!(copies(&case.ran(100)), "the copy behind the first use");
    assert!(case.stand().log >= bound, "past the bound");
    assert!(put(&case, numbered(1, 100)) < bound, "the pass there");
    calls();
    assert!(slices(&case.ran(100)), "no pass here");
    case.reads_other(other, &[&numbered(0, long), &numbered(1, 100)]);
    case.reads_all();
}

#[test]
fn a_first_use_of_a_long_log_whose_rollback_is_ignored_stays_owed_and_ends_its_transaction() {
    use rusqlite::hooks::TransactionOperation::Rollback;

    for (name, puts) in [("used_open_get", false), ("used_open_put", true)] {
        let mut case = Case::long(name);
        case.reopened(&[]);
        case.store().arrivals();
        let laid = bytes(&case.main);
        let (mut passes, mut due) = (full(&case.main), true);
        case.hook(move |context: AuthContext<'_>| {
            let ends = AuthAction::Transaction {
                operation: Rollback,
            };
            if context.action == ends && std::mem::take(&mut due) {
                return Authorization::Ignore;
            }
            passes(context)
        });
        let step = |case: &mut Case| {
            if puts {
                return case.put(100);
            }
            let told = |error: PortError| (error.kind(), error.detail().to_owned());
            case.get().map_err(told)
        };
        let locked = "empty the compartment's log failed: busy error, code 6";
        let refused = Err((PortErrorKind::Unavailable, locked.to_owned()));
        assert_eq!(step(&mut case), refused, "{name}");
        assert_eq!(calls(), [Call::Log], "{name}: the write-again and no pass");
        assert_eq!(case.store().fault(), None, "{name}: a usable handle");
        let state = case.store().lock();
        let entry = &state.open[&at()];
        let marks = (entry.synced, entry.used, entry.catching_up);
        assert_eq!(
            marks,
            (false, false, false),
            "{name}: the first use is owed"
        );
        assert!(entry.connection.is_autocommit(), "{name}: no transaction");
        drop(state);
        let locks = case.peer().execute_batch("BEGIN IMMEDIATE; ROLLBACK");
        locks.expect("the write lock is free");
        assert!(bytes(&case.main)[..2] == laid[..2], "{name}: every byte");
        assert_eq!(step(&mut case), Ok(()), "{name}: the same handle");
        assert_eq!(calls(), [Call::Log; 2], "{name}: its first use");
        assert!(case.stand().log >= laid[1].len() as u64, "{name}: the log");
        case.reads_all();
    }
}

#[test]
fn a_first_use_whose_word_stops_reading_behind_its_write_cuts_no_log_and_stays_owed() {
    let mut case = Case::new("used_unread_behind", Durability::Full);
    let first = case.store.take();
    case.reopened(&[]);
    let link = sidecar(&case.main, "-link");
    let mut names = Some((sidecar(&case.main, "-shm"), link.clone()));
    let ended = move |event: TraceEvent<'_>| {
        if matches!(event, TraceEvent::Profile(ran, _) if ran.sql() == "ROLLBACK")
            && let Some((index, second)) = names.take()
        {
            fs::hard_link(index, second).expect("a second name of the index");
        }
    };
    let mut state = case.store().lock();
    let entry = state.open.get_mut(&at()).expect("the compartment is open");
    let codes = TraceEventCodes::SQLITE_TRACE_PROFILE;
    let traced = entry.connection.trace_v2(codes, Some(ended));
    traced.expect("a trace of each statement's end");
    drop(state);
    let laid = bytes(&case.main);
    let told = case.get().map_err(|error| error.detail().to_owned());
    assert_eq!(told, Err(HELD.to_owned()), "the word does not read");
    assert_eq!(calls(), [Call::Log], "the write-again and no pass");
    assert_eq!(case.store().fault(), None, "the handle stays usable");
    assert!(bytes(&case.main)[..2] == laid[..2], "every byte");
    fs::remove_file(&link).expect("one name again");
    assert_eq!(case.get(), Ok(()), "the same handle");
    assert_eq!(calls(), [Call::Log, cut()], "its first use");
    drop(first);
    case.reads_all();
}

#[test]
fn a_close_that_is_alone_on_its_file_syncs_nothing_beside_two_handles_on_another() {
    let mut case = Case::new("close_lone_file", Durability::Full);
    let beside = compartment(678);
    let other = case.dir.made_database(case.store().path(beside));
    let row = numbered(678, LARGE);
    let stored = case.store().put(beside, &row);
    assert_eq!(stored, Ok(ContentHash::of(&row)));
    assert_eq!(case.put(LARGE), Ok(()));
    let copies = [&case.main, &other].map(|main| Stand::of(main).unsynced());
    assert_eq!(copies, [true; 2], "a copy of each");
    let second = case.opened_beside(beside);
    calls();
    drop(case.store.take());
    assert_eq!(calls(), [], "no sync of the lone file");
    assert_eq!(case.stand().word, 1, "its word stands");
    assert_eq!(Stand::of(&other).word, 0, "the shared file is synced");
    drop(second);
    case.reads_other(beside, &[&row]);
    case.reads_all();
}

#[test]
fn a_short_round_behind_which_a_long_one_is_due_keeps_the_longer_cut() {
    let (mut case, bound) = Case::used("cut_long_again", 3_000_000, &[]);
    assert!(copies(&case.ran(100)), "the first copy");
    for (len, long) in [(600_000, false), (LARGE, true)] {
        let mark = case.stand().mark;
        let first = case.ran(len);
        let (_, ran) = case.sliced(first, |stand| stand.mark == mark);
        assert!(copies(&ran[ran.len() - 1..]), "the next copy: {ran:?}");
        let next = i64::from(case.stand().mark - mark);
        assert_eq!(next >= LONG, long, "{next} frames");
    }
    let copied = case.stand();
    assert!(copied.unsynced(), "{copied:?}");
    assert!((bound..bound / 4 * 7).contains(&copied.log), "{copied:?}");
    let ran = case.ran(100);
    assert!(slices(&ran), "no pass at the bound: {ran:?}");
    case.reads_all();
}

#[test]
fn a_long_round_of_a_handle_with_no_long_log_at_its_first_use_leaves_the_cut_at_the_bound() {
    let mut case = Case::new("cut_ordinary", Durability::Full);
    case.hook(full(&case.main));
    assert!(copies(&case.ran(LARGE)), "a long copy");
    let mark = case.stand().mark;
    let first = case.ran(600_000);
    let (_, ran) = case.sliced(first, |stand| stand.mark == mark);
    assert!(copies(&ran[ran.len() - 1..]), "the next copy: {ran:?}");
    case.store().lock().bound = case.stand().log;
    assert_eq!(case.ran(100), [main_synced(false), cut()], "the bound");
    case.reads_all();
}

#[test]
fn a_short_round_that_a_held_pass_at_the_cut_settles_brings_the_cut_back_to_the_bound() {
    let (mut case, _) = Case::used("cut_settled_held", 100, &[]);
    assert!(copies(&case.ran(100)), "the first copy");
    let mark = case.stand().mark;
    let first = case.ran(600_000);
    let (_, ran) = case.sliced(first, |stand| stand.mark == mark);
    assert!(copies(&ran[ran.len() - 1..]), "a short copy: {ran:?}");
    let next = i64::from(case.stand().mark - mark);
    assert!((AGAIN..LONG).contains(&next), "{next} frames");
    assert!(slices(&case.ran(100)), "a frame behind the copy");
    let peer = case.peer();
    let snapshot = "BEGIN; SELECT count(*) FROM blob";
    peer.execute_batch(snapshot).expect("a reader's snapshot");
    let bound = case.stand().log / 7 * 4;
    let mut state = case.store().lock();
    (state.bound, state.threshold) = (bound, u64::from(u32::MAX));
    let entry = state.open.get_mut(&at()).expect("the compartment is open");
    entry.wait = Some(Duration::ZERO);
    drop(state);
    let refused = case.put(100).map_err(|(kind, _)| kind);
    assert_eq!(refused, Err(PortErrorKind::Unavailable), "the reader");
    assert_eq!(
        calls(),
        [main_synced(false), cut()],
        "the settle and the pass"
    );
    assert_eq!(case.store().fault(), None, "a usable handle");
    peer.execute_batch("COMMIT").expect("the reader ends");
    assert!(
        !held(&peer) && case.stand().log == 0,
        "the peer cuts the log"
    );
    let long = usize::try_from(bound).expect("a length");
    assert_eq!(case.ran(long), [], "no pass is due");
    let log = case.stand().log;
    assert!((bound..bound / 4 * 7).contains(&log), "{log}");
    assert_eq!(case.ran(100), [cut()], "the pass at the bound");
    drop(peer);
    case.reads_all();
}

#[test]
fn a_second_handle_is_refused_at_the_bound_until_the_slices_under_a_longer_cut_have_ended() {
    let mut case = Case::new("cut_shared", Durability::Full);
    let other = case.handle();
    let row = &case.rows[0];
    let read = other.get(at(), &ContentHash::of(row));
    assert_eq!(read, Ok(Some(row.clone())), "its first use of a short log");
    case.store().lock().threshold = u64::from(u32::MAX);
    assert_eq!(case.put(LARGE), Ok(()));
    case.reopened(&[]);
    assert_eq!(case.get(), Ok(()), "a first use of a long log");
    let bound = case.stand().log;
    case.store().lock().bound = bound;
    let mut state = other.lock();
    state.bound = bound;
    let entry = state.open.get_mut(&at()).expect("the compartment is open");
    entry.wait = Some(Duration::ZERO);
    drop(state);
    calls();
    assert!(copies(&case.ran(100)), "the copy");
    let row = numbered(700, 100);
    let busy = "copy the compartment's log failed: busy error, code 5";
    let told = |error: PortError| (error.kind(), error.detail().to_owned());
    for turn in 0..2 {
        let frames = case.stand().frames;
        let refused = other.put(at(), &row).map_err(told);
        let expected = Err((PortErrorKind::Unavailable, busy.to_owned()));
        assert_eq!(refused, expected, "turn {turn}");
        assert_eq!(case.stand().frames, frames, "turn {turn}: no row");
        assert!(slices(&case.ran(100)), "turn {turn}: under the longer cut");
    }
    assert_eq!(other.fault(), None, "a usable handle");
    let first = case.ran(100);
    case.sliced(first, |stand| stand.word == 1);
    assert_eq!(other.put(at(), &row), Ok(ContentHash::of(&row)));
    case.rows.push(row);
    drop(other);
    case.reads_all();
}

#[test]
fn the_longer_cut_ends_with_the_handle_behind_a_log_that_a_peer_emptied() {
    let (mut case, bound) = Case::used("cut_closed", 100, &[]);
    assert!(!held(&case.peer()), "a peer's pass empties the log");
    case.reopened(&[]);
    case.store().lock().bound = bound;
    let long = usize::try_from(bound).expect("a length");
    assert!(copies(&case.ran(long)), "a copy behind the first use");
    assert!(case.stand().log >= bound, "past the bound");
    let ended = [main_synced(false), cut()];
    assert_eq!(case.ran(100), ended, "the pass at the bound");
    case.reads_all();
}

#[test]
fn the_longer_cut_begins_at_4096_frames_of_a_first_use_and_ends_at_seven_quarters_of_the_bound() {
    let first = sized(LONG);
    for (short, name) in [(1, "cut_4095"), (0, "cut_4096")] {
        let mut case = Case::new(name, Durability::Full);
        case.store().lock().threshold = u64::from(u32::MAX);
        case.fills(first, short);
        let laid = bytes(&case.main);
        drop(case.store.take());
        lay(&case.main, &laid);
        case.reopened(&[]);
        assert_eq!(case.get(), Ok(()), "{name}");
        assert_eq!(case.stand().log == 0, short == 1, "{name}");
        assert_eq!(case.put(LARGE), Ok(()), "{name}");
        calls();
        let quarter = case.stand().log / 7;
        if short == 0 {
            case.store().lock().bound = (quarter + 1) * 4;
            assert!(slices(&case.ran(100)), "{name}: under the longer cut");
            case.store().lock().bound = case.stand().log / 7 * 4;
        } else {
            case.store().lock().bound = quarter * 7;
        }
        let ended = [main_synced(false), cut()];
        assert_eq!(case.ran(100), ended, "{name}: the pass at the cut");
        case.reads_all();
    }
}
