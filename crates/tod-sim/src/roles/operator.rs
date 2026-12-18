//! One slot pauses, narrows and restores the fixture's scope rows while the other slots bind, dispatch and
//! finish. Each move is one commit through the slot's wrapped store: it puts the row as read, with one field
//! changed, under the version read. The move stands outside every verb mark.
//!
//! An operator on the fixture's ladders moves a parent instead. Row 0 is the first source's scope and row
//! `k` is the last rung of ladder `k - 1`; a hang puts row `k` under the first rung of ladder `k`, and its
//! restore puts it under the root again. `on_ladders` hangs one row at a time, so the longest chain that any
//! one state of the store holds is the source's scope, the first ladder and the root.

use tod_core::ports::record_store::{Expect, Record, Transaction, Versioned};
use tod_core::predicates::Snapshot;
use tod_core::records::{
    Authority, CompartmentId, DestinationId, Event, EventStatus, Key, Operation, OperationState,
    Scope, ScopeId, TaskState, Timestamp,
};

use crate::report::Failure;
use crate::roles::{Did, Role, attempt};
use crate::slot::{Attempt, Phase, SlotContext};

/// The operator's pick records the candidate count and the move's ordinal: `target * forms + form`. Target 0
/// is the store's scope, and the stored scopes follow in key order. Form 0 pauses, form `1 + d` takes the
/// fixture's destination `d` out of the publish set, and the last form restores.
pub const KIND_OPERATE: u16 = 0x0600;

/// An operator pauses, narrows or hangs at most `MOVES` times in the fault phase.
pub const MOVES: u32 = 6;

/// Each counter counts a move that a read after the commit finds stored.
pub mod witness {
    pub const PAUSED: &str = "authority.paused";
    pub const NARROWED: &str = "authority.narrowed";
    pub const RESTORED: &str = "authority.restored";
    /// A hang of row `k` counts under `HUNG[k.min(1)]`.
    pub const HUNG: [&str; 2] = ["ladder.hung_source", "ladder.hung_rung"];
    pub const UNHUNG: &str = "ladder.unhung";
    pub const SPANNED: &str = "ladder.spanned";
    pub const SHUT: &str = "detour.shut";
    pub const OUT: &str = "detour.out";
    pub const BACK: &str = "detour.back";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Pause,
    /// The ordinal indexes the fixture's destinations.
    Narrow(usize),
    Restore,
    /// The row takes this scope as its parent.
    Hang(ScopeId),
}

/// The rows an operator moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moves {
    Grants,
    Ladders,
    Detour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trip {
    Shut,
    Out,
    Back,
    Pause(usize),
    Resume(usize),
}

impl Trip {
    const fn ordinal(self) -> usize {
        match self {
            Self::Shut => 0,
            Self::Out => 1,
            Self::Back => 2,
            Self::Pause(target) => 3 + target,
            Self::Resume(target) => 6 + target,
        }
    }

    const fn counter(self) -> &'static str {
        match self {
            Self::Shut => witness::SHUT,
            Self::Out => witness::OUT,
            Self::Back => witness::BACK,
            Self::Pause(_) => witness::PAUSED,
            Self::Resume(_) => witness::RESTORED,
        }
    }
}

/// In the fault phase the operator moves a row only while a bind or a send is open and every scope row holds
/// the fixture's grant. Its next step restores the moved row. In the liveness phase it restores only, so the
/// run ends on the fixture's grant.
pub struct Operator {
    left: u32,
    /// The hangs left for the time when no bind and no send is open and a task runs toward its finish.
    late: u32,
    spans: u32,
    moves: Moves,
}

impl Default for Operator {
    fn default() -> Self {
        Self {
            left: MOVES,
            late: 0,
            spans: 0,
            moves: Moves::Grants,
        }
    }
}

impl Operator {
    /// An operator that hangs a row under a ladder of the fixture and restores it at its next step. In the
    /// fault phase it hangs a row while no row hangs: at most `2 * MOVES` times while a bind or a send is
    /// open, and at most `MOVES` times more while none is open and a task runs, which has its finish ahead.
    /// In the liveness phase it restores only.
    #[must_use]
    pub const fn on_ladders() -> Self {
        Self {
            left: 2 * MOVES,
            late: MOVES,
            spans: 0,
            moves: Moves::Ladders,
        }
    }

    #[must_use]
    pub const fn on_span() -> Self {
        Self {
            left: 2 * MOVES,
            late: MOVES,
            spans: MOVES,
            moves: Moves::Ladders,
        }
    }

    #[must_use]
    pub const fn on_detour() -> Self {
        Self {
            left: 2 * MOVES,
            late: 0,
            spans: 0,
            moves: Moves::Detour,
        }
    }
}

fn moved(scope: &Scope, destinations: &[DestinationId]) -> bool {
    let narrowed = || {
        destinations
            .iter()
            .any(|to| !scope.authority.can_publish(to))
    };
    scope.paused_at.is_some() || (scope.id != ScopeId::STORE && narrowed())
}

/// Callers must include in `compartments` every compartment whose read grant they need to preserve.
fn without(scope: &Scope, to: &DestinationId, compartments: &[CompartmentId]) -> Authority {
    let reads = compartments.iter().copied();
    let reads = reads.filter(|compartment| scope.authority.can_read(*compartment));
    let authority = reads.fold(Authority::empty(), Authority::with_read);
    let kept = scope.authority.publish_set().filter(|held| *held != to);
    kept.cloned().fold(authority, Authority::with_publish)
}

fn changed(
    form: Form,
    id: ScopeId,
    held: Option<Scope>,
    at: Timestamp,
    destinations: &[DestinationId],
    compartments: &[CompartmentId],
) -> Option<Scope> {
    let mut scope = match held {
        Some(scope) => scope,
        None if id == ScopeId::STORE => Scope::store(at),
        None => return None,
    };
    match form {
        Form::Pause => scope.paused_at = Some(at),
        Form::Narrow(to) => scope.authority = without(&scope, &destinations[to], compartments),
        Form::Restore => {
            scope.paused_at = None;
            if id != ScopeId::STORE {
                let publish = destinations.iter().cloned();
                scope.authority = publish.fold(scope.authority, Authority::with_publish);
            }
        }
        Form::Hang(parent) => scope.parent = Some(parent),
    }
    Some(scope)
}

/// The fixture's root and the rows a ladder move changes: the first source's scope, then the last rung of
/// each ladder but the last. `None` where the snapshot holds no cursor of that source or no root.
fn hangers(ctx: &SlotContext, snapshot: &Snapshot) -> Option<(ScopeId, Vec<ScopeId>)> {
    let first = ctx.world().fixture().sources.first()?.source.clone();
    let first = snapshot.cursor(first)?.scope;
    let ladders = ctx.world().ladders();
    let ends = ladders.iter().take(ladders.len().saturating_sub(1));
    let ends = ends.filter_map(|rungs| rungs.last().copied());
    let mut scopes = snapshot
        .records()
        .values()
        .filter_map(|held| match held.record() {
            Record::Scope(scope) => Some(scope),
            _ => None,
        });
    let root = scopes.find(|scope| scope.parent.is_none() && scope.id != ScopeId::STORE)?;
    Some((root.id, [first].into_iter().chain(ends).collect()))
}

pub(super) fn open_work(snapshot: &Snapshot) -> bool {
    let unbound = |event: &Event| {
        event.status == EventStatus::Pending
            && event.task.is_none()
            && event.correlation_id.is_none()
    };
    let unsent = |operation: &Operation| {
        matches!(
            operation.state,
            OperationState::Intended | OperationState::Dispatched
        )
    };
    snapshot.events().any(unbound) || snapshot.operations().any(unsent)
}

impl Operator {
    /// Returns `true` where a host read after the commit finds the row as written, which also covers an
    /// applied commit whose answer was lost.
    fn put(ctx: &mut SlotContext, id: ScopeId, form: Form, compartments: &[CompartmentId]) -> bool {
        let key = Key::Scope(id);
        let Ok(read) = ctx.store().get(&key) else {
            return false;
        };
        let expect = read
            .as_ref()
            .map_or(Expect::Absent, |held| Expect::Version(held.version()));
        let held = match read.map(Versioned::into_record) {
            Some(Record::Scope(scope)) => Some(scope),
            Some(_) => return false,
            None => None,
        };
        let destinations = ctx.world().fixture().destinations.clone();
        let at = ctx.world().store_time();
        let Some(scope) = changed(form, id, held, at, &destinations, compartments) else {
            return false;
        };
        let wrote = Record::Scope(scope);
        let transaction = Transaction::new().put(wrote.clone(), expect);
        let _ = ctx.store().commit(transaction);
        ctx.world().read(&key) == Some(wrote)
    }
}

impl Operator {
    /// One ladder move. The pick's ordinal is `2 * row` for a hang and `2 * row + 1` for its restore.
    fn climb(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let snapshot = ctx.world().snapshot();
        let Some((root, rows)) = hangers(ctx, &snapshot) else {
            return Ok(Did::Idle);
        };
        let tops = ctx.world().ladders().iter();
        let tops: Vec<Option<ScopeId>> = tops.map(|rungs| rungs.first().copied()).collect();
        let parent = |id: &ScopeId| match snapshot.records().get(&Key::Scope(*id)) {
            Some(held) => match held.record() {
                Record::Scope(scope) => scope.parent,
                _ => None,
            },
            None => None,
        };
        let hung = rows.iter().position(|id| parent(id) != Some(root));
        // A running task has a finish ahead, whose protected check walks the chain.
        let running = snapshot
            .tasks()
            .any(|task| task.state == TaskState::Running);
        let early = open_work(&snapshot);
        let budget = if early { self.left } else { self.late };
        // Each candidate is the pick's ordinal with the row, its new parent and whether the move hangs.
        let mut candidates = Vec::new();
        if let Some(row) = hung {
            candidates.push((2 * row + 1, (row, root, false)));
            let far = (rows.get(1), tops.get(1).copied().flatten());
            if let (0, Phase::Fault, (Some(end), Some(top))) = (row, ctx.phase(), far)
                && self.spans > 0
                && parent(end) == Some(root)
            {
                candidates.push((2 * rows.len(), (1, top, true)));
            }
        } else if ctx.phase() == Phase::Fault && budget > 0 && (early || running) {
            for (row, top) in tops.iter().enumerate().take(rows.len()) {
                if let Some(top) = top {
                    candidates.push((2 * row, (row, *top, true)));
                }
            }
        }
        candidates.retain(|(at, _)| !ctx.tried(Attempt("climb", *at, 0)));
        let Some((row, to, hangs)) = ctx.pick(KIND_OPERATE, candidates) else {
            return Ok(Did::Idle);
        };
        let spans = hangs && hung.is_some();
        let ordinal = if spans {
            2 * rows.len()
        } else {
            2 * row + usize::from(!hangs)
        };
        attempt(ctx, Attempt("climb", ordinal, 0), |ctx| {
            if Self::put(ctx, rows[row], Form::Hang(to), &[]) {
                if spans {
                    ctx.count(witness::SPANNED);
                    self.spans = self.spans.saturating_sub(1);
                } else if hangs {
                    ctx.count(witness::HUNG[row.min(1)]);
                    let budget = if early {
                        &mut self.left
                    } else {
                        &mut self.late
                    };
                    *budget = budget.saturating_sub(1);
                } else {
                    ctx.count(witness::UNHUNG);
                }
            }
            Ok(None)
        })
    }

    /// One commit puts each scope of `rows` as `change` leaves it, under the version read. Returns `true`
    /// where a host read after the commit finds each row as written.
    fn turn(ctx: &mut SlotContext, rows: &[ScopeId], change: impl Fn(&mut Scope)) -> bool {
        let mut transaction = Transaction::new();
        let mut wrote = Vec::new();
        for id in rows {
            let key = Key::Scope(*id);
            let Ok(Some(read)) = ctx.store().get(&key) else {
                return false;
            };
            let expect = Expect::Version(read.version());
            let Record::Scope(mut scope) = read.into_record() else {
                return false;
            };
            change(&mut scope);
            let record = Record::Scope(scope);
            wrote.push((key, record.clone()));
            transaction = transaction.put(record, expect);
        }
        let _ = ctx.store().commit(transaction);
        let mut stored = wrote.into_iter();
        stored.all(|(key, record)| ctx.world().read(&key) == Some(record))
    }

    fn detour(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let snapshot = ctx.world().snapshot();
        let Some((root, rows)) = hangers(ctx, &snapshot) else {
            return Ok(Did::Idle);
        };
        let side = ctx.world().ladders().first();
        let side = side.and_then(|rungs| rungs.first().copied());
        let (Some(side), Some(&source)) = (side, rows.first()) else {
            return Ok(Did::Idle);
        };
        let destinations = ctx.world().fixture().destinations.clone();
        let scopes = snapshot.records().values().map(Versioned::record);
        let scopes: Vec<&Scope> = scopes
            .filter_map(|record| match record {
                Record::Scope(scope) => Some(scope),
                _ => None,
            })
            .collect();
        let held = |id: ScopeId| scopes.iter().find(|scope| scope.id == id);
        let hung = held(source).is_some_and(|scope| scope.parent == Some(side));
        let lacks = |scope: &&&Scope| {
            destinations
                .iter()
                .any(|to| !scope.authority.can_publish(to))
        };
        let shut = held(side).filter(lacks).is_some();
        let targets = [ScopeId::STORE, source, root];
        let paused = |id: &ScopeId| held(*id).is_some_and(|scope| scope.paused_at.is_some());
        let paused = targets.iter().position(paused);
        let free = ctx.phase() == Phase::Fault;
        let mut trips = Vec::new();
        if let Some(target) = paused {
            trips.push(Trip::Resume(target));
        } else if hung {
            trips.push(Trip::Back);
        } else if !shut {
            trips.extend(free.then_some(Trip::Shut));
        } else if free && self.left > 0 && open_work(&snapshot) {
            trips.extend([Trip::Out, Trip::Pause(0), Trip::Pause(1), Trip::Pause(2)]);
        }
        let mut candidates: Vec<(usize, Trip)> = trips
            .into_iter()
            .map(|trip| (trip.ordinal(), trip))
            .collect();
        candidates.retain(|(at, _)| !ctx.tried(Attempt("detour", *at, 0)));
        let compartments: Vec<CompartmentId> = scopes
            .iter()
            .filter(|scope| scope.id != ScopeId::STORE)
            .map(|scope| CompartmentId::of(scope.id))
            .collect();
        let Some(trip) = ctx.pick(KIND_OPERATE, candidates) else {
            return Ok(Did::Idle);
        };
        let shuts = |scope: &mut Scope| {
            for to in &destinations {
                scope.authority = without(scope, to, &compartments);
            }
        };
        let opens = |scope: &mut Scope| {
            let publish = destinations.iter().cloned();
            scope.authority = publish.fold(scope.authority.clone(), Authority::with_publish);
        };
        attempt(ctx, Attempt("detour", trip.ordinal(), 0), |ctx| {
            let stored = match trip {
                Trip::Pause(target) => Self::put(ctx, targets[target], Form::Pause, &[]),
                Trip::Resume(target) => Self::put(ctx, targets[target], Form::Restore, &[]),
                Trip::Shut => Self::turn(ctx, &[side], shuts),
                Trip::Out => Self::turn(ctx, &[source, side], |scope| {
                    if scope.id == source {
                        scope.parent = Some(side);
                    } else {
                        opens(scope);
                    }
                }),
                Trip::Back => Self::turn(ctx, &[source, side], |scope| {
                    if scope.id == source {
                        scope.parent = Some(root);
                    } else {
                        shuts(scope);
                    }
                }),
            };
            if stored {
                ctx.count(trip.counter());
                if matches!(trip, Trip::Out | Trip::Pause(_)) {
                    self.left = self.left.saturating_sub(1);
                }
            }
            Ok(None)
        })
    }
}

impl Role for Operator {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        match self.moves {
            Moves::Ladders => return self.climb(ctx),
            Moves::Detour => return self.detour(ctx),
            Moves::Grants => {}
        }
        let snapshot = ctx.world().snapshot();
        let destinations = ctx.world().fixture().destinations.clone();
        let rows = snapshot.records().values().map(Versioned::record);
        let scopes: Vec<&Scope> = rows
            .filter_map(|record| match record {
                Record::Scope(scope) => Some(scope),
                _ => None,
            })
            .collect();
        let chain = scopes.iter().filter(|scope| scope.id != ScopeId::STORE);
        let targets: Vec<ScopeId> = [ScopeId::STORE]
            .into_iter()
            .chain(chain.map(|scope| scope.id))
            .collect();
        let compartments: Vec<CompartmentId> = targets[1..]
            .iter()
            .copied()
            .map(CompartmentId::of)
            .collect();
        let forms = destinations.len() + 2;
        let ordinal = |target: usize, form: Form| {
            let form = match form {
                Form::Pause => 0,
                Form::Narrow(to) => 1 + to,
                Form::Restore | Form::Hang(_) => forms - 1,
            };
            target * forms + form
        };
        let mut candidates = Vec::new();
        let standing = scopes.iter().find(|scope| moved(scope, &destinations));
        let standing = standing.and_then(|scope| targets.iter().position(|id| *id == scope.id));
        if let Some(target) = standing {
            candidates.push((ordinal(target, Form::Restore), (target, Form::Restore)));
        } else if ctx.phase() == Phase::Fault && self.left > 0 && open_work(&snapshot) {
            for target in 0..targets.len() {
                candidates.push((ordinal(target, Form::Pause), (target, Form::Pause)));
                for to in (0..destinations.len()).filter(|_| target > 0) {
                    let form = Form::Narrow(to);
                    candidates.push((ordinal(target, form), (target, form)));
                }
            }
        }
        candidates.retain(|(at, _)| !ctx.tried(Attempt("operate", *at, 0)));
        let Some((target, form)) = ctx.pick(KIND_OPERATE, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, Attempt("operate", ordinal(target, form), 0), |ctx| {
            if Self::put(ctx, targets[target], form, &compartments) {
                let counter = match form {
                    Form::Pause => witness::PAUSED,
                    Form::Narrow(_) => witness::NARROWED,
                    Form::Restore | Form::Hang(_) => witness::RESTORED,
                };
                ctx.count(counter);
                if form != Form::Restore {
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

    use tod_core::ports::record_store::{Record, Versioned};
    use tod_core::records::{CompartmentId, EventId, Scope, ScopeId};

    use super::{Form, KIND_OPERATE, MOVES, Operator, changed, moved, witness};
    use crate::ports::Verb;
    use crate::roles::{Did, Role};
    use crate::scenarios::authority::LADDERS;
    use crate::slot::{Phase, SlotContext};
    use crate::world::testing::{A, START, arrival, fixture, rig, rig_with, source, to};
    use crate::world::{Fixture, World};
    use tod_kernel::KernelError;

    fn scopes(world: &World) -> Vec<Scope> {
        let snapshot = world.snapshot();
        let rows = snapshot.records().values().map(Versioned::record);
        rows.filter_map(|record| match record {
            Record::Scope(scope) => Some(scope.clone()),
            _ => None,
        })
        .collect()
    }

    fn granted(world: &World) -> Vec<Scope> {
        let mut scopes = scopes(world);
        scopes.retain(|scope| scope.id != ScopeId::STORE);
        scopes
    }

    fn standing(world: &World) -> usize {
        let destinations = [to(0), to(1)];
        let scopes = scopes(world);
        scopes
            .iter()
            .filter(|scope| moved(scope, &destinations))
            .count()
    }

    fn open_bind(world: &World, slot: &mut SlotContext) -> EventId {
        world.push(0, arrival("k0"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.map(|taken| taken.stored.len()), Ok(1));
        let snapshot = world.snapshot();
        snapshot.events().next().expect("the stored event").id
    }

    #[test]
    fn the_operator_idles_until_a_bind_or_a_send_is_open() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::default();
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle));
        assert_eq!(rig.decisions(), []);
        open_bind(&world, &mut slot);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        assert_eq!(standing(&world), 1);
        let kinds: Vec<u16> = rig.decisions().iter().map(|(_, kind, _)| *kind).collect();
        assert_eq!(kinds, [KIND_OPERATE]);
        rig.engine.release();
    }

    #[test]
    fn each_move_is_restored_by_the_next_step_and_the_moves_end_at_their_bound() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::default();
        open_bind(&world, &mut slot);
        let before = granted(&world);
        for n in 0..MOVES {
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "move {n}");
            assert_eq!(standing(&world), 1, "move {n}");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "restore {n}");
            assert_eq!(standing(&world), 0, "restore {n}");
        }
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "past the bound");
        let counts = slot.counters();
        let count = |name: &str| counts.get(name).copied().unwrap_or(0);
        let moves = count(witness::PAUSED) + count(witness::NARROWED);
        assert_eq!(moves, u64::from(MOVES));
        assert_eq!(count(witness::RESTORED), u64::from(MOVES));
        assert_eq!(granted(&world), before);
        rig.engine.release();
    }

    #[test]
    fn in_the_liveness_phase_the_operator_restores_and_moves_no_row() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::default();
        open_bind(&world, &mut slot);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        slot.set_phase(Phase::Liveness);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        assert_eq!(standing(&world), 0);
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle));
        assert_eq!(standing(&world), 0);
        rig.engine.release();
    }

    #[test]
    fn a_pause_of_the_store_s_scope_holds_a_bind_until_its_restore() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let event = open_bind(&world, &mut slot);
        let bind = |slot: &mut SlotContext| {
            slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event))
        };
        assert!(Operator::put(&mut slot, ScopeId::STORE, Form::Pause, &[]));
        assert_eq!(bind(&mut slot), Ok(None));
        assert!(Operator::put(&mut slot, ScopeId::STORE, Form::Restore, &[]));
        assert!(matches!(bind(&mut slot), Ok(Some(_))));
        rig.engine.release();
    }

    #[test]
    fn a_narrowing_takes_one_destination_and_its_restore_gives_the_row_back() {
        let rig = rig();
        let rows = granted(&rig.shared.world);
        let compartments: Vec<CompartmentId> = rows
            .iter()
            .map(|scope| CompartmentId::of(scope.id))
            .collect();
        let destinations = [to(0), to(1)];
        for held in rows {
            let narrow = Form::Narrow(0);
            let row = Some(held.clone());
            let narrowed = changed(narrow, held.id, row, START, &destinations, &compartments);
            let narrowed = narrowed.expect("a stored row");
            let authority = &narrowed.authority;
            assert!(!authority.can_publish(&to(0)) && authority.can_publish(&to(1)));
            let reads = compartments.iter().filter(|at| authority.can_read(**at));
            let kept = compartments
                .iter()
                .filter(|at| held.authority.can_read(**at));
            assert_eq!(reads.count(), kept.count());
            assert!(moved(&narrowed, &destinations));
            let restore = Form::Restore;
            let row = Some(narrowed);
            let restored = changed(restore, held.id, row, START, &destinations, &compartments);
            assert_eq!(restored, Some(held));
        }
        rig.engine.release();
    }

    fn laddered(ladders: &[usize]) -> Fixture {
        Fixture {
            ladders: ladders.to_vec(),
            links: 0,
            filler: 0,
            ..fixture()
        }
    }

    /// The count of scopes from the first source's scope to the root, by the rows' parents.
    fn depth(world: &World) -> usize {
        let rows = scopes(world);
        let cursor = world.snapshot().cursor(source(0)).expect("a cursor").scope;
        let mut next = Some(cursor);
        let mut count = 0;
        while let Some(id) = next {
            let held = rows.iter().find(|scope| scope.id == id);
            next = held.expect("a stored scope").parent;
            count += 1;
        }
        count
    }

    #[test]
    fn a_ladder_operator_hangs_one_row_and_takes_it_back_at_its_next_step() {
        let rig = rig_with(laddered(&[3, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_ladders();
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "no open work");
        open_bind(&world, &mut slot);
        let before = granted(&world);
        assert_eq!(depth(&world), 2);
        for n in 0..2 * MOVES {
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "hang {n}");
            let hung = granted(&world);
            let differ = hung.iter().zip(&before).filter(|(now, was)| now != was);
            assert_eq!(differ.count(), 1, "hang {n}: one row hangs");
            assert!([2, 5].contains(&depth(&world)), "hang {n}");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "restore {n}");
            assert_eq!(granted(&world), before, "restore {n}");
        }
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "past the bound");
        let counts = slot.counters();
        let count = |name: &str| counts.get(name).copied().unwrap_or(0);
        let hangs = count(witness::HUNG[0]) + count(witness::HUNG[1]);
        assert_eq!(hangs, u64::from(2 * MOVES));
        assert!(count(witness::HUNG[0]) > 0 && count(witness::HUNG[1]) > 0);
        assert_eq!(count(witness::UNHUNG), u64::from(2 * MOVES));
        rig.engine.release();
    }

    #[test]
    fn in_the_liveness_phase_a_ladder_operator_takes_the_hung_row_back_and_hangs_none() {
        let rig = rig_with(laddered(&[3, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_ladders();
        open_bind(&world, &mut slot);
        let before = granted(&world);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        slot.set_phase(Phase::Liveness);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        assert_eq!(granted(&world), before);
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle));
        rig.engine.release();
    }

    /// The sizes of the case's ladders. Under the first ladder the source's chain fits a bind's commit. With
    /// both rows hung by hand, a state the operator never makes, the chain holds more scopes than the bind's
    /// transaction takes, and the kernel answers `TooLarge` from rows that stand.
    #[test]
    fn the_case_s_ladders_fit_a_bind_under_one_hung_row_and_not_under_two() {
        let rig = rig_with(laddered(&LADDERS));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let event = open_bind(&world, &mut slot);
        let bind = |slot: &mut SlotContext| {
            slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event))
        };
        let own = world.snapshot().cursor(source(0)).expect("a cursor").scope;
        let tops: Vec<ScopeId> = world.ladders().iter().map(|rungs| rungs[0]).collect();
        let end = *world.ladders()[0].last().expect("a rung");
        assert!(Operator::put(&mut slot, own, Form::Hang(tops[0]), &[]));
        assert_eq!(depth(&world), LADDERS[0] + 2);
        assert!(Operator::put(&mut slot, end, Form::Hang(tops[1]), &[]));
        assert_eq!(depth(&world), LADDERS[0] + LADDERS[1] + 2);
        assert_eq!(bind(&mut slot), Err(KernelError::TooLarge));
        let root = scopes(&world)
            .into_iter()
            .find(|scope| scope.parent.is_none() && scope.id != ScopeId::STORE);
        let root = root.expect("the root").id;
        assert!(Operator::put(&mut slot, end, Form::Hang(root), &[]));
        assert!(matches!(bind(&mut slot), Ok(Some(_))));
        rig.engine.release();
    }

    #[test]
    fn a_bind_is_refused_by_size_from_the_chain_length_that_its_ground_names() {
        use crate::ports::Stage;
        use crate::slot::grounds;
        for (rungs, refused) in [(58, false), (59, true)] {
            let rig = rig_with(laddered(&[rungs]));
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let event = open_bind(&world, &mut slot);
            let own = world.snapshot().cursor(source(0)).expect("a cursor").scope;
            let top = world.ladders()[0][0];
            assert!(Operator::put(&mut slot, own, Form::Hang(top), &[]));
            assert_eq!(depth(&world), rungs + 2);
            let state = world.snapshot();
            let held = grounds(&Verb::Bind(event), None, &state, false);
            let size = held.iter().find(|ground| ground.stage() == Stage::Size);
            let size = size.expect("the size ground of a bind");
            assert_eq!(size.holds(&state), refused, "{rungs} rungs");
            let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
            let too_large = bound == Err(KernelError::TooLarge);
            assert_eq!(
                (too_large, bound.is_ok()),
                (refused, !refused),
                "{rungs} rungs"
            );
            rig.engine.release();
        }
    }

    #[test]
    fn a_span_operator_reaches_a_chain_of_both_ladders_and_takes_each_row_back() {
        let rig = rig_with(laddered(&[3, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_span();
        open_bind(&world, &mut slot);
        let before = granted(&world);
        let mut deepest = 0;
        let mut steps = 0;
        while operator.step(&mut slot) == Ok(Did::Acted) {
            deepest = deepest.max(depth(&world));
            steps += 1;
            assert!(steps <= 8 * MOVES, "the operator keeps moving");
        }
        assert_eq!(
            deepest,
            3 + 2 + 2,
            "the source's scope, both ladders and the root"
        );
        assert_eq!(granted(&world), before);
        let counts = slot.counters();
        let count = |name: &str| counts.get(name).copied().unwrap_or(0);
        let spans = count(witness::SPANNED);
        assert!(spans > 0 && spans <= u64::from(MOVES), "{spans} spans");
        let hangs = count(witness::HUNG[0]) + count(witness::HUNG[1]);
        assert_eq!(hangs, u64::from(2 * MOVES));
        assert_eq!(hangs + spans, count(witness::UNHUNG));
        rig.engine.release();
    }

    #[test]
    fn a_detour_operator_shuts_the_side_scope_and_takes_each_trip_and_each_pause_back() {
        let rig = rig_with(laddered(&[1]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_detour();
        let side = world.ladders()[0][0];
        let publishes = |world: &World| {
            let rows = scopes(world);
            let held = rows.iter().find(|scope| scope.id == side);
            held.expect("the side scope").authority.can_publish(&to(0))
        };
        let pauses = |world: &World| {
            let rows = scopes(world);
            rows.iter()
                .filter(|scope| scope.paused_at.is_some())
                .count()
        };
        assert!(publishes(&world));
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "the shut");
        assert!(!publishes(&world));
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "no open work");
        open_bind(&world, &mut slot);
        for n in 0..2 * MOVES {
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "move {n}");
            let out = depth(&world) == 3;
            assert_eq!(publishes(&world), out, "move {n}");
            assert_eq!(pauses(&world), usize::from(!out), "move {n}");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "restore {n}");
            let rest = (depth(&world), publishes(&world), pauses(&world));
            assert_eq!(rest, (2, false, 0), "restore {n}");
        }
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "past the bound");
        let counts = slot.counters();
        let count = |name: &str| counts.get(name).copied().unwrap_or(0);
        let (out, paused) = (count(witness::OUT), count(witness::PAUSED));
        assert!(out > 0 && paused > 0, "{out} trips and {paused} pauses");
        assert_eq!(out + paused, u64::from(2 * MOVES));
        assert_eq!(out, count(witness::BACK));
        assert_eq!(paused, count(witness::RESTORED));
        assert_eq!(count(witness::SHUT), 1);
        rig.engine.release();
    }
}
