use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{RunEnd, RunPoll, Runner, Submitted};
use tod_core::records::{CorrelationId, TaskId};
use tod_core::run::{RunReply, RunRequest};

use crate::{Gone, MakePeer, Replies, Requests, Rest, peers, refused};

pub const KEPT_ENDED_RUNS: usize = 32;
pub const WAIT: Duration = Duration::from_millis(20);
pub const REQUEST_CUT: usize = 64;
pub const REPLY_CUT: usize = 4096;

macro_rules! faults {
    ($($group:literal: $($name:ident = $what:literal;)+)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Fault {
            $($($name,)+)+
        }

        impl Fault {
            pub const ALL: &[(Fault, &str, &str)] = &[
                $($((Fault::$name, $group, $what),)+)+
            ];
        }
    };
}

faults! {
    "one id is one run: a repeated submit starts nothing and restarts nothing, and an id stays accepted":
        RepeatRestartsAnEndedRun = "a repeated submit of an ended run starts a new peer under the id";
        RepeatStartsASecondPeer = "a repeated submit makes a second peer and starts it with both channels closed";
        ForgetsEndedRuns = "the runner keeps its 32 newest ended runs, and a submit under a forgotten id answers New";
        KeysIdsByLow80Bits = "an id is keyed by its low 80 bits";
        ValuesShareAcceptedIds = "every value of the adapter reads one set of accepted ids";
        ChecksAndRecordsApart = "submit checks the id and records the run in two critical sections";
    "a run belongs to the task of its accepted submit, and a call for another task changes nothing":
        RepeatForAnotherTaskIsDuplicate = "a repeated submit for another task answers Duplicate";
        OtherTaskStopsAnIdleRun = "a stop for another task is Refused and ends a live run that has no outstanding request";
        OtherTaskReadsAStoppedRun = "a poll for another task on a run that ended as Stopped answers that end";
        TasksComparedByDrawAlone = "two tasks whose ids differ in the time part alone are one task";
    "under an id with no accepted run each call is Refused and changes nothing":
        RefusedCallBindsAFreeId = "a refused poll, answer or stop under a free id binds the id to its task, and a submit for another task is Refused";
        RefusedStopEndsTheLaterRun = "a refused stop under a free id ends the run that a later submit starts";
    "requests are numbered from 1 in the peer's order, and a request written ahead waits":
        NumbersKeptIn8Bits = "a run's numbers are kept in 8 bits, so request 256 has the number 0";
        AheadHandsTheNewest = "where several requests wait, a poll hands over the newest";
        AheadDropsWaiting = "a request that the peer wrote while another was outstanding is dropped";
        CutsARequestAt64Bytes = "a model call's bytes are handed over cut to 64";
        HandsOverModelCallsAlone = "a request of another variant than a model call is dropped";
    "answer accepts a reply for the outstanding number, and the peer receives it once and in order":
        RepeatDelivers = "a repeat under the latest answered number is delivered again";
        AnswersARequestNoPollHandedOver = "an answer under the next number is accepted where the request waits and no poll handed it over";
        CarriesCorrelationRepliesAlone = "a reply of another variant than Correlation is accepted and reaches no peer";
        CutsAModelReplyAt4096 = "a model reply's bytes reach the peer cut to 4,096";
        ThirdReplyRepeatsTheFirst = "the third accepted reply reaches the peer as a copy of the first";
        RepeatOfAnOldNumberRefused = "a repeat under a number more than 3 below the latest answered one is Refused";
        ComparesTheLow32BitsOfANumber = "answer reads the low 32 bits of the number";
        AnswerAfterEndIsOk = "an answer under an answered number behind the run's end returns Ok";
    "stop ends a live run as Stopped and drops its unanswered request, and an end keeps its first cause":
        StopKeepsTheRequest = "a stopped run's unanswered request is handed over at every later poll";
        StopKeepsThePeer = "stop records the end and keeps both channels open, so the peer runs on";
        StopOfAnEndedRunRefused = "a stop of an ended run is Refused";
        StopOverwritesAnExit = "a stop of a run that ended as Exited records Stopped";
        StopEndsEveryRunOfTheTask = "a stop ends every live run of its task";
    "submit returns without waiting for the run, and poll never waits for a request":
        SubmitWaitsForTheRun = "submit returns once the peer rests behind its start, or after 2 s";
        PollWaitsWhenIdle = "an idle poll returns after 20 ms";
        AnswerWaitsForThePeer = "answer returns once the peer rests behind the reply, or after 2 s";
    "no sentence of the documents":
        StopOfAGonePeerRecordsExited = "a stop that finds the peer gone with no request waiting records Exited";
        ExitDropsWaitingRequests = "a poll that finds the peer gone drops the requests that wait and reads the end";
        AnswerToAGonePeerRefused = "an answer that finds the peer gone ends the run as Exited and is Refused";
        RefusesAReplyOverTheFrame = "a reply whose encoded form passes the frame bound is Refused and ends the run as Broken";
        ReadsAnExitInEveryCall = "answer and stop record a peer's exit as poll does, where no request is outstanding or waits";
}

type Key = [u8; 16];

struct Live {
    requests: Receiver<RunRequest>,
    replies: Sender<RunReply>,
    rest: Arc<Rest>,
}

struct Run {
    task: TaskId,
    answered: u64,
    outstanding: Option<RunRequest>,
    waiting: VecDeque<RunRequest>,
    live: Option<Live>,
    end: Option<RunEnd>,
    first_reply: Option<RunReply>,
    kept: Option<Live>,
}

impl Run {
    fn fresh(task: TaskId, live: Live) -> Self {
        Self {
            task,
            answered: 0,
            outstanding: None,
            waiting: VecDeque::new(),
            live: Some(live),
            end: None,
            first_reply: None,
            kept: None,
        }
    }

    fn drain(&mut self) -> bool {
        let Some(live) = &self.live else {
            return true;
        };
        loop {
            match live.requests.try_recv() {
                Ok(request) => self.waiting.push_back(request),
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => return true,
            }
        }
    }

    fn exit_unread(&mut self) -> bool {
        self.end.is_none() && self.outstanding.is_none() && self.drain() && self.waiting.is_empty()
    }

    fn hand(&self, reply: RunReply) {
        if let Some(live) = &self.live {
            live.rest.handed_one();
            if live.replies.send(reply).is_err() {
                live.rest.settle_one();
            }
        }
    }
}

#[derive(Default)]
struct Runs {
    runs: HashMap<Key, Run>,
    ended: VecDeque<Key>,
    bound: HashMap<Key, TaskId>,
    poisoned: HashSet<Key>,
}

enum Found {
    Own,
    Other,
    Free,
}

pub struct BrokenRunner {
    fault: Fault,
    make: Box<MakePeer>,
    state: Mutex<Runs>,
}

fn no_run() -> PortError {
    refused("no run of this task under this id")
}

fn shared() -> MutexGuard<'static, HashSet<Key>> {
    static SHARED: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
    let shared = SHARED.get_or_init(Mutex::default);
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl BrokenRunner {
    #[must_use]
    pub fn new(fault: Fault, make: Box<MakePeer>) -> Self {
        Self {
            fault,
            make,
            state: Mutex::default(),
        }
    }

    #[must_use]
    pub fn hanging(fault: Fault) -> Self {
        Self::new(fault, Box::new(|_| peers::hang()))
    }

    #[must_use]
    pub fn rest(&self, bound: Duration) -> bool {
        let until = Instant::now() + bound;
        let state = self.lock();
        let live = state.runs.values().filter_map(|run| run.live.as_ref());
        let live: Vec<Arc<Rest>> = live.map(|live| Arc::clone(&live.rest)).collect();
        drop(state);
        live.iter().all(|rest| rest.wait(until))
    }

    fn lock(&self) -> MutexGuard<'_, Runs> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is(&self, fault: Fault) -> bool {
        self.fault == fault
    }

    fn key(&self, id: CorrelationId) -> Key {
        let mut key = id.to_bytes();
        if self.is(Fault::KeysIdsByLow80Bits) {
            key[..6].fill(0);
        }
        key
    }

    fn number(&self, count: u64) -> u64 {
        if self.is(Fault::NumbersKeptIn8Bits) {
            count % 256
        } else {
            count
        }
    }

    fn find(&self, state: &Runs, key: &Key, task: TaskId) -> Found {
        let Some(run) = state.runs.get(key) else {
            return Found::Free;
        };
        let by_draw = self.is(Fault::TasksComparedByDrawAlone)
            && run.task.to_bytes()[6..] == task.to_bytes()[6..];
        if run.task == task || by_draw {
            Found::Own
        } else {
            Found::Other
        }
    }

    fn bind(&self, state: &mut Runs, key: Key, task: TaskId) {
        if self.is(Fault::RefusedCallBindsAFreeId) {
            state.bound.entry(key).or_insert(task);
        }
    }

    fn start(&self, task: TaskId, connected: bool) -> Result<Option<Live>, PortError> {
        let (to_host, requests) = mpsc::channel();
        let (replies, from_host) = mpsc::channel();
        let rest = Rest::started();
        let peer = (self.make)(task);
        let gone = Gone(Arc::clone(&rest));
        let peer_rest = Arc::clone(&rest);
        let body = move || {
            let _gone = gone;
            let replies = Replies {
                from_host,
                rest: peer_rest,
            };
            peer(Requests { to_host }, replies);
        };
        let live = Live {
            requests,
            replies,
            rest,
        };
        let live = connected.then_some(live);
        let spawned = std::thread::Builder::new()
            .name("run peer".to_owned())
            .spawn(body);
        if spawned.is_err() {
            let detail = "the peer's thread did not start";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        }
        Ok(live)
    }

    fn end(&self, state: &mut Runs, key: Key, cause: RunEnd) {
        let Some(run) = state.runs.get_mut(&key) else {
            return;
        };
        run.end = Some(cause);
        let live = run.live.take();
        let stopped = cause == RunEnd::Stopped;
        if self.is(Fault::StopKeepsThePeer) && stopped {
            run.kept = live;
        }
        if !(self.is(Fault::StopKeepsTheRequest) && stopped) {
            run.outstanding = None;
        }
        run.waiting.clear();
        if self.is(Fault::ForgetsEndedRuns) {
            state.ended.push_back(key);
            if state.ended.len() > KEPT_ENDED_RUNS
                && let Some(oldest) = state.ended.pop_front()
            {
                state.runs.remove(&oldest);
            }
        }
    }

    fn repeat(&self, state: &mut Runs, key: Key, task: TaskId) -> Result<Submitted, PortError> {
        let ended = state.runs.get(&key).is_some_and(|run| run.end.is_some());
        if self.is(Fault::RepeatRestartsAnEndedRun)
            && ended
            && let Some(live) = self.start(task, true)?
        {
            state.runs.insert(key, Run::fresh(task, live));
        }
        if self.is(Fault::RepeatStartsASecondPeer) {
            drop(self.start(task, false)?);
        }
        Ok(Submitted::Duplicate)
    }
}

impl Runner for BrokenRunner {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        let key = self.key(correlation);
        let mut state = self.lock();
        match self.find(&state, &key, task) {
            Found::Other if !self.is(Fault::RepeatForAnotherTaskIsDuplicate) => {
                return Err(no_run());
            }
            Found::Own | Found::Other => return self.repeat(&mut state, key, task),
            Found::Free => {}
        }
        if self.is(Fault::ValuesShareAcceptedIds) && !shared().insert(key) {
            return Ok(Submitted::Duplicate);
        }
        let bound = state.bound.get(&key);
        if bound.is_some_and(|bound| *bound != task) {
            return Err(no_run());
        }
        if self.is(Fault::ChecksAndRecordsApart) {
            drop(state);
            std::thread::yield_now();
            state = self.lock();
        }
        let started = self.start(task, true)?;
        let rest = started.as_ref().map(|live| Arc::clone(&live.rest));
        if let Some(live) = started {
            state.runs.insert(key, Run::fresh(task, live));
        }
        if state.poisoned.remove(&key) {
            self.end(&mut state, key, RunEnd::Stopped);
        }
        drop(state);
        if self.is(Fault::SubmitWaitsForTheRun)
            && let Some(rest) = rest
        {
            let _rested = rest.wait(Instant::now() + Duration::from_secs(2));
        }
        Ok(Submitted::New)
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        let key = self.key(run);
        let mut state = self.lock();
        match self.find(&state, &key, task) {
            Found::Own => {}
            Found::Other => {
                let stopped = state.runs[&key].end == Some(RunEnd::Stopped);
                if self.is(Fault::OtherTaskReadsAStoppedRun) && stopped {
                    return Ok(RunPoll::Ended(RunEnd::Stopped));
                }
                return Err(no_run());
            }
            Found::Free => {
                self.bind(&mut state, key, task);
                return Err(no_run());
            }
        }
        let run = state.runs.get_mut(&key).expect("the run was found");
        let seq = self.number(run.answered + 1);
        if let Some(cause) = run.end {
            return Ok(match run.outstanding.clone() {
                Some(request) => RunPoll::Asked { seq, request },
                None => RunPoll::Ended(cause),
            });
        }
        let closed = run.drain();
        if closed && self.is(Fault::ExitDropsWaitingRequests) {
            self.end(&mut state, key, RunEnd::Exited);
            return Ok(RunPoll::Ended(RunEnd::Exited));
        }
        if run.outstanding.is_none() {
            let next = loop {
                let next = if self.is(Fault::AheadHandsTheNewest) {
                    run.waiting.pop_back()
                } else {
                    run.waiting.pop_front()
                };
                let other = !matches!(next, Some(RunRequest::ModelCall(_)) | None);
                if !(self.is(Fault::HandsOverModelCallsAlone) && other) {
                    break next;
                }
            };
            run.outstanding = next;
        }
        if self.is(Fault::AheadDropsWaiting) {
            run.waiting.clear();
        }
        if self.is(Fault::CutsARequestAt64Bytes)
            && let Some(RunRequest::ModelCall(bytes)) = &mut run.outstanding
        {
            bytes.truncate(REQUEST_CUT);
        }
        if let Some(request) = run.outstanding.clone() {
            return Ok(RunPoll::Asked { seq, request });
        }
        if closed {
            self.end(&mut state, key, RunEnd::Exited);
            return Ok(RunPoll::Ended(RunEnd::Exited));
        }
        drop(state);
        if self.is(Fault::PollWaitsWhenIdle) {
            std::thread::sleep(WAIT);
        }
        Ok(RunPoll::Idle)
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        let low_bits = self.is(Fault::ComparesTheLow32BitsOfANumber);
        let seq = if low_bits { seq & 0xFFFF_FFFF } else { seq };
        let key = self.key(run);
        let mut state = self.lock();
        match self.find(&state, &key, task) {
            Found::Own => {}
            Found::Other => return Err(no_run()),
            Found::Free => {
                self.bind(&mut state, key, task);
                return Err(no_run());
            }
        }
        let unread = self.is(Fault::ReadsAnExitInEveryCall)
            && state.runs.get_mut(&key).is_some_and(Run::exit_unread);
        if unread {
            self.end(&mut state, key, RunEnd::Exited);
        }
        let run = state.runs.get_mut(&key).expect("the run was found");
        let answered = self.number(run.answered);
        let repeat = (1..=answered).contains(&seq);
        if run.end.is_some() {
            if self.is(Fault::AnswerAfterEndIsOk) && repeat {
                return Ok(());
            }
            return Err(refused("the run has ended"));
        }
        if repeat {
            if self.is(Fault::RepeatOfAnOldNumberRefused) && seq + 3 < answered {
                return Err(refused("the number is too old"));
            }
            if self.is(Fault::RepeatDelivers) && seq == answered {
                run.hand(reply);
            }
            return Ok(());
        }
        if run.outstanding.is_none() && self.is(Fault::AnswersARequestNoPollHandedOver) {
            run.drain();
            run.outstanding = run.waiting.pop_front();
        }
        let number = run.answered + 1;
        if run.outstanding.is_none() || seq != self.number(number) {
            return Err(refused("no request is outstanding under this number"));
        }
        if self.is(Fault::AnswerToAGonePeerRefused) && run.drain() {
            self.end(&mut state, key, RunEnd::Exited);
            return Err(refused("the run has ended"));
        }
        if self.is(Fault::RefusesAReplyOverTheFrame) && !reply.fits_one_frame() {
            self.end(&mut state, key, RunEnd::Broken);
            return Err(refused("the reply passes one frame"));
        }
        let mut carried = Some(reply);
        match (self.fault, &mut carried) {
            (Fault::CarriesCorrelationRepliesAlone, Some(reply)) => {
                if !matches!(reply, RunReply::Correlation(_)) {
                    carried = None;
                }
            }
            (Fault::CutsAModelReplyAt4096, Some(RunReply::Model(bytes))) => {
                bytes.truncate(REPLY_CUT);
            }
            (Fault::ThirdReplyRepeatsTheFirst, _) if number == 1 => {
                run.first_reply.clone_from(&carried);
            }
            (Fault::ThirdReplyRepeatsTheFirst, _) if number == 3 => {
                carried.clone_from(&run.first_reply);
            }
            _ => {}
        }
        if let Some(reply) = carried {
            run.hand(reply);
        }
        run.outstanding = None;
        run.answered = number;
        let rest = run.live.as_ref().map(|live| Arc::clone(&live.rest));
        drop(state);
        if self.is(Fault::AnswerWaitsForThePeer)
            && let Some(rest) = rest
        {
            let _rested = rest.wait(Instant::now() + Duration::from_secs(2));
        }
        Ok(())
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        let key = self.key(run);
        let mut state = self.lock();
        match self.find(&state, &key, task) {
            Found::Own => {}
            Found::Other => {
                let run = &state.runs[&key];
                let idle = run.end.is_none() && run.outstanding.is_none();
                if self.is(Fault::OtherTaskStopsAnIdleRun) && idle {
                    self.end(&mut state, key, RunEnd::Stopped);
                }
                return Err(no_run());
            }
            Found::Free => {
                if self.is(Fault::RefusedStopEndsTheLaterRun) {
                    state.poisoned.insert(key);
                }
                self.bind(&mut state, key, task);
                return Err(no_run());
            }
        }
        match state.runs[&key].end {
            None => {
                let reads = self.is(Fault::StopOfAGonePeerRecordsExited)
                    || self.is(Fault::ReadsAnExitInEveryCall);
                let gone = reads && state.runs.get_mut(&key).is_some_and(Run::exit_unread);
                let cause = if gone {
                    RunEnd::Exited
                } else {
                    RunEnd::Stopped
                };
                self.end(&mut state, key, cause);
                if self.is(Fault::StopEndsEveryRunOfTheTask) {
                    let runs = state.runs.iter();
                    let live = runs.filter(|(_, run)| run.end.is_none() && run.task == task);
                    let keys: Vec<Key> = live.map(|(key, _)| *key).collect();
                    for key in keys {
                        self.end(&mut state, key, RunEnd::Stopped);
                    }
                }
            }
            Some(_) if self.is(Fault::StopOfAnEndedRunRefused) => {
                return Err(refused("the run has ended"));
            }
            Some(RunEnd::Exited) if self.is(Fault::StopOverwritesAnExit) => {
                if let Some(run) = state.runs.get_mut(&key) {
                    run.end = Some(RunEnd::Stopped);
                }
            }
            Some(_) => {}
        }
        Ok(())
    }
}
