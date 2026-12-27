use tod_core::port_error::PortError;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::ports::failure_bundles::finding;
use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, RecordStore, Versioned};
use tod_core::records::{CompartmentId, Event, Key, Serves, SubjectId, Task, TaskId};

use super::envelope::{Typed, decode};
use super::judgment::{Delivery, Observed};

pub const ENVELOPE_MAX: u64 = 1_048_576;

const TWO: PageLimit = PageLimit::new(2).expect("2 lies inside the page bound");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivered {
    pub delivery: Delivery,
    /// `None` represents an empty delivery.
    pub bundle: Option<Bundle>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub finding: SubjectId,
    pub observed: Observed,
}

pub type Inputs = Option<Delivered>;

type Read = Result<Inputs, PortError>;

/// `delivered` propagates store errors. It reads the payload only when the pending-event lookup yields a single
/// event whose `task` and `compartment` match the task record.
pub(super) fn delivered(records: &dyn RecordStore, blobs: &dyn BlobStore, task: TaskId) -> Read {
    let task = records.get(&Key::Task(task))?.map(Versioned::into_record);
    let Some(Record::Task(task)) = task else {
        return Ok(None);
    };
    let pending = records.records_with(&IndexEntry::PendingEventTask(task.id), None, TWO)?;
    match pending.first().map(Versioned::record) {
        Some(Record::Event(event)) if pending.len() == 1 => typed(blobs, &task, event),
        _ => Ok(None),
    }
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
}
