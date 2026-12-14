//! Holders share one destination write per operation (L-1), an `Unknown` operation stays `Unknown` until a
//! held write settles it (L-2), a successor reconciles before it sends (L-2), each stored operation keeps its
//! derived id (L-3), and stored state agrees with the destination's writes (L-5).

use std::cell::RefCell;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::{Destination, Write};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary,
    Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, DestinationId, EffectKind,
    EventId, EventKind, Key, OperationId, OperationState, Receipt, ScopeId, Serves, SourceId,
    SubjectId, TaskId, TaskState, Timestamp, WaitState,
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

/// L-3: each stored operation keeps the derived id of the action matching its task, destination and payload
/// hash, and each task keeps its fixture's scope, compartment and `serves`. L-5: an operation holds a receipt
/// exactly when it is `Confirmed`. Exactly one held write matches each confirmed operation's id, their
/// receipts match, and each held write carries its operation's payload. The fixture also requires each held
/// write to name a stored operation. The fixture rejects writes naming an `Intended` or `Failed` operation.
fn check(view: &InMemoryPorts, scope: ScopeId, expected: &Expected) {
    let compartment = CompartmentId::of(scope);
    let rows = snapshot(view.record_store());
    let operations: Vec<_> = rows
        .iter()
        .filter_map(|row| match row.record() {
            Record::Operation(operation) => Some(operation),
            _ => None,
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
        let rule = "a receipt exactly when Confirmed (L-5)";
        assert_eq!(
            operation.receipt.is_some(),
            confirmed,
            "{rule}: {operation:?}"
        );
        if let Some(receipt) = operation.receipt.as_ref() {
            let rule = "the receipt is the one held write's (L-5)";
            assert_eq!(held, [receipt], "{rule}: {operation:?}");
        }
    }
    let mut destinations = vec![tracker(), mail()];
    for action in &expected.actions {
        if !destinations.contains(&action.to) {
            destinations.push(action.to.clone());
        }
    }
    for to in destinations {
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
    for row in &rows {
        let Record::Task(task) = row.record() else {
            continue;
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
        let view = self.rig.ports.worker();
        check(&view, self.rig.scope, &locked(&self.expected));
        task
    }

    /// The fixture checks `OperationId::derive` against a digest it computes with `ContentHash::of` from an
    /// independent version 1 encoding.
    fn derived(&self, task: TaskId, kind: &EffectKind, to: &DestinationId) -> OperationId {
        let serves = {
            let expected = locked(&self.expected);
            let made = expected.tasks.iter().find(|(id, _)| *id == task);
            made.expect("a task the fixture bound").1
        };
        let mut served = match serves {
            Serves::Goal => vec![0],
            Serves::Finding(_) => vec![1],
        };
        served.extend(match serves {
            Serves::Goal => task.to_bytes(),
            Serves::Finding(subject) => subject.to_bytes(),
        });
        let scope = self.rig.scope.to_bytes();
        let fields = [
            &scope[..],
            &served,
            kind.as_str().as_bytes(),
            to.as_str().as_bytes(),
        ];
        let mut encoding = vec![1];
        for field in fields {
            encoding.extend((field.len() as u64).to_le_bytes());
            encoding.extend(field);
        }
        let compartment = CompartmentId::of(self.rig.scope);
        let id = OperationId::derive(compartment, task, serves, kind, to);
        let rule = "the id is the digest of its five inputs' encoding (L-3)";
        let digest = ContentHash::of(&encoding);
        assert_eq!(id.as_bytes(), digest.as_bytes(), "{rule}");
        id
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
        kind: &EffectKind,
        to: &DestinationId,
        payload: &[u8],
    ) -> OperationId {
        let id = self.derived(lease.task, kind, to);
        self.expect_action(lease.task, to, payload, id);
        let request = EffectRequest::new(kind.clone(), to.clone(), payload.to_vec());
        assert_eq!(
            handle.kernel.request_effect(lease, request),
            Ok(id),
            "the derived id"
        );
        let stored = self.rig.operation(id);
        let intent = (
            stored.task,
            &stored.destination,
            stored.state,
            stored.payload_hash,
        );
        let want = (
            lease.task,
            to,
            OperationState::Intended,
            ContentHash::of(payload),
        );
        assert_eq!(intent, want, "the request stores its intent");
        id
    }

    fn fresh(&self, handle: &Handle, lease: &Lease, tag: &str) -> (OperationId, Vec<u8>) {
        let (kind, payload) = (self.kind(tag), self.payload(tag));
        let id = self.request(handle, lease, &kind, &tracker(), &payload);
        (id, payload)
    }

    fn held_ids(&self) -> Vec<OperationId> {
        self.writes().iter().map(Write::operation_id).collect()
    }

    fn expire(&self, lease: &Lease) {
        let past = Timestamp::from_millis(lease.expires_at.as_millis() + 1);
        self.rig.observer().set(past);
    }

    fn writes(&self) -> Vec<Write> {
        self.rig.ports.destination().writes(&tracker())
    }

    fn receipt_of(&self, id: OperationId) -> Receipt {
        let writes = self.writes();
        let held = writes.iter().find(|write| write.operation_id() == id);
        held.expect("a held write").receipt().clone()
    }

    #[track_caller]
    fn assert_confirmed(&self, id: OperationId) {
        let stored = self.rig.operation(id);
        let confirmed = (OperationState::Confirmed, Some(self.receipt_of(id)));
        assert_eq!((stored.state, stored.receipt), confirmed, "{id:?}");
    }

    #[track_caller]
    fn unreached(&self, handle: &Handle, lease: &Lease, id: OperationId) {
        let faults = handle.destination.faults_ran();
        let version = self.rig.row(&Key::Operation(id)).version();
        let commits = handle.store.records().commits();
        handle.destination.fail_next(PortErrorKind::Unavailable);
        let unreached = self.sent_after_mark(handle, id, || handle.kernel.dispatch(lease, id));
        assert_eq!(unreached, Err(KernelError::Unavailable));
        let rule = "the scripted Unavailable ran";
        assert_eq!(handle.destination.faults_ran(), faults + 1, "{rule}");
        let rule = "an unreached send commits its mark and no outcome";
        assert_eq!(handle.store.records().commits(), commits + 1, "{rule}");
        let row = self.rig.row(&Key::Operation(id));
        assert_eq!(row.version(), version + 1, "{rule}");
        assert_eq!(self.rig.operation(id).state, OperationState::Dispatched);
    }

    /// Runs `send`, a `dispatch` of `id` on `handle` that reaches `deliver`, and requires the row read at the
    /// entry to that `deliver` to be `Dispatched` one version above the row before the call.
    #[track_caller]
    fn sent_after_mark<T>(&self, handle: &Handle, id: OperationId, send: impl FnOnce() -> T) -> T {
        let prior = self.rig.row(&Key::Operation(id)).version();
        let view = self.rig.ports.worker();
        handle.destination.on_deliver(move || {
            let row = world_row(&view, id);
            let rule = "the send follows a mark of its own";
            assert_eq!(row.version(), prior + 1, "{rule}");
            let Record::Operation(operation) = row.into_record() else {
                panic!("a record other than an operation under {id:?}");
            };
            assert_eq!(operation.state, OperationState::Dispatched, "{rule}");
        });
        let hooks = handle.destination.hooks_ran();
        let sent = send();
        let rule = "the send's entry was checked";
        assert_eq!(handle.destination.hooks_ran(), hooks + 1, "{rule}");
        sent
    }

    fn land(&self, id: OperationId, payload: &[u8]) -> Receipt {
        let record = self.rig.operation(id);
        let shared = self.rig.ports.destination();
        shared
            .deliver(&record, payload)
            .expect("the test's write lands")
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

    /// `walk` requires `reconcile_task` to preserve the point-read count for `Key::Task(task)` in `handle.store`.
    #[track_caller]
    fn walk(&self, handle: &Handle, task: TaskId) -> Result<(), KernelError> {
        let key = Key::Task(task);
        let reads = handle.store.reads(&key);
        let walked = handle.kernel.reconcile_task(task);
        let rule = "reconcile_task reads no task row";
        assert_eq!(handle.store.reads(&key), reads, "{rule}");
        walked
    }
}

fn world_row(ports: &InMemoryPorts, id: OperationId) -> Versioned {
    let row = ports.record_store().get(&Key::Operation(id)).unwrap();
    row.expect("a stored operation")
}

fn advance_version(peer: Arc<Hooked>, id: OperationId) -> impl FnOnce() + Send {
    move || {
        let row = peer
            .get(&Key::Operation(id))
            .unwrap()
            .expect("a stored operation");
        let expect = Expect::Version(row.version());
        assert_eq!(
            peer.commit(Transaction::new().put(row.into_record(), expect)),
            Ok(())
        );
    }
}

#[track_caller]
fn claimed(kernel: &Kernel, task: TaskId) -> Lease {
    let lease = kernel.claim(task).unwrap();
    assert_eq!(lease.task, task, "the lease names the claimed task");
    lease
}

#[track_caller]
fn recorded(handle: &Handle, id: OperationId, receipt: Receipt) {
    let calls = handle.destination.calls();
    assert_eq!(handle.kernel.record_receipt(id, receipt), CONFIRMED);
    let rule = "record_receipt calls no destination";
    assert_eq!(handle.destination.calls(), calls, "{rule}");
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
                let task = world.task(Serves::Finding(world.subject()));
                let lease = claimed(&holder.kernel, task);
                let (kind, payload) = (world.kind("comment"), world.payload("holder"));
                let id = world.request(&holder, &lease, &kind, &tracker(), &payload);
                let marked = Arc::new(Mutex::new(None));
                let (seen, marks) = (world.rig.ports.worker(), marked.clone());
                successor.destination.on_deliver(move || {
                    let row = world_row(&seen, id);
                    let holder_mark = locked(&marks).expect("the holder's mark came first");
                    let rule = "the successor's send follows a mark of its own";
                    assert_eq!(row.version(), holder_mark + 1, "{rule}");
                    let Record::Operation(operation) = row.into_record() else {
                        panic!("a record other than an operation under {id:?}");
                    };
                    assert_eq!(operation.state, OperationState::Dispatched, "{rule}");
                });
                let (taker, ports) = (successor.kernel, world.rig.ports.worker());
                let expiry = lease.expires_at;
                let kept = Arc::new(Mutex::new(None));
                let (keeping, marking) = (kept.clone(), marked.clone());
                holder.destination.on_deliver(move || {
                    *locked(&marking) = Some(world_row(&ports, id).version());
                    ports
                        .record_store()
                        .set(Timestamp::from_millis(expiry.as_millis() + 1));
                    let taken = claimed(&taker, task);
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
                let rule = "the successor's send was checked at its entry";
                assert_eq!(successor.destination.hooks_ran(), 1, "{rule}");
                let log = [
                    call("holder", "deliver", id, &payload),
                    call("successor", "lookup", id, &[]),
                    call("successor", "deliver", id, &payload),
                ];
                assert_eq!(holder.destination.log(), log, "lost: {lost}");
                let writes = world.writes();
                assert_eq!(writes.len(), 1, "one held write");
                let held = (writes[0].operation_id(), writes[0].payload());
                assert_eq!(held, (id, &payload[..]), "the write of the one id");
                let receipt = writes[0].receipt().clone();
                let row = world.rig.row(&Key::Operation(id));
                assert_eq!(
                    locked(&kept).as_ref(),
                    Some(&row),
                    "the late outcome keeps the row"
                );
                world.assert_confirmed(id);
                assert_eq!(
                    holder.store.records().commits(),
                    3,
                    "claim, intent and mark"
                );
                let rule = "claim, mark and outcome: one mark for each holder's send";
                assert_eq!(successor.store.records().commits(), 3, "{rule}");
                let (shared, stored) = (world.rig.ports.destination(), world.rig.operation(id));
                let rule =
                    format!("a delivery again returns the held receipt (loss armed: {lost})");
                assert_eq!(shared.deliver(&stored, &payload), Ok(receipt), "{rule}");
                world.checked();
            }
        }

        #[test]
        fn first_unknown_returns_stored_state() {
            let world = World::new("first_unknown_returns_stored_state");
            let (worker, recorder) = (world.handle("worker"), world.handle("recorder"));
            let task = world.task(Serves::Goal);
            let lease = claimed(&worker.kernel, task);
            let request = |tag: &str| world.fresh(&worker, &lease, tag);
            let ((lost, _), (dropped, dropped_payload)) = (request("lost"), request("dropped"));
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

            let recorder = Arc::new(recorder);
            for (tag, expected) in [
                ("landed", CONFIRMED),
                ("unavailable", Err(KernelError::Unavailable)),
            ] {
                let (landed, landed_payload) = request(tag);
                let recording = recorder.clone();
                let hooked = world.rig.ports.worker();
                let payload = landed_payload.clone();
                let unavailable = expected.is_err();
                let hooks = worker.destination.hooks_ran();
                let faults = worker.destination.faults_ran();
                let kept = Arc::new(Mutex::new(None));
                let keeping = kept.clone();
                if unavailable {
                    worker.destination.fail_next(PortErrorKind::Unavailable);
                }
                worker.destination.on_deliver(move || {
                    let record = world_row(&hooked, landed);
                    let Record::Operation(marked) = record.into_record() else {
                        panic!("expected the marked operation");
                    };
                    let receipt = hooked.destination().deliver(&marked, &payload).unwrap();
                    recorded(&recording, landed, receipt);
                    *locked(&keeping) = Some(world_row(&hooked, landed));
                    if !unavailable {
                        hooked.destination().lose_next_response();
                    }
                });
                let commits = worker.store.records().commits();
                assert_eq!(worker.kernel.dispatch(&lease, landed), expected);
                assert_eq!(worker.destination.hooks_ran(), hooks + 1);
                let rule = "the peer's confirmation stands, and the send commits its mark alone";
                let row = world.rig.row(&Key::Operation(landed));
                assert_eq!(locked(&kept).as_ref(), Some(&row), "{rule}");
                assert_eq!(worker.store.records().commits(), commits + 1, "{rule}");
                assert_eq!(
                    worker.destination.faults_ran(),
                    faults + usize::from(unavailable)
                );
                world.assert_confirmed(landed);
                let stored = world.rig.operation(landed);
                let again = shared.destination().deliver(&stored, &landed_payload);
                assert_eq!(
                    again,
                    Ok(world.receipt_of(landed)),
                    "no fault remains armed"
                );
            }

            for id in [lost, dropped] {
                let unknown = KernelError::OutcomeUnknown;
                world.refused(&worker, unknown, || worker.kernel.dispatch(&lease, id));
            }
            let rule = "a reconcile returns the state it leaves stored";
            assert_eq!(worker.kernel.reconcile(lost), CONFIRMED, "{rule}");
            world.assert_confirmed(lost);

            let late = world.land(dropped, &dropped_payload);
            world.expire(&lease);
            let task_row = world.rig.row(&Key::Task(task));
            let sent = worker.destination.calls().len();
            let rule = "a walk with no live grant on the task confirms a held write";
            assert_eq!(world.walk(&worker, task), Ok(()), "{rule}");
            assert_eq!(
                worker.destination.calls()[sent..],
                lookups(&[dropped]),
                "{rule}"
            );
            let stored = world.rig.operation(dropped);
            let confirmed = (OperationState::Confirmed, Some(late));
            assert_eq!((stored.state, stored.receipt), confirmed, "{rule}");
            let rule = "the walk keeps the task row and its version";
            assert_eq!(world.rig.row(&Key::Task(task)), task_row, "{rule}");
            world.checked();
        }

        #[test]
        fn dispatched_absent_write_sent_again_once() {
            let world = World::new("dispatched_absent_write_sent_again_once");
            let (holder, successor) = (world.handle("holder"), world.handle("successor"));
            let task = world.task(Serves::Finding(world.subject()));
            let lease = claimed(&holder.kernel, task);
            let request = |tag: &str| world.fresh(&holder, &lease, tag);
            let ((first, first_payload), (second, second_payload)) =
                (request("first"), request("second"));
            let (found, found_payload) = request("found");
            for id in [first, second, found] {
                world.unreached(&holder, &lease, id);
            }
            let mut absent = [first, second, found];
            absent.sort();
            let rows = || absent.map(|id| world.rig.row(&Key::Operation(id)));
            let commits = || holder.store.records().commits();
            let (before, committed, sent) = (rows(), commits(), holder.destination.calls().len());
            assert_eq!(world.walk(&holder, task), Ok(()));
            let rule = "the walk looks up each Dispatched row with no write and goes on";
            assert_eq!(
                holder.destination.calls()[sent..],
                lookups(&absent),
                "{rule}"
            );
            assert_eq!((rows(), commits()), (before, committed), "{rule}");
            let sent = holder.destination.calls().len();
            world.unreached(&holder, &lease, first);
            let again = [
                ("lookup", first, vec![]),
                ("deliver", first, first_payload.clone()),
            ];
            let rule = "an unreached send again follows its lookup and leaves the row Dispatched";
            assert_eq!(holder.destination.calls()[sent..], again, "{rule}");
            assert!(
                world.writes().is_empty(),
                "an unreached destination holds no write"
            );

            let observed = || {
                let row = world.rig.row(&Key::Operation(first));
                (row, holder.store.records().commits())
            };
            let (before, sent) = (observed(), holder.destination.calls().len());
            let dispatched = Ok(OperationState::Dispatched);
            assert_eq!(holder.kernel.reconcile(first), dispatched);
            assert_eq!(holder.destination.calls()[sent..], lookups(&[first]));
            let rule = "a lookup that finds no write keeps the row and commits nothing";
            assert_eq!(observed(), before, "{rule}");
            let sent = sent + 1;
            let again =
                world.sent_after_mark(&holder, first, || holder.kernel.dispatch(&lease, first));
            assert_eq!(again, CONFIRMED);
            let again = [("lookup", first, vec![]), ("deliver", first, first_payload)];
            assert_eq!(
                holder.destination.calls()[sent..],
                again,
                "a lookup, then one send"
            );
            world.assert_confirmed(first);

            let landed = world.land(found, &found_payload);
            let sent = holder.destination.calls().len();
            assert_eq!(holder.kernel.dispatch(&lease, found), CONFIRMED);
            let rule = "a send again whose lookup finds the write sends nothing";
            assert_eq!(
                holder.destination.calls()[sent..],
                lookups(&[found]),
                "{rule}"
            );
            let stored = world.rig.operation(found);
            let confirmed = (OperationState::Confirmed, Some(landed));
            let rule = "the found write's receipt confirms the row";
            assert_eq!((stored.state, stored.receipt), confirmed, "{rule}");
            world.still(&holder, OperationState::Confirmed, || {
                holder.kernel.dispatch(&lease, found)
            });

            world.expire(&lease);
            let taken = claimed(&successor.kernel, task);
            let row = world.rig.row(&Key::Operation(second));
            assert_eq!(world.walk(&successor, task), Ok(()));
            let rule = "reconcile_task looks the open row up once and keeps it";
            assert_eq!(successor.destination.calls(), lookups(&[second]), "{rule}");
            assert_eq!(world.rig.row(&Key::Operation(second)), row, "{rule}");
            let lost = KernelError::LeaseLost;
            world.refused(&holder, lost, || holder.kernel.dispatch(&lease, second));
            let again = world.sent_after_mark(&successor, second, || {
                successor.kernel.dispatch(&taken, second)
            });
            assert_eq!(again, CONFIRMED);
            let again = [
                ("lookup", second, vec![]),
                ("lookup", second, vec![]),
                ("deliver", second, second_payload),
            ];
            let rule = "the reconcile's lookup, then a lookup and one send";
            assert_eq!(successor.destination.calls(), again, "{rule}");
            world.assert_confirmed(second);
            assert_eq!(world.writes().len(), 3, "one write for each operation");
            world.checked();
        }

        #[test]
        fn unknown_absent_write_rests() {
            let world = World::new("unknown_absent_write_rests");
            let (worker, successor) = (world.handle("worker"), world.handle("successor"));
            let task = world.task(Serves::Goal);
            let lease = claimed(&worker.kernel, task);
            let (id, payload) = world.fresh(&worker, &lease, "rests");
            world.rig.ports.destination().drop_next_request();
            assert_eq!(worker.kernel.dispatch(&lease, id), UNKNOWN);
            assert!(
                world.writes().is_empty(),
                "the dropped request holds no write"
            );
            let rests = world.rig.row(&Key::Operation(id));

            type Reconcile = fn(&World, &Handle, TaskId, OperationId);
            let one: Reconcile =
                |_, handle, _, id| assert_eq!(handle.kernel.reconcile(id), UNKNOWN);
            let whole: Reconcile =
                |world, handle, task, _| assert_eq!(world.walk(handle, task), Ok(()));
            let mut halves = [
                vec![one, one, one, whole],
                vec![one, one, whole, whole, whole],
            ];
            halves
                .iter_mut()
                .for_each(|half| world.stream.borrow_mut().shuffle(half));
            let rest = |handle: &Handle, reconciles: &[Reconcile]| {
                for reconcile in reconciles {
                    let before = handle.destination.calls().len();
                    reconcile(&world, handle, task, id);
                    let calls = handle.destination.calls();
                    assert_eq!(calls[before..], lookups(&[id]), "one lookup and no send");
                    let row = world.rig.row(&Key::Operation(id));
                    assert_eq!(row, rests, "the row and its version");
                }
            };
            rest(&worker, &halves[0]);
            world.expire(&lease);
            let expired = world.rig.task(task).0;
            let rule = "the fifth reconcile runs on an expired lease that no successor has taken";
            assert_eq!(expired.lease_expires_at, Some(lease.expires_at), "{rule}");
            rest(&worker, &[whole]);
            let taken = claimed(&successor.kernel, task);
            let row = world.rig.row(&Key::Operation(id));
            assert_eq!(row, rests, "the takeover keeps the row");
            rest(&successor, &halves[1]);

            let (next, _) = world.fresh(&successor, &taken, "other");
            assert_eq!(successor.kernel.dispatch(&taken, next), CONFIRMED);
            world.assert_confirmed(next);
            let (correlation, deadline) = (
                world.rig.correlation(),
                taken.expires_at.as_millis() + 60_000,
            );
            let wait = wait_on(correlation, deadline);
            let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            assert_eq!(successor.kernel.commit_step(&taken, park), Ok(()));
            assert_eq!(world.rig.task(task).0.state, TaskState::Waiting);
            let wait = world.rig.wait(correlation);
            let parked = (wait.task, wait.state, wait.deadline.as_millis());
            let rule = "the task parks behind its open wait";
            assert_eq!(parked, (task, WaitState::Open, deadline), "{rule}");
            assert_eq!(
                world.rig.row(&Key::Operation(id)),
                rests,
                "the park keeps the row"
            );

            let late = world.land(id, &payload);
            let rule = "reconcile_task takes no lease: the handle whose lease was taken confirms";
            assert_eq!(world.walk(&worker, task), Ok(()), "{rule}");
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
            world.still(&successor, (), || world.walk(&successor, absent));
            world.checked();
        }

        #[test]
        fn failed_operation_is_terminal() {
            let world = World::new("failed_operation_is_terminal");
            let (worker, other) = (world.handle("worker"), world.handle("other"));
            let task = world.task(Serves::Finding(world.subject()));
            let lease = claimed(&worker.kernel, task);
            let (kind, payload) = (world.kind("refused"), world.payload("refused"));
            let failed = world.request(&worker, &lease, &kind, &tracker(), &payload);
            worker.destination.fail_next(PortErrorKind::Refused);
            let state = OperationState::Failed;
            assert_eq!(worker.kernel.dispatch(&lease, failed), Ok(state));
            assert_eq!(worker.destination.faults_ran(), 1, "the refusal ran");
            assert_eq!(world.rig.operation(failed).state, state);
            assert!(world.writes().is_empty(), "a refused send holds no write");

            world.still(&worker, state, || worker.kernel.dispatch(&lease, failed));
            world.still(&other, state, || other.kernel.reconcile(failed));
            world.still(&other, (), || world.walk(&other, task));
            let same = EffectRequest::new(kind, tracker(), payload);
            world.still(&worker, failed, || {
                worker.kernel.request_effect(&lease, same)
            });
            let late = Receipt::new("late-receipt").unwrap();
            let illegal = KernelError::IllegalTransition;
            world.refused(&other, illegal, || {
                other.kernel.record_receipt(failed, late)
            });

            let (open, payload) = world.fresh(&worker, &lease, "unreached");
            world.unreached(&worker, &lease, open);
            let receipt = world.land(open, &payload);
            recorded(&other, open, receipt);
            world.assert_confirmed(open);

            let (again, _) = world.fresh(&worker, &lease, "again");
            world.unreached(&worker, &lease, again);
            let faults = worker.destination.faults_ran();
            worker.destination.fail_next(PortErrorKind::Refused);
            let refused =
                world.sent_after_mark(&worker, again, || worker.kernel.dispatch(&lease, again));
            assert_eq!(refused, UNKNOWN);
            let rule = "a refused send again leaves the outcome Unknown";
            assert_eq!(worker.destination.faults_ran(), faults + 1, "{rule}");
            assert_eq!(
                world.rig.operation(again).state,
                OperationState::Unknown,
                "{rule}"
            );

            let (moved, _) = world.fresh(&worker, &lease, "moved");
            let checked_before = other.store.ran().recorded;
            let hooks = worker.destination.hooks_ran();
            worker
                .destination
                .on_deliver(advance_version(other.store.clone(), moved));
            worker.destination.fail_next(PortErrorKind::Refused);
            assert_eq!(worker.kernel.dispatch(&lease, moved), UNKNOWN);
            assert_eq!(
                other.store.ran().recorded,
                checked_before + 1,
                "the peer's mark update ran the invariant check"
            );
            let rule = "a refused first send whose mark's version moved leaves the outcome Unknown";
            let ran = (
                worker.destination.hooks_ran(),
                worker.destination.faults_ran(),
            );
            assert_eq!(ran, (hooks + 1, faults + 2), "{rule}");
            assert_eq!(
                world.rig.operation(moved).state,
                OperationState::Unknown,
                "{rule}"
            );
            assert_eq!(world.held_ids(), [open], "the refused sends hold no write");
            world.checked();
        }

        #[test]
        fn successor_reconciles_at_wake() {
            let world = World::new("successor_reconciles_at_wake");
            let (holder, successor) = (world.handle("holder"), world.handle("successor"));
            let (peer, early_peer) = (world.handle("peer"), world.handle("early-peer"));
            let task = world.task(Serves::Finding(world.subject()));
            let bystander = world.task(Serves::Goal);
            let lease = claimed(&holder.kernel, task);
            let beside = claimed(&holder.kernel, bystander);
            let request = |lease: &Lease, tag: &str| world.fresh(&holder, lease, tag).0;
            let mut open =
                ["open-a", "open-b", "open-c", "open-d", "open-e"].map(|tag| request(&lease, tag));
            open.sort();
            // `resting` gets the lowest open id to test that reconciliation reaches later rows even when `resting` remains `Unknown`.
            // `conflicted` takes the third id, so `lost` stands behind the row whose commit conflicts on every seed.
            let [resting, killed, conflicted, mut roles @ ..] = open;
            world.stream.borrow_mut().shuffle(&mut roles);
            let [lost, skipped] = roles;
            let intended = request(&lease, "intended");
            let confirmed = request(&lease, "confirmed");
            let failed = request(&lease, "failed");
            let standing = request(&beside, "bystander");

            let shared = world.rig.ports.destination();
            shared.drop_next_request();
            assert_eq!(holder.kernel.dispatch(&lease, resting), UNKNOWN);
            for id in [lost, conflicted, skipped] {
                shared.lose_next_response();
                assert_eq!(holder.kernel.dispatch(&lease, id), UNKNOWN);
            }
            assert_eq!(holder.kernel.dispatch(&lease, confirmed), CONFIRMED);
            holder.destination.fail_next(PortErrorKind::Refused);
            let refused = holder.kernel.dispatch(&lease, failed);
            assert_eq!(refused, Ok(OperationState::Failed));
            assert_eq!(holder.destination.faults_ran(), 1, "the refusal ran");
            shared.lose_next_response();
            assert_eq!(holder.kernel.dispatch(&beside, standing), UNKNOWN);
            let records = holder.store.records();
            records.kill_after(records.commits() + 1);
            let unreached = holder.kernel.dispatch(&lease, killed);
            assert_eq!(unreached, Err(KernelError::Unavailable));
            assert!(records.killed(), "the kill refused the outcome commit");
            let states = [
                (resting, OperationState::Unknown),
                (killed, OperationState::Dispatched),
                (lost, OperationState::Unknown),
                (conflicted, OperationState::Unknown),
                (skipped, OperationState::Unknown),
                (intended, OperationState::Intended),
                (confirmed, OperationState::Confirmed),
                (failed, OperationState::Failed),
                (standing, OperationState::Unknown),
            ];
            for (id, state) in states {
                let stored = world.rig.operation(id).state;
                assert_eq!(stored, state, "{id:?} before the takeover");
            }
            let held = world.held_ids();
            let want = [lost, conflicted, skipped, confirmed, standing, killed];
            assert_eq!(held, want, "the held writes");
            let settled = [resting, intended, confirmed, failed, standing];
            let rows = || settled.map(|id| world.rig.row(&Key::Operation(id)));
            let before = rows();

            let settle = |peer: Handle, id: OperationId| {
                let (receipt, ports) = (world.receipt_of(id), world.rig.ports.worker());
                let kept = Arc::new(Mutex::new(None));
                let keeping = kept.clone();
                let hook = move || {
                    recorded(&peer, id, receipt);
                    *locked(&keeping) = Some(world_row(&ports, id));
                };
                (hook, kept)
            };
            // The first peer settles `skipped` right after the successor reads `resting`, so the successor reads
            // `skipped` settled. The second peer confirms `conflicted` after the successor plans that row's
            // confirmation and before the successor commits it, so the successor's commit loses to the peer's.
            let (early, skipped_row) = settle(early_peer, skipped);
            let (settle_late, conflicted_row) = settle(peer, conflicted);
            // The late peer reads the `killed` and `lost` rows as it runs, before its own confirmation.
            let (ports, seen) = (world.rig.ports.worker(), Arc::new(Mutex::new(None)));
            let seeing = seen.clone();
            let late = move || {
                let rows = (world_row(&ports, killed), world_row(&ports, lost));
                *locked(&seeing) = Some(rows);
                settle_late();
            };
            successor.store.after_get(Key::Operation(resting), early);
            world.expire(&lease);
            claimed(&successor.kernel, task);
            // The walk's point read of `conflicted` queues the late peer for the successor's next commit, the
            // confirmation it plans for that row, so the successor's own confirmation of `killed` precedes it.
            let queue = Arc::downgrade(&successor.store);
            successor
                .store
                .after_get(Key::Operation(conflicted), move || {
                    let store = queue.upgrade().expect("the successor walks");
                    store.before_commit(late);
                });
            let killed_version = world.rig.row(&Key::Operation(killed)).version();
            let lost_row = world.rig.row(&Key::Operation(lost));
            let (commits, attempts) = (
                successor.store.records().commits(),
                successor.store.commit_attempts().len(),
            );
            assert_eq!(world.walk(&successor, task), Ok(()));
            let ran = successor.store.ran();
            let rule = "both peers settled first";
            assert_eq!((ran.after_get, ran.before_commit), (2, 1), "{rule}");
            for (id, kept) in [(skipped, &skipped_row), (conflicted, &conflicted_row)] {
                let row = world.rig.row(&Key::Operation(id));
                assert_eq!(locked(kept).as_ref(), Some(&row), "the peer's row stands");
                world.assert_confirmed(id);
            }
            let rule =
                "the walk commits `killed`, loses `conflicted` to the peer and commits `lost`";
            let conflict = Err(CommitError::Conflict(Key::Operation(conflicted)));
            let walked = successor.store.commit_attempts().split_off(attempts);
            assert_eq!(walked, [Ok(()), conflict, Ok(())], "{rule}");
            let rule =
                "the late peer runs after the walk commits `killed` and before it commits `lost`";
            let (killed_seen, lost_seen) = locked(&seen).take().expect("the late peer ran");
            let Record::Operation(seen_operation) = killed_seen.record() else {
                panic!("{rule}: the `killed` key holds an operation");
            };
            assert_eq!(seen_operation.state, OperationState::Confirmed, "{rule}");
            assert_eq!(killed_seen.version(), killed_version + 1, "{rule}");
            assert_eq!(lost_seen, lost_row, "{rule}");
            assert_eq!(successor.store.records().commits(), commits + 2, "{rule}");
            let rule = "the successor's own commit confirms the Dispatched row";
            let killed_row = world.rig.row(&Key::Operation(killed));
            assert_eq!(killed_row.version(), killed_version + 1, "{rule}");
            world.assert_confirmed(killed);
            let mut looked = [resting, killed, conflicted, lost];
            looked.sort();
            // `resting` (Unknown) and `killed` (Dispatched) take the two lowest open ids, so an order by state
            // departs from the id order.
            let rule =
                "one lookup for each row of the task open at its read, in id order, and no send";
            assert_eq!(successor.destination.calls(), lookups(&looked), "{rule}");
            world.assert_confirmed(lost);
            assert_eq!(
                rows(),
                before,
                "the resting row and every settled row keep their state and version"
            );
            let unopened = [
                (intended, OperationState::Intended),
                (confirmed, OperationState::Confirmed),
                (failed, OperationState::Failed),
            ];
            for (id, state) in unopened {
                world.still(&successor, state, || successor.kernel.reconcile(id));
            }
            world.checked();
        }

        #[test]
        fn operation_id_holds_at_every_commit() {
            let world = World::new("operation_id_holds_at_every_commit");
            let (holder, successor) = (world.handle("holder"), world.handle("successor"));
            let finding = Serves::Finding(world.subject());
            let (first, second) = (world.task(finding), world.task(finding));
            let goal = world.task(Serves::Goal);
            let lease = claimed(&holder.kernel, first);
            let (comment, label) = (world.kind("comment"), world.kind("label"));

            let (stepped, labelled_payload) = (world.payload("stepped"), world.payload("label"));
            let id = world.derived(first, &comment, &tracker());
            let labelled = world.derived(first, &label, &tracker());
            world.expect_action(first, &tracker(), &stepped, id);
            world.expect_action(first, &tracker(), &labelled_payload, labelled);
            let effects = [(&comment, &stepped), (&label, &labelled_payload)];
            let effects = effects.map(|(kind, payload)| {
                EffectRequest::new(kind.clone(), tracker(), payload.clone())
            });
            let step = Step::new(vec![], vec![], effects.to_vec(), StepEnd::Continue);
            let commits = holder.store.records().commits();
            assert_eq!(holder.kernel.commit_step(&lease, step), Ok(()));
            let rule = "the step stores both intents in one commit";
            assert_eq!(holder.store.records().commits(), commits + 1, "{rule}");
            for (made, payload) in [(id, &stepped), (labelled, &labelled_payload)] {
                let stored = world.rig.operation(made);
                let intent = (stored.task, stored.state, stored.payload_hash);
                let want = (first, OperationState::Intended, ContentHash::of(payload));
                assert_eq!(intent, want, "the step stores both intents");
            }
            let ask = |lease: &Lease, kind: &EffectKind, to: &DestinationId, payload: &[u8]| {
                world.request(&holder, lease, kind, to, payload)
            };
            ask(&lease, &comment, &tracker(), &stepped);
            let mut wording = stepped;
            for tag in ["reworded", "reworded-again"] {
                wording = world.payload(tag);
                ask(&lease, &comment, &tracker(), &wording);
            }
            assert_eq!(
                world.rig.operation(id).payload_hash,
                ContentHash::of(&wording)
            );
            ask(&lease, &comment, &mail(), &world.payload("mail"));
            let goal_lease = claimed(&holder.kernel, goal);
            ask(&goal_lease, &comment, &tracker(), &world.payload("goal"));

            let second_lease = claimed(&holder.kernel, second);
            let shared_payload = world.payload("shared");
            ask(&second_lease, &comment, &tracker(), &shared_payload);
            let rule = "two tasks of one finding share one operation";
            assert_eq!(world.rig.operation(id).task, second, "{rule}");
            let wrong = KernelError::WrongTask;
            world.refused(&holder, wrong, || holder.kernel.dispatch(&lease, id));
            world.rig.ports.destination().lose_next_response();
            assert_eq!(holder.kernel.dispatch(&second_lease, id), UNKNOWN);
            world.still(&holder, (), || world.walk(&holder, first));
            assert_eq!(world.walk(&holder, second), Ok(()));
            world.assert_confirmed(id);

            world.expire(&lease);
            let taken = claimed(&successor.kernel, first);
            world.unreached(&successor, &taken, labelled);
            let receipt = world.land(labelled, &labelled_payload);
            recorded(&successor, labelled, receipt);
            world.assert_confirmed(labelled);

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

mod reconcile_task_errors {
    use super::*;

    /// `successor` claims the task after `holder` loses all three dispatch responses. The returned ids identify
    /// the `Unknown` rows in ascending order.
    fn three_open(
        world: &World,
        holder: &Handle,
        successor: &Handle,
    ) -> (TaskId, [OperationId; 3]) {
        let task = world.task(Serves::Goal);
        let lease = claimed(&holder.kernel, task);
        let mut open = ["first", "second", "third"].map(|tag| world.fresh(holder, &lease, tag).0);
        open.sort();
        let shared = world.rig.ports.destination();
        for id in open {
            shared.lose_next_response();
            assert_eq!(holder.kernel.dispatch(&lease, id), UNKNOWN);
        }
        world.expire(&lease);
        claimed(&successor.kernel, task);
        (task, open)
    }

    #[test]
    fn a_refused_confirmation_ends_the_walk() {
        let world = World::new("a_refused_confirmation_ends_the_walk");
        let (holder, successor) = (world.handle("holder"), world.handle("successor"));
        let (task, open) = three_open(&world, &holder, &successor);
        let later = || [open[1], open[2]].map(|id| world.rig.row(&Key::Operation(id)));
        let before = later();
        let records = successor.store.records();
        records.kill_after(records.commits() + 1);
        let walked = world.walk(&successor, task);
        assert_eq!(walked, Err(KernelError::Unavailable));
        assert!(records.killed(), "the kill refused the second confirmation");
        world.assert_confirmed(open[0]);
        assert_eq!(later(), before, "the rows from the refused one on stand");
        let rule = "the walk ends at the refused confirmation";
        assert_eq!(successor.destination.calls(), lookups(&open[..2]), "{rule}");
        world.checked();
    }

    #[test]
    fn a_confirmation_contended_through_every_attempt_ends_the_walk() {
        let world = World::new("a_confirmation_contended_through_every_attempt_ends_the_walk");
        let (holder, successor) = (world.handle("holder"), world.handle("successor"));
        let (task, open) = three_open(&world, &holder, &successor);
        // The kernel answers `Contended` after eight conflicting plans of one transaction.
        let attempts = 8;
        let middle = world.rig.row(&Key::Operation(open[1]));
        let (peer, queue) = (holder.store.clone(), successor.store.clone());
        // The successor commits the confirmation of `open[0]` before reading `open[1]`.
        successor.store.after_get(Key::Operation(open[1]), move || {
            for _ in 0..attempts {
                queue.before_commit(advance_version(peer.clone(), open[1]));
            }
        });
        let last = world.rig.row(&Key::Operation(open[2]));
        let commits = successor.store.records().commits();
        let walked = world.walk(&successor, task);
        assert_eq!(walked, Err(KernelError::Contended));
        let rule = "a peer's write moved the row before each attempt";
        assert_eq!(successor.store.ran().before_commit, attempts, "{rule}");
        world.assert_confirmed(open[0]);
        let contended = world.rig.row(&Key::Operation(open[1]));
        let rule = "the contended row holds its record, moved by the peer's writes alone";
        assert_eq!(contended.record(), middle.record(), "{rule}");
        let moved = middle.version() + u64::try_from(attempts).unwrap();
        assert_eq!(contended.version(), moved, "{rule}");
        let rule = "the successor commits the first confirmation alone";
        assert_eq!(successor.store.records().commits(), commits + 1, "{rule}");
        let rule = "the walk ends at the contended row";
        assert_eq!(world.rig.row(&Key::Operation(open[2])), last, "{rule}");
        assert_eq!(successor.destination.calls(), lookups(&open[..2]), "{rule}");
        world.checked();
    }
}

mod reconcile_task_pages {
    use super::*;

    #[test]
    fn the_walk_reaches_the_operations_past_the_first_page() {
        let world = World::new("the_walk_reaches_the_operations_past_the_first_page");
        let (holder, successor) = (world.handle("holder"), world.handle("successor"));
        let task = world.task(Serves::Goal);
        let lease = claimed(&holder.kernel, task);
        let page = PageLimit::MAX.get();
        let count = 2 * page + 1;
        let request = |n: usize| world.fresh(&holder, &lease, &format!("row{n}")).0;
        let mut ids: Vec<OperationId> = (0..count).map(request).collect();
        ids.sort();
        // The walk must pass a full page of Intended rows to reach the open rows on pages two and three.
        let open = [ids[page], ids[2 * page]];
        for id in open {
            world.rig.ports.destination().lose_next_response();
            assert_eq!(holder.kernel.dispatch(&lease, id), UNKNOWN);
        }
        world.expire(&lease);
        let taken = claimed(&successor.kernel, task);
        assert_eq!(world.walk(&successor, task), Ok(()));
        let rule =
            "one walk passes a page of Intended rows and looks up the open rows of two later pages";
        assert_eq!(successor.destination.calls(), lookups(&open), "{rule}");
        for id in open {
            world.assert_confirmed(id);
        }

        let first = ids[0];
        let second = ids[page + 1];
        for id in [first, second] {
            world.rig.ports.destination().lose_next_response();
            assert_eq!(successor.kernel.dispatch(&taken, id), UNKNOWN);
        }
        let faults = successor.store.clone();
        successor
            .store
            .after_read(move || faults.fail_next_read(PortErrorKind::Unavailable));
        world.refused(&successor, KernelError::Unavailable, || {
            world.walk(&successor, task)
        });
        assert_eq!(
            successor.store.ran().read_faults,
            1,
            "the second index page failed"
        );
        let sent = successor.destination.calls().len();
        assert_eq!(world.walk(&successor, task), Ok(()));
        let rule = "the walk again looks up the open rows of the first two pages, in id order";
        let calls = successor.destination.calls();
        assert_eq!(calls[sent..], lookups(&[first, second]), "{rule}");
        for id in [first, second] {
            world.assert_confirmed(id);
        }
        world.checked();
    }

    #[test]
    fn a_repeated_page_of_discarded_rows_ends_the_walk() {
        let world = World::new("a_repeated_page_of_discarded_rows_ends_the_walk");
        let holder = world.handle("holder");
        let task = world.task(Serves::Goal);
        let lease = claimed(&holder.kernel, task);
        for n in 0..PageLimit::MAX.get() {
            world.fresh(&holder, &lease, &format!("row{n}"));
        }
        holder.store.repeat_pages();
        world.refused(&holder, KernelError::Unavailable, || {
            world.walk(&holder, task)
        });
        let rule = "the first repeat of a full page of Intended rows ends the walk";
        assert_eq!(holder.store.ran().repeated, 1, "{rule}");
        world.checked();
    }

    /// `Foreign` prepends the task's own row to the first `OperationTask` page, so the walk meets a row of
    /// another kind.
    struct Foreign {
        inner: InMemoryRecordStore,
    }

    impl RecordStore for Foreign {
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.inner.now()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.inner.get(key)
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            panic!("a kernel verb scans the {kind:?} records")
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.inner.event_by_delivery(delivery)
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.inner.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.open_waits_of_task(task, after, limit)
        }

        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            let mut page = self.inner.records_with(entry, after, limit)?;
            if let (IndexEntry::OperationTask(task), None) = (entry, after) {
                let own = self.inner.get(&Key::Task(*task))?;
                page.insert(0, own.expect("the task's row"));
                page.truncate(limit.get());
            }
            Ok(page)
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_due(index, through, after, limit)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            self.inner.commit(transaction)
        }
    }

    #[test]
    fn a_row_of_another_kind_in_the_index_ends_the_walk() {
        let world = World::new("a_row_of_another_kind_in_the_index_ends_the_walk");
        let holder = world.handle("holder");
        let task = world.task(Serves::Goal);
        let lease = claimed(&holder.kernel, task);
        let (id, _) = world.fresh(&holder, &lease, "open");
        world.rig.ports.destination().lose_next_response();
        assert_eq!(holder.kernel.dispatch(&lease, id), UNKNOWN);
        let foreign = Arc::new(Foreign {
            inner: world.rig.worker_store(),
        });
        let destination = world.rig.destination.sharing("foreign", vec![]);
        let kernel = kernel_of(&world.rig, foreign.clone(), destination.clone());
        let (observer, caller) = (world.rig.observer(), &foreign.inner);
        let unavailable = KernelError::Unavailable;
        assert_refused(observer, caller, &destination, unavailable, || {
            kernel.reconcile_task(task)
        });
        world.checked();
    }
}

mod oracle_controls {
    use super::*;

    /// A world whose `worker` has requested one `Intended` operation of a goal task.
    fn requested(label: &str) -> (World, OperationId) {
        let world = World::new(label);
        let worker = world.handle("worker");
        let task = world.task(Serves::Goal);
        let lease = claimed(&worker.kernel, task);
        let (id, _) = world.fresh(&worker, &lease, "planted");
        (world, id)
    }

    fn judge(world: &World) {
        check(
            &world.rig.ports.worker(),
            world.rig.scope,
            &locked(&world.expected),
        );
    }

    #[test]
    #[should_panic(expected = "a receipt exactly when Confirmed")]
    fn the_check_refuses_a_receipt_on_an_open_row() {
        let (world, id) = requested("the_check_refuses_a_receipt_on_an_open_row");
        let mut planted = world.rig.operation(id);
        planted.receipt = Some(Receipt::new("planted").unwrap());
        world.rig.put(Record::Operation(planted));
        judge(&world);
    }

    #[test]
    #[should_panic(expected = "the receipt is the one held write's (L-5)")]
    fn the_check_refuses_a_confirmed_row_with_another_receipt() {
        let world = World::new("the_check_refuses_a_confirmed_row_with_another_receipt");
        let worker = world.handle("worker");
        let task = world.task(Serves::Goal);
        let lease = claimed(&worker.kernel, task);
        let (id, _) = world.fresh(&worker, &lease, "sent");
        assert_eq!(worker.kernel.dispatch(&lease, id), CONFIRMED);
        assert_eq!(
            world.held_ids(),
            [id],
            "the destination holds the row's write"
        );
        let mut planted = world.rig.operation(id);
        planted.receipt = Some(Receipt::new("planted").unwrap());
        world.rig.put(Record::Operation(planted));
        judge(&world);
    }

    #[test]
    #[should_panic(expected = "the stored id is its action's (L-3)")]
    fn the_check_refuses_an_action_stored_under_another_id() {
        let (world, id) = requested("the_check_refuses_an_action_stored_under_another_id");
        let mut planted = world.rig.operation(id);
        let kind = world.kind("other");
        let (compartment, task, to) = (planted.compartment, planted.task, &planted.destination);
        planted.id = OperationId::derive(compartment, task, Serves::Goal, &kind, to);
        world.rig.put(Record::Operation(planted));
        judge(&world);
    }

    #[test]
    #[should_panic(expected = "the call writes, commits and calls nothing")]
    fn still_refuses_a_call_that_commits_and_sends() {
        let world = World::new("still_refuses_a_call_that_commits_and_sends");
        let worker = world.handle("worker");
        let task = world.task(Serves::Goal);
        let lease = claimed(&worker.kernel, task);
        let (id, _) = world.fresh(&worker, &lease, "sent");
        world.still(&worker, OperationState::Confirmed, || {
            worker.kernel.dispatch(&lease, id)
        });
    }

    #[test]
    #[should_panic(expected = "the check ran after each commit of the handle")]
    fn checked_refuses_a_handle_whose_commits_went_unchecked() {
        let world = World::new("checked_refuses_a_handle_whose_commits_went_unchecked");
        let store = Hooked::over(world.rig.worker_store());
        world.stores.borrow_mut().push(store.clone());
        let destination = world.rig.destination.sharing("unwatched", vec![]);
        let kernel = kernel_of(&world.rig, store, destination);
        let task = world.task(Serves::Goal);
        claimed(&kernel, task);
        world.checked();
    }
}
