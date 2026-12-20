use tod_core::ports::record_store::{Expect, Record, TRANSACTION_BOUND, Transaction, Versioned};
use tod_core::predicates::Snapshot;
use tod_core::records::{ClaimState, Key, ScopeId, TaskState};

use crate::report::Failure;
use crate::roles::operator::open_work;
use crate::roles::{Did, Role, attempt};
use crate::slot::{Attempt, Phase, SlotContext, scope_row};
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
    scope_row(snapshot, id).is_some_and(|scope| !scope.authority.can_read(judged.compartment))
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
    if keys.is_empty() {
        return false;
    }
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
        if judged.last.is_empty() || judged.last.len() >= TRANSACTION_BOUND {
            return Ok(Did::Idle);
        }
        let snapshot = ctx.world().snapshot();
        let Some(rows) = scopes(ctx, &snapshot) else {
            return Ok(Did::Idle);
        };
        let [source, root] = rows.map(|id| narrow(&snapshot, &judged, id));
        let running = snapshot
            .tasks()
            .any(|task| task.state == TaskState::Running);
        let mut candidates = Vec::new();
        let mut starts = false;
        if let Some(chosen) = next(disputed(&snapshot, &judged), source, root) {
            candidates.push((chosen.ordinal(), chosen));
        } else if ctx.phase() == Phase::Fault && self.left > 0 && (running || open_work(&snapshot))
        {
            starts = true;
            for first in Move::FIRST {
                candidates.push((first.ordinal(), first));
            }
        }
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
    use std::sync::Arc;

    use tod_core::ports::record_store::Record;
    use tod_core::records::{ClaimState, Key, ScopeId};

    use super::{Move, Reviewer, TRIPS, next};
    use crate::ports::{Grant, Method, Verb};
    use crate::roles::fixture::{before_calls, methods_since};
    use crate::roles::{Did, Role};
    use crate::slot::{Phase, SlotContext};
    use crate::world::World;
    use crate::world::testing::{A, Rig, arrival, fixture, rig_with, source};

    fn granted(world: &World) -> Vec<tod_core::records::Authority> {
        let snapshot = world.snapshot();
        let rows = snapshot.records().values();
        let scope = |held: &tod_core::ports::record_store::Versioned| match held.record() {
            Record::Scope(scope) if scope.id != ScopeId::STORE => Some(scope.authority.clone()),
            _ => None,
        };
        rows.filter_map(scope).collect()
    }

    #[test]
    fn the_reviewer_moves_nothing_in_a_world_with_links_and_no_finding() {
        for (subjects, acts) in [(1, true), (0, false)] {
            let mut linked = fixture();
            linked.links = 1;
            linked.subjects = subjects;
            let rig = rig_with(linked);
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            world.push(0, arrival("k0"));
            let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
            let grant = world.judged().expect("a world with links").grant.clone();
            let did = Reviewer::default().step(&mut slot);
            let counts = slot.counters();
            let moved: u64 = counts
                .iter()
                .filter(|(name, _)| name.starts_with("review."))
                .map(|(_, n)| *n)
                .sum();
            let (did, expected) = if acts {
                (did, (Ok(Did::Acted), 1))
            } else {
                assert_eq!(granted(&world), vec![grant; 3], "subjects {subjects}");
                (did, (Ok(Did::Idle), 0))
            };
            assert_eq!((did, moved), expected, "subjects {subjects}");
        }
    }

    fn opened(subjects: usize) -> (Rig, SlotContext) {
        let mut linked = fixture();
        linked.links = 1;
        linked.subjects = subjects;
        let rig = rig_with(linked);
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        world.push(0, arrival("k0"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
        (rig, slot)
    }

    fn moved(slot: &SlotContext) -> u64 {
        let counts = slot.counters();
        let review = counts
            .iter()
            .filter(|(name, _)| name.starts_with("review."));
        review.map(|(_, n)| *n).sum()
    }

    #[test]
    fn the_reviewer_starts_a_trip_once_a_task_runs_or_work_is_open() {
        let mut linked = fixture();
        linked.links = 1;
        linked.subjects = 1;
        let rig = rig_with(linked);
        let mut slot = rig.slot(A, 0);
        slot.set_phase(Phase::Fault);
        let mut reviewer = Reviewer::default();
        assert_eq!(reviewer.step(&mut slot), Ok(Did::Idle));
        assert_eq!((moved(&slot), reviewer.left), (0, TRIPS));
        rig.shared.world.push(0, arrival("k0"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
        assert_eq!(reviewer.step(&mut slot), Ok(Did::Acted));
        assert_eq!((moved(&slot), reviewer.left), (1, TRIPS - 1));
    }

    #[test]
    fn the_reviewer_starts_trips_in_the_fault_phase_up_to_its_bound_and_leads_each_back() {
        let (rig, mut slot) = opened(1);
        let world = Arc::clone(&rig.shared.world);
        let judged = world.judged().expect("a world with links").clone();
        let settled = |world: &World| {
            let scopes = granted(world);
            let result = world.read(&Key::Claim(judged.last[0]));
            let verified =
                matches!(result, Some(Record::Claim(claim)) if claim.state == ClaimState::Verified);
            verified && scopes.len() == 3 && scopes.iter().all(|scope| *scope == judged.grant)
        };
        let mut reviewer = Reviewer::default();
        slot.set_phase(Phase::Liveness);
        assert_eq!(
            reviewer.step(&mut slot),
            Ok(Did::Idle),
            "no trip in the liveness phase"
        );
        slot.set_phase(Phase::Fault);
        assert_eq!(reviewer.step(&mut slot), Ok(Did::Acted), "the first move");
        assert_eq!(reviewer.left, TRIPS - 1);
        assert!(!settled(&world), "the first move moved a row");
        slot.set_phase(Phase::Liveness);
        let mut steps = 0;
        while reviewer.step(&mut slot) == Ok(Did::Acted) {
            steps += 1;
            assert!(
                steps <= 5,
                "the reviewer keeps moving in the liveness phase"
            );
        }
        assert_eq!(reviewer.left, TRIPS - 1, "no trip in the liveness phase");
        assert!(settled(&world), "the liveness phase leads the trip back");
        slot.set_phase(Phase::Fault);
        let mut steps = 0;
        while reviewer.step(&mut slot) == Ok(Did::Acted) {
            steps += 1;
            assert!(steps <= 8 * TRIPS, "the reviewer keeps moving");
        }
        assert_eq!(reviewer.left, 0);
        assert!(settled(&world), "each trip leads back");
        assert!(moved(&slot) > u64::from(TRIPS));
        rig.engine.release();
    }

    #[test]
    fn a_move_counts_where_the_host_reads_every_written_row_after_the_commit() {
        let (rig, mut slot) = opened(1);
        let first = before_calls(&rig, A);
        assert_eq!(Reviewer::default().step(&mut slot), Ok(Did::Acted));
        let methods: Vec<Method> = methods_since(&rig, A, first).collect();
        let commit = methods.iter().position(|method| *method == Method::Commit);
        let commit = u32::try_from(commit.expect("the move's commit")).expect("a small count");
        rig.engine.release();
        for (grant, stood) in [(Grant::ApplyAndFail, true), (Grant::FailBefore, false)] {
            let (rig, mut slot) = opened(1);
            let first = before_calls(&rig, A);
            rig.engine.grant(A, first + commit, grant);
            let mut reviewer = Reviewer::default();
            assert_eq!(reviewer.step(&mut slot), Ok(Did::Acted), "{grant:?}");
            let seen: Vec<Method> = methods_since(&rig, A, first).collect();
            assert_eq!(seen, methods, "{grant:?}");
            assert_eq!(moved(&slot), u64::from(stood), "{grant:?}");
            assert_eq!(reviewer.left, TRIPS - u32::from(stood), "{grant:?}");
            rig.engine.release();
        }
    }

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
