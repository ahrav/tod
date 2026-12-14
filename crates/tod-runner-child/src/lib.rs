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
#![deny(unsafe_code)]

mod child;
mod pump;
mod reaper;
#[cfg(test)]
#[path = "../tests/support/roles.rs"]
mod roles;
#[cfg(test)]
#[path = "../tests/support/silence.rs"]
mod silence;
#[allow(unsafe_code)]
mod status;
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
#[cfg(not(test))]
use pump::Run;
use reaper::Handed;
#[cfg(test)]
use tests::ObservedRun as Run;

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
    runs: Mutex<BTreeMap<CorrelationId, (TaskId, Arc<Run>)>>,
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

    fn run(&self, correlation: CorrelationId, task: TaskId) -> Result<Arc<Run>, PortError> {
        lock(&self.runs)
            .get(&correlation)
            .filter(|(owner, _)| *owner == task)
            .map(|(_, run)| Arc::clone(run))
            .ok_or_else(|| {
                PortError::new(PortErrorKind::Refused, "no run of this task under this id")
            })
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
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        let mut starts = lock(&self.starts);
        if lock(&self.runs).contains_key(&correlation) {
            return self.run(correlation, task).map(|_| Submitted::Duplicate);
        }
        let reaper = match &starts.reaper {
            Some(reaper) => reaper.clone(),
            None => starts.reaper.insert(reaper::start()?).clone(),
        };
        let run = Run::start(&starts.launch, reaper)?;
        lock(&self.runs).insert(correlation, (task, run));
        Ok(Submitted::New)
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        self.run(run, task)?.poll()
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        self.run(run, task)?.answer(seq, &reply)
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        self.run(run, task)?.end(RunEnd::Stopped)
    }
}

impl Drop for ChildRunner {
    fn drop(&mut self) {
        let runs = self.runs.get_mut().unwrap_or_else(PoisonError::into_inner);
        let start = Instant::now();
        let pending: Vec<&Arc<Run>> = runs
            .values()
            .map(|(_, run)| run)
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
    use std::io::{PipeReader, Read};
    use std::os::unix::process::ExitStatusExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::runner::{RunEnd, RunPoll, Runner, Submitted};
    use tod_core::records::{CorrelationId, TaskId, Timestamp};
    use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply};

    use super::Run;
    use super::pump::{Run as Pump, Traced};
    use super::{ChildRunner, Launch, child, reaper, roles, silence};

    const PACE: Duration = Duration::from_millis(1);
    const GRACE: Duration = Duration::from_millis(200);
    const REFUSED_END: &str = "the child could not be ended (os error 1)";

    pub(super) struct ObservedRun {
        inner: Arc<Pump>,
        polls: AtomicUsize,
    }

    impl ObservedRun {
        pub(super) fn start(
            launch: &Launch,
            reaper: mpsc::Sender<reaper::Handed>,
        ) -> Result<Arc<Self>, PortError> {
            Ok(Arc::new(Self {
                inner: Pump::start(launch, reaper)?,
                polls: AtomicUsize::new(0),
            }))
        }

        pub(super) fn poll(&self) -> Result<RunPoll, PortError> {
            self.polls.fetch_add(1, Ordering::Relaxed);
            self.inner.poll()
        }
    }

    impl std::ops::Deref for ObservedRun {
        type Target = Arc<Pump>;

        fn deref(&self) -> &Self::Target {
            &self.inner
        }
    }

    fn run_id(draw: u128) -> CorrelationId {
        CorrelationId::mint(Timestamp::from_millis(9), draw).expect("a time inside the id range")
    }

    fn task() -> TaskId {
        TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range")
    }

    /// The refusal checks vary one `TaskId` component at a time to catch a runner that matches on time or draw
    /// alone.
    fn others() -> [TaskId; 2] {
        [(5, 2), (6, 1)].map(|(millis, draw)| {
            TaskId::mint(Timestamp::from_millis(millis), draw).expect("a time inside the id range")
        })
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

    fn starts() -> u32 {
        child::STARTS.with(std::cell::Cell::get)
    }

    fn unavailable<T: std::fmt::Debug>(result: &Result<T, PortError>, detail: &str) -> bool {
        matches!(result, Err(error) if error.kind() == PortErrorKind::Unavailable
            && error.detail() == detail)
    }

    fn standing(pid: u32) -> bool {
        !roles::gone(pid) && !roles::exited(pid)
    }

    #[track_caller]
    fn begun(run: &Run, what: &str) -> Traced {
        for _ in 0..roles::BOUND {
            if let Some(attempt) = run.trace().first() {
                return *attempt;
            }
            thread::sleep(PACE);
        }
        panic!("{what}: no attempt begins in {} paces", roles::BOUND);
    }

    fn call<T: Send + 'static>(
        runner: &Arc<ChildRunner>,
        what: &str,
        call: impl FnOnce(&ChildRunner) -> T + Send + 'static,
    ) -> T {
        let runner = Arc::clone(runner);
        roles::guarded(what, move || call(&runner))
    }

    fn with_starts<T: Send + 'static>(
        runner: &Arc<ChildRunner>,
        what: &str,
        made: impl FnOnce(&ChildRunner) -> T + Send + 'static,
    ) -> (T, u32) {
        call(runner, what, move |runner| {
            let before = starts();
            let made = made(runner);
            (made, starts() - before)
        })
    }

    fn asking_run(runner: &Arc<ChildRunner>, id: CorrelationId) -> (Arc<Run>, u32, PipeReader) {
        let (witness, writer) = std::io::pipe().expect("a witness pipe");
        runner.set_launch(roles::asking(&writer, GRACE));
        let submitted = call(runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let mut polls = 0;
        let asked = loop {
            match call(runner, "a poll", move |runner| runner.poll(id, task())) {
                Ok(RunPoll::Idle) => thread::sleep(PACE),
                polled => break polled,
            }
            polls += 1;
            assert!(polls < roles::BOUND, "the child's request arrives");
        };
        assert_eq!(
            asked,
            Ok(RunPoll::Asked {
                seq: 1,
                request: roles::request(),
            }),
            "the child's request is handed over"
        );
        let run = runner.run(id, task()).expect("the accepted run");
        let pid = run.pid().expect("the run holds its child");
        (run, pid, witness)
    }

    #[track_caller]
    fn asked_again(mut witness: PipeReader) {
        let asked = roles::guarded("the witness read", move || {
            let mut asked = [0; roles::ASKED.len()];
            witness.read_exact(&mut asked).map(|()| asked)
        });
        assert_eq!(
            asked.expect("the witness pipe reads").as_slice(),
            roles::ASKED,
            "the child read its input's end and went on to its second request"
        );
    }

    #[test]
    fn a_hand_over_reaches_the_reaper_that_submit_started() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let id = run_id(1);
        let submitted = call(&runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let run = runner.run(id, task()).expect("the accepted run");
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
            match call(&runner, "a poll", move |runner| runner.poll(id, task())) {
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
        let runner = Arc::new(ChildRunner::new(Launch::new(
            "/nonexistent/tod-runner-child-program",
        )));
        let id = run_id(1);
        let refused_submit = |what: &str| {
            call(&runner, what, move |runner| {
                let before = starts();
                let refused = refusing(|| runner.submit(id, task()));
                (refused, starts() - before)
            })
        };
        let (refused, started) =
            refused_submit("the refused submit of a program that names no file");
        assert!(
            reaper_refused(&refused),
            "the reaper's refused start answers ahead of the start of a program that names no file: {refused:?}"
        );
        assert_eq!(
            started, 0,
            "the refused submit attempts no start of the program that names no file"
        );
        runner.set_launch(roles::lingering(Duration::ZERO));
        let (refused, started) = refused_submit("the refused submit of a launch that would start");
        assert!(
            reaper_refused(&refused),
            "a launch that would start answers the reaper's refusal: {refused:?}"
        );
        assert_eq!(
            started, 0,
            "the refused submit attempts no start of the launch that would start, so no child of it stands"
        );
        let polled = call(&runner, "the poll of the free id", move |runner| {
            runner.poll(id, task())
        });
        assert!(
            matches!(polled, Err(error) if error.kind() == PortErrorKind::Refused),
            "the refused submit leaves the id free"
        );
        assert!(
            format!("{runner:?}").contains("runs: 0"),
            "the refused submits record no run"
        );
        let (submitted, started) = call(&runner, "the accepted submit", move |runner| {
            let before = starts();
            let submitted = runner.submit(id, task());
            (submitted, starts() - before)
        });
        assert_eq!(
            submitted,
            Ok(Submitted::New),
            "with the reaper's start free, the id is new"
        );
        assert_eq!(
            started, 1,
            "the accepted submit makes the one start of the case"
        );
        let pid = runner
            .run(id, task())
            .expect("the accepted run")
            .pid()
            .expect("the run holds its child");
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert_eq!(stopped, Ok(()), "stop on the live run is Ok");
        assert!(roles::gone(pid), "the stop reaps the child");
    }

    #[test]
    fn the_drop_kills_each_run_at_its_own_grace_end() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(GRACE)));
        let (second, first) = (run_id(1), run_id(2));
        let submitted = call(&runner, "the second run's submit", move |runner| {
            runner.submit(second, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let second_run = runner.run(second, task()).expect("the accepted run");
        let watched = second_run.pid().expect("the run holds its child");
        runner.set_launch(roles::watching(watched, Duration::ZERO));
        let submitted = call(&runner, "the first run's submit", move |runner| {
            runner.submit(first, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let first_run = runner.run(first, task()).expect("the accepted run");
        let watcher = first_run.pid().expect("the run holds its child");
        first_run.preset(0, 1);
        assert_eq!(
            Arc::strong_count(&runner),
            1,
            "the case holds the adapter's one reference, so the drop thread's drop of it is the adapter's drop"
        );
        let entry = Instant::now();
        child::set_clock(watched, Some(entry));
        let (done, dropped) = mpsc::channel();
        thread::spawn(move || {
            drop(runner);
            let _ = done.send(());
        });
        begun(&second_run, "the drop ends the second run");
        begun(
            &first_run,
            "the first run's attempt begins while the second run's attempt, whose clock stands at the drop's entry, waits out its grace",
        );
        child::set_clock(watched, None);
        dropped
            .recv_timeout(roles::HANG_GUARD)
            .expect("the drop returns inside the hang guard");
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
            second_attempt.grace_end >= entry + GRACE,
            "the second run's grace ends no sooner than its launch's {GRACE:?} behind the drop's entry: {second_attempt:?}"
        );
        assert!(
            killed >= second_attempt.grace_end,
            "the second run's kill waits out its own grace: {second_attempt:?}"
        );
        assert!(
            first_attempt.begun < killed,
            "the first run's attempt begins ahead of the second run's kill, so the drop ends its runs side by side: {first_attempt:?} against {second_attempt:?}"
        );
        let first_end = first_attempt.ended.expect("the first run's attempt ends");
        assert!(
            killed < first_end,
            "the second run's kill comes while the first run's attempt, whose kill counts as sent, waits for its watcher to see the second child gone: {first_attempt:?} against {second_attempt:?}"
        );
        roles::await_gone(watched, "the drop reaps the second run's child");
        roles::await_gone(watcher, "the first run's child is reaped behind its exit");
    }

    #[test]
    fn the_unit_cases_write_nothing_on_standard_output() {
        silence::check("tests::the_unit_cases_write_nothing_on_standard_output");
    }

    #[test]
    fn a_repeated_submit_attempts_no_start() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let id = run_id(1);
        let submit =
            |what: &str| with_starts(&runner, what, move |runner| runner.submit(id, task()));
        assert_eq!(
            submit("the first submit"),
            (Ok(Submitted::New), 1),
            "the first submit makes one start"
        );
        for _ in 0..2 {
            assert_eq!(
                submit("a repeated submit"),
                (Ok(Submitted::Duplicate), 0),
                "a repeated submit of a live run attempts no start"
            );
        }
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert_eq!(stopped, Ok(()), "stop on the live run is Ok");
        assert_eq!(
            submit("a repeated submit"),
            (Ok(Submitted::Duplicate), 0),
            "a repeated submit of an ended run attempts no start"
        );
    }

    #[test]
    fn a_run_of_the_silence_check_that_stalls_is_killed_and_collected() {
        let mut stalled = roles::player(true);
        let ended = roles::guarded("the bounded run", move || {
            silence::bounded(&mut stalled, 20)
        });
        let killed = ended.expect_err("a run that stands behind 20 paces is no finished run");
        assert_eq!(
            killed.status.signal(),
            Some(9),
            "the driver kills the stalled run and collects its status"
        );
        let mut finished = roles::player(false);
        let ended = roles::guarded("the bounded run", move || {
            silence::bounded(&mut finished, silence::LIFE)
        });
        let ended = ended.expect("a run that ends inside its paces is a finished run");
        assert!(
            ended.status.success() && !ended.stdout.is_empty(),
            "the driver returns the finished run's status and its drained output: {ended:?}"
        );
    }

    #[test]
    fn a_refused_kill_leaves_the_child_with_its_run_until_a_later_call_ends_it() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(GRACE)));
        let id = run_id(1);
        let (run, pid, witness) = asking_run(&runner, id);
        child::refuse_kill(pid, true);
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert!(
            unavailable(&stopped, REFUSED_END),
            "stop answers Unavailable with the system's error number where the kill is refused: {stopped:?}"
        );
        let first = begun(&run, "the stop makes an attempt");
        assert_eq!(
            (first.grace_end - first.begun, first.killed),
            (GRACE, None),
            "the first attempt waits out the grace, and its refused kill counts as unsent"
        );
        asked_again(witness);
        assert!(
            standing(pid),
            "the child whose kill the system refuses runs on with its run"
        );
        for _ in 0..3 {
            let polled = call(&runner, "a poll", move |runner| runner.poll(id, task()));
            assert!(
                unavailable(&polled, REFUSED_END),
                "a poll while the kill is refused answers Unavailable and hands over no request of the stopped run: {polled:?}"
            );
        }
        let answered = call(&runner, "an answer", move |runner| {
            runner.answer(id, task(), 1, RunReply::Stepped)
        });
        assert!(
            matches!(&answered, Err(error) if error.kind() == PortErrorKind::Refused
                && error.detail() == format!("the run has ended; {REFUSED_END}")),
            "an answer while the kill is refused is Refused with the failed end in its detail: {answered:?}"
        );
        let trace = run.trace();
        assert_eq!(
            trace.len(),
            5,
            "each call while the kill is refused makes one attempt: {trace:?}"
        );
        assert!(
            trace[1..]
                .iter()
                .all(|later| later.grace_end == later.begun && later.killed.is_none()),
            "a later attempt waits no grace, and its refused kill counts as unsent: {trace:?}"
        );
        assert!(standing(pid), "the child runs on through the refused kills");
        child::refuse_kill(pid, false);
        let refused = |what: &str, made: Result<(), PortError>| {
            assert!(
                matches!(&made, Err(error) if error.kind() == PortErrorKind::Refused),
                "{what} for another task is Refused: {made:?}"
            );
            assert_eq!(
                run.trace().len(),
                5,
                "{what} for another task makes no end attempt"
            );
            assert!(
                standing(pid),
                "{what} for another task leaves the child standing"
            );
        };
        for another in others() {
            let (submitted, started) =
                with_starts(&runner, "a submit for another task", move |runner| {
                    runner.submit(id, another).map(drop)
                });
            refused("a submit", submitted);
            assert_eq!(
                started, 0,
                "a submit for another task of a stopped run whose child stands attempts no start"
            );
            let polled = call(&runner, "a poll for another task", move |runner| {
                runner.poll(id, another).map(drop)
            });
            refused("a poll", polled);
            let answered = call(&runner, "an answer for another task", move |runner| {
                runner.answer(id, another, 1, RunReply::Stepped)
            });
            refused("an answer", answered);
            let stopped = call(&runner, "a stop for another task", move |runner| {
                runner.stop(id, another)
            });
            refused("a stop", stopped);
        }
        let polled = call(&runner, "the poll", move |runner| runner.poll(id, task()));
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "the poll behind the refusal ends the child and reads the first cause"
        );
        assert!(
            roles::gone(pid),
            "the retried kill reaps the child that the refused kill left with the run"
        );
        let trace = run.trace();
        let kills = trace.iter().filter(|one| one.killed.is_some()).count();
        assert!(
            trace.len() == 6
                && kills == 1
                && trace
                    .last()
                    .is_some_and(|last| last.grace_end == last.begun && last.killed.is_some()),
            "the attempt behind the refusal waits no grace and sends the run's one kill: {trace:?}"
        );

        let id = run_id(2);
        let (run, pid, witness) = asking_run(&runner, id);
        child::refuse_kill(pid, true);
        let refused = call(&runner, "the refusing answer", move |runner| {
            runner.answer(id, task(), 1, RunReply::Model(vec![0; MAX_FRAME_BODY_LEN]))
        });
        assert!(
            matches!(&refused, Err(error) if error.kind() == PortErrorKind::Refused
                && error.detail()
                    == format!("the reply fails to encode or passes the frame bound; {REFUSED_END}")),
            "the answer that refuses a reply names the refused kill in its detail: {refused:?}"
        );
        asked_again(witness);
        assert!(
            standing(pid),
            "the child whose kill the system refuses runs on with its run"
        );
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert!(
            unavailable(&stopped, REFUSED_END),
            "a stop while the kill is refused answers Unavailable: {stopped:?}"
        );
        assert!(standing(pid), "the child runs on through the refused kills");
        child::refuse_kill(pid, false);
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert_eq!(
            stopped,
            Ok(()),
            "the stop behind the refusal kills and reaps the child"
        );
        assert!(
            roles::gone(pid),
            "the retried kill reaps the child that the refused kill left with the run"
        );
        let trace = run.trace();
        let kills = trace.iter().filter(|one| one.killed.is_some()).count();
        assert_eq!(
            (trace.len(), kills),
            (3, 1),
            "three calls made three attempts and one kill: {trace:?}"
        );
        let polled = call(&runner, "the poll", move |runner| runner.poll(id, task()));
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Broken)),
            "the first cause stays through the refused and the retried stop"
        );
    }

    #[test]
    fn a_child_with_no_request_refuses_each_call_for_another_task_live_and_reaped() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(GRACE)));
        let id = run_id(3);
        let (run, pid, witness) = asking_run(&runner, id);
        let answered = call(&runner, "answer 1", move |runner| {
            runner.answer(id, task(), 1, RunReply::Stepped)
        });
        assert_eq!(answered, Ok(()), "answer 1 is accepted");
        type Made = Box<dyn FnOnce(&ChildRunner) -> Result<(), PortError> + Send>;
        let refused_for_others = |state: &str, attempts: usize, stands: bool| {
            for another in others() {
                let calls: [(&str, Made); 4] = [
                    (
                        "a submit",
                        Box::new(move |runner| runner.submit(id, another).map(drop)),
                    ),
                    (
                        "a poll",
                        Box::new(move |runner| runner.poll(id, another).map(drop)),
                    ),
                    (
                        "an answer",
                        Box::new(move |runner| runner.answer(id, another, 1, RunReply::Stepped)),
                    ),
                    ("a stop", Box::new(move |runner| runner.stop(id, another))),
                ];
                for (what, made) in calls {
                    let (made, started) = with_starts(&runner, what, made);
                    assert!(
                        matches!(&made, Err(error) if error.kind() == PortErrorKind::Refused),
                        "{what} for another task of {state} is Refused: {made:?}"
                    );
                    assert_eq!(
                        started, 0,
                        "{what} for another task of {state} attempts no start"
                    );
                    assert_eq!(
                        run.trace().len(),
                        attempts,
                        "{what} for another task of {state} makes no end attempt"
                    );
                    assert_eq!(
                        standing(pid),
                        stands,
                        "{what} for another task of {state} leaves the child as it was"
                    );
                }
            }
        };
        let idle = move |runner: &ChildRunner| runner.poll(id, task());
        assert_eq!(
            call(&runner, "the poll", idle),
            Ok(RunPoll::Idle),
            "the run lives with no request behind answer 1"
        );
        refused_for_others("a live run with no request", 0, true);
        assert_eq!(
            call(&runner, "the poll", idle),
            Ok(RunPoll::Idle),
            "the run lives on with no request for its own task"
        );
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert_eq!(stopped, Ok(()), "stop on the live run is Ok");
        assert!(roles::gone(pid), "the stop reaps the child");
        let attempts = run.trace().len();
        refused_for_others(
            "a run that ended as Stopped and was reaped",
            attempts,
            false,
        );
        let polled = call(&runner, "the poll", move |runner| runner.poll(id, task()));
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "the first cause stays for the run's own task"
        );
        drop(witness);
    }

    #[test]
    fn a_failed_start_binds_its_id_to_no_task() {
        let runner = Arc::new(ChildRunner::new(Launch::new(
            "/nonexistent/tod-runner-child-program",
        )));
        let id = run_id(6);
        let failed = call(&runner, "the submit of a program that names no file", {
            move |runner| runner.submit(id, task())
        });
        assert!(
            matches!(&failed, Err(error) if error.kind() == PortErrorKind::Unavailable),
            "a start whose program names no file is Unavailable: {failed:?}"
        );
        let [another, _] = others();
        runner.set_launch(roles::lingering(Duration::ZERO));
        let submitted = call(&runner, "the submit for another task", move |runner| {
            runner.submit(id, another)
        });
        assert_eq!(
            submitted,
            Ok(Submitted::New),
            "the failed start accepted nothing, so the id is new to another task"
        );
        let repeated = call(&runner, "the first task's repeat", move |runner| {
            runner.submit(id, task())
        });
        assert!(
            matches!(&repeated, Err(error) if error.kind() == PortErrorKind::Refused),
            "the run belongs to the task of its accepted submit: {repeated:?}"
        );
        let pid = runner
            .run(id, another)
            .expect("the accepted run")
            .pid()
            .expect("the run holds its child");
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, another));
        assert_eq!(stopped, Ok(()), "stop on the live run is Ok");
        assert!(roles::gone(pid), "the stop reaps the child");
    }

    #[test]
    fn a_poll_for_another_task_hands_over_no_request_of_a_live_child() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(GRACE)));
        let first = run_id(4);
        let (witness, writer) = std::io::pipe().expect("a witness pipe");
        runner.set_launch(roles::asking(&writer, GRACE));
        let submitted = call(&runner, "the first run's submit", move |runner| {
            runner.submit(first, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let run = runner.run(first, task()).expect("the accepted run");
        let first_pid = run.pid().expect("the run holds its child");
        let [another, _] = others();
        let refused = |made: &Result<(), PortError>| matches!(made, Err(error) if error.kind() == PortErrorKind::Refused);
        {
            let polled = call(&runner, "a poll for another task", move |runner| {
                runner.poll(first, another).map(drop)
            });
            assert!(
                refused(&polled),
                "a poll for another task is Refused: {polled:?}"
            );
            assert_eq!(
                run.polls.load(Ordering::Relaxed),
                0,
                "a foreign poll never reaches the pump"
            );
            let answered = call(&runner, "an answer ahead of a hand-over", move |runner| {
                runner.answer(first, task(), 1, RunReply::Stepped)
            });
            assert!(
                refused(&answered),
                "the refused poll handed over no request, so the run's own answer under number 1 is Refused: {answered:?}"
            );
        }
        let mut polls = 0;
        let asked = loop {
            match call(&runner, "a poll", move |runner| runner.poll(first, task())) {
                Ok(RunPoll::Idle) => thread::sleep(PACE),
                polled => break polled,
            }
            polls += 1;
            assert!(polls < roles::BOUND, "the child's request arrives");
        };
        assert_eq!(
            asked,
            Ok(RunPoll::Asked {
                seq: 1,
                request: roles::request(),
            }),
            "the poll for the run's task hands request 1 over"
        );
        assert!(
            run.polls.load(Ordering::Relaxed) > 0,
            "the owner's poll reaches the pump"
        );
        let stopped = call(&runner, "the stop", move |runner| {
            runner.stop(first, task())
        });
        assert_eq!(stopped, Ok(()), "stop on the live run is Ok");
        assert!(roles::gone(first_pid), "the stop reaps the child");
        drop(witness);
    }
}
