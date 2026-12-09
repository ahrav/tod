//! `Runner` submits a model session's run for a task under the wake's correlation id, and a repeat under that id
//! starts nothing.

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{CorrelationId, TaskId, Timestamp};

/// What a submission under a correlation id did: the first submission under an id is `New`, and each later one
/// is a `Duplicate` that starts nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitted {
    New,
    Duplicate,
}

pub trait Runner: Send + Sync {
    /// `submit` starts one run for `task` under `correlation`, the wake's correlation id. A repeat under the
    /// same id returns `Duplicate` and starts nothing, whatever task it names.
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError>;
}

/// Keeps each correlation id it has accepted.
#[derive(Debug, Default)]
pub struct InMemoryRunner {
    accepted: Mutex<BTreeSet<CorrelationId>>,
}

impl Runner for InMemoryRunner {
    fn submit(&self, correlation: CorrelationId, _task: TaskId) -> Result<Submitted, PortError> {
        Ok(accept(&self.accepted, correlation))
    }
}

/// `accept` records `correlation` in `accepted` and says whether it was new there.
pub(crate) fn accept(
    accepted: &Mutex<BTreeSet<CorrelationId>>,
    correlation: CorrelationId,
) -> Submitted {
    let mut accepted = accepted.lock().unwrap_or_else(PoisonError::into_inner);
    if accepted.insert(correlation) {
        Submitted::New
    } else {
        Submitted::Duplicate
    }
}

/// The suite panics at the first broken rule. It submits only under correlation ids it mints from `run`, so a
/// caller over a shared runner passes a fresh `run` for each call.
pub fn conformance(runner: &dyn Runner, run: u64) {
    submits_once(
        &|correlation, request| {
            let task = TaskId::mint(Timestamp::from_millis(0), u128::from(request))
                .expect("time 0 lies inside the id range");
            runner.submit(correlation, task)
        },
        run,
    );
}

/// `submits_once` checks the rule of the three submit ports through `submit`, which submits request `1` or `2`
/// under a correlation id: under each of two ids minted from `run`, the first submission is `New` and a repeat
/// with the other request is `Duplicate`.
pub(crate) fn submits_once(
    submit: &dyn Fn(CorrelationId, u8) -> Result<Submitted, PortError>,
    run: u64,
) {
    for draw in [1, 2] {
        let correlation =
            CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
                .expect("time 0 lies inside the id range");
        assert_eq!(
            submit(correlation, 1),
            Ok(Submitted::New),
            "the first submission under a correlation id is new"
        );
        assert_eq!(
            submit(correlation, 2),
            Ok(Submitted::Duplicate),
            "a repeat under one correlation id answers Duplicate"
        );
    }
}
