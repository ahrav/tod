//! `WorkQueue` hints at the next task worth a worker's claim.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::TaskId;

pub trait WorkQueue: Send + Sync {
    /// `next` takes one queued task off the queue, or gives `None` when none is queued. The answer is a hint:
    /// the claim, through the record store, decides who works on the task.
    fn next(&self) -> Result<Option<TaskId>, PortError>;
}

/// Queues each task once and gives them out in id order, so tasks minted at earlier times come out first.
#[derive(Debug, Default)]
pub struct InMemoryWorkQueue {
    queued: Mutex<BTreeSet<TaskId>>,
}

impl InMemoryWorkQueue {
    /// `push` queues `task`; a task already queued stays queued once.
    pub fn push(&self, task: TaskId) {
        let mut queued = self.queued.lock().unwrap_or_else(PoisonError::into_inner);
        queued.insert(task);
    }
}

impl WorkQueue for InMemoryWorkQueue {
    fn next(&self) -> Result<Option<TaskId>, PortError> {
        let mut queued = self.queued.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(queued.pop_first())
    }
}

/// The suite panics at the first broken rule. `pushed` holds the distinct tasks the caller queued, and the queue
/// holds no other task: `next` gives each of them once, in any order, and then `None`.
pub fn conformance(queue: &dyn WorkQueue, pushed: &[TaskId]) {
    let mut taken: Vec<TaskId> = pushed
        .iter()
        .map(|_| {
            queue
                .next()
                .expect("next answers")
                .expect("a pushed task comes out")
        })
        .collect();
    taken.sort_unstable();
    let mut expected = pushed.to_vec();
    expected.sort_unstable();
    assert_eq!(taken, expected, "each pushed task comes out once");
    assert_eq!(queue.next(), Ok(None), "then none");
}
