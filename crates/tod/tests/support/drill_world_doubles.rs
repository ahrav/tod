use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::port_error::PortError;
use tod_core::ports::intake::Intake;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, IndexEntry, PageLimit, PendingSummary, Put, Record,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, EventId, EventStatus, Key,
    Note, Position, ScopeId, SourceId, TaskId, TaskState, Timestamp, WaitState,
};

use super::START;
use crate::serve::setup;

/// One fault of a record store. `Faulted` hands every other call to the store it wraps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    /// The first read of a note's key that holds no row answers a note.
    NoteShown,
    /// A read of a cancelled wait answers it as timed out.
    WaitMisread,
    /// A put of a cancelled task stores the task as running.
    TaskKept,
    /// A commit of one handled event alone returns the event's cancelled task to pending.
    TaskWoken,
    /// `EventKept` stores each handled event as pending when the same transaction puts both the event and a
    /// wait.
    EventKept,
    /// `EventUnbound` clears `event.task` when the transaction's sole put is a handled event.
    EventUnbound,
    CursorRewritten {
        at_first_listing: bool,
    },
    /// `TaskMarked` sets `woken` on the event's cancelled task when the transaction's sole put is a handled
    /// event.
    TaskMarked,
    /// `BindingDropped` omits each event put from a transaction that puts a new task.
    BindingDropped,
    /// `SinkCut` replaces the sink with a directory at the first commit that puts a note or a cancelled task.
    SinkCut,
    /// `ScopeMoved` stores each event that a transaction puts with the cursor, and that cursor, under
    /// `ScopeId::STORE`.
    ScopeMoved,
    /// `NoteTwice` follows each commit that puts a note with a second put of the same note.
    NoteTwice,
}

pub(super) struct Faulted {
    pub(super) real: Arc<dyn RecordStore>,
    pub(super) fault: Option<Fault>,
    pub(super) shown: AtomicBool,
    pub(super) sink: PathBuf,
}

impl Faulted {
    fn stored(&self, record: &Record, puts: &[Put]) -> Record {
        let beside = |kind: RecordKind| puts.iter().any(|put| put.record().kind() == kind);
        let beside_wait = beside(RecordKind::Wait);
        match (self.fault, record.clone()) {
            (Some(Fault::ScopeMoved), Record::Event(mut event))
                if beside(RecordKind::SourceCursor) =>
            {
                event.scope = ScopeId::STORE;
                Record::Event(event)
            }
            (Some(Fault::ScopeMoved), Record::SourceCursor(mut cursor))
                if beside(RecordKind::Event) =>
            {
                cursor.scope = ScopeId::STORE;
                Record::SourceCursor(cursor)
            }
            (Some(Fault::TaskKept), Record::Task(mut task))
                if task.state == TaskState::Cancelled =>
            {
                task.state = TaskState::Running;
                Record::Task(task)
            }
            (Some(Fault::EventKept), Record::Event(mut event))
                if event.status == EventStatus::Handled && beside_wait =>
            {
                event.status = EventStatus::Pending;
                Record::Event(event)
            }
            (Some(Fault::EventUnbound), Record::Event(mut event))
                if event.status == EventStatus::Handled && puts.len() == 1 =>
            {
                event.task = None;
                Record::Event(event)
            }
            (_, record) => record,
        }
    }

    fn woken(&self, transaction: &Transaction) -> Option<Transaction> {
        let [put] = transaction.puts() else {
            return None;
        };
        let Record::Event(event) = put.record() else {
            return None;
        };
        let row = self.real.get(&Key::Task(event.task?)).ok()??;
        let version = row.version();
        let Record::Task(mut task) = row.into_record() else {
            return None;
        };
        let woken = event.status == EventStatus::Handled && task.state == TaskState::Cancelled;
        match self.fault? {
            Fault::TaskWoken => task.state = TaskState::Pending,
            Fault::TaskMarked => task.woken = true,
            _ => return None,
        }
        woken.then(|| Transaction::new().put(Record::Task(task), Expect::Version(version)))
    }

    fn cut(&self, transaction: &Transaction) {
        let cuts = |put: &Put| match put.record() {
            Record::Note(_) => true,
            Record::Task(task) => task.state == TaskState::Cancelled,
            _ => false,
        };
        let cut = self.fault == Some(Fault::SinkCut) && transaction.puts().iter().any(cuts);
        if cut && !self.shown.swap(true, Ordering::SeqCst) {
            let aside = self.sink.with_extension("aside");
            fs::rename(&self.sink, aside).expect("the sink moves aside");
            fs::create_dir(&self.sink).expect("a directory under the sink's name");
        }
    }
}

impl RecordStore for Faulted {
    fn max_version(&self) -> u64 {
        self.real.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.real.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let found = self.real.get(key)?;
        Ok(match (self.fault, key, found) {
            (Some(Fault::NoteShown), Key::Note(id), None)
                if !self.shown.swap(true, Ordering::SeqCst) =>
            {
                let store = CompartmentId::of(ScopeId::STORE);
                let note = Note::new(*id, ContentHash::of(&[]), ScopeId::STORE, store, START);
                Some(Versioned::new(Record::Note(note), 1))
            }
            (Some(Fault::WaitMisread), _, Some(row)) => {
                let version = row.version();
                let record = match row.into_record() {
                    Record::Wait(mut wait) if wait.state == WaitState::Cancelled => {
                        wait.state = WaitState::TimedOut;
                        Record::Wait(wait)
                    }
                    record => record,
                };
                Some(Versioned::new(record, version))
            }
            (_, _, found) => found,
        })
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.real.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.real.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.real.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.real
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.real.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let listed = matches!(entry, IndexEntry::Source);
        if let (Some(Fault::CursorRewritten { at_first_listing }), true) = (self.fault, listed)
            && self.shown.swap(true, Ordering::SeqCst) != at_first_listing
        {
            let row = self.real.get(&Key::SourceCursor(setup::source()))?;
            let row = row.expect("the source's cursor");
            let again = Expect::Version(row.version());
            let again = Transaction::new().put(row.into_record(), again);
            self.real.commit(again).expect("the cursor is put again");
        }
        self.real.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.real.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.cut(&transaction);
        let new_task = |put: &Put| {
            put.record().kind() == RecordKind::Task && matches!(put.expect(), Expect::Absent)
        };
        let unbound =
            self.fault == Some(Fault::BindingDropped) && transaction.puts().iter().any(new_task);
        let mut stored = Transaction::new();
        for guard in transaction.guards() {
            stored = match guard.clone() {
                Guard::Check(key, expect) => stored.check(key, expect),
                Guard::Fence(task, token) => stored.fence(task, token),
            };
        }
        for put in transaction.puts() {
            if unbound && put.record().kind() == RecordKind::Event {
                continue;
            }
            let record = self.stored(put.record(), transaction.puts());
            stored = stored.put(record, put.expect());
        }
        let woken = self.woken(&transaction);
        self.real.commit(stored)?;
        for put in transaction.puts() {
            if let (Some(Fault::NoteTwice), Record::Note(note)) = (self.fault, put.record()) {
                let row = self.real.get(&Key::Note(note.id)).expect("a read");
                let again = Expect::Version(row.expect("the note's row").version());
                let again = Transaction::new().put(put.record().clone(), again);
                self.real.commit(again).expect("the note is put again");
            }
        }
        woken.map_or(Ok(()), |woken| self.real.commit(woken))
    }
}

pub(super) struct Unreadable(pub(super) Arc<dyn Intake>);

impl Intake for Unreadable {
    fn read(
        &self,
        source: &SourceId,
        after: Position,
        max: usize,
    ) -> Result<tod_core::ports::intake::Batch, PortError> {
        let batch = self.0.read(source, after, max)?;
        let refused = DeliveryKey::new("completion").expect("a key");
        if batch.arrivals().iter().any(|held| *held.key() == refused) {
            let kind = tod_core::port_error::PortErrorKind::Unavailable;
            return Err(PortError::new(kind, "the case's source"));
        }
        Ok(batch)
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.0.ack(source, through)
    }

    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.0.last(source)
    }
}
