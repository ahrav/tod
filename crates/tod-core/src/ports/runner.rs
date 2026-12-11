//! `Runner` submits a model session's run for a task under the correlation id of the wait that its completion
//! settles; `Submitted` states the repeat rule.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{CorrelationId, TaskId, Timestamp};

/// What a successful submission under a correlation id did. `New`: this call accepted the work under the id.
/// `Duplicate`: an earlier call accepted work under the id, and this one starts nothing, whatever it carries. A
/// call that fails with `Unavailable` or `Refused` accepts nothing and changes nothing under the id: an id with no
/// accepted work stays free, and work an earlier call accepted, or may have accepted, stays as it was. After
/// `OutcomeUnknown` the work may or may not stand accepted, so a successful retry under the same id may answer
/// either. The rule holds within one adapter's acceptance history; a caller that lost that history, by moving
/// to a fresh backend, keeps the outcome unknown. The reach of that history, one adapter value or one backend,
/// is open, and each in-memory adapter value keeps its own; the runner's ticket of the kernel's runtime package,
/// the first real adapter of a submit port, states it.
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
/// submits only under correlation ids it mints from `run`, so a caller over a shared runner passes a fresh
/// `run` for each call. It checks `New` and `Duplicate` on calls that answer `Ok`, made in sequence, by their
/// replies alone. It leaves unchecked what a failed call leaves, a retry after `OutcomeUnknown`, that a `New`
/// starts the work and that a `Duplicate` starts nothing. It leaves accepted the first submission under each of
/// the three ids the shared check mints.
pub fn conformance(runner: &dyn Runner, tasks: [TaskId; 2], run: u64) {
    submits_once(
        &|correlation, task| runner.submit(correlation, task),
        tasks,
        run,
    );
}

/// `submits_once` checks the rule of the three submit ports through `submit` and the caller's two distinct
/// requests. It mints three ids from `run` and submits the first request under each in the order 2, 1, 3, so an
/// adapter that dedupes by request, or by a highest or lowest accepted id, fails. It then makes two rounds of
/// repeats over the three ids, each repeat after other ids were accepted: in the first round the ids repeat with
/// the other request, the same one and the other one, and in the second round with the requests swapped. Every
/// repeat is `Duplicate`, so an adapter that forgets an id once it answers `Duplicate` fails too.
pub(crate) fn submits_once<R: Copy + PartialEq + Debug>(
    submit: &dyn Fn(CorrelationId, R) -> Result<Submitted, PortError>,
    [request, other]: [R; 2],
    run: u64,
) {
    assert_ne!(request, other, "the caller passes two distinct requests");
    let ids = [2, 1, 3].map(|draw| {
        CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
            .expect("time 0 lies inside the id range")
    });
    for correlation in ids {
        assert_eq!(
            submit(correlation, request),
            Ok(Submitted::New),
            "the first submission under a correlation id is new"
        );
    }
    for repeats in [[other, request, other], [request, other, request]] {
        for (correlation, repeat) in ids.into_iter().zip(repeats) {
            assert_eq!(
                submit(correlation, repeat),
                Ok(Submitted::Duplicate),
                "a repeat under one correlation id answers Duplicate, with another request or the same one"
            );
        }
    }
}
