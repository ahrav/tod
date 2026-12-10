//! `WorkQueue` hints at the next task worth a worker's claim.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it. In M0's design the kernel's own verbs
//! over the record store are the work queue, so the step that marks an event handled commits once (I1).

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::TaskId;

pub trait WorkQueue: Send + Sync {
    /// `next` takes one queued task off the queue, or gives `None` when none is queued. The answer is a hint:
    /// the claim, through the record store, decides who works on the task. After `OutcomeUnknown` a task may or
    /// may not have left the queue with no caller holding its id; the record store, not the queue, keeps the
    /// tasks that still wait.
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

/// The suite panics at the first broken rule. `pushed` holds one or more distinct tasks the caller queued, and
/// the queue holds no other task: `next` gives each of them once, in any order, and then `None`. The suite
/// drains the queue, so no other producer or consumer touches it from the caller's pushes until the suite
/// returns.
pub fn conformance(queue: &dyn WorkQueue, pushed: &[TaskId]) {
    let mut expected: BTreeSet<TaskId> = pushed.iter().copied().collect();
    assert!(
        !pushed.is_empty() && expected.len() == pushed.len(),
        "the caller pushed one or more distinct tasks"
    );
    for _ in pushed {
        let task = queue
            .next()
            .expect("next answers")
            .expect("a pushed task comes out");
        assert!(expected.remove(&task), "each pushed task comes out once");
    }
    assert_eq!(queue.next(), Ok(None), "then none");
}
