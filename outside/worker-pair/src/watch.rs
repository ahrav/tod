use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::runner::{InMemoryRunner, RunPoll, Runner, Submitted};
use tod_core::records::{CorrelationId, TaskId};
use tod_core::run::RunReply;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Call {
    Submit,
    Poll,
    Answer,
    Stop,
}

/// `calls[(run, worker, call)]` stores `(Ok count, Err count)`. `started` stores `(run, task, worker)` for each
/// `submit` answered `New`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Ledger {
    pub calls: BTreeMap<(CorrelationId, usize, Call), (usize, usize)>,
    pub started: Vec<(CorrelationId, TaskId, usize)>,
}

impl Ledger {
    /// The run ids under which more than one worker made a call.
    #[must_use]
    pub fn shared_runs(&self) -> Vec<CorrelationId> {
        let mut callers: BTreeMap<CorrelationId, Vec<usize>> = BTreeMap::new();
        for (run, worker, _) in self.calls.keys() {
            let seen = callers.entry(*run).or_default();
            if !seen.contains(worker) {
                seen.push(*worker);
            }
        }
        let shared = callers.into_iter().filter(|(_, seen)| seen.len() > 1);
        shared.map(|(run, _)| run).collect()
    }

    #[must_use]
    pub fn count(&self, call: Call) -> (usize, usize) {
        let of_kind = self.calls.iter().filter(|((_, _, kind), _)| *kind == call);
        of_kind.fold((0, 0), |sum, (_, made)| (sum.0 + made.0, sum.1 + made.1))
    }
}

/// `Watch` forwards each call to `inner` unchanged and counts the result in `ledger` under `worker`.
pub struct Watch {
    pub worker: usize,
    pub inner: Arc<InMemoryRunner>,
    pub ledger: Arc<Mutex<Ledger>>,
}

impl Watch {
    fn note<T>(&self, call: Call, run: CorrelationId, answer: &Result<T, PortError>) {
        let mut ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        let made = ledger.calls.entry((run, self.worker, call)).or_default();
        if answer.is_ok() {
            made.0 += 1;
        } else {
            made.1 += 1;
        }
    }
}

impl Runner for Watch {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        let answer = self.inner.submit(correlation, task);
        self.note(Call::Submit, correlation, &answer);
        if answer == Ok(Submitted::New) {
            let mut ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
            ledger.started.push((correlation, task, self.worker));
        }
        answer
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        let answer = self.inner.poll(run, task);
        self.note(Call::Poll, run, &answer);
        answer
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        let answer = self.inner.answer(run, task, seq, reply);
        self.note(Call::Answer, run, &answer);
        answer
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        let answer = self.inner.stop(run, task);
        self.note(Call::Stop, run, &answer);
        answer
    }
}
