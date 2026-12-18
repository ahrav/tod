use std::collections::BTreeSet;

use tod_core::predicates::ExpectedWork;
use tod_core::records::{OperationId, OperationState};

use crate::report::Failure;
use crate::roles::tasks::task_of;
use crate::roles::{Did, Role};
use crate::slot::{Phase, SlotContext};

pub const KIND_REFUSE: u16 = 0x0801;

pub const REFUSALS: usize = 4;

pub const ARMED: &str = "refusal.armed";

const OPERATIONS: usize = 8;

/// An armed refusal takes effect during the operation's `deliver`.
pub struct Refuser {
    expected: ExpectedWork,
    every: bool,
    armed: BTreeSet<OperationId>,
}

impl Refuser {
    /// `every = true` makes all planned tasks eligible; `every = false` limits eligibility to tasks with
    /// `planned.cancelled` set.
    #[must_use]
    pub const fn new(expected: ExpectedWork, every: bool) -> Self {
        Self {
            expected,
            every,
            armed: BTreeSet::new(),
        }
    }
}

impl Role for Refuser {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if ctx.phase() != Phase::Fault || self.armed.len() >= REFUSALS {
            return Ok(Did::Idle);
        }
        let snapshot = ctx.world().snapshot();
        let mut candidates = Vec::new();
        for (at, planned) in self.expected.tasks.iter().enumerate() {
            let task = task_of(&snapshot, planned).filter(|_| self.every || planned.cancelled);
            let Some(task) = task else { continue };
            let open = snapshot.operations().filter(|held| {
                held.task == task.id
                    && matches!(
                        held.state,
                        OperationState::Intended | OperationState::Dispatched
                    )
                    && !self.armed.contains(&held.id)
            });
            for (nth, held) in open.take(OPERATIONS).enumerate() {
                let ordinal = 2 * (at * OPERATIONS + nth);
                candidates.push((ordinal, (held.id, false)));
                candidates.push((ordinal + 1, (held.id, true)));
            }
        }
        let Some((operation, overtaken)) = ctx.pick(KIND_REFUSE, candidates) else {
            return Ok(Did::Idle);
        };
        self.armed.insert(operation);
        if ctx.world().arm_refusal(operation, overtaken) {
            ctx.count(ARMED);
        }
        Ok(Did::Acted)
    }
}
