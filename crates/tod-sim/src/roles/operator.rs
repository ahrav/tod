//! One slot pauses, narrows and restores the fixture's scope rows while the other slots bind, dispatch and
//! finish. Each move is one commit through the slot's wrapped store: it puts the row as read, with one field
//! changed, under the version read. The move stands outside every verb mark.

use tod_core::ports::record_store::{Expect, Record, Transaction, Versioned};
use tod_core::predicates::Snapshot;
use tod_core::records::{
    Authority, CompartmentId, DestinationId, Event, EventStatus, Key, Operation, OperationState,
    Scope, ScopeId, TaskState, Timestamp,
};

use crate::report::Failure;
use crate::roles::{Did, Role, attempt};
use crate::slot::{Attempt, Phase, SlotContext, scope_row};
use crate::world::{Fixture, FixtureSource};

/// The operator's pick records the candidate count and the move's ordinal: `target * forms + form`. Target 0
/// is the store's scope. Fixture sources with `SourceCursor` records contribute their scopes in fixture order.
/// If any of those scopes has a recorded parent, the first such parent precedes the source scopes at target 1.
/// Form 0 pauses, form `1 + d` takes the fixture's destination `d` out of the publish set, and the last form
/// restores.
pub const KIND_OPERATE: u16 = 0x0600;

/// An operator pauses or narrows at most `MOVES` times in the fault phase.
pub const MOVES: u32 = 6;

/// Each counter counts a move that a read after the commit finds stored.
pub mod witness {
    pub const PAUSED: &str = "authority.paused";
    pub const NARROWED: &str = "authority.narrowed";
    pub const RESTORED: &str = "authority.restored";
    pub const HUNG: [&str; 2] = ["ladder.hung_source", "ladder.hung_rung"];
    pub const UNHUNG: &str = "ladder.unhung";
    pub const SPANNED: &str = "ladder.spanned";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Pause,
    /// The ordinal indexes the fixture's destinations.
    Narrow(usize),
    Restore,
    Hang(ScopeId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moves {
    Grants,
    Ladders,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Climb {
    Hang,
    Restore,
    Span,
}

/// In the fault phase the operator moves a row only while a bind or a send is open and every scope row holds
/// the fixture's grant. Its next step restores the moved row. In the liveness phase it restores only, so the
/// run ends on the fixture's grant.
pub struct Operator {
    left: u32,
    late: u32,
    /// Each span consumes one unit of the `spans` budget.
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
    /// In `Phase::Fault`, `left` limits hangs to `2 * MOVES` when `early` is true, `late` limits them to
    /// `MOVES` when `early` is false and a task runs, and `spans` limits spans to `MOVES`.
    #[must_use]
    pub const fn on_span() -> Self {
        Self {
            left: 2 * MOVES,
            late: MOVES,
            spans: MOVES,
            moves: Moves::Ladders,
        }
    }
}

pub(crate) fn moved(scope: &Scope, destinations: &[DestinationId]) -> bool {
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

/// `hangers` returns the non-`STORE` root's ID and a vector of scope IDs: the first source's cursor scope,
/// followed by the last rung of each ladder preceding the final ladder. It returns `None` where the first
/// source is missing or lacks a cursor, the snapshot lacks a non-`STORE` root, or any ladder preceding the final
/// ladder is empty.
fn hangers(ctx: &SlotContext, snapshot: &Snapshot) -> Option<(ScopeId, Vec<ScopeId>)> {
    let first = ctx.world().fixture().sources.first()?.source.clone();
    let first = snapshot.cursor(first)?.scope;
    let ladders = ctx.world().ladders();
    let ends = ladders.iter().take(ladders.len().saturating_sub(1));
    let ends: Vec<ScopeId> = ends
        .map(|rungs| rungs.last().copied())
        .collect::<Option<_>>()?;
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

fn targets(snapshot: &Snapshot, fixture: &Fixture) -> Vec<ScopeId> {
    let scope_of = |plan: &FixtureSource| Some(snapshot.cursor(plan.source.clone())?.scope);
    let sources: Vec<ScopeId> = fixture.sources.iter().filter_map(scope_of).collect();
    let root = sources
        .iter()
        .find_map(|id| scope_row(snapshot, *id)?.parent);
    let store = [ScopeId::STORE].into_iter();
    store.chain(root).chain(sources).collect()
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
    fn climb(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        let snapshot = ctx.world().snapshot();
        let Some((root, rows)) = hangers(ctx, &snapshot) else {
            return Ok(Did::Idle);
        };
        let tops = ctx.world().ladders().iter();
        let tops: Vec<Option<ScopeId>> = tops.map(|rungs| rungs.first().copied()).collect();
        let parent = |id: &ScopeId| scope_row(&snapshot, *id).and_then(|scope| scope.parent);
        let hung = rows.iter().position(|id| parent(id) != Some(root));
        let running = snapshot
            .tasks()
            .any(|task| task.state == TaskState::Running);
        let early = open_work(&snapshot);
        let budget = if early { self.left } else { self.late };
        let mut candidates = Vec::new();
        if let Some(row) = hung {
            let at = 2 * row + 1;
            candidates.push((at, (at, row, root, Climb::Restore)));
            let far = (rows.get(1), tops.get(1).copied().flatten());
            if let (0, Phase::Fault, (Some(end), Some(top))) = (row, ctx.phase(), far)
                && self.spans > 0
                && parent(end) == Some(root)
            {
                let at = 2 * rows.len();
                candidates.push((at, (at, 1, top, Climb::Span)));
            }
        } else if ctx.phase() == Phase::Fault && budget > 0 && (early || running) {
            for (row, top) in tops.iter().enumerate() {
                if let Some(top) = top {
                    let at = 2 * row;
                    candidates.push((at, (at, row, *top, Climb::Hang)));
                }
            }
        }
        candidates.retain(|(at, _)| !ctx.tried(Attempt("climb", *at, 0)));
        let Some((ordinal, row, to, climb)) = ctx.pick(KIND_OPERATE, candidates) else {
            return Ok(Did::Idle);
        };
        attempt(ctx, Attempt("climb", ordinal, 0), |ctx| {
            if Self::put(ctx, rows[row], Form::Hang(to), &[]) {
                match climb {
                    Climb::Span => {
                        ctx.count(witness::SPANNED);
                        self.spans = self.spans.saturating_sub(1);
                    }
                    Climb::Hang => {
                        ctx.count(witness::HUNG[row.min(1)]);
                        let budget = if early {
                            &mut self.left
                        } else {
                            &mut self.late
                        };
                        *budget = budget.saturating_sub(1);
                    }
                    Climb::Restore => ctx.count(witness::UNHUNG),
                }
            }
            Ok(None)
        })
    }
}

impl Role for Operator {
    fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, Failure> {
        if self.moves == Moves::Ladders {
            return self.climb(ctx);
        }
        let snapshot = ctx.world().snapshot();
        let destinations = ctx.world().fixture().destinations.clone();
        let targets = targets(&snapshot, ctx.world().fixture());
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
        let standing = targets.iter().position(|id| {
            scope_row(&snapshot, *id).is_some_and(|scope| moved(scope, &destinations))
        });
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
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
    use tod_core::records::{
        CompartmentId, CorrelationId, Event, EventId, EventStatus, Key, OperationId,
        OperationState, Scope, ScopeId, TaskId,
    };

    use super::{Form, KIND_OPERATE, MOVES, Operator, changed, moved, targets, witness};
    use crate::ports::{Grant, Method, Stage, Verb};
    use crate::roles::fixture::{before_calls, methods_since, planned, step_to};
    use crate::roles::{Did, Role, claim};
    use crate::scenarios::authority::LADDERS;
    use crate::slot::{Phase, SlotContext, grounds};
    use crate::world::testing::{A, Rig, START, arrival, fixture, rig, rig_with, source, to};
    use crate::world::{Fixture, World};
    use tod_kernel::KernelError;

    fn scopes(world: &World) -> Vec<Scope> {
        let snapshot = world.snapshot();
        let rows = snapshot.records().values();
        let scope = |row: &Versioned| match row.record() {
            Record::Scope(scope) => Some(scope.clone()),
            _ => None,
        };
        rows.filter_map(scope).collect()
    }

    fn place(world: &World, id: ScopeId) -> String {
        let names = |n: &usize| match world.read(&Key::SourceCursor(source(*n))) {
            Some(Record::SourceCursor(cursor)) => cursor.scope == id,
            _ => false,
        };
        let sourced = (0..world.fixture().sources.len()).find(names);
        let root =
            matches!(world.read(&Key::Scope(id)), Some(Record::Scope(row)) if row.parent.is_none());
        match (id == ScopeId::STORE, sourced, root) {
            (true, _, _) => "the store".to_owned(),
            (false, Some(n), _) => format!("source {n}"),
            (false, None, true) => "the root".to_owned(),
            (false, None, false) => format!("{id:?}"),
        }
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

    fn put_state(world: &World, id: OperationId, state: OperationState) {
        let host = world.host().record_store();
        let key = Key::Operation(id);
        let held = host.get(&key).expect("a read").expect("a stored row");
        let Record::Operation(mut operation) = held.record().clone() else {
            panic!("an operation row");
        };
        operation.state = state;
        let expect = Expect::Version(held.version());
        let put = Transaction::new().put(Record::Operation(operation), expect);
        host.commit(put).expect("the host's commit");
    }

    #[test]
    fn two_worlds_that_mint_other_ids_list_the_same_targets_by_plan_ordinal() {
        let world = |seed: u64| World::new(seed, START, fixture());
        let by_key = |world: &World| -> Vec<String> {
            let ids = scopes(world).into_iter().map(|scope| scope.id);
            ids.map(|id| place(world, id)).collect()
        };
        let listed = |world: &World| -> Vec<String> {
            let snapshot = world.snapshot();
            let ids = targets(&snapshot, world.fixture()).into_iter();
            ids.map(|id| place(world, id)).collect()
        };
        let first = world(0);
        let other = (1..64)
            .map(world)
            .find(|other| by_key(other) != by_key(&first));
        let other =
            other.expect("a world of seeds 1 to 63 whose scope rows stand in another key order");
        let plan = ["the store", "the root", "source 0", "source 1"];
        assert_eq!(listed(&other), listed(&first));
        assert_eq!(listed(&first), plan);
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
        let candidates = rig
            .decisions()
            .iter()
            .map(|(_, _, value)| value >> 32)
            .next();
        assert_eq!(
            candidates,
            Some(10),
            "four pauses and two narrowings of each of three scopes"
        );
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
        let moves = |slot: &SlotContext| {
            let counts = slot.counters();
            let count = |name: &str| counts.get(name).copied().unwrap_or(0);
            (count(witness::PAUSED), count(witness::NARROWED))
        };
        let destinations = [to(0), to(1)];
        let forms = destinations.len() + 2;
        let picked = || {
            let picks = rig.decisions();
            let (_, kind, value) = picks.last().copied().expect("a pick");
            assert_eq!(kind, KIND_OPERATE);
            usize::try_from(value & u64::from(u32::MAX)).expect("an ordinal")
        };
        for n in 0..MOVES {
            let (paused, narrowed) = moves(&slot);
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "move {n}");
            assert_eq!(standing(&world), 1, "move {n}");
            let row = scopes(&world)
                .into_iter()
                .find(|scope| moved(scope, &destinations));
            let row = row.expect("the moved row");
            let rose = (moves(&slot).0 - paused, moves(&slot).1 - narrowed);
            let pause = row.paused_at.is_some();
            assert_eq!(rose, (u64::from(pause), u64::from(!pause)), "move {n}");
            let listed = targets(&world.snapshot(), world.fixture());
            let target = listed.iter().position(|id| *id == row.id);
            let target = target.expect("a listed target");
            let lacking = |to| !row.authority.can_publish(to);
            let narrowing = destinations.iter().position(lacking).map_or(0, |to| 1 + to);
            let form = if pause { 0 } else { narrowing };
            assert_eq!(picked(), target * forms + form, "move {n}");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "restore {n}");
            assert_eq!(standing(&world), 0, "restore {n}");
            assert_eq!(picked(), target * forms + forms - 1, "restore {n}");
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
    fn an_intended_or_a_dispatched_send_alone_opens_work() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::default();
        let (work, task) = planned(&rig, &mut slot);
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        let id = step_to(&rig, &mut slot, task, &work.tasks[0].rows[0]);
        let unbound = |event: &Event| event.task.is_none() && event.correlation_id.is_none();
        assert!(!world.snapshot().events().any(unbound));
        for state in [OperationState::Intended, OperationState::Dispatched] {
            put_state(&world, id, state);
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "{state:?}");
            assert_eq!(standing(&world), 1, "{state:?}");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "{state:?}");
            assert_eq!(standing(&world), 0, "{state:?}");
        }
        put_state(&world, id, OperationState::Confirmed);
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle));
        rig.engine.release();
    }

    fn put_event(world: &World, id: EventId, edit: impl FnOnce(&mut Event)) {
        let host = world.host().record_store();
        let key = Key::Event(id);
        let held = host.get(&key).expect("a read").expect("a stored row");
        let Record::Event(mut event) = held.record().clone() else {
            panic!("an event row");
        };
        edit(&mut event);
        let expect = Expect::Version(held.version());
        let put = Transaction::new().put(Record::Event(event), expect);
        host.commit(put).expect("the host's commit");
    }

    #[test]
    fn an_event_opens_work_while_it_is_pending_with_no_task_and_no_correlation_id() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::default();
        let id = open_bind(&world, &mut slot);
        let Some(Record::Event(stored)) = world.read(&Key::Event(id)) else {
            panic!("the stored event");
        };
        let task = TaskId::mint(START, 1).expect("a time inside the id range");
        let correlation = CorrelationId::mint(START, 2).expect("a time inside the id range");
        type Edit = Box<dyn FnOnce(&mut Event)>;
        let edits: [(&str, Edit); 3] = [
            (
                "handled",
                Box::new(|event| event.status = EventStatus::Handled),
            ),
            ("bound", Box::new(move |event| event.task = Some(task))),
            (
                "correlated",
                Box::new(move |event| event.correlation_id = Some(correlation)),
            ),
        ];
        for (name, edit) in edits {
            put_event(&world, id, edit);
            assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "{name}");
            let back = stored.clone();
            put_event(&world, id, move |event| *event = back);
        }
        assert_eq!(rig.decisions(), []);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        assert_eq!(standing(&world), 1);
        rig.engine.release();
    }

    #[test]
    fn a_move_whose_commit_failed_is_no_candidate_while_the_store_stands_unchanged() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::default();
        open_bind(&world, &mut slot);
        let first = before_calls(&rig, A);
        for nth in 0..10 {
            rig.engine.grant(A, first + 2 * nth + 1, Grant::FailBefore);
        }
        for left in (1..=10).rev() {
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "{left} left");
        }
        assert_eq!(
            operator.step(&mut slot),
            Ok(Did::Idle),
            "each move is tried"
        );
        let picks = rig.decisions();
        let counts: Vec<u64> = picks.iter().map(|(_, _, value)| value >> 32).collect();
        assert_eq!(counts, [10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
        let ordinal = |(_, _, value): &(_, _, u64)| value & u64::from(u32::MAX);
        let mut ordinals: Vec<u64> = picks.iter().map(ordinal).collect();
        ordinals.sort_unstable();
        assert_eq!(
            ordinals,
            [0, 4, 5, 6, 8, 9, 10, 12, 13, 14],
            "a pause of each of four targets and two narrowings of each scope but the store's"
        );
        assert_eq!(standing(&world), 0);
        assert_eq!(operator.left, MOVES);
        rig.engine.release();
    }

    #[test]
    fn a_move_counts_where_the_host_reads_its_row_after_the_commit() {
        for (grant, stood) in [(Grant::ApplyAndFail, true), (Grant::FailBefore, false)] {
            let rig = rig();
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let mut operator = Operator::default();
            open_bind(&world, &mut slot);
            let first = before_calls(&rig, A);
            rig.engine.grant(A, first + 1, grant);
            assert!(operator.step(&mut slot).is_ok(), "{grant:?}");
            let methods: Vec<Method> = methods_since(&rig, A, first).collect();
            assert_eq!(methods, [Method::Get, Method::Commit], "{grant:?}");
            let counts = slot.counters();
            let count = |name: &str| counts.get(name).copied().unwrap_or(0);
            let moves = count(witness::PAUSED) + count(witness::NARROWED);
            assert_eq!(standing(&world), usize::from(stood), "{grant:?}");
            assert_eq!(moves, u64::from(stood), "{grant:?}");
            assert_eq!(operator.left, MOVES - u32::from(stood), "{grant:?}");
            rig.engine.release();
        }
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
        assert_eq!(
            rows.len(),
            3,
            "the root and the scope of each of two sources"
        );
        let compartments: Vec<CompartmentId> = rows
            .iter()
            .map(|scope| CompartmentId::of(scope.id))
            .collect();
        let destinations = [to(0), to(1)];
        for held in rows {
            for (at, other) in [(0, 1), (1, 0)] {
                let narrow = Form::Narrow(at);
                let row = Some(held.clone());
                let narrowed = changed(narrow, held.id, row, START, &destinations, &compartments);
                let narrowed = narrowed.expect("a stored row");
                let authority = &narrowed.authority;
                assert!(!authority.can_publish(&to(at)) && authority.can_publish(&to(other)));
                let reads = compartments.iter().filter(|at| authority.can_read(**at));
                let kept = compartments
                    .iter()
                    .filter(|at| held.authority.can_read(**at));
                assert_eq!(reads.count(), kept.count());
                assert!(moved(&narrowed, &destinations));
                let restore = Form::Restore;
                let row = Some(narrowed);
                let restored = changed(restore, held.id, row, START, &destinations, &compartments);
                assert_eq!(restored, Some(held.clone()));
            }
        }
        rig.engine.release();
    }

    fn laddered(ladders: &[usize]) -> Fixture {
        Fixture {
            ladders: ladders.to_vec(),
            ..fixture()
        }
    }

    fn own_scope(world: &World) -> ScopeId {
        match world.read(&Key::SourceCursor(source(0))) {
            Some(Record::SourceCursor(cursor)) => cursor.scope,
            _ => panic!("the first source's cursor"),
        }
    }

    fn depth(world: &World) -> usize {
        let mut next = Some(own_scope(world));
        let mut seen = BTreeSet::new();
        while let Some(id) = next {
            assert!(seen.insert(id), "cycle in ladder depth at {id:?}");
            let Some(Record::Scope(held)) = world.read(&Key::Scope(id)) else {
                panic!("a stored scope");
            };
            next = held.parent;
        }
        seen.len()
    }

    #[test]
    #[should_panic(expected = "cycle in ladder depth")]
    fn depth_detects_a_cycle_between_ladder_rungs() {
        let rig = rig_with(laddered(&[2]));
        let world = &rig.shared.world;
        let mut slot = rig.slot(A, 0);
        let rungs = &world.ladders()[0];
        let top = Form::Hang(rungs[0]);
        assert!(Operator::put(&mut slot, own_scope(world), top, &[]));
        assert!(Operator::put(&mut slot, rungs[1], top, &[]));
        rig.engine.release();
        depth(world);
    }

    fn root_of(world: &World) -> ScopeId {
        let root = granted(world)
            .into_iter()
            .find(|scope| scope.parent.is_none());
        root.expect("the root").id
    }

    fn last_pick(rig: &Rig) -> (u64, u64) {
        let (_, kind, value) = rig.decisions().last().copied().expect("a pick");
        assert_eq!(kind, KIND_OPERATE);
        (value >> 32, value & u64::from(u32::MAX))
    }

    #[test]
    fn a_ladder_operator_hangs_one_row_and_takes_it_back_at_its_next_step() {
        let rig = rig_with(laddered(&[3, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_span();
        operator.spans = 0;
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "no open work");
        open_bind(&world, &mut slot);
        let before = granted(&world);
        let ladders = world.ladders().to_vec();
        let rows = [own_scope(&world), *ladders[0].last().expect("a rung")];
        let mut hangs = [0_u64; 2];
        for n in 0..2 * MOVES {
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "hang {n}");
            let now = granted(&world);
            let differ = now.iter().zip(&before).filter(|(now, was)| now != was);
            let differ: Vec<&Scope> = differ.map(|(now, _)| now).collect();
            assert_eq!(differ.len(), 1, "hang {n}: one row hangs");
            let row = rows.iter().position(|id| *id == differ[0].id);
            let row = row.expect("a row of the ladder operator");
            assert_eq!(differ[0].parent, Some(ladders[row][0]), "hang {n}");
            let ordinal = u64::try_from(2 * row).expect("an ordinal");
            assert_eq!(last_pick(&rig), (2, ordinal), "hang {n}");
            hangs[row] += 1;
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "restore {n}");
            assert_eq!(granted(&world), before, "restore {n}");
            assert_eq!(last_pick(&rig), (1, ordinal + 1), "restore {n}");
        }
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "past the bound");
        assert!(
            hangs.iter().all(|count| *count > 0),
            "both rows hang: {hangs:?}"
        );
        let counts = slot.counters();
        let count = |name: &str| counts.get(name).copied().unwrap_or(0);
        assert_eq!([count(witness::HUNG[0]), count(witness::HUNG[1])], hangs);
        assert_eq!(count(witness::UNHUNG), u64::from(2 * MOVES));
        assert_eq!(count(witness::SPANNED), 0);
        rig.engine.release();
    }

    #[test]
    fn in_the_liveness_phase_a_ladder_operator_takes_the_hung_row_back_and_hangs_none() {
        let rig = rig_with(laddered(&[3, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_span();
        open_bind(&world, &mut slot);
        let before = granted(&world);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        assert_ne!(granted(&world), before, "a row hangs");
        slot.set_phase(Phase::Liveness);
        assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
        assert_eq!(granted(&world), before);
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle));
        assert_eq!(granted(&world), before);
        rig.engine.release();
    }

    #[test]
    fn the_case_s_ladders_fit_a_bind_under_one_hung_row_and_not_under_two() {
        let rig = rig_with(laddered(&LADDERS));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let event = open_bind(&world, &mut slot);
        let bind = |slot: &mut SlotContext| {
            slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event))
        };
        let ladders = world.ladders().to_vec();
        let end = *ladders[0].last().expect("a rung");
        let own = own_scope(&world);
        assert!(Operator::put(
            &mut slot,
            own,
            Form::Hang(ladders[0][0]),
            &[]
        ));
        assert_eq!(depth(&world), 58);
        assert!(Operator::put(
            &mut slot,
            end,
            Form::Hang(ladders[1][0]),
            &[]
        ));
        assert_eq!(depth(&world), 64);
        assert_eq!(bind(&mut slot), Err(KernelError::TooLarge));
        let root = root_of(&world);
        assert!(Operator::put(&mut slot, end, Form::Hang(root), &[]));
        assert_eq!(depth(&world), 58);
        assert!(matches!(bind(&mut slot), Ok(Some(_))));
        rig.engine.release();
    }

    #[test]
    fn a_bind_is_refused_by_size_from_the_chain_length_that_its_ground_names() {
        for (rungs, refused) in [(58, false), (59, true)] {
            let rig = rig_with(laddered(&[rungs]));
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let event = open_bind(&world, &mut slot);
            let top = world.ladders()[0][0];
            assert!(Operator::put(
                &mut slot,
                own_scope(&world),
                Form::Hang(top),
                &[]
            ));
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
    fn a_bind_is_refused_by_size_from_the_rows_its_walk_loads_where_the_chain_does_not_resolve() {
        let absent = ScopeId::mint(START, 0xdead).expect("a time inside the id range");
        for (cut, refused) in [(false, false), (true, true)] {
            let rig = rig_with(laddered(&[58]));
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let event = open_bind(&world, &mut slot);
            let top = world.ladders()[0][0];
            let own = own_scope(&world);
            assert!(Operator::put(&mut slot, own, Form::Hang(top), &[]));
            assert_eq!(depth(&world), 60);
            if cut {
                assert_eq!(world.read(&Key::Scope(absent)), None);
                let root = root_of(&world);
                assert!(Operator::put(&mut slot, root, Form::Hang(absent), &[]));
            }
            let state = world.snapshot();
            let held = grounds(&Verb::Bind(event), None, &state, false);
            let size = held.iter().find(|ground| ground.stage() == Stage::Size);
            let size = size.expect("the size ground of a bind");
            assert_eq!(size.holds(&state), refused, "cut {cut}");
            let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
            let too_large = bound == Err(KernelError::TooLarge);
            assert_eq!((too_large, bound.is_ok()), (refused, !refused), "cut {cut}");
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
        let (mut deepest, mut steps) = (0, 0);
        loop {
            let did = operator.step(&mut slot);
            if did == Ok(Did::Idle) {
                break;
            }
            assert_eq!(did, Ok(Did::Acted), "step {steps}");
            deepest = deepest.max(depth(&world));
            steps += 1;
            assert!(steps <= 8 * MOVES, "the operator keeps moving");
        }
        assert_eq!(deepest, 3 + 2 + 2);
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
    fn a_ladder_move_counts_where_the_host_reads_its_row_after_the_commit() {
        for (grant, stood) in [(Grant::ApplyAndFail, true), (Grant::FailBefore, false)] {
            let rig = rig_with(laddered(&[3, 2]));
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let mut operator = Operator::on_span();
            operator.spans = 0;
            open_bind(&world, &mut slot);
            let before = granted(&world);
            let first = before_calls(&rig, A);
            rig.engine.grant(A, first + 1, grant);
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "{grant:?}");
            let methods: Vec<Method> = methods_since(&rig, A, first).collect();
            assert_eq!(methods, [Method::Get, Method::Commit], "{grant:?}");
            let now = granted(&world);
            let moved = now.iter().zip(&before).filter(|(now, was)| now != was);
            assert_eq!(moved.count(), usize::from(stood), "{grant:?}");
            let counts = slot.counters();
            let count = |name: &str| counts.get(name).copied().unwrap_or(0);
            let hangs = count(witness::HUNG[0]) + count(witness::HUNG[1]);
            assert_eq!(hangs, u64::from(stood), "{grant:?}");
            assert_eq!(operator.left, 2 * MOVES - u32::from(stood), "{grant:?}");
            assert_eq!(operator.late, MOVES, "{grant:?}");
            rig.engine.release();
        }
    }

    #[test]
    fn the_span_budget_ends_the_spans_and_each_span_is_taken_back_row_0_first() {
        let rig = rig_with(laddered(&[3, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_span();
        operator.left = 40 * MOVES;
        open_bind(&world, &mut slot);
        let root = root_of(&world);
        let ladders = world.ladders().to_vec();
        let rows = [own_scope(&world), *ladders[0].last().expect("a rung")];
        let parent = |world: &World, id: ScopeId| match world.read(&Key::Scope(id)) {
            Some(Record::Scope(row)) => row.parent,
            _ => None,
        };
        let parents = |world: &World| rows.map(|id| parent(world, id));
        let (under, steps) = (Some(root), 4 * 40 * MOVES);
        let spanned = |slot: &SlotContext| slot.counters().get(witness::SPANNED).copied();
        for step in 0..=steps {
            assert!(step < steps, "the operator keeps moving");
            let spans = spanned(&slot);
            if operator.step(&mut slot) == Ok(Did::Idle) {
                break;
            }
            if spanned(&slot) == spans {
                continue;
            }
            assert_eq!(last_pick(&rig), (2, 4), "step {step}: the span");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "step {step}");
            let [first, second] = parents(&world);
            assert_eq!(first, under, "step {step}: row 0 comes back first");
            assert_ne!(second, under, "step {step}: row 1 still hangs");
            assert_eq!(last_pick(&rig), (1, 1), "step {step}: the restore of row 0");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "step {step}");
            assert_eq!(parents(&world), [under, under], "step {step}");
            assert_eq!(last_pick(&rig), (1, 3), "step {step}: the restore of row 1");
        }
        assert_eq!(spanned(&slot), Some(u64::from(MOVES)));
        assert_eq!(operator.spans, 0);
        rig.engine.release();
    }

    #[test]
    fn behind_a_hang_of_row_0_the_fault_phase_offers_a_span_and_the_liveness_phase_the_restore_alone()
     {
        for (phase, offered) in [(Phase::Fault, 2), (Phase::Liveness, 1)] {
            let rig = rig_with(laddered(&[3, 2]));
            let world = Arc::clone(&rig.shared.world);
            let mut slot = rig.slot(A, 0);
            let mut operator = Operator::on_span();
            open_bind(&world, &mut slot);
            let before = granted(&world);
            let top = world.ladders()[0][0];
            let own = own_scope(&world);
            assert!(Operator::put(&mut slot, own, Form::Hang(top), &[]));
            assert_eq!(rig.decisions(), [], "{phase:?}");
            slot.set_phase(phase);
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "{phase:?}");
            assert_eq!(last_pick(&rig).0, offered, "{phase:?}");
            if phase == Phase::Liveness {
                assert_eq!(last_pick(&rig), (1, 1), "the restore of row 0");
                assert_eq!(granted(&world), before);
                assert_eq!(operator.step(&mut slot), Ok(Did::Idle));
                assert_eq!(slot.counters().get(witness::SPANNED), None);
                assert_eq!(operator.spans, MOVES);
            }
            rig.engine.release();
        }
    }

    #[test]
    fn on_three_ladders_a_hang_of_row_0_offers_its_restore_and_a_span_past_the_restore_of_each_row()
    {
        let rig = rig_with(laddered(&[3, 2, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_span();
        open_bind(&world, &mut slot);
        let top = world.ladders()[0][0];
        let own = own_scope(&world);
        assert!(Operator::put(&mut slot, own, Form::Hang(top), &[]));
        let hung = granted(&world);
        let first = before_calls(&rig, A);
        for nth in 0..2 {
            rig.engine.grant(A, first + 2 * nth + 1, Grant::FailBefore);
        }
        let mut picks = Vec::new();
        for _ in 0..2 {
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted));
            picks.push(last_pick(&rig));
        }
        let offered: Vec<u64> = picks.iter().map(|(count, _)| *count).collect();
        assert_eq!(offered, [2, 1]);
        let mut ordinals: Vec<u64> = picks.iter().map(|(_, ordinal)| *ordinal).collect();
        ordinals.sort_unstable();
        assert_eq!(ordinals, [1, 6], "the restore of row 0 and the span");
        assert_eq!(
            operator.step(&mut slot),
            Ok(Did::Idle),
            "each move is tried"
        );
        assert_eq!(granted(&world), hung);
        assert_eq!(operator.spans, MOVES);
        rig.engine.release();
    }

    #[test]
    fn while_a_task_runs_and_no_bind_or_send_is_open_a_ladder_operator_hangs_by_its_late_count() {
        let rig = rig_with(laddered(&[3, 2]));
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let mut operator = Operator::on_span();
        operator.spans = 0;
        let (work, _) = planned(&rig, &mut slot);
        let idle = "no bind or send is open and no task runs";
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "{idle}");
        assert_eq!(claim(&mut slot, &work), Ok(Did::Acted));
        let before = granted(&world);
        for n in 0..MOVES {
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "hang {n}");
            let now = granted(&world);
            let differ = now.iter().zip(&before).filter(|(now, was)| now != was);
            assert_eq!(differ.count(), 1, "hang {n}: one row hangs");
            assert_eq!(operator.step(&mut slot), Ok(Did::Acted), "restore {n}");
            assert_eq!(granted(&world), before, "restore {n}");
        }
        assert_eq!(operator.step(&mut slot), Ok(Did::Idle), "past the bound");
        assert_eq!((operator.left, operator.late), (2 * MOVES, 0));
        let counts = slot.counters();
        let count = |name: &str| counts.get(name).copied().unwrap_or(0);
        let hangs = count(witness::HUNG[0]) + count(witness::HUNG[1]);
        assert_eq!(hangs, u64::from(MOVES));
        assert_eq!(count(witness::UNHUNG), u64::from(MOVES));
        rig.engine.release();
    }
}
