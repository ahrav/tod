mod snapshot;

use std::process::ExitCode;

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::TaskState;
use tod_core::verbs::LEASE_TERM_MS;

fn check() -> Result<bool, snapshot::Error> {
    let mut args = std::env::args_os().skip(1);
    let (Some(cut), Some(after), Some(cut_ms), Some(after_ms), None) = (
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
    ) else {
        return Err("usage: recovered_lease CUT_SNAPSHOT FINAL_SNAPSHOT CUT_MS FINAL_MS".into());
    };
    let cut_ms = cut_ms.to_str().ok_or("invalid cut time")?.parse::<u64>()?;
    let after_ms = after_ms
        .to_str()
        .ok_or("invalid sample time")?
        .parse::<u64>()?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
    let cut = Connection::open_with_flags(cut, flags)?;
    let mut running = Vec::new();
    snapshot::scan(&cut, RecordKind::Task, |r| {
        if let Record::Task(task) = r
            && task.state == TaskState::Running
        {
            running.push(task);
        }
    })?;
    let [old] = running.as_slice() else {
        return Err("the cut needs exactly one running task".into());
    };
    let expiry = old
        .lease_expires_at
        .ok_or("missing lease expiry")?
        .as_millis();
    let last_grant_or_renewal = expiry
        .checked_sub(LEASE_TERM_MS)
        .ok_or("invalid lease term")?;
    if old.lease_holder.is_none()
        || !(last_grant_or_renewal..=expiry).contains(&cut_ms)
        || after_ms <= expiry
    {
        return Err("samples must bracket the expiry of the cut holder's lease".into());
    }
    let after = Connection::open_with_flags(after, flags)?;
    let mut successor = 0;
    snapshot::scan(&after, RecordKind::Task, |r| {
        if let Record::Task(task) = r
            && task.id == old.id
            && task.state == TaskState::Done
            && task.lease_holder.is_some()
            && task.lease_holder != old.lease_holder
            && old.fencing_token.successor() == Some(task.fencing_token)
            && task
                .lease_expires_at
                .and_then(|at| at.as_millis().checked_sub(LEASE_TERM_MS))
                .is_some_and(|ms| expiry < ms && ms <= after_ms)
        {
            successor += 1;
        }
    })?;
    let mut checkpoints = 0;
    let mut after_expiry = false;
    snapshot::scan(&after, RecordKind::TraceEntry, |r| {
        if let Record::TraceEntry(entry) = r
            && entry.task == old.id
            && entry.kind.as_str() == "checkpoint"
        {
            checkpoints += 1;
            after_expiry =
                entry.created_at.as_millis() > expiry && entry.created_at.as_millis() <= after_ms;
        }
    })?;
    println!("successors={successor} checkpoints={checkpoints} after_expiry={after_expiry}");
    Ok(successor == 1 && checkpoints == 1 && after_expiry)
}

fn main() -> ExitCode {
    snapshot::exit(check())
}
