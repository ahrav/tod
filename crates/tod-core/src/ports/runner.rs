//! `Runner` starts a model session's run for a task under a correlation id; the host then polls the run for its
//! requests, answers them and stops the run through the same port. A run that its caller polls reports its end
//! through `poll`, so no wait stands under the run's id. `Submitted` states the repeat rule.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::fmt::{self, Debug};
use std::sync::{Arc, Barrier, Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{ContentHash, CorrelationId, TaskId, Timestamp};
use crate::run::{RunReply, RunRequest};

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
/// which reports its end through `Runner::poll`.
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

/// The host drives one run for each accepted correlation id. `submit` accepts the work and starts one peer;
/// `poll`, `answer` and `stop` act on a run that `submit` accepted, and under any other id each returns an error
/// of kind `Refused` and changes nothing. A run that its caller polls reports its end through `poll`: no wait
/// stands under the run's id, and the completion that `Submitted` names for the other submit ports takes the form
/// of `RunPoll::Ended`.
///
/// Requests are numbered from 1 in the peer's order. A request is outstanding from the poll that first hands it
/// over until `answer` accepts a reply under its number, and every poll in between returns it again, equal. A
/// request the peer wrote ahead waits in the adapter until the one before it has an accepted answer. An end is
/// final: every later poll returns its first cause, and a repeated `submit` starts nothing and restarts nothing.
pub trait Runner: Send + Sync {
    /// `submit` starts one run for `task` under `correlation` and returns without waiting for the run; see
    /// `Submitted` for the repeat rule. One id is one run, and the run reports its end through `poll`.
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError>;

    /// `poll` returns at once: `Idle` while the run lives and the peer has asked nothing new, `Asked` with the
    /// outstanding request, or `Ended` with the first cause. Its errors carry the kinds `Unavailable` and
    /// `Refused` alone.
    fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError>;

    /// `answer` delivers `reply` to the peer once for the outstanding request `seq` and returns `Ok`. While the
    /// run lives, a repeat under a number that already has an accepted answer returns `Ok` and delivers nothing.
    /// A reply the adapter cannot carry, because it fails to encode or its encoded form passes
    /// `run::MAX_FRAME_BODY_LEN`, returns `Refused`, reaches the peer in no form and ends the run as `Broken`.
    /// Every other number, such as one that no poll handed over, and every number after the run ended, returns
    /// `Refused`. The in-memory runner carries every reply.
    fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError>;

    /// `stop` ends a live run as `Stopped` and drops its unanswered request: from the call on, whatever it
    /// returns, every poll returns `Idle` or `Ended`. On an ended run it returns `Ok`, and the first cause stays.
    fn stop(&self, run: CorrelationId) -> Result<(), PortError>;
}

/// The program behind the in-memory runner, which a test scripts. The runner calls `next(None)` once inside
/// `submit` and `next(Some(reply))` inside each `answer` that delivers, each with the runner's lock released.
pub trait ScriptedPeer: Send {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove;
}

/// `Ask` hands the runner the peer's next request. `Exit` ends the run as `RunEnd::Exited`. `Hang` keeps the run
/// live with nothing asked until `stop` ends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeerMove {
    Ask(RunRequest),
    Exit,
    Hang,
}

/// The two scripts that `conformance_polls` arms a run with, which the caller's peer plays.
///
/// - `Echo`: request 1 is `RunRequest::ModelCall` with no bytes. After each reply `RunReply::Correlation(id)`
///   the next request is `ModelCall` with the 32 bytes of `ContentHash::of(&id.to_bytes())`. After reply
///   number `asks` the peer exits.
/// - `AskThenHang`: request 1 is `Echo`'s request 1. After its reply the peer stays live and asks nothing more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuiteScript {
    Echo { asks: u32 },
    AskThenHang,
}

/// The call that `InMemoryRunner::fail_next` fails once. `SubmitDropped`: the submission accepts nothing.
/// `SubmitApplied`: the run is accepted and its peer made, and the call returns `OutcomeUnknown`. `Answer`: the
/// reply reaches the peer in no form and the request stays outstanding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedCall {
    SubmitDropped,
    SubmitApplied,
    Answer,
}

/// One entry of `InMemoryRunner::log`. `Asked(n)` stands at request n's first hand-over, `Answered(n, reply)`
/// holds the delivered reply, `Stopped` stands once for each `stop` call, and `Ended` stands once, when the
/// first cause is set.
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
/// overlapping submissions of one id make one peer; the factory and every `next` run with the lock released,
/// and while a move runs, a poll of that run returns `Idle`. A factory or a peer that panics leaves its run
/// polling `Idle` until `stop` ends it.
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
}

/// One armed failure for each `FailedCall`.
#[derive(Debug, Default)]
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

    fn end(&mut self, cause: RunEnd) {
        self.phase = Phase::Ended(cause);
        self.log.push(RunEvent::Ended(cause));
    }
}

fn no_run() -> PortError {
    PortError::new(PortErrorKind::Refused, "no accepted run under this id")
}

impl InMemoryRunner {
    /// Sets the factory that makes the peer of each run submitted from this call on.
    pub fn on_submit(&self, make: Box<MakePeer>) {
        let replaced = self.lock().make.replace(Arc::from(make));
        drop(replaced);
    }

    /// Arms one failure of kind `kind` for the next `call`. A submission under any id uses up an armed
    /// `SubmitDropped`; a submission that accepts a new run uses up an armed `SubmitApplied`; an answer to the
    /// outstanding request uses up an armed `Answer`. Each other call leaves the failure armed.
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

    /// The accepted ids in the order of their acceptance.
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
            let run = state
                .runs
                .get_mut(&correlation)
                .expect("an accepted run keeps its record");
            match (&run.phase, step) {
                (Phase::Moving, PeerMove::Ask(request)) => {
                    run.asked += 1;
                    run.phase = Phase::Asked {
                        request,
                        handed: false,
                    };
                    run.peer = Some(peer);
                    None
                }
                (Phase::Moving, PeerMove::Hang) => {
                    run.phase = Phase::Live;
                    run.peer = Some(peer);
                    None
                }
                (Phase::Moving, PeerMove::Exit) => {
                    run.end(RunEnd::Exited);
                    Some(peer)
                }
                _ => Some(peer),
            }
        };
        drop(ended_peer);
    }
}

impl Debug for InMemoryRunner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.lock();
        f.debug_struct("InMemoryRunner")
            .field("runs", &state.order)
            .field("has_factory", &state.make.is_some())
            .field("armed", &state.armed)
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
                return Ok(Submitted::Duplicate);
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

    fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
        let mut state = self.lock();
        let run = state.runs.get_mut(&run).ok_or_else(no_run)?;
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

    fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError> {
        let mut peer = {
            let mut state = self.lock();
            let State { armed, runs, .. } = &mut *state;
            let run_record = runs.get_mut(&run).ok_or_else(no_run)?;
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

    fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
        let peer = {
            let mut state = self.lock();
            let run = state.runs.get_mut(&run).ok_or_else(no_run)?;
            run.log.push(RunEvent::Stopped);
            if !matches!(run.phase, Phase::Ended(_)) {
                run.end(RunEnd::Stopped);
            }
            run.peer.take()
        };
        drop(peer);
        Ok(())
    }
}

/// The suite panics at the first broken rule. `tasks` are two distinct tasks the runner accepts a run for. It
/// submits only under correlation ids it mints from `run`, so a caller over a shared runner passes a fresh `run`
/// for each call. The rules hold within one adapter value, so a caller checks their reach by passing the same
/// `run` to a second value, where every first submission answers `New`.
pub fn conformance(runner: &dyn Runner, tasks: [TaskId; 2], run: u64) {
    submits_once(
        &|correlation, task| runner.submit(correlation, task),
        tasks,
        run,
    );
}

/// The suite of the poll rules, which reaches `runner` through the trait alone. It panics at the first broken
/// rule.
///
/// It calls `arm` before each `submit` under a fresh id, four in all, so the caller arms that run's peer with a
/// script; the repeated `submit` of an ended run goes unarmed. Where it waits for a request or an end, it calls
/// `pace` after each idle poll and panics at the `idle_bound`-th idle poll of one wait, so it names no clock. It
/// submits for `task` under ids it mints at time 0 from `run` and the draws `0x4000` to `0x4003`, and it
/// answers with ids of the draws `0x4004` to `0x4008`; the caller passes a `run` that it gave neither suite
/// function before on this adapter value.
///
/// It checks, in order: an `Echo { asks: 3 }` run hands over request 1 at every poll; `answer` under a number no
/// poll handed over is `Refused`, and a repeat of an answered number is `Ok` and delivers nothing; requests 2 and
/// 3 carry the digests of the first replies; after the last reply the run ends as `Exited` for good, refuses
/// answers, takes `stop` and answers a repeated `submit` with `Duplicate`; an `AskThenHang` run polls `Idle`
/// after its answer and `Ended(Stopped)` after `stop`, and a run stopped with request 1 outstanding refuses its
/// answer; under an id with no accepted work, `poll`, `answer` and `stop` are `Refused`, and a later `submit`
/// answers `New`.
pub fn conformance_polls(
    runner: &dyn Runner,
    arm: &dyn Fn(SuiteScript),
    pace: &dyn Fn(),
    idle_bound: u32,
    task: TaskId,
    run: u64,
) {
    let id = |draw: u128| {
        CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
            .expect("time 0 lies inside the id range")
    };
    let [echo, hang, stopped, fresh] = [0x4000, 0x4001, 0x4002, 0x4003].map(id);
    let [r1, other, r2, other2, r3] = [0x4004, 0x4005, 0x4006, 0x4007, 0x4008].map(id);
    let reply = RunReply::Correlation;
    let wait_for = |run| awaited(runner, run, pace, idle_bound);
    let first = RunPoll::Asked {
        seq: 1,
        request: RunRequest::ModelCall(Vec::new()),
    };
    let refused = |result: Result<(), PortError>, why: &str| {
        assert!(is_refused(&result), "{why} is Refused: {result:?}");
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
    refused(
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

    // Step 2: numbers no poll handed over are refused, and a repeat delivers nothing.
    for seq in [2, 0] {
        refused(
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
    assert_eq!(
        wait_for(echo),
        echo_request(2, r1),
        "request 2 carries the digest of the first reply alone: it was delivered once"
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
        runner.answer(echo, 3, reply(r3)),
        Ok(()),
        "answer 3 is accepted"
    );
    let exited = RunPoll::Ended(RunEnd::Exited);
    assert_eq!(
        wait_for(echo),
        exited,
        "the peer exits after its last reply"
    );
    assert_eq!(runner.poll(echo), Ok(exited.clone()), "an end stays");
    refused(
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
        Ok(exited),
        "the repeat restarts nothing and the first cause stays"
    );

    // Step 5: a hanging run polls Idle, and stop ends it.
    let stopped_end = RunPoll::Ended(RunEnd::Stopped);
    start(SuiteScript::AskThenHang, hang);
    assert_eq!(wait_for(hang), first, "the first request is number 1");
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
    assert_eq!(runner.stop(hang), Ok(()), "stop on a live run is Ok");
    for _ in 0..2 {
        assert_eq!(
            runner.poll(hang),
            Ok(stopped_end.clone()),
            "a stopped run stays stopped"
        );
    }
    start(SuiteScript::AskThenHang, stopped);
    assert_eq!(wait_for(stopped), first, "the first request is number 1");
    assert_eq!(
        runner.stop(stopped),
        Ok(()),
        "stop with a request outstanding is Ok"
    );
    assert_eq!(
        runner.poll(stopped),
        Ok(stopped_end),
        "stop drops the outstanding request"
    );
    refused(
        runner.answer(stopped, 1, reply(r1)),
        "an answer to a dropped request",
    );

    // Step 6: an id with no accepted work refuses every call and stays free.
    assert!(
        is_refused(&runner.poll(fresh)),
        "a poll under an id with no run is Refused"
    );
    refused(
        runner.answer(fresh, 1, reply(r1)),
        "an answer under an id with no run",
    );
    refused(runner.stop(fresh), "a stop under an id with no run");
    start(SuiteScript::AskThenHang, fresh);
}

fn is_refused<T>(result: &Result<T, PortError>) -> bool {
    matches!(result, Err(error) if error.kind() == PortErrorKind::Refused)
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
fn awaited(runner: &dyn Runner, run: CorrelationId, pace: &dyn Fn(), idle_bound: u32) -> RunPoll {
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
/// fails too. Last, eight threads submit one fresh id at once, the draw 4 at time 0, through
/// `submits_overlapping`. The rules hold within one adapter value; the case's call on a second value checks that
/// reach.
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
            "the first submission under a correlation id is new, and ids that differ in the time part alone \
             are distinct: first submission {place} of 4"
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
    submits_overlapping(submit, mint(0, 4), request);
}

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
    let barrier = Barrier::new(8);
    let answers: Vec<_> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    submit(correlation, request)
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().expect("a submitting thread returns"))
            .collect()
    });
    let count = |answer| answers.iter().filter(|given| **given == Ok(answer)).count();
    let (new, duplicate) = (count(Submitted::New), count(Submitted::Duplicate));
    assert!(
        new == 1 && duplicate == 7,
        "{OVERLAP_RULE}; {new} answered New and {duplicate} Duplicate"
    );
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Barrier, Mutex, PoisonError, Weak};

    use super::{
        InMemoryRunner, OVERLAP_RULE, PeerMove, RunEnd, RunEvent, RunPoll, Runner, ScriptedPeer,
        Submitted, conformance_polls, submits_once, submits_overlapping,
    };
    use crate::port_error::PortError;
    use crate::records::{CorrelationId, TaskId, Timestamp};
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
        CorrelationId::mint(Timestamp::from_millis(millis), draw)
            .expect("a time inside the id range")
    }

    fn fresh_id() -> CorrelationId {
        id(0, 4)
    }

    fn task() -> TaskId {
        TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range")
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
        let rule = |place| {
            format!(
                "the first submission under a correlation id is new, and ids that differ in the time part \
                 alone are distinct: first submission {place} of 4"
            )
        };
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

    /// Calls back into its runner inside each move: it checks that the move runs with the lock released and
    /// that a poll returns `Idle` meanwhile, makes the overlapping calls of a move, and stops its run inside the
    /// move that follows answer 1.
    struct Reentrant {
        runner: Weak<InMemoryRunner>,
        run: CorrelationId,
    }

    impl ScriptedPeer for Reentrant {
        fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
            let runner = self.runner.upgrade().expect("the test holds the runner");
            assert!(
                runner.state.try_lock().is_ok(),
                "a move runs with the lock released"
            );
            assert_eq!(
                runner.poll(self.run),
                Ok(RunPoll::Idle),
                "a poll during a move is Idle"
            );
            if reply.is_none() {
                assert_eq!(
                    runner.submit(self.run, task()),
                    Ok(Submitted::Duplicate),
                    "a submission during the first move finds the run"
                );
                return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
            }
            let other = RunReply::Correlation(id(9, 2));
            assert_eq!(
                runner.answer(self.run, 1, other),
                Ok(()),
                "a repeat during the move delivers nothing"
            );
            assert_eq!(runner.stop(self.run), Ok(()), "stop during a move is Ok");
            PeerMove::Ask(RunRequest::ModelCall(vec![2]))
        }
    }

    #[test]
    fn a_stop_during_a_move_drops_the_move() {
        let run = id(9, 1);
        let runner = Arc::new(InMemoryRunner::default());
        let weak = Arc::downgrade(&runner);
        runner.on_submit(Box::new(move |_| {
            Box::new(Reentrant {
                runner: Weak::clone(&weak),
                run,
            })
        }));
        assert_eq!(
            runner.submit(run, task()),
            Ok(Submitted::New),
            "a fresh id is new"
        );
        let first = RunPoll::Asked {
            seq: 1,
            request: RunRequest::ModelCall(Vec::new()),
        };
        assert_eq!(runner.poll(run), Ok(first), "the peer asks request 1");
        let reply = RunReply::Correlation(id(9, 3));
        assert_eq!(
            runner.answer(run, 1, reply.clone()),
            Ok(()),
            "answer 1 is accepted"
        );
        let stopped = RunPoll::Ended(RunEnd::Stopped);
        assert_eq!(
            runner.poll(run),
            Ok(stopped),
            "the stop during the move holds"
        );
        assert_eq!(runner.stop(run), Ok(()), "a second stop is Ok");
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

    /// The in-memory runner with every poll answered `Idle`.
    struct Silent(InMemoryRunner);

    impl Runner for Silent {
        fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
            self.0.submit(correlation, task)
        }

        fn poll(&self, _run: CorrelationId) -> Result<RunPoll, PortError> {
            Ok(RunPoll::Idle)
        }

        fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Result<(), PortError> {
            self.0.answer(run, seq, reply)
        }

        fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
            self.0.stop(run)
        }
    }

    #[test]
    fn the_poll_suite_panics_at_its_idle_bound() {
        let runner = Silent(InMemoryRunner::default());
        let paces = Cell::new(0);
        let message = panic_message(|| {
            conformance_polls(
                &runner,
                &|_| {},
                &|| paces.set(paces.get() + 1),
                3,
                task(),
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
            "the suite paces after each idle poll before the bound"
        );
    }
}
