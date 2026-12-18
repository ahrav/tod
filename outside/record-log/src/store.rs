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
    CommitError, DueIndex, Guard, IndexEntry, PageLimit, PendingSummary, Put, Record, RecordKind,
    RecordStore, TRANSACTION_BOUND, Transaction, Versioned,
};
use tod_core::records::{
    CorrelationId, DeliveryId, EventId, FormError, Key, MAX_BODY_LEN, SourceId, TaskId, TaskState,
    Timestamp, encode,
};

use crate::broken::{self, Own};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The handle `create` or `open` returned.
    First,
    /// A handle `handle` made.
    Further,
    /// A handle `stopped` made: it refuses every commit.
    Stopped,
}

pub struct LogStore {
    shared: Arc<Shared>,
    role: Role,
    own: Own,
}

impl fmt::Debug for LogStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogStore")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

struct Shared {
    clock: Clock,
    durability: Durability,
    mutant: Option<Mutant>,
    inner: Mutex<Inner>,
    /// The puts of refused commits that a mutant stores behind the next commit that lands.
    pending: Mutex<Vec<Transaction>>,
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
    /// The count of this value's clock readings and whether its open has replayed the file; mutants read both.
    readings: u64,
    /// The count of this value's commits that landed with puts; a mutant reads it.
    landed: u64,
    opened: bool,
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

    /// Writes the frame of a judged transaction and applies its puts. A commit with no put writes a frame only
    /// where this value's clock mark lies above the file's, so that another value's `now` reads at least the
    /// readings taken here before the commit.
    fn write(
        &mut self,
        transaction: &Transaction,
        stored: &[(u64, Vec<u8>)],
        shared: &Shared,
        further: bool,
    ) -> Result<(), CommitError> {
        let mutant = shared.mutant;
        let marked =
            self.mark <= self.file_mark || mutant == Some(Mutant::GuardOnlyCommitWritesNoMark);
        if stored.is_empty() && marked {
            return Ok(());
        }
        self.landed += u64::from(!stored.is_empty());
        let kept = broken::kept(mutant, transaction, self.landed, further);
        let puts = || transaction.puts().iter().zip(stored).zip(&kept);
        let mut rows: Vec<Row<'_>> = puts()
            .filter(|(_, kept)| **kept)
            .map(|((put, (version, body)), _)| Row {
                kind: put.key().kind(),
                version: *version,
                body,
            })
            .collect();
        let mut mark = self.mark;
        match mutant {
            Some(Mutant::MarkNotInFrame) => mark = 0,
            Some(Mutant::FrameHoldsFirstPutOnly) => rows.truncate(1),
            Some(Mutant::FrameVersionsAllOne) => rows.iter_mut().for_each(|row| row.version = 1),
            _ => {}
        }
        if mutant != Some(Mutant::CommitWritesNoFrame) {
            self.append(&frame::frame(mark, &rows), shared.durability)?;
        }
        self.file_mark = self.file_mark.max(mark);
        for ((put, (version, _)), _) in puts().filter(|(_, kept)| **kept) {
            self.state.put(put.record().clone(), *version, mutant);
        }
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
        let stale = self.mutant == Some(Mutant::SecondOpenReplaysOnce) && locked.inner.opened;
        if exclusive || !stale {
            locked.inner.catch_up(self, exclusive)?;
        }
        locked.inner.opened = true;
        Ok(locked)
    }

    fn failed_read(&self, error: &io::Error) -> PortError {
        let kind = match self.mutant {
            Some(Mutant::FailedReadIsOutcomeUnknown) => PortErrorKind::OutcomeUnknown,
            _ => PortErrorKind::Unavailable,
        };
        PortError::new(kind, &format!("the record log could not be read: {error}"))
    }
}

fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    File::open(parent)?.sync_all()
}

const LOW_32: u64 = 0xffff_ffff;

/// Whether the transaction's shape is valid, and the body of each put.
fn shape(transaction: &Transaction, mutant: Option<Mutant>) -> Result<Vec<Vec<u8>>, CommitError> {
    let valid = match mutant {
        Some(Mutant::BoundIs65) => {
            let mut puts = Transaction::new();
            for put in transaction.puts() {
                puts = puts.put(put.record().clone(), put.expect());
            }
            let checks = transaction.guards().iter().all(|guard| {
                !matches!(guard, Guard::Check(key, _) if puts.puts().iter().any(|put| put.key() == *key))
            });
            transaction.len() <= 65 && (puts.len() > 64 || puts.is_valid()) && checks
        }
        Some(Mutant::BoundCountsPutsOnly) => {
            let mut few = Transaction::new();
            for put in transaction.puts() {
                few = few.put(put.record().clone(), put.expect());
            }
            let put_keys: Vec<Key> = few.puts().iter().map(|put| put.key()).collect();
            let checks = transaction
                .guards()
                .iter()
                .all(|guard| !matches!(guard, Guard::Check(key, _) if put_keys.contains(key)));
            few.is_valid() && checks
        }
        _ => transaction.is_valid(),
    };
    if !valid {
        return Err(CommitError::Invalid);
    }
    let mut bodies = Vec::with_capacity(transaction.puts().len());
    for put in transaction.puts() {
        let body = match (encode(put.record()), mutant) {
            (Err(FormError::TooLarge), Some(Mutant::OversizedIsConflict)) => {
                return Err(CommitError::Conflict(put.key()));
            }
            (Ok(body), Some(Mutant::BodyBoundOneLess)) if body.len() >= MAX_BODY_LEN => {
                return Err(CommitError::Invalid);
            }
            (body, _) => body.map_err(|_| CommitError::Invalid)?,
        };
        bodies.push(body);
    }
    Ok(bodies)
}

/// Whether a fence on `task` with `token` passes against `state`.
fn fence_passes(
    state: &State,
    transaction: &Transaction,
    (task, token): (TaskId, tod_core::records::FencingToken),
    mutant: Option<Mutant>,
    now: u64,
) -> bool {
    let stored = state.token(task);
    let row = match state.get(&Key::Task(task)).map(Versioned::record) {
        Some(Record::Task(row)) => Some(row),
        _ => None,
    };
    match mutant {
        Some(Mutant::FencePassesAbsentTask) => stored.is_none() || token.passes(stored),
        Some(Mutant::FencePassesHigherToken) => {
            stored.is_some_and(|held| token.get() >= held.get())
        }
        Some(Mutant::FenceComparesLow32) => {
            stored.is_some_and(|held| token.get() & LOW_32 == held.get() & LOW_32)
        }
        Some(Mutant::FenceRefusesLapsedLease) => {
            let lapsed = row
                .and_then(|row| row.lease_expires_at)
                .is_some_and(|expiry| expiry.as_millis() <= now);
            token.passes(stored) && !lapsed
        }
        Some(Mutant::FenceRefusesSettledTask) => {
            let settled =
                row.is_some_and(|row| matches!(row.state, TaskState::Done | TaskState::Cancelled));
            token.passes(stored) && !settled
        }
        Some(Mutant::FenceSeesPutToken) => {
            let put = transaction
                .puts()
                .iter()
                .find_map(|put| match put.record() {
                    Record::Task(row) if row.id == task => Some(row.fencing_token),
                    _ => None,
                });
            token.passes(put.or(stored))
        }
        _ => token.passes(stored),
    }
}

/// The version and the body each put stores, in list order, or the transaction's first failure: its shape and
/// each put's body, then the guards in list order, then each put's expectation in list order.
fn judge(
    state: &State,
    transaction: &Transaction,
    mutant: Option<Mutant>,
    now: u64,
) -> Result<Vec<(u64, Vec<u8>)>, CommitError> {
    let bodies = shape(transaction, mutant);
    let mut guards = Vec::new();
    for guard in transaction.guards() {
        match guard {
            Guard::Check(key, expect) => {
                if !expect.holds(state.version(key)) {
                    guards.push(CommitError::Conflict(key.clone()));
                }
            }
            Guard::Fence(task, token) => {
                if !fence_passes(state, transaction, (*task, *token), mutant, now) {
                    guards.push(CommitError::Fenced(*task));
                }
            }
        }
    }
    let (mut versions, mut puts) = (Vec::new(), Vec::new());
    for put in transaction.puts() {
        let key = put.key();
        let held = state.get(&key);
        let next = match (put.expect().next(), mutant) {
            (None, Some(Mutant::LastVersionWraps)) => Some(0),
            (Some(_), Some(Mutant::AbsentStoresZero)) if held.is_none() => Some(0),
            (Some(_), Some(Mutant::EqualPutKeepsVersion))
                if held.is_some_and(|row| row.record() == put.record()) =>
            {
                held.map(Versioned::version)
            }
            (next, _) => next,
        };
        match next {
            Some(next) if put.expect().holds(state.version(&key)) => versions.push(next),
            _ => puts.push(CommitError::Conflict(key)),
        }
    }
    let shape = bodies.as_ref().err().cloned();
    let failures: Vec<CommitError> = match mutant {
        Some(Mutant::InvalidAfterGuards) => guards.into_iter().chain(shape).chain(puts).collect(),
        Some(Mutant::PutsJudgedBeforeGuards) => {
            shape.into_iter().chain(puts).chain(guards).collect()
        }
        _ => shape.into_iter().chain(guards).chain(puts).collect(),
    };
    let failure = match mutant {
        Some(Mutant::LastFailureReturned) => failures.into_iter().next_back(),
        _ => failures.into_iter().next(),
    };
    match (failure, bodies) {
        (None, Ok(bodies)) => Ok(versions.into_iter().zip(bodies).collect()),
        (Some(failure), _) => Err(failure),
        (None, Err(failure)) => Err(failure),
    }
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
            readings: 0,
            landed: 0,
            opened: false,
            state: State::default(),
        };
        let shared = Shared {
            clock,
            durability,
            mutant,
            inner: Mutex::new(inner),
            pending: Mutex::new(Vec::new()),
        };
        drop(shared.enter(false)?);
        Ok(Self::of(Arc::new(shared), Role::First))
    }

    fn of(shared: Arc<Shared>, role: Role) -> Self {
        let store = Self {
            shared,
            role,
            own: Own::default(),
        };
        let frozen = match (store.shared.mutant, role) {
            (Some(Mutant::IndexedReadsRefreshAtScan), _)
            | (Some(Mutant::HandleReadsAtItsMaking), Role::Further)
            | (Some(Mutant::StoppedReadsAtItsMaking), Role::Stopped) => store.snapshot(),
            _ => None,
        };
        *store.own.frozen.lock().expect("the handle's frozen state") = frozen;
        store
    }

    /// A further handle over this value's index and file.
    #[must_use]
    pub fn handle(&self) -> Self {
        Self::of(Arc::clone(&self.shared), Role::Further)
    }

    /// A handle over this value's index and file that answers every read and refuses every commit with
    /// `Unavailable`.
    #[must_use]
    pub fn stopped(&self) -> Self {
        Self::of(Arc::clone(&self.shared), Role::Stopped)
    }

    fn snapshot(&self) -> Option<Arc<State>> {
        let locked = self.shared.enter(false).ok()?;
        Some(Arc::new(locked.inner.state.clone()))
    }

    /// Under a mutant that gave this handle a frozen state, replaces it with the value's present state.
    fn refresh(&self) {
        let mut frozen = self.own.frozen.lock().expect("the handle's frozen state");
        if frozen.is_some() {
            *frozen = self.snapshot();
        }
    }

    /// `indexed` is true for the six indexed reads and false for `get` and `scan`.
    fn read<T>(&self, indexed: bool, answer: impl FnOnce(&State) -> T) -> Result<T, PortError> {
        let frozen = self
            .own
            .frozen
            .lock()
            .expect("the handle's frozen state")
            .clone();
        let scans_live = self.shared.mutant == Some(Mutant::IndexedReadsRefreshAtScan) && !indexed;
        if let Some(frozen) = frozen.filter(|_| !scans_live) {
            return Ok(answer(&frozen));
        }
        let locked = self
            .shared
            .enter(false)
            .map_err(|error| self.shared.failed_read(&error))?;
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
        drop(locked);
        self.refresh();
        true
    }

    /// Judges and applies `transaction` through a live handle's route, whatever this handle's role.
    pub(crate) fn commit_live(&self, transaction: &Transaction) -> Result<(), CommitError> {
        let mutant = self.shared.mutant;
        let early = if mutant == Some(Mutant::CommitJudgesOutsideTheLock) {
            let locked = self
                .shared
                .enter(false)
                .map_err(|_| CommitError::Unavailable)?;
            let inner = &*locked.inner;
            Some(judge(&inner.state, transaction, mutant, inner.mark))
        } else {
            None
        };
        let Ok(mut locked) = self.shared.enter(true) else {
            return Err(CommitError::Unavailable);
        };
        let inner = &mut *locked.inner;
        if inner.quarantined {
            return Err(CommitError::Unavailable);
        }
        let rewritten;
        let transaction = match mutant {
            Some(mutant) => {
                rewritten = broken::rewrite(mutant, &inner.state, transaction)?;
                &rewritten
            }
            None => transaction,
        };
        let stored = match early {
            Some(judged) => judged?,
            None => judge(&inner.state, transaction, mutant, inner.mark)?,
        };
        inner.write(
            transaction,
            &stored,
            &self.shared,
            self.role == Role::Further,
        )
    }

    /// What a stopped handle answers under a mutant of the stopped handle's rule.
    fn commit_stopped(&self, transaction: &Transaction) -> Result<(), CommitError> {
        match self.shared.mutant {
            Some(Mutant::StoppedJudgesFirst) => {
                let judged = self.shared.enter(false).ok().map(|locked| {
                    let inner = &*locked.inner;
                    judge(&inner.state, transaction, None, inner.mark).map(|_| ())
                });
                match judged {
                    Some(Err(failure)) => Err(failure),
                    _ => Err(CommitError::Unavailable),
                }
            }
            Some(Mutant::StoppedAppliesThenRefuses) => {
                let _ = self.commit_live(transaction);
                Err(CommitError::Unavailable)
            }
            Some(Mutant::StoppedGuardOnlyLands) if transaction.puts().is_empty() => self
                .commit_live(transaction)
                .map_err(|_| CommitError::Unavailable),
            Some(Mutant::StoppedRefusalAppliesAtNextCommit) => {
                let refused = puts_alone(transaction.puts());
                self.shared
                    .pending
                    .lock()
                    .expect("the pending puts")
                    .push(refused);
                Err(CommitError::Unavailable)
            }
            _ => Err(CommitError::Unavailable),
        }
    }

    /// The steps a mutant runs behind a live handle's commit.
    fn after_commit(
        &self,
        mutant: Mutant,
        transaction: &Transaction,
        result: &Result<(), CommitError>,
    ) {
        let alone = puts_alone;
        let puts = transaction.puts();
        let refused = matches!(
            result,
            Err(CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid)
        );
        let pending = || self.shared.pending.lock().expect("the pending puts");
        match (mutant, result) {
            (Mutant::ConflictOnCheckAppliesPuts, Err(CommitError::Conflict(key)))
                if puts.iter().all(|put| put.key() != *key) =>
            {
                let _ = self.commit_live(&alone(puts));
            }
            (Mutant::ConflictOnPutAppliesTheOthers, Err(CommitError::Conflict(key))) => {
                let others: Vec<Put> = puts
                    .iter()
                    .filter(|put| put.key() != *key)
                    .cloned()
                    .collect();
                if others.len() < puts.len() {
                    let _ = self.commit_live(&alone(&others));
                }
            }
            (Mutant::OverBoundAppliesPuts, Err(CommitError::Invalid))
                if transaction.len() > TRANSACTION_BOUND =>
            {
                for chunk in puts.chunks(TRANSACTION_BOUND) {
                    let _ = self.commit_live(&alone(chunk));
                }
            }
            (Mutant::InvalidPutAppliesTheOthers, Err(CommitError::Invalid)) => {
                let taken = |put: &&Put| encode(put.record()).is_ok();
                let others: Vec<Put> = puts.iter().filter(taken).cloned().collect();
                if others.len() < puts.len() {
                    let _ = self.commit_live(&alone(&others));
                }
            }
            (Mutant::RefusalAppliesAtNextCommit, _) if refused => pending().push(alone(puts)),
            (
                Mutant::RefusalAppliesAtNextCommit | Mutant::StoppedRefusalAppliesAtNextCommit,
                Ok(()),
            ) => {
                let waiting = std::mem::take(&mut *pending());
                for transaction in waiting {
                    let _ = self.commit_live(&transaction);
                }
            }
            (Mutant::FailedPutKeepsEarlierPuts, Err(CommitError::Conflict(key))) => {
                if let Some(at) = puts.iter().position(|put| put.key() == *key) {
                    let _ = self.commit_live(&alone(&puts[..at]));
                }
            }
            (Mutant::FencedAppliesPuts, Err(CommitError::Fenced(_))) => {
                let _ = self.commit_live(&alone(puts));
            }
            (Mutant::InvalidAppliesFirstPut, Err(CommitError::Invalid)) => {
                let _ = self.commit_live(&alone(&puts[..puts.len().min(1)]));
            }
            (
                Mutant::RefusedCommitIndexesItsPuts,
                Err(CommitError::Conflict(_) | CommitError::Fenced(_) | CommitError::Invalid),
            ) => {
                if let Ok(mut locked) = self.shared.enter(true) {
                    for put in puts {
                        locked.inner.state.index_only(put.record(), Some(mutant));
                    }
                }
            }
            _ => {}
        }
        self.refresh();
    }
}

/// A transaction of `puts` with no guard.
fn puts_alone(puts: &[Put]) -> Transaction {
    puts.iter().fold(Transaction::new(), |transaction, put| {
        transaction.put(put.record().clone(), put.expect())
    })
}

impl RecordStore for LogStore {
    /// The frame holds a row's version as eight bytes, so every `u64` version is stored.
    fn max_version(&self) -> u64 {
        match self.shared.mutant {
            Some(Mutant::MaxVersionUnderstated) => u64::MAX - 1,
            Some(Mutant::MaxVersionZero) => 0,
            _ => u64::MAX,
        }
    }

    /// The highest of the host clock's reading, this value's earlier readings and the mark of every frame in
    /// the file. The host clock is read before the locks are taken.
    fn now(&self) -> Result<Timestamp, PortError> {
        let reading = (self.shared.clock)().as_millis();
        let mutant = self.shared.mutant;
        if mutant == Some(Mutant::NowIsHostClock) {
            return Ok(Timestamp::from_millis(reading));
        }
        let mut locked = self
            .shared
            .enter(false)
            .map_err(|error| self.shared.failed_read(&error))?;
        let inner = &mut *locked.inner;
        let lags = matches!(
            (mutant, self.role),
            (Some(Mutant::OtherHandleNowLags), Role::Further)
                | (Some(Mutant::StoppedNowLags), Role::Stopped)
        );
        if lags {
            let below = inner.mark.max(reading).saturating_sub(1);
            return Ok(Timestamp::from_millis(below));
        }
        inner.mark = inner.mark.max(reading);
        inner.readings += 1;
        let back = mutant == Some(Mutant::NowStepsBackEveryFifth) && inner.readings % 5 == 0;
        Ok(Timestamp::from_millis(
            inner.mark - u64::from(back && inner.mark > 0),
        ))
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let mutant = self.shared.mutant;
        self.read(false, |state| match mutant {
            Some(mutant) => broken::get(mutant, &self.own, state, key),
            None => state.get(key).cloned(),
        })
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        let mutant = self.shared.mutant;
        let whole = |state: &State| -> Vec<Versioned> { state.scan(kind).cloned().collect() };
        let mut rows = self.read(false, |state| match mutant {
            Some(mutant) => broken::scan(mutant, state, kind),
            None => whole(state),
        })?;
        if mutant == Some(Mutant::ScanReadsTwoStates) {
            rows.truncate(rows.len() / 2);
            let last = rows.last().map(|row| row.record().key());
            let later = self.read(false, whole)?;
            let behind =
                |row: &Versioned| last.as_ref().is_none_or(|last| row.record().key() > *last);
            rows.extend(later.into_iter().filter(behind));
        }
        if mutant == Some(Mutant::IndexedReadsRefreshAtScan) {
            self.refresh();
        }
        Ok(rows)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        let mutant = self.shared.mutant;
        self.read(true, |state| match mutant {
            Some(mutant) => broken::event_by_delivery(mutant, state, delivery),
            None => state.event_by_delivery(delivery),
        })
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let mutant = self.shared.mutant;
        let summary = self.read(true, |state| match mutant {
            Some(mutant) => broken::summary(mutant, state, source),
            None => state.pending_event_summary(source),
        })?;
        let refused = damage("a source's pending events give no summary");
        summary.ok_or_else(|| self.shared.failed_read(&refused))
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
        let mutant = self.shared.mutant;
        self.read(true, |state| match mutant {
            Some(mutant) => broken::records_with(mutant, state, entry, after, limit),
            None => state.records_with(entry, after, limit),
        })
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let Some(mutant) = self.shared.mutant else {
            return self.read(true, |state| {
                state.records_due(index, through, after, limit)
            });
        };
        let mark = self
            .shared
            .enter(false)
            .map_err(|error| self.shared.failed_read(&error))?
            .inner
            .mark;
        self.read(true, |state| {
            broken::records_due(mutant, state, (index, through, mark), after, limit)
        })
    }

    /// A stopped handle and a quarantined value answer `Unavailable` before the transaction is judged.
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        if self.role == Role::Stopped {
            return self.commit_stopped(&transaction);
        }
        let result = self.commit_live(&transaction);
        if let Some(mutant) = self.shared.mutant {
            self.after_commit(mutant, &transaction, &result);
        }
        result
    }
}
