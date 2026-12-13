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

/// The reader and the writer share one run's `State` with the port calls.
pub(crate) struct Run {
    state: Mutex<State>,
    changed: Condvar,
    grace: Duration,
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
                run.close(RunEnd::Broken);
                let _ = run.finish(Duration::ZERO);
                Err(child::unavailable("a pipe thread failed to start", &error))
            }
        }
    }

    pub(crate) fn grace(&self) -> Duration {
        self.grace
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn poll(&self) -> Result<RunPoll, PortError> {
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
        if state.written == state.asked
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

    pub(crate) fn answer(&self, seq: u64, reply: &RunReply) -> Result<(), PortError> {
        let mut state = self.lock();
        if let Some(cause) = state.end {
            drop(state);
            return Err(match self.end(cause) {
                Ok(()) => refused("the run has ended"),
                Err(_) => refused("the run has ended and its child could not be ended"),
            });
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
        Err(match self.finish(self.grace) {
            Ok(()) => refused("the reply fails to encode or passes the frame bound"),
            Err(_) => refused("the reply fails to encode, and the child could not be ended"),
        })
    }

    pub(crate) fn end(&self, cause: RunEnd) -> Result<(), PortError> {
        self.close(cause);
        self.finish(self.grace)
    }

    pub(crate) fn close(&self, cause: RunEnd) {
        self.record(&mut self.lock(), cause);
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

    /// `grace` applies to this caller's reap attempt. A caller waits while another caller holds the child. A
    /// failed reap restores the child, so a later call tries again.
    pub(crate) fn finish(&self, grace: Duration) -> Result<(), PortError> {
        let mut state = self.lock();
        loop {
            if state.reaped {
                return Ok(());
            }
            if let Some(mut process) = state.child.take() {
                drop(state);
                let reaped = child::reap(&mut process, grace);
                let mut state = self.lock();
                self.changed.notify_all();
                return match reaped {
                    Ok(()) => {
                        state.reaped = true;
                        Ok(())
                    }
                    Err(error) => {
                        state.child = Some(process);
                        Err(child::unavailable("the child could not be ended", &error))
                    }
                };
            }
            state = self.wait(state);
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
                return;
            }
            state.written += 1;
            if state.end.is_some() {
                return;
            }
            state.input = Some(input);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use tod_core::ports::runner::RunEnd;

    use super::Run;
    use crate::child::Launch;

    #[test]
    fn a_run_holds_the_grace_of_its_launch() {
        let grace = Duration::from_millis(7);
        let launch = Launch::new("/bin/sh")
            .arg("-c")
            .arg("read -r line")
            .grace(grace);
        let run = Run::start(&launch).expect("the shell starts");
        assert_eq!(
            run.grace(),
            grace,
            "the end sequence waits the launch's grace"
        );
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let _ = done.send(run.end(RunEnd::Stopped));
        });
        result
            .recv_timeout(Duration::from_secs(20))
            .expect("the stop returns inside the hang guard")
            .expect("the stop of a child that exits at its input's end");
    }
}
