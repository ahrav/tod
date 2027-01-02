//! A case changes the cells of a task's row through a connection of its own, which checks no cell.
#![allow(dead_code, reason = "each test binary uses a part of it")]

use std::path::Path;

use rusqlite::{Connection, params};
use tod_core::ports::record_store::RecordKind;
use tod_core::records::{Key, TaskId};
use tod_store_sqlite::FILE_NAME;

/// Each makes a body that `decode` refuses: one of a level above the reader's, one cut short, one with a byte behind it.
pub const FORMS: [&str; 3] = [
    "body = CAST(X'7f' || substr(body, 2) AS BLOB)",
    "body = substr(body, 1, length(body) - 1)",
    "body = CAST(body || X'00' AS BLOB)",
];

pub fn engine(store: &Path) -> Connection {
    Connection::open(store.join(FILE_NAME)).expect("a connection of the case")
}

pub fn lay(store: &Path, task: TaskId, cells: &str) {
    lay_row(store, &Key::Task(task), cells);
}

/// Changes the row of `key` alone. Where the count of changed rows is another than one, the transaction rolls back.
pub fn lay_row(store: &Path, key: &Key, cells: &str) {
    let mut engine = engine(store);
    let unchecked = engine.execute_batch("PRAGMA ignore_check_constraints = ON");
    unchecked.expect("the connection checks no cell");
    let sql = format!("UPDATE record SET {cells} WHERE kind = ?1 AND key = ?2");
    let change = engine.transaction().expect("a transaction");
    let bound = params![key.kind().code(), key.to_bytes()];
    assert_eq!(change.execute(&sql, bound), Ok(1), "{cells}");
    change.commit().expect("the row's cells");
}

/// The version, the body and the two times.
pub fn row(store: &Path, task: TaskId) -> (i64, [Option<Vec<u8>>; 3]) {
    let sql = "SELECT version, body, claimable_from, at_restart_bound FROM record WHERE kind = ?1 AND key = ?2";
    let bound = params![RecordKind::Task.code(), task.to_bytes()];
    let read = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, [row.get(1)?, row.get(2)?, row.get(3)?]));
    let row = engine(store).query_row(sql, bound, read);
    row.expect("the task's row")
}
