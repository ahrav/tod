//! A hold is a test connection that takes the record store's write lock with `BEGIN IMMEDIATE`, keeps it for
//! a set time and releases it with `ROLLBACK`, so the store's rows stay as they were. A commit that starts
//! under a hold finds the lock busy until the release.

use std::ffi::OsString;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use rusqlite::types::ValueRef;
use tod::operator::{self, Exit};
use tod::{cli, stores};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::InMemoryIntake;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::CommitError;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::Timestamp;
use tod_store_sqlite::SqliteStore;

use crate::STORES;
use crate::pace::connect;

pub const HOLD_AT: &str = "TOD_WHOLE_HOLD_AT";
pub const HOLD_CURSOR: &str = "TOD_WHOLE_HOLD_CURSOR";
pub const HOLD_MS: &str = "TOD_WHOLE_HOLD_MS";
pub const HOLD_WAIT: &str = "TOD_WHOLE_HOLD_WAIT";
pub const ASK_AGAIN: &str = "TOD_WHOLE_ASK_AGAIN";
pub const OP_ARGS: &str = "TOD_WHOLE_OP_ARGS";

/// A hold lasts 5,500 ms where `TOD_WHOLE_HOLD_MS` is unset: 500 ms past the adapter's busy timeout.
pub const HOLD_DEFAULT_MS: u64 = 5_500;

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.parse().ok()
}

/// With `TOD_WHOLE_ASK_AGAIN=<rounds>` the handle starts a commit again that many times after a busy start.
pub fn asking_again(records: SqliteStore) -> SqliteStore {
    match number(ASK_AGAIN) {
        Some(rounds) => records.asking_again(u32::try_from(rounds).unwrap_or(u32::MAX)),
        None => records,
    }
}

/// The role `operator` runs the command of `TOD_WHOLE_OP_ARGS` on the root's stores as the binary's `main`
/// does, over a record store handle under `asking_again`, and returns the command's exit status.
pub fn operator_role(root: &Path) -> i32 {
    let words = std::env::var(OP_ARGS).unwrap_or_default();
    let mut args: Vec<OsString> = words.split(' ').map(OsString::from).collect();
    args.insert(1, root.join(STORES).into_os_string());
    let (mut out, mut err) = (std::io::stdout().lock(), std::io::stderr().lock());
    let exit = match cli::parse(args) {
        Err(usage) => {
            let _ = writeln!(err, "{usage}");
            Exit::Usage
        }
        Ok(command) => match stores::open(command.root()) {
            Err(_) => {
                let _ = writeln!(err, "tod {}: the stores did not open", command.word());
                Exit::Failed
            }
            Ok(stores) => {
                let compute = Arc::new(InMemoryCompute::default());
                let ports = Ports {
                    record_store: Arc::new(asking_again(stores.records)),
                    blob_store: Arc::new(stores.blobs),
                    clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
                    entropy: Arc::new(InMemoryEntropy::new(0)),
                    intake: Arc::new(InMemoryIntake::new()),
                    destination: Arc::new(InMemoryDestination::new()),
                    sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
                    compute,
                    model_access: Arc::new(InMemoryModelAccess::default()),
                };
                operator::run(&command, &ports, &mut out, &mut err)
            }
        },
    };
    exit as i32
}

#[derive(Debug, Clone, Default)]
pub struct HoldRule {
    pub root: PathBuf,
    /// The ordinal of the site `records.commit:before` whose commit runs under a hold.
    pub at: Option<u64>,
    /// The ordinal of the idle cursor commit that runs under a hold.
    pub cursor: Option<u64>,
    pub ms: u64,
    /// The host's commit returns once the hold is released. With `TOD_WHOLE_HOLD_WAIT=0` it returns with
    /// its answer, and the host runs on under the rest of the hold.
    pub waits: bool,
}

impl HoldRule {
    pub fn of_env(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            at: number(HOLD_AT),
            cursor: number(HOLD_CURSOR),
            ms: number(HOLD_MS).unwrap_or(HOLD_DEFAULT_MS),
            waits: number(HOLD_WAIT) != Some(0),
        }
    }
}

/// The hash and the count of every row of every table of the main schema. Tables hash in name order and
/// each table's rows in scan order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Digest {
    pub hash: u64,
    pub rows: u64,
}

impl std::fmt::Display for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:016x}/{}", self.hash, self.rows)
    }
}

pub fn digest(connection: &Connection) -> Digest {
    let mut names = connection
        .prepare("SELECT name FROM main.sqlite_schema WHERE type = 'table' ORDER BY name")
        .expect("the schema reads");
    let tables: Vec<String> = names
        .query_map([], |row| row.get(0))
        .expect("the tables list")
        .map(|name| name.expect("a table's name"))
        .collect();
    let mut hasher = DefaultHasher::new();
    let mut count = 0_u64;
    for table in tables {
        table.hash(&mut hasher);
        let mut scan = connection
            .prepare(&format!("SELECT * FROM main.\"{table}\""))
            .expect("a table scans");
        let columns = scan.column_count();
        let mut rows = scan.query([]).expect("a table's rows");
        while let Some(row) = rows.next().expect("a row reads") {
            count += 1;
            for column in 0..columns {
                match row.get_ref(column).expect("a column reads") {
                    ValueRef::Null => 0_u8.hash(&mut hasher),
                    ValueRef::Integer(value) => (1_u8, value).hash(&mut hasher),
                    ValueRef::Real(value) => (2_u8, value.to_bits()).hash(&mut hasher),
                    ValueRef::Text(bytes) => (3_u8, bytes).hash(&mut hasher),
                    ValueRef::Blob(bytes) => (4_u8, bytes).hash(&mut hasher),
                }
            }
        }
    }
    Digest {
        hash: hasher.finish(),
        rows: count,
    }
}

/// Reads the digest of the root's record store through a new connection.
pub fn digest_of(root: &Path) -> Digest {
    digest(&connect(root))
}

/// The count of rows in every table of every `.db` file of the root's blob store.
pub fn blob_rows(root: &Path) -> u64 {
    let dir = root.join(STORES).join(stores::BLOBS);
    let entries = std::fs::read_dir(dir).expect("the blob store lists");
    let files = entries.filter_map(Result::ok).map(|entry| entry.path());
    let stores = files.filter(|path| path.extension().is_some_and(|kind| kind == "db"));
    let rows = stores.map(|path| {
        let connection = Connection::open(path).expect("a blob file opens");
        digest(&connection).rows
    });
    rows.sum()
}

pub struct Held {
    /// The store's digest read under the write lock at its grant.
    pub before: Digest,
    started: Instant,
    release: JoinHandle<Digest>,
}

/// Takes the root's write lock and starts the thread that releases it `lasts` later.
pub fn hold(root: &Path, lasts: Duration) -> Held {
    let blocker = connect(root);
    blocker
        .busy_timeout(Duration::from_secs(60))
        .expect("the hold's busy timeout is set");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("the hold takes the write lock");
    let before = digest(&blocker);
    let started = Instant::now();
    let release = std::thread::spawn(move || {
        std::thread::sleep(lasts);
        let at_release = digest(&blocker);
        blocker
            .execute_batch("ROLLBACK")
            .expect("the hold releases the write lock");
        at_release
    });
    Held {
        before,
        started,
        release,
    }
}

impl Held {
    /// Waits for the release. Returns the digest read under the lock just before the release and the time
    /// from the lock's grant to this return.
    pub fn released(self) -> (Digest, Duration) {
        let at_release = self.release.join().expect("the hold's thread ends");
        (at_release, self.started.elapsed())
    }
}

/// Runs `commit` under a hold and prints one line `host: hold ...` at the release: the commit's class, answer
/// and time, and the store's digest before the hold and at the release. Where the host waits for the
/// release, the line also holds the digest read after both the answer and the release.
pub fn commit_under_hold(
    rule: &HoldRule,
    name: &str,
    class: &str,
    commit: impl FnOnce() -> Result<(), CommitError>,
) -> Result<(), CommitError> {
    let held = hold(&rule.root, Duration::from_millis(rule.ms));
    let before = held.before;
    let started = Instant::now();
    let answer = commit();
    let took = started.elapsed().as_millis();
    let line = format!("host: hold {name} class={class} answer={answer:?} took_ms={took}");
    let root = rule.root.clone();
    let report = move |waited: bool| {
        let (at_release, held_for) = held.released();
        let after = waited.then(|| digest_of(&root));
        let shown = after.map_or_else(|| "-".to_owned(), |after| after.to_string());
        eprintln!(
            "{line} held_ms={} before={before} at_release={at_release} after={shown} unchanged={}",
            held_for.as_millis(),
            before == at_release && after.is_none_or(|after| after == before),
        );
    };
    if rule.waits {
        report(true);
    } else {
        std::thread::spawn(move || report(false));
    }
    answer
}
