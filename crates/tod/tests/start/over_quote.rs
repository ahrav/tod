use std::os::unix::{fs::PermissionsExt, process::ExitStatusExt};

use tod::serve::agent::{FRAMING, MAX_OUTPUT, Values};
use tod_core::ports::model_access::ModelFault;
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    AlertKind, Authority, Budget, CompartmentId, ContentHash, Cost, ModelVersion, PayloadRef,
    RunId, Scope, ScopeId, Serves, TaskId, WorkerId,
};
use tod_core::verbs::{LEASE_TERM_MS, ModelOutcome, ModelPolicy, ProviderPolicy};
use tod_kernel::{DenialKind, Kernel, KernelError};
use tod_model_cli::{Ending, Exchange, ModelCli};

use super::*;

/// The quote of a call of `BODY` at `factor` tokens a byte.
fn quote(factor: u64) -> u64 {
    (factor * LEN as u64 + FRAMING) * PRICE_IN + u64::from(MAX_OUTPUT) * PRICE_OUT
}

/// An answer to `BODY` whose counts price at the quote under `framing`, or at `above` = 1 more.
fn counted(framing: u64, above: u64) -> String {
    let (input, output) = (3 * LEN as u64 + framing + 5 * above, 2_000 - 2 * above);
    let own = format!(r#""input_tokens":{input},"output_tokens":{output}"#);
    ANSWER.replace(r#""input_tokens":2,"output_tokens":5"#, &own)
}

fn answers(client: &Client, from: &str, to: &str) {
    let script = std::fs::read_to_string(client.program()).expect("the client's script");
    std::fs::write(client.program(), script.replace(from, to)).expect("the client's script");
}

type Inside = Option<Box<dyn FnOnce() + Send>>;
type Call = Box<dyn FnOnce(bool) -> Result<ModelOutcome, KernelError> + Send>;

/// The first attempt runs the hook inside its send.
#[derive(Clone, Default)]
struct Hooked(Arc<Mutex<Inside>>);

impl tod_model_cli::Client for Hooked {
    fn attempt(&self, _: &str, _: &ModelVersion, _: &[u8]) -> Exchange {
        let inside = self.0.lock().expect("the hook").take();
        inside.into_iter().for_each(|call| call());
        Exchange {
            ending: Ending::Exited(0),
            output: counted(FRAMING, 0).into_bytes(),
            error: None,
        }
    }
}

/// The calls of two kernels under one scope at `cap`, each in a begun run: `provider_call`, or `model_call` with `false`.
fn calls(ports: &Ports, cap: u64) -> [Call; 2] {
    let at = Timestamp::from_millis(0);
    let id = ScopeId::mint(at, 1).expect("an id");
    let (home, budget) = (CompartmentId::of(id), Cost::from_billionths(cap));
    let own = Authority::empty().with_read(home);
    let scope = Scope::new(id, own, Budget::capped_at(budget), home, at);
    crate::launch::put(&*ports.record_store, Record::Scope(scope));
    [1, 2].map(|draw| -> Call {
        let task = TaskId::mint(at, draw).expect("an id");
        let row = Record::Task(Task::new(task, Serves::Goal, id, home, at));
        crate::launch::put(&*ports.record_store, row);
        let kernel = Kernel::new(ports.clone(), WorkerId::mint(at, draw).expect("an id"));
        let lease = kernel.claim(task).expect("a lease");
        let run = RunId::mint(at, draw).expect("an id");
        kernel.begin_run(&lease, run, &[]).expect("a begun run");
        let (body, limit) = (BODY.as_bytes(), Cost::from_billionths(u64::MAX));
        let model = ModelVersion::new(configured::MODEL).expect("a model");
        let policy = ProviderPolicy::new(model.clone(), agent::version(b"", 0), MAX_OUTPUT);
        let prompted = ModelPolicy::new(model, agent::version(b"", 0), Vec::new(), MAX_OUTPUT);
        Box::new(move |forwards| match forwards {
            true => kernel.provider_call(&lease, run, &policy, body, limit),
            false => kernel.model_call(&lease, run, &prompted, body, limit),
        })
    })
}

/// The settled sum and the count of holds of the one spend row, the entries that hold `answer`, and the notes of a pause.
fn stands(records: &dyn RecordStore, answer: &str) -> (u64, [usize; 3]) {
    let rows = support::rows(records, RecordKind::Spend);
    let [Record::Spend(spend)] = &rows[..] else {
        panic!("one spend row: {rows:?}");
    };
    let answer = PayloadRef::Stored(ContentHash::of(answer.as_bytes()));
    let mut entries = support::rows(records, RecordKind::TraceEntry);
    entries.retain(|row| matches!(row, Record::TraceEntry(entry) if entry.payload_ref == answer));
    let notes = crate::intake_paths::alerts(records, AlertKind::Pause).len();
    let counts = [spend.holds.len(), entries.len(), notes];
    (spend.settled.billionths(), counts)
}

/// The form of the kernel's case `overlapping_provider_calls_at_the_cap_admit_one`, over the adapter that ships. The cap
/// holds two calls at a factor of 1 or 2 and one at 3.
#[test]
fn overlapping_calls_at_a_cap_admit_one_and_its_price_stays_under_the_cap() {
    let (client, mut ports) = (Hooked::default(), InMemoryPorts::new(0).ports());
    let agent = agent::judged(configured::names()).expect("the names stand");
    let agent = agent.expect("an agent");
    let values = Values {
        budget: u64::MAX,
        ..agent.values
    };
    let model = ModelCli::new(values, Box::new(client.clone()), ports.clock.clone());
    ports.model_access = Arc::new(model);
    let cap = 2 * quote(2);
    let [first, second] = calls(&ports, cap);
    let (send, inner) = mpsc::channel();
    let inside = move || send.send(second(true).map(drop)).expect("the case goes on");
    *client.0.lock().expect("the hook") = Some(Box::new(inside));
    let outcomes = [first(true).map(drop), inner.recv().expect("the second")];
    let admitted = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
    let (priced, (booked, _)) = (admitted as u64 * quote(3), stands(&*ports.record_store, ""));
    println!("cap={cap} admitted={admitted} priced={priced} booked={booked}");
    let denied = Err(KernelError::Denied(DenialKind::Budget));
    assert_eq!(outcomes, [Ok(()), denied]);
    assert!(booked == priced && priced <= cap);
}

/// The directory of the blobs takes no file at the answer and in the step behind it, so neither pause puts its text. A
/// step that finds the store paused is no pass.
#[test]
fn a_pause_that_does_not_commit_is_made_by_the_next_step_and_stands_over_two_windows() {
    let mut world = World::new("start-held", UNITS, &[&[LEN]]);
    let over = counted(FRAMING + 9, 1);
    answers(&world.client, ANSWER, &over);
    assert_eq!(world.did(), PassKind::Idle);
    let blobs = world.case.layout().data().join(tod::stores::BLOBS);
    let mode = |bits| std::fs::set_permissions(&blobs, std::fs::Permissions::from_mode(bits));
    mode(0o500).expect("no new file");
    let first = forwarded(&world.made, 1);
    let tried = (first, world.did(), forwarded(&world.made, 2));
    mode(0o700).expect("a new file");
    assert_eq!(tried, (Ok(()), PassKind::Idle, Err(ModelFault::Invalid)));
    assert_eq!(world.did(), PassKind::Idle, "no pause stands yet");
    sent(&world.wired.producer, &[("triage", "a")]);
    for _ in (0..=2 * WINDOW_MS).step_by(5_000) {
        world.clock.advance(5_000);
        world.account.advance(5_000);
        assert!(matches!(world.stepper.step(), Stepped::Paused(_)));
    }
    assert_eq!((world.runner.runs().len(), world.marks().2), (0, 1));
    answers(&world.client, &over, ANSWER);
    support::resume(&world.case.layout(), &world.clock);
    world.until(&FINISHED);
    assert_eq!(world.marks().2, 2, "a call is made");
    world.finish(1);
}

/// The line says that the service paused itself, so a pause that does not commit has none.
#[test]
fn a_line_is_said_once_its_pause_has_committed() {
    let case = Case::new("start-over-once");
    let name = "room::over_quote::a_pause_that_does_not_commit_is_made_by_the_next_step_and_stands_over_two_windows";
    let ran = support::rerun(name, "", case.root(), &[]);
    let ran = support::ran_with(ran, "the stepper", "");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}");
    assert_eq!(said.matches("the service paused itself").count(), 1);
    case.finish();
}

/// Each answer above its quote pauses the service, also one behind a resume with no restart.
#[test]
fn a_second_answer_above_its_quote_pauses_the_service_again() {
    let mut world = World::new("start-again", 2 * UNITS, &[]);
    answers(&world.client, ANSWER, &counted(FRAMING + 9, 1));
    for call in [1, 2] {
        assert_eq!(forwarded(&world.made, call), Ok(()));
        world.stepper.step();
        assert!(matches!(world.stepper.step(), Stepped::Paused(_)));
        support::resume(&world.case.layout(), &world.clock);
    }
    world.finish(0);
}

/// The first process is killed once its kernel has the answer, ahead of a further step. Its role names the port's call.
#[test]
fn a_service_that_dies_behind_an_answer_above_its_quote_starts_again_paused() {
    let name = "room::over_quote::a_service_that_dies_behind_an_answer_above_its_quote_starts_again_paused";
    let clock = StoreClock::at(START);
    if let Some((verb, client)) = support::role() {
        let root = tod::serve::layout::Layout::new(".".as_ref()).expect("the root");
        let mut ports = support::operator_ports(&root, &clock);
        configured::close_inherited();
        let agent = agent::judged(configured::names()).expect("the names stand");
        let (agent, own) = (agent.expect("an agent"), ports.clone());
        let (path, time) = (client[0].clone().into(), own.clock.clone());
        let made = agent.made(|_| unreachable!(), path, root.client(), time, own);
        ports.model_access = made.expect("the site makes its values").model_access;
        let [call, _] = calls(&ports, u64::MAX);
        call(verb == "forward").expect("an answer");
        crate::peer::kill9_self();
    }
    for (verb, answer) in [("forward", &*counted(FRAMING, 1)), ("call", "ok")] {
        let (case, names) = (Case::new("start-dies"), configured::names);
        let served = |phases| configured::served(&case, &clock, "calls 1", names(), phases);
        let client = served(Vec::new());
        answers(&client, ANSWER, &counted(FRAMING, 1));
        let path = client.program().display().to_string();
        let ran = support::rerun(name, verb, case.root(), &[&path]);
        let ran = support::ran_with(ran, "the service", "");
        assert_eq!(ran.status.signal(), Some(9), "{ran:?}");
        client.finish();
        let post = |door: &Door| door.accept(crate::replay::EMPTY);
        let client = served(vec![Box::new(post), Box::new(|_| {})]);
        assert_eq!(client.read("calls"), "", "{verb}: the second process");
        client.finish();
        let found = stands(&support::open_records(&case.layout(), &clock), answer);
        assert_eq!(found, (quote(3), [0, 1, 1]), "{verb}");
        case.finish();
    }
}

const FIRST: &str =
    "room::over_quote::the_first_answer_above_its_quote_pauses_the_service_over_a_restart";

/// The service runs in a process of its own, whose standard error the case reads whole.
#[test]
fn the_first_answer_above_its_quote_pauses_the_service_over_a_restart() {
    if support::role().is_none() {
        let case = Case::new("start-over-line");
        let command = support::rerun(FIRST, "over", case.root(), &[]);
        let ran = support::ran_with(command, "the service", "");
        assert!(ran.status.success(), "{ran:?}");
        let (input, quote) = (3 * LEN as u64 + FRAMING + 5, quote(3));
        let line = format!(
            "tod serve: an answer of {input} input tokens to a body of {LEN} bytes priced at {} billionths, above its quote of {quote}: the service paused itself, and tod resume ends the pause\n",
            quote + 1
        );
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        return case.finish();
    }
    let (case, clock) = (Case::new("start-over"), StoreClock::at(START));
    let (keys, log) = (support::keys(), Log::default());
    let client = Client::new(&keys);
    answers(&client, ANSWER, &counted(FRAMING, 1));
    let post = |door: &Door| door.accept(crate::replay::EMPTY);
    let wait = configured::wait(&keys, vec![Box::new(post), Box::new(|_| {})]);
    let mut host = support::host(&clock, wait, log.stops());
    host.on_launch = configured::child("calls 2");
    let status = configured::entry(case.root(), host, &client.program(), configured::names());
    assert_eq!(status, 0);
    let called = |step: &&Stepped| matches!(step, Stepped::Passed(pass) if pass.did == CALLED);
    assert_eq!(log.steps().iter().filter(called).count(), 1, "an answer");
    assert_eq!(client.read("calls").lines().count(), 1);
    client.finish();
    let records = support::open_records(&case.layout(), &clock);
    let found = stands(&records, &counted(FRAMING, 1));
    assert_eq!(found, (quote(3), [0, 1, 1]));
    drop(records);
    clock.advance(LEASE_TERM_MS + 1);
    let (layout, time) = (case.layout(), clock.clone());
    let resumed = move |door: &Door| {
        assert_eq!(door.health()["paused"], true);
        let tasks = support::tasks(&support::open_records(&layout, &time));
        assert_eq!(tasks[0].fencing_token.get(), 1, "no session starts");
        support::resume(&layout, &time);
    };
    let phases: Vec<configured::Phase<'static>> = vec![Box::new(|_| {}), Box::new(resumed)];
    let client = configured::served(&case, &clock, "calls 1", configured::names(), phases);
    assert_eq!(client.read("calls").lines().count(), 1, "a call is made");
    client.finish();
    case.finish();
}
