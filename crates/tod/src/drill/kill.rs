use std::ffi::OsString;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

use tod_core::ports::clock::{Clock, InMemoryClock};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::InMemoryIntake;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    DestinationId, EffectKind, Operation, OperationState, TaskId, Timestamp, WorkerId,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS};
use tod_destination_file::{Accepted, Call, HookedDestination};
use tod_kernel::{Kernel, KernelError};
use tod_store_sqlite::HostClock;

use super::Recovery;
use super::verdict::{Facts, Judge};
use super::world::{DESTINATION, Missed, TAKE, World, arrival, draw};
use crate::serve::layout::{Layout, SINK};
use crate::serve::setup;
use crate::serve::wire::Fixed;
use crate::stores;

pub use crate::cli::HOLDER;
pub const MARKER: &str = "drill";
pub const REPORT: &str = "accepted\n";
pub const RETURNED: &str = "returned\n";
const UNBLOCKED: i32 = 3;
const KINDS: [&str; 2] = ["drill-kill", "drill-lost"];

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub reported: bool,
    pub signal: Option<i32>,
    pub killed: Option<Operation>,
    pub lease_held: bool,
    pub successor: Vec<Call>,
    pub lost: Vec<Call>,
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
    (recovery, holder, seed): (Recovery, &Path, u64),
    facts: &mut Facts,
    seen: &mut Seen,
) -> Result<(), Missed> {
    world.observe(judge)?;
    world.append(&arrival("trigger")?)?;
    world.observe(judge)?;
    let took = world.kernel.intake(&setup::source(), TAKE)?;
    world.observe(judge)?;
    let event = took.stored.first().copied().ok_or(Missed)?;
    let task = world.kernel.bind(event)?.ok_or(Missed)?;
    world.observe(judge)?;
    world.mark()?;
    let at = Clock::now(&*world.clock);
    (seen.reported, seen.signal) = killed(holder, world.root(), at, seed);
    world.observe(judge)?;
    let last = judge.last().ok_or(Missed)?;
    seen.killed = last.operations().next().cloned();
    let expiry = last.task(task).and_then(|held| held.lease_expires_at);
    let Some(operation) = seen
        .killed
        .clone()
        .filter(|_| last.operations().count() == 1)
    else {
        return Ok(());
    };
    let writes = last.destinations().values().flat_map(|log| &log.writes);
    let line = writes
        .filter(|write| write.operation == operation.id)
        .count()
        == 1;
    let unanswered = operation.state == OperationState::Dispatched && operation.receipt.is_none();
    facts.unseen = !(seen.reported && seen.signal == Some(9) && unanswered && line);
    world.held.push(operation.id);
    if recovery == Recovery::Left {
        return Ok(());
    }
    let expiry = expiry.ok_or(Missed)?.as_millis();
    world
        .clock
        .set(Timestamp::from_millis(at.as_millis() + schedule.held_ms));
    seen.lease_held = world.kernel.claim(task) == Err(KernelError::LeaseHeld);
    facts.missed |= !seen.lease_held;
    world.observe(judge)?;
    world
        .clock
        .set(Timestamp::from_millis(expiry + schedule.past_ms));
    let from = world.hook.calls().len();
    let lease = world.kernel.claim(task)?;
    world.observe(judge)?;
    let confirmed = world.kernel.dispatch(&lease, operation.id)?;
    facts.missed |= confirmed != OperationState::Confirmed;
    world.observe(judge)?;
    seen.successor = world.hook.calls().split_off(from);
    let looked = seen
        .successor
        .iter()
        .any(|call| matches!(call, Call::Lookup(_)));
    let sent = seen
        .successor
        .iter()
        .any(|call| matches!(call, Call::Deliver(_)));
    facts.missed |= !looked || sent;
    lost(world, judge, &lease, facts, seen)
}

fn lost(
    world: &mut World,
    judge: &mut Judge,
    lease: &tod_core::verbs::Lease,
    facts: &mut Facts,
    seen: &mut Seen,
) -> Result<(), Missed> {
    let id = world.kernel.request_effect(lease, request(KINDS[1])?)?;
    world.observe(judge)?;
    let from = world.hook.calls().len();
    world.hook.arm();
    facts.missed |= world.kernel.dispatch(lease, id)? != OperationState::Unknown;
    world.observe(judge)?;
    facts.missed |= world.kernel.dispatch(lease, id) != Err(KernelError::OutcomeUnknown);
    world.observe(judge)?;
    facts.missed |= world.kernel.reconcile(id)? != OperationState::Confirmed;
    world.observe(judge)?;
    seen.lost = world.hook.calls().split_off(from);
    facts.missed |= seen.lost != [Call::Deliver(id), Call::Synced(id), Call::Lookup(id)];
    Ok(())
}

fn killed(holder: &Path, dir: &Path, at: Timestamp, seed: u64) -> (bool, Option<i32>) {
    let words: [OsString; 4] = [
        HOLDER.into(),
        dir.into(),
        at.as_millis().to_string().into(),
        seed.to_string().into(),
    ];
    let mut command = Command::new(holder);
    let command = command
        .args(words)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let Ok(mut child) = command.stderr(Stdio::null()).spawn() else {
        return (false, None);
    };
    let mut line = String::new();
    let read = child
        .stdout
        .take()
        .map(|out| BufReader::new(out).read_line(&mut line));
    let reported = matches!(read, Some(Ok(_))) && line == REPORT;
    let _ = child.kill();
    let signal = child.wait().ok().and_then(|status| status.signal());
    (reported, signal)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Usage,
    Failed,
}

pub fn hold(dir: &Path, at: Timestamp, seed: u64) -> Result<(), Held> {
    let marked = fs::symlink_metadata(dir.join(MARKER)).is_ok_and(|found| found.is_file());
    if !marked {
        return Err(Held::Usage);
    }
    let layout = Layout::new(dir).map_err(|_| Held::Failed)?;
    let clock: HostClock = Arc::new(move || at);
    let opened = stores::open_on(layout.data(), clock).map_err(|_| Held::Failed)?;
    let blocks: Accepted = Box::new(|_, _, _| block());
    let sink = HookedDestination::open(&layout.data().join(SINK), blocks);
    let sink = sink.map_err(|_| Held::Failed)?;
    let entropy = Arc::new(InMemoryEntropy::new(seed));
    let worker = WorkerId::mint(at, entropy.next_u128()).ok_or(Held::Failed)?;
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
    let kernel = Kernel::new(ports, worker);
    let lease = kernel.claim(task).map_err(|_| Held::Failed)?;
    let effect = request(KINDS[0]).map_err(|_| Held::Failed)?;
    let id = kernel
        .request_effect(&lease, effect)
        .map_err(|_| Held::Failed)?;
    kernel.dispatch(&lease, id).map_err(|_| Held::Failed)?;
    let mut out = io::stdout();
    let returned = out
        .write_all(RETURNED.as_bytes())
        .and_then(|()| out.flush());
    returned.map_err(|_| Held::Failed)
}

fn one_task(records: &dyn RecordStore) -> Result<TaskId, Held> {
    let rows = records.scan(RecordKind::Task).map_err(|_| Held::Failed)?;
    match rows.iter().map(|row| row.record()).collect::<Vec<_>>()[..] {
        [Record::Task(task)] => Ok(task.id),
        _ => Err(Held::Failed),
    }
}

fn block() -> ! {
    let mut out = io::stdout();
    if out
        .write_all(REPORT.as_bytes())
        .and_then(|()| out.flush())
        .is_ok()
    {
        let _ = io::stdin().read_to_end(&mut Vec::new());
    }
    std::process::exit(UNBLOCKED)
}
