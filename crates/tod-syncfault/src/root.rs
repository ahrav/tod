//! `make` builds the root of a Tod host for the cases that run the binary `tod` under the library, and
//! `dump` prints what a root holds.
//!
//! The root comes from `tod::stores::create`, the wiring's own call. One commit then puts a scope with two
//! source cursors, an hour-old pending event under each cursor, and a waiting task that owns an open wait
//! and a pending child task. `tod status` on this root records one alert for each source, and `tod cancel`
//! of the printed task id walks the wait and the child, so each command commits more than once.

use std::fs;
use std::path::Path;

use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, Event, EventId, EventKind, Scope, ScopeId, Serves, SourceCursor, SourceId, Task,
    TaskId, TaskState, Timestamp, Trigger, Wait, WaitState,
};

const HOUR: u64 = 3_600_000;

/// Makes both stores under `root`, commits the fixture, drops both handles and prints the task's id.
pub fn make(root: &Path) {
    let stores = tod::stores::create(root).expect("the wiring makes both stores");
    let records = &stores.records;
    let at = records.now().expect("the store's time");
    let scope =
        ScopeId::mint(Timestamp::from_millis(1), 7).expect("an id time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let mut held = vec![Record::Scope(Scope::new(
        scope,
        authority,
        budget,
        compartment,
        at,
    ))];
    let created = Timestamp::from_millis(at.as_millis() - 2 * HOUR);
    for (draw, name) in [(1, "ci"), (2, "mail")] {
        let source = SourceId::new(name).expect("a valid source");
        let mut cursor = SourceCursor::new(source.clone(), HOUR, scope, compartment, at);
        cursor.pending_after_ms = HOUR;
        cursor.checked_at = Some(at);
        held.push(Record::SourceCursor(cursor));
        let key = DeliveryKey::new("held").expect("a valid key");
        held.push(Record::Event(Event::new(
            EventId::mint(created, draw).expect("an event id"),
            DeliveryId::new(source, key),
            EventKind::new("build").expect("a valid kind"),
            ContentHash::of(name.as_bytes()),
            scope,
            compartment,
            created,
        )));
    }
    let mut task = Task::new(
        TaskId::mint(at, 3).expect("a task id"),
        Serves::Goal,
        scope,
        compartment,
        at,
    );
    task.state = TaskState::Waiting;
    let wait = Wait::new(
        CorrelationId::mint(at, 3).expect("a correlation id"),
        task.id,
        Trigger::CompletionEvent,
        Timestamp::from_millis(at.as_millis() + HOUR),
        CancelRule::WithTask,
        scope,
        compartment,
        at,
    );
    let mut child = Task::new(
        TaskId::mint(at, 4).expect("a task id"),
        Serves::Goal,
        scope,
        compartment,
        at,
    );
    child.parent_task = Some(task.id);
    let id = task.id;
    held.extend([Record::Task(task), Record::Wait(wait), Record::Task(child)]);
    let fixture = held
        .into_iter()
        .fold(Transaction::new(), |transaction, record| {
            transaction.put(record, Expect::Absent)
        });
    records.commit(fixture).expect("the fixture's commit");
    drop(stores);
    println!("{id}");
}

/// Prints what the root holds: the answer of the wiring's `open`, every record with its key and version in
/// key order, each task's open waits by the index and by the scan, and then the engine's integrity check
/// of each store file. The open comes first, since the
/// check's own connection folds a log into its file.
pub fn dump(root: &Path) {
    match tod::stores::open(root) {
        Err(error) => println!("open\tERR\t{error}"),
        Ok(stores) => {
            println!("open\tOK");
            let mut held = Vec::new();
            for kind in RecordKind::ALL {
                match stores.records.scan(kind) {
                    Ok(rows) => held.extend(rows),
                    Err(error) => println!("scan\t{kind:?}\tERR\t{error:?}"),
                }
            }
            for row in &held {
                let (key, version) = (row.record().key(), row.version());
                println!("record\t{key:?} at version {version}\t{:?}", row.record());
            }
            // The indexed read of a task's open waits beside the same count from the scan of every wait.
            for row in &held {
                let Record::Task(task) = row.record() else {
                    continue;
                };
                let open = |row: &&Versioned| {
                    matches!(row.record(), Record::Wait(wait)
                        if wait.task == task.id && wait.state == WaitState::Open)
                };
                let scanned = held.iter().filter(open).count();
                let indexed = stores
                    .records
                    .open_waits_of_task(task.id, None, PageLimit::MAX);
                let verdict = match indexed.map(|rows| rows.len()) {
                    Ok(count) if count == scanned => "ok".to_owned(),
                    Ok(count) => format!("MISMATCH the index answers {count}"),
                    Err(error) => format!("ERR {error:?}"),
                };
                println!(
                    "index\topen waits of {:?}: {scanned} by the scan\t{verdict}",
                    row.record().key()
                );
            }
        }
    }
    for store in [tod::stores::RECORDS, tod::stores::BLOBS] {
        let entries = fs::read_dir(root.join(store))
            .into_iter()
            .flatten()
            .flatten();
        let mut files: Vec<_> = entries
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|kind| kind == "db"))
            .collect();
        files.sort();
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            println!("integrity\t{store}/{name}\t{}", integrity(&file));
        }
    }
}

fn integrity(file: &Path) -> String {
    let check = || -> rusqlite::Result<Vec<String>> {
        let connection = rusqlite::Connection::open(file)?;
        let mut statement = connection.prepare("PRAGMA integrity_check")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect()
    };
    match check() {
        Ok(rows) => rows.join("; "),
        Err(error) => format!("ERR {error}"),
    }
}
