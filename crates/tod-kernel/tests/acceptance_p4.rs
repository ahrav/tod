//! Holders share one destination write per operation (L-1), an `Unknown` operation stays `Unknown` until a
//! held write settles it (L-2), a successor reconciles before it sends (L-2), each stored operation keeps its
//! derived id (L-3), and stored state agrees with the destination's writes (L-5).

use std::cell::RefCell;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Versioned};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryKey, DestinationId, EffectKind, EventKind, Key, Operation,
    OperationId, OperationState, Receipt, ScopeId, Serves, SubjectId, TaskId, TaskState, Timestamp,
};
use tod_core::verbs::{EffectRequest, Lease, Step, StepEnd};
use tod_kernel::{Kernel, KernelError};

mod support;

use support::*;

struct Action {
    task: TaskId,
    to: DestinationId,
    payload: ContentHash,
    id: OperationId,
}

#[derive(Default)]
struct Expected {
    actions: Vec<Action>,
    tasks: Vec<(TaskId, Serves)>,
}

struct Handle {
    kernel: Kernel,
    store: Arc<Hooked>,
    destination: Arc<Scripted>,
}

struct World {
    rig: Rig,
    stream: RefCell<Stream>,
    expected: Arc<Mutex<Expected>>,
    stores: RefCell<Vec<Arc<Hooked>>>,
}

fn mail() -> DestinationId {
    DestinationId::new("mail").unwrap()
}

fn rows(view: &InMemoryPorts, kind: RecordKind) -> impl Iterator<Item = Record> {
    let rows = view.record_store().scan(kind).unwrap();
    rows.into_iter().map(Versioned::into_record)
}

/// L-3: each stored operation keeps the derived id of the action matching its task, destination and payload
/// hash, and each task keeps its fixture's scope, compartment and `serves`. L-5: an operation holds a receipt
/// exactly when it is `Confirmed`. Exactly one held write matches each confirmed operation's id, their
/// receipts match, and each held write carries its operation's payload.
fn check(view: &InMemoryPorts, scope: ScopeId, expected: &Expected) {
    let compartment = CompartmentId::of(scope);
    let operations: Vec<Operation> = rows(view, RecordKind::Operation)
        .map(|record| match record {
            Record::Operation(operation) => operation,
            other => panic!("{other:?} under an operation key"),
        })
        .collect();
    for operation in &operations {
        let action = expected.actions.iter().find(|action| {
            (action.task, &action.to, action.payload)
                == (
                    operation.task,
                    &operation.destination,
                    operation.payload_hash,
                )
        });
        let action = action.unwrap_or_else(|| panic!("no requested action for {operation:?}"));
        assert_eq!(
            operation.id, action.id,
            "the stored id is its action's (L-3)"
        );
        assert_eq!(
            (operation.scope, operation.compartment),
            (scope, compartment)
        );
        let writes = view.destination().writes(&operation.destination);
        let held = writes
            .iter()
            .filter(|write| write.operation_id() == operation.id);
        let held: Vec<&Receipt> = held.map(|write| write.receipt()).collect();
        let confirmed = operation.state == OperationState::Confirmed;
        let rule = "a receipt exactly when Confirmed, the held write's (L-5)";
        assert_eq!(
            operation.receipt.is_some(),
            confirmed,
            "{rule}: {operation:?}"
        );
        if let Some(receipt) = operation.receipt.as_ref() {
            assert_eq!(held, [receipt], "{rule}: {operation:?}");
        }
    }
    for to in [tracker(), mail()] {
        for write in view.destination().writes(&to) {
            let named = operations
                .iter()
                .find(|stored| stored.id == write.operation_id());
            let named = named.expect("a held write names a stored operation (L-5)");
            let rule = "a held write stands under no Intended or Failed operation";
            let unsent = matches!(
                named.state,
                OperationState::Intended | OperationState::Failed
            );
            assert!(!unsent, "{rule}: {named:?}");
            assert_eq!(ContentHash::of(write.payload()), named.payload_hash);
        }
    }
    for record in rows(view, RecordKind::Task) {
        let Record::Task(task) = record else {
            panic!("{record:?} under a task key");
        };
        let made = expected.tasks.iter().find(|(id, _)| *id == task.id);
        if let Some(&(_, serves)) = made {
            let fixture = (scope, compartment, serves);
            assert_eq!(
                (task.scope, task.compartment, task.serves),
                fixture,
                "(L-3)"
            );
        }
    }
}

impl World {
    fn new(label: &str) -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        let world = Self {
            rig,
            stream: RefCell::new(Stream::new(tod_seed(), label)),
            expected: Arc::default(),
            stores: RefCell::default(),
        };
        world.watch(store);
        world
    }

    fn watch(&self, store: Arc<Hooked>) {
        let (view, scope) = (self.rig.ports.worker(), self.rig.scope);
        let expected = self.expected.clone();
        store.record_commits(move |_| check(&view, scope, &locked(&expected)));
        self.stores.borrow_mut().push(store);
    }

    fn handle(&self, label: &'static str) -> Handle {
        let store = Hooked::over(self.rig.worker_store());
        let destination = self.rig.destination.sharing(label, vec![]);
        let kernel = kernel_of(&self.rig, store.clone(), destination.clone());
        self.watch(store.clone());
        Handle {
            kernel,
            store,
            destination,
        }
    }

    fn check_now(&self) {
        let view = self.rig.ports.worker();
        check(&view, self.rig.scope, &locked(&self.expected));
    }

    fn draw(&self) -> u64 {
        self.stream.borrow_mut().draw()
    }

    fn subject(&self) -> SubjectId {
        SubjectId::mint(self.rig.at(), u128::from(self.draw())).unwrap()
    }

    fn payload(&self, tag: &str) -> Vec<u8> {
        format!("{tag} {:016x}", self.draw()).into_bytes()
    }

    fn kind(&self, tag: &str) -> EffectKind {
        EffectKind::new(&format!("{tag}-{}", self.draw() % 1000)).unwrap()
    }

    fn task(&self, serves: Serves) -> TaskId {
        let key = format!("event-{:016x}", self.draw());
        let subjects = match serves {
            Serves::Finding(subject) => vec![subject],
            Serves::Goal => vec![],
        };
        let kind = EventKind::new("build").unwrap();
        let arrival = Arrival::new(DeliveryKey::new(&key).unwrap(), kind, subjects, key.into());
        let event = self.rig.take_in(arrival);
        let task = self.rig.kernel.bind(event).unwrap().expect("a new task");
        locked(&self.expected).tasks.push((task, serves));
        self.check_now();
        task
    }

    fn derived(
        &self,
        task: TaskId,
        serves: Serves,
        kind: &EffectKind,
        to: &DestinationId,
    ) -> OperationId {
        let compartment = CompartmentId::of(self.rig.scope);
        OperationId::derive(compartment, task, serves, kind, to)
    }

    fn expect_action(&self, task: TaskId, to: &DestinationId, payload: &[u8], id: OperationId) {
        let payload = ContentHash::of(payload);
        let to = to.clone();
        locked(&self.expected).actions.push(Action {
            task,
            to,
            payload,
            id,
        });
    }

    fn request(
        &self,
        handle: &Handle,
        lease: &Lease,
        serves: Serves,
        kind: &EffectKind,
        to: &DestinationId,
        payload: &[u8],
    ) -> OperationId {
        let id = self.derived(lease.task, serves, kind, to);
        self.expect_action(lease.task, to, payload, id);
        let request = EffectRequest::new(kind.clone(), to.clone(), payload.to_vec());
        assert_eq!(
            handle.kernel.request_effect(lease, request),
            Ok(id),
            "the derived id"
        );
        id
    }

    fn fresh(
        &self,
        handle: &Handle,
        lease: &Lease,
        serves: Serves,
        tag: &str,
    ) -> (OperationId, Vec<u8>) {
        let (kind, payload) = (self.kind(tag), self.payload(tag));
        let id = self.request(handle, lease, serves, &kind, &tracker(), &payload);
        (id, payload)
    }

    fn held_ids(&self) -> Vec<OperationId> {
        self.writes().iter().map(|write| write.0).collect()
    }

    fn expire(&self, lease: &Lease) {
        let past = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
        self.rig.observer().set(past);
    }

    fn writes(&self) -> Vec<(OperationId, Vec<u8>, Receipt)> {
        let writes = self.rig.ports.destination().writes(&tracker());
        let held = writes.iter().map(|write| {
            let payload = write.payload().to_vec();
            (write.operation_id(), payload, write.receipt().clone())
        });
        held.collect()
    }

    fn receipt_of(&self, id: OperationId) -> Receipt {
        let writes = self.writes();
        let held = writes.into_iter().find(|(held, ..)| *held == id);
        held.expect("a held write").2
    }

    fn checked(&self) {
        for store in self.stores.borrow().iter() {
            let recorded = u64::try_from(store.ran().recorded).unwrap();
            let rule = "the check ran after each commit of the handle";
            assert_eq!(recorded, store.records().commits(), "{rule}");
            assert!(recorded > 0, "each handle of the case commits");
        }
    }

    /// `call` must return `Ok(want)` and preserve the observer snapshot, `handle`'s commit count and the
    /// destination log.
    #[track_caller]
    fn still<T: Debug + PartialEq>(
        &self,
        handle: &Handle,
        want: T,
        call: impl FnOnce() -> Result<T, KernelError>,
    ) {
        let observe = || {
            let commits = handle.store.records().commits();
            (
                snapshot(self.rig.observer()),
                commits,
                handle.destination.log(),
            )
        };
        let before = observe();
        assert_eq!(call(), Ok(want));
        assert_eq!(
            observe(),
            before,
            "the call writes, commits and calls nothing"
        );
    }

    #[track_caller]
    fn refused<T: Debug>(
        &self,
        handle: &Handle,
        want: KernelError,
        call: impl FnOnce() -> Result<T, KernelError>,
    ) {
        let (observer, caller) = (self.rig.observer(), handle.store.records());
        assert_refused(observer, caller, &handle.destination, want, call);
    }
}

fn world_row(ports: &InMemoryPorts, id: OperationId) -> Versioned {
    let row = ports.record_store().get(&Key::Operation(id)).unwrap();
    row.expect("a stored operation")
}

fn call(handle: &'static str, verb: &'static str, operation: OperationId, payload: &[u8]) -> Call {
    let payload = payload.to_vec();
    Call {
        handle,
        verb,
        operation,
        payload,
    }
}

fn lookups(ids: &[OperationId]) -> Vec<(&'static str, OperationId, Vec<u8>)> {
    ids.iter().map(|&id| ("lookup", id, vec![])).collect()
}

const CONFIRMED: Result<OperationState, KernelError> = Ok(OperationState::Confirmed);
const UNKNOWN: Result<OperationState, KernelError> = Ok(OperationState::Unknown);

mod acceptance {
    mod p4 {
        use super::super::*;

        #[test]
        fn paused_holder_send_lands_once() {
            for lost in [false, true] {
                let world = World::new("paused_holder_send_lands_once");
                let holder = world.handle("holder");
                let successor = world.handle("successor");
                let serves = Serves::Finding(world.subject());
                let task = world.task(serves);
                let lease = holder.kernel.claim(task).unwrap();
                let (kind, payload) = (world.kind("comment"), world.payload("holder"));
                let id = world.request(&holder, &lease, serves, &kind, &tracker(), &payload);
                let (taker, ports) = (successor.kernel, world.rig.ports.worker());
                let expiry = lease.expires_at;
                let kept = Arc::new(Mutex::new(None));
                let keeping = kept.clone();
                holder.destination.on_deliver(move || {
                    ports
                        .record_store()
                        .set(Timestamp::from_millis(expiry.as_millis() + 1));
                    let taken = taker.claim(task).unwrap();
                    assert_eq!(taker.dispatch(&taken, id), CONFIRMED);
                    *locked(&keeping) = Some(world_row(&ports, id));
                    if lost {
                        ports.destination().lose_next_response();
                    }
                });
                assert_eq!(holder.kernel.dispatch(&lease, id), CONFIRMED);
                assert_eq!(
                    holder.destination.hooks_ran(),
                    1,
                    "the successor ran inside"
                );
                let log = [
                    call("holder", "deliver", id, &payload),
                    call("successor", "lookup", id, &[]),
                    call("successor", "deliver", id, &payload),
                ];
                assert_eq!(holder.destination.log(), log, "lost: {lost}");
                let receipt = world.receipt_of(id);
                assert_eq!(world.writes(), [(id, payload.clone(), receipt.clone())]);
                let row = world.rig.row(&Key::Operation(id));
                assert_eq!(
                    locked(&kept).as_ref(),
                    Some(&row),
                    "the late outcome keeps the row"
                );
                let stored = world.rig.operation(id);
                let confirmed = (OperationState::Confirmed, Some(receipt.clone()));
                assert_eq!((stored.state, stored.receipt.clone()), confirmed);
                assert_eq!(
                    holder.store.records().commits(),
                    3,
                    "claim, intent and mark"
                );
                let rule = "claim, mark and outcome: one mark for each holder's send";
                assert_eq!(successor.store.records().commits(), 3, "{rule}");
                let shared = world.rig.ports.destination();
                let rule = "the holder's send took the armed loss";
                assert_eq!(shared.deliver(&stored, &payload), Ok(receipt), "{rule}");
                world.checked();
            }
        }

        #[test]
        fn first_unknown_returns_stored_state() {
            let world = World::new("first_unknown_returns_stored_state");
            let (worker, recorder) = (world.handle("worker"), world.handle("recorder"));
            let task = world.task(Serves::Goal);
            let lease = worker.kernel.claim(task).unwrap();
            let request = |tag: &str| world.fresh(&worker, &lease, Serves::Goal, tag);
            let ((lost, _), (dropped, _)) = (request("lost"), request("dropped"));
            let (landed, landed_payload) = request("landed");
            let shared = world.rig.ports.worker();
            shared.destination().lose_next_response();
            assert_eq!(worker.kernel.dispatch(&lease, lost), UNKNOWN);
            shared.destination().drop_next_request();
            assert_eq!(worker.kernel.dispatch(&lease, dropped), UNKNOWN);
            for id in [lost, dropped] {
                assert_eq!(world.rig.operation(id).state, OperationState::Unknown);
            }
            let held = world.held_ids();
            assert_eq!(
                held,
                [lost],
                "a lost response holds the write, a dropped request none"
            );
            assert_eq!(shared.destination().sends(&tracker()), [lost, dropped]);

            let (record, hooked) = (world.rig.operation(landed), world.rig.ports.worker());
            let (recording, payload) = (recorder.kernel, landed_payload.clone());
            worker.destination.on_deliver(move || {
                let receipt = hooked.destination().deliver(&record, &payload).unwrap();
                assert_eq!(recording.record_receipt(landed, receipt), CONFIRMED);
                hooked.destination().lose_next_response();
            });
            assert_eq!(worker.kernel.dispatch(&lease, landed), CONFIRMED);
            assert_eq!(
                worker.destination.hooks_ran(),
                1,
                "the receipt landed inside the send"
            );
            let stored = world.rig.operation(landed);
            assert_eq!(stored.receipt, Some(world.receipt_of(landed)));
            let rule = "the worker's send took the armed loss";
            let again = shared.destination().deliver(&stored, &landed_payload);
            assert_eq!(again, Ok(world.receipt_of(landed)), "{rule}");

            for id in [lost, dropped] {
                let unknown = KernelError::OutcomeUnknown;
                world.refused(&worker, unknown, || worker.kernel.dispatch(&lease, id));
            }
            world.checked();
        }

        #[test]
        fn dispatched_absent_write_sent_again_once() {
            let world = World::new("dispatched_absent_write_sent_again_once");
            let (holder, successor) = (world.handle("holder"), world.handle("successor"));
            let serves = Serves::Finding(world.subject());
            let task = world.task(serves);
            let lease = holder.kernel.claim(task).unwrap();
            let request = |tag: &str| world.fresh(&holder, &lease, serves, tag);
            let ((first, first_payload), (second, second_payload)) =
                (request("first"), request("second"));
            for id in [first, second] {
                holder.destination.fail_next(PortErrorKind::Unavailable);
                let unreached = holder.kernel.dispatch(&lease, id);
                assert_eq!(unreached, Err(KernelError::Unavailable));
                assert_eq!(world.rig.operation(id).state, OperationState::Dispatched);
            }
            assert_eq!(
                holder.destination.faults_ran(),
                2,
                "both unavailable answers ran"
            );
            assert!(
                world.writes().is_empty(),
                "an unreached destination holds no write"
            );

            let sent = holder.destination.calls().len();
            let dispatched = Ok(OperationState::Dispatched);
            assert_eq!(holder.kernel.reconcile(first), dispatched);
            assert_eq!(holder.destination.calls()[sent..], lookups(&[first]));
            let sent = sent + 1;
            assert_eq!(holder.kernel.dispatch(&lease, first), CONFIRMED);
            let again = [("lookup", first, vec![]), ("deliver", first, first_payload)];
            assert_eq!(
                holder.destination.calls()[sent..],
                again,
                "a lookup, then one send"
            );
            assert_eq!(
                world.rig.operation(first).receipt,
                Some(world.receipt_of(first))
            );

            world.expire(&lease);
            let taken = successor.kernel.claim(task).unwrap();
            let lost = KernelError::LeaseLost;
            world.refused(&holder, lost, || holder.kernel.dispatch(&lease, second));
            assert_eq!(successor.kernel.dispatch(&taken, second), CONFIRMED);
            let again = [
                ("lookup", second, vec![]),
                ("deliver", second, second_payload),
            ];
            assert_eq!(
                successor.destination.calls(),
                again,
                "a lookup, then one send"
            );
            assert_eq!(world.writes().len(), 2, "one write for each operation");
            world.checked();
        }

        #[test]
        fn unknown_absent_write_rests() {
            let world = World::new("unknown_absent_write_rests");
            let (worker, successor) = (world.handle("worker"), world.handle("successor"));
            let task = world.task(Serves::Goal);
            let lease = worker.kernel.claim(task).unwrap();
            let (kind, payload) = (world.kind("rests"), world.payload("rests"));
            let id = world.request(&worker, &lease, Serves::Goal, &kind, &tracker(), &payload);
            world.rig.ports.destination().drop_next_request();
            assert_eq!(worker.kernel.dispatch(&lease, id), UNKNOWN);
            assert!(
                world.writes().is_empty(),
                "the dropped request holds no write"
            );
            let rests = world.rig.row(&Key::Operation(id));

            type Reconcile = fn(&Handle, TaskId, OperationId);
            let one: Reconcile = |handle, _, id| assert_eq!(handle.kernel.reconcile(id), UNKNOWN);
            let whole: Reconcile =
                |handle, task, _| assert_eq!(handle.kernel.reconcile_task(task), Ok(()));
            // Ten reconciles, five for each handle, each handle running both verbs in a seeded order.
            let mut halves = [
                vec![one, one, one, whole, whole],
                vec![one, one, whole, whole, whole],
            ];
            halves
                .iter_mut()
                .for_each(|half| world.stream.borrow_mut().shuffle(half));
            let rest = |handle: &Handle, reconciles: &[Reconcile]| {
                for reconcile in reconciles {
                    let before = handle.destination.calls().len();
                    reconcile(handle, task, id);
                    let calls = handle.destination.calls();
                    assert_eq!(calls[before..], lookups(&[id]), "one lookup and no send");
                    let row = world.rig.row(&Key::Operation(id));
                    assert_eq!(row, rests, "the row and its version");
                }
            };
            rest(&worker, &halves[0]);
            world.expire(&lease);
            let taken = successor.kernel.claim(task).unwrap();
            let row = world.rig.row(&Key::Operation(id));
            assert_eq!(row, rests, "the takeover keeps the row");
            rest(&successor, &halves[1]);

            let (kind, other) = (world.kind("other"), world.payload("other"));
            let next = world.request(&successor, &taken, Serves::Goal, &kind, &tracker(), &other);
            assert_eq!(successor.kernel.dispatch(&taken, next), CONFIRMED);
            let deadline = Timestamp::from_millis(taken.expires_at.as_millis() + 60_000);
            let wait = wait_on(world.rig.correlation(), deadline.as_millis());
            let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            assert_eq!(successor.kernel.commit_step(&taken, park), Ok(()));
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            assert_eq!(
                world.rig.row(&Key::Operation(id)),
                rests,
                "the park keeps the row"
            );

            let record = world.rig.operation(id);
            let late = world
                .rig
                .ports
                .destination()
                .deliver(&record, &payload)
                .unwrap();
            assert_eq!(successor.kernel.reconcile_task(task), Ok(()));
            let stored = world.rig.operation(id);
            let confirmed = (OperationState::Confirmed, Some(late));
            assert_eq!(
                (stored.state, stored.receipt),
                confirmed,
                "the late write confirms"
            );
            let log = world.rig.destination.log().into_iter();
            let sends = log.filter(|call| call.verb == "deliver");
            let sends: Vec<_> = sends.map(|call| (call.handle, call.operation)).collect();
            assert_eq!(
                sends,
                [("worker", id), ("successor", next)],
                "one send of each"
            );
            let absent = TaskId::mint(world.rig.at(), u128::from(world.draw())).unwrap();
            world.still(&successor, (), || successor.kernel.reconcile_task(absent));
            world.checked();
        }

        #[test]
        fn failed_operation_is_terminal() {
            let world = World::new("failed_operation_is_terminal");
            let (worker, other) = (world.handle("worker"), world.handle("other"));
            let serves = Serves::Finding(world.subject());
            let task = world.task(serves);
            let lease = worker.kernel.claim(task).unwrap();
            let (kind, payload) = (world.kind("refused"), world.payload("refused"));
            let failed = world.request(&worker, &lease, serves, &kind, &tracker(), &payload);
            worker.destination.fail_next(PortErrorKind::Refused);
            let state = OperationState::Failed;
            assert_eq!(worker.kernel.dispatch(&lease, failed), Ok(state));
            assert_eq!(worker.destination.faults_ran(), 1, "the refusal ran");
            assert_eq!(world.rig.operation(failed).state, state);
            assert!(world.writes().is_empty(), "a refused send holds no write");

            world.still(&worker, state, || worker.kernel.dispatch(&lease, failed));
            world.still(&other, state, || other.kernel.reconcile(failed));
            world.still(&other, (), || other.kernel.reconcile_task(task));
            let same = EffectRequest::new(kind, tracker(), payload);
            world.still(&worker, failed, || {
                worker.kernel.request_effect(&lease, same)
            });
            let late = Receipt::new("late-receipt").unwrap();
            let illegal = KernelError::IllegalTransition;
            world.refused(&other, illegal, || {
                other.kernel.record_receipt(failed, late)
            });

            let (kind, payload) = (world.kind("unreached"), world.payload("unreached"));
            let open = world.request(&worker, &lease, serves, &kind, &tracker(), &payload);
            worker.destination.fail_next(PortErrorKind::Unavailable);
            let unreached = worker.kernel.dispatch(&lease, open);
            assert_eq!(unreached, Err(KernelError::Unavailable));
            let record = world.rig.operation(open);
            assert_eq!(record.state, OperationState::Dispatched);
            let receipt = world
                .rig
                .ports
                .destination()
                .deliver(&record, &payload)
                .unwrap();
            assert_eq!(
                other.kernel.record_receipt(open, receipt.clone()),
                CONFIRMED
            );
            assert_eq!(world.rig.operation(open).receipt, Some(receipt));
            world.checked();
        }

        #[test]
        fn successor_reconciles_at_wake() {
            let world = World::new("successor_reconciles_at_wake");
            let (holder, doomed) = (world.handle("holder"), world.handle("doomed"));
            let (successor, peer) = (world.handle("successor"), world.handle("peer"));
            let serves = Serves::Finding(world.subject());
            let (task, bystander) = (world.task(serves), world.task(Serves::Goal));
            let lease = holder.kernel.claim(task).unwrap();
            let beside = holder.kernel.claim(bystander).unwrap();
            let request = |lease: &Lease, serves: Serves, tag: &str| {
                world.fresh(&holder, lease, serves, tag).0
            };
            let killed = request(&lease, serves, "killed");
            let lost = request(&lease, serves, "lost");
            let peered = request(&lease, serves, "peered");
            let intended = request(&lease, serves, "intended");
            let confirmed = request(&lease, serves, "confirmed");
            let failed = request(&lease, serves, "failed");
            let standing = request(&beside, Serves::Goal, "bystander");

            let records = doomed.store.records();
            records.kill_after(records.commits() + 1);
            let unreached = doomed.kernel.dispatch(&lease, killed);
            assert_eq!(unreached, Err(KernelError::Unavailable));
            assert!(records.killed(), "the kill refused the outcome commit");
            assert_eq!(
                world.rig.operation(killed).state,
                OperationState::Dispatched
            );
            let shared = world.rig.ports.destination();
            shared.lose_next_response();
            assert_eq!(holder.kernel.dispatch(&lease, lost), UNKNOWN);
            shared.lose_next_response();
            assert_eq!(holder.kernel.dispatch(&lease, peered), UNKNOWN);
            assert_eq!(holder.kernel.dispatch(&lease, confirmed), CONFIRMED);
            holder.destination.fail_next(PortErrorKind::Refused);
            let refused = holder.kernel.dispatch(&lease, failed);
            assert_eq!(refused, Ok(OperationState::Failed));
            shared.lose_next_response();
            assert_eq!(holder.kernel.dispatch(&beside, standing), UNKNOWN);
            let held = world.held_ids();
            let want = [killed, lost, peered, confirmed, standing];
            assert_eq!(held, want, "the held writes");
            let settled = [intended, confirmed, failed, standing];
            let rows = || settled.map(|id| world.rig.row(&Key::Operation(id)));
            let before = rows();

            // A peer settles one open row between the successor's read of it and its outcome commit.
            let (receipt, ports) = (world.receipt_of(peered), world.rig.ports.worker());
            let (settling, settled_row) = (peer.kernel, Arc::new(Mutex::new(None)));
            let keeping = settled_row.clone();
            successor.store.after_get(Key::Operation(peered), move || {
                assert_eq!(settling.record_receipt(peered, receipt), CONFIRMED);
                *locked(&keeping) = Some(world_row(&ports, peered));
            });
            world.expire(&lease);
            successor.kernel.claim(task).unwrap();
            assert_eq!(successor.kernel.reconcile_task(task), Ok(()));
            assert_eq!(successor.store.ran().after_get, 1, "the peer settled first");
            let row = world.rig.row(&Key::Operation(peered));
            assert_eq!(
                locked(&settled_row).as_ref(),
                Some(&row),
                "the peer's row stands"
            );
            let mut open = [killed, lost, peered];
            open.sort();
            let rule = "one lookup for each open row of the task, in id order, and no send";
            assert_eq!(successor.destination.calls(), lookups(&open), "{rule}");
            for id in open {
                let stored = world.rig.operation(id);
                let receipt = Some(world.receipt_of(id));
                assert_eq!(
                    (stored.state, stored.receipt),
                    (OperationState::Confirmed, receipt)
                );
            }
            assert_eq!(
                rows(),
                before,
                "every other row keeps its state and version"
            );
            world.checked();
        }

        #[test]
        fn operation_id_holds_at_every_commit() {
            let world = World::new("operation_id_holds_at_every_commit");
            let (holder, successor) = (world.handle("holder"), world.handle("successor"));
            let finding = Serves::Finding(world.subject());
            let (first, second) = (world.task(finding), world.task(finding));
            let goal = world.task(Serves::Goal);
            let lease = holder.kernel.claim(first).unwrap();
            let (comment, label) = (world.kind("comment"), world.kind("label"));

            let (stepped, labelled_payload) = (world.payload("stepped"), world.payload("label"));
            let id = world.derived(first, finding, &comment, &tracker());
            let labelled = world.derived(first, finding, &label, &tracker());
            world.expect_action(first, &tracker(), &stepped, id);
            world.expect_action(first, &tracker(), &labelled_payload, labelled);
            let effects = [(&comment, &stepped), (&label, &labelled_payload)];
            let effects = effects.map(|(kind, payload)| {
                EffectRequest::new(kind.clone(), tracker(), payload.clone())
            });
            let step = Step::new(vec![], vec![], effects.to_vec(), StepEnd::Continue);
            assert_eq!(holder.kernel.commit_step(&lease, step), Ok(()));
            let ask = |lease: &Lease,
                       serves: Serves,
                       kind: &EffectKind,
                       to: &DestinationId,
                       payload: &[u8]| {
                world.request(&holder, lease, serves, kind, to, payload)
            };
            assert_eq!(ask(&lease, finding, &comment, &tracker(), &stepped), id);
            let mut wording = stepped;
            for tag in ["reworded", "reworded-again"] {
                wording = world.payload(tag);
                assert_eq!(ask(&lease, finding, &comment, &tracker(), &wording), id);
            }
            assert_eq!(
                world.rig.operation(id).payload_hash,
                ContentHash::of(&wording)
            );
            let mailed = ask(&lease, finding, &comment, &mail(), &world.payload("mail"));
            let goal_lease = holder.kernel.claim(goal).unwrap();
            let goaled = ask(
                &goal_lease,
                Serves::Goal,
                &comment,
                &tracker(),
                &world.payload("goal"),
            );

            let second_lease = holder.kernel.claim(second).unwrap();
            let shared_payload = world.payload("shared");
            let rule = "two tasks of one finding share one operation";
            let asked = ask(
                &second_lease,
                finding,
                &comment,
                &tracker(),
                &shared_payload,
            );
            assert_eq!(asked, id, "{rule}");
            assert_eq!(world.rig.operation(id).task, second, "{rule}");
            let wrong = KernelError::WrongTask;
            world.refused(&holder, wrong, || holder.kernel.dispatch(&lease, id));
            world.rig.ports.destination().lose_next_response();
            assert_eq!(holder.kernel.dispatch(&second_lease, id), UNKNOWN);
            world.still(&holder, (), || holder.kernel.reconcile_task(first));
            assert_eq!(holder.kernel.reconcile_task(second), Ok(()));
            assert_eq!(world.rig.operation(id).state, OperationState::Confirmed);

            world.expire(&lease);
            let taken = successor.kernel.claim(first).unwrap();
            successor.destination.fail_next(PortErrorKind::Unavailable);
            let unreached = successor.kernel.dispatch(&taken, labelled);
            assert_eq!(unreached, Err(KernelError::Unavailable));
            let record = world.rig.operation(labelled);
            let shared = world.rig.ports.destination();
            let receipt = shared.deliver(&record, &labelled_payload).unwrap();
            assert_eq!(
                successor.kernel.record_receipt(labelled, receipt),
                CONFIRMED
            );

            let ids = [id, mailed, labelled, goaled];
            let distinct: std::collections::BTreeSet<_> = ids.iter().collect();
            assert_eq!(
                distinct.len(),
                ids.len(),
                "each kind, destination and goal task has its id"
            );
            let log = world.rig.destination.log().into_iter();
            let sent = log.filter(|call| call.verb == "deliver");
            let sent: Vec<_> = sent.map(|call| (call.operation, call.payload)).collect();
            let rule = "the destination receives the derived ids";
            assert_eq!(
                sent,
                [(id, shared_payload), (labelled, labelled_payload)],
                "{rule}"
            );
            world.checked();
        }
    }
}
