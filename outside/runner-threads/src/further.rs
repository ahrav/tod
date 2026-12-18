use std::sync::Barrier;
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{
    PeerMove, RunEnd, RunPoll, Runner, ScriptedPeer, Submitted, SuiteScript,
};
use tod_core::ports::sandbox::Presence;
use tod_core::records::{ContentHash, CorrelationId, Key, TaskId, Timestamp};
use tod_core::run::{RunRefusal, RunReply, RunRequest};

use crate::{Peer, Replies, Requests, peers};

pub const LONG: usize = 100_000;
pub const MUTE_MS: u64 = 1500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    Suite(SuiteScript),
    Digest { asks: u32 },
    Kinds,
    Ahead { count: u8 },
    Mute,
    Late,
    Gone { count: u8 },
    Panics,
}

#[must_use]
pub fn digest_request(reply: &RunReply) -> RunRequest {
    let digest = ContentHash::of(format!("{reply:?}").as_bytes());
    RunRequest::ModelCall(digest.as_bytes().to_vec())
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|at| (at % 251) as u8).collect()
}

fn id(run: u64, draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
        .expect("time 0 lies inside the id range")
}

#[must_use]
pub fn kinds(task: TaskId) -> Vec<RunRequest> {
    vec![
        RunRequest::WakeContext,
        RunRequest::Read(Key::Task(task)),
        RunRequest::ModelCall(pattern(LONG)),
        RunRequest::JobRead {
            job: id(0, 0x6100),
            from: 7,
            max: 9,
        },
        RunRequest::RowKeys { after: None },
        RunRequest::ModelCall(vec![1, 2, 3]),
        RunRequest::RowKeys {
            after: Some(Key::Task(task)),
        },
    ]
}

#[must_use]
pub fn replies(task: TaskId) -> Vec<RunReply> {
    vec![
        RunReply::Stepped,
        RunReply::Model(pattern(LONG)),
        RunReply::Correlation(id(0, 0x6200)),
        RunReply::JobLog {
            bytes: pattern(300),
            next: 300,
        },
        RunReply::Refused(RunRefusal::Denied),
        RunReply::RowKeys {
            keys: vec![Key::Task(task)],
            more: true,
        },
        RunReply::Presence(Presence::Live),
    ]
}

fn asks_in_turn(asked: Vec<RunRequest>, requests: &Requests, replies: &Replies) {
    for request in asked {
        if requests.ask(request).is_err() || replies.next().is_none() {
            return;
        }
    }
}

fn digests(asks: u32, requests: &Requests, replies: &Replies) {
    let mut request = RunRequest::ModelCall(Vec::new());
    for _ in 0..asks {
        if requests.ask(request).is_err() {
            return;
        }
        let Some(reply) = replies.next() else {
            return;
        };
        request = digest_request(&reply);
    }
}

fn ahead(count: u8, requests: &Requests, replies: &Replies) {
    for number in 1..=count {
        if requests.ask(RunRequest::ModelCall(vec![number])).is_err() {
            return;
        }
    }
    for _ in 0..count {
        if replies.next().is_none() {
            return;
        }
    }
}

pub fn plays(script: Script, task: TaskId) -> Peer {
    match script {
        Script::Suite(script) => peers::plays(script),
        Script::Digest { asks } => Box::new(move |requests, replies| {
            digests(asks, &requests, &replies);
        }),
        Script::Kinds => Box::new(move |requests, replies| {
            asks_in_turn(kinds(task), &requests, &replies);
        }),
        Script::Ahead { count } => Box::new(move |requests, replies| {
            ahead(count, &requests, &replies);
        }),
        Script::Mute => Box::new(|requests, replies| {
            if requests.ask(RunRequest::ModelCall(Vec::new())).is_ok() {
                std::thread::sleep(Duration::from_millis(MUTE_MS));
            }
            drop(replies);
        }),
        Script::Late => Box::new(|requests, replies| {
            std::thread::sleep(Duration::from_millis(MUTE_MS));
            if requests.ask(RunRequest::ModelCall(Vec::new())).is_ok() {
                while replies.next().is_some() {}
            }
        }),
        Script::Gone { count } => Box::new(move |requests, replies| {
            ahead(count, &requests, &replies_closed(replies));
        }),
        Script::Panics => Box::new(|requests, replies| {
            let asked = requests.ask(RunRequest::ModelCall(Vec::new()));
            if asked.is_ok() && replies.next().is_some() {
                panic!("the peer's script panics behind its first reply");
            }
        }),
    }
}

fn replies_closed(replies: Replies) -> Replies {
    let (sender, from_host) = std::sync::mpsc::channel();
    drop(sender);
    Replies {
        from_host,
        rest: replies.rest,
    }
}

struct PanicsBehindAReply;

impl ScriptedPeer for PanicsBehindAReply {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        assert!(
            reply.is_none(),
            "the peer's script panics behind its first reply"
        );
        PeerMove::Ask(RunRequest::ModelCall(Vec::new()))
    }
}

struct InTurn {
    asked: std::vec::IntoIter<RunRequest>,
    digest: bool,
    left: u32,
}

impl ScriptedPeer for InTurn {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if self.left == 0 {
            return PeerMove::Exit;
        }
        self.left -= 1;
        let listed = self.asked.next();
        let request = match reply {
            Some(reply) if self.digest => Some(digest_request(reply)),
            _ => listed,
        };
        request.map_or(PeerMove::Exit, PeerMove::Ask)
    }
}

struct SuitePeer {
    script: SuiteScript,
    replies: u32,
    first: Option<CorrelationId>,
}

impl ScriptedPeer for SuitePeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
        };
        self.replies += 1;
        let (SuiteScript::Echo { asks }, RunReply::Correlation(id)) = (self.script, reply) else {
            return PeerMove::Hang;
        };
        if self.replies == asks && *id == *self.first.get_or_insert(*id) {
            return PeerMove::Exit;
        }
        let digest = ContentHash::of(&id.to_bytes());
        PeerMove::Ask(RunRequest::ModelCall(digest.as_bytes().to_vec()))
    }
}

/// `scripted` returns `None` for `Script::Ahead`: a `ScriptedPeer` makes one move for each reply.
#[must_use]
pub fn scripted(script: Script, task: TaskId) -> Option<Box<dyn ScriptedPeer>> {
    let in_turn = |asked: Vec<RunRequest>, digest, left| InTurn {
        asked: asked.into_iter(),
        digest,
        left,
    };
    let first = vec![RunRequest::ModelCall(Vec::new())];
    Some(match script {
        Script::Suite(script) => Box::new(SuitePeer {
            script,
            replies: 0,
            first: None,
        }),
        Script::Mute | Script::Late => Box::new(SuitePeer {
            script: SuiteScript::AskThenHang,
            replies: 0,
            first: None,
        }),
        Script::Panics => Box::new(PanicsBehindAReply),
        Script::Digest { asks } => Box::new(in_turn(first, true, asks)),
        Script::Kinds => {
            let asked = kinds(task);
            let left = u32::try_from(asked.len()).expect("a short list");
            Box::new(in_turn(asked, false, left))
        }
        Script::Ahead { .. } | Script::Gone { .. } => return None,
    })
}

pub struct Harness<'a> {
    pub port: &'a (dyn Runner + 'a),
    pub arm: &'a dyn Fn(Script),
    pub pace: &'a dyn Fn(),
    pub idle_bound: u32,
    pub tasks: [TaskId; 2],
    pub run: u64,
    pub peers_made: &'a dyn Fn() -> u32,
    pub peers_ended: &'a dyn Fn() -> u32,
}

type Answer<T> = Result<T, PortError>;

fn assert_refused<T: std::fmt::Debug>(result: Answer<T>, why: &str) {
    assert!(
        matches!(&result, Err(error) if error.kind() == PortErrorKind::Refused),
        "{why} is Refused: {result:?}"
    );
}

impl Harness<'_> {
    fn id(&self, draw: u128) -> CorrelationId {
        id(self.run, draw)
    }

    fn task(&self) -> TaskId {
        self.tasks[0]
    }

    fn start(&self, script: Script, run: CorrelationId) {
        (self.arm)(script);
        let submitted = self.port.submit(run, self.task());
        assert_eq!(submitted, Ok(Submitted::New), "a fresh id is new");
    }

    fn poll(&self, run: CorrelationId) -> Answer<RunPoll> {
        self.port.poll(run, self.task())
    }

    fn answer(&self, run: CorrelationId, seq: u64, reply: RunReply) -> Answer<()> {
        self.port.answer(run, self.task(), seq, reply)
    }

    fn stop(&self, run: CorrelationId) -> Answer<()> {
        self.port.stop(run, self.task())
    }

    fn awaited(&self, run: CorrelationId, awaited: &str) -> RunPoll {
        for _ in 0..self.idle_bound {
            match self.poll(run) {
                Ok(RunPoll::Idle) => (self.pace)(),
                Ok(poll) => return poll,
                Err(error) => panic!("a poll of an accepted run failed: {error:?}"),
            }
        }
        panic!("the idle bound passed while the case waited for {awaited}");
    }

    fn asked(&self, run: CorrelationId, seq: u64, request: &RunRequest, why: &str) {
        let expected = RunPoll::Asked {
            seq,
            request: request.clone(),
        };
        let found = self.awaited(run, &format!("request {seq}"));
        let brief = match &found {
            RunPoll::Asked { seq, .. } => format!("a request under number {seq}"),
            other => format!("{other:?}"),
        };
        assert!(
            found == expected,
            "{why}: request {seq} differs or is absent; the poll read {brief}"
        );
    }

    fn exited(&self, run: CorrelationId, why: &str) {
        let found = self.awaited(run, "the run's end");
        assert_eq!(found, RunPoll::Ended(RunEnd::Exited), "{why}");
    }

    fn refused_for(&self, another: TaskId, run: CorrelationId, state: &RunPoll, why: &str) {
        let port = self.port;
        let reply = RunReply::Stepped;
        assert_refused(port.submit(run, another), &format!("submit {why}"));
        assert_refused(port.poll(run, another), &format!("poll {why}"));
        assert_refused(
            port.answer(run, another, 1, reply),
            &format!("answer {why}"),
        );
        assert_refused(port.stop(run, another), &format!("stop {why}"));
        let found = self.poll(run);
        assert_eq!(
            found.as_ref(),
            Ok(state),
            "the calls {why} leave the run as it was"
        );
    }
}

fn first_request() -> RunRequest {
    RunRequest::ModelCall(Vec::new())
}

fn twin(task: TaskId) -> TaskId {
    let bytes = task.to_bytes();
    let mut millis = [0; 8];
    millis[2..].copy_from_slice(&bytes[..6]);
    let mut draw = [0; 16];
    draw[6..].copy_from_slice(&bytes[6..]);
    let at = Timestamp::from_millis(u64::from_be_bytes(millis) + 1);
    TaskId::mint(at, u128::from_be_bytes(draw)).expect("a time inside the id range")
}

fn replies_reach_the_peer_whole(h: &Harness<'_>) {
    let run = h.id(0x7000);
    let replies = replies(h.task());
    let asks = u32::try_from(replies.len()).expect("a short list");
    h.start(Script::Digest { asks }, run);
    let mut request = first_request();
    for (seq, reply) in (1..).zip(replies) {
        h.asked(
            run,
            seq,
            &request,
            "a request carries the digest of the reply before it",
        );
        request = digest_request(&reply);
        assert_eq!(
            h.answer(run, seq, reply),
            Ok(()),
            "answer {seq} is accepted"
        );
    }
    h.exited(run, "the peer exits behind its last reply");
}

fn requests_are_handed_over_whole(h: &Harness<'_>) {
    let run = h.id(0x7100);
    h.start(Script::Kinds, run);
    for (seq, request) in (1..).zip(kinds(h.task())) {
        h.asked(
            run,
            seq,
            &request,
            "a request is handed over as the peer wrote it",
        );
        let answered = h.answer(run, seq, RunReply::Stepped);
        assert_eq!(answered, Ok(()), "answer {seq} is accepted");
    }
    h.exited(run, "the peer exits behind its last reply");
}

fn a_long_run_keeps_its_numbers(h: &Harness<'_>) {
    const ASKS: u32 = 300;
    let run = h.id(0x7200);
    h.start(Script::Digest { asks: ASKS }, run);
    let mut request = first_request();
    for seq in 1..=u64::from(ASKS) {
        h.asked(run, seq, &request, "request n has the number n");
        if seq == 5 {
            let far = h.answer(run, seq + (1 << 32), RunReply::Stepped);
            assert_refused(far, "an answer under the outstanding number plus 2^32");
        }
        if seq % 100 == 10 {
            let repeat = h.answer(run, 1, RunReply::Stepped);
            assert_eq!(
                repeat,
                Ok(()),
                "a repeat under number 1 is Ok at request {seq}"
            );
            h.asked(run, seq, &request, "the repeat delivers nothing");
        }
        let reply = RunReply::Correlation(h.id(0x7201 + u128::from(seq)));
        request = digest_request(&reply);
        assert_eq!(
            h.answer(run, seq, reply),
            Ok(()),
            "answer {seq} is accepted"
        );
    }
    h.exited(run, "the peer exits behind its last reply");
}

fn requests_written_ahead_wait_in_order(h: &Harness<'_>) {
    const COUNT: u8 = 5;
    let run = h.id(0x7400);
    h.start(Script::Ahead { count: COUNT }, run);
    for number in 1..=COUNT {
        let request = RunRequest::ModelCall(vec![number]);
        let seq = u64::from(number);
        h.asked(
            run,
            seq,
            &request,
            "a request written ahead waits for its turn",
        );
        for _ in 0..3 {
            (h.pace)();
            h.asked(
                run,
                seq,
                &request,
                "the outstanding request stays while later ones wait",
            );
        }
        let answered = h.answer(run, seq, RunReply::Stepped);
        assert_eq!(answered, Ok(()), "answer {seq} is accepted");
    }
    h.exited(run, "the peer exits behind its last reply");
}

fn another_task_is_refused_on_an_idle_and_on_a_stopped_run(h: &Harness<'_>) {
    let run = h.id(0x7500);
    h.start(Script::Suite(SuiteScript::AskThenHang), run);
    h.asked(run, 1, &first_request(), "the first request is number 1");
    assert_eq!(
        h.answer(run, 1, RunReply::Stepped),
        Ok(()),
        "answer 1 is accepted"
    );
    for state in [RunPoll::Idle, RunPoll::Ended(RunEnd::Stopped)] {
        assert_eq!(
            h.poll(run),
            Ok(state.clone()),
            "the run's own task reads its state"
        );
        h.refused_for(h.tasks[1], run, &state, "for another task");
        let twin = twin(h.task());
        h.refused_for(
            twin,
            run,
            &state,
            "for a task that differs in the time part alone",
        );
        assert_eq!(h.stop(run), Ok(()), "stop is Ok");
    }
}

fn a_refused_call_binds_a_free_id_to_no_task(h: &Harness<'_>) {
    let run = h.id(0x7600);
    let (port, another) = (h.port, h.tasks[1]);
    let why = "under a free id";
    assert_refused(port.poll(run, another), &format!("a poll {why}"));
    let answered = port.answer(run, another, 1, RunReply::Stepped);
    assert_refused(answered, &format!("an answer {why}"));
    assert_refused(port.stop(run, another), &format!("a stop {why}"));
    h.start(Script::Suite(SuiteScript::AskThenHang), run);
    let request = first_request();
    h.asked(
        run,
        1,
        &request,
        "the run belongs to the task of its submit",
    );
    let state = RunPoll::Asked { seq: 1, request };
    h.refused_for(another, run, &state, "for the task of the refused calls");
    assert_eq!(h.stop(run), Ok(()), "stop is Ok");
}

fn ended_runs_stay_accepted(h: &Harness<'_>) {
    const RUNS: u128 = 40;
    let reply = RunReply::Correlation(h.id(0x7700));
    for at in 0..RUNS {
        let run = h.id(0x7701 + at);
        h.start(Script::Suite(SuiteScript::Echo { asks: 1 }), run);
        h.asked(run, 1, &first_request(), "the first request is number 1");
        assert_eq!(
            h.answer(run, 1, reply.clone()),
            Ok(()),
            "answer 1 is accepted"
        );
        h.exited(run, "the peer exits behind its one reply");
    }
    for at in 0..RUNS {
        let run = h.id(0x7701 + at);
        let repeated = h.port.submit(run, h.task());
        let why = format!("a repeated submit of ended run {at} of {RUNS} is Duplicate");
        assert_eq!(repeated, Ok(Submitted::Duplicate), "{why}");
        let found = h.poll(run);
        assert_eq!(found, Ok(RunPoll::Ended(RunEnd::Exited)), "the end stays");
    }
}

fn a_repeat_makes_no_peer(h: &Harness<'_>) {
    let run = h.id(0x7800);
    let before = (h.peers_made)();
    let made = || (h.peers_made)() - before;
    h.start(Script::Suite(SuiteScript::AskThenHang), run);
    h.asked(run, 1, &first_request(), "the first request is number 1");
    assert_eq!(made(), 1, "a fresh submit makes one peer");
    for state in ["a live", "a stopped"] {
        let repeated = h.port.submit(run, h.task());
        assert_eq!(repeated, Ok(Submitted::Duplicate), "a repeat is Duplicate");
        assert_eq!(made(), 1, "a repeated submit of {state} run makes no peer");
        assert_refused(h.port.submit(run, h.tasks[1]), "a submit for another task");
        assert_eq!(
            made(),
            1,
            "a refused submit under {state} run's id makes no peer"
        );
        assert_eq!(h.stop(run), Ok(()), "stop is Ok");
    }
}

fn a_stopped_peer_ends(h: &Harness<'_>) {
    let run = h.id(0x7900);
    h.start(Script::Suite(SuiteScript::AskThenHang), run);
    h.asked(run, 1, &first_request(), "the first request is number 1");
    let before = (h.peers_ended)();
    assert_eq!(h.stop(run), Ok(()), "stop is Ok");
    for _ in 0..h.idle_bound {
        if (h.peers_ended)() > before {
            return;
        }
        (h.pace)();
    }
    panic!("the peer of a stopped run has not ended within the idle bound");
}

fn calls_return_without_waiting(h: &Harness<'_>) {
    const CALLS: u128 = 100;
    let bound = Duration::from_secs(1);
    let mute = h.id(0x7A00);
    h.start(Script::Mute, mute);
    h.asked(mute, 1, &first_request(), "the first request is number 1");
    let clock = Instant::now();
    assert_eq!(
        h.answer(mute, 1, RunReply::Stepped),
        Ok(()),
        "answer 1 is accepted"
    );
    let took = clock.elapsed();
    assert!(
        took < bound,
        "an answer to a peer that reads no reply returns within 1 s"
    );
    let idle = h.id(0x7A01);
    h.start(Script::Suite(SuiteScript::AskThenHang), idle);
    h.asked(idle, 1, &first_request(), "the first request is number 1");
    assert_eq!(
        h.answer(idle, 1, RunReply::Stepped),
        Ok(()),
        "answer 1 is accepted"
    );
    let clock = Instant::now();
    for _ in 0..CALLS {
        assert_eq!(
            h.poll(idle),
            Ok(RunPoll::Idle),
            "an answered hanging run is idle"
        );
    }
    assert!(
        clock.elapsed() < bound,
        "100 polls of an idle run return within 1 s"
    );
    let clock = Instant::now();
    for at in 0..CALLS {
        h.start(Script::Suite(SuiteScript::AskThenHang), h.id(0x7A02 + at));
    }
    assert!(
        clock.elapsed() < bound,
        "100 fresh submits return within 1 s"
    );
    let late = h.id(0x7AF0);
    let clock = Instant::now();
    h.start(Script::Late, late);
    let took = clock.elapsed();
    assert!(
        took < bound,
        "a submit whose peer asks late returns within 1 s"
    );
    assert_eq!(h.stop(late), Ok(()), "stop is Ok");
    for at in 0..CALLS {
        assert_eq!(h.stop(h.id(0x7A02 + at)), Ok(()), "stop is Ok");
    }
    assert_eq!(h.stop(idle), Ok(()), "stop is Ok");
    assert_eq!(h.stop(mute), Ok(()), "stop is Ok");
}

fn an_answer_waits_for_the_hand_over(h: &Harness<'_>) {
    let run = h.id(0x7B00);
    h.start(Script::Suite(SuiteScript::AskThenHang), run);
    for _ in 0..200 {
        (h.pace)();
    }
    let early = h.answer(run, 1, RunReply::Stepped);
    assert_refused(
        early,
        "an answer under number 1 before any poll handed it over",
    );
    h.asked(
        run,
        1,
        &first_request(),
        "the refused answer left request 1 in place",
    );
    assert_eq!(
        h.answer(run, 1, RunReply::Stepped),
        Ok(()),
        "answer 1 is accepted"
    );
    assert_eq!(h.poll(run), Ok(RunPoll::Idle), "the answered run is idle");
    assert_eq!(h.stop(run), Ok(()), "stop is Ok");
}

fn overlapping_first_submits_start_one_run(h: &Harness<'_>) {
    const ROUNDS: u128 = 40;
    const THREADS: usize = 8;
    for round in 0..ROUNDS {
        let run = h.id(0x7C00 + round);
        let before = (h.peers_made)();
        let (port, tasks) = (h.port, h.tasks);
        let barrier = Barrier::new(THREADS);
        let answers: Vec<(TaskId, Answer<Submitted>)> = std::thread::scope(|scope| {
            let submit = |at: usize| {
                let (task, barrier) = (tasks[at % 2], &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    (task, port.submit(run, task))
                })
            };
            let threads: Vec<_> = (0..THREADS).map(submit).collect();
            let joined = threads.into_iter().map(|thread| thread.join());
            joined
                .map(|answer| answer.expect("a submit returns"))
                .collect()
        });
        let new: Vec<TaskId> = answers
            .iter()
            .filter(|(_, answer)| *answer == Ok(Submitted::New))
            .map(|(task, _)| *task)
            .collect();
        let why =
            format!("round {round} of {ROUNDS}: eight overlapping first submits for two tasks");
        assert_eq!(new.len(), 1, "{why}: exactly one answers New");
        for (task, answer) in answers {
            if task == new[0] {
                assert!(
                    answer.is_ok(),
                    "{why}: the run's task is answered New or Duplicate"
                );
            } else {
                assert_refused(answer, &format!("{why}: a submit for the other task"));
            }
        }
        assert_eq!((h.peers_made)() - before, 1, "{why}: one peer is made");
    }
}

pub type Case = fn(&Harness<'_>);

fn a_stop_behind_an_unread_exit_records_stopped(h: &Harness<'_>) {
    let run = h.id(0x7D00);
    h.start(Script::Suite(SuiteScript::Echo { asks: 1 }), run);
    h.asked(run, 1, &first_request(), "the first request is number 1");
    let reply = RunReply::Correlation(h.id(0x7D01));
    assert_eq!(h.answer(run, 1, reply), Ok(()), "answer 1 is accepted");
    for _ in 0..200 {
        (h.pace)();
    }
    assert_eq!(h.stop(run), Ok(()), "stop is Ok");
    let found = h.poll(run);
    let stopped = RunPoll::Ended(RunEnd::Stopped);
    assert_eq!(
        found,
        Ok(stopped),
        "no call read the peer's exit before the stop"
    );
}

fn requests_written_before_an_exit_are_handed_over(h: &Harness<'_>) {
    const COUNT: u8 = 3;
    let run = h.id(0x7D10);
    h.start(Script::Gone { count: COUNT }, run);
    for _ in 0..200 {
        (h.pace)();
    }
    for number in 1..=COUNT {
        let (seq, request) = (u64::from(number), RunRequest::ModelCall(vec![number]));
        h.asked(
            run,
            seq,
            &request,
            "a request written before the exit is handed over",
        );
        let answered = h.answer(run, seq, RunReply::Stepped);
        assert_eq!(
            answered,
            Ok(()),
            "an answer to a peer that is gone is accepted"
        );
    }
    h.exited(run, "the end is read behind the last request");
}

fn a_reply_over_the_frame_bound_is_carried(h: &Harness<'_>) {
    let run = h.id(0x7D20);
    h.start(Script::Digest { asks: 2 }, run);
    h.asked(run, 1, &first_request(), "the first request is number 1");
    let reply = RunReply::Model(vec![7; tod_core::run::MAX_FRAME_BODY_LEN + 1]);
    assert!(!reply.fits_one_frame(), "the reply passes one frame");
    let request = digest_request(&reply);
    assert_eq!(
        h.answer(run, 1, reply),
        Ok(()),
        "a reply over the frame bound is accepted"
    );
    h.asked(run, 2, &request, "the reply reached the peer whole");
    assert_eq!(
        h.answer(run, 2, RunReply::Stepped),
        Ok(()),
        "answer 2 is accepted"
    );
    h.exited(run, "the peer exits behind its last reply");
}

fn a_panicking_peer_exits(h: &Harness<'_>) {
    let run = h.id(0x7D30);
    h.start(Script::Panics, run);
    h.asked(run, 1, &first_request(), "the first request is number 1");
    assert_eq!(
        h.answer(run, 1, RunReply::Stepped),
        Ok(()),
        "answer 1 is accepted"
    );
    h.exited(run, "a peer that panicked has exited");
}

fn a_stop_returns_before_a_silent_peer_ends(h: &Harness<'_>) {
    let run = h.id(0x7D40);
    h.start(Script::Mute, run);
    h.asked(run, 1, &first_request(), "the first request is number 1");
    let before = (h.peers_ended)();
    let clock = Instant::now();
    assert_eq!(h.stop(run), Ok(()), "stop is Ok");
    let took = clock.elapsed();
    assert!(took < Duration::from_secs(1), "stop returns within 1 s");
    let found = h.poll(run);
    assert_eq!(
        found,
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the run is stopped"
    );
    let ended = (h.peers_ended)() - before;
    assert!(ended <= 1, "at most the stopped peer has ended");
}

pub const SIDES: &[(&str, Case, bool)] = &[
    (
        "M unread exit",
        a_stop_behind_an_unread_exit_records_stopped,
        false,
    ),
    (
        "N ahead of exit",
        requests_written_before_an_exit_are_handed_over,
        true,
    ),
    (
        "P frame bound",
        a_reply_over_the_frame_bound_is_carried,
        false,
    ),
    ("Q panic", a_panicking_peer_exits, false),
    (
        "R silent peer",
        a_stop_returns_before_a_silent_peer_ends,
        false,
    ),
];

/// Each entry holds the case's name, the case, and whether its script needs a peer that writes ahead.
pub const CASES: &[(&str, Case, bool)] = &[
    ("A replies whole", replies_reach_the_peer_whole, false),
    ("B requests whole", requests_are_handed_over_whole, false),
    ("C long run", a_long_run_keeps_its_numbers, false),
    (
        "D written ahead",
        requests_written_ahead_wait_in_order,
        true,
    ),
    (
        "E another task",
        another_task_is_refused_on_an_idle_and_on_a_stopped_run,
        false,
    ),
    (
        "F free id",
        a_refused_call_binds_a_free_id_to_no_task,
        false,
    ),
    ("G ended runs", ended_runs_stay_accepted, false),
    ("H one peer", a_repeat_makes_no_peer, false),
    ("I stopped peer", a_stopped_peer_ends, false),
    ("J no wait", calls_return_without_waiting, false),
    ("K hand-over", an_answer_waits_for_the_hand_over, false),
    ("L overlap", overlapping_first_submits_start_one_run, false),
];
