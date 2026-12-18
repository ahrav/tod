//! `Knot` creates a cycle in the first source's scope chain by making the scope its own parent, and hangs
//! the scope under the root when an untie succeeds. Each move attempts one version-checked write of the
//! scope row through the slot's store.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::predicates::Snapshot;
use tod_core::records::{Key, Scope, ScopeId, TaskState};

use crate::report::Failure;
use crate::roles::{Did, Role, attempt};
use crate::slot::{Attempt, Phase, SlotContext};

pub const KIND_KNOT: u16 = 0x0702;

pub const KNOTS: u32 = 4;

pub const TIED: &str = "knot.tied";
pub const UNTIED: &str = "knot.untied";

pub struct Knot {
    left: u32,
}

impl Default for Knot {
    fn default() -> Self {
        Self { left: KNOTS }
    }
}

fn rows(ctx: &SlotContext, snapshot: &Snapshot) -> Option<(Scope, ScopeId)> {
    let first = ctx.world().fixture().sources.first()?.source.clone();
    let source = snapshot.cursor(first)?.scope;
    let scopes = || {
        snapshot
            .records()
            .values()
            .filter_map(|held| match held.record() {
                Record::Scope(scope) => Some(scope),
                _ => None,
            })
    };
    let root = scopes().find(|scope| scope.parent.is_none() && scope.id != ScopeId::STORE)?;
    let scope = scopes().find(|scope| scope.id == source)?;
    Some((scope.clone(), root.id))
}

fn hang(ctx: &SlotContext, id: ScopeId, parent: ScopeId) -> bool {
    let key = Key::Scope(id);
    let Ok(Some(read)) = ctx.store().get(&key) else {
        return false;
    };
    let expect = Expect::Version(read.version());
    let Record::Scope(mut scope) = read.into_record() else {
        return false;
    };
    scope.parent = Some(parent);
    let wrote = Record::Scope(scope);
    let _ = ctx
        .store()
        .commit(Transaction::new().put(wrote.clone(), expect));
    ctx.world().read(&key) == Some(wrote)
}

impl Role for Knot {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let snapshot = ctx.world().snapshot();
        let Some((scope, root)) = rows(ctx, &snapshot) else {
            return Ok(Did::Idle);
        };
        let tied = scope.parent == Some(scope.id);
        let running = snapshot
            .tasks()
            .any(|task| task.state == TaskState::Running);
        let ties = ctx.phase() == Phase::Fault && self.left > 0 && running;
        if !tied && !ties {
            return Ok(Did::Idle);
        }
        let (ordinal, parent, counter) = if tied {
            (1, root, UNTIED)
        } else {
            (0, scope.id, TIED)
        };
        let Some(()) = ctx.pick(KIND_KNOT, vec![(ordinal, ())]) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, Attempt("knot", ordinal, 0), |ctx| {
            if hang(ctx, scope.id, parent) {
                ctx.count(counter);
                if !tied {
                    self.left = self.left.saturating_sub(1);
                }
            }
            Ok(None)
        })
    }
}
