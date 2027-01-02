//! Holders share one destination write per operation (L-1), an `Unknown` operation stays `Unknown` until a
//! held write settles it (L-2), a successor reconciles before it sends (L-2), each stored operation keeps its
//! derived id (L-3), and stored state agrees with the destination's writes (L-5).

use std::cell::RefCell;
use std::fmt::Debug;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex};

use tod_core::message;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::{Destination, Write};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary,
    Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Cause, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, DestinationId,
    EffectKind, Event, EventId, EventKind, Key, Operation, OperationId, OperationState, Receipt,
    Scope, ScopeId, ScopeName, Serves, SourceId, SubjectId, Task, TaskId, TaskState, Timestamp,
    TraceEntry, TraceId, TraceKind, WaitState, WorkerId,
};
use tod_core::verbs::{EffectRequest, Lease, Step, StepEnd};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;
#[path = "support/uncalled.rs"]
mod uncalled;

use support::*;

const RECEIPT: &str = "receipt completed";
const REFUSED: &str = "send InvalidInput destination-refused";
const NOT_FINAL: &str = "send UnknownOutcome destination-refused-not-final";
const NO_ANSWER: &str = "send UnknownOutcome destination-no-valid-answer";
const LEFT_OPEN: &str = "send UnknownOutcome mark-without-outcome";

struct Action {
    task: TaskId,
    to: DestinationId,
    payload: ContentHash,
    id: OperationId,
}

#[derive(Default)]
struct Expected {
    actions: Vec<Action>,
    /// Each task the fixture bound, with what it serves and the event the fixture passed to `bind`.
    tasks: Vec<(TaskId, Serves, EventId)>,
    /// Each opening event the fixture took in, with what it serves: its first subject, or the goal.
    opened: Vec<(EventId, Serves)>,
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
/// hash. From the commit that first stores it, before the fixture learns its id, each stored task is bound by
/// an opening event the fixture took in, and keeps the fixture's scope and compartment and serves what that
/// event served at intake, which is what the fixture asked for. Events outside the fixture's opening events,
/// such as a reply, judge no task. L-5: an operation holds a receipt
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
        let mut opened = false;
        let rule = "a task serves what its event serves (L-3)";
        for row in &rows {
            let Record::Event(event) = row.record() else {
                continue;
            };
            if event.task != Some(task.id) {
                continue;
            }
            let Some(&(_, serves)) = expected.opened.iter().find(|(id, _)| *id == event.id) else {
                continue;
            };
            opened = true;
            let fixture = (scope, compartment, serves);
            let stored = (task.scope, task.compartment, task.serves);
            assert_eq!(stored, fixture, "{rule}: {task:?} under {:?}", event.id);
            let subject = event
                .subjects
                .first()
                .copied()
                .map_or(Serves::Goal, Serves::Finding);
            assert_eq!(
                subject, task.serves,
                "a stored opener serves what its task serves: {:?}",
                event.id
            );
        }
        assert!(opened, "every stored task has its event (L-3): {task:?}");
        let made = expected.tasks.iter().find(|made| made.0 == task.id);
        if let Some(&(_, serves, _)) = made {
            let rule = "a known task keeps what the fixture asked for (L-3)";
            assert_eq!(task.serves, serves, "{rule}: {task:?}");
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
        locked(&self.expected).opened.push((event, serves));
        let task = self.rig.kernel.bind(event).unwrap().expect("a new task");
        locked(&self.expected).tasks.push((task, serves, event));
        let view = self.rig.ports.worker();
        check(&view, self.rig.scope, &locked(&self.expected));
        task
    }

    /// The fixture checks `OperationId::derive` against a digest it computes with `ContentHash::of` from an
    /// independent version 1 encoding.
    fn derived(&self, task: TaskId, kind: &EffectKind, to: &DestinationId) -> OperationId {
        let serves = {
            let expected = locked(&self.expected);
            let made = expected.tasks.iter().find(|made| made.0 == task);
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
        let traces = || self.rig.observer().scan(RecordKind::TraceEntry).unwrap();
        let entries = traces();
        handle.destination.fail_next(PortErrorKind::Unavailable);
        let unreached = self.sent_after_mark(handle, id, || handle.kernel.dispatch(lease, id));
        assert_eq!(unreached, Err(KernelError::Unavailable));
        assert_eq!(
            traces(),
            entries,
            "a mark with no outcome puts no trace entry"
        );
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
        sent_after_mark(&self.rig, &handle.destination, id, send)
    }

    fn reopen(&self, id: OperationId) -> Option<Receipt> {
        let mut row = self.rig.operation(id);
        let receipt = row.receipt.take();
        row.state = OperationState::Dispatched;
        self.rig.put(Record::Operation(row));
        receipt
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

    /// The first entry of the operation's task must cite the event the fixture passed to `bind` for that task,
    /// and that event alone among the fixture's opening events must hold the task in its stored row.
    #[track_caller]
    fn entries(&self, id: OperationId) -> Vec<String> {
        let task = self.rig.operation(id).task;
        let (bound, opened) = {
            let expected = locked(&self.expected);
            let bound = expected.tasks.iter().filter(|made| made.0 == task);
            let bound: Vec<EventId> = bound.map(|made| made.2).collect();
            let opened = expected.opened.iter().map(|(event, _)| *event);
            (bound, opened.collect::<Vec<EventId>>())
        };
        let [bound] = bound[..] else {
            panic!("one event the fixture bound to {task:?}: {bound:?}");
        };
        let first = self.rig.entry(task, "bind", &[]);
        assert_eq!(
            first.cause,
            Cause::By(Key::Event(bound)),
            "the first entry of {task:?} cites the event the fixture bound"
        );
        let started = opened
            .into_iter()
            .filter(|event| self.rig.event(*event).task == Some(task));
        let started: Vec<EventId> = started.collect();
        assert_eq!(
            started,
            [bound],
            "one opening event of {task:?}, the event the fixture bound"
        );
        self.entries_in_form();
        self.rig.outcome_entries(id)
    }

    /// Each stored trace entry must belong to a task the fixture bound, and the entries of each such task must
    /// stand in the form `Rig::entries_in_form` requires.
    #[track_caller]
    fn entries_in_form(&self) {
        let bound: Vec<TaskId> = locked(&self.expected)
            .tasks
            .iter()
            .map(|made| made.0)
            .collect();
        for entry in self.rig.trace_entries() {
            let rule = "each stored entry belongs to a task the fixture bound";
            assert!(bound.contains(&entry.task), "{rule}: {entry:?}");
        }
        for task in bound {
            self.rig.entries_in_form(task);
        }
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

fn owner() -> DestinationId {
    DestinationId::new(message::OWNER).unwrap()
}

fn name_of(stream: &mut Stream, tag: &str) -> ScopeName {
    ScopeName::new(&format!("{tag}-{:04x}", stream.draw() % 0x1_0000)).unwrap()
}

fn kind_of(stream: &mut Stream, tag: &str) -> EffectKind {
    EffectKind::new(&format!("{tag}-{}", stream.draw() % 1000)).unwrap()
}

fn scope_row(rig: &Rig, id: ScopeId) -> Scope {
    let Record::Scope(scope) = rig.row(&Key::Scope(id)).into_record() else {
        panic!("a record other than a scope under {id:?}");
    };
    scope
}

fn amend_scope(rig: &Rig, id: ScopeId, change: impl FnOnce(&mut Scope)) {
    let mut scope = scope_row(rig, id);
    change(&mut scope);
    rig.put(Record::Scope(scope));
}

fn grant(rig: &Rig, scopes: &[ScopeId], to: &DestinationId) {
    for &id in scopes {
        amend_scope(rig, id, |scope| {
            scope.authority = scope.authority.clone().with_publish(to.clone());
        });
    }
}

/// A scope id from a draw of the case's stream. Bit 64 of the draw is set, so the id differs from the rig's
/// root, which draws 1, and from every id the rig's own draws mint.
fn seeded_scope(rig: &Rig, draw: u64) -> ScopeId {
    ScopeId::mint(rig.at(), u128::from(draw) | 1 << 64).unwrap()
}

fn child_scope(rig: &Rig, stream: &mut Stream, parent: ScopeId, name: &ScopeName) -> ScopeId {
    let id = seeded_scope(rig, stream.draw());
    let mut scope = rig.scope_record(id, Some(parent), &[id]);
    scope.name = name.clone();
    rig.put(Record::Scope(scope));
    id
}

fn planted(rig: &Rig, stream: &mut Stream, scope: ScopeId) -> (Task, Lease) {
    let id = TaskId::mint(rig.at(), u128::from(stream.draw())).unwrap();
    let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), rig.at());
    rig.put(Record::Task(task.clone()));
    let lease = claimed(&rig.kernel, id);
    (task, lease)
}

/// `request_effect` of `kind` to `to` for the fixture's `task`, which must return the id `derived_for` gives
/// from the fixture's values.
fn intent_of(
    rig: &Rig,
    task: &Task,
    lease: &Lease,
    kind: EffectKind,
    to: DestinationId,
    body: &[u8],
) -> OperationId {
    intent_on(rig, &rig.kernel, task, lease, kind, to, body)
}

fn intent_on(
    rig: &Rig,
    kernel: &Kernel,
    task: &Task,
    lease: &Lease,
    kind: EffectKind,
    to: DestinationId,
    body: &[u8],
) -> OperationId {
    let want = derived_for(task, &kind, &to);
    let request = EffectRequest::new(kind, to.clone(), body.to_vec());
    let got = kernel.request_effect(lease, request);
    let rule = "a request stores its intent under the id derived from its task, kind and destination (L-3)";
    assert_eq!(got, Ok(want), "{rule}: task {:?}, to {to:?}", task.id);
    let state = rig.operation(want).state;
    assert_eq!(state, OperationState::Intended, "{rule}: {want:?}");
    want
}

/// Requires `dispatch` of `id` to confirm, failing with `said` where it does not, and the row read at the
/// entry to its `deliver` to be `Dispatched` one version above the row before the call.
#[track_caller]
fn marked_dispatch(rig: &Rig, lease: &Lease, id: OperationId, said: &str) {
    sent_after_mark(rig, &rig.destination, id, || {
        assert_eq!(rig.kernel.dispatch(lease, id), CONFIRMED, "{said}");
    });
}

/// `send` must trigger exactly one `deliver` hook on `destination`. At hook entry, operation `id` must be
/// `Dispatched`, and its row version must be exactly one greater than before `send`.
#[track_caller]
fn sent_after_mark<T>(
    rig: &Rig,
    destination: &Scripted,
    id: OperationId,
    send: impl FnOnce() -> T,
) -> T {
    let prior = rig.row(&Key::Operation(id)).version();
    let view = rig.ports.worker();
    destination.on_deliver(move || {
        let row = world_row(&view, id);
        let rule = "the send follows a mark of its own";
        assert_eq!(row.version(), prior + 1, "{rule}: {id:?}");
        let Record::Operation(operation) = row.into_record() else {
            panic!("a record other than an operation under {id:?}");
        };
        assert_eq!(
            operation.state,
            OperationState::Dispatched,
            "{rule}: {id:?}"
        );
    });
    let hooks = destination.hooks_ran();
    let sent = send();
    let rule = "the send's entry was checked";
    assert_eq!(destination.hooks_ran(), hooks + 1, "{rule}: {id:?}");
    sent
}

fn by_hand(task: TaskId, scope: ScopeId, label: &[u8], body: &[u8]) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend(task.to_bytes());
    bytes.extend(scope.to_bytes());
    bytes.push(u8::try_from(label.len()).unwrap());
    bytes.extend(label);
    bytes.extend(body);
    bytes
}

fn derived_for(task: &Task, kind: &EffectKind, to: &DestinationId) -> OperationId {
    OperationId::derive(task.compartment, task.id, task.serves, kind, to)
}

fn plant(
    rig: &Rig,
    task: &Task,
    kind: &EffectKind,
    scope: ScopeId,
    state: OperationState,
    bytes: &[u8],
) -> OperationId {
    let id = derived_for(task, kind, &owner());
    let blobs = rig.ports.ports().blob_store;
    let hash = blobs.put(task.compartment, bytes).unwrap();
    let mut operation = Operation::new(
        id,
        task.id,
        hash,
        owner(),
        scope,
        task.compartment,
        rig.at(),
    );
    operation.state = state;
    rig.put(Record::Operation(operation));
    id
}

fn held_writes(rig: &Rig, to: &DestinationId, id: OperationId) -> Vec<Vec<u8>> {
    let writes = rig.ports.destination().writes(to);
    let held = writes.iter().filter(|write| write.operation_id() == id);
    held.map(|write| write.payload().to_vec()).collect()
}

fn scope_rows_read(store: &Hooked) -> usize {
    let gets = store.gets();
    let scopes = gets.iter().filter(|key| matches!(key, Key::Scope(_)));
    scopes.count()
}

fn counted_kernel(rig: &Rig) -> (Kernel, Arc<NoScan>, Arc<Counted>) {
    let (ports, store) = rig.worker_ports();
    let (kernel, blobs) = counted_over(rig, ports);
    (kernel, store, blobs)
}

fn counted_over(rig: &Rig, mut ports: Ports) -> (Kernel, Arc<Counted>) {
    let blobs = Counted::under(&mut ports);
    ports.destination = rig.destination.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (kernel, blobs)
}

fn counted_rig<S: RecordStore + 'static>(
    over: impl FnOnce(InMemoryRecordStore) -> Arc<S>,
) -> (Rig, Arc<S>, Arc<Counted>) {
    let (mut rig, store) = Rig::over(over);
    let mut ports = rig.ports.worker().ports();
    ports.record_store = store.clone();
    let (kernel, counted) = counted_over(&rig, ports);
    rig.kernel = kernel;
    (rig, store, counted)
}

const NO_MODEL: &str = "the reply case's rig holds no model port (F1)";

/// Kernels built from `rig.ports` retain the working model.
fn rig_without_model<S: RecordStore + 'static>(
    over: impl FnOnce(InMemoryRecordStore) -> Arc<S>,
) -> (Rig, Arc<S>) {
    let (mut rig, store) = Rig::over(over);
    let mut ports = rig.ports.ports();
    ports.record_store = store.clone();
    ports.destination = rig.destination.clone();
    ports.blob_store = rig.blobs.clone();
    ports.model_access = uncalled::Uncalled::new(NO_MODEL);
    rig.kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (rig, store)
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
                let want = entry_set(&[RECEIPT, LEFT_OPEN]);
                assert_eq!(
                    world.entries(landed),
                    want,
                    "{tag}: the entries of the receipt"
                );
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
            for id in [lost, dropped] {
                let want = entry_set(&[NO_ANSWER, RECEIPT]);
                assert_eq!(world.entries(id), want, "the entries of {id:?}");
            }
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
            for id in absent {
                let rule = "a Dispatched row with no outcome holds no entry";
                assert_eq!(world.entries(id), entry_set(&[]), "{rule}: {id:?}");
            }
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
            let rule = "a send again that confirms settles the earlier mark";
            let want = entry_set(&[RECEIPT, LEFT_OPEN]);
            assert_eq!(world.entries(first), want, "{rule}");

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
            let rule = "a lookup that finds the write settles the earlier mark";
            let want = entry_set(&[RECEIPT, LEFT_OPEN]);
            assert_eq!(world.entries(found), want, "{rule}");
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
            let rule = "a successor's send again that confirms settles the earlier mark";
            let want = entry_set(&[RECEIPT, LEFT_OPEN]);
            assert_eq!(world.entries(second), want, "{rule}");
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

            let (again, again_payload) = world.fresh(&worker, &lease, "again");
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

            let (vanished, _) = world.fresh(&worker, &lease, "vanished");
            worker
                .destination
                .on_deliver(advance_version(other.store.clone(), vanished));
            world.rig.ports.destination().lose_next_response();
            assert_eq!(worker.kernel.dispatch(&lease, vanished), UNKNOWN);
            let rule = "a lost answer to a first send whose mark's version moved leaves the outcome Unknown";
            let ran = (
                worker.destination.hooks_ran(),
                worker.destination.faults_ran(),
            );
            assert_eq!(ran, (hooks + 2, faults + 2), "{rule}");
            let stored = world.rig.operation(vanished);
            let unknown = (OperationState::Unknown, None);
            assert_eq!((stored.state, stored.receipt), unknown, "{rule}");
            let mut held = world.held_ids();
            held.sort();
            let mut want = vec![open, vanished];
            want.sort();
            let rule =
                "the refused sends hold no write, and the send whose answer was lost holds one";
            assert_eq!(held, want, "{rule}");

            let (drifted, _) = world.fresh(&worker, &lease, "drifted");
            worker
                .destination
                .on_deliver(advance_version(other.store.clone(), drifted));
            assert_eq!(worker.kernel.dispatch(&lease, drifted), CONFIRMED);
            let rule = "a first send whose mark's version moved confirms with its own receipt";
            assert_eq!(worker.destination.hooks_ran(), hooks + 3, "{rule}");
            world.assert_confirmed(drifted);
            let sets = [
                (failed, entry_set(&[REFUSED])),
                (open, entry_set(&[RECEIPT, LEFT_OPEN])),
                (again, entry_set(&[NOT_FINAL, LEFT_OPEN])),
                (moved, entry_set(&[NOT_FINAL, LEFT_OPEN])),
                (vanished, entry_set(&[NO_ANSWER, LEFT_OPEN])),
                (drifted, entry_set(&[RECEIPT, LEFT_OPEN])),
            ];
            for (id, want) in sets {
                assert_eq!(world.entries(id), want, "the entries of {id:?}");
            }

            let contended = Err(KernelError::Contended);
            let receipt = world.reopen(open).expect("the stored receipt");
            let before = snapshot(world.rig.observer());
            let rule = "an outcome over filled entry keys ends Contended and stores nothing";
            assert_eq!(other.kernel.reconcile(open), contended, "{rule}");
            assert_eq!(snapshot(world.rig.observer()), before, "{rule}");
            world.refused(&other, KernelError::Contended, || {
                other.kernel.record_receipt(open, receipt)
            });

            let (alone, _) = world.fresh(&worker, &lease, "alone");
            assert_eq!(worker.kernel.dispatch(&lease, alone), CONFIRMED);
            let rule = "a first send confirmed under its own mark holds the receipt's entry alone";
            assert_eq!(world.entries(alone), entry_set(&[RECEIPT]), "{rule}");
            let receipt = world.reopen(alone).expect("the stored receipt");
            let before = snapshot(world.rig.observer());
            let rule = "an outcome over a filled receipt key ends Contended and stores nothing";
            assert_eq!(other.kernel.reconcile(alone), contended, "{rule}");
            assert_eq!(snapshot(world.rig.observer()), before, "{rule}");
            world.refused(&other, KernelError::Contended, || {
                other.kernel.record_receipt(alone, receipt)
            });

            let rule = "the refused send again holds no receipt";
            assert_eq!(world.reopen(again), None, "{rule}");
            let receipt = world.land(again, &again_payload);
            let before = snapshot(world.rig.observer());
            let rule = "an outcome over a filled left-open key ends Contended and stores nothing";
            assert_eq!(other.kernel.reconcile(again), contended, "{rule}");
            assert_eq!(snapshot(world.rig.observer()), before, "{rule}");
            world.refused(&other, KernelError::Contended, || {
                other.kernel.record_receipt(again, receipt)
            });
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
            let sets = [
                (resting, entry_set(&[NO_ANSWER])),
                (killed, entry_set(&[RECEIPT, LEFT_OPEN])),
                (lost, entry_set(&[NO_ANSWER, RECEIPT])),
                (conflicted, entry_set(&[NO_ANSWER, RECEIPT])),
                (skipped, entry_set(&[NO_ANSWER, RECEIPT])),
                (intended, entry_set(&[])),
                (confirmed, entry_set(&[RECEIPT])),
                (failed, entry_set(&[REFUSED])),
                (standing, entry_set(&[NO_ANSWER])),
            ];
            for (id, want) in sets {
                assert_eq!(world.entries(id), want, "the entries of {id:?}");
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
            let rule = "the entries stand under the task that holds the operation at the outcome";
            let want = entry_set(&[NO_ANSWER]);
            assert_eq!(world.entries(id), want, "{rule}: the dispatch");
            world.still(&holder, (), || world.walk(&holder, first));
            assert_eq!(world.walk(&holder, second), Ok(()));
            world.assert_confirmed(id);
            let want = entry_set(&[NO_ANSWER, RECEIPT]);
            assert_eq!(world.entries(id), want, "{rule}: the walk");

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

        #[test]
        fn owner_message_carries_scope_label_and_task() {
            let mut stream = Stream::new(tod_seed(), "owner_message_carries_scope_label_and_task");
            let (rig, store) = Rig::over(Hooked::over);
            let (root_name, child_name) =
                (name_of(&mut stream, "ops"), name_of(&mut stream, "build"));
            amend_scope(&rig, rig.scope, |scope| scope.name = root_name.clone());
            let child = child_scope(&rig, &mut stream, rig.scope, &child_name);
            grant(&rig, &[rig.scope, child], &owner());
            let names = [root_name.as_str(), child_name.as_str()];
            let ids = [
                tod_core::records::id_text(rig.scope.to_bytes()),
                tod_core::records::id_text(child.to_bytes()),
            ];
            let apart = names[0] != names[1] && ids.iter().all(|id| !names.contains(&id.as_str()));
            let rule = "the two names differ from each other and from each scope's id text";
            assert!(apart, "{rule}: names {names:?}, ids {ids:?}");
            let body = "first line\nshalom \u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{1b}[31mred\u{1b}[0m \
                        \u{e0074}\u{e0061}\u{e0067}\u{e007f} \u{202e}reversed \u{9b}2J \
                        joined\u{200d}here see https://build.example.com/run";
            let expected = "first line\nshalom \u{5e9}\u{5dc}\u{5d5}\u{5dd} [31mred[0m  reversed 2J \
                            joinedhere see https://build.example.com/run";
            let (root_task, root_lease) = planted(&rig, &mut stream, rig.scope);
            let (child_task, child_lease) = planted(&rig, &mut stream, child);
            let (asked, stepped) = (
                kind_of(&mut stream, "notice"),
                kind_of(&mut stream, "report"),
            );
            let reads = || [rig.scope, child].map(|id| store.reads(&Key::Scope(id)));
            let scope_gets = |from: usize| -> Vec<Key> {
                let gets = store.gets().split_off(from);
                let scopes = gets.into_iter().filter(|key| matches!(key, Key::Scope(_)));
                scopes.collect()
            };
            let before = reads();
            let asked_from = store.gets().len();
            let root_id = intent_of(
                &rig,
                &root_task,
                &root_lease,
                asked,
                owner(),
                body.as_bytes(),
            );
            let intent_reads = reads();
            let asked_gets = scope_gets(asked_from);
            let root_intent = rig.operation(root_id);
            let effect = EffectRequest::new(stepped.clone(), owner(), body.as_bytes().to_vec());
            let step = Step::new(vec![], vec![], vec![effect], StepEnd::Continue);
            let rule = "a continuing step plans its effect";
            let stepped_from = store.gets().len();
            assert_eq!(rig.kernel.commit_step(&child_lease, step), Ok(()), "{rule}");
            let stepped_gets = scope_gets(stepped_from);
            let child_id = derived_for(&child_task, &stepped, &owner());
            let child_intent = rig.operation(child_id);
            let sent = [
                (&root_task, &root_lease, &root_name, root_id, root_intent),
                (
                    &child_task,
                    &child_lease,
                    &child_name,
                    child_id,
                    child_intent,
                ),
            ];
            for (task, lease, name, id, intent) in sent {
                let (from, scope) = (task.id, task.scope);
                let seen = format!("task {from:?}, scope {scope:?}, name {name:?}");
                let blobs = rig.ports.ports().blob_store;
                let bytes = blobs.get(intent.compartment, &intent.payload_hash).unwrap();
                let rule = "the intent stores a message to the owner under its task's header (F1)";
                let shown = format!("{rule}, so its mark passes: {seen}, stored bytes {bytes:?}");
                marked_dispatch(&rig, lease, id, &shown);
                let stored = rig.operation(id);
                let want = by_hand(
                    task.id,
                    task.scope,
                    name.as_str().as_bytes(),
                    expected.as_bytes(),
                );
                let rule =
                    "a message to the owner holds its task's header and the stripped body (F1)";
                let held = held_writes(&rig, &owner(), id);
                assert_eq!(held, std::slice::from_ref(&want), "{rule}: {seen}");
                let rule =
                    "payload_hash names the envelope the destination holds, from the intent on";
                let seen = (intent.state, intent.payload_hash, stored.payload_hash);
                let want = ContentHash::of(&want);
                assert_eq!(
                    seen,
                    (OperationState::Intended, want, want),
                    "{rule}: the Intended and the final row of {id:?}"
                );
            }
            let rule = "the blob store holds the run's own bytes under no hash (F1)";
            let blobs = rig.ports.ports().blob_store;
            for task in [&root_task, &child_task] {
                let raw = ContentHash::of(body.as_bytes());
                let raw = blobs.get(task.compartment, &raw).unwrap();
                assert_eq!(raw, None, "{rule}: the compartment of {:?}", task.id);
            }
            let rule = "an intent to the owner reads its task's own scope row once";
            assert_eq!(
                intent_reads,
                [before[0] + 1, before[1]],
                "{rule}: reads of the two scope rows"
            );
            let own = |scope: ScopeId| vec![Key::Scope(scope)];
            let seen = (asked_gets, stepped_gets);
            assert_eq!(
                seen,
                (own(rig.scope), own(child)),
                "{rule}, and no other scope row: the scope keys read by the request and by the step"
            );
            let before = reads();
            let tracked_from = store.gets().len();
            let comment = kind_of(&mut stream, "comment");
            let tracked = intent_of(
                &rig,
                &root_task,
                &root_lease,
                comment,
                tracker(),
                body.as_bytes(),
            );
            let rule = "an intent to another destination reads no scope row (C3)";
            assert_eq!(reads(), before, "{rule}: reads of the two scope rows");
            let tracked_gets = scope_gets(tracked_from);
            assert_eq!(
                tracked_gets,
                Vec::<Key>::new(),
                "{rule}: the scope keys read by the request"
            );
            let intent = rig.operation(tracked).payload_hash;
            let rule = "a granted message to tracker sends";
            marked_dispatch(&rig, &root_lease, tracked, rule);
            let rule = "another destination holds the run's bytes as given (C3)";
            let held = held_writes(&rig, &tracker(), tracked);
            assert_eq!(held, [body.as_bytes().to_vec()], "{rule}");
            let hashes = (intent, rig.operation(tracked).payload_hash);
            let want = ContentHash::of(body.as_bytes());
            assert_eq!(
                hashes,
                (want, want),
                "{rule}: the Intended and the final row of {tracked:?}"
            );
        }

        #[test]
        fn unlabelled_owner_message_passes_no_mark() {
            let mut stream = Stream::new(tod_seed(), "unlabelled_owner_message_passes_no_mark");
            let (rig, store, counted) = counted_rig(NoScan::over);
            let name = name_of(&mut stream, "ops");
            amend_scope(&rig, rig.scope, |scope| scope.name = name.clone());
            grant(&rig, &[rig.scope], &owner());
            let (task, lease) = planted(&rig, &mut stream, rig.scope);
            let other_task = TaskId::mint(rig.at(), u128::from(stream.draw())).unwrap();
            let other_scope = seeded_scope(&rig, stream.draw());
            let (label, body) = (name.as_str().as_bytes(), b"deploy finished");
            let long = "a".repeat(ScopeName::MAX_LEN + 1);
            let wrong = [
                ("a raw payload", body.to_vec(), rig.scope),
                (
                    "another task's envelope",
                    by_hand(other_task, rig.scope, label, body),
                    rig.scope,
                ),
                (
                    "another scope's envelope",
                    by_hand(task.id, other_scope, label, body),
                    other_scope,
                ),
                (
                    "a 65-byte label",
                    by_hand(task.id, rig.scope, long.as_bytes(), body),
                    rig.scope,
                ),
            ];
            let earlier = name_of(&mut stream, "earlier");
            let control = by_hand(
                task.id,
                rig.scope,
                earlier.as_str().as_bytes(),
                b"one \xff byte, \x1b[0m and a joiner\xe2\x80\x8d",
            );
            let denied = KernelError::Denied(DenialKind::Publish);
            let mut planted_kinds = 0;
            for state in [OperationState::Intended, OperationState::Dispatched] {
                for (row, bytes, scope) in &wrong {
                    planted_kinds += 1;
                    let kind = kind_of(&mut stream, &format!("notice{planted_kinds}"));
                    let id = plant(&rig, &task, &kind, *scope, state, bytes);
                    let refuse = |row: &str| {
                        eprintln!(
                            "rule: an operation to owner passes no mark without a header of the leased \
                             task and its scope (FD-MARK); row: {row}, {state:?}, {id:?}"
                        );
                        let dispatch = || rig.kernel.dispatch(&lease, id);
                        let caller = store.records();
                        let puts_from = locked(&counted.puts).len();
                        assert_refused(
                            rig.observer(),
                            caller,
                            &rig.destination,
                            denied.clone(),
                            dispatch,
                        );
                        let rule = "a mark refused for its header puts no blob";
                        let puts = counted.puts_since(puts_from);
                        assert_eq!(
                            puts,
                            Vec::<CompartmentId>::new(),
                            "{rule}: the compartment of each blob put of the call, {row}, {state:?}"
                        );
                    };
                    refuse(row);
                    if *scope != rig.scope {
                        // The header's scope alone differs from the task's once the row holds the task's scope.
                        plant(&rig, &task, &kind, rig.scope, state, bytes);
                        refuse(&format!(
                            "{row}, the operation row under the task's own scope"
                        ));
                    }
                    plant(&rig, &task, &kind, rig.scope, state, &control);
                    let rule = "the control sends once with exactly its stored bytes";
                    let logged = rig.destination.calls().len();
                    marked_dispatch(&rig, &lease, id, &format!("{rule}: {row}, {state:?}"));
                    let calls = rig.destination.calls().split_off(logged);
                    let deliver = ("deliver", id, control.clone());
                    let want = match state {
                        OperationState::Intended => vec![deliver],
                        _ => [lookups(&[id]), vec![deliver]].concat(),
                    };
                    assert_eq!(
                        calls, want,
                        "{rule}: the destination's calls, {row}, {state:?}"
                    );
                    let held = held_writes(&rig, &owner(), id);
                    assert_eq!(
                        held,
                        std::slice::from_ref(&control),
                        "{rule}: {row}, {state:?}"
                    );
                }
            }
            assert_eq!(
                planted_kinds, 8,
                "four kinds of operation, each in two states"
            );
            let kind = kind_of(&mut stream, "held");
            let id = plant(
                &rig,
                &task,
                &kind,
                rig.scope,
                OperationState::Dispatched,
                &control,
            );
            let destination = rig.ports.destination();
            let receipt = destination.deliver(&rig.operation(id), &control).unwrap();
            let rule =
                "a send again whose write the destination holds confirms by its lookup alone";
            let logged = rig.destination.calls().len();
            assert_eq!(rig.kernel.dispatch(&lease, id), CONFIRMED, "{rule}: {id:?}");
            let calls = rig.destination.calls().split_off(logged);
            assert_eq!(calls, lookups(&[id]), "{rule}: the destination's calls");
            let stored = rig.operation(id);
            let settled = (stored.state, stored.receipt);
            assert_eq!(
                settled,
                (OperationState::Confirmed, Some(receipt)),
                "{rule}: {id:?}"
            );
        }

        #[test]
        fn reply_binds_to_named_task_without_model() {
            let mut stream = Stream::new(tod_seed(), "reply_binds_to_named_task_without_model");
            let (rig, store) = rig_without_model(Hooked::over);
            let name = name_of(&mut stream, "ops");
            amend_scope(&rig, rig.scope, |scope| scope.name = name);
            grant(&rig, &[rig.scope], &owner());
            let (task, lease) = planted(&rig, &mut stream, rig.scope);
            let question = kind_of(&mut stream, "question");
            let id = intent_of(&rig, &task, &lease, question, owner(), b"which build?");
            marked_dispatch(&rig, &lease, id, "the question sends");
            let held = held_writes(&rig, &owner(), id);
            let [write] = &held[..] else {
                panic!("one held write for {id:?}, held {held:?}");
            };
            let read = message::read(write).expect("the held write reads as an envelope");
            let named = read.task;
            assert_eq!(named, task.id, "the header names the sending task");
            let kind = EventKind::new("reply").unwrap();
            let payload = format!("yes {:016x}", stream.draw()).into_bytes();
            let arrival = |key: String| {
                let key = DeliveryKey::new(&key).unwrap();
                Arrival::new(key, kind.clone(), vec![], payload.clone())
            };
            let reply = arrival(format!("reply-{:016x}", stream.draw())).with_task(named);
            let event = rig.take_in(reply);
            let tasks = || rig.observer().scan(RecordKind::Task).unwrap();
            let (reads, commits) = (store.reads(&Key::Event(event)), store.records().commits());
            let task_reads = store.reads(&Key::Task(named));
            let before = tasks();
            let bind_from = store.gets().len();
            store.before_read(|| {});
            let indexed = store.ran().before_read;
            let bound = rig.kernel.bind(event);
            let bind_gets = store.gets().split_off(bind_from);
            let rule = "a reply binds to the task it names after one read, with no commit or new task (F1)";
            assert_eq!(bound, Ok(Some(named)), "{rule}: event {event:?}");
            assert_eq!(store.ran().before_read, indexed, "{rule}: indexed reads");
            let one = vec![Key::Event(event)];
            assert_eq!(bind_gets, one, "{rule}: the keys read by the bind");
            let read_again = store.reads(&Key::Event(event));
            assert_eq!(read_again, reads + 1, "{rule}: reads of the event's row");
            let task_read = store.reads(&Key::Task(named));
            assert_eq!(
                task_read, task_reads,
                "{rule}: reads of the row of task {named:?}"
            );
            assert_eq!(store.records().commits(), commits, "{rule}: commits");
            assert_eq!(tasks(), before, "{rule}: the task rows");
            let fresh = rig.take_in(arrival(format!("again-{:016x}", stream.draw())));
            let made = rig.kernel.bind(fresh);
            let made = made
                .expect("bind answers")
                .expect("a like arrival with no task binds a new task");
            let rule = "a like arrival that names no task makes a new task";
            assert_ne!(made, named, "{rule}");
            assert_eq!(tasks().len(), before.len() + 1, "{rule}: the task rows");
        }

        #[test]
        fn third_party_message_needs_own_grant() {
            let mut stream = Stream::new(tod_seed(), "third_party_message_needs_own_grant");
            let (rig, store) = Rig::over(NoScan::over);
            let name = name_of(&mut stream, "team");
            let child = child_scope(&rig, &mut stream, rig.scope, &name);
            let (task, lease) = planted(&rig, &mut stream, child);
            let refuse = |row: &str, id: OperationId| {
                eprintln!(
                    "rule: a send passes only where every scope of the chain grants its exact \
                     destination id (FD-PARTY); row: {row}, {id:?}"
                );
                let denied = KernelError::Denied(DenialKind::Publish);
                let dispatch = || rig.kernel.dispatch(&lease, id);
                assert_refused(
                    rig.observer(),
                    store.records(),
                    &rig.destination,
                    denied,
                    dispatch,
                );
            };
            let notice = kind_of(&mut stream, "notice");
            let to_owner = intent_of(&rig, &task, &lease, notice, owner(), b"build green");
            let beside = |row: &str, near: [&str; 2], id: OperationId| {
                let bare = [child, rig.scope].map(|scope| scope_row(&rig, scope));
                for near in near {
                    let near = DestinationId::new(near).unwrap();
                    grant(&rig, &[child, rig.scope], &near);
                }
                refuse(row, id);
                for scope in bare {
                    rig.put(Record::Scope(scope));
                }
            };
            let root_alone = |row: &str, to: &DestinationId, id: OperationId| {
                let granted = scope_row(&rig, child);
                let fresh = rig.scope_record(child, Some(rig.scope), &[child]);
                amend_scope(&rig, child, |scope| scope.authority = fresh.authority);
                grant(&rig, &[rig.scope], to);
                refuse(row, id);
                rig.put(Record::Scope(granted));
            };
            refuse("owner under a chain that grants tracker alone", to_owner);
            let row = "owner under a chain that grants tracker, own and owners";
            beside(row, ["own", "owners"], to_owner);
            grant(&rig, &[child], &owner());
            refuse("owner granted in the task's own scope alone", to_owner);
            root_alone("owner granted in the root alone", &owner(), to_owner);
            let rule = "a message to owner sends once owner is granted in every scope";
            marked_dispatch(&rig, &lease, to_owner, rule);
            let want = by_hand(task.id, child, name.as_str().as_bytes(), b"build green");
            assert_eq!(held_writes(&rig, &owner(), to_owner), [want], "{rule}");
            let body = b"to the vendor \x1b[1mbold\xe2\x80\x8d".to_vec();
            let letter = kind_of(&mut stream, "letter");
            let to_mail = intent_of(&rig, &task, &lease, letter, mail(), &body);
            refuse("mail under a chain that grants tracker and owner", to_mail);
            let row = "mail under a chain that grants tracker, owner, mai and mails";
            beside(row, ["mai", "mails"], to_mail);
            grant(&rig, &[child], &mail());
            refuse("mail granted in the task's own scope alone", to_mail);
            root_alone("mail granted in the root alone", &mail(), to_mail);
            let rule =
                "a message to another party carries the run's bytes, with no header or strip";
            marked_dispatch(&rig, &lease, to_mail, rule);
            assert_eq!(held_writes(&rig, &mail(), to_mail), [body], "{rule}");
            let log = rig.destination.log().into_iter();
            let sent: Vec<OperationId> = log
                .filter(|call| call.verb == "deliver")
                .map(|call| call.operation)
                .collect();
            assert_eq!(sent, [to_owner, to_mail], "each message sends once");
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
    fn the_check_judges_a_task_at_the_commit_that_first_stores_it() {
        let world = World::new("the_check_judges_a_task_at_the_commit_that_first_stores_it");
        let subject = world.subject();
        let (key, kind) = (
            DeliveryKey::new("finding").unwrap(),
            EventKind::new("build").unwrap(),
        );
        let event = world
            .rig
            .take_in(Arrival::new(key, kind, vec![subject], b"finding".to_vec()));
        let opened = (event, Serves::Finding(subject));
        locked(&world.expected).opened.push(opened);
        let id = TaskId::mint(world.rig.at(), u128::from(world.draw())).unwrap();
        let (scope, at) = (world.rig.scope, world.rig.at());
        let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
        let store = world.stores.borrow()[0].clone();
        // A watched commit that the check must fail, with the message of the check's own rule.
        let refused = |transaction: Transaction, rule: &str| {
            let committed =
                std::panic::catch_unwind(AssertUnwindSafe(|| store.commit(transaction)));
            let failed = committed.expect_err("the check fails the commit");
            let said = failed.downcast_ref::<String>().cloned().unwrap_or_default();
            assert!(
                said.contains(rule),
                "the commit fails the check's rule {rule:?}: {said}"
            );
        };
        // The first commit stores the wrong task and clears its opener's subjects, so the two rows agree.
        let opener = world.rig.event(event);
        let mut bound = opener.clone();
        (bound.task, bound.subjects) = (Some(id), vec![]);
        let version = world.rig.row(&Key::Event(event)).version();
        let first = Transaction::new()
            .put(Record::Task(task.clone()), Expect::Absent)
            .put(Record::Event(bound), Expect::Version(version));
        refused(first, "a task serves what its event serves (L-3): Task {");
        let corrected = Task {
            serves: Serves::Finding(subject),
            ..task
        };
        let restored = Event {
            task: Some(id),
            ..opener
        };
        let (task_version, event_version) = (
            world.rig.row(&Key::Task(id)).version(),
            world.rig.row(&Key::Event(event)).version(),
        );
        let second = Transaction::new()
            .put(Record::Task(corrected), Expect::Version(task_version))
            .put(
                Record::Event(restored.clone()),
                Expect::Version(event_version),
            );
        assert_eq!(store.commit(second), Ok(()));
        let mut changed = world.rig.event(event);
        changed.subjects.clear();
        let version = world.rig.row(&Key::Event(event)).version();
        let changed = Transaction::new().put(Record::Event(changed), Expect::Version(version));
        refused(changed, "a stored opener serves what its task serves");
        let version = world.rig.row(&Key::Event(event)).version();
        let repair = Transaction::new().put(Record::Event(restored), Expect::Version(version));
        assert_eq!(store.commit(repair), Ok(()));
        let (key, kind) = (
            DeliveryKey::new("reply").unwrap(),
            EventKind::new("reply").unwrap(),
        );
        let reply = Arrival::new(key, kind, vec![], b"yes".to_vec()).with_task(id);
        let reply = world.rig.take_in(reply);
        let rule = "a subjectless reply to a finding's task judges no task";
        assert_eq!(world.rig.event(reply).task, Some(id), "{rule}: {reply:?}");
        let serves = world.rig.task(id).0.serves;
        assert_eq!(serves, Serves::Finding(subject), "{rule}: {id:?}");
        let other = world.subject();
        let (found, goal) = (world.task(Serves::Finding(other)), world.task(Serves::Goal));
        let [.., (found_event, _), (goal_event, _)] = locked(&world.expected).opened[..] else {
            panic!("the fixture recorded the two opening events");
        };
        let version = |key: Key| Expect::Version(world.rig.row(&key).version());
        let rows = [
            Record::Task(world.rig.task(found).0),
            Record::Task(world.rig.task(goal).0),
            Record::Event(world.rig.event(found_event)),
            Record::Event(world.rig.event(goal_event)),
        ];
        let swapped = |task: TaskId, serves: Serves| {
            let put = Task {
                serves,
                ..world.rig.task(task).0
            };
            (Record::Task(put), version(Key::Task(task)))
        };
        let rebound = |event: EventId, task: TaskId| {
            let put = Event {
                task: Some(task),
                ..world.rig.event(event)
            };
            (Record::Event(put), version(Key::Event(event)))
        };
        let exchange = [
            swapped(found, Serves::Goal),
            swapped(goal, Serves::Finding(other)),
            rebound(found_event, goal),
            rebound(goal_event, found),
        ];
        let exchange = exchange
            .into_iter()
            .fold(Transaction::new(), |transaction, (record, expect)| {
                transaction.put(record, expect)
            });
        refused(
            exchange,
            "a known task keeps what the fixture asked for (L-3): Task {",
        );
        let restore = rows
            .into_iter()
            .fold(Transaction::new(), |transaction, row| {
                let expect = version(row.key());
                transaction.put(row, expect)
            });
        assert_eq!(store.commit(restore), Ok(()), "the rows as bound pass");
        let elsewhere = seeded_scope(&world.rig, world.draw());
        let own = CompartmentId::of(scope);
        let misplaced = [
            ("scope", elsewhere, own),
            ("compartment", scope, CompartmentId::of(elsewhere)),
        ];
        for (field, in_scope, in_compartment) in misplaced {
            let key = DeliveryKey::new(&format!("placed-{field}")).unwrap();
            let kind = EventKind::new("build").unwrap();
            let arrival = Arrival::new(key, kind, vec![], field.into());
            let event = world.rig.take_in(arrival);
            locked(&world.expected).opened.push((event, Serves::Goal));
            let id = TaskId::mint(at, u128::from(world.draw())).unwrap();
            let task = Task::new(id, Serves::Goal, in_scope, in_compartment, at);
            let bound = Event {
                task: Some(id),
                ..world.rig.event(event)
            };
            let first = Transaction::new()
                .put(Record::Task(task.clone()), Expect::Absent)
                .put(Record::Event(bound), version(Key::Event(event)));
            refused(first, "a task serves what its event serves (L-3): Task {");
            let placed = Task {
                scope,
                compartment: own,
                ..task
            };
            let repair = Transaction::new().put(Record::Task(placed), version(Key::Task(id)));
            let rule = "the task passes once it stands under the fixture's";
            assert_eq!(store.commit(repair), Ok(()), "{rule} {field}");
        }
        let alone = TaskId::mint(world.rig.at(), u128::from(world.draw())).unwrap();
        let alone = Task::new(alone, Serves::Goal, scope, CompartmentId::of(scope), at);
        let third = Transaction::new().put(Record::Task(alone), Expect::Absent);
        refused(third, "every stored task has its event (L-3): Task {");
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

    #[test]
    fn entries_refuses_a_stored_entry_out_of_form() {
        let form = "each entry beside the bind entry holds one input, an operation of its task";
        let unbound = "each stored entry belongs to a task the fixture bound";
        let intent = "an effect entry names operations in order";
        let commit = "each commit's effect entry names the intents it put, and no other entry does";
        let puts = "assertion `left == right` failed\n  left: [[Operation(";
        type Plant = fn(&World, &mut TraceEntry, TaskId);
        let plants: [(&str, &str, Plant); 10] = [
            ("no input", form, |_, entry, _| entry.inputs.clear()),
            ("two inputs", form, |_, entry, _| {
                entry.inputs.push(Key::Task(entry.task));
            }),
            ("a task's key", form, |_, entry, _| {
                entry.inputs = vec![Key::Task(entry.task)];
            }),
            ("an absent operation", form, |world, entry, _| {
                let (kind, to) = (world.kind("absent"), tracker());
                let (compartment, task) = (entry.compartment, entry.task);
                let absent = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
                entry.inputs = vec![Key::Operation(absent)];
            }),
            ("another task's operation", form, |_, entry, other| {
                entry.task = other;
            }),
            ("an unbound task", unbound, |world, entry, _| {
                entry.task = TaskId::mint(world.rig.at(), u128::from(world.draw())).unwrap();
            }),
            ("an intent with an outcome", intent, |_, entry, _| {
                entry.kind = TraceKind::new("effect").unwrap();
            }),
            ("a second entry of one intent", commit, |_, entry, _| {
                entry.kind = TraceKind::new("effect").unwrap();
                entry.outcome = None;
            }),
            ("an operation not put", commit, |world, entry, _| {
                *entry = world.rig.entry(entry.task, "effect", &entry.inputs);
                let [Key::Operation(put)] = entry.inputs[..] else {
                    panic!("one operation: {entry:?}")
                };
                let (kind, to) = (world.kind("beside"), tracker());
                let mut beside = world.rig.operation(put);
                let (home, task) = (entry.compartment, entry.task);
                beside.id = OperationId::derive(home, task, Serves::Goal, &kind, &to);
                entry.inputs.push(Key::Operation(beside.id));
                entry.inputs.sort();
                world.rig.put(Record::Operation(beside));
            }),
            ("an entry put again", puts, |world, entry, _| {
                *entry = world.rig.entry(entry.task, "effect", &entry.inputs);
                let again = Record::TraceEntry(entry.clone());
                let again = Transaction::new().put(again, Expect::Version(1));
                let store = NoScan::over(world.rig.worker_store());
                assert_eq!(store.commit(again), Ok(()));
            }),
        ];
        for (shape, rule, plant) in plants {
            let world = World::new("entries_refuses_a_stored_entry_out_of_form");
            let worker = world.handle("worker");
            let (task, other) = (world.task(Serves::Goal), world.task(Serves::Goal));
            let lease = claimed(&worker.kernel, task);
            let (id, _) = world.fresh(&worker, &lease, "sent");
            assert_eq!(worker.kernel.dispatch(&lease, id), CONFIRMED);
            let want = entry_set(&[RECEIPT]);
            assert_eq!(world.entries(id), want, "{shape}: the store in form");
            let mut planted = world.rig.entry(task, "receipt", &[Key::Operation(id)]);
            planted.id = TraceId::mint(world.rig.at(), u128::from(world.draw())).unwrap();
            plant(&world, &mut planted, other);
            world.rig.put(Record::TraceEntry(planted));
            let read = std::panic::catch_unwind(AssertUnwindSafe(|| world.entries(id)));
            let failed = read.expect_err("the read fails over the planted entry");
            let said = failed.downcast_ref::<String>().cloned().unwrap_or_default();
            assert!(said.starts_with(rule), "{shape} fails {rule:?}: {said}");
        }
    }

    /// The exchange leaves each stored binding and the cause of its task's first entry in agreement, so only
    /// comparison with the event the fixture passed to `bind` for each task reveals the swap.
    #[test]
    fn entries_refuses_two_bindings_exchanged_with_the_causes_of_their_first_entries() {
        let world = World::new("entries_refuses_two_bindings_exchanged_with_their_causes");
        let worker = world.handle("worker");
        let (task, other) = (world.task(Serves::Goal), world.task(Serves::Goal));
        let lease = claimed(&worker.kernel, task);
        let (id, _) = world.fresh(&worker, &lease, "sent");
        assert_eq!(worker.kernel.dispatch(&lease, id), CONFIRMED);
        let want = entry_set(&[RECEIPT]);
        assert_eq!(world.entries(id), want, "the store as bound");
        let [(event, _), (other_event, _)] = locked(&world.expected).opened[..] else {
            panic!("the fixture recorded the two opening events");
        };
        for (event, task) in [(event, other), (other_event, task)] {
            let rebound = Event {
                task: Some(task),
                ..world.rig.event(event)
            };
            world.rig.put(Record::Event(rebound));
            let mut first = world.rig.entry(task, "bind", &[]);
            first.cause = Cause::By(Key::Event(event));
            world.rig.put(Record::TraceEntry(first));
        }
        judge(&world);
        let stored = world.rig.entry(task, "bind", &[]).cause;
        let agrees = world.rig.event(other_event).task == Some(task);
        let rule = "the exchanged binding and the exchanged cause agree";
        assert_eq!(
            (stored, agrees),
            (Cause::By(Key::Event(other_event)), true),
            "{rule}"
        );
        let read = std::panic::catch_unwind(AssertUnwindSafe(|| world.entries(id)));
        let failed = read.expect_err("the read fails over the exchanged bindings");
        let said = failed.downcast_ref::<String>().cloned().unwrap_or_default();
        let rule = format!("the first entry of {task:?} cites the event the fixture bound");
        assert!(said.contains(&rule), "the read fails {rule:?}: {said}");
    }
}

mod owner_controls {
    use std::sync::atomic::Ordering;

    use super::*;

    /// The seeds 7504030407013116579 (`owner_message_carries_scope_label_and_task`), 12475456954671237885
    /// (`third_party_message_needs_own_grant`) and 3558748089957447435 (`unlabelled_owner_message_passes_no_mark`)
    /// each drew 1 for a planted scope and minted the rig's root.
    #[test]
    fn a_seeded_scope_differs_from_the_rig_s_scopes_for_every_draw() {
        let (rig, _) = Rig::over(NoScan::over);
        let minted: Vec<ScopeId> = (0..64)
            .map(|draw| ScopeId::mint(rig.at(), draw).unwrap())
            .collect();
        for draw in [0, 1, 2, 3, 63, u64::MAX] {
            let scope = seeded_scope(&rig, draw);
            let rule = "a seeded scope is none of the rig's scopes";
            assert!(!minted.contains(&scope), "{rule}: draw {draw}, {scope:?}");
            assert_ne!(scope, rig.scope, "{rule}: draw {draw}");
        }
    }

    fn amend_operation(rig: &Rig, id: OperationId, change: impl FnOnce(&mut Operation)) {
        let mut operation = rig.operation(id);
        change(&mut operation);
        rig.put(Record::Operation(operation));
    }

    /// A continuing step that plans `request` alone.
    fn stepped(rig: &Rig, lease: &Lease, request: EffectRequest) -> Result<(), KernelError> {
        let step = Step::new(vec![], vec![], vec![request], StepEnd::Continue);
        rig.kernel.commit_step(lease, step)
    }

    fn body_of(stream: &mut Stream, tag: &str) -> Vec<u8> {
        format!("{tag} {:016x}", stream.draw()).into_bytes()
    }

    /// Each row is stored through the verbs and then changed through the rig, as only a writer outside the
    /// verbs changes it: an `Intended` row under the id derived for one destination that holds another.
    #[test]
    fn a_replacement_on_the_other_side_of_owner_is_refused() {
        let mut stream = Stream::new(tod_seed(), "a_replacement_on_the_other_side_of_owner");
        let (rig, store, counted) = counted_rig(Hooked::over);
        let name = name_of(&mut stream, "ops");
        amend_scope(&rig, rig.scope, |scope| scope.name = name.clone());
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let blobs = rig.ports.ports().blob_store;
        let scope_reads = || scope_rows_read(&store);
        let wrapped = |to: &DestinationId, body: &[u8]| {
            let label = name.as_str().as_bytes();
            if *to == owner() {
                by_hand(task.id, task.scope, label, body)
            } else {
                body.to_vec()
            }
        };
        for (requested_to, stored_to) in [(tracker(), owner()), (owner(), tracker())] {
            let kind = kind_of(&mut stream, "misrouted");
            let first = body_of(&mut stream, "first");
            let id = intent_of(
                &rig,
                &task,
                &lease,
                kind.clone(),
                requested_to.clone(),
                &first,
            );
            amend_operation(&rig, id, |operation| {
                operation.destination = stored_to.clone()
            });
            let body = body_of(&mut stream, "body");
            let request = |bytes: &[u8]| {
                EffectRequest::new(kind.clone(), requested_to.clone(), bytes.to_vec())
            };
            let row = format!("a request to {requested_to:?} over a row to {stored_to:?}, {id:?}");
            eprintln!(
                "rule: a replacement on the other side of owner from its stored row stores nothing (C3); \
                 row: {row}"
            );
            let reads = scope_reads();
            let puts_from = locked(&counted.puts).len();
            let unavailable = KernelError::Unavailable;
            let ask = || rig.kernel.request_effect(&lease, request(&body));
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                unavailable.clone(),
                ask,
            );
            let step = || stepped(&rig, &lease, request(&body));
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                unavailable,
                step,
            );
            let rule = "a refused replacement reads no scope row and puts neither the run's bytes nor an envelope";
            assert_eq!(scope_reads(), reads, "{rule}: {row}");
            let puts = counted.puts_since(puts_from);
            assert_eq!(
                puts,
                Vec::<CompartmentId>::new(),
                "a refused replacement puts no blob: the compartment of each blob put of the two calls, {row}"
            );
            let envelope = by_hand(task.id, task.scope, name.as_str().as_bytes(), &body);
            for bytes in [&body, &envelope] {
                let put = blobs
                    .get(task.compartment, &ContentHash::of(bytes))
                    .unwrap();
                assert_eq!(put, None, "{rule}: {row}");
            }
            amend_operation(&rig, id, |operation| {
                operation.destination = requested_to.clone()
            });
            let rule = "the same request over a consistent row replaces its payload";
            assert_eq!(
                rig.kernel.request_effect(&lease, request(&body)),
                Ok(id),
                "{rule}: {row}"
            );
            let want = ContentHash::of(&wrapped(&requested_to, &body));
            assert_eq!(rig.operation(id).payload_hash, want, "{rule}: {row}");
            let reworded = body_of(&mut stream, "reworded");
            assert_eq!(
                stepped(&rig, &lease, request(&reworded)),
                Ok(()),
                "{rule}: a step, {row}"
            );
            let want = ContentHash::of(&wrapped(&requested_to, &reworded));
            assert_eq!(
                rig.operation(id).payload_hash,
                want,
                "{rule}: a step, {row}"
            );
        }
        let kind = kind_of(&mut stream, "mailed");
        let first = body_of(&mut stream, "first");
        let id = intent_of(&rig, &task, &lease, kind.clone(), tracker(), &first);
        amend_operation(&rig, id, |operation| operation.destination = mail());
        let body = body_of(&mut stream, "body");
        let reads = scope_reads();
        let rule = "a replacement with owner on neither side stores the run's bytes and reads no scope row (C3)";
        let request = EffectRequest::new(kind, tracker(), body.clone());
        assert_eq!(rig.kernel.request_effect(&lease, request), Ok(id), "{rule}");
        let stored = rig.operation(id);
        let seen = (stored.destination, stored.payload_hash, scope_reads());
        assert_eq!(
            seen,
            (mail(), ContentHash::of(&body), reads),
            "{rule}: {id:?}"
        );
    }

    /// An owner row's compartment changed through the rig, as only a writer outside the verbs changes it.
    #[test]
    fn an_owner_row_of_another_compartment_is_refused() {
        let mut stream = Stream::new(tod_seed(), "an_owner_row_of_another_compartment_is_refused");
        let (rig, store, counted) = counted_rig(Hooked::over);
        let gets = || counted.gets.load(Ordering::SeqCst);
        let scope_reads = || scope_rows_read(&store);
        let name = name_of(&mut stream, "ops");
        amend_scope(&rig, rig.scope, |scope| scope.name = name.clone());
        let ungranted = scope_row(&rig, rig.scope).authority;
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let foreign = CompartmentId::of(seeded_scope(&rig, stream.draw()));
        let blobs = rig.ports.ports().blob_store;
        let label = name.as_str().as_bytes();
        let wrong_task = KernelError::WrongTask;
        let kind = kind_of(&mut stream, "moved");
        let first = body_of(&mut stream, "first");
        let id = intent_of(&rig, &task, &lease, kind.clone(), owner(), &first);
        amend_operation(&rig, id, |operation| operation.compartment = foreign);
        let body = body_of(&mut stream, "body");
        let request = || EffectRequest::new(kind.clone(), owner(), body.clone());
        grant(&rig, &[rig.scope], &owner());
        eprintln!(
            "rule: an owner row of another compartment than its task's takes no replacement (L-3); \
             row: {id:?}, under a chain that grants owner"
        );
        let (reads, puts_from) = (scope_reads(), locked(&counted.puts).len());
        let ask = || rig.kernel.request_effect(&lease, request());
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            wrong_task.clone(),
            ask,
        );
        let step = || stepped(&rig, &lease, request());
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            wrong_task.clone(),
            step,
        );
        let rule = "a replacement refused under a chain that grants owner reads no scope row and puts no bytes";
        let seen = (scope_reads(), counted.puts_since(puts_from));
        assert_eq!(seen, (reads, Vec::<CompartmentId>::new()), "{rule}: {id:?}");
        amend_scope(&rig, rig.scope, |scope| scope.authority = ungranted.clone());
        eprintln!(
            "rule: an owner row of another compartment than its task's takes no replacement (L-3); \
             row: {id:?}"
        );
        let reads = scope_reads();
        let puts_from = locked(&counted.puts).len();
        let ask = || rig.kernel.request_effect(&lease, request());
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            wrong_task.clone(),
            ask,
        );
        let step = || stepped(&rig, &lease, request());
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            wrong_task.clone(),
            step,
        );
        let rule = "a refused replacement reads no scope row";
        assert_eq!(scope_reads(), reads, "{rule}: {id:?}");
        let rule = "a refused replacement puts no bytes";
        let puts = counted.puts_since(puts_from);
        assert_eq!(
            puts,
            Vec::<CompartmentId>::new(),
            "{rule}: the compartment of each blob put of the two calls, {id:?}"
        );
        let envelope = by_hand(task.id, task.scope, label, &body);
        let rule = "a refused replacement puts no envelope";
        for compartment in [task.compartment, foreign] {
            let put = blobs.get(compartment, &ContentHash::of(&envelope)).unwrap();
            assert_eq!(put, None, "{rule}: {id:?} in {compartment:?}");
        }
        amend_operation(&rig, id, |operation| {
            operation.compartment = task.compartment
        });
        let rule = "the request over the task's own compartment replaces its payload, and it sends";
        assert_eq!(
            rig.kernel.request_effect(&lease, request()),
            Ok(id),
            "{rule}"
        );
        grant(&rig, &[rig.scope], &owner());
        marked_dispatch(&rig, &lease, id, &format!("{rule}: {id:?}"));
        assert_eq!(
            held_writes(&rig, &owner(), id),
            [envelope],
            "{rule}: {id:?}"
        );
        let elsewhere = kind_of(&mut stream, "elsewhere");
        let first = body_of(&mut stream, "first");
        let tracked = intent_of(&rig, &task, &lease, elsewhere.clone(), tracker(), &first);
        amend_operation(&rig, tracked, |operation| operation.compartment = foreign);
        let reworded = body_of(&mut stream, "reworded");
        let rule =
            "a tracker row of another compartment than its task's takes no replacement either (C3)";
        eprintln!("rule: {rule}; row: {tracked:?} in {foreign:?}");
        let reads = scope_reads();
        let request = EffectRequest::new(elsewhere, tracker(), reworded.clone());
        assert_eq!(
            rig.kernel.request_effect(&lease, request),
            Err(wrong_task.clone()),
            "{rule}"
        );
        let stored = rig.operation(tracked);
        let seen = (stored.compartment, stored.payload_hash, scope_reads());
        let kept = (foreign, ContentHash::of(&first), reads);
        let fields = "its compartment, the hash of its first bytes and the scope row's reads";
        assert_eq!(seen, kept, "{rule}: {fields}, {tracked:?}");
        let control = by_hand(task.id, task.scope, label, b"deploy finished");
        for state in [OperationState::Intended, OperationState::Dispatched] {
            for present in [true, false] {
                let kind = kind_of(&mut stream, &format!("foreign{}{present}", state as u8));
                let id = plant(&rig, &task, &kind, rig.scope, state, &control);
                let hash = if present {
                    blobs.put(foreign, &control).unwrap()
                } else {
                    ContentHash::of(&body_of(&mut stream, "absent"))
                };
                amend_operation(&rig, id, |operation| {
                    (operation.compartment, operation.payload_hash) = (foreign, hash);
                });
                let row = format!("{state:?}, blob present {present}, {id:?}");
                let refuse = |want: KernelError| {
                    let (loaded, puts_from) = (gets(), locked(&counted.puts).len());
                    let dispatch = || rig.kernel.dispatch(&lease, id);
                    assert_refused(
                        rig.observer(),
                        store.records(),
                        &rig.destination,
                        want.clone(),
                        dispatch,
                    );
                    let rule = "a refused dispatch of an owner row of another compartment reads no payload";
                    assert_eq!(gets(), loaded, "{rule}: {want:?}, {row}");
                    let rule =
                        "a refused dispatch of an owner row of another compartment puts no bytes";
                    let puts = counted.puts_since(puts_from);
                    assert_eq!(puts, Vec::<CompartmentId>::new(), "{rule}: {want:?}, {row}");
                };
                amend_scope(&rig, rig.scope, |scope| scope.authority = ungranted.clone());
                eprintln!(
                    "rule: an owner row's compartment answers ahead of the chain's denial (A9); \
                     row: the chain grants tracker alone, {row}"
                );
                refuse(wrong_task.clone());
                grant(&rig, &[rig.scope], &owner());
                eprintln!(
                    "rule: an owner row of another compartment than its task's passes no mark (L-3); \
                     row: {row}"
                );
                refuse(wrong_task.clone());
                let unread = scope_row(&rig, rig.scope).authority;
                amend_scope(&rig, rig.scope, |scope| {
                    scope.authority = unread.clone().with_read(foreign);
                });
                let rule = "the chain's read set holds the owner row's compartment";
                let read = rig.kernel.read(task.id, &Key::Operation(id));
                let shown = matches!(read, Ok(Record::Operation(_)));
                assert!(shown, "{rule}: {row}, the read gave {read:?}");
                eprintln!(
                    "rule: an owner row of another compartment than its task's passes no mark (L-3); \
                     row: {row}, in {foreign:?}, which the chain reads"
                );
                refuse(wrong_task.clone());
                amend_scope(&rig, rig.scope, |scope| scope.authority = unread);
                amend_operation(&rig, id, |operation| {
                    let own = (task.compartment, ContentHash::of(&control));
                    (operation.compartment, operation.payload_hash) = own;
                });
                let rule = "the row under its task's own compartment sends its bytes once";
                marked_dispatch(&rig, &lease, id, &format!("{rule}: {state:?}, {id:?}"));
                let held = held_writes(&rig, &owner(), id);
                assert_eq!(
                    held,
                    std::slice::from_ref(&control),
                    "{rule}: {state:?}, {id:?}"
                );
            }
        }
    }

    #[test]
    fn a_neighbour_of_owner_keeps_the_run_s_bytes_and_needs_no_header() {
        let mut stream = Stream::new(tod_seed(), "a_neighbour_of_owner");
        let (rig, store) = Rig::over(Hooked::over);
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let scope_reads = || scope_rows_read(&store);
        for near in ["Owner", "owner ", "owners"] {
            let to = DestinationId::new(near).unwrap();
            grant(&rig, &[rig.scope], &to);
            let kind = kind_of(&mut stream, "near");
            let mut body = body_of(&mut stream, "near");
            body.extend(b" \x1b[1mbold\xe2\x80\x8d");
            let reads = scope_reads();
            let id = intent_of(&rig, &task, &lease, kind, to.clone(), &body);
            let rule = "an id other than the bytes of owner is another destination (FD-OWNER)";
            assert_eq!(scope_reads(), reads, "{rule}: scope reads, {to:?}");
            let hash = rig.operation(id).payload_hash;
            assert_eq!(hash, ContentHash::of(&body), "{rule}: the hash, {to:?}");
            let said = format!("{rule}: the mark asks no header of {to:?}");
            marked_dispatch(&rig, &lease, id, &said);
            assert_eq!(held_writes(&rig, &to, id), [body], "{rule}: {to:?}");
        }
    }

    /// The task's scope id names no stored row.
    #[test]
    fn an_intent_to_owner_under_an_absent_scope_row_is_refused() {
        let mut stream = Stream::new(tod_seed(), "an_intent_to_owner_under_an_absent_scope_row");
        let rig = Rig::new();
        let (kernel, store, counted) = counted_kernel(&rig);
        let absent = seeded_scope(&rig, stream.draw());
        let (task, lease) = planted(&rig, &mut stream, absent);
        let blobs = rig.ports.ports().blob_store;
        let kind = kind_of(&mut stream, "notice");
        let body = body_of(&mut stream, "body");
        let request = || EffectRequest::new(kind.clone(), owner(), body.clone());
        eprintln!(
            "rule: an intent to owner whose task's scope row is absent stores nothing (F1); \
             row: {absent:?}"
        );
        let puts_from = locked(&counted.puts).len();
        let not_found = KernelError::NotFound(Key::Scope(absent));
        let ask = || kernel.request_effect(&lease, request());
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            not_found.clone(),
            ask,
        );
        let step = || {
            let step = Step::new(vec![], vec![], vec![request()], StepEnd::Continue);
            kernel.commit_step(&lease, step)
        };
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            not_found,
            step,
        );
        let rule = "a refused intent puts no payload";
        let raw = blobs
            .get(task.compartment, &ContentHash::of(&body))
            .unwrap();
        assert_eq!(raw, None, "{rule}: the run's bytes");
        let root = CompartmentId::of(rig.scope);
        assert_ne!(
            task.compartment, root,
            "the task and the root hold two compartments"
        );
        let puts = counted.puts_since(puts_from);
        assert_eq!(
            puts,
            Vec::<CompartmentId>::new(),
            "{rule}: the compartment of each blob put of the two calls, none in {:?}, in {root:?} or in any other",
            task.compartment
        );
        let rule = "an intent to another destination reads no scope row (C3)";
        let comment = kind_of(&mut stream, "comment");
        let puts_from = locked(&counted.puts).len();
        let tracked = intent_on(&rig, &kernel, &task, &lease, comment, tracker(), &body);
        let hash = rig.operation(tracked).payload_hash;
        assert_eq!(hash, ContentHash::of(&body), "{rule}: {tracked:?}");
        let rule = "an intent puts one payload in its task's compartment";
        let puts = counted.puts_since(puts_from);
        assert_eq!(puts, [task.compartment], "{rule}: {tracked:?}");
        let name = name_of(&mut stream, "late");
        let mut scope = rig.scope_record(absent, None, &[absent]);
        scope.name = name.clone();
        rig.put(Record::Scope(scope));
        let rule = "the same request under a stored scope row stores its envelope";
        let puts_from = locked(&counted.puts).len();
        let id = intent_on(&rig, &kernel, &task, &lease, kind.clone(), owner(), &body);
        let want = by_hand(task.id, absent, name.as_str().as_bytes(), &body);
        let hash = rig.operation(id).payload_hash;
        assert_eq!(hash, ContentHash::of(&want), "{rule}: {id:?}");
        let puts = counted.puts_since(puts_from);
        assert_eq!(puts, [task.compartment], "{rule}, once: {id:?}");
    }

    #[test]
    fn an_intent_to_owner_across_its_scope_row_s_compartment_is_refused() {
        let mut stream = Stream::new(tod_seed(), "an_intent_to_owner_across_its_scope_row_s");
        let rig = Rig::new();
        let (kernel, store, counted) = counted_kernel(&rig);
        let name = name_of(&mut stream, "ops");
        let foreign = CompartmentId::of(seeded_scope(&rig, stream.draw()));
        amend_scope(&rig, rig.scope, |scope| {
            (scope.name, scope.compartment) = (name.clone(), foreign);
        });
        let lease = rig.leased_task(&format!("opened-{:04x}", stream.draw() % 0x1_0000));
        let (task, _) = rig.task(lease.task);
        let own = CompartmentId::of(rig.scope);
        let rule = "a task that bind makes takes its event's scope and compartment";
        let bound = (task.scope, task.compartment);
        assert_eq!(bound, (rig.scope, own), "{rule}: {task:?}");
        assert_ne!(
            own, foreign,
            "the task and its scope row hold two compartments"
        );
        let rule = "the fixture's scope row stands outside its task's read set";
        let read = kernel.read(task.id, &Key::Scope(rig.scope));
        assert_eq!(read, Err(KernelError::Denied(DenialKind::Read)), "{rule}");
        let body = body_of(&mut stream, "body");
        let raw = ContentHash::of(&body);
        let comment = kind_of(&mut stream, "comment");
        let tracked = intent_on(&rig, &kernel, &task, &lease, comment, tracker(), &body);
        let listed = || {
            let context = kernel.wake_context(task.id).unwrap();
            let hashes = context.operations.iter();
            hashes
                .map(|operation| (operation.id, operation.payload_hash))
                .collect::<Vec<_>>()
        };
        let kind = kind_of(&mut stream, "notice");
        let request = |bytes: &[u8]| EffectRequest::new(kind.clone(), owner(), bytes.to_vec());
        let stepped = |lease: &Lease, bytes: &[u8]| {
            let step = Step::new(vec![], vec![], vec![request(bytes)], StepEnd::Continue);
            kernel.commit_step(lease, step)
        };
        let unavailable = KernelError::Unavailable;
        eprintln!(
            "rule: an intent to owner of a task outside its scope row's compartment stores nothing \
             (F1); row: a new intent, the task in {own:?}, its scope row in {foreign:?}"
        );
        let puts_from = locked(&counted.puts).len();
        let ask = || kernel.request_effect(&lease, request(&body));
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            unavailable.clone(),
            ask,
        );
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            unavailable.clone(),
            || stepped(&lease, &body),
        );
        let rule = "a refused intent puts no payload";
        let puts = counted.puts_since(puts_from);
        assert_eq!(
            puts,
            Vec::<CompartmentId>::new(),
            "{rule}: the compartment of each blob put of the two calls"
        );
        let envelope = by_hand(task.id, task.scope, name.as_str().as_bytes(), &body);
        let named = ContentHash::of(&envelope);
        let blobs = rig.ports.ports().blob_store;
        for compartment in [own, foreign] {
            let put = blobs.get(compartment, &named).unwrap();
            assert_eq!(put, None, "{rule}: the envelope in {compartment:?}");
        }
        let rule = "the wake context lists no operation whose payload hash derives from a scope name of \
                    another compartment";
        assert_eq!(
            listed(),
            [(tracked, raw)],
            "{rule}: the tracker's intent alone"
        );
        // The test uses a fixture-put task to exercise owner requests with a readable foreign scope row.
        let (clean, clean_lease) = planted(&rig, &mut stream, rig.scope);
        let rule =
            "a fixture-put task of the scope's own compartment stands where the bound task stands";
        let placed = (clean.scope, clean.compartment);
        assert_eq!(placed, bound, "{rule}: {clean:?}");
        let readable = |row: &str, bytes: &[u8]| {
            let rule = "the fixture-put task and its scope row hold two compartments";
            let across = scope_row(&rig, rig.scope).compartment;
            assert_eq!((clean.compartment, across), (own, foreign), "{rule}: {row}");
            let unread = scope_row(&rig, rig.scope).authority;
            amend_scope(&rig, rig.scope, |scope| {
                scope.authority = unread.clone().with_read(foreign);
            });
            let rule = "the chain's read set holds the compartment of the task's scope row";
            let read = kernel.read(clean.id, &Key::Scope(rig.scope));
            let shown = matches!(read, Ok(Record::Scope(_)));
            assert!(shown, "{rule}: {row}, the read gave {read:?}");
            eprintln!(
                "rule: an intent to owner of a task outside its scope row's compartment stores nothing \
                 (F1); row: {row}, a fixture-put task in {own:?}, its scope row in {foreign:?}, which the \
                 chain reads"
            );
            let puts_from = locked(&counted.puts).len();
            let ask = || kernel.request_effect(&clean_lease, request(bytes));
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                KernelError::Unavailable,
                ask,
            );
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                KernelError::Unavailable,
                || stepped(&clean_lease, bytes),
            );
            let rule = "an intent refused for its two compartment fields puts no payload";
            let puts = counted.puts_since(puts_from);
            assert_eq!(
                puts,
                Vec::<CompartmentId>::new(),
                "{rule}: the compartment of each blob put of the two calls, {row}"
            );
            amend_scope(&rig, rig.scope, |scope| scope.authority = unread);
        };
        readable("a new intent", &body);
        amend_scope(&rig, rig.scope, |scope| scope.compartment = own);
        let rule =
            "the same request under a scope row of the task's compartment stores its envelope";
        let puts_from = locked(&counted.puts).len();
        let id = intent_on(&rig, &kernel, &task, &lease, kind.clone(), owner(), &body);
        let puts = counted.puts_since(puts_from);
        assert_eq!(puts, [own], "{rule}, once: {id:?}");
        let left_out = ContentHash::of(b"");
        let mut want = vec![(tracked, raw), (id, left_out)];
        want.sort_unstable_by_key(|&(id, _)| id);
        assert_eq!(listed(), want, "{rule}: the wake context's operations");
        let handed = |rule: &str| {
            let stored = rig.operation(id);
            let held = stored.payload_hash;
            assert_eq!(held, named, "{rule}: the stored row of {id:?}");
            let mut viewed = stored;
            viewed.payload_hash = left_out;
            let context = kernel.wake_context(task.id).unwrap();
            let mut rows = context.operations.iter();
            let row = rows.find(|operation| operation.id == id);
            let fields = "its hash left out and every other field as stored";
            assert_eq!(
                row,
                Some(&viewed),
                "{rule}: the wake context's row, {fields}"
            );
            let read = kernel.read(task.id, &Key::Operation(id));
            let viewed = Record::Operation(viewed);
            assert_eq!(read, Ok(viewed), "{rule}: the record read, {fields}");
            let read = kernel.read(task.id, &Key::Operation(tracked));
            let kept = Record::Operation(rig.operation(tracked));
            assert_eq!(read, Ok(kept), "{rule}: the tracker's row, read as stored");
        };
        handed("a run is handed an operation to owner with its payload hash left out");
        let rule =
            "the fixture-put task stores an owner intent of its own under the same scope row";
        let clean_id = intent_on(
            &rig,
            &kernel,
            &clean,
            &clean_lease,
            kind.clone(),
            owner(),
            &body,
        );
        assert_ne!(clean_id, id, "{rule}: each task holds its own operation");
        let renamed = name_of(&mut stream, "moved");
        amend_scope(&rig, rig.scope, |scope| {
            (scope.name, scope.compartment) = (renamed.clone(), foreign);
        });
        let reworded = body_of(&mut stream, "reworded");
        eprintln!(
            "rule: an intent to owner of a task outside its scope row's compartment stores nothing \
             (F1); row: a replacement of {id:?}, its scope row renamed in {foreign:?}"
        );
        let puts_from = locked(&counted.puts).len();
        let ask = || kernel.request_effect(&lease, request(&reworded));
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            unavailable.clone(),
            ask,
        );
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            unavailable,
            || stepped(&lease, &reworded),
        );
        let rule = "a refused replacement puts no payload and keeps the stored hash";
        let puts = counted.puts_since(puts_from);
        assert_eq!(
            puts,
            Vec::<CompartmentId>::new(),
            "{rule}: the compartment of each blob put of the two calls"
        );
        assert_eq!(listed(), want, "{rule}: the wake context's operations");
        let rule = "a run that cannot read its scope's row is handed no hash of an envelope with that \
                    row's name";
        let read = kernel.read(task.id, &Key::Scope(rig.scope));
        let denied = Err(KernelError::Denied(DenialKind::Read));
        assert_eq!(read, denied, "{rule}: the read of the scope row");
        handed(rule);
        let rule =
            "the fixture-put task's own operation to owner stands `Intended` at its replacement";
        let stood = rig.operation(clean_id);
        let stood = (stood.task, stood.state);
        assert_eq!(stood, (clean.id, OperationState::Intended), "{rule}");
        readable(&format!("a replacement of {clean_id:?}"), &reworded);
        grant(&rig, &[rig.scope], &owner());
        let rule = "the stored envelope stays in its task's compartment and sends under the name it was \
                    formed with";
        let kept = blobs.get(own, &named).unwrap();
        let seen = (kept.as_ref(), kernel.dispatch(&lease, id));
        assert_eq!(seen, (Some(&envelope), CONFIRMED), "{rule}: {id:?}");
        assert_eq!(
            held_writes(&rig, &owner(), id),
            [envelope],
            "{rule}: {id:?}"
        );
    }

    /// A peer replaces the operation's payload between the pass's read of its row and its header check.
    #[test]
    fn a_header_denial_stands_only_over_rows_that_held_their_versions() {
        for state in [OperationState::Intended, OperationState::Dispatched] {
            header_denial_races(state);
        }
    }

    fn header_denial_races(state: OperationState) {
        let mut stream = Stream::new(tod_seed(), "a_header_denial_stands_only_over_rows");
        let (rig, store) = Rig::over(Hooked::over);
        let name = name_of(&mut stream, "ops");
        amend_scope(&rig, rig.scope, |scope| scope.name = name.clone());
        grant(&rig, &[rig.scope], &owner());
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let label = name.as_str().as_bytes();
        let other = TaskId::mint(rig.at(), u128::from(stream.draw())).unwrap();
        let wrong = by_hand(other, rig.scope, label, b"deploy finished");
        let right = by_hand(task.id, rig.scope, label, b"deploy finished");
        let kind = kind_of(&mut stream, "raced");
        let id = plant(&rig, &task, &kind, rig.scope, state, &wrong);
        eprintln!(
            "rule: an operation to owner passes no mark without a header of the leased task and \
             its scope (FD-MARK); row: another task's envelope and no peer, {state:?}, {id:?}"
        );
        let dispatch = || rig.kernel.dispatch(&lease, id);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::Denied(DenialKind::Publish),
            dispatch,
        );
        let blobs = rig.ports.ports().blob_store;
        let mut replaced = rig.operation(id);
        replaced.payload_hash = blobs.put(task.compartment, &right).unwrap();
        let ran = store.ran().after_get;
        let peer = peer_put(&rig, Record::Operation(replaced));
        store.after_get(Key::Scope(rig.scope), peer);
        let rule = "a header denial over a row that changed runs the pass again (FD-MARK)";
        let sent = rig.kernel.dispatch(&lease, id);
        assert_eq!(sent, CONFIRMED, "{rule}: {state:?}, {id:?}");
        assert_eq!(store.ran().after_get, ran + 1, "{rule}: the peer's put ran");
        assert_eq!(held_writes(&rig, &owner(), id), [right], "{rule}: {id:?}");
        let denied = KernelError::Denied(DenialKind::Publish);
        let op_reads = |id: OperationId| store.reads(&Key::Operation(id));
        let root_race = |row: &str, id: OperationId, to: DestinationId| {
            eprintln!(
                "rule: a header denial stands only where the scope rows the pass read held their \
                 versions (FD-MARK); row: another task's envelope, {row}, {state:?}, {id:?}"
            );
            let from = op_reads(id);
            let dispatch = || rig.kernel.dispatch(&lease, id);
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                denied.clone(),
                dispatch,
            );
            let one_pass = op_reads(id) - from;
            let mut regranted = scope_row(&rig, rig.scope);
            regranted.authority = regranted.authority.clone().with_publish(to);
            let handoff = Handoff::new();
            let (peer, handed) = (peer_put(&rig, Record::Scope(regranted)), handoff.clone());
            let view = rig.worker_store();
            store.after_get(Key::Scope(rig.scope), move || {
                peer();
                handed.hand(&view);
            });
            let (from, ran) = (op_reads(id), store.ran().after_get);
            let dispatch = || rig.kernel.dispatch(&lease, id);
            assert_refused_after_hook(
                rig.observer(),
                store.records(),
                &rig.destination,
                &handoff,
                denied.clone(),
                dispatch,
            );
            let rule =
                "a header denial over a scope row that changed runs the pass again (FD-MARK)";
            assert_eq!(
                store.ran().after_get,
                ran + 1,
                "{rule}: the peer's put ran, {row}"
            );
            assert_eq!(
                op_reads(id) - from,
                2 * one_pass,
                "{rule}: reads of the operation's row, against {one_pass} for a pass with no peer, {row}"
            );
        };
        let kind = kind_of(&mut stream, "rescoped");
        let wrong = by_hand(other, rig.scope, label, b"build finished");
        let rescoped = plant(&rig, &task, &kind, rig.scope, state, &wrong);
        root_race(
            "a peer behind the read of the task's own scope row",
            rescoped,
            mail(),
        );
        let child_name = name_of(&mut stream, "build");
        let child = child_scope(&rig, &mut stream, rig.scope, &child_name);
        grant(&rig, &[child], &owner());
        let kind = kind_of(&mut stream, "moved");
        let child_label = child_name.as_str().as_bytes();
        let moved_bytes = by_hand(task.id, child, child_label, b"deploy finished");
        let moving = plant(&rig, &task, &kind, rig.scope, state, &moved_bytes);
        eprintln!(
            "rule: an operation to owner passes no mark without a header of the leased task and \
             its scope (FD-MARK); row: the envelope of the task's next scope {child:?}, {state:?}, \
             {moving:?}"
        );
        let dispatch = || rig.kernel.dispatch(&lease, moving);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            denied.clone(),
            dispatch,
        );
        let (mut moved, _) = rig.task(task.id);
        moved.scope = child;
        store.after_get(Key::Scope(rig.scope), peer_put(&rig, Record::Task(moved)));
        let rule = "a header denial over a task row that changed runs the pass again (FD-MARK)";
        let ran = store.ran().after_get;
        let sent = rig.kernel.dispatch(&lease, moving);
        assert_eq!(sent, CONFIRMED, "{rule}: {state:?}, {moving:?}");
        assert_eq!(store.ran().after_get, ran + 1, "{rule}: the peer's put ran");
        let held = held_writes(&rig, &owner(), moving);
        assert_eq!(held, [moved_bytes], "{rule}: {moving:?}");
        let kind = kind_of(&mut stream, "inherited");
        let wrong = by_hand(other, child, child_label, b"build finished");
        let inherited = plant(&rig, &task, &kind, child, state, &wrong);
        let row =
            format!("the task in {child:?}, a peer behind the read of its parent's scope row");
        root_race(&row, inherited, DestinationId::new("pager").unwrap());
    }

    /// Each operation's payload hash names no blob while its call is refused.
    #[test]
    fn an_absent_payload_at_the_mark_answers_by_its_destination() {
        let mut stream = Stream::new(tod_seed(), "an_absent_payload_at_the_mark");
        let (rig, store) = Rig::over(NoScan::over);
        let name = name_of(&mut stream, "ops");
        amend_scope(&rig, rig.scope, |scope| scope.name = name.clone());
        grant(&rig, &[rig.scope], &owner());
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let control = by_hand(
            task.id,
            rig.scope,
            name.as_str().as_bytes(),
            b"deploy finished",
        );
        let stored = ContentHash::of(&control);
        let destination = rig.ports.destination();
        let rows = [
            ("Intended", OperationState::Intended, false),
            (
                "Dispatched, no write held",
                OperationState::Dispatched,
                false,
            ),
            (
                "Dispatched, its write held",
                OperationState::Dispatched,
                true,
            ),
        ];
        for (row, state, held) in rows {
            let kind = kind_of(&mut stream, &format!("lost{}{held}", state as u8));
            let id = plant(&rig, &task, &kind, rig.scope, state, &control);
            if held {
                destination.deliver(&rig.operation(id), &control).unwrap();
            }
            let absent = ContentHash::of(&body_of(&mut stream, "absent"));
            amend_operation(&rig, id, |operation| operation.payload_hash = absent);
            eprintln!(
                "rule: an operation to owner whose payload is absent answers PayloadMissing before any \
                 lookup, mark or send (F1); row: {row}, {id:?}"
            );
            let dispatch = || rig.kernel.dispatch(&lease, id);
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                KernelError::PayloadMissing,
                dispatch,
            );
            amend_operation(&rig, id, |operation| operation.payload_hash = stored);
            let rule = "the operation over its stored payload confirms";
            let logged = rig.destination.calls().len();
            let sent = rig.kernel.dispatch(&lease, id);
            assert_eq!(sent, CONFIRMED, "{rule}: {row}, {id:?}");
            let calls = rig.destination.calls().split_off(logged);
            let deliver = ("deliver", id, control.clone());
            let want = match (state, held) {
                (OperationState::Intended, _) => vec![deliver],
                (_, false) => [lookups(&[id]), vec![deliver]].concat(),
                (_, true) => lookups(&[id]),
            };
            assert_eq!(calls, want, "{rule}: the destination's calls, {row}");
        }
        let rule = "a held write to another destination confirms by its lookup alone, its payload absent (C3)";
        let comment = kind_of(&mut stream, "comment");
        let body = body_of(&mut stream, "comment");
        let id = intent_of(&rig, &task, &lease, comment, tracker(), &body);
        amend_operation(&rig, id, |operation| {
            operation.state = OperationState::Dispatched
        });
        let receipt = destination.deliver(&rig.operation(id), &body).unwrap();
        let absent = ContentHash::of(&body_of(&mut stream, "absent"));
        amend_operation(&rig, id, |operation| operation.payload_hash = absent);
        let logged = rig.destination.calls().len();
        assert_eq!(rig.kernel.dispatch(&lease, id), CONFIRMED, "{rule}: {id:?}");
        let calls = rig.destination.calls().split_off(logged);
        assert_eq!(calls, lookups(&[id]), "{rule}: the destination's calls");
        assert_eq!(rig.operation(id).receipt, Some(receipt), "{rule}: {id:?}");
    }

    #[test]
    fn the_mark_loads_a_payload_once_and_none_ahead_of_its_refusals() {
        let mut stream = Stream::new(tod_seed(), "the_mark_loads_a_payload_once");
        let rig = Rig::new();
        let (kernel, store, blobs) = counted_kernel(&rig);
        let gets = || blobs.gets.load(Ordering::SeqCst);
        let name = name_of(&mut stream, "ops");
        amend_scope(&rig, rig.scope, |scope| scope.name = name.clone());
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let refuse = |row: &str, want: KernelError, id: OperationId| {
            let rule = "a refusal ahead of the header check loads no payload (A9)";
            eprintln!("rule: {rule}; row: {row}, {id:?}");
            let loaded = gets();
            let dispatch = || kernel.dispatch(&lease, id);
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                want,
                dispatch,
            );
            assert_eq!(gets(), loaded, "{rule}: {row}, {id:?}");
        };
        let sends = |row: &str, id: OperationId| {
            let rule = "a send loads its payload once";
            let loaded = gets();
            let sent = kernel.dispatch(&lease, id);
            assert_eq!(sent, CONFIRMED, "{rule}: {row}, {id:?}");
            assert_eq!(gets(), loaded + 1, "{rule}: {row}, {id:?}");
        };
        let notice = kind_of(&mut stream, "notice");
        let body = body_of(&mut stream, "body");
        let to_owner = intent_of(&rig, &task, &lease, notice, owner(), &body);
        let denied = KernelError::Denied(DenialKind::Publish);
        refuse(
            "owner under a chain that grants tracker alone",
            denied,
            to_owner,
        );
        grant(&rig, &[rig.scope], &owner());
        let foreign = CompartmentId::of(seeded_scope(&rig, stream.draw()));
        amend_operation(&rig, to_owner, |operation| operation.compartment = foreign);
        let row = "an owner row of another compartment than its task's";
        refuse(row, KernelError::WrongTask, to_owner);
        amend_operation(&rig, to_owner, |operation| {
            operation.compartment = task.compartment
        });
        eprintln!(
            "rule: an operation to owner whose payload cannot be read answers Unavailable before any \
             lookup, mark or send (F1); row: {to_owner:?}"
        );
        locked(&blobs.faults).push(PortErrorKind::Unavailable);
        let loaded = gets();
        let dispatch = || kernel.dispatch(&lease, to_owner);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::Unavailable,
            dispatch,
        );
        assert_eq!(gets(), loaded + 1, "the queued failure ran: {to_owner:?}");
        sends("a first send to owner", to_owner);
        let control = by_hand(task.id, rig.scope, name.as_str().as_bytes(), &body);
        let again = kind_of(&mut stream, "again");
        let state = OperationState::Dispatched;
        let again = plant(&rig, &task, &again, rig.scope, state, &control);
        sends("a send again to owner, no write held", again);
        let comment = kind_of(&mut stream, "comment");
        let tracked = intent_of(&rig, &task, &lease, comment, tracker(), &body);
        sends("a first send to tracker", tracked);
    }

    /// A peer write to the task row during the payload `get` forces `dispatch` to replan before destination
    /// lookup.
    #[test]
    fn a_send_again_to_owner_looks_up_on_rows_confirmed_behind_its_payload_s_read() {
        let mut stream = Stream::new(tod_seed(), "a_send_again_to_owner_looks_up_on_rows");
        let rig = Rig::new();
        let (kernel, store, blobs) = counted_kernel(&rig);
        let gets = || blobs.gets.load(Ordering::SeqCst);
        let hooks_ran = || blobs.hooks_ran.load(Ordering::SeqCst);
        let (root_name, child_name) = (name_of(&mut stream, "ops"), name_of(&mut stream, "build"));
        amend_scope(&rig, rig.scope, |scope| scope.name = root_name.clone());
        let child = child_scope(&rig, &mut stream, rig.scope, &child_name);
        grant(&rig, &[rig.scope, child], &owner());
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let label = root_name.as_str().as_bytes();
        let control = by_hand(task.id, rig.scope, label, b"deploy finished");
        let state = OperationState::Dispatched;
        let kind = kind_of(&mut stream, "held");
        let held = plant(&rig, &task, &kind, rig.scope, state, &control);
        let destination = rig.ports.destination();
        destination.deliver(&rig.operation(held), &control).unwrap();
        let (mut moved, _) = rig.task(task.id);
        moved.scope = child;
        let handoff = Handoff::new();
        let (peer, handed) = (peer_put(&rig, Record::Task(moved)), handoff.clone());
        let view = rig.worker_store();
        blobs.on_get(move || {
            peer();
            handed.hand(&view);
        });
        eprintln!(
            "rule: a send again looks its write up only over rows that held their versions behind its \
             payload's read (FD-MARK); row: its write held, a peer moves the task to {child:?} inside \
             the read, {held:?}"
        );
        let (loaded, ran) = (gets(), hooks_ran());
        let dispatch = || kernel.dispatch(&lease, held);
        assert_refused_after_hook(
            rig.observer(),
            store.records(),
            &rig.destination,
            &handoff,
            KernelError::Denied(DenialKind::Publish),
            dispatch,
        );
        let rule =
            "a send again whose task row moved inside its payload's read plans again (FD-MARK)";
        assert_eq!(hooks_ran(), ran + 1, "{rule}: the peer's put ran");
        let loads = gets() - loaded;
        assert_eq!(
            loads, 2,
            "{rule}: the payload's loads, one a plan, {held:?}"
        );
        let (mut back, _) = rig.task(task.id);
        back.scope = rig.scope;
        rig.put(Record::Task(back));
        let rule = "the send again under its task's own scope confirms by its lookup alone";
        let logged = rig.destination.calls().len();
        let sent = kernel.dispatch(&lease, held);
        assert_eq!(sent, CONFIRMED, "{rule}: {held:?}");
        let calls = rig.destination.calls().split_off(logged);
        assert_eq!(calls, lookups(&[held]), "{rule}: the destination's calls");
        let kind = kind_of(&mut stream, "unheld");
        let unheld = plant(&rig, &task, &kind, rig.scope, state, &control);
        let (same, _) = rig.task(task.id);
        blobs.on_get(peer_put(&rig, Record::Task(same)));
        let rule = "a send again whose task row moved inside its payload's read looks up once, over the \
                    rows of its next plan (FD-MARK)";
        let (loaded, ran, logged) = (gets(), hooks_ran(), rig.destination.calls().len());
        let sent = kernel.dispatch(&lease, unheld);
        assert_eq!(sent, CONFIRMED, "{rule}: {unheld:?}");
        assert_eq!(hooks_ran(), ran + 1, "{rule}: the peer's put ran");
        let loads = gets() - loaded;
        assert_eq!(
            loads, 2,
            "{rule}: the payload's loads, one a plan, {unheld:?}"
        );
        let calls = rig.destination.calls().split_off(logged);
        let deliver = ("deliver", unheld, control.clone());
        let want = [lookups(&[unheld]), vec![deliver]].concat();
        assert_eq!(calls, want, "{rule}: the destination's calls");
        let raced = |row: &str, lease: &Lease, id: OperationId, change: Record, loads: usize| {
            let handoff = Handoff::new();
            let (peer, handed) = (peer_put(&rig, change), handoff.clone());
            let view = rig.worker_store();
            blobs.on_get(move || {
                peer();
                handed.hand(&view);
            });
            eprintln!(
                "rule: a send again looks its write up only over rows that held their versions behind \
                 its payload's read (FD-MARK); row: its write held, {row} inside the read, {id:?}"
            );
            let (loaded, ran) = (gets(), hooks_ran());
            let dispatch = || kernel.dispatch(lease, id);
            assert_refused_after_hook(
                rig.observer(),
                store.records(),
                &rig.destination,
                &handoff,
                KernelError::Denied(DenialKind::Publish),
                dispatch,
            );
            let rule =
                "a send again whose row changed inside its payload's read plans again (FD-MARK)";
            assert_eq!(hooks_ran(), ran + 1, "{rule}: the peer's put ran, {row}");
            let seen = gets() - loaded;
            assert_eq!(seen, loads, "{rule}: the payload's loads, {row}, {id:?}");
        };
        let held_again =
            |tag: &str, stream: &mut Stream, task: &Task, scope: ScopeId, bytes: &[u8]| {
                let kind = kind_of(stream, tag);
                let id = plant(&rig, task, &kind, scope, state, bytes);
                destination.deliver(&rig.operation(id), bytes).unwrap();
                id
            };
        let swapped = held_again("swapped", &mut stream, &task, rig.scope, &control);
        let other = TaskId::mint(rig.at(), u128::from(stream.draw())).unwrap();
        let wrong = by_hand(other, rig.scope, label, b"deploy finished");
        let shared = rig.ports.ports().blob_store;
        let mut replaced = rig.operation(swapped);
        replaced.payload_hash = shared.put(task.compartment, &wrong).unwrap();
        let row = "a peer replaces the operation's payload with another task's envelope";
        raced(row, &lease, swapped, Record::Operation(replaced), 2);
        amend_operation(&rig, swapped, |operation| {
            operation.payload_hash = ContentHash::of(&control);
        });
        let granted = scope_row(&rig, rig.scope);
        let mut bare = granted.clone();
        bare.authority = rig.scope_record(rig.scope, None, &[rig.scope]).authority;
        let rule = "the fixture's row grants no owner";
        assert!(!bare.authority.can_publish(&owner()), "{rule}");
        let ungranted = held_again("ungranted", &mut stream, &task, rig.scope, &control);
        let row = "a peer withdraws owner from the task's own scope row";
        raced(row, &lease, ungranted, Record::Scope(bare.clone()), 1);
        rig.put(Record::Scope(granted.clone()));
        let (deep, deep_lease) = planted(&rig, &mut stream, child);
        let child_label = child_name.as_str().as_bytes();
        let deep_control = by_hand(deep.id, child, child_label, b"deploy finished");
        let inherited = held_again("inherited", &mut stream, &deep, child, &deep_control);
        let row =
            format!("a peer withdraws owner from the parent's scope row of a task in {child:?}");
        raced(&row, &deep_lease, inherited, Record::Scope(bare), 1);
        rig.put(Record::Scope(granted));
        let rule = "each send again over rows that stand confirms by its lookup alone";
        for (lease, id) in [
            (&lease, swapped),
            (&lease, ungranted),
            (&deep_lease, inherited),
        ] {
            let logged = rig.destination.calls().len();
            assert_eq!(kernel.dispatch(lease, id), CONFIRMED, "{rule}: {id:?}");
            let calls = rig.destination.calls().split_off(logged);
            assert_eq!(calls, lookups(&[id]), "{rule}: the destination's calls");
        }
    }

    /// The operation's payload hash refers to a missing blob. A peer puts the task's row between the pass's
    /// read of the scope row and its load of the payload.
    #[test]
    fn a_send_again_to_owner_answers_for_an_absent_payload_ahead_of_any_version_check() {
        let mut stream = Stream::new(tod_seed(), "a_send_again_to_owner_answers_for_an_absent");
        let (rig, store) = Rig::over(Hooked::over);
        let name = name_of(&mut stream, "ops");
        amend_scope(&rig, rig.scope, |scope| scope.name = name.clone());
        grant(&rig, &[rig.scope], &owner());
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let label = name.as_str().as_bytes();
        let control = by_hand(task.id, rig.scope, label, b"deploy finished");
        let kind = kind_of(&mut stream, "lost");
        let state = OperationState::Dispatched;
        let id = plant(&rig, &task, &kind, rig.scope, state, &control);
        let absent = ContentHash::of(&body_of(&mut stream, "absent"));
        amend_operation(&rig, id, |operation| operation.payload_hash = absent);
        let (same, _) = rig.task(task.id);
        let handoff = Handoff::new();
        let (peer, handed) = (peer_put(&rig, Record::Task(same)), handoff.clone());
        let view = rig.worker_store();
        store.after_get(Key::Scope(rig.scope), move || {
            peer();
            handed.hand(&view);
        });
        eprintln!(
            "rule: a send again to owner whose payload is absent answers PayloadMissing with no version \
             check ahead of it (F1); row: a peer's put of the task's row behind the scope read, {id:?}"
        );
        let (from, ran) = (store.gets().len(), store.ran().after_get);
        let dispatch = || rig.kernel.dispatch(&lease, id);
        assert_refused_after_hook(
            rig.observer(),
            store.records(),
            &rig.destination,
            &handoff,
            KernelError::PayloadMissing,
            dispatch,
        );
        let rule = "an absent payload of a send again answers from the plan that met it, over a row that \
                    moved (F1)";
        assert_eq!(store.ran().after_get, ran + 1, "{rule}: the peer's put ran");
        let read = store.gets().split_off(from);
        let plan = [
            Key::Task(task.id),
            Key::Operation(id),
            Key::Scope(ScopeId::STORE),
            Key::Scope(rig.scope),
        ];
        assert_eq!(read, plan, "{rule}: the keys the call read, {id:?}");
        let stored = ContentHash::of(&control);
        amend_operation(&rig, id, |operation| operation.payload_hash = stored);
        let rule = "the send again over its stored payload sends once";
        marked_dispatch(&rig, &lease, id, &format!("{rule}: {id:?}"));
        assert_eq!(held_writes(&rig, &owner(), id), [control], "{rule}: {id:?}");
    }

    /// The task's scope row grants no `owner` and is not well formed: its `scope` names another scope.
    #[test]
    fn an_intent_to_owner_takes_the_label_of_the_row_as_stored() {
        let mut stream = Stream::new(tod_seed(), "an_intent_to_owner_takes_the_label");
        let (rig, store) = Rig::over(NoScan::over);
        let id = seeded_scope(&rig, stream.draw());
        let name = name_of(&mut stream, "odd");
        let mut scope = rig.scope_record(id, None, &[id]);
        (scope.name, scope.scope) = (name.clone(), rig.scope);
        let odd = !scope.is_well_formed() && !scope.authority.can_publish(&owner());
        assert!(odd, "the fixture's row is ill-formed and grants no owner");
        rig.put(Record::Scope(scope));
        let (task, lease) = planted(&rig, &mut stream, id);
        let blobs = rig.ports.ports().blob_store;
        let rule = "an intent to owner judges neither the grant nor the form of its scope row (F1)";
        let mut formed = vec![];
        for (row, body) in [("a body", &b"deploy finished"[..]), ("an empty body", b"")] {
            let kind = kind_of(&mut stream, &format!("notice{}", body.len()));
            let sent = intent_of(&rig, &task, &lease, kind, owner(), body);
            let want = by_hand(task.id, id, name.as_str().as_bytes(), body);
            let hash = rig.operation(sent).payload_hash;
            assert_eq!(hash, ContentHash::of(&want), "{rule}: {row}, {sent:?}");
            let stored = blobs.get(task.compartment, &hash).unwrap();
            assert_eq!(
                stored.as_ref(),
                Some(&want),
                "{rule}: the stored bytes, {row}"
            );
            eprintln!(
                "rule: a send passes only where every scope of the chain is well formed and grants \
                 its destination (FD-PARTY); row: {row}, {sent:?}"
            );
            let dispatch = || rig.kernel.dispatch(&lease, sent);
            assert_refused(
                rig.observer(),
                store.records(),
                &rig.destination,
                KernelError::Denied(DenialKind::Publish),
                dispatch,
            );
            formed.push((row, sent, want));
        }
        let denied = |state: &str, check: fn(&Scope) -> bool| {
            let stored = scope_row(&rig, id);
            assert!(check(&stored), "the fixture's row: {state}");
            for (row, sent, _) in &formed {
                eprintln!(
                    "rule: a send passes only where every scope of the chain is well formed and grants \
                     its destination (FD-PARTY); row: {row}, {state}, {sent:?}"
                );
                let dispatch = || rig.kernel.dispatch(&lease, *sent);
                assert_refused(
                    rig.observer(),
                    store.records(),
                    &rig.destination,
                    KernelError::Denied(DenialKind::Publish),
                    dispatch,
                );
            }
        };
        amend_scope(&rig, id, |scope| scope.scope = id);
        denied("well formed, owner not granted", |scope| {
            scope.is_well_formed() && !scope.authority.can_publish(&owner())
        });
        amend_scope(&rig, id, |scope| scope.scope = rig.scope);
        grant(&rig, &[id], &owner());
        denied("owner granted, not well formed", |scope| {
            !scope.is_well_formed() && scope.authority.can_publish(&owner())
        });
        amend_scope(&rig, id, |scope| scope.scope = id);
        grant(&rig, &[id], &owner());
        let rule = "the message formed under the odd row sends once the row is well formed and grants owner";
        for (row, sent, want) in formed {
            marked_dispatch(&rig, &lease, sent, &format!("{rule}: {row}"));
            assert_eq!(held_writes(&rig, &owner(), sent), [want], "{rule}: {row}");
        }
    }

    fn finding_task(
        rig: &Rig,
        stream: &mut Stream,
        subject: SubjectId,
        scope: ScopeId,
    ) -> (Task, Lease) {
        let id = TaskId::mint(rig.at(), u128::from(stream.draw())).unwrap();
        let compartment = CompartmentId::of(rig.scope);
        let task = Task::new(id, Serves::Finding(subject), scope, compartment, rig.at());
        rig.put(Record::Task(task.clone()));
        let lease = claimed(&rig.kernel, id);
        (task, lease)
    }

    /// A host write moves the task to a child scope between two requests of one effect.
    #[test]
    fn a_replacement_builds_the_envelope_again_from_the_requesting_task() {
        let mut stream = Stream::new(tod_seed(), "a_replacement_builds_the_envelope_again");
        let (rig, store) = Rig::over(NoScan::over);
        let (root_name, child_name) = (name_of(&mut stream, "ops"), name_of(&mut stream, "build"));
        amend_scope(&rig, rig.scope, |scope| scope.name = root_name.clone());
        let child = child_scope(&rig, &mut stream, rig.scope, &child_name);
        amend_scope(&rig, child, |scope| {
            scope.compartment = CompartmentId::of(rig.scope)
        });
        grant(&rig, &[rig.scope, child], &owner());
        let (task, lease) = planted(&rig, &mut stream, rig.scope);
        let kind = kind_of(&mut stream, "notice");
        let first = body_of(&mut stream, "first");
        let id = intent_of(&rig, &task, &lease, kind.clone(), owner(), &first);
        let (mut moved, _) = rig.task(task.id);
        moved.scope = child;
        rig.put(Record::Task(moved));
        eprintln!(
            "rule: a message formed under the scope its task has left passes no mark (FD-MARK); \
             row: {id:?}, formed under {:?}, its task now in {child:?}",
            rig.scope
        );
        let dispatch = || rig.kernel.dispatch(&lease, id);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::Denied(DenialKind::Publish),
            dispatch,
        );
        let body = body_of(&mut stream, "body");
        let request = EffectRequest::new(kind, owner(), body.clone());
        let rule = "a replacement builds the envelope again from the requesting task's scope (F1)";
        let replaced = rig.kernel.request_effect(&lease, request);
        assert_eq!(replaced, Ok(id), "{rule}: {id:?}");
        let want = by_hand(task.id, child, child_name.as_str().as_bytes(), &body);
        let hash = rig.operation(id).payload_hash;
        assert_eq!(hash, ContentHash::of(&want), "{rule}: {id:?}");
        let stored = rig.operation(id);
        let seen = (stored.task, stored.scope);
        assert_eq!(seen, (task.id, child), "{rule}: the stored task and scope");
        marked_dispatch(&rig, &lease, id, &format!("{rule}: {id:?}"));
        assert_eq!(held_writes(&rig, &owner(), id), [want], "{rule}: {id:?}");
        let subject = SubjectId::mint(rig.at(), u128::from(stream.draw())).unwrap();
        let (first, first_lease) = finding_task(&rig, &mut stream, subject, rig.scope);
        let (next, next_lease) = finding_task(&rig, &mut stream, subject, child);
        let noticed = kind_of(&mut stream, "finding");
        let opening = body_of(&mut stream, "first");
        let to = owner();
        let shared = intent_of(&rig, &first, &first_lease, noticed.clone(), to, &opening);
        let rule = "the tasks of one finding share the id of one effect (L-3)";
        assert_eq!(derived_for(&next, &noticed, &owner()), shared, "{rule}");
        let body = body_of(&mut stream, "next");
        let request = EffectRequest::new(noticed, owner(), body.clone());
        let rule = "a replacement requested by another task of the chain takes that task and its scope (F1)";
        let replaced = rig.kernel.request_effect(&next_lease, request);
        assert_eq!(replaced, Ok(shared), "{rule}: {shared:?}");
        let want = by_hand(next.id, child, child_name.as_str().as_bytes(), &body);
        let stored = rig.operation(shared);
        let seen = (stored.task, stored.scope, stored.payload_hash);
        let fixture = (next.id, child, ContentHash::of(&want));
        assert_eq!(seen, fixture, "{rule}: the stored task, scope and hash");
        let dispatch = || rig.kernel.dispatch(&first_lease, shared);
        assert_refused(
            rig.observer(),
            store.records(),
            &rig.destination,
            KernelError::WrongTask,
            dispatch,
        );
        marked_dispatch(&rig, &next_lease, shared, &format!("{rule}: {shared:?}"));
        assert_eq!(held_writes(&rig, &owner(), shared), [want], "{rule}");
    }
}
