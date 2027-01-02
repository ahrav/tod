#![cfg(feature = "store-sqlite")]

#[path = "../../tod-store-sqlite/tests/scratch/mod.rs"]
mod scratch;

use std::path::Path;
use std::sync::Arc;

use rusqlite::{Connection, params};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    CorrelationId, Cost, Key, Scope, Serves, Task, TaskId, Timestamp, WorkerId,
};
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::{FILE_NAME, SqliteStore};

#[test]
fn reserve_leaves_sqlite_versions_for_every_hold() {
    let mut scratch = scratch::Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "spend");
    let dir = scratch.store("records");
    let at = Timestamp::from_millis(0);
    let store = Arc::new(SqliteStore::create(&dir, Arc::new(move || at)).unwrap());
    let ports = Ports {
        record_store: store.clone(),
        ..InMemoryPorts::new(0).ports()
    };
    let kernel = Kernel::new(ports, WorkerId::mint(at, 1).unwrap());
    let scope = Scope::store(at);
    let scope_id = scope.id;
    let task_id = TaskId::mint(at, 2).unwrap();
    let task = Task::new(task_id, Serves::Goal, scope_id, scope.compartment, at);
    store
        .commit(
            Transaction::new()
                .put(Record::Scope(scope), Expect::Absent)
                .put(Record::Task(task), Expect::Absent),
        )
        .unwrap();
    let lease = kernel.claim(task_id).unwrap();
    let [first, second, third] = [1, 2, 3].map(|draw| CorrelationId::mint(at, draw).unwrap());
    let zero = Cost::from_billionths(0);
    kernel.reserve_spend(&lease, first, zero).unwrap();
    let db = Connection::open(dir.join(FILE_NAME)).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE record SET version = ? WHERE kind = ?",
            params![i64::MAX - 3, RecordKind::Spend.code()]
        )
        .unwrap(),
        1
    );
    drop(db);

    kernel.reserve_spend(&lease, second, zero).unwrap();
    let spend = || store.get(&Key::Spend(scope_id)).unwrap().unwrap();
    let before = spend();
    assert_eq!(before.version(), i64::MAX as u64 - 2);
    assert_eq!(
        kernel.reserve_spend(&lease, third, zero),
        Err(KernelError::OutOfRange)
    );
    assert_eq!(spend(), before);
    for id in [first, second] {
        kernel.settle_spend(scope_id, id, zero).unwrap();
    }
    let last = spend();
    assert_eq!(last.version(), i64::MAX as u64);
    assert!(matches!(last.record(), Record::Spend(row) if row.holds.is_empty()));
    drop(kernel);
    drop(store);
    scratch.remove();
}
