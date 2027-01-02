use std::mem;

use tod_core::message::is_owner_bound;
use tod_core::ports::record_store::Record;
use tod_core::records::{
    ContentHash, DestinationId, EffectKind, EventId, Key, Operation, OperationId, OperationState,
    ScopeId, Serves, Task, Wait, WaitState,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, Step, StepEnd, ToolRequest, WakeContext};

use super::inputs::{Bundle, Delivered, JUDGMENT_BYTES_MAX, Outcome, Snapshot};
use super::judgment::{
    Delivery, FORM, Ground, Judgment, Observed, Repeats, Replay, operation_id, own_ids, report,
    verdict,
};
use super::projects::Projects;
use super::replay::command;
use crate::peer::document::{Act, Refusal, check};
use crate::peer::{Course, Event, Move, finish};

/// `calls_left` starts at `SESSION_CALLS_MAX` when `course.call_cap()` returns `Some(SESSION_CALLS_MAX)`. Each
/// `host.send` in `Session::call` takes one, the retry after `RunRefusal::Busy` included.
pub const SESSION_CALLS_MAX: u32 = 32;

/// An unexpected pair of state and event makes `next` enter `State::Over` and return `Move::Exit`.
pub struct Triage {
    destination: DestinationId,
    projects: Projects,
    state: State,
}

enum State {
    Waking(Snapshot),
    Reading(OperationId, Case, Bundle, Standing),
    InSession(Case, Bundle, Standing),
    Calling,
    Judging(OperationId, Vec<EventId>),
    Over,
}

struct Case {
    task: Task,
    delivery: Delivery,
}

enum Standing {
    Allowed(Vec<u8>),
    Done(Replay),
    Unavailable,
}

impl Standing {
    fn at(observed: &Observed, waits: &[Wait], replay: Option<Outcome>) -> Option<Self> {
        Some(match waits {
            [] => {
                let command = command(&observed.build, observed.seed);
                command.map_or(Self::Unavailable, Self::Allowed)
            }
            [wait] => match wait.state {
                WaitState::Completed => match replay? {
                    Outcome::Exited(Replay { job, .. }) | Outcome::Untyped(job)
                        if job != wait.correlation_id =>
                    {
                        return None;
                    }
                    Outcome::Exited(replay) => Self::Done(replay),
                    Outcome::Untyped(_) => Self::Unavailable,
                },
                WaitState::Open | WaitState::TimedOut | WaitState::Cancelled => Self::Unavailable,
            },
            [_, _, ..] => Self::Unavailable,
        })
    }

    fn reproduction(self) -> Option<Replay> {
        match self {
            Self::Done(replay) => (replay.exit != 0).then_some(replay),
            Self::Allowed(_) | Self::Unavailable => None,
        }
    }
}

/// The kernel's `run_view` sets `payload_hash` to `ContentHash::of(&[])` when `is_owner_bound(&row.destination)`.
fn holds(row: &Operation, bytes: &[u8]) -> bool {
    !is_owner_bound(&row.destination)
        && u64::try_from(bytes.len()).is_ok_and(|length| length <= JUDGMENT_BYTES_MAX)
        && ContentHash::of(bytes) == row.payload_hash
}

fn park() -> Move {
    let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Park);
    Move::Ask(RunRequest::CommitStep(step))
}

impl Triage {
    #[must_use]
    pub fn new(destination: DestinationId, inputs: impl Into<Snapshot>) -> Self {
        let mut inputs = inputs.into();
        Self {
            destination,
            projects: mem::take(&mut inputs.projects),
            state: State::Waking(inputs),
        }
    }

    fn project(&self, scope: ScopeId) -> Option<&str> {
        let mut projects = self.projects.iter();
        projects.find_map(|(of, name)| (*of == scope).then_some(name.as_str()))
    }

    fn wake(&self, context: WakeContext, inputs: Snapshot) -> (State, Move) {
        let open = |wait: &Wait| wait.state == WaitState::Open;
        if context.waits.iter().any(open) {
            return (State::Over, park());
        }
        let task = context.task;
        let own @ [report_id, _] = own_ids(&task, &self.destination);
        let bars = |row: &Operation| {
            let stuck = matches!(row.state, OperationState::Failed | OperationState::Unknown);
            stuck || !own.contains(&row.id)
        };
        if context.operations.iter().any(bars) {
            return (State::Over, Move::Exit);
        }
        let pending = context.pending_events;
        let unsettled = |row: &&Operation| row.state != OperationState::Confirmed;
        if let Some(row) = context.operations.iter().find(unsettled) {
            let kind = if row.id == report_id {
                report()
            } else {
                verdict(task.id)
            };
            return self.resend(row, kind, inputs.intended, pending);
        }
        if !context.operations.is_empty() {
            return (State::Over, finish(pending));
        }
        let agreed = inputs
            .delivered
            .filter(|delivered| pending == [delivered.delivery.event]);
        let Some(Delivered { delivery, bundle }) = agreed else {
            return (State::Over, Move::Exit);
        };
        let serves = task.serves;
        let case = Case { task, delivery };
        match (bundle, serves) {
            (None, Serves::Goal) => self.quiet(case, Ground::Empty),
            (Some(bundle), Serves::Finding(finding))
                if bundle.finding == finding && bundle.is_derived() =>
            {
                match Standing::at(&bundle.observed, &context.waits, inputs.replay) {
                    Some(standing) => {
                        let read = RunRequest::Read(Key::Operation(report_id));
                        let reading = State::Reading(report_id, case, bundle, standing);
                        (reading, Move::Ask(read))
                    }
                    None => (State::Over, Move::Exit),
                }
            }
            _ => (State::Over, Move::Exit),
        }
    }

    fn resend(
        &self,
        row: &Operation,
        kind: EffectKind,
        stored: Option<(OperationId, Vec<u8>)>,
        pending: Vec<EventId>,
    ) -> (State, Move) {
        let payload = match row.state {
            OperationState::Dispatched => Some(Vec::new()),
            OperationState::Intended => stored
                .filter(|(id, bytes)| *id == row.id && holds(row, bytes))
                .map(|(_, bytes)| bytes),
            OperationState::Confirmed | OperationState::Failed | OperationState::Unknown => None,
        };
        match payload {
            Some(payload) => self.request(row.id, kind, payload, pending),
            None => (State::Over, Move::Exit),
        }
    }

    fn held(
        &self,
        asked: OperationId,
        case: Case,
        bundle: Bundle,
        standing: Standing,
        reply: RunReply,
    ) -> (State, Move) {
        let finding = bundle.finding;
        match reply {
            RunReply::Record(Record::Operation(row))
                if row.id == asked && row.state == OperationState::Confirmed =>
            {
                let operation = row.id;
                self.judge(case, Some(row.scope), |delivery| Judgment::Repeat {
                    v: FORM,
                    delivery,
                    ground: Ground::SameKey,
                    finding,
                    repeats: Repeats { finding, operation },
                })
            }
            RunReply::Refused(RunRefusal::Denied) => {
                (State::InSession(case, bundle, standing), Move::Session)
            }
            _ => (State::Over, Move::Exit),
        }
    }

    fn judged(
        &self,
        case: Case,
        bundle: Bundle,
        standing: Standing,
        act: Result<Act, Refusal>,
    ) -> (State, Move) {
        match (act, standing) {
            (Ok(Act::Replay), Standing::Allowed(command)) => {
                let call = RunRequest::RunTool(ToolRequest::new(command));
                (State::Calling, Move::Ask(call))
            }
            (Ok(Act::New(suspected_cause)), standing) => {
                self.judge(case, None, |delivery| Judgment::New {
                    v: FORM,
                    delivery,
                    finding: bundle.finding,
                    observed: bundle.observed,
                    reproduction: standing.reproduction(),
                    suspected_cause,
                })
            }
            (Ok(Act::Quiet), _) => self.quiet(case, Ground::Judged),
            (Ok(Act::Replay), Standing::Done(_) | Standing::Unavailable)
            | (Ok(Act::Cause(_) | Act::Same(..) | Act::NoneFound) | Err(_), _) => {
                (State::Over, Move::Exit)
            }
        }
    }

    fn quiet(&self, case: Case, ground: Ground) -> (State, Move) {
        self.judge(case, None, |delivery| Judgment::Quiet {
            v: FORM,
            delivery,
            ground,
        })
    }

    fn judge(
        &self,
        case: Case,
        repeated: Option<ScopeId>,
        judgment: impl FnOnce(Delivery) -> Judgment,
    ) -> (State, Move) {
        let Case { task, delivery } = case;
        let pending = vec![delivery.event];
        let judgment = judgment(delivery);
        let kind = judgment.kind(task.id);
        let id = operation_id(&task, &kind, &self.destination);
        let payload = match self.project(task.scope) {
            Some(home) => {
                let repeated = repeated.and_then(|scope| self.project(scope));
                judgment.payload_of(home, repeated)
            }
            None => judgment.payload(),
        };
        self.request(id, kind, payload, pending)
    }

    fn request(
        &self,
        id: OperationId,
        kind: EffectKind,
        payload: Vec<u8>,
        pending: Vec<EventId>,
    ) -> (State, Move) {
        let effect = EffectRequest::new(kind, self.destination.clone(), payload);
        let request = RunRequest::RequestEffect(effect);
        (State::Judging(id, pending), Move::Ask(request))
    }
}

impl Course for Triage {
    fn next(&mut self, event: Event) -> Move {
        let (state, step) = match (mem::replace(&mut self.state, State::Over), event) {
            (State::Waking(inputs), Event::Context(context)) => self.wake(context, inputs),
            (State::Reading(asked, case, bundle, standing), Event::Reply(reply)) => {
                self.held(asked, case, bundle, standing, reply)
            }
            (State::InSession(case, bundle, standing), Event::Ended(end, document)) => {
                self.judged(case, bundle, standing, check(end, &document))
            }
            (State::Calling, Event::Reply(RunReply::Correlation(_))) => (State::Over, park()),
            (
                State::Judging(asked, pending),
                Event::Reply(RunReply::Effect(answered, OperationState::Confirmed)),
            ) if answered == asked => (State::Over, finish(pending)),
            _ => (State::Over, Move::Exit),
        };
        self.state = state;
        step
    }

    fn call_cap(&self) -> Option<u32> {
        Some(SESSION_CALLS_MAX)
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

    use crate::triage::inputs::{JUDGMENT_BYTES_MAX, Outcome, Snapshot};
    use crate::triage::judgment::{Replay, operation_id, report};
    use tod_core::message::OWNER;
    use tod_core::ports::sandbox::COMMAND_V1;
    use tod_core::records::{CancelRule, CorrelationId, Trigger, Wait, WaitState};
    use tod_core::verbs::ToolRequest;

    const AT: Timestamp = Timestamp::from_millis(5);

    fn event(draw: u128) -> EventId {
        EventId::mint(AT, draw).unwrap()
    }

    fn task_id(draw: u128) -> TaskId {
        TaskId::mint(AT, draw).unwrap()
    }

    fn finding() -> SubjectId {
        tod_core::ports::failure_bundles::finding("atlas-41", 7, "login_times_out").unwrap()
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
            let expected = match state {
                OperationState::Dispatched => sent(&verdict(), b""),
                _ => Move::Exit,
            };
            assert_eq!(step, expected, "an own row {state:?}");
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

    fn job(draw: u128) -> CorrelationId {
        CorrelationId::mint(AT, draw).unwrap()
    }

    fn wait(draw: u128, state: WaitState) -> Wait {
        let (scope, to) = (ScopeId::mint(AT, 1).unwrap(), Timestamp::from_millis(9));
        let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let home = CompartmentId::of(scope);
        let mut wait = Wait::new(job(draw), task_id(7), on, to, rule, scope, home, AT);
        wait.state = state;
        wait
    }

    fn exited(exit: u8) -> Option<Outcome> {
        let (job, event) = (job(1), event(9));
        Some(Outcome::Exited(Replay { job, event, exit }))
    }

    fn replayed(replay: Option<Outcome>) -> Snapshot {
        Snapshot {
            replay,
            ..bundle().into()
        }
    }

    fn intent(kind: &str) -> Operation {
        let mut row = row(kind, task_id(7), OperationState::Intended);
        row.payload_hash = ContentHash::of(b"stored");
        row
    }

    fn beside(id: OperationId, bytes: &[u8]) -> Snapshot {
        Snapshot {
            intended: Some((id, bytes.to_vec())),
            ..bundle().into()
        }
    }

    fn intended(row: &Operation) -> Snapshot {
        beside(row.id, b"stored")
    }

    fn woken_beside(
        inputs: impl Into<Snapshot>,
        rows: &[Operation],
        waits: &[Wait],
        pending: &[EventId],
    ) -> (Triage, Move) {
        let task = task(Serves::Finding(finding()));
        let (rows, waits) = (rows.to_vec(), waits.to_vec());
        let context = WakeContext::new(task, vec![], rows, waits, pending.to_vec());
        let mut course = Triage::new(destination(), inputs);
        let step = course.next(Event::Context(context));
        (course, step)
    }

    fn said(inputs: impl Into<Snapshot>, waits: &[Wait], document: &str) -> (Triage, Move) {
        let (mut course, step) = woken_beside(inputs, &[], waits, &[event(1)]);
        assert_eq!(step, read(), "{waits:?}");
        assert_eq!(course.next(refused(RunRefusal::Denied)), Move::Session);
        let step = course.next(ended(document));
        (course, step)
    }

    fn park() -> Move {
        let step = Step::new(vec![], vec![], vec![], StepEnd::Park);
        Move::Ask(RunRequest::CommitStep(step))
    }

    fn sent(kind: &str, payload: &[u8]) -> Move {
        let kind = EffectKind::new(kind).unwrap();
        let effect = EffectRequest::new(kind, destination(), payload.to_vec());
        Move::Ask(RunRequest::RequestEffect(effect))
    }

    fn reported(reproduction: Option<Replay>) -> Move {
        let judgment = Judgment::New {
            v: FORM,
            delivery: delivery(),
            finding: finding(),
            observed: observed(),
            reproduction,
            suspected_cause: None,
        };
        requests("report", &judgment)
    }

    const REPLAY: &str = r#"{"act":"replay"}"#;
    const NEW: &str = r#"{"act":"new"}"#;

    #[test]
    fn an_open_wait_parks_ahead_of_every_other_row() {
        let own = |state| row("report", task_id(7), state);
        let foreign = row("note", task_id(7), OperationState::Confirmed);
        for rows in [
            vec![],
            vec![own(OperationState::Intended)],
            vec![own(OperationState::Confirmed)],
            vec![own(OperationState::Failed), foreign],
        ] {
            for waits in [
                vec![wait(1, WaitState::Open)],
                vec![wait(1, WaitState::TimedOut), wait(2, WaitState::Open)],
            ] {
                for behind in [
                    RunReply::Stepped,
                    RunReply::Refused(RunRefusal::Invalid),
                    RunReply::Refused(RunRefusal::Busy),
                ] {
                    let inputs = intended(&own(OperationState::Intended));
                    let (mut course, step) = woken_beside(inputs, &rows, &waits, &[event(1)]);
                    assert_eq!(step, park(), "{rows:?} {waits:?}");
                    assert_eq!(course.next(reply(behind)), Move::Exit, "{rows:?}");
                }
            }
        }
        let waits = [wait(1, WaitState::Open)];
        assert_eq!(woken_beside(unread(), &[], &waits, &[]).1, park());
    }

    #[test]
    fn an_unsettled_judgment_is_requested_again_under_its_own_kind_with_its_bytes_where_intended() {
        let pending = [event(1), event(2)];
        for kind in ["report", &verdict()] {
            for (state, payload) in [
                (OperationState::Intended, &b"stored"[..]),
                (OperationState::Dispatched, b""),
            ] {
                let mut own = intent(kind);
                own.state = state;
                let asked =
                    || woken_beside(intended(&own), std::slice::from_ref(&own), &[], &pending);
                let (mut course, step) = asked();
                assert_eq!(step, sent(kind, payload), "{state:?}");
                let confirmed = reply(RunReply::Effect(own.id, OperationState::Confirmed));
                assert_eq!(course.next(confirmed), finish(&pending), "{state:?}");
                for behind in [
                    RunReply::Effect(own.id, OperationState::Unknown),
                    RunReply::Refused(RunRefusal::Busy),
                ] {
                    assert_eq!(asked().0.next(reply(behind)), Move::Exit, "{state:?}");
                }
            }
        }
    }

    #[test]
    fn an_intent_whose_stored_bytes_were_not_read_ends_the_run() {
        let own = intent("report");
        let too_long = vec![b'j'; usize::try_from(JUDGMENT_BYTES_MAX).unwrap() + 1];
        let mut longer = own.clone();
        longer.payload_hash = ContentHash::of(&too_long);
        for (row, inputs) in [
            (&own, bundle().into()),
            (&own, intended(&intent(&verdict()))),
            (&own, beside(own.id, b"other")),
            (&own, beside(own.id, b"")),
            (&longer, beside(own.id, &too_long)),
        ] {
            let (mut course, step) =
                woken_beside(inputs, std::slice::from_ref(row), &[], &[event(1)]);
            assert_eq!(step, Move::Exit);
            assert_eq!(course.next(refused(RunRefusal::Denied)), Move::Exit);
        }
    }

    #[test]
    fn an_intent_of_exactly_the_bound_is_requested_with_all_its_bytes() {
        let most = vec![b'j'; usize::try_from(JUDGMENT_BYTES_MAX).unwrap()];
        let mut own = intent("report");
        own.payload_hash = ContentHash::of(&most);
        let inputs = beside(own.id, &most);
        let step = woken_beside(inputs, &[own], &[], &[event(1)]).1;
        assert!(
            step == sent("report", &most),
            "the intent is not sent whole"
        );
    }

    #[test]
    fn of_two_unsettled_judgments_the_first_in_the_contexts_order_is_requested() {
        let stored = intent("report");
        let mut marked = intent(&verdict());
        marked.state = OperationState::Dispatched;
        for (rows, expected) in [
            ([marked.clone(), stored.clone()], sent(&verdict(), b"")),
            ([stored.clone(), marked.clone()], sent("report", b"stored")),
        ] {
            let step = woken_beside(intended(&stored), &rows, &[], &[event(1)]).1;
            assert_eq!(step, expected, "{rows:?}");
        }
    }

    #[test]
    fn an_intent_bound_for_the_owner_ends_the_run_whatever_bytes_were_read() {
        let to = DestinationId::new(OWNER).unwrap();
        let task = task(Serves::Finding(finding()));
        let mut own = row("report", task_id(7), OperationState::Intended);
        own.id = operation_id(&task, &report(), &to);
        own.destination = to.clone();
        for bytes in [&b""[..], b"envelope"] {
            let (task, rows) = (task.clone(), vec![own.clone()]);
            let context = WakeContext::new(task, vec![], rows, vec![], vec![event(1)]);
            let mut course = Triage::new(to.clone(), beside(own.id, bytes));
            assert_eq!(course.next(Event::Context(context)), Move::Exit);
        }
    }

    #[test]
    fn an_unsettled_judgment_is_requested_only_where_no_row_bars_it() {
        let own = |kind: &str, state| row(kind, task_id(7), state);
        let stored = intent(&verdict());
        let confirmed = own("report", OperationState::Confirmed);
        for (beside, expected) in [
            (confirmed, sent(&verdict(), b"stored")),
            (own("note", OperationState::Confirmed), Move::Exit),
            (own("note", OperationState::Dispatched), Move::Exit),
            (own("note", OperationState::Intended), Move::Exit),
            (own("report", OperationState::Failed), Move::Exit),
            (own("report", OperationState::Unknown), Move::Exit),
        ] {
            for rows in [
                [stored.clone(), beside.clone()],
                [beside.clone(), stored.clone()],
            ] {
                let step = woken_beside(intended(&stored), &rows, &[], &[event(1)]).1;
                assert_eq!(step, expected, "{beside:?}");
            }
        }
        for state in [OperationState::Failed, OperationState::Unknown] {
            let mut own = stored.clone();
            own.state = state;
            let step = woken_beside(intended(&own), &[own], &[], &[event(1)]).1;
            assert_eq!(step, Move::Exit, "{state:?}");
        }
    }

    #[test]
    fn a_replay_is_one_tool_call_and_then_one_park() {
        let mut command = vec![COMMAND_V1];
        command.extend(b"atlas-41 7");
        let call = Move::Ask(RunRequest::RunTool(ToolRequest::new(command)));
        let asked = || {
            let (course, step) = said(bundle(), &[], REPLAY);
            assert_eq!(step, call);
            course
        };
        for behind in [
            RunReply::Stepped,
            RunReply::Refused(RunRefusal::Invalid),
            RunReply::Refused(RunRefusal::Busy),
        ] {
            let mut course = asked();
            let stored = reply(RunReply::Correlation(job(1)));
            assert_eq!(course.next(stored), park());
            assert_eq!(course.next(reply(behind)), Move::Exit);
        }
        for refusal in [
            RunRefusal::Denied,
            RunRefusal::Busy,
            RunRefusal::OutcomeUnknown,
        ] {
            assert_eq!(asked().next(refused(refusal)), Move::Exit, "{refusal:?}");
        }
    }

    #[test]
    fn a_replay_is_refused_behind_any_wait_and_a_report_states_no_reproduction_without_a_failed_exit()
     {
        let done = wait(1, WaitState::Completed);
        for (replay, waits) in [
            (exited(0), vec![done.clone()]),
            (Some(Outcome::Untyped(job(1))), vec![done.clone()]),
            (None, vec![wait(1, WaitState::TimedOut)]),
            (None, vec![wait(1, WaitState::Cancelled)]),
            (exited(1), vec![done, wait(2, WaitState::TimedOut)]),
        ] {
            let inputs = replayed(replay);
            assert_eq!(said(inputs.clone(), &waits, REPLAY).1, Move::Exit);
            assert_eq!(said(inputs, &waits, NEW).1, reported(None), "{waits:?}");
        }
    }

    #[test]
    fn an_investigations_answer_ends_a_run_of_the_landed_course_with_no_step() {
        let done = [wait(1, WaitState::Completed)];
        let late = [wait(1, WaitState::TimedOut)];
        for document in [
            r#"{"act":"cause","file":"b.rs","function":"f","cause":"c","quote":"timer never advanced"}"#,
            r#"{"act":"same","finding":"000000000005000000000000000000ab","quote":"timer never advanced"}"#,
            r#"{"act":"none"}"#,
        ] {
            assert!(super::check(TurnEnd::EndTurn, document.as_bytes()).is_ok());
            for (replay, waits) in [(None, &[][..]), (exited(1), &done), (None, &late)] {
                let (mut course, step) = said(replayed(replay), waits, document);
                assert_eq!(step, Move::Exit, "{document}");
                assert_eq!(course.next(refused(RunRefusal::Denied)), Move::Exit);
            }
        }
    }

    #[test]
    fn a_build_outside_the_grammar_is_judged_with_no_replay() {
        let mut inputs = bundle().unwrap();
        let bundle = inputs.bundle.as_mut().unwrap();
        bundle.observed.build = "an atlas".into();
        let observed = bundle.observed.clone();
        let (build, seed, invariant) = (&observed.build, observed.seed, &observed.invariant);
        let found = tod_core::ports::failure_bundles::finding(build, seed, invariant).unwrap();
        bundle.finding = found;
        let report = Judgment::New {
            v: FORM,
            delivery: delivery(),
            finding: found,
            observed,
            reproduction: None,
            suspected_cause: None,
        };
        for (document, expected) in [(REPLAY, Move::Exit), (NEW, requests("report", &report))] {
            let mut course = Triage::new(destination(), Some(inputs.clone()));
            let step = course.next(context(Serves::Finding(found), &[], &[event(1)]));
            assert!(matches!(step, Move::Ask(RunRequest::Read(_))), "{step:?}");
            assert_eq!(course.next(refused(RunRefusal::Denied)), Move::Session);
            assert_eq!(course.next(ended(document)), expected, "{document}");
        }
    }

    #[test]
    fn a_bundle_whose_finding_is_not_the_one_of_its_fields_ends_the_run() {
        let changes: [fn(&mut Observed); 3] = [
            |observed| observed.build = "atlas-42".into(),
            |observed| observed.seed = 8,
            |observed| observed.invariant = "login_hangs".into(),
        ];
        for change in changes {
            let mut inputs = bundle().unwrap();
            change(&mut inputs.bundle.as_mut().unwrap().observed);
            let step = woken(Some(inputs.clone()), &[], &[event(1)]);
            assert_eq!(step, Move::Exit, "{inputs:?}");
        }
    }

    #[test]
    fn a_failed_exit_is_the_reports_reproduction_and_admits_no_second_replay() {
        let waits = [wait(1, WaitState::Completed)];
        for exit in [1, 255] {
            let (job, event) = (job(1), event(9));
            let step = said(replayed(exited(exit)), &waits, NEW).1;
            assert_eq!(step, reported(Some(Replay { job, event, exit })));
            let step = said(replayed(exited(exit)), &waits, REPLAY).1;
            assert_eq!(step, Move::Exit);
        }
        let judged = said(replayed(exited(1)), &waits, r#"{"act":"quiet"}"#).1;
        assert_eq!(judged, quiet(Ground::Judged));
    }

    #[test]
    fn a_completed_wait_whose_result_was_not_read_ends_the_run_ahead_of_the_report() {
        let waits = [wait(2, WaitState::Completed)];
        for replay in [None, exited(1), Some(Outcome::Untyped(job(1)))] {
            let (mut course, step) = woken_beside(replayed(replay), &[], &waits, &[event(1)]);
            assert_eq!(step, Move::Exit);
            assert_eq!(course.next(refused(RunRefusal::Denied)), Move::Exit);
        }
    }

    #[test]
    fn a_session_cut_at_the_call_cap_ends_the_run_and_plain_has_no_cap() {
        assert_eq!(behind_a_session(Event::Cut).1, Move::Exit);
        assert_eq!(reading().call_cap(), Some(32));
        let mut plain = Plain::default();
        assert_eq!(plain.call_cap(), None);
        let wake = context(Serves::Goal, &[], &[event(1)]);
        assert_eq!(plain.next(wake), Move::Session);
        assert_eq!(plain.next(ended(REPLAY)), Move::Exit);
    }

    #[cfg(all(feature = "intake-spool", feature = "destination-file"))]
    #[test]
    fn a_session_of_the_most_calls_fits_the_turn_cap_of_the_service() {
        let turns = super::SESSION_CALLS_MAX + 4;
        let most = crate::serve::run::LIMITS.turns;
        assert!(
            turns <= most,
            "the calls, a context, a read, a judgment and a finish"
        );
    }

    #[test]
    fn a_confirmed_row_at_another_id_answers_no_request_of_the_course() {
        let report = row("report", task_id(7), OperationState::Confirmed);
        let suppression = row(&verdict(), task_id(7), OperationState::Confirmed);
        let held = reply(RunReply::Record(Record::Operation(suppression.clone())));
        assert_eq!(reading().next(held), Move::Exit);
        for (document, other) in [(r#"{"act":"quiet"}"#, &report), (NEW, &suppression)] {
            let mut course = behind_a_session(ended(document)).0;
            let answer = reply(RunReply::Effect(other.id, OperationState::Confirmed));
            assert_eq!(course.next(answer), Move::Exit, "{document}");
        }
        let own = intent("report");
        let mut course =
            woken_beside(intended(&own), std::slice::from_ref(&own), &[], &[event(1)]).0;
        let answer = reply(RunReply::Effect(suppression.id, OperationState::Confirmed));
        assert_eq!(course.next(answer), Move::Exit);
    }
}
