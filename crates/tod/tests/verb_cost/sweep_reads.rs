use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::record_store::{
    Expect, IndexEntry, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CompartmentId, ContentHash, EffectKind, Key, Operation, OperationId, OperationState, Serves,
    Task, TaskId, TaskState, WorkerId,
};
use tod_core::verbs::RESTART_BOUND;
use tod_kernel::Kernel;
use tod_store_sqlite::{HostClock, SqliteStore};

use super::scratch::Scratch;
use super::{Cost3, Kind, LATE, N, PAGE, at, counted, fill, scope_id, tracker};

fn open_operation(store: &dyn RecordStore, draw: u128) -> (TaskId, OperationId) {
    let scope = scope_id();
    let home = CompartmentId::of(scope);
    let task_id = TaskId::mint(at(LATE), draw).expect("an id time inside the id range");
    let mut task = Task::new(task_id, Serves::Goal, scope, home, at(LATE));
    task.state = TaskState::Cancelled;
    let kind = EffectKind::new("send").expect("a valid label");
    let id = OperationId::derive(home, task_id, Serves::Goal, &kind, &tracker());
    let hash = ContentHash::of(&draw.to_le_bytes());
    let mut operation = Operation::new(id, task_id, hash, tracker(), scope, home, at(LATE));
    operation.state = OperationState::Unknown;
    let rows = Transaction::new()
        .put(Record::Task(task), Expect::Absent)
        .put(Record::Operation(operation), Expect::Absent);
    store
        .commit(rows)
        .expect("the cancelled task and its operation land");
    (task_id, id)
}

fn open(operation: &Operation) -> bool {
    matches!(
        operation.state,
        OperationState::Dispatched | OperationState::Unknown
    )
}

fn stands(task: &Task) -> bool {
    match task.state {
        TaskState::Cancelled => true,
        TaskState::Running => task.grants_since_step >= RESTART_BOUND,
        TaskState::Pending | TaskState::Waiting | TaskState::Done => false,
    }
}

fn by_scan(store: &dyn RecordStore) -> Vec<OperationId> {
    let rows = store.scan(RecordKind::Operation).expect("a scan");
    let mut found = Vec::new();
    for row in &rows {
        let Record::Operation(operation) = row.record() else {
            panic!("{row:?} under an operation key");
        };
        if !open(operation) {
            continue;
        }
        let task = store.get(&Key::Task(operation.task)).expect("a read");
        let task = task.expect("the operation's task");
        if matches!(task.record(), Record::Task(task) if stands(task)) {
            found.push(operation.id);
        }
    }
    found
}

fn by_tasks(store: &dyn RecordStore) -> Vec<OperationId> {
    let tasks = store.scan(RecordKind::Task).expect("a scan");
    let mut found = Vec::new();
    for row in &tasks {
        let Record::Task(task) = row.record() else {
            panic!("{row:?} under a task key");
        };
        if !stands(task) {
            continue;
        }
        let entry = IndexEntry::OperationTask(task.id);
        let mut after = None;
        loop {
            let page = store.records_with(&entry, after.as_ref(), PAGE);
            let page = page.expect("a page of the task's operations");
            for row in &page {
                if let Record::Operation(operation) = row.record()
                    && open(operation)
                {
                    found.push(operation.id);
                }
            }
            if page.len() < PAGE.get() {
                break;
            }
            after = page.last().map(|row| row.record().key());
        }
    }
    found
}

struct Reads {
    scan: Cost3,
    tasks: Cost3,
    one: Cost3,
}

fn measure(case: &mut Scratch, name: &str, grown: Option<Kind>, held: u128) -> Reads {
    let dir = case.store(name);
    let now = Arc::new(AtomicU64::new(LATE));
    let clock: HostClock = Arc::new(move || at(now.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    fill(&dir, &clock, &family, grown, N);
    let plain = SqliteStore::open(&dir, Arc::clone(&clock)).expect("open the store");
    let made: Vec<(TaskId, OperationId)> = (0..held)
        .map(|draw| open_operation(&plain, 1_000 + draw))
        .collect();
    drop(plain);
    let (meter, store, ports) = counted(&dir, &clock, &family);
    let worker = WorkerId::mint(at(LATE), 2).expect("an id time inside the id range");
    let kernel = Kernel::new(ports, worker);
    meter.take();
    let mut wanted: Vec<OperationId> = made.iter().map(|&(_, id)| id).collect();
    wanted.sort_unstable();
    let mut found = by_scan(&*store);
    let scan = meter.take();
    found.sort_unstable();
    assert_eq!(found, wanted, "{name}: the scan finds each held operation");
    let mut found = by_tasks(&*store);
    let tasks = meter.take();
    found.sort_unstable();
    assert_eq!(found, wanted, "{name}: the walk of the tasks finds each");
    let (task, _) = made[0];
    kernel.reconcile_task(task).expect("reconcile_task");
    let one = meter.take();
    Reads { scan, tasks, one }
}

fn line(read: &str, size: &str, held: u128, cost: &Cost3) -> String {
    format!(
        "sweep_reads: {read}, {size}, {held} held: calls {}, rows {}, steps {}",
        cost.calls, cost.rows, cost.steps
    )
}

#[test]
fn a_walk_for_held_operations_grows_with_the_stored_rows_and_a_read_by_task_stays_flat() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "verb-cost-sweep");
    for held in [1, 8] {
        let small = measure(&mut case, &format!("n-{held}"), None, held);
        let large = measure(
            &mut case,
            &format!("ten-n-{held}"),
            Some(Kind::Elsewhere),
            held,
        );
        for (size, reads) in [("N", &small), ("10 N", &large)] {
            println!(
                "{}",
                line("a scan of the operations", size, held, &reads.scan)
            );
            println!("{}", line("a scan of the tasks", size, held, &reads.tasks));
            println!(
                "{}",
                line("reconcile_task of one task", size, held, &reads.one)
            );
        }
        let more = 9 * N as u64;
        assert_eq!(
            large.scan.rows,
            small.scan.rows + more,
            "an operation a grown task"
        );
        assert_eq!(
            large.tasks.rows,
            small.tasks.rows + more,
            "a task a grown item"
        );
        assert_eq!(
            large.scan.calls, small.scan.calls,
            "one scan and a read a held row"
        );
        let flat = (small.one.calls, small.one.rows);
        assert_eq!((large.one.calls, large.one.rows), flat, "a read by task");
        assert!(
            large.one.steps <= small.one.steps + super::SLACK,
            "a read by task"
        );
    }
    case.remove();
}
