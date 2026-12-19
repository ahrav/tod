//! `fill` commits record groups through `RecordStore`, and `price` times one check of the record store's
//! file.
//!
//! A closed group holds final states. An open group matches the `root::make` fixture.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use tod_core::ports::record_store::{Expect, Record, RecordStore, TRANSACTION_BOUND, Transaction};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
    EventKind, EventStatus, ScopeId, Serves, SourceId, Task, TaskId, TaskState, Timestamp, Trigger,
    Wait, WaitState,
};
use tod_store_sqlite::SqliteStore;

const HOUR: u64 = 3_600_000;
const GROUP: usize = 4;

fn group(number: u64, open: bool, at: Timestamp) -> [Record; GROUP] {
    // `root::make` commits this scope.
    let scope =
        ScopeId::mint(Timestamp::from_millis(1), 7).expect("an id time inside the id range");
    let compartment = CompartmentId::of(scope);
    let draw = u128::from(number) * 4 + 1_000;
    let created = Timestamp::from_millis(at.as_millis() - 2 * HOUR);
    let mut task = Task::new(
        TaskId::mint(at, draw + 1).expect("a task id"),
        Serves::Goal,
        scope,
        compartment,
        at,
    );
    let mut wait = Wait::new(
        CorrelationId::mint(at, draw + 2).expect("a correlation id"),
        task.id,
        Trigger::CompletionEvent,
        Timestamp::from_millis(at.as_millis() + HOUR),
        CancelRule::WithTask,
        scope,
        compartment,
        at,
    );
    let mut child = Task::new(
        TaskId::mint(at, draw + 3).expect("a task id"),
        Serves::Goal,
        scope,
        compartment,
        at,
    );
    child.parent_task = Some(task.id);
    let source = SourceId::new("ci").expect("a valid source");
    let key = DeliveryKey::new(&format!("filled-{number}")).expect("a valid key");
    let mut event = Event::new(
        EventId::mint(created, draw).expect("an event id"),
        DeliveryId::new(source, key),
        EventKind::new("build").expect("a valid kind"),
        ContentHash::of(&number.to_be_bytes()),
        scope,
        compartment,
        created,
    );
    if open {
        task.state = TaskState::Waiting;
    } else {
        event.status = EventStatus::Handled;
        event.task = Some(task.id);
        task.state = TaskState::Done;
        wait.state = WaitState::Completed;
        child.state = TaskState::Done;
    }
    [
        Record::Event(event),
        Record::Task(task),
        Record::Wait(wait),
        Record::Task(child),
    ]
}

/// `fill` commits `groups` groups and prints the store file's length in bytes. When `every` is zero, all
/// groups are closed. Otherwise, groups with zero-based numbers divisible by `every` are open, and `fill`
/// prints the task id of the last open group in the first half.
pub fn fill(root: &Path, groups: u64, every: u64) {
    let dir = root.join(tod::stores::RECORDS);
    let records = SqliteStore::open(&dir, Arc::new(tod_store_sqlite::system_clock))
        .expect("open the record store");
    let at = records.now().expect("the store's time");
    let numbers: Vec<u64> = (0..groups).collect();
    let mut middle = None;
    for commit in numbers.chunks(TRANSACTION_BOUND / GROUP) {
        let mut transaction = Transaction::new();
        for number in commit {
            let open = every > 0 && number % every == 0;
            let records = group(*number, open, at);
            if let (true, true, Record::Task(task)) = (open, *number <= groups / 2, &records[1]) {
                middle = Some(task.id);
            }
            for record in records {
                transaction = transaction.put(record, Expect::Absent);
            }
        }
        records.commit(transaction).expect("a commit of the fill");
    }
    drop(records);
    let length = std::fs::metadata(dir.join("store.db")).map_or(0, |file| file.len());
    println!("filled\t{groups}\t{length}");
    if let Some(task) = middle {
        println!("open\t{task}");
    }
}

fn rows(connection: &rusqlite::Connection, sql: &str) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    rows.collect()
}

/// The indexes of the record table with the column that each index's condition names.
fn indexes(connection: &rusqlite::Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = connection.prepare(
        "SELECT name, sql FROM main.sqlite_schema WHERE type = 'index' AND tbl_name = 'record' \
         AND sql IS NOT NULL ORDER BY name",
    )?;
    let found = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let found: Vec<(String, String)> = found.collect::<rusqlite::Result<_>>()?;
    Ok(found
        .into_iter()
        .filter_map(|(name, sql)| {
            let condition = sql.rsplit_once(" WHERE ")?.1;
            let column = condition.strip_suffix(" IS NOT NULL")?;
            Some((name, column.to_owned()))
        })
        .collect())
}

/// One scan of the record table beside one count through each index; answers the indexes that differ.
fn counts(connection: &rusqlite::Connection) -> rusqlite::Result<Vec<String>> {
    let indexes = indexes(connection)?;
    let sums: Vec<String> = indexes
        .iter()
        .map(|(_, column)| format!("sum({column} IS NOT NULL)"))
        .collect();
    let scan = format!("SELECT {} FROM main.record NOT INDEXED", sums.join(", "));
    let scanned: Vec<i64> = connection.query_row(&scan, [], |row| {
        (0..indexes.len())
            .map(|at| row.get::<_, Option<i64>>(at).map(Option::unwrap_or_default))
            .collect()
    })?;
    let mut differ = Vec::new();
    for ((name, column), scanned) in indexes.iter().zip(scanned) {
        let through = format!(
            "SELECT count(*) FROM main.record INDEXED BY {name} WHERE {column} IS NOT NULL"
        );
        let indexed: i64 = connection.query_row(&through, [], |row| row.get(0))?;
        if indexed != scanned {
            differ.push(format!(
                "{name}: {indexed} in the index, {scanned} by the scan"
            ));
        }
    }
    if differ.is_empty() {
        differ.push(format!("ok, {} indexes", indexes.len()));
    }
    Ok(differ)
}

/// Times the check `what` of the record store of `root` and prints one line.
pub fn price(root: &Path, what: &str) {
    let dir = root.join(tod::stores::RECORDS);
    let started = Instant::now();
    if what == "open" {
        let opened = SqliteStore::open(&dir, Arc::new(tod_store_sqlite::system_clock));
        let open = started.elapsed().as_micros();
        let answer = opened
            .as_ref()
            .map_or_else(|error| format!("ERR {error:?}"), |_| "ok".into());
        let closing = Instant::now();
        drop(opened);
        let close = closing.elapsed().as_micros();
        return println!("price\topen\t{open}\t{answer}; the drop took {close} microseconds");
    }
    let check = || -> rusqlite::Result<Vec<String>> {
        let connection = rusqlite::Connection::open(dir.join("store.db"))?;
        match what {
            "quick" => rows(&connection, "PRAGMA quick_check"),
            "integrity" => rows(&connection, "PRAGMA integrity_check"),
            "counts" => counts(&connection),
            _ => panic!("a check named open, quick, integrity or counts"),
        }
    };
    let answer = check().map_or_else(|error| format!("ERR {error}"), |rows| rows.join("; "));
    let micros = started.elapsed().as_micros();
    println!("price\t{what}\t{micros}\t{answer}");
}
