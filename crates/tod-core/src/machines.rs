//! Decision 9 of the specification fixes these edges, and the kernel's verbs move every wait, operation and
//! task through them. Each function matches the source state exhaustively. A write that keeps a record's state
//! calls a function only where the edge list holds that pair, as a claim or a continuing step of a running task
//! does (`Running` to `Running`); a new payload of an `Intended` operation calls none.

use std::fmt;

use crate::records::{OperationState, TaskState, WaitState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refused<S> {
    pub from: S,
    pub to: S,
}

impl<S: fmt::Debug> fmt::Display for Refused<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the move from {:?} to {:?} is refused",
            self.from, self.to
        )
    }
}

impl<S: fmt::Debug> std::error::Error for Refused<S> {}

fn judged<S>(legal: bool, from: S, to: S) -> Result<S, Refused<S>> {
    if legal {
        Ok(to)
    } else {
        Err(Refused { from, to })
    }
}

/// Completion, timeout and cancel settle a wait once, and the first settlement stands (invariant 3).
pub fn wait(from: WaitState, to: WaitState) -> Result<WaitState, Refused<WaitState>> {
    use WaitState::{Cancelled, Completed, Open, TimedOut};
    let legal = match from {
        Open => matches!(to, Completed | TimedOut | Cancelled),
        Completed | TimedOut | Cancelled => false,
    };
    judged(legal, from, to)
}

/// `dispatch` sends only after the move into `Dispatched`. An outcome it cannot establish rests in `Unknown`
/// until a lookup or a receipt settles it, so `Unknown` is never sent again (invariant 2).
pub fn operation(
    from: OperationState,
    to: OperationState,
) -> Result<OperationState, Refused<OperationState>> {
    use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
    let legal = match from {
        Intended => matches!(to, Dispatched),
        Dispatched => matches!(to, Confirmed | Failed | Unknown),
        Unknown => matches!(to, Confirmed | Failed),
        Confirmed | Failed => false,
    };
    judged(legal, from, to)
}

/// `open_wait` says whether the task holds an open wait once the move lands: a park into `Waiting` needs one,
/// and a finish into `Done` needs none. A claim moves a parked task into `Running` as well, so a successor takes
/// it over.
pub fn task(
    from: TaskState,
    to: TaskState,
    open_wait: bool,
) -> Result<TaskState, Refused<TaskState>> {
    use TaskState::{Cancelled, Done, Pending, Running, Waiting};
    let legal = match from {
        Pending => matches!(to, Running | Cancelled),
        Running => {
            matches!(to, Running | Cancelled)
                || (to == Waiting && open_wait)
                || (to == Done && !open_wait)
        }
        Waiting => matches!(to, Running | Pending | Cancelled),
        Done | Cancelled => false,
    };
    judged(legal, from, to)
}

#[cfg(test)]
mod tests {
    use super::{Refused, operation, task, wait};
    use crate::records::{OperationState, TaskState, WaitState};

    const WAITS: [WaitState; 4] = [
        WaitState::Open,
        WaitState::Completed,
        WaitState::TimedOut,
        WaitState::Cancelled,
    ];
    const OPERATIONS: [OperationState; 5] = [
        OperationState::Intended,
        OperationState::Dispatched,
        OperationState::Confirmed,
        OperationState::Failed,
        OperationState::Unknown,
    ];
    const TASKS: [TaskState; 5] = [
        TaskState::Pending,
        TaskState::Running,
        TaskState::Waiting,
        TaskState::Done,
        TaskState::Cancelled,
    ];

    /// Every pair of states moves exactly when `legal` lists it, and a refusal names both states.
    fn judge_every_pair<S: Copy + PartialEq + std::fmt::Debug>(
        states: &[S],
        legal: &[(S, S)],
        edge: impl Fn(S, S) -> Result<S, Refused<S>>,
    ) {
        for &from in states {
            for &to in states {
                let want = if legal.contains(&(from, to)) {
                    Ok(to)
                } else {
                    Err(Refused { from, to })
                };
                assert_eq!(edge(from, to), want, "{from:?} to {to:?}");
            }
        }
    }

    #[test]
    fn a_wait_settles_once_from_open() {
        use WaitState::{Cancelled, Completed, Open, TimedOut};
        let legal = [(Open, Completed), (Open, TimedOut), (Open, Cancelled)];
        judge_every_pair(&WAITS, &legal, wait);
    }

    #[test]
    fn an_operation_is_sent_from_dispatched_only_and_ends_confirmed_or_failed() {
        use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
        let legal = [
            (Intended, Dispatched),
            (Dispatched, Confirmed),
            (Dispatched, Failed),
            (Dispatched, Unknown),
            (Unknown, Confirmed),
            (Unknown, Failed),
        ];
        judge_every_pair(&OPERATIONS, &legal, operation);
        let refused = operation(Confirmed, Failed).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "the move from Confirmed to Failed is refused"
        );
        assert!(
            operation(Unknown, Dispatched).is_err(),
            "Unknown refuses dispatch"
        );
    }

    #[test]
    fn a_task_parks_only_with_an_open_wait_finishes_only_with_none_and_its_ends_are_final() {
        use TaskState::{Cancelled, Done, Pending, Running, Waiting};
        let always = [
            (Pending, Running),
            (Running, Running),
            (Waiting, Running),
            (Waiting, Pending),
            (Pending, Cancelled),
            (Running, Cancelled),
            (Waiting, Cancelled),
        ];
        let with_no_open_wait = [always.as_slice(), &[(Running, Done)]].concat();
        judge_every_pair(&TASKS, &with_no_open_wait, |from, to| task(from, to, false));
        let with_open_wait = [always.as_slice(), &[(Running, Waiting)]].concat();
        judge_every_pair(&TASKS, &with_open_wait, |from, to| task(from, to, true));
    }
}
