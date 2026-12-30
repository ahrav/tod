//! `Runner` starts a model session's run for a task under a correlation id; the host then polls the run for its
//! requests, answers them and stops the run through the same port. A run that its caller polls reports its end
//! through `poll`, so no wait stands under the run's id. `Submitted` states the repeat rule.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::{self, Debug};
use std::sync::{Arc, Barrier, Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{ContentHash, CorrelationId, TaskId, Timestamp};
use crate::run::{RunReply, RunRequest};

/// A runner may drop an ended run once it retains `ENDED_RUNS_KEPT` runs it recorded as ended later.
pub const ENDED_RUNS_KEPT: usize = 64;

/// What a successful submission under a correlation id did. `New`: this call accepted the work under the id.
/// `Duplicate`: an earlier call accepted work under the id, and this one starts nothing, whatever it carries. A
/// call that fails with `Unavailable` or `Refused` accepts nothing and changes nothing under the id: an id with no
/// accepted work stays free, and work an earlier call accepted, or may have accepted, stays as it was. After
/// `OutcomeUnknown` the work may or may not stand accepted, so a successful retry under the same id may answer
/// either. The rule holds within the acceptance history of one adapter value: a second value of the same adapter
/// starts with no accepted id, and a caller that moved to a fresh value or a fresh backend keeps the outcome
/// unknown.
///
/// A submission returns once the work is accepted and reports no completion: the completion arrives later as an
/// intake event that carries the same correlation id. `Runner` narrows this for a run that its caller polls,
/// which reports its end through `Runner::poll`. `Runner` also narrows the repeat rule by the task: under an id
/// whose accepted work belongs to another task than the call's, `Runner::submit` returns `Refused`.
/// The task check produces this refusal. A submission lost before the check can return `Unavailable` or
/// `OutcomeUnknown`.
/// `Runner::submit` applies the repeat rule to the runs that the runner keeps; the id of a run it dropped is free.
/// A `Runner::submit` that returns an error can have dropped an ended run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitted {
    New,
    Duplicate,
}

/// What `poll` found. `Asked` holds the outstanding request and its number; `Ended` holds the run's first cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunPoll {
    Idle,
    Asked { seq: u64, request: RunRequest },
    Ended(RunEnd),
}

/// Why a run ended. `Exited`: the peer exited or closed its channel between requests. `Stopped`: `stop` was
/// called. `Broken`: the peer sent what the adapter cannot judge, or the adapter refused a reply it cannot carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunEnd {
    Exited,
    Stopped,
    Broken,
}

/// The host drives one run for each accepted correlation id. `submit` accepts the work and starts one peer, and
/// the run belongs to the task of that call. `poll`, `answer` and `stop` act on a run that `submit` accepted for
/// the task they name; under an id with no accepted run each returns an error of kind `Refused` and changes
/// nothing. Under an id whose run belongs to another task than the call's, no call of `submit`, `poll`, `answer`
/// or `stop` succeeds and none changes the run: its next poll, its outstanding request and its end stay as they
/// were, and a call that the runner judged returns an error of kind `Refused`. A run that its caller polls
/// reports its end through `poll`: no wait stands under the run's id, and the completion that `Submitted` names
/// for the other submit ports takes the form of `RunPoll::Ended`.
///
/// A run counts as accepted until the runner drops it. The runner may drop an ended run once it retains
/// `ENDED_RUNS_KEPT` runs it recorded as ended later. The runner keeps every other run: a live run, and an ended run with
/// fewer later recorded ends.
///
/// Requests are numbered from 1 in the peer's order. A request is outstanding from the poll that first hands it
/// over until `answer` accepts a reply under its number, and every poll in between returns it again, equal. A
/// request the peer wrote ahead waits in the adapter until the one before it has an accepted answer. An end is
/// final while the runner keeps the run: every later successful `poll` returns the run's first cause, and every
/// later successful `submit` with the same `CorrelationId` returns `Submitted::Duplicate`.
pub trait Runner: Send + Sync {
    /// `submit` starts one run for `task` under `correlation` and returns without waiting for the run; see
    /// `Submitted` for the repeat rule. One id is one run while the runner keeps that run, and the run reports its
    /// end through `poll`.
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError>;

    /// `poll` never waits for a request: `Idle` while the run lives and the peer has asked nothing new, `Asked`
    /// with the outstanding request, or `Ended` with the first cause. An adapter whose run holds a process ends it
    /// inside the poll that first observes the end, and a poll beside another call's end returns with that end. A
    /// call that ends a process-backed run returns within one bound that the adapter states (10,000 ms for the
    /// child-process runner) and answers `Unavailable` where the reap has not finished by then; the adapter
    /// finishes the reap, and a later successful `poll` returns `RunPoll::Ended` while the runner keeps the run.
    /// `poll` returns only `Unavailable` or `Refused` errors.
    /// After the runner drops a run, `poll` on its `CorrelationId` returns an error of kind `Refused`.
    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError>;

    /// `answer` accepts `reply` for the outstanding request `seq` and returns `Ok`. The adapter hands an accepted
    /// reply to the peer once and in order while the run lives. An accepted reply that the peer has not read when
    /// the run ends may not reach the peer, even on `stop`.
    /// While the
    /// run lives, a repeat under a number that already has an accepted answer returns `Ok` and delivers nothing.
    /// A reply the adapter cannot carry, because it fails to encode or its encoded form passes
    /// `run::MAX_FRAME_BODY_LEN`, returns `Refused`, reaches the peer in no form and ends the run as `Broken`.
    /// Every other number, such as one that no poll handed over, and every number after the run ended, returns
    /// `Refused`. The in-memory runner carries every reply.
    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError>;

    /// `stop` ends a live run as `Stopped` and drops the run's unanswered request.
    /// If `run` holds accepted work of `task` when `stop` is called, every later successful poll of `run` returns
    /// `Idle` or `Ended` while the runner keeps the run, whatever that `stop` call returns.
    /// After `stop` returns `Ok`, a successful `poll` of that run returns `RunPoll::Ended` with the run's recorded end
    /// cause while the runner keeps the run.
    /// On an ended run that the runner keeps, `stop` keeps the first cause and returns `Ok` once any required
    /// cleanup is complete.
    /// For a process-backed run, `stop` returns with an end already at work and within the adapter's bound for a
    /// call that ends the run: where the killed process outlasts that bound, `stop` returns `Unavailable`, the
    /// adapter reaps the process with at most one kill across reap attempts, and a later successful `poll` returns
    /// `RunPoll::Ended` while the runner keeps the run. If the system refuses the
    /// kill, `stop` returns `Unavailable` and the process stays with the run; a later call sends the kill with no
    /// new grace, inside the adapter's bound for the kill and the reap.
    /// For an id with no accepted work, `stop` returns an error of kind `Refused` and the id stays free.
    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError>;
}

/// The program behind the in-memory runner, which a test scripts. The runner calls `next(None)` once inside
/// `submit` and `next(Some(reply))` inside each `answer` that delivers, each with the runner's lock released.
pub trait ScriptedPeer: Send {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove;
}

/// `Ask` hands the runner the peer's next request. `Exit` ends the run as `RunEnd::Exited`. `Hang` keeps the run
/// live with nothing asked until `stop` ends it.
/// The runner drops a move that returns after `stop` ended the run, and the cause stays `Stopped`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerMove {
    Ask(RunRequest),
    Exit,
    Hang,
}

/// The two scripts that `conformance_polls` arms a run with, which the caller's peer plays.
///
/// - `Echo`: request 1 is `RunRequest::ModelCall` with no bytes. The peer exits after reply number `asks` where
///   that reply is `RunReply::Correlation` with the id of reply 1. After every other reply `Correlation(id)`
///   the next request is `ModelCall` with the 32 bytes of `ContentHash::of(&id.to_bytes())`. After a reply of
///   another variant the peer stays live and idle.
/// - `AskThenHang`: request 1 is `Echo`'s request 1. After its reply the peer stays live and asks nothing more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuiteScript {
    Echo { asks: u32 },
    AskThenHang,
}

/// The call that `InMemoryRunner::fail_next` fails once. `SubmitDropped`: the submission accepts nothing.
/// `SubmitApplied`: the run is accepted and its peer made, and the call returns `OutcomeUnknown`. `Answer`: the
/// runner keeps the reply from the peer and the request stays outstanding. Each call has its own armed slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedCall {
    SubmitDropped,
    SubmitApplied,
    Answer,
}

/// One entry of `InMemoryRunner::log`. `Asked(n)` stands at request n's first hand-over. The runner logs
/// `Answered(n, reply)` when it accepts the reply, just before the peer's move receives it. `Stopped` stands
/// once for each `stop` call, and `Ended` stands once, when the first cause is set.
/// Each `stop` call under an accepted id for the run's task logs one `Stopped`; a refused `stop` returns ahead of
/// the log.
/// A runner made by `default()` logs the `Stopped` and `Ended` entries; a runner made by `dropping_ended_logs`
/// logs the `Asked` and `Answered` entries of a live run alone, and the run's end empties its log.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum RunEvent {
    Asked(u64),
    Answered(u64, RunReply),
    Stopped,
    Ended(RunEnd),
}

type MakePeer = dyn Fn(TaskId) -> Box<dyn ScriptedPeer> + Send + Sync;

/// Runs each accepted id's peer inside the calls that move it and starts no thread. With no factory set, every
/// run's peer hangs from its start. The check of an id and the record of its run are one critical section, so
/// overlapping submissions of one id make one peer; the factory, every `next` and every drop of a factory or a
/// peer run with the lock released. While a move runs and the run lives, a poll of that run returns `Idle`; a
/// `stop` during the move ends the run at once, and the runner drops what that move returns.
/// If a factory or a peer panics while its run lives, `poll` returns `Idle` until `stop` ends the run.
/// If a factory or a peer panics after a `stop` ended its run, `poll` returns `Ended(Stopped)`.
#[derive(Default)]
pub struct InMemoryRunner {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    make: Option<Arc<MakePeer>>,
    armed: Armed,
    order: Vec<CorrelationId>,
    runs: BTreeMap<CorrelationId, Run>,
    /// When set, a run's end empties its log and `keep_ended` records the run in `ended`.
    drops_ended_logs: bool,
    /// The ended runs that `keep_ended` recorded, oldest first.
    ended: VecDeque<CorrelationId>,
}

impl State {
    /// `stop` calls `keep_ended` for a run it ends between moves; `settle` calls it for a run that ended during its move.
    /// When `drops_ended_logs` is true, `keep_ended` appends each ended run to `ended` once, after `stop` or `settle`
    /// finishes reading the run's entry.
    fn keep_ended(&mut self, run: CorrelationId) {
        if !self.drops_ended_logs {
            return;
        }
        self.ended.push_back(run);
        if self.ended.len() > ENDED_RUNS_KEPT
            && let Some(oldest) = self.ended.pop_front()
        {
            self.runs.remove(&oldest);
            self.order.retain(|id| *id != oldest);
        }
    }
}

/// One armed failure for each `FailedCall`.
#[derive(Debug, Default, Clone, Copy)]
struct Armed {
    submit_dropped: Option<PortErrorKind>,
    submit_applied: Option<PortErrorKind>,
    answer: Option<PortErrorKind>,
}

impl Armed {
    fn of(&mut self, call: FailedCall) -> &mut Option<PortErrorKind> {
        match call {
            FailedCall::SubmitDropped => &mut self.submit_dropped,
            FailedCall::SubmitApplied => &mut self.submit_applied,
            FailedCall::Answer => &mut self.answer,
        }
    }
}

struct Run {
    /// The task of the `submit` that accepted the run.
    task: TaskId,
    /// The peer stands here between moves; a move takes it out, and an end drops it.
    peer: Option<Box<dyn ScriptedPeer>>,
    phase: Phase,
    /// The number of the peer's latest request.
    asked: u64,
    log: Vec<RunEvent>,
}

enum Phase {
    Moving,
    Live,
    /// Request `Run::asked` waits for its answer; `handed` turns true at its first hand-over.
    Asked {
        request: RunRequest,
        handed: bool,
    },
    Ended(RunEnd),
}

impl Run {
    /// While the run lives, the highest number with an accepted answer: every request but the waiting one has
    /// its answer.
    fn answered(&self) -> u64 {
        match self.phase {
            Phase::Asked { .. } => self.asked - 1,
            _ => self.asked,
        }
    }

    fn end(&mut self, cause: RunEnd, drops_log: bool) {
        self.phase = Phase::Ended(cause);
        if drops_log {
            self.log = Vec::new();
        } else {
            self.log.push(RunEvent::Ended(cause));
        }
    }
}

/// A free id and an id whose run another task owns get the same refusal.
fn run_of(
    runs: &mut BTreeMap<CorrelationId, Run>,
    correlation: CorrelationId,
    task: TaskId,
) -> Result<&mut Run, PortError> {
    runs.get_mut(&correlation)
        .filter(|run| run.task == task)
        .ok_or_else(|| PortError::new(PortErrorKind::Refused, "no run of this task under this id"))
}

impl InMemoryRunner {
    /// The runner drops each run's log when the run ends. It retains every live run and the last `ENDED_RUNS_KEPT` runs
    /// it recorded as ended.
    #[must_use]
    pub fn dropping_ended_logs() -> Self {
        let runner = Self::default();
        runner.lock().drops_ended_logs = true;
        runner
    }

    /// Sets the factory that makes the peer of each run submitted from this call on.
    pub fn on_submit(&self, make: Box<MakePeer>) {
        // The replaced factory's captures drop with the lock released.
        let replaced = self.lock().make.replace(Arc::from(make));
        drop(replaced);
    }

    /// Arms one failure of kind `kind` for the next `call`; arming a call again replaces its armed kind, and each
    /// `FailedCall` has its own slot. A submission under any id uses up an armed `SubmitDropped`. A submission
    /// that accepts a new run uses up an armed `SubmitApplied`, since that failure reports a run the call
    /// applied; a `Duplicate` applies nothing and leaves it armed. An answer to the outstanding request uses up
    /// an armed `Answer`. Each other call leaves the failure armed.
    ///
    /// # Panics
    ///
    /// Panics where `call` is `SubmitApplied` and `kind` is other than `OutcomeUnknown`, since an applied
    /// submission that reports a definite failure breaks the repeat rule.
    pub fn fail_next(&self, call: FailedCall, kind: PortErrorKind) {
        assert!(
            call != FailedCall::SubmitApplied || kind == PortErrorKind::OutcomeUnknown,
            "an applied submission fails with OutcomeUnknown alone"
        );
        *self.lock().armed.of(call) = Some(kind);
    }

    /// The runner returns its retained run ids in acceptance order.
    #[must_use]
    pub fn runs(&self) -> Vec<CorrelationId> {
        self.lock().order.clone()
    }

    /// The events of the run under `run` in their order; an id with no accepted run has an empty log.
    #[must_use]
    pub fn log(&self, run: CorrelationId) -> Vec<RunEvent> {
        self.lock()
            .runs
            .get(&run)
            .map(|run| run.log.clone())
            .unwrap_or_default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the move `step` of `correlation`'s run. Where `stop` ended the run while the move ran, the move
    /// is dropped. A peer whose run ended is dropped after the lock is released.
    fn settle(&self, correlation: CorrelationId, peer: Box<dyn ScriptedPeer>, step: PeerMove) {
        let ended_peer = {
            let mut state = self.lock();
            let drops_log = state.drops_ended_logs;
            let run = state
                .runs
                .get_mut(&correlation)
                .expect("a run keeps its record while its move runs");
            let ended_peer = match run.phase {
                Phase::Moving => match step {
                    PeerMove::Ask(request) => {
                        run.asked += 1;
                        run.phase = Phase::Asked {
                            request,
                            handed: false,
                        };
                        run.peer = Some(peer);
                        None
                    }
                    PeerMove::Hang => {
                        run.phase = Phase::Live;
                        run.peer = Some(peer);
                        None
                    }
                    PeerMove::Exit => {
                        run.end(RunEnd::Exited, drops_log);
                        Some(peer)
                    }
                },
                // `stop` ended the run while the move ran.
                Phase::Live | Phase::Asked { .. } | Phase::Ended(_) => Some(peer),
            };
            if matches!(run.phase, Phase::Ended(_)) {
                state.keep_ended(correlation);
            }
            ended_peer
        };
        drop(ended_peer);
    }
}

impl Debug for InMemoryRunner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // One snapshot under one guard; the formatter runs with the lock released.
        let (runs, has_factory, armed) = {
            let state = self.lock();
            (state.order.clone(), state.make.is_some(), state.armed)
        };
        f.debug_struct("InMemoryRunner")
            .field("runs", &runs)
            .field("has_factory", &has_factory)
            .field("armed", &armed)
            .finish_non_exhaustive()
    }
}

impl Runner for InMemoryRunner {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        let (make, applied) = {
            let mut state = self.lock();
            if let Some(kind) = state.armed.of(FailedCall::SubmitDropped).take() {
                return Err(PortError::new(
                    kind,
                    "the armed failure dropped the submission",
                ));
            }
            if state.runs.contains_key(&correlation) {
                return run_of(&mut state.runs, correlation, task).map(|_| Submitted::Duplicate);
            }
            let applied = state.armed.of(FailedCall::SubmitApplied).take();
            let make = state.make.clone();
            let phase = if make.is_some() {
                Phase::Moving
            } else {
                Phase::Live
            };
            state.order.push(correlation);
            let run = Run {
                task,
                peer: None,
                phase,
                asked: 0,
                log: Vec::new(),
            };
            state.runs.insert(correlation, run);
            (make, applied)
        };
        if let Some(make) = make {
            let mut peer = make(task);
            let step = peer.next(None);
            self.settle(correlation, peer, step);
        }
        match applied {
            Some(kind) => Err(PortError::new(kind, "the armed failure lost the answer")),
            None => Ok(Submitted::New),
        }
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        let mut state = self.lock();
        let run = run_of(&mut state.runs, run, task)?;
        Ok(match &mut run.phase {
            Phase::Moving | Phase::Live => RunPoll::Idle,
            Phase::Asked { request, handed } => {
                if !*handed {
                    *handed = true;
                    run.log.push(RunEvent::Asked(run.asked));
                }
                RunPoll::Asked {
                    seq: run.asked,
                    request: request.clone(),
                }
            }
            Phase::Ended(cause) => RunPoll::Ended(*cause),
        })
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        let mut peer = {
            let mut state = self.lock();
            let State { armed, runs, .. } = &mut *state;
            let run_record = run_of(runs, run, task)?;
            match run_record.phase {
                Phase::Ended(_) => {
                    return Err(PortError::new(PortErrorKind::Refused, "the run has ended"));
                }
                _ if (1..=run_record.answered()).contains(&seq) => return Ok(()),
                Phase::Asked { handed: true, .. } if seq == run_record.asked => {}
                _ => {
                    return Err(PortError::new(
                        PortErrorKind::Refused,
                        "no poll handed over a request under this number",
                    ));
                }
            }
            if let Some(kind) = armed.of(FailedCall::Answer).take() {
                return Err(PortError::new(kind, "the armed failure dropped the reply"));
            }
            run_record.phase = Phase::Moving;
            run_record.log.push(RunEvent::Answered(seq, reply.clone()));
            run_record
                .peer
                .take()
                .expect("a run with an outstanding request holds its peer")
        };
        let step = peer.next(Some(&reply));
        self.settle(run, peer, step);
        Ok(())
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        let peer = {
            let mut state = self.lock();
            let drops_log = state.drops_ended_logs;
            let record = run_of(&mut state.runs, run, task)?;
            if !drops_log {
                record.log.push(RunEvent::Stopped);
            }
            let joins = match record.phase {
                Phase::Live | Phase::Asked { .. } => {
                    record.end(RunEnd::Stopped, drops_log);
                    true
                }
                // When `stop` ends a run during a peer move, `settle` reads the run's entry before calling `keep_ended`.
                Phase::Moving => {
                    record.end(RunEnd::Stopped, drops_log);
                    false
                }
                Phase::Ended(_) => false,
            };
            let peer = record.peer.take();
            if joins {
                state.keep_ended(run);
            }
            peer
        };
        // The peer's destructor runs with the lock released.
        drop(peer);
        Ok(())
    }
}

/// The suite panics at the first broken rule. `tasks` are two distinct tasks the runner accepts a run for. Each
/// run the suite accepts belongs to `tasks[0]`: a repeat that names `tasks[0]` answers `Duplicate`, and a repeat
/// that names `tasks[1]` is `Refused` and leaves the id's next repeat for `tasks[0]` answering `Duplicate`. It
/// submits only under correlation ids it mints from `run`, so a caller over a shared runner passes a fresh `run`
/// for each call. The rules hold within one adapter value, so a caller checks their reach by passing the same
/// `run` to a second value, where every first submission answers `New`. The suite stops none of the five runs it
/// accepts, and each id stays accepted while its run lives and until the runner retains `ENDED_RUNS_KEPT` runs it
/// recorded as ended later; a runner may keep it longer. A run ends when its peer exits or the
/// caller calls `stop`.
/// The five ids are `CorrelationId::mint(Timestamp::from_millis(millis), (u128::from(run) << 16) | draw)`:
/// the draws 1, 3, 2 and 0 at 0 ms and the draw 1 at 1 ms.
pub fn conformance(runner: &dyn Runner, tasks: [TaskId; 2], run: u64) {
    let [first, _] = tasks;
    submits_once(
        &|correlation, task| {
            let submitted = runner.submit(correlation, task);
            if task == first {
                return submitted;
            }
            assert_refused(
                submitted,
                "a repeat under one correlation id for another task than the run's",
            );
            runner.submit(correlation, first)
        },
        tasks,
        run,
    );
}

/// The suite of the poll rules, which reaches `runner` through the trait alone. It panics at the first broken
/// rule.
///
/// It calls `arm` before each `submit` under a fresh id, five in all, so the caller arms that run's peer with a
/// script; every repeated `submit` goes unarmed. Where it waits for a request or an end, it calls `pace` after
/// each idle poll below the bound and panics at the `idle_bound`-th idle poll of one wait, so it names no clock. It
/// submits for `tasks[0]` under ids it mints at time 0 from `run` and the draws `0x4000` to `0x4003` and `0x4008`,
/// and it answers with ids of the draws `0x4004` to `0x4007`, where reply 3 repeats the id of reply 1; the caller
/// passes a `run` that is new to both suite functions on this adapter value. In steps 1 to 6, every `Runner` call
/// names `tasks[0]`.
///
/// It checks, in order: an `Echo { asks: 3 }` run hands over request 1 at every poll; `answer` under a number no
/// poll handed over is `Refused`, and a repeat of an answered number is `Ok` and delivers nothing; requests 2 and
/// 3 carry the digests of the first replies, and while request 2 is outstanding a repeated `submit` answers
/// `Duplicate` and a repeat of answer 1 is `Ok`, each leaving request 2 outstanding and equal; after the last
/// reply the run ends as `Exited` for good, refuses answers, takes `stop` and answers a repeated `submit` with
/// `Duplicate`.
/// The `Echo` run's requests 2 and 3 show that its own peer received replies 1 and 2 meanwhile.
/// After the `Echo` run ends as `Exited`, a poll of the first `AskThenHang` run returns request 1 again.
/// An `AskThenHang` run polls `Idle` after its answer and `Ended(Stopped)` after `stop`.
/// The first `AskThenHang` run and the `Echo` run both have request 1 outstanding when the `Echo` run receives
/// reply 1.
/// Submitting the second `AskThenHang` run keeps the answered first `AskThenHang` run `Idle` while the second
/// has request 1 outstanding.
/// The second `AskThenHang` run keeps request 1 outstanding while the first `AskThenHang` run polls `Idle`, stops,
/// rejects another `answer` for request 1, and remains `Stopped` after a second `stop`.
///
/// While the fourth id is free, `poll`, `answer` and `stop` under it each return `Refused` and leave request 1
/// outstanding on the second `AskThenHang` run. A `submit` under the fourth id then answers `New`; the run under
/// the fourth id and the second `AskThenHang` run then both have request 1 outstanding, and an answer to the
/// newer run leaves the older run's request outstanding. Consecutive `Idle` polls under the fourth id preserve
/// request 1 on the second `AskThenHang` run. Repeated submits of an asking run and of an exited run answer
/// `Duplicate` and leave the polls of both the repeated run and the idle run as they were; these polls read
/// reported states, so an asking run restarted to the same request 1 polls as it was. The second `AskThenHang` run,
/// stopped with request 1 outstanding, refuses its answer, and a repeated `submit` of a stopped run answers
/// `Duplicate` and keeps `Stopped`. On a normal return every run the suite accepted has ended.
/// The `stop` of the asking second `AskThenHang` run and the two repeated submits leave the run under the fourth
/// id live and idle until its own `stop`.
///
/// Step 7, last, submits a fifth run, `Echo { asks: 2 }` for `tasks[0]` under the draw `0x4008`. While request 1
/// is outstanding, while request 2 is outstanding and after the run ends as `Exited`, `submit`, `poll`, `answer`
/// and `stop` for `tasks[1]` each return `Refused` and leave the run's poll for `tasks[0]` as it was; that `answer`
/// names the request's number, 1, then 2, then 2 again, and carries the id of the draw `0x4005`. Request 2 carries
/// the digest of answer 1's id alone, and a repeated `submit` for `tasks[0]` then answers `Duplicate`.
pub fn conformance_polls(
    port: &dyn Runner,
    arm: &dyn Fn(SuiteScript),
    pace: &dyn Fn(),
    idle_bound: u32,
    tasks: [TaskId; 2],
    run: u64,
) {
    let [task, another] = tasks;
    assert_ne!(task, another, "the caller passes two distinct tasks");
    let runner = &AsTask { port, task };
    let id = |draw: u128| {
        CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
            .expect("time 0 lies inside the id range")
    };
    let [echo, hang, stopped, fresh] = [0x4000, 0x4001, 0x4002, 0x4003].map(id);
    let [r1, other, r2, other2] = [0x4004, 0x4005, 0x4006, 0x4007].map(id);
    let reply = RunReply::Correlation;
    let wait_for = |run| awaited(runner, run, pace, idle_bound);
    let first = RunPoll::Asked {
        seq: 1,
        request: RunRequest::ModelCall(Vec::new()),
    };
    // Arms a fresh run with `script` and submits it; every fresh submission answers `New`.
    let start = |script, run| {
        arm(script);
        assert_eq!(
            runner.submit(run, task),
            Ok(Submitted::New),
            "a fresh id is new"
        );
    };

    // Step 1: request 1 stays outstanding and equal.
    start(SuiteScript::Echo { asks: 3 }, echo);
    assert_refused(
        runner.answer(echo, 1, reply(other)),
        "an answer before any poll handed request 1 over",
    );
    assert_eq!(wait_for(echo), first, "the first request is number 1");
    for _ in 0..2 {
        assert_eq!(
            runner.poll(echo),
            Ok(first.clone()),
            "every poll returns the outstanding request again, equal"
        );
    }

    // `hang` has request 1 outstanding at each of the three accepted answers to `echo`.
    start(SuiteScript::AskThenHang, hang);
    assert_eq!(wait_for(hang), first, "the first request is number 1");

    // Step 2: numbers no poll handed over are refused, and a repeat delivers nothing.
    for seq in [2, 0] {
        assert_refused(
            runner.answer(echo, seq, reply(other)),
            "an answer under a number that no poll handed over",
        );
    }
    assert_eq!(
        runner.answer(echo, 1, reply(r1)),
        Ok(()),
        "answer 1 is accepted"
    );
    assert_eq!(
        runner.answer(echo, 1, reply(other)),
        Ok(()),
        "a repeat of an answered number is Ok while the run lives"
    );

    // Step 3: each request carries the digest of the reply delivered once.
    let second = echo_request(2, r1);
    assert_eq!(
        wait_for(echo),
        second,
        "request 2 carries the digest of the first reply alone: it was delivered once"
    );
    assert_eq!(
        runner.submit(echo, task),
        Ok(Submitted::Duplicate),
        "a repeated submit of a live run is Duplicate"
    );
    assert_eq!(
        runner.poll(echo),
        Ok(second.clone()),
        "the repeated submit restarts nothing: request 2 stays outstanding"
    );
    assert_eq!(
        runner.answer(echo, 1, reply(other)),
        Ok(()),
        "a repeat of an older answered number is Ok while a later request is outstanding"
    );
    assert_eq!(
        runner.poll(echo),
        Ok(second),
        "the repeat delivers nothing: request 2 stays outstanding"
    );
    assert_eq!(
        runner.answer(echo, 2, reply(r2)),
        Ok(()),
        "answer 2 is accepted"
    );
    assert_eq!(
        runner.answer(echo, 2, reply(other2)),
        Ok(()),
        "a repeat is Ok"
    );
    assert_eq!(
        runner.answer(echo, 1, reply(other2)),
        Ok(()),
        "a repeat of an older answered number is Ok"
    );
    assert_eq!(
        wait_for(echo),
        echo_request(3, r2),
        "request 3 carries the digest of the first reply to request 2 alone"
    );

    // Step 4: the end is final.
    assert_eq!(
        runner.answer(echo, 3, reply(r1)),
        Ok(()),
        "answer 3, which carries the id of reply 1, is accepted"
    );
    let exited = RunPoll::Ended(RunEnd::Exited);
    assert_eq!(
        wait_for(echo),
        exited,
        "the peer exits after its last reply"
    );
    assert_eq!(runner.poll(echo), Ok(exited.clone()), "an end stays");
    assert_refused(
        runner.answer(echo, 3, reply(other)),
        "an answer after the end",
    );
    assert_eq!(runner.stop(echo), Ok(()), "stop on an ended run is Ok");
    assert_eq!(
        runner.submit(echo, task),
        Ok(Submitted::Duplicate),
        "a repeated submit of an ended run is Duplicate"
    );
    assert_eq!(
        runner.poll(echo),
        Ok(exited.clone()),
        "the repeat restarts nothing and the first cause stays"
    );
    assert_eq!(
        runner.poll(hang),
        Ok(first.clone()),
        "another run's answers, its end and the calls behind it leave this run's request outstanding"
    );

    // Step 5: `hang` polls Idle after its answer until `stop` ends the run, and `stopped` ends with request 1
    // outstanding.
    let stopped_end = RunPoll::Ended(RunEnd::Stopped);
    assert_eq!(
        runner.answer(hang, 1, reply(r1)),
        Ok(()),
        "answer 1 is accepted"
    );
    for _ in 0..3 {
        assert_eq!(
            runner.poll(hang),
            Ok(RunPoll::Idle),
            "a live run that asks nothing new polls Idle"
        );
    }
    // `hang` still polls `Idle` after `stopped` issues request 1. `stopped` keeps request 1 outstanding
    // across the `Idle` polls, the `stop`, the refused `answer` and the repeated `stop` of `hang`.
    start(SuiteScript::AskThenHang, stopped);
    assert_eq!(wait_for(stopped), first, "the first request is number 1");
    for _ in 0..3 {
        assert_eq!(
            runner.poll(hang),
            Ok(RunPoll::Idle),
            "a fresh submit and its run's request leave an idle live run Idle"
        );
    }
    assert_eq!(
        runner.poll(stopped),
        Ok(first.clone()),
        "an Idle poll of another run leaves this run's request outstanding"
    );
    assert_eq!(runner.stop(hang), Ok(()), "stop on a live run is Ok");
    for _ in 0..2 {
        assert_eq!(
            runner.poll(hang),
            Ok(stopped_end.clone()),
            "a stopped run stays stopped"
        );
    }
    assert_eq!(
        runner.poll(stopped),
        Ok(first.clone()),
        "a stop of another run leaves this run's request outstanding"
    );
    assert_refused(
        runner.answer(hang, 1, reply(other)),
        "an answer under an answered number after a stop",
    );
    assert_eq!(runner.stop(hang), Ok(()), "a second stop is Ok");
    assert_eq!(
        runner.poll(hang),
        Ok(stopped_end.clone()),
        "a second stop keeps the first cause"
    );
    assert_eq!(
        runner.poll(stopped),
        Ok(first.clone()),
        "the calls under an ended run's id leave another run's request outstanding"
    );

    // Step 6, inside step 5: the runner refuses `poll`, `answer` and `stop` for the free id `fresh`.
    // Request 1 on `stopped` must remain outstanding after each refused call on `fresh`.
    let still_asked = |call: &str| {
        assert_eq!(
            runner.poll(stopped),
            Ok(first.clone()),
            "a refused {call} under a free id leaves another run's request outstanding"
        );
    };
    assert_refused(runner.poll(fresh), "a poll under an id with no run");
    still_asked("poll");
    assert_refused(
        runner.answer(fresh, 1, reply(r1)),
        "an answer under an id with no run",
    );
    still_asked("answer");
    assert_refused(runner.stop(fresh), "a stop under an id with no run");
    still_asked("stop");

    start(SuiteScript::AskThenHang, fresh);
    assert_eq!(
        wait_for(fresh),
        first,
        "the refused calls left the id free: its run hands over request 1"
    );
    // Both `stopped`, the older run, and `fresh` have request 1 outstanding when this answer arrives.
    assert_eq!(
        runner.answer(fresh, 1, reply(r1)),
        Ok(()),
        "the refused answer under the free id left number 1 open: answer 1 is accepted"
    );
    assert_eq!(
        runner.poll(stopped),
        Ok(first.clone()),
        "an answer to the newer of two asking runs leaves the older run's request outstanding"
    );
    assert_eq!(
        runner.poll(fresh),
        Ok(RunPoll::Idle),
        "after its accepted answer the run polls Idle"
    );
    assert_eq!(
        runner.poll(fresh),
        Ok(RunPoll::Idle),
        "a second poll of an idle run beside an older asking run stays Idle"
    );
    assert_eq!(
        runner.poll(stopped),
        Ok(first.clone()),
        "an Idle poll of a newer run leaves this run's request outstanding"
    );
    // A repeated `submit` of a live or an ended run leaves the polls of that run and of an idle live run as they
    // were.
    for (run, state, kind) in [
        (stopped, first.clone(), "an asking"),
        (echo, exited.clone(), "an exited"),
    ] {
        assert_eq!(
            runner.submit(run, task),
            Ok(Submitted::Duplicate),
            "a repeated submit of {kind} run is Duplicate"
        );
        assert_eq!(
            runner.poll(fresh),
            Ok(RunPoll::Idle),
            "a repeated submit of {kind} run leaves an idle live run Idle"
        );
        assert_eq!(
            runner.poll(run),
            Ok(state),
            "a repeated submit of {kind} run beside an idle run leaves the repeated run's poll as it was"
        );
    }

    // Step 5 (continued).
    assert_eq!(
        runner.stop(stopped),
        Ok(()),
        "stop with a request outstanding is Ok"
    );
    assert_eq!(
        runner.poll(stopped),
        Ok(stopped_end.clone()),
        "stop drops the outstanding request"
    );
    assert_refused(
        runner.answer(stopped, 1, reply(r1)),
        "an answer to a dropped request",
    );
    for run in [hang, stopped] {
        assert_eq!(
            runner.submit(run, task),
            Ok(Submitted::Duplicate),
            "a repeated submit of a stopped run is Duplicate"
        );
        assert_eq!(
            runner.poll(run),
            Ok(stopped_end.clone()),
            "a repeated submit of a stopped run restarts nothing and keeps Stopped"
        );
    }
    assert_eq!(
        runner.poll(fresh),
        Ok(RunPoll::Idle),
        "a stop of an asking run and the repeated submits behind it leave an idle live run Idle"
    );
    // After `stop` returned `Refused` for the free id, the caller stops the run later submitted under it.
    assert_eq!(runner.stop(fresh), Ok(()), "stop on a live run is Ok");
    assert_eq!(
        runner.poll(fresh),
        Ok(stopped_end),
        "a stop under an id that an earlier stop was refused for ends its run"
    );

    // Step 7: the run of `task` refuses each call for `another`, and each refusal leaves the run as it was.
    let owned = id(0x4008);
    let refused = |call: &str, made: Result<(), PortError>, polled: &RunPoll| {
        assert_refused(made, &format!("{call} for another task than the run's"));
        assert_eq!(
            runner.poll(owned).as_ref(),
            Ok(polled),
            "a refused {call} for another task leaves the run's poll as it was"
        );
    };
    let refused_for_another = |seq: u64, polled: &RunPoll| {
        refused("`submit`", port.submit(owned, another).map(drop), polled);
        refused("`poll`", port.poll(owned, another).map(drop), polled);
        let answered = port.answer(owned, another, seq, reply(other));
        refused("`answer`", answered, polled);
        refused("`stop`", port.stop(owned, another), polled);
    };
    start(SuiteScript::Echo { asks: 2 }, owned);
    assert_eq!(wait_for(owned), first, "the first request is number 1");
    refused_for_another(1, &first);
    assert_eq!(
        runner.answer(owned, 1, reply(r1)),
        Ok(()),
        "answer 1 is accepted"
    );
    let second = echo_request(2, r1);
    assert_eq!(
        wait_for(owned),
        second,
        "request 2 carries the digest of answer 1's id alone: the refused answer reached no peer"
    );
    refused_for_another(2, &second);
    let replayed = port.answer(owned, another, 1, reply(r1));
    refused("`answer` under the answered number 1", replayed, &second);
    assert_eq!(
        runner.answer(owned, 2, reply(r1)),
        Ok(()),
        "answer 2, which repeats the id of answer 1, is accepted"
    );
    assert_eq!(
        wait_for(owned),
        exited,
        "the peer exits after its last reply"
    );
    refused_for_another(2, &exited);
    assert_eq!(
        runner.submit(owned, task),
        Ok(Submitted::Duplicate),
        "a repeated submit for the run's own task is Duplicate"
    );
}

/// `AsTask` names `task` in `poll`, `answer` and `stop`.
struct AsTask<'a> {
    port: &'a dyn Runner,
    task: TaskId,
}

impl AsTask<'_> {
    fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        self.port.submit(run, task)
    }

    fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
        self.port.poll(run, self.task)
    }

    fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError> {
        self.port.answer(run, self.task, seq, reply)
    }

    fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
        self.port.stop(run, self.task)
    }
}

/// Panics unless `result` is an error of kind `Refused`; the message names `why` and the result.
fn assert_refused<T: Debug>(result: Result<T, PortError>, why: &str) {
    assert!(
        matches!(&result, Err(error) if error.kind() == PortErrorKind::Refused),
        "{why} is Refused: {result:?}"
    );
}

/// `Echo`'s request `seq`, which follows the reply `Correlation(replied)`.
fn echo_request(seq: u64, replied: CorrelationId) -> RunPoll {
    let digest = ContentHash::of(&replied.to_bytes());
    RunPoll::Asked {
        seq,
        request: RunRequest::ModelCall(digest.as_bytes().to_vec()),
    }
}

/// Polls `run` until the poll returns `Asked` or `Ended`.
fn awaited(runner: &AsTask<'_>, run: CorrelationId, pace: &dyn Fn(), idle_bound: u32) -> RunPoll {
    let mut idle = 0;
    loop {
        match runner.poll(run) {
            Ok(RunPoll::Idle) => {
                idle += 1;
                assert!(
                    idle < idle_bound,
                    "{idle} idle polls passed while the suite waited for a request or an end"
                );
                pace();
            }
            Ok(poll) => return poll,
            Err(error) => panic!("a poll of an accepted run failed: {error:?}"),
        }
    }
}

/// `submits_once` checks the rule of the three submit ports through `submit` and the caller's two distinct
/// requests. It mints four ids from `run`: the draws 1, 3 and 2 at time 0, submitted in that order, low, high and
/// middle, so an adapter that dedupes by request, or by a highest or lowest accepted id, fails; and the draw 1 at
/// 1 ms, which differs from the first id in the time part alone, so an adapter that keys an id by its low bits
/// fails. It then makes two rounds of repeats over the four ids, each repeat after other ids were accepted: in the
/// first round the ids repeat with the other request and the same one in turn, and in the second round with the
/// requests swapped. Every repeat is `Duplicate`, so an adapter that forgets an id once it answers `Duplicate`
/// fails too. Eight threads call `submit` with the same fresh id through `submits_overlapping`. That id is the
/// draw 0 at time 0, which lies below every id the helper accepted before
/// it, so on a fresh adapter value an adapter that answers `Duplicate` below its lowest accepted id fails; a
/// last repeat of it answers `Duplicate`. The rules hold within one adapter value; the case's call on a second
/// value checks that reach.
pub(crate) fn submits_once<R: Copy + PartialEq + Debug + Send + Sync>(
    submit: &(dyn Fn(CorrelationId, R) -> Result<Submitted, PortError> + Sync),
    [request, other]: [R; 2],
    run: u64,
) {
    assert_ne!(request, other, "the caller passes two distinct requests");
    let mint = |millis, draw| {
        CorrelationId::mint(
            Timestamp::from_millis(millis),
            (u128::from(run) << 16) | draw,
        )
        .expect("times 0 and 1 ms lie inside the id range")
    };
    let ids = [mint(0, 1), mint(0, 3), mint(0, 2), mint(1, 1)];
    for (place, correlation) in (1..).zip(ids) {
        assert_eq!(
            submit(correlation, request),
            Ok(Submitted::New),
            "{FIRST_RULE}: first submission {place} of 4"
        );
    }
    for pair in [[other, request], [request, other]] {
        for (correlation, repeat) in ids.into_iter().zip(pair.into_iter().cycle()) {
            assert_eq!(
                submit(correlation, repeat),
                Ok(Submitted::Duplicate),
                "a repeat under one correlation id answers Duplicate, with another request or the same one"
            );
        }
    }
    let lowest = mint(0, 0);
    submits_overlapping(submit, lowest, request);
    assert_eq!(
        submit(lowest, other),
        Ok(Submitted::Duplicate),
        "a repeat of the overlapping submissions' id answers Duplicate"
    );
}

/// The first-submission rule's text, which its panic message opens with.
const FIRST_RULE: &str = "the first submission under a correlation id is new, and ids that differ in the time \
                          part alone are distinct";

/// The overlap rule's text, which its panic message opens with.
const OVERLAP_RULE: &str =
    "eight overlapping submissions of one fresh id: exactly one answers New and seven Duplicate";

/// Eight threads, released together from one barrier, submit `request` under the fresh id `correlation`.
/// Exactly one answers `New` and seven `Duplicate`.
fn submits_overlapping<R: Copy + Send + Sync>(
    submit: &(dyn Fn(CorrelationId, R) -> Result<Submitted, PortError> + Sync),
    correlation: CorrelationId,
    request: R,
) {
    let answers = released_together(8, &|_| Ok(std::thread::Builder::new()), &|| {
        submit(correlation, request)
    });
    let count = |answer| answers.iter().filter(|given| **given == Ok(answer)).count();
    let (new, duplicate) = (count(Submitted::New), count(Submitted::Duplicate));
    assert!(
        new == 1 && duplicate == 7,
        "{OVERLAP_RULE}; {new} answered New and {duplicate} Duplicate"
    );
}

/// Workers enter `work` only after all `threads` workers reach the barrier. When a worker fails to start, the
/// started workers return without calling `work`, and the function panics.
fn released_together<T: Send>(
    threads: usize,
    builder: &dyn Fn(usize) -> std::io::Result<std::thread::Builder>,
    work: &(dyn Fn() -> T + Sync),
) -> Vec<T> {
    let barrier = Barrier::new(threads);
    let all_started = Mutex::new(false);
    std::thread::scope(|scope| {
        // This guard holds each started worker at the flag until every start has returned.
        let mut started = all_started.lock().unwrap_or_else(PoisonError::into_inner);
        let spawned: std::io::Result<Vec<_>> = (0..threads)
            .map(|index| {
                builder(index)?.spawn_scoped(scope, || {
                    let go = *all_started.lock().unwrap_or_else(PoisonError::into_inner);
                    go.then(|| {
                        barrier.wait();
                        work()
                    })
                })
            })
            .collect();
        *started = spawned.is_ok();
        drop(started);
        spawned
            .expect("each thread of the overlap rule starts")
            .into_iter()
            .map(|thread| {
                thread
                    .join()
                    .expect("a submitting thread returns")
                    .expect("every thread passed the barrier")
            })
            .collect()
    })
}

#[cfg(test)]
#[path = "../../tests/support/runner_unit.rs"]
mod tests;
