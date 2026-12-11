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
    /// holds it. Each grant carries a token above `FencingToken::INITIAL` and above every token granted on the
    /// task before, whichever worker held it; a repeat claim by the holder of a live grant reports that grant's
    /// token and is no new grant.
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

/// The suite panics at the first broken rule. `tasks` are two distinct tasks the engine holds and no worker has
/// claimed, made for this call; the suite leaves each held by a worker it mints from `run`, so a caller over a
/// shared engine passes fresh tasks and a fresh `run` for each call. The engine keeps each grant live while the
/// suite runs. The suite sees one grant per task, so it checks the first grant's token against the initial one
/// and leaves the rise across holders to a case whose engine can end a hold. Each holder then claims its task
/// again, after the other workers were refused, and gets its grant's token, and after each such repeat every
/// task stays refused to the rival and to the worker last refused on it. Last, each holder claims once more and
/// still gets its grant's token.
pub fn conformance(engine: &dyn TaskEngine, tasks: [TaskId; 2], run: u64) {
    assert_ne!(tasks[0], tasks[1], "the caller passes two distinct tasks");
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let [first, second, rival] =
        [1, 2, 3].map(|n| WorkerId::mint(at, draw | n).expect("time 0 lies inside the id range"));
    let grants = [(tasks[0], first), (tasks[1], second)].map(|(task, worker)| {
        let granted = engine.claim(task, worker).expect("claim answers");
        assert!(
            granted.is_some_and(|token| token > FencingToken::INITIAL),
            "the first claim on a fresh task is granted, with a token above the initial one"
        );
        (task, worker, granted)
    });
    for (task, worker) in [
        (tasks[0], rival),
        (tasks[0], rival),
        (tasks[0], second),
        (tasks[1], first),
    ] {
        assert_eq!(
            engine.claim(task, worker),
            Ok(None),
            "a second worker's claim on a held task gives none, and again after a refusal"
        );
    }
    let last_refused = [(tasks[0], second), (tasks[1], first)];
    for (task, worker, granted) in grants {
        assert_eq!(
            engine.claim(task, worker),
            Ok(granted),
            "a repeat claim by the holder of a live grant reports that grant's token and is no new grant"
        );
        for (held, contender) in last_refused {
            assert_eq!(
                engine.claim(held, rival),
                Ok(None),
                "a holder's repeat claim keeps every live grant against the rival"
            );
            assert_eq!(
                engine.claim(held, contender),
                Ok(None),
                "a holder's repeat claim keeps every live grant against the worker last refused on it"
            );
        }
    }
    for (task, worker, granted) in grants {
        assert_eq!(
            engine.claim(task, worker),
            Ok(granted),
            "a holder's later claim still reports its grant's token"
        );
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Mutex;

    use super::{FIRST_GRANT, InMemoryTaskEngine, TaskEngine, conformance};
    use crate::port_error::PortError;
    use crate::records::{FencingToken, TaskId, Timestamp, WorkerId};

    /// Grants a new, higher token on each claim by the holder.
    #[derive(Default)]
    struct Regrants {
        inner: InMemoryTaskEngine,
        claims: std::sync::atomic::AtomicU64,
    }

    impl TaskEngine for Regrants {
        fn claim(&self, task: TaskId, worker: WorkerId) -> Result<Option<FencingToken>, PortError> {
            let claims = self
                .claims
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let granted = self.inner.claim(task, worker)?;
            Ok(granted.map(|_| FencingToken::new(claims + 1).expect("every u64 is a token")))
        }
    }

    fn tasks() -> [TaskId; 2] {
        [1, 2].map(|draw| TaskId::mint(Timestamp::from_millis(1), draw).expect("a time in range"))
    }

    #[test]
    #[should_panic(
        expected = "a repeat claim by the holder of a live grant reports that grant's token"
    )]
    fn the_suite_refuses_a_new_grant_on_a_holders_repeat_claim() {
        conformance(&Regrants::default(), tasks(), 1);
    }

    /// What a holder's repeat claim does besides reporting the first grant's token.
    enum Repeat {
        /// Hands the task to the worker last refused on it.
        HandsOff,
        /// Ends every other task's grant.
        EndsTheOthers,
        /// Stores the token's successor, which the holder's next claim reports.
        Advances,
    }

    /// Grants each task's first claim under token 1 and refuses other workers, and on a holder's repeat claim
    /// reports token 1 and does what `repeat` names.
    struct Shifts {
        repeat: Repeat,
        holders: Mutex<BTreeMap<TaskId, WorkerId>>,
        refused: Mutex<BTreeMap<TaskId, WorkerId>>,
        advanced: Mutex<BTreeSet<TaskId>>,
    }

    impl Shifts {
        fn new(repeat: Repeat) -> Self {
            Self {
                repeat,
                holders: Mutex::default(),
                refused: Mutex::default(),
                advanced: Mutex::default(),
            }
        }
    }

    impl TaskEngine for Shifts {
        fn claim(&self, task: TaskId, worker: WorkerId) -> Result<Option<FencingToken>, PortError> {
            let mut holders = self.holders.lock().expect("no panic holds the lock");
            let mut refused = self.refused.lock().expect("no panic holds the lock");
            let Some(&holder) = holders.get(&task) else {
                holders.insert(task, worker);
                return Ok(Some(FIRST_GRANT));
            };
            if holder != worker {
                refused.insert(task, worker);
                return Ok(None);
            }
            match self.repeat {
                Repeat::HandsOff => {
                    if let Some(&next) = refused.get(&task) {
                        holders.insert(task, next);
                    }
                }
                Repeat::EndsTheOthers => holders.retain(|held, _| *held == task),
                Repeat::Advances => {
                    let mut advanced = self.advanced.lock().expect("no panic holds the lock");
                    if !advanced.insert(task) {
                        return Ok(FIRST_GRANT.successor());
                    }
                }
            }
            Ok(Some(FIRST_GRANT))
        }
    }

    #[test]
    #[should_panic(
        expected = "a holder's repeat claim keeps every live grant against the worker last refused on it"
    )]
    fn the_suite_refuses_a_handoff_to_the_last_refused_worker_on_a_repeat_claim() {
        conformance(&Shifts::new(Repeat::HandsOff), tasks(), 1);
    }

    #[test]
    #[should_panic(expected = "a holder's repeat claim keeps every live grant against the rival")]
    fn the_suite_refuses_a_repeat_claim_that_ends_another_grant() {
        conformance(&Shifts::new(Repeat::EndsTheOthers), tasks(), 1);
    }

    #[test]
    #[should_panic(expected = "a holder's later claim still reports its grant's token")]
    fn the_suite_refuses_a_repeat_claim_that_stores_another_token() {
        conformance(&Shifts::new(Repeat::Advances), tasks(), 1);
    }
}
