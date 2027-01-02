mod support;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use support::{Hooked, Rig, STALE_AFTER_MS, START, arrival, kernel_of, locked, peer_put, wait_on};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Batch, Intake};
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, Record, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    CompartmentId, CorrelationId, Cost, DeliveryId, DeliveryKey, EventId, EventStatus,
    FencingToken, InstructionVersion, Key, ModelVersion, Position, Scope, SourceCursor, SourceId,
    TaskId, TaskState, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{ProviderPolicy, RESTART_BOUND, Settlement, Step, StepEnd, rest_ms};
use tod_kernel::{Kernel, KernelError, PassKind, RunLimits, TakeIn, Worker};

fn worker(ports: Ports, sources: Vec<SourceId>) -> Worker {
    let limits = RunLimits::new(200, 600_000, PageLimit::new(1).unwrap());
    Worker::new(ports, Arc::new(InMemoryRunner::default()), sources, limits).unwrap()
}

fn source(rig: &Rig, name: &str) -> SourceId {
    let source = SourceId::new(name).unwrap();
    rig.put(Record::SourceCursor(SourceCursor::new(
        source.clone(),
        STALE_AFTER_MS,
        rig.scope,
        CompartmentId::of(rig.scope),
        rig.at(),
    )));
    source
}

#[test]
fn duplicate_sources_keep_first_visit_order_and_one_page_each() {
    let rig = Rig::new();
    let side = source(&rig, "z-side");
    let store = Hooked::over(rig.worker_store());
    let visits = Arc::new(Mutex::new(vec![]));
    for src in [&side, &rig.source] {
        for key in ["held-a", "held-b"] {
            rig.ports.intake().push(src, arrival(key));
        }
        let held = rig.kernel.intake(src, 2).unwrap().stored.len();
        assert_eq!(
            held, 2,
            "two events of the source stand stored before the scan"
        );
        for key in ["a", "b"] {
            rig.ports.intake().push(src, arrival(key));
        }
        let log = visits.clone();
        let src = src.clone();
        store.before_get(Key::SourceCursor(src.clone()), move || {
            locked(&log).push(src)
        });
    }
    let mut ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    let mut worker = worker(ports, vec![side.clone(), rig.source.clone(), side.clone()]);
    let took = worker.take_in();
    assert_eq!(took.stored, 2);
    assert_eq!(
        took.bound, 2,
        "each source holds three stored events and binds one, the count of the worker's page"
    );
    assert_eq!(*locked(&visits), [side.clone(), rig.source.clone()]);
    let mut pages = store.page_reads();
    pages.retain(|(entry, _)| matches!(entry, IndexEntry::PendingSource(_)));
    assert_eq!(
        pages,
        [side, rig.source.clone()].map(|source| (IndexEntry::PendingSource(source), 1)),
        "the take-in reads one pending page of each source, at the worker's page of one"
    );
}

fn looking(rig: &Rig, page: usize, full: impl Fn() -> bool + Send + Sync + 'static) -> Worker {
    let look = Arc::new(move |_: u64, _: Option<&mut Option<u64>>| full());
    let model = ModelVersion::new("model-1").unwrap();
    let policy = ProviderPolicy::new(model, InstructionVersion::new("rules-1").unwrap(), 64);
    let limits = RunLimits::new(200, 600_000, PageLimit::new(page).unwrap());
    let (ports, sources) = (rig.ports.worker().ports(), vec![rig.source.clone()]);
    let worker = Worker::new(ports, Arc::new(InMemoryRunner::default()), sources, limits);
    let worker = worker.unwrap();
    worker.with_room(policy, Cost::from_billionths(0), Some(look))
}

/// The second chunk of each pass holds the delivery that comes behind the first look. Room comes between the two or goes.
#[test]
fn each_round_of_a_pass_looks_for_room_ahead_of_its_claim() {
    for (looks, did) in [
        ([true, false], PassKind::Claimed),
        ([true, true], PassKind::Idle),
        ([false, true], PassKind::Idle),
    ] {
        let rig = Rig::new();
        rig.leased_task("held");
        rig.ports.intake().push(&rig.source, arrival("held"));
        let (host, source) = (rig.ports.worker(), rig.source.clone());
        let left = Mutex::new(looks.into_iter());
        let mut worker = looking(&rig, 2, move || {
            host.intake().push(&source, arrival("second"));
            locked(&left).next().expect("two looks")
        });
        assert_eq!(worker.pass().did, did, "{looks:?}");
    }
}

/// The rests of the first four tasks end while the window is full, so a walk from the first page would claim one.
#[test]
fn a_claim_walk_goes_on_at_its_key_behind_a_full_window() {
    let (rig, full) = (Rig::new(), Arc::new(AtomicBool::new(false)));
    let tasks = [0, 1, 2, 3, 4].map(|n| {
        let event = rig.take_in(arrival(&format!("goal-{n}")));
        let (mut task, _) = rig.task(rig.kernel.bind(event).unwrap().unwrap());
        if n < 4 {
            task.state = TaskState::Running;
            task.lease_holder = Some(WorkerId::mint(rig.at(), rig.draw()).unwrap());
            task.lease_expires_at = Some(Timestamp::from_millis(START - 2));
            task.fencing_token = FencingToken::new(1).unwrap();
            task.grants_since_step = RESTART_BOUND;
            rig.put(Record::Task(task.clone()));
        }
        task.id
    });
    let read = full.clone();
    let mut worker = looking(&rig, 1, move || read.load(Ordering::SeqCst));
    let rested = START + rest_ms(RESTART_BOUND);
    for (at, is_full, did, midway) in [
        (START, false, PassKind::Idle, true),
        (rested, true, PassKind::Idle, false),
        (rested, false, PassKind::Claimed, false),
    ] {
        rig.observer().set(Timestamp::from_millis(at));
        full.store(is_full, Ordering::SeqCst);
        let passed = (worker.pass().did, worker.midway());
        assert_eq!(passed, (did, midway), "{at} {is_full}");
    }
    assert_eq!(rig.task(tasks[4]).0.state, TaskState::Running);
}

struct FailedAck {
    inner: Arc<dyn Intake>,
    acks: Mutex<Vec<(SourceId, Position)>>,
}

struct KeyFault {
    store: Arc<dyn RecordStore>,
    blocked: Mutex<Vec<Key>>,
    faults: Mutex<usize>,
}

macro_rules! forward {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) -> $ret:ty;)*) => {$(fn $name(&self, $($arg:$ty),*) -> $ret { self.store.$name($($arg),*) })*};
}

impl RecordStore for KeyFault {
    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        if locked(&self.blocked).contains(key) {
            *locked(&self.faults) += 1;
            Err(PortError::new(
                PortErrorKind::Unavailable,
                "key unavailable",
            ))
        } else {
            self.store.get(key)
        }
    }
    forward! {
        fn max_version() -> u64;
        fn now() -> Result<Timestamp, PortError>;
        fn scan(kind: RecordKind) -> Result<Vec<Versioned>, PortError>;
        fn event_by_delivery(delivery: &DeliveryId) -> Result<Option<Versioned>, PortError>;
        fn pending_event_summary(source: &SourceId) -> Result<PendingSummary, PortError>;
        fn pending_events_by_correlation(id: CorrelationId, after: Option<EventId>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn open_waits_of_task(task: TaskId, after: Option<CorrelationId>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn records_with(index: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn records_due(index: DueIndex, through: Timestamp, after: Option<&(Timestamp, Key)>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn commit(tx: Transaction) -> Result<(), CommitError>;
    }
}

impl Intake for FailedAck {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        self.inner.read(source, after, max)
    }
    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        locked(&self.acks).push((source.clone(), through));
        Err(PortError::new(PortErrorKind::Unavailable, "ack failed"))
    }
    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.inner.last(source)
    }
}

/// `BentPages` applies `Bent` to a single page: the next `PendingSource` read.
#[derive(Clone, Copy, Debug)]
enum Bent {
    Foreign,
    Handled,
    Long,
    Reversed,
    Inclusive,
}

/// `cursors` holds the `after` of each `PendingSource` read, in call order.
struct BentPages {
    store: Arc<dyn RecordStore>,
    foreign: Versioned,
    bend: Mutex<Option<Bent>>,
    cursors: Mutex<Vec<Option<Key>>>,
}

impl RecordStore for BentPages {
    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        if !matches!(entry, IndexEntry::PendingSource(_)) {
            return self.store.records_with(entry, after, limit);
        }
        locked(&self.cursors).push(after.cloned());
        let Some(bend) = locked(&self.bend).take() else {
            return self.store.records_with(entry, after, limit);
        };
        let all = self.store.records_with(entry, None, PageLimit::MAX)?;
        let from = all.iter().position(|row| {
            let key = row.record().key();
            after.is_none_or(|after| match bend {
                Bent::Inclusive => key >= *after,
                _ => key > *after,
            })
        });
        let len = limit.get() + usize::from(matches!(bend, Bent::Long));
        let rows = all.into_iter().skip(from.unwrap_or(usize::MAX));
        let mut page: Vec<Versioned> = rows.take(len).collect();
        let last = page.last_mut().expect("a bent page holds a row");
        match bend {
            Bent::Foreign => *last = self.foreign.clone(),
            Bent::Handled => {
                let Record::Event(mut event) = last.record().clone() else {
                    panic!("a pending page holds events")
                };
                event.status = EventStatus::Handled;
                *last = Versioned::new(Record::Event(event), last.version());
            }
            Bent::Reversed => page.reverse(),
            Bent::Long | Bent::Inclusive => {}
        }
        Ok(page)
    }
    forward! {
        fn max_version() -> u64;
        fn now() -> Result<Timestamp, PortError>;
        fn get(key: &Key) -> Result<Option<Versioned>, PortError>;
        fn scan(kind: RecordKind) -> Result<Vec<Versioned>, PortError>;
        fn event_by_delivery(delivery: &DeliveryId) -> Result<Option<Versioned>, PortError>;
        fn pending_event_summary(source: &SourceId) -> Result<PendingSummary, PortError>;
        fn pending_events_by_correlation(id: CorrelationId, after: Option<EventId>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn open_waits_of_task(task: TaskId, after: Option<CorrelationId>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn records_due(index: DueIndex, through: Timestamp, after: Option<&(Timestamp, Key)>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn commit(tx: Transaction) -> Result<(), CommitError>;
    }
}

#[derive(Clone, Copy, Debug)]
enum DueBend {
    Clock,
    Fails,
    Behind,
    Reversed,
    Long,
    Early,
    Settled,
    Foreign,
}

struct BentDue {
    store: Arc<dyn RecordStore>,
    bend: Mutex<Option<DueBend>>,
    cursors: Mutex<Vec<Option<(Timestamp, Key)>>>,
    /// The page that answers the next correlation read whose `after` equals the cursor beside it.
    correlated: Mutex<Option<(Option<EventId>, Vec<Versioned>)>>,
}

impl RecordStore for BentDue {
    fn now(&self) -> Result<Timestamp, PortError> {
        let fails = |bend: &mut DueBend| matches!(bend, DueBend::Clock);
        if locked(&self.bend).take_if(fails).is_some() {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "clock unavailable",
            ));
        }
        self.store.now()
    }
    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        if index != DueIndex::OpenWaitDeadline || through != self.store.now()? {
            return self.store.records_due(index, through, after, limit);
        }
        locked(&self.cursors).push(after.cloned());
        let bent = |bend: &mut DueBend| !matches!(bend, DueBend::Clock);
        let Some(bend) = locked(&self.bend).take_if(bent) else {
            return self.store.records_due(index, through, after, limit);
        };
        let (after, len) = match bend {
            DueBend::Fails => {
                return Err(PortError::new(
                    PortErrorKind::Unavailable,
                    "due page unavailable",
                ));
            }
            DueBend::Behind => (None, limit.get()),
            DueBend::Long => (after, limit.get() + 1),
            _ => (after, limit.get()),
        };
        let len = PageLimit::new(len).expect("a bent page within the port's bound");
        let mut page = self.store.records_due(index, through, after, len)?;
        let last = page.last().expect("a bent page holds a row").clone();
        let Record::Wait(mut wait) = last.record().clone() else {
            panic!("a due page holds waits")
        };
        let shown = match bend {
            DueBend::Early => {
                wait.deadline = Timestamp::from_millis(through.as_millis() + 1);
                Some(Record::Wait(wait))
            }
            DueBend::Settled => {
                wait.state = WaitState::TimedOut;
                Some(Record::Wait(wait))
            }
            DueBend::Foreign => {
                let task = self.store.get(&Key::Task(wait.task))?;
                Some(task.expect("the wait's task").into_record())
            }
            _ => None,
        };
        if let Some(shown) = shown {
            let at = page.len() - 1;
            page[at] = Versioned::new(shown, last.version());
        }
        if matches!(bend, DueBend::Reversed) {
            page.reverse();
        }
        Ok(page)
    }
    fn pending_events_by_correlation(
        &self,
        id: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let asked = |(cursor, _): &mut (Option<EventId>, Vec<Versioned>)| *cursor == after;
        match locked(&self.correlated).take_if(asked) {
            Some((_, page)) => Ok(page),
            None => self.store.pending_events_by_correlation(id, after, limit),
        }
    }
    forward! {
        fn max_version() -> u64;
        fn get(key: &Key) -> Result<Option<Versioned>, PortError>;
        fn scan(kind: RecordKind) -> Result<Vec<Versioned>, PortError>;
        fn event_by_delivery(delivery: &DeliveryId) -> Result<Option<Versioned>, PortError>;
        fn pending_event_summary(source: &SourceId) -> Result<PendingSummary, PortError>;
        fn open_waits_of_task(task: TaskId, after: Option<CorrelationId>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn records_with(index: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Result<Vec<Versioned>, PortError>;
        fn commit(tx: Transaction) -> Result<(), CommitError>;
    }
}

#[test]
fn a_page_outside_the_ports_contract_binds_nothing_and_keeps_the_cursor() {
    let bends = [
        Bent::Foreign,
        Bent::Handled,
        Bent::Long,
        Bent::Reversed,
        Bent::Inclusive,
    ];
    for bend in bends {
        let rig = Rig::new();
        let side = source(&rig, "side");
        let plain: Vec<EventId> = (1..=5)
            .map(|n| {
                rig.ports.clock().set(Timestamp::from_millis(START + n));
                rig.take_in(arrival(&format!("plain-{n}")))
            })
            .collect();
        rig.ports.clock().set(Timestamp::from_millis(START + 6));
        rig.ports.intake().push(&side, arrival("foreign"));
        let foreign = rig.kernel.intake(&side, 1).unwrap().stored[0];
        let mut ports = rig.worker_ports().0;
        let store = Arc::new(BentPages {
            store: ports.record_store.clone(),
            foreign: rig.row(&Key::Event(foreign)),
            bend: Mutex::default(),
            cursors: Mutex::default(),
        });
        ports.record_store = store.clone();
        let limits = RunLimits::new(200, 600_000, PageLimit::new(2).unwrap());
        let runner = Arc::new(InMemoryRunner::default());
        let mut worker = Worker::new(ports, runner, vec![rig.source.clone()], limits).unwrap();
        assert_eq!(worker.take_in().bound, 2, "{bend:?}: the first page binds");
        *locked(&store.bend) = Some(bend);
        let rows = || {
            let kinds = [RecordKind::Event, RecordKind::Task];
            kinds.map(|kind| rig.observer().scan(kind).unwrap())
        };
        let before = rows();
        assert_eq!(
            worker.take_in(),
            TakeIn::default(),
            "{bend:?}: the take-in acts on no row of the page"
        );
        assert!(locked(&store.bend).is_none(), "{bend:?}: the page was read");
        assert_eq!(
            rows(),
            before,
            "{bend:?}: every event and task stands as it was"
        );
        assert_eq!(
            worker.take_in().bound,
            2,
            "{bend:?}: the page is read again"
        );
        let cursor = Some(Key::Event(plain[1]));
        assert_eq!(
            *locked(&store.cursors),
            [None, cursor.clone(), cursor],
            "{bend:?}: the refused page advances no cursor"
        );
        let bound = plain.iter().map(|&id| rig.event(id).task.is_some());
        assert_eq!(
            bound.collect::<Vec<_>>(),
            [true, true, true, true, false],
            "{bend:?}"
        );
        assert_eq!(rig.event(foreign).task, None, "{bend:?}");
    }
}

#[test]
fn lost_ack_counts_the_durable_event_once() {
    let rig = Rig::new();
    let mut ports = rig.worker_ports().0;
    let intake = Arc::new(FailedAck {
        inner: ports.intake.clone(),
        acks: Mutex::default(),
    });
    ports.intake = intake.clone();
    let mut worker = worker(ports, vec![rig.source.clone()]);
    rig.ports.intake().push(&rig.source, arrival("unacked"));
    let took = worker.take_in();
    assert_eq!((took.stored, took.bound), (1, 1));
    let cursor = rig.row(&Key::SourceCursor(rig.source.clone()));
    let Record::SourceCursor(cursor) = cursor.into_record() else {
        panic!("a source cursor under a cursor key");
    };
    assert!(
        cursor.position > Position::START,
        "the stored cursor moved to the arrival's position"
    );
    let acked = (rig.source.clone(), cursor.position);
    assert_eq!(
        locked(&intake.acks).as_slice(),
        std::slice::from_ref(&acked),
        "the take-in acknowledged through the stored position, and the call failed"
    );
    let delivery = DeliveryId::new(rig.source.clone(), DeliveryKey::new("unacked").unwrap());
    let stored = rig.observer().event_by_delivery(&delivery).unwrap();
    let stored = stored.expect("the arrival whose acknowledgement failed is a stored event");
    let Record::Event(event) = stored.record() else {
        panic!("an event under a delivery id");
    };
    assert_eq!(event.status, EventStatus::Pending);
    assert!(event.task.is_some(), "the stored event is bound");
    assert_eq!(
        event.delivered_by,
        tod_core::records::DeliveredBy::Connection(
            tod_core::records::ConnectionId::new("intake").unwrap()
        ),
        "the event the worker's take-in stored holds the stamp"
    );
    assert_eq!(worker.take_in().stored, 0);
    assert_eq!(
        rig.observer().scan(RecordKind::Event).unwrap(),
        [stored],
        "the store holds the one event, as the first take-in stored and bound it"
    );
    assert_eq!(
        *locked(&intake.acks),
        [acked.clone(), acked],
        "the next take-in acknowledges through the same position"
    );
}

mod seeking_take_in {
    use super::*;
    use tod_core::verbs::HealthState;
    use tod_kernel::{EndCause, PassKind, SourceState};

    const STALE_MS: u64 = 60_000;
    const BOUND_MS: u64 = 937;
    const DEADLINE_MS: u64 = 1_500;

    fn rig(stale_after_ms: u64) -> Rig {
        let rig = Rig::new();
        let (mut cursor, _) = stored(&rig);
        cursor.stale_after_ms = stale_after_ms;
        rig.put(Record::SourceCursor(cursor));
        rig
    }

    fn seeker(rig: &Rig, ports: Ports, page: usize) -> Worker {
        let limits = RunLimits::new(200, DEADLINE_MS, PageLimit::new(page).unwrap());
        let sources = vec![rig.source.clone()];
        Worker::new(ports, Arc::new(InMemoryRunner::default()), sources, limits).unwrap()
    }

    fn hooked(rig: &Rig) -> (Ports, Arc<Hooked>) {
        let store = Hooked::over(rig.worker_store());
        let mut ports = rig.ports.worker().ports();
        ports.record_store = store.clone();
        (ports, store)
    }

    fn stored(rig: &Rig) -> (SourceCursor, u64) {
        let row = rig.row(&Key::SourceCursor(rig.source.clone()));
        let version = row.version();
        match row.into_record() {
            Record::SourceCursor(cursor) => (cursor, version),
            other => panic!("{other:?} under a cursor key"),
        }
    }

    fn check(rig: &Rig) -> (u64, Option<u64>) {
        let (cursor, version) = stored(rig);
        let past = |at: Timestamp| at.as_millis() - START;
        (version, cursor.checked_at.map(past))
    }

    fn set(rig: &Rig, millis: u64) {
        let at = Timestamp::from_millis(START + millis);
        rig.observer().set(at);
    }

    #[track_caller]
    fn reads(rig: &Rig, health: HealthState, state: SourceState) {
        let read = rig.kernel.intake_health(&rig.source).unwrap();
        let status = rig.kernel.status().unwrap();
        let states: Vec<_> = status.sources.iter().map(|row| row.state).collect();
        assert_eq!((read.state, states), (health, vec![state]));
        assert_eq!(status.alerts.is_empty(), health != HealthState::Stale);
    }

    #[test]
    fn a_seeking_pass_spares_the_commit_of_a_fresh_check_alone_and_each_other_take_in_commits() {
        let rig = rig(STALE_MS);
        let mut worker = seeker(&rig, rig.worker_ports().0, 1);
        let (version, before) = check(&rig);
        assert_eq!(before, None, "the source has no stored check");
        let past = BOUND_MS + 1;
        for (at, commits, kept) in [(0, 1, 0), (0, 1, 0), (BOUND_MS, 1, 0), (past, 2, past)] {
            set(&rig, at);
            assert_eq!(worker.pass().did, PassKind::Idle, "{at}");
            assert_eq!(check(&rig), (version + commits, Some(kept)), "{at}");
        }

        let event = rig.take_in(arrival("held"));
        rig.kernel.bind(event).unwrap().expect("a new task");
        assert_eq!(worker.pass().did, PassKind::Claimed);
        assert_eq!(worker.pass().did, PassKind::Started);
        let now = past + 1_000;
        set(&rig, now);
        rig.kernel.intake(&rig.source, 1).unwrap();
        let (version, fresh) = check(&rig);
        assert_eq!(fresh, Some(now), "a check of the held pass's own instant");
        assert_eq!(worker.pass().did, PassKind::Quiet);
        let held = (version + 1, Some(now));
        assert_eq!(check(&rig), held, "a take-in beside a run");

        let now = past + DEADLINE_MS;
        set(&rig, now);
        assert_eq!(worker.pass().did, PassKind::Ended(EndCause::Deadline));
        assert_eq!(check(&rig), held, "the pass that ends the run");
        rig.kernel.intake(&rig.source, 1).unwrap();
        let called = (version + 2, Some(now));
        assert_eq!(check(&rig), called, "a call of the verb");

        let last = rig.ports.intake().push(&rig.source, arrival("next"));
        assert_eq!(worker.pass().did, PassKind::Claimed);
        assert_eq!(stored(&rig).0.position, last);
        let taken = (version + 3, Some(now));
        assert_eq!(check(&rig), taken, "a pass behind an arrival");
    }

    #[test]
    fn the_bound_is_a_64th_of_the_cursor_s_own_staleness_in_whole_milliseconds() {
        let bounds = [(63, 0), (64, 1), (640, 10), (u64::MAX, (1 << 58) - 1)];
        for (stale, bound) in bounds {
            let rig = rig(stale);
            let mut worker = seeker(&rig, rig.worker_ports().0, 1);
            let (version, _) = check(&rig);
            let past = bound + 1;
            for (at, commits, kept) in [(0, 1, 0), (bound, 1, 0), (past, 2, past)] {
                set(&rig, at);
                assert_eq!(worker.pass().did, PassKind::Idle, "{stale}: {at}");
                let expected = (version + commits, Some(kept));
                assert_eq!(check(&rig), expected, "{stale}: {at}");
            }
        }
    }

    #[test]
    fn a_check_that_passes_the_bound_ahead_of_its_chunk_s_reading_is_stored_anew() {
        let rig = rig(STALE_MS);
        let (ports, store) = hooked(&rig);
        let mut worker = seeker(&rig, ports, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        let (version, _) = check(&rig);
        set(&rig, BOUND_MS);
        let clock = rig.worker_store();
        store.before_get(Key::SourceCursor(rig.source.clone()), move || {
            clock.set(Timestamp::from_millis(START + BOUND_MS + 1));
        });
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert_eq!(store.ran().before_get, 1, "the clock moved inside the pass");
        assert_eq!(check(&rig), (version + 1, Some(BOUND_MS + 1)));
    }

    #[test]
    fn a_check_dated_ahead_of_the_store_s_clock_is_stored_anew() {
        let rig = rig(STALE_MS);
        let mut worker = seeker(&rig, rig.worker_ports().0, 1);
        let (mut cursor, _) = stored(&rig);
        cursor.checked_at = Some(Timestamp::from_millis(START + STALE_MS));
        rig.put(Record::SourceCursor(cursor));
        let (version, _) = check(&rig);
        set(&rig, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert_eq!(check(&rig), (version + 1, Some(1)));
        assert_eq!(stored(&rig).0.position, Position::START);
    }

    #[test]
    fn a_check_ahead_of_the_clock_inside_the_bound_or_at_the_greatest_instant_is_stored_anew() {
        let greatest = u64::MAX - START - 1;
        for (stale, ahead) in [(STALE_MS, 1), (STALE_MS, BOUND_MS), (u64::MAX, greatest)] {
            let rig = rig(stale);
            let mut worker = seeker(&rig, rig.worker_ports().0, 1);
            set(&rig, 1);
            let (mut cursor, _) = stored(&rig);
            cursor.checked_at = Some(Timestamp::from_millis(START + 1 + ahead));
            rig.put(Record::SourceCursor(cursor));
            let (version, _) = check(&rig);
            assert_eq!(worker.pass().did, PassKind::Idle, "{ahead} ms ahead");
            assert_eq!(check(&rig), (version + 1, Some(1)), "{ahead} ms ahead");
        }
    }

    #[test]
    fn an_empty_chunk_behind_a_repeat_in_one_pass_spares_its_commit() {
        let rig = rig(STALE_MS);
        rig.leased_task("held");
        let (ports, store) = hooked(&rig);
        let mut worker = seeker(&rig, ports, 2);
        let (version, _) = check(&rig);
        let last = rig.ports.intake().push(&rig.source, arrival("held"));
        assert_eq!(worker.pass().did, PassKind::Idle);
        let chunks = store.reads(&Key::SourceCursor(rig.source.clone()));
        assert_eq!(chunks, 2, "the repeat's chunk and an empty one");
        assert_eq!(stored(&rig).0.position, last);
        assert_eq!(check(&rig), (version + 1, Some(0)));
        assert_eq!(store.commit_attempts(), [Ok(())]);
    }

    #[test]
    fn a_good_read_inside_the_bound_commits_and_clears_a_stored_failure() {
        let rig = rig(STALE_MS);
        let mut worker = seeker(&rig, rig.worker_ports().0, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        let (version, _) = check(&rig);
        set(&rig, 1);
        rig.ports.intake().fail_next_reads(&rig.source, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        let failed = stored(&rig).0.last_failure.expect("a stored failure");
        assert_eq!(failed.at().as_millis(), START + 1);
        assert_eq!(check(&rig), (version + 1, Some(0)), "the failure's commit");
        reads(&rig, HealthState::Unreadable, SourceState::Unreadable);
        set(&rig, 2);
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert_eq!(
            check(&rig),
            (version + 2, Some(2)),
            "the good check's commit"
        );
        assert_eq!(stored(&rig).0.last_failure, None);
        reads(&rig, HealthState::Quiet, SourceState::Quiet);
    }

    #[test]
    fn a_pass_that_spares_its_commit_acknowledges_through_the_stored_position() {
        let rig = rig(STALE_MS);
        rig.leased_task("held");
        let mut ports = rig.worker_ports().0;
        let intake = Arc::new(FailedAck {
            inner: ports.intake.clone(),
            acks: Mutex::default(),
        });
        ports.intake = intake.clone();
        let mut worker = seeker(&rig, ports, 1);
        let (version, _) = check(&rig);
        let position = stored(&rig).0.position;
        assert!(position > Position::START, "a stored delivery");
        set(&rig, BOUND_MS + 1);
        let acked = (rig.source.clone(), position);
        for passes in 1..=2 {
            assert_eq!(worker.pass().did, PassKind::Idle, "pass {passes}");
            let one_commit = (version + 1, Some(BOUND_MS + 1));
            assert_eq!(check(&rig), one_commit, "pass {passes}");
            assert_eq!(*locked(&intake.acks), vec![acked.clone(); passes]);
        }
    }

    #[test]
    fn an_hour_of_seeking_passes_with_nothing_unread_reads_quiet_and_then_stale_as_before() {
        let rig = rig(STALE_MS);
        let mut worker = seeker(&rig, rig.worker_ports().0, 1);
        let (mut version, _) = check(&rig);
        let mut now = 0;
        for (passes, step, commits, oldest) in [(60_000, 10, 639, 940), (600, 5_000, 600, 5_270)] {
            let mut most = 0;
            for _ in 0..passes {
                now += step;
                set(&rig, now);
                reads(&rig, HealthState::Quiet, SourceState::Quiet);
                let kept = check(&rig).1;
                most = most.max(kept.map_or(0, |kept| now - kept));
                assert_eq!(worker.pass().did, PassKind::Idle, "{now}");
                let kept = check(&rig).1.expect("a stored check");
                assert!(now - kept <= BOUND_MS, "a check of {kept} at {now}");
                reads(&rig, HealthState::Quiet, SourceState::Quiet);
            }
            let counted = check(&rig).0 - version;
            version += counted;
            assert_eq!((counted, most), (commits, oldest), "passes {step} ms apart");
        }
        set(&rig, now + STALE_MS);
        reads(&rig, HealthState::Quiet, SourceState::Quiet);
        set(&rig, now + STALE_MS + 1);
        reads(&rig, HealthState::Stale, SourceState::Stale);
    }

    #[test]
    fn a_position_that_another_reader_acknowledged_is_committed_inside_the_bound() {
        let rig = rig(STALE_MS);
        let mut worker = seeker(&rig, rig.worker_ports().0, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        let (version, _) = check(&rig);
        assert_eq!(stored(&rig).0.position, Position::START);
        let last = rig.ports.intake().push(&rig.source, arrival("gone"));
        rig.ports.intake().ack(&rig.source, last).unwrap();
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert_eq!(check(&rig), (version + 1, Some(0)));
        assert_eq!(stored(&rig).0.position, last);
        assert_eq!(rig.observer().scan(RecordKind::Event).unwrap(), []);
    }

    #[test]
    fn a_failed_read_beside_a_peer_s_spared_commit_is_stored_until_the_peer_s_next_pass() {
        let rig = rig(STALE_MS);
        let (ports, store) = hooked(&rig);
        let mut worker = seeker(&rig, ports, 1);
        let peer = Arc::new(Mutex::new(seeker(&rig, rig.worker_ports().0, 1)));
        assert_eq!(worker.pass().did, PassKind::Idle);
        let (version, _) = check(&rig);

        set(&rig, 1);
        rig.ports.intake().fail_next_reads(&rig.source, 1);
        let beside = Arc::clone(&peer);
        store.before_commit(move || {
            assert_eq!(locked(&beside).pass().did, PassKind::Idle);
        });
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert_eq!(store.ran().before_commit, 1, "the peer's pass ran");
        assert_eq!(check(&rig), (version + 1, Some(0)), "the failure's commit");
        let failed = stored(&rig).0.last_failure.expect("a stored failure");
        assert_eq!(failed.at().as_millis(), START + 1);
        reads(&rig, HealthState::Unreadable, SourceState::Unreadable);

        assert_eq!(locked(&peer).pass().did, PassKind::Idle);
        assert_eq!(check(&rig), (version + 2, Some(1)), "the peer's commit");
        assert_eq!(stored(&rig).0.last_failure, None);
        reads(&rig, HealthState::Quiet, SourceState::Quiet);
    }

    #[test]
    fn a_failure_stored_behind_a_peer_s_cursor_read_stands_until_the_peer_s_next_pass() {
        let rig = rig(STALE_MS);
        let (ports, store) = hooked(&rig);
        let mut peer = seeker(&rig, ports, 1);
        let failing = Arc::new(Mutex::new(seeker(&rig, rig.worker_ports().0, 1)));
        assert_eq!(peer.pass().did, PassKind::Idle);
        let (version, _) = check(&rig);

        set(&rig, 1);
        rig.ports.intake().fail_next_reads(&rig.source, 1);
        let (seen, beside) = (rig.worker_store(), Arc::clone(&failing));
        let cursor = Key::SourceCursor(rig.source.clone());
        let key = cursor.clone();
        store.after_get(cursor, move || {
            assert_eq!(locked(&beside).pass().did, PassKind::Idle);
            let row = seen.get(&key).unwrap().expect("the cursor's row");
            assert_eq!(row.version(), version + 1, "the failure's commit");
        });
        assert_eq!(peer.pass().did, PassKind::Idle);
        assert_eq!(store.ran().after_get, 1, "the failing pass ran");
        assert_eq!(check(&rig), (version + 1, Some(0)), "no commit of the peer");
        let failed = stored(&rig).0.last_failure.expect("a stored failure");
        assert_eq!(failed.at().as_millis(), START + 1);
        reads(&rig, HealthState::Unreadable, SourceState::Unreadable);

        assert_eq!(peer.pass().did, PassKind::Idle);
        assert_eq!(check(&rig), (version + 2, Some(1)), "the peer's commit");
        assert_eq!(stored(&rig).0.last_failure, None);
        reads(&rig, HealthState::Quiet, SourceState::Quiet);
    }

    #[test]
    fn each_source_of_one_seeking_pass_is_judged_by_its_own_cursor() {
        let rig = rig(STALE_MS);
        let side = source(&rig, "z-side");
        let limits = RunLimits::new(200, DEADLINE_MS, PageLimit::new(1).unwrap());
        let sources = vec![rig.source.clone(), side.clone()];
        let runner = Arc::new(InMemoryRunner::default());
        let mut worker = Worker::new(rig.worker_ports().0, runner, sources, limits).unwrap();
        let row = |of: &SourceId| rig.row(&Key::SourceCursor(of.clone()));
        let versions = || [&rig.source, &side].map(|of| row(of).version());
        let failed = || match row(&side).into_record() {
            Record::SourceCursor(cursor) => cursor.last_failure.is_some(),
            other => panic!("{other:?} under a cursor key"),
        };
        rig.kernel.intake(&side, 1).unwrap();
        let [first, second] = versions();
        let past = STALE_AFTER_MS / 64 + 1;
        for (at, failures, commits, scene) in [
            (0, 0, [1, 0], "the first source has no check"),
            (past, 0, [1, 1], "the second check is past its bound"),
            (past + 1, 1, [1, 2], "the second source's read fails"),
            (past + 2, 0, [1, 3], "the second source reads well again"),
        ] {
            set(&rig, at);
            rig.ports.intake().fail_next_reads(&side, failures);
            assert_eq!(worker.pass().did, PassKind::Idle, "{scene}");
            let expected = [first + commits[0], second + commits[1]];
            assert_eq!(versions(), expected, "{scene}");
            assert_eq!(failed(), failures == 1, "{scene}");
        }
    }

    #[test]
    fn a_loop_that_stops_behind_a_spared_commit_reads_stale_from_the_stored_check() {
        let rig = rig(STALE_MS);
        let mut worker = seeker(&rig, rig.worker_ports().0, 1);
        set(&rig, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        let kept = check(&rig);
        assert_eq!(kept.1, Some(1));
        set(&rig, 1 + BOUND_MS);
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert_eq!(check(&rig), kept, "the last pass spares its commit");
        let status = rig.kernel.status().unwrap();
        let shown = status.sources[0].health.checked_at.expect("a good check");
        let age = status.at.as_millis() - shown.as_millis();
        assert_eq!(age, BOUND_MS, "the status word's age of the check");
        set(&rig, 1 + STALE_MS);
        reads(&rig, HealthState::Quiet, SourceState::Quiet);
        set(&rig, 1 + STALE_MS + 1);
        reads(&rig, HealthState::Stale, SourceState::Stale);
    }

    #[test]
    fn a_run_claimed_behind_a_spared_commit_counts_its_source_s_staleness_from_the_older_check() {
        let fits = (1_280, 20, HealthState::Busy, SourceState::Busy);
        let short = (1_010, 15, HealthState::Stale, SourceState::Stale);
        for (stale, bound, health, state) in [fits, short] {
            let rig = rig(stale);
            let mut worker = seeker(&rig, rig.worker_ports().0, 1);
            let event = rig.take_in(arrival("held"));
            rig.kernel.bind(event).unwrap().expect("a new task");
            let kept = check(&rig);
            set(&rig, bound);
            assert_eq!(worker.pass().did, PassKind::Claimed);
            assert_eq!(check(&rig), kept, "{stale}: the claiming pass");
            assert_eq!(worker.pass().did, PassKind::Started);
            let due = bound + 1_000;
            set(&rig, due);
            reads(&rig, health, state);
            assert_eq!(worker.pass().did, PassKind::Quiet);
            let taken = (kept.0 + 1, Some(due));
            assert_eq!(check(&rig), taken, "{stale}: the take-in beside the run");
            reads(&rig, HealthState::Busy, SourceState::Busy);
        }
    }

    #[test]
    fn a_stored_refusal_with_nothing_unread_is_committed_and_cleared_inside_the_bound() {
        use tod_core::records::IntakeFailure;
        let rig = rig(STALE_MS);
        let mut worker = seeker(&rig, rig.worker_ports().0, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        let (mut cursor, _) = stored(&rig);
        let detail = "the arrival is too large to store or to bind";
        let refused = PortError::new(PortErrorKind::Refused, detail);
        cursor.last_failure = Some(IntakeFailure::new(rig.at(), refused));
        rig.put(Record::SourceCursor(cursor));
        rig.kernel.intake(&rig.source, 0).unwrap();
        let (kept, version) = stored(&rig);
        let refusal = kept.last_failure.is_some();
        assert!(
            refusal,
            "the verb with a `max` of 0 keeps the kernel's refusal"
        );
        assert_eq!(kept.checked_at, Some(rig.at()), "a check of this instant");
        assert_eq!(worker.pass().did, PassKind::Idle);
        assert_eq!(check(&rig), (version + 1, Some(0)));
        assert_eq!(stored(&rig).0.last_failure, None);
    }

    #[test]
    fn a_check_that_passes_the_bound_inside_its_chunk_s_read_is_stored_at_the_reading_behind_it() {
        struct Moved {
            inner: Arc<dyn Intake>,
            clock: Mutex<Option<Box<dyn FnOnce() + Send>>>,
        }
        impl Intake for Moved {
            fn read(
                &self,
                source: &SourceId,
                after: Position,
                max: usize,
            ) -> Result<Batch, PortError> {
                if let Some(moved) = locked(&self.clock).take() {
                    moved();
                }
                self.inner.read(source, after, max)
            }
            fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
                self.inner.ack(source, through)
            }
            fn last(&self, source: &SourceId) -> Result<Position, PortError> {
                self.inner.last(source)
            }
        }
        let rig = rig(STALE_MS);
        let mut ports = rig.worker_ports().0;
        let intake = Arc::new(Moved {
            inner: ports.intake.clone(),
            clock: Mutex::default(),
        });
        ports.intake = intake.clone();
        let mut worker = seeker(&rig, ports, 1);
        assert_eq!(worker.pass().did, PassKind::Idle);
        let (version, _) = check(&rig);
        set(&rig, BOUND_MS);
        let clock = rig.worker_store();
        let past = Timestamp::from_millis(START + BOUND_MS + 1);
        *locked(&intake.clock) = Some(Box::new(move || clock.set(past)));
        assert_eq!(worker.pass().did, PassKind::Idle);
        let moved = locked(&intake.clock).is_none();
        assert!(moved, "the clock moved inside the read");
        assert_eq!(check(&rig), (version + 1, Some(BOUND_MS + 1)));
    }
}

#[test]
fn peer_binding_after_page_read_counts_only_for_peer() {
    let rig = Rig::new();
    let event = rig.take_in(arrival("raced"));
    let store = Hooked::over(rig.worker_store());
    let peer = rig.other_worker();
    store.before_get(Key::Event(event), move || {
        assert!(peer.bind(event).unwrap().is_some());
    });
    let mut ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    assert_eq!(worker(ports, vec![rig.source.clone()]).take_in().bound, 0);
    assert_eq!(store.ran().before_get, 1);
}

#[test]
fn full_pages_after_one_failed_count_revisit_the_paused_event() {
    let rig = Rig::new();
    let first = rig.take_in(arrival("first"));
    let mut scope = Scope::store(rig.at());
    scope.paused_at = Some(rig.at());
    rig.put(Record::Scope(scope.clone()));
    let store = Hooked::over(rig.worker_store());
    let mut ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    let mut worker = worker(ports, vec![rig.source.clone()]);
    store.fail_next_read(PortErrorKind::Unavailable);
    assert_eq!(worker.take_in().bound, 0);
    assert_eq!(store.ran().read_faults, 1);
    let entry = IndexEntry::PendingSource(rig.source.clone());
    let mut pages = store.page_reads();
    pages.retain(|(read, _)| *read == entry);
    assert_eq!(
        pages,
        [(entry, 1)],
        "the pass whose count failed reads its source's page"
    );
    assert_eq!(
        store.reads(&Key::Event(first)),
        1,
        "the pass whose count failed offers the page's event to bind"
    );
    scope.paused_at = None;
    rig.put(Record::Scope(scope));
    let mut revisited = vec![];
    for n in 1..=4 {
        rig.ports.clock().set(Timestamp::from_millis(START + n));
        rig.take_in(arrival(&format!("later-{n}")));
        worker.take_in();
        revisited.push(rig.event(first).task.is_some());
    }
    assert_eq!(
        revisited,
        [false, false, true, true],
        "the failed pass left its scan past the paused event, and the third pass reads the first page again"
    );
    assert!(rig.event(first).task.is_some());
}

#[test]
fn a_cancelled_task_row_with_half_a_lease_retires_no_event() {
    let at = Timestamp::from_millis(START);
    let holder = WorkerId::mint(at, 9).unwrap();
    for half in [(Some(holder), None), (None, Some(at))] {
        let rig = Rig::new();
        let event = rig.take_in(arrival("goal"));
        let id = rig.kernel.bind(event).unwrap().expect("a new task");
        rig.kernel.cancel_task(id).unwrap();
        let mut task = rig.task(id).0;
        (task.lease_holder, task.lease_expires_at) = half;
        assert!(!task.is_well_formed(), "{half:?}");
        rig.put(Record::Task(task.clone()));
        let mut worker = worker(rig.worker_ports().0, vec![rig.source.clone()]);
        let pending = rig.row(&Key::Event(event));
        assert_eq!(worker.take_in().retired, 0, "{half:?}");
        assert_eq!(
            rig.row(&Key::Event(event)),
            pending,
            "{half:?}: the event stays pending at its version"
        );
        (task.lease_holder, task.lease_expires_at) = (Some(holder), Some(at));
        rig.put(Record::Task(task));
        assert_eq!(
            worker.take_in().retired,
            1,
            "{half:?}: a cancelled row with both lease fields is evidence"
        );
        assert_eq!(rig.event(event).status, EventStatus::Handled, "{half:?}");
    }
}

fn hidden_completion(rig: &Rig) -> (SourceId, CorrelationId, EventId, TaskId) {
    hidden_behind(rig, 1)
}

/// A due wait of a leased task. Its one eligible completion sorts behind `pages` full correlation pages of
/// pending events bound to another task.
fn hidden_behind(rig: &Rig, pages: usize) -> (SourceId, CorrelationId, EventId, TaskId) {
    let lease = rig.leased_task("waiting");
    let other = rig.leased_task("other");
    let id = rig.correlation();
    rig.kernel
        .register_wait(&lease, wait_on(id, START))
        .unwrap();
    let (side, event) = hide_completion(rig, id, lease.task, other.task, pages);
    (side, id, event, other.task)
}

fn hide_completion(
    rig: &Rig,
    id: CorrelationId,
    waiting: TaskId,
    other: TaskId,
    pages: usize,
) -> (SourceId, EventId) {
    for n in 0..pages * PageLimit::MAX.get() {
        rig.take_in(
            arrival(&format!("wrong-{n}"))
                .with_correlation_id(id)
                .with_task(other),
        );
    }
    let side = source(rig, "side");
    rig.ports.clock().set(Timestamp::from_millis(START + 1));
    rig.ports.intake().push(
        &side,
        arrival("right").with_task(waiting).with_correlation_id(id),
    );
    let event = rig.kernel.intake(&side, 1).unwrap().stored[0];
    (side, event)
}

/// The page contains `PageLimit::MAX.get() + 1` rows in ascending key order. Its cursor is `None`, or with
/// `behind` the last key of the id's full first page. With `apart` every row is bound to that task, and the
/// completion sorts behind the page.
fn long_page(
    rig: &Rig,
    id: CorrelationId,
    completion: EventId,
    behind: bool,
    apart: Option<TaskId>,
) -> (Option<EventId>, Vec<Versioned>) {
    let read = |after| {
        let page = rig
            .observer()
            .pending_events_by_correlation(id, after, PageLimit::MAX);
        page.unwrap()
    };
    let last_of = |page: &[Versioned]| match page.last().map(|row| row.record().key()) {
        Some(Key::Event(last)) => last,
        other => panic!("{other:?} ends a full page of the id's pending events"),
    };
    let cursor = behind.then(|| {
        let first = read(None);
        assert_eq!(
            first.len(),
            PageLimit::MAX.get(),
            "the id's first page is full"
        );
        last_of(&first)
    });
    let mut long = read(cursor);
    let rest = read(Some(last_of(&long)));
    let Some(apart) = apart else {
        long.extend(rest);
        assert_eq!(long.len(), PageLimit::MAX.get() + 1);
        assert_eq!(
            long.last().map(|row| row.record().key()),
            Some(Key::Event(completion)),
            "the page's one eligible completion stands last"
        );
        return (cursor, long);
    };
    long.extend(rest.into_iter().take(1));
    assert_eq!(long.len(), PageLimit::MAX.get() + 1);
    let bound_apart =
        |row: &Versioned| matches!(row.record(), Record::Event(event) if event.task == Some(apart));
    assert!(
        long.iter().all(bound_apart),
        "every row of the page is bound to the other task"
    );
    assert!(
        last_of(&long) < completion,
        "the wait's completion sorts behind the page"
    );
    (cursor, long)
}

fn hidden_first(rig: &Rig, id: CorrelationId) -> EventId {
    let page = rig
        .observer()
        .pending_events_by_correlation(id, None, PageLimit::new(1).unwrap());
    match page.unwrap()[0].record().key() {
        Key::Event(first) => first,
        other => panic!("{other:?} in a correlation page"),
    }
}

#[test]
fn failed_offer_outside_due_lookup_retries_before_timeout() {
    let rig = Rig::new();
    let (side, id, _, _) = hidden_completion(&rig);
    rig.ports.clock().set(Timestamp::from_millis(START + 2));
    rig.ports.intake().push(&side, arrival("second-page"));
    rig.kernel.intake(&side, 1).unwrap();
    assert_eq!(
        rig.kernel.next_work(PageLimit::MAX).unwrap().due[0].offer,
        Settlement::Timeout
    );
    let store = Hooked::over(rig.worker_store());
    let wait = Record::Wait(rig.wait(id));
    let conflicts: Vec<_> = (0..8).map(|_| peer_put(&rig, wait.clone())).collect();
    let hooks = store.clone();
    store.before_get(Key::Wait(id), move || {
        for conflict in conflicts {
            hooks.before_commit(conflict);
        }
    });
    let mut ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    let mut worker = worker(ports, vec![side]);
    let first = worker.take_in();
    assert_eq!(store.ran().before_commit, 8);
    assert_eq!(
        (first.offered, first.settled, rig.wait(id).state),
        (1, 0, WaitState::Open)
    );
    let next = worker.take_in();
    assert_eq!(
        (next.offered, next.settled, rig.wait(id).state),
        (1, 1, WaitState::Completed)
    );
}

#[test]
fn repeated_completion_fault_leaves_other_work_running() {
    for fail_bind in [false, true] {
        let rig = Rig::new();
        let (side, id, completion, cancelled) = hidden_completion(&rig);
        let independent = rig.leased_task("independent");
        let due = rig.correlation();
        rig.kernel
            .register_wait(&independent, wait_on(due, START + 1))
            .unwrap();
        rig.ports
            .record_store()
            .set(Timestamp::from_millis(START + 1));
        rig.kernel.cancel_task(cancelled).unwrap();
        let mut ports = rig.worker_ports().0;
        let store = Arc::new(KeyFault {
            store: ports.record_store.clone(),
            blocked: Mutex::default(),
            faults: Mutex::default(),
        });
        ports.record_store = store.clone();
        let mut worker = worker(ports, vec![side.clone()]);
        let mut later = vec![];
        for (n, arrival) in [
            arrival("ordinary"),
            arrival("cancelled").with_task(cancelled),
        ]
        .into_iter()
        .enumerate()
        {
            rig.ports
                .clock()
                .set(Timestamp::from_millis(START + 2 + n as u64));
            rig.ports.intake().push(&side, arrival);
            later.push(rig.kernel.intake(&side, 1).unwrap().stored[0]);
        }
        let key = if fail_bind {
            Key::Event(completion)
        } else {
            Key::Wait(id)
        };
        locked(&store.blocked).push(key);
        for _ in 1..=8 {
            worker.take_in();
            assert_eq!(rig.wait(id).state, WaitState::Open);
        }
        assert!(*locked(&store.faults) > 1);
        assert!(rig.event(later[0]).task.is_some());
        assert_eq!(rig.event(later[1]).status, EventStatus::Handled);
        assert_eq!(rig.wait(due).state, WaitState::TimedOut);
        locked(&store.blocked).clear();
        for _ in 0..4 {
            worker.take_in();
        }
        assert_eq!(rig.wait(id).state, WaitState::Completed);
    }
}

#[test]
fn fresh_worker_finishes_a_correlation_walk_before_timing_out() {
    for matches in [true, false] {
        let rig = Rig::new();
        let (_, id, completion, other) = hidden_completion(&rig);
        if !matches {
            let mut row = rig.event(completion);
            row.task = Some(other);
            rig.put(Record::Event(row));
        }
        let mut worker = worker(rig.worker_ports().0, vec![]);
        assert_eq!(worker.take_in().settled, 0);
        assert_eq!(rig.wait(id).state, WaitState::Open);
        assert_eq!(worker.take_in().settled, 1);
        assert_eq!(
            rig.wait(id).state,
            if matches {
                WaitState::Completed
            } else {
                WaitState::TimedOut
            }
        );
    }
}

#[test]
fn observed_completion_behind_the_correlation_cursor_invalidates_the_walk() {
    let rig = Rig::new();
    let (side, id, high, wrong_task) = hidden_completion(&rig);
    let mut high = rig.event(high);
    let owner = high.task.unwrap();
    high.task = Some(wrong_task);
    rig.put(Record::Event(high));
    let first = rig
        .worker_store()
        .pending_events_by_correlation(id, None, PageLimit::MAX)
        .unwrap();
    let Record::Event(mut low) = first[0].record().clone() else {
        panic!("pending event")
    };
    let earlier = low.id;
    let store = Hooked::over(rig.worker_store());
    let mut ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    let mut worker = worker(ports, vec![side.clone()]);
    store.fail_read_of(
        IndexEntry::PendingSource(side.clone()),
        PortErrorKind::Unavailable,
    );
    assert_eq!(worker.take_in().settled, 0);
    low.task = Some(owner);
    low.delivery_id = DeliveryId::new(side.clone(), low.delivery_id.key().clone());
    rig.put(Record::Event(low));
    let wait = Record::Wait(rig.wait(id));
    let conflicts: Vec<_> = (0..8).map(|_| peer_put(&rig, wait.clone())).collect();
    let hooks = store.clone();
    store.before_get(Key::Wait(id), move || {
        for conflict in conflicts {
            hooks.before_commit(conflict);
        }
    });
    assert_eq!(worker.take_in().settled, 0);
    assert_eq!(store.ran().before_commit, 8);
    for _ in 0..4 {
        store.fail_read_of(
            IndexEntry::PendingSource(side.clone()),
            PortErrorKind::Unavailable,
        );
        worker.take_in();
    }
    assert_eq!(rig.wait(id).state, WaitState::Completed);
    assert_eq!(rig.event(earlier).status, EventStatus::Handled);
}

#[test]
fn a_failed_due_walk_keeps_the_observed_completion() {
    let last = PageLimit::MAX.get() - 1;
    for (fault, row) in [
        (DueBend::Clock, 0),
        (DueBend::Fails, 0),
        (DueBend::Fails, last),
    ] {
        let rig = Rig::new();
        let (side, id, high, wrong_task) = hidden_completion(&rig);
        let mut high = rig.event(high);
        let owner = high.task.unwrap();
        high.task = Some(wrong_task);
        rig.put(Record::Event(high));
        let first = rig
            .worker_store()
            .pending_events_by_correlation(id, None, PageLimit::MAX)
            .unwrap();
        let Record::Event(mut low) = first[row].record().clone() else {
            panic!("pending event")
        };
        let earlier = low.id;
        let hooked = Hooked::over(rig.worker_store());
        let store = Arc::new(BentDue {
            store: hooked.clone(),
            bend: Mutex::default(),
            cursors: Mutex::default(),
            correlated: Mutex::default(),
        });
        let mut ports = rig.ports.worker().ports();
        ports.record_store = store.clone();
        let mut worker = worker(ports, vec![side.clone()]);
        hooked.fail_read_of(
            IndexEntry::PendingSource(side.clone()),
            PortErrorKind::Unavailable,
        );
        assert_eq!(
            worker.take_in().settled,
            0,
            "{fault:?}: the first walk ends behind a full correlation page with no match"
        );
        low.task = Some(owner);
        low.delivery_id = DeliveryId::new(side.clone(), low.delivery_id.key().clone());
        rig.put(Record::Event(low));
        let wait = Record::Wait(rig.wait(id));
        let conflicts: Vec<_> = (0..8).map(|_| peer_put(&rig, wait.clone())).collect();
        let (hooks, armed) = (hooked.clone(), store.clone());
        hooked.before_get(Key::Wait(id), move || {
            for conflict in conflicts {
                hooks.before_commit(conflict);
            }
            *locked(&armed.bend) = Some(fault);
        });
        let failed = worker.take_in();
        assert_eq!(
            (failed.offered, failed.settled),
            (1, 0),
            "{fault:?}: the source page offers the completion and its settlement is contended"
        );
        assert_eq!(hooked.ran().before_commit, 8, "{fault:?}");
        assert!(
            locked(&store.bend).is_none(),
            "{fault:?}: the due walk of the same take-in failed"
        );
        let reads = usize::from(matches!(fault, DueBend::Fails));
        assert_eq!(
            locked(&store.cursors).len(),
            1 + reads,
            "{fault:?}: the failed walk settles no page"
        );
        assert_eq!(rig.wait(id).state, WaitState::Open, "{fault:?}");
        let next = worker.take_in();
        assert_eq!(
            rig.wait(id).state,
            WaitState::Completed,
            "{fault:?}, row {row}: the search starts again at the first correlation page"
        );
        assert_eq!(
            (next.offered, next.settled),
            (2, 1),
            "{fault:?}: the source page moved on to the other task's event, and the due walk offers the completion"
        );
        assert_eq!(rig.event(earlier).status, EventStatus::Handled, "{fault:?}");
    }
}

#[test]
fn a_saved_position_serves_its_own_wait_alone() {
    let rig = Rig::new();
    let (_, held, _, _) = hidden_completion(&rig);
    let mut worker = worker(rig.worker_ports().0, vec![]);
    assert_eq!(
        worker.take_in(),
        TakeIn::default(),
        "the walk saves its position behind a full correlation page with no match"
    );
    let lease = rig.leased_task("sooner");
    let sooner = rig.correlation();
    rig.kernel
        .register_wait(&lease, wait_on(sooner, START - 1))
        .unwrap();
    let early = arrival("early").with_correlation_id(sooner);
    rig.ports.intake().push(&rig.source, early);
    let early = rig.other_worker().intake(&rig.source, 1).unwrap().stored[0];
    assert!(
        early < hidden_first(&rig, held),
        "the completion of the wait that is due sooner sorts ahead of the saved position"
    );
    let took = worker.take_in();
    assert_eq!(
        (took.offered, took.settled),
        (1, 1),
        "the search for the wait that is due sooner starts at its first page"
    );
    assert_eq!(rig.wait(sooner).state, WaitState::Completed);
    assert_eq!(rig.event(early).status, EventStatus::Handled);
    for _ in 0..2 {
        worker.take_in();
    }
    assert_eq!(rig.wait(held).state, WaitState::Completed);
}

#[test]
fn a_deferred_wait_releases_the_due_slot_while_its_offer_keeps_failing() {
    let rig = Rig::new();
    let (side, id, _, _) = hidden_completion(&rig);
    let independent = rig.leased_task("independent");
    let due = rig.correlation();
    rig.kernel
        .register_wait(&independent, wait_on(due, START + 1))
        .unwrap();
    rig.ports
        .record_store()
        .set(Timestamp::from_millis(START + 1));
    let mut ports = rig.worker_ports().0;
    let store = Arc::new(KeyFault {
        store: ports.record_store.clone(),
        blocked: Mutex::new(vec![Key::Wait(id)]),
        faults: Mutex::default(),
    });
    ports.record_store = store.clone();
    let mut worker = worker(ports, vec![side]);
    for pass in 1..=3 {
        let took = worker.take_in();
        assert_eq!(
            (took.offered, rig.wait(id).state),
            (1, WaitState::Open),
            "pass {pass}: the source page offers its one completion again, and the wait's row is unreadable"
        );
    }
    assert!(*locked(&store.faults) >= 3);
    assert_eq!(
        rig.wait(due).state,
        WaitState::TimedOut,
        "the third walk reads past the deferred wait and times out the wait behind it"
    );
}

struct Unread {
    rig: Rig,
    waiting: TaskId,
    other: TaskId,
    id: CorrelationId,
    event: EventId,
    peer: (InMemoryPorts, Kernel),
    hooked: Arc<Hooked>,
    store: Arc<KeyFault>,
    worker: Worker,
    faults: usize,
}

impl Unread {
    fn new(owner: impl FnOnce(TaskId, TaskId) -> Option<TaskId>) -> Self {
        let rig = Rig::new();
        let lease = rig.leased_task("waiting");
        let other = rig.leased_task("other").task;
        let id = rig.correlation();
        let park = Step::new(vec![], vec![wait_on(id, START)], vec![], StepEnd::Park);
        rig.kernel.commit_step(&lease, park).unwrap();
        let side = source(&rig, "side");
        let mut unread = arrival("unread").with_correlation_id(id);
        if let Some(task) = owner(lease.task, other) {
            unread = unread.with_task(task);
        }
        rig.ports.intake().push(&side, unread);
        let event = rig.kernel.intake(&side, 1).unwrap().stored[0];
        let peer = rig.ports.worker();
        let minter = Kernel::new(peer.ports(), WorkerId::mint(rig.at(), rig.draw()).unwrap());
        let hooked = Hooked::over(rig.worker_store());
        let store = Arc::new(KeyFault {
            store: hooked.clone(),
            blocked: Mutex::new(vec![Key::Event(event)]),
            faults: Mutex::default(),
        });
        let mut ports = rig.ports.worker().ports();
        ports.record_store = store.clone();
        let limits = RunLimits::new(200, 600_000, PageLimit::new(2).unwrap());
        let runner = Arc::new(InMemoryRunner::default());
        let worker = Worker::new(ports, runner, vec![side], limits).unwrap();
        Self {
            rig,
            waiting: lease.task,
            other,
            id,
            event,
            peer: (peer, minter),
            hooked,
            store,
            worker,
            faults: 0,
        }
    }

    fn take_in(&mut self, pass: usize) -> TakeIn {
        let took = self.worker.take_in();
        let before = std::mem::replace(&mut self.faults, *locked(&self.store.faults));
        assert!(
            self.faults > before,
            "pass {pass}: the read of the unread event failed"
        );
        took
    }

    fn arrives(&self, key: &str, minted_at: u64, task: Option<TaskId>) -> EventId {
        let (ports, minter) = &self.peer;
        ports.clock().set(Timestamp::from_millis(minted_at));
        let mut arrival = arrival(key).with_correlation_id(self.id);
        if let Some(task) = task {
            arrival = arrival.with_task(task);
        }
        self.rig.ports.intake().push(&self.rig.source, arrival);
        minter.intake(&self.rig.source, 1).unwrap().stored[0]
    }

    fn completed_by(&self, completion: EventId, unread: Option<TaskId>) {
        assert_eq!(self.rig.wait(self.id).state, WaitState::Completed);
        let completion = self.rig.event(completion);
        assert_eq!(
            (completion.status, completion.task),
            (EventStatus::Handled, Some(self.waiting))
        );
        assert_eq!(self.rig.task(self.waiting).0.state, TaskState::Pending);
        let stored = self.rig.event(self.event);
        assert_eq!(
            (stored.status, stored.task),
            (EventStatus::Pending, unread),
            "the unread event stands as stored"
        );
    }
}

#[test]
fn a_deferred_id_is_offered_the_completion_its_search_finds() {
    for own in [false, true] {
        let mut fx = Unread::new(|waiting, _| own.then_some(waiting));
        for pass in 1..=3 {
            assert_eq!(
                fx.take_in(pass),
                TakeIn::default(),
                "{own}, pass {pass}: an unread event that could complete the wait gets no timeout, and the due walk offers it no second time"
            );
            assert_eq!(
                fx.rig.wait(fx.id).state,
                WaitState::Open,
                "{own}, pass {pass}"
            );
        }

        let taken = fx.arrives("taken", 1, None);
        let mut rebound = fx.rig.event(taken);
        rebound.task = Some(fx.other);
        let rebind = peer_put(&fx.rig, Record::Event(rebound));
        fx.hooked.before_get(Key::Event(taken), rebind);
        let took = fx.take_in(4);
        assert_eq!(
            fx.hooked.ran().before_get,
            1,
            "{own}: a peer bound the found event to the other task ahead of its offer"
        );
        assert_eq!(
            (took.offered, took.settled),
            (1, 0),
            "{own}: the offer is refused, and the deferred id gets no timeout behind it"
        );
        assert_eq!(fx.rig.wait(fx.id).state, WaitState::Open, "{own}");

        let right = fx.arrives("right", 2, None);
        let took = fx.take_in(5);
        assert_eq!(
            (took.offered, took.bound, took.settled),
            (1, 1, 1),
            "{own}: the due walk offers the completion of a source the worker does not list"
        );
        fx.completed_by(right, own.then_some(fx.waiting));
    }
}

#[test]
fn an_unread_event_of_another_task_withholds_no_timeout() {
    let mut fx = Unread::new(|_, other| Some(other));
    let mut want = TakeIn::default();
    want.settled = 1;
    let took = fx.take_in(1);
    assert_eq!(
        (took.offered, took.settled),
        (0, 1),
        "an event bound to another task cannot complete the wait, so its failed read withholds no timeout"
    );
    assert_eq!(
        took, want,
        "the take-in times the wait out and stores, binds, offers and retires nothing"
    );
    assert_eq!(fx.rig.wait(fx.id).state, WaitState::TimedOut);
    assert_eq!(fx.rig.task(fx.waiting).0.state, TaskState::Pending);
    let unread = fx.rig.event(fx.event);
    assert_eq!(
        (unread.status, unread.task),
        (EventStatus::Pending, Some(fx.other)),
        "the other task's event stands as stored"
    );
}

#[test]
fn an_unread_event_of_another_id_withholds_no_timeout() {
    let mut fx = Unread::new(|_, _| None);
    let lease = fx.rig.leased_task("second");
    let due = fx.rig.correlation();
    fx.rig
        .kernel
        .register_wait(&lease, wait_on(due, START))
        .unwrap();
    let unread = fx.rig.event(fx.event);
    assert_eq!(
        (unread.task, unread.compartment),
        (None, fx.rig.wait(due).compartment),
        "the unread event is unbound and stands in the second wait's compartment"
    );
    let took = fx.take_in(1);
    assert_eq!(
        (took.offered, took.settled),
        (0, 1),
        "an event of the first wait's id withholds the timeout of that wait alone"
    );
    assert_eq!(fx.rig.wait(due).state, WaitState::TimedOut);
    assert_eq!(fx.rig.wait(fx.id).state, WaitState::Open);
    assert_eq!(
        fx.rig.event(fx.event),
        unread,
        "the unread event stands as stored"
    );
}

#[test]
fn a_completion_behind_a_full_page_is_reached_while_an_event_stays_unread() {
    for behind in [false, true] {
        let mut fx = Unread::new(|_, other| (!behind).then_some(other));
        let ahead = PageLimit::MAX.get() - usize::from(!behind);
        for n in 0..ahead {
            fx.arrives(&format!("wrong-{n}"), 1, Some(fx.other));
        }
        let minted_at = if behind { 2 } else { START + 1 };
        let right = fx.arrives("right", minted_at, None);
        let page = fx
            .rig
            .observer()
            .pending_events_by_correlation(fx.id, None, PageLimit::MAX);
        let bound = page.unwrap().into_iter().map(|row| match row.record() {
            Record::Event(event) => event.task,
            other => panic!("{other:?} in a correlation page"),
        });
        assert_eq!(
            bound.collect::<Vec<_>>(),
            [Some(fx.other); PageLimit::MAX.get()],
            "{behind}: events of the id bound to another task fill the first correlation page"
        );
        assert_eq!(
            fx.take_in(1),
            TakeIn::default(),
            "{behind}: the first correlation page holds no match"
        );
        assert_eq!(fx.rig.wait(fx.id).state, WaitState::Open, "{behind}");
        let took = fx.take_in(2);
        assert_eq!(
            (took.offered, took.bound, took.settled),
            (1, 1, 1),
            "{behind}: the search goes on behind the page while the unread event's read fails"
        );
        fx.completed_by(right, (!behind).then_some(fx.other));
    }
}

fn bent_due(ports: &mut Ports) -> Arc<BentDue> {
    let store = Arc::new(BentDue {
        store: ports.record_store.clone(),
        bend: Mutex::default(),
        cursors: Mutex::default(),
        correlated: Mutex::default(),
    });
    ports.record_store = store.clone();
    store
}

#[test]
fn a_due_page_outside_the_ports_contract_settles_nothing_and_keeps_the_cursor() {
    let bends = [
        DueBend::Behind,
        DueBend::Reversed,
        DueBend::Long,
        DueBend::Early,
        DueBend::Settled,
        DueBend::Foreign,
    ];
    for bend in bends {
        let rig = Rig::new();
        let lease = rig.leased_task("waiting");
        let wait_until = |deadline: u64| {
            let id = rig.correlation();
            rig.kernel
                .register_wait(&lease, wait_on(id, deadline))
                .unwrap();
            id
        };
        let waits: Vec<CorrelationId> = (1..=5).map(|n| wait_until(START + n)).collect();
        rig.ports
            .record_store()
            .set(Timestamp::from_millis(START + 5));
        let mut ports = rig.worker_ports().0;
        let store = bent_due(&mut ports);
        let limits = RunLimits::new(200, 600_000, PageLimit::new(2).unwrap());
        let runner = Arc::new(InMemoryRunner::default());
        let mut worker = Worker::new(ports, runner, vec![], limits).unwrap();
        assert_eq!(
            worker.take_in().settled,
            2,
            "{bend:?}: the first page times out"
        );
        let behind = wait_until(START);
        *locked(&store.bend) = Some(bend);
        let rows = || rig.observer().scan(RecordKind::Wait).unwrap();
        let before = rows();
        assert_eq!(
            worker.take_in(),
            TakeIn::default(),
            "{bend:?}: the take-in acts on no row of the page"
        );
        assert!(locked(&store.bend).is_none(), "{bend:?}: the page was read");
        assert_eq!(rows(), before, "{bend:?}: every wait stands as it was");
        assert_eq!(
            worker.take_in().settled,
            2,
            "{bend:?}: the page is read again"
        );
        let cursor = Some((Timestamp::from_millis(START + 2), Key::Wait(waits[1])));
        assert_eq!(
            *locked(&store.cursors),
            [None, cursor.clone(), cursor],
            "{bend:?}: the refused page advances no cursor"
        );
        let states = waits.iter().chain([&behind]).map(|&id| rig.wait(id).state);
        let timed_out = [WaitState::TimedOut; 4];
        assert_eq!(
            states.collect::<Vec<_>>(),
            [&timed_out[..], &[WaitState::Open; 2]].concat(),
            "{bend:?}: the two pages time out, and the waits outside them stay open"
        );
    }
}

#[test]
fn a_correlation_page_outside_the_ports_contract_offers_nothing() {
    for handled in [false, true] {
        let rig = Rig::new();
        let lease = rig.leased_task("waiting");
        let id = rig.correlation();
        rig.kernel
            .register_wait(&lease, wait_on(id, START))
            .unwrap();
        let foreign = rig.take_in(arrival("foreign").with_correlation_id(rig.correlation()));
        rig.ports.clock().set(Timestamp::from_millis(START + 1));
        let completion = rig.take_in(arrival("completion").with_correlation_id(id));
        let (foreign, stored) = (
            rig.row(&Key::Event(foreign)),
            rig.row(&Key::Event(completion)),
        );
        let page = if handled {
            let Record::Event(mut event) = stored.record().clone() else {
                panic!("an event under an event key")
            };
            event.status = EventStatus::Handled;
            vec![Versioned::new(Record::Event(event), stored.version())]
        } else {
            vec![foreign.clone(), stored]
        };
        let mut ports = rig.worker_ports().0;
        let store = bent_due(&mut ports);
        let mut worker = worker(ports, vec![]);
        *locked(&store.correlated) = Some((None, page));
        let rows = || {
            let kinds = [RecordKind::Event, RecordKind::Wait];
            kinds.map(|kind| rig.observer().scan(kind).unwrap())
        };
        let before = rows();
        assert_eq!(
            worker.take_in(),
            TakeIn::default(),
            "{handled}: the take-in offers no row of the page and times out no wait"
        );
        assert!(
            locked(&store.correlated).is_none(),
            "{handled}: the page was read"
        );
        assert_eq!(
            rows(),
            before,
            "{handled}: every event and wait stands as it was"
        );
        assert_eq!(
            worker.take_in(),
            TakeIn::default(),
            "{handled}: the due walk ends"
        );
        let took = worker.take_in();
        assert_eq!((took.offered, took.settled), (1, 1), "{handled}");
        assert_eq!(rig.wait(id).state, WaitState::Completed, "{handled}");
        assert_eq!(
            rig.event(completion).status,
            EventStatus::Handled,
            "{handled}"
        );
        assert_eq!(
            rig.row(&foreign.record().key()),
            foreign,
            "{handled}: the other correlation's event stands pending"
        );
    }
}

#[test]
fn a_correlation_page_longer_than_its_limit_is_refused() {
    for (behind, matched) in [(false, true), (true, true), (true, false)] {
        let leg = match (behind, matched) {
            (false, _) => "the first read",
            (true, true) => "behind a full first page",
            (true, false) => "behind a full first page, each row bound to another task",
        };
        let rig = Rig::new();
        let full = 1 + usize::from(behind) + usize::from(!matched);
        let (_, id, completion, other) = hidden_behind(&rig, full);
        let apart = (!matched).then_some(other);
        let (cursor, long) = long_page(&rig, id, completion, behind, apart);
        let mut ports = rig.worker_ports().0;
        let store = bent_due(&mut ports);
        let peer = kernel_of(&rig, store.clone(), rig.destination.clone());
        let mut worker = worker(ports, vec![]);
        let rows = || {
            let kinds = [RecordKind::Event, RecordKind::Wait, RecordKind::Task];
            kinds.map(|kind| rig.observer().scan(kind).unwrap())
        };
        let before = rows();
        *locked(&store.correlated) = Some((cursor, long.clone()));
        if behind {
            assert_eq!(
                worker.take_in(),
                TakeIn::default(),
                "the walk saves its position behind a full first page with no match"
            );
            assert!(
                locked(&store.correlated).is_some(),
                "the store answered the first read, and the page stands for the read at its cursor"
            );
        } else {
            assert_eq!(
                peer.next_work(PageLimit::MAX),
                Err(KernelError::Unavailable),
                "the search refuses the page and offers no row of it"
            );
            assert!(locked(&store.correlated).is_none(), "the page was read");
            *locked(&store.correlated) = Some((cursor, long));
        }
        assert_eq!(
            worker.take_in(),
            TakeIn::default(),
            "{leg}: the take-in offers no row of the page and times out no wait"
        );
        assert!(
            locked(&store.correlated).is_none(),
            "{leg}: the page was read at its cursor"
        );
        assert_eq!(
            rows(),
            before,
            "{leg}: every event, wait and task stands as it was"
        );
        assert_eq!(
            (rig.wait(id).state, rig.event(completion).status),
            (WaitState::Open, EventStatus::Pending),
            "{leg}"
        );
        let walks = [
            "the due walk ends",
            "the first page holds no match",
            "the second page holds no match",
            "the third page holds no match",
        ];
        for walk in &walks[..1 + full] {
            assert_eq!(worker.take_in(), TakeIn::default(), "{leg}: {walk}");
        }
        let took = worker.take_in();
        assert_eq!((took.offered, took.settled), (1, 1), "{leg}");
        assert_eq!(rig.wait(id).state, WaitState::Completed, "{leg}");
        assert_eq!(rig.event(completion).status, EventStatus::Handled, "{leg}");
    }
}

#[derive(Clone, Copy, Debug)]
enum NewWait {
    Registered,
    Stepped,
}

#[test]
fn a_correlation_page_longer_than_its_limit_stores_no_wait() {
    let legs = [
        (NewWait::Registered, false, true),
        (NewWait::Stepped, false, true),
        (NewWait::Registered, true, true),
        (NewWait::Stepped, true, true),
        (NewWait::Registered, true, false),
        (NewWait::Stepped, true, false),
    ];
    for leg in legs {
        let (reach, behind, matched) = leg;
        let rig = Rig::new();
        let lease = rig.leased_task("waiting");
        let other = rig.leased_task("other");
        let id = rig.correlation();
        let pages = 1 + usize::from(behind) + usize::from(!matched);
        let (_, completion) = hide_completion(&rig, id, lease.task, other.task, pages);
        let apart = (!matched).then_some(other.task);
        let long = long_page(&rig, id, completion, behind, apart);
        let mut ports = rig.worker_ports().0;
        let store = bent_due(&mut ports);
        let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        let create = || match reach {
            NewWait::Registered => kernel.register_wait(&lease, wait_on(id, START)),
            NewWait::Stepped => {
                let step = Step::new(vec![], vec![wait_on(id, START)], vec![], StepEnd::Continue);
                let stepped = kernel.commit_step(&lease, step);
                stepped.map(|()| rig.wait(id).state)
            }
        };
        let rows = || {
            let kinds = [RecordKind::Wait, RecordKind::Event, RecordKind::Task];
            kinds.map(|kind| rig.observer().scan(kind).unwrap())
        };
        let before = rows();
        assert!(
            before[0].is_empty(),
            "{leg:?}: no wait is stored before the call"
        );
        *locked(&store.correlated) = Some(long);
        assert_eq!(
            create(),
            Err(KernelError::Unavailable),
            "{leg:?}: the search refuses the page, and the call completes no wait by a row of it or behind it"
        );
        assert!(
            locked(&store.correlated).is_none(),
            "{leg:?}: the page was read at its cursor"
        );
        assert_eq!(
            rows(),
            before,
            "{leg:?}: no wait is stored, and every event and task stands at its version"
        );
        assert_eq!(
            create(),
            Ok(WaitState::Completed),
            "{leg:?}: over pages within the limit the same call stores the wait completed"
        );
        assert_eq!(rig.wait(id).state, WaitState::Completed, "{leg:?}");
        let handled = rig.event(completion);
        assert_eq!(
            (handled.status, handled.task),
            (EventStatus::Handled, Some(lease.task)),
            "{leg:?}"
        );
    }
}

mod joined_binds {
    use tod_core::records::{Cause, Event, ScopeId};

    use super::*;
    use support::Hook;

    fn page_worker(rig: &Rig, store: Arc<dyn RecordStore>) -> Worker {
        let mut ports = rig.ports.worker().ports();
        ports.record_store = store;
        let limits = RunLimits::new(200, 600_000, PageLimit::MAX);
        let runner = Arc::new(InMemoryRunner::default());
        Worker::new(ports, runner, vec![rig.source.clone()], limits).unwrap()
    }

    fn deepen(rig: &Rig, depth: usize) {
        let mut child = rig.scope;
        for _ in 1..depth {
            let parent = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            rig.put(Record::Scope(rig.scope_record(
                child,
                Some(parent),
                &[rig.scope],
            )));
            rig.put(Record::Scope(rig.scope_record(parent, None, &[rig.scope])));
            child = parent;
        }
    }

    fn deliver_later_to(rig: &Rig, scope: ScopeId) {
        let cursor = rig.row(&Key::SourceCursor(rig.source.clone()));
        let Record::SourceCursor(mut cursor) = cursor.into_record() else {
            panic!("a source cursor under a cursor key");
        };
        (cursor.scope, cursor.compartment) = (scope, CompartmentId::of(scope));
        rig.put(Record::SourceCursor(cursor));
        rig.ports.clock().set(Timestamp::from_millis(START + 1));
    }

    type GuardsAndPuts = (usize, usize);

    struct Page {
        rig: Rig,
        store: Arc<Hooked>,
        worker: Worker,
        events: Vec<EventId>,
        commits: Arc<Mutex<Vec<GuardsAndPuts>>>,
    }

    impl Page {
        fn of(count: usize, depth: usize) -> Self {
            let rig = Rig::new();
            deepen(&rig, depth);
            Self::over(rig, count)
        }

        fn over(rig: Rig, count: usize) -> Self {
            for n in 0..count {
                let key = format!("unbound-{n}");
                rig.ports.intake().push(&rig.source, arrival(&key));
            }
            let mut events = rig.kernel.intake(&rig.source, count).unwrap().stored;
            assert_eq!(events.len(), count, "the page's events stand stored");
            events.sort();
            let store = Hooked::over(rig.worker_store());
            let commits = Arc::new(Mutex::new(vec![]));
            let log = commits.clone();
            store.record_commits(move |commit| {
                locked(&log).push((commit.guards().len(), commit.puts().len()));
            });
            let worker = page_worker(&rig, store.clone());
            Self {
                rig,
                store,
                worker,
                events,
                commits,
            }
        }

        fn behind_the_cursor(&self, hooks: Vec<Hook>) {
            for hook in hooks.into_iter().rev() {
                self.store.before_commit(hook);
            }
            self.store.before_commit(|| {});
        }

        fn store_scope_writes(&self, count: usize) -> Vec<Hook> {
            let write = |_| -> Hook { Box::new(peer_put(&self.rig, self.rig.store_scope(None))) };
            (0..count).map(write).collect()
        }

        fn applied(&self) -> Vec<GuardsAndPuts> {
            locked(&self.commits).clone()
        }

        fn reads(&self) -> Vec<usize> {
            let reads = |&id: &EventId| self.store.reads(&Key::Event(id));
            self.events.iter().map(reads).collect()
        }

        fn attempts(&self) -> (usize, Vec<CommitError>) {
            let attempts = self.store.commit_attempts();
            let refused = attempts.iter().filter_map(|answer| answer.clone().err());
            (attempts.len(), refused.collect())
        }

        #[track_caller]
        fn holds(&self, bound: usize, leg: &str) {
            let events: Vec<_> = self.events.iter().map(|&id| self.rig.event(id)).collect();
            let pending = |event: &Event| event.status == EventStatus::Pending;
            assert!(events.iter().all(pending), "{leg}: each event is pending");
            let named = |event: &Event| Some((event.task?, event.id));
            let mut named: Vec<(TaskId, EventId)> = events.iter().filter_map(named).collect();
            named.sort();
            assert_eq!(named.len(), bound, "{leg}: the events that name a task");
            let rows = self.rig.observer().scan(RecordKind::Task).unwrap();
            let rows: Vec<Key> = rows.iter().map(|row| row.record().key()).collect();
            let keys: Vec<Key> = named.iter().map(|(task, _)| Key::Task(*task)).collect();
            assert_eq!(
                rows, keys,
                "{leg}: one task and its row an event, and no other"
            );
            for event in &events {
                let Some(task) = event.task.map(|task| self.rig.task(task).0) else {
                    continue;
                };
                let place = (task.scope, task.compartment);
                assert_eq!(place, (event.scope, event.compartment), "{leg}: {task:?}");
                assert!(task.exposed, "{leg}: {task:?}");
                assert_eq!(task.state, TaskState::Pending, "{leg}");
            }
            let entries = self.rig.trace_entries().into_iter().map(|entry| {
                assert_eq!(entry.kind.as_str(), "bind", "{leg}: {entry:?}");
                let Cause::By(Key::Event(event)) = entry.cause else {
                    panic!("{leg}: a first entry names its event: {entry:?}");
                };
                (entry.task, event)
            });
            let mut entries: Vec<_> = entries.collect();
            entries.sort();
            assert_eq!(
                entries, named,
                "{leg}: one first entry a task, of its event"
            );
        }
    }

    fn store_scope_conflicts(count: usize) -> Vec<CommitError> {
        vec![CommitError::Conflict(Key::Scope(ScopeId::STORE)); count]
    }

    #[test]
    fn a_page_of_unbound_events_binds_in_commits_of_as_many_as_the_bound_admits() {
        for depth in 1..=6 {
            let leg = format!("a chain of {depth} scopes");
            let mut page = Page::of(64, depth);
            let took = page.worker.take_in();
            let (group, rest) = if depth <= 3 { (20, 4) } else { (19, 7) };
            let full = (depth + 1, 3 * group);
            let commits = [(0, 1), full, full, full, (depth + 1, 3 * rest)];
            assert_eq!(page.applied(), commits, "{leg}: guards and puts a commit");
            assert_eq!(page.attempts(), (5, vec![]), "{leg}");
            assert_eq!((took.bound, took.stored), (64, 0), "{leg}");
            let starts = (0..64).map(|at| 1 + usize::from(at > 0 && at % group == 0));
            assert_eq!(
                page.reads(),
                starts.collect::<Vec<_>>(),
                "{leg}: an event is read once, and once more where it starts the next commit"
            );
            page.holds(64, &leg);
        }
    }

    #[test]
    fn a_kill_between_two_joined_commits_leaves_each_event_bound_whole_or_pending() {
        for (commits, bound) in [(1, 0), (2, 20), (3, 40), (4, 60), (5, 64)] {
            let leg = format!("a kill behind {commits} commits");
            let mut page = Page::of(64, 1);
            page.store.records().kill_after(commits);
            assert_eq!(page.worker.take_in().bound, bound, "{leg}");
            assert_eq!(page.store.records().killed(), bound < 64, "{leg}");
            page.holds(bound, &leg);
            let mut next = page_worker(&page.rig, Arc::new(page.rig.worker_store()));
            assert_eq!(next.take_in().bound, 64 - bound, "{leg}: a successor");
            page.holds(64, &leg);
        }
    }

    #[test]
    fn a_peer_s_bind_of_one_event_leaves_it_out_of_the_next_plan_of_its_group() {
        let mut page = Page::of(64, 1);
        let (peer, taken) = (page.rig.other_worker(), page.events[3]);
        let bind = move || assert!(peer.bind(taken).unwrap().is_some());
        page.behind_the_cursor(vec![Box::new(bind)]);
        assert_eq!(page.worker.take_in().bound, 63);
        assert_eq!(page.store.ran().before_commit, 2, "each hook ran");
        let refused = CommitError::Conflict(Key::Event(taken));
        assert_eq!(page.attempts(), (6, vec![refused]));
        let commits = [(0, 1), (2, 60), (2, 60), (2, 60), (2, 9)];
        assert_eq!(
            page.applied(),
            commits,
            "the second plan takes one row more"
        );
        page.holds(64, "a peer's bind");
    }

    #[test]
    fn behind_an_answer_that_is_no_conflict_each_event_of_the_group_is_bound_alone() {
        let mut page = Page::of(64, 1);
        page.store.lose_commit_reply_after(1);
        assert_eq!(
            page.worker.take_in().bound,
            44,
            "a lost answer counts no binding"
        );
        assert_eq!(page.attempts(), (5, vec![CommitError::Unavailable]));
        assert_eq!(
            page.reads()[..20],
            [2; 20],
            "the single bind reads each event of the applied group again and finds it bound"
        );
        page.holds(64, "a lost answer");
        for refusal in [CommitError::Unavailable, CommitError::Invalid] {
            let leg = format!("{refusal:?} with no row changed");
            let mut page = Page::of(64, 1);
            page.store.refuse_attempt_after(1, refusal.clone());
            assert_eq!(page.worker.take_in().bound, 64, "{leg}");
            assert_eq!(page.attempts(), (25, vec![refusal]), "{leg}");
            assert_eq!(page.applied()[1..21], [(2, 3); 20], "{leg}");
            assert_eq!(page.applied()[21..], [(2, 60), (2, 60), (2, 12)], "{leg}");
            page.holds(64, &leg);
        }
    }

    #[test]
    fn a_joined_commit_applies_after_the_first_single_bind_reads_its_event() {
        let mut page = Page::of(2, 1);
        let first = Key::Event(page.events[0]);
        page.store.refuse_attempt_after(1, CommitError::Unavailable);
        page.store.after_get(first.clone(), || {});
        let store = page.store.clone();
        page.store.after_get(first.clone(), move || {
            let joined = store.take_refused_transaction().expect("the joined bind");
            assert_eq!(joined.puts().len(), 6);
            store.records().commit(joined).unwrap();
        });

        assert_eq!(page.worker.take_in().bound, 0);
        let errors = vec![CommitError::Unavailable, CommitError::Conflict(first)];
        assert_eq!(page.attempts(), (3, errors));
        assert_eq!(page.reads(), [3, 2]);
        page.holds(2, "the delayed joined bind");
    }

    #[test]
    fn a_lost_reply_counts_zero_for_each_binding_in_a_store_scope_group() {
        let rig = Rig::new();
        deliver_later_to(&rig, ScopeId::STORE);
        let mut page = Page::over(rig, 21);
        page.store.lose_commit_reply_after(1);
        assert_eq!(page.worker.take_in().bound, 0);
        assert_eq!(page.applied(), [(0, 1), (1, 63)]);
        assert_eq!(page.attempts(), (2, vec![CommitError::Unavailable]));
        page.holds(21, "one shared guard and 63 puts");
    }

    #[test]
    fn a_single_bind_with_a_lost_reply_leaves_its_event_bound() {
        let mut page = Page::of(2, 1);
        page.store.refuse_attempt_after(1, CommitError::Invalid);
        page.store.lose_commit_reply_after(1);
        assert_eq!(page.worker.take_in().bound, 1);
        assert_eq!(page.applied(), [(0, 1), (2, 3), (2, 3)]);
        assert_eq!(
            page.attempts(),
            (4, vec![CommitError::Invalid, CommitError::Unavailable])
        );
        page.holds(2, "the first single bind applied despite its lost reply");
    }

    #[test]
    fn two_plans_over_two_versions_of_the_store_s_scope_commit_only_when_planned_again() {
        let mut page = Page::of(3, 1);
        page.rig.resume();
        let write = peer_put(&page.rig, page.rig.store_scope(None));
        page.store.before_get(Key::Event(page.events[1]), write);
        assert_eq!(page.worker.take_in().bound, 3);
        assert_eq!(page.store.ran().before_get, 1, "the peer's write landed");
        assert_eq!(page.attempts(), (3, store_scope_conflicts(1)));
        assert_eq!(page.applied(), [(0, 1), (2, 9)]);
        page.holds(3, "a peer's write between two plans");
    }

    #[test]
    fn a_pause_ahead_of_the_plans_or_of_the_commit_binds_no_event_of_the_page() {
        let mut page = Page::of(64, 1);
        page.rig.pause();
        assert_eq!(page.worker.take_in().bound, 0);
        assert_eq!(page.attempts(), (1, vec![]), "the cursor's commit alone");
        assert_eq!(page.reads(), [1; 64], "each event is planned");
        page.holds(0, "a paused store");

        let mut page = Page::of(64, 1);
        page.behind_the_cursor(vec![Box::new(page.rig.pause_hook())]);
        assert_eq!(page.worker.take_in().bound, 0);
        assert_eq!(page.attempts(), (2, store_scope_conflicts(1)));
        page.holds(0, "a pause between the plans and the commit");
    }

    #[test]
    fn behind_the_last_refused_plan_each_event_of_the_group_is_bound_alone() {
        let mut page = Page::of(64, 1);
        page.behind_the_cursor(page.store_scope_writes(8));
        assert_eq!(page.worker.take_in().bound, 64);
        assert_eq!(page.attempts(), (32, store_scope_conflicts(8)));
        assert_eq!(page.applied()[1..21], [(2, 3); 20]);
        assert_eq!(page.applied()[21..], [(2, 60), (2, 60), (2, 12)]);
        assert_eq!(page.reads()[..20], [9; 20], "eight plans and a single bind");
        page.holds(64, "eight refused plans");

        let mut page = Page::of(64, 1);
        page.behind_the_cursor(page.store_scope_writes(16));
        assert_eq!(page.worker.take_in().bound, 63);
        assert_eq!(page.attempts(), (39, store_scope_conflicts(16)));
        assert_eq!(page.reads()[..3], [16, 9, 9]);
        page.holds(63, "a single bind refused eight times too");
        assert_eq!(page.rig.event(page.events[0]).task, None);
        assert_eq!(page.worker.take_in().bound, 1, "the next take-in");
        page.holds(64, "behind the next take-in");
    }

    #[test]
    fn one_unbound_row_is_bound_by_the_attempts_of_a_single_bind() {
        let mut page = Page::of(1, 1);
        page.behind_the_cursor(page.store_scope_writes(8));
        assert_eq!(page.worker.take_in().bound, 0);
        assert_eq!(page.attempts(), (9, store_scope_conflicts(8)));
        assert_eq!(page.store.reads(&Key::Event(page.events[0])), 8);
        page.holds(0, "eight refusals");
    }

    #[test]
    fn the_single_binds_take_the_group_of_the_last_refused_plan() {
        let mut page = Page::of(64, 1);
        let (peer, taken) = (page.rig.other_worker(), page.events[3]);
        let mut hooks = page.store_scope_writes(8);
        hooks[0] = Box::new(move || assert!(peer.bind(taken).unwrap().is_some()));
        page.behind_the_cursor(hooks);
        assert_eq!(page.worker.take_in().bound, 63);
        let mut refused = store_scope_conflicts(8);
        refused[0] = CommitError::Conflict(Key::Event(taken));
        assert_eq!(page.attempts(), (32, refused));
        page.holds(64, "a peer's bind and seven refusals behind it");
    }

    #[test]
    fn a_plan_that_fails_ends_its_group_and_its_event_is_bound_alone() {
        let legs = [
            (0, vec![(2, 3), (2, 60), (2, 60), (2, 60), (2, 9)]),
            (5, vec![(2, 15), (2, 3), (2, 60), (2, 60), (2, 54)]),
        ];
        for (at, commits) in legs {
            let leg = format!("the read of event {at} fails once");
            let mut page = Page::of(64, 1);
            let failed = Key::Event(page.events[at]);
            let kind = PortErrorKind::Unavailable;
            page.store.fail_get_of(failed.clone(), kind);
            assert_eq!(page.worker.take_in().bound, 64, "{leg}");
            assert_eq!(page.store.ran().read_faults, 1, "{leg}: the fault fired");
            assert_eq!(page.applied()[1..], commits, "{leg}");
            assert_eq!(page.store.reads(&failed), 2, "{leg}");
            page.holds(64, &leg);
        }

        let mut page = Page::of(64, 1);
        let failed = Key::Event(page.events[5]);
        page.store.fail_get_of(failed, PortErrorKind::Unavailable);
        page.store.refuse_attempt_after(1, CommitError::Unavailable);
        assert_eq!(page.worker.take_in().bound, 64);
        assert_eq!(page.attempts(), (11, vec![CommitError::Unavailable]));
        assert_eq!(page.applied()[1..7], [(2, 3); 6]);
        page.holds(64, "a failed plan and its group's refused commit");
    }

    #[test]
    fn a_plan_that_asks_to_be_planned_again_is_bound_alone() {
        let mut page = Page::of(2, 62);
        let home = page.rig.scope;
        let scopes = page.rig.observer().scan(RecordKind::Scope).unwrap();
        let mut tops = scopes
            .into_iter()
            .filter_map(|row| match row.into_record() {
                Record::Scope(scope) if scope.parent.is_none() => Some(Key::Scope(scope.id)),
                _ => None,
            });
        let top = tops.next().expect("the chain's last scope");
        let cut = Record::Scope(page.rig.scope_record(home, None, &[home]));
        page.store.after_get(top, peer_put(&page.rig, cut));
        assert_eq!(page.worker.take_in().bound, 2);
        assert_eq!(page.store.ran().after_get, 1, "the peer cut the chain");
        assert_eq!(page.applied(), [(0, 1), (2, 3), (2, 3)]);
        page.holds(2, "a chain cut under a plan's reads");
    }

    #[test]
    fn a_group_over_two_chains_guards_both_and_leaves_out_the_events_of_a_paused_one() {
        let legs = [
            ("no pause", [false, false], 30, vec![(3, 60), (2, 30)]),
            ("the first paused", [true, false], 20, vec![(2, 60)]),
            ("the second paused", [false, true], 10, vec![(2, 30)]),
        ];
        for (leg, paused, bound, commits) in legs {
            let rig = Rig::new();
            let first: Vec<_> = (0..10)
                .map(|n| rig.take_in(arrival(&format!("first-{n}"))))
                .collect();
            let second = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            for (id, paused) in [rig.scope, second].into_iter().zip(paused) {
                let mut scope = rig.scope_record(id, None, &[id]);
                scope.paused_at = paused.then(|| rig.at());
                rig.put(Record::Scope(scope));
            }
            deliver_later_to(&rig, second);
            let mut page = Page::over(rig, 20);
            page.events.extend(first);
            assert_eq!(page.worker.take_in().bound, bound, "{leg}");
            assert_eq!(page.applied()[1..], commits, "{leg}");
            page.holds(bound, leg);
        }
    }

    #[test]
    fn a_page_of_two_unbound_events_binds_by_one_commit() {
        let mut page = Page::of(2, 1);
        assert_eq!(page.worker.take_in().bound, 2);
        assert_eq!(page.applied(), [(0, 1), (2, 6)]);
        assert_eq!(page.attempts(), (2, vec![]));
        page.holds(2, "a page of two");
    }

    #[test]
    fn a_plan_whose_new_guard_passes_the_bound_starts_the_next_group() {
        let rig = Rig::new();
        deepen(&rig, 3);
        let first: Vec<_> = (0..19)
            .map(|n| rig.take_in(arrival(&format!("first-{n}"))))
            .collect();
        let second = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        rig.put(Record::Scope(rig.scope_record(second, None, &[second])));
        deliver_later_to(&rig, second);
        let mut page = Page::over(rig, 2);
        page.events.extend(first);
        assert_eq!(page.worker.take_in().bound, 21);
        assert_eq!(
            page.applied()[1..],
            [(4, 57), (2, 6)],
            "three puts more would make 64, and the new guard makes 65"
        );
        assert_eq!(page.attempts(), (3, vec![]));
        page.holds(21, "a new guard at the fit");
    }

    #[test]
    fn a_group_planned_again_takes_the_event_whose_first_plan_failed() {
        let mut page = Page::of(64, 1);
        let failed = Key::Event(page.events[5]);
        let kind = PortErrorKind::Unavailable;
        page.store.fail_get_of(failed.clone(), kind);
        page.behind_the_cursor(page.store_scope_writes(1));
        assert_eq!(page.worker.take_in().bound, 64);
        assert_eq!(page.store.ran().read_faults, 1, "the fault fired");
        assert_eq!(page.attempts(), (6, store_scope_conflicts(1)));
        assert_eq!(page.applied()[1..], [(2, 60), (2, 60), (2, 60), (2, 12)]);
        assert_eq!(page.store.reads(&failed), 2);
        page.holds(64, "a failed plan and its group's refused commit");
    }

    #[test]
    fn a_page_of_mixed_rows_joins_its_binds_and_still_retires_and_offers() {
        let rig = Rig::new();
        let goal = rig.take_in(arrival("goal"));
        let task = rig.kernel.bind(goal).unwrap().expect("a new task");
        rig.kernel.cancel_task(task).unwrap();
        rig.take_in(arrival("completion").with_correlation_id(rig.correlation()));
        let mut page = Page::over(rig, 3);
        let took = page.worker.take_in();
        assert_eq!((took.bound, took.retired, took.offered), (3, 1, 1));
        assert_eq!(page.applied(), [(0, 1), (2, 9), (1, 1)]);
        assert_eq!(page.rig.event_status(goal), EventStatus::Handled);
    }

    #[test]
    fn a_page_of_two_unbound_rows_binds_in_one_commit() {
        let mut page = Page::of(2, 1);
        assert_eq!(page.worker.take_in().bound, 2);
        assert_eq!(page.applied(), [(0, 1), (2, 6)]);
        assert_eq!(page.attempts(), (2, vec![]));
        assert_eq!(page.reads(), [1; 2], "each event is read once");
        page.holds(2, "a page of two");
    }

    #[test]
    fn each_plan_of_a_group_reads_the_store_s_clock_and_both_scopes() {
        let reads = |count: usize| {
            let leg = format!("a page of {count}");
            let mut page = Page::of(count, 1);
            assert_eq!(page.worker.take_in().bound, count, "{leg}");
            page.holds(count, &leg);
            let scope = |id: ScopeId| page.store.reads(&Key::Scope(id));
            [
                page.store.clock_reads(),
                scope(ScopeId::STORE),
                scope(page.rig.scope),
            ]
        };
        let (short, long) = (reads(3), reads(23));
        assert_eq!(
            [0, 1, 2].map(|at| long[at] - short[at]),
            [21; 3],
            "20 plans more, and one planned once more to begin the second group"
        );
    }

    #[test]
    fn a_plan_of_a_second_chain_that_does_not_fit_leaves_no_guard_in_the_full_group() {
        let rig = Rig::new();
        let first: Vec<_> = (0..20)
            .map(|n| rig.take_in(arrival(&format!("first-{n}"))))
            .collect();
        let second = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        for id in [rig.scope, second] {
            rig.put(Record::Scope(rig.scope_record(id, None, &[id])));
        }
        let cursor = rig.row(&Key::SourceCursor(rig.source.clone()));
        let Record::SourceCursor(mut cursor) = cursor.into_record() else {
            panic!("a source cursor under a cursor key");
        };
        (cursor.scope, cursor.compartment) = (second, CompartmentId::of(second));
        rig.put(Record::SourceCursor(cursor));
        rig.ports.clock().set(Timestamp::from_millis(START + 1));
        let mut page = Page::over(rig, 3);
        page.events.extend(first);
        assert_eq!(page.worker.take_in().bound, 23);
        assert_eq!(
            page.applied()[1..],
            [(2, 60), (2, 9)],
            "the full group guards the first chain alone"
        );
        page.holds(23, "a second chain behind a full group");
    }

    #[test]
    fn the_next_group_begins_behind_the_last_row_of_the_plan_that_committed() {
        let mut page = Page::of(64, 1);
        let (peer, taken) = (page.rig.other_worker(), page.events[3]);
        let bind = move || assert!(peer.bind(taken).unwrap().is_some());
        page.behind_the_cursor(vec![Box::new(bind)]);
        assert_eq!(page.worker.take_in().bound, 63);
        let twice = |at: usize| at <= 21 || at == 41 || at == 61;
        let reads: Vec<_> = (0..64).map(|at| 1 + usize::from(twice(at))).collect();
        assert_eq!(
            page.reads(),
            reads,
            "an event is read once by each plan that holds it or that it ends"
        );
        page.holds(64, "a peer's bind");
    }

    #[test]
    fn the_binds_of_a_page_end_and_read_no_event_once_more_than_their_plans() {
        let paused = Page::of(2, 1);
        paused.rig.pause();
        let legs = [
            ("a page of two", Page::of(2, 1), 0, 1, 2),
            ("a paused page of two", paused, 0, 1, 0),
            ("a row the group refuses", Page::of(21, 1), 20, 2, 21),
            ("a chain that no bind fits", Page::of(2, 62), 0, 4, 0),
        ];
        for (leg, mut page, at, reads, bound) in legs {
            let key = Key::Event(page.events[at]);
            for _ in 0..reads {
                page.store.before_get(key.clone(), || {});
            }
            let over = move || panic!("{leg}: event {at} is read more than {reads} times");
            page.store.before_get(key.clone(), over);
            assert_eq!(page.worker.take_in().bound, bound, "{leg}");
            assert_eq!(page.store.reads(&key), reads, "{leg}");
            page.holds(bound, leg);
        }
    }

    #[test]
    fn a_refused_group_is_planned_again_with_the_event_whose_plan_failed() {
        let mut page = Page::of(64, 1);
        let failed = Key::Event(page.events[5]);
        let kind = PortErrorKind::Unavailable;
        page.store.fail_get_of(failed.clone(), kind);
        page.behind_the_cursor(page.store_scope_writes(1));
        assert_eq!(page.worker.take_in().bound, 64);
        assert_eq!(page.store.ran().read_faults, 1, "the fault fired");
        assert_eq!(page.attempts(), (6, store_scope_conflicts(1)));
        let commits = [(2, 60), (2, 60), (2, 60), (2, 12)];
        assert_eq!(page.applied()[1..], commits, "the second plan reads it");
        assert_eq!(page.store.reads(&failed), 2);
        page.holds(64, "a refused group behind a failed plan");
    }
}
