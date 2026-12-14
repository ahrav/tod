//! `begin_run` stores a run's checkpoint: the wake context and the probes of the task's jobs as lines of ids and
//! state names. The first committed checkpoint of a run stands, and a later call returns its id.

use tod_core::ports::sandbox::Presence;
use tod_core::records::{
    CorrelationId, Cost, Key, OperationState, RunId, TraceId, Wait, WaitState,
};
use tod_core::trace::{TraceContext, TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, WakeContext};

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
        let (task, _) = self.running(lease)?;
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        if self.run_entry(id, &task, run, TraceLabel::Checkpoint)? {
            return Ok(id);
        }
        let wake = self.wake_context(lease.task)?;
        let zero = Cost::from_billionths(0);
        let placed = &wake.task;
        let context = TraceContext::new(placed.id, run, zero, placed.scope, placed.compartment);
        let jobs = self.checkpoint_jobs(&wake, jobs)?;
        let bytes = checkpoint(&wake, &jobs).into_bytes();
        let kind = TraceLabel::Checkpoint.kind();
        let wrote = self.write_entry_at(id, &context, kind, &bytes, &[]);
        if wrote.map_err(kind_only)? != Written::New
            && !self.run_entry(id, &task, run, TraceLabel::Checkpoint)?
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
        let open = &wake.waits[..wake
            .waits
            .partition_point(|wait| wait.state == WaitState::Open)];
        let mut visible = Vec::with_capacity(jobs.len());
        for &(id, presence) in jobs {
            let keep = match open.binary_search_by_key(&id, |wait| wait.correlation_id) {
                Ok(index) => self.tool_note(&open[index])?.is_some(),
                Err(_) => self.load::<Wait>(&Key::Wait(id))?.is_none(),
            };
            if keep {
                visible.push((id, presence));
            }
        }
        Ok(visible)
    }
}

/// The checkpoint's lines, in order: operations stored `Unknown`, then `Dispatched`; jobs probed unknown, then
/// gone; operations `Intended`, `Failed` and `Confirmed`; jobs probed live; `Open` waits, then the others; the
/// pending events. Within each group, operations, waits and events appear in ascending id order and jobs keep
/// their input order. A line is a kind word, the id in lowercase hexadecimal at full width, the state's variant
/// name and a line feed.
fn checkpoint(wake: &WakeContext, jobs: &[(CorrelationId, Presence)]) -> String {
    let mut text = String::new();
    let operations = |text: &mut String, states: &[OperationState]| {
        for &state in states {
            for row in wake.operations.iter().filter(|row| row.state == state) {
                line(
                    text,
                    "operation",
                    &hex(row.id.as_bytes()),
                    operation_state(state),
                );
            }
        }
    };
    let probed = |text: &mut String, probes: &[Presence]| {
        for &presence in probes {
            for (id, _) in jobs.iter().filter(|(_, probe)| *probe == presence) {
                line(text, "job", &id.to_string(), presence_name(presence));
            }
        }
    };
    operations(
        &mut text,
        &[OperationState::Unknown, OperationState::Dispatched],
    );
    probed(&mut text, &[Presence::Unknown, Presence::Gone]);
    let settled = [
        OperationState::Intended,
        OperationState::Failed,
        OperationState::Confirmed,
    ];
    operations(&mut text, &settled);
    probed(&mut text, &[Presence::Live]);
    for wait in &wake.waits {
        line(
            &mut text,
            "wait",
            &wait.correlation_id.to_string(),
            wait_state(wait.state),
        );
    }
    for id in &wake.pending_events {
        line(&mut text, "event", &id.to_string(), "Pending");
    }
    text
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn line(text: &mut String, kind: &str, id: &str, state: &str) {
    for word in [kind, " ", id, " ", state, "\n"] {
        text.push_str(word);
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
