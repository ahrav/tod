use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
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
    DestinationId, EffectKind, Key, Operation, OperationId, OperationState, TaskId, Timestamp,
    WorkerId,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Lease};
use tod_destination_file::{Accepted, Call, HookedDestination};
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::HostClock;

use super::DESTINATION;
use super::Recovery;
use super::cancel_wait::taken_in;
use super::verdict::{Facts, Judge};
use super::world::{Missed, World, budgeted, draw};
use crate::cli::HOLDER;
use crate::serve::host::HostFns;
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
/// past the lease. `confirmed` is the answer of the successor's `dispatch` of the killed write. `first`, `retried`
/// and `reconciled` are the answers of the lost write's first `dispatch`, its second and its `reconcile`, and
/// `resend` holds the destination calls of the second. `written` and `sent` are the last snapshot's lines and
/// sends.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub reported: bool,
    pub signal: Option<i32>,
    pub killed: Option<Operation>,
    pub lease_held: bool,
    pub probed_at: Option<Timestamp>,
    pub taken_at: Option<Timestamp>,
    pub confirmed: Option<OperationState>,
    pub successor: Vec<Call>,
    pub first: Option<OperationState>,
    pub retried: Option<Result<OperationState, KernelError>>,
    pub resend: Vec<Call>,
    pub reconciled: Option<OperationState>,
    pub lost: Vec<Call>,
    pub written: Vec<OperationId>,
    pub sent: Vec<OperationId>,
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

/// `false` confirms each answer behind the kill: the successor confirmed `killed` by lookups alone; the write
/// `lost` read `Unknown`, then the error `OutcomeUnknown` with no destination call, then `Confirmed` by one
/// lookup; and the sink holds one line and the log one send of each, the killed write first.
#[must_use]
pub fn missed(seen: &Seen, killed: OperationId, lost: OperationId) -> bool {
    use OperationState::{Confirmed, Unknown};
    let answers = (seen.confirmed, seen.first, seen.reconciled);
    let record = [Call::Deliver(lost), Call::Synced(lost), Call::Lookup(lost)];
    answers != (Some(Confirmed), Some(Unknown), Some(Confirmed))
        || resent(&seen.successor, killed)
        || seen.retried != Some(Err(KernelError::OutcomeUnknown))
        || !seen.resend.is_empty()
        || seen.lost != record
        || seen.written != [killed, lost]
        || seen.sent != [killed, lost]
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
    let event = taken_in(world, judge, "trigger", None, true)?;
    let bound = world.kernel.bind(event);
    world.observe(judge)?;
    let task = bound?.ok_or(Missed)?;
    world.mark()?;
    let at = Clock::now(&*world.clock);
    world.apart(|root| (seen.reported, seen.signal) = killed(run.holder, root, at, run.seed))?;
    recover(world, judge, schedule, run, &Cut { task, at }, facts, seen)
}

fn observed<'a>(world: &World, judge: &'a mut Judge) -> Result<&'a Snapshot, Missed> {
    world.observe(judge)?;
    judge.last().ok_or(Missed)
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
    let stored: Vec<_> = judge.last().into_iter().flat_map(Snapshot::tasks).collect();
    let mut stored_task = None;
    if let (true, [task]) = (seen.reported, &stored[..]) {
        let write = request(KILLED)?;
        stored_task = Some(task.id);
        world.holder_send = Some(OperationId::derive(
            task.compartment,
            task.id,
            task.serves,
            &write.kind,
            &write.destination,
        ));
    }
    let after = observed(world, judge)?;
    let operations: Vec<_> = after.operations().collect();
    let [operation] = operations[..] else {
        return Ok(());
    };
    let id = operation.id;
    let writes = after.destinations().values().flat_map(|log| &log.writes);
    facts.unseen = unseen(
        seen,
        operation,
        writes.filter(|write| write.operation == id).count(),
    );
    seen.killed = Some(operation.clone());
    let refused = stored_task != Some(cut.task);
    if facts.unseen || refused || run.recovery == Recovery::Left {
        return Ok(());
    }
    let held = after.task(cut.task).ok_or(Missed)?;
    let old = held.fencing_token;
    let expiry = held.lease_expires_at.ok_or(Missed)?.as_millis();
    if world.holder_send != Some(id)
        || held.lease_holder.is_none()
        || held.lease_holder == Some(world.worker)
    {
        return Err(Missed);
    }
    let probe = cut.at.as_millis().checked_add(schedule.held_ms);
    world
        .clock
        .set(Timestamp::from_millis(probe.ok_or(Missed)?));
    let probed = world.kernel.claim(cut.task);
    seen.probed_at = Some(observed(world, judge)?.at());
    seen.lease_held = probed == Err(KernelError::LeaseHeld);
    if !seen.lease_held {
        return Err(Missed);
    }
    let past = expiry.checked_add(schedule.past_ms).ok_or(Missed)?;
    world.clock.set(Timestamp::from_millis(past));
    let from = world.hook.calls().len();
    let claimed = world.kernel.claim(cut.task);
    let taken = observed(world, judge)?;
    seen.taken_at = Some(taken.at());
    let lease = claimed?;
    let owner = taken.task(cut.task).ok_or(Missed)?;
    if lease.task != cut.task
        || lease.token <= old
        || owner.lease_holder != Some(world.worker)
        || owner.fencing_token != lease.token
        || owner.lease_expires_at != Some(lease.expires_at)
    {
        return Err(Missed);
    }
    let dispatched = world.kernel.dispatch(&lease, id);
    world.observe(judge)?;
    seen.confirmed = Some(dispatched?);
    seen.successor = world.hook.calls().split_off(from);
    let lost = lost(world, judge, &lease, seen)?;
    let last = judge.last().ok_or(Missed)?;
    let logs = || last.destinations().values();
    let writes = logs().flat_map(|log| &log.writes);
    seen.written = writes.map(|write| write.operation).collect();
    seen.sent = logs().flat_map(|log| &log.sends).copied().collect();
    facts.missed |= missed(seen, id, lost);
    Ok(())
}

fn lost(
    world: &mut World,
    judge: &mut Judge,
    lease: &Lease,
    seen: &mut Seen,
) -> Result<OperationId, Missed> {
    let requested = world.kernel.request_effect(lease, request(LOST)?);
    world.observe(judge)?;
    let id = requested?;
    let from = world.hook.calls().len();
    world.hook.arm();
    let first = world.kernel.dispatch(lease, id);
    let last = observed(world, judge)?;
    seen.first = Some(first?);
    let key = Key::Operation(id);
    let before = last.records().get(&key).ok_or(Missed)?.clone();
    if !matches!(before.record(), Record::Operation(op) if op.state == OperationState::Unknown && op.receipt.is_none())
        || world.hook.calls()[from..] != [Call::Deliver(id), Call::Synced(id)]
    {
        return Err(Missed);
    }
    let retried = world.kernel.dispatch(lease, id);
    let after = observed(world, judge)?;
    seen.retried = Some(retried);
    seen.resend = world.hook.calls().split_off(from + 2);
    if after.records().get(&key) != Some(&before) {
        return Err(Missed);
    }
    let reconciled = world.kernel.reconcile(id);
    world.observe(judge)?;
    seen.reconciled = Some(reconciled?);
    seen.lost = world.hook.calls().split_off(from);
    Ok(id)
}

fn killed(holder: &Path, dir: &Path, at: Timestamp, seed: u64) -> (bool, Option<i32>) {
    let started = Command::new(holder)
        .arg(HOLDER)
        .arg(dir)
        .args([at.as_millis().to_string(), seed.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = started else {
        return (false, None);
    };
    let reported = child.stdout.take().is_some_and(reported);
    let _ = child.kill();
    let signal = child.wait().ok().and_then(|status| status.signal());
    (reported, signal)
}

fn reported(out: impl Read) -> bool {
    let mut line = Vec::with_capacity(REPORT.len());
    let mut bounded = BufReader::with_capacity(REPORT.len(), out.take(REPORT.len() as u64));
    bounded.read_until(b'\n', &mut line).is_ok() && line == REPORT.as_bytes()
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
    let (kernel, task) = opened(dir, at, seed, reports, HostFns::system())?;
    let lease = kernel.claim(task).map_err(failed)?;
    let id = kernel.request_effect(&lease, request(KILLED).map_err(failed)?);
    let id = id.map_err(failed)?;
    kernel.dispatch(&lease, id).map(drop).map_err(failed)
}

fn opened(
    dir: &Path,
    at: Timestamp,
    seed: u64,
    accepted: Accepted,
    fns: HostFns,
) -> Result<(Kernel, TaskId), Held> {
    let marked = fs::symlink_metadata(dir.join(MARKER)).is_ok_and(|found| found.is_file());
    if !marked {
        return Err(Held::Usage);
    }
    let uid = stores::run_user().map_err(failed)?;
    let root = stores::resolve(dir).map_err(failed)?;
    let layout = Layout::new(&root).map_err(failed)?;
    if !confined(&root, &layout, uid) || budgeted(layout.data(), false).is_err() {
        return Err(Held::Usage);
    }
    let entropy = Arc::new(InMemoryEntropy::new(seed));
    let worker = WorkerId::mint(at, entropy.next_u128()).ok_or(Held::Failed)?;
    let clock: HostClock = Arc::new(move || at);
    let mains = setup::every_main_file(layout.data()).map_err(failed)?;
    if fns.read_pairs(&mains).is_some() {
        return Err(Held::Failed);
    }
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

/// `World::mark` writes this name of the record store's file into the marker.
pub(super) fn identity(data: &Path) -> io::Result<String> {
    let main = fs::symlink_metadata(data.join(RECORDS).join(tod_store_sqlite::FILE_NAME))?;
    Ok(format!("{} {}", main.dev(), main.ino()))
}

fn confined(dir: &Path, layout: &Layout, uid: u32) -> bool {
    let data = layout.data();
    let (records, sink) = (data.join(RECORDS), data.join(SINK));
    let log = records.join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
    let parts = [
        (dir.join(MARKER), false),
        (data.to_path_buf(), true),
        (records.join(tod_store_sqlite::FILE_NAME), false),
        (records, true),
        (data.join(BLOBS), true),
        (sink.clone(), false),
    ];
    let private = |(path, dir): &(PathBuf, bool)| setup::private(path, *dir, uid);
    let named = |main: String| {
        let (marker, mut held) = (fs::File::open(dir.join(MARKER))?, Vec::new());
        let read = marker.take(64).read_to_end(&mut held);
        read.map(|_| held == main.as_bytes())
    };
    let logged = || match stores::stands(&log) {
        Ok(false) => identity(data).and_then(named).unwrap_or(false),
        stands => stands.is_ok() && private(&(log, false)),
    };
    parts.iter().all(private) && stores::refused(&sink, dir, uid).is_none() && logged()
}

fn one_task(records: &dyn RecordStore) -> Result<TaskId, Held> {
    let rows = records.scan(RecordKind::Task).map_err(failed)?;
    if let [row] = rows.as_slice()
        && let Record::Task(task) = row.record()
    {
        Ok(task.id)
    } else {
        Err(Held::Failed)
    }
}

fn report_and_wait() {
    let mut out = io::stdout();
    let reported = out.write_all(REPORT.as_bytes()).and_then(|()| out.flush());
    let input = io::stdin().as_fd().try_clone_to_owned().map(fs::File::from);
    if let (Ok(()), Ok(mut input)) = (reported, input) {
        let _ = input.read(&mut [0]);
    }
}

#[cfg(test)]
mod tests {
    use std::panic::AssertUnwindSafe;
    use std::path::Path;

    use tod_core::ports::clock::Clock;
    use tod_core::ports::destination::Destination;
    use tod_core::ports::entropy::InMemoryEntropy;
    use tod_core::predicates::HeldWrite;
    use tod_core::records::{OperationState, Receipt, TaskId, Timestamp};
    use tod_core::verbs::LEASE_TERM_MS;
    use tod_destination_file::{Accepted, Call};

    use super::{
        Cut, Held, HostFns, KILLED, Kernel, Run, SIGKILL, Schedule, Seen, opened, recover, request,
    };
    use crate::drill::cancel_wait::taken_in;
    use crate::drill::verdict::{Facts, Judge, Verdict};
    use crate::drill::world::{Missed, World};
    use crate::drill::{Drill, Recovery};
    use crate::stores::Scratch;

    const SEED: u64 = 4;

    fn holder(
        dir: &Path,
        at: Timestamp,
        seed: u64,
        accepted: Accepted,
    ) -> Result<(Kernel, TaskId), Held> {
        // The test process holds the world's stores open, and a close of their files would drop its locks.
        let fns = HostFns {
            read_pair: |_| None,
            ..HostFns::system()
        };
        opened(dir, at, seed, accepted, fns)
    }

    #[test]
    fn only_the_complete_first_report_line_counts() {
        for (bytes, expected) in [
            ("", false),
            ("accepted", false),
            ("\naccepted\n", false),
            ("accepted!\n", false),
            ("accepted\nmore", true),
        ] {
            assert_eq!(super::reported(bytes.as_bytes()), expected, "{bytes:?}");
        }
    }

    struct Stage {
        case: Scratch,
        world: World,
        judge: Judge,
        cut: Cut,
        confirmed: bool,
    }

    /// `held` runs the holder in the test process so `accepted` can control whether dispatch returns or panics.
    fn held(name: &str, accepted: Accepted) -> Stage {
        let binary = std::env::current_exe().expect("the test binary");
        let case = Scratch::fresh(binary.parent().unwrap(), name).expect("a case");
        let drill = Drill::KillAfterAccept;
        let mut world = World::build(case.path(), drill, !SEED).expect("a world");
        let mut judge = Judge::default();
        let event = taken_in(&mut world, &mut judge, "trigger", None, true).expect("an event");
        let task = world.kernel.bind(event).expect("a bind").expect("a task");
        world.observe(&mut judge).unwrap();
        world.mark().expect("the marker");
        let at = Clock::now(&*world.clock);
        let (kernel, held) = holder(world.root(), at, SEED, accepted).expect("the holder");
        assert_eq!(held, task);
        let lease = kernel.claim(task).expect("the holder's lease");
        let effect = request(KILLED).expect("a request");
        let id = kernel.request_effect(&lease, effect).expect("an effect");
        let dispatched = std::panic::catch_unwind(AssertUnwindSafe(|| kernel.dispatch(&lease, id)));
        drop(kernel);
        let confirmed = matches!(dispatched, Ok(Ok(OperationState::Confirmed)));
        let cut = Cut { task, at };
        Stage {
            case,
            world,
            judge,
            cut,
            confirmed,
        }
    }

    /// `recovered` plays the script from the holder's end, with `seen` as the outside observer's reading of
    /// that end.
    fn recovered(stage: &mut Stage, schedule: &Schedule, mut seen: Seen) -> (Facts, Seen) {
        let mut facts = Facts {
            unseen: true,
            ..Facts::default()
        };
        let run = Run {
            recovery: Recovery::Played,
            holder: Path::new(""),
            seed: SEED,
        };
        let (world, judge) = (&mut stage.world, &mut stage.judge);
        let script: Result<(), Missed> = recover(
            world, judge, schedule, &run, &stage.cut, &mut facts, &mut seen,
        );
        world.finish(Drill::KillAfterAccept, judge, &mut facts, script);
        (facts, seen)
    }

    fn played(name: &str, accepted: Accepted) -> (Scratch, World, Judge, Facts, Seen) {
        let mut stage = held(name, accepted);
        let schedule = Schedule::draw(&InMemoryEntropy::new(SEED));
        let (facts, seen) = recovered(&mut stage, &schedule, Seen::default());
        assert!(!facts.missed, "the script ends");
        let state = seen.killed.as_ref().map(|operation| operation.state);
        assert_eq!(state == Some(OperationState::Confirmed), stage.confirmed);
        (stage.case, stage.world, stage.judge, facts, seen)
    }

    fn killed() -> (Accepted, Seen) {
        let ends = Box::new(|_: &_, _: &_, _: &_| panic!("the holder ends inside its closure"));
        let seen = Seen {
            reported: true,
            signal: Some(SIGKILL),
            ..Seen::default()
        };
        (ends, seen)
    }

    fn removed(case: Scratch, world: World) {
        assert!(world.remove(), "the run's names are removed");
        case.remove(&[], &[case.path().to_path_buf()])
            .expect("the case is removed");
    }

    #[test]
    fn the_holder_opens_no_store_where_a_read_speaks_for_a_compartment_file_or_the_spool() {
        let binary = std::env::current_exe().expect("the test binary");
        let case = Scratch::fresh(binary.parent().unwrap(), "drill-pairs").expect("a case");
        let mut world = World::build(case.path(), Drill::KillAfterAccept, !SEED).expect("a world");
        let mut judge = Judge::default();
        let event = taken_in(&mut world, &mut judge, "trigger", None, true).expect("an event");
        let task = world.kernel.bind(event).expect("a bind").expect("a task");
        world.mark().expect("the marker");
        let at = Clock::now(&*world.clock);
        let holds = |read_pair| {
            let fns = HostFns {
                read_pair,
                ..HostFns::system()
            };
            let accepted: Accepted = Box::new(|_: &_, _: &_, _: &_| {});
            opened(world.root(), at, SEED, accepted, fns).map(|(_, task)| task)
        };
        let compartment = |main: &Path| {
            let above = main.parent().and_then(Path::file_name);
            (above == Some(crate::stores::BLOBS.as_ref())).then_some("cover")
        };
        assert_eq!(holds(compartment), Err(Held::Failed));
        let spool = |main: &Path| main.ends_with("spool/spool.db").then_some("cover");
        assert_eq!(holds(spool), Err(Held::Failed), "the spool's main file");
        assert_eq!(
            holds(|_| None),
            Ok(task),
            "the same world with silent reads"
        );
        removed(case, world);
    }

    /// The name that the marker holds is another for another main file.
    #[test]
    fn each_main_file_has_a_name_of_its_own_for_the_marker() {
        let binary = std::env::current_exe().expect("the test binary");
        let case = Scratch::fresh(binary.parent().unwrap(), "drill-names").expect("a case");
        let (dir, aside) = (case.path().join("records"), case.path().join("aside"));
        let main = dir.join("store.db");
        std::fs::create_dir(&dir).expect("the store's directory");
        let named = || std::fs::write(&main, []).and_then(|()| super::identity(case.path()));
        let first = named().expect("a name");
        std::fs::rename(&main, &aside).expect("the first file goes");
        assert_ne!(named().expect("a name"), first);
        let dirs = [dir, case.path().to_path_buf()];
        case.remove(&[main, aside], &dirs).expect("the case ends");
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

    #[test]
    fn a_reported_write_whose_holder_ended_by_no_signal_9_holds_its_line_and_reads_invalid() {
        for signal in [None, Some(15)] {
            let (ends, reported) = killed();
            let mut stage = held("drill-unsignalled", ends);
            assert!(!stage.confirmed, "the holder stored no outcome");
            let observed = Seen { signal, ..reported };
            assert!(observed.reported, "the report was read");
            let schedule = Schedule::draw(&InMemoryEntropy::new(SEED));
            let (facts, seen) = recovered(&mut stage, &schedule, observed);
            let unseen = Facts {
                unseen: true,
                ..Facts::default()
            };
            assert_eq!(facts, unseen, "{signal:?}: {seen:?}");
            let operation = seen.killed.as_ref().expect("the holder's operation");
            assert_eq!(operation.state, OperationState::Dispatched, "{signal:?}");
            assert_eq!(operation.receipt, None, "{signal:?}");
            let last = stage.judge.last().expect("a snapshot");
            let log = last.destinations().values().next().expect("the sink's log");
            let line = HeldWrite::new(operation.id, Receipt::new("line-1").unwrap());
            assert_eq!(log.writes, [line], "{signal:?}: the held line");
            assert_eq!(log.sends, [operation.id], "{signal:?}: the reported send");
            let claims = (seen.probed_at, seen.taken_at, seen.confirmed);
            assert_eq!(claims, (None, None, None), "{signal:?}: no claim");
            let calls = stage.world.hook.calls();
            assert!(calls.is_empty(), "{signal:?}: the successor made no call");
            let judged = stage.judge.judged(Drill::KillAfterAccept, facts);
            assert_eq!(judged.verdict(), Verdict::Invalid, "{signal:?}: {judged:?}");
            assert!(judged.violations().is_empty(), "no end check: {judged:?}");
            removed(stage.case, stage.world);
        }
    }

    #[test]
    fn the_successor_reads_lease_held_at_the_expiry_and_takes_the_lease_one_millisecond_past_it() {
        let (ends, observed) = killed();
        let mut stage = held("drill-edges", ends);
        assert!(!stage.confirmed, "the holder stored no outcome");
        let edges = Schedule {
            held_ms: LEASE_TERM_MS,
            past_ms: 1,
        };
        let (facts, seen) = recovered(&mut stage, &edges, observed);
        let expiry = stage.cut.at.as_millis() + LEASE_TERM_MS;
        assert!(seen.lease_held, "LeaseHeld at the expiry: {seen:?}");
        let readings = [expiry, expiry + 1].map(|at| Some(Timestamp::from_millis(at)));
        assert_eq!([seen.probed_at, seen.taken_at], readings);
        assert_eq!(facts, Facts::default(), "{seen:?}");
        let killed = seen.killed.as_ref().expect("the holder's operation").id;
        assert_eq!(seen.successor, [Call::Lookup(killed)]);
        let judged = stage.judge.judged(Drill::KillAfterAccept, facts);
        assert_eq!(judged.verdict(), Verdict::Pass, "{judged:?}");
        removed(stage.case, stage.world);
    }

    #[test]
    fn a_successor_whose_early_claim_is_granted_reads_fail_and_takes_no_later_step() {
        let (ends, observed) = killed();
        let mut stage = held("drill-early-grant", ends);
        let late = Schedule {
            held_ms: LEASE_TERM_MS + 1,
            past_ms: 1,
        };
        let (facts, seen) = recovered(&mut stage, &late, observed);
        assert!(!seen.lease_held, "the early claim was granted: {seen:?}");
        let expiry = stage.cut.at.as_millis() + LEASE_TERM_MS;
        assert_eq!(seen.probed_at, Some(Timestamp::from_millis(expiry + 1)));
        assert_eq!(
            (seen.taken_at, seen.confirmed),
            (None, None),
            "no later step"
        );
        assert!(stage.world.hook.calls().is_empty(), "no destination call");
        let missed = Facts {
            missed: true,
            ..Facts::default()
        };
        assert_eq!(facts, missed, "{seen:?}");
        let judged = stage.judge.judged(Drill::KillAfterAccept, facts);
        assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
        assert_eq!(judged.violations(), ["I2.m", "I2.i"]);
        removed(stage.case, stage.world);
    }

    #[test]
    fn the_cut_reads_once_and_judges_the_reported_send_in_that_reading() {
        use std::{cell::Cell, rc::Rc};
        let (ends, mut seen) = killed();
        let mut stage = held("drill-one-read", ends);
        let reads = Rc::new(Cell::new(0));
        let count = reads.clone();
        stage.world.inspect = Box::new(move |_| count.set(count.get() + 1));
        let run = Run {
            recovery: Recovery::Left,
            holder: Path::new(""),
            seed: SEED,
        };
        let mut facts = Facts {
            unseen: true,
            ..Facts::default()
        };
        recover(
            &mut stage.world,
            &mut stage.judge,
            &Schedule::draw(&InMemoryEntropy::new(SEED)),
            &run,
            &stage.cut,
            &mut facts,
            &mut seen,
        )
        .unwrap();
        assert!(!facts.unseen);
        let log = stage
            .judge
            .last()
            .unwrap()
            .destinations()
            .values()
            .next()
            .unwrap();
        assert_eq!(log.sends, [seen.killed.unwrap().id]);
        assert_eq!(reads.get(), 2, "one snapshot scans the stores twice");
        removed(stage.case, stage.world);
    }

    #[test]
    fn a_bind_that_returns_another_id_than_the_stored_tasks_reads_fail_with_the_cut_witnessed() {
        let (ends, observed) = killed();
        let mut stage = held("drill-other-id", ends);
        let stored = stage.cut.task;
        stage.cut.task = TaskId::mint(stage.cut.at, 1).expect("another id");
        assert_ne!(stage.cut.task, stored, "the returned id");
        let schedule = Schedule::draw(&InMemoryEntropy::new(SEED));
        let (facts, seen) = recovered(&mut stage, &schedule, observed);
        assert_eq!(facts, Facts::default(), "the cut is witnessed: {seen:?}");
        let killed = seen.killed.as_ref().expect("the holder's operation");
        assert_eq!(killed.task, stored, "the stored task's write");
        assert_eq!(killed.state, OperationState::Dispatched);
        let last = stage.judge.last().expect("a snapshot");
        let log = last.destinations().values().next().expect("the sink's log");
        assert_eq!(log.sends, [killed.id], "the reported send");
        assert_eq!((seen.probed_at, seen.taken_at), (None, None), "no claim");
        let calls = stage.world.hook.calls();
        assert!(calls.is_empty(), "the successor made no call");
        let judged = stage.judge.judged(Drill::KillAfterAccept, facts);
        assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
        assert_eq!(judged.violations(), ["I2.m", "I2.i"]);
        removed(stage.case, stage.world);
    }

    #[test]
    fn a_bind_that_returns_the_id_of_another_task_that_has_a_row_reads_fail_with_the_cut_witnessed()
    {
        for recovery in [Recovery::Left, Recovery::Played] {
            let (ends, mut seen) = killed();
            let mut stage = held("drill-other-row", ends);
            let stored = stage.cut.task;
            let (world, judge) = (&mut stage.world, &mut stage.judge);
            let aside = &mut Judge::default();
            let event = taken_in(world, aside, "other", None, true).expect("a second event");
            let other = world.kernel.bind(event).expect("a bind");
            let other = other.expect("a second task");
            assert_ne!(other, stored, "{recovery:?}: the returned id");
            let cut = Cut {
                task: other,
                at: stage.cut.at,
            };
            let run = Run {
                recovery,
                holder: Path::new(""),
                seed: SEED,
            };
            let mut facts = Facts {
                unseen: true,
                ..Facts::default()
            };
            let schedule = Schedule::draw(&InMemoryEntropy::new(SEED));
            let script = recover(world, judge, &schedule, &run, &cut, &mut facts, &mut seen);
            assert_eq!(script, Ok(()), "{recovery:?}: {seen:?}");
            let last = judge.last().expect("a snapshot");
            assert!(last.task(other).is_some(), "{recovery:?}: its row stands");
            world.finish(Drill::KillAfterAccept, judge, &mut facts, script);
            assert_eq!(facts, Facts::default(), "{recovery:?}: {seen:?}");
            let killed = seen.killed.as_ref().expect("the holder's operation");
            assert_eq!(killed.task, stored, "{recovery:?}: the stored task's write");
            assert_eq!(killed.state, OperationState::Dispatched, "{recovery:?}");
            let claims = (seen.probed_at, seen.taken_at, seen.confirmed);
            assert_eq!(claims, (None, None, None), "{recovery:?}: no claim");
            let calls = world.hook.calls();
            assert!(calls.is_empty(), "{recovery:?}: the successor made no call");
            let judged = judge.judged(Drill::KillAfterAccept, facts);
            assert_eq!(judged.verdict(), Verdict::Fail, "{recovery:?}: {judged:?}");
            assert_eq!(judged.violations(), ["I2.m", "I2.i"], "{recovery:?}");
            removed(stage.case, stage.world);
        }
    }

    #[test]
    fn behind_a_seen_kill_a_failed_read_keeps_the_end_clauses_of_a_read_state_and_blames_no_unread_one()
     {
        use crate::serve::layout::{Layout, SINK};
        use std::{cell::Cell, fs, rc::Rc};
        for (unread, clauses) in [(false, &["I2.m", "I2.i"][..]), (true, &[])] {
            let (ends, mut seen) = killed();
            let mut stage = held("drill-last-state", ends);
            let layout = Layout::new(stage.world.root()).expect("the run's layout");
            let sink = layout.data().join(SINK);
            let aside = stage.case.path().join("sink-aside");
            let hide = {
                let (sink, aside) = (sink.clone(), aside.clone());
                move || {
                    fs::rename(&sink, &aside).unwrap();
                    fs::create_dir(&sink).unwrap();
                }
            };
            let reads = Rc::new(Cell::new(0));
            let (count, hidden) = (reads.clone(), hide.clone());
            stage.world.inspect = Box::new(move |_| {
                if count.replace(count.get() + 1) == 2 && unread {
                    hidden();
                }
            });
            let granted = Schedule {
                held_ms: LEASE_TERM_MS + 1,
                past_ms: 1,
            };
            let run = Run {
                recovery: Recovery::Played,
                holder: Path::new(""),
                seed: SEED,
            };
            let mut facts = Facts {
                unseen: true,
                ..Facts::default()
            };
            let (world, judge) = (&mut stage.world, &mut stage.judge);
            let script = recover(
                world, judge, &granted, &run, &stage.cut, &mut facts, &mut seen,
            );
            assert_eq!(script, Err(Missed), "unread {unread}: {seen:?}");
            assert!(!facts.unseen, "unread {unread}: the kill is seen");
            let read = seen.probed_at.is_some();
            assert_eq!(read, !unread, "the snapshot behind the first claim");
            let last = judge.last().expect("a snapshot");
            let held: Vec<_> = last.operations().map(|held| held.state).collect();
            assert_eq!(held, [OperationState::Dispatched], "unread {unread}");
            if !unread {
                hide();
            }
            let before = reads.get();
            let reason = world.finish(Drill::KillAfterAccept, judge, &mut facts, script);
            let further = reads.get() - before;
            assert_eq!(
                further,
                usize::from(unread),
                "unread {unread}: the further reads"
            );
            let mut err = Vec::new();
            if let Some(reason) = reason {
                reason.tell(&mut err);
            }
            let line = match unread {
                true => "tod drill: the last state was not read\n",
                false => "",
            };
            assert_eq!(String::from_utf8_lossy(&err), line, "unread {unread}");
            let missed = Facts {
                missed: true,
                ..Facts::default()
            };
            assert_eq!(facts, missed, "unread {unread}");
            let judged = judge.judged(Drill::KillAfterAccept, facts);
            assert_eq!(
                judged.verdict(),
                Verdict::Fail,
                "unread {unread}: {judged:?}"
            );
            assert_eq!(judged.violations(), clauses, "unread {unread}: {judged:?}");
            fs::remove_dir(&sink).unwrap();
            fs::rename(&aside, &sink).unwrap();
            removed(stage.case, stage.world);
        }
    }

    #[test]
    fn recovery_rejects_a_claim_that_keeps_the_dead_holder_or_mismatches_the_token() {
        use tod_core::ports::record_store::{Record, Versioned};
        for keep_holder in [true, false] {
            let (ends, seen) = killed();
            let mut stage = held("drill-owner", ends);
            let before = stage
                .world
                .snapshot()
                .unwrap()
                .task(stage.cut.task)
                .unwrap()
                .clone();
            stage.world.inspect = Box::new(move |rows| {
                for row in rows {
                    if let Record::Task(mut task) = row.record().clone()
                        && task.fencing_token > before.fencing_token
                    {
                        if keep_holder {
                            task.lease_holder = before.lease_holder;
                        } else {
                            task.fencing_token = before.fencing_token;
                        }
                        *row = Versioned::new(Record::Task(task), row.version());
                    }
                }
            });
            let (facts, seen) = recovered(
                &mut stage,
                &Schedule::draw(&InMemoryEntropy::new(SEED)),
                seen,
            );
            assert!(facts.missed, "holder retained: {keep_holder}");
            assert!(seen.confirmed.is_none());
            removed(stage.case, stage.world);
        }
    }

    #[test]
    fn recovery_rejects_a_retry_that_changes_the_unknown_record_or_its_version() {
        use std::cell::Cell;
        use tod_core::ports::record_store::{Record, Versioned};
        for change_state in [true, false] {
            let (ends, seen) = killed();
            let mut stage = held("drill-retry", ends);
            let scans = Cell::new(0);
            stage.world.inspect = Box::new(move |rows| {
                for row in rows {
                    if let Record::Operation(mut op) = row.record().clone()
                        && op.state == OperationState::Unknown
                        && scans.replace(scans.get() + 1) >= 2
                    {
                        if change_state {
                            op.state = OperationState::Dispatched;
                        }
                        *row = Versioned::new(
                            Record::Operation(op),
                            row.version() + u64::from(!change_state),
                        );
                    }
                }
            });
            let (facts, seen) = recovered(
                &mut stage,
                &Schedule::draw(&InMemoryEntropy::new(SEED)),
                seen,
            );
            assert!(facts.missed, "state changed: {change_state}");
            let retried = Some(Err(super::KernelError::OutcomeUnknown));
            assert_eq!(seen.retried, retried, "state changed: {change_state}");
            assert_eq!(seen.reconciled, None, "state changed: {change_state}");
            removed(stage.case, stage.world);
        }
    }

    #[test]
    fn a_second_send_of_the_killed_write_reads_fail_by_the_call_log_alone() {
        let (ends, observed) = killed();
        let mut stage = held("drill-second-send", ends);
        let after = stage.world.snapshot().expect("a snapshot");
        let operation = after.operations().next().expect("the holder's operation");
        let again = stage.world.hook.deliver(operation, KILLED.as_bytes());
        assert_eq!(again, Ok(Receipt::new("line-1").unwrap()), "the held line");
        let schedule = Schedule::draw(&InMemoryEntropy::new(SEED));
        let (facts, seen) = recovered(&mut stage, &schedule, observed);
        let missed = Facts {
            missed: true,
            ..Facts::default()
        };
        assert_eq!(facts, missed, "{seen:?}");
        let Some(Call::Deliver(lost)) = seen.lost.first().copied() else {
            panic!("the lost write's first call: {seen:?}");
        };
        assert_eq!(seen.sent, [operation.id, operation.id, lost], "two sends");
        assert_eq!(seen.written, [operation.id, lost], "one line of each");
        assert_eq!(seen.successor, [Call::Lookup(operation.id)]);
        let judged = stage.judge.judged(Drill::KillAfterAccept, facts);
        assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
        assert!(judged.violations().is_empty(), "no clause: {judged:?}");
        removed(stage.case, stage.world);
    }

    #[test]
    fn a_store_past_the_byte_budget_makes_the_holder_refuse_ahead_of_any_scan() {
        use crate::drill::world::STORE_BUDGET;
        use crate::serve::layout::Layout;
        use crate::stores::RECORDS;
        use std::fs::{self, OpenOptions};
        let binary = std::env::current_exe().expect("the test binary");
        let case = Scratch::fresh(binary.parent().unwrap(), "drill-held-budget").expect("a case");
        let drill = Drill::KillAfterAccept;
        let mut world = World::build(case.path(), drill, !SEED).expect("a world");
        let mut judge = Judge::default();
        let event = taken_in(&mut world, &mut judge, "trigger", None, true).expect("an event");
        let task = world.kernel.bind(event).expect("a bind").expect("a task");
        world.mark().expect("the marker");
        let at = Clock::now(&*world.clock);
        let layout = Layout::new(world.root()).expect("the run's layout");
        let store = layout.data().join(RECORDS);
        let log = store.join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
        let main = fs::metadata(store.join(tod_store_sqlite::FILE_NAME)).unwrap();
        let file = OpenOptions::new().write(true).open(&log).unwrap();
        for (past, answer) in [(0, Ok(task)), (1, Err(Held::Usage))] {
            file.set_len(STORE_BUDGET - main.len() + past).unwrap();
            let opened = holder(world.root(), at, SEED, Box::new(|_, _, _| {}));
            let found = opened.map(|(_, task)| task);
            assert_eq!(found, answer, "{past} past the budget");
        }
        removed(case, world);
    }
}
