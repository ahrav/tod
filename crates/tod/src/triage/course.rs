use std::mem;

use tod_core::ports::record_store::Record;
use tod_core::records::{
    DestinationId, EventId, Key, Operation, OperationId, OperationState, Serves, TaskId,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, WakeContext};

use super::inputs::{Bundle, Delivered, Inputs};
use super::judgment::{Delivery, FORM, Ground, Judgment, Repeats, report, verdict};
use crate::peer::document::{Act, Refusal, check};
use crate::peer::{Course, Event, Move, finish};

/// An unexpected pair of state and event makes `next` enter `State::Over` and return `Move::Exit`.
pub struct Triage {
    destination: DestinationId,
    state: State,
}

enum State {
    Waking(Inputs),
    Reading(Case, Bundle),
    InSession(Case, Bundle),
    Judging(EventId),
    Over,
}

struct Case {
    task: TaskId,
    delivery: Delivery,
}

impl Triage {
    #[must_use]
    pub const fn new(destination: DestinationId, inputs: Inputs) -> Self {
        Self {
            destination,
            state: State::Waking(inputs),
        }
    }

    fn wake(&self, context: WakeContext, inputs: Inputs) -> (State, Move) {
        let task = context.task;
        let own @ [report_id, _] = [report(), verdict(task.id)].map(|kind| {
            let (home, serves) = (task.compartment, task.serves);
            OperationId::derive(home, task.id, serves, &kind, &self.destination)
        });
        let own_confirmed =
            |row: &Operation| own.contains(&row.id) && row.state == OperationState::Confirmed;
        if !context.operations.iter().all(own_confirmed) {
            return (State::Over, Move::Exit);
        }
        let pending = context.pending_events;
        if !context.operations.is_empty() {
            return (State::Over, finish(pending));
        }
        let agreed = inputs.filter(|inputs| pending == [inputs.delivery.event]);
        let Some(Delivered { delivery, bundle }) = agreed else {
            return (State::Over, Move::Exit);
        };
        let (serves, task) = (task.serves, task.id);
        let case = Case { task, delivery };
        match (bundle, serves) {
            (None, Serves::Goal) => self.quiet(case, Ground::Empty),
            (Some(bundle), Serves::Finding(finding)) if bundle.finding == finding => {
                let read = RunRequest::Read(Key::Operation(report_id));
                (State::Reading(case, bundle), Move::Ask(read))
            }
            _ => (State::Over, Move::Exit),
        }
    }

    fn held(&self, case: Case, bundle: Bundle, reply: RunReply) -> (State, Move) {
        let finding = bundle.finding;
        match reply {
            RunReply::Record(Record::Operation(row)) if row.state == OperationState::Confirmed => {
                let operation = row.id;
                self.judge(case, |delivery| Judgment::Repeat {
                    v: FORM,
                    delivery,
                    ground: Ground::SameKey,
                    finding,
                    repeats: Repeats { finding, operation },
                })
            }
            RunReply::Refused(RunRefusal::Denied) => {
                (State::InSession(case, bundle), Move::Session)
            }
            _ => (State::Over, Move::Exit),
        }
    }

    fn judged(&self, case: Case, bundle: Bundle, act: Result<Act, Refusal>) -> (State, Move) {
        match act {
            Ok(Act::New(suspected_cause)) => self.judge(case, |delivery| Judgment::New {
                v: FORM,
                delivery,
                finding: bundle.finding,
                observed: bundle.observed,
                reproduction: None,
                suspected_cause,
            }),
            Ok(Act::Quiet) => self.quiet(case, Ground::Judged),
            Err(_) => (State::Over, Move::Exit),
        }
    }

    fn quiet(&self, case: Case, ground: Ground) -> (State, Move) {
        self.judge(case, |delivery| Judgment::Quiet {
            v: FORM,
            delivery,
            ground,
        })
    }

    fn judge(&self, case: Case, judgment: impl FnOnce(Delivery) -> Judgment) -> (State, Move) {
        let event = case.delivery.event;
        let judgment = judgment(case.delivery);
        let (kind, payload) = (judgment.kind(case.task), judgment.payload());
        let effect = EffectRequest::new(kind, self.destination.clone(), payload);
        let request = RunRequest::RequestEffect(effect);
        (State::Judging(event), Move::Ask(request))
    }
}

impl Course for Triage {
    fn next(&mut self, event: Event) -> Move {
        let (state, step) = match (mem::replace(&mut self.state, State::Over), event) {
            (State::Waking(inputs), Event::Context(context)) => self.wake(context, inputs),
            (State::Reading(case, bundle), Event::Reply(reply)) => self.held(case, bundle, reply),
            (State::InSession(case, bundle), Event::Ended(end, document)) => {
                self.judged(case, bundle, check(end, &document))
            }
            (
                State::Judging(event),
                Event::Reply(RunReply::Effect(_, OperationState::Confirmed)),
            ) => (State::Over, finish(vec![event])),
            _ => (State::Over, Move::Exit),
        };
        self.state = state;
        step
    }
}

#[cfg(test)]
mod tests {
    use tod_core::ports::record_store::Record;
    use tod_core::records::{
        CompartmentId, ContentHash, DeliveryKey, DestinationId, EffectKind, EventId, Key,
        Operation, OperationId, OperationState, ScopeId, Serves, Statement, SubjectId, Task,
        TaskId, Timestamp,
    };
    use tod_core::run::{RunRefusal, RunReply, RunRequest};
    use tod_core::verbs::{EffectRequest, Step, StepEnd, WakeContext};

    use super::Triage;
    use crate::link::TurnEnd;
    use crate::peer::{Course, Event, Move, Plain};
    use crate::triage::inputs::{Bundle, Delivered, Inputs};
    use crate::triage::judgment::{Delivery, FORM, Ground, Judgment, Observed, Repeats};

    const AT: Timestamp = Timestamp::from_millis(5);

    fn event(draw: u128) -> EventId {
        EventId::mint(AT, draw).unwrap()
    }

    fn task_id(draw: u128) -> TaskId {
        TaskId::mint(AT, draw).unwrap()
    }

    fn finding() -> SubjectId {
        SubjectId::mint(AT, 0xf1).unwrap()
    }

    fn destination() -> DestinationId {
        DestinationId::new("reports").unwrap()
    }

    fn task(serves: Serves) -> Task {
        let scope = ScopeId::mint(AT, 1).unwrap();
        Task::new(task_id(7), serves, scope, CompartmentId::of(scope), AT)
    }

    fn row(kind: &str, by: TaskId, state: OperationState) -> Operation {
        row_for(Serves::Finding(finding()), kind, by, state)
    }

    fn row_for(serves: Serves, kind: &str, by: TaskId, state: OperationState) -> Operation {
        let task = task(serves);
        let kind = EffectKind::new(kind).unwrap();
        let home = task.compartment;
        let id = OperationId::derive(home, by, task.serves, &kind, &destination());
        let hash = ContentHash::of(b"");
        let mut row = Operation::new(id, by, hash, destination(), task.scope, home, AT);
        row.state = state;
        row
    }

    fn verdict() -> String {
        format!("verdict.{}", task_id(7))
    }

    fn delivery() -> Delivery {
        Delivery {
            key: DeliveryKey::new("atlas-41-7").unwrap(),
            event: event(1),
            payload: ContentHash::of(b"envelope"),
        }
    }

    fn observed() -> Observed {
        Observed {
            build: "atlas-41".into(),
            seed: 7,
            invariant: "login_times_out".into(),
        }
    }

    fn bundle() -> Inputs {
        Some(Delivered {
            delivery: delivery(),
            bundle: Some(Bundle {
                finding: finding(),
                observed: observed(),
            }),
        })
    }

    fn unread() -> Inputs {
        None
    }

    fn empty() -> Inputs {
        Some(Delivered {
            delivery: delivery(),
            bundle: None,
        })
    }

    fn context(serves: Serves, rows: &[Operation], pending: &[EventId]) -> Event {
        let (rows, pending) = (rows.to_vec(), pending.to_vec());
        Event::Context(WakeContext::new(
            task(serves),
            vec![],
            rows,
            vec![],
            pending,
        ))
    }

    fn woken(inputs: Inputs, rows: &[Operation], pending: &[EventId]) -> Move {
        let serves = Serves::Finding(finding());
        Triage::new(destination(), inputs).next(context(serves, rows, pending))
    }

    fn finish(pending: &[EventId]) -> Move {
        let step = Step::new(pending.to_vec(), vec![], vec![], StepEnd::Finish);
        Move::Ask(RunRequest::CommitStep(step))
    }

    fn requests(kind: &str, judgment: &Judgment) -> Move {
        let kind = EffectKind::new(kind).unwrap();
        let effect = EffectRequest::new(kind, destination(), judgment.payload());
        Move::Ask(RunRequest::RequestEffect(effect))
    }

    fn quiet(ground: Ground) -> Move {
        let judgment = Judgment::Quiet {
            v: FORM,
            delivery: delivery(),
            ground,
        };
        requests(&verdict(), &judgment)
    }

    fn read() -> Move {
        let report = row("report", task_id(99), OperationState::Confirmed);
        Move::Ask(RunRequest::Read(Key::Operation(report.id)))
    }

    #[test]
    fn a_confirmed_judgment_of_the_task_is_finished_with_every_pending_event() {
        for kind in ["report", &verdict()] {
            let own = row(kind, task_id(7), OperationState::Confirmed);
            let pending = [event(1), event(2)];
            assert_eq!(
                woken(bundle(), &[own], &pending[..1]),
                finish(&pending[..1])
            );
            let own = row(kind, task_id(7), OperationState::Confirmed);
            assert_eq!(woken(unread(), &[own], &pending), finish(&pending));
        }
    }

    #[test]
    fn an_operation_the_course_cannot_finish_ends_the_run() {
        let own = |state| row(&verdict(), task_id(7), state);
        let foreign = row("note", task_id(7), OperationState::Confirmed);
        for rows in [
            vec![own(OperationState::Failed)],
            vec![own(OperationState::Intended)],
            vec![own(OperationState::Confirmed), foreign],
        ] {
            assert_eq!(woken(bundle(), &rows, &[event(1)]), Move::Exit, "{rows:?}");
        }
    }

    #[test]
    fn inputs_that_disagree_with_the_pending_events_end_the_run() {
        for (inputs, pending) in [
            (bundle(), vec![]),
            (bundle(), vec![event(1), event(2)]),
            (bundle(), vec![event(2)]),
            (empty(), vec![event(2)]),
            (unread(), vec![event(1)]),
        ] {
            assert_eq!(woken(inputs, &[], &pending), Move::Exit, "{pending:?}");
        }
    }

    #[test]
    fn inputs_of_another_subject_than_the_tasks_end_the_run() {
        let other = SubjectId::mint(AT, 0xf2).unwrap();
        for (inputs, serves) in [
            (bundle(), Serves::Goal),
            (bundle(), Serves::Finding(other)),
            (empty(), Serves::Finding(finding())),
        ] {
            let mut course = Triage::new(destination(), inputs);
            let step = course.next(context(serves, &[], &[event(1)]));
            assert_eq!(step, Move::Exit, "{serves:?}");
        }
    }

    #[test]
    fn a_stored_judgment_decides_ahead_of_an_empty_delivery() {
        for (state, expected) in [
            (OperationState::Confirmed, finish(&[event(1)])),
            (OperationState::Failed, Move::Exit),
        ] {
            let own = row_for(Serves::Goal, &verdict(), task_id(7), state);
            let mut course = Triage::new(destination(), empty());
            let step = course.next(context(Serves::Goal, &[own], &[event(1)]));
            assert_eq!(step, expected, "{state:?}");
        }
    }

    #[test]
    fn an_empty_delivery_is_judged_quiet_with_no_session() {
        let mut course = Triage::new(destination(), empty());
        let step = course.next(context(Serves::Goal, &[], &[event(1)]));
        assert_eq!(step, quiet(Ground::Empty));
    }

    fn reading() -> Triage {
        let mut course = Triage::new(destination(), bundle());
        let wake = context(Serves::Finding(finding()), &[], &[event(1)]);
        assert_eq!(course.next(wake), read());
        course
    }

    fn reply(reply: RunReply) -> Event {
        Event::Reply(reply)
    }

    fn refused(refusal: RunRefusal) -> Event {
        reply(RunReply::Refused(refusal))
    }

    #[test]
    fn a_confirmed_report_ends_repeat_and_an_absent_one_asks_a_session() {
        let held = |state| row("report", task_id(99), state);
        let record = |row| reply(RunReply::Record(Record::Operation(row)));
        let confirmed = held(OperationState::Confirmed);
        let repeat = Judgment::Repeat {
            v: FORM,
            delivery: delivery(),
            ground: Ground::SameKey,
            finding: finding(),
            repeats: Repeats {
                finding: finding(),
                operation: confirmed.id,
            },
        };
        let step = reading().next(record(confirmed));
        assert_eq!(step, requests(&verdict(), &repeat));
        assert_eq!(reading().next(refused(RunRefusal::Denied)), Move::Session);
        let dispatched = record(held(OperationState::Dispatched));
        assert_eq!(reading().next(dispatched), Move::Exit);
        assert_eq!(reading().next(refused(RunRefusal::Busy)), Move::Exit);
    }

    fn behind_a_session(event: Event) -> (Triage, Move) {
        let mut course = reading();
        assert_eq!(course.next(refused(RunRefusal::Denied)), Move::Session);
        let step = course.next(event);
        (course, step)
    }

    fn ended(document: &str) -> Event {
        Event::Ended(TurnEnd::EndTurn, document.into())
    }

    #[test]
    fn a_checked_act_requests_its_judgment_from_host_values() {
        let new = |cause: Option<&str>| {
            let judgment = Judgment::New {
                v: FORM,
                delivery: delivery(),
                finding: finding(),
                observed: observed(),
                reproduction: None,
                suspected_cause: cause.map(|cause| Statement::new(cause).unwrap()),
            };
            requests("report", &judgment)
        };
        let caused = r#"{"act":"new","cause":"a timer"}"#;
        assert_eq!(behind_a_session(ended(caused)).1, new(Some("a timer")));
        assert_eq!(behind_a_session(ended(r#"{"act":"new"}"#)).1, new(None));
        let judged = behind_a_session(ended(r#"{"act":"quiet"}"#)).1;
        assert_eq!(judged, quiet(Ground::Judged));
    }

    #[test]
    fn a_refused_document_and_a_refused_call_end_the_run() {
        for event in [
            ended(r#"{"act":"post"}"#),
            Event::Ended(TurnEnd::Failed, vec![]),
            Event::Ended(TurnEnd::MaxTokens, br#"{"act":"new"}"#.to_vec()),
            Event::Refused(RunRefusal::Denied),
        ] {
            assert_eq!(behind_a_session(event.clone()).1, Move::Exit, "{event:?}");
        }
    }

    #[test]
    fn a_judgment_is_finished_behind_confirmed_alone() {
        let judged = || behind_a_session(ended(r#"{"act":"quiet"}"#)).0;
        let id = row(&verdict(), task_id(7), OperationState::Confirmed).id;
        let mut course = judged();
        let confirmed = reply(RunReply::Effect(id, OperationState::Confirmed));
        assert_eq!(course.next(confirmed), finish(&[event(1)]));
        assert_eq!(course.next(reply(RunReply::Stepped)), Move::Exit);
        let unknown = reply(RunReply::Effect(id, OperationState::Unknown));
        assert_eq!(judged().next(unknown), Move::Exit);
        assert_eq!(judged().next(refused(RunRefusal::Busy)), Move::Exit);
    }

    #[test]
    fn a_finish_that_busy_refuses_is_not_sent_again() {
        let own = row(&verdict(), task_id(7), OperationState::Confirmed);
        let confirmed = reply(RunReply::Effect(own.id, OperationState::Confirmed));
        let judged = behind_a_session(ended(r#"{"act":"quiet"}"#)).0;
        let wake = context(Serves::Finding(finding()), &[own], &[event(1)]);
        let woken = Triage::new(destination(), bundle());
        for (mut course, ahead) in [(judged, confirmed), (woken, wake)] {
            assert_eq!(course.next(ahead), finish(&[event(1)]));
            assert_eq!(course.next(refused(RunRefusal::Busy)), Move::Exit);
        }
    }

    #[test]
    fn plain_hosts_a_session_finishes_on_quiet_and_exits_on_new() {
        let begun = || {
            let mut plain = Plain::default();
            let wake = context(Serves::Goal, &[], &[event(1), event(2)]);
            assert_eq!(plain.next(wake), Move::Session);
            plain
        };
        let finished = begun().next(ended(r#"{"act":"quiet"}"#));
        assert_eq!(finished, finish(&[event(1), event(2)]));
        assert_eq!(begun().next(ended(r#"{"act":"new"}"#)), Move::Exit);
    }

    #[test]
    fn plain_retries_its_finishing_step_once_per_context() {
        let mut plain = Plain::default();
        for pending in [[event(1)], [event(2)]] {
            let wake = context(Serves::Goal, &[], &pending);
            assert_eq!(plain.next(wake), Move::Session);
            assert_eq!(plain.next(ended(r#"{"act":"quiet"}"#)), finish(&pending));
            assert_eq!(plain.next(refused(RunRefusal::Busy)), finish(&pending));
            assert_eq!(plain.next(refused(RunRefusal::Busy)), Move::Exit);
        }
        assert_eq!(plain.next(reply(RunReply::Stepped)), Move::Exit);
    }

    #[test]
    fn plain_takes_no_new_retry_from_a_second_end_in_one_context() {
        let mut plain = Plain::default();
        let pending = [event(1)];
        let wake = context(Serves::Goal, &[], &pending);
        assert_eq!(plain.next(wake), Move::Session);
        assert_eq!(plain.next(ended(r#"{"act":"quiet"}"#)), finish(&pending));
        assert_eq!(plain.next(refused(RunRefusal::Busy)), finish(&pending));
        assert_eq!(plain.next(ended(r#"{"act":"quiet"}"#)), finish(&pending));
        assert_eq!(plain.next(refused(RunRefusal::Busy)), Move::Exit);
    }

    #[test]
    fn a_state_short_of_confirmed_ends_the_run_wherever_the_course_reads_one() {
        let id = row(&verdict(), task_id(7), OperationState::Confirmed).id;
        for state in [
            OperationState::Intended,
            OperationState::Dispatched,
            OperationState::Failed,
            OperationState::Unknown,
        ] {
            let own = row(&verdict(), task_id(7), state);
            let step = woken(bundle(), &[own], &[event(1)]);
            assert_eq!(step, Move::Exit, "an own row {state:?}");
            let held = row("report", task_id(99), state);
            let held = reply(RunReply::Record(Record::Operation(held)));
            assert_eq!(reading().next(held), Move::Exit, "a report {state:?}");
            let mut judging = behind_a_session(ended(r#"{"act":"quiet"}"#)).0;
            let answered = reply(RunReply::Effect(id, state));
            assert_eq!(judging.next(answered), Move::Exit, "a judgment {state:?}");
        }
    }

    #[test]
    fn a_course_that_asked_its_finish_exits_at_every_later_event() {
        let id = row(&verdict(), task_id(7), OperationState::Confirmed).id;
        let confirmed = || reply(RunReply::Effect(id, OperationState::Confirmed));
        let mut judged = behind_a_session(ended(r#"{"act":"quiet"}"#)).0;
        assert_eq!(judged.next(confirmed()), finish(&[event(1)]));
        assert_eq!(judged.next(confirmed()), Move::Exit);
        let own = [row("report", task_id(7), OperationState::Confirmed)];
        let wake = || context(Serves::Finding(finding()), &own, &[event(1)]);
        let mut finished = Triage::new(destination(), bundle());
        assert_eq!(finished.next(wake()), finish(&[event(1)]));
        assert_eq!(finished.next(wake()), Move::Exit);
    }

    #[test]
    fn a_turn_that_ended_otherwise_than_end_turn_is_judged_by_no_document() {
        for document in [r#"{"act":"new"}"#, r#"{"act":"quiet"}"#] {
            let cut = Event::Ended(TurnEnd::MaxTokens, document.into());
            assert_eq!(behind_a_session(cut).1, Move::Exit, "{document}");
        }
    }

    #[test]
    fn a_confirmed_verdict_of_a_task_that_serves_the_goal_is_finished() {
        let task = task(Serves::Goal);
        let (home, kind) = (task.compartment, EffectKind::new(&verdict()).unwrap());
        let id = OperationId::derive(home, task.id, task.serves, &kind, &destination());
        let hash = ContentHash::of(b"");
        let mut own = Operation::new(id, task.id, hash, destination(), task.scope, home, AT);
        own.state = OperationState::Confirmed;
        let wake = context(Serves::Goal, &[own], &[event(1)]);
        let step = Triage::new(destination(), unread()).next(wake);
        assert_eq!(step, finish(&[event(1)]));
    }

    #[test]
    fn the_ids_are_derived_in_the_tasks_compartment_where_its_scope_has_another() {
        let mut task = task(Serves::Finding(finding()));
        task.compartment = CompartmentId::of(ScopeId::mint(AT, 2).unwrap());
        let kind = EffectKind::new("report").unwrap();
        let (home, serves) = (task.compartment, task.serves);
        let id = OperationId::derive(home, task_id(99), serves, &kind, &destination());
        let wake = WakeContext::new(task, vec![], vec![], vec![], vec![event(1)]);
        let step = Triage::new(destination(), bundle()).next(Event::Context(wake));
        assert_eq!(step, Move::Ask(RunRequest::Read(Key::Operation(id))));
    }

    #[test]
    fn a_finding_apart_from_the_tasks_in_one_field_alone_ends_the_run() {
        let of = |build: &str, seed, invariant: &str| {
            tod_core::ports::failure_bundles::finding(build, seed, invariant).unwrap()
        };
        let Observed {
            build,
            seed,
            invariant,
        } = observed();
        let woken = |served| {
            let finding = of(&build, seed, &invariant);
            let observed = observed();
            let bundle = Some(Bundle { finding, observed });
            let delivery = delivery();
            let inputs = Some(Delivered { delivery, bundle });
            let wake = context(Serves::Finding(served), &[], &[event(1)]);
            Triage::new(destination(), inputs).next(wake)
        };
        let read = woken(of(&build, seed, &invariant));
        assert!(matches!(read, Move::Ask(RunRequest::Read(_))), "{read:?}");
        for served in [
            of("atlas-42", seed, &invariant),
            of(&build, seed + 1, &invariant),
            of(&build, seed, "login_hangs"),
        ] {
            assert_eq!(woken(served), Move::Exit, "{served}");
        }
    }

    #[test]
    fn a_course_that_ended_at_inputs_of_another_subject_exits_at_every_later_event() {
        let other = SubjectId::mint(AT, 0xf2).unwrap();
        let id = row(&verdict(), task_id(7), OperationState::Confirmed).id;
        for serves in [Serves::Goal, Serves::Finding(other)] {
            for later in [
                refused(RunRefusal::Denied),
                ended(r#"{"act":"new"}"#),
                reply(RunReply::Effect(id, OperationState::Confirmed)),
            ] {
                let mut course = Triage::new(destination(), bundle());
                let wake = context(serves, &[], &[event(1)]);
                assert_eq!(course.next(wake), Move::Exit, "{serves:?}");
                assert_eq!(course.next(later.clone()), Move::Exit, "{later:?}");
            }
        }
    }
}
