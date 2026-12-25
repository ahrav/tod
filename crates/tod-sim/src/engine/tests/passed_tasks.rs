use std::sync::Arc;

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, EffectKind, Event, EventId, EventKind,
    Operation, OperationId, OperationState, Position, ScopeId, Serves, Task, TaskId, TaskState,
    WorkerId,
};
use tod_kernel::{EndCause, PassKind, WorkerPass};

use super::{CASE, execute, passed, run_handle, scenario, script, source, to, witness};
use crate::engine::{Run, STORE_START, most_claims};
use crate::liveness::{PASS_CREDIT, PER_SEEK, PER_WAKE};
use crate::ports::hold;
use crate::report::{FailureId, Oracle, Report};
use crate::roles::Did;
use crate::scenarios::Scenario;
use crate::slot::{Phase, SlotContext};

const CLAIM: u32 = PER_SEEK + 4;
const START: u32 = PER_WAKE + 2;
const SENT: u32 = CLAIM + START + 1;
const LANDED: u32 = PER_SEEK + PER_WAKE;

fn delivery(nth: u128) -> DeliveryId {
    let key = DeliveryKey::new(&format!("p{nth}")).expect("a valid key");
    DeliveryId::new(source(0), key)
}

fn task(nth: u128) -> TaskId {
    TaskId::mint(STORE_START, nth).expect("an id")
}

struct Stage<'a> {
    ctx: &'a SlotContext,
    run: Arc<Run>,
    holder: WorkerId,
}

impl Stage<'_> {
    fn store(&self, nth: u128, state: OperationState, operations: usize) {
        let at = STORE_START;
        let scope = ScopeId::mint(at, 1).expect("an id");
        let home = CompartmentId::of(scope);
        let mut held = Task::new(task(nth), Serves::Goal, scope, home, at);
        (held.state, held.lease_holder) = (TaskState::Running, Some(self.holder));
        let id = EventId::mint(at, nth).expect("an id");
        let kind = EventKind::new("request").expect("a valid label");
        let hash = ContentHash::of(b"payload");
        let mut event = Event::new(id, delivery(nth), kind, hash, scope, home, at);
        event.task = Some(held.id);
        let mut puts = Transaction::new()
            .put(Record::Task(held), Expect::Absent)
            .put(Record::Event(event), Expect::Absent);
        for ordinal in 0..operations {
            let kind = EffectKind::new("send").expect("a valid label");
            let id = OperationId::derive(home, task(nth), Serves::Goal, &kind, &to(ordinal));
            let mut sent = Operation::new(id, task(nth), hash, to(ordinal), scope, home, at);
            sent.state = state;
            puts = puts.put(Record::Operation(sent), Expect::Absent);
        }
        self.ctx.store().commit(puts).expect("the commit applies");
    }

    fn calls(&self, count: u32) -> bool {
        (0..count).all(|_| self.ctx.store().now().is_ok())
    }

    fn pass(&self, did: PassKind, act: impl FnOnce() -> bool) -> bool {
        let mut answered = false;
        self.ctx.marked(None, &[], || {
            answered = act();
            WorkerPass {
                renewed: false,
                did,
            }
        });
        answered
    }

    fn read(&self) -> bool {
        let read = self.ctx.ports().intake.read(&source(0), Position::START, 1);
        read.is_ok()
    }

    fn raise(&self, nth: u128) -> bool {
        let key = tod_core::records::Key::Task(task(nth));
        let row = self.ctx.world().stored(&key).expect("the task");
        let Record::Task(mut held) = row.record().clone() else {
            panic!("a task under the task's key");
        };
        held.fencing_token = held.fencing_token.successor().expect("a later token");
        held.grants_since_step += 1;
        let put = Transaction::new().put(Record::Task(held), Expect::Version(row.version()));
        self.ctx.store().commit(put).is_ok()
    }

    fn claim(&self, nth: u128, ends: impl FnOnce() -> bool) -> bool {
        self.pass(PassKind::Claimed, || {
            self.read() && self.raise(nth) && self.calls(CLAIM - 2)
        }) && self.pass(PassKind::Started, || self.calls(START))
            && self.pass(PassKind::Ended(EndCause::PeerGone), || {
                self.calls(1) && ends()
            })
    }

    fn claims(&self, nth: u128, count: u32) {
        assert!((0..count).all(|_| self.claim(nth, || true)));
    }

    fn credit(&self) -> [u32; 2] {
        self.run.core().credit
    }

    fn guarded(&self) -> [Option<(TaskId, u32)>; 2] {
        self.run.core().guarded
    }
}

fn staged(
    tasks: u128,
    phases: &'static [Phase],
    act: impl Fn(&Stage<'_>) + Send + 'static,
) -> Report {
    let (hooks, handle) = run_handle();
    let mut entered = None;
    let role = script(move |ctx| {
        let phase = ctx.phase();
        if !phases.contains(&phase) || entered.replace(phase) == Some(phase) {
            return Ok(Did::Idle);
        }
        act(&Stage {
            ctx,
            run: hold(&handle, "run").upgrade().expect("a live run"),
            holder: WorkerId::mint(STORE_START, 98).expect("an id"),
        });
        Ok(Did::Acted)
    });
    let planned = (0..tasks).map(|nth| {
        let row = Row::new(delivery(nth), RowKind::Effect(to(0)));
        PlannedTask::new(vec![row], false)
    });
    let case = Scenario {
        expected: ExpectedWork::new(planned.collect()),
        ..scenario(vec![vec![role]], Vec::new())
    };
    execute(case, CASE, 0, Oracle::Off, hooks).0
}

const LIVENESS: &[Phase] = &[Phase::Liveness];

fn ends(report: &Report, bound: u32, planned: u32, guarded: Option<TaskId>, clipped: bool) {
    let failure = report.failure.as_ref().expect("the claims reach the bound");
    let detail = &failure.detail;
    assert_eq!(failure.id, FailureId::LivenessBound, "{detail}");
    let credit = bound - planned;
    let text = format!(
        "the liveness phase reached its bound of {bound} port calls, {planned} planned and {credit} for the passes of its workers, where"
    );
    assert!(detail.starts_with(&text), "{detail}");
    let stop = "; the credit outside the ceiling stopped at claim ";
    assert_eq!(detail.contains(stop), guarded.is_some(), "{detail}");
    if let Some(task) = guarded {
        let most = most_claims();
        let text = format!(
            "{stop}{} of the passed task {task:?}, where the restart rule grants a task that makes no step {most} claims inside one rest",
            most + 1
        );
        assert!(detail.contains(&text), "{detail}");
    }
    let stop = format!(
        "; the pass credit of the liveness phase stopped at its ceiling of {PASS_CREDIT} port calls"
    );
    assert_eq!(detail.contains(&stop), clipped, "{detail}");
}

#[test]
fn a_slot_that_claims_one_passed_task_without_end_ends_at_the_liveness_bound_by_the_guard() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, OperationState::Unknown, 1);
        let clock = stage.ctx.ports().clock;
        let ends = || {
            (0..4).for_each(|_| _ = clock.now());
            true
        };
        while stage.claim(0, ends) {}
    });
    ends(&report, 877, 56, Some(task(0)), false);
}

#[test]
fn claims_of_a_task_with_an_open_row_gain_the_landed_credit_alone() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, OperationState::Intended, 1);
        stage.claims(0, 4);
        assert_eq!(stage.credit(), [0, 4 * LANDED]);
        assert_eq!(stage.run.spent(), 1 + 4 * SENT);
        while stage.calls(1) {}
    });
    ends(&report, 224, 56, None, false);
}

#[test]
fn a_slot_whose_every_pass_is_credited_behind_two_claims_of_a_passed_task_ends_by_the_ceiling() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, OperationState::Unknown, 1);
        stage.claims(0, 2);
        while stage.pass(PassKind::Claimed, || stage.read()) {}
    });
    ends(&report, 1_354, 56, None, true);
}

#[test]
fn a_claim_of_a_passed_task_that_sends_a_call_more_than_its_credit_ends_at_the_liveness_bound() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, OperationState::Unknown, 1);
        while stage.claim(0, || true) && stage.calls(1) {}
    });
    ends(&report, 793, 56, Some(task(0)), false);
}

#[test]
fn the_restart_rule_s_constants_grant_a_task_that_makes_no_step_thirteen_claims_inside_one_rest() {
    assert_eq!(most_claims(), 13);
}

#[test]
fn as_many_claims_of_one_passed_task_as_the_restart_rule_grants_keep_every_credit() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, OperationState::Unknown, 1);
        stage.claims(0, most_claims());
        assert_eq!(stage.credit(), [0, most_claims() * SENT]);
        assert_eq!(stage.guarded(), [None; 2]);
    });
    passed(&report);
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), None);
}

#[test]
fn one_claim_more_than_the_restart_rule_grants_keeps_its_landed_credit_and_meets_the_guard() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, OperationState::Unknown, 1);
        stage.claims(0, most_claims() + 1);
        assert_eq!(stage.credit(), [0, most_claims() * SENT + LANDED]);
        while stage.calls(1) {}
    });
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&1));
    ends(&report, 735, 56, Some(task(0)), false);
}

#[test]
fn each_passed_task_has_a_count_of_claims_of_its_own() {
    let report = staged(2, LIVENESS, |stage| {
        let most = most_claims();
        (0..2).for_each(|nth| stage.store(nth, OperationState::Unknown, 1));
        for _ in 0..most {
            (0..2).for_each(|nth| stage.claims(nth, 1));
        }
        assert_eq!(stage.credit(), [0, 2 * most * SENT]);
        assert!(stage.credit()[1] > PASS_CREDIT);
        assert_eq!(stage.guarded(), [None; 2]);
        stage.claims(1, 1);
        assert_eq!(stage.credit(), [0, 2 * most * SENT + LANDED]);
        assert_eq!(stage.guarded(), [None, Some((task(1), most + 1))]);
        assert_eq!(stage.run.core().passed_claims[1][&task(0)], most);
        while stage.calls(1) {}
    });
    ends(&report, 1_428, 112, Some(task(1)), false);
}

#[test]
fn each_phase_has_a_count_of_claims_of_its_own() {
    let report = staged(1, &[Phase::Fault, Phase::Liveness], |stage| {
        let most = most_claims();
        let fault = most * SENT + LANDED;
        let guarded = [Some((task(0), most + 1)), None];
        if stage.ctx.phase() == Phase::Fault {
            stage.store(0, OperationState::Unknown, 1);
            stage.claims(0, most + 1);
            assert_eq!(stage.credit(), [fault, 0]);
            assert_eq!(stage.guarded(), guarded);
        } else {
            stage.claims(0, most);
            assert_eq!(stage.credit(), [fault, most * SENT]);
            assert_eq!(stage.guarded(), guarded);
            while stage.calls(1) {}
        }
    });
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&1));
    ends(&report, 693, 56, None, false);
}

#[test]
fn a_claim_gains_two_calls_an_unknown_operation_and_the_landed_credit_alone_under_a_slot_s_id() {
    for (operations, own, credit) in [(1, false, 49), (2, false, 51), (1, true, 42)] {
        let report = staged(1, LIVENESS, move |stage| {
            let holder = if own {
                stage.ctx.worker()
            } else {
                stage.holder
            };
            let stage = Stage {
                holder,
                run: Arc::clone(&stage.run),
                ..*stage
            };
            stage.store(0, OperationState::Unknown, operations);
            stage.claims(0, 1);
            assert_eq!(stage.credit(), [0, credit], "{operations} {own}");
        });
        passed(&report);
    }
}
