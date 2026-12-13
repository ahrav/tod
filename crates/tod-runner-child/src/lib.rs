//! `ChildRunner` starts one child per accepted correlation id.
//!
//! ```
//! let _ = tod_runner_child::Launch::new("/bin/true");
//! ```
//!
//! Each end attempt allows up to 8,000 ms of launch grace and 2,000 ms to kill and reap the child.
//!
//! ```compile_fail
//! let _ = tod_runner_child::END_BOUND;
//! ```
//!
//! ```compile_fail
//! let _ = tod_runner_child::REAP_BOUND;
//! ```
//!
//! ```compile_fail
//! let _ = tod_runner_child::MAX_GRACE;
//! ```
#![forbid(unsafe_code)]

mod child;
mod pump;
mod reaper;
#[cfg(test)]
#[path = "../tests/support/roles.rs"]
mod roles;
pub mod wire;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Instant;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{RunEnd, RunPoll, Runner, Submitted};
use tod_core::records::{CorrelationId, TaskId};
use tod_core::run::RunReply;

pub use child::Launch;
use child::REAP_BOUND;
use pump::Run;
use reaper::Handed;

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
/// A port call that ends a run returns within 10,000 ms, a third of the core's lease term: the run's grace, at most
/// 8,000 ms, then 2,000 ms for the kill and the reap. A call beside another call's end returns with that end, by
/// its deadline. Where the killed child stands at the deadline, the call answers `Unavailable` and a thread of the
/// adapter waits for the child's exit, so the child is reaped with no further port call; a later call answers
/// `Unavailable` until that reap and reads the run's end behind it, with no new grace and no second kill. Where the
/// system refuses the kill or a status wait, the call answers `Unavailable` and the child stays with the run: a
/// later call waits no grace, sends the kill where none was sent and ends inside 2,000 ms. The first cause
/// stays for the poll after a later reap; a failed start and the drop end their children as far as the system lets
/// them.
pub struct ChildRunner {
    starts: Mutex<Starts>,
    runs: Mutex<BTreeMap<CorrelationId, Arc<Run>>>,
}

/// Each start reads the launch and the sender stored when the reaper thread first starts.
struct Starts {
    launch: Launch,
    reaper: Option<mpsc::Sender<Handed>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ChildRunner {
    #[must_use]
    pub fn new(launch: Launch) -> Self {
        Self {
            starts: Mutex::new(Starts {
                launch,
                reaper: None,
            }),
            runs: Mutex::new(BTreeMap::new()),
        }
    }

    /// Later starts use `launch`; a live run keeps its child.
    pub fn set_launch(&self, launch: Launch) {
        lock(&self.starts).launch = launch;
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
        let mut starts = lock(&self.starts);
        if lock(&self.runs).contains_key(&correlation) {
            return Ok(Submitted::Duplicate);
        }
        let reaper = match &starts.reaper {
            Some(reaper) => reaper.clone(),
            None => starts.reaper.insert(reaper::start()?).clone(),
        };
        let run = Run::start(&starts.launch, reaper)?;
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

impl Drop for ChildRunner {
    fn drop(&mut self) {
        let runs = self.runs.get_mut().unwrap_or_else(PoisonError::into_inner);
        let start = Instant::now();
        let pending: Vec<&Arc<Run>> = runs
            .values()
            .filter(|run| run.close(RunEnd::Stopped))
            .collect();
        thread::scope(|scope| {
            for run in pending {
                let grace_end = start + run.grace();
                let spawned = thread::Builder::new()
                    .name("tod-runner-child-drop".into())
                    .spawn_scoped(scope, move || end_by(run, grace_end));
                if spawned.is_err() {
                    end_by(run, grace_end);
                }
            }
        });
    }
}

fn end_by(run: &Arc<Run>, grace_end: Instant) {
    let now = Instant::now();
    let _ = run.finish(
        grace_end.saturating_duration_since(now),
        (grace_end + REAP_BOUND).saturating_duration_since(now.max(grace_end)),
    );
    run.abandon();
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::runner::{RunEnd, RunPoll, Runner, Submitted};
    use tod_core::records::{CorrelationId, TaskId, Timestamp};

    use super::{ChildRunner, Launch, reaper, roles};

    fn run_id(draw: u128) -> CorrelationId {
        CorrelationId::mint(Timestamp::from_millis(9), draw).expect("a time inside the id range")
    }

    fn task() -> TaskId {
        TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range")
    }

    /// While `call` runs, each start of a reaper thread on the calling thread fails.
    fn refusing<T>(call: impl FnOnce() -> T) -> T {
        reaper::REFUSED.with(|refused| refused.set(true));
        let result = call();
        reaper::REFUSED.with(|refused| refused.set(false));
        result
    }

    fn reaper_refused<T: std::fmt::Debug>(
        result: &Result<T, tod_core::port_error::PortError>,
    ) -> bool {
        matches!(result, Err(error) if error.kind() == PortErrorKind::Unavailable
            && error.detail().starts_with("the reaper thread failed to start (os error "))
    }

    #[test]
    fn a_hand_over_reaches_the_reaper_that_submit_started() {
        let runner = ChildRunner::new(roles::lingering(Duration::ZERO));
        let id = run_id(1);
        assert_eq!(runner.submit(id, task()), Ok(Submitted::New));
        let run = runner.run(id).expect("the accepted run");
        let pid = run.pid().expect("the run holds its child");
        let ended = roles::guarded("the attempt", move || {
            refusing(|| {
                run.close(RunEnd::Stopped);
                run.finish(run.grace(), Duration::ZERO)
            })
        });
        assert!(
            matches!(&ended, Err(error) if error.kind() == PortErrorKind::Unavailable
                && error.detail()
                    == "the killed child outlasted the end bound; the adapter finishes its reap"),
            "a hand-over starts no thread, so a refused thread start leaves it whole: {ended:?}"
        );
        roles::await_gone(
            pid,
            "the reaper collects the killed child with no further port call",
        );
        let mut polls = 0;
        let end = loop {
            match runner.poll(id) {
                Ok(poll) => break poll,
                Err(error) => assert_eq!(
                    Err(error),
                    ended,
                    "a poll before the reaper marks the run reads the hand-over"
                ),
            }
            polls += 1;
            assert!(polls < roles::BOUND, "the reaper marks the run reaped");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(
            end,
            RunPoll::Ended(RunEnd::Stopped),
            "a poll behind the reap reads the run's end"
        );
    }

    #[test]
    fn a_reaper_that_cannot_start_refuses_the_submit_and_starts_no_child() {
        let runner = ChildRunner::new(Launch::new("/nonexistent/tod-runner-child-program"));
        let id = run_id(1);
        let refused = refusing(|| runner.submit(id, task()));
        assert!(
            reaper_refused(&refused),
            "the reaper's refused start answers ahead of the start of a program that names no file: {refused:?}"
        );
        runner.set_launch(roles::lingering(Duration::ZERO));
        let refused = refusing(|| runner.submit(id, task()));
        assert!(
            reaper_refused(&refused),
            "a launch that would start answers the reaper's refusal: {refused:?}"
        );
        assert!(
            matches!(runner.poll(id), Err(error) if error.kind() == PortErrorKind::Refused),
            "the refused submit leaves the id free"
        );
        assert!(
            format!("{runner:?}").contains("runs: 0"),
            "the refused submits record no run"
        );
        assert_eq!(
            runner.submit(id, task()),
            Ok(Submitted::New),
            "with the reaper's start free, the id is new"
        );
        let pid = runner
            .run(id)
            .expect("the accepted run")
            .pid()
            .expect("the run holds its child");
        assert_eq!(runner.stop(id), Ok(()), "stop on the live run is Ok");
        assert!(roles::gone(pid), "the stop reaps the child");
    }

    #[test]
    fn the_drop_kills_each_run_at_its_own_grace_end() {
        let runner = ChildRunner::new(roles::lingering(Duration::from_millis(200)));
        let (second, first) = (run_id(1), run_id(2));
        assert_eq!(runner.submit(second, task()), Ok(Submitted::New));
        let second_run = runner.run(second).expect("the accepted run");
        let watched = second_run.pid().expect("the run holds its child");
        runner.set_launch(roles::watching(watched, Duration::ZERO));
        assert_eq!(runner.submit(first, task()), Ok(Submitted::New));
        let first_run = runner.run(first).expect("the accepted run");
        let watcher = first_run.pid().expect("the run holds its child");
        first_run.preset(0, 1);
        roles::guarded("the drop", move || drop(runner));
        let first_attempt = *first_run
            .trace()
            .last()
            .expect("the drop ends the first run");
        let second_attempt = *second_run
            .trace()
            .last()
            .expect("the drop ends the second run");
        let killed = second_attempt
            .killed
            .expect("the drop kills the second run's child");
        assert!(
            killed >= second_attempt.grace_end,
            "the second run's kill waits out its own grace: {second_attempt:?}"
        );
        let first_end = first_attempt.ended.expect("the first run's attempt ends");
        assert!(
            killed < first_end,
            "the second run's kill comes while the first run's attempt, whose kill counts as sent, waits for its watcher to see the second child gone: {first_attempt:?} against {second_attempt:?}"
        );
        roles::await_gone(watched, "the drop reaps the second run's child");
        roles::await_gone(watcher, "the first run's child is reaped behind its exit");
    }
}
