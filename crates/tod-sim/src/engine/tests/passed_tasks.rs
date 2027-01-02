use std::sync::Arc;

use tod_core::ports::record_store::{Expect, PageLimit, Record, Transaction};
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId,
    EventKind, EventStatus, Operation, OperationId, OperationState, Position, ScopeId, Serves,
    Task, TaskId, TaskState, WorkerId,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, RESTART_BOUND, Step, StepEnd, rest_ms};
use tod_kernel::{EndCause, Kernel, PassKind, WorkerPass};

use super::{
    CASE, Hooks, execute, one_arrival, passed, run_handle, scenario, script, source, to, witness,
};
use crate::engine::{Run, STORE_START, after, most_claims};
use crate::liveness::{PASS_CREDIT, PER_END, PER_GRANT, PER_SEEK, PER_UNKNOWN, PER_WAKE};
use crate::plan_tasks::{self, PlanTask, RowPlan, TaskPlan};
use crate::ports::{Engine, Grant, Method, PassMark, SlotId, hold};
use crate::report::{FailureId, Oracle, Report};
use crate::roles::worker::{Stepper, witness as worker};
use crate::roles::{Did, Role};
use crate::scenarios::Scenario;
use crate::scenarios::waits::{I6_CRASH_SHAPE, I6_WORKER};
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

fn own(nth: u128, ordinal: usize) -> DestinationId {
    to((usize::try_from(nth).expect("a small ordinal") + ordinal) % 2)
}

struct Stage<'a> {
    ctx: &'a SlotContext,
    run: Arc<Run>,
    holder: WorkerId,
}

impl Stage<'_> {
    fn store(&self, nth: u128, states: &[OperationState]) {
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
        for (ordinal, &state) in states.iter().enumerate() {
            let kind = EffectKind::new("send").expect("a valid label");
            let to = own(nth, ordinal);
            let id = OperationId::derive(home, task(nth), Serves::Goal, &kind, &to);
            let mut sent = Operation::new(id, task(nth), hash, to, scope, home, at);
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
        self.raise_as(nth, TaskState::Running)
    }

    fn row(&self, nth: u128) -> (Task, u64) {
        let key = tod_core::records::Key::Task(task(nth));
        let row = self.ctx.world().stored(&key).expect("the task");
        let Record::Task(held) = row.record().clone() else {
            panic!("a task under the task's key");
        };
        (held, row.version())
    }

    fn raise_as(&self, nth: u128, state: TaskState) -> bool {
        let (mut held, version) = self.row(nth);
        held.state = state;
        held.fencing_token = held.fencing_token.successor().expect("a later token");
        held.grants_since_step += 1;
        let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
        self.ctx.store().commit(put).is_ok()
    }

    fn renew(&self, nth: u128) -> bool {
        let (mut held, version) = self.row(nth);
        held.lease_expires_at = Some(after(STORE_START, LEASE_TERM_MS));
        let put = Transaction::new().put(Record::Task(held), Expect::Version(version));
        self.ctx.store().commit(put).is_ok()
    }

    fn handle(&self, nth: u128) {
        let event = self.ctx.world().unique_event(&delivery(nth));
        let mut event = event.expect("the task's event");
        event.status = EventStatus::Handled;
        let record = Record::Event(event);
        let row = self.ctx.world().stored(&record.key());
        let version = row.expect("the event").version();
        let put = Transaction::new().put(record, Expect::Version(version));
        self.ctx.store().commit(put).expect("the commit applies");
    }

    fn lose(&self, nth: u128) {
        self.leave_sent(nth, OperationState::Unknown);
    }

    fn reopen(&self, nth: u128) {
        self.leave_sent(nth, OperationState::Intended);
    }

    fn leave_sent(&self, nth: u128, state: OperationState) {
        let mut sent = self.ctx.world().task_operations(task(nth)).remove(0);
        sent.state = state;
        let record = Record::Operation(sent);
        let row = self.ctx.world().stored(&record.key());
        let version = row.expect("the operation").version();
        let put = Transaction::new().put(record, Expect::Version(version));
        self.ctx.store().commit(put).expect("the commit applies");
    }

    fn grant(&self, nth: u128) -> bool {
        self.pass(PassKind::Claimed, || {
            self.read() && self.raise(nth) && self.calls(CLAIM - 2)
        })
    }

    fn start(&self) -> bool {
        self.pass(PassKind::Started, || self.calls(START))
    }

    fn end(&self) -> bool {
        self.pass(PassKind::Ended(EndCause::PeerGone), || self.calls(1))
    }

    fn claim(&self, nth: u128, ends: impl FnOnce() -> bool) -> bool {
        self.grant(nth)
            && self.start()
            && self.pass(PassKind::Ended(EndCause::PeerGone), || {
                self.calls(1) && ends()
            })
    }

    fn late_at_its_start(&self, nth: u128) {
        assert!(self.grant(nth));
        self.lose(nth);
        assert!(self.start() && self.end());
    }

    fn late_at_its_end(&self, nth: u128) {
        assert!(self.grant(nth) && self.start());
        self.lose(nth);
        assert!(self.end());
    }

    fn claims(&self, nth: u128, count: u32) {
        assert!((0..count).all(|_| self.claim(nth, || true)));
    }

    fn credit(&self) -> [u32; 2] {
        self.run.core().credit
    }

    fn sums(&self) -> [u32; 2] {
        self.sums_of(1)
    }

    fn sums_of(&self, phase: usize) -> [u32; 2] {
        let core = self.run.core();
        [core.landed_credit[phase], core.passed_credit[phase]]
    }

    fn counted(&self, nth: u128) -> Option<u32> {
        self.counts_of(nth)[1]
    }

    fn counts_of(&self, nth: u128) -> [Option<u32>; 2] {
        let core = self.run.core();
        let counts = core.passed_claims.each_ref();
        counts.map(|claims| claims.get(&task(nth)).copied())
    }

    fn guarded(&self) -> [Option<TaskId>; 2] {
        self.run.core().guarded
    }

    fn over(&self) -> Option<u64> {
        let core = self.run.core();
        core.report.witnesses.get(witness::GUARD_OVER).copied()
    }

    fn under_the_slot_s_id(&self) -> Self {
        Stage {
            holder: self.ctx.worker(),
            run: Arc::clone(&self.run),
            ..*self
        }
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
        let row = Row::new(delivery(nth), RowKind::Effect(own(nth, 0)));
        PlannedTask::new(vec![row], false)
    });
    let case = Scenario {
        expected: ExpectedWork::new(planned.collect()),
        ..scenario(vec![vec![role]], Vec::new())
    };
    execute(case, CASE, 0, Oracle::Off, hooks).0
}

const LIVENESS: &[Phase] = &[Phase::Liveness];
const LOST: &[OperationState] = &[OperationState::Unknown];
const UNSENT: &[OperationState] = &[OperationState::Intended];

fn stop(phase: &str, task: TaskId) -> String {
    let most = most_claims();
    let next = if phase == "liveness" {
        "; the round in progress"
    } else {
        ""
    };
    format!(
        "; the credit outside the ceiling of the {phase} phase stopped at claim {} of the passed task {task:?}, where the restart rule grants a task that makes no step {most} claims inside one rest{next}",
        most + 1
    )
}

fn stop_a_place_later(phase: &str, task: TaskId) -> String {
    format!(
        "; the credit outside the ceiling of the {phase} phase stopped at claim 15 of the passed task {task:?}, where the restart rule grants a task that makes no step 13 claims inside one rest and the guard admits one more where the task's first counted claim of the phase was counted behind its claiming pass"
    )
}

fn ends(report: &Report, bound: u32, planned: u32, guarded: Option<TaskId>, clipped: bool) {
    let failure = report.failure.as_ref().expect("the claims reach the bound");
    let detail = &failure.detail;
    assert_eq!(failure.id, FailureId::LivenessBound, "{detail}");
    let credit = bound - planned;
    let text = format!(
        "the liveness phase reached its bound of {bound} port calls, {planned} planned and {credit} for the passes of its workers, where"
    );
    assert!(detail.starts_with(&text), "{detail}");
    let guard = "; the credit outside the ceiling ";
    let guards = usize::from(guarded.is_some());
    assert_eq!(detail.matches(guard).count(), guards, "{detail}");
    if let Some(task) = guarded {
        assert!(detail.contains(&stop("liveness", task)), "{detail}");
    }
    let stop = format!(
        "; the pass credit of the liveness phase stopped at its ceiling of {PASS_CREDIT} port calls"
    );
    assert_eq!(detail.contains(&stop), clipped, "{detail}");
}

#[test]
fn a_slot_that_claims_one_passed_task_without_end_ends_at_the_liveness_bound_by_the_guard() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        let clock = stage.ctx.ports().clock;
        let ends = || {
            (0..4).for_each(|_| _ = clock.now());
            true
        };
        while stage.claim(0, ends) {}
    });
    ends(&report, 911, 56, Some(task(0)), false);
}

#[test]
fn claims_of_a_task_with_an_open_row_gain_the_landed_credit_alone() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, UNSENT);
        stage.claims(0, 4);
        assert_eq!(stage.credit(), [0, 4 * LANDED]);
        assert_eq!(stage.counted(0), None);
        assert_eq!(stage.run.spent(), 1 + 4 * SENT);
        while stage.calls(1) {}
    });
    ends(&report, 232, 56, None, false);
}

#[test]
fn a_slot_whose_every_pass_is_credited_behind_two_claims_of_a_passed_task_ends_by_the_ceiling() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        stage.claims(0, 2);
        let read = |_: &u32| stage.pass(PassKind::Claimed, || stage.read());
        let reads = (0..2 * PASS_CREDIT).take_while(read).count();
        assert!(reads < 2_400, "the reads end");
    });
    ends(&report, 1_358, 56, None, true);
}

#[test]
fn a_claim_of_a_passed_task_that_sends_a_call_more_than_its_credit_ends_at_the_liveness_bound() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        while stage.claim(0, || true) && stage.calls(1) {}
    });
    ends(&report, 823, 56, Some(task(0)), false);
}

#[test]
fn the_restart_rule_s_constants_grant_a_task_that_makes_no_step_thirteen_claims_inside_one_rest() {
    assert_eq!(most_claims(), 13);
}

#[test]
fn as_many_claims_of_one_passed_task_as_the_restart_rule_grants_keep_every_credit() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        stage.claims(0, most_claims());
        assert_eq!(stage.credit(), [0, most_claims() * SENT]);
        assert_eq!(stage.guarded(), [None; 2]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 1 + most_claims() * SENT);
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), None);
}

#[test]
fn one_claim_more_than_the_restart_rule_grants_keeps_its_landed_credit_and_meets_the_guard() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        stage.claims(0, most_claims() + 1);
        assert_eq!(stage.credit(), [0, most_claims() * SENT + LANDED]);
        while stage.calls(1) {}
    });
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&1));
    ends(&report, 763, 56, Some(task(0)), false);
}

#[test]
fn each_passed_task_has_a_count_of_claims_of_its_own() {
    let report = staged(2, LIVENESS, |stage| {
        let most = most_claims();
        (0..2).for_each(|nth| stage.store(nth, LOST));
        for _ in 0..most {
            (0..2).for_each(|nth| stage.claims(nth, 1));
        }
        assert_eq!(stage.credit(), [0, 2 * most * SENT]);
        assert!(stage.credit()[1] > PASS_CREDIT);
        assert_eq!(stage.guarded(), [None; 2]);
        stage.claims(1, 1);
        assert_eq!(stage.credit(), [0, 2 * most * SENT + LANDED]);
        assert_eq!(stage.guarded(), [None, Some(task(1))]);
        assert_eq!(
            [0, 1].map(|nth| stage.counted(nth)),
            [Some(most), Some(most + 1)]
        );
        while stage.calls(1) {}
    });
    ends(&report, 1_482, 112, Some(task(1)), false);
}

#[test]
fn the_guard_keeps_the_task_of_the_first_claim_past_the_count() {
    let report = staged(2, LIVENESS, |stage| {
        let over = most_claims() + 1;
        (0..2).for_each(|nth| stage.store(nth, LOST));
        (0..2).for_each(|nth| stage.claims(nth, over));
        assert_eq!(stage.guarded(), [None, Some(task(0))]);
        assert_eq!([0, 1].map(|nth| stage.counted(nth)), [Some(over); 2]);
    });
    passed(&report);
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&2));
}

#[test]
fn each_phase_has_a_count_of_claims_of_its_own() {
    let report = staged(1, &[Phase::Fault, Phase::Liveness], |stage| {
        let most = most_claims();
        let fault = most * SENT + LANDED;
        let guarded = [Some(task(0)), None];
        if stage.ctx.phase() == Phase::Fault {
            stage.store(0, LOST);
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
    ends(&report, 719, 56, None, false);
}

#[test]
fn a_claim_gains_two_calls_an_unknown_operation_and_the_landed_credit_alone_under_a_slot_s_id() {
    let two: &[OperationState] = &[OperationState::Unknown; 2];
    let beside: &[OperationState] = &[OperationState::Unknown, OperationState::Confirmed];
    for (states, own, credit) in [
        (LOST, false, 51),
        (two, false, 53),
        (beside, false, 51),
        (LOST, true, 44),
    ] {
        let report = staged(1, LIVENESS, move |stage| {
            let own = own.then(|| stage.under_the_slot_s_id());
            let stage = own.as_ref().unwrap_or(stage);
            stage.store(0, states);
            stage.claims(0, 1);
            assert_eq!(stage.credit(), [0, credit], "{states:?}");
        });
        passed(&report);
        assert_eq!(report.liveness_calls, 1 + SENT, "{states:?} {own}");
    }
}

#[test]
fn a_second_start_of_one_claim_keeps_its_landed_credit_inside_the_ceiling() {
    for (calls, bound, clipped) in [(START, 470, false), (PER_WAKE, 1_306, true)] {
        let report = staged(1, LIVENESS, move |stage| {
            stage.store(0, LOST);
            assert!(stage.grant(0) && stage.start());
            assert_eq!(stage.sums(), [0, CLAIM + START]);
            let again = |nth: &u32| {
                assert_eq!(stage.sums()[1], CLAIM + START, "{calls}: start {nth}");
                stage.pass(PassKind::Started, || stage.calls(calls))
            };
            let starts = (1..=100).take_while(again).count();
            assert!(starts < 100, "{calls}: the starts end");
        });
        ends(&report, bound, 56, None, clipped);
    }
}

#[test]
fn a_hire_alone_drops_the_claim_that_a_quiet_pass_keeps() {
    for (hires, sums) in [
        (false, [0, CLAIM + START + PER_END]),
        (true, [PER_WAKE, CLAIM]),
    ] {
        let report = staged(1, LIVENESS, move |stage| {
            stage.store(0, LOST);
            assert!(stage.grant(0));
            assert_eq!(stage.sums(), [0, CLAIM]);
            if hires {
                let page = PageLimit::new(1).expect("a page of one row");
                stage.ctx.scans(&source(0), page);
            } else {
                assert!(stage.pass(PassKind::Quiet, || true));
            }
            assert!(stage.start() && stage.end());
            assert_eq!(stage.sums(), sums, "hires: {hires}");
            assert_eq!(stage.counted(0), Some(1), "hires: {hires}");
        });
        passed(&report);
        assert_eq!(report.liveness_calls, 1 + SENT, "hires: {hires}");
    }
}

#[test]
fn an_overlapping_pass_does_not_count_another_slots_grant() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        let outer = SlotId(1);
        stage.run.pass(
            outer,
            PassMark::Start {
                lease: None,
                kept: &[],
            },
        );
        assert!(stage.grant(0));
        stage.run.pass(
            outer,
            PassMark::End {
                started: false,
                ended: false,
                renewed: false,
                slack: true,
            },
        );
        assert_eq!(stage.counted(0), Some(1));
        assert_eq!(stage.sums(), [0, CLAIM]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 1 + CLAIM);
}

#[test]
fn a_claim_of_the_fault_phase_keeps_its_verdict_and_its_place_there_in_the_liveness_phase() {
    for (earlier, landed, outside) in [(0, 0, START + PER_END), (most_claims(), PER_WAKE, 0)] {
        let report = staged(1, &[Phase::Fault, Phase::Liveness], move |stage| {
            let refused = earlier == most_claims();
            let counts = [Some(earlier + 1), None];
            if stage.ctx.phase() == Phase::Fault {
                stage.store(0, LOST);
                stage.claims(0, earlier);
                assert!(stage.grant(0));
                assert_eq!(stage.counts_of(0), counts, "the grant");
                let kept = if refused { PER_SEEK } else { 0 };
                let moved = earlier * SENT + CLAIM - kept - u32::from(refused) * PER_GRANT;
                assert_eq!(stage.sums_of(0), [kept, moved], "the fault phase");
            } else {
                assert!(stage.start() && stage.end());
                assert_eq!(stage.sums(), [landed, outside], "the liveness phase");
                assert_eq!(stage.counts_of(0), counts, "behind the end");
                stage.claims(0, most_claims());
                assert_eq!(stage.guarded()[1], None);
                stage.claims(0, 1);
                assert_eq!(stage.guarded()[1], Some(task(0)));
                let outside = outside + most_claims() * SENT;
                assert_eq!(stage.sums(), [landed + LANDED, outside]);
            }
        });
        passed(&report);
        let over = 1 + u64::from(earlier == most_claims());
        assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&over));
    }
}

#[test]
fn a_later_commit_of_the_claiming_pass_leaves_the_claim_with_it() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        assert!(stage.pass(PassKind::Claimed, || stage.raise(0) && stage.renew(0)));
        assert_eq!((stage.sums(), stage.counted(0)), ([0, PER_GRANT], Some(1)));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 3);
}

#[test]
fn a_claim_behind_a_read_that_earned_no_credit_moves_no_landed_credit() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        assert!(stage.pass(PassKind::Quiet, || true));
        assert!(stage.pass(PassKind::Claimed, || {
            assert!(stage.read());
            assert_eq!(stage.sums(), [0, 0], "a rested slot's read");
            stage.raise(0)
        }));
        assert_eq!((stage.sums(), stage.counted(0)), ([0, PER_GRANT], Some(1)));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 3);
}

#[test]
fn a_start_ahead_of_the_loss_leaves_the_next_start_of_its_claim_to_move_outside() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, UNSENT);
        assert!(stage.grant(0) && stage.start());
        assert_eq!(stage.sums(), [LANDED, 0]);
        stage.lose(0);
        assert!(stage.start());
        assert_eq!(stage.sums(), [LANDED, START]);
        assert!(stage.start());
        assert_eq!(stage.sums(), [LANDED + PER_WAKE, START]);
        assert_eq!(stage.counted(0), Some(1));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + CLAIM + 3 * START);
}

#[test]
fn a_claim_of_a_task_whose_rows_are_all_closed_gains_the_landed_credit_alone() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, &[OperationState::Confirmed]);
        stage.handle(0);
        stage.claims(0, 1);
        assert_eq!((stage.sums(), stage.counted(0)), ([LANDED, 0], None));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + SENT);
}

#[test]
fn a_claim_with_no_intake_read_moves_no_landed_credit() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        assert!(stage.pass(PassKind::Claimed, || stage.raise(0)));
        assert_eq!(stage.sums(), [0, PER_GRANT]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2);
}

#[test]
fn a_run_behind_an_ended_one_gains_nothing_from_its_claim() {
    let report = staged(2, LIVENESS, |stage| {
        stage.store(0, LOST);
        let own = stage.under_the_slot_s_id();
        own.store(1, LOST);
        stage.claims(0, 1);
        own.claims(1, 1);
        assert_eq!(stage.sums(), [LANDED, SENT]);
        assert_eq!([0, 1].map(|nth| stage.counted(nth)), [Some(1), None]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + 2 * SENT);
}

#[test]
fn a_worker_s_next_claim_takes_the_place_of_a_claim_that_did_not_end() {
    let report = staged(2, LIVENESS, |stage| {
        stage.store(0, UNSENT);
        stage.store(1, LOST);
        assert!(stage.grant(0) && stage.grant(1));
        assert!(stage.start() && stage.end());
        assert_eq!(stage.sums(), [PER_SEEK, SENT]);
        assert_eq!([0, 1].map(|nth| stage.counted(nth)), [None, Some(1)]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + CLAIM + SENT);
}

#[test]
fn a_claim_of_an_open_task_takes_its_place_in_the_count_at_the_first_mark_that_reads_it_passed() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, UNSENT);
        assert!(stage.grant(0) && stage.start());
        assert_eq!((stage.sums(), stage.counted(0)), ([LANDED, 0], None));
        stage.lose(0);
        assert!(stage.end());
        assert_eq!(
            (stage.sums(), stage.counted(0)),
            ([LANDED, PER_END], Some(1))
        );
        stage.claims(0, most_claims());
        assert_eq!(stage.guarded(), [None; 2]);
        stage.claims(0, 1);
        assert_eq!(stage.guarded(), [None, Some(task(0))]);
        let outside = PER_END + most_claims() * SENT;
        assert_eq!(stage.sums(), [2 * LANDED, outside]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + (most_claims() + 2) * SENT);
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&1));
}

#[test]
fn a_first_claim_counted_behind_its_claiming_pass_has_a_place_more_in_that_phase_alone() {
    let report = staged(3, &[Phase::Fault, Phase::Liveness], |stage| {
        let most = most_claims();
        if stage.ctx.phase() == Phase::Fault {
            (0..3).for_each(|nth| stage.store(nth, UNSENT));
            stage.late_at_its_end(0);
            stage.late_at_its_start(2);
            [0, 2].into_iter().for_each(|nth| stage.claims(nth, most));
            assert_eq!(stage.guarded(), [None; 2]);
            assert_eq!(
                [0, 2].map(|nth| stage.counts_of(nth)[0]),
                [Some(most + 1); 2]
            );
        } else {
            stage.late_at_its_end(1);
            stage.claims(1, most);
            assert_eq!(stage.guarded(), [None; 2]);
            stage.claims(1, 1);
            assert_eq!(stage.guarded(), [None, Some(task(1))]);
            stage.reopen(2);
            stage.late_at_its_start(2);
            stage.claims(2, most);
            stage.claims(0, 1);
            stage.reopen(0);
            stage.late_at_its_end(0);
            stage.claims(0, most - 2);
            assert_eq!(stage.over(), Some(1));
            stage.claims(0, 1);
            assert_eq!([0, 2].map(|nth| stage.counted(nth)), [Some(most + 1); 2]);
            while stage.calls(1) {}
        }
    });
    let failure = report.failure.as_ref().expect("the calls reach the bound");
    let detail = &failure.detail;
    assert_eq!(failure.id, FailureId::LivenessBound, "{detail}");
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&2));
    let text = stop_a_place_later("liveness", task(1)) + ";";
    assert!(detail.contains(&text), "{detail}");
}

#[test]
fn a_claim_that_an_ending_pass_makes_brings_no_place_and_one_counted_at_an_end_with_no_start_does()
{
    let report = staged(2, LIVENESS, |stage| {
        let most = most_claims();
        stage.store(0, LOST);
        stage.store(1, UNSENT);
        let ended = PassKind::Ended(EndCause::NotStarted);
        assert!(stage.pass(ended, || stage.read() && stage.raise(0)));
        assert_eq!(stage.counted(0), Some(1));
        stage.claims(0, most - 1);
        assert_eq!(stage.over(), None);
        stage.claims(0, 1);
        assert_eq!(stage.over(), Some(1));
        assert!(stage.grant(1));
        stage.lose(1);
        assert_eq!(stage.counted(1), None);
        assert!(stage.end());
        assert_eq!(stage.counted(1), Some(1));
        stage.reopen(1);
        stage.late_at_its_end(1);
        stage.claims(1, most - 1);
        assert_eq!((stage.counted(1), stage.over()), (Some(most + 1), Some(1)));
        stage.claims(1, 1);
        assert_eq!(stage.over(), Some(2));
    });
    passed(&report);
}

#[test]
fn a_place_of_the_fault_phase_ends_at_its_fourteenth_claim_and_the_run_s_cap_names_the_next() {
    let report = staged(1, &[Phase::Fault], |stage| {
        stage.store(0, UNSENT);
        stage.late_at_its_start(0);
        stage.claims(0, most_claims() - 1);
        let before = stage.sums_of(0);
        stage.claims(0, 1);
        assert_eq!(stage.sums_of(0), [before[0], before[1] + SENT]);
        assert_eq!(stage.guarded(), [None; 2]);
        let [_, outside] = stage.sums_of(0);
        stage.claims(0, 1);
        assert_eq!(stage.guarded(), [Some(task(0)), None]);
        assert_eq!(stage.sums_of(0)[1], outside);
        while stage.calls(1) {}
    });
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&1));
    let failure = report.failure.as_ref().expect("the calls reach the cap");
    let detail = &failure.detail;
    assert!(detail.starts_with("the run reached its cap"), "{detail}");
    let text = stop_a_place_later("fault", task(0));
    assert!(detail.ends_with(&text), "{detail}");
}

#[test]
fn the_text_of_the_run_s_cap_names_a_place_more_in_the_phase_that_counted_the_first_claim() {
    let report = staged(2, &[Phase::Fault, Phase::Liveness], |stage| {
        let most = most_claims();
        if stage.ctx.phase() == Phase::Fault {
            stage.store(0, UNSENT);
            stage.store(1, LOST);
            stage.late_at_its_end(0);
            stage.claims(1, most + 1);
            assert_eq!(stage.guarded(), [Some(task(1)), None]);
            stage.reopen(1);
            assert!(stage.grant(1));
            assert!(stage.calls(1_900 - stage.run.spent()));
        } else {
            assert!(stage.start());
            stage.lose(1);
            assert!(stage.end());
            stage.claims(1, most);
            assert_eq!(stage.guarded(), [Some(task(1)), None]);
            stage.claims(1, 1);
            while stage.calls(1) {}
        }
    });
    let failure = report.failure.as_ref().expect("the calls reach the cap");
    let detail = &failure.detail;
    assert!(detail.starts_with("the run reached its cap"), "{detail}");
    let text = stop("fault", task(1)) + &stop_a_place_later("liveness", task(1));
    assert!(detail.contains(&text), "{detail}");
}

#[test]
fn a_task_opened_again_in_the_phase_of_its_late_first_claim_keeps_its_place_there() {
    let report = staged(1, LIVENESS, |stage| {
        let most = most_claims();
        stage.store(0, UNSENT);
        stage.late_at_its_end(0);
        stage.reopen(0);
        stage.late_at_its_end(0);
        stage.claims(0, most - 1);
        assert_eq!(stage.guarded(), [None; 2]);
        assert_eq!(stage.counted(0), Some(most + 1));
        stage.claims(0, 1);
        assert_eq!(stage.guarded(), [None, Some(task(0))]);
    });
    passed(&report);
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&1));
}

#[test]
fn the_text_of_the_run_s_cap_names_a_place_more_of_the_fault_phase_behind_the_liveness_start() {
    let report = staged(1, &[Phase::Fault, Phase::Liveness], |stage| {
        if stage.ctx.phase() == Phase::Fault {
            stage.store(0, UNSENT);
            stage.late_at_its_end(0);
            stage.claims(0, most_claims() + 1);
            assert_eq!(stage.guarded(), [Some(task(0)), None]);
            assert!(stage.calls(1_940 - stage.run.spent()));
        } else {
            while stage.calls(1) {}
        }
    });
    let failure = report.failure.as_ref().expect("the calls reach the cap");
    let detail = &failure.detail;
    assert!(detail.starts_with("the run reached its cap"), "{detail}");
    let text = stop_a_place_later("fault", task(0)) + ";";
    assert!(detail.contains(&text), "{detail}");
}

#[test]
fn a_place_of_one_run_gives_the_same_task_of_the_next_run_none() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, UNSENT);
        stage.late_at_its_end(0);
        assert_eq!(stage.counted(0), Some(1));
    });
    passed(&report);
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        stage.claims(0, most_claims());
        assert_eq!(stage.guarded(), [None; 2]);
        stage.claims(0, 1);
        assert_eq!(stage.guarded(), [None, Some(task(0))]);
    });
    passed(&report);
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), Some(&1));
}

#[test]
fn a_start_behind_the_claim_of_an_open_task_is_credited_outside_where_the_task_is_passed() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, UNSENT);
        assert!(stage.grant(0));
        stage.lose(0);
        assert!(stage.start());
        assert_eq!(stage.sums(), [PER_SEEK, PER_WAKE + PER_UNKNOWN]);
        assert_eq!(stage.counted(0), Some(1));
        assert!(stage.end());
        assert_eq!(stage.sums(), [PER_SEEK, START + PER_END]);
        assert_eq!(stage.counted(0), Some(1));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + SENT);
}

#[test]
fn an_end_mark_that_holds_both_flags_credits_a_passed_task_s_start_and_drops_its_claim() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        assert!(stage.grant(0));
        let (run, slot, lease) = (&stage.run, SlotId(0), None);
        run.pass(slot, PassMark::Start { lease, kept: &[] });
        let (started, slack, renewed, ended) = (true, false, false, true);
        run.pass(
            slot,
            PassMark::End {
                started,
                slack,
                renewed,
                ended,
            },
        );
        assert_eq!(stage.sums(), [0, CLAIM + START]);
        assert!(stage.end());
        assert_eq!(stage.sums(), [0, CLAIM + START]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 1 + CLAIM + 1);
}

#[test]
fn a_token_raised_on_a_task_that_does_not_run_is_no_claim() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        assert!(stage.pass(PassKind::Claimed, || {
            stage.read() && stage.raise_as(0, TaskState::Cancelled)
        }));
        assert_eq!((stage.sums(), stage.counted(0)), ([PER_SEEK, 0], None));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 3);
}

#[test]
fn a_commit_that_leaves_a_running_task_s_token_is_no_claim() {
    let report = staged(1, LIVENESS, |stage| {
        stage.store(0, LOST);
        assert!(stage.pass(PassKind::Claimed, || stage.read() && stage.renew(0)));
        assert_eq!((stage.sums(), stage.counted(0)), ([PER_SEEK, 0], None));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 3);
}

#[test]
fn a_commit_of_two_tasks_behind_a_refused_put_of_one_is_no_claim() {
    let report = staged(2, LIVENESS, |stage| {
        (0..2).for_each(|nth| stage.store(nth, LOST));
        assert!(stage.pass(PassKind::Claimed, || {
            let ((mut first, version), (second, beside)) = (stage.row(0), stage.row(1));
            let stale = Expect::Version(version + 1);
            let stale = Transaction::new().put(Record::Task(first.clone()), stale);
            let refused = stage.ctx.store().commit(stale).is_err();
            first.fencing_token = first.fencing_token.successor().expect("a later token");
            first.grants_since_step += 1;
            let both = Transaction::new()
                .put(Record::Task(first), Expect::Version(version))
                .put(Record::Task(second), Expect::Version(beside));
            refused && stage.read() && stage.ctx.store().commit(both).is_ok()
        }));
        assert_eq!((stage.sums(), stage.counted(0)), ([PER_SEEK, 0], None));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 5);
}

#[test]
fn a_claim_of_a_task_that_no_planned_row_names_gains_the_landed_credit_alone() {
    let report = staged(1, LIVENESS, |stage| {
        (0..2).for_each(|nth| stage.store(nth, LOST));
        stage.claims(1, 1);
        assert_eq!((stage.sums(), stage.counted(1)), ([LANDED, 0], None));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + SENT);
}

#[test]
fn a_passed_task_behind_an_open_one_in_the_plan_is_credited_by_its_own_rows() {
    let report = staged(2, LIVENESS, |stage| {
        stage.store(0, UNSENT);
        stage.store(1, LOST);
        stage.claims(1, 1);
        assert_eq!(stage.sums(), [0, SENT]);
        stage.claims(0, 1);
        assert_eq!(stage.sums(), [LANDED, SENT]);
        assert_eq!([0, 1].map(|nth| stage.counted(nth)), [None, Some(1)]);
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 2 + 2 * SENT);
}

#[test]
fn a_credit_that_returns_the_landed_sum_to_the_ceiling_leaves_no_clause_in_the_bound_s_text() {
    for starts in [false, true] {
        let report = staged(1, LIVENESS, move |stage| {
            stage.store(0, LOST);
            let fill = || stage.run.core().credited(PASS_CREDIT);
            if starts {
                assert!(stage.grant(0));
                fill();
                assert!(stage.start());
            } else {
                fill();
                assert!(stage.grant(0));
            }
            assert_eq!(stage.sums()[0], PASS_CREDIT);
            while stage.calls(1) {}
        });
        let outside = CLAIM + if starts { START } else { 0 };
        ends(&report, 56 + PASS_CREDIT + outside, 56, None, false);
    }
}

#[test]
fn the_text_of_the_run_s_cap_names_the_guard_of_each_phase() {
    for last in 0..2 {
        let report = staged(2, &[Phase::Fault, Phase::Liveness], move |stage| {
            if stage.ctx.phase() == Phase::Fault {
                (0..2).for_each(|nth| stage.store(nth, LOST));
                stage.claims(0, most_claims() + 1);
                assert!(stage.calls(1_830 - stage.run.spent()));
            } else {
                stage.claims(last, most_claims() + 1);
                while stage.calls(1) {}
            }
        });
        let detail = &report
            .failure
            .as_ref()
            .expect("the calls reach the cap")
            .detail;
        let text = "the run reached its cap of 2614 port calls across both phases";
        let guards = [("fault", 0), ("liveness", last)].map(|(phase, nth)| stop(phase, task(nth)));
        assert!(
            detail.starts_with(&format!("{text}{}", guards.concat())),
            "{detail}"
        );
    }
}

#[test]
fn a_credit_moved_outside_saturates_and_one_that_no_pass_earned_fails_the_run() {
    let report = staged(1, LIVENESS, |stage| {
        let mut core = stage.run.core();
        core.credited(PER_SEEK);
        core.credited_outside(PER_SEEK, u32::MAX);
        assert_eq!((core.landed_credit[1], core.credit[1]), (0, u32::MAX));
        drop(core);
        assert!(stage.calls(1));
    });
    passed(&report);
    assert_eq!(report.liveness_calls, 1);
    let report = staged(1, LIVENESS, |stage| {
        stage.run.core().credited_outside(PER_SEEK, 0);
    });
    let failure = report.failure.expect("the moved credit was never earned");
    assert_eq!(failure.id, FailureId::Panic);
    assert!(
        failure.detail.contains("a pass credited what it moves"),
        "{failure:?}"
    );
}

#[test]
fn a_claim_of_the_kernel_s_worker_earns_its_run_s_calls_and_one_under_the_slot_s_id_its_seek() {
    let (hooks, handle) = run_handle();
    let hooks = Hooks {
        forced: Some(Box::new(|_, call| {
            (call.method == Method::Deliver).then_some(Grant::FailBefore)
        })),
        ..hooks
    };
    let planned = ["k0", "k1"].map(|key| {
        let key = DeliveryKey::new(key).expect("a valid key");
        let row = Row::new(DeliveryId::new(source(0), key), RowKind::Effect(to(0)));
        PlannedTask::new(vec![row], false)
    });
    let expected = ExpectedWork::new(planned.to_vec());
    let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_WORKER, 0);
    plan.expected = expected.clone();
    let mut stepper = Stepper::new(Arc::new(plan));
    let mut acted = false;
    let role = script(move |ctx| {
        if ctx.phase() == Phase::Fault || std::mem::replace(&mut acted, true) {
            return Ok(Did::Idle);
        }
        let run = hold(&handle, "run").upgrade().expect("a live run");
        let host = Kernel::new(ctx.ports(), WorkerId::mint(STORE_START, 98).expect("an id"));
        let event = host.intake(&source(0), 1).expect("an intake").stored[0];
        let task = host.bind(event).expect("a bind").expect("a new task");
        let lease = host.claim(task).expect("a claim");
        let kind = EffectKind::new("send").expect("a valid label");
        let send = EffectRequest::new(kind, to(0), b"x".to_vec());
        let step = Step::new(vec![event], Vec::new(), vec![send], StepEnd::Continue);
        assert_eq!(host.commit_step(&lease, step), Ok(()));
        let sent = || run.world.task_operations(task).remove(0);
        let _ = host.dispatch(&lease, sent().id);
        assert_eq!(sent().state, OperationState::Unknown);
        let run_out = || run.move_store(after(run.world.store_time(), LEASE_TERM_MS + 1));
        let read = || {
            let core = run.core();
            let counted = core.passed_claims[1].get(&task).copied();
            (core.spent[1], core.credit[1], counted)
        };
        run_out();
        let (calls, credit, counted) = read();
        assert_eq!(counted, None);
        let cycles = 3;
        for nth in 1..=cycles {
            for kind in [worker::CLAIMED, worker::STARTED, worker::ENDED] {
                stepper.step(ctx)?;
                let count = ctx.counters().get(kind).copied();
                assert_eq!(count, Some(u64::from(nth)), "{kind}, claim {nth}");
            }
            let asked = nth - 1;
            let ends = (calls + nth * SENT + asked, credit + nth * SENT, Some(nth));
            assert_eq!(read(), ends, "claim {nth}, one page read behind a grant");
            run_out();
        }
        let own = Kernel::new(ctx.ports(), ctx.worker());
        ctx.marked(None, &[], || {
            own.intake(&source(0), 1).expect("an empty intake");
            own.claim(task).expect("a claim under the slot's id");
            WorkerPass {
                renewed: false,
                did: PassKind::Claimed,
            }
        });
        let (_, gained, counted) = read();
        let earned = credit + cycles * SENT + PER_SEEK;
        assert_eq!((gained, counted), (earned, Some(cycles)));
        Ok(Did::Acted)
    });
    let case = Scenario {
        expected,
        ..scenario(vec![vec![role]], one_arrival())
    };
    let (report, _) = execute(case, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    assert!(report.liveness_calls > 3 * SENT, "the role acted");
}

#[test]
fn thirteen_claims_of_the_kernel_s_worker_behind_a_step_of_a_late_first_claim_meet_no_guard() {
    let (hooks, handle) = run_handle();
    let hooks = Hooks {
        forced: Some(Box::new(|_, call| {
            (call.method == Method::Deliver).then_some(Grant::FailBefore)
        })),
        ..hooks
    };
    let mut plan = TaskPlan::new(&I6_CRASH_SHAPE, I6_WORKER, 0);
    let effect = PlanTask {
        finding: None,
        rows: vec![RowPlan::Effect(0)],
        cancelled: false,
    };
    plan.tasks = vec![effect; 2];
    let planned = [0, 1].map(|nth| {
        let row = Row::new(plan_tasks::delivery(nth, 0), RowKind::Effect(to(0)));
        PlannedTask::new(vec![row], false)
    });
    plan.expected = ExpectedWork::new(planned.to_vec());
    let expected = plan.expected.clone();
    let arrivals = plan.arrivals().into_iter().take(1).collect();
    let mut stepper = Stepper::new(Arc::new(plan));
    let (mut entered, mut bound) = (None, None);
    let role = script(move |ctx| {
        let phase = ctx.phase();
        if entered.replace(phase) == Some(phase) {
            return Ok(Did::Idle);
        }
        let run = hold(&handle, "run").upgrade().expect("a live run");
        if phase == Phase::Fault {
            let host = Kernel::new(ctx.ports(), WorkerId::mint(STORE_START, 98).expect("an id"));
            let event = host.intake(&source(0), 1).expect("an intake").stored[0];
            bound = host.bind(event).expect("a bind");
        }
        let task = bound.expect("a new task");
        let held = || run.world.task(task).expect("the task");
        let counted = || {
            let core = run.core();
            let counts = core.passed_claims.each_ref();
            counts.map(|claims| claims.get(&task).copied())
        };
        let mut until = |kind, count, steps| {
            for _ in 0..steps {
                if ctx.counters().get(kind) == Some(&u64::from(count)) {
                    break;
                }
                stepper.step(ctx)?;
            }
            assert_eq!(
                ctx.counters().get(kind),
                Some(&u64::from(count)),
                "{kind} after {steps} steps"
            );
            Ok(())
        };
        if phase == Phase::Fault {
            until(worker::STARTED, 1, 2)?;
            assert_eq!((held().grants_since_step, counted()), (1, [None; 2]));
            return Ok(Did::Acted);
        }
        until(worker::ENDED, 1, 8)?;
        let sent = run.world.task_operations(task).remove(0);
        assert_eq!(sent.state, OperationState::Unknown);
        assert_eq!((held().grants_since_step, counted()), (0, [None, Some(1)]));
        for nth in 1..=most_claims() {
            let expiry = held().lease_expires_at.expect("a lease");
            let grants = held().grants_since_step;
            let rest = if grants < RESTART_BOUND {
                0
            } else {
                rest_ms(grants)
            };
            run.move_store(after(expiry, rest + 1));
            until(worker::ENDED, nth + 1, 8)?;
            let counts = (held().grants_since_step, counted());
            assert_eq!(counts, (nth, [None, Some(nth + 1)]));
        }
        assert_eq!(run.core().guarded, [None; 2]);
        Ok(Did::Acted)
    });
    let case = Scenario {
        expected,
        ..scenario(vec![vec![role]], arrivals)
    };
    let (report, _) = execute(case, CASE, 0, Oracle::Off, hooks);
    passed(&report);
    assert!(report.liveness_calls > most_claims() * SENT);
    assert_eq!(report.witnesses.get(witness::GUARD_OVER), None);
}
