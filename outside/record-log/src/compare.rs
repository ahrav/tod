//! Drives the log adapter and the port's in-memory adapter with one call sequence and compares each answer.

use std::fs;
use std::path::Path;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, InMemoryRecordStore, PendingSummary, RecordStore, Versioned,
};
use tod_core::records::Timestamp;

use crate::clock::fixed_clock;
use crate::mutant::Mutant;
use crate::sequence::{self, AT, Call, Handle, Rng};
use crate::{Durability, LogStore};

/// What a call answered. A failed read keeps its kind alone: the detail is each adapter's own text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Time(Result<Timestamp, PortErrorKind>),
    Bound(u64),
    Row(Result<Option<Box<Versioned>>, PortErrorKind>),
    Rows(Result<Vec<Versioned>, PortErrorKind>),
    Summary(Result<PendingSummary, PortErrorKind>),
    Commit(Result<(), CommitError>),
}

pub fn answer(store: &dyn RecordStore, call: &Call) -> Answer {
    let kind = |error: PortError| error.kind();
    let boxed = |row: Option<Versioned>| row.map(Box::new);
    match call {
        Call::Now | Call::Reopen => Answer::Time(store.now().map_err(kind)),
        Call::MaxVersion => Answer::Bound(store.max_version()),
        Call::Get(key) => Answer::Row(store.get(key).map(boxed).map_err(kind)),
        Call::Scan(of) => Answer::Rows(store.scan(*of).map_err(kind)),
        Call::EventByDelivery(delivery) => {
            Answer::Row(store.event_by_delivery(delivery).map(boxed).map_err(kind))
        }
        Call::Summary(source) => Answer::Summary(store.pending_event_summary(source).map_err(kind)),
        Call::PendingByCorrelation(correlation, after, limit) => Answer::Rows(
            store
                .pending_events_by_correlation(*correlation, *after, *limit)
                .map_err(kind),
        ),
        Call::OpenWaits(task, after, limit) => Answer::Rows(
            store
                .open_waits_of_task(*task, *after, *limit)
                .map_err(kind),
        ),
        Call::With(entry, after, limit) => Answer::Rows(
            store
                .records_with(entry, after.as_ref(), *limit)
                .map_err(kind),
        ),
        Call::Due(index, through, after, limit) => Answer::Rows(
            store
                .records_due(*index, *through, after.as_ref(), *limit)
                .map_err(kind),
        ),
        Call::Commit(transaction) => Answer::Commit(store.commit(transaction.clone())),
    }
}

/// The three handles of one store that a sequence drives.
pub struct Handles {
    first: Box<dyn RecordStore>,
    other: Box<dyn RecordStore>,
    stopped: Box<dyn RecordStore>,
}

impl Handles {
    #[must_use]
    pub fn new(
        first: Box<dyn RecordStore>,
        other: Box<dyn RecordStore>,
        stopped: Box<dyn RecordStore>,
    ) -> Self {
        Self {
            first,
            other,
            stopped,
        }
    }

    #[must_use]
    pub fn pick(&self, handle: Handle) -> &dyn RecordStore {
        match handle {
            Handle::First => self.first.as_ref(),
            Handle::Other => self.other.as_ref(),
            Handle::Stopped => self.stopped.as_ref(),
        }
    }
}

/// A new in-memory store at the clock reading `AT`, a worker of it, and a worker killed before its first commit.
#[must_use]
pub fn in_memory() -> Handles {
    let store = InMemoryRecordStore::new();
    store.set(AT);
    let (other, stopped) = (store.worker(), store.worker());
    stopped.kill_after(0);
    Handles {
        first: Box::new(store),
        other: Box::new(other),
        stopped: Box::new(stopped),
    }
}

/// The log at `path` opened as `mutant`. With `opens` the second and the stopped handle are further opens of
/// the file; without, they are handles of the first value.
#[must_use]
pub fn log(path: &Path, mutant: Option<Mutant>, opens: bool, durability: Durability) -> Handles {
    let open = || {
        match mutant {
            Some(mutant) => LogStore::open_broken(path, fixed_clock(AT), durability, mutant),
            None => LogStore::open(path, fixed_clock(AT), durability),
        }
        .expect("the log")
    };
    let first = open();
    let (other, stopped) = if opens {
        (open(), open().stopped())
    } else {
        (first.handle(), first.stopped())
    };
    Handles {
        first: Box::new(first),
        other: Box::new(other),
        stopped: Box::new(stopped),
    }
}

/// Counts of the calls driven, by what the in-memory adapter answered.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub sequences: u64,
    pub commits_landed: u64,
    pub conflicts: u64,
    pub fenced: u64,
    pub invalid: u64,
    pub unavailable: u64,
    pub gets: u64,
    pub gets_found: u64,
    pub scans: u64,
    pub indexed: u64,
    pub pages_with_rows: u64,
    pub clock_and_bound: u64,
    pub reopens: u64,
}

impl Tally {
    fn count(&mut self, call: &Call, answer: &Answer) {
        match (call, answer) {
            (Call::Reopen, _) => self.reopens += 1,
            (_, Answer::Commit(Ok(()))) => self.commits_landed += 1,
            (_, Answer::Commit(Err(CommitError::Conflict(_)))) => self.conflicts += 1,
            (_, Answer::Commit(Err(CommitError::Fenced(_)))) => self.fenced += 1,
            (_, Answer::Commit(Err(CommitError::Invalid))) => self.invalid += 1,
            (_, Answer::Commit(Err(_))) => self.unavailable += 1,
            (Call::Get(_), Answer::Row(row)) => {
                self.gets += 1;
                self.gets_found += u64::from(matches!(row, Ok(Some(_))));
            }
            (Call::Scan(_), _) => self.scans += 1,
            (_, Answer::Time(_) | Answer::Bound(_)) => self.clock_and_bound += 1,
            (_, answer) => {
                self.indexed += 1;
                let rows = match answer {
                    Answer::Rows(Ok(rows)) => !rows.is_empty(),
                    Answer::Row(Ok(row)) => row.is_some(),
                    Answer::Summary(Ok(summary)) => summary.count() > 0,
                    _ => false,
                };
                self.pages_with_rows += u64::from(rows);
            }
        }
    }

    pub fn add(&mut self, other: &Self) {
        let pairs = [
            (&mut self.sequences, other.sequences),
            (&mut self.commits_landed, other.commits_landed),
            (&mut self.conflicts, other.conflicts),
            (&mut self.fenced, other.fenced),
            (&mut self.invalid, other.invalid),
            (&mut self.unavailable, other.unavailable),
            (&mut self.gets, other.gets),
            (&mut self.gets_found, other.gets_found),
            (&mut self.scans, other.scans),
            (&mut self.indexed, other.indexed),
            (&mut self.pages_with_rows, other.pages_with_rows),
            (&mut self.clock_and_bound, other.clock_and_bound),
            (&mut self.reopens, other.reopens),
        ];
        for (sum, part) in pairs {
            *sum += part;
        }
    }
}

/// The first call of a sequence whose answers differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub sequence: u64,
    pub at: usize,
    pub handle: Handle,
    pub call: String,
    pub log: String,
    pub memory: String,
}

/// The draws of sequence `number` under `seed`.
#[must_use]
pub fn rng_of(seed: u64, number: u64) -> Rng {
    let mut mixer = Rng::new(seed);
    Rng::new(mixer.draw() ^ number.wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

/// Drives `calls` calls of sequence `number` through the handles `open` gives and a new in-memory store, and
/// returns the first call whose answers differ. `open` is called at the start and at each reopen, behind the
/// drop of the handles it gave before. With `bound` false the answers of `max_version` are left uncompared,
/// for an adapter whose layout holds another range than the in-memory adapter's.
pub fn run_over(
    (seed, number, calls): (u64, u64, usize),
    bound: bool,
    open: &mut dyn FnMut() -> Handles,
    tally: &mut Tally,
) -> Option<Difference> {
    let mut rng = rng_of(seed, number);
    let memory = in_memory();
    let mut subject = Some(open());
    tally.sequences += 1;
    for at in 0..calls {
        let (handle, call) = sequence::call(&mut rng, memory.pick(Handle::First));
        if matches!(call, Call::Reopen) {
            drop(subject.take());
            subject = Some(open());
        }
        let store = subject.as_ref().expect("the open handles").pick(handle);
        let (left, right) = (answer(store, &call), answer(memory.pick(handle), &call));
        tally.count(&call, &right);
        if left != right && (bound || !matches!(call, Call::MaxVersion)) {
            return Some(Difference {
                sequence: number,
                at,
                handle,
                call: format!("{call:?}"),
                log: format!("{left:?}"),
                memory: format!("{right:?}"),
            });
        }
    }
    None
}

/// `run_over` with a new log at `path` opened as `mutant`. An odd sequence takes further opens of the file as
/// its second and stopped handle.
pub fn run(
    sequence: (u64, u64, usize),
    path: &Path,
    mutant: Option<Mutant>,
    durability: Durability,
    tally: &mut Tally,
) -> Option<Difference> {
    let _ = fs::remove_file(path);
    drop(LogStore::create(path, fixed_clock(AT), durability).expect("a new log"));
    let opens = sequence.1 % 2 == 1;
    run_over(
        sequence,
        true,
        &mut || log(path, mutant, opens, durability),
        tally,
    )
}
