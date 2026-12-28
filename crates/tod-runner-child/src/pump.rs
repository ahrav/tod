use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{RunEnd, RunPoll};
use tod_core::run::{RunReply, RunRequest};

use crate::child::{self, Launch, Outcome, REAP_BOUND};
use crate::reaper::Handed;
use crate::wire;

pub(crate) type Ready = Arc<dyn Fn() + Send + Sync>;

/// The reader and the writer share one run's `State` with the port calls.
pub(crate) struct Run {
    state: Mutex<State>,
    changed: Condvar,
    grace: Duration,
    reaper: mpsc::Sender<Handed>,
    ready: OnceLock<Ready>,
}

#[derive(Default)]
struct State {
    end: Option<RunEnd>,
    /// The number of the last request handed over.
    asked: u64,
    /// The request handed over under `asked` until `answer` accepts its reply.
    outstanding: Option<RunRequest>,
    /// The request awaiting its hand-over to a poll.
    parked: Option<RunRequest>,
    /// The count of reply frames written whole.
    written: u64,
    /// The frame that `answer` accepted.
    reply: Option<Vec<u8>>,
    input: Option<ChildStdin>,
    /// The child while the run holds it. An end attempt at work or the reaper thread holds it in its place.
    child: Option<Child>,
    /// The end attempt at work, shared with each caller that waits behind it.
    ending: Option<Arc<Attempt>>,
    /// The count of end attempts; the first alone waits out the grace.
    attempts: u32,
    /// The count of kills sent; the end sequence sends one.
    kills: u32,
    /// Why the last end attempt left the child unreaped.
    unended: Option<PortError>,
    reaped: bool,
    #[cfg(test)]
    trace: Vec<Traced>,
    #[cfg(test)]
    behind: u32,
}

/// `Attempt` ties each waiting caller to the result of the end attempt it joined.
struct Attempt {
    deadline: Instant,
    result: OnceLock<Result<(), PortError>>,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Traced {
    pub(crate) begun: Instant,
    pub(crate) grace_end: Instant,
    pub(crate) killed: Option<Instant>,
    pub(crate) ended: Option<Instant>,
}

impl State {
    fn answered(&self) -> u64 {
        if self.outstanding.is_some() {
            self.asked - 1
        } else {
            self.asked
        }
    }

    fn ready(&self) -> bool {
        self.written == self.asked && self.parked.is_some()
    }
}

fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

fn overrun() -> PortError {
    PortError::new(
        PortErrorKind::Unavailable,
        "the killed child outlasted the end bound; the adapter finishes its reap",
    )
}

fn stuck() -> PortError {
    PortError::new(
        PortErrorKind::Unavailable,
        "the killed child reported a stop: it is dead or dying, and its process entry stays until the host exits",
    )
}

fn refusal_after_cleanup(reason: &str, cleanup: Result<(), PortError>) -> PortError {
    match cleanup {
        Ok(()) => refused(reason),
        Err(error) => refused(&format!("{reason}; {}", error.detail())),
    }
}

impl Run {
    pub(crate) fn start(
        launch: &Launch,
        reaper: mpsc::Sender<Handed>,
    ) -> Result<Arc<Self>, PortError> {
        let (process, input, output) = launch.start()?;
        let run = Arc::new(Self {
            state: Mutex::new(State {
                input: Some(input),
                child: Some(process),
                ..State::default()
            }),
            changed: Condvar::new(),
            grace: launch.grace_of(),
            reaper,
            ready: OnceLock::new(),
        });
        let reader = Arc::clone(&run);
        let writer = Arc::clone(&run);
        let started = thread::Builder::new()
            .name("tod-runner-child-reader".into())
            .spawn(move || reader.read(output))
            .and_then(|_| {
                thread::Builder::new()
                    .name("tod-runner-child-writer".into())
                    .spawn(move || writer.write())
            });
        match started {
            Ok(_) => Ok(run),
            Err(error) => {
                run.close(RunEnd::Broken);
                let _ = run.finish(Duration::ZERO, REAP_BOUND);
                run.abandon();
                Err(child::unavailable("a pipe thread failed to start", &error))
            }
        }
    }

    pub(crate) fn grace(&self) -> Duration {
        self.grace
    }

    pub(crate) fn on_ready(&self, ready: Ready) {
        let state = self.lock();
        let _ = self.ready.set(ready);
        if state.end.is_some() || state.ready() {
            self.call_ready(state);
        }
    }

    fn call_ready(&self, state: MutexGuard<'_, State>) {
        let ready = self.ready.get();
        drop(state);
        if let Some(ready) = ready {
            ready();
        }
    }

    /// `finish` releases the state lock before `child::end`, and `write` releases it before the pipe write.
    pub(crate) fn reaped(&self) -> bool {
        self.lock().reaped
    }

    #[cfg(test)]
    pub(crate) fn pid(&self) -> Option<u32> {
        self.lock().child.as_ref().map(Child::id)
    }

    #[cfg(test)]
    pub(crate) fn trace(&self) -> Vec<Traced> {
        self.lock().trace.clone()
    }

    /// Seeds the end-attempt and kill counts to simulate a prior attempt.
    #[cfg(test)]
    pub(crate) fn preset(&self, attempts: u32, kills: u32) {
        let mut state = self.lock();
        state.attempts = attempts;
        state.kills = kills;
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn poll(self: &Arc<Self>) -> Result<RunPoll, PortError> {
        let mut state = self.lock();
        if let Some(cause) = state.end {
            drop(state);
            self.end(cause)?;
            return Ok(RunPoll::Ended(cause));
        }
        if let Some(request) = &state.outstanding {
            return Ok(RunPoll::Asked {
                seq: state.asked,
                request: request.clone(),
            });
        }
        if state.ready()
            && let Some(request) = state.parked.take()
        {
            state.asked += 1;
            state.outstanding = Some(request.clone());
            self.changed.notify_all();
            return Ok(RunPoll::Asked {
                seq: state.asked,
                request,
            });
        }
        Ok(RunPoll::Idle)
    }

    pub(crate) fn answer(self: &Arc<Self>, seq: u64, reply: &RunReply) -> Result<(), PortError> {
        let mut state = self.lock();
        if let Some(cause) = state.end {
            drop(state);
            return Err(refusal_after_cleanup("the run has ended", self.end(cause)));
        }
        if (1..=state.answered()).contains(&seq) {
            return Ok(());
        }
        if state.outstanding.is_none() || seq != state.asked {
            return Err(refused("no poll handed over a request under this number"));
        }
        if let Ok(frame) = wire::reply_frame(reply) {
            state.outstanding = None;
            state.reply = Some(frame);
            self.changed.notify_all();
            return Ok(());
        }
        self.record(&mut state, RunEnd::Broken);
        drop(state);
        Err(refusal_after_cleanup(
            "the reply fails to encode or passes the frame bound",
            self.finish(self.grace, REAP_BOUND),
        ))
    }

    pub(crate) fn end(self: &Arc<Self>, cause: RunEnd) -> Result<(), PortError> {
        self.close(cause);
        self.finish(self.grace, REAP_BOUND)
    }

    /// Returns whether the child still needs reaping.
    pub(crate) fn close(&self, cause: RunEnd) -> bool {
        let mut state = self.lock();
        if state.reaped {
            return false;
        }
        self.record(&mut state, cause);
        true
    }

    /// `record` preserves the first end cause. It keeps `input` and `reply` exactly when that cause is
    /// `RunEnd::Stopped` and `reply` is `Some`.
    fn record(&self, state: &mut State, cause: RunEnd) {
        let first = *state.end.get_or_insert(cause);
        state.outstanding = None;
        state.parked = None;
        if first != RunEnd::Stopped || state.reply.is_none() {
            state.reply = None;
            state.input = None;
        }
        self.changed.notify_all();
    }

    pub(crate) fn finish(
        self: &Arc<Self>,
        grace: Duration,
        reap_bound: Duration,
    ) -> Result<(), PortError> {
        let mut state = self.lock();
        if state.reaped {
            return Ok(());
        }
        if let Some(attempt) = state.ending.clone() {
            return self.behind(state, &attempt);
        }
        let Some(mut process) = state.child.take() else {
            return Err(state.unended.clone().unwrap_or_else(overrun));
        };
        let grace = if state.attempts == 0 {
            grace
        } else {
            Duration::ZERO
        };
        state.attempts += 1;
        let begun = Instant::now();
        let grace_end = begun + grace;
        let attempt = Arc::new(Attempt {
            deadline: grace_end + reap_bound,
            result: OnceLock::new(),
        });
        state.ending = Some(Arc::clone(&attempt));
        state.unended = None;
        let kill = state.kills == 0;
        #[cfg(test)]
        state.trace.push(Traced {
            begun,
            grace_end,
            killed: None,
            ended: None,
        });
        drop(state);
        let (killed, outcome) = child::end(&mut process, grace_end, attempt.deadline, kill);
        let mut state = self.lock();
        #[cfg(test)]
        if let Some(last) = state.trace.last_mut() {
            last.killed = killed;
            last.ended = Some(Instant::now());
        }
        state.ending = None;
        state.kills += u32::from(killed.is_some());
        let result = match outcome {
            Outcome::Reaped => {
                state.reaped = true;
                Ok(())
            }
            Outcome::Failed(error) => {
                state.child = Some(process);
                Err(child::unavailable("the child could not be ended", &error))
            }
            Outcome::Late => Err(self.hand_over(&mut state, process)),
            Outcome::Stuck => Err(stuck()),
        };
        state.unended = result.clone().err();
        let _ = attempt.result.set(result.clone());
        self.changed.notify_all();
        result
    }

    /// A waiting caller returns the result of the end attempt it joined, even if another attempt starts before the
    /// caller wakes.
    fn behind(&self, mut state: MutexGuard<'_, State>, joined: &Attempt) -> Result<(), PortError> {
        #[cfg(test)]
        {
            state.behind += 1;
        }
        loop {
            if let Some(result) = joined.result.get() {
                return result.clone();
            }
            let now = Instant::now();
            if now >= joined.deadline {
                break;
            }
            state = self
                .changed
                .wait_timeout(state, joined.deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if state.reaped {
            return Ok(());
        }
        Err(PortError::new(
            PortErrorKind::Unavailable,
            "the end attempt at work passed its deadline",
        ))
    }

    /// The adapter's reaper thread takes the killed child and reads its status until its exit. Where the reaper
    /// thread has ended, the child stays with the run for a later call's status read.
    fn hand_over(self: &Arc<Self>, state: &mut State, process: Child) -> PortError {
        let handed = Handed {
            run: Arc::clone(self),
            child: process,
            kill: false,
        };
        match self.reaper.send(handed) {
            Ok(()) => overrun(),
            Err(mpsc::SendError(handed)) => {
                state.child = Some(handed.child);
                PortError::new(
                    PortErrorKind::Unavailable,
                    "the killed child outlasted the end bound and the reaper thread has ended",
                )
            }
        }
    }

    pub(crate) fn abandon(self: &Arc<Self>) {
        let mut state = self.lock();
        let kill = state.kills == 0;
        if let Some(child) = state.child.take() {
            let handed = Handed {
                run: Arc::clone(self),
                child,
                kill,
            };
            if let Err(mpsc::SendError(handed)) = self.reaper.send(handed) {
                state.child = Some(handed.child);
            }
        }
    }

    /// The reaper thread collected the run's child.
    pub(crate) fn collected(&self) {
        let mut state = self.lock();
        state.reaped = true;
        self.changed.notify_all();
        self.call_ready(state);
    }

    /// `status` returned `Status::Stopped` for the child.
    pub(crate) fn stuck(&self) {
        let mut state = self.lock();
        state.unended = Some(stuck());
        self.call_ready(state);
    }

    fn read(&self, mut output: ChildStdout) {
        loop {
            let read = wire::read_request(&mut output);
            let mut state = self.lock();
            if state.end.is_some() {
                return;
            }
            let cause = match read {
                Ok(Some(request)) => {
                    state.parked = Some(request);
                    #[cfg(test)]
                    self.changed.notify_all();
                    if state.ready() {
                        self.call_ready(state);
                        state = self.lock();
                    }
                    while state.parked.is_some() && state.end.is_none() {
                        state = self.wait(state);
                    }
                    if state.end.is_some() {
                        return;
                    }
                    continue;
                }
                Ok(None) => RunEnd::Exited,
                Err(_) => RunEnd::Broken,
            };
            self.record(&mut state, cause);
            self.call_ready(state);
            return;
        }
    }

    fn write(&self) {
        loop {
            let (frame, mut input) = {
                let mut state = self.lock();
                while state.end.is_none() && state.reply.is_none() {
                    state = self.wait(state);
                }
                let open = matches!(state.end, None | Some(RunEnd::Stopped));
                match (state.reply.take(), state.input.take()) {
                    (Some(frame), Some(input)) if open => (frame, input),
                    _ => return,
                }
            };
            let written = input.write_all(&frame).and_then(|()| input.flush());
            let mut state = self.lock();
            if written.is_err() {
                self.record(&mut state, RunEnd::Exited);
                self.call_ready(state);
                return;
            }
            state.written += 1;
            if state.end.is_some() {
                return;
            }
            state.input = Some(input);
            if state.ready() {
                self.call_ready(state);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, Read, Write, pipe};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::{Arc, OnceLock, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::runner::{RunEnd, RunPoll};
    use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply};

    use super::{Attempt, Run, Traced};
    use crate::child::{self, END_BOUND, Launch, MAX_GRACE, REAP_BOUND};
    use crate::roles;
    use crate::wire;

    const PACE: Duration = Duration::from_millis(1);
    /// `BOUND` paced waits span 20 seconds, the cases' hang guard.
    const BOUND: u32 = 20_000;
    const GRACE: Duration = Duration::from_millis(200);
    const OVERRUN: &str = "the killed child outlasted the end bound; the adapter finishes its reap";

    /// A run whose child keeps running after its input closes.
    fn lingering(grace: Duration) -> (Arc<Run>, u32) {
        let run = Run::start(&roles::lingering(grace), reaper()).expect("the shell starts");
        let pid = run
            .lock()
            .child
            .as_ref()
            .expect("the run holds its child")
            .id();
        (run, pid)
    }

    fn reaper() -> std::sync::mpsc::Sender<crate::reaper::Handed> {
        crate::reaper::start().expect("the reaper thread starts")
    }

    /// The count of end attempts and the count of kills the run made.
    fn counts(run: &Run) -> (u32, u32) {
        let state = run.lock();
        (state.attempts, state.kills)
    }

    #[track_caller]
    fn attempt(run: &Run) -> Traced {
        for _ in 0..BOUND {
            if let Some(attempt) = run.trace().last() {
                return *attempt;
            }
            thread::sleep(PACE);
        }
        panic!("no end attempt begins in {BOUND} paces");
    }

    #[track_caller]
    fn asked(run: &Arc<Run>) {
        for _ in 0..BOUND {
            let polled = Arc::clone(run);
            match roles::guarded("a poll", move || polled.poll()) {
                Ok(RunPoll::Idle) => thread::sleep(PACE),
                polled => {
                    let first = RunPoll::Asked {
                        seq: 1,
                        request: roles::request(),
                    };
                    assert_eq!(polled, Ok(first), "the child's request is handed over");
                    return;
                }
            }
        }
        panic!("the child's request arrives in {BOUND} paces");
    }

    #[track_caller]
    fn observed(run: &Arc<Run>, stands: impl Fn(&super::State) -> bool + Send + 'static) {
        let run = Arc::clone(run);
        roles::guarded("the reader's transition", move || {
            let mut state = run.lock();
            while !stands(&state) {
                state = run.wait(state);
            }
        });
    }

    struct HeldClock(u32);

    impl HeldClock {
        fn now(pid: u32) -> Self {
            child::set_clock(pid, Some(Instant::now()));
            Self(pid)
        }
    }

    impl Drop for HeldClock {
        fn drop(&mut self) {
            child::set_clock(self.0, None);
        }
    }

    fn read_to_end(mut witness: io::PipeReader) -> Vec<u8> {
        roles::guarded("the witness read", move || {
            let mut seen = Vec::new();
            witness.read_to_end(&mut seen).map(|_| seen)
        })
        .expect("the witness pipe reads to its end")
    }

    #[test]
    fn an_act_ahead_of_the_function_gives_its_one_word_once_the_run_holds_it() {
        let (_witness, writer) = pipe().expect("a witness pipe");
        for launch in [roles::asking(&writer, GRACE), Launch::new("/bin/true")] {
            let run = Run::start(&launch, reaper()).expect("the child starts");
            observed(&run, |state| state.ready() || state.end.is_some());
            let (ready, word) = mpsc::channel();
            run.on_ready(Arc::new(move || {
                let _ = ready.send(());
            }));
            assert_eq!(word.try_iter().count(), 1, "{launch:?}");
            let ended = roles::guarded("the end", move || run.end(RunEnd::Stopped));
            assert_eq!(ended, Ok(()), "{launch:?}");
        }
    }

    #[test]
    fn a_written_reply_gives_the_word_for_a_request_that_stands_parked_behind_it() {
        let (output, mut requests) = pipe().expect("a pipe of requests");
        let frame = wire::request_frame(&roles::request()).expect("the request fits one frame");
        let sent = requests.write_all(&frame.repeat(2));
        sent.expect("the pipe holds two requests");
        let output = format!("/proc/{}/fd/{}", std::process::id(), output.as_raw_fd());
        let copies = Launch::new("/bin/cat").arg(output);
        let run = Run::start(&copies, reaper()).expect("the child starts");
        observed(&run, super::State::ready);
        assert_eq!(
            run.poll(),
            Ok(RunPoll::Asked {
                seq: 1,
                request: roles::request()
            })
        );
        observed(&run, |state| state.parked.is_some());
        let (ready, word) = mpsc::channel();
        run.on_ready(Arc::new(move || {
            let _ = ready.send(());
        }));
        assert_eq!(word.try_iter().count(), 0, "the first reply is unwritten");
        assert_eq!(run.answer(1, &RunReply::Stepped), Ok(()));
        let written = word.recv_timeout(roles::HANG_GUARD);
        written.expect("the writer's word");
        let request = roles::request();
        assert_eq!(run.poll(), Ok(RunPoll::Asked { seq: 2, request }));
        assert_eq!(word.try_iter().count(), 0, "one word");
        drop(requests);
        let ended = roles::guarded("the end", move || run.end(RunEnd::Stopped));
        assert_eq!(ended, Ok(()));
    }

    #[test]
    fn an_attempt_past_its_deadline_hands_the_killed_child_to_a_thread() {
        let (run, pid) = lingering(Duration::ZERO);
        run.close(RunEnd::Stopped);
        let ended = {
            let run = Arc::clone(&run);
            roles::guarded("the attempt", move || {
                run.finish(run.grace(), Duration::ZERO)
            })
        };
        assert!(
            matches!(&ended, Err(error) if error.kind() == PortErrorKind::Unavailable
                && error.detail()
                    == "the killed child outlasted the end bound; the adapter finishes its reap"),
            "a reap bound of zero judges the deadline before the status behind the kill: {ended:?}"
        );
        assert_eq!(counts(&run), (1, 1), "the attempt sent one kill");
        let mut polls = 0;
        let end = loop {
            let polled = Arc::clone(&run);
            match roles::guarded("a poll", move || polled.poll()) {
                Ok(poll) => break poll,
                Err(error) => assert_eq!(
                    Err(error),
                    ended,
                    "a poll before the thread's reap reads the hand-over"
                ),
            }
            polls += 1;
            assert!(polls < BOUND, "the thread reaps the killed child");
            thread::sleep(PACE);
        };
        assert_eq!(
            end,
            RunPoll::Ended(RunEnd::Stopped),
            "a poll behind the thread's reap reads the run's end"
        );
        assert_eq!(
            counts(&run),
            (1, 1),
            "the polls behind the hand-over make no attempt, so no second grace and no second kill"
        );
        assert!(roles::gone(pid), "the thread collected the child");
    }

    #[test]
    fn a_caller_behind_an_end_attempt_returns_with_it() {
        let (run, pid) = lingering(Duration::from_millis(200));
        let held = HeldClock::now(pid);
        run.close(RunEnd::Stopped);
        let (done, first) = mpsc::channel();
        let leader = Arc::clone(&run);
        thread::spawn(move || {
            let _ = done.send(leader.finish(leader.grace(), Duration::ZERO));
        });
        let mut paces = 0;
        while run.lock().attempts == 0 {
            paces += 1;
            assert!(paces < BOUND, "the first attempt begins");
            thread::sleep(PACE);
        }
        let (done, second) = mpsc::channel();
        let joiner = Arc::clone(&run);
        thread::spawn(move || {
            let _ = done.send(joiner.end(RunEnd::Stopped));
        });
        let mut paces = 0;
        while run.lock().behind == 0 {
            paces += 1;
            assert!(
                paces < BOUND,
                "the second caller enters the wait behind the first attempt, whose clock stands inside its grace"
            );
            thread::sleep(PACE);
        }
        drop(held);
        let first = first
            .recv_timeout(roles::HANG_GUARD)
            .expect("the first caller returns inside the hang guard");
        let second = second
            .recv_timeout(roles::HANG_GUARD)
            .expect("the second caller returns inside the hang guard");
        assert!(
            matches!(&first, Err(error) if error.kind() == PortErrorKind::Unavailable),
            "a reap bound of zero leaves the killed child to the thread: {first:?}"
        );
        assert!(
            matches!(&second, Err(error) if error.kind() == PortErrorKind::Unavailable),
            "the caller behind the attempt returns with it, ahead of the thread's reap: {second:?}"
        );
        assert_eq!(
            run.lock().behind,
            1,
            "the second caller entered the wait behind the first attempt"
        );
        assert_eq!(
            counts(&run),
            (1, 1),
            "two callers made one end attempt, so one grace, and one kill"
        );
    }

    #[test]
    fn a_later_attempt_skips_the_grace_and_kills_only_where_no_kill_was_sent() {
        let (run, pid) = lingering(Duration::from_millis(200));
        run.close(RunEnd::Stopped);
        run.preset(1, 0);
        let ended = {
            let run = Arc::clone(&run);
            roles::guarded("the later attempt", move || {
                run.finish(run.grace(), REAP_BOUND)
            })
        };
        assert_eq!(ended, Ok(()), "the later attempt kills and reaps the child");
        let attempt = *run.trace().last().expect("the attempt is recorded");
        assert_eq!(
            attempt.grace_end, attempt.begun,
            "a later attempt starts its kill at once: {attempt:?}"
        );
        assert!(
            attempt.killed.is_some(),
            "a later attempt sends the kill where the run counts none"
        );
        assert_eq!(counts(&run), (2, 1), "the later attempt sent one kill");
        assert!(roles::gone(pid), "the later attempt reaps the child");

        let (hand, handed) = mpsc::channel();
        let run = Run::start(&roles::lingering(Duration::from_millis(200)), hand)
            .expect("the shell starts");
        run.close(RunEnd::Stopped);
        run.preset(1, 1);
        let ended = {
            let run = Arc::clone(&run);
            roles::guarded("the later attempt", move || {
                run.finish(run.grace(), Duration::ZERO)
            })
        };
        assert!(
            matches!(&ended, Err(error) if error.kind() == PortErrorKind::Unavailable),
            "the child stands at a deadline of zero: {ended:?}"
        );
        let attempt = *run.trace().last().expect("the attempt is recorded");
        assert_eq!(
            attempt.grace_end, attempt.begun,
            "a later attempt starts its kill at once: {attempt:?}"
        );
        assert_eq!(
            (attempt.killed, counts(&run)),
            (None, (2, 1)),
            "a later attempt sends the kill only where the run counts none"
        );
        let mut late = handed
            .recv_timeout(roles::HANG_GUARD)
            .expect("the attempt hands the standing child over");
        assert!(!late.kill, "the hand-over owes no kill");
        assert!(
            late.child.try_wait().expect("the status reads").is_none(),
            "the child runs on behind an attempt that sent no kill"
        );
        late.child.kill().expect("the case kills the child");
        let status = late.child.wait().expect("the case collects the child");
        assert_eq!(status.signal(), Some(9), "the case's kill ends the child");
    }

    #[test]
    fn a_caller_behind_an_attempt_returns_that_attempts_own_result() {
        let (run, pid) = lingering(Duration::from_millis(200));
        run.close(RunEnd::Stopped);
        let first = Arc::new(Attempt {
            deadline: Instant::now() + roles::HANG_GUARD,
            result: OnceLock::new(),
        });
        {
            let mut state = run.lock();
            state.attempts = 1;
            state.ending = Some(Arc::clone(&first));
        }
        let (done, joined) = mpsc::channel();
        let waiter = Arc::clone(&run);
        thread::spawn(move || {
            let _ = done.send(waiter.finish(waiter.grace(), REAP_BOUND));
        });
        let mut paces = 0;
        while run.lock().behind == 0 {
            paces += 1;
            assert!(
                paces < BOUND,
                "the caller enters the wait behind the first attempt"
            );
            thread::sleep(PACE);
        }
        let refused = child::unavailable(
            "the child could not be ended",
            &std::io::Error::from_raw_os_error(1),
        );
        let second = Arc::new(Attempt {
            deadline: Instant::now() + roles::HANG_GUARD,
            result: OnceLock::new(),
        });
        {
            let mut state = run.lock();
            let _ = first.result.set(Err(refused.clone()));
            state.unended = None;
            state.attempts = 2;
            state.ending = Some(Arc::clone(&second));
            run.changed.notify_all();
        }
        let joined = joined
            .recv_timeout(roles::HANG_GUARD)
            .expect("the caller returns inside the hang guard");
        assert_eq!(
            joined,
            Err(refused),
            "the caller returns the first attempt's own detail and error number, though a second attempt began before it woke"
        );
        {
            let mut state = run.lock();
            let _ = second.result.set(Ok(()));
            state.ending = None;
        }
        roles::guarded("the stop", move || run.end(RunEnd::Stopped))
            .expect("a later attempt kills and reaps the child");
        assert!(roles::gone(pid), "the stop reaps the child");
    }

    #[test]
    fn a_stop_read_inside_the_grace_sends_no_kill_and_leaves_a_final_result() {
        let detail = "the killed child reported a stop: it is dead or dying, and its process entry stays until the host exits";
        for sent in [0, 1] {
            let launch = Launch::new("/bin/sh")
                .grace(Duration::from_millis(200))
                .expect("a grace inside the bound");
            let run = Run::start(&launch, reaper()).expect("the shell starts");
            let pid = run.pid().expect("the run holds its child");
            run.close(RunEnd::Stopped);
            run.preset(sent, sent);
            let ended = {
                let run = Arc::clone(&run);
                roles::guarded("the attempt", move || {
                    child::STOP_READ.with(|stop| stop.set(true));
                    run.finish(run.grace(), REAP_BOUND)
                })
            };
            assert!(
                matches!(&ended, Err(error) if error.kind() == PortErrorKind::Unavailable
                    && error.detail() == detail),
                "a stop status read inside the grace of a run that sent {sent} kills ends the attempt with the final result of a stop: {ended:?}"
            );
            let attempt = *run.trace().last().expect("the attempt is recorded");
            assert_eq!(
                (attempt.killed, counts(&run)),
                (None, (sent + 1, sent)),
                "the attempt that read the stop sends no kill and counts none: {attempt:?}"
            );
            for call in ["poll", "stop"] {
                let later = Arc::clone(&run);
                let read = roles::guarded("a later call", move || match call {
                    "poll" => later.poll().map(|_| ()),
                    _ => later.end(RunEnd::Stopped),
                });
                assert_eq!(
                    read, ended,
                    "a later {call} reads the final result of the stop"
                );
            }
            assert_eq!(
                counts(&run),
                (sent + 1, sent),
                "the later calls make no attempt and count no kill"
            );
            assert!(
                roles::gone(pid),
                "the stop read collected the shell at its exit, so the pass of {sent} kills leaves no process under its id"
            );
        }
    }

    #[test]
    fn cleanup_refusal_preserves_the_os_error_number() {
        let error = crate::child::unavailable(
            "the child could not be ended",
            &std::io::Error::from_raw_os_error(1),
        );
        for reason in [
            "the run has ended",
            "the reply fails to encode or passes the frame bound",
        ] {
            let refused = super::refusal_after_cleanup(reason, Err(error.clone()));
            assert_eq!(refused.kind(), tod_core::port_error::PortErrorKind::Refused);
            assert_eq!(
                refused.detail(),
                format!("{reason}; the child could not be ended (os error 1)")
            );
        }
    }

    #[test]
    fn a_run_holds_the_grace_of_its_launch() {
        let grace = Duration::from_millis(7);
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let launch = Launch::new("/bin/sh")
                .grace(grace)
                .expect("a grace inside the bound");
            let run = Run::start(&launch, reaper()).expect("the shell starts");
            assert_eq!(run.grace(), grace, "the run keeps its launch's grace");
            let _ = done.send(run.end(RunEnd::Stopped));
        });
        result
            .recv_timeout(Duration::from_secs(20))
            .expect("the stop returns inside the hang guard")
            .expect("the stop of a child that exits at its input's end");
    }

    #[test]
    fn the_longest_grace_is_held_whole_and_its_attempt_ends_at_the_end_bound() {
        let (run, pid) = lingering(MAX_GRACE);
        child::set_clock(pid, Some(Instant::now()));
        run.close(RunEnd::Stopped);
        let (done, ended) = mpsc::channel();
        let ending = Arc::clone(&run);
        thread::spawn(move || {
            let _ = done.send(ending.end(RunEnd::Stopped));
        });
        let begun = attempt(&run);
        assert_eq!(
            begun.grace_end - begun.begun,
            Duration::from_millis(8_000),
            "the attempt's grace is the launch's 8,000 ms: {begun:?}"
        );
        child::set_clock(pid, Some(begun.grace_end - PACE));
        for _ in 0..20 {
            thread::sleep(PACE);
            assert!(
                !roles::gone(pid) && !roles::exited(pid) && ended.try_recv().is_err(),
                "one millisecond short of 8,000 ms the child runs on unkilled and the attempt is at work"
            );
        }
        child::set_clock(pid, Some(begun.grace_end));
        let result = ended
            .recv_timeout(roles::HANG_GUARD)
            .expect("the attempt returns once its clock reads the grace's end");
        assert_eq!(
            result,
            Ok(()),
            "at 8,000 ms the attempt kills and reaps the child"
        );
        assert!(
            attempt(&run).killed.is_some() && counts(&run) == (1, 1),
            "the attempt sent the run's one kill at its grace's end"
        );
        assert!(roles::gone(pid), "the attempt reaps the child");
        child::set_clock(pid, None);

        let (hand, handed) = mpsc::channel();
        let run = Run::start(&roles::lingering(MAX_GRACE), hand).expect("the shell starts");
        let pid = run.pid().expect("the run holds its child");
        child::set_clock(pid, Some(Instant::now()));
        run.close(RunEnd::Stopped);
        run.preset(0, 1);
        let (done, ended) = mpsc::channel();
        let ending = Arc::clone(&run);
        thread::spawn(move || {
            let _ = done.send(ending.end(RunEnd::Stopped));
        });
        let begun = attempt(&run);
        child::set_clock(pid, Some(begun.begun + END_BOUND - PACE));
        for _ in 0..20 {
            thread::sleep(PACE);
            assert!(
                ended.try_recv().is_err(),
                "one millisecond short of 10,000 ms behind its start, the attempt of a child that stands is at work"
            );
        }
        child::set_clock(pid, Some(begun.begun + END_BOUND));
        let result = ended
            .recv_timeout(roles::HANG_GUARD)
            .expect("the attempt returns once its clock reads 10,000 ms behind its start");
        assert!(
            matches!(&result, Err(error) if error.kind() == PortErrorKind::Unavailable
                && error.detail() == OVERRUN),
            "at 10,000 ms behind its start the attempt of the longest grace hands the standing child over: {result:?}"
        );
        let mut late = handed
            .recv_timeout(roles::HANG_GUARD)
            .expect("the attempt hands the standing child over");
        assert!(!late.kill, "the hand-over owes no kill");
        let status = roles::guarded("the collection", move || {
            late.child.kill().expect("the case kills the child");
            late.child.wait().expect("the case collects the child")
        });
        assert_eq!(status.signal(), Some(9), "the case's kill ends the child");
        child::set_clock(pid, None);
    }

    #[test]
    fn a_reply_the_writer_has_yet_to_take_reaches_the_child_behind_a_stop_alone() {
        let reply = wire::reply_frame(&RunReply::Model(vec![7; 64])).expect("the reply encodes");
        for (cause, read) in [
            (RunEnd::Stopped, reply.clone()),
            (RunEnd::Broken, Vec::new()),
            (RunEnd::Exited, Vec::new()),
        ] {
            let due = [read.as_slice(), roles::DRAINED].concat();
            let (witness, writer) = pipe().expect("a witness pipe");
            let run = Run::start(&roles::relaying(None, &writer, GRACE), reaper())
                .expect("the shell starts");
            let pid = run.pid().expect("the run holds its child");
            asked(&run);
            drop(writer);
            let held = HeldClock::now(pid);
            {
                let mut state = run.lock();
                state.outstanding = None;
                state.reply = Some(reply.clone());
                run.record(&mut state, cause);
            }
            let (done, ended) = mpsc::channel();
            let ending = Arc::clone(&run);
            thread::spawn(move || {
                let _ = done.send(ending.finish(ending.grace(), REAP_BOUND));
            });
            let seen = read_to_end(witness);
            drop(held);
            assert!(
                seen == due,
                "behind {cause:?} the child reads {} bytes of the accepted reply that the writer had yet to take and marks its input's end, and {} bytes with the mark are due",
                seen.len(),
                due.len()
            );
            let ended = ended
                .recv_timeout(roles::HANG_GUARD)
                .expect("the attempt returns inside the hang guard");
            assert_eq!(
                ended,
                Ok(()),
                "the child exits at its input's end and the attempt reaps it"
            );
            assert!(roles::gone(pid), "the attempt reaps the child");
        }
    }

    #[test]
    fn a_reply_inside_the_writers_write_at_a_stop_reaches_a_child_that_reads_inside_the_grace() {
        let (gate_reader, gate) = pipe().expect("a gate pipe");
        let (witness, writer) = pipe().expect("a witness pipe");
        let launch = roles::relaying(Some(&gate_reader), &writer, GRACE);
        let run = Run::start(&launch, reaper()).expect("the shell starts");
        let pid = run.pid().expect("the run holds its child");
        asked(&run);
        drop((writer, gate_reader));
        let reply = RunReply::Model(vec![7; MAX_FRAME_BODY_LEN - 8]);
        let frame = wire::reply_frame(&reply).expect("the reply encodes");
        let answering = Arc::clone(&run);
        let answered = roles::guarded("the answer", move || answering.answer(1, &reply));
        assert_eq!(answered, Ok(()), "answer 1 is accepted");
        let mut paces = 0;
        loop {
            let state = run.lock();
            if state.reply.is_none() && state.input.is_none() {
                break;
            }
            drop(state);
            paces += 1;
            assert!(
                paces < BOUND,
                "the writer takes the reply into a write that the child's unread pipe blocks"
            );
            thread::sleep(PACE);
        }
        let held = HeldClock::now(pid);
        let (done, stopped) = mpsc::channel();
        let stopping = Arc::clone(&run);
        thread::spawn(move || {
            let _ = done.send(stopping.end(RunEnd::Stopped));
        });
        attempt(&run);
        {
            let state = run.lock();
            assert!(
                state.end == Some(RunEnd::Stopped) && state.input.is_none() && state.written == 0,
                "the stop is recorded and its attempt at work while the writer is inside its write"
            );
        }
        drop(gate);
        let seen = read_to_end(witness);
        drop(held);
        let due = [frame.as_slice(), roles::DRAINED].concat();
        assert!(
            seen == due,
            "the child reads {} bytes of the reply that the stop found inside the writer's write and marks its input's end, and {} bytes with the mark are due",
            seen.len(),
            due.len()
        );
        let stopped = stopped
            .recv_timeout(roles::HANG_GUARD)
            .expect("the stop returns inside the hang guard");
        assert_eq!(
            stopped,
            Ok(()),
            "the child exits at its input's end, which the writer closes behind the whole frame"
        );
        assert!(roles::gone(pid), "the stop reaps the child");
        assert_eq!(
            run.lock().written,
            1,
            "the writer counts the frame written whole"
        );
    }

    #[test]
    fn a_caller_behind_a_refused_kill_returns_the_attempts_own_error_with_it() {
        let (run, pid) = lingering(GRACE);
        child::refuse_kill(pid, true);
        child::set_clock(pid, Some(Instant::now()));
        run.close(RunEnd::Stopped);
        let (done, first) = mpsc::channel();
        let leader = Arc::clone(&run);
        thread::spawn(move || {
            let _ = done.send(leader.end(RunEnd::Stopped));
        });
        attempt(&run);
        let (done, second) = mpsc::channel();
        let joiner = Arc::clone(&run);
        thread::spawn(move || {
            let result = joiner.end(RunEnd::Stopped);
            let _ = done.send((result, Instant::now()));
        });
        let mut paces = 0;
        while run.lock().behind == 0 {
            paces += 1;
            assert!(
                paces < BOUND,
                "the second caller enters the wait behind the attempt, whose clock stands inside its grace"
            );
            thread::sleep(PACE);
        }
        child::set_clock(pid, None);
        let first = first
            .recv_timeout(roles::HANG_GUARD)
            .expect("the first caller returns inside the hang guard");
        let (second, returned) = second
            .recv_timeout(roles::HANG_GUARD)
            .expect("the second caller returns inside the hang guard");
        let refused = child::unavailable(
            "the child could not be ended",
            &io::Error::from_raw_os_error(1),
        );
        assert_eq!(
            first,
            Err(refused),
            "the attempt whose kill the system refuses answers Unavailable with the system's error number"
        );
        assert_eq!(
            second, first,
            "the caller behind the attempt returns the attempt's own result, its detail and error number included"
        );
        let ended = attempt(&run).ended.expect("the attempt ended");
        assert!(
            returned >= ended,
            "the caller behind the attempt returns no sooner than the attempt ends"
        );
        let behind = run.lock().behind;
        assert_eq!(
            (behind, counts(&run)),
            (1, (1, 0)),
            "two callers made one end attempt, whose refused kill counts as unsent"
        );
        child::refuse_kill(pid, false);
        let stopped = roles::guarded("the stop", move || run.end(RunEnd::Stopped));
        assert_eq!(stopped, Ok(()), "a later attempt kills and reaps the child");
        assert!(roles::gone(pid), "the stop reaps the child");
    }
}
