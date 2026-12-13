//! `ChildRunner` starts one child per accepted correlation id.
#![forbid(unsafe_code)]

mod child;
mod pump;
pub mod wire;

use std::collections::BTreeMap;
use std::mem;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{RunEnd, RunPoll, Runner, Submitted};
use tod_core::records::{CorrelationId, TaskId};
use tod_core::run::RunReply;

pub use child::Launch;
use pump::Run;

/// The check of an id, the start of its child and the record of the id are one critical section, so
/// overlapping submissions of one free id start one child. The acceptance history is the value's own memory.
pub struct ChildRunner {
    state: Mutex<State>,
}

struct State {
    launch: Launch,
    runs: BTreeMap<CorrelationId, Arc<Run>>,
}

impl ChildRunner {
    #[must_use]
    pub fn new(launch: Launch) -> Self {
        Self {
            state: Mutex::new(State {
                launch,
                runs: BTreeMap::new(),
            }),
        }
    }

    /// Later starts use `launch`; a live run keeps its child.
    pub fn set_launch(&self, launch: Launch) {
        self.lock().launch = launch;
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self, correlation: CorrelationId) -> Result<Arc<Run>, PortError> {
        self.lock()
            .runs
            .get(&correlation)
            .cloned()
            .ok_or_else(|| PortError::new(PortErrorKind::Refused, "no accepted run under this id"))
    }
}

impl std::fmt::Debug for ChildRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let runs = self.lock().runs.len();
        f.debug_struct("ChildRunner")
            .field("runs", &runs)
            .finish_non_exhaustive()
    }
}

impl Runner for ChildRunner {
    fn submit(&self, correlation: CorrelationId, _task: TaskId) -> Result<Submitted, PortError> {
        let mut state = self.lock();
        if state.runs.contains_key(&correlation) {
            return Ok(Submitted::Duplicate);
        }
        let run = Run::start(&state.launch)?;
        state.runs.insert(correlation, run);
        Ok(Submitted::New)
    }

    fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
        Ok(self.run(run)?.poll())
    }

    fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError> {
        self.run(run)?.answer(seq, &reply)
    }

    fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
        self.run(run)?.end(RunEnd::Stopped);
        Ok(())
    }
}

impl Drop for ChildRunner {
    fn drop(&mut self) {
        let runs = mem::take(&mut self.lock().runs);
        for run in runs.values() {
            run.end(RunEnd::Stopped);
        }
    }
}
