//! `TaskEngine` grants one worker at a time the claim on a task.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{FencingToken, TaskId, Timestamp, WorkerId};

pub trait TaskEngine: Send + Sync {
    /// `claim` grants `worker` the claim on `task` with its fencing token, or gives `None` while another worker
    /// holds it.
    fn claim(&self, task: TaskId, worker: WorkerId) -> Result<Option<FencingToken>, PortError>;
}

/// Grants the first claim on each task for good: the first worker holds it under token 1, its repeated claims
/// return that token, and every other worker's claim gives `None`.
#[derive(Debug, Default)]
pub struct InMemoryTaskEngine {
    holders: Mutex<BTreeMap<TaskId, WorkerId>>,
}

impl TaskEngine for InMemoryTaskEngine {
    fn claim(&self, task: TaskId, worker: WorkerId) -> Result<Option<FencingToken>, PortError> {
        let mut holders = self.holders.lock().unwrap_or_else(PoisonError::into_inner);
        let holder = *holders.entry(task).or_insert(worker);
        if holder == worker {
            Ok(FencingToken::INITIAL.successor())
        } else {
            Ok(None)
        }
    }
}

/// The suite panics at the first broken rule. It claims only a task and workers it mints from `run`, so a caller
/// over a shared engine passes a fresh `run` for each call.
pub fn conformance(engine: &dyn TaskEngine, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let task = TaskId::mint(at, draw).expect(mint);
    let [first, second] = [1, 2].map(|n| WorkerId::mint(at, draw | n).expect(mint));
    let granted = engine.claim(task, first).expect("claim answers");
    assert!(
        granted.is_some(),
        "the first claim on a fresh task is granted"
    );
    assert_eq!(
        engine.claim(task, second),
        Ok(None),
        "a second worker's claim on a held task gives none"
    );
}
