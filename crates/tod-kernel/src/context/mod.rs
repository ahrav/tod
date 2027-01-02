//! `begin_run` stores a run's checkpoint: the wake context and the probes of the task's jobs as lines of ids and
//! state names. The first committed checkpoint of a run stands, and a later call returns its id.

use tod_core::ports::record_store::Transaction;
use tod_core::ports::sandbox::Presence;
use tod_core::records::{
    CorrelationId, Cost, Key, Note, OperationState, RunId, TraceId, Wait, WaitState,
};
use tod_core::trace::{TraceContext, TraceError, TraceLabel, run_entry_id};
use tod_core::verbs::{CallKind, Lease, WakeContext, call_note_id};

use crate::entries::{Met, port_fault};
use crate::trace::{Written, kind_only};
use crate::{Kernel, KernelError};

impl Kernel {
    /// `begin_run` returns the same checkpoint id for every successful call with the same `run`, and the
    /// first committed checkpoint of the run stays its checkpoint. `jobs` holds each of the task's jobs with its
    /// probe. The lease read of `renew` comes first, in its order, and no fence guards the write. A call that
    /// finds no checkpoint returns the refusal of `wake_context`, `Denied(Read)` among them, as given, and
    /// otherwise stores the rendered lines in the task row's compartment with cost zero and no version. A port
    /// failure of that write keeps its kind alone, with an empty detail, and a failed key read is `Unavailable`.
    pub fn begin_run(
        &self,
        lease: &Lease,
        run: RunId,
        jobs: &[(CorrelationId, Presence)],
    ) -> Result<TraceId, KernelError> {
        self.run_begun(lease, run, jobs, &mut None)
    }

    /// `begin_run`, with `met` set where the blob store refused the checkpoint's bytes.
    pub(crate) fn run_begun(
        &self,
        lease: &Lease,
        run: RunId,
        jobs: &[(CorrelationId, Presence)],
        met: &mut Met,
    ) -> Result<TraceId, KernelError> {
        let (task, version) = self.running(lease)?;
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        if self
            .run_entry(id, &task, run, TraceLabel::Checkpoint)?
            .is_some()
        {
            self.admitted(lease, (task, version))?;
            return Ok(id);
        }
        let mut wake = self.wake_context(lease.task)?;
        let home = wake.task.compartment;
        let foreign = wake.operations.iter().any(|row| row.compartment != home)
            || wake.waits.iter().any(|row| row.compartment != home);
        if foreign {
            return Err(KernelError::WrongTask);
        }
        let zero = Cost::from_billionths(0);
        let placed = &wake.task;
        let context = TraceContext::new(placed.id, run, zero, placed.scope, placed.compartment);
        let refused = KernelError::Trace(TraceError::PromptTooLarge);
        let bytes = {
            let jobs = self.checkpoint_jobs(&wake, jobs)?;
            checkpoint(&mut wake, &jobs).ok_or(refused)?
        };
        drop(wake);
        let kind = TraceLabel::Checkpoint.kind();
        let stored = self.ports.blob_store.put(home, &bytes);
        let stored = stored.inspect_err(|error| *met = Some((port_fault(error.kind()), None)));
        let stored = stored.map_err(|error| kind_only(error.into()))?;
        let wrote = self.commit_entry(id, &context, kind, stored, &Transaction::new());
        if wrote.map_err(kind_only)? != Written::New
            && self
                .run_entry(id, &task, run, TraceLabel::Checkpoint)?
                .is_none()
        {
            return Err(KernelError::Contended);
        }
        Ok(id)
    }

    fn checkpoint_jobs(
        &self,
        wake: &WakeContext,
        jobs: &[(CorrelationId, Presence)],
    ) -> Result<Vec<(CorrelationId, Presence)>, KernelError> {
        let open = wake
            .waits
            .partition_point(|wait| wait.state == WaitState::Open);
        let open = &wake.waits[..open];
        let refused = |_| KernelError::Trace(TraceError::PromptTooLarge);
        let mut kept = Vec::new();
        for &(id, presence) in jobs {
            let keep = match open.binary_search_by_key(&id, |wait| wait.correlation_id) {
                Ok(at) => self.probed_wait_stands(&open[at])?,
                Err(_) => self.load::<Wait>(&Key::Wait(id))?.is_none(),
            };
            if keep {
                kept.try_reserve(1).map_err(refused)?;
                kept.push((id, presence));
            }
        }
        Ok(kept)
    }

    fn probed_wait_stands(&self, listed: &Wait) -> Result<bool, KernelError> {
        let key = Key::Wait(listed.correlation_id);
        let Some((wait, version)) = self.load::<Wait>(&key)? else {
            return Ok(false);
        };
        let note = call_note_id(CallKind::Tool, wait.correlation_id, wait.created_at);
        let Some(note_key) = note.map(Key::Note) else {
            return Ok(false);
        };
        let Some((note, note_version)) = self.load::<Note>(&note_key)? else {
            return Ok(false);
        };
        let rows = [(key, Some(version)), (note_key, Some(note_version))];
        Ok(wait == *listed && note.compartment == wait.compartment && self.unchanged(&rows)?)
    }
}

/// The checkpoint's lines, in order: operations stored `Unknown`, then `Dispatched`; jobs probed unknown, then
/// gone; operations `Intended`, `Failed` and `Confirmed`; jobs probed live; `Open` waits, then the others; the
/// pending events. Within each group, operations, waits and events appear in ascending id order and jobs keep
/// their input order. A line is a kind word, the id in lowercase hexadecimal at full width, the state's variant
/// name and a line feed. `checkpoint` sorts `wake.operations`, `wake.waits` and `wake.pending_events` in place
/// even when buffer reservation fails and `checkpoint` returns `None`.
fn checkpoint(wake: &mut WakeContext, jobs: &[(CorrelationId, Presence)]) -> Option<Vec<u8>> {
    wake.operations.sort_unstable_by_key(|row| row.id);
    wake.waits
        .sort_unstable_by_key(|wait| (wait.state != WaitState::Open, wait.correlation_id));
    wake.pending_events.sort_unstable();
    let mut len = 0_usize;
    lines(wake, jobs, &mut |kind, id, state| {
        len = len.saturating_add(kind.len() + 2 * id.len() + state.len() + 3);
    });
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len).ok()?;
    lines(wake, jobs, &mut |kind, id, state| {
        bytes.extend_from_slice(kind.as_bytes());
        bytes.push(b' ');
        for byte in id {
            bytes.push(HEX[usize::from(byte >> 4)]);
            bytes.push(HEX[usize::from(byte & 15)]);
        }
        bytes.push(b' ');
        bytes.extend_from_slice(state.as_bytes());
        bytes.push(b'\n');
    });
    Some(bytes)
}

const HEX: &[u8; 16] = b"0123456789abcdef";

type Line<'a> = dyn FnMut(&str, &[u8], &str) + 'a;

/// `checkpoint` uses the same line sequence to size and write the output buffer.
fn lines(wake: &WakeContext, jobs: &[(CorrelationId, Presence)], line: &mut Line<'_>) {
    let operations = |line: &mut Line<'_>, states: &[OperationState]| {
        for &state in states {
            for row in wake.operations.iter().filter(|row| row.state == state) {
                line("operation", row.id.as_bytes(), operation_state(state));
            }
        }
    };
    let probed = |line: &mut Line<'_>, probes: &[Presence]| {
        for &presence in probes {
            for (id, _) in jobs.iter().filter(|(_, probe)| *probe == presence) {
                line("job", &id.to_bytes(), presence_name(presence));
            }
        }
    };
    operations(line, &[OperationState::Unknown, OperationState::Dispatched]);
    probed(line, &[Presence::Unknown, Presence::Gone]);
    let settled = [
        OperationState::Intended,
        OperationState::Failed,
        OperationState::Confirmed,
    ];
    operations(line, &settled);
    probed(line, &[Presence::Live]);
    for wait in &wake.waits {
        let id = wait.correlation_id.to_bytes();
        line("wait", &id, wait_state(wait.state));
    }
    for id in &wake.pending_events {
        line("event", &id.to_bytes(), "Pending");
    }
}

const fn operation_state(state: OperationState) -> &'static str {
    match state {
        OperationState::Intended => "Intended",
        OperationState::Dispatched => "Dispatched",
        OperationState::Confirmed => "Confirmed",
        OperationState::Failed => "Failed",
        OperationState::Unknown => "Unknown",
    }
}

#[deny(
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants
)]
const fn presence_name(presence: Presence) -> &'static str {
    match presence {
        Presence::Unknown => "Unknown",
        Presence::Gone => "Gone",
        Presence::Live => "Live",
    }
}

const fn wait_state(state: WaitState) -> &'static str {
    match state {
        WaitState::Open => "Open",
        WaitState::Completed => "Completed",
        WaitState::TimedOut => "TimedOut",
        WaitState::Cancelled => "Cancelled",
    }
}
