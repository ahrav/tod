//! The unit cases of `ports::runner`, which `runner.rs` loads as its test-only child module `tests`, so the
//! scripted peers of these cases stand under `tests/`.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier, Mutex, MutexGuard, PoisonError, Weak, mpsc};
use std::time::Duration;

use super::{
    ENDED_RUNS_KEPT, FIRST_RULE, InMemoryRunner, OVERLAP_RULE, PeerMove, RunEnd, RunEvent, RunPoll,
    Runner, ScriptedPeer, Submitted, SuiteScript, conformance, conformance_polls,
    released_together, submits_once, submits_overlapping,
};
use crate::port_error::{PortError, PortErrorKind};
use crate::records::{ContentHash, CorrelationId, TaskId, Timestamp};
use crate::run::{RunReply, RunRequest};

/// Checks an id under its lock, waits at a barrier of eight and inserts under the lock again, so all eight
/// overlapping callers see the id free and answer `New`.
struct SplitCheck {
    accepted: Mutex<BTreeSet<CorrelationId>>,
    hold: Barrier,
}

impl SplitCheck {
    fn submit(&self, correlation: CorrelationId) -> Result<Submitted, PortError> {
        let lock = || self.accepted.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = lock().contains(&correlation);
        self.hold.wait();
        lock().insert(correlation);
        if seen {
            Ok(Submitted::Duplicate)
        } else {
            Ok(Submitted::New)
        }
    }
}

fn id(millis: u64, draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(millis), draw).expect("a time inside the id range")
}

fn fresh_id() -> CorrelationId {
    id(0, 4)
}

fn task() -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range")
}

fn tasks() -> [TaskId; 2] {
    let other = TaskId::mint(Timestamp::from_millis(5), 2).expect("a time inside the id range");
    [task(), other]
}

/// The message of the panic that `run` raises.
fn panic_message(run: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(run)).expect_err("the rule panics");
    payload
        .downcast_ref::<String>()
        .expect("the rule panics with a formatted message")
        .clone()
}

#[test]
fn the_overlap_rule_fails_a_check_and_insert_under_two_locks() {
    let adapter = SplitCheck {
        accepted: Mutex::default(),
        hold: Barrier::new(8),
    };
    let message = panic_message(|| {
        submits_overlapping(
            &|correlation, (): ()| adapter.submit(correlation),
            fresh_id(),
            (),
        );
    });
    assert_eq!(
        message,
        format!("{OVERLAP_RULE}; 8 answered New and 0 Duplicate")
    );
}

#[test]
fn the_overlap_rule_passes_over_the_in_memory_runner() {
    let runner = InMemoryRunner::default();
    let made = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&made);
    runner.on_submit(Box::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        Box::new(Quiet)
    }));
    submits_overlapping(
        &|correlation, task| runner.submit(correlation, task),
        fresh_id(),
        task(),
    );
    assert_eq!(runner.runs(), vec![fresh_id()], "one run under the id");
    assert_eq!(
        made.load(Ordering::SeqCst),
        1,
        "overlapping submissions make one peer"
    );
}

/// Hangs from its start.
struct Quiet;

impl ScriptedPeer for Quiet {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        PeerMove::Hang
    }
}

/// Answers `Duplicate` for every id at or below the highest id it accepted.
#[derive(Default)]
struct HighWater(Mutex<Option<CorrelationId>>);

impl HighWater {
    fn submit(&self, correlation: CorrelationId) -> Result<Submitted, PortError> {
        let mut highest = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if highest.is_some_and(|highest| correlation <= highest) {
            return Ok(Submitted::Duplicate);
        }
        *highest = Some(correlation);
        Ok(Submitted::New)
    }
}

/// Keys an id by its low 80 bits, the draw, and so drops its time part.
#[derive(Default)]
struct LowBits(Mutex<BTreeSet<u128>>);

impl LowBits {
    fn submit(&self, correlation: CorrelationId) -> Result<Submitted, PortError> {
        let key = u128::from_be_bytes(correlation.to_bytes()) & ((1 << 80) - 1);
        let mut keys = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(if keys.insert(key) {
            Submitted::New
        } else {
            Submitted::Duplicate
        })
    }
}

#[test]
fn the_order_and_time_rules_fail_a_watermark_and_a_key_of_low_bits() {
    let rule = |place| format!("{FIRST_RULE}: first submission {place} of 4");
    let high = HighWater::default();
    let message = panic_message(|| {
        submits_once(&|correlation, _: u8| high.submit(correlation), [1, 2], 1);
    });
    assert!(
        message.contains(&rule(3)),
        "the middle draw after the high one: {message}"
    );
    let low = LowBits::default();
    let message = panic_message(|| {
        submits_once(&|correlation, _: u8| low.submit(correlation), [1, 2], 1);
    });
    assert!(
        message.contains(&rule(4)),
        "the id of another time part: {message}"
    );
}

/// Keeps the exact set of accepted ids and answers `Duplicate` for every id below the lowest one it accepted.
#[derive(Default)]
struct LowCut(Mutex<BTreeSet<CorrelationId>>);

impl LowCut {
    fn submit(&self, correlation: CorrelationId) -> Result<Submitted, PortError> {
        let mut ids = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let below = ids.first().is_some_and(|lowest| correlation < *lowest);
        Ok(if !below && ids.insert(correlation) {
            Submitted::New
        } else {
            Submitted::Duplicate
        })
    }
}

#[test]
fn the_submit_suite_runs_the_overlap_rule_below_its_lowest_id() {
    let low = LowCut::default();
    let message = panic_message(|| {
        submits_once(&|correlation, _: u8| low.submit(correlation), [1, 2], 1);
    });
    assert_eq!(
        message,
        format!("{OVERLAP_RULE}; 0 answered New and 8 Duplicate"),
        "the overlap's id lies below every id accepted before it"
    );
}

/// Records, at each drop while its runner lives, whether the runner's lock was free.
struct DropProbe {
    runner: Weak<InMemoryRunner>,
    free: Arc<Mutex<Vec<bool>>>,
}

impl Drop for DropProbe {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        if let Some(runner) = self.runner.upgrade() {
            let free = runner.state.try_lock().is_ok();
            self.free
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(free);
        }
    }
}

/// The lock observations of `free` so far.
fn seen(free: &Mutex<Vec<bool>>) -> Vec<bool> {
    free.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Calls back into its runner inside each move: it checks that the move runs with the lock released and that a
/// poll returns `Idle` meanwhile, makes the overlapping calls of a move, and stops its run inside the move that
/// follows answer 1, where it then returns `after_stop`.
struct Reentrant {
    runner: Weak<InMemoryRunner>,
    run: CorrelationId,
    task: TaskId,
    after_stop: PeerMove,
    _probe: DropProbe,
}

impl ScriptedPeer for Reentrant {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let runner = self.runner.upgrade().expect("the test holds the runner");
        assert!(
            runner.state.try_lock().is_ok(),
            "a move runs with the lock released"
        );
        assert_eq!(
            runner.poll(self.run, self.task),
            Ok(RunPoll::Idle),
            "a poll during a move is Idle"
        );
        if reply.is_none() {
            assert_eq!(
                runner.submit(self.run, self.task),
                Ok(Submitted::Duplicate),
                "a submission during the first move finds the run"
            );
            return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
        }
        let other = RunReply::Correlation(id(9, 0x20));
        assert_eq!(
            runner.answer(self.run, self.task, 1, other),
            Ok(()),
            "a repeat during the move delivers nothing"
        );
        assert_eq!(
            runner.stop(self.run, self.task),
            Ok(()),
            "stop during a move is Ok"
        );
        self.after_stop.clone()
    }
}

#[test]
fn a_stop_during_a_move_drops_the_move() {
    let moves = [
        PeerMove::Ask(RunRequest::ModelCall(vec![2])),
        PeerMove::Exit,
        PeerMove::Hang,
    ];
    for (draw, after_stop) in (1..).zip(moves) {
        stop_during_a_move(draw, after_stop);
    }
}

/// Runs one `Reentrant` peer under a fresh runner, id and task, whose move after answer 1 stops the run and
/// returns `after_stop`.
fn stop_during_a_move(draw: u128, after_stop: PeerMove) {
    let run = id(9, draw);
    let submitted =
        TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range");
    let runner = Arc::new(InMemoryRunner::default());
    let free = Arc::new(Mutex::new(Vec::new()));
    let (weak, dropped) = (Arc::downgrade(&runner), Arc::clone(&free));
    runner.on_submit(Box::new(move |given| {
        let runner = weak.upgrade().expect("the test holds the runner");
        assert!(
            runner.state.try_lock().is_ok(),
            "the factory runs with the lock released"
        );
        assert_eq!(given, submitted, "the factory receives the submitted task");
        assert_eq!(runner.runs(), vec![run], "the run stands accepted");
        Box::new(Reentrant {
            runner: Weak::clone(&weak),
            run,
            task: submitted,
            after_stop: after_stop.clone(),
            _probe: DropProbe {
                runner: Weak::clone(&weak),
                free: Arc::clone(&dropped),
            },
        })
    }));
    assert_eq!(
        runner.submit(run, submitted),
        Ok(Submitted::New),
        "a fresh id is new"
    );
    let first = RunPoll::Asked {
        seq: 1,
        request: RunRequest::ModelCall(Vec::new()),
    };
    assert_eq!(
        runner.poll(run, submitted),
        Ok(first),
        "the peer asks request 1"
    );
    let reply = RunReply::Correlation(id(9, 0x21));
    assert_eq!(
        runner.answer(run, submitted, 1, reply.clone()),
        Ok(()),
        "answer 1 is accepted"
    );
    assert_eq!(
        seen(&free),
        vec![true],
        "the runner drops the stopped run's peer with the lock released"
    );
    let stopped = RunPoll::Ended(RunEnd::Stopped);
    assert_eq!(
        runner.poll(run, submitted),
        Ok(stopped),
        "the stop during the move holds"
    );
    assert_eq!(runner.stop(run, submitted), Ok(()), "a second stop is Ok");
    assert_eq!(
        runner.log(run),
        vec![
            RunEvent::Asked(1),
            RunEvent::Answered(1, reply),
            RunEvent::Stopped,
            RunEvent::Ended(RunEnd::Stopped),
            RunEvent::Stopped,
        ],
        "one delivery, a Stopped for each stop and one end"
    );
}

#[test]
fn a_call_for_another_task_inside_a_runs_factory_is_refused() {
    let run = id(9, 4);
    let [owner, another] = tasks();
    let runner = Arc::new(InMemoryRunner::default());
    let made = Arc::new(Mutex::new(Vec::new()));
    let (weak, calls) = (Arc::downgrade(&runner), Arc::clone(&made));
    runner.on_submit(Box::new(move |_| {
        let runner = weak.upgrade().expect("the test holds the runner");
        let reply = RunReply::Correlation(id(9, 0x22));
        let kinds = [
            runner.submit(run, another).map(drop),
            runner.poll(run, another).map(drop),
            runner.answer(run, another, 1, reply),
            runner.stop(run, another),
        ]
        .map(|made| made.map_err(|error| error.kind()));
        calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(kinds);
        Box::new(Quiet)
    }));
    assert_eq!(
        runner.submit(run, owner),
        Ok(Submitted::New),
        "a fresh id is new"
    );
    assert_eq!(
        *made.lock().unwrap_or_else(PoisonError::into_inner),
        [Err(PortErrorKind::Refused); 4],
        "inside the run's factory, `submit`, `poll`, `answer` and `stop` for another task are Refused"
    );
    assert_eq!(
        runner.poll(run, owner),
        Ok(RunPoll::Idle),
        "the run lives on for its own task"
    );
    assert_eq!(runner.log(run), Vec::new(), "the refused calls log nothing");
}

struct StopsThenPanics {
    runner: Weak<InMemoryRunner>,
    run: CorrelationId,
}

impl ScriptedPeer for StopsThenPanics {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if reply.is_none() {
            return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
        }
        let runner = self.runner.upgrade().expect("the test holds the runner");
        assert!(
            runner.state.try_lock().is_ok(),
            "the callback runs with the lock released"
        );
        assert_eq!(
            runner.stop(self.run, task()),
            Ok(()),
            "stop during a move is Ok"
        );
        panic!("the peer panics after its stop");
    }
}

#[test]
fn a_peer_that_stops_its_run_and_panics_leaves_it_stopped() {
    let run = id(9, 0x50);
    let runner = Arc::new(InMemoryRunner::default());
    let weak = Arc::downgrade(&runner);
    runner.on_submit(Box::new(move |_| {
        Box::new(StopsThenPanics {
            runner: Weak::clone(&weak),
            run,
        })
    }));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New), "a fresh id");
    let first = RunPoll::Asked {
        seq: 1,
        request: RunRequest::ModelCall(Vec::new()),
    };
    assert_eq!(
        runner.poll(run, task()),
        Ok(first),
        "the peer asks request 1"
    );
    let panic = catch_unwind(AssertUnwindSafe(|| {
        runner.answer(run, task(), 1, RunReply::Stepped)
    }))
    .expect_err("the peer's panic leaves the answer");
    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"the peer panics after its stop"),
        "the peer's own panic"
    );
    assert_eq!(
        runner.poll(run, task()),
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the stop before the panic holds"
    );
}

#[test]
fn a_factory_that_stops_its_run_and_panics_leaves_it_stopped() {
    let run = id(9, 0x51);
    let runner = Arc::new(InMemoryRunner::default());
    let weak = Arc::downgrade(&runner);
    runner.on_submit(Box::new(move |_| {
        let runner = weak.upgrade().expect("the test holds the runner");
        assert!(
            runner.state.try_lock().is_ok(),
            "the callback runs with the lock released"
        );
        assert_eq!(
            runner.stop(run, task()),
            Ok(()),
            "stop inside the factory is Ok"
        );
        panic!("the factory panics after its stop");
    }));
    let panic = catch_unwind(AssertUnwindSafe(|| runner.submit(run, task())))
        .expect_err("the factory's panic leaves the submit");
    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"the factory panics after its stop"),
        "the factory's own panic"
    );
    assert_eq!(
        runner.poll(run, task()),
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the stop before the panic holds"
    );
    assert_eq!(
        runner.log(run),
        vec![RunEvent::Stopped, RunEvent::Ended(RunEnd::Stopped)],
        "one stop and one end"
    );
}

/// Hangs from its start and holds a probe of its drop.
struct Probed {
    _probe: DropProbe,
}

impl ScriptedPeer for Probed {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        PeerMove::Hang
    }
}

#[test]
fn a_replaced_factory_and_a_stopped_peer_drop_with_the_lock_released() {
    let runner = Arc::new(InMemoryRunner::default());
    let free = Arc::new(Mutex::new(Vec::new()));
    let peers = DropProbe {
        runner: Arc::downgrade(&runner),
        free: Arc::clone(&free),
    };
    runner.on_submit(Box::new(move |_| {
        Box::new(Probed {
            _probe: DropProbe {
                runner: Weak::clone(&peers.runner),
                free: Arc::clone(&peers.free),
            },
        })
    }));
    let run = id(9, 0x30);
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New), "a fresh id");
    assert_eq!(seen(&free), Vec::<bool>::new(), "the hanging peer stands");
    assert_eq!(runner.stop(run, task()), Ok(()), "stop on a live run is Ok");
    assert_eq!(
        seen(&free),
        vec![true],
        "stop drops the run's peer with the lock released"
    );
    runner.on_submit(Box::new(|_| Box::new(Quiet)));
    assert_eq!(
        seen(&free),
        vec![true, true],
        "the replaced factory drops its captures with the lock released"
    );
}

/// A sink that records, at each write, whether the runner's lock was free.
struct LockProbe<'a> {
    runner: &'a InMemoryRunner,
    free: Vec<bool>,
}

impl fmt::Write for LockProbe<'_> {
    fn write_str(&mut self, _text: &str) -> fmt::Result {
        self.free.push(self.runner.state.try_lock().is_ok());
        Ok(())
    }
}

#[test]
fn debug_writes_with_the_lock_released() {
    let runner = InMemoryRunner::default();
    let run = id(9, 0x40);
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New), "a fresh id");
    let mut sink = LockProbe {
        runner: &runner,
        free: Vec::new(),
    };
    write!(sink, "{runner:?}").expect("the sink takes every write");
    assert!(
        !sink.free.is_empty() && sink.free.iter().all(|free| *free),
        "every write of the formatter runs with the lock released: {:?}",
        sink.free
    );
    assert_eq!(
        format!("{runner:?}"),
        format!(
            "InMemoryRunner {{ runs: [{run:?}], has_factory: false, armed: Armed {{ submit_dropped: None, \
             submit_applied: None, answer: None }}, .. }}"
        ),
        "the Debug shows the accepted ids, the factory flag and the armed failures"
    );
}

#[test]
fn the_poll_suite_panics_at_its_idle_bound() {
    // With no factory set, every run's peer hangs from its start, so every poll is Idle.
    let runner = InMemoryRunner::default();
    let paces = Cell::new(0);
    let message = panic_message(|| {
        conformance_polls(
            &runner,
            &|_| {},
            &|| {
                paces.set(paces.get() + 1);
                assert!(paces.get() < 3, "the suite paces below its idle bound");
            },
            3,
            tasks(),
            1,
        );
    });
    assert_eq!(
        message,
        "3 idle polls passed while the suite waited for a request or an end"
    );
    assert_eq!(
        paces.get(),
        2,
        "the suite paces after each idle poll below the bound"
    );
}

#[test]
fn the_poll_suite_refuses_one_task_twice_ahead_of_its_first_call() {
    let runner = InMemoryRunner::default();
    let armed = Cell::new(0);
    let message = panic_message(|| {
        conformance_polls(
            &runner,
            &|_| armed.set(armed.get() + 1),
            &|| {},
            3,
            [task(); 2],
            1,
        );
    });
    assert!(
        message
            .starts_with("assertion `left != right` failed: the caller passes two distinct tasks"),
        "the suite names the caller's equal tasks: {message}"
    );
    assert_eq!(
        (armed.get(), runner.runs()),
        (0, Vec::new()),
        "the suite arms no peer and submits nothing"
    );
}

/// Plays the script that `conformance_polls` arms a run with.
struct Script {
    script: SuiteScript,
    replies: u32,
    first: Option<CorrelationId>,
}

impl ScriptedPeer for Script {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
        };
        self.replies += 1;
        match (self.script, reply) {
            (SuiteScript::Echo { asks }, RunReply::Correlation(id)) => {
                let first = *self.first.get_or_insert(*id);
                if self.replies == asks && *id == first {
                    return PeerMove::Exit;
                }
                let digest = ContentHash::of(&id.to_bytes());
                PeerMove::Ask(RunRequest::ModelCall(digest.as_bytes().to_vec()))
            }
            (SuiteScript::Echo { .. } | SuiteScript::AskThenHang, _) => PeerMove::Hang,
        }
    }
}

/// One broken poll rule of a `Wrong` runner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// A hand-over counts as an answer, so the next poll hands over request 2 before answer 1.
    HandOverAnswers,
    /// A repeated `submit` starts a fresh peer under the id and answers `Duplicate`.
    DuplicateRestarts,
    /// A poll under an accepted id reads the run accepted last.
    PollsTheLatestRun,
    /// A `stop` ends every accepted run.
    StopsEveryRun,
    StopOfALiveRunStopsEveryRun,
    StopOfAnAskingRunStopsEveryRun,
    /// A `stop` of a run that an earlier `stop` named ends every accepted run.
    SecondStopStopsEveryRun,
    /// After a `stop`, an answer under an answered number returns `Ok`.
    AnswersAfterAStop,
    /// After a second `stop`, a stopped run polls `Ended(Exited)`.
    SecondStopExits,
    /// An answer under number 0 returns `Ok`.
    AnswersNumberZero,
    /// The call under an id that no submission named fails with `Unavailable`.
    FreeIdIsUnavailable(Call),
    /// If a submission exists, the call under a free id calls `stop` on the most recently submitted run.
    FreeIdCallStopsTheLatestRun(Call),
    /// After an answer under a free id and a later submission of that id, an answer with the same number fails
    /// with `Refused`.
    RefusedAnswerClosesItsNumber,
    /// After an answer under a free id and a later submission of that id, an answer with the same number
    /// returns `Ok` before the reply reaches the peer, so the request stays outstanding.
    RefusedAnswerCountsAsAnswered,
    ThirdReplyIsAnotherId,
    ThirdReplyIsStepped,
    /// When the named run has request `seq` outstanding, the last such run in `Seen::runs` receives the reply.
    AnswersTheLatestAsker,
    /// When the named run has request `seq` outstanding, the first such run in `Seen::runs` receives the reply.
    AnswersTheOldestAsker,
    /// When the named run has request `seq` outstanding, every such run in `Seen::runs` receives the reply.
    AnswersEveryAsker,
    /// A repeated `stop` of one id returns `Ok` and keeps the run's state.
    RepeatedStopKeepsTheRun,
    /// A fresh `submit` ends every accepted run whose log ends with an accepted answer: a live run that polls
    /// `Idle`.
    FreshSubmitEndsIdleRuns,
    /// A poll that returns `Idle` stops its run, so the run's next poll returns `Ended(Stopped)`.
    IdlePollStopsItsRun,
    /// A poll of an idle run directly after an `Idle` poll of the same id returns the outstanding request of
    /// another run, if another run has one.
    SecondIdlePollReadsAnAsker,
    /// As `SecondIdlePollReadsAnAsker`, where the other run was submitted before the polled one.
    SecondIdlePollReadsAnOlderAsker,
    /// A poll of a run with an outstanding request returns `Idle` when the latest call was an `Idle` poll of
    /// another id.
    IdlePollOfAnotherIdHidesARequest,
    /// As `IdlePollOfAnotherIdHidesARequest`, where the id of that `Idle` poll was submitted after the polled id.
    IdlePollOfANewerIdHidesARequest,
    /// A repeated `submit` of a run in the state `Repeated`, while another accepted run's log ends with an
    /// accepted answer, harms the run that `Harms` names.
    RepeatBesideAnIdleRun(Repeated, Harms),
}

/// The state of the repeated run under `Fault::RepeatBesideAnIdleRun`: its log ends with `Asked`, or holds
/// `Ended(Exited)` or `Ended(Stopped)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repeated {
    Asking,
    Exited,
    Stopped,
}

/// The run that `Fault::RepeatBesideAnIdleRun` harms: it stops each idle run, or it stops an asking repeated
/// run and restarts an ended one under a fresh inner id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Harms {
    TheIdleRun,
    TheRepeatedRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Poll,
    Answer,
    Stop,
}

/// The in-memory runner with the rule `fault` broken; with `None` it passes every call through.
struct Wrong {
    inner: InMemoryRunner,
    fault: Option<Fault>,
    seen: Mutex<Seen>,
}

/// The calls a `Wrong` runner saw.
#[derive(Default)]
struct Seen {
    /// Each submitted id with the inner id that runs it, in the order of submission.
    runs: Vec<(CorrelationId, CorrelationId)>,
    restarts: u128,
    stops: Vec<CorrelationId>,
    answered: Vec<(CorrelationId, u64)>,
    /// `free_answers` retains the `(run, seq)` pairs of answers under a free id, so a fault matches a later
    /// answer to an earlier one.
    free_answers: Vec<(CorrelationId, u64)>,
    /// The id of the latest call, if that call was a poll that returned `Idle`.
    idle_poll: Option<CorrelationId>,
}

impl Wrong {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The inner id that runs `run`: its latest submission, or `run` itself where no submission named it. A
    /// poll under `PollsTheLatestRun` reads the latest submission of any id.
    fn target(&self, run: CorrelationId, polling: bool) -> CorrelationId {
        let seen = self.seen();
        let own = seen.runs.iter().rev().find(|(outer, _)| *outer == run);
        match (own, seen.runs.last()) {
            (Some(_), Some((_, latest)))
                if polling && self.fault == Some(Fault::PollsTheLatestRun) =>
            {
                *latest
            }
            (Some((_, inner)), _) => *inner,
            _ => run,
        }
    }

    fn named(&self, run: CorrelationId) -> bool {
        self.seen().runs.iter().any(|(outer, _)| *outer == run)
    }

    fn free_id(&self, call: Call, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        if self.named(run) {
            return Ok(());
        }
        let latest = self.seen().runs.last().map(|(_, inner)| *inner);
        match (self.fault, latest) {
            (Some(Fault::FreeIdIsUnavailable(failed)), _) if failed == call => {
                Err(PortError::new(PortErrorKind::Unavailable, "no run"))
            }
            (Some(Fault::FreeIdCallStopsTheLatestRun(leaks)), Some(latest)) if leaks == call => {
                let _ = self.inner.stop(latest, task);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The inner ids of `Seen::runs`, in the order of submission.
    fn inner_ids(&self) -> Vec<CorrelationId> {
        self.seen().runs.iter().map(|(_, inner)| *inner).collect()
    }

    fn last_event(&self, inner: CorrelationId) -> Option<RunEvent> {
        self.inner.log(inner).last().cloned()
    }

    fn asks(&self, inner: CorrelationId) -> bool {
        matches!(self.last_event(inner), Some(RunEvent::Asked(_)))
    }

    /// Under `AnswersTheLatestAsker`, `AnswersTheOldestAsker` and `AnswersEveryAsker`, when the inner run `own`
    /// has request `seq` outstanding, `askers` returns the inner ids that have it outstanding, in `Seen::runs`
    /// order.
    fn askers(&self, own: CorrelationId, seq: u64) -> Vec<CorrelationId> {
        let asks = |inner: CorrelationId| self.last_event(inner) == Some(RunEvent::Asked(seq));
        let strays = matches!(
            self.fault,
            Some(
                Fault::AnswersTheLatestAsker
                    | Fault::AnswersTheOldestAsker
                    | Fault::AnswersEveryAsker
            )
        );
        if !strays || !asks(own) {
            return Vec::new();
        }
        self.inner_ids()
            .into_iter()
            .filter(|inner| asks(*inner))
            .collect()
    }

    /// The first run in `Seen::runs`, or the first one submitted before `own` where `older` holds, whose log
    /// ends with `Asked`.
    fn another_asker(&self, own: CorrelationId, older: bool) -> Option<CorrelationId> {
        let inner_ids = self.inner_ids();
        let before_own = inner_ids.iter().take_while(|inner| **inner != own).count();
        let candidates = if older {
            &inner_ids[..before_own]
        } else {
            &inner_ids[..]
        };
        candidates
            .iter()
            .copied()
            .find(|inner| *inner != own && self.asks(*inner))
    }

    /// Whether `later` was submitted after `earlier`, both outer ids.
    fn submitted_after(&self, later: CorrelationId, earlier: CorrelationId) -> bool {
        let seen = self.seen();
        let place = |id: CorrelationId| seen.runs.iter().position(|(outer, _)| *outer == id);
        matches!((place(later), place(earlier)), (Some(later), Some(earlier)) if later > earlier)
    }

    /// The inner runs whose logs end with an accepted answer: the idle live runs.
    fn idle_runs(&self) -> Vec<CorrelationId> {
        self.inner_ids()
            .into_iter()
            .filter(|inner| matches!(self.last_event(*inner), Some(RunEvent::Answered(..))))
            .collect()
    }

    /// Under `RepeatBesideAnIdleRun`, for a repeated `submit` of `run`, the harm of the fault where the repeated
    /// run is in the fault's state and another run is idle.
    fn repeat_harms(&self, run: CorrelationId) -> Option<Harms> {
        let Some(Fault::RepeatBesideAnIdleRun(state, harms)) = self.fault else {
            return None;
        };
        if !self.named(run) {
            return None;
        }
        let inner = self.target(run, false);
        let log = self.inner.log(inner);
        let in_state = match state {
            Repeated::Asking => self.asks(inner),
            Repeated::Exited => log.contains(&RunEvent::Ended(RunEnd::Exited)),
            Repeated::Stopped => log.contains(&RunEvent::Ended(RunEnd::Stopped)),
        };
        let beside = self.idle_runs().into_iter().any(|idle| idle != inner);
        (in_state && beside).then_some(harms)
    }
}

impl Runner for Wrong {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        let harmed_restart = match self.repeat_harms(correlation) {
            Some(Harms::TheIdleRun) => {
                for idle in self.idle_runs() {
                    let _ = self.inner.stop(idle, task);
                }
                false
            }
            Some(Harms::TheRepeatedRun) => {
                let repeated = self.target(correlation, false);
                let asking = self.asks(repeated);
                if asking {
                    let _ = self.inner.stop(repeated, task);
                }
                !asking
            }
            None => false,
        };
        let mut seen = self.seen();
        seen.idle_poll = None;
        let known = seen.runs.iter().any(|(outer, _)| *outer == correlation);
        let restarts = known && (self.fault == Some(Fault::DuplicateRestarts) || harmed_restart);
        let inner = if restarts {
            seen.restarts += 1;
            id(7, seen.restarts)
        } else {
            correlation
        };
        if restarts || !known {
            seen.runs.push((correlation, inner));
        }
        drop(seen);
        if !known && self.fault == Some(Fault::FreshSubmitEndsIdleRuns) {
            for idle in self.idle_runs() {
                let _ = self.inner.stop(idle, task);
            }
        }
        let answer = self.inner.submit(inner, task)?;
        Ok(if known { Submitted::Duplicate } else { answer })
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        let idle_before = self.seen().idle_poll.take();
        let repeats = idle_before == Some(run);
        let switched = idle_before.is_some() && !repeats;
        self.free_id(Call::Poll, run, task)?;
        let target = self.target(run, true);
        let polled = self.inner.poll(target, task)?;
        let hides = match self.fault {
            Some(Fault::IdlePollOfAnotherIdHidesARequest) => switched,
            Some(Fault::IdlePollOfANewerIdHidesARequest) => {
                idle_before.is_some_and(|idle| self.submitted_after(idle, run))
            }
            _ => false,
        };
        let shown = if hides && matches!(polled, RunPoll::Asked { .. }) {
            RunPoll::Idle
        } else {
            polled
        };
        match (self.fault, &shown) {
            (Some(Fault::HandOverAnswers), RunPoll::Asked { seq, .. }) => {
                let _ = self
                    .inner
                    .answer(target, task, *seq, RunReply::Correlation(run));
            }
            (Some(Fault::SecondStopExits), RunPoll::Ended(RunEnd::Stopped)) => {
                let stops = self.seen().stops.iter().filter(|id| **id == run).count();
                if stops > 1 {
                    return Ok(RunPoll::Ended(RunEnd::Exited));
                }
            }
            (Some(Fault::IdlePollStopsItsRun), RunPoll::Idle) => {
                let _ = self.inner.stop(target, task);
            }
            (
                Some(
                    fault @ (Fault::SecondIdlePollReadsAnAsker
                    | Fault::SecondIdlePollReadsAnOlderAsker),
                ),
                RunPoll::Idle,
            ) if repeats => {
                let older = fault == Fault::SecondIdlePollReadsAnOlderAsker;
                if let Some(asker) = self.another_asker(target, older) {
                    return self.inner.poll(asker, task);
                }
            }
            _ => {}
        }
        if shown == RunPoll::Idle {
            self.seen().idle_poll = Some(run);
        }
        Ok(shown)
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        self.seen().idle_poll = None;
        self.free_id(Call::Answer, run, task)?;
        let named = self.named(run);
        let refused_before = self.seen().free_answers.contains(&(run, seq));
        match self.fault {
            Some(Fault::RefusedAnswerClosesItsNumber) if named && refused_before => {
                return Err(PortError::new(PortErrorKind::Refused, "a closed number"));
            }
            Some(Fault::RefusedAnswerCountsAsAnswered) if named && refused_before => return Ok(()),
            _ if !named => self.seen().free_answers.push((run, seq)),
            _ => {}
        }
        if self.fault == Some(Fault::AnswersNumberZero) && seq == 0 {
            return Ok(());
        }
        let reply = match self.fault {
            Some(Fault::ThirdReplyIsAnotherId) if seq == 3 => RunReply::Correlation(id(9, 99)),
            Some(Fault::ThirdReplyIsStepped) if seq == 3 => RunReply::Stepped,
            _ => reply,
        };
        let own = self.target(run, false);
        let askers = self.askers(own, seq);
        if self.fault == Some(Fault::AnswersEveryAsker) {
            for other in askers.iter().filter(|asker| **asker != own) {
                let _ = self.inner.answer(*other, task, seq, reply.clone());
            }
        }
        let target = match (self.fault, askers.first(), askers.last()) {
            (Some(Fault::AnswersTheOldestAsker), Some(oldest), _) => *oldest,
            (Some(Fault::AnswersTheLatestAsker), _, Some(latest)) => *latest,
            _ => own,
        };
        let result = self.inner.answer(target, task, seq, reply);
        let mut seen = self.seen();
        let answered = seen.answered.contains(&(run, seq));
        if result.is_ok() && !answered {
            seen.answered.push((run, seq));
        }
        if self.fault == Some(Fault::AnswersAfterAStop) && answered && seen.stops.contains(&run) {
            return Ok(());
        }
        result
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        self.seen().idle_poll = None;
        self.free_id(Call::Stop, run, task)?;
        let repeated = {
            let mut seen = self.seen();
            let repeated = seen.stops.contains(&run);
            seen.stops.push(run);
            repeated
        };
        if repeated && self.fault == Some(Fault::RepeatedStopKeepsTheRun) {
            return Ok(());
        }
        let target = self.target(run, false);
        let every = match self.fault {
            Some(Fault::StopsEveryRun) => true,
            Some(Fault::StopOfALiveRunStopsEveryRun) => {
                let ended = |event: &RunEvent| matches!(event, RunEvent::Ended(_));
                !self.inner.log(target).iter().any(ended)
            }
            Some(Fault::StopOfAnAskingRunStopsEveryRun) => self.asks(target),
            Some(Fault::SecondStopStopsEveryRun) => repeated,
            _ => false,
        };
        if every {
            for inner in self.inner_ids() {
                let _ = self.inner.stop(inner, task);
            }
        }
        self.inner.stop(target, task)
    }
}

/// Runs `conformance_polls` over a `Wrong` runner with `fault`, with each run's peer playing its script.
fn polls_over(fault: Option<Fault>) {
    let wrong = Wrong {
        inner: InMemoryRunner::default(),
        fault,
        seen: Mutex::default(),
    };
    let arm = |script| {
        wrong.inner.on_submit(Box::new(move |_| peer(script)));
    };
    conformance_polls(&wrong, &arm, &|| {}, 1, tasks(), 1);
}

/// Checks that the poll suite panics over a runner with `fault`, at the assertion whose message is `rule`.
fn the_poll_suite_fails(fault: Fault, rule: &str) {
    let message = panic_message(|| polls_over(Some(fault)));
    assert!(
        message.contains(rule),
        "{fault:?} fails the suite at its rule: {message}"
    );
}

#[test]
fn the_poll_suite_passes_over_a_runner_that_breaks_no_rule() {
    polls_over(None);
}

#[test]
fn the_poll_suite_fails_the_two_falsifiers_of_its_property() {
    the_poll_suite_fails(
        Fault::HandOverAnswers,
        "every poll returns the outstanding request again, equal",
    );
    the_poll_suite_fails(
        Fault::DuplicateRestarts,
        "the repeated submit restarts nothing: request 2 stays outstanding",
    );
}

#[test]
fn the_poll_suite_fails_a_call_that_reaches_another_run() {
    the_poll_suite_fails(
        Fault::PollsTheLatestRun,
        "request 2 carries the digest of the first reply alone: it was delivered once",
    );
    the_poll_suite_fails(
        Fault::StopsEveryRun,
        "another run's answers, its end and the calls behind it leave this run's request outstanding",
    );
    the_poll_suite_fails(
        Fault::StopOfALiveRunStopsEveryRun,
        "a stop of another run leaves this run's request outstanding",
    );
    the_poll_suite_fails(
        Fault::SecondStopStopsEveryRun,
        "the calls under an ended run's id leave another run's request outstanding",
    );
}

#[test]
fn the_poll_suite_fails_a_stopped_run_that_answers_or_changes_its_cause() {
    the_poll_suite_fails(
        Fault::AnswersAfterAStop,
        "an answer under an answered number after a stop is Refused: Ok(())",
    );
    the_poll_suite_fails(
        Fault::SecondStopExits,
        "a second stop keeps the first cause",
    );
}

#[test]
fn the_poll_suite_fails_an_answer_under_number_zero() {
    the_poll_suite_fails(
        Fault::AnswersNumberZero,
        "an answer under a number that no poll handed over is Refused: Ok(())",
    );
}

fn the_poll_suite_fails_under_a_free_id(call: Call, refusal: &str, name: &str) {
    the_poll_suite_fails(
        Fault::FreeIdIsUnavailable(call),
        &format!("{refusal} under an id with no run is Refused: Err("),
    );
    the_poll_suite_fails(
        Fault::FreeIdCallStopsTheLatestRun(call),
        &format!("a refused {name} under a free id leaves another run's request outstanding"),
    );
}

#[test]
fn the_poll_suite_fails_a_poll_under_a_free_id_out_of_rule() {
    the_poll_suite_fails_under_a_free_id(Call::Poll, "a poll", "poll");
}

#[test]
fn the_poll_suite_fails_an_answer_under_a_free_id_out_of_rule() {
    the_poll_suite_fails_under_a_free_id(Call::Answer, "an answer", "answer");
}

#[test]
fn the_poll_suite_fails_a_stop_under_a_free_id_out_of_rule() {
    the_poll_suite_fails_under_a_free_id(Call::Stop, "a stop", "stop");
}

#[test]
fn the_poll_suite_fails_a_refused_answer_that_closes_its_number() {
    the_poll_suite_fails(
        Fault::RefusedAnswerClosesItsNumber,
        "the refused answer under the free id left number 1 open: answer 1 is accepted",
    );
}

#[test]
fn the_poll_suite_fails_a_refused_answer_that_counts_as_answered() {
    the_poll_suite_fails(
        Fault::RefusedAnswerCountsAsAnswered,
        "after its accepted answer the run polls Idle",
    );
}

#[test]
fn the_poll_suite_fails_a_last_reply_that_reaches_the_peer_as_another_id() {
    the_poll_suite_fails(
        Fault::ThirdReplyIsAnotherId,
        "the peer exits after its last reply",
    );
}

#[test]
fn the_poll_suite_fails_a_last_reply_that_reaches_the_peer_as_another_variant() {
    the_poll_suite_fails(
        Fault::ThirdReplyIsStepped,
        "1 idle polls passed while the suite waited for a request or an end",
    );
}

#[test]
fn the_poll_suite_fails_an_answer_that_reaches_another_asking_run() {
    the_poll_suite_fails(
        Fault::AnswersTheLatestAsker,
        "request 2 carries the digest of the first reply alone: it was delivered once",
    );
}

#[test]
fn the_poll_suite_fails_an_answer_that_reaches_the_oldest_asking_run() {
    the_poll_suite_fails(
        Fault::AnswersTheOldestAsker,
        "an answer to the newer of two asking runs leaves the older run's request outstanding",
    );
}

#[test]
fn the_poll_suite_fails_an_answer_that_reaches_every_asking_run() {
    the_poll_suite_fails(
        Fault::AnswersEveryAsker,
        "another run's answers, its end and the calls behind it leave this run's request outstanding",
    );
}

#[test]
fn the_poll_suite_fails_a_stop_that_keeps_the_run_after_a_refused_stop() {
    the_poll_suite_fails(
        Fault::RepeatedStopKeepsTheRun,
        "a stop under an id that an earlier stop was refused for ends its run",
    );
}

#[test]
fn the_poll_suite_fails_a_fresh_submit_that_ends_an_idle_live_run() {
    the_poll_suite_fails(
        Fault::FreshSubmitEndsIdleRuns,
        "a fresh submit and its run's request leave an idle live run Idle",
    );
}

#[test]
fn the_poll_suite_fails_a_stop_of_an_asking_run_that_ends_an_idle_live_run() {
    the_poll_suite_fails(
        Fault::StopOfAnAskingRunStopsEveryRun,
        "a stop of an asking run and the repeated submits behind it leave an idle live run Idle",
    );
}

#[test]
fn the_poll_suite_fails_an_idle_poll_that_stops_its_run() {
    the_poll_suite_fails(
        Fault::IdlePollStopsItsRun,
        "a live run that asks nothing new polls Idle",
    );
}

#[test]
fn the_poll_suite_fails_a_second_idle_poll_that_reads_another_asking_run() {
    the_poll_suite_fails(
        Fault::SecondIdlePollReadsAnAsker,
        "a fresh submit and its run's request leave an idle live run Idle",
    );
}

#[test]
fn the_poll_suite_fails_an_idle_poll_of_another_id_that_hides_a_request() {
    the_poll_suite_fails(
        Fault::IdlePollOfAnotherIdHidesARequest,
        "an Idle poll of another run leaves this run's request outstanding",
    );
}

#[test]
fn the_poll_suite_fails_a_second_idle_poll_that_reads_an_older_asking_run() {
    the_poll_suite_fails(
        Fault::SecondIdlePollReadsAnOlderAsker,
        "a second poll of an idle run beside an older asking run stays Idle",
    );
}

#[test]
fn the_poll_suite_fails_an_idle_poll_of_a_newer_id_that_hides_a_request() {
    the_poll_suite_fails(
        Fault::IdlePollOfANewerIdHidesARequest,
        "an Idle poll of a newer run leaves this run's request outstanding",
    );
}

#[test]
fn the_poll_suite_fails_a_repeated_submit_that_harms_a_run_beside_an_idle_run() {
    let cases = [
        (
            Repeated::Asking,
            Harms::TheIdleRun,
            "a repeated submit of an asking run leaves an idle live run Idle",
        ),
        (
            Repeated::Asking,
            Harms::TheRepeatedRun,
            "a repeated submit of an asking run beside an idle run leaves the repeated run's poll as it was",
        ),
        (
            Repeated::Exited,
            Harms::TheIdleRun,
            "a repeated submit of an exited run leaves an idle live run Idle",
        ),
        (
            Repeated::Exited,
            Harms::TheRepeatedRun,
            "a repeated submit of an exited run beside an idle run leaves the repeated run's poll as it was",
        ),
        (
            Repeated::Stopped,
            Harms::TheIdleRun,
            "a stop of an asking run and the repeated submits behind it leave an idle live run Idle",
        ),
        (
            Repeated::Stopped,
            Harms::TheRepeatedRun,
            "a repeated submit of a stopped run restarts nothing and keeps Stopped",
        ),
    ];
    for (state, harms, rule) in cases {
        the_poll_suite_fails(Fault::RepeatBesideAnIdleRun(state, harms), rule);
    }
}

#[test]
fn the_overlap_rule_ends_when_one_of_its_threads_fails_to_start() {
    let calls = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&calls);
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || {
        let message = panic_message(|| {
            released_together(
                8,
                &|index| {
                    if index == 7 {
                        Err(std::io::Error::other("injected eighth start failure"))
                    } else {
                        Ok(std::thread::Builder::new())
                    }
                },
                &|| {
                    counter.fetch_add(1, Ordering::SeqCst);
                },
            );
        });
        let _ = done.send(message);
    });
    let message = ended
        .recv_timeout(Duration::from_secs(30))
        .expect("the rule ends once a thread fails to start");
    assert!(
        message.starts_with("each thread of the overlap rule starts")
            && message.contains("injected eighth start failure"),
        "the rule panics with the eighth start's injected failure: {message}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "the seven started threads return before the barrier"
    );
}

#[test]
fn the_submit_suite_leaves_the_five_ids_of_its_doc_with_no_stop() {
    let runner = InMemoryRunner::default();
    let run: u64 = 7;
    conformance(&runner, tasks(), run);
    let minted = |millis, draw: u128| id(millis, (u128::from(run) << 16) | draw);
    let ids = vec![
        minted(0, 1),
        minted(0, 3),
        minted(0, 2),
        minted(1, 1),
        minted(0, 0),
    ];
    assert_eq!(runner.runs(), ids, "the five ids in their acceptance order");
    for accepted in ids {
        assert_eq!(
            runner.log(accepted),
            Vec::new(),
            "the suite calls no stop, so the run's log holds no Stopped"
        );
    }
}

/// Forgets an id once it answered `Duplicate` for it, so the id's next submission answers `New`.
#[derive(Default)]
struct Forgets(Mutex<BTreeSet<CorrelationId>>);

impl Forgets {
    fn submit(&self, correlation: CorrelationId) -> Result<Submitted, PortError> {
        let mut ids = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if ids.insert(correlation) {
            return Ok(Submitted::New);
        }
        ids.remove(&correlation);
        Ok(Submitted::Duplicate)
    }
}

#[test]
fn the_submit_suite_repeats_an_id_that_answered_duplicate() {
    let forgets = Forgets::default();
    let message = panic_message(|| {
        submits_once(&|correlation, _: u8| forgets.submit(correlation), [1, 2], 1);
    });
    assert!(
        message.contains(
            "a repeat under one correlation id answers Duplicate, with another request or the same one"
        ),
        "the second round of repeats: {message}"
    );
}

fn peer(script: SuiteScript) -> Box<dyn ScriptedPeer> {
    Box::new(Script {
        script,
        replies: 0,
        first: None,
    })
}

#[test]
fn a_runner_made_to_drop_ended_logs_empties_the_log_at_the_end_and_keeps_the_id() {
    let runner = InMemoryRunner::dropping_ended_logs();
    runner.on_submit(Box::new(|_| peer(SuiteScript::Echo { asks: 1 })));
    let capacity = |run| runner.lock().runs[&run].log.capacity();
    let refused = |detail| PortError::new(PortErrorKind::Refused, detail);
    let (run, reply) = (id(0, 1), RunReply::Correlation(id(0, 1)));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
    let asked = runner.poll(run, task());
    assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
    assert_eq!(runner.poll(run, task()), asked, "a repeat of the poll");
    assert_eq!(runner.log(run), [RunEvent::Asked(1)]);
    assert_eq!(runner.answer(run, task(), 1, reply.clone()), Ok(()));
    assert_eq!(runner.log(run), Vec::new(), "the exit empties the log");
    assert_eq!(capacity(run), 0, "the exit releases the log's list");
    assert_eq!(runner.runs(), [run]);
    assert_eq!(runner.poll(run, task()), Ok(RunPoll::Ended(RunEnd::Exited)));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::Duplicate));
    let answered = runner.answer(run, task(), 1, reply);
    assert_eq!(answered, Err(refused("the run has ended")));
    assert_eq!(runner.stop(run, task()), Ok(()));
    assert_eq!(runner.log(run), Vec::new(), "the stop logs nothing");
    assert_eq!(capacity(run), 0, "the stop leaves the list released");
    assert_eq!(runner.poll(run, task()), Ok(RunPoll::Ended(RunEnd::Exited)));
    let other = runner.poll(run, tasks()[1]);
    assert_eq!(other, Err(refused("no run of this task under this id")));

    let second = id(0, 2);
    assert_eq!(runner.submit(second, task()), Ok(Submitted::New));
    let asked = runner.poll(second, task());
    assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
    assert_eq!(runner.log(second), [RunEvent::Asked(1)]);
    assert_eq!(runner.stop(second, task()), Ok(()));
    let ended = runner.poll(second, task());
    assert_eq!(ended, Ok(RunPoll::Ended(RunEnd::Stopped)));
    assert_eq!(runner.log(second), Vec::new(), "the stop empties the log");
    assert_eq!(capacity(second), 0, "the stop releases the log's list");
    assert_eq!(runner.runs(), [run, second]);

    let third = id(0, 3);
    assert_eq!(runner.submit(third, task()), Ok(Submitted::New));
    assert_eq!(runner.stop(third, task()), Ok(()));
    let ended = runner.poll(third, task());
    assert_eq!(ended, Ok(RunPoll::Ended(RunEnd::Stopped)));
    assert_eq!(runner.log(third), Vec::new(), "the stop logs no end");
    assert_eq!(runner.runs(), [run, second, third]);

    runner.on_submit(Box::new(|_| Box::new(Exits)));
    let fourth = id(0, 4);
    assert_eq!(runner.submit(fourth, task()), Ok(Submitted::New));
    let ended = runner.poll(fourth, task());
    assert_eq!(ended, Ok(RunPoll::Ended(RunEnd::Exited)));
    assert_eq!(runner.log(fourth), Vec::new(), "the exit logs no end");
}

struct Exits;

impl ScriptedPeer for Exits {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        PeerMove::Exit
    }
}

struct StopsInItsMove {
    runner: Weak<InMemoryRunner>,
    run: CorrelationId,
    after_stop: PeerMove,
}

impl ScriptedPeer for StopsInItsMove {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
        };
        let runner = self.runner.upgrade().expect("the test holds the runner");
        let repeat = runner.answer(self.run, task(), 1, reply.clone());
        assert_eq!(repeat, Ok(()), "a repeat during the move");
        let live = [RunEvent::Asked(1), RunEvent::Answered(1, reply.clone())];
        assert_eq!(runner.log(self.run), live, "the live log ahead of the stop");
        assert_eq!(runner.stop(self.run, task()), Ok(()));
        assert!(runner.log(self.run).is_empty());
        assert_eq!(runner.lock().runs[&self.run].log.capacity(), 0);
        self.after_stop.clone()
    }
}

#[test]
fn a_stop_during_a_move_empties_the_log_of_a_runner_made_to_drop_ended_logs() {
    let moves = [
        PeerMove::Ask(RunRequest::ModelCall(vec![2])),
        PeerMove::Exit,
        PeerMove::Hang,
    ];
    for (draw, after_stop) in (1..).zip(moves) {
        let run = id(0, draw);
        let runner = Arc::new(InMemoryRunner::dropping_ended_logs());
        let weak = Arc::downgrade(&runner);
        runner.on_submit(Box::new(move |_| {
            Box::new(StopsInItsMove {
                runner: Weak::clone(&weak),
                run,
                after_stop: after_stop.clone(),
            })
        }));
        assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
        let asked = runner.poll(run, task());
        assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
        let reply = RunReply::Correlation(id(0, 0x21));
        assert_eq!(runner.answer(run, task(), 1, reply), Ok(()));
        let ended = runner.poll(run, task());
        assert_eq!(ended, Ok(RunPoll::Ended(RunEnd::Stopped)));
        assert_eq!(runner.log(run), Vec::new(), "the stop empties the log");
        let capacity = runner.lock().runs[&run].log.capacity();
        assert_eq!(capacity, 0, "the stop releases the log's list");
    }
}

#[test]
fn both_suites_pass_over_a_runner_made_to_drop_ended_logs() {
    let runner = InMemoryRunner::dropping_ended_logs();
    conformance(&runner, tasks(), 1);
    let arm = |script| runner.on_submit(Box::new(move |_| peer(script)));
    conformance_polls(&runner, &arm, &|| {}, 1, tasks(), 2);
}

const N: u128 = ENDED_RUNS_KEPT as u128;

/// Starts a hanging run under each id of `draws` and stops it.
#[track_caller]
fn stopped_behind(runner: &InMemoryRunner, draws: Range<u128>) {
    runner.on_submit(Box::new(|_| Box::new(Quiet)));
    for run in draws.map(|draw| id(1, draw)) {
        assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
        assert_eq!(runner.stop(run, task()), Ok(()));
    }
}

#[track_caller]
fn answers_as_ended(runner: &InMemoryRunner, run: CorrelationId, cause: RunEnd) {
    let refused = |detail| PortError::new(PortErrorKind::Refused, detail);
    let [owner, another] = tasks();
    assert_eq!(runner.submit(run, owner), Ok(Submitted::Duplicate));
    let foreign = Err(refused("no run of this task under this id"));
    assert_eq!(runner.submit(run, another), foreign);
    assert_eq!(runner.poll(run, owner), Ok(RunPoll::Ended(cause)));
    let answered = runner.answer(run, owner, 1, RunReply::Stepped);
    assert_eq!(answered, Err(refused("the run has ended")));
    assert_eq!(runner.stop(run, owner), Ok(()));
}

#[track_caller]
fn answers_as_free(runner: &InMemoryRunner, run: CorrelationId) {
    let refused = || PortError::new(PortErrorKind::Refused, "no run of this task under this id");
    assert_eq!(runner.poll(run, task()), Err(refused()));
    let answered = runner.answer(run, task(), 1, RunReply::Stepped);
    assert_eq!(answered, Err(refused()));
    assert_eq!(runner.stop(run, task()), Err(refused()));
}

#[test]
fn the_window_keeps_the_figure_of_its_decision() {
    assert_eq!(ENDED_RUNS_KEPT, 64, "a changed figure is a decision file");
}

#[test]
fn the_window_holds_each_live_run_and_the_last_ended_runs() {
    for (runner, dropped, window) in [
        (InMemoryRunner::dropping_ended_logs(), 3, ENDED_RUNS_KEPT),
        (InMemoryRunner::default(), 0, 0),
    ] {
        let bare = id(0, 3);
        assert_eq!(runner.submit(bare, task()), Ok(Submitted::New));
        let start = |run, make: fn() -> Box<dyn ScriptedPeer>| {
            runner.on_submit(Box::new(move |_| make()));
            assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
            runner.poll(run, task())
        };
        let (asking, idle) = (id(0, 1), id(0, 2));
        let asked = start(asking, || peer(SuiteScript::AskThenHang));
        assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
        assert_eq!(start(idle, || Box::new(Quiet)), Ok(RunPoll::Idle));

        assert_eq!(
            runner.stop(bare, task()),
            Ok(()),
            "a stop with no factory set"
        );
        let others: Vec<_> = (0..N + 2).map(|draw| id(1, draw)).collect();
        for (place, &run) in others.iter().enumerate() {
            let cause = match place % 4 {
                0 => {
                    start(run, || Box::new(Exits)).expect("the run exits in its submit");
                    RunEnd::Exited
                }
                1 => {
                    let asks = start(run, || peer(SuiteScript::Echo { asks: 1 }));
                    asks.expect("the run asks");
                    let reply = RunReply::Correlation(run);
                    assert_eq!(runner.answer(run, task(), 1, reply), Ok(()));
                    assert_eq!(runner.stop(run, task()), Ok(()), "a stop behind the exit");
                    RunEnd::Exited
                }
                2 => {
                    assert_eq!(start(run, || Box::new(Quiet)), Ok(RunPoll::Idle));
                    assert_eq!(runner.stop(run, task()), Ok(()), "a stop of an idle run");
                    RunEnd::Stopped
                }
                _ => {
                    let asks = start(run, || peer(SuiteScript::AskThenHang));
                    asks.expect("the run asks");
                    assert_eq!(runner.stop(run, task()), Ok(()), "a stop of an asking run");
                    RunEnd::Stopped
                }
            };
            assert_eq!(runner.poll(run, task()), Ok(RunPoll::Ended(cause)));
        }

        let ended = [&[bare], &others[..]].concat();
        let mut kept = [&[bare, asking, idle], &others[..]].concat();
        kept.retain(|run| !ended[..dropped].contains(run));
        assert_eq!(runner.runs(), kept, "the runner lists the runs it keeps");
        let held = {
            let state = runner.lock();
            (state.runs.len(), state.ended.len())
        };
        assert_eq!(held, (kept.len(), window));
        assert_eq!(runner.poll(asking, task()), asked, "the request stands");
        assert_eq!(runner.poll(idle, task()), Ok(RunPoll::Idle));
    }
}

#[test]
fn an_ended_run_answers_through_the_window_and_its_id_is_free_behind_it() {
    let runner = InMemoryRunner::dropping_ended_logs();
    let run = id(0, 1);
    runner.on_submit(Box::new(|_| peer(SuiteScript::Echo { asks: 1 })));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
    let asked = runner.poll(run, task());
    assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
    stopped_behind(&runner, 0..3);
    let reply = RunReply::Correlation(run);
    assert_eq!(runner.answer(run, task(), 1, reply), Ok(()));

    stopped_behind(&runner, 3..N + 2);
    answers_as_ended(&runner, run, RunEnd::Exited);
    stopped_behind(&runner, N + 2..N + 3);
    answers_as_free(&runner, run);

    let made = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&made);
    runner.on_submit(Box::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        peer(SuiteScript::AskThenHang)
    }));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
    assert_eq!(made.load(Ordering::SeqCst), 1, "one peer starts");
    assert_eq!(
        runner.poll(run, task()),
        asked,
        "a fresh run asks request 1"
    );
}

/// Stops its own run inside the move behind reply 1, then ends N + 1 other runs ahead of its return.
struct OutlastsTheWindow {
    runner: Weak<InMemoryRunner>,
    run: CorrelationId,
}

impl ScriptedPeer for OutlastsTheWindow {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if reply.is_some() {
            let runner = self.runner.upgrade().expect("the test holds the runner");
            assert_eq!(runner.stop(self.run, task()), Ok(()));
            stopped_behind(&runner, 0..N + 1);
        }
        PeerMove::Ask(RunRequest::ModelCall(Vec::new()))
    }
}

#[test]
fn a_run_stopped_inside_its_move_joins_the_window_at_the_moves_return() {
    let runner = Arc::new(InMemoryRunner::dropping_ended_logs());
    let run = id(0, 1);
    let weak = Arc::downgrade(&runner);
    runner.on_submit(Box::new(move |_| {
        Box::new(OutlastsTheWindow {
            runner: Weak::clone(&weak),
            run,
        })
    }));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
    let asked = runner.poll(run, task());
    assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
    assert_eq!(runner.answer(run, task(), 1, RunReply::Stepped), Ok(()));
    answers_as_ended(&runner, run, RunEnd::Stopped);
    stopped_behind(&runner, N + 1..2 * N);
    answers_as_ended(&runner, run, RunEnd::Stopped);
    stopped_behind(&runner, 2 * N..2 * N + 1);
    answers_as_free(&runner, run);
}

#[test]
fn a_run_stopped_inside_a_move_that_panics_keeps_its_entry_beside_a_full_window() {
    let runner = Arc::new(InMemoryRunner::dropping_ended_logs());
    let run = id(0, 1);
    let weak = Arc::downgrade(&runner);
    runner.on_submit(Box::new(move |_| {
        Box::new(StopsThenPanics {
            runner: Weak::clone(&weak),
            run,
        })
    }));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
    let asked = runner.poll(run, task());
    assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
    let panic = catch_unwind(AssertUnwindSafe(|| {
        runner.answer(run, task(), 1, RunReply::Stepped)
    }))
    .expect_err("the peer's panic leaves the answer");
    let message = panic.downcast_ref::<&str>();
    assert_eq!(message, Some(&"the peer panics after its stop"));
    stopped_behind(&runner, 0..N + 1);
    answers_as_ended(&runner, run, RunEnd::Stopped);
    assert_eq!(runner.runs().len(), ENDED_RUNS_KEPT + 1);
}

struct ExitsBehindItsOwnStop {
    runner: Weak<InMemoryRunner>,
    run: CorrelationId,
}

impl ScriptedPeer for ExitsBehindItsOwnStop {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if reply.is_none() {
            return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
        }
        let runner = self.runner.upgrade().expect("the test holds the runner");
        assert_eq!(runner.stop(self.run, task()), Ok(()));
        PeerMove::Exit
    }
}

#[test]
fn a_run_stopped_inside_a_move_that_exits_joins_the_window_once() {
    let runner = Arc::new(InMemoryRunner::dropping_ended_logs());
    let run = id(0, 1);
    let weak = Arc::downgrade(&runner);
    runner.on_submit(Box::new(move |_| {
        Box::new(ExitsBehindItsOwnStop {
            runner: Weak::clone(&weak),
            run,
        })
    }));
    assert_eq!(runner.submit(run, task()), Ok(Submitted::New));
    let asked = runner.poll(run, task());
    assert!(matches!(asked, Ok(RunPoll::Asked { seq: 1, .. })));
    assert_eq!(runner.answer(run, task(), 1, RunReply::Stepped), Ok(()));
    assert_eq!(runner.lock().ended.len(), 1, "one end is one join");
    stopped_behind(&runner, 0..N - 1);
    answers_as_ended(&runner, run, RunEnd::Stopped);
    stopped_behind(&runner, N - 1..N);
    answers_as_free(&runner, run);
}
