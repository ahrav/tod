use std::ops::Range;
use std::sync::{Arc, Mutex, mpsc};

use tod::operator;
use tod::serve::agent::{self, WINDOW_MS};
use tod::serve::layout::SINK;
use tod::serve::run::{LIMITS, Stepped, Stepper, Woke};
use tod::serve::wire::{Wired, service_ports};
use tod_core::ports::clock::Clock;
use tod_core::ports::model_access::{ModelAccess, ModelRecovery};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
use tod_core::records::{DestinationId, EffectKind, EventId, SourceId, Task, TaskState, Timestamp};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, RESTART_BOUND, Step, StepEnd};
use tod_kernel::{EndCause, PassKind, RequestKind, Turn};

use crate::calls::forwarded;
use crate::configured::{self, BODY, Client, Door, PRICE_IN, PRICE_OUT, UNITS};
use crate::deliveries::{gained, sent};
use crate::replay::EMPTY;
use crate::support::{self, Case, Log, START, StoreClock};

const ALPHA: &str = "p-e34aecf15fe84f1e11c304b7";
const BETA: &str = "p-f34aecf15fe84f1e11c304b7";
const LEN: usize = BODY.len();
const FINISHED: PassKind = PassKind::Ended(EndCause::Finished);
const GONE: PassKind = PassKind::Ended(EndCause::PeerGone);
const CALLED: PassKind = PassKind::Relayed(Turn {
    request: RequestKind::ProviderCall,
    refused: None,
    dispatched: false,
});

impl Clock for StoreClock {
    fn now(&self) -> Timestamp {
        Timestamp::from_millis(Self::now(self))
    }
}

/// Makes one call of each length, sends one report and finishes. It exits at a refusal.
struct Session(std::vec::IntoIter<usize>, Vec<EventId>);

impl ScriptedPeer for Session {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let report = EffectRequest::new(
            EffectKind::new("report").expect("a kind"),
            DestinationId::new("private").expect("a name"),
            Vec::new(),
        );
        PeerMove::Ask(match reply {
            None => RunRequest::WakeContext,
            Some(RunReply::Effect(..)) => {
                let events = std::mem::take(&mut self.1);
                RunRequest::CommitStep(Step::new(events, vec![], vec![], StepEnd::Finish))
            }
            Some(RunReply::Refused(_)) => return PeerMove::Exit,
            Some(reply) => {
                if let RunReply::WakeContext(context) = reply {
                    self.1.clone_from(&context.pending_events);
                }
                let call = |len| RunRequest::ProviderCall(format!("{BODY:<len$}").into_bytes());
                let call = self.0.next().map(call);
                call.unwrap_or(RunRequest::RequestEffect(report))
            }
        })
    }
}

struct World {
    clock: StoreClock,
    client: Client,
    model: Arc<dyn ModelAccess>,
    runner: Arc<InMemoryRunner>,
    stepper: Stepper,
    wired: Wired,
    case: Case,
}

impl World {
    /// One region admits `budget` units a window, and run `n` makes the calls of `runs[n]`.
    fn new(name: &str, budget: u64, runs: &[&[usize]]) -> Self {
        configured::close_inherited();
        let (case, clock) = (Case::new(name), StoreClock::at(START));
        let client = Client::new(&support::keys());
        let mut names = configured::names();
        names[5] = Some("region-a".into());
        names[6] = Some(budget.to_string().into());
        let agent = agent::judged(names.clone()).expect("the names stand");
        let (agent, account) = (agent.expect("an agent"), Arc::new(clock.clone()));
        let made = agent.made(|_| unreachable!(), client.program(), case.root(), account);
        let made = made.expect("the site makes its values");
        let wired = configured::wired_at(&case, &clock, names, configured::child("fixed"));
        let wired = wired.expect("the configured root wires");
        gained(&*wired.opened.records, ALPHA, 1);
        gained(&*wired.opened.records, BETA, 2);
        let (own, entropy) = (wired.clock.clone(), wired.entropy.clone());
        let mut ports = service_ports(&wired.opened, &wired.fixed, own, entropy);
        ports.model_access = made.model_access.clone();
        let runner = Arc::new(InMemoryRunner::default());
        let runs: Vec<_> = runs.iter().map(|lens| lens.to_vec()).collect();
        let runs = Mutex::new(runs.into_iter());
        runner.on_submit(Box::new(move |_| {
            let lens = runs.lock().expect("the runs").next().expect("a run");
            Box::new(Session(lens.into_iter(), Vec::new()))
        }));
        let listed = [ALPHA, BETA].map(|one| SourceId::new(one).expect("a source"));
        let (own, policy, room) = (runner.clone(), Some(made.policy), Some(made.room));
        let stepper = Stepper::for_projects(ports, own, policy, room, listed.into());
        Self {
            stepper: stepper.expect("a stepper"),
            clock,
            client,
            model: made.model_access,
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
        let found = (0..16).any(|_| self.did() == *last);
        assert!(found, "no pass reads {last:?}");
    }

    fn at(&mut self, at: u64) -> PassKind {
        self.clock.advance(START + at - self.clock.now());
        self.did()
    }

    /// Steps once each 5,000 ms of `span`, and once at its last millisecond.
    fn holds(&mut self, span: Range<u64>, did: &PassKind) {
        for at in span.clone().step_by(5_000).chain([span.end - 1]) {
            assert_eq!(self.at(at), *did, "{at}");
        }
    }

    fn rows(&self, kind: RecordKind) -> Vec<Record> {
        support::rows(&*self.wired.opened.records, kind)
    }

    fn tasks(&self) -> Vec<Task> {
        let mut tasks = support::tasks(&*self.wired.opened.records);
        tasks.sort_by_key(|task| task.created_at);
        tasks
    }

    fn refused(&self, seq: u64, refusal: RunRefusal) -> bool {
        let run = *self.runner.runs().last().expect("a run");
        let refused = RunEvent::Answered(seq, RunReply::Refused(refusal));
        self.runner.log(run).contains(&refused)
    }

    fn finish(self, reports: usize) {
        let sink = self.case.layout().data().join(SINK);
        let lines = std::fs::read_to_string(sink).expect("the sink");
        assert_eq!(lines.lines().count(), reports, "{lines}");
        drop((self.stepper, self.wired));
        self.client.finish();
        self.case.finish();
    }
}

/// Findings 386, 393, 403, 410, 411 and 415 of the seat on a second project: a waiting bundle lost its turns, each
/// inside a window that the busy project had filled.
#[test]
fn no_session_starts_while_the_window_is_full_and_the_neighbor_is_served_behind_it() {
    let mut world = World::new("start-room", 3 * UNITS - 1, &[&[LEN; 2], &[LEN], &[LEN]]);
    sent(&world.wired.producer, &[(ALPHA, "a")]);
    world.until(&FINISHED);
    for (at, source) in [(1, BETA), (2, ALPHA)] {
        sent(&world.wired.producer, &[(source, "b")]);
        assert_eq!(world.at(at), PassKind::Idle);
    }
    let (stood, entries) = (world.tasks(), world.rows(RecordKind::TraceEntry));
    assert_eq!(stood.len(), 3, "both deliveries are taken in");
    world.holds(5_000..WINDOW_MS, &PassKind::Idle);
    assert_eq!(world.tasks(), stood, "no grant is made and no count moves");
    assert_eq!(world.rows(RecordKind::TraceEntry), entries);
    assert_eq!(world.runner.runs().len(), 1, "no program starts");
    assert_eq!(world.at(WINDOW_MS), PassKind::Claimed);
    world.until(&FINISHED);
    let tasks = world.tasks();
    let (state, grants) = (tasks[1].state, tasks[1].fencing_token.get());
    assert_eq!((state, grants), (TaskState::Done, 1), "one grant");
    assert_eq!(tasks[2], stood[2], "the later task stands behind it");
    world.finish(2);
}

/// Findings 411, 412 and 413: a task at seven grants, and sessions that the window cut behind a paid call.
#[test]
fn a_second_call_waits_for_room_under_a_renewed_lease_and_is_charged_once() {
    let mut world = World::new("start-wait", UNITS, &[&[LEN; 2]]);
    assert_eq!(forwarded(&*world.model, 1), Ok(()));
    sent(&world.wired.producer, &[("triage", "a")]);
    assert_eq!(world.did(), PassKind::Idle);
    let records = &world.wired.opened.records;
    let mut task = world.tasks().remove(0);
    let row = records.get(&Record::Task(task.clone()).key());
    let version = row.expect("a read").expect("a task").version();
    task.grants_since_step = RESTART_BOUND - 1;
    let planted = Transaction::new().put(Record::Task(task), Expect::Version(version));
    records.commit(planted).expect("seven grants");
    assert_eq!(world.at(WINDOW_MS), PassKind::Claimed);
    world.until(&CALLED);
    world.holds(WINDOW_MS..2 * WINDOW_MS, &PassKind::Quiet);
    let now = Timestamp::from_millis(world.clock.now());
    assert!(world.tasks()[0].lease_expires_at > Some(now), "the lease");
    assert_eq!(world.at(2 * WINDOW_MS), CALLED);
    world.until(&FINISHED);
    let task = &world.tasks()[0];
    assert_eq!((task.state, task.grants_since_step), (TaskState::Done, 0));
    let [Record::Spend(spend)] = &world.rows(RecordKind::Spend)[..] else {
        panic!("one spend row");
    };
    let charge = 2 * (2 * PRICE_IN + 5 * PRICE_OUT);
    assert_eq!(
        (spend.settled.billionths(), &spend.holds[..]),
        (charge, &[][..])
    );
    world.finish(1);
}

/// Each call waits a window of its own while deliveries are taken in, and a start weighs the longest first call.
#[test]
fn each_call_waits_a_window_of_its_own_and_a_shorter_first_call_lowers_no_weight() {
    let runs: [&[usize]; 2] = [&[LEN + 9], &[LEN, LEN + 18, LEN + 18]];
    let mut world = World::new("start-own-wait", 2 * UNITS + 18, &runs);
    sent(&world.wired.producer, &[("triage", "a"), (ALPHA, "b")]);
    world.until(&PassKind::Quiet);
    sent(&world.wired.producer, &[(BETA, "c")]);
    world.holds(0..WINDOW_MS, &PassKind::Quiet);
    assert_eq!(world.tasks().len(), 3, "the take-in goes on");
    assert_eq!(world.at(WINDOW_MS), CALLED);
    world.holds(WINDOW_MS..2 * WINDOW_MS, &PassKind::Quiet);
    assert_eq!(world.at(2 * WINDOW_MS), CALLED);
    world.until(&FINISHED);
    assert_eq!(world.did(), PassKind::Idle);
    world.finish(2);
}

#[test]
fn a_first_call_larger_than_any_before_it_waits_and_is_made() {
    let runs: [&[usize]; 2] = [&[LEN, LEN + 60], &[LEN + 50]];
    let mut world = World::new("start-larger", 3 * UNITS + 60, &runs);
    sent(&world.wired.producer, &[("triage", "a"), (BETA, "b")]);
    world.until(&FINISHED);
    assert_eq!(
        world.did(),
        PassKind::Claimed,
        "the longest first call fits"
    );
    world.until(&PassKind::Quiet);
    world.holds(0..WINDOW_MS, &PassKind::Quiet);
    assert_eq!(world.at(WINDOW_MS), CALLED);
    world.until(&FINISHED);
    world.finish(2);
}

#[test]
fn a_call_that_no_window_holds_is_refused_at_once_and_weighs_on_no_start() {
    let runs: [&[usize]; 2] = [&[LEN + 11], &[LEN, LEN + 11]];
    let mut world = World::new("start-over", UNITS + 10, &runs);
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&GONE);
    assert!(world.refused(2, RunRefusal::Invalid));
    assert_eq!(forwarded(&*world.model, 1), Ok(()));
    world.holds(0..WINDOW_MS, &PassKind::Idle);
    assert_eq!(world.at(WINDOW_MS), PassKind::Claimed);
    world.until(&GONE);
    assert!(
        world.refused(3, RunRefusal::Invalid),
        "beside a full window"
    );
    assert_eq!(world.tasks()[0].grants_since_step, 2);
    world.finish(0);
}

#[test]
fn a_call_at_the_end_of_its_wait_and_one_that_the_provider_refuses_each_count() {
    let back_off = RunRefusal::Recover(ModelRecovery::BackOff);
    for (seq, name) in [(2, "start-refused"), (3, "start-wait-end")] {
        let mut world = World::new(name, UNITS, &[&[LEN; 2]]);
        sent(&world.wired.producer, &[("triage", "a")]);
        if seq == 2 {
            let refusal = r#"{"Code":"ThrottlingException","Message":"m"}"#;
            let script =
                format!("#!/bin/sh\n/bin/cat > /dev/null\necho '{refusal}' >&2\nexit 254\n");
            std::fs::write(world.client.program(), script).expect("a refusal");
        } else {
            world.until(&CALLED);
            world.holds(0..WINDOW_MS, &PassKind::Quiet);
            world.clock.advance(1);
            assert_eq!(forwarded(&*world.model, 1), Ok(()), "another call");
        }
        world.until(&GONE);
        assert!(world.refused(seq, back_off), "{name}");
        assert_eq!(world.tasks()[0].grants_since_step, 1, "{name}");
        world.finish(0);
    }
}

/// The runbook reads `leases_held` 0 within 60 s behind a pause.
#[test]
fn a_pause_ends_the_wait_of_a_call() {
    let mut world = World::new("start-wait-pause", UNITS, &[&[LEN; 2]]);
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&PassKind::Quiet);
    let opened = &world.wired.opened;
    let ports = operator::ports(opened.records.clone(), opened.blobs.clone());
    operator::pause(&ports).expect("the pause commits");
    world.until(&GONE);
    assert!(world.refused(3, RunRefusal::Denied));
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
            Some(0) => door.accept(EMPTY),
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
    let names = configured::names();
    let status = configured::entry(case.root(), host, &client.program(), names);
    assert_eq!(status, 0);
    let ended = |cause| {
        let end = |step: &Stepped| matches!(step, Stepped::Passed(pass) if pass.did == PassKind::Ended(cause));
        log.steps().iter().filter(|step| end(step)).count()
    };
    assert_eq!([EndCause::Deadline, EndCause::PeerGone].map(ended), [1, 0]);
    assert_eq!(client.read("calls").lines().count(), 2);
    let tasks = support::tasks(&support::open_records(&case.layout(), &clock));
    assert_eq!(tasks[0].grants_since_step, 1);
    client.finish();
    case.finish();
}
