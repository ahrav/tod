use std::collections::BTreeSet;
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::Arc;

use tod::serve::{Stops, host::HostFns, layout::Layout, setup};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CancelRule, CorrelationId, DeliveryKey, EventKind, Key, Note, Serves, Task, TaskId, TaskState,
    Timestamp, Trigger, Wait,
};
use tod_core::verbs::{CallKind, call_note_id};
use tod_store_sqlite::{HostClock, system_clock};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [root, kind, count] = args.as_slice() else {
        return Err("usage: stress_root FRESH_ROOT waits|rest|page|pinned|unpinned COUNT".into());
    };
    let count = count.to_str().ok_or("count")?.parse::<usize>()?;
    if !matches!(
        (kind.to_str(), count),
        (Some("waits"), 64 | 4096)
            | (Some("rest"), 64 | 512)
            | (Some("page"), 64 | 1024)
            | (Some("pinned" | "unpinned"), 4096)
    ) {
        return Err(
            "expected 64/4096 waits, 64/512 resting tasks, 64/1024 arrivals or 4096 log commits"
                .into(),
        );
    }
    let root = Path::new(root);
    DirBuilder::new().mode(0o700).create(root.join("var"))?;
    let layout = Layout::new(root)?;
    let clock: HostClock = Arc::new(system_clock);
    let stops: Stops = Arc::new(|_| {});
    let ids = (
        tod_host_os::OsClock::system(),
        tod_host_os::OsEntropy::system()?,
    );
    let opened = setup::set_up_named(
        &layout,
        &clock,
        &BTreeSet::new(),
        (&ids.0, &ids.1),
        &stops,
        HostFns::system(),
    )
    .map_err(|e| e.to_string())?;
    if kind == "rest" || kind == "page" {
        return goals(&opened, ids, count, kind == "page");
    }
    if kind == "pinned" || kind == "unpinned" {
        return log_image(&layout, &opened, count, kind == "pinned");
    }
    waits(&opened, count)
}

fn log_image(
    layout: &Layout,
    opened: &setup::Opened,
    count: usize,
    pinned: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use rusqlite::{Connection, OpenFlags};
    let (_, scope) = setup::intake_root(&*opened.records).ok_or("intake scope")?;
    let main = layout
        .data()
        .join(tod::stores::RECORDS)
        .join(tod_store_sqlite::FILE_NAME);
    let reader = Connection::open_with_flags(&main, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if pinned {
        reader.execute_batch("BEGIN")?;
    }
    let rows = || reader.query_row("SELECT count(*) FROM record", [], |r| r.get::<_, i64>(0));
    let before = rows()?;
    let at = opened.records.now()?;
    for n in 0..count {
        let id = TaskId::mint(at, n as u128).ok_or("task id")?;
        let mut task = Task::new(id, Serves::Goal, scope.id, scope.compartment, at);
        task.state = TaskState::Done;
        opened
            .records
            .commit(Transaction::new().put(Record::Task(task), Expect::Absent))?;
    }
    let after = rows()?;
    if after != before + if pinned { 0 } else { i64::try_from(count)? } {
        return Err("reader snapshot changed unexpectedly".into());
    }
    println!("commits={count} pinned={pinned} reader_before={before} reader_after={after}");
    // `std::process::exit(0)` preserves the writer's WAL for the next service open.
    std::process::exit(0)
}

fn waits(opened: &setup::Opened, count: usize) -> Result<(), Box<dyn std::error::Error>> {
    let (_, scope) = setup::intake_root(&*opened.records).ok_or("intake scope")?;
    let at = opened.records.now()?;
    let deadline = Timestamp::from_millis(at.as_millis() + 1_800_000);
    let body = opened.blobs.put(scope.compartment, b"scratch command")?;
    for n in 0..count {
        let task_id = TaskId::mint(at, n as u128).ok_or("task id")?;
        let id = CorrelationId::mint(at, n as u128).ok_or("wait id")?;
        let mut task = Task::new(task_id, Serves::Goal, scope.id, scope.compartment, at);
        task.state = TaskState::Waiting;
        let wait = Wait::new(
            id,
            task_id,
            Trigger::CompletionEvent,
            deadline,
            CancelRule::WithTask,
            scope.id,
            scope.compartment,
            at,
        );
        let mut note = Note::new(
            call_note_id(CallKind::Tool, id, at).ok_or("call id")?,
            body,
            scope.id,
            scope.compartment,
            at,
        );
        note.sources = vec![Key::Wait(id)];
        opened.records.commit(
            Transaction::new()
                .put(Record::Task(task), Expect::Absent)
                .put(Record::Wait(wait), Expect::Absent)
                .put(Record::Note(note), Expect::Absent),
        )?;
    }
    let key = DeliveryKey::new("wait-feed").map_err(|_| "delivery key")?;
    let kind = EventKind::new("feed.mail").map_err(|_| "event kind")?;
    let repeat = Arrival::new(
        key,
        kind,
        vec![],
        br#"{"v":1,"feed":"mail","id":"wait-feed"}"#.to_vec(),
    );
    let source = setup::source();
    for _ in 0..2 * count {
        opened.spool.append(&source, &repeat)?;
    }
    println!(
        "open_waits={count} deliveries={} distinct_keys=1 subjects=0 deadline_ms={}",
        2 * count,
        deadline.as_millis()
    );
    Ok(())
}

fn goals(
    opened: &setup::Opened,
    ids: (tod_host_os::OsClock, tod_host_os::OsEntropy),
    count: usize,
    paused: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    use tod::serve::{
        run::LIMITS,
        wire::{Fixed, service_ports},
    };
    use tod_core::ports::record_store::RecordKind;
    use tod_core::records::{FencingToken, WorkerId};
    use tod_core::verbs::RESTART_BOUND;

    let source = setup::source();
    let fixed = Fixed::default();
    let ports = service_ports(opened, &fixed, Arc::new(ids.0), Arc::new(ids.1));
    for n in 0..count {
        let id = format!("rest-{n}");
        let body = serde_json::to_vec(&serde_json::json!({"v":1,"feed":"mail","id":id}))?;
        let arrival = Arrival::new(
            DeliveryKey::new(&id).map_err(|_| "key")?,
            EventKind::new("feed.mail").map_err(|_| "kind")?,
            vec![],
            body,
        );
        opened.spool.append(&source, &arrival)?;
    }
    if paused {
        tod::operator::pause(&ports).map_err(|e| format!("pause: {e:?}"))?;
        println!("unread={count} subjects=0 paused=true");
        return Ok(());
    }
    let mut worker = tod_kernel::Worker::new(ports, fixed.runner, vec![source.clone()], LIMITS)?;
    let mut bound = 0;
    for _ in 0..count {
        bound += worker.take_in().bound;
        if bound == count {
            break;
        }
    }
    let tasks = opened.records.scan(RecordKind::Task)?;
    if tasks.len() != count || bound != count {
        return Err("incomplete backlog".into());
    }
    let at = opened.records.now()?;
    let holder = WorkerId::mint(at, 1).ok_or("worker id")?;
    for row in tasks {
        let version = row.version();
        let Record::Task(mut task) = row.into_record() else {
            return Err("expected a task".into());
        };
        task.state = TaskState::Running;
        task.lease_holder = Some(holder);
        task.lease_expires_at = Some(at);
        task.grants_since_step = RESTART_BOUND;
        task.fencing_token = FencingToken::new(u64::from(RESTART_BOUND)).ok_or("token")?;
        opened
            .records
            .commit(Transaction::new().put(Record::Task(task), Expect::Version(version)))?;
    }
    println!(
        "resting={count} pending={bound} grants={RESTART_BOUND} expiry_ms={}",
        at.as_millis()
    );
    Ok(())
}
