//! `Runner` submits a model session's run for a task under the correlation id of the wait that its completion
//! settles, and a repeat under that id starts nothing.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{CorrelationId, TaskId, Timestamp};

/// What a submission under a correlation id did. `New`: this call accepted the work under the id. `Duplicate`:
/// an earlier call accepted work under the id, and this one starts nothing, whatever it carries. A call that
/// fails with `Unavailable` or `Refused` accepts nothing and leaves the id free; after `OutcomeUnknown` the work
/// may stand accepted, so a retry under the same id may answer either.
///
/// A submission returns once the work is accepted and reports no completion: the completion arrives later as an
/// intake event that carries the same correlation id. The in-memory adapters model acceptance and the repeat
/// rule alone, and publish no completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submitted {
    New,
    Duplicate,
}

pub trait Runner: Send + Sync {
    /// `submit` starts one run for `task` under `correlation` and returns without waiting for the run; see
    /// `Submitted` for the repeat rule and how the run's completion arrives.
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

/// The suite panics at the first broken rule. `tasks` are two distinct tasks the runner accepts a run for. It
/// submits only under correlation ids it mints from `run`, so a caller over a shared runner passes a fresh `run`
/// for each call.
pub fn conformance(runner: &dyn Runner, tasks: [TaskId; 2], run: u64) {
    submits_once(
        &|correlation, task| runner.submit(correlation, task),
        tasks,
        run,
    );
}

/// `submits_once` checks the rule of the three submit ports through `submit` and the caller's two distinct
/// requests. Under two ids minted from `run`, it submits the first request under each, and each is `New`, so an
/// adapter that dedupes by request fails. It then repeats under the first id with the other request and under
/// the second id with the identical request, each after the other id was accepted, and each is `Duplicate`.
pub(crate) fn submits_once<R: Copy + PartialEq + Debug>(
    submit: &dyn Fn(CorrelationId, R) -> Result<Submitted, PortError>,
    [request, other]: [R; 2],
    run: u64,
) {
    assert_ne!(request, other, "the caller passes two distinct requests");
    let [first, second] = [1, 2].map(|draw| {
        CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
            .expect("time 0 lies inside the id range")
    });
    for correlation in [first, second] {
        assert_eq!(
            submit(correlation, request),
            Ok(Submitted::New),
            "the first submission under a correlation id is new"
        );
    }
    for (correlation, repeat) in [(first, other), (second, request)] {
        assert_eq!(
            submit(correlation, repeat),
            Ok(Submitted::Duplicate),
            "a repeat under one correlation id answers Duplicate, with another request or the same one"
        );
    }
}
