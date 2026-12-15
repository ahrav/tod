use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use tod_core::ports::record_store::Record;
use tod_core::ports::sandbox::Presence;
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, EffectKind, Event, EventId, EventKind,
    Operation, OperationId, OperationState, RunId, Serves, SourceId, Task, TaskId, Wait, WaitState,
    WorkerId,
};
use tod_core::trace::{TraceError, TraceLabel, run_entry_id};
use tod_kernel::{Kernel, KernelError};

mod support;

#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;

use p5_model::{Blobs, entry_at, payload_of};
use support::{Rig, assert_refused, tracker, wait_on};

thread_local! {
    /// When set, the allocator refuses this thread's byte-aligned requests of at least this size.
    static REFUSED_FROM: Cell<Option<usize>> = const { Cell::new(None) };
    static REFUSALS: Cell<usize> = const { Cell::new(0) };
}

struct Refusing;

// SAFETY: each method forwards to `System` with its caller's arguments, or `alloc` returns null, which its
// contract allows as a refusal.
unsafe impl GlobalAlloc for Refusing {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let from = REFUSED_FROM.try_with(Cell::get).ok().flatten();
        if layout.align() == 1 && from.is_some_and(|from| layout.size() >= from) {
            let _ = REFUSALS.try_with(|count| count.set(count.get() + 1));
            return std::ptr::null_mut();
        }
        // SAFETY: the caller upholds `alloc`'s contract for `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` through `alloc` with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Refusing = Refusing;

/// Runs `call` while the allocator refuses this thread's byte-aligned requests of at least `from` bytes, and
/// returns its result with the count of requests refused meanwhile.
fn refusing_from<T>(from: usize, call: impl FnOnce() -> T) -> (T, usize) {
    let before = REFUSALS.get();
    REFUSED_FROM.set(Some(from));
    let out = call();
    REFUSED_FROM.set(None);
    (out, REFUSALS.get() - before)
}

/// A checkpoint line's length: the kind word, a space, the id's digits, a space, the state's name and a line
/// feed.
fn line_len(kind: &str, digits: usize, state: &str) -> usize {
    kind.len() + 1 + digits + 1 + state.len() + 1
}

#[test]
fn a_refused_checkpoint_reservation_is_answered_and_writes_nothing() {
    let rig = Rig::new();
    let (mut ports, store) = rig.worker_ports();
    let blobs = Blobs::over(ports.blob_store.clone());
    ports.blob_store = blobs.clone();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    let (scope, at) = (rig.scope, rig.at());
    let compartment = CompartmentId::of(scope);
    let id = TaskId::mint(at, rig.draw()).unwrap();
    rig.put(Record::Task(Task::new(
        id,
        Serves::Goal,
        scope,
        compartment,
        at,
    )));
    let lease = kernel.claim(id).expect("a new task is claimable");
    let task = lease.task;

    let mut len = 0;
    let operations = [
        ("unknown", OperationState::Unknown, "Unknown"),
        ("dispatched", OperationState::Dispatched, "Dispatched"),
        ("intended", OperationState::Intended, "Intended"),
        ("failed", OperationState::Failed, "Failed"),
        ("confirmed", OperationState::Confirmed, "Confirmed"),
    ];
    for (tag, state, name) in operations {
        let (kind, to) = (EffectKind::new(tag).unwrap(), tracker());
        let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
        let hash = ContentHash::of(tag.as_bytes());
        let mut operation = Operation::new(id, task, hash, to, scope, compartment, at);
        operation.state = state;
        rig.put(Record::Operation(operation));
        len += line_len("operation", 64, name);
    }
    let states = [
        (WaitState::Open, "Open"),
        (WaitState::Completed, "Completed"),
        (WaitState::TimedOut, "TimedOut"),
        (WaitState::Cancelled, "Cancelled"),
    ];
    for (state, name) in states.into_iter().cycle().take(48) {
        let request = wait_on(rig.correlation(), at.as_millis() + 60_000);
        let mut wait = Wait::new(
            request.correlation_id,
            task,
            request.trigger,
            request.deadline,
            request.cancel_rule,
            scope,
            compartment,
            at,
        );
        wait.state = state;
        rig.put(Record::Wait(wait));
        len += line_len("wait", 32, name);
    }
    for key in ["pending-a", "pending-b", "pending-c"] {
        let id = EventId::mint(at, rig.draw()).unwrap();
        let source = SourceId::new("ci").unwrap();
        let delivery = DeliveryId::new(source, DeliveryKey::new(key).unwrap());
        let kind = EventKind::new("build").unwrap();
        let hash = ContentHash::of(key.as_bytes());
        let mut event = Event::new(id, delivery, kind, hash, scope, compartment, at);
        event.task = Some(task);
        rig.put(Record::Event(event));
        len += line_len("event", 32, "Pending");
    }
    let probes = [
        (Presence::Live, "Live"),
        (Presence::Unknown, "Unknown"),
        (Presence::Gone, "Gone"),
    ];
    let jobs = probes.map(|(probe, _)| (rig.correlation(), probe));
    len += probes
        .iter()
        .map(|(_, name)| line_len("job", 32, name))
        .sum::<usize>();

    let wake = kernel.wake_context(task).unwrap();
    let rows = (
        wake.operations.len(),
        wake.waits.len(),
        wake.pending_events.len(),
    );
    assert_eq!(rows, (5, 48, 3), "the wake context lists the fixture");
    let run = RunId::mint(at, rig.draw()).unwrap();
    let puts = blobs.puts().len();
    let refused = KernelError::Trace(TraceError::PromptTooLarge);
    let mut refusals = 0;
    assert_refused(
        rig.observer(),
        store.records(),
        &rig.destination,
        refused,
        || {
            let (answer, count) = refusing_from(len, || kernel.begin_run(&lease, run, &jobs));
            refusals = count;
            answer
        },
    );
    assert_eq!(refusals, 1, "the allocator refused one request");
    assert_eq!(blobs.puts().len(), puts, "the refused call puts no blob");

    let (stored, refusals) = refusing_from(len + 1, || kernel.begin_run(&lease, run, &jobs));
    let stored = stored.expect("with room for the checkpoint's bytes the same call stores it");
    assert_eq!(stored, run_entry_id(run, TraceLabel::Checkpoint, 0));
    assert_eq!(
        refusals, 0,
        "the allocator grants every request of the call"
    );
    let entry = entry_at(rig.observer(), stored).expect("the checkpoint entry stands");
    let checkpoint = payload_of(&*blobs, &entry);
    assert_eq!(
        checkpoint.len(),
        len,
        "the refused size is the checkpoint's length"
    );
}
