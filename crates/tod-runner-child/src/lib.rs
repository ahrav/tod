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

use std::collections::{BTreeMap, VecDeque};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::Instant;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{
    ENDED_RUNS_KEPT, InMemoryRunner, RunEnd, RunPoll, Runner, Submitted,
};
use tod_core::records::{CorrelationId, TaskId};
use tod_core::run::RunReply;

pub use child::Launch;
use child::REAP_BOUND;
use pump::Ready;
#[cfg(not(test))]
use pump::Run;
use reaper::Handed;
#[cfg(test)]
use tests::ObservedRun as Run;

/// `submit` holds the launch's lock from the check of the id through the record of its run, so overlapping
/// submissions of one free id start one child; `poll`, `answer` and `stop` take the lock of the runs alone. Each
/// `ChildRunner` keeps the correlation id of each run that `submit` has yet to observe as reaped, and of the last
/// `ENDED_RUNS_KEPT` runs that `submit` observed as reaped.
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
/// `Unavailable` until that reap, and a later successful `poll` returns `RunPoll::Ended` while the runner keeps the
/// run; only the first end attempt waits the grace, and the adapter sends at most one kill. Where the
/// system refuses the kill or a status wait, the call answers `Unavailable` and the child stays with the run: a
/// later call waits no grace, sends the kill where none was sent and ends inside 2,000 ms. The first cause
/// stays for the poll after a later reap; a failed start and the drop end their children as far as the system lets
/// them.
pub struct ChildRunner {
    starts: Mutex<Starts>,
    runs: Mutex<BTreeMap<CorrelationId, (TaskId, Arc<Run>)>>,
    second: Option<(InMemoryRunner, Picks)>,
}

type Picks = Box<dyn Fn(TaskId) -> Result<bool, PortError> + Send + Sync>;

type Launches = Box<dyn Fn(TaskId) -> Result<Launch, PortError> + Send>;

/// Each start calls `launch` for its task and reads the sender stored when the reaper thread first starts.
struct Starts {
    launch: Launches,
    ready: Ready,
    reaper: Option<mpsc::Sender<Handed>>,
    /// `ChildRunner` records correlation ids in the order it observes runs as reaped, oldest first.
    ended: VecDeque<CorrelationId>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ChildRunner {
    #[must_use]
    pub fn new(launch: Launch) -> Self {
        Self {
            starts: Mutex::new(Starts {
                launch: Box::new(move |_| Ok(launch.clone())),
                ready: Arc::new(|| {}),
                reaper: None,
                ended: VecDeque::new(),
            }),
            runs: Mutex::new(BTreeMap::new()),
            second: None,
        }
    }

    /// `submit` asks `child` once for each correlation id that neither runner holds. `Ok(true)` starts a child, as without
    /// this option. `Ok(false)` hands the run to `runner`, and `submit` then calls the function of `on_ready` once on its own
    /// thread, with each lock of this value released. An error of `child` returns `Unavailable` with its detail, and the id
    /// stays free in both runners. `launch` and the reaper serve the runs of children alone.
    ///
    /// An id that either runner holds is answered by that runner. Each runner keeps its own last `ENDED_RUNS_KEPT` ended runs.
    /// Where another thread's `answer` or `stop` frees an ended id of `runner` between the look of `submit` and that answer, the
    /// id is new in `runner`, and `child` is not asked.
    /// A peer of `runner` makes its later moves inside `answer`, whose return is their one sign.
    #[must_use]
    pub fn with_second(
        mut self,
        runner: InMemoryRunner,
        child: impl Fn(TaskId) -> Result<bool, PortError> + Send + Sync + 'static,
    ) -> Self {
        self.second = Some((runner, Box::new(child)));
        self
    }

    /// Later starts use `launch`; a live run keeps its child.
    pub fn set_launch(&self, launch: Launch) {
        self.on_submit(move |_| Ok(launch.clone()));
    }

    /// For each free correlation id, `submit` calls `launch(task)` once and uses the returned `Launch` to start the run.
    pub fn on_submit(&self, launch: impl Fn(TaskId) -> Result<Launch, PortError> + Send + 'static) {
        let replaced = std::mem::replace(&mut lock(&self.starts).launch, Box::new(launch));
        drop(replaced);
    }

    /// Subsequent `submit` calls register `ready` with each run they start. During registration, `submit` calls `ready` on
    /// its own thread if a request is ready or the run has ended. `call_ready` drops the run's lock before it calls
    /// `ready`. Blocking in `ready` stalls the caller; a panic propagates to the caller.
    pub fn on_ready(&self, ready: impl Fn() + Send + Sync + 'static) {
        let replaced = std::mem::replace(&mut lock(&self.starts).ready, Arc::new(ready));
        drop(replaced);
    }

    fn keep_ended(&self, ended: &mut VecDeque<CorrelationId>) {
        let mut runs = lock(&self.runs);
        let mut next = Unbounded;
        while let Some(id) = runs
            .range((next, Unbounded))
            .find_map(|(id, (_, run))| (!ended.contains(id) && run.reaped()).then_some(*id))
        {
            if ended.len() == ENDED_RUNS_KEPT {
                let oldest = ended.pop_front().expect("the window is full");
                runs.remove(&oldest);
            }
            ended.push_back(id);
            next = Excluded(id);
        }
    }

    fn second(&self, run: CorrelationId) -> Option<&InMemoryRunner> {
        let (second, _) = self.second.as_ref()?;
        (!lock(&self.runs).contains_key(&run)).then_some(second)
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
        self.keep_ended(&mut starts.ended);
        if lock(&self.runs).contains_key(&correlation) {
            return self.run(correlation, task).map(|_| Submitted::Duplicate);
        }
        if let Some((second, child)) = &self.second {
            if second.runs().contains(&correlation) {
                return second.submit(correlation, task);
            }
            let unpicked = |e: PortError| PortError::new(PortErrorKind::Unavailable, e.detail());
            if !child(task).map_err(unpicked)? {
                let submitted = second.submit(correlation, task)?;
                let ready = Arc::clone(&starts.ready);
                drop(starts);
                ready();
                return Ok(submitted);
            }
        }
        let reaper = match &starts.reaper {
            Some(reaper) => reaper.clone(),
            None => starts.reaper.insert(reaper::start()?).clone(),
        };
        let launch = (starts.launch)(task)?;
        let run = Run::start(&launch, reaper)?;
        let ready = Arc::clone(&starts.ready);
        lock(&self.runs).insert(correlation, (task, Arc::clone(&run)));
        drop(starts);
        run.on_ready(ready);
        Ok(Submitted::New)
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        if let Some(second) = self.second(run) {
            return second.poll(run, task);
        }
        self.run(run, task)?.poll()
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        if let Some(second) = self.second(run) {
            return second.answer(run, task, seq, reply);
        }
        self.run(run, task)?.answer(seq, &reply)
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        if let Some(second) = self.second(run) {
            return second.stop(run, task);
        }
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
    use std::ops::Range;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, Weak, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::runner::{
        ENDED_RUNS_KEPT, InMemoryRunner, PeerMove, RunEnd, RunPoll, Runner, ScriptedPeer, Submitted,
    };
    use tod_core::records::{CorrelationId, TaskId, Timestamp};
    use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};

    use super::Run;
    use super::pump::{Run as Pump, Traced};
    use super::roles::Identity;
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

    pub(super) fn run_id(draw: u128) -> CorrelationId {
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

    fn standing(own: Identity) -> bool {
        !own.gone() && !roles::exited(own.pid())
    }

    struct ClockAndRefusal(u32);

    impl Drop for ClockAndRefusal {
        fn drop(&mut self) {
            child::set_clock(self.0, None);
            child::refuse_kill(self.0, false);
        }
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

    fn asking_run(
        runner: &Arc<ChildRunner>,
        id: CorrelationId,
    ) -> (Arc<Run>, Identity, PipeReader) {
        let (witness, writer) = std::io::pipe().expect("a witness pipe");
        runner.set_launch(roles::asking(&writer, GRACE));
        let submitted = call(runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        asked(runner, id);
        let run = runner.run(id, task()).expect("the accepted run");
        let pid = run.pid().expect("the run holds its child");
        (run, Identity::of(pid), witness)
    }

    #[track_caller]
    fn asked(runner: &Arc<ChildRunner>, id: CorrelationId) {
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
        let own = Identity::of(run.pid().expect("the run holds its child"));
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
            own,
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
    fn each_act_of_the_reaper_calls_the_function_of_on_ready() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let (ready, word) = mpsc::channel();
        runner.on_ready(move || {
            let _ = ready.send(());
        });
        let id = run_id(1);
        let submitted = call(&runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let run = runner.run(id, task()).expect("the accepted run");
        let ending = Arc::clone(&run);
        let ended = roles::guarded("the attempt", move || {
            ending.close(RunEnd::Stopped);
            ending.finish(Duration::ZERO, Duration::ZERO)
        });
        ended.expect_err("the attempt hands the killed child over");
        let collected = word.recv_timeout(roles::HANG_GUARD);
        collected.expect("the reaper's word at the collection");
        let polled = call(&runner, "the poll", move |runner| runner.poll(id, task()));
        assert_eq!(polled, Ok(RunPoll::Ended(RunEnd::Stopped)));
        run.stuck();
        assert_eq!(
            word.try_recv(),
            Ok(()),
            "the word of a child that reads stopped"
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
        let own = Identity::of(pid);
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert_eq!(stopped, Ok(()), "stop on the live run is Ok");
        assert!(own.gone(), "the stop reaps the child");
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
        let watched_own = Identity::of(watched);
        runner.set_launch(roles::watching(watched_own, Duration::ZERO));
        let submitted = call(&runner, "the first run's submit", move |runner| {
            runner.submit(first, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let first_run = runner.run(first, task()).expect("the accepted run");
        let watcher = Identity::of(first_run.pid().expect("the run holds its child"));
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
        roles::await_gone(watched_own, "the drop reaps the second run's child");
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
        struct Cut;
        impl Read for Cut {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("the pipe was cut"))
            }
        }
        let cut = silence::drain(b"running 1 test\n".as_slice().chain(Cut));
        let failed = std::panic::catch_unwind(move || silence::drained(cut))
            .expect_err("a pipe whose read fails ahead of its end gives no capture");
        let message = failed
            .downcast_ref::<String>()
            .expect("the capture's failure holds its message");
        assert!(
            message.contains("the run's pipe reads to its end")
                && message.contains("the pipe was cut"),
            "the capture fails with the helper's expectation and the read's own error: {message}"
        );
        let past = silence::drain(std::io::repeat(b'.').take(silence::CAPTURE + 1));
        let failed = std::panic::catch_unwind(move || silence::drained(past).len())
            .expect_err("a pipe that holds one byte past the capture bound gives no capture");
        let message = failed
            .downcast_ref::<String>()
            .expect("the capture's failure holds its message");
        assert!(
            message.contains("the run's pipe reads to its end")
                && message.contains(
                    "the run's pipe held 1048577 bytes, past the capture bound of 1048576"
                ),
            "the capture fails with the helper's expectation and the bound's words: {message}"
        );
        let past = silence::drain(std::io::repeat(b'.').take(silence::CAPTURE + 2));
        let error = past.recv_timeout(roles::HANG_GUARD).unwrap().unwrap_err();
        assert_eq!(
            error.to_string(),
            "the run's pipe held 1048578 bytes, past the capture bound of 1048576"
        );
        let full = silence::drain(std::io::repeat(b'.').take(silence::CAPTURE));
        assert_eq!(
            u64::try_from(silence::drained(full).len()),
            Ok(silence::CAPTURE),
            "a pipe that holds the capture bound's bytes gives each of them as its capture"
        );
    }

    #[test]
    fn a_refused_kill_leaves_the_child_with_its_run_until_a_later_call_ends_it() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(GRACE)));
        let id = run_id(1);
        let (run, own, witness) = asking_run(&runner, id);
        let pid = own.pid();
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
            standing(own),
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
        assert!(standing(own), "the child runs on through the refused kills");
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
                standing(own),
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
            own.gone(),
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
        let (run, own, witness) = asking_run(&runner, id);
        let pid = own.pid();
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
            standing(own),
            "the child whose kill the system refuses runs on with its run"
        );
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert!(
            unavailable(&stopped, REFUSED_END),
            "a stop while the kill is refused answers Unavailable: {stopped:?}"
        );
        assert!(standing(own), "the child runs on through the refused kills");
        child::refuse_kill(pid, false);
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        assert_eq!(
            stopped,
            Ok(()),
            "the stop behind the refusal kills and reaps the child"
        );
        assert!(
            own.gone(),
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
        let (run, own, witness) = asking_run(&runner, id);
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
                        standing(own),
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
        assert!(own.gone(), "the stop reaps the child");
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
        let own = Identity::of(pid);
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, another));
        assert_eq!(stopped, Ok(()), "stop on the live run is Ok");
        assert!(own.gone(), "the stop reaps the child");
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
        let own = Identity::of(run.pid().expect("the run holds its child"));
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
        assert!(own.gone(), "the stop reaps the child");
        drop(witness);
    }

    #[test]
    fn a_stop_collects_a_child_that_exited_where_the_system_refuses_its_kill_and_its_state_read() {
        let shell = Launch::new("/bin/sh")
            .grace(GRACE)
            .expect("a grace inside the bound");
        let runner = Arc::new(ChildRunner::new(shell));
        let id = run_id(1);
        let submitted = call(&runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let run = runner.run(id, task()).expect("the accepted run");
        let pid = run.pid().expect("the run holds its child");
        let own = Identity::of(pid);
        let seams = ClockAndRefusal(pid);
        let failed = child::fail_reads(pid);
        child::refuse_kill(pid, true);
        child::set_clock(pid, Some(Instant::now()));
        let (done, stopped) = mpsc::channel();
        let stopping = Arc::clone(&runner);
        thread::spawn(move || {
            let _ = done.send(stopping.stop(id, task()));
        });
        let first = begun(&run, "the stop makes an attempt");
        let mut paces = 0;
        while !roles::exited(pid) {
            paces += 1;
            assert!(
                paces < roles::BOUND && !own.gone(),
                "the shell exits at its input's end and stays waitable while the attempt's clock stands inside its grace"
            );
            thread::sleep(PACE);
        }
        child::set_clock(pid, Some(first.grace_end));
        let stopped = stopped
            .recv_timeout(roles::HANG_GUARD)
            .expect("the stop returns inside the hang guard");
        child::set_clock(pid, None);
        assert_eq!(
            stopped,
            Ok(()),
            "the stop collects the child that exited by itself, though the system refuses its kill and its state read"
        );
        assert!(
            own.gone(),
            "the stop's wait takes the child out of the process table"
        );
        let exit = child::raw_exit(pid).map(|exit| (exit.code(), exit.signal()));
        assert_eq!(
            exit,
            Some((Some(0), None)),
            "the wait behind the refused kill and the failed read took the shell's own exit and left the handle of the standard library with no status"
        );
        assert_eq!(
            child::kills(own),
            (1, 0),
            "the attempt tried its kill once, at the grace's end, and no signal went out"
        );
        let polled = call(&runner, "the poll", move |runner| runner.poll(id, task()));
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "a poll behind the stop reads the run's end"
        );
        child::refuse_kill(pid, false);
        let stopped = call(&runner, "a later stop", move |runner| {
            runner.stop(id, task())
        });
        assert_eq!(stopped, Ok(()), "a later stop of the ended run is Ok");
        let polled = call(&runner, "a later poll", move |runner| {
            runner.poll(id, task())
        });
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "a later poll reads the run's end"
        );
        let trace = run.trace();
        assert!(
            trace.len() == 1 && trace[0].killed.is_none(),
            "the stop made the run's one end attempt, whose refused kill counts as unsent: {trace:?}"
        );
        assert_eq!(
            child::kills(own),
            (1, 0),
            "no later call sends a signal to the collected child's id, though the system now permits the kill"
        );
        drop((failed, seams));

        runner.set_launch(roles::lingering(Duration::ZERO));
        let id = run_id(2);
        let submitted = call(&runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let run = runner.run(id, task()).expect("the accepted run");
        let pid = run.pid().expect("the run holds its child");
        let own = Identity::of(pid);
        let seams = ClockAndRefusal(pid);
        let failed = child::fail_reads(pid);
        child::refuse_kill(pid, true);
        for (calls, later) in ["stop", "poll"].into_iter().enumerate() {
            let ended = call(
                &runner,
                "a call that ends the run",
                move |runner| match later {
                    "poll" => runner.poll(id, task()).map(|_| ()),
                    _ => runner.stop(id, task()),
                },
            );
            assert!(
                unavailable(&ended, REFUSED_END),
                "a {later} answers Unavailable where the system refuses the kill and the state read of a child that runs on: {ended:?}"
            );
            assert!(
                standing(own),
                "the child that runs on stays with its run behind the {later}"
            );
            assert_eq!(
                (child::kills(own), child::raw_exit(pid)),
                ((u32::try_from(calls + 1).expect("two calls"), 0), None),
                "the {later} tried the kill once, sent no signal and collected no exit"
            );
        }
        child::refuse_kill(pid, false);
        let stopped = {
            let (traced, stopping) = (Arc::clone(&run), Arc::clone(&runner));
            roles::at_grace_end(
                pid,
                move || traced.trace().get(2).map(|attempt| attempt.grace_end),
                move || stopping.stop(id, task()),
            )
        };
        assert_eq!(
            stopped,
            Ok(()),
            "the stop behind the lifted refusal, whose clock stands at its attempt's grace end, kills and reaps the child, though its state read still fails"
        );
        assert!(own.gone(), "the retried kill reaps the child");
        assert_eq!(
            (child::kills(own), child::raw_exit(pid)),
            ((2, 1), None),
            "the run's one signal went out behind the lifted refusal, and the wait of the standard library collected the child"
        );
        drop((failed, seams));
    }

    #[test]
    fn a_stop_collects_a_child_that_exits_behind_its_refused_kill_where_its_state_read_works() {
        let (gate_reader, gate) = std::io::pipe().expect("a gate pipe");
        let (witness, writer) = std::io::pipe().expect("a witness pipe");
        let launch = roles::relaying(Some(&gate_reader), &writer, GRACE);
        let runner = Arc::new(ChildRunner::new(launch));
        let id = run_id(1);
        let submitted = call(&runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        asked(&runner, id);
        drop((writer, gate_reader));
        let run = runner.run(id, task()).expect("the accepted run");
        let pid = run.pid().expect("the run holds its child");
        let own = Identity::of(pid);
        let seams = ClockAndRefusal(pid);
        child::refuse_kill(pid, true);
        let held = child::hold_refused_kill(pid);
        child::set_clock(pid, Some(Instant::now()));
        let (done, stopped) = mpsc::channel();
        let stopping = Arc::clone(&runner);
        thread::spawn(move || {
            let _ = done.send(stopping.stop(id, task()));
        });
        let first = begun(&run, "the stop makes an attempt");
        child::set_clock(pid, Some(first.grace_end));
        let mut paces = 0;
        while child::kills(own).0 == 0 {
            paces += 1;
            assert!(
                paces < roles::BOUND,
                "the attempt tries its kill once its clock reads the grace's end"
            );
            thread::sleep(PACE);
        }
        assert!(
            standing(own) && stopped.try_recv().is_err(),
            "the child, which waits at its gate, runs on through the grace and through the kill that the system refuses, and the attempt is at work inside that kill"
        );
        drop(gate);
        let seen = roles::guarded("the witness read", move || {
            let mut witness = witness;
            let mut seen = Vec::new();
            witness.read_to_end(&mut seen).map(|_| seen)
        });
        assert_eq!(
            seen.expect("the witness pipe reads to its end").as_slice(),
            roles::DRAINED,
            "behind its gate the child reads the end of the input that the stop closed"
        );
        let mut paces = 0;
        while !roles::exited(pid) {
            paces += 1;
            assert!(
                paces < roles::BOUND && !own.gone(),
                "the child exits by itself and stays waitable while the attempt is inside its refused kill"
            );
            thread::sleep(PACE);
        }
        drop(held);
        let stopped = stopped
            .recv_timeout(roles::HANG_GUARD)
            .expect("the stop returns inside the hang guard");
        assert_eq!(
            stopped,
            Ok(()),
            "the stop collects the child whose exit shows only behind the refused kill: the read of its state works and reports the exit"
        );
        assert!(
            own.gone(),
            "the stop's wait takes the child out of the process table"
        );
        assert_eq!(
            (child::kills(own), child::raw_exit(pid)),
            ((1, 0), None),
            "the attempt tried its kill once and no signal went out; the wait of the standard library, which runs behind a read of an exit, collected the child, and the collecting wait took no status"
        );
        let polled = call(&runner, "the poll", move |runner| runner.poll(id, task()));
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "a poll behind the stop reads the run's end"
        );
        child::refuse_kill(pid, false);
        let stopped = call(&runner, "a later stop", move |runner| {
            runner.stop(id, task())
        });
        assert_eq!(stopped, Ok(()), "a later stop of the ended run is Ok");
        let trace = run.trace();
        assert!(
            trace.len() == 1 && trace[0].killed.is_none(),
            "the stop made the run's one end attempt, whose refused kill counts as unsent: {trace:?}"
        );
        assert_eq!(
            child::kills(own),
            (1, 0),
            "no later call sends a signal to the collected child's id, though the system now permits the kill"
        );
        drop(seams);
    }

    pub(super) const N: u128 = ENDED_RUNS_KEPT as u128;

    /// Starts an idle child under each id of `draws` and stops it.
    #[track_caller]
    pub(super) fn stopped_behind(runner: &Arc<ChildRunner>, draws: Range<u128>) {
        for id in draws.map(run_id) {
            let made = call(runner, "a run behind", move |runner| {
                (runner.submit(id, task()), runner.stop(id, task()))
            });
            assert_eq!(made, (Ok(Submitted::New), Ok(())));
        }
    }

    #[track_caller]
    pub(super) fn idle_run(runner: &Arc<ChildRunner>, id: CorrelationId) -> (Arc<Run>, Identity) {
        let submitted = call(runner, "the submit", move |runner| {
            runner.submit(id, task())
        });
        assert_eq!(submitted, Ok(Submitted::New));
        let run = runner.run(id, task()).expect("the accepted run");
        let own = Identity::of(run.pid().expect("the run holds its child"));
        (run, own)
    }

    #[track_caller]
    pub(super) fn repeats(runner: &Arc<ChildRunner>, id: CorrelationId) {
        let repeated = with_starts(runner, "a repeat", move |runner| runner.submit(id, task()));
        assert_eq!(repeated, (Ok(Submitted::Duplicate), 0));
    }

    #[test]
    fn the_window_holds_each_live_run_and_the_last_reaped_runs() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let (first, last) = (run_id(0), run_id(N + 4));
        idle_run(&runner, first);
        stopped_behind(&runner, 1..N + 1);
        let burst = [N + 1, N + 2, N + 3].map(run_id);
        for id in [burst[1], burst[2], burst[0]] {
            idle_run(&runner, id);
        }
        for id in burst.into_iter().rev() {
            let stopped = call(&runner, "a stop", move |runner| runner.stop(id, task()));
            assert_eq!(stopped, Ok(()));
        }
        idle_run(&runner, last);
        let window = super::lock(&runner.starts).ended.clone();
        assert_eq!(window.len(), ENDED_RUNS_KEPT);
        let newest = window.range(ENDED_RUNS_KEPT - burst.len()..);
        assert!(newest.eq(&burst), "a burst joins by id: {window:?}");
        assert_eq!(
            format!("{runner:?}"),
            format!("ChildRunner {{ runs: {}, .. }}", N + 2)
        );
        let polled = call(&runner, "the poll", move |runner| {
            runner.poll(first, task())
        });
        assert_eq!(polled, Ok(RunPoll::Idle), "the first run lives on");
    }

    #[test]
    fn a_burst_of_reaps_does_not_grow_a_full_windows_allocation() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let first = run_id(0);
        let (reaped, _) = idle_run(&runner, first);
        assert_eq!(runner.stop(first, task()), Ok(()));
        let mut starts = super::lock(&runner.starts);
        let mut join = |draws: Range<u128>| {
            super::lock(&runner.runs)
                .extend(draws.map(|draw| (run_id(draw), (task(), Arc::clone(&reaped)))));
            runner.keep_ended(&mut starts.ended);
            starts.ended.capacity()
        };
        let full = join(1..N);
        assert_eq!(join(N..5 * N), full);
        assert!(starts.ended.iter().copied().eq((4 * N..5 * N).map(run_id)));
        assert_eq!(super::lock(&runner.runs).len(), ENDED_RUNS_KEPT);
    }

    #[test]
    fn a_reaped_run_answers_through_the_window_and_its_id_is_free_behind_it() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let ids @ [first, second] = [run_id(0), run_id(1)];
        for id in ids {
            idle_run(&runner, id);
        }
        let stop = |id| call(&runner, "a stop", move |runner| runner.stop(id, task()));
        let poll = |id| call(&runner, "a poll", move |runner| runner.poll(id, task()));
        let answer = |id| {
            call(&runner, "an answer", move |runner| {
                runner.answer(id, task(), 1, RunReply::Stepped)
            })
        };
        let ended = Ok(RunPoll::Ended(RunEnd::Stopped));
        let refused = |detail| PortError::new(PortErrorKind::Refused, detail);
        let free = "no run of this task under this id";
        stopped_behind(&runner, 2..5);
        repeats(&runner, first);
        assert_eq!(stop(first), Ok(()));
        stopped_behind(&runner, 5..6);
        repeats(&runner, second);
        assert_eq!(stop(second), Ok(()));
        stopped_behind(&runner, 6..N + 3);
        for id in ids {
            repeats(&runner, id);
            let [another, _] = others();
            let foreign = call(&runner, "a submit for another task", move |runner| {
                runner.submit(id, another)
            });
            assert_eq!(foreign, Err(refused(free)));
            assert_eq!(poll(id), ended);
            assert_eq!(answer(id), Err(refused("the run has ended")));
            assert_eq!(stop(id), Ok(()));
        }

        stopped_behind(&runner, N + 3..N + 4);
        assert_eq!(poll(first), ended, "no submit stands behind the Nth end");
        let submitted = with_starts(&runner, "the submit of the free id", move |runner| {
            runner.submit(first, task())
        });
        assert_eq!(submitted, (Ok(Submitted::New), 1), "one child starts");
        assert_eq!(poll(first), Ok(RunPoll::Idle), "the new run is a fresh one");

        stopped_behind(&runner, N + 4..N + 6);
        assert_eq!(poll(second), ended, "no submit stands behind the Nth end");
        repeats(&runner, first);
        assert_eq!(poll(second), Err(refused(free)));
        assert_eq!(answer(second), Err(refused(free)));
        assert_eq!(stop(second), Err(refused(free)));
    }

    #[test]
    fn a_stopped_run_whose_child_stands_joins_the_window_once_it_is_reaped() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let id = run_id(0);
        let (_, own) = idle_run(&runner, id);
        let seams = ClockAndRefusal(own.pid());
        child::refuse_kill(own.pid(), true);
        let stopped = call(&runner, "the stop", move |runner| runner.stop(id, task()));
        let refused_end = PortError::new(PortErrorKind::Unavailable, REFUSED_END);
        assert_eq!(stopped, Err(refused_end.clone()));
        stopped_behind(&runner, 1..N + 4);
        repeats(&runner, id);
        let poll = || call(&runner, "a poll", move |runner| runner.poll(id, task()));
        assert_eq!(poll(), Err(refused_end));
        assert!(standing(own), "the child stands with its run");

        child::refuse_kill(own.pid(), false);
        assert_eq!(poll(), Ok(RunPoll::Ended(RunEnd::Stopped)));
        stopped_behind(&runner, N + 4..2 * N + 3);
        repeats(&runner, id);
        stopped_behind(&runner, 2 * N + 3..2 * N + 4);
        idle_run(&runner, id);
        drop(seams);
    }

    #[test]
    fn runs_reaped_between_two_submits_join_the_window_in_the_order_of_their_ids() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let [low, high] = [run_id(0), run_id(1)];
        for id in [low, high] {
            idle_run(&runner, id);
        }
        for id in [high, low] {
            let stopped = call(&runner, "a stop", move |runner| runner.stop(id, task()));
            assert_eq!(stopped, Ok(()));
        }
        stopped_behind(&runner, 2..N + 1);
        repeats(&runner, high);
        let polled = call(&runner, "a poll", move |runner| runner.poll(low, task()));
        let free = PortError::new(PortErrorKind::Refused, "no run of this task under this id");
        assert_eq!(polled, Err(free), "the lower id leaves first");
    }

    #[test]
    fn a_submit_that_returns_an_error_moves_the_window() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let held = |runs: u128| format!("ChildRunner {{ runs: {runs}, .. }}");
        let free = PortError::new(PortErrorKind::Refused, "no run of this task under this id");
        stopped_behind(&runner, 0..N + 1);
        assert_eq!(format!("{runner:?}"), held(N + 1));
        let [another, _] = others();
        let kept = run_id(1);
        let foreign = with_starts(&runner, "a submit for another task", move |runner| {
            runner.submit(kept, another)
        });
        assert_eq!(foreign, (Err(free.clone()), 0));
        assert_eq!(format!("{runner:?}"), held(N), "behind the refused submit");
        let oldest = run_id(0);
        let polled = call(&runner, "a poll", move |runner| runner.poll(oldest, task()));
        assert_eq!(polled, Err(free.clone()));

        stopped_behind(&runner, N + 1..N + 2);
        assert_eq!(format!("{runner:?}"), held(N + 1));
        runner.set_launch(Launch::new("/nonexistent/tod-runner-child-program"));
        let fresh = run_id(N + 2);
        let failed = call(&runner, "a submit whose program names no file", {
            move |runner| runner.submit(fresh, task())
        });
        assert!(
            matches!(&failed, Err(error) if error.kind() == PortErrorKind::Unavailable),
            "{failed:?}"
        );
        assert_eq!(format!("{runner:?}"), held(N), "behind the failed start");
        let polled = call(&runner, "a poll", move |runner| runner.poll(kept, task()));
        assert_eq!(polled, Err(free));
    }

    #[test]
    fn a_submit_holds_the_launchs_lock_while_it_joins_the_window() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let id = run_id(0);
        let held = super::lock(&runner.runs);
        let (entered, entry) = mpsc::channel();
        let submitting = {
            let runner = Arc::clone(&runner);
            thread::spawn(move || {
                let own = std::fs::read_link("/proc/thread-self").expect("the thread's entry");
                entered.send(own).expect("the case reads the entry");
                runner.submit(id, task())
            })
        };
        let entry = entry.recv().expect("the submitting thread's entry");
        let stat = std::path::Path::new("/proc").join(entry).join("stat");
        loop {
            assert!(
                !submitting.is_finished(),
                "the submit returned while the case held the lock of the runs"
            );
            let line = std::fs::read_to_string(&stat).expect("the thread's state");
            let state = line
                .rsplit(") ")
                .next()
                .and_then(|rest| rest.chars().next());
            if state == Some('S') {
                break;
            }
            thread::yield_now();
        }
        assert!(
            runner.starts.try_lock().is_err(),
            "the submit waits for the lock of the runs with the launch's lock held"
        );
        drop(held);
        let submitted = submitting.join().expect("the submit returns");
        assert_eq!(submitted, Ok(Submitted::New));
    }

    fn starts_are_free(runner: &Weak<ChildRunner>) -> bool {
        let runner = runner.upgrade().expect("the case holds the runner");
        runner.starts.try_lock().is_ok()
    }

    #[test]
    fn a_submit_calls_the_function_with_the_lock_of_the_starts_held() {
        let runner = Arc::new(ChildRunner::new(Launch::new("/nonexistent/program")));
        let (own, (called, calls)) = (Arc::downgrade(&runner), mpsc::channel());
        let refusal = || PortError::new(PortErrorKind::Unavailable, "the case gives no launch");
        runner.on_submit(move |_| {
            called.send(starts_are_free(&own)).expect("the case reads");
            Err(refusal())
        });
        assert_eq!(runner.submit(run_id(0), task()), Err(refusal()));
        assert_eq!(calls.try_iter().collect::<Vec<_>>(), [false]);
    }

    struct AtDrop(Weak<ChildRunner>, mpsc::Sender<bool>);

    impl Drop for AtDrop {
        fn drop(&mut self) {
            let _ = self.1.send(starts_are_free(&self.0));
        }
    }

    #[test]
    fn a_replaced_ready_function_is_dropped_with_the_lock_of_the_starts_free() {
        let runner = Arc::new(ChildRunner::new(Launch::new("/nonexistent/program")));
        let (dropped, drops) = mpsc::channel();
        let held = AtDrop(Arc::downgrade(&runner), dropped);
        runner.on_ready(move || {
            let _ = &held;
        });
        runner.on_ready(|| {});
        assert_eq!(drops.try_recv(), Ok(true));
    }

    #[test]
    fn a_replaced_function_is_dropped_with_the_lock_of_the_starts_free() {
        let runner = Arc::new(ChildRunner::new(Launch::new("/nonexistent/program")));
        let (dropped, drops) = mpsc::channel();
        let hook = || {
            let held = AtDrop(Arc::downgrade(&runner), dropped.clone());
            move |_| {
                let _ = &held;
                Ok(Launch::new("/nonexistent/program"))
            }
        };
        runner.on_submit(hook());
        runner.on_submit(hook());
        assert_eq!(drops.try_iter().collect::<Vec<_>>(), [true]);
        runner.set_launch(Launch::new("/nonexistent/program"));
        assert_eq!(drops.try_iter().collect::<Vec<_>>(), [true]);
    }

    struct Moves(PeerMove);

    impl ScriptedPeer for Moves {
        fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
            self.0.clone()
        }
    }

    /// The pick counts its calls and fails while `answer` holds no runner. Each peer of the second runner makes `step`.
    struct Picking {
        runner: Arc<ChildRunner>,
        answer: Arc<Mutex<Option<bool>>>,
        asked: Arc<AtomicUsize>,
    }

    impl Picking {
        fn new(step: PeerMove) -> Self {
            let second = InMemoryRunner::dropping_ended_logs();
            second.on_submit(Box::new(move |_| Box::new(Moves(step.clone()))));
            let (answer, asked) = (Arc::new(Mutex::new(None)), Arc::default());
            let (given, count) = (Arc::clone(&answer), Arc::clone(&asked));
            let pick = move |_| {
                AtomicUsize::fetch_add(&count, 1, Ordering::SeqCst);
                let unread = || PortError::new(PortErrorKind::OutcomeUnknown, "away");
                super::lock(&given).ok_or_else(unread)
            };
            let child = ChildRunner::new(roles::lingering(Duration::ZERO));
            let runner = Arc::new(child.with_second(second, pick));
            Self {
                runner,
                answer,
                asked,
            }
        }

        fn submit(&self, answer: Option<bool>) -> Result<Submitted, PortError> {
            *super::lock(&self.answer) = answer;
            self.runner.submit(run_id(1), task())
        }
    }

    #[test]
    fn a_failed_pick_starts_no_run_and_each_runner_answers_for_the_id_that_it_holds() {
        for child in [false, true] {
            let picking = Picking::new(PeerMove::Hang);
            let (runner, id, before) = (&picking.runner, run_id(1), starts());
            let away = PortError::new(PortErrorKind::Unavailable, "away");
            assert_eq!(picking.submit(None), Err(away));
            let free = runner.poll(id, task()).map_err(|error| error.kind());
            assert_eq!(free, Err(PortErrorKind::Refused));
            assert!(super::lock(&runner.starts).reaper.is_none() && starts() == before);
            assert_eq!(picking.submit(Some(child)), Ok(Submitted::New));
            assert_eq!(starts() - before, u32::from(child), "the id's one child");
            for stood in [RunPoll::Idle, RunPoll::Ended(RunEnd::Stopped)] {
                assert_eq!(picking.submit(None), Ok(Submitted::Duplicate));
                for other in others() {
                    let refused = runner.submit(id, other).map_err(|error| error.kind());
                    assert_eq!(refused, Err(PortErrorKind::Refused));
                }
                assert_eq!(runner.poll(id, task()), Ok(stood));
                assert_eq!(runner.stop(id, task()), Ok(()));
            }
            let asked = picking.asked.load(Ordering::SeqCst);
            assert_eq!((asked, starts() - before), (2, u32::from(child)));
        }
    }

    #[test]
    fn a_reaper_that_cannot_start_refuses_the_submit_of_a_child_alone() {
        let picking = Picking::new(PeerMove::Hang);
        let refused = refusing(|| picking.submit(Some(true)));
        assert!(reaper_refused(&refused), "{refused:?}");
        assert_eq!(refusing(|| picking.submit(Some(false))), Ok(Submitted::New));
    }

    #[test]
    fn a_peer_of_the_second_runner_is_ready_ahead_of_the_return_of_its_submit() {
        let (seq, request) = (1, RunRequest::WakeContext);
        let asks = PeerMove::Ask(request.clone());
        let exited = RunPoll::Ended(RunEnd::Exited);
        for (step, found) in [
            (asks, RunPoll::Asked { seq, request }),
            (PeerMove::Exit, exited),
        ] {
            let picking = Picking::new(step);
            let (own, (ready, words)) = (Arc::downgrade(&picking.runner), mpsc::channel());
            picking.runner.on_ready(move || {
                let runner = own.upgrade().expect("the case holds the runner");
                let word = (starts_are_free(&own), runner.poll(run_id(1), task()));
                let _ = ready.send((thread::current().id(), word));
            });
            assert_eq!(picking.submit(Some(false)), Ok(Submitted::New));
            let word = (thread::current().id(), (true, Ok(found)));
            assert_eq!(words.try_iter().collect::<Vec<_>>(), [word]);
        }
    }
}
