use std::os::unix::process::ExitStatusExt;

use tod::operator::Exit;
use tod::serve::agent::{FRAMING, MAX_OUTPUT, Values};
use tod::serve::stop::Stop;
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    AliasSet, Authority, Budget, CompartmentId, ContentHash, Cost, ModelVersion, PayloadRef, RunId,
    Scope, ScopeId, Serves, TaskId, WorkerId,
};
use tod_core::verbs::{LEASE_TERM_MS, ModelOutcome, ProviderPolicy, REST_TERMS};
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
type Call = Box<dyn FnOnce() -> Result<ModelOutcome, KernelError> + Send>;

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

/// The provider calls of two kernels under one scope at `cap`, each in a begun run.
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
        let policy = ProviderPolicy::new(model, agent::version(b"", 0), MAX_OUTPUT);
        Box::new(move || kernel.provider_call(&lease, run, &policy, body, limit))
    })
}

/// The settled sum and the count of holds of the one spend row, the entries that hold `answer`, and the notes of a pause
/// of that row's scope.
fn stands(records: &dyn RecordStore, answer: &str) -> (u64, [usize; 3]) {
    let rows = support::rows(records, RecordKind::Spend);
    let [Record::Spend(spend)] = &rows[..] else {
        panic!("one spend row: {rows:?}");
    };
    let answer = PayloadRef::Stored(ContentHash::of(answer.as_bytes()));
    let mut entries = support::rows(records, RecordKind::TraceEntry);
    entries.retain(|row| matches!(row, Record::TraceEntry(entry) if entry.payload_ref == answer));
    let mut notes = support::rows(records, RecordKind::Note);
    let own = [Key::Scope(spend.scope)];
    notes.retain(|row| matches!(row, Record::Note(note) if note.sources == own));
    let counts = [spend.holds.len(), entries.len(), notes.len()];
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
    let inside = move || send.send(second().map(drop)).expect("the case goes on");
    *client.0.lock().expect("the hook") = Some(Box::new(inside));
    let outcomes = [first().map(drop), inner.recv().expect("the second")];
    let admitted = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
    let (priced, (booked, _)) = (admitted as u64 * quote(3), stands(&*ports.record_store, ""));
    println!("cap={cap} admitted={admitted} priced={priced} booked={booked}");
    let denied = Err(KernelError::Denied(DenialKind::Budget));
    assert_eq!(outcomes, [Ok(()), denied]);
    assert!(booked == priced && priced <= cap);
}

const PAUSED: PassKind = PassKind::Relayed(Turn {
    request: RequestKind::ProviderCall,
    refused: Some(KernelError::Paused),
    dispatched: false,
});

impl World {
    /// What `tod <word> <root> [<name>]` ends with and prints, over the stores of this service.
    fn says(&self, word: &str, name: Option<&str>) -> (Exit, String, String) {
        let words: Vec<_> = [word, "r"].into_iter().chain(name).collect();
        let word = tod::cli::parse(support::words(&words)).expect("the word");
        let opened = &self.wired.opened;
        let ports = tod::operator::ports(opened.records.clone(), opened.blobs.clone());
        let spooled = Some(tod::serve::status::read(&opened.spool, None, None));
        let beside = tod::operator::Beside {
            spooled,
            ..Default::default()
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = tod::operator::run_with(&word, &ports, &beside, &mut out, &mut err);
        let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
        (exit, text(out), text(err))
    }
}

fn ended(name: &str) -> (Exit, String, String) {
    let line = format!("resume project={name} paused=no was_paused_at_ms={START}\n");
    (Exit::Ran, line, String::new())
}

/// Each session of the paused scope ends at its first call, up to the restart bound. Behind the word the rested task calls.
#[test]
fn a_paused_scope_s_task_makes_no_call_up_to_the_restart_bound_and_one_behind_the_word() {
    const ONE: &[usize] = &[LEN];
    const TERM: u64 = LEASE_TERM_MS + 1;
    let bound = u64::from(RESTART_BOUND);
    let mut world = World::new("start-held", 9 * UNITS, &[ONE; RESTART_BOUND as usize + 1]);
    let over = counted(FRAMING + 9, 1).replace(r#""ok""#, r#""no""#);
    answers(&world.client, ANSWER, &over);
    sent(&world.wired.producer, &[("triage", "a")]);
    world.until(&GONE);
    answers(&world.client, &over, ANSWER);
    let (_, spent, calls, _) = world.marks();
    for grant in 1..bound {
        assert_eq!(world.at(grant * TERM), PassKind::Claimed);
        world.until(&PAUSED);
        world.until(&GONE);
    }
    assert_eq!(world.at(bound * TERM), PassKind::Idle, "the bound");
    let marks = world.marks();
    assert_eq!((marks.1, marks.2), (spent, calls), "no charge and no call");
    let line = format!("\nalert kind=restarts subject={} ", world.tasks()[0].id);
    let (_, out, _) = world.says("status", None);
    assert!(out.contains(&line), "{out}");
    assert_eq!(world.says("resume", Some("triage")), ended("triage"));
    world.at((bound + REST_TERMS) * TERM);
    world.until(&FINISHED);
    assert_eq!(world.marks().2, calls + 1, "behind the rest a call is made");
    world.finish(1);
}

/// Each answer above its quote pauses its scope, also one behind a resume with no restart, and each pause has its note.
#[test]
fn a_second_answer_above_its_quote_pauses_its_scope_again() {
    let mut world = World::new("start-again", 9 * UNITS, &[&[LEN], &[LEN]]);
    answers(&world.client, ANSWER, &counted(FRAMING + 9, 1));
    for id in ["a", "b"] {
        sent(&world.wired.producer, &[("triage", id)]);
        world.until(&CALLED);
        assert_eq!(world.says("resume", Some("triage")), ended("triage"));
        world.until(&FINISHED);
    }
    assert_eq!(stands(&*world.wired.opened.records, "").1[2], 2);
    world.finish(2);
}

/// A changed share moves the row that the note's id names, and the line stands behind each change. Projects that do not
/// read give a line of their own.
#[test]
fn a_paused_project_s_line_stands_behind_a_changed_share_and_keeps_its_figures_over_eight() {
    let mut world = World::new("start-share", 9 * UNITS, &[&[LEN]]);
    answers(&world.client, ANSWER, &counted(FRAMING + 9, 1));
    sent(&world.wired.producer, &[(ALPHA, "a")]);
    world.until(&CALLED);
    let line = || {
        let (_, out, _) = world.says("status", None);
        let own = format!("alert kind=pause subject=acme/alpha onset_ms={START} recorded=");
        let mut lines = out.lines().filter_map(|line| line.strip_prefix(&own));
        lines.next().expect("the paused project's line").to_owned()
    };
    let (stood, records) = (line(), &world.wired.opened.records);
    assert!(stood.starts_with("yes reason=billed_above_its_quote task="));
    let put = |change: &dyn Fn(&mut Scope)| {
        let (_, mut scope) = configured::registered(&**records, ALPHA);
        change(&mut scope);
        let row = records.get(&Key::Scope(scope.id)).expect("a read");
        let at = Expect::Version(row.expect("a row").version());
        let put = Transaction::new().put(Record::Scope(scope), at);
        records.commit(put).expect("another row");
    };
    for change in 1..=9 {
        let share = Cost::from_billionths(configured::CAP + change);
        put(&|scope| scope.budget = Budget::capped_at(share));
        let none = "no reason=billed_above_its_quote - resume=";
        let kept = if change < 9 { &*stood } else { none };
        assert!(line().starts_with(kept), "{change}: {}", line());
    }
    put(&|scope| scope.aliases = AliasSet::new([]).expect("no alias"));
    let (exit, out, _) = world.says("status", None);
    let unread = "\nalert kind=pause subject=- reason=the_projects_did_not_read\n";
    assert!(exit == Exit::Ran && out.contains(unread), "{out}");
    world.finish(0);
}

const FIRST: &str =
    "room::over_quote::the_first_answer_above_its_quote_pauses_its_scope_over_a_death";

/// The service runs in a process of its own, whose standard error the case reads whole. Signal 9 ends the first one at the
/// end of the step that read the answer, and the second at the end of the step that refused the next session's call.
#[test]
fn the_first_answer_above_its_quote_pauses_its_scope_over_a_death() {
    if let Some((at, client)) = support::role() {
        let clock = StoreClock::at(at.parse().expect("a time"));
        let stops = support::stops(|stop| {
            let did = |did: &PassKind| *did == CALLED || *did == PAUSED;
            if matches!(stop, Stop::Stepped(Stepped::Passed(pass)) if did(&pass.did)) {
                crate::peer::kill9_self();
            }
        });
        let wait = Box::new(|_| {
            std::thread::yield_now();
            Woke::Again
        });
        let mut host = support::host(&clock, wait, stops);
        host.on_launch = configured::child("calls 1");
        let names = configured::names();
        let status = configured::entry(".".as_ref(), host, client[0].as_ref(), names);
        panic!("no call is answered: {status}");
    }
    let (case, clock) = (Case::new("start-over"), StoreClock::at(START));
    configured::served(&case, &clock, "fixed", configured::names(), Vec::new()).finish();
    let spool = case.layout().data().join(tod::serve::layout::SPOOL);
    let spool = tod_intake_spool::IntakeSpool::open(&spool);
    sent(&spool.expect("the spool"), &[("triage", "a")]);
    let died = |at: u64, calls: usize| {
        let client = Client::new(&support::keys());
        answers(&client, ANSWER, &counted(FRAMING, 1));
        let path = client.program().display().to_string();
        let ran = support::rerun(FIRST, &at.to_string(), case.root(), &[&path]);
        let ran = support::ran_with(ran, "the service", "");
        assert_eq!(ran.status.signal(), Some(9), "{ran:?}");
        assert_eq!(client.read("calls").lines().count(), calls, "{at}");
        client.finish();
        String::from_utf8(ran.stderr).expect("UTF-8")
    };
    let said = died(START, 1);
    let records = support::open_records(&case.layout(), &clock);
    let found = stands(&records, &counted(FRAMING, 1));
    assert_eq!(found, (quote(3), [0, 1, 1]));
    let (task, input) = (support::tasks(&records)[0].id, 3 * LEN as u64 + FRAMING + 5);
    let (price, quote) = (quote(3) + 1, quote(3));
    let line = format!(
        "alert kind=pause subject=triage onset_ms={START} recorded=yes reason=billed_above_its_quote task={task} \
         input_tokens={input} body_bytes={LEN} price_billionths={price} quote_billionths={quote} \
         resume=tod_resume_with_this_subject_behind_the_root"
    );
    drop(records);
    assert_eq!(said, format!("tod serve: {line}\n"));
    assert_eq!(died(START + LEASE_TERM_MS + 1, 0), "", "it is said once");
    clock.advance(2 * LEASE_TERM_MS + 2);
    let (layout, time) = (case.layout(), clock.clone());
    let resumed = move |door: &Door| {
        let health = door.health();
        let states = (&health["paused"], &health["sources"][0]["state"]);
        assert_eq!(states, (&false.into(), &"paused".into()));
        let tasks = support::tasks(&support::open_records(&layout, &time));
        assert_eq!(tasks[0].fencing_token.get(), 3, "a session started");
        let word = |word: &str| {
            let body = format!(r#"{{"v":1,"command":{word}}}"#);
            door.post("/v1/operator", body.as_bytes())
        };
        let status = support::document(&word(r#""status""#));
        let lines = status["out"].as_array().expect("the lines");
        assert!(lines.contains(&line.clone().into()), "{status}");
        let refused = support::parts(&word(r#""pause","project":"triage""#)).0;
        assert_eq!(refused, "HTTP/1.1 400 Bad Request", "it takes no project");
        let ran = support::document(&word(r#""resume","project":"triage""#));
        assert_eq!(ran["out"][0], ended("triage").1.trim_end(), "{ran}");
        time.advance(LEASE_TERM_MS + 1);
    };
    let phases: Vec<configured::Phase<'static>> = vec![Box::new(|_| {}), Box::new(resumed)];
    let client = configured::served(&case, &clock, "calls 1", configured::names(), phases);
    assert_eq!(client.read("calls").lines().count(), 1, "behind the word");
    client.finish();
    case.finish();
}

/// Both projects have a session at work: BETA's is parked behind its first call as ALPHA's first call is answered.
#[test]
fn a_call_billed_above_its_quote_pauses_its_own_project_alone_until_the_word_with_its_name() {
    let runs: &[&[usize]] = &[&[LEN, PARK], &[LEN, LEN], &[LEN, LEN], &[LEN]];
    let mut world = World::new("start-scope", 9 * UNITS, runs);
    sent(&world.wired.producer, &[(BETA, "b")]);
    world.until(&PassKind::Ended(EndCause::Parked));
    sent(&world.wired.producer, &[(ALPHA, "a")]);
    let over = counted(FRAMING + 9, 1);
    answers(&world.client, ANSWER, &over);
    world.until(&CALLED);
    answers(&world.client, &over, ANSWER);
    let marks = world.marks();
    assert_eq!(world.did(), PAUSED);
    assert!(world.refused(3, RunRefusal::Denied));
    assert_eq!(world.marks(), marks, "nothing is asked and nothing held");
    world.until(&GONE);
    assert_eq!(world.at(5_000), PassKind::Claimed, "BETA's wait ended");
    world.until(&FINISHED);
    sent(&world.wired.producer, &[(BETA, "c")]);
    world.until(&FINISHED);
    let marks = world.marks();
    assert_eq!(marks.2, 5, "two calls more, and one of the next post");
    let mut world = world.restarted(9 * UNITS, &[&[LEN], &[LEN]]);
    assert_eq!(world.at(5_000 + LEASE_TERM_MS), PassKind::Claimed);
    world.until(&PAUSED);
    world.until(&GONE);
    let (entries, spent, calls, _) = world.marks();
    assert_eq!((spent, calls), (marks.1, marks.2), "behind a restart");
    assert_eq!(entries, marks.0 + 1, "the checkpoint of the run");
    let layout = world.case.layout();
    support::pause(&layout, &world.clock);
    support::resume(&layout, &world.clock);
    support::pause(&layout, &world.clock);
    let none = "tod resume: the root holds no project of that name\n".to_owned();
    let refused = (Exit::Failed, String::new(), none);
    assert_eq!(world.says("resume", Some("acme/gamma")), refused);
    let ran = world.says("resume", Some("acme/alpha"));
    assert_eq!(ran, ended("acme/alpha"));
    assert!(matches!(world.stepper.step(), Stepped::Paused(_)));
    support::resume(&layout, &world.clock);
    assert_eq!(world.at(5_001 + 2 * LEASE_TERM_MS), PassKind::Claimed);
    world.until(&CALLED);
    world.until(&FINISHED);
    assert_eq!(world.marks().2, calls + 1, "the next call goes out");
    world.finish(3);
}
