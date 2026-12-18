//! `ThreadRunner` runs each accepted run's peer on its own thread behind two channels: one carries the peer's
//! requests to the host, the other carries the host's replies to the peer.
//!
//! One lock holds the record of every run. Each port call judges the id and the task under that lock before it
//! reads or changes a run.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::runner::{RunEnd, RunPoll, Runner, Submitted};
use tod_core::records::{CorrelationId, TaskId};
use tod_core::run::{RunReply, RunRequest};

#[cfg(feature = "mutants")]
pub mod broken;
pub mod compare;
pub mod further;
pub mod peers;
pub mod rig;

/// The peer runs on the run's thread and exits when the closure returns.
pub type Peer = Box<dyn FnOnce(Requests, Replies) + Send>;

pub type MakePeer = dyn Fn(TaskId) -> Peer + Send + Sync;

pub struct Requests {
    pub(crate) to_host: Sender<RunRequest>,
}

impl Requests {
    /// `ask` returns `Err(request)` if the host has dropped the request receiver.
    #[allow(clippy::missing_errors_doc, clippy::result_large_err)]
    pub fn ask(&self, request: RunRequest) -> Result<(), RunRequest> {
        self.to_host.send(request).map_err(|unsent| unsent.0)
    }
}

pub struct Replies {
    pub(crate) from_host: Receiver<RunReply>,
    pub(crate) rest: Arc<Rest>,
}

impl Replies {
    /// `next` returns a queued reply immediately. If the queue is empty, `next` waits for a reply while the
    /// sender remains connected and returns `None` on disconnection.
    #[must_use]
    pub fn next(&self) -> Option<RunReply> {
        match self.from_host.try_recv() {
            Ok(reply) => return Some(reply),
            Err(TryRecvError::Disconnected) => return None,
            Err(TryRecvError::Empty) => {}
        }
        self.rest.settle_one();
        self.from_host.recv().ok()
    }
}

struct Resting {
    unfinished_stimuli: u64,
    thread_ended: bool,
}

pub(crate) struct Rest {
    state: Mutex<Resting>,
    changed: Condvar,
}

impl Rest {
    pub(crate) fn started() -> Arc<Self> {
        let state = Resting {
            unfinished_stimuli: 1,
            thread_ended: false,
        };
        Arc::new(Self {
            state: Mutex::new(state),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Resting> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn handed_one(&self) {
        self.lock().unfinished_stimuli += 1;
    }

    pub(crate) fn settle_one(&self) {
        let mut state = self.lock();
        state.unfinished_stimuli = state.unfinished_stimuli.saturating_sub(1);
        self.changed.notify_all();
    }

    fn gone(&self) {
        self.lock().thread_ended = true;
        self.changed.notify_all();
    }

    pub(crate) fn wait(&self, until: Instant) -> bool {
        let mut state = self.lock();
        while state.unfinished_stimuli > 0 && !state.thread_ended {
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                return false;
            };
            let waited = self.changed.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        true
    }
}

pub(crate) struct Gone(pub(crate) Arc<Rest>);

impl Drop for Gone {
    fn drop(&mut self) {
        self.0.gone();
    }
}

#[must_use]
pub fn pipe() -> (Requests, Replies, Receiver<RunRequest>, Sender<RunReply>) {
    let (to_host, requests) = mpsc::channel();
    let (replies, from_host) = mpsc::channel();
    let rest = Rest::started();
    (
        Requests { to_host },
        Replies { from_host, rest },
        requests,
        replies,
    )
}

struct Run {
    task: TaskId,
    answered: u64,
    outstanding: Option<RunRequest>,
    state: State,
}

enum State {
    Live {
        requests: Receiver<RunRequest>,
        replies: Sender<RunReply>,
        rest: Arc<Rest>,
    },
    Ended(RunEnd),
}

impl Run {
    /// Replacing `State::Live` drops the host's request receiver and reply sender.
    fn end(&mut self, cause: RunEnd) {
        self.outstanding = None;
        self.state = State::Ended(cause);
    }
}

pub struct ThreadRunner {
    make: Box<MakePeer>,
    runs: Mutex<HashMap<CorrelationId, Run>>,
}

pub(crate) fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

fn run_of(
    runs: &mut HashMap<CorrelationId, Run>,
    id: CorrelationId,
    task: TaskId,
) -> Result<&mut Run, PortError> {
    let run = runs.get_mut(&id).filter(|run| run.task == task);
    run.ok_or_else(|| refused("no run of this task under this id"))
}

impl ThreadRunner {
    #[must_use]
    pub fn new(make: Box<MakePeer>) -> Self {
        Self {
            make,
            runs: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn hanging() -> Self {
        Self::new(Box::new(|_| peers::hang()))
    }

    /// `rest` returns `true` when, within `bound`, every live run's peer waits for a reply or has ended.
    #[must_use]
    pub fn rest(&self, bound: Duration) -> bool {
        let until = Instant::now() + bound;
        let runs = self.lock();
        let live: Vec<Arc<Rest>> = runs
            .values()
            .filter_map(|run| match &run.state {
                State::Live { rest, .. } => Some(Arc::clone(rest)),
                State::Ended(_) => None,
            })
            .collect();
        drop(runs);
        live.iter().all(|rest| rest.wait(until))
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<CorrelationId, Run>> {
        self.runs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Runner for ThreadRunner {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        let mut runs = self.lock();
        if runs.contains_key(&correlation) {
            return run_of(&mut runs, correlation, task).map(|_| Submitted::Duplicate);
        }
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
        let spawned = std::thread::Builder::new()
            .name("run peer".to_owned())
            .spawn(body);
        if spawned.is_err() {
            let detail = "the peer's thread did not start";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        }
        let state = State::Live {
            requests,
            replies,
            rest,
        };
        let run = Run {
            task,
            answered: 0,
            outstanding: None,
            state,
        };
        runs.insert(correlation, run);
        Ok(Submitted::New)
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        let mut runs = self.lock();
        let run = run_of(&mut runs, run, task)?;
        let requests = match &run.state {
            State::Ended(cause) => return Ok(RunPoll::Ended(*cause)),
            State::Live { requests, .. } => requests,
        };
        if run.outstanding.is_none() {
            match requests.try_recv() {
                Ok(request) => run.outstanding = Some(request),
                Err(TryRecvError::Empty) => return Ok(RunPoll::Idle),
                Err(TryRecvError::Disconnected) => {
                    run.end(RunEnd::Exited);
                    return Ok(RunPoll::Ended(RunEnd::Exited));
                }
            }
        }
        let request = run.outstanding.clone().expect("a request is outstanding");
        Ok(RunPoll::Asked {
            seq: run.answered + 1,
            request,
        })
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        let mut runs = self.lock();
        let run = run_of(&mut runs, run, task)?;
        let State::Live { replies, rest, .. } = &run.state else {
            return Err(refused("the run has ended"));
        };
        if (1..=run.answered).contains(&seq) {
            return Ok(());
        }
        if run.outstanding.is_none() || seq != run.answered + 1 {
            return Err(refused("no request is outstanding under this number"));
        }
        rest.handed_one();
        if replies.send(reply).is_err() {
            rest.settle_one();
        }
        run.outstanding = None;
        run.answered += 1;
        Ok(())
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        let mut runs = self.lock();
        let run = run_of(&mut runs, run, task)?;
        if matches!(run.state, State::Live { .. }) {
            run.end(RunEnd::Stopped);
        }
        Ok(())
    }
}
