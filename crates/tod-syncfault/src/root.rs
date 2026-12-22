//! `make` builds the root of a Tod host for the cases that run the binary `tod` under the library, `dump`
//! prints what a root holds, and `probe` runs one verb of the kernel on a root.
//!
//! The root comes from `tod::stores::create`, the wiring's own call. One commit then puts a scope with two
//! source cursors, an hour-old pending event under each cursor, and a waiting task that owns an open wait
//! and a pending child task. `tod status` on this root records one alert for each source, and `tod cancel`
//! of the printed task id walks the wait and the child, so each command commits more than once.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use tod::serve::layout::SPOOL;
use tod::serve::setup::source;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob, InMemoryBlobStore};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::InMemoryIntake;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;

use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Authority, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, Event, EventId, EventKind, EvidenceRef, PayloadRef, RunId, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Task, TaskId, TaskState, Timestamp, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::trace::{Manifest, TraceContext, TraceError};
use tod_core::verbs::Settlement;
use tod_intake_spool::IntakeSpool;
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::{HostClock, SqliteStore};

const HOUR: u64 = 3_600_000;
const SHOWN: u64 = 200;
const STATED: u64 = 1 << 40;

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

/// Runs one verb of the kernel on the root's record store and prints its answer, then the state of the
/// fixture's task, wait and child and the handle's fault. The store's clock stands two hours ahead of the
/// host's, so the fixture's wait is past its deadline of one hour. `verb` is `work` (the claimable tasks and
/// due waits), `claim` (of the child), `settle` (the wait, as timed out), `cancel` or `reconcile` (of the
/// task).
pub fn probe(root: &Path, task: &str, verb: &str) {
    let task: TaskId = task.parse().expect("a task id");
    let ahead = || {
        let host = tod_store_sqlite::system_clock();
        Timestamp::from_millis(host.as_millis() + 2 * HOUR)
    };
    let opened = SqliteStore::open(&root.join(tod::stores::RECORDS), Arc::new(ahead));
    let records = match opened {
        Ok(records) => Arc::new(records),
        Err(error) => return println!("open\tERR\t{error:?}"),
    };
    let compute = Arc::new(InMemoryCompute::default());
    let ports = Ports {
        record_store: records.clone(),
        blob_store: Arc::new(InMemoryBlobStore::new()),
        clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
        entropy: Arc::new(InMemoryEntropy::new(0)),
        intake: Arc::new(InMemoryIntake::new()),
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    };
    let worker = WorkerId::mint(Timestamp::from_millis(0), 1).expect("a worker id");
    let kernel = Kernel::new(ports, worker);
    let scan = |kind| records.scan(kind).unwrap_or_default();
    let tasks = scan(RecordKind::Task);
    let child = tasks.iter().find_map(|row| match row.record() {
        Record::Task(held) if held.parent_task == Some(task) => Some(held.id),
        _ => None,
    });
    let wait = scan(RecordKind::Wait)
        .iter()
        .find_map(|row| match row.record() {
            Record::Wait(held) if held.task == task => Some(held.correlation_id),
            _ => None,
        });
    let answer = match (verb, child, wait) {
        ("work", _, _) => format!("{:?}", kernel.next_work(PageLimit::MAX)),
        ("claim", Some(child), _) => format!("{:?}", kernel.claim(child).map(|_| "a lease")),
        ("settle", _, Some(wait)) => format!("{:?}", kernel.settle_wait(wait, Settlement::Timeout)),
        ("cancel", _, _) => format!("{:?}", kernel.cancel_task(task)),
        ("reconcile", _, _) => format!("{:?}", kernel.reconcile_task(task)),
        _ => "no record for the verb".to_owned(),
    };
    println!("{verb}\t{answer}");
    for row in scan(RecordKind::Task).iter().chain(&scan(RecordKind::Wait)) {
        let state = match row.record() {
            Record::Task(held) => format!("{:?}", held.state),
            Record::Wait(held) => format!("{:?}", held.state),
            _ => String::new(),
        };
        println!(
            "state\t{:?}\t{state} at version {}",
            row.record().key(),
            row.version()
        );
    }
    println!("fault\t{:?}", records.fault());
}

/// Prints what a reader of the root's payloads meets. Behind the wiring's `open` it reads, by its hash,
/// each payload that an event, a trace entry or an operation of the record store names, through the blob
/// store's `get` and `get_within`. A payload whose two answers are its own bytes counts as `whole`, one that
/// both calls answer as absent counts as `absent`, and each answer of neither kind is one line with both
/// answers; the verb prints the first `SHOWN` lines of each of the two kinds. The last lines hold the counts,
/// the count of each record kind's payloads by the class of `get`'s answer, the read behind which the blob
/// handle first held a fault,
/// each store handle's fault, the spool's answers for the service's source and the engine's integrity check of
/// each file of the spool's directory.
pub fn payloads(root: &Path) {
    let stores = match tod::stores::open(root) {
        Err(error) => {
            println!("open\tERR\t{error}");
            return;
        }
        Ok(stores) => stores,
    };
    println!("open\tOK");
    let (mut whole, mut absent, mut other) = (0_u64, 0_u64, 0_u64);
    let mut counts: BTreeMap<(String, &str), u64> = BTreeMap::new();
    let (mut reads, mut faulted) = (0_u64, None);
    for kind in RecordKind::ALL {
        let rows = match stores.records.scan(kind) {
            Ok(rows) => rows,
            Err(error) => {
                println!("scan\t{kind:?}\tERR\t{error:?}");
                continue;
            }
        };
        for row in &rows {
            let (name, compartment, hash) = match row.record() {
                Record::Event(event) => (
                    format!("{:?}", event.delivery_id),
                    event.compartment,
                    event.payload_hash,
                ),
                Record::TraceEntry(entry) => match entry.payload_ref {
                    PayloadRef::Stored(hash) => (
                        format!("{:?} of {:?}", entry.kind, entry.task),
                        entry.compartment,
                        hash,
                    ),
                    PayloadRef::Fetchable { .. } => continue,
                },
                Record::Operation(operation) => (
                    format!("{:?}", operation.id),
                    operation.compartment,
                    operation.payload_hash,
                ),
                Record::Connection(connection) => (
                    format!("{:?}", connection.id),
                    connection.compartment,
                    connection.manifest,
                ),
                _ => continue,
            };
            let get = stores.blobs.get(compartment, &hash);
            let within = stores.blobs.get_within(compartment, &hash, u64::MAX);
            reads += 1;
            if faulted.is_none() && stores.blobs.fault().is_some() {
                faulted = Some(reads);
            }
            let class = match &get {
                Ok(Some(bytes)) if ContentHash::of(bytes) == hash => "whole",
                Ok(Some(_)) => "other bytes",
                Ok(None) => "absent",
                Err(error) if error.to_string().contains("corrupt") => "corrupt",
                Err(error) if error.to_string().contains("match their hash") => "mismatch",
                Err(_) => "other error",
            };
            *counts.entry((format!("{kind:?}"), class)).or_default() += 1;
            if matches!(row.record(), Record::Event(_)) {
                println!("event\t{name}\t{class}");
            }
            match (&get, &within) {
                (Ok(Some(bytes)), Ok(BoundedBlob::Within(same)))
                    if bytes == same && ContentHash::of(bytes) == hash =>
                {
                    whole += 1;
                }
                (Ok(None), Ok(BoundedBlob::Absent)) => {
                    absent += 1;
                    if absent <= SHOWN {
                        println!("payload\t{kind:?}\t{name}\tabsent");
                    }
                }
                _ => {
                    other += 1;
                    let answers = format!("{get:?} and {within:?}");
                    let short: String = answers.chars().take(300).collect();
                    if other <= SHOWN {
                        println!("payload\t{kind:?}\t{name}\tOTHER\t{short}");
                    }
                }
            }
        }
    }
    println!("payloads\twhole={whole}\tabsent={absent}\tother={other}");
    for ((kind, class), count) in &counts {
        println!("count\t{kind}\t{class}\t{count}");
    }
    println!("reads\t{reads}\tthe handle's first fault stood behind read\t{faulted:?}");
    println!("fault\tblobs\t{:?}", stores.blobs.fault());
    println!("fault\trecords\t{:?}", stores.records.fault());
    drop(stores);
    let dir = root.join(SPOOL);
    match IntakeSpool::open(&dir) {
        Err(error) => println!("spool\topen\tERR\t{error}"),
        Ok(spool) => {
            let source = source();
            let (acked, last, left) = (
                spool.acked(&source),
                spool.last(&source),
                spool.left(&source),
            );
            println!("spool\tacked={acked:?}\tlast={last:?}\tleft={left:?}");
            println!("fault\tspool\tdead={}", spool.is_dead());
        }
    }
    let entries = fs::read_dir(&dir).into_iter().flatten().flatten();
    let mut files: Vec<_> = entries
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "db"))
        .collect();
    files.sort();
    for file in files {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        println!("integrity\t{SPOOL}/{name}\t{}", integrity(&file));
    }
}

/// Prints what a reader of the record store under `damaged` gets for each record that the record store under
/// `whole` holds: `same` for an equal record, `changed` for another record at the key, `absent`, `corrupt`
/// for a read that the engine refuses as corrupt, and `other error`. The first `SHOWN` reads that are neither
/// `same` nor `changed` are one line each. The last lines hold the count of each record kind's reads by
/// their class and the fault of the handle on `damaged`.
pub fn compare(whole: &Path, damaged: &Path) {
    let open = |root: &Path| {
        let clock: HostClock = Arc::new(tod_store_sqlite::system_clock);
        SqliteStore::open(&root.join(tod::stores::RECORDS), clock)
    };
    let (whole, damaged) = match (open(whole), open(damaged)) {
        (Ok(whole), Ok(damaged)) => (whole, damaged),
        (first, second) => {
            let answers = (first.map(|_| ()), second.map(|_| ()));
            println!("open\tERR\t{answers:?}");
            return;
        }
    };
    println!("open\tOK");
    let mut counts: BTreeMap<(String, &str), u64> = BTreeMap::new();
    let mut shown = 0_u64;
    for kind in RecordKind::ALL {
        let rows = match whole.scan(kind) {
            Ok(rows) => rows,
            Err(error) => {
                println!("scan\t{kind:?}\tERR\t{error:?}");
                continue;
            }
        };
        for row in &rows {
            let key = row.record().key();
            let class = match damaged.get(&key) {
                Ok(Some(held)) if held.record() == row.record() => "same",
                Ok(Some(_)) => "changed",
                Ok(None) => "absent",
                Err(error) if error.to_string().contains("corrupt") => "corrupt",
                Err(_) => "other error",
            };
            *counts.entry((format!("{kind:?}"), class)).or_default() += 1;
            if !matches!(class, "same" | "changed") && shown < SHOWN {
                shown += 1;
                println!("record\t{key:?}\t{class}");
            }
        }
    }
    for ((kind, class), count) in &counts {
        println!("count\t{kind}\t{class}\t{count}");
    }
    println!("fault\trecords\t{:?}", damaged.fault());
}

/// Prints what the kernel answers for each event's payload as the one part of a model request. Behind the
/// wiring's `open`, `parts` calls `record_model_request` for each event with a manifest of that event alone
/// and the stated length `STATED`, which no payload has: a part that reads ends in `LengthMismatch`, counted
/// as `read`, and the call writes nothing. Each other answer is one line with the event's delivery (the first
/// `SHOWN`) and is counted under its own text. The last line holds the blob handle's fault.
pub fn parts(root: &Path) {
    let stores = match tod::stores::open(root) {
        Err(error) => {
            println!("open\tERR\t{error}");
            return;
        }
        Ok(stores) => stores,
    };
    println!("open\tOK");
    let (records, blobs) = (Arc::new(stores.records), Arc::new(stores.blobs));
    let compute = Arc::new(InMemoryCompute::default());
    let ports = Ports {
        record_store: records.clone(),
        blob_store: blobs.clone(),
        clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
        entropy: Arc::new(InMemoryEntropy::new(0)),
        intake: Arc::new(InMemoryIntake::new()),
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    };
    let first = Timestamp::from_millis(1);
    let worker = WorkerId::mint(first, 1).expect("a worker id");
    let kernel = Kernel::new(ports, worker);
    let run = RunId::mint(first, 1).expect("a run id");
    let unbound = TaskId::mint(first, 1).expect("a task id");
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    let mut shown = 0_u64;
    for row in &records.scan(RecordKind::Event).unwrap_or_default() {
        let Record::Event(event) = row.record() else {
            continue;
        };
        let task = event.task.unwrap_or(unbound);
        let cost = Cost::from_billionths(0);
        let context = TraceContext::new(task, run, cost, event.scope, event.compartment);
        let part = vec![EvidenceRef::Event(event.id)];
        let manifest = Manifest::new(part, Vec::new(), STATED, ContentHash::of(&[]))
            .expect("a manifest of one part");
        let class = match kernel.record_model_request(&context, &manifest) {
            Err(KernelError::Trace(TraceError::LengthMismatch { .. })) => "read".to_owned(),
            Err(error) => format!("{error:?}").chars().take(160).collect(),
            Ok(_) => "recorded".to_owned(),
        };
        if class != "read" && shown < SHOWN {
            shown += 1;
            println!("part\t{:?}\t{class}", event.delivery_id);
        }
        *counts.entry(class).or_default() += 1;
    }
    for (class, count) in &counts {
        println!("count\t{class}\t{count}");
    }
    println!("fault\tblobs\t{:?}", blobs.fault());
}
