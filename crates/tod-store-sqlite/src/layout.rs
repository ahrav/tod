//! The layout number is the count of steps a store has run; `user_version` and `meta.layout` both hold it.
//! `schema_rows` reads the SQL text SQLite retains for schema objects in `main.sqlite_schema`, and the
//! schema check compares those rows with a scratch build of the steps the store has run. An edit to the
//! stored text of a landed step makes each store that ran it fail with `Schema`, so each schema change goes
//! in a new step.

use rusqlite::types::{Type, ValueRef};
use rusqlite::{Connection, Transaction};
use tod_core::records::SchemaVersion;

/// The application id of a Tod record store, `0x546F6452` (`TodR`).
pub(crate) const APPLICATION_ID: i64 = 0x546F_6452;

/// The form level of the records this binary reads and writes, the core's `SchemaVersion::INITIAL`.
pub(crate) const FORM_LEVEL: i64 = SchemaVersion::INITIAL.get() as i64;

pub(crate) const STEPS: &[&str] = &[STEP_1];

const STEP_1: &str = "\
CREATE TABLE record (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1), body BLOB NOT NULL,
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT, WITHOUT ROWID;
CREATE INDEX record_delivery ON record (delivery) WHERE delivery IS NOT NULL;
CREATE INDEX record_pending_source ON record (pending_source, pending_since) WHERE pending_source IS NOT NULL;
CREATE INDEX record_pending_correlation ON record (pending_correlation) WHERE pending_correlation IS NOT NULL;
CREATE INDEX record_open_wait_task ON record (open_wait_task) WHERE open_wait_task IS NOT NULL;
CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), layout INTEGER NOT NULL CHECK (layout >= 1),
  form_level INTEGER NOT NULL CHECK (form_level >= 1), clock_mark INTEGER NOT NULL CHECK (clock_mark >= 0)) STRICT;
";

/// Each cell retains its SQLite storage class, so TEXT and BLOB values with identical bytes compare unequal.
pub(crate) type SchemaRow = [(Type, Vec<u8>); 4];

fn cell(value: ValueRef<'_>) -> (Type, Vec<u8>) {
    let bytes = match value {
        ValueRef::Null => Vec::new(),
        ValueRef::Integer(number) => number.to_le_bytes().to_vec(),
        ValueRef::Real(number) => number.to_le_bytes().to_vec(),
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => bytes.to_vec(),
    };
    (value.data_type(), bytes)
}

/// `probe` streams `main.sqlite_schema` to surface errors encountered even on the last row.
pub(crate) fn probe(connection: &Connection) -> rusqlite::Result<()> {
    let mut statement =
        connection.prepare("SELECT type, name, tbl_name, sql FROM main.sqlite_schema")?;
    let mut rows = statement.query([])?;
    while rows.next()?.is_some() {}
    Ok(())
}

pub(crate) fn schema_rows(connection: &Connection, limit: i64) -> rusqlite::Result<Vec<SchemaRow>> {
    let mut statement = connection.prepare(
        "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1",
    )?;
    let rows = statement.query_map([limit], |row| {
        Ok([
            cell(row.get_ref(0)?),
            cell(row.get_ref(1)?),
            cell(row.get_ref(2)?),
            cell(row.get_ref(3)?),
        ])
    })?;
    rows.collect()
}

pub(crate) fn scratch_rows(steps: &[&str]) -> rusqlite::Result<Vec<SchemaRow>> {
    let scratch = Connection::open_in_memory()?;
    for step in steps {
        scratch.execute_batch(step)?;
    }
    schema_rows(&scratch, i64::MAX)
}

/// The caller controls when changes made through `connection` commit.
pub(crate) fn apply(
    connection: &Transaction<'_>,
    steps: &[&str],
    from: usize,
) -> rusqlite::Result<()> {
    let layout = number(steps);
    if from == 0 {
        connection.execute_batch(&format!("PRAGMA main.application_id = {APPLICATION_ID}"))?;
    }
    for step in &steps[from..] {
        connection.execute_batch(step)?;
    }
    if from == 0 {
        connection.execute(
            "INSERT INTO main.meta (id, layout, form_level, clock_mark) VALUES (1, ?1, ?2, 0)",
            [layout, FORM_LEVEL],
        )?;
    } else {
        connection.execute("UPDATE main.meta SET layout = ?1 WHERE id = 1", [layout])?;
    }
    connection.execute_batch(&format!("PRAGMA main.user_version = {layout}"))
}

/// The layout number that `steps` reach.
pub(crate) fn number(steps: &[&str]) -> i64 {
    i64::try_from(steps.len()).expect("a slice holds at most isize::MAX elements")
}
