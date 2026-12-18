//! `LogStore` keeps every commit as one frame of an append-only file and answers reads from an index in memory.
//!
//! Handles made by `LogStore::handle` share one index. A second `LogStore::open` of the file is a store value of
//! its own: every call takes the file's lock and replays the frames other values appended before it answers.

use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{error, fmt};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Guard, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::records::{
    CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, Timestamp, encode,
};

use crate::clock::Clock;
use crate::frame::{self, MAGIC, Next, Row};
use crate::mutant::Mutant;
use crate::state::State;

/// `Synced` syncs each frame before the commit is visible or answered. `Unsynced` leaves frames to the page
/// cache, so a commit survives the end of its process and may be lost with the host's power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    Synced,
    Unsynced,
}

#[derive(Debug)]
pub enum OpenError {
    Io(io::Error),
    /// The file's first bytes differ from the log's magic.
    NotALog,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "the log could not be opened: {error}"),
            Self::NotALog => f.write_str("the file is no record log"),
        }
    }
}

impl error::Error for OpenError {}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub struct LogStore {
    shared: Arc<Shared>,
    stopped: bool,
}

impl fmt::Debug for LogStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogStore")
            .field("stopped", &self.stopped)
            .finish_non_exhaustive()
    }
}

struct Shared {
    clock: Clock,
    durability: Durability,
    mutant: Option<Mutant>,
    inner: Mutex<Inner>,
}

struct Inner {
    file: File,
    /// The offset behind the last frame this value replayed or wrote.
    end: u64,
    /// The highest of this value's clock readings and of the marks of the frames it replayed.
    mark: u64,
    /// The highest mark a frame of the file holds, as far as this value replayed it.
    file_mark: u64,
    /// Set once a write left the file in a state this value cannot name; every later commit is `Unavailable`.
    quarantined: bool,
    state: State,
}

/// Both locks of one call: the value's mutex, and the file's lock, which `Drop` releases.
struct Locked<'a> {
    inner: MutexGuard<'a, Inner>,
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        let _ = self.inner.file.unlock();
    }
}

fn damage(what: &'static str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, what)
}

impl Inner {
    /// Replays the frames behind `end`. A torn tail stays unread; under the exclusive lock it is cut off, so the
    /// next frame starts at `end`. In `Synced` mode the file is synced before the first new frame is applied.
    fn catch_up(&mut self, shared: &Shared, exclusive: bool) -> io::Result<()> {
        let len = self.file.metadata()?.len();
        if len < self.end {
            return Err(damage(
                "the file is shorter than the frames replayed from it",
            ));
        }
        if len == self.end {
            return Ok(());
        }
        let tail = usize::try_from(len - self.end).map_err(|_| damage("a tail past memory"))?;
        let mut bytes = vec![0; tail];
        self.file.read_exact_at(&mut bytes, self.end)?;
        let mut synced = shared.durability == Durability::Unsynced;
        let mut at = 0;
        loop {
            match frame::next(&bytes[at..]) {
                Next::Frame { len, mark, rows } => {
                    if !synced {
                        self.file.sync_data()?;
                        synced = true;
                    }
                    for (record, version) in rows {
                        self.state.put(record, version, shared.mutant);
                    }
                    self.mark = self.mark.max(mark);
                    self.file_mark = self.file_mark.max(mark);
                    at += len;
                    self.end += len as u64;
                }
                Next::Torn => {
                    if exclusive && at < bytes.len() {
                        self.file.set_len(self.end)?;
                    }
                    return Ok(());
                }
                Next::Damaged(what) => return Err(damage(what)),
            }
        }
    }

    /// Writes `bytes` at `end` and syncs them in `Synced` mode. A failed write is cut off again; where the cut
    /// or the sync fails, the value is quarantined, since the frame may stand in the file.
    fn append(&mut self, bytes: &[u8], durability: Durability) -> Result<(), CommitError> {
        if self.file.write_all_at(bytes, self.end).is_err() {
            self.quarantined |= self.file.set_len(self.end).is_err();
            return Err(CommitError::Unavailable);
        }
        if durability == Durability::Synced && self.file.sync_data().is_err() {
            self.quarantined = true;
            return Err(CommitError::Unavailable);
        }
        self.end += bytes.len() as u64;
        Ok(())
    }
}

impl Shared {
    /// Takes the value's mutex and the file's lock, exclusive for a commit and shared for a read, then replays
    /// what other store values appended.
    fn enter(&self, exclusive: bool) -> io::Result<Locked<'_>> {
        let inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if exclusive {
            inner.file.lock()?;
        } else {
            inner.file.lock_shared()?;
        }
        let mut locked = Locked { inner };
        locked.inner.catch_up(self, exclusive)?;
        Ok(locked)
    }
}

fn failed_read(error: io::Error) -> PortError {
    PortError::new(
        PortErrorKind::Unavailable,
        &format!("the record log could not be read: {error}"),
    )
}

fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    File::open(parent)?.sync_all()
}

impl LogStore {
    /// Makes a new log at `path` and fails where a file stands there. In `Synced` mode the file and its
    /// directory are synced before the call returns.
    pub fn create(path: &Path, clock: Clock, durability: Durability) -> Result<Self, OpenError> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        file.write_all_at(MAGIC, 0)?;
        if durability == Durability::Synced {
            file.sync_all()?;
            sync_parent(path)?;
        }
        Self::over(file, clock, durability, None)
    }

    /// Opens the log at `path` and replays every whole frame it holds.
    pub fn open(path: &Path, clock: Clock, durability: Durability) -> Result<Self, OpenError> {
        Self::open_as(path, clock, durability, None)
    }

    /// Opens the log at `path` as the wrong variant `mutant`.
    #[cfg(feature = "mutants")]
    pub fn open_broken(
        path: &Path,
        clock: Clock,
        durability: Durability,
        mutant: Mutant,
    ) -> Result<Self, OpenError> {
        Self::open_as(path, clock, durability, Some(mutant))
    }

    fn open_as(
        path: &Path,
        clock: Clock,
        durability: Durability,
        mutant: Option<Mutant>,
    ) -> Result<Self, OpenError> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut magic = [0; MAGIC.len()];
        match file.read_exact_at(&mut magic, 0) {
            Ok(()) if &magic == MAGIC => Self::over(file, clock, durability, mutant),
            Ok(()) => Err(OpenError::NotALog),
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => Err(OpenError::NotALog),
            Err(error) => Err(OpenError::Io(error)),
        }
    }

    fn over(
        file: File,
        clock: Clock,
        durability: Durability,
        mutant: Option<Mutant>,
    ) -> Result<Self, OpenError> {
        let inner = Inner {
            file,
            end: MAGIC.len() as u64,
            mark: 0,
            file_mark: 0,
            quarantined: false,
            state: State::default(),
        };
        let shared = Shared {
            clock,
            durability,
            mutant,
            inner: Mutex::new(inner),
        };
        drop(shared.enter(false)?);
        Ok(Self {
            shared: Arc::new(shared),
            stopped: false,
        })
    }

    /// A further handle over this value's index and file.
    #[must_use]
    pub fn handle(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            stopped: false,
        }
    }

    /// A handle over this value's index and file that answers every read and refuses every commit with
    /// `Unavailable`.
    #[must_use]
    pub fn stopped(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            stopped: true,
        }
    }

    fn read<T>(&self, answer: impl FnOnce(&State) -> T) -> Result<T, PortError> {
        let locked = self.shared.enter(false).map_err(failed_read)?;
        Ok(answer(&locked.inner.state))
    }

    /// The fixture route of `conformance_max_version`: stores the record `key` holds at `version`, as one frame.
    /// Answers `false` and writes nothing where the key is absent or the frame cannot be written.
    #[cfg(feature = "fixtures")]
    #[must_use]
    pub fn plant(&self, key: &Key, version: u64) -> bool {
        let Ok(mut locked) = self.shared.enter(true) else {
            return false;
        };
        let inner = &mut *locked.inner;
        let Some(record) = inner.state.get(key).map(|row| row.record().clone()) else {
            return false;
        };
        let Ok(body) = encode(&record) else {
            return false;
        };
        let row = Row {
            kind: key.kind(),
            version,
            body: &body,
        };
        let bytes = frame::frame(inner.mark, &[row]);
        if inner.quarantined || inner.append(&bytes, self.shared.durability).is_err() {
            return false;
        }
        inner.state.put(record, version, self.shared.mutant);
        true
    }
}

/// The version and the body each put stores, in list order, or the transaction's first failure: validity, then
/// each put's body, then the guards in list order, then each put's expectation in list order.
fn judge(state: &State, transaction: &Transaction) -> Result<Vec<(u64, Vec<u8>)>, CommitError> {
    if !transaction.is_valid() {
        return Err(CommitError::Invalid);
    }
    let mut bodies = Vec::with_capacity(transaction.puts().len());
    for put in transaction.puts() {
        bodies.push(encode(put.record()).map_err(|_| CommitError::Invalid)?);
    }
    for guard in transaction.guards() {
        match guard {
            Guard::Check(key, expect) => {
                if !expect.holds(state.version(key)) {
                    return Err(CommitError::Conflict(key.clone()));
                }
            }
            Guard::Fence(task, token) => {
                if !token.passes(state.token(*task)) {
                    return Err(CommitError::Fenced(*task));
                }
            }
        }
    }
    let mut stored = Vec::with_capacity(bodies.len());
    for (put, body) in transaction.puts().iter().zip(bodies) {
        let key = put.key();
        match put.expect().next() {
            Some(next) if put.expect().holds(state.version(&key)) => stored.push((next, body)),
            _ => return Err(CommitError::Conflict(key)),
        }
    }
    Ok(stored)
}

impl RecordStore for LogStore {
    /// The frame holds a row's version as eight bytes, so every `u64` version is stored.
    fn max_version(&self) -> u64 {
        u64::MAX
    }

    /// The highest of the host clock's reading, this value's earlier readings and the mark of every frame in
    /// the file. The host clock is read before the locks are taken.
    fn now(&self) -> Result<Timestamp, PortError> {
        let reading = (self.shared.clock)().as_millis();
        let mut locked = self.shared.enter(false).map_err(failed_read)?;
        let inner = &mut *locked.inner;
        inner.mark = inner.mark.max(reading);
        Ok(Timestamp::from_millis(inner.mark))
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.read(|state| state.get(key).cloned())
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.read(|state| state.scan(kind).cloned().collect())
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.read(|state| state.event_by_delivery(delivery))
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.read(|state| state.pending_event_summary(source))?
            .ok_or_else(|| failed_read(damage("a pending event's row is no event")))
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let entry = IndexEntry::PendingCorrelation(correlation);
        self.records_with(&entry, after.map(Key::Event).as_ref(), limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let entry = IndexEntry::OpenWaitTask(task);
        self.records_with(&entry, after.map(Key::Wait).as_ref(), limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(|state| state.records_with(entry, after, limit))
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(|state| state.records_due(index, through, after, limit))
    }

    /// A stopped handle and a quarantined value answer `Unavailable` before the transaction is judged. A commit
    /// with no put writes a frame only where this value's clock mark lies above the file's, so that another
    /// value's `now` reads at least the readings taken here before the commit.
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        if self.stopped {
            return Err(CommitError::Unavailable);
        }
        let Ok(mut locked) = self.shared.enter(true) else {
            return Err(CommitError::Unavailable);
        };
        let inner = &mut *locked.inner;
        if inner.quarantined {
            return Err(CommitError::Unavailable);
        }
        let stored = judge(&inner.state, &transaction)?;
        if stored.is_empty() && inner.mark <= inner.file_mark {
            return Ok(());
        }
        let rows: Vec<Row<'_>> = transaction
            .puts()
            .iter()
            .zip(&stored)
            .map(|(put, (version, body))| Row {
                kind: put.key().kind(),
                version: *version,
                body,
            })
            .collect();
        let bytes = frame::frame(inner.mark, &rows);
        inner.append(&bytes, self.shared.durability)?;
        inner.file_mark = inner.mark;
        for (put, (version, _)) in transaction.puts().iter().zip(&stored) {
            inner
                .state
                .put(put.record().clone(), *version, self.shared.mutant);
        }
        Ok(())
    }
}
