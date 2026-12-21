//! The layout number is the count of steps a store has run; `user_version` and `meta.layout` both hold it.
//! `schema_rows` reads the SQL text SQLite retains for schema objects in `main.sqlite_schema`, and the
//! schema check compares those rows with a scratch build of the steps the store has run. An edit to the
//! stored text of a landed step makes each store that ran it fail with `Schema`, so each schema change goes
//! in a new step. When `apply` runs `STEP_3` or `STEP_4`, the corresponding `fill` runs in the same transaction as
//! the step.

use rusqlite::types::{Type, ValueRef};
use rusqlite::{Connection, Statement, Transaction, params};
use tod_core::ports::record_store::{DueIndex, IndexEntry, Record, RecordKind, index_entries};
use tod_core::records::FORM_LEVEL as CORE_FORM_LEVEL;
use tod_core::records::decode;

/// The application id of a Tod record store, `0x546F6452` (`TodR`).
pub(crate) const APPLICATION_ID: i64 = 0x546F_6452;

/// The store's form level this binary writes and raises a lower store to.
pub(crate) const FORM_LEVEL: i64 = CORE_FORM_LEVEL.get() as i64;

pub(crate) const STEPS: &[&str] = &[STEP_1, STEP_2, STEP_3, STEP_4];

/// The least layout at which `open` takes a store that holds a record. The second step's columns of a row written
/// before that step hold null, so a store below this layout moves while its record table is empty.
pub(crate) const LEAST_POPULATED: i64 = 2;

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

/// The columns of the eight later entries. A time column holds the 8 big-endian bytes of its milliseconds, so
/// byte order is time order, and its index orders by the time and then the key, the order of a due read.
const STEP_2: &str = "\
ALTER TABLE record ADD COLUMN operation_task BLOB;
ALTER TABLE record ADD COLUMN owner_link_to BLOB;
ALTER TABLE record ADD COLUMN result_of BLOB;
ALTER TABLE record ADD COLUMN child_of BLOB;
ALTER TABLE record ADD COLUMN pending_event_task BLOB;
ALTER TABLE record ADD COLUMN wait_task BLOB;
ALTER TABLE record ADD COLUMN claimable_from BLOB;
ALTER TABLE record ADD COLUMN open_wait_deadline BLOB;
CREATE INDEX record_operation_task ON record (operation_task) WHERE operation_task IS NOT NULL;
CREATE INDEX record_owner_link_to ON record (owner_link_to) WHERE owner_link_to IS NOT NULL;
CREATE INDEX record_result_of ON record (result_of) WHERE result_of IS NOT NULL;
CREATE INDEX record_child_of ON record (child_of) WHERE child_of IS NOT NULL;
CREATE INDEX record_pending_event_task ON record (pending_event_task) WHERE pending_event_task IS NOT NULL;
CREATE INDEX record_wait_task ON record (wait_task) WHERE wait_task IS NOT NULL;
CREATE INDEX record_claimable_from ON record (claimable_from, key) WHERE claimable_from IS NOT NULL;
CREATE INDEX record_open_wait_deadline ON record (open_wait_deadline, key) WHERE open_wait_deadline IS NOT NULL;
";

/// For a fixed non-null `pending_source` and fixed `kind`, `record_pending_source` orders rows by `key`. The
/// `SELECT` casts REAL, TEXT and BLOB values in `kind`, `version` and `pending_since` to BLOBs, which the `STRICT`
/// table refuses.
const STEP_3: &str = "\
CREATE TABLE record_rows (
  kind INTEGER NOT NULL, key BLOB NOT NULL, version INTEGER NOT NULL CHECK (version >= 1),
  delivery BLOB, pending_source BLOB, pending_since INTEGER, pending_correlation BLOB, open_wait_task BLOB,
  operation_task BLOB, owner_link_to BLOB, result_of BLOB, child_of BLOB, pending_event_task BLOB, wait_task BLOB,
  claimable_from BLOB, open_wait_deadline BLOB, pending_compartment BLOB, body BLOB NOT NULL,
  PRIMARY KEY (kind, key),
  CHECK ((pending_source IS NULL) = (pending_since IS NULL)),
  CHECK (pending_correlation IS NULL OR pending_source IS NOT NULL)
) STRICT;
INSERT INTO record_rows (kind, key, version, delivery, pending_source, pending_since, pending_correlation,
  open_wait_task, operation_task, owner_link_to, result_of, child_of, pending_event_task, wait_task, claimable_from,
  open_wait_deadline, body)
SELECT CASE WHEN typeof(kind) = 'integer' THEN kind ELSE CAST(kind AS BLOB) END, key,
  CASE WHEN typeof(version) = 'integer' THEN version ELSE CAST(version AS BLOB) END, delivery, pending_source,
  CASE WHEN typeof(pending_since) IN ('integer', 'null') THEN pending_since ELSE CAST(pending_since AS BLOB) END,
  pending_correlation, open_wait_task, operation_task, owner_link_to, result_of, child_of, pending_event_task,
  wait_task, claimable_from, open_wait_deadline, body FROM record ORDER BY kind, key;
DROP TABLE record;
ALTER TABLE record_rows RENAME TO record;
CREATE INDEX record_delivery ON record (delivery, kind, key) WHERE delivery IS NOT NULL;
CREATE INDEX record_pending_source ON record (pending_source, kind, key, pending_since)
  WHERE pending_source IS NOT NULL;
CREATE INDEX record_pending_correlation ON record (pending_correlation, kind, key)
  WHERE pending_correlation IS NOT NULL;
CREATE INDEX record_open_wait_task ON record (open_wait_task, kind, key) WHERE open_wait_task IS NOT NULL;
CREATE INDEX record_operation_task ON record (operation_task, kind, key) WHERE operation_task IS NOT NULL;
CREATE INDEX record_owner_link_to ON record (owner_link_to, kind, key) WHERE owner_link_to IS NOT NULL;
CREATE INDEX record_result_of ON record (result_of, kind, key) WHERE result_of IS NOT NULL;
CREATE INDEX record_child_of ON record (child_of, kind, key) WHERE child_of IS NOT NULL;
CREATE INDEX record_pending_event_task ON record (pending_event_task, kind, key)
  WHERE pending_event_task IS NOT NULL;
CREATE INDEX record_wait_task ON record (wait_task, kind, key) WHERE wait_task IS NOT NULL;
CREATE INDEX record_claimable_from ON record (claimable_from, key, kind) WHERE claimable_from IS NOT NULL;
CREATE INDEX record_open_wait_deadline ON record (open_wait_deadline, key, kind)
  WHERE open_wait_deadline IS NOT NULL;
";

/// `record_at_restart_bound` orders `IndexEntry::AtRestartBound` entries for due reads.
const STEP_4: &str = "\
ALTER TABLE record ADD COLUMN at_restart_bound BLOB;
CREATE INDEX record_at_restart_bound ON record (at_restart_bound, key, kind) WHERE at_restart_bound IS NOT NULL;
";

const _: () = assert!(
    tod_core::verbs::RESTART_BOUND == 8,
    "layout 4 filled at_restart_bound under a restart bound of 8: a new bound needs a layout step that fills the column again"
);

pub(crate) fn third_pending(steps: &[&str], current: usize) -> bool {
    steps[current..].contains(&STEP_3)
}

pub(crate) fn fourth_pending(steps: &[&str], current: usize) -> bool {
    steps[current..].contains(&STEP_4)
}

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
    let mut statement = connection.prepare(SCHEMA)?;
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

/// `holds` compares `main.sqlite_schema`, in `(type, name)` order, with `expected` cell by cell from the
/// engine's bytes as the cursor reaches each row, and stops at the first difference or at a row past the
/// expected count. Each cell keeps its storage class. The statement's `LIMIT` of one row past the expected
/// count bounds the rows the engine's sort keeps; the engine still scans every catalog row into that sort.
pub(crate) fn holds(connection: &Connection, expected: &[SchemaRow]) -> rusqlite::Result<bool> {
    compare(&mut connection.prepare(SCHEMA)?, expected)
}

pub(crate) fn holds_kept(connection: &Connection, schema: &[SchemaRow]) -> rusqlite::Result<bool> {
    compare(&mut *connection.prepare_cached(SCHEMA)?, schema)
}

const SCHEMA: &str =
    "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1";

/// The caller must prepare `statement` from `SCHEMA`.
fn compare(statement: &mut Statement<'_>, expected: &[SchemaRow]) -> rusqlite::Result<bool> {
    // One row past the expected count shows an added object.
    let limit = i64::try_from(expected.len().saturating_add(1)).unwrap_or(i64::MAX);
    let mut rows = statement.query([limit])?;
    let mut wanted = expected.iter();
    while let Some(row) = rows.next()? {
        let Some(cells) = wanted.next() else {
            return Ok(false);
        };
        for (index, (kind, bytes)) in cells.iter().enumerate() {
            let value = row.get_ref(index)?;
            let same = match value {
                ValueRef::Null => bytes.is_empty(),
                ValueRef::Integer(number) => number.to_le_bytes() == bytes[..],
                ValueRef::Real(number) => number.to_le_bytes() == bytes[..],
                ValueRef::Text(found) | ValueRef::Blob(found) => found == &bytes[..],
            };
            if value.data_type() != *kind || !same {
                return Ok(false);
            }
        }
    }
    Ok(wanted.next().is_none())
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
        if *step == STEP_3 {
            fill(
                connection,
                RecordKind::Event,
                FILL_PENDING,
                FILL_COMPARTMENT,
                compartment,
            )?;
        }
        if *step == STEP_4 {
            fill(
                connection,
                RecordKind::Task,
                FILL_BOUND,
                FILL_AT_BOUND,
                at_bound,
            )?;
        }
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

/// SQLite treats `+kind = ?1` as a row filter, so `record_pending_source` supplies the full `ORDER BY` and the scan
/// stops after `?2` matching rows.
pub(crate) const FILL_PENDING: [&str; 2] = [
    "SELECT pending_source, key, body FROM main.record INDEXED BY record_pending_source \
     WHERE pending_source IS NOT NULL AND +kind = ?1 ORDER BY pending_source, kind, key LIMIT ?2",
    "SELECT pending_source, key, body FROM main.record INDEXED BY record_pending_source \
     WHERE pending_source IS NOT NULL AND +kind = ?1 AND (pending_source, kind, key) > (?3, ?1, ?4) \
     ORDER BY pending_source, kind, key LIMIT ?2",
];

/// SQLite treats `+kind = ?1` as a row filter, so `record_claimable_from` supplies the full `ORDER BY` and the scan
/// stops after `?2` matching rows.
pub(crate) const FILL_BOUND: [&str; 2] = [
    "SELECT claimable_from, key, body FROM main.record INDEXED BY record_claimable_from \
     WHERE claimable_from IS NOT NULL AND +kind = ?1 ORDER BY claimable_from, key, kind LIMIT ?2",
    "SELECT claimable_from, key, body FROM main.record INDEXED BY record_claimable_from \
     WHERE claimable_from IS NOT NULL AND +kind = ?1 AND (claimable_from, key, kind) > (?3, ?4, ?1) \
     ORDER BY claimable_from, key, kind LIMIT ?2",
];
const FILL_COMPARTMENT: &str =
    "UPDATE main.record SET pending_compartment = ?1 WHERE kind = ?2 AND key = ?3";
const FILL_AT_BOUND: &str =
    "UPDATE main.record SET at_restart_bound = ?1 WHERE kind = ?2 AND key = ?3";

fn compartment(source: &[u8], record: &Record) -> Option<Vec<u8>> {
    match record {
        Record::Event(event)
            if index_entries(record).into_iter().any(|entry| {
                matches!(entry, IndexEntry::PendingSource(held) if held.as_str().as_bytes() == source)
            }) =>
        {
            Some(event.compartment.scope().to_bytes().to_vec())
        }
        _ => None,
    }
}

fn at_bound(claimable: &[u8], record: &Record) -> Option<Vec<u8>> {
    let at = DueIndex::AtRestartBound.time_of(record)?;
    (at.as_millis().to_be_bytes()[..] == claimable[..]).then(|| claimable.to_vec())
}

/// Both `reads` queries must return the index cell, key, and body in that order.
fn fill(
    connection: &Transaction<'_>,
    kind: RecordKind,
    reads: [&str; 2],
    write: &str,
    value: impl Fn(&[u8], &Record) -> Option<Vec<u8>>,
) -> rusqlite::Result<()> {
    const FILL_PAGE: i64 = 64;
    let (mut first, mut next) = (connection.prepare(reads[0])?, connection.prepare(reads[1])?);
    let mut write = connection.prepare(write)?;
    let mut after: Option<(Vec<u8>, Vec<u8>)> = None;
    loop {
        let mut filled = Vec::new();
        let mut read = 0;
        let mut rows = match &after {
            None => first.query(params![kind.code(), FILL_PAGE])?,
            Some((cell, key)) => next.query(params![kind.code(), FILL_PAGE, cell, key])?,
        };
        while let Some(row) = rows.next()? {
            read += 1;
            let (cell, key): (Vec<u8>, Vec<u8>) = (row.get(0)?, row.get(1)?);
            if let ValueRef::Blob(body) = row.get_ref(2)?
                && let Ok(record) = decode(kind, body)
                && record.key().to_bytes() == key
                && let Some(value) = value(&cell, &record)
            {
                filled.push((key.clone(), value));
            }
            after = Some((cell, key));
        }
        drop(rows);
        for (key, value) in filled {
            write.execute(params![value, kind.code(), key])?;
        }
        if read < FILL_PAGE {
            return Ok(());
        }
    }
}

pub(crate) const RAISE: &str =
    "UPDATE main.meta SET form_level = ?1 WHERE id = 1 AND form_level < ?1";

pub(crate) fn raise(connection: &Transaction<'_>) -> rusqlite::Result<()> {
    connection.execute(RAISE, [FORM_LEVEL])?;
    Ok(())
}

/// The layout number that `steps` reach.
pub(crate) fn number(steps: &[&str]) -> i64 {
    i64::try_from(steps.len()).expect("a slice holds at most isize::MAX elements")
}
