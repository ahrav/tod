mod scratch;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, params};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    DueIndex, Expect, PageLimit, Record, RecordKind, RecordStore, TaskRow, Transaction,
};
use tod_core::records::{CompartmentId, Key, ScopeId, Serves, Task, TaskId, Timestamp};
use tod_store_sqlite::{ErrorClass, FILE_NAME, Phase, SqliteStore};

const AT: u64 = 1_700_000_000_000;
const INDEX: DueIndex = DueIndex::ClaimableFrom;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn task(n: u64) -> Task {
    let scope = ScopeId::mint(at(AT), 1).expect("a scope id");
    let id = TaskId::mint(at(AT + n), u128::from(n)).expect("a task id");
    let own = CompartmentId::of(scope);
    Task::new(id, Serves::Goal, scope, own, at(AT + n))
}

fn open(dir: &Path) -> SqliteStore {
    SqliteStore::open(dir, Arc::new(|| at(AT + 1_000))).expect("a handle")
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
        let store = SqliteStore::create(&dir, Arc::new(|| at(AT + 1_000))).expect("a store");
        (1..=3).for_each(|n| put(&store, n));
        Self { scratch, dir }
    }

    fn lay(&self, set: &str) {
        let engine = Connection::open(self.dir.join(FILE_NAME)).expect("a connection");
        let unchecked = engine.execute_batch("PRAGMA ignore_check_constraints = ON");
        unchecked.expect("the cells are laid unchecked");
        let sql = format!("UPDATE record SET {set} WHERE kind = ?1 AND key = ?2");
        let bound = params![RecordKind::Task.code(), task(2).id.to_bytes()];
        assert_eq!(engine.execute(&sql, bound), Ok(1), "{set}");
    }
}

type Page = Result<Vec<(Timestamp, TaskRow)>, PortError>;

fn page(store: &SqliteStore) -> Page {
    store.due_tasks(INDEX, at(u64::MAX), None, PageLimit::MAX)
}

fn level() -> u64 {
    RecordKind::Task.level().get()
}

#[test]
fn each_body_that_decode_refuses_is_an_undecoded_row_and_leaves_the_handle_usable() {
    let newer = format!(
        "body = CAST(X'{:02x}' || substr(body, 2) AS BLOB)",
        level() + 1
    );
    for (row, set) in [
        newer.as_str(),
        "body = substr(body, 1, length(body) - 1)",
        "body = CAST(body || X'00' AS BLOB)",
        "body = X''",
    ]
    .into_iter()
    .enumerate()
    {
        let root = Root::new(&format!("task-rows-body-{row}"));
        root.lay("version = 7");
        root.lay(set);
        let store = open(&root.dir);
        let sound = |n: u64| {
            let row = store.get(&Key::Task(task(n).id)).expect("a read");
            TaskRow::Sound(row.expect("a row"))
        };
        let undecoded = TaskRow::Undecoded {
            id: task(2).id,
            version: 7,
        };
        assert_eq!(
            store.task_row(task(2).id),
            Ok(Some(undecoded.clone())),
            "{set}"
        );
        let rows = [(1, sound(1)), (2, undecoded), (3, sound(3))];
        let rows = rows.map(|(n, row)| (at(AT + n), row));
        assert_eq!(page(&store), Ok(rows.to_vec()), "{set}");
        assert!(store.fault().is_none(), "{set}");
        put(&store, 9);
        drop(store);
        root.scratch.remove();
    }
}

#[test]
fn a_bad_cell_is_damage_on_both_reads_also_beside_a_body_that_does_not_decode() {
    let newer = format!(
        "body = CAST(X'{:02x}' || substr(body, 2) AS BLOB)",
        level() + 1
    );
    let of_another = "body = (SELECT body FROM record WHERE kind = ?1 ORDER BY key LIMIT 1)";
    let (body, both, paged) = ("body = X'00'", [true, true], [false, true]);
    for (row, (sets, damaged)) in [
        (vec![body, "version = 0"], both),
        (vec![newer.as_str(), "version = 0"], both),
        (vec![of_another], both),
        (vec![body, "claimable_from = X'00'"], paged),
        (vec![newer.as_str(), "claimable_from = X'00'"], paged),
        (vec!["claimable_from = zeroblob(8)"], paged),
    ]
    .into_iter()
    .enumerate()
    {
        let root = Root::new(&format!("task-rows-cell-{row}"));
        sets.iter().for_each(|set| root.lay(set));
        for (paged, damaged) in [false, true].into_iter().zip(damaged) {
            let store = open(&root.dir);
            let failed = match paged {
                false => store.task_row(task(2).id).is_err(),
                true => page(&store).is_err(),
            };
            let fault = store.fault().map(|fault| (fault.phase(), fault.class()));
            let damage = Some((Phase::Read, ErrorClass::Corrupt)).filter(|_| damaged);
            assert_eq!(
                (failed, fault),
                (damaged, damage),
                "{sets:?}, paged {paged}"
            );
        }
        root.scratch.remove();
    }
}

#[test]
fn an_index_of_waits_is_refused_on_an_empty_store_and_leaves_the_handle_usable() {
    let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut scratch = scratch::Scratch::new(parent, "task-rows-waits");
    let dir = scratch.store("store");
    let store = SqliteStore::create(&dir, Arc::new(|| at(AT))).expect("a store");
    let read = store.due_tasks(DueIndex::OpenWaitDeadline, at(0), None, PageLimit::MAX);
    assert_eq!(
        read.map_err(|error| error.kind()),
        Err(PortErrorKind::Refused)
    );
    assert!(store.fault().is_none());
    assert_eq!(page(&store), Ok(Vec::new()));
    put(&store, 1);
    drop(store);
    scratch.remove();
}
