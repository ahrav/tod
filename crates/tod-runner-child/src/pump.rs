use std::io::Write;
use std::process::{Child, ChildStdin, ChildStdout};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{RunEnd, RunPoll};
use tod_core::run::{RunReply, RunRequest};

use crate::child::{self, Launch};
use crate::wire;

pub(crate) struct Run {
    state: Mutex<State>,
    changed: Condvar,
    grace: Duration,
}

#[derive(Default)]
struct State {
    end: Option<RunEnd>,
    asked: u64,
    outstanding: Option<RunRequest>,
    parked: Option<RunRequest>,
    written: u64,
    reply: Option<Vec<u8>>,
    input: Option<ChildStdin>,
    child: Option<Child>,
    reaped: bool,
}

impl State {
    fn answered(&self) -> u64 {
        if self.outstanding.is_some() {
            self.asked - 1
        } else {
            self.asked
        }
    }
}

fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

impl Run {
    pub(crate) fn start(launch: &Launch) -> Result<Arc<Self>, PortError> {
        let (process, input, output) = launch.start()?;
        let run = Arc::new(Self {
            state: Mutex::new(State {
                input: Some(input),
                child: Some(process),
                ..State::default()
            }),
            changed: Condvar::new(),
            grace: launch.grace_of(),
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
                run.end_within(RunEnd::Broken, Duration::ZERO);
                Err(child::unavailable("a pipe thread failed to start", &error))
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn poll(&self) -> RunPoll {
        let mut state = self.lock();
        if let Some(cause) = state.end {
            drop(state);
            self.end(cause);
            return RunPoll::Ended(cause);
        }
        if let Some(request) = &state.outstanding {
            return RunPoll::Asked {
                seq: state.asked,
                request: request.clone(),
            };
        }
        if state.written == state.asked
            && let Some(request) = state.parked.take()
        {
            state.asked += 1;
            state.outstanding = Some(request.clone());
            self.changed.notify_all();
            return RunPoll::Asked {
                seq: state.asked,
                request,
            };
        }
        RunPoll::Idle
    }

    pub(crate) fn answer(&self, seq: u64, reply: &RunReply) -> Result<(), PortError> {
        let mut state = self.lock();
        if state.end.is_some() {
            return Err(refused("the run has ended"));
        }
        if (1..=state.answered()).contains(&seq) {
            return Ok(());
        }
        if state.outstanding.is_none() || seq != state.asked {
            return Err(refused("no poll handed over a request under this number"));
        }
        match wire::reply_frame(reply) {
            Ok(frame) => {
                state.outstanding = None;
                state.reply = Some(frame);
                self.changed.notify_all();
                Ok(())
            }
            Err(_) => {
                drop(state);
                self.end(RunEnd::Broken);
                Err(refused(
                    "the reply fails to encode or passes the frame bound",
                ))
            }
        }
    }

    pub(crate) fn end(&self, cause: RunEnd) {
        self.end_within(cause, self.grace);
    }

    fn end_within(&self, cause: RunEnd, grace: Duration) {
        let mut state = self.lock();
        state.end.get_or_insert(cause);
        state.input = None;
        state.outstanding = None;
        state.parked = None;
        state.reply = None;
        self.changed.notify_all();
        if let Some(process) = state.child.take() {
            drop(state);
            child::reap(process, grace);
            self.lock().reaped = true;
            self.changed.notify_all();
        } else {
            while !state.reaped {
                state = self.wait(state);
            }
        }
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
                    self.changed.notify_all();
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
            state.end = Some(cause);
            self.changed.notify_all();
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
                match (state.reply.take(), state.input.take()) {
                    (Some(frame), Some(input)) if state.end.is_none() => (frame, input),
                    _ => return,
                }
            };
            let written = input.write_all(&frame).and_then(|()| input.flush());
            let mut state = self.lock();
            if written.is_err() {
                state.end.get_or_insert(RunEnd::Exited);
                self.changed.notify_all();
                return;
            }
            state.written += 1;
            self.changed.notify_all();
            if state.end.is_some() {
                return;
            }
            state.input = Some(input);
        }
    }
}
