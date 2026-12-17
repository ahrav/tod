use tod_core::ports::record_store::{Expect, Record, Transaction, Versioned};
use tod_core::predicates::Snapshot;
use tod_core::records::{Authority, ClaimState, Key, ScopeId, TaskState};

use crate::report::Failure;
use crate::roles::operator::open_work;
use crate::roles::{Did, Role, attempt};
use crate::slot::{Attempt, Phase, SlotContext};
use crate::world::Judged;

pub const KIND_REVIEW: u16 = 0x0601;

pub const TRIPS: u32 = 6;

pub mod witness {
    pub const DISPUTED: &str = "review.disputed";
    pub const VERIFIED: &str = "review.verified";
    pub const NARROWED: [&str; 2] = ["review.narrowed_source", "review.narrowed_root"];
    pub const WIDENED: [&str; 2] = ["review.widened_source", "review.widened_root"];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Dispute,
    Verify,
    Narrow(usize),
    Widen(usize),
}

impl Move {
    const fn ordinal(self) -> usize {
        match self {
            Self::Dispute => 0,
            Self::Narrow(row) => 1 + row,
            Self::Widen(row) => 3 + row,
            Self::Verify => 5,
        }
    }

    const fn counter(self) -> &'static str {
        match self {
            Self::Dispute => witness::DISPUTED,
            Self::Verify => witness::VERIFIED,
            Self::Narrow(row) => witness::NARROWED[row],
            Self::Widen(row) => witness::WIDENED[row],
        }
    }
}

pub struct Reviewer {
    left: u32,
}

impl Default for Reviewer {
    fn default() -> Self {
        Self { left: TRIPS }
    }
}

fn scopes(ctx: &SlotContext, snapshot: &Snapshot) -> Option<[ScopeId; 2]> {
    let first = ctx.world().fixture().sources.first()?.source.clone();
    let first = snapshot.cursor(first)?.scope;
    let mut scopes = snapshot
        .records()
        .values()
        .filter_map(|held| match held.record() {
            Record::Scope(scope) => Some(scope),
            _ => None,
        });
    let root = scopes.find(|scope| scope.parent.is_none() && scope.id != ScopeId::STORE)?;
    Some([first, root.id])
}

fn narrow(snapshot: &Snapshot, judged: &Judged, id: ScopeId) -> bool {
    match snapshot
        .records()
        .get(&Key::Scope(id))
        .map(Versioned::record)
    {
        Some(Record::Scope(scope)) => !scope.authority.can_read(judged.compartment),
        _ => false,
    }
}

fn disputed(snapshot: &Snapshot, judged: &Judged) -> bool {
    let state = |id| match snapshot
        .records()
        .get(&Key::Claim(id))
        .map(Versioned::record)
    {
        Some(Record::Claim(claim)) => Some(claim.state),
        _ => None,
    };
    let mut states = judged.last.iter().copied().filter_map(state);
    states.any(|state| state == ClaimState::Disputed)
}

const fn next(disputed: bool, source: bool, root: bool) -> Option<Move> {
    match (disputed, source, root) {
        (false, false, false) => None,
        (true, false, false) => Some(Move::Verify),
        (false, false, true) => Some(Move::Dispute),
        (true, false, true) => Some(Move::Narrow(0)),
        (true, true, true) => Some(Move::Widen(1)),
        (_, true, false) => Some(Move::Widen(0)),
        (false, true, true) => Some(Move::Widen(1)),
    }
}

fn put(ctx: &mut SlotContext, keys: &[Key], change: impl Fn(Record) -> Option<Record>) -> bool {
    let mut transaction = Transaction::new();
    let mut wrote = Vec::new();
    for key in keys {
        let Ok(Some(read)) = ctx.store().get(key) else {
            return false;
        };
        let expect = Expect::Version(read.version());
        let Some(record) = change(read.into_record()) else {
            return false;
        };
        wrote.push((key.clone(), record.clone()));
        transaction = transaction.put(record, expect);
    }
    let _ = ctx.store().commit(transaction);
    let mut stored = wrote.into_iter();
    stored.all(|(key, record)| ctx.world().read(&key) == Some(record))
}

fn granted(ctx: &mut SlotContext, id: ScopeId, authority: &Authority) -> bool {
    put(ctx, &[Key::Scope(id)], |record| match record {
        Record::Scope(mut scope) => {
            scope.authority = authority.clone();
            Some(Record::Scope(scope))
        }
        _ => None,
    })
}

fn judged_as(ctx: &mut SlotContext, judged: &Judged, state: ClaimState) -> bool {
    let keys: Vec<Key> = judged.last.iter().copied().map(Key::Claim).collect();
    put(ctx, &keys, |record| match record {
        Record::Claim(mut claim) => {
            claim.state = state;
            Some(Record::Claim(claim))
        }
        _ => None,
    })
}

impl Role for Reviewer {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let Some(judged) = ctx.world().judged().cloned() else {
            return Ok(Did::Idle);
        };
        let snapshot = ctx.world().snapshot();
        let Some(rows) = scopes(ctx, &snapshot) else {
            return Ok(Did::Idle);
        };
        let [source, root] = rows.map(|id| narrow(&snapshot, &judged, id));
        let running = snapshot
            .tasks()
            .any(|task| task.state == TaskState::Running);
        let mut candidates = Vec::new();
        if let Some(chosen) = next(disputed(&snapshot, &judged), source, root) {
            candidates.push((chosen.ordinal(), chosen));
        } else if ctx.phase() == Phase::Fault && self.left > 0 && (running || open_work(&snapshot))
        {
            for first in [Move::Dispute, Move::Narrow(1)] {
                candidates.push((first.ordinal(), first));
            }
        }
        let starts = candidates.len() > 1;
        candidates.retain(|(at, _)| !ctx.tried(Attempt("review", *at, 0)));
        let Some(chosen) = ctx.pick(KIND_REVIEW, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, Attempt("review", chosen.ordinal(), 0), |ctx| {
            let stored = match chosen {
                Move::Dispute => judged_as(ctx, &judged, ClaimState::Disputed),
                Move::Verify => judged_as(ctx, &judged, ClaimState::Verified),
                Move::Narrow(row) => granted(ctx, rows[row], &judged.narrowed),
                Move::Widen(row) => granted(ctx, rows[row], &judged.grant),
            };
            if stored {
                ctx.count(chosen.counter());
                if starts {
                    self.left = self.left.saturating_sub(1);
                }
            }
            Ok(None)
        })
    }
}
