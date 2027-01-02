use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use tod::serve::agent::{self, WINDOW_MS};
use tod::serve::run::{LIMITS, Stepped, Stepper, Woke};
use tod::serve::wire::{Wired, service_ports};
use tod::session::Settings;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::model_access::ModelRecovery;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::records::{
    CancelRule, CorrelationId, DestinationId, EffectKind, EventId, Key, SourceId, Task, TaskState,
    Timestamp, Trigger,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, RESTART_BOUND, Step, StepEnd, WaitRequest};
use tod_kernel::{EndCause, Look, PassKind, RequestKind, Turn};

use crate::calls::forwarded;
use crate::configured::{self, ANSWER, BODY, Client, Door, PRICE_IN, PRICE_OUT};
use crate::crossing::BUNDLE;
use crate::deliveries::{gained, sent};
use crate::support::{self, Case, Log, START, StoreClock};

#[path = "ended_session.rs"]
mod ended_session;
#[path = "over_quote.rs"]
mod over_quote;

const ALPHA: &str = "p-e34aecf15fe84f1e11c304b7";
const BETA: &str = "p-91f7cf5e76b86afaf1a0b29a";
const LEN: usize = BODY.len();
/// The bytes of `ANSWER` ahead of its counts.
const SPOKEN: &[u8] = ANSWER.as_bytes().split_at(66).0;
const UNITS: u64 = configured::UNITS + 9;
const FINISHED: PassKind = PassKind::Ended(EndCause::Finished);
const GONE: PassKind = PassKind::Ended(EndCause::PeerGone);
const CALLED: PassKind = PassKind::Relayed(Turn {
    request: RequestKind::ProviderCall,
    refused: None,
    dispatched: false,
});

/// In a run's list, `OPEN` registers a wait that ends at 5,000 ms, and `PARK` parks the task on that wait.
const OPEN: usize = 0;
const PARK: usize = 1;

/// The calls of each run.
type Runs = &'static [&'static [usize]];

/// Makes one call of each length, reports its events and finishes. It exits at a refusal and at a foreign answer.
struct Session(std::slice::Iter<'static, usize>, Vec<EventId>);

impl ScriptedPeer for Session {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let Some(RunReply::WakeContext(context)) = reply {
            self.1.clone_from(&context.pending_events);
        }
        let report = EffectRequest::new(
            EffectKind::new("report").expect("a kind"),
            DestinationId::new("private").expect("a name"),
            format!("{:?}", self.1).into_bytes(),
        );
        let end = Timestamp::from_millis(START + 5_000);
        let id = CorrelationId::mint(end, 7).expect("an id");
        let wait = WaitRequest::new(id, Trigger::CompletionEvent, end, CancelRule::WithTask);
        let step =
            |waits, end| RunRequest::CommitStep(Step::new(self.1.clone(), waits, vec![], end));
        PeerMove::Ask(match reply {
            None => RunRequest::WakeContext,
            Some(RunReply::Effect(..)) => step(vec![], StepEnd::Finish),
            Some(RunReply::Refused(_)) => return PeerMove::Exit,
            Some(RunReply::Model(answer)) if !answer.starts_with(SPOKEN) => return PeerMove::Exit,
            Some(_) => match self.0.next() {
                None => RunRequest::RequestEffect(report),
                Some(&OPEN) => RunRequest::RegisterWait(wait),
                Some(&PARK) => step(vec![wait], StepEnd::Park),
                Some(len) => RunRequest::ProviderCall(format!("{BODY:<len$}").into_bytes()),
            },
        })
    }
}

/// `clock` is the store's, and `account` the clock of the model access adapter.
struct World {
    clock: StoreClock,
    account: Arc<InMemoryClock>,
    client: Client,
    made: agent::Made,
    /// Set once a call was looked at with no room.
    waits: Arc<AtomicBool>,
    runner: Arc<InMemoryRunner>,
    stepper: Stepper,
    wired: Wired,
    case: Case,
}

type Kept = (Case, StoreClock, Arc<InMemoryClock>, Client, Wired);

fn names(budget: u64) -> agent::Names {
    let mut names = configured::names();
    (names[5], names[6]) = (Some("region-a".into()), Some(budget.to_string().into()));
    names
}

impl World {
    /// A region admits `budget` units a window, at a framing 9 above the service's. Run `n` makes the calls `runs[n]`.
    fn new(name: &str, budget: u64, runs: Runs) -> Self {
        Self::hosting(name, budget, runs, None)
    }

    /// With `settings` each run is the built peer over the built link.
    fn hosting(name: &str, budget: u64, runs: Runs, settings: Option<Settings>) -> Self {
        configured::close_inherited();
        let (case, clock) = (Case::new(name), StoreClock::at(START));
        let client = Client::new(&support::keys());
        let account = Arc::new(InMemoryClock::new(Timestamp::from_millis(START)));
        let wired = configured::wired_at(&case, &clock, names(budget), configured::child("fixed"));
        let wired = wired.expect("the configured root wires");
        gained(&*wired.opened.records, ALPHA, 1);
        gained(&*wired.opened.records, BETA, 2);
        Self::over(
            (case, clock, account, client, wired),
            budget,
            runs,
            settings,
        )
    }

    /// A further start's own parts, over what stands: the adapter, the kernel and the worker. The files stay open.
    fn restarted(self, budget: u64, runs: Runs) -> Self {
        drop((self.stepper, self.made));
        let kept = (self.case, self.clock, self.account, self.client, self.wired);
        Self::over(kept, budget, runs, None)
    }

    fn over(
        (case, clock, account, client, wired): Kept,
        budget: u64,
        runs: Runs,
        settings: Option<Settings>,
    ) -> Self {
        configured::close_inherited();
        let agent = agent::judged(names(budget)).expect("the names stand");
        let mut agent = agent.expect("an agent");
        agent.values.framing += 9;
        let (program, own, hosted) = (client.program(), account.clone(), settings.is_some());
        let stores = (wired.opened.records.clone(), wired.opened.blobs.clone());
        let launch = move |id| {
            let settings = settings.as_ref().expect("a hosted session");
            let stores = (&*stores.0 as _, &*stores.1 as _);
            Ok(ended_session::launch(settings, stores, id))
        };
        let made = agent.made(launch, program, case.root(), own);
        let made = made.expect("the site makes its values");
        let (own, entropy) = (wired.clock.clone(), wired.entropy.clone());
        let mut ports = service_ports(&wired.opened, &wired.fixed, own, entropy);
        ports.model_access = made.model_access.clone();
        let runner = Arc::new(InMemoryRunner::default());
        let runs = Mutex::new(runs.iter());
        runner.on_submit(Box::new(move |_| {
            let lens = runs.lock().expect("the runs").next().expect("a run");
            Box::new(Session(lens.iter(), Vec::new()))
        }));
        let listed = [ALPHA, BETA].map(|one| SourceId::new(one).expect("a source"));
        let waits = Arc::new(AtomicBool::new(false));
        let (seen, room) = (waits.clone(), made.room.clone());
        let look: Look = Arc::new(move |len, end| {
            let (call, full) = (end.is_some(), room(len, end));
            seen.fetch_or(call && full, Ordering::SeqCst);
            full
        });
        let policy = Some((made.policy.clone(), Some(look)));
        let own = made.runner.clone();
        let runs_by = if hosted { own } else { runner.clone() };
        let stepper = Stepper::for_projects(ports, runs_by, policy, listed.into());
        Self {
            stepper: stepper.expect("a stepper"),
            clock,
            account,
            client,
            made,
            waits,
            runner,
            wired,
            case,
        }
    }

    fn did(&mut self) -> PassKind {
        match self.stepper.step() {
            Stepped::Passed(pass) => pass.did,
            other => panic!("no pass: {other:?}"),
        }
    }

    fn until(&mut self, last: &PassKind) {
        assert!((0..16).any(|_| self.did() == *last), "no {last:?}");
    }

    fn at(&mut self, at: u64) -> PassKind {
        let by = START + at - self.clock.now();
        self.clock.advance(by);
        self.account.advance(by);
        self.did()
    }

    /// Steps each 5,000 ms of `span` and at its last millisecond. No step moves `marks`, and a quiet one has a lease.
    fn holds(&mut self, span: Range<u64>, did: &PassKind) {
        let marks = self.marks();
        for at in span.clone().step_by(5_000).chain([span.end - 1]) {
            assert_eq!(self.at(at), *did, "{at}");
            let now = Some(Timestamp::from_millis(START + at));
            let live = (self.tasks().iter()).any(|task| task.lease_expires_at > now);
            assert!(live || *did == PassKind::Idle, "{at}");
            assert_eq!(self.marks(), marks, "{at}");
        }
    }

    fn tasks(&self) -> Vec<Task> {
        let mut tasks = support::tasks(&*self.wired.opened.records);
        tasks.sort_by_key(|task| task.created_at);
        tasks
    }

    /// The version of each task's row, in the order of `tasks`.
    fn versions(&self) -> Vec<u64> {
        let keys = self.tasks().into_iter().map(|task| Key::Task(task.id));
        let rows = keys.map(|key| self.wired.opened.records.get(&key).expect("a read"));
        rows.map(|row| row.expect("a row").version()).collect()
    }

    /// Trace entries, the spend with its rows' versions, calls of the client, and each task's token beside its grants.
    fn marks(&self) -> (usize, Vec<(u64, Record)>, usize, Vec<u64>) {
        let calls = self.client.read("calls").lines().count();
        let rows = |kind| self.wired.opened.records.scan(kind).expect("a scan");
        let (entries, spent) = (rows(RecordKind::TraceEntry), rows(RecordKind::Spend));
        let spent = (spent.iter()).map(|row| (row.version(), row.record().clone()));
        let grants = |task: &Task| [task.fencing_token.get(), task.grants_since_step.into()];
        let grants = self.tasks().iter().flat_map(grants).collect();
        (entries.len(), spent.collect(), calls, grants)
    }

    fn log(&self) -> Vec<RunEvent> {
        self.runner.log(*self.runner.runs().last().expect("a run"))
    }

    fn refused(&self, seq: u64, refusal: RunRefusal) -> bool {
        let refused = RunEvent::Answered(seq, RunReply::Refused(refusal));
        self.log().contains(&refused)
    }

    fn finish(self, reports: usize) -> String {
        let sink = self.case.layout().data().join(tod::serve::layout::SINK);
        let lines = std::fs::read_to_string(sink).expect("the sink");
        let found = (lines.lines().count(), lines.matches('\n').count());
        assert_eq!(found, (reports, reports), "whole lines: {lines}");
        drop((self.stepper, self.made, self.wired));
        self.client.finish();
        self.case.finish();
        lines
    }
}

/// Findings 386, 393, 403, 410, 411 and 415 of the seat on a second project: a waiting bundle lost its turns, each
/// inside a window that the busy project had filled. The busy project's own parked task wakes in that window.
#[test]
fn no_session_starts_while_the_window_is_full_and_the_neighbor_is_served_behind_it() {
    let mut world = World::new("start-room", 3 * UNITS - 1, &[&[LEN, LEN, PARK], &[LEN]]);
    world.stepper.list_projects().expect("two sound projects");
    sent(&world.wired.producer, &[(ALPHA, "a")]);
    world.until(&PassKind::Ended(EndCause::Parked));
    let bundle = tod::triage::route::route(BUNDLE.as_bytes()).expect("a routed post");
    let beta = SourceId::new(BETA).expect("a source");
    let posted = world.wired.producer.append(&beta, &bundle.arrival);
    posted.expect("the append");
    assert_eq!(world.at(1), PassKind::Idle);
    let (stood, versions) = (world.tasks(), world.versions());
    assert_eq!(versions[1..], [1], "the bind alone wrote the bundle's task");
    world.holds(5_000..WINDOW_MS, &PassKind::Idle);
    let woken = world.tasks();
    assert_eq!(woken[1], stood[1], "no grant is made and no count moves");
    assert_eq!(woken[0].state, TaskState::Pending, "its wait ended");
    assert_eq!(world.versions(), [versions[0] + 1, 1], "by one write");
    assert_eq!(world.runner.runs().len(), 1, "no program starts");
    assert_eq!(world.at(WINDOW_MS), PassKind::Claimed);
    world.until(&FINISHED);
    let tasks = world.tasks();
    let (state, grants) = (tasks[1].state, tasks[1].fencing_token.get());
    assert_eq!((state, grants), (TaskState::Done, 1), "one grant");
    assert_eq!(tasks[0], woken[0], "the later task stands behind it");
    let mut events = support::events(&*world.wired.opened.records);
    events.retain(|event| event.task == Some(tasks[1].id));
    let own = (events[0].delivery_id.source(), events[0].delivery_id.key());
    assert_eq!((own.0, own.1.as_str()), (&beta, "d-1"));
    let own = support::hex(format!("{:?}", [events[0].id]).as_bytes());
    let own = format!(r#","payload":"{own}","#);
    assert!(world.finish(1).contains(&own), "the bundle's own report");
}

/// Findings 411, 412 and 413: a task at seven grants, and sessions that the window cut behind a paid call.
#[test]
fn a_second_call_waits_for_room_under_a_renewed_lease_and_is_charged_once() {
    let mut world = World::new("start-wait", UNITS, &[&[LEN; 2]]);
    assert_eq!(forwarded(&world.made, 1), Ok(()));
    sent(&world.wired.producer, &[("triage", "a")]);
    assert_eq!(world.did(), PassKind::Idle);
    let records = &world.wired.opened.records;
    let (mut task, version) = (world.tasks().remove(0), world.versions()[0]);
    task.grants_since_step = RESTART_BOUND - 1;
    let planted = Transaction::new().put(Record::Task(task), Expect::Version(version));
    records.commit(planted).expect("seven grants");
    assert_eq!(world.at(WINDOW_MS), PassKind::Claimed);
    world.until(&CALLED);
    let ahead = world.marks();
    assert_eq!(ahead.3, [1, RESTART_BOUND.into()], "the eighth grant");
    world.holds(WINDOW_MS..2 * WINDOW_MS, &PassKind::Quiet);
    assert_eq!(world.at(2 * WINDOW_MS), CALLED);
    let made = world.marks();
    assert_eq!((made.0, made.2), (ahead.0 + 2, ahead.2 + 1), "one call");
    assert_eq!(made.3, ahead.3, "the grant counts to the step");
    world.until(&FINISHED);
    let task = &world.tasks()[0];
    assert_eq!((task.state, task.grants_since_step), (TaskState::Done, 0));
    let [(_, Record::Spend(spend))] = &world.marks().1[..] else {
        panic!("one spend row");
    };
    let charge = 2 * (2 * PRICE_IN + 5 * PRICE_OUT);
    assert_eq!((spend.settled.billionths(), spend.holds.len()), (charge, 0));
    world.finish(1);
}

/// Each call waits a window of its own while deliveries are taken in, and a start weighs the longest first call.
#[test]
fn each_call_waits_a_window_of_its_own_and_a_shorter_first_call_lowers_no_weight() {
    let runs: &[&[usize]] = &[&[LEN + 9], &[LEN, LEN + 18, LEN + 18]];
    let mut world = World::new("start-own-wait", 2 * UNITS + 18, runs);
    sent(&world.wired.producer, &[("triage", "a"), (ALPHA, "b")]);
    world.until(&PassKind::Quiet);
    sent(&world.wired.producer, &[(BETA, "c")]);
    assert_eq!(world.at(5_000), PassKind::Quiet);
    assert_eq!(world.tasks().len(), 3, "the take-in goes on");
    world.holds(5_000..WINDOW_MS, &PassKind::Quiet);
    assert_eq!(world.at(WINDOW_MS), CALLED);
    world.holds(WINDOW_MS..2 * WINDOW_MS, &PassKind::Quiet);
    assert_eq!(world.at(2 * WINDOW_MS), CALLED);
    world.until(&FINISHED);
    assert_eq!(world.did(), PassKind::Idle);
    world.finish(2);
}

/// The call that fills the region is 40,000 ms older than the call that waits, so room comes at the older one's hour.
#[test]
fn a_first_call_larger_than_any_before_it_waits_and_is_made() {
    let runs: &[&[usize]] = &[&[LEN, LEN + 60], &[LEN + 50]];
    let mut world = World::new("start-larger", 3 * UNITS + 60, runs);
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&FINISHED);
    sent(&world.wired.producer, &[(BETA, "b")]);
    assert_eq!(world.at(40_000), PassKind::Claimed, "the longest fits");
    world.until(&PassKind::Quiet);
    world.holds(40_000..WINDOW_MS, &PassKind::Quiet);
    assert_eq!(world.at(WINDOW_MS), CALLED);
    world.until(&FINISHED);
    let bodies = [LEN, LEN + 60, LEN + 50].map(|len| format!("{BODY:<len$}"));
    assert_eq!(world.client.read("bodies"), bodies.concat(), "each once");
    world.finish(2);
}

#[test]
fn a_call_that_no_window_holds_is_refused_at_once_and_a_start_waits_for_an_empty_region() {
    const OVER: usize = LEN + UNITS as usize + 11;
    let mut world = World::new("start-over", 2 * UNITS + 10, &[&[OVER], &[LEN, LEN, OVER]]);
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&GONE);
    assert!(world.refused(2, RunRefusal::Invalid));
    assert_eq!(forwarded(&world.made, 1), Ok(()), "a part of the region");
    world.holds(0..WINDOW_MS, &PassKind::Idle);
    assert_eq!(world.at(WINDOW_MS), PassKind::Claimed);
    world.until(&GONE);
    assert!(world.refused(4, RunRefusal::Invalid), "no room is left");
    assert_eq!(world.tasks()[0].grants_since_step, 2);
    world.finish(0);
}

#[test]
fn a_call_that_the_provider_refuses_counts() {
    let mut world = World::new("start-refused", UNITS, &[&[LEN; 2]]);
    sent(&world.wired.producer, &[("triage", "a")]);
    let refusal = r#"{"Code":"ThrottlingException","Message":"m"}"#;
    let script = format!("#!/bin/sh\n/bin/cat > /dev/null\necho '{refusal}' >&2\nexit 254\n");
    std::fs::write(world.client.program(), script).expect("a refusal");
    world.until(&GONE);
    assert!(world.refused(2, RunRefusal::Recover(ModelRecovery::BackOff)));
    assert_eq!(world.tasks()[0].grants_since_step, 1);
    world.finish(0);
}

/// Another caller takes the room ahead of each look. The wait ends one window behind its first look, by the account.
#[test]
fn a_call_at_the_end_of_its_wait_gets_the_landed_refusal_and_its_grant_counts() {
    let mut world = World::new("start-end", 2 * UNITS, &[&[LEN; 2]]);
    assert_eq!(forwarded(&world.made, 1), Ok(()));
    sent(&world.wired.producer, &[("triage", "a")]);
    assert_eq!(world.at(40_000), PassKind::Claimed);
    world.until(&PassKind::Quiet);
    for (id, span) in [(2, 40_000..WINDOW_MS), (3, WINDOW_MS..WINDOW_MS + 40_000)] {
        world.holds(span, &PassKind::Quiet);
        world.clock.advance(1);
        world.account.advance(1);
        assert_eq!(forwarded(&world.made, id), Ok(()), "the other caller");
    }
    let (_, spent, calls, _) = world.marks();
    world.until(&GONE);
    assert!(world.refused(3, RunRefusal::Recover(ModelRecovery::BackOff)));
    let marks = world.marks();
    assert_eq!((marks.2, &marks.1[0].1), (calls, &spent[0].1), "no charge");
    assert_eq!(world.tasks()[0].grants_since_step, 1);
    world.finish(0);
}

/// The store's clock alone is set forward. The call waits on for the account's room, and the next one to the run's end.
#[test]
fn a_call_waits_past_a_step_of_the_host_s_clock_and_ends_unanswered_at_the_limit_of_its_run() {
    let mut world = World::new("start-step", UNITS, &[&[LEN; 3]]);
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&PassKind::Quiet);
    world.clock.advance(WINDOW_MS);
    world.holds(WINDOW_MS..WINDOW_MS + 1, &PassKind::Quiet);
    world.account.advance(WINDOW_MS);
    assert_eq!(world.did(), CALLED);
    world.clock.advance(LIMITS.deadline_ms - WINDOW_MS - 1);
    world.holds(LIMITS.deadline_ms - 1..LIMITS.deadline_ms, &PassKind::Quiet);
    assert_eq!(world.log().last(), Some(&RunEvent::Asked(4)), "no answer");
    world.clock.advance(1);
    assert_eq!(world.did(), PassKind::Ended(EndCause::Deadline));
    assert_eq!(world.marks().2, 2, "each call with room is made once");
    assert_eq!(world.tasks()[0].grants_since_step, 1);
    world.finish(0);
}

#[test]
fn a_call_that_an_open_wait_of_its_run_refuses_is_refused_at_once_in_a_full_window() {
    let mut world = World::new("start-open", 2 * UNITS - 1, &[&[OPEN, LEN]]);
    assert_eq!(forwarded(&world.made, 1), Ok(()));
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&GONE);
    assert!(world.refused(3, RunRefusal::Quiet));
    assert_eq!(world.marks().1, [], "no charge and no hold");
    world.finish(0);
}

/// The runbook reads `leases_held` 0 within 60 s behind a pause.
#[test]
fn a_pause_ends_the_wait_of_a_call() {
    let mut world = World::new("start-wait-pause", UNITS, &[&[LEN; 2]]);
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&PassKind::Quiet);
    support::pause(&world.case.layout(), &world.clock);
    world.did();
    assert!(world.refused(3, RunRefusal::Denied), "at the next pass");
    world.until(&GONE);
    world.finish(0);
}

#[test]
fn a_service_s_third_call_in_one_window_waits_to_the_limit_of_its_run() {
    let (case, clock) = (Case::new("start-third"), StoreClock::at(START));
    let (keys, log) = (support::keys(), Log::default());
    let (client, door) = (Client::new(&keys), Door::new(&keys));
    let ((wake, woken), time, mut waits) = (mpsc::channel(), clock.clone(), 0..6);
    let wait = Box::new(move |_| {
        match waits.next() {
            Some(0) => door.accept(crate::replay::EMPTY),
            Some(5) => time.advance(LIMITS.deadline_ms),
            Some(_) => {}
            None => return Woke::Done,
        }
        // The post, the context and each of the three calls give one word.
        if waits.start < 6 {
            woken.recv().expect("a word");
        }
        Woke::Again
    });
    let mut host = support::host(&clock, wait, log.stops());
    host.wake = Arc::new(move || {
        let _ = wake.send(());
    });
    host.on_launch = configured::child("calls 3");
    let status = configured::entry(case.root(), host, &client.program(), configured::names());
    assert_eq!(status, 0);
    let count = |did: PassKind| {
        let did = |step: &Stepped| matches!(step, Stepped::Passed(pass) if pass.did == did);
        log.steps().iter().filter(|step| did(step)).count()
    };
    let ends = [CALLED, PassKind::Ended(EndCause::Deadline), GONE];
    assert_eq!(ends.map(count), [2, 1, 0]);
    assert_eq!(client.read("calls").lines().count(), 2);
    let tasks = support::tasks(&support::open_records(&case.layout(), &clock));
    assert_eq!(tasks[0].grants_since_step, 1);
    client.finish();
    case.finish();
}
