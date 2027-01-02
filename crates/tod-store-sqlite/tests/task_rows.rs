mod scratch;
#[path = "support/task_cells.rs"]
mod task_cells;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use task_cells::{FORMS, lay};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, PageLimit, Record, RecordKind, RecordStore, TaskRow, Transaction,
};
use tod_core::records::{CompartmentId, Key, ScopeId, Serves, Task, TaskId, Timestamp};
use tod_store_sqlite::{ErrorClass, Phase, SqliteStore};

const AT: u64 = 1_700_000_000_000;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn task(n: u64) -> Task {
    let scope = ScopeId::mint(at(AT), 1).expect("a scope id");
    let id = TaskId::mint(at(AT + n), u128::from(n)).expect("a task id");
    let own = CompartmentId::of(scope);
    Task::new(id, Serves::Goal, scope, own, at(AT + n))
}

fn put(store: &SqliteStore, n: u64) {
    let put = Transaction::new().put(Record::Task(task(n)), Expect::Absent);
    store.commit(put).expect("a new task");
}

struct Root {
    scratch: scratch::Scratch,
    dir: PathBuf,
}

impl Root {
    fn new(name: &str) -> Self {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let mut scratch = scratch::Scratch::new(parent, name);
        let dir = scratch.store("store");
        let store = SqliteStore::create(&dir, Arc::new(|| at(AT))).expect("a store");
        (1..=3).for_each(|n| put(&store, n));
        Self { scratch, dir }
    }

    fn open(&self) -> SqliteStore {
        SqliteStore::open(&self.dir, Arc::new(|| at(AT))).expect("a handle")
    }
}

fn page(store: &SqliteStore, index: DueIndex) -> Result<Vec<(Timestamp, TaskRow)>, PortError> {
    store.due_tasks(index, at(u64::MAX), None, PageLimit::MAX)
}

#[test]
fn each_body_that_decode_refuses_is_an_undecoded_row_and_leaves_the_handle_usable() {
    let forms = FORMS.into_iter().chain(["body = zeroblob(1048577)"]);
    for (row, form) in forms.enumerate() {
        let root = Root::new(&format!("task-rows-body-{row}"));
        let (id, version) = (task(2).id, 7);
        lay(&root.dir, id, &format!("version = {version}, {form}"));
        let store = root.open();
        let row = TaskRow::Undecoded { id, version };
        assert_eq!(store.task_row(id), Ok(Some(row.clone())), "{form}");
        let sound = |n: u64| {
            let row = store.get(&Key::Task(task(n).id)).expect("a read");
            (at(AT + n), TaskRow::Sound(row.expect("a row")))
        };
        let rows = vec![sound(1), (at(AT + 2), row), sound(3)];
        assert_eq!(page(&store, DueIndex::ClaimableFrom), Ok(rows), "{form}");
        assert!(store.fault().is_none(), "{form}");
        put(&store, 9);
        drop(store);
        root.scratch.remove();
    }
}

#[test]
fn a_bad_cell_is_damage_on_both_reads_also_beside_a_body_that_does_not_decode() {
    let another = "body = (SELECT body FROM record WHERE kind = ?1 ORDER BY key LIMIT 1)";
    let newer = format!("{}, version = 0", FORMS[0]);
    for (row, (cells, on_the_row)) in [
        ("body = X'00', version = 0", true),
        (&newer, true),
        (another, true),
        ("body = X'00', claimable_from = X'00'", true),
        ("body = X'00', at_restart_bound = X'00'", true),
        ("body = zeroblob(1048577), version = 0", true),
        ("claimable_from = zeroblob(8)", false),
        ("body = X'00', key = X'01'", false),
    ]
    .into_iter()
    .enumerate()
    {
        let root = Root::new(&format!("task-rows-cell-{row}"));
        lay(&root.dir, task(2).id, cells);
        for (paged, damaged) in [(false, on_the_row), (true, true)] {
            let store = root.open();
            let read = match paged {
                true => page(&store, DueIndex::ClaimableFrom).map(drop),
                false => store.task_row(task(2).id).map(drop),
            };
            let failed = read.err().map(|error| error.kind());
            let fault = store.fault().map(|fault| (fault.phase(), fault.class()));
            let kind = damaged.then_some(PortErrorKind::Unavailable);
            let damage = damaged.then_some((Phase::Read, ErrorClass::Corrupt));
            assert_eq!((failed, fault), (kind, damage), "{cells}, paged {paged}");
        }
        root.scratch.remove();
    }
}

#[test]
fn a_check_of_an_undecoded_row_holds_for_a_task_s_key_at_its_version_alone() {
    let root = Root::new("task-rows-guard");
    let id = task(2).id;
    lay(&root.dir, id, "body = X'00', version = 7");
    let (store, new) = (root.open(), Key::Task(task(9).id));
    // An event's row with the 16 bytes of the task's id, at the version of its row.
    let key = Key::from_bytes(RecordKind::Event, &id.to_bytes()).expect("a key");
    let (own, kind) = (RecordKind::Task.code(), RecordKind::Event.code());
    let twin = format!(
        "INSERT INTO record (kind, key, version, body) \
         SELECT {kind}, key, version, body FROM record WHERE kind = {own} AND key = ?1"
    );
    let engine = task_cells::engine(&root.dir);
    let unchecked = engine.execute_batch("PRAGMA ignore_check_constraints = ON");
    unchecked.expect("the connection checks no cell");
    assert_eq!(engine.execute(&twin, [id.to_bytes()]), Ok(1));
    let guarded = |key: &Key, version| {
        let check = Transaction::new().check(key.clone(), Expect::Undecoded(version));
        store.commit(check.put(Record::Task(task(9)), Expect::Absent))
    };
    let task = Key::Task(id);
    for (key, version) in [(&key, 7), (&task, 6), (&task, 8)] {
        let refused = Err(CommitError::Conflict(key.clone()));
        assert_eq!(guarded(key, version), refused, "{key:?} at {version}");
        assert_eq!(store.get(&new), Ok(None), "{key:?} at {version}: no put");
    }
    assert_eq!(guarded(&task, 7), Ok(()));
    lay(&root.dir, id, "version = 0");
    let damaged = guarded(&task, 7);
    assert_eq!(damaged, Err(CommitError::Unavailable), "a bad cell");
    let fault = store.fault().map(|fault| (fault.phase(), fault.class()));
    assert_eq!(fault, Some((Phase::Guard, ErrorClass::Corrupt)));
    drop(store);
    root.scratch.remove();
}

#[test]
fn an_index_of_waits_is_refused_ahead_of_the_read_and_leaves_the_handle_usable() {
    let root = Root::new("task-rows-waits");
    // A read of this wait would quarantine the handle.
    let wait = RecordKind::Wait.code();
    let cells = format!("kind = {wait}, open_wait_deadline = zeroblob(8)");
    lay(&root.dir, task(2).id, &cells);
    let store = root.open();
    let refused = page(&store, DueIndex::OpenWaitDeadline).map_err(|error| error.kind());
    assert_eq!(refused, Err(PortErrorKind::Refused));
    assert!(store.fault().is_none());
    put(&store, 9);
    drop(store);
    root.scratch.remove();
}
