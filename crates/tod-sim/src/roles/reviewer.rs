use tod_core::ports::record_store::{Expect, Record, Transaction, Versioned};
use tod_core::predicates::Snapshot;
use tod_core::records::{ClaimState, Key, ScopeId, TaskState};

use crate::report::Failure;
use crate::roles::operator::open_work;
use crate::roles::{Did, Role, attempt};
use crate::slot::{Attempt, Phase, SlotContext};
use crate::world::Judged;

pub const KIND_REVIEW: u16 = 0x0601;

pub const TRIPS: u32 = 9;

pub mod witness {
    pub const DISPUTED: &str = "review.disputed";
    pub const VERIFIED: &str = "review.verified";
    pub const NARROWED: [&str; 2] = ["review.narrowed_source", "review.narrowed_root"];
    pub const WIDENED: [&str; 2] = ["review.widened_source", "review.widened_root"];
    pub const TURNED: &str = "review.turned";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Dispute,
    Verify,
    Narrow(usize),
    Widen(usize),
    Turn,
}

impl Move {
    const FIRST: [Self; 3] = [Self::Dispute, Self::Narrow(1), Self::Turn];

    const fn ordinal(self) -> usize {
        match self {
            Self::Dispute => 0,
            Self::Narrow(row) => 1 + row,
            Self::Widen(row) => 3 + row,
            Self::Verify => 5,
            Self::Turn => 6,
        }
    }

    const fn counter(self) -> &'static str {
        match self {
            Self::Dispute => witness::DISPUTED,
            Self::Verify => witness::VERIFIED,
            Self::Narrow(row) => witness::NARROWED[row],
            Self::Widen(row) => witness::WIDENED[row],
            Self::Turn => witness::TURNED,
        }
    }

    const fn grant(self) -> Option<(usize, bool)> {
        match self {
            Self::Narrow(row) => Some((row, true)),
            Self::Widen(row) => Some((row, false)),
            Self::Turn => Some((0, true)),
            Self::Dispute | Self::Verify => None,
        }
    }

    const fn state(self) -> Option<ClaimState> {
        match self {
            Self::Dispute | Self::Turn => Some(ClaimState::Disputed),
            Self::Verify => Some(ClaimState::Verified),
            Self::Narrow(_) | Self::Widen(_) => None,
        }
    }
}

/// `Reviewer::default()` sets `left` to `TRIPS`. A successful `apply` decrements `left` toward zero only when
/// `candidates` held more than one entry before filtering.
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
        (_, true, true) => Some(Move::Widen(1)),
        (_, true, false) => Some(Move::Widen(0)),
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

fn apply(ctx: &mut SlotContext, judged: &Judged, rows: [ScopeId; 2], chosen: Move) -> bool {
    let (grant, state) = (chosen.grant(), chosen.state());
    let scope = grant.map(|(row, _)| Key::Scope(rows[row]));
    let claims = judged.last.iter().copied().map(Key::Claim);
    let claims = claims.filter(|_| state.is_some());
    let keys: Vec<Key> = scope.into_iter().chain(claims).collect();
    put(ctx, &keys, |record| match (record, grant, state) {
        (Record::Scope(mut scope), Some((_, narrows)), _) => {
            let authority = if narrows {
                &judged.narrowed
            } else {
                &judged.grant
            };
            scope.authority = authority.clone();
            Some(Record::Scope(scope))
        }
        (Record::Claim(mut claim), _, Some(state)) => {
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
            for first in Move::FIRST {
                candidates.push((first.ordinal(), first));
            }
        }
        let starts = candidates.len() > 1;
        candidates.retain(|(at, _)| !ctx.tried(Attempt("review", *at, 0)));
        let Some(chosen) = ctx.pick(KIND_REVIEW, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, Attempt("review", chosen.ordinal(), 0), |ctx| {
            if apply(ctx, &judged, rows, chosen) {
                ctx.count(chosen.counter());
                if starts {
                    self.left = self.left.saturating_sub(1);
                }
            }
            Ok(None)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Move, next};

    fn after(state: (bool, bool, bool), chosen: Move) -> (bool, bool, bool) {
        let (mut disputed, mut source, mut root) = state;
        if let Some((row, narrows)) = chosen.grant() {
            *[&mut source, &mut root][row] = narrows;
        }
        if let Some(to) = chosen.state() {
            disputed = to == tod_core::records::ClaimState::Disputed;
        }
        (disputed, source, root)
    }

    #[test]
    fn each_first_move_leads_back_to_the_fixture_s_rows() {
        let trips = [(Move::Dispute, 1), (Move::Narrow(1), 5), (Move::Turn, 2)];
        for (first, steps) in trips {
            let mut state = after((false, false, false), first);
            let mut taken = 0;
            while let Some(chosen) = next(state.0, state.1, state.2) {
                state = after(state, chosen);
                taken += 1;
                assert!(taken <= 5, "{first:?} keeps moving");
            }
            assert_eq!((state, taken), ((false, false, false), steps), "{first:?}");
        }
    }

    #[test]
    fn each_state_leads_back_to_the_fixture_s_rows() {
        for bits in 0..8_u8 {
            let mut state = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let mut taken = 0;
            while let Some(chosen) = next(state.0, state.1, state.2) {
                state = after(state, chosen);
                taken += 1;
                assert!(taken <= 5, "state {bits} keeps moving");
            }
            assert_eq!(state, (false, false, false), "state {bits}");
        }
    }
}
