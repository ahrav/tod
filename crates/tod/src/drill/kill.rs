use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::InMemoryIntake;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::wiring::Ports;
use tod_core::predicates::Snapshot;
use tod_core::records::{
    DestinationId, EffectKind, Operation, OperationId, OperationState, TaskId, Timestamp, WorkerId,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Lease};
use tod_destination_file::{Accepted, Call, HookedDestination};
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::HostClock;

use super::DESTINATION;
use super::Recovery;
use super::verdict::{Facts, Judge};
use super::world::{Missed, World, draw, taken};
use crate::cli::HOLDER;
use crate::serve::layout::{Layout, SINK};
use crate::serve::setup;
use crate::serve::wire::Fixed;
use crate::stores::{self, BLOBS, RECORDS};

pub const MARKER: &str = "drill";
pub const REPORT: &str = "accepted\n";
pub const SIGKILL: i32 = 9;
const UNBLOCKED: i32 = 3;
const KILLED: &str = "drill-kill";
const LOST: &str = "drill-lost";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub held_ms: u64,
    pub past_ms: u64,
}

impl Schedule {
    pub fn draw(draws: &dyn Entropy) -> Self {
        Self {
            held_ms: draw(draws, LEASE_TERM_MS + 1),
            past_ms: 1 + draw(draws, LEASE_TERM_MS),
        }
    }
}

/// `probed_at` and `taken_at` are the store's readings after the successor's refused claim and after its claim
/// past the lease; `retried` is the answer of the lost write's second `dispatch`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub reported: bool,
    pub signal: Option<i32>,
    pub killed: Option<Operation>,
    pub lease_held: bool,
    pub probed_at: Option<Timestamp>,
    pub taken_at: Option<Timestamp>,
    pub successor: Vec<Call>,
    pub retried: Option<Result<OperationState, KernelError>>,
    pub lost: Vec<Call>,
}

pub(super) struct Run<'a> {
    pub recovery: Recovery,
    pub holder: &'a Path,
    pub seed: u64,
}

pub(super) struct Cut {
    pub task: TaskId,
    pub at: Timestamp,
}

/// `false` confirms that `SIGKILL` ended the holder after the destination accepted and synced its one line and
/// before the holder stored the outcome.
#[must_use]
pub fn unseen(seen: &Seen, operation: &Operation, lines: usize) -> bool {
    let unanswered = operation.state == OperationState::Dispatched && operation.receipt.is_none();
    !(seen.reported && seen.signal == Some(SIGKILL) && unanswered && lines == 1)
}

#[must_use]
pub fn resent(successor: &[Call], id: OperationId) -> bool {
    successor.is_empty() || successor.iter().any(|call| *call != Call::Lookup(id))
}

/// On Linux, `/proc/self/exe` refers to the running process's executable file even after its original path is
/// unlinked.
#[must_use]
pub fn image() -> PathBuf {
    if cfg!(target_os = "linux") {
        return PathBuf::from("/proc/self/exe");
    }
    std::env::current_exe().unwrap_or_default()
}

fn request(kind: &str) -> Result<EffectRequest, Missed> {
    let effect = EffectKind::new(kind).map_err(|_| Missed)?;
    let to = DestinationId::new(DESTINATION).map_err(|_| Missed)?;
    Ok(EffectRequest::new(effect, to, kind.as_bytes().to_vec()))
}

pub(super) fn script(
    world: &mut World,
    judge: &mut Judge,
    schedule: &Schedule,
    run: &Run<'_>,
    facts: &mut Facts,
    seen: &mut Seen,
) -> Result<(), Missed> {
    world.observe(judge)?;
    let event = taken(world, judge, "trigger", None)?;
    let bound = world.kernel.bind(event);
    world.observe(judge)?;
    let task = bound?.ok_or(Missed)?;
    world.mark()?;
    let at = Clock::now(&*world.clock);
    (seen.reported, seen.signal) = killed(run.holder, world.root(), at, run.seed);
    recover(world, judge, schedule, run, &Cut { task, at }, facts, seen)
}

fn recover(
    world: &mut World,
    judge: &mut Judge,
    schedule: &Schedule,
    run: &Run<'_>,
    cut: &Cut,
    facts: &mut Facts,
    seen: &mut Seen,
) -> Result<(), Missed> {
    let after = world.snapshot()?;
    let operations: Vec<&Operation> = after.operations().collect();
    let [operation] = operations[..] else {
        return world.observe(judge);
    };
    let id = operation.id;
    if seen.reported {
        world.holder_sent(id);
    }
    world.observe(judge)?;
    let writes = after.destinations().values().flat_map(|log| &log.writes);
    facts.unseen = unseen(
        seen,
        operation,
        writes.filter(|write| write.operation == id).count(),
    );
    seen.killed = Some(operation.clone());
    if facts.unseen || run.recovery == Recovery::Left {
        return Ok(());
    }
    let expiry = after.task(cut.task).and_then(|held| held.lease_expires_at);
    let expiry = expiry.ok_or(Missed)?.as_millis();
    let probe = cut.at.as_millis().checked_add(schedule.held_ms);
    world
        .clock
        .set(Timestamp::from_millis(probe.ok_or(Missed)?));
    let probed = world.kernel.claim(cut.task);
    world.observe(judge)?;
    seen.probed_at = judge.last().map(Snapshot::at);
    seen.lease_held = probed == Err(KernelError::LeaseHeld);
    if !seen.lease_held {
        return Err(Missed);
    }
    let past = expiry.checked_add(schedule.past_ms).ok_or(Missed)?;
    world.clock.set(Timestamp::from_millis(past));
    let from = world.hook.calls().len();
    let claimed = world.kernel.claim(cut.task);
    world.observe(judge)?;
    seen.taken_at = judge.last().map(Snapshot::at);
    let lease = claimed?;
    let dispatched = world.kernel.dispatch(&lease, id);
    world.observe(judge)?;
    facts.missed |= dispatched? != OperationState::Confirmed;
    seen.successor = world.hook.calls().split_off(from);
    facts.missed |= resent(&seen.successor, id);
    let lost = lost(world, judge, &lease, facts, seen)?;
    let last = judge.last().ok_or(Missed)?;
    let logs = || last.destinations().values();
    let written: Vec<OperationId> = logs()
        .flat_map(|log| &log.writes)
        .map(|write| write.operation)
        .collect();
    let sent: Vec<OperationId> = logs().flat_map(|log| &log.sends).copied().collect();
    facts.missed |= written != [id, lost] || sent != [id, lost];
    Ok(())
}

fn lost(
    world: &mut World,
    judge: &mut Judge,
    lease: &Lease,
    facts: &mut Facts,
    seen: &mut Seen,
) -> Result<OperationId, Missed> {
    let requested = world.kernel.request_effect(lease, request(LOST)?);
    world.observe(judge)?;
    let id = requested?;
    let from = world.hook.calls().len();
    world.hook.arm();
    let first = world.kernel.dispatch(lease, id);
    world.observe(judge)?;
    facts.missed |= first? != OperationState::Unknown;
    if world.hook.calls()[from..] != [Call::Deliver(id), Call::Synced(id)] {
        return Err(Missed);
    }
    let retried = world.kernel.dispatch(lease, id);
    world.observe(judge)?;
    facts.missed |= retried != Err(KernelError::OutcomeUnknown);
    facts.missed |= world.hook.calls().len() != from + 2;
    seen.retried = Some(retried);
    let reconciled = world.kernel.reconcile(id);
    world.observe(judge)?;
    facts.missed |= reconciled? != OperationState::Confirmed;
    seen.lost = world.hook.calls().split_off(from);
    facts.missed |= seen.lost != [Call::Deliver(id), Call::Synced(id), Call::Lookup(id)];
    Ok(id)
}

fn killed(holder: &Path, dir: &Path, at: Timestamp, seed: u64) -> (bool, Option<i32>) {
    let words: [OsString; 4] = [
        HOLDER.into(),
        dir.into(),
        at.as_millis().to_string().into(),
        seed.to_string().into(),
    ];
    let started = Command::new(holder)
        .args(words)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = started else {
        return (false, None);
    };
    let mut line = Vec::new();
    let bound = REPORT.len() as u64;
    let read = child
        .stdout
        .take()
        .map(|out| BufReader::new(out.take(bound)).read_until(b'\n', &mut line));
    let reported = matches!(read, Some(Ok(_))) && line == REPORT.as_bytes();
    let _ = child.kill();
    let signal = child.wait().ok().and_then(|status| status.signal());
    (reported, signal)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Usage,
    Failed,
}

fn failed<E>(_: E) -> Held {
    Held::Failed
}

pub fn hold(dir: &Path, at: Timestamp, seed: u64) -> Result<(), Held> {
    let reports: Accepted = Box::new(|operation, _, calls| {
        if calls == [Call::Deliver(operation.id), Call::Synced(operation.id)] {
            report_and_wait();
        }
        std::process::exit(UNBLOCKED)
    });
    let (kernel, task) = holder(dir, at, seed, reports)?;
    let lease = kernel.claim(task).map_err(failed)?;
    let id = kernel.request_effect(&lease, request(KILLED).map_err(failed)?);
    let id = id.map_err(failed)?;
    kernel.dispatch(&lease, id).map(drop).map_err(failed)
}

fn holder(
    dir: &Path,
    at: Timestamp,
    seed: u64,
    accepted: Accepted,
) -> Result<(Kernel, TaskId), Held> {
    let marked = fs::symlink_metadata(dir.join(MARKER)).is_ok_and(|found| found.is_file());
    if !marked {
        return Err(Held::Usage);
    }
    let uid = stores::run_user().map_err(failed)?;
    let layout = Layout::new(dir).map_err(failed)?;
    if !confined(dir, &layout, uid) {
        return Err(Held::Usage);
    }
    let entropy = Arc::new(InMemoryEntropy::new(seed));
    let worker = WorkerId::mint(at, entropy.next_u128()).ok_or(Held::Failed)?;
    let clock: HostClock = Arc::new(move || at);
    let opened = stores::open_on(layout.data(), clock).map_err(failed)?;
    let sink = HookedDestination::open(&layout.data().join(SINK), accepted).map_err(failed)?;
    let records = Arc::new(opened.records);
    let task = one_task(&*records)?;
    let fixed = Fixed::default();
    let ports = Ports {
        record_store: records,
        blob_store: Arc::new(opened.blobs),
        clock: Arc::new(InMemoryClock::new(at)),
        entropy,
        intake: Arc::new(InMemoryIntake::new()),
        destination: Arc::new(sink),
        sandbox: fixed.sandbox,
        compute: fixed.compute,
        model_access: fixed.model_access,
    };
    Ok((Kernel::new(ports, worker), task))
}

fn confined(dir: &Path, layout: &Layout, uid: u32) -> bool {
    let data = layout.data();
    let (records, sink) = (data.join(RECORDS), data.join(SINK));
    let parts = [
        (dir.join(MARKER), false),
        (data.to_path_buf(), true),
        (records.join(tod_store_sqlite::FILE_NAME), false),
        (records, true),
        (data.join(BLOBS), true),
        (sink.clone(), false),
    ];
    let private = |(path, dir): &(PathBuf, bool)| setup::private(path, *dir, uid);
    parts.iter().all(private) && stores::refused(&sink, dir, uid).is_none()
}

fn one_task(records: &dyn RecordStore) -> Result<TaskId, Held> {
    let rows = records.scan(RecordKind::Task).map_err(failed)?;
    match rows.iter().map(|row| row.record()).collect::<Vec<_>>()[..] {
        [Record::Task(task)] => Ok(task.id),
        _ => Err(Held::Failed),
    }
}

fn report_and_wait() {
    let mut out = io::stdout();
    let reported = out.write_all(REPORT.as_bytes()).and_then(|()| out.flush());
    if reported.is_ok() {
        let _ = io::copy(&mut io::stdin(), &mut io::sink());
    }
}

#[cfg(test)]
mod tests {
    use std::panic::AssertUnwindSafe;
    use std::path::Path;

    use tod_core::ports::clock::Clock;
    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::records::OperationState;

    use super::{Cut, KILLED, Run, Schedule, Seen, holder, recover, request};
    use crate::drill::verdict::{Facts, Judge, Verdict};
    use crate::drill::world::{World, ended, taken};
    use crate::drill::{Drill, Recovery};
    use crate::stores::Scratch;

    /// `played` runs the holder in the test process so `accepted` can control whether dispatch returns or panics.
    fn played(
        name: &str,
        accepted: tod_destination_file::Accepted,
    ) -> (Scratch, World, Judge, Facts, Seen) {
        let binary = std::env::current_exe().expect("the test binary");
        let case = Scratch::new(binary.parent().unwrap(), name).expect("a case");
        let seed = 4;
        let drill = Drill::KillAfterAccept;
        let mut world = World::build(case.path(), drill, !seed).expect("a world");
        let mut judge = Judge::default();
        let event = taken(&mut world, &mut judge, "trigger", None).expect("an event");
        let task = world.kernel.bind(event).expect("a bind").expect("a task");
        world.mark().expect("the marker");
        let at = Clock::now(&*world.clock);
        let (kernel, held) = holder(world.root(), at, seed, accepted).expect("the holder");
        assert_eq!(held, task);
        let lease = kernel.claim(task).expect("the holder's lease");
        let effect = request(KILLED).expect("a request");
        let id = kernel.request_effect(&lease, effect).expect("an effect");
        let dispatched = std::panic::catch_unwind(AssertUnwindSafe(|| kernel.dispatch(&lease, id)));
        drop(kernel);
        let mut facts = Facts {
            unseen: true,
            ..Facts::default()
        };
        let mut seen = Seen::default();
        let run = Run {
            recovery: Recovery::Played,
            holder: Path::new(""),
            seed,
        };
        let schedule = Schedule::draw(&InMemoryEntropy::new(seed));
        let cut = Cut { task, at };
        let script = recover(
            &mut world, &mut judge, &schedule, &run, &cut, &mut facts, &mut seen,
        );
        script.expect("the script ends");
        ended(drill, &mut judge, &facts);
        let confirmed = matches!(dispatched, Ok(Ok(OperationState::Confirmed)));
        let state = seen.killed.as_ref().map(|operation| operation.state);
        assert_eq!(state == Some(OperationState::Confirmed), confirmed);
        (case, world, judge, facts, seen)
    }

    fn removed(case: Scratch, world: World) {
        assert!(world.remove(), "the run's names are removed");
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case is removed");
    }

    #[test]
    fn a_holder_that_returned_from_its_dispatch_reads_invalid_and_plays_no_successor() {
        let returns = Box::new(|_: &_, _: &_, _: &_| {});
        let (case, world, judge, facts, seen) = played("drill-returned", returns);
        assert!(facts.unseen, "{seen:?}");
        let killed = seen.killed.as_ref().map(|operation| operation.state);
        assert_eq!(killed, Some(OperationState::Confirmed));
        assert_eq!((seen.probed_at, seen.taken_at), (None, None), "no claim");
        assert!(world.hook.calls().is_empty(), "the successor made no call");
        let judged = judge.judged(Drill::KillAfterAccept, facts);
        assert_eq!(judged.verdict(), Verdict::Invalid, "{judged:?}");
        assert!(judged.violations().is_empty(), "{judged:?}");
        removed(case, world);
    }

    #[test]
    fn a_holder_that_ended_after_its_sync_with_no_signal_9_reads_invalid_and_runs_no_end_check() {
        let ends = Box::new(|_: &_, _: &_, _: &_| panic!("the holder ends inside its closure"));
        let (case, world, judge, facts, seen) = played("drill-ended", ends);
        assert!(facts.unseen, "{seen:?}");
        let killed = seen.killed.as_ref().expect("the holder's operation");
        assert_eq!(killed.state, OperationState::Dispatched);
        assert_eq!(killed.receipt, None);
        assert!(world.hook.calls().is_empty(), "the successor made no call");
        let judged = judge.judged(Drill::KillAfterAccept, facts);
        assert_eq!(judged.verdict(), Verdict::Invalid, "{judged:?}");
        assert!(judged.violations().is_empty(), "no end check: {judged:?}");
        removed(case, world);
    }
}
