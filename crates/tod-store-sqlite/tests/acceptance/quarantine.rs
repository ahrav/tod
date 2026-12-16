//! `quarantines_failed_writer`: three faults, each on a store with a model of committed records, each reached
//! through `from_connection`: a commit the commit hook refuses, a store filled under a page limit, and a damaged
//! page. `is_autocommit()` produces zero progress callbacks, so the case also checks that
//! `engine_mutex::entries()`, the calling thread's count of the engine's mutex entries, stays unchanged across
//! each refused commit.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
use rusqlite::{Connection, OpenFlags};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{
    CommitError, Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Alias, CompartmentId, FencingToken, Key, ScopeId, Serves, Subject, SubjectId, SubjectKind,
    Task, TaskId, Timestamp,
};
use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, Phase, SqliteStore};

use crate::engine_mutex;
use crate::harness::{self, Child, Draws};

const CASE: &str = "quarantines_failed_writer";
pub const TEST: &str =
    "acceptance::p1::store_refuses_malformed_quarantines_writer::quarantines_failed_writer";
const AT: u64 = 1_700_000_000_000;
const COMMIT_HOOK: i32 = 531;
const FULL: i32 = 13;
const CORRUPT: i32 = 11;
/// The damaged-page store holds this many subjects, which fill many leaf pages of the table `record`.
const CROWD: u128 = 400;

fn clock() -> HostClock {
    harness::stepped(AT + 1_000_000)
}

fn assert_above_one_byte(path: &Path) {
    let len = fs::metadata(path)
        .expect("read the store file's metadata")
        .len();
    assert!(
        len > 1,
        "{path:?} holds {len} bytes: a caller of `from_connection` checks the file's length before its first statement that loads the schema, which deletes the log beside a file of 0 or 1 bytes"
    );
}

/// Records minted from the seed and a counter, so a child rebuilds the record a parent names by its number.
struct Mint {
    seed: u64,
    scope: ScopeId,
}

impl Mint {
    fn new(seed: u64) -> Self {
        let scope = ScopeId::mint(Timestamp::from_millis(AT), u128::from(seed) << 32)
            .expect("an id time inside the id range");
        Self { seed, scope }
    }

    fn subject(&self, number: u128) -> Record {
        let at = Timestamp::from_millis(AT + u64::try_from(number).expect("a small number"));
        let draw = (u128::from(self.seed) << 32) | number;
        let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
        let kind = SubjectKind::new("finding").expect("a valid label");
        let mut subject = Subject::new(id, kind, self.scope, CompartmentId::of(self.scope), at);
        let alias = format!("subject {number} of a model large enough to fill pages");
        subject
            .aliases
            .push(Alias::new(&alias).expect("a valid alias"));
        Record::Subject(subject)
    }

    fn task(&self, number: u128) -> Task {
        let at = Timestamp::from_millis(AT);
        let draw = (u128::from(self.seed) << 32) | number;
        let id = TaskId::mint(at, draw).expect("an id time inside the id range");
        Task::new(
            id,
            Serves::Goal,
            self.scope,
            CompartmentId::of(self.scope),
            at,
        )
    }
}

/// The case installs three probes on the connection before calling `from_connection`: a commit hook that refuses
/// one commit while armed, a progress handler of period 1 whose callbacks `progress` counts, and an authorizer
/// that counts the `ROLLBACK` statements the connection prepares.
struct Probe {
    armed: Arc<AtomicBool>,
    progress: Arc<AtomicU64>,
    rollbacks: Arc<AtomicU64>,
}

impl Probe {
    fn open(dir: &Path, setup: impl FnOnce(&Connection)) -> (SqliteStore, Self) {
        assert_above_one_byte(&dir.join(FILE_NAME));
        // The binding's default flags hold `SQLITE_OPEN_NO_MUTEX`. `SQLITE_OPEN_FULL_MUTEX` makes the
        // `is_autocommit()` probe observable through `engine_mutex::entries()`.
        let flags = (OpenFlags::default() - OpenFlags::SQLITE_OPEN_NO_MUTEX)
            | OpenFlags::SQLITE_OPEN_FULL_MUTEX;
        let mut connection =
            Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("the case's connection");
        setup(&connection);
        let armed = Arc::new(AtomicBool::new(false));
        let hook = Arc::clone(&armed);
        connection
            .commit_hook(Some(move || hook.swap(false, Ordering::SeqCst)))
            .expect("install the commit hook");
        let progress = harness::count_operations(&mut connection);
        let one: i64 = connection
            .query_row("SELECT 1", [], |row| row.get(0))
            .expect("the control query succeeds");
        assert_eq!(one, 1);
        assert!(
            progress.swap(0, Ordering::Relaxed) > 0,
            "SELECT fires the progress handler"
        );
        let entered = engine_mutex::entries();
        assert!(connection.is_autocommit());
        engine_mutex::assert_rose(entered, "the read of the transaction state");
        assert_eq!(
            progress.load(Ordering::Relaxed),
            0,
            "is_autocommit fires no progress callback"
        );
        let rollbacks = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&rollbacks);
        let count = move |context: AuthContext<'_>| {
            if let AuthAction::Transaction { operation } = context.action
                && matches!(operation, TransactionOperation::Rollback)
            {
                counted.fetch_add(1, Ordering::SeqCst);
            }
            Authorization::Allow
        };
        connection
            .authorizer(Some(count))
            .expect("install the authorizer");
        let store = SqliteStore::from_connection(connection, clock()).expect("a handle");
        let probe = Self {
            armed,
            progress,
            rollbacks,
        };
        (store, probe)
    }
}

fn put_all(records: &[Record], expect: Expect) -> Transaction {
    records.iter().fold(Transaction::new(), |all, record| {
        all.put(record.clone(), expect)
    })
}

fn lengths(dir: &Path) -> Vec<(String, u64)> {
    let mut found: Vec<(String, u64)> = fs::read_dir(dir)
        .expect("list the store")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let len = entry.metadata().expect("an entry's metadata").len();
            (entry.file_name().to_string_lossy().into_owned(), len)
        })
        .collect();
    found.sort();
    found
}

/// What the case knows of one store: its directory, its committed rows, and the keys a damaged page holds.
struct Model {
    dir: PathBuf,
    rows: BTreeMap<Key, Versioned>,
    damaged: Vec<Key>,
    mint: Mint,
    next: u128,
}

impl Model {
    fn commit(&mut self, store: &SqliteStore, records: &[Record], expect: Expect) {
        store
            .commit(put_all(records, expect))
            .expect("a model commit lands");
        for record in records {
            let version = expect.next().expect("a version below the largest");
            let row = Versioned::new(record.clone(), version);
            self.rows.insert(record.key(), row);
        }
    }

    fn fresh(&mut self, count: u128) -> Vec<Record> {
        let records = (self.next..self.next + count).map(|n| self.mint.subject(n));
        self.next += count;
        records.collect()
    }

    /// Every read off the damage through `store` equals the model.
    fn reads(&self, store: &SqliteStore, rule: &str) {
        for (key, row) in &self.rows {
            if !self.damaged.contains(key) {
                let held = store.get(key).expect("a read off the damage answers");
                assert_eq!(held.as_ref(), Some(row), "{rule}");
            }
        }
        if self.damaged.is_empty() {
            let rows = store.scan(RecordKind::Subject).expect("a scan answers");
            let model: Vec<&Versioned> = self
                .rows
                .values()
                .filter(|row| row.record().kind() == RecordKind::Subject)
                .collect();
            assert_eq!(rows.iter().collect::<Vec<_>>(), model, "{rule}");
        }
    }
}

/// The rules that hold after each fault, on the quarantined handle `store`.
fn after_fault(
    store: &SqliteStore,
    probe: &Probe,
    model: &mut Model,
    failed: &[Record],
    expected: ((Phase, ErrorClass, i32), &str),
    refusals: u64,
    failed_at: Option<&[(String, u64)]>,
) {
    let fault = store.fault().expect("the fault quarantines the handle");
    assert_eq!(
        (fault.phase(), fault.class(), fault.code()),
        expected.0,
        "the fault names its phase, class and code"
    );
    assert_eq!(
        fault.to_string(),
        expected.1,
        "the fault's text holds its phase, class and code, and no message text"
    );
    let name = model
        .dir
        .parent()
        .and_then(Path::file_name)
        .expect("a case directory name")
        .to_string_lossy()
        .into_owned();
    for text in [fault.to_string(), format!("{fault:?}")] {
        let path = model.dir.to_string_lossy();
        assert!(
            !text.contains(path.as_ref()) && !text.contains(&name),
            "the fault holds no path: {text}"
        );
    }
    let before = lengths(&model.dir);
    if let Some(failed_at) = failed_at {
        assert_eq!(
            before, failed_at,
            "the failed commit leaves the file lengths unchanged"
        );
    }
    let refuse = |model: &mut Model, rule: &str| {
        probe.progress.store(0, Ordering::Relaxed);
        let later = model.fresh(2);
        let entered = engine_mutex::entries();
        let refused = store.commit(put_all(&later, Expect::Absent));
        assert_eq!(refused, Err(CommitError::Unavailable), "{rule}");
        assert_eq!(
            engine_mutex::entries(),
            entered,
            "a refused commit enters no mutex of the engine: {rule}"
        );
        assert_eq!(
            probe.progress.load(Ordering::Relaxed),
            0,
            "a refused commit fires no progress callback: {rule}"
        );
    };
    for _ in 0..refusals {
        refuse(model, "a quarantined handle refuses every commit");
    }
    assert_eq!(
        lengths(&model.dir),
        before,
        "the refused commits leave the file lengths unchanged"
    );
    probe.progress.store(0, Ordering::Relaxed);
    model.reads(
        store,
        "a read off the damage through the quarantined handle equals the model",
    );
    assert!(
        probe.progress.load(Ordering::Relaxed) > 0,
        "the progress handler counts the reads of the quarantined handle"
    );
    let other = SqliteStore::open(&model.dir, clock()).expect("a second handle");
    let theirs = model.fresh(1);
    model.commit(&other, &theirs, Expect::Absent);
    let number = model.next;
    let child_record = model.fresh(1);
    let dir_name = model
        .dir
        .file_name()
        .expect("a store directory name")
        .to_string_lossy()
        .into_owned();
    let child = Child::spawn(
        TEST,
        &format!("commit {dir_name} {number}"),
        harness::seed(),
        model.dir.parent().expect("the case directory"),
    );
    assert_eq!(
        child.line("the child's commit"),
        "committed true None",
        "a child process commits"
    );
    child.finish("the child's commit");
    model.rows.insert(
        child_record[0].key(),
        Versioned::new(child_record[0].clone(), 1),
    );
    for record in theirs.iter().chain(&child_record) {
        let held = store
            .get(&record.key())
            .expect("the quarantined handle reads");
        assert_eq!(
            held,
            Some(Versioned::new(record.clone(), 1)),
            "the quarantined handle reads later commits"
        );
    }
    for record in failed
        .iter()
        .filter(|record| !model.damaged.contains(&record.key()))
    {
        let held = store
            .get(&record.key())
            .expect("the quarantined handle reads");
        assert_eq!(
            held.as_ref(),
            model.rows.get(&record.key()),
            "nothing of the failed transaction is visible"
        );
    }
    for _ in 0..refusals {
        refuse(model, "the handle refuses a commit behind its reads");
    }
}

/// A child commits the subject the parent names by its number, through a handle of its own.
fn child(role: &str, seed: u64) {
    let words: Vec<&str> = role.split(' ').collect();
    let ["commit", dir @ ("hook" | "full" | "damage"), number] = words[..] else {
        panic!("a commit child's role names one of the case's stores and a number: {role}");
    };
    let dir = harness::child_dir().join(dir);
    harness::plain_store_files(&dir);
    let record = Mint::new(seed).subject(number.parse().expect("a record number"));
    let store = SqliteStore::open(&dir, clock()).expect("the child opens the store");
    let landed = store.commit(Transaction::new().put(record, Expect::Absent));
    let fault = store.fault().map(|fault| fault.to_string());
    harness::report(&format!("committed {} {fault:?}", landed.is_ok()));
}

/// The whole schedule, drawn before the first write: the refused commits after each fault, and the damaged
/// leaf page.
struct Schedule {
    refusals: [u64; 3],
    page: usize,
}

impl Schedule {
    fn draw(seed: u64) -> Self {
        let mut draws = Draws(seed);
        let refusals = [0; 3].map(|_| draws.within(2, 5));
        let page = draws.below(1 << 16);
        Self { refusals, page }
    }
}

fn model(case: &Path, name: &str, seed: u64) -> Model {
    let dir = case.join(name);
    drop(SqliteStore::create(&dir, clock()).expect("create the store"));
    Model {
        dir,
        rows: BTreeMap::new(),
        damaged: Vec::new(),
        mint: Mint::new(seed),
        next: 0,
    }
}

/// The subject `record` with one more alias, under the same key.
fn touched(record: &Record) -> Record {
    let Record::Subject(subject) = record else {
        panic!("the model holds subjects");
    };
    let mut subject = subject.clone();
    subject
        .aliases
        .push(Alias::new("touched").expect("a valid alias"));
    Record::Subject(subject)
}

/// A commit the commit hook refuses once; an earlier `Conflict` leaves `fault()` none.
fn refused_by_the_hook(case: &Path, seed: u64, refusals: u64) {
    let mut model = model(case, "hook", seed);
    let (store, probe) = Probe::open(&model.dir, |_| {});
    let first = model.fresh(5);
    model.commit(&store, &first, Expect::Absent);
    let taken = store.commit(Transaction::new().put(first[0].clone(), Expect::Absent));
    assert_eq!(
        taken,
        Err(CommitError::Conflict(first[0].key())),
        "a put on a held key conflicts"
    );
    assert_eq!(store.fault(), None, "a conflict quarantines nothing");
    let mut failed = model.fresh(2);
    failed.push(touched(&first[1]));
    let transaction =
        put_all(&failed[..2], Expect::Absent).put(failed[2].clone(), Expect::Version(1));
    probe.armed.store(true, Ordering::SeqCst);
    let failed_at = lengths(&model.dir);
    probe.rollbacks.store(0, Ordering::SeqCst);
    assert_eq!(
        store.commit(transaction),
        Err(CommitError::Unavailable),
        "the hook's refusal"
    );
    let rule = "the refused commit left the transaction, so the adapter issued no ROLLBACK";
    assert_eq!(probe.rollbacks.load(Ordering::SeqCst), 0, "{rule}");
    after_fault(
        &store,
        &probe,
        &mut model,
        &failed,
        (
            (Phase::Commit, ErrorClass::Other, COMMIT_HOOK),
            "commit failed: other error, code 531",
        ),
        refusals,
        Some(&failed_at),
    );
}

/// A commit that fills the store under `max_page_count`.
fn filled_under_a_page_limit(case: &Path, seed: u64, refusals: u64) {
    let mut model = model(case, "full", seed);
    let first = model.fresh(20);
    model.commit(
        &SqliteStore::open(&model.dir, clock()).expect("a handle"),
        &first,
        Expect::Absent,
    );
    let (store, probe) = Probe::open(&model.dir, |connection| {
        let pages: i64 = connection
            .query_row("PRAGMA page_count", [], |row| row.get(0))
            .expect("the page count");
        let limit = format!("PRAGMA max_page_count = {}", pages + 1);
        let set: i64 = connection
            .query_row(&limit, [], |row| row.get(0))
            .expect("set the page limit");
        assert_eq!(set, pages + 1, "the page limit holds");
    });
    assert_eq!(store.fault(), None, "a fresh handle holds no fault");
    let failed = model.fresh(60);
    let failed_at = lengths(&model.dir);
    probe.rollbacks.store(0, Ordering::SeqCst);
    assert_eq!(
        store.commit(put_all(&failed, Expect::Absent)),
        Err(CommitError::Unavailable),
        "a full store"
    );
    let rule = "the full store left the transaction, so the adapter issued no ROLLBACK";
    assert_eq!(probe.rollbacks.load(Ordering::SeqCst), 0, "{rule}");
    after_fault(
        &store,
        &probe,
        &mut model,
        &failed,
        (
            (Phase::Put, ErrorClass::Full, FULL),
            "put failed: full error, code 13",
        ),
        refusals,
        Some(&failed_at),
    );
}

/// Zeroes one leaf page of `record`, away from both ends of the table, with every connection closed, and finds
/// the model keys on it by reading each through the case's own connection.
fn damage_a_leaf(model: &mut Model, pick: usize) {
    // The descriptor the zeros go through is open before the inspection, and the path names its file after it.
    let file = OpenOptions::new()
        .write(true)
        .open(model.dir.join(FILE_NAME))
        .expect("open the file");
    let connection = Connection::open(model.dir.join(FILE_NAME)).expect("the case's connection");
    let leaves: Vec<i64> = {
        let sql =
            "SELECT pageno FROM dbstat WHERE name = 'record' AND pagetype = 'leaf' ORDER BY path";
        let mut statement = connection.prepare(sql).expect("read the leaf pages");
        let rows = statement
            .query_map([], |row| row.get(0))
            .expect("the leaf pages");
        rows.collect::<rusqlite::Result<_>>()
            .expect("the leaf pages")
    };
    assert!(
        leaves.len() >= 6,
        "the store holds enough leaf pages: {}",
        leaves.len()
    );
    let size: i64 = connection
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .expect("the page size");
    drop(connection);
    let inspected = fs::metadata(model.dir.join(FILE_NAME)).expect("the inspected path");
    // The last three leaves stay whole, so the appends after the fault meet no damaged sibling.
    let index = 1 + pick % (leaves.len() - 4);
    let page = leaves[index];
    let offset = u64::try_from((page - 1) * size).expect("a page offset");
    let zeros = vec![0; usize::try_from(size).expect("a page size")];
    let opened = file.metadata().expect("the opened file");
    assert_eq!(
        (opened.dev(), opened.ino()),
        (inspected.dev(), inspected.ino()),
        "the path still names the file the descriptor held open across the inspection"
    );
    assert!(
        offset + zeros.len() as u64 <= opened.len(),
        "the page lies inside the file"
    );
    file.write_all_at(&zeros, offset).expect("zero the page");
    file.sync_all().expect("sync the damage");
    drop(file);
    let connection = Connection::open(model.dir.join(FILE_NAME)).expect("the case's connection");
    let sql = "SELECT version FROM record WHERE kind = ?1 AND key = ?2";
    for (key, row) in &model.rows {
        let code = key.kind().code();
        let read: rusqlite::Result<i64> =
            connection.query_row(sql, rusqlite::params![code, key.to_bytes()], |row| {
                row.get(0)
            });
        match read {
            Ok(version) => assert_eq!(
                u64::try_from(version).ok(),
                Some(row.version()),
                "a key off the zeroed page reads its version"
            ),
            Err(rusqlite::Error::SqliteFailure(failure, _))
                if failure.extended_code & 0xff == CORRUPT =>
            {
                model.damaged.push(key.clone());
            }
            Err(other) => panic!("a read fails only as damage of the zeroed page: {other}"),
        }
    }
    assert!(
        !model.damaged.is_empty(),
        "the zeroed page holds model keys"
    );
}

/// A damaged page: the scan that touches it quarantines its handle; a fresh handle that commits updates until
/// one meets the page is quarantined, and a second handle then commits within its busy timeout.
fn damaged_page(case: &Path, seed: u64, refusals: u64, pick: usize) {
    let mut model = model(case, "damage", seed);
    {
        let store = SqliteStore::open(&model.dir, clock()).expect("a handle");
        for _ in 0..CROWD / 50 {
            let batch = model.fresh(50);
            model.commit(&store, &batch, Expect::Absent);
        }
        model.reads(&store, "the store holds the model before the damage");
    }
    damage_a_leaf(&mut model, pick);
    drop(SqliteStore::open(&model.dir, clock()).expect("open passes beside a damaged page"));
    let (reader, _) = Probe::open(&model.dir, |_| {});
    let scan = reader.scan(RecordKind::Subject);
    assert_eq!(
        scan.as_ref().map_err(|error| error.kind()),
        Err(PortErrorKind::Unavailable),
        "the scan that touches the page returns no record"
    );
    let fault = reader
        .fault()
        .expect("the damaged scan quarantines its handle");
    assert_eq!(
        (fault.phase(), fault.class()),
        (Phase::Read, ErrorClass::Corrupt),
        "{fault}"
    );
    let detail = scan.map(drop).expect_err("the scan's error");
    assert_eq!(
        detail.detail(),
        format!("read failed: corrupt error, code {}", fault.code()),
        "the scan's detail holds the step, the class and the engine's code, and no message text"
    );
    assert_eq!(fault.code() & 0xff, CORRUPT, "{fault}");
    let entered = engine_mutex::entries();
    let next = reader.commit(put_all(&model.fresh(1), Expect::Absent));
    assert_eq!(
        next,
        Err(CommitError::Unavailable),
        "the next commit is refused"
    );
    assert_eq!(
        engine_mutex::entries(),
        entered,
        "the damaged scan's refused commit enters no mutex of the engine"
    );
    let (writer, probe) = Probe::open(&model.dir, |_| {});
    let keys: Vec<Key> = model.rows.keys().cloned().collect();
    let mut failed = None;
    let mut failed_at = Vec::new();
    for key in keys {
        let row = &model.rows[&key];
        let update = touched(row.record());
        let version = row.version();
        // The fresh subject's key sorts past every model key, onto the last leaves, which stay whole.
        let fresh = model.fresh(1).remove(0);
        let transaction = Transaction::new()
            .put(fresh.clone(), Expect::Absent)
            .put(update.clone(), Expect::Version(version));
        failed_at = lengths(&model.dir);
        probe.rollbacks.store(0, Ordering::SeqCst);
        match writer.commit(transaction) {
            Ok(()) => {
                model.rows.insert(key, Versioned::new(update, version + 1));
                model.rows.insert(fresh.key(), Versioned::new(fresh, 1));
            }
            Err(error) => {
                assert_eq!(
                    error,
                    CommitError::Unavailable,
                    "an update that meets the page"
                );
                let rule =
                    "the failed update left the transaction open, and the adapter rolled it back";
                assert_eq!(probe.rollbacks.load(Ordering::SeqCst), 1, "{rule}");
                failed = Some([fresh, update]);
                break;
            }
        }
    }
    let failed = failed.expect("an update meets the damaged page");
    let rule = "the failed update leaves the file lengths unchanged";
    assert_eq!(lengths(&model.dir), failed_at, "{rule}");
    let other = SqliteStore::open(&model.dir, clock()).expect("a second handle");
    let records = model.fresh(1);
    let started = Instant::now();
    model.commit(&other, &records, Expect::Absent);
    let rule = "a second handle commits within its busy timeout, so the failed writer rolled back";
    assert!(started.elapsed() < Duration::from_secs(5), "{rule}");
    after_fault(
        &writer,
        &probe,
        &mut model,
        &failed,
        (
            (Phase::Put, ErrorClass::Corrupt, CORRUPT),
            "put failed: corrupt error, code 11",
        ),
        refusals,
        None,
    );
}

/// The case's own connection holds `BEGIN IMMEDIATE`; a handle with a short busy timeout returns `Unavailable`
/// with `fault()` none, and the same transaction applies after the case rolls back.
fn busy_start(case: &Path, seed: u64) {
    let mut model = model(case, "busy", seed);
    let blocker = Connection::open(model.dir.join(FILE_NAME)).expect("the case's connection");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    let (store, _) = Probe::open(&model.dir, |connection| {
        connection
            .busy_timeout(Duration::from_millis(50))
            .expect("a short busy timeout");
    });
    let records = model.fresh(3);
    let transaction = put_all(&records, Expect::Absent);
    assert_eq!(
        store.commit(transaction.clone()),
        Err(CommitError::Unavailable),
        "a busy start"
    );
    assert_eq!(store.fault(), None, "a busy start quarantines nothing");
    blocker
        .execute_batch("ROLLBACK")
        .expect("release the write lock");
    assert_eq!(
        store.commit(transaction),
        Ok(()),
        "the same transaction applies after the rollback"
    );
    for record in &records {
        model
            .rows
            .insert(record.key(), Versioned::new(record.clone(), 1));
    }
    model.reads(&store, "the busy store's records read back");
}

/// A task row whose body does not decode: a fenced commit on that task returns `Unavailable`, never `Fenced`,
/// and quarantines the handle; `get` of that key returns an error.
fn undecodable_task(case: &Path, seed: u64) {
    let mut model = model(case, "task", seed);
    let task = model.mint.task(1);
    let store = SqliteStore::open(&model.dir, clock()).expect("a handle");
    store
        .commit(Transaction::new().put(Record::Task(task.clone()), Expect::Absent))
        .expect("the task lands");
    drop(store);
    let key = Key::Task(task.id);
    let connection = Connection::open(model.dir.join(FILE_NAME)).expect("the case's connection");
    let sql = "UPDATE record SET body = ?1 WHERE kind = 3 AND key = ?2";
    let garbage: &[u8] = &[1, 0xFF, 0xFF, 0xFF, 0xFF];
    assert_eq!(
        connection.execute(sql, rusqlite::params![garbage, key.to_bytes()]),
        Ok(1)
    );
    drop(connection);
    let (store, _) = Probe::open(&model.dir, |_| {});
    let fenced = Transaction::new()
        .fence(task.id, FencingToken::INITIAL)
        .put(model.fresh(1)[0].clone(), Expect::Absent);
    assert_eq!(
        store.commit(fenced),
        Err(CommitError::Unavailable),
        "a fence on an undecodable body"
    );
    let fault = store
        .fault()
        .expect("the undecodable body quarantines the handle");
    assert_eq!(
        (fault.phase(), fault.class()),
        (Phase::Guard, ErrorClass::Corrupt),
        "{fault}"
    );
    assert!(
        store.get(&key).is_err(),
        "get of the damaged task returns an error"
    );
    let (other, probe) = Probe::open(&model.dir, |_| {});
    read_damage(&other, &probe, &key, &mut model);
    // A row that holds another row's body: the decoded record's key differs from the row's key.
    let records = model.fresh(2);
    let writer = SqliteStore::open(&model.dir, clock()).expect("a handle");
    model.commit(&writer, &records, Expect::Absent);
    drop(writer);
    let (moved, held) = (records[0].key(), records[1].key());
    let connection = Connection::open(model.dir.join(FILE_NAME)).expect("the case's connection");
    let sql = "UPDATE record SET body = (SELECT body FROM record WHERE kind = 7 AND key = ?1) \
               WHERE kind = 7 AND key = ?2";
    let copied = connection.execute(sql, rusqlite::params![held.to_bytes(), moved.to_bytes()]);
    assert_eq!(copied, Ok(1), "the case copies one body onto another row");
    drop(connection);
    let (reader, probe) = Probe::open(&model.dir, |_| {});
    read_damage(&reader, &probe, &moved, &mut model);
}

/// A read of a damaged row returns `Unavailable` and quarantines the handle that read it. The quarantined handle
/// refuses its next commit with zero progress callbacks and an unchanged `engine_mutex::entries()`. Its clock
/// read triggers the progress handler.
fn read_damage(store: &SqliteStore, probe: &Probe, key: &Key, model: &mut Model) {
    let read = store.get(key).map_err(|error| error.kind());
    assert_eq!(
        read,
        Err(PortErrorKind::Unavailable),
        "a read of a damaged row"
    );
    let fault = store
        .fault()
        .expect("damage on the read path quarantines the handle");
    let found = (fault.phase(), fault.class(), fault.code());
    assert_eq!(found, (Phase::Read, ErrorClass::Corrupt, 0), "{fault}");
    probe.progress.store(0, Ordering::Relaxed);
    let entered = engine_mutex::entries();
    let next = store.commit(put_all(&model.fresh(1), Expect::Absent));
    assert_eq!(
        next,
        Err(CommitError::Unavailable),
        "the reader's next commit is refused"
    );
    assert_eq!(
        engine_mutex::entries(),
        entered,
        "the reader's refused commit enters no mutex of the engine"
    );
    assert_eq!(
        probe.progress.load(Ordering::Relaxed),
        0,
        "the refused commit fires no progress callback"
    );
    store.now().expect("the quarantined reader reads the clock");
    assert!(
        probe.progress.load(Ordering::Relaxed) > 0,
        "the progress handler counts the reader's own clock read"
    );
}

pub fn case() {
    let seed = harness::seed();
    if let Some(role) = harness::role() {
        child(&role, seed);
        return;
    }
    engine_mutex::engine_count!(
        "acceptance::p1::store_refuses_malformed_quarantines_writer::quarantines_failed_writer"
    );
    let schedule = Schedule::draw(seed);
    let mut scratch = harness::case_dir(CASE, seed);
    for store in ["hook", "full", "damage", "busy", "task"] {
        scratch.store(store);
    }
    let case = scratch.path();
    refused_by_the_hook(case, seed, schedule.refusals[0]);
    filled_under_a_page_limit(case, seed, schedule.refusals[1]);
    damaged_page(case, seed, schedule.refusals[2], schedule.page);
    busy_start(case, seed);
    undecodable_task(case, seed);
    scratch.remove();
}
