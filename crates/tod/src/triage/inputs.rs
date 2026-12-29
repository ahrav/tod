use std::fs::File;
use std::io::{self, ErrorKind, Read as _};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tod_core::message::is_owner_bound;
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::failure_bundles::{MAX_BUILD_LEN, MAX_INVARIANT_LEN, finding};
use tod_core::ports::record_store::{
    IndexEntry, PageLimit, Record, RecordKind, RecordStore, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryKey, Event, EventId, EventStatus, Key,
    Operation, OperationId, OperationState, Serves, SubjectId, Task, TaskId, Wait, WaitState,
};

use super::envelope::{Typed, decode};
use super::judgment::{Delivery, Observed, Replay, own_ids};
use super::projects::{MOST, NAME_MAX, Projects, scopes, tabled};
use super::replay::{RESULT_LINE_MAX, exit};

pub const ENVELOPE_MAX: u64 = 1_048_576;
pub const JUDGMENT_BYTES_MAX: u64 = 32_768;

const TWO: PageLimit = PageLimit::new(2).expect("2 lies inside the page bound");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivered {
    pub delivery: Delivery,
    /// `None` represents an empty delivery.
    pub bundle: Option<Bundle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    pub finding: SubjectId,
    pub observed: Observed,
}

impl Bundle {
    pub(super) fn is_derived(&self) -> bool {
        let observed = &self.observed;
        finding(&observed.build, observed.seed, &observed.invariant) == Ok(self.finding)
    }
}

pub type Inputs = Option<Delivered>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Exited(Replay),
    /// `Untyped` carries `wait.correlation_id` when `answers` matches zero or multiple events for a `Completed` wait,
    /// or when the unique match yields `None` for `exit`.
    Untyped(CorrelationId),
}

/// When `intended` is `None`, `Triage::resend` returns `(State::Over, Move::Exit)` for an `Intended` row. When
/// `replay` is `None`, `Standing::at` returns `None` for a single `Completed` wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub delivered: Inputs,
    pub(super) intended: Option<(OperationId, Vec<u8>)>,
    pub(super) replay: Option<Outcome>,
    pub(super) projects: Projects,
}

impl Snapshot {
    #[must_use]
    pub fn intended(&self) -> Option<&(OperationId, Vec<u8>)> {
        self.intended.as_ref()
    }

    #[must_use]
    pub fn replay(&self) -> Option<&Outcome> {
        self.replay.as_ref()
    }
}

impl From<Inputs> for Snapshot {
    fn from(delivered: Inputs) -> Self {
        Self {
            delivered,
            intended: None,
            replay: None,
            projects: Projects::new(),
        }
    }
}

/// The judgment contains at most `JUDGMENT_BYTES_MAX` bytes; the build, invariant, and delivery key together contain at
/// most `TEXTS_MAX` bytes. The assertion charges 4 JSON bytes for each judgment byte and 6 for each text byte. It adds
/// `PROJECTS_BYTES_MAX` for up to `MOST` pairs of a scope id and a name, plus 1,024 bytes.
pub const INPUTS_MAX: u64 = 164_368;
const TEXTS_MAX: usize = MAX_BUILD_LEN + MAX_INVARIANT_LEN + DeliveryKey::MAX_LEN;
const SCOPE_ID_BYTES_MAX: usize = "[]".len() + 16 * "255,".len();
const PAIR_MARKS: usize = r#"[,""],"#.len();
const PROJECTS_BYTES_MAX: usize = MOST * (6 * NAME_MAX + SCOPE_ID_BYTES_MAX + PAIR_MARKS);
const SNAPSHOT_BYTES_MAX: u64 =
    4 * JUDGMENT_BYTES_MAX + (6 * TEXTS_MAX + PROJECTS_BYTES_MAX) as u64 + 1_024;
const _: () = assert!(SNAPSHOT_BYTES_MAX <= INPUTS_MAX);

type Handed = (
    Option<(DeliveryKey, EventId, ContentHash, Option<Bundle>)>,
    Option<(OperationId, Vec<u8>)>,
    Option<(CorrelationId, Option<(EventId, u8)>)>,
    Projects,
);

impl Snapshot {
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        let delivered = self.delivered.map(|Delivered { delivery, bundle }| {
            (delivery.key, delivery.event, delivery.payload, bundle)
        });
        let replay = self.replay.map(|outcome| match outcome {
            Outcome::Exited(Replay { job, event, exit }) => (job, Some((event, exit))),
            Outcome::Untyped(job) => (job, None),
        });
        let handed: Handed = (delivered, self.intended, replay, self.projects);
        serde_json::to_vec(&handed).expect("each part of the inputs has a JSON form")
    }

    pub fn read(file: &Path) -> io::Result<Self> {
        let mut bytes = Vec::new();
        let mut file = File::open(file)?.take(INPUTS_MAX + 1);
        file.read_to_end(&mut bytes)?;
        if bytes.len() as u64 > INPUTS_MAX {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let handed: Result<Handed, _> = serde_json::from_slice(&bytes);
        let (delivered, intended, replay, projects) = handed.map_err(|_| ErrorKind::InvalidData)?;
        if !tabled(&projects) {
            return Err(ErrorKind::InvalidData.into());
        }
        let delivered = delivered.map(|(key, event, payload, bundle)| Delivered {
            delivery: Delivery {
                key,
                event,
                payload,
            },
            bundle,
        });
        let replay = replay.map(|(job, exited)| match exited {
            Some((event, exit)) => Outcome::Exited(Replay { job, event, exit }),
            None => Outcome::Untyped(job),
        });
        Ok(Self {
            delivered,
            intended,
            replay,
            projects,
        })
    }
}

type Read = Result<Inputs, PortError>;

pub(super) fn snapshot(
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    task: TaskId,
) -> Result<Snapshot, PortError> {
    let task = records.get(&Key::Task(task))?.map(Versioned::into_record);
    let Some(Record::Task(task)) = task else {
        return Ok(None.into());
    };
    Ok(Snapshot {
        delivered: arrived(records, blobs, &task)?,
        intended: intended(records, blobs, &task)?,
        replay: replayed(records, blobs, &task)?,
        projects: scopes(records, task.compartment)?,
    })
}

fn intended(
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    task: &Task,
) -> Result<Option<(OperationId, Vec<u8>)>, PortError> {
    let rows = records.records_with(&IndexEntry::OperationTask(task.id), None, TWO)?;
    let stored = rows.iter().find_map(|row| match row.record() {
        Record::Operation(row) if row.state == OperationState::Intended => Some(row),
        _ => None,
    });
    stored.map_or(Ok(None), |row| judgment(blobs, task, row))
}

fn judgment(
    blobs: &dyn BlobStore,
    task: &Task,
    row: &Operation,
) -> Result<Option<(OperationId, Vec<u8>)>, PortError> {
    if is_owner_bound(&row.destination)
        || !own_ids(task, &row.destination).contains(&row.id)
        || !owns(task, Some(row.task), row.compartment)
    {
        return Ok(None);
    }
    let payload = blobs.get_within(task.compartment, &row.payload_hash, JUDGMENT_BYTES_MAX)?;
    Ok(match payload {
        BoundedBlob::Within(payload) => Some((row.id, payload)),
        _ => None,
    })
}

fn replayed(
    records: &dyn RecordStore,
    blobs: &dyn BlobStore,
    task: &Task,
) -> Result<Option<Outcome>, PortError> {
    let rows = records.records_with(&IndexEntry::WaitTask(task.id), None, TWO)?;
    let completed = rows.iter().find_map(|row| match row.record() {
        Record::Wait(wait) if wait.state == WaitState::Completed => Some(wait),
        _ => None,
    });
    let Some(wait) = completed else {
        return Ok(None);
    };
    let job = wait.correlation_id;
    let events = records.scan(RecordKind::Event)?;
    let mut answers = events.iter().filter_map(|row| match row.record() {
        Record::Event(event) if answers(task, wait, event) => Some(event),
        _ => None,
    });
    let (Some(event), None) = (answers.next(), answers.next()) else {
        return Ok(Some(Outcome::Untyped(job)));
    };
    let line = blobs.get_within(task.compartment, &event.payload_hash, RESULT_LINE_MAX)?;
    let exit = match line {
        BoundedBlob::Within(line) => exit(&line),
        _ => None,
    };
    Ok(Some(exit.map_or(Outcome::Untyped(job), |exit| {
        let event = event.id;
        Outcome::Exited(Replay { job, event, exit })
    })))
}

fn answers(task: &Task, wait: &Wait, event: &Event) -> bool {
    event.correlation_id == Some(wait.correlation_id)
        && event.status == EventStatus::Handled
        && owns(task, event.task, event.compartment)
}

/// `arrived` propagates store errors. It reads the payload only when the pending-event lookup yields a single
/// event whose `task` and `compartment` match the task record.
fn arrived(records: &dyn RecordStore, blobs: &dyn BlobStore, task: &Task) -> Read {
    let pending = records.records_with(&IndexEntry::PendingEventTask(task.id), None, TWO)?;
    match pending.first().map(Versioned::record) {
        Some(Record::Event(event)) if pending.len() == 1 => typed(blobs, task, event),
        _ => Ok(None),
    }
}

#[cfg(test)]
fn delivered(records: &dyn RecordStore, blobs: &dyn BlobStore, task: TaskId) -> Read {
    snapshot(records, blobs, task).map(|read| read.delivered)
}

fn typed(blobs: &dyn BlobStore, task: &Task, event: &Event) -> Read {
    if !owns(task, event.task, event.compartment) {
        return Ok(None);
    }
    let payload = blobs.get_within(task.compartment, &event.payload_hash, ENVELOPE_MAX)?;
    let BoundedBlob::Within(payload) = payload else {
        return Ok(None);
    };
    let bundle = match (decode(&payload), task.serves) {
        (Typed::Empty, Serves::Goal) => None,
        (
            Typed::Bundle {
                build,
                seed,
                invariant,
                ..
            },
            Serves::Finding(served),
        ) if finding(&build, seed, &invariant) == Ok(served) => Some(Bundle {
            finding: served,
            observed: Observed {
                build,
                seed,
                invariant,
            },
        }),
        _ => return Ok(None),
    };
    let delivery = Delivery {
        key: event.delivery_id.key().clone(),
        event: event.id,
        payload: event.payload_hash,
    };
    Ok(Some(Delivered { delivery, bundle }))
}

fn owns(task: &Task, holder: Option<TaskId>, compartment: CompartmentId) -> bool {
    holder == Some(task.id) && compartment == task.compartment
}

#[cfg(test)]
mod tests {
    use tod_core::port_error::PortError;
    use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore};
    use tod_core::ports::failure_bundles::finding;
    use tod_core::ports::record_store::{
        Expect, InMemoryRecordStore, Record, RecordStore, Transaction,
    };
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryId, DeliveryKey, Event, EventId, EventKind, ScopeId,
        Serves, SourceId, Task, TaskId, Timestamp,
    };

    use super::{Bundle, Delivered, Delivery, ENVELOPE_MAX, Observed, delivered, typed};

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::record_store::{
        CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, Versioned,
    };
    use tod_core::records::{CorrelationId, Key};

    use super::{Outcome, intended, judgment, replayed, snapshot};
    use crate::peer::{Course, Event as Woken, Move};
    use crate::triage::course::Triage;
    use crate::triage::judgment::{Replay, operation_id, report, verdict};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use tod_core::message::OWNER;
    use tod_core::records::{Alias, AliasSet, Authority, Budget, Cost, Scope, SourceCursor};
    use tod_core::records::{
        CancelRule, DestinationId, EffectKind, EventStatus, Operation, OperationId, OperationState,
        Trigger, Wait, WaitState,
    };
    use tod_core::run::RunRequest;
    use tod_core::verbs::WakeContext;

    const AT: Timestamp = Timestamp::from_millis(5);
    const BUNDLE: &str =
        r#"{"v":1,"feed":"dst","body":{"build":"b","seed":7,"invariant":"i","artifacts":["a"]}}"#;
    const EMPTY: &str = r#"{"v":1,"feed":"dst","body":null}"#;

    fn scope(draw: u128) -> ScopeId {
        ScopeId::mint(AT, draw).unwrap()
    }

    fn task(serves: Serves) -> Task {
        let id = TaskId::mint(AT, 7).unwrap();
        Task::new(id, serves, scope(1), CompartmentId::of(scope(1)), AT)
    }

    fn found() -> Serves {
        Serves::Finding(finding("b", 7, "i").unwrap())
    }

    struct Bounded<'a>(Option<&'a InMemoryBlobStore>);

    impl BlobStore for Bounded<'_> {
        fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
            panic!("a read puts a blob")
        }

        fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
            panic!("a blob is read with no bound")
        }

        fn get_within(
            &self,
            home: CompartmentId,
            hash: &ContentHash,
            bound: u64,
        ) -> Result<BoundedBlob, PortError> {
            let blobs = self.0.expect("no blob is read");
            blobs.get_within(home, hash, bound)
        }
    }

    struct Stores {
        records: InMemoryRecordStore,
        blobs: InMemoryBlobStore,
        task: Task,
    }

    impl Stores {
        fn new(serves: Serves) -> Self {
            let records = InMemoryRecordStore::new();
            let task = task(serves);
            let row = Transaction::new().put(Record::Task(task.clone()), Expect::Absent);
            records.commit(row).unwrap();
            let blobs = InMemoryBlobStore::new();
            Self {
                records,
                blobs,
                task,
            }
        }

        fn event(&self, draw: u128, payload: &[u8]) -> Event {
            let source = SourceId::new("triage").unwrap();
            let key = DeliveryKey::new(&format!("key-{draw}")).unwrap();
            let home = self.task.compartment;
            let mut event = Event::new(
                EventId::mint(AT, draw).unwrap(),
                DeliveryId::new(source, key),
                EventKind::new("feed.dst").unwrap(),
                self.blobs.put(home, payload).unwrap(),
                self.task.scope,
                home,
                AT,
            );
            event.task = Some(self.task.id);
            event
        }

        fn pend(&self, event: Event) {
            let row = Transaction::new().put(Record::Event(event), Expect::Absent);
            self.records.commit(row).unwrap();
        }

        #[track_caller]
        fn reads(&self, expected: Option<Delivered>) {
            let records = self.records.worker();
            let read = delivered(&records, &self.blobs, self.task.id);
            assert_eq!(read, Ok(expected));
            assert_eq!(records.commits(), 0);
        }
    }

    fn delivery(event: &Event) -> Delivery {
        Delivery {
            key: event.delivery_id.key().clone(),
            event: event.id,
            payload: event.payload_hash,
        }
    }

    #[test]
    fn a_bundle_is_read_for_the_task_of_its_finding() {
        let stores = Stores::new(found());
        let event = stores.event(1, BUNDLE.as_bytes());
        stores.pend(event.clone());
        let bundle = Bundle {
            finding: finding("b", 7, "i").unwrap(),
            observed: Observed {
                build: "b".into(),
                seed: 7,
                invariant: "i".into(),
            },
        };
        stores.reads(Some(Delivered {
            delivery: delivery(&event),
            bundle: Some(bundle),
        }));
    }

    #[test]
    fn an_empty_delivery_is_read_for_a_task_that_serves_the_goal() {
        let stores = Stores::new(Serves::Goal);
        let event = stores.event(1, EMPTY.as_bytes());
        stores.pend(event.clone());
        stores.reads(Some(Delivered {
            delivery: delivery(&event),
            bundle: None,
        }));
    }

    #[test]
    fn a_payload_that_the_task_does_not_serve_is_not_read() {
        let other = Serves::Finding(finding("b", 8, "i").unwrap());
        for (serves, payload) in [
            (Serves::Goal, r#"{"v":1,"feed":"dst","body":7}"#),
            (Serves::Goal, BUNDLE),
            (other, BUNDLE),
            (found(), EMPTY),
        ] {
            let stores = Stores::new(serves);
            stores.pend(stores.event(1, payload.as_bytes()));
            stores.reads(None);
        }
    }

    #[test]
    fn a_matching_seed_alone_does_not_identify_the_tasks_finding() {
        for (build, invariant) in [("c", "i"), ("b", "j")] {
            let stores = Stores::new(Serves::Finding(finding(build, 7, invariant).unwrap()));
            stores.pend(stores.event(1, BUNDLE.as_bytes()));
            stores.reads(None);
        }
    }

    #[test]
    fn no_pending_event_and_two_pending_events_are_not_read() {
        let stores = Stores::new(found());
        stores.reads(None);
        stores.pend(stores.event(1, BUNDLE.as_bytes()));
        stores.pend(stores.event(2, BUNDLE.as_bytes()));
        stores.reads(None);
        let read = delivered(&stores.records, &Bounded(None), stores.task.id);
        assert_eq!(read, Ok(None));
    }

    #[test]
    fn a_blob_is_read_at_the_bound_and_not_one_byte_past_it() {
        let length = usize::try_from(ENVELOPE_MAX).unwrap();
        for (length, read) in [(length, true), (length + 1, false)] {
            let stores = Stores::new(found());
            let mut payload = BUNDLE.as_bytes().to_vec();
            payload.resize(length, b' ');
            let event = stores.event(1, &payload);
            stores.pend(event);
            let blobs = Bounded(Some(&stores.blobs));
            let found = delivered(&stores.records, &blobs, stores.task.id).unwrap();
            assert_eq!(found.is_some(), read, "{length}");
        }
    }

    #[test]
    fn a_row_of_another_task_or_another_compartment_is_not_read() {
        let stores = Stores::new(found());
        let mut foreign = stores.event(1, BUNDLE.as_bytes());
        foreign.task = TaskId::mint(AT, 8);
        assert_eq!(typed(&stores.blobs, &stores.task, &foreign), Ok(None));
        assert_eq!(typed(&Bounded(None), &stores.task, &foreign), Ok(None));
        let mut away = stores.event(1, BUNDLE.as_bytes());
        away.compartment = CompartmentId::of(scope(2));
        assert_eq!(typed(&Bounded(None), &stores.task, &away), Ok(None));
        stores
            .blobs
            .put(away.compartment, BUNDLE.as_bytes())
            .unwrap();
        stores.pend(away);
        stores.reads(None);
    }

    #[test]
    fn a_blob_that_no_store_holds_is_not_read() {
        let stores = Stores::new(found());
        let mut event = stores.event(1, BUNDLE.as_bytes());
        event.payload_hash = ContentHash::of(b"never put");
        stores.pend(event);
        stores.reads(None);
    }

    #[test]
    fn a_missing_blob_under_a_task_that_serves_the_goal_is_no_empty_delivery() {
        let stores = Stores::new(Serves::Goal);
        let mut event = stores.event(1, EMPTY.as_bytes());
        event.payload_hash = ContentHash::of(b"never put");
        stores.pend(event);
        stores.reads(None);
    }

    #[test]
    fn each_of_two_tasks_reads_its_own_pending_event() {
        let stores = Stores::new(found());
        let mut other = stores.task.clone();
        other.id = TaskId::mint(AT, 8).unwrap();
        let row = Transaction::new().put(Record::Task(other.clone()), Expect::Absent);
        stores.records.commit(row).unwrap();
        let own = stores.event(1, BUNDLE.as_bytes());
        let mut theirs = stores.event(2, BUNDLE.as_bytes());
        theirs.task = Some(other.id);
        stores.pend(own.clone());
        stores.pend(theirs.clone());
        for (task, event) in [(stores.task.id, &own), (other.id, &theirs)] {
            let read = delivered(&stores.records, &stores.blobs, task).unwrap();
            let read = read.map(|read| read.delivery);
            assert_eq!(read, Some(delivery(event)), "{task}");
        }
    }

    struct Away {
        rows: InMemoryRecordStore,
        task: bool,
        pending: Rows,
    }

    fn away() -> PortError {
        PortError::new(PortErrorKind::Unavailable, "the store is away")
    }

    type Rows = Result<Vec<Versioned>, PortError>;

    impl RecordStore for Away {
        fn max_version(&self) -> u64 {
            self.rows.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.rows.now()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            if self.task {
                return Err(away());
            }
            self.rows.get(key)
        }

        fn scan(&self, kind: RecordKind) -> Rows {
            self.rows.scan(kind)
        }

        fn event_by_delivery(&self, id: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.rows.event_by_delivery(id)
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.rows.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Rows {
            let rows = &self.rows;
            rows.pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Rows {
            self.rows.open_waits_of_task(task, after, limit)
        }

        fn records_with(&self, _: &IndexEntry, _: Option<&Key>, _: PageLimit) -> Rows {
            self.pending.clone()
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Rows {
            self.rows.records_due(index, through, after, limit)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.rows.commit(transaction)
        }
    }

    #[test]
    fn a_failed_read_of_the_task_or_of_its_pending_events_is_an_error() {
        for (task, pending) in [(true, Ok(Vec::new())), (false, Err(away()))] {
            let stores = Stores::new(found());
            let rows = stores.records.worker();
            let records = Away {
                rows,
                task,
                pending,
            };
            let read = delivered(&records, &stores.blobs, stores.task.id);
            assert_eq!(read, Err(away()), "the task's read fails: {task}");
        }
    }

    #[test]
    fn an_index_that_lists_an_event_of_another_task_gives_no_read() {
        let stores = Stores::new(found());
        let mut foreign = stores.event(1, BUNDLE.as_bytes());
        foreign.task = TaskId::mint(AT, 8);
        let key = Key::Event(foreign.id);
        stores.pend(foreign);
        let listed = stores.records.get(&key).unwrap().unwrap();
        let records = Away {
            rows: stores.records.worker(),
            task: false,
            pending: Ok(vec![listed]),
        };
        let read = delivered(&records, &stores.blobs, stores.task.id);
        assert_eq!(read, Ok(None));
    }

    fn stored(
        stores: &Stores,
        state: OperationState,
        kind: &EffectKind,
        payload: &[u8],
    ) -> Operation {
        let (task, to) = (&stores.task, DestinationId::new("reports").unwrap());
        let hash = stores.blobs.put(task.compartment, payload).unwrap();
        let (id, home) = (operation_id(task, kind, &to), task.compartment);
        let mut row = Operation::new(id, task.id, hash, to, task.scope, home, AT);
        row.state = state;
        row
    }

    fn keep(stores: &Stores, record: Record) {
        let row = Transaction::new().put(record, Expect::Absent);
        stores.records.commit(row).unwrap();
    }

    #[track_caller]
    fn resumes(stores: &Stores, expected: Option<(OperationId, Vec<u8>)>) {
        let records = stores.records.worker();
        let read = snapshot(&records, &Bounded(Some(&stores.blobs)), stores.task.id).unwrap();
        assert_eq!(read.intended, expected);
        assert_eq!(records.commits(), 0);
    }

    #[test]
    fn a_stored_intent_of_the_task_is_read_with_its_payload() {
        for kind in [report(), verdict(TaskId::mint(AT, 7).unwrap())] {
            let stores = Stores::new(found());
            let row = stored(&stores, OperationState::Intended, &kind, b"judged");
            keep(&stores, Record::Operation(row.clone()));
            resumes(&stores, Some((row.id, b"judged".to_vec())));
        }
        let stores = Stores::new(found());
        let own = verdict(stores.task.id);
        for (state, kind) in [
            (OperationState::Confirmed, report()),
            (OperationState::Intended, own),
        ] {
            let row = stored(&stores, state, &kind, kind.as_str().as_bytes());
            keep(&stores, Record::Operation(row));
        }
        let (_, payload) = snapshot(&stores.records, &stores.blobs, stores.task.id)
            .unwrap()
            .intended
            .unwrap();
        assert_eq!(payload, verdict(stores.task.id).as_str().as_bytes());
    }

    #[test]
    fn of_two_stored_intents_the_first_of_the_index_is_read() {
        let stores = Stores::new(found());
        let mut intents = [report(), verdict(stores.task.id)].map(|kind| {
            let payload = kind.as_str().as_bytes();
            let row = stored(&stores, OperationState::Intended, &kind, payload);
            let intent = (row.id, payload.to_vec());
            keep(&stores, Record::Operation(row));
            intent
        });
        intents.sort_unstable_by_key(|(id, _)| *id.as_bytes());
        let [first, _] = intents;
        resumes(&stores, Some(first));
    }

    #[test]
    fn an_operation_that_is_no_stored_intent_of_the_tasks_judgment_gives_no_payload() {
        let stores = Stores::new(found());
        resumes(&stores, None);
        for state in [
            OperationState::Dispatched,
            OperationState::Confirmed,
            OperationState::Failed,
            OperationState::Unknown,
        ] {
            let stores = Stores::new(found());
            let row = stored(&stores, state, &report(), b"judged");
            keep(&stores, Record::Operation(row));
            resumes(&stores, None);
        }
        let note = EffectKind::new("note").unwrap();
        let row = stored(&stores, OperationState::Intended, &note, b"noted");
        keep(&stores, Record::Operation(row));
        resumes(&stores, None);
        let mut row = stored(&stores, OperationState::Intended, &report(), b"envelope");
        row.destination = DestinationId::new(OWNER).unwrap();
        row.id = operation_id(&stores.task, &report(), &row.destination);
        assert_eq!(judgment(&Bounded(None), &stores.task, &row), Ok(None));
    }

    #[test]
    fn an_intent_of_another_task_or_another_compartment_gives_no_payload_and_reads_no_blob() {
        let (theirs, away) = (Stores::new(found()), Stores::new(found()));
        let report = |stores: &Stores| stored(stores, OperationState::Intended, &report(), b"r");
        let mut row = report(&theirs);
        row.task = TaskId::mint(AT, 8).unwrap();
        assert_eq!(judgment(&Bounded(None), &theirs.task, &row), Ok(None));
        keep(&theirs, Record::Operation(row));
        resumes(&theirs, None);
        let mut row = report(&away);
        row.compartment = CompartmentId::of(scope(2));
        away.blobs.put(row.compartment, b"r").unwrap();
        assert_eq!(judgment(&Bounded(None), &away.task, &row), Ok(None));
        keep(&away, Record::Operation(row));
        resumes(&away, None);
    }

    #[test]
    fn a_stored_payload_is_read_at_its_bound_and_not_one_byte_past_it() {
        for (length, read) in [(32_768, true), (32_769, false)] {
            let stores = Stores::new(found());
            let payload = vec![b'j'; length];
            let row = stored(&stores, OperationState::Intended, &report(), &payload);
            keep(&stores, Record::Operation(row.clone()));
            resumes(&stores, read.then_some((row.id, payload)));
        }
    }

    fn job(draw: u128) -> CorrelationId {
        CorrelationId::mint(AT, draw).unwrap()
    }

    fn waited(state: WaitState) -> Stores {
        let stores = Stores::new(found());
        waits(&stores, 1, state);
        stores
    }

    fn waits(stores: &Stores, draw: u128, state: WaitState) {
        let (task, to) = (&stores.task, Timestamp::from_millis(9));
        let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let (scope, home) = (task.scope, task.compartment);
        let mut wait = Wait::new(job(draw), task.id, on, to, rule, scope, home, AT);
        wait.state = state;
        keep(stores, Record::Wait(wait));
    }

    fn answer(stores: &Stores, draw: u128, line: &[u8]) -> Event {
        let mut event = stores.event(draw, line);
        event.status = EventStatus::Handled;
        event.correlation_id = Some(job(1));
        event
    }

    #[track_caller]
    fn replays(stores: &Stores, blobs: &dyn BlobStore, expected: Option<Outcome>) {
        let records = stores.records.worker();
        assert_eq!(replayed(&records, blobs, &stores.task), Ok(expected));
        assert_eq!(records.commits(), 0);
    }

    #[test]
    fn the_result_of_the_completed_wait_is_read_as_its_exit_code() {
        for (line, exit) in [("exited 0", 0), ("exited 1", 1), ("exited 255", 255)] {
            let stores = waited(WaitState::Completed);
            let event = answer(&stores, 1, line.as_bytes());
            keep(&stores, Record::Event(event.clone()));
            let mut other = answer(&stores, 2, b"exited 7");
            other.correlation_id = Some(job(2));
            keep(&stores, Record::Event(other));
            let mut theirs = answer(&stores, 3, b"exited 9");
            theirs.task = TaskId::mint(AT, 8);
            keep(&stores, Record::Event(theirs));
            let mut elsewhere = answer(&stores, 4, b"exited 8");
            elsewhere.compartment = CompartmentId::of(scope(2));
            let put = stores.blobs.put(elsewhere.compartment, b"exited 8");
            assert_eq!(put, Ok(elsewhere.payload_hash));
            keep(&stores, Record::Event(elsewhere));
            let mut pending = answer(&stores, 5, b"exited 6");
            pending.status = EventStatus::Pending;
            keep(&stores, Record::Event(pending));
            waits(&stores, 0, WaitState::TimedOut);
            let (job, event) = (job(1), event.id);
            let expected = Some(Outcome::Exited(Replay { job, event, exit }));
            replays(&stores, &Bounded(Some(&stores.blobs)), expected.clone());
            let read = snapshot(&stores.records, &stores.blobs, stores.task.id).unwrap();
            assert_eq!(read.replay, expected, "{line}");
        }
    }

    #[test]
    fn a_task_with_no_completed_wait_gives_no_result() {
        replays(&Stores::new(found()), &Bounded(None), None);
        for state in [WaitState::Open, WaitState::TimedOut, WaitState::Cancelled] {
            let stores = waited(state);
            let event = answer(&stores, 1, b"exited 1");
            keep(&stores, Record::Event(event));
            replays(&stores, &Bounded(None), None);
        }
    }

    #[test]
    fn a_completed_wait_with_no_one_event_of_its_own_reads_untyped_and_opens_no_blob() {
        let plain = |_: &Stores, _: &mut Event| {};
        let theirs = |_: &Stores, event: &mut Event| event.task = TaskId::mint(AT, 8);
        let unbound = |_: &Stores, event: &mut Event| event.task = None;
        let away = |stores: &Stores, event: &mut Event| {
            event.compartment = CompartmentId::of(scope(2));
            stores.blobs.put(event.compartment, b"exited 1").unwrap();
        };
        let other = |_: &Stores, event: &mut Event| event.correlation_id = Some(job(2));
        let uncorrelated = |_: &Stores, event: &mut Event| event.correlation_id = None;
        let pending = |_: &Stores, event: &mut Event| event.status = EventStatus::Pending;
        type Change = dyn Fn(&Stores, &mut Event);
        let changes: [&[&Change]; 8] = [
            &[],
            &[&theirs],
            &[&unbound],
            &[&away],
            &[&other],
            &[&uncorrelated],
            &[&pending],
            &[&plain, &plain],
        ];
        for (nth, changes) in changes.into_iter().enumerate() {
            let stores = waited(WaitState::Completed);
            for (draw, change) in (1..).zip(changes) {
                let mut event = answer(&stores, draw, b"exited 1");
                change(&stores, &mut event);
                keep(&stores, Record::Event(event));
            }
            let records = stores.records.worker();
            let read = replayed(&records, &Bounded(None), &stores.task);
            assert_eq!(read, Ok(Some(Outcome::Untyped(job(1)))), "row {nth}");
            assert_eq!(records.commits(), 0);
        }
    }

    #[test]
    fn a_result_that_does_not_type_reads_untyped() {
        for line in ["lost", "exited 1\n", "exited 1         "] {
            let stores = waited(WaitState::Completed);
            let event = answer(&stores, 1, line.as_bytes());
            keep(&stores, Record::Event(event));
            let blobs = Bounded(Some(&stores.blobs));
            replays(&stores, &blobs, Some(Outcome::Untyped(job(1))));
        }
        let stores = waited(WaitState::Completed);
        let mut event = answer(&stores, 1, b"exited 1");
        event.payload_hash = ContentHash::of(b"never put");
        keep(&stores, Record::Event(event));
        replays(&stores, &stores.blobs, Some(Outcome::Untyped(job(1))));
    }

    struct Bounds<'a>(&'a InMemoryBlobStore, AtomicU64);

    impl BlobStore for Bounds<'_> {
        fn put(&self, home: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.0.put(home, bytes)
        }

        fn get(
            &self,
            home: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            self.0.get(home, hash)
        }

        fn get_within(
            &self,
            home: CompartmentId,
            hash: &ContentHash,
            bound: u64,
        ) -> Result<BoundedBlob, PortError> {
            self.1.store(bound, Ordering::Relaxed);
            self.0.get_within(home, hash, bound)
        }
    }

    #[test]
    fn a_result_line_is_asked_of_the_blob_store_at_16_bytes() {
        let stores = waited(WaitState::Completed);
        keep(&stores, Record::Event(answer(&stores, 1, b"exited 1")));
        let blobs = Bounds(&stores.blobs, AtomicU64::new(0));
        let read = replayed(&stores.records, &blobs, &stores.task).unwrap();
        assert!(matches!(read, Some(Outcome::Exited(_))), "{read:?}");
        assert_eq!(blobs.1.load(Ordering::Relaxed), 16);
    }

    struct Down;

    impl BlobStore for Down {
        fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
            Err(away())
        }

        fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
            Err(away())
        }
    }

    #[test]
    fn a_failed_read_behind_the_delivery_is_an_error_and_no_absent_value() {
        let stores = Stores::new(found());
        let records = Away {
            rows: stores.records.worker(),
            task: false,
            pending: Err(away()),
        };
        assert_eq!(replayed(&records, &stores.blobs, &stores.task), Err(away()));
        assert_eq!(intended(&records, &stores.blobs, &stores.task), Err(away()));
    }

    struct Unscanned {
        rows: InMemoryRecordStore,
        gets: AtomicUsize,
    }

    impl RecordStore for Unscanned {
        fn max_version(&self) -> u64 {
            self.rows.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.rows.now()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.gets.fetch_add(1, Ordering::Relaxed);
            self.rows.get(key)
        }

        fn scan(&self, _: RecordKind) -> Rows {
            Err(away())
        }

        fn event_by_delivery(&self, id: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.rows.event_by_delivery(id)
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.rows.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Rows {
            let rows = &self.rows;
            rows.pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Rows {
            self.rows.open_waits_of_task(task, after, limit)
        }

        fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Rows {
            self.rows.records_with(entry, after, limit)
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Rows {
            self.rows.records_due(index, through, after, limit)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.rows.commit(transaction)
        }
    }

    #[test]
    fn each_read_that_fails_alone_is_the_snapshots_error() {
        let waited = waited(WaitState::Completed);
        keep(&waited, Record::Event(answer(&waited, 1, b"exited 1")));
        let unscanned = Unscanned {
            rows: waited.records.worker(),
            gets: AtomicUsize::new(0),
        };
        let (blobs, task) = (&waited.blobs, &waited.task);
        assert_eq!(snapshot(&unscanned, blobs, task.id), Err(away()));
        assert_eq!(snapshot(&waited.records, &Down, task.id), Err(away()));
        let judged = Stores::new(found());
        let row = stored(&judged, OperationState::Intended, &report(), b"judged");
        keep(&judged, Record::Operation(row));
        let read = snapshot(&judged.records, &Down, judged.task.id);
        assert_eq!(read, Err(away()));
    }

    #[test]
    fn a_snapshot_gets_the_tasks_row_once() {
        let stores = Stores::new(found());
        let event = stores.event(1, BUNDLE.as_bytes());
        stores.pend(event.clone());
        let row = stored(&stores, OperationState::Intended, &report(), b"judged");
        keep(&stores, Record::Operation(row.clone()));
        let records = Unscanned {
            rows: stores.records.worker(),
            gets: AtomicUsize::new(0),
        };
        let read = snapshot(&records, &stores.blobs, stores.task.id).unwrap();
        let arrived = read.delivered.map(|read| read.delivery);
        assert_eq!(arrived, Some(delivery(&event)));
        assert_eq!(read.intended, Some((row.id, b"judged".to_vec())));
        assert_eq!(records.gets.load(Ordering::Relaxed), 1);
    }

    fn stored_project(stores: &Stores, label: &str, own: ScopeId, scope: Option<Scope>) {
        let (source, home) = (SourceId::new(label).unwrap(), stores.task.compartment);
        let cursor = SourceCursor::new(source, 60_000, own, home, AT);
        keep(stores, Record::SourceCursor(cursor));
        if let Some(scope) = scope {
            keep(stores, Record::Scope(scope));
        }
    }

    fn project_snapshot(
        scope_home: u128,
        cursor_home: u128,
        name: &str,
    ) -> Result<super::Snapshot, PortError> {
        let stores = Stores::new(Serves::Goal);
        let parent = scope(2);
        stored_project(&stores, "triage", parent, None);
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let mut project = Scope::new(
            scope(3),
            Authority::empty(),
            budget,
            CompartmentId::of(scope(scope_home)),
            AT,
        );
        project.parent = Some(parent);
        let label = "p-e34aecf15fe84f1e11c304b7";
        project.name = tod_core::records::ScopeName::new(label).unwrap();
        project.aliases = AliasSet::new([Alias::new(name).unwrap()]).unwrap();
        let source = SourceId::new(label).unwrap();
        let cursor = SourceCursor::new(
            source,
            60_000,
            project.id,
            CompartmentId::of(scope(cursor_home)),
            AT,
        );
        keep(&stores, Record::Scope(project));
        keep(&stores, Record::SourceCursor(cursor));
        snapshot(&stores.records, &stores.blobs, stores.task.id)
    }

    #[test]
    fn project_metadata_requires_the_task_compartment_on_both_rows() {
        let name = "acme/alpha";
        let read = project_snapshot(1, 1, name).unwrap();
        assert_eq!(read.projects, [(scope(3), name.to_owned())]);
        for (scope_home, cursor_home) in [(2, 1), (1, 2), (2, 2)] {
            let error = project_snapshot(scope_home, cursor_home, name).unwrap_err();
            assert_eq!(error.kind(), PortErrorKind::Unavailable);
        }
    }

    #[test]
    fn project_metadata_requires_the_cursor_label_of_its_single_alias() {
        let error = project_snapshot(1, 1, "acme/beta").unwrap_err();
        assert_eq!(error.kind(), PortErrorKind::Unavailable);
    }

    #[test]
    fn a_project_s_cursor_whose_scope_no_store_holds_is_the_snapshot_s_error() {
        let stores = Stores::new(found());
        stores.pend(stores.event(1, BUNDLE.as_bytes()));
        stored_project(&stores, "p-1", scope(2), None);
        let read = snapshot(&stores.records, &stores.blobs, stores.task.id);
        let error = read.expect_err("a table that lacks a project");
        assert_eq!(error.kind(), PortErrorKind::Unavailable);
        assert!(error.detail().contains(&scope(2).to_string()), "{error}");
    }

    #[test]
    fn a_project_s_scope_with_no_parent_is_the_snapshot_s_error_where_no_triage_cursor_stands() {
        let stores = Stores::new(found());
        let (home, no) = (stores.task.compartment, Authority::empty());
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let mut own = Scope::new(scope(2), no, budget, home, AT);
        let name = "acme/alpha";
        own.aliases = AliasSet::new([Alias::new(name).unwrap()]).unwrap();
        stored_project(
            &stores,
            &crate::triage::projects::label(name),
            own.id,
            Some(own),
        );
        let read = snapshot(&stores.records, &stores.blobs, stores.task.id);
        let error = read.expect_err("a project under no triage root");
        assert!(error.detail().contains(&scope(2).to_string()), "{error}");
    }

    #[test]
    fn a_task_of_a_stored_project_is_judged_with_its_members_in_every_build() {
        let stores = Stores::new(Serves::Goal);
        let event = stores.event(1, EMPTY.as_bytes());
        stores.pend(event.clone());
        let (home, no) = (stores.task.compartment, Authority::empty());
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let root = Scope::new(scope(2), no.clone(), budget, home, AT);
        let mut own = Scope::new(stores.task.scope, no, budget, home, AT);
        own.parent = Some(root.id);
        own.aliases = AliasSet::new([Alias::new("acme/alpha").unwrap()]).unwrap();
        stored_project(&stores, "triage", root.id, Some(root));
        stored_project(
            &stores,
            &crate::triage::projects::label("acme/alpha"),
            own.id,
            Some(own),
        );
        let read = snapshot(&stores.records, &stores.blobs, stores.task.id).unwrap();
        let to = DestinationId::new("reports").unwrap();
        let task = stores.task.clone();
        let woken = WakeContext::new(task, vec![], vec![], vec![], vec![event.id]);
        let step = Triage::new(to, read).next(Woken::Context(woken));
        let Move::Ask(RunRequest::RequestEffect(effect)) = step else {
            panic!("a judgment: {step:?}");
        };
        let judgment = String::from_utf8(effect.payload).unwrap();
        let members = r#","home":"acme/alpha","cited":["acme/alpha"]}"#;
        assert!(judgment.ends_with(members), "{judgment}");
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    mod file {
        use std::io::ErrorKind;
        use std::slice::from_ref;
        use tod_core::ports::failure_bundles::{MAX_BUILD_LEN, MAX_INVARIANT_LEN};

        use super::*;
        use crate::stores::Scratch;
        use crate::triage::inputs::{INPUTS_MAX, JUDGMENT_BYTES_MAX, Snapshot};
        use crate::triage::projects::{MOST, NAME_MAX};

        fn round(name: &str, inputs: Snapshot) -> (usize, Snapshot) {
            let binary = std::env::current_exe().unwrap();
            let case = Scratch::new(binary.parent().unwrap(), name).unwrap();
            let (file, bytes) = (case.path().join("inputs"), inputs.into_bytes());
            std::fs::write(&file, &bytes).unwrap();
            let read = Snapshot::read(&file).unwrap();
            case.remove(&[file], &[case.path().to_path_buf()]).unwrap();
            (bytes.len(), read)
        }

        #[test]
        fn a_table_past_its_bounds_does_not_read_and_one_at_them_does() {
            let binary = std::env::current_exe().unwrap();
            let case = Scratch::new(binary.parent().unwrap(), "inputs-bounds").unwrap();
            let file = case.path().join("inputs");
            let read = |pairs: &[(ScopeId, String)]| {
                let mut inputs = Snapshot::from(None);
                inputs.projects = pairs.to_vec();
                let bytes = inputs.clone().into_bytes();
                assert!(bytes.len() as u64 <= INPUTS_MAX);
                std::fs::write(&file, bytes).unwrap();
                let read = Snapshot::read(&file).map_err(|error| error.kind());
                read.map(|read| read == inputs)
            };
            let own = |draw: u128, name: &str| (scope(draw), name.to_owned());
            let (most, short) = (longest_names(), own(9, "a/b"));
            let longer = own(1, &format!("{}n", most[0].1));
            assert_eq!([most[0].1.len(), longer.1.len()], [201, 202]);
            for pairs in [&[][..], from_ref(&short), &most] {
                assert_eq!(read(pairs), Ok(true), "{pairs:?}");
            }
            let ninth = [&most[..], from_ref(&short)].concat();
            let empty = own(1, "");
            for pairs in [
                &[empty][..],
                from_ref(&longer),
                &[short, longer.clone()],
                &ninth,
            ] {
                assert_eq!(read(pairs), Err(ErrorKind::InvalidData), "{pairs:?}");
            }
            case.remove(&[file], &[case.path().to_path_buf()]).unwrap();
        }

        fn longest_names() -> Vec<(ScopeId, String)> {
            let (owner, rest) = ("o".repeat(100), "n".repeat(99));
            let pair = |at: u128| (scope(at), format!("{owner}/{at}{rest}"));
            (1..9).map(pair).collect()
        }

        #[test]
        fn a_table_with_a_name_outside_the_form_or_a_scope_or_a_name_twice_does_not_read() {
            let binary = std::env::current_exe().unwrap();
            let case = Scratch::new(binary.parent().unwrap(), "inputs-form").unwrap();
            let file = case.path().join("inputs");
            let read = |second: (u128, &str)| {
                let mut inputs = Snapshot::from(None);
                let own = |(draw, name): (u128, &str)| (scope(draw), name.to_owned());
                inputs.projects = [(1, "acme/alpha"), second].map(own).into();
                std::fs::write(&file, inputs.clone().into_bytes()).unwrap();
                let read = Snapshot::read(&file).map_err(|error| error.kind());
                read.map(|read| read == inputs)
            };
            for name in ["acme/beta", "acme/Alpha"] {
                assert_eq!(read((2, name)), Ok(true), "{name}");
            }
            for name in ["x", "acme/", "acme/al pha", "acme/alpha/beta", "acme/\u{1}"] {
                let found = read((2, name));
                assert_eq!(found, Err(ErrorKind::InvalidData), "{name:?}");
            }
            let twice = read((1, "acme/beta"));
            assert_eq!(twice, Err(ErrorKind::InvalidData), "one scope, two names");
            let twice = read((2, "acme/alpha"));
            assert_eq!(twice, Err(ErrorKind::InvalidData), "one name, two scopes");
            case.remove(&[file], &[case.path().to_path_buf()]).unwrap();
        }

        #[test]
        fn the_most_that_the_three_reads_give_stands_inside_the_file_s_bound_and_reads_back() {
            let most = |len: usize| "\u{1}".repeat(len);
            let observed = Observed {
                build: most(MAX_BUILD_LEN),
                seed: u64::MAX,
                invariant: most(MAX_INVARIANT_LEN),
            };
            let id = OperationId::derive(
                CompartmentId::of(scope(1)),
                TaskId::mint(AT, 7).unwrap(),
                Serves::Goal,
                &report(),
                &DestinationId::new("private").unwrap(),
            );
            let event = EventId::mint(AT, 1).unwrap();
            let whole = Snapshot {
                delivered: Some(Delivered {
                    delivery: Delivery {
                        key: DeliveryKey::new(&most(DeliveryKey::MAX_LEN)).unwrap(),
                        event,
                        payload: ContentHash::of(b"payload"),
                    },
                    bundle: Some(Bundle {
                        finding: finding(&observed.build, observed.seed, &observed.invariant)
                            .unwrap(),
                        observed,
                    }),
                }),
                intended: Some((id, vec![255; JUDGMENT_BYTES_MAX as usize])),
                replay: Some(Outcome::Exited(Replay {
                    job: job(1),
                    event,
                    exit: 255,
                })),
                projects: longest_names(),
            };
            let names: Vec<_> = whole.projects.iter().map(|(_, name)| name.len()).collect();
            assert_eq!(names, [NAME_MAX; MOST]);
            let (len, read) = round("inputs-most", whole.clone());
            assert_eq!(read, whole);
            assert!(len as u64 <= INPUTS_MAX, "{len} bytes");
            let charge = crate::triage::inputs::SNAPSHOT_BYTES_MAX;
            assert!(
                len as u64 <= charge,
                "{len} bytes exceed the {charge}-byte charge"
            );
            let mut untyped = Snapshot::from(None);
            untyped.replay = Some(Outcome::Untyped(job(2)));
            assert_eq!(round("inputs-untyped", untyped.clone()).1, untyped);
        }

        #[test]
        fn the_table_stands_as_the_fourth_part_behind_the_three_landed_parts() {
            let mut inputs = Snapshot::from(None);
            inputs.projects = vec![(scope(2), "acme/alpha".to_owned())];
            let id = serde_json::to_string(&scope(2)).unwrap();
            let written = String::from_utf8(inputs.clone().into_bytes()).unwrap();
            assert_eq!(
                written,
                format!(r#"[null,null,null,[[{id},"acme/alpha"]]]"#)
            );
            assert_eq!(round("inputs-table", inputs.clone()).1, inputs);
        }
    }
}
