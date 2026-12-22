//! The `twin` feature pairs each world's in-memory store with SQLite.

use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::PortError;
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::records::{CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, Timestamp};
use tod_store_sqlite::{HostClock, SqliteStore};

mod survey;

pub const DIR: &str = "TOD_SIM_TWIN_DIR";
pub const ANSWERS: &str = "TOD_SIM_TWIN_ANSWERS";
pub const SURVEY: &str = "TOD_SIM_TWIN_SURVEY";

const CLIP: usize = 1_500;

const METHODS: [&str; 11] = [
    "now",
    "get",
    "scan",
    "event_by_delivery",
    "pending_event_summary",
    "pending_events_by_correlation",
    "open_waits_of_task",
    "records_with",
    "records_due",
    "commit",
    "pending_of",
];
const COMMIT: usize = 9;

static WORLDS: AtomicU64 = AtomicU64::new(0);
static HANDLES: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);
static UNEQUAL: AtomicU64 = AtomicU64::new(0);
static ROWS: AtomicU64 = AtomicU64::new(0);
static SURVEYS: AtomicU64 = AtomicU64::new(0);
static SURVEYED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static CALLS: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answers {
    Memory,
    Sqlite,
}

pub(crate) struct Mirror {
    dir: PathBuf,
    clock: HostClock,
    answers: Answers,
    memory: Arc<dyn RecordStore>,
    host: Option<SqliteStore>,
    calls: AtomicU64,
    every: Option<u64>,
    applied: AtomicU64,
}

fn clipped(text: &str) -> String {
    text.chars().take(CLIP).collect()
}

impl Mirror {
    /// Returns `None` when `DIR` is unset. `memory` is the host's handle on the world's in-memory store.
    ///
    /// # Panics
    ///
    /// Panics if `SqliteStore::create` returns `Err`.
    pub(crate) fn from_env(memory: Arc<dyn RecordStore>) -> Option<Arc<Self>> {
        let base = std::env::var_os(DIR)?;
        let answers = match std::env::var(ANSWERS).as_deref() {
            Ok("sqlite") => Answers::Sqlite,
            _ => Answers::Memory,
        };
        let ordinal = WORLDS.fetch_add(1, Ordering::Relaxed);
        let every = std::env::var(SURVEY).ok();
        let every = every.and_then(|every| every.parse().ok().filter(|&every: &u64| every > 0));
        let dir = Path::new(&base).join(format!("w{}-{ordinal}", std::process::id()));
        let read = Arc::clone(&memory);
        let clock: HostClock = Arc::new(move || {
            let now = read.now();
            now.expect("the in-memory store answers every read")
        });
        let made = SqliteStore::create(&dir, Arc::clone(&clock));
        let host = made.unwrap_or_else(|error| panic!("twin: create {}: {error:?}", dir.display()));
        Some(Arc::new(Self {
            dir,
            clock,
            answers,
            memory,
            host: Some(host),
            calls: AtomicU64::new(0),
            every,
            applied: AtomicU64::new(0),
        }))
    }

    fn survey(&self, host: &SqliteStore) -> Result<(), String> {
        let counts = survey::survey(self.memory.as_ref(), host)?;
        SURVEYS.fetch_add(1, Ordering::Relaxed);
        for (total, count) in SURVEYED.iter().zip(counts) {
            total.fetch_add(count, Ordering::Relaxed);
        }
        Ok(())
    }

    fn applied(&self) {
        let Some(every) = self.every else {
            return;
        };
        let nth = self.applied.fetch_add(1, Ordering::Relaxed) + 1;
        if nth.is_multiple_of(every) {
            let surveyed = self.survey(self.host());
            if let Err(differs) = surveyed {
                panic!(
                    "twin: the survey behind applied commit {nth} has two answers: {}",
                    clipped(&differs)
                );
            }
        }
    }

    fn host(&self) -> &SqliteStore {
        let host = self.host.as_ref();
        host.expect("the mirror holds its host handle until its drop")
    }

    pub(crate) fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let memory = self.memory.commit(transaction.clone());
        let sqlite = self.host().commit(transaction);
        self.paired(
            COMMIT,
            &|| "commit of the fixture".to_owned(),
            memory,
            sqlite,
        )
    }

    /// # Panics
    ///
    /// Panics if `SqliteStore::open` returns `Err`.
    pub(crate) fn seat(self: &Arc<Self>, memory: Arc<dyn RecordStore>) -> Arc<dyn RecordStore> {
        let opened = SqliteStore::open(&self.dir, Arc::clone(&self.clock));
        let sqlite =
            opened.unwrap_or_else(|error| panic!("twin: open {}: {error:?}", self.dir.display()));
        HANDLES.fetch_add(1, Ordering::Relaxed);
        Arc::new(Twin {
            sqlite,
            memory,
            mirror: Arc::clone(self),
        })
    }

    /// # Panics
    ///
    /// Panics when `memory != sqlite`.
    fn paired<T: Debug + PartialEq, E: Debug + PartialEq>(
        &self,
        method: usize,
        call: &dyn Fn() -> String,
        memory: Result<T, E>,
        sqlite: Result<T, E>,
    ) -> Result<T, E> {
        let nth = self.calls.fetch_add(1, Ordering::Relaxed);
        CALLS[method].fetch_add(1, Ordering::Relaxed);
        if method == COMMIT && memory.is_err() {
            REFUSED.fetch_add(1, Ordering::Relaxed);
        }
        assert!(
            memory == sqlite,
            "twin: store call {nth} of this world has two answers: {}; in-memory: {}; sqlite: {}",
            clipped(&call()),
            clipped(&format!("{memory:?}")),
            clipped(&format!("{sqlite:?}")),
        );
        match self.answers {
            Answers::Memory => memory,
            Answers::Sqlite => sqlite,
        }
    }
}

impl Drop for Mirror {
    fn drop(&mut self) {
        if let Some(host) = self.host.take() {
            if self.every.is_some()
                && let Err(differs) = self.survey(&host)
            {
                UNEQUAL.fetch_add(1, Ordering::Relaxed);
                eprintln!(
                    "twin: the survey at the end of {} has two answers: {}",
                    self.dir.display(),
                    clipped(&differs),
                );
            }
            for kind in RecordKind::ALL {
                let (memory, sqlite) = (self.memory.scan(kind), host.scan(kind));
                if let Ok(rows) = &memory {
                    ROWS.fetch_add(rows.len() as u64, Ordering::Relaxed);
                }
                if memory != sqlite {
                    UNEQUAL.fetch_add(1, Ordering::Relaxed);
                    eprintln!(
                        "twin: the stores of {} end with different rows of {kind:?}: in-memory: {}; sqlite: {}",
                        self.dir.display(),
                        clipped(&format!("{memory:?}")),
                        clipped(&format!("{sqlite:?}")),
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `closing` prints process totals to standard error when `WORLDS` is nonzero. It returns `failed` when both
/// `WORLDS` and `UNEQUAL` are nonzero, and `status` otherwise.
#[must_use]
pub fn closing(status: u8, failed: u8) -> u8 {
    let load = |count: &AtomicU64| count.load(Ordering::Relaxed);
    if load(&WORLDS) == 0 {
        return status;
    }
    let calls: Vec<String> = METHODS
        .iter()
        .zip(&CALLS)
        .map(|(method, count)| format!("{method}={}", load(count)))
        .collect();
    let surveyed: Vec<String> = survey::COUNTS
        .iter()
        .zip(&SURVEYED)
        .map(|(name, count)| format!("{name}={}", load(count)))
        .collect();
    eprintln!(
        "twin: worlds={} handles={} {} refused_commits={} surveys={} {} end_rows={} unequal_kinds={}",
        load(&WORLDS),
        load(&HANDLES),
        calls.join(" "),
        load(&REFUSED),
        load(&SURVEYS),
        surveyed.join(" "),
        load(&ROWS),
        load(&UNEQUAL),
    );
    if load(&UNEQUAL) == 0 { status } else { failed }
}

struct Twin {
    sqlite: SqliteStore,
    memory: Arc<dyn RecordStore>,
    mirror: Arc<Mirror>,
}

impl RecordStore for Twin {
    fn max_version(&self) -> u64 {
        match self.mirror.answers {
            Answers::Memory => self.memory.max_version(),
            Answers::Sqlite => self.sqlite.max_version(),
        }
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        let (memory, sqlite) = (self.memory.now(), RecordStore::now(&self.sqlite));
        self.mirror.paired(0, &|| "now".to_owned(), memory, sqlite)
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let (memory, sqlite) = (self.memory.get(key), self.sqlite.get(key));
        self.mirror
            .paired(1, &|| format!("get {key:?}"), memory, sqlite)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        let (memory, sqlite) = (self.memory.scan(kind), self.sqlite.scan(kind));
        self.mirror
            .paired(2, &|| format!("scan {kind:?}"), memory, sqlite)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        let memory = self.memory.event_by_delivery(delivery);
        let sqlite = self.sqlite.event_by_delivery(delivery);
        let call = || format!("event_by_delivery {delivery:?}");
        self.mirror.paired(3, &call, memory, sqlite)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let memory = self.memory.pending_event_summary(source);
        let sqlite = self.sqlite.pending_event_summary(source);
        let call = || format!("pending_event_summary {source:?}");
        self.mirror.paired(4, &call, memory, sqlite)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let memory = self
            .memory
            .pending_events_by_correlation(correlation, after, limit);
        let sqlite = self
            .sqlite
            .pending_events_by_correlation(correlation, after, limit);
        let call = || format!("pending_events_by_correlation {correlation:?} {after:?} {limit:?}");
        self.mirror.paired(5, &call, memory, sqlite)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let memory = self.memory.open_waits_of_task(task, after, limit);
        let sqlite = self.sqlite.open_waits_of_task(task, after, limit);
        let call = || format!("open_waits_of_task {task:?} {after:?} {limit:?}");
        self.mirror.paired(6, &call, memory, sqlite)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let memory = self.memory.records_with(entry, after, limit);
        let sqlite = self.sqlite.records_with(entry, after, limit);
        let call = || format!("records_with {entry:?} {after:?} {limit:?}");
        let answer = self.mirror.paired(7, &call, memory, sqlite);
        let event = match after {
            None => Some(None),
            Some(Key::Event(id)) => Some(Some(*id)),
            Some(_) => None,
        };
        if let (IndexEntry::PendingSource(source), Some(after)) = (entry, event) {
            let memory = self.memory.pending_of(source, after, limit);
            let sqlite = self.sqlite.pending_of(source, after, limit);
            let call = || format!("pending_of {source:?} {after:?} {limit:?}");
            let _ = self.mirror.paired(10, &call, memory, sqlite);
        }
        answer
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let memory = self.memory.records_due(index, through, after, limit);
        let sqlite = self.sqlite.records_due(index, through, after, limit);
        let call = || format!("records_due {index:?} {through:?} {after:?} {limit:?}");
        self.mirror.paired(8, &call, memory, sqlite)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let memory = self.memory.commit(transaction.clone());
        let sqlite = self.sqlite.commit(transaction.clone());
        let call = || format!("commit {transaction:?}");
        let answer = self.mirror.paired(COMMIT, &call, memory, sqlite);
        if answer.is_ok() {
            self.mirror.applied();
        }
        answer
    }
}
