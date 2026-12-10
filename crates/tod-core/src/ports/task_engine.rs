//! `TaskEngine` grants one worker at a time the claim on a task.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it. In M0's design the kernel's own verb
//! `claim`, over the record store, is the task engine, so the step that marks an event handled commits once (I1).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{FencingToken, TaskId, Timestamp, WorkerId};

pub trait TaskEngine: Send + Sync {
    /// `claim` grants `worker` the claim on `task` with its fencing token, or gives `None` while another worker
    /// holds it. Each grant to a new holder carries a token above every token granted on the task before, and
    /// above `FencingToken::INITIAL`.
    fn claim(&self, task: TaskId, worker: WorkerId) -> Result<Option<FencingToken>, PortError>;
}

/// The token of the first grant on a task.
const FIRST_GRANT: FencingToken = match FencingToken::INITIAL.successor() {
    Some(token) => token,
    None => panic!("the initial token has a successor"),
};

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
            Ok(Some(FIRST_GRANT))
        } else {
            Ok(None)
        }
    }
}

/// The suite panics at the first broken rule. `task` is a task the engine holds and no worker has claimed. The
/// suite claims it only for workers it mints from `run`, so a caller over a shared engine passes a fresh task and
/// a fresh `run` for each call.
pub fn conformance(engine: &dyn TaskEngine, task: TaskId, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let [first, second] =
        [1, 2].map(|n| WorkerId::mint(at, draw | n).expect("time 0 lies inside the id range"));
    let granted = engine.claim(task, first).expect("claim answers");
    assert!(
        granted.is_some_and(|token| token > FencingToken::INITIAL),
        "the first claim on a fresh task is granted, with a token above the initial one"
    );
    for _ in 0..2 {
        assert_eq!(
            engine.claim(task, second),
            Ok(None),
            "a second worker's claim on a held task gives none, and again after a refusal"
        );
    }
}
