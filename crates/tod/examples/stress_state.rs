mod snapshot;

use std::collections::{BTreeMap, BTreeSet};
use std::process::ExitCode;

use rusqlite::{Connection, OpenFlags};
use serde_json::json;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{EventStatus, Serves, TaskState};

fn read() -> Result<bool, snapshot::Error> {
    let mut args = std::env::args_os().skip(1);
    let usage = "usage: stress_state CHECKPOINTED_SNAPSHOT [--finished-feed]";
    let path = args.next().ok_or(usage)?;
    let grade = match (args.next(), args.next()) {
        (None, None) => false,
        (Some(option), None) if option == "--finished-feed" => true,
        _ => return Err(usage.into()),
    };
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut checkpoints = BTreeMap::new();
    snapshot::scan(&db, RecordKind::TraceEntry, |row| {
        if let Record::TraceEntry(entry) = row
            && entry.kind.as_str() == "checkpoint"
        {
            let (count, at) = checkpoints.entry(entry.task).or_insert((0_u64, 0));
            *count += 1;
            *at = (*at).max(entry.created_at.as_millis());
        }
    })?;
    let mut events = 0_u64;
    let mut handled = BTreeMap::new();
    let mut keys = BTreeSet::new();
    snapshot::scan(&db, RecordKind::Event, |row| {
        if let Record::Event(event) = row {
            events += 1;
            if event.delivery_id.source().as_str() == "intake"
                && event.status == EventStatus::Handled
                && let Some(task) = event.task
            {
                keys.insert(event.delivery_id.key().clone());
                *handled.entry(task).or_insert(0_u64) += 1;
            }
        }
    })?;
    let different_version: i64 = db.query_row(
        "SELECT count(*) FROM record WHERE kind=?1 AND version!=3",
        [RecordKind::Event.code()],
        |row| row.get(0),
    )?;
    let mut finished_goals = 0_u64;
    let mut states = BTreeMap::new();
    let mut running = Vec::new();
    let mut regranted = Vec::new();
    let mut done_one_checkpoint = 0_u64;
    snapshot::scan(&db, RecordKind::Task, |row| {
        if let Record::Task(task) = row {
            *states.entry(format!("{:?}", task.state)).or_insert(0_u64) += 1;
            let checkpoint = checkpoints.remove(&task.id);
            done_one_checkpoint +=
                u64::from(task.state == TaskState::Done && checkpoint.is_some_and(|(n, _)| n == 1));
            finished_goals += u64::from(
                task.serves == Serves::Goal
                    && task.state == TaskState::Done
                    && handled.get(&task.id) == Some(&1),
            );
            if task.state == TaskState::Running || task.fencing_token.get() > 1 {
                let receipt = json!({
                    "task": task.id.to_string(), "token": task.fencing_token.get(),
                    "holder": task.lease_holder.map(|id| id.to_string()),
                    "expiry": task.lease_expires_at.map(|t| t.as_millis()), "checkpoint": checkpoint
                });
                if task.fencing_token.get() > 1 {
                    regranted.push(receipt.clone());
                }
                if task.state == TaskState::Running {
                    running.push(receipt);
                }
            }
        }
    })?;
    let mut waits = BTreeMap::new();
    snapshot::scan(&db, RecordKind::Wait, |row| {
        if let Record::Wait(wait) = row {
            *waits.entry(format!("{:?}", wait.state)).or_insert(0_u64) += 1;
        }
    })?;
    let mut operations = BTreeMap::new();
    snapshot::scan(&db, RecordKind::Operation, |row| {
        if let Record::Operation(op) = row {
            *operations.entry(format!("{:?}", op.state)).or_insert(0_u64) += 1;
        }
    })?;
    println!(
        "{}",
        json!({
            "tasks": states, "events": events, "handled_keys": keys.len(),
            "finished_goals": finished_goals, "done_one_checkpoint": done_one_checkpoint,
            "orphan_checkpoints": checkpoints.len(), "events_outside_version_3": different_version,
            "running": running, "regranted": regranted, "waits": waits, "operations": operations
        })
    );
    Ok(!grade
        || (events > 0
            && keys.len() as u64 == events
            && finished_goals == events
            && finished_goals == states.values().sum::<u64>()
            && different_version == 0
            && waits.is_empty()
            && operations.is_empty()
            && checkpoints.is_empty()))
}

fn main() -> ExitCode {
    snapshot::exit(read())
}
