mod support;

use std::sync::{Arc, Mutex};
use support::{Hooked, Rig, STALE_AFTER_MS, START, arrival, locked, peer_put, wait_on};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Batch, Intake};
use tod_core::ports::record_store::{PageLimit, Record};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CompartmentId, Key, Position, Scope, SourceCursor, SourceId, Timestamp, WaitState,
};
use tod_core::verbs::Settlement;
use tod_kernel::{RunLimits, Worker};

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
    ports.record_store = store;
    let mut worker = worker(ports, vec![side.clone(), rig.source.clone(), side.clone()]);
    assert_eq!(worker.take_in().stored, 2);
    assert_eq!(*locked(&visits), [side, rig.source]);
}

struct FailedAck(Arc<dyn Intake>);

impl Intake for FailedAck {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        self.0.read(source, after, max)
    }
    fn ack(&self, _: &SourceId, _: Position) -> Result<(), PortError> {
        Err(PortError::new(PortErrorKind::Unavailable, "ack failed"))
    }
}

#[test]
fn lost_ack_counts_the_durable_event_once() {
    let rig = Rig::new();
    let mut ports = rig.worker_ports().0;
    ports.intake = Arc::new(FailedAck(ports.intake));
    let mut worker = worker(ports, vec![rig.source.clone()]);
    rig.ports.intake().push(&rig.source, arrival("unacked"));
    let took = worker.take_in();
    assert_eq!((took.stored, took.bound), (1, 1));
    assert_eq!(worker.take_in().stored, 0);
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
    scope.paused_at = None;
    rig.put(Record::Scope(scope));
    for n in 1..=4 {
        rig.ports.clock().set(Timestamp::from_millis(START + n));
        rig.take_in(arrival(&format!("later-{n}")));
        worker.take_in();
    }
    assert!(rig.event(first).task.is_some());
}

#[test]
fn failed_offer_outside_due_lookup_retries_before_timeout() {
    let rig = Rig::new();
    let lease = rig.leased_task("waiting");
    let other = rig.leased_task("other");
    let id = rig.correlation();
    rig.kernel
        .register_wait(&lease, wait_on(id, START))
        .unwrap();
    for n in 0..PageLimit::MAX.get() {
        rig.take_in(
            arrival(&format!("wrong-{n}"))
                .with_correlation_id(id)
                .with_task(other.task),
        );
    }
    let side = source(&rig, "side");
    rig.ports.clock().set(Timestamp::from_millis(START + 1));
    rig.ports.intake().push(
        &side,
        arrival("right")
            .with_task(lease.task)
            .with_correlation_id(id),
    );
    rig.kernel.intake(&side, 1).unwrap();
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
