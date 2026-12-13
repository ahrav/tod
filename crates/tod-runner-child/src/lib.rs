//! `ChildRunner` starts one child per accepted correlation id.
#![forbid(unsafe_code)]

mod child;
mod pump;
pub mod wire;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{RunEnd, RunPoll, Runner, Submitted};
use tod_core::records::{CorrelationId, TaskId};
use tod_core::run::RunReply;

pub use child::Launch;
use pump::Run;

/// `submit` holds the launch's lock from the check of the id through the record of its run, so overlapping
/// submissions of one free id start one child; `poll`, `answer` and `stop` take the lock of the runs alone. Each
/// `ChildRunner` keeps its accepted correlation ids until it drops, through `stop` and every end.
///
/// The host process must ignore `SIGPIPE`, as the Rust runtime sets before `main`: a write to a child that closed
/// its input then returns an error, and a host with the default action of `SIGPIPE` ends itself at that write.
/// The host must also leave the collection of the adapter's children to the adapter for their whole lives: it
/// keeps the default action of `SIGCHLD`, with no `SA_NOCLDWAIT`, and runs no other waiter on them, since the end
/// sequence signals a child by its process id.
///
/// A poll that observes an end answers `Unavailable` while the system refuses to end the run's child, and the
/// first cause stays for the poll after a later reap; a failed start and the drop end their children as far as the
/// system lets them.
pub struct ChildRunner {
    launch: Mutex<Launch>,
    runs: Mutex<BTreeMap<CorrelationId, Arc<Run>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ChildRunner {
    #[must_use]
    pub fn new(launch: Launch) -> Self {
        Self {
            launch: Mutex::new(launch),
            runs: Mutex::new(BTreeMap::new()),
        }
    }

    /// Later starts use `launch`; a live run keeps its child.
    pub fn set_launch(&self, launch: Launch) {
        *lock(&self.launch) = launch;
    }

    fn run(&self, correlation: CorrelationId) -> Result<Arc<Run>, PortError> {
        lock(&self.runs)
            .get(&correlation)
            .cloned()
            .ok_or_else(|| PortError::new(PortErrorKind::Refused, "no accepted run under this id"))
    }
}

impl std::fmt::Debug for ChildRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let runs = lock(&self.runs).len();
        f.debug_struct("ChildRunner")
            .field("runs", &runs)
            .finish_non_exhaustive()
    }
}

impl Runner for ChildRunner {
    fn submit(&self, correlation: CorrelationId, _task: TaskId) -> Result<Submitted, PortError> {
        let launch = lock(&self.launch);
        if lock(&self.runs).contains_key(&correlation) {
            return Ok(Submitted::Duplicate);
        }
        let run = Run::start(&launch)?;
        lock(&self.runs).insert(correlation, run);
        Ok(Submitted::New)
    }

    fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
        self.run(run)?.poll()
    }

    fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError> {
        self.run(run)?.answer(seq, &reply)
    }

    fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
        self.run(run)?.end(RunEnd::Stopped)
    }
}

/// Drop closes all runs, then reaps in deadline order so a longer grace cannot delay a shorter one.
impl Drop for ChildRunner {
    fn drop(&mut self) {
        let runs = self.runs.get_mut().unwrap_or_else(PoisonError::into_inner);
        let start = Instant::now();
        let mut pending = Vec::new();
        for run in runs.values() {
            if run.close(RunEnd::Stopped) {
                pending.push((start.elapsed().saturating_add(run.grace()), run));
            }
        }
        pending.sort_unstable_by_key(|&(deadline, _)| deadline);
        for (deadline, run) in pending {
            let _ = run.finish(deadline.saturating_sub(start.elapsed()));
        }
    }
}
