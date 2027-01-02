use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tod::link::stream::events as streamed;
use tod::serve::Stops;
use tod::serve::agent::{Names, OnLaunch};
use tod::serve::health::Status;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::projects::label;
use tod::serve::stop::Stop;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::records::{
    Alert, AlertKind, Budget, ContentHash, CorrelationId, Cost, DeliveryKey, Event, EventId,
    EventKind, EventStatus, Hold, Key, Note, NoteId, Scope, SourceId, Spend, TaskState, Timestamp,
    WaitState,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};
use tod_intake_spool::IntakeSpool;

use crate::agent::{self, Act};
use crate::configured::{self, ANSWER, BODY, CAP, Client, Door, PRICE_IN, PRICE_OUT, Phase};
use crate::peer::{self, GRACE, Part};
use crate::peer_loop::{NO_FIFO, VARIABLE};
use crate::support::{self, Case, Keys, Log, START, Seen, StoreClock};

mod account;
mod members;

const ALPHA: &str = "acme/alpha";
const BETA: &str = "acme/beta";
const BOTH: &str = "acme/alpha:5000000000:first acme/beta:4000000000:second";
const FIRST: &str = "/v1/intake/first";
const SECOND: &str = "/v1/intake/second";
const LANDED: &str = "/v1/intake";
const ACCEPTED: &str = "HTTP/1.1 202 Accepted";

pub fn names(projects: &str) -> Names {
    let mut names = configured::names();
    names[9] = Some(projects.into());
    names
}

fn envelope(feed: &str, id: &str, body: &str) -> String {
    format!(r#"{{"v":1,"feed":"{feed}","id":"{id}","body":{body}}}"#)
}

fn bundle(id: &str, seed: u64) -> String {
    let body = format!(r#"{{"build":"b","seed":{seed},"invariant":"i","artifacts":[]}}"#);
    envelope("dst", id, &body)
}

fn accept(door: &Door, path: &str, body: &str) {
    let answer = door.post(path, body.as_bytes());
    assert_eq!(support::parts(&answer).0, ACCEPTED, "{path}: {body}");
}

fn source(name: &str) -> SourceId {
    SourceId::new(name).expect("a source")
}

pub fn held_key(name: &str, id: &str) -> String {
    let digits = support::hex(ContentHash::of(id.as_bytes()).as_bytes());
    format!("{}/{digits}", label(name))
}

struct Service {
    case: Case,
    clock: StoreClock,
}

impl Service {
    fn new(name: &str) -> Self {
        let clock = StoreClock::at(START);
        Self {
            case: Case::new(name),
            clock,
        }
    }

    fn records(&self) -> tod_store_sqlite::SqliteStore {
        support::open_records(&self.case.layout(), &self.clock)
    }

    fn spool(&self) -> IntakeSpool {
        spool(&self.case.layout())
    }

    fn served(&self, role: &str, projects: &str, phases: Vec<Phase<'static>>) {
        let names = names(projects);
        configured::served(&self.case, &self.clock, role, names, phases).finish();
    }

    fn scope(&self, of: &str) -> Scope {
        configured::registered(&self.records(), of).1
    }

    fn events(&self, of: &str) -> Vec<Event> {
        let mut events = support::events(&self.records());
        events.retain(|event| event.delivery_id.source().as_str() == of);
        events
    }

    fn rows(&self) -> Vec<Vec<Versioned>> {
        support::versioned(&self.records())
    }

    fn spend(&self, of: &str) -> Option<Spend> {
        let row = self.records().get(&Key::Spend(self.scope(of).id));
        let row = row.expect("a read").map(Versioned::into_record);
        row.map(|row| match row {
            Record::Spend(spend) => spend,
            other => panic!("{other:?} under a spend key"),
        })
    }

    fn taken(&self, of: &str) {
        let (cursor, _) = configured::registered(&self.records(), of);
        let last = lasts(&self.spool(), &[of]);
        assert_eq!([cursor.position.get()], last[..], "{of} is taken in whole");
    }

    fn finish(self) {
        self.case.finish();
    }
}

fn spool(layout: &Layout) -> IntakeSpool {
    IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's handle")
}

fn lasts(spool: &IntakeSpool, sources: &[&str]) -> Vec<u64> {
    let last = |of: &&str| spool.last(&source(of)).expect("the last position").get();
    sources.iter().map(last).collect()
}

/// `fill` appends one empty delivery to the source of `name` for each of `ids`, as the door would for a post.
fn fill(layout: &Layout, name: &str, ids: impl Iterator<Item = String>) {
    let (spool, source) = (spool(layout), source(&label(name)));
    for id in ids {
        let kind = EventKind::new("feed.dst").expect("a kind");
        let key = DeliveryKey::new(&id).expect("a key");
        let body = envelope("dst", &id, "null").into_bytes();
        let appended = spool.append(&source, &Arrival::new(key, kind, Vec::new(), body));
        appended.expect("a delivery");
    }
}

fn put(records: &dyn RecordStore, record: Record) {
    let row = records.get(&record.key()).expect("a read");
    let expect = row.map_or(Expect::Absent, |row| Expect::Version(row.version()));
    let planted = Transaction::new().put(record, expect);
    records.commit(planted).expect("the planted row");
}

const PART: &str = "intake_paths::part";

#[test]
fn part() {
    peer::play(|role, _| {
        let answered = role.parse().expect("a count of answered calls");
        Part::script(Denied(Vec::new(), answered))
    });
}

struct Denied(Vec<EventId>, usize);

impl ScriptedPeer for Denied {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => return PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => self.0.clone_from(&context.pending_events),
            Some(RunReply::Model(_)) if self.1 > 0 => self.1 -= 1,
            Some(RunReply::Refused(RunRefusal::Denied)) if self.1 == 0 => {
                let events = std::mem::take(&mut self.0);
                let step = Step::new(events, Vec::new(), Vec::new(), StepEnd::Finish);
                return PeerMove::Ask(RunRequest::CommitStep(step));
            }
            Some(_) => return PeerMove::Exit,
        }
        PeerMove::Ask(RunRequest::ProviderCall(BODY.as_bytes().to_vec()))
    }
}

fn denied(answered: usize) -> tod::serve::agent::Launch {
    peer::launch(PART, &answered.to_string(), 0, GRACE)
}

const ASKED: &str = r#"{"model":"other","max_tokens":9000,"stream":true,"messages":[{"role":"user","content":"one"}]}"#;
const CHARGE: u64 = 2 * PRICE_IN + 5 * PRICE_OUT;
/// The hold of one provider call of `BODY`: its bytes and 1,024 for the framing at `PRICE_IN`, 2,000 at `PRICE_OUT`.
const HOLD: u64 = (BODY.len() as u64 + 1_024) * PRICE_IN + 2_000 * PRICE_OUT;

/// Each session of the program adds one line to `ran` under `root`, makes one provider call and reports.
fn program(root: &Path) -> String {
    let post = Act::Post {
        body: ASKED.to_owned(),
        answer: streamed(ANSWER.as_bytes()).expect("the answer's stream"),
    };
    let report = r#"{"act":"new","cause":"a guess"}"#.to_owned();
    let acts = [post, Act::Result(report), Act::End("end_turn".to_owned())];
    let mut words = agent::words(crate::PART, Path::new(NO_FIFO), &acts);
    let port = words.pop().expect("the port's word");
    let quoted = words.iter().map(|word| {
        let word = word.to_str().expect("a UTF-8 word");
        format!("'{}' ", word.replace('\'', r"'\''"))
    });
    let (file, ran) = (root.join("program"), root.join("ran"));
    let quoted = quoted.collect::<String>();
    let script = format!("echo ran >> '{}'\nexec {quoted}\"$1\"\n", ran.display());
    std::fs::write(&file, script).expect("the program's script");
    let port = port.to_str().expect("a UTF-8 word");
    format!("/bin/sh {} {port}", file.display())
}

impl Service {
    /// `launch` takes the count of launches ahead of its own. The answer holds the count of launches, the sessions that
    /// the program ran and the provider calls.
    fn sessions(
        &self,
        projects: Option<&str>,
        launch: fn(usize, tod::serve::agent::Launch) -> tod::serve::agent::Launch,
        phases: Vec<Phase<'static>>,
    ) -> [usize; 3] {
        let (keys, count) = (support::keys(), Arc::new(AtomicUsize::new(0)));
        let (client, counted) = (Client::new(&keys), Arc::clone(&count));
        let wait = configured::wait(&keys, phases);
        let mut host = support::host(&self.clock, wait, support::no_stops());
        let on_launch: OnLaunch = Arc::new(move |own| {
            launch(
                counted.fetch_add(1, Ordering::SeqCst),
                own.env(VARIABLE, "1"),
            )
        });
        host.on_launch = on_launch;
        let mut names = projects.map_or_else(configured::names, names);
        let root = self.case.root();
        let _ = std::fs::remove_file(root.join("ran"));
        names[0] = Some(program(root).into());
        names[1] = Some(agent::pairs().join(" ").into());
        names[6] = Some("1000000".into());
        assert_eq!(configured::entry(root, host, &client.program(), names), 0);
        let ran = std::fs::read_to_string(root.join("ran")).unwrap_or_default();
        let calls = client.read("calls").lines().count();
        client.finish();
        [count.load(Ordering::SeqCst), ran.lines().count(), calls]
    }

    fn lines(&self) -> Vec<String> {
        let sink = self.case.layout().data().join(tod::serve::layout::SINK);
        let text = std::fs::read_to_string(sink).expect("the sink's lines");
        let read = |line: &str| {
            let line: Value = serde_json::from_str(line).expect("a line of the sink");
            let digits = line["payload"].as_str().expect("the payload's digits");
            let bytes = (0..digits.len()).step_by(2);
            let byte = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16);
            let bytes: Vec<u8> = bytes.map(|at| byte(at).expect("a byte")).collect();
            String::from_utf8(bytes).expect("a judgment")
        };
        text.lines().map(read).collect()
    }
}

impl Service {
    fn hosted(
        &self,
        projects: &str,
        launch: OnLaunch,
        stops: Stops,
        phases: impl FnOnce(&Keys) -> Vec<Phase<'static>>,
    ) {
        let keys = support::keys();
        let (client, wait) = (Client::new(&keys), configured::wait(&keys, phases(&keys)));
        let mut host = support::host(&self.clock, wait, stops);
        host.on_launch = launch;
        let root = self.case.root();
        let status = configured::entry(root, host, &client.program(), names(projects));
        assert_eq!(status, 0);
        client.finish();
    }
}

fn posts(rows: &[(&'static str, String)]) -> Phase<'static> {
    let rows = rows.to_vec();
    Box::new(move |door| {
        for (path, body) in &rows {
            accept(door, path, body);
        }
    })
}

/// Each entry pairs a judgment's verdict with the key of the delivery it was made for.
fn verdicts(lines: &[String]) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().expect("a text").to_owned();
    let read = |line: &String| {
        let line: Value = serde_json::from_str(line).expect("a judgment");
        (text(&line["verdict"]), text(&line["delivery"]["key"]))
    };
    lines.iter().map(read).collect()
}

fn pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    let pair = |(verdict, key): &(&str, &str)| ((*verdict).to_owned(), (*key).to_owned());
    rows.iter().map(pair).collect()
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_bundle_on_each_path_runs_to_one_report_line_under_its_own_project() {
    let service = Service::new("paths-rows");
    let bundles = [(FIRST, bundle("k", 1)), (SECOND, bundle("k", 2))];
    let counts = service.sessions(Some(BOTH), |_, own| own, vec![posts(&bundles)]);
    assert_eq!(counts, [2, 2, 2]);
    let lines = service.lines();
    assert_eq!(verdicts(&lines), pairs(&[("new", "k"), ("new", "k")]));
    for seed in ["\"seed\":1,", "\"seed\":2,"] {
        let own = lines.iter().filter(|line| line.contains(seed));
        assert_eq!(own.count(), 1, "one line of each finding: {lines:?}");
    }
    let word = |line: &String| line.contains("first") || line.contains("second");
    assert!(!lines.iter().any(word), "no line holds a word: {lines:?}");
    let (records, root) = (service.records(), service.scope("triage"));
    let tasks = support::tasks(&records);
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    let trace = support::rows(&records, RecordKind::TraceEntry);
    let mut traced = 0;
    for name in [ALPHA, BETA] {
        let (label, own) = (label(name), service.scope(&label(name)));
        assert_eq!(
            (own.parent, own.compartment),
            (Some(root.id), root.compartment)
        );
        let place = (own.id, root.compartment);
        let events = service.events(&label);
        let [event] = &events[..] else {
            panic!("one event of {name}: {events:?}");
        };
        assert_eq!((event.scope, event.compartment), place);
        assert_eq!(event.status, EventStatus::Handled);
        let task = tasks.iter().find(|task| Some(task.id) == event.task);
        let task = task.expect("the event's task");
        assert_eq!((task.scope, task.compartment), place);
        assert_eq!(task.state, TaskState::Done);
        let before = traced;
        for row in &trace {
            if let Record::TraceEntry(entry) = row
                && entry.task == task.id
            {
                assert_eq!((entry.scope, entry.compartment), place);
                traced += 1;
            }
        }
        assert!(traced > before, "no trace for {name}, task {}", task.id);
        let spend = service.spend(&label).expect("the project's spend");
        assert_eq!((spend.scope, spend.compartment), place);
        assert_eq!(
            (spend.settled, spend.holds),
            (Cost::from_billionths(CHARGE), vec![])
        );
    }
    assert!(
        traced == trace.len() && traced > 2,
        "{traced} of {}",
        trace.len()
    );
    assert_eq!(service.spend("triage"), None);
    assert_eq!(service.events("triage"), []);
    drop(records);
    service.finish();
}

#[test]
fn one_pass_stores_the_delivery_of_a_path_behind_65_of_the_other_in_either_order_of_the_labels() {
    for (many, one, name) in [(BETA, FIRST, ALPHA), (ALPHA, SECOND, BETA)] {
        let service = Service::new("paths-pass");
        let (keys, stopped) = (support::keys(), Arc::new(AtomicUsize::new(0)));
        let (client, door) = (Client::new(&keys), Door::new(&keys));
        let (posted, stop) = (Arc::clone(&stopped), Arc::clone(&stopped));
        let layout = service.case.layout();
        let wait = Box::new(move |_| {
            fill(&layout, many, (0..65).map(|at| at.to_string()));
            accept(&door, one, &envelope("dst", "one", "null"));
            posted.store(1, Ordering::SeqCst);
            tod::serve::run::Woke::Again
        });
        let passed = Arc::clone(&stopped);
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let _ = passed.compare_exchange(1, 2, Ordering::SeqCst, Ordering::SeqCst);
            }
        });
        let mut host = support::host(&service.clock, wait, stops);
        host.stop_asked = Arc::new(move || stop.load(Ordering::SeqCst) == 2);
        host.on_launch = configured::child("fixed");
        let root = service.case.root();
        let status = configured::entry(root, host, &client.program(), names(BOTH));
        assert_eq!(status, 0);
        let stored = service.events(&label(name));
        assert_eq!(stored.len(), 1, "one pass: {stored:?}");
        assert_eq!(stored[0].scope, service.scope(&label(name)).id);
        let page = service.events(&label(many)).len();
        assert!(
            (1..65).contains(&page),
            "the other's backlog stands: {page}"
        );
        client.finish();
        service.finish();
    }
}

#[test]
fn an_idle_step_that_leaves_deliveries_of_a_project_behind_its_moved_cursor_takes_no_wait() {
    for (path, name) in [(FIRST, ALPHA), (SECOND, BETA)] {
        let service = Service::new("paths-idle");
        let (keys, log) = (support::keys(), Log::default());
        let client = Client::new(&keys);
        let layout = service.case.layout();
        let repeats = std::iter::repeat_n("one".to_owned(), 65);
        let phases = vec![
            posts(&[(path, envelope("dst", "one", "null"))]),
            Box::new(move |_: &Door| fill(&layout, name, repeats)),
        ];
        let mut inner = configured::wait(&keys, phases);
        let wait = log.wait(move |_| inner(tod::serve::run::IDLE));
        let mut host = support::host(&service.clock, wait, log.stops());
        host.on_launch = configured::child("fixed");
        let root = service.case.root();
        let status = configured::entry(root, host, &client.program(), names(BOTH));
        assert_eq!(status, 0);
        let seen = log.seen();
        let waited = |seen: &Seen| matches!(seen, Seen::Waited(_));
        let ahead = seen.split(waited).rev().nth(1);
        let steps = ahead.expect("the steps ahead of the last wait");
        assert_eq!(steps.len(), 2, "{name}: one step a page of 64: {steps:?}");
        service.taken(&label(name));
        assert_eq!(service.events(&label(name)).len(), 1, "one event");
        client.finish();
        service.finish();
    }
}

#[test]
fn one_delivery_id_on_two_paths_is_two_deliveries_and_a_repeat_on_one_path_stores_nothing() {
    let service = Service::new("paths-keys");
    let (layout, clock) = (service.case.layout(), service.clock.clone());
    let read = move || {
        let records = support::open_records(&layout, &clock);
        let mut events = records.scan(RecordKind::Event).expect("a scan");
        events.retain(|row| matches!(row.record(), Record::Event(event) if event.delivery_id.source() == &source(&label(ALPHA))));
        (events, configured::registered(&records, &label(ALPHA)))
    };
    let stood = Arc::new(Mutex::new(None));
    let kept = Arc::clone(&stood);
    let then = read.clone();
    let phases: Vec<Phase<'static>> = vec![
        posts(&[(FIRST, bundle("k", 1))]),
        Box::new(move |door| {
            *kept.lock().expect("the row") = Some(read());
            accept(door, SECOND, &bundle("k", 2));
        }),
        Box::new(move |door| {
            let before = stood.lock().expect("the row").take();
            assert_eq!(Some(then()), before, "a post on the other path");
            accept(door, FIRST, &bundle("k", 3));
        }),
    ];
    service.served("fixed", BOTH, phases);
    for (name, seed) in [(ALPHA, 1), (BETA, 2)] {
        let events = service.events(&label(name));
        let [event] = &events[..] else {
            panic!("one event of {name}: {events:?}");
        };
        assert_eq!(event.delivery_id.key().as_str(), "k");
        let body = bundle("k", seed);
        assert_eq!(event.payload_hash, ContentHash::of(body.as_bytes()));
        let task = event.task.expect("a task");
        let tasks = support::tasks(&service.records());
        let own = tasks.iter().find(|own| own.id == task).expect("its row");
        assert_eq!(own.scope, service.scope(&label(name)).id);
        assert_eq!(tasks.len(), 2, "{tasks:?}");
        service.taken(&label(name));
    }
    service.finish();
}

#[test]
fn a_held_body_of_each_path_stands_under_the_held_source_with_its_project_s_key_and_no_task() {
    let service = Service::new("paths-held");
    let longest = "i".repeat(DeliveryKey::MAX_LEN);
    let opened = held_key(BETA, "k");
    let rows = [
        (FIRST, ALPHA, "k"),
        (SECOND, BETA, "k"),
        (FIRST, ALPHA, &opened),
        (FIRST, ALPHA, &longest),
        (SECOND, BETA, &longest),
    ];
    let posted = rows.map(|(path, _, id)| (path, envelope("mail", id, r#"{"n":1}"#)));
    let again = (FIRST, envelope("mail", "k", r#"{"n":2}"#));
    let phases = vec![posts(&posted), posts(&[again])];
    service.served("fixed", BOTH, phases);
    let held = service.scope("intake");
    let mut stored = Vec::new();
    for event in service.events("intake") {
        assert_eq!(
            (event.scope, event.compartment),
            (held.id, held.compartment)
        );
        assert_eq!((event.status, event.task), (EventStatus::Pending, None));
        assert_eq!(event.subjects, []);
        stored.push((
            event.delivery_id.key().as_str().to_owned(),
            event.payload_hash,
        ));
    }
    let key = |(_, name, id): (&str, &str, &str)| held_key(name, id);
    let keys = rows.map(key).into_iter().zip(posted);
    let keys = keys.map(|(key, (_, body))| (key, ContentHash::of(body.as_bytes())));
    let mut expected: Vec<_> = keys.collect();
    assert!(expected.iter().all(|(key, _)| key.len() == 91));
    expected.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    stored.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(stored, expected);
    assert_eq!(support::tasks(&service.records()), []);
    service.taken("intake");
    service.finish();
}

#[test]
fn a_held_body_that_names_a_task_and_a_correlation_id_stands_with_neither() {
    use tod_core::ports::intake::Intake;
    use tod_core::records::{CorrelationId, Position, TaskId};
    let service = Service::new("paths-held-names");
    let id = format!("{:032x}", 7);
    assert!(id.parse::<TaskId>().is_ok() && id.parse::<CorrelationId>().is_ok());
    let members = format!(r#"{{"task":"{id}","correlation_id":"{id}","#);
    let named = envelope("mail", "k", "null").replacen('{', &members, 1);
    let layout = service.case.layout();
    let held: Phase<'static> = Box::new(move |door: &Door| {
        for path in [FIRST, SECOND] {
            accept(door, path, &named);
        }
        let read = spool(&layout).read(&source("intake"), Position::START, 64);
        let read = read.expect("a read");
        let named = |held: &Arrival| (held.task(), held.correlation_id());
        let stored: Vec<_> = read.arrivals().iter().map(named).collect();
        assert_eq!(stored, [(None, None); 2]);
    });
    service.served("fixed", BOTH, vec![held]);
    let events = service.events("intake");
    let bound = |event: &Event| (event.task, event.correlation_id);
    let bound: Vec<_> = events.iter().map(bound).collect();
    assert_eq!(bound, [(None, None); 2]);
    service.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_project_scope_given_a_second_read_grant_behind_the_start_launches_no_session() {
    let service = Service::new("paths-grant");
    let (layout, clock) = (service.case.layout(), service.clock.clone());
    let widened: Phase<'static> = Box::new(move |door| {
        let records = support::open_records(&layout, &clock);
        let (_, mut scope) = configured::registered(&records, &label(ALPHA));
        let held = configured::registered(&records, "intake").1.compartment;
        scope.authority = scope.authority.with_read(held);
        put(&records, Record::Scope(scope));
        accept(door, FIRST, &bundle("one", 1));
        accept(door, SECOND, &bundle("two", 2));
    });
    let counts = service.sessions(Some(BOTH), |_, own| own, vec![widened]);
    assert_eq!(counts, [1, 1, 1], "the other project's session alone");
    assert_eq!(verdicts(&service.lines()), pairs(&[("new", "two")]));
    let refused = service.events(&label(ALPHA));
    let [event] = &refused[..] else {
        panic!("one event: {refused:?}");
    };
    assert_eq!(event.status, EventStatus::Pending);
    assert!(event.task.is_some(), "the task stands bound");
    assert_eq!(service.spend(&label(ALPHA)), None);
    assert_eq!(service.spend("triage"), None);
    assert!(service.spend(&label(BETA)).is_some(), "the control");
    service.finish();
}

fn alerts(records: &dyn RecordStore, kind: AlertKind) -> Vec<Vec<Key>> {
    let text = ContentHash::of(kind.text().as_bytes());
    let rows = support::rows(records, RecordKind::Note).into_iter();
    let sources = rows.filter_map(|row| match row {
        Record::Note(note) if note.body == text => Some(note.sources),
        _ => None,
    });
    let mut sources: Vec<_> = sources.collect();
    sources.sort_unstable();
    sources
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_spent_cap_of_each_project_denies_its_own_calls_alone_under_the_root_s_cap() {
    let service = Service::new("paths-cap");
    let shares = [HOLD, HOLD + CHARGE / 2];
    let (spent, projects) = project_caps(&service, shares);
    let own = |name| Key::Scope(service.scope(&label(name)).id);
    let first = vec![posts(&[(FIRST, bundle("one", 1))])];
    let counts = service.sessions(Some(&projects), |_, _| denied(1), first);
    assert_eq!(
        counts,
        [1, 0, 1],
        "one call is answered and the next denied"
    );
    let before = service.spend(&label(ALPHA));
    assert_eq!(
        alerts(&service.records(), AlertKind::Budget),
        [vec![own(ALPHA)]]
    );
    let second = ["two", "three"].into_iter().zip(2..);
    let second = second.map(|(id, seed)| posts(&[(SECOND, bundle(id, seed))]));
    let launch = |at, own| if at == 0 { own } else { denied(0) };
    let counts = service.sessions(Some(&projects), launch, second.collect());
    assert_eq!(
        counts,
        [2, 1, 1],
        "the second's session, then its denied call"
    );
    assert_eq!(verdicts(&service.lines()), pairs(&[("new", "two")]));
    assert_eq!(
        service.spend(&label(ALPHA)),
        before,
        "behind the second's runs"
    );
    assert_eq!(service.spend("triage"), Some(spent.clone()));
    let mut both = [ALPHA, BETA].map(|name| vec![own(name)]);
    both.sort_unstable();
    assert_eq!(alerts(&service.records(), AlertKind::Budget), both);
    let tasks = support::tasks(&service.records());
    let states: Vec<_> = tasks.iter().map(|task| task.state).collect();
    assert_eq!(states, [TaskState::Done; 3]);
    let mut total = spent.settled.billionths();
    for (name, share) in [ALPHA, BETA].into_iter().zip(shares) {
        let spend = service.spend(&label(name)).expect("a spend row");
        let settled = spend.settled.billionths();
        assert_eq!((settled, spend.holds), (CHARGE, vec![]));
        assert!(
            settled < share && share - settled < HOLD,
            "{name}: insufficient room for a hold"
        );
        total += settled;
    }
    assert!(total <= CAP, "{total}");
    service.finish();
}

fn project_caps(service: &Service, shares: [u64; 2]) -> (Spend, String) {
    service.sessions(None, |_, own| own, Vec::new());
    let root = service.scope("triage");
    let mut spent = Spend::new(root.id, root.compartment, Timestamp::from_millis(START));
    spent.settled = Cost::from_billionths(CAP - shares[0] - shares[1]);
    put(&service.records(), Record::Spend(spent.clone()));
    let projects = format!("{ALPHA}:{}:first {BETA}:{}:second", shares[0], shares[1]);
    (spent, projects)
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn denial_at_each_projects_exact_cap_preserves_its_versioned_spend_row() {
    let service = Service::new("paths-exact-cap");
    let shares = [2 * HOLD, 3 * HOLD];
    let (spent, projects) = project_caps(&service, shares);
    let mut expected_alerts = Vec::new();
    let mut exhausted = Vec::new();
    for ((name, path, id, seed), share) in [(ALPHA, FIRST, "one", 1), (BETA, SECOND, "two", 2)]
        .into_iter()
        .zip(shares)
    {
        let (layout, clock) = (service.case.layout(), service.clock.clone());
        let (send, snapshot) = std::sync::mpsc::channel();
        let exhaust = Box::new(move |door: &Door| {
            let records = support::open_records(&layout, &clock);
            let (_, scope) = configured::registered(&records, &label(name));
            let key = Key::Spend(scope.id);
            let read = || records.get(&key).expect("a read").expect("the spend row");
            let Record::Spend(mut spend) = read().into_record() else {
                panic!("expected spend for {name}");
            };
            assert_eq!(spend.settled.billionths(), CHARGE);
            spend.settled = Cost::from_billionths(share);
            put(&records, Record::Spend(spend));
            let before = read();
            let Record::Spend(spend) = before.record() else {
                panic!("{before:?}");
            };
            assert_eq!(scope.budget.cap().billionths(), share);
            assert_eq!(spend.settled, scope.budget.cap(), "{name} before denial");
            assert!(spend.holds.is_empty());
            send.send((key, before)).expect("the snapshot");
            accept(door, path, &bundle("denied", seed + 2));
        });
        let phases = vec![posts(&[(path, bundle(id, seed))]), exhaust];
        let counts = service.sessions(
            Some(&projects),
            |at, own| if at == 0 { own } else { denied(0) },
            phases,
        );
        assert_eq!(counts, [2, 1, 1]);
        exhausted.push(snapshot.try_recv().expect("the row before denial"));
        for (key, before) in &exhausted {
            assert_eq!(
                service.records().get(key).expect("a read").as_ref(),
                Some(before)
            );
        }
        expected_alerts.push(vec![Key::Scope(service.scope(&label(name)).id)]);
        expected_alerts.sort_unstable();
        assert_eq!(
            alerts(&service.records(), AlertKind::Budget),
            expected_alerts
        );
    }
    assert_eq!(
        verdicts(&service.lines()),
        pairs(&[("new", "one"), ("new", "two")])
    );
    assert_eq!(service.spend("triage"), Some(spent));
    let tasks = support::tasks(&service.records());
    let states: Vec<_> = tasks.iter().map(|task| task.state).collect();
    assert_eq!(states, [TaskState::Done; 4]);
    service.finish();
}

#[test]
fn one_project_with_no_word_takes_the_landed_path_and_its_job_s_result_makes_no_task_of_the_root() {
    let service = Service::new("paths-one");
    let stepped = service.clock.clone();
    let (records, clock) = (service.case.layout(), service.clock.clone());
    let phases: Vec<Phase<'static>> = vec![
        posts(&[(LANDED, envelope("dst", "one", "null"))]),
        Box::new(move |_| stepped.advance(tod_core::verbs::SANDBOX_TERM_MS)),
        Box::new(move |door| {
            let mut events = support::events(&support::open_records(&records, &clock));
            events.retain(|event| event.delivery_id.source().as_str() == "triage");
            let [event] = &events[..] else {
                panic!("one result under triage: {events:?}");
            };
            let (key, kind) = (event.delivery_id.key().clone(), event.kind.clone());
            let again = Arrival::new(key, kind, Vec::new(), b"again".to_vec());
            let again = again.with_correlation_id(event.correlation_id.expect("the job"));
            let appended = spool(&records).append(&source("triage"), &again);
            appended.expect("the result once more");
            accept(door, LANDED, &envelope("mail", "held", "null"));
        }),
    ];
    let launch: OnLaunch = Arc::new(|_| peer::launch("replay::part", "replays", 0, GRACE));
    let one = "acme/alpha:5000000000";
    service.hosted(one, launch, support::no_stops(), |_| phases);
    let own = service.scope(&label(ALPHA));
    let tasks = support::tasks(&service.records());
    let states: Vec<_> = tasks.iter().map(|task| (task.scope, task.state)).collect();
    assert_eq!(states, [(own.id, TaskState::Done)]);
    let waits = support::rows(&service.records(), RecordKind::Wait);
    let [Record::Wait(wait)] = &waits[..] else {
        panic!("one wait: {waits:?}");
    };
    assert_eq!((wait.state, wait.task), (WaitState::Completed, tasks[0].id));
    let results = service.events("triage");
    let [result] = &results[..] else {
        panic!("one event of the result: {results:?}");
    };
    assert_eq!(result.correlation_id, Some(wait.correlation_id));
    let root = service.scope("triage");
    assert_eq!(
        (result.scope, result.status),
        (root.id, EventStatus::Handled)
    );
    assert_eq!(service.spend("triage"), None);
    assert_eq!(service.events(&label(ALPHA)).len(), 1);
    let held = service.events("intake");
    let keys: Vec<_> = held
        .iter()
        .map(|one| one.delivery_id.key().as_str())
        .collect();
    assert_eq!(keys, [held_key(ALPHA, "held")]);
    service.taken("triage");
    service.finish();
}

type Client3 = Arc<rustls::ClientConfig>;

fn sent(client: &Client3, request: &str) -> Vec<u8> {
    let listeners = support::listeners();
    let [address] = listeners[..] else {
        panic!("one listener: {listeners:?}");
    };
    support::exchange(address.into(), client, request.as_bytes())
}

fn head(method: &str, target: &str, lines: &str) -> String {
    format!("{method} {target} HTTP/1.1\r\nHost: localhost\r\n{lines}\r\n")
}

/// Every file under `dir` whose bytes hold `text`.
fn holding(dir: &Path, text: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("a listing") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(holding(&path, text));
        } else if let Ok(bytes) = std::fs::read(&path)
            && bytes.windows(text.len()).any(|own| own == text.as_bytes())
        {
            found.push(path);
        }
    }
    found
}

#[test]
fn the_wired_gate_admits_each_project_s_path_and_no_text_of_the_service_holds_a_word() {
    const PROJECTS: &str = "acme/alpha:5000000000:marker-9z acme/beta:4000000000:marker-9z-b";
    let sender_bundle = bundle("sender", 73) + "\n";
    let posted = sender_bundle.clone();
    let paths = ["/v1/intake/marker-9z", "/v1/intake/marker-9z-b"];
    let service = Service::new("paths-gate");
    let layout = service.case.layout();
    let phases = |keys: &Keys| -> Vec<Phase<'static>> {
        let [direct, verified] = [false, true].map(|own| support::client(keys, own));
        let gate = Box::new(move |door: &Door| {
            let spool = spool(&layout);
            let ends = || lasts(&spool, &[&label(ALPHA), &label(BETA), "triage", "intake"]);
            let (before, body) = (ends(), envelope("dst", "k", "null"));
            let anonymous = format!("Content-Length: {}\r\n", body.len());
            let own = format!("x-tod-principal: {}\r\n{anonymous}", support::PRINCIPAL);
            let slashed = format!("{}/", paths[0]);
            for (client, target, lines) in [
                (&verified, LANDED, &own),
                (&verified, &slashed, &own),
                (&verified, paths[0], &anonymous),
                (&verified, paths[1], &anonymous),
                (&direct, paths[0], &own),
                (&direct, paths[1], &own),
            ] {
                let request = head("POST", target, lines) + &body;
                assert!(support::refused(&sent(client, &request)), "{request}");
            }
            assert_eq!(ends(), before, "no refused post is appended");
            for path in paths {
                accept(door, path, &body);
                accept(door, path, &envelope("mail", "k", "null"));
            }
            let mut expected = ends();
            let sender = format!("x-tod-principal: arn:case:{}\r\n", label(BETA));
            let lines = format!("{sender}Content-Length: {}\r\n", posted.len());
            let answer = sent(&verified, &(head("POST", paths[0], &lines) + &posted));
            assert_eq!(support::parts(&answer).0, ACCEPTED);
            expected[0] += 1;
            assert_eq!(ends(), expected, "only the addressed path advances");
        });
        let read = Box::new(|door: &Door| {
            let health = door.health();
            let gate = ["refused_direct", "refused_verified"].map(|name| &health["gate"][name]);
            assert_eq!(gate, [2, 4]);
            let said = format!("{health} {}", status_lines(door).join("\n"));
            assert!(
                said.contains(ALPHA) && !said.contains("marker-9z"),
                "{said}"
            );
        });
        vec![gate, read]
    };
    let launch = configured::child("fixed");
    service.hosted(PROJECTS, launch, support::no_stops(), phases);
    let tasks = support::tasks(&service.records());
    assert_eq!(tasks.len(), 3);
    for (name, keys) in [(ALPHA, &["k", "sender"][..]), (BETA, &["k"][..])] {
        let own = service.scope(&label(name));
        let mut events = service.events(&label(name));
        events.sort_by(|a, b| a.delivery_id.key().cmp(b.delivery_id.key()));
        assert_eq!(events.len(), keys.len(), "{name}");
        for (event, key) in events.iter().zip(keys) {
            assert_eq!(event.delivery_id.key().as_str(), *key);
            let place = (own.id, own.compartment);
            assert_eq!((event.scope, event.compartment), place);
            let task = tasks.iter().find(|task| Some(task.id) == event.task);
            let task = task.expect("the event's bound task");
            assert_eq!((task.scope, task.compartment), place);
            if *key == "sender" {
                let ports = support::operator_ports(&service.case.layout(), &service.clock);
                let stored = ports.blob_store.get(event.compartment, &event.payload_hash);
                assert_eq!(
                    stored.expect("a blob read").as_deref(),
                    Some(sender_bundle.as_bytes())
                );
            }
        }
    }
    let root = service.case.root();
    assert_eq!(holding(root, "marker-9z"), Vec::<std::path::PathBuf>::new());
    assert!(!holding(root, ALPHA).is_empty(), "the control");
    service.finish();
}

const STATUS: &[u8] = br#"{"v":1,"command":"status"}"#;

#[test]
fn a_post_ahead_of_the_settled_write_reads_503_on_each_path_and_appends_nothing() {
    let service = Service::new("paths-ahead");
    let (keys, layout) = (support::keys(), service.case.layout());
    let (client, door) = (Client::new(&keys), Door::new(&keys));
    let posts = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&posts);
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            let spool = spool(&layout);
            let ends = || lasts(&spool, &[&label(ALPHA), &label(BETA), "triage", "intake"]);
            let before = ends();
            for path in [FIRST, SECOND] {
                for feed in ["dst", "mail"] {
                    let answer = door.post(path, envelope(feed, "k", "null").as_bytes());
                    assert_eq!(answer, support::UNAVAILABLE, "{path} {feed}");
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            }
            assert_eq!(ends(), before);
        }
    });
    let after = vec![posts_of_both()];
    let mut host = support::host(&service.clock, configured::wait(&keys, after), stops);
    host.on_launch = configured::child("fixed");
    let root = service.case.root();
    let status = configured::entry(root, host, &client.program(), names(BOTH));
    assert_eq!((status, posts.load(Ordering::SeqCst)), (0, 4));
    assert_eq!(support::events(&service.records()).len(), 2, "the control");
    client.finish();
    service.finish();
}

fn posts_of_both() -> Phase<'static> {
    let empty = envelope("dst", "k", "null");
    posts(&[(FIRST, empty.clone()), (SECOND, empty)])
}

struct Taken<'a>(&'a mut dyn std::io::Read, u64);

impl std::io::Read for Taken<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.0.read(buffer)?;
        self.1 += u64::try_from(count).expect("a count of bytes");
        Ok(count)
    }
}

#[test]
fn a_path_whose_place_the_door_s_list_lacks_reads_503_and_appends_nothing() {
    use tod::serve::endpoints::{Endpoints, Sink, handler};
    use tod::serve::{run::Stepper, wire::service_ports};
    use tod_listener_https::{Gate, Handler, Listener};
    configured::close_inherited();
    let (service, keys) = (Service::new("paths-short-list"), support::keys());
    let launch = configured::child("fixed");
    let wired = configured::wired(&service.case, configured::names(), launch);
    let wired = wired.expect("the configured root wires");
    let (clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
    let ports = service_ports(&wired.opened, &wired.fixed, clock, entropy);
    let stepper = Stepper::new(ports.clone(), wired.fixed.runner.clone()).expect("a stepper");
    let settled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let endpoints = Endpoints {
        producer: wired.producer.clone(),
        spool: wired.opened.spool.clone(),
        wake: Arc::new(|| {}),
        stops: support::no_stops(),
        shown: support::board(&stepper, &wired.health, &wired.opened.spool).shown,
        ports,
        root: service.case.root().to_path_buf(),
        sink: Sink::new(&wired.layout, &wired.opened),
        settled: settled.clone(),
    };
    let inner = handler(endpoints);
    let reads = Arc::new(Mutex::new(Vec::new()));
    let handled = Arc::clone(&reads);
    let handler: Handler = Box::new(move |admission, body| {
        let mut taken = Taken(body, 0);
        let answer = inner(admission, &mut taken);
        let read = (admission.length(), taken.1);
        handled.lock().expect("the reads").push(read);
        answer
    });
    let words = [Some("first"), Some("second")];
    let gate = Gate::for_projects(&keys.front_pem, &words).expect("the front's anchor");
    let listener = Listener::new(&keys.key_pem, &keys.chain_pem, gate).expect("a listener");
    let bound = listener.bind(std::net::Ipv4Addr::LOCALHOST.into(), 0);
    let bound = bound.expect("a bind on loopback");
    let (address, client) = (bound.address(), support::client(&keys, true));
    let serving = bound.serve(handler).expect("the workers start");
    let post = |path: &str, feed: &str| {
        let sent = support::post(path, envelope(feed, "k", "null").as_bytes());
        support::exchange(address, &client, &sent)
    };
    let ends = || {
        lasts(
            &wired.producer,
            &[&label(ALPHA), &label(BETA), "triage", "intake"],
        )
    };
    let before = ends();
    let unavailable = |path: &str| {
        for feed in ["dst", "mail"] {
            assert_eq!(post(path, feed), support::UNAVAILABLE, "{path} {feed}");
            let read = std::mem::take(&mut *reads.lock().expect("the reads"));
            let whole =
                matches!(read[..], [(declared, taken)] if declared > 0 && taken == declared);
            assert!(whole, "{path} {feed}: the body is read whole: {read:?}");
        }
        assert_eq!(ends(), before, "{path}");
    };
    unavailable(FIRST);
    unavailable(SECOND);
    settled.store(true, Ordering::Release);
    unavailable(FIRST);
    unavailable(SECOND);
    let status = support::exchange(address, &client, &support::post("/v1/operator", STATUS));
    assert_eq!(support::document(&status)["exit"], 0, "the control");
    drop((serving, stepper, wired));
    service.finish();
}

#[test]
fn each_path_stores_under_the_project_whose_word_the_gate_numbered_at_that_place() {
    const TURNED: &str = "acme/gamma:4000000000:second acme/beta:5000000000:first";
    let turned = [(SECOND, "acme/gamma"), (FIRST, BETA)];
    let labels = turned.map(|(_, name)| label(name));
    assert!(turned[0].1 > turned[1].1 && labels[0] > labels[1]);
    let (service, sources) = (Service::new("paths-turned"), labels.clone());
    let layout = service.case.layout();
    let phase: Phase<'static> = Box::new(move |door| {
        let spool = spool(&layout);
        let ends = || lasts(&spool, &[&sources[0], &sources[1], "triage", "intake"]);
        let mut expected = ends();
        for (place, (path, name)) in turned.into_iter().enumerate() {
            accept(door, path, &envelope("dst", path, "null"));
            expected[place] += 1;
            assert_eq!(ends(), expected, "{path} is the path of {name}");
        }
    });
    service.served("fixed", TURNED, vec![phase]);
    for ((path, name), own) in turned.into_iter().zip(&labels) {
        let events = service.events(own);
        let stored = events
            .iter()
            .map(|one| (one.delivery_id.key().as_str(), one.scope));
        let stored: Vec<_> = stored.collect();
        assert_eq!(stored, [(path, service.scope(own).id)], "{name}");
    }
    service.finish();
}

fn status_lines(door: &Door) -> Vec<String> {
    let answer = support::document(&door.post("/v1/operator", STATUS));
    assert_eq!(answer["exit"], 0, "{answer}");
    let lines = answer["out"].as_array().expect("the lines").iter();
    let text = |line: &Value| line.as_str().expect("a line").to_owned();
    lines.map(text).collect()
}

/// The word `tod status` over the stopped root, with no name of the agent in its environment.
fn word_lines(service: &Service, word: &str) -> (Option<i32>, Vec<String>, String) {
    word_with_record(service, word, None)
}

type Ended = (Option<i32>, Vec<String>, String);

fn word_with_record(service: &Service, word: &str, record: Option<&Path>) -> Ended {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command
        .arg(word)
        .arg(service.case.layout().data())
        .args(record)
        .env_clear();
    let ran = support::ran_with(command, word, "");
    let out = String::from_utf8(ran.stdout).expect("UTF-8");
    let err = String::from_utf8(ran.stderr).expect("UTF-8");
    let lines: Vec<_> = out.lines().map(str::to_owned).collect();
    let ended = lines.iter().flat_map(|line| [line.as_str(), "\n"]);
    assert_eq!(out, ended.collect::<String>());
    (ran.status.code(), lines, err)
}

fn subjects<'a>(lines: &'a [String], kind: &str) -> Vec<&'a str> {
    let opens = format!("alert kind={kind} subject=");
    let own = lines.iter().filter_map(|line| line.strip_prefix(&opens));
    own.filter_map(|line| line.split(' ').next()).collect()
}

/// The members of the line `spool source=<source>` from `append_failure_kind` on.
fn append_failure(lines: &[String], source: &str) -> String {
    let opens = format!("spool source={source} ");
    let mut own = lines.iter().filter(|line| line.starts_with(&opens));
    let (line, further) = (own.next().expect("the source's line"), own.next());
    assert_eq!(further, None, "one line of {source}");
    let at = line.find("append_failure_kind=").expect("the member");
    line[at..].to_owned()
}

#[test]
fn a_failed_append_of_a_project_shows_in_its_own_line_of_the_operator_s_status() {
    let own = |name: &str| match name {
        "intake" | "triage" => (name.to_owned(), String::new()),
        _ => (label(name), format!(" project={name}")),
    };
    let none = configured::names();
    for (set, path, name, sibling, feed, other) in [
        (names(BOTH), FIRST, ALPHA, SECOND, "dst", BETA),
        (names(BOTH), SECOND, BETA, FIRST, "dst", ALPHA),
        (none, LANDED, "triage", LANDED, "mail", "intake"),
    ] {
        let service = Service::new("paths-append");
        let (layout, stepped) = (service.case.layout(), service.clock.clone());
        let lifted = service.case.layout();
        let read = move |door: &Door, kind: &str, age: &str| {
            let lines = status_lines(door);
            let member = |kind: &str, age: &str| {
                format!("append_failure_kind={kind} append_failure_age_ms={age}")
            };
            for (row, reads) in [(name, member(kind, age)), (other, member("-", "-"))] {
                let (source, end) = own(row);
                assert_eq!(append_failure(&lines, &source), reads + &end);
            }
            assert_eq!(append_failure(&lines, "intake"), member("-", "-"));
            let refused = lines.iter().filter(|line| line.contains("=refused "));
            assert_eq!(refused.count(), usize::from(kind == "refused"), "{lines:?}");
            let health = door.health();
            let rows = [&health["sources"], &health["projects"]].map(Value::as_array);
            let rows = rows.into_iter().flatten().flatten();
            let roster = Vec::from_iter(rows.clone().map(|row| &row["source"]));
            let whole = ["triage", "intake", &label(ALPHA), &label(BETA)];
            assert_eq!(roster, whole[..if path == LANDED { 2 } else { 4 }]);
            let named = "source append_failure_kind append_failure_age_ms state".split(' ');
            let rows = rows.map(|row| Vec::from_iter(named.clone().map(|name| row.get(name))));
            let failed = rows.filter(|row| row[1..3] != [Some(&Value::Null); 2]);
            let reason = health.get("reason").expect("a reason");
            let shown = serde_json::json!([health["status"], reason, Vec::from_iter(failed)]);
            let row = (own(name).0, kind, age.parse::<u64>().ok(), "unreadable");
            let refuses = serde_json::json!(["degraded", "source_refuses_posts", [row]]);
            let clear = serde_json::json!(["healthy", null, []]);
            assert_eq!(shown, if kind == "refused" { refuses } else { clear });
        };
        let empty = |id: &str| envelope("dst", id, "null");
        let phases: Vec<Phase<'static>> = vec![
            Box::new(move |door| {
                let ceiling = i64::try_from((START << 20) + (1 << 20)).expect("a position");
                let planted = support::spool_file(&layout).execute(
                    "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
                    rusqlite::params![own(name).0.as_bytes(), ceiling],
                );
                planted.expect("a source at its ceiling");
                let answer = door.post(path, empty("a").as_bytes());
                assert_eq!(answer, support::UNAVAILABLE);
            }),
            Box::new(move |door| {
                read(door, "refused", "0");
                accept(door, sibling, &envelope(feed, "b", "null"));
                stepped.advance(7);
            }),
            Box::new(move |door| {
                read(door, "refused", "7");
                let sql = "DELETE FROM source WHERE name = ?1";
                let gone = support::spool_file(&lifted).execute(sql, [own(name).0.as_bytes()]);
                assert_eq!(gone, Ok(1), "the ceiling is lifted");
                accept(door, path, &empty("a"));
            }),
            Box::new(move |door| read(door, "-", "-")),
        ];
        configured::served(&service.case, &service.clock, "fixed", set, phases).finish();
        service.finish();
    }
}

#[test]
fn old_work_of_each_project_raises_its_alert_from_the_loop_and_from_the_status_word() {
    let service = Service::new("paths-old");
    let stepped = service.clock.clone();
    let (records, clock) = (service.case.layout(), service.clock.clone());
    let mut both = [label(ALPHA), label(BETA)];
    both.sort_unstable();
    let shown = both.clone();
    let pending = |door: &Door| {
        door.post("/v1/operator", br#"{"v":1,"command":"pause"}"#);
        for path in [FIRST, SECOND] {
            accept(door, path, &envelope("dst", "old", "null"));
            accept(door, path, &envelope("mail", "old", "null"));
        }
    };
    let phases: Vec<Phase<'static>> = vec![
        Box::new(pending),
        Box::new(move |_| stepped.advance(60_001)),
        Box::new(move |door| {
            let records = support::open_records(&records, &clock);
            let raised = alerts(&records, AlertKind::OldWork);
            let keys = shown
                .each_ref()
                .map(|own| vec![Key::SourceCursor(source(own))]);
            assert_eq!(raised, keys, "the loop's own raise");
            assert_eq!(subjects(&status_lines(door), "pending"), shown);
        }),
    ];
    service.served("fixed", BOTH, phases);
    service.finish();

    let mut service = Service::new("paths-old-stopped");
    service.clock = StoreClock::at(LATER);
    service.served("fixed", BOTH, vec![Box::new(pending)]);
    let (code, lines, err) = word_lines(&service, "status");
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(
        subjects(&lines, "pending").is_empty(),
        "fresh work: {lines:?}"
    );
    service.clock.advance(60_001);
    let records = service.records();
    assert_eq!(
        records.now().expect("store time").as_millis(),
        LATER + 60_001
    );
    put(&records, Record::Scope(service.scope("triage")));
    assert!(alerts(&records, AlertKind::OldWork).is_empty());
    drop(records);
    let (code, lines, err) = word_lines(&service, "status");
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert_eq!(subjects(&lines, "pending"), both, "{lines:?}");
    let keys = both.map(|own| vec![Key::SourceCursor(source(&own))]);
    assert_eq!(
        alerts(&service.records(), AlertKind::OldWork),
        keys,
        "the stopped word's own raise"
    );
    service.finish();
}

/// A store time that the host's clock stays behind, so the stopped root reads at the time of its last commit.
const LATER: u64 = 4_000_000_000_000;

#[test]
fn the_word_status_shows_a_sound_root_with_no_stale_line_and_a_planted_stale_cursor_with_its_alert()
{
    let mut service = Service::new("paths-status");
    service.clock = StoreClock::at(LATER);
    let bodies = [("dst", "one"), ("mail", "one"), ("dst", "two")];
    let bodies = bodies.map(|(feed, id)| (FIRST, envelope(feed, id, "null")));
    service.served("fixed", BOTH, vec![posts(&bodies)]);
    let (code, lines, err) = word_lines(&service, "status");
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert!(
        !lines.iter().any(|line| line.contains("stale")),
        "{lines:?}"
    );
    for (name, left) in [(ALPHA, 1_048_574), (BETA, 1_048_576)] {
        let own = label(name);
        let opens = format!("source={own} state=quiet ");
        assert!(
            lines.iter().any(|line| line.starts_with(&opens)),
            "{lines:?}"
        );
        let line = format!(
            "spool source={own} layout={} left={left} unread=0 range=open append_failure_kind=- \
             append_failure_age_ms=- project={name}",
            tod_intake_spool::LAYOUT
        );
        assert_eq!(
            lines.iter().filter(|own| **own == line).count(),
            1,
            "{lines:?}"
        );
    }
    let records = service.records();
    for source in [&label(BETA), "triage"] {
        let (mut cursor, _) = configured::registered(&records, source);
        let checked = cursor.checked_at.expect("a good check").as_millis();
        let stale = checked - cursor.stale_after_ms - 1;
        cursor.checked_at = Some(Timestamp::from_millis(stale));
        put(&records, Record::SourceCursor(cursor));
    }
    let raised = alerts(&records, AlertKind::StaleIntake);
    assert_eq!(raised, Vec::<Vec<Key>>::new(), "ahead of the word");
    drop(records);
    let (code, lines, _) = word_lines(&service, "status");
    assert_eq!(code, Some(0));
    let stale = [&label(BETA), "triage"];
    assert_eq!(subjects(&lines, "stale"), stale, "{lines:?}");
    let keys = stale.map(|own| vec![Key::SourceCursor(source(own))]);
    let raised = alerts(&service.records(), AlertKind::StaleIntake);
    assert_eq!(raised, keys, "the word's own raise");
    service.finish();
}

#[test]
fn the_further_lines_of_status_stand_between_the_spool_s_landed_line_and_the_store_s_line() {
    let service = Service::new("paths-status-order");
    service.served("fixed", BOTH, vec![posts_of_both()]);
    let (code, lines, _) = word_lines(&service, "status");
    assert_eq!(code, Some(0));
    let spool = |line: &String| line.starts_with("spool source=");
    let first = lines.iter().position(spool).expect("a line of the spool");
    assert!(
        lines[first].starts_with("spool source=intake "),
        "{lines:?}"
    );
    let (first, own) = (first + 1, &lines[first + 1]);
    assert!(own.starts_with("spool source=triage "), "{own}");
    assert!(!own.contains(" project="), "{own}");
    let further = &lines[first + 1..first + 3];
    let project = |line: &String| line.split(" project=").nth(1).map(str::to_owned);
    let mut named: Vec<_> = further.iter().filter_map(project).collect();
    named.sort_unstable();
    assert_eq!(named, [ALPHA, BETA], "{lines:?}");
    assert!(further.iter().all(spool), "{lines:?}");
    assert!(lines[first + 3].starts_with("store "), "{lines:?}");
    service.finish();
}

#[test]
fn the_operator_s_status_ends_with_one_line_where_the_stored_projects_do_not_read() {
    let service = Service::new("paths-status-unread");
    let (layout, clock) = (service.case.layout(), service.clock.clone());
    let unread: Phase<'static> = Box::new(move |door: &Door| {
        assert!(!status_lines(door).is_empty(), "the control");
        let records = support::open_records(&layout, &clock);
        let (mut cursor, _) = configured::registered(&records, "triage");
        cursor.source = source("other");
        put(&records, Record::SourceCursor(cursor));
        drop(records);
        let answer = support::document(&door.post("/v1/operator", STATUS));
        let line = serde_json::json!(["tod status: the status read failed"]);
        assert_eq!(answer["exit"], 1, "{answer}");
        assert_eq!(answer["err"], line, "{answer}");
        assert_eq!(answer["out"], serde_json::json!([]), "{answer}");
    });
    service.served("fixed", BOTH, vec![unread]);
    service.finish();
}

const SHARES: [u64; 2] = [5_000_000_000, 4_000_000_000];
const ROOT_PART: u64 = CAP - SHARES[0] - SHARES[1];

/// `planted` puts a spend row of `settled` with one hold for each of `amounts` at the scope of the source `of`.
fn planted(records: &dyn RecordStore, of: &str, settled: u64, amounts: &[u64]) {
    let (_, scope) = configured::registered(records, of);
    let at = Timestamp::from_millis(START);
    let hold = |(draw, amount): (u128, &u64)| {
        let id = CorrelationId::mint(at, draw).expect("an id");
        Hold::new(id, Cost::from_billionths(*amount), at)
    };
    let mut row = Spend::new(scope.id, scope.compartment, at);
    row.settled = Cost::from_billionths(settled);
    row.holds = (1..).zip(amounts).map(hold).collect();
    put(records, Record::Spend(row));
}

/// Each argument behind `service` holds the settled spend and the reserved sum of one scope.
fn spend_lines(service: &Service, root: [u64; 2], alpha: [u64; 2], beta: [u64; 2]) -> Vec<String> {
    let line = |of: &str, [settled, reserved]: [u64; 2], cap: u64| {
        let scope = service.scope(of).id;
        format!(
            "spend source={of} scope={scope} settled_billionths={settled} \
             reserved_billionths={reserved} cap_billionths={cap}"
        )
    };
    let projects = [(ALPHA, alpha, SHARES[0]), (BETA, beta, SHARES[1])];
    let mut own = projects.map(|(name, figures, cap)| {
        let label = label(name);
        let line = format!("{} project={name}", line(&label, figures, cap));
        (label, line)
    });
    own.sort_unstable();
    let [first, last] = own.map(|(_, line)| line);
    vec![line("triage", root, ROOT_PART), first, last]
}

fn behind_store(lines: &[String]) -> &[String] {
    let store = lines.iter().position(|line| line.starts_with("store "));
    &lines[store.expect("the store's line") + 1..]
}

type Kept = Arc<Mutex<Vec<Vec<String>>>>;

fn asked(kept: &Kept) -> Phase<'static> {
    let kept = Arc::clone(kept);
    Box::new(move |door| kept.lock().expect("the lines").push(status_lines(door)))
}

fn taken(kept: &Kept) -> Vec<Vec<String>> {
    std::mem::take(&mut *kept.lock().expect("the lines"))
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn both_roads_of_status_print_the_stored_spend_of_the_root_and_of_each_project() {
    let service = Service::new("paths-spend");
    let one = vec![posts(&[(FIRST, bundle("k", 1))])];
    let counts = service.sessions(Some(BOTH), |_, own| own, one);
    assert_eq!(counts, [1, 1, 1]);
    let charged = service.spend(&label(ALPHA)).expect("a spend row");
    assert_eq!(charged.settled.billionths(), CHARGE);
    planted(&service.records(), "triage", 20, &[3, 4]);
    planted(&service.records(), &label(ALPHA), CHARGE, &[5]);
    assert_eq!(service.spend(&label(BETA)), None);
    let want = spend_lines(&service, [20, 7], [CHARGE, 5], [0, 0]);

    let (code, lines, err) = word_lines(&service, "status");
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let (last, own) = behind_store(&lines).split_last().expect("lines");
    assert_eq!(own, want);
    assert!(last.starts_with("service status="), "{last}");
    let named = |opens: &str| {
        let own = lines.iter().filter(|line| line.starts_with(opens));
        let named = own.filter_map(|line| line.split(" project=").nth(1));
        named.collect::<Vec<_>>()
    };
    assert_eq!(
        named("spend "),
        named("spool "),
        "one order of the projects"
    );

    let kept = Kept::default();
    service.served("fixed", BOTH, vec![asked(&kept)]);
    assert_eq!(behind_store(&taken(&kept)[0]), want, "the operator's road");
    service.finish();
}

fn pipe(dir: &Path, name: &str) -> File {
    let pipe = dir.join(name);
    let made = Command::new("mkfifo").arg(&pipe).status();
    assert!(made.expect("the program mkfifo").success());
    let opened = File::options().read(true).write(true).open(pipe);
    opened.expect("the pipe")
}

/// The client writes a line to the first pipe at each call and answers once it has read a line of the second.
fn waiting(keys: &Keys) -> (Client, [File; 2]) {
    let client = Client::new(keys);
    let program = client.program();
    let dir = program.parent().expect("the client's directory");
    let pipes = ["called", "gate"].map(|name| pipe(dir, name));
    let script = std::fs::read_to_string(&program).expect("the client's script");
    let answer = format!("printf '%s' '{ANSWER}'\n");
    let (head, _) = script.split_once(&answer).expect("the answer's line");
    let dir = dir.display();
    let waits = format!("echo > '{dir}/called'\nread _ < '{dir}/gate'\n");
    std::fs::write(&program, format!("{head}{waits}{answer}")).expect("the client's script");
    (client, pipes)
}

#[test]
fn the_operator_s_status_shows_the_reservation_of_a_call_in_flight_and_its_charge_behind_it() {
    let service = Service::new("paths-in-flight");
    let keys = support::keys();
    let (client, [mut called, mut gate]) = waiting(&keys);
    let (door, kept) = (Door::new(&keys), Kept::default());
    let mut calls = called.try_clone().expect("the pipe");
    let open = gate
        .try_clone()
        .expect("a gate that stays open to a late reader");
    let asking = std::thread::spawn(move || {
        let (mut seen, mut word) = (Vec::new(), [0]);
        while seen.len() < 2 && calls.read_exact(&mut word).is_ok() && word == *b"\n" {
            seen.push(status_lines(&door));
            gate.write_all(b"\n").expect("the gate opens");
        }
        seen
    });
    let phases = vec![posts(&[(FIRST, bundle("k", 1))]), asked(&kept)];
    let wait = configured::wait(&keys, phases);
    let mut host = support::host(&service.clock, wait, support::no_stops());
    host.on_launch = configured::child("calls 2");
    let mut names = names(BOTH);
    names[6] = Some("1000000".into());
    let root = service.case.root();
    let status = configured::entry(root, host, &client.program(), names);
    assert_eq!(status, 0);
    drop(open);
    called.write_all(b"x").expect("a word that ends the thread");
    let mut seen = asking.join().expect("the lines of each call");
    seen.extend(taken(&kept));
    let own = [[0, HOLD], [CHARGE, HOLD], [2 * CHARGE, 0]];
    let want = own.map(|own| spend_lines(&service, [0, 0], own, [0, 0]));
    let seen: Vec<_> = seen.iter().map(|lines| behind_store(lines)).collect();
    assert_eq!(seen, want);
    client.finish();
    service.finish();
}

fn damaged(layout: &Layout) {
    damaged_of(layout, RecordKind::Spend);
}

fn damaged_of(layout: &Layout, kind: RecordKind) {
    let store = layout.data().join(tod::stores::RECORDS).join("store.db");
    let store = rusqlite::Connection::open(store).expect("the case's connection");
    let kind = kind.code();
    let damaged = store.execute("UPDATE record SET body = x'00' WHERE kind = ?1", [kind]);
    assert_eq!(damaged, Ok(1), "the one row of its kind");
}

#[test]
fn a_spend_row_that_does_not_read_or_passes_the_range_ends_both_roads_with_the_landed_line() {
    const FAILED: &str = "tod status: the status read failed";
    let service = Service::new("paths-spend-unread");
    service.served("fixed", BOTH, Vec::new());
    let (layout, clock) = (service.case.layout(), service.clock.clone());
    let ends = move |door: &Door| {
        let answer = support::document(&door.post("/v1/operator", STATUS));
        let ended = serde_json::json!({"v": 1, "exit": 1, "out": [], "err": [FAILED]});
        assert_eq!(answer, ended);
    };
    let phase = Box::new(move |door: &Door| {
        let records = support::open_records(&layout, &clock);
        for of in ["triage", &label(BETA)] {
            planted(&records, of, u64::MAX, &[1]);
            ends(door);
            planted(&records, of, u64::MAX, &[]);
            assert_eq!(
                behind_store(&status_lines(door)).len(),
                3,
                "{of}: the control"
            );
        }
    });
    service.served("fixed", BOTH, vec![phase]);
    let ended = (Some(1), Vec::new(), format!("{FAILED}\n"));
    for of in ["triage", &label(BETA)] {
        planted(&service.records(), of, u64::MAX, &[1]);
        assert_eq!(word_lines(&service, "status"), ended, "{of}");
        planted(&service.records(), of, 0, &[]);
    }
    service.finish();

    let service = Service::new("paths-spend-damaged");
    service.served("fixed", BOTH, Vec::new());
    planted(&service.records(), &label(ALPHA), 1, &[]);
    let layout = service.case.layout();
    let phase = Box::new(move |door: &Door| {
        assert_eq!(behind_store(&status_lines(door)).len(), 3, "the control");
        damaged(&layout);
        ends(door);
    });
    let keys = support::keys();
    let (client, wait) = (Client::new(&keys), configured::wait(&keys, vec![phase]));
    let mut host = support::host(&service.clock, wait, support::no_stops());
    host.on_launch = configured::child("fixed");
    let root = service.case.root();
    let status = configured::entry(root, host, &client.program(), names(BOTH));
    assert_eq!(status, 1, "the loop ends at the store's fault");
    let health = support::status(&service.case.layout());
    assert_eq!(health, support::unhealthy("stores"));
    client.finish();
    assert_eq!(word_lines(&service, "status"), ended, "the damaged row");
    service.finish();
}

fn budget_alerts(lines: &[String]) -> Vec<&str> {
    let own = lines.iter().map(String::as_str);
    own.filter(|line| line.starts_with("alert kind=budget "))
        .collect()
}

fn budget_line(scope: &Scope) -> String {
    let onset = scope.created_at.as_millis();
    let subject = scope.id;
    format!("alert kind=budget subject={subject} onset_ms={onset} recorded=yes")
}

#[test]
fn a_call_denied_at_a_project_s_share_lists_its_alert_on_both_roads_until_its_scope_row_moves() {
    let service = Service::new("paths-budget-alert");
    let (_, projects) = project_caps(&service, [HOLD, HOLD]);
    let kept = Kept::default();
    let one = posts(&[(FIRST, bundle("one", 1))]);
    let phases = vec![asked(&kept), one, asked(&kept)];
    let counts = service.sessions(Some(&projects), |_, _| denied(1), phases);
    assert_eq!(counts, [1, 0, 1], "one call answered and the next denied");
    let own = service.scope(&label(ALPHA));
    let line = budget_line(&own);
    let seen = taken(&kept);
    let seen: Vec<_> = seen.iter().map(|lines| budget_alerts(lines)).collect();
    assert_eq!(seen, [vec![], vec![line.as_str()]], "the operator's road");
    for word in ["a first word", "a second word"] {
        let (code, lines, err) = word_lines(&service, "status");
        assert_eq!((code, err.as_str()), (Some(0), ""), "{word}");
        assert_eq!(budget_alerts(&lines), [line.as_str()], "{word}");
    }
    put(&service.records(), Record::Scope(own));
    let (code, lines, err) = word_lines(&service, "status");
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert_eq!(behind_store(&lines).len(), 4, "the word printed its lines");
    assert_eq!(budget_alerts(&lines), [""; 0], "a new version of the row");
    service.finish();
}

#[test]
fn a_root_with_no_triage_pair_prints_no_spend_line_and_lists_its_stored_budget_alert() {
    let service = Service::new("paths-no-triage");
    let kept = Kept::default();
    let served = |phases| {
        let (case, clock) = (&service.case, &service.clock);
        configured::served(case, clock, "fixed", Names::default(), phases).finish();
    };
    served(vec![asked(&kept)]);
    let scope = service.scope("intake");
    planted(&service.records(), "intake", 1, &[2]);
    let row = service.records().get(&Key::Scope(scope.id));
    let version = row.expect("a read").expect("the scope's row").version();
    let alert = Alert::Budget {
        scope: scope.id,
        onset: scope.created_at,
        version,
    };
    let note = alert.note(scope.scope, scope.compartment, scope.created_at);
    put(&service.records(), Record::Note(note.expect("a note")));
    served(vec![asked(&kept)]);
    let mut seen = taken(&kept);
    let (code, mut lines, err) = word_lines(&service, "status");
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let last = lines.pop().expect("the service's line");
    assert!(last.starts_with("service status="), "{last}");
    seen.push(lines);
    let line = budget_line(&scope);
    let want = [vec![], vec![line.as_str()], vec![line.as_str()]];
    for (lines, want) in seen.iter().zip(want) {
        assert_eq!(behind_store(lines), [""; 0], "{lines:?}");
        assert_eq!(budget_alerts(lines), want);
    }
    assert_eq!(seen.len(), 3);
    service.finish();
}

#[test]
fn replace_spool_waits_for_each_project_s_deliveries_and_exchanges_a_range_that_a_project_alone_used()
 {
    let service = Service::new("paths-replace");
    let none = || vec![Box::new(|_: &Door| {}) as Phase<'static>];
    service.served("fixed", BOTH, none());
    let data = service.case.layout().data().to_path_buf();
    let spools = || {
        let names = support::listing(&data).into_iter().map(|(name, _)| name);
        let own = names.filter(|name| name.starts_with(SPOOL));
        own.collect::<Vec<_>>()
    };
    let mut projects = [ALPHA, BETA].map(|name| (label(name), name));
    projects.sort_unstable();
    let refused = |text: &str, found: &str| {
        let read = || {
            let sources = [&label(ALPHA), &label(BETA), "triage", "intake"];
            (service.rows(), lasts(&service.spool(), &sources), spools())
        };
        let before = read();
        let (code, lines, err) = word_lines(&service, "replace-spool");
        assert_eq!((code, lines), (Some(1), vec![]));
        assert_eq!(err, format!("tod replace-spool: {text} found={found}\n"));
        assert_eq!(read(), before, "nothing is exchanged");
    };
    let whole = "the spool's whole range is left (left=1048576); nothing is to replace";
    let mut found = "-".to_owned();
    for (at, name) in [ALPHA, BETA].into_iter().enumerate() {
        refused(whole, &found);
        let id = format!("left-{at}");
        fill(&service.case.layout(), name, [id].into_iter());
        let own = label(name);
        let last = lasts(&service.spool(), &[&own])[0];
        let unread = format!(
            "deliveries of the spool's source {own} are not acknowledged (acknowledged={} \
             last={last} project={name}); run the configured service to acknowledge the deliveries, stop it, and retry \
             replace-spool",
            last - 1
        );
        refused(&unread, &found);
        service.served("fixed", BOTH, none());
        let read = |of: &str| lasts(&service.spool(), &[of])[0];
        let ahead = [read("intake"), read(&projects[0].0), read(&projects[1].0)];
        let (code, lines, err) = word_lines(&service, "replace-spool");
        assert_eq!((code, err.as_str(), lines.len()), (Some(0), "", 3));
        let line = |of: &str, ahead: u64, used: bool| {
            format!(
                "spool source={of} left_ahead={} left_behind=1048576 range_ahead=open range_behind=open \
                 last_ahead={ahead} last_behind={}",
                1_048_576 - u64::from(used),
                read(of)
            )
        };
        let new = |name: &String| name.starts_with("spool-retired-") && *name != found;
        let retired = spools().into_iter().find(new).expect("the retired spool");
        let intake = line("intake", ahead[0], false);
        assert_eq!(
            lines[0],
            format!("{intake} retired={retired} found={found}")
        );
        found = retired;
        for ((own, project), (line_read, ahead)) in
            projects.iter().zip(lines[1..].iter().zip(&ahead[1..]))
        {
            let line = line(own, *ahead, *project == name);
            assert_eq!(*line_read, format!("{line} project={project}"));
        }
        assert_eq!(
            spools().len(),
            at + 2,
            "each old spool stands beside the new one"
        );
    }
    service.served("fixed", BOTH, vec![posts_of_both()]);
    for name in [ALPHA, BETA] {
        let stored = service.events(&label(name)).len();
        assert_eq!(stored, 2, "{name}: ahead of the exchange and behind it");
    }
    service.finish();
}

#[test]
fn a_paused_triage_root_leaves_the_event_of_each_project_unbound() {
    let service = Service::new("paths-paused");
    service.served("fixed", BOTH, Vec::new());
    let mut root = service.scope("triage");
    root.paused_at = Some(Timestamp::from_millis(START));
    put(&service.records(), Record::Scope(root));
    service.served("fixed", BOTH, vec![posts_of_both()]);
    let events = support::events(&service.records());
    let read: Vec<_> = events.iter().map(|one| (one.status, one.task)).collect();
    assert_eq!(read, [(EventStatus::Pending, None); 2]);
    assert_eq!(support::tasks(&service.records()), []);
    service.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn work_that_triage_took_ahead_of_the_first_gain_ends_under_its_root_with_the_landed_lines() {
    let service = Service::new("paths-ahead-of-gain");
    let paused: Phase<'static> = Box::new(|door| {
        door.post("/v1/operator", br#"{"v":1,"command":"pause"}"#);
        accept(door, LANDED, &bundle("waits", 1));
    });
    assert_eq!(service.sessions(None, |_, own| own, vec![paused]), [0; 3]);
    let waiting = service.events("triage");
    let [event] = &waiting[..] else {
        panic!("one event: {waiting:?}");
    };
    assert_eq!((event.status, event.task), (EventStatus::Pending, None));
    let unread = tod::triage::route::route(bundle("unread", 2).as_bytes());
    let unread = unread.expect("a routed bundle").arrival;
    let spool = service.spool();
    let triage = source("triage");
    assert_eq!(spool.acked(&triage), spool.last(&triage), "acknowledged");
    spool.append(&triage, &unread).expect("a delivery");
    drop(spool);
    let resumed: Phase<'static> = Box::new(|door| {
        door.post("/v1/operator", br#"{"v":1,"command":"resume"}"#);
    });
    let counts = service.sessions(Some(BOTH), |_, own| own, vec![resumed]);
    assert_eq!(counts, [2, 2, 2]);
    let root = service.scope("triage").id;
    let tasks = support::tasks(&service.records());
    let states: Vec<_> = tasks.iter().map(|task| (task.scope, task.state)).collect();
    assert_eq!(states, [(root, TaskState::Done); 2]);
    let mut lines = service.lines();
    lines.sort_unstable();
    let mut expected: Vec<_> = service.events("triage").iter().map(landed_line).collect();
    expected.sort_unstable();
    assert_eq!(lines, expected);
    for name in [ALPHA, BETA] {
        assert_eq!(service.events(&label(name)), [], "{name}");
        assert_eq!(service.spend(&label(name)), None, "{name}");
    }
    service.finish();
}

/// The judgment of a new finding in the bytes that a build with no project writes, for a bundle of `bundle`.
fn landed_line(event: &Event) -> String {
    let key = event.delivery_id.key().as_str();
    let seed = if key == "waits" { 1 } else { 2 };
    let [finding] = &event.subjects[..] else {
        panic!("one finding: {event:?}");
    };
    format!(
        r#"{{"verdict":"new","v":1,"delivery":{{"key":"{key}","event":"{}","payload":"{}"}},"finding":"{finding}","observed":{{"build":"b","seed":{seed},"invariant":"i"}},"reproduction":null,"suspected_cause":"a guess"}}"#,
        event.id,
        support::hex(event.payload_hash.as_bytes()),
    )
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_delivery_handled_under_triage_and_sent_again_on_a_path_is_a_repeat_with_no_session() {
    let service = Service::new("paths-again");
    let landed = vec![posts(&[(LANDED, bundle("k", 1))])];
    assert_eq!(service.sessions(None, |_, own| own, landed), [1, 1, 1]);
    let (first, before) = (service.events("triage"), service.lines());
    assert_eq!(verdicts(&before), pairs(&[("new", "k")]));
    let again = vec![posts(&[(FIRST, bundle("k", 1))])];
    let room = "acme/alpha:5000000000:first acme/beta:3999999959:second";
    let counts = service.sessions(Some(room), |_, own| own, again);
    assert_eq!(counts, [1, 0, 0], "the course hosts no session");
    let lines = service.lines();
    assert_eq!(lines[..1], before);
    assert_eq!(verdicts(&lines[1..]), pairs(&[("repeat", "k")]));
    assert_eq!(service.events("triage"), first);
    let own = service.events(&label(ALPHA));
    let [event] = &own[..] else {
        panic!("one event of the project: {own:?}");
    };
    let tasks = support::tasks(&service.records());
    let task = tasks.iter().find(|task| Some(task.id) == event.task);
    let task = task.expect("the event's task");
    let scope = service.scope(&label(ALPHA)).id;
    assert_eq!((task.scope, task.state), (scope, TaskState::Done));
    service.finish();
}

/// The sum of the two holds that a case plants at the root.
const HELD: u64 = 7;

type Said = (Option<i32>, String, String);

const PLAIN: &str = "acme/alpha:5000000000 acme/beta:4000000000";
const ABOVE: &str = "a root with projects serves no scope above its cap:";

fn differs(sum: impl std::fmt::Display, least: u64) -> String {
    format!(
        "TOD_SPEND_CAP is unset or differs from the stored triage cap with the projects' shares, {sum}; it is {CAP}, and the least that fits is {least}"
    )
}

fn whole(act: &str) -> String {
    let whole = act.strip_prefix("cap ").filter(|act| !act.contains(' '));
    whole.map_or_else(String::new, |whole| format!(" whole_billionths={whole}"))
}

/// `tod spend <root> <act>` with no name of the agent in its environment: its status and both streams.
fn said(root: &Path, act: &str) -> Said {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command
        .arg("spend")
        .arg(root)
        .args(act.split(' '))
        .env_clear();
    let ran = support::ran_with(command, act, "");
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    (ran.status.code(), text(ran.stdout), text(ran.stderr))
}

impl Service {
    fn says(&self, act: &str) -> Said {
        said(self.case.layout().data(), act)
    }

    fn refuses(&self, act: &str, text: &str) {
        let (before, line) = (self.rows(), format!("tod spend: {text}\n"));
        assert_eq!(self.says(act), (Some(1), String::new(), line), "{act}");
        assert_eq!(self.rows(), before, "{act}");
    }

    fn repeats(&self, act: &str, line: &str, was: u64) {
        let (before, line) = (
            self.rows(),
            format!("{line}{} was_billionths={was} written=no\n", whole(act)),
        );
        assert_eq!(self.says(act), (Some(0), line, String::new()), "{act}");
        assert_eq!(self.rows(), before, "{act}");
    }

    /// The act moves the row under `key` and puts one note of `text`, whose time is the answer. The status word then
    /// prints `line`.
    fn writes(&self, act: &str, (line, was): (&str, u128), text: &str, key: &Key) -> Timestamp {
        let rows = || self.rows().into_iter().flatten().collect::<Vec<_>>();
        let now = || self.records().now().expect("the store's time");
        let ahead = now();
        let (before, answer) = (rows(), self.says(act));
        let said = format!("{line}{} was_billionths={was} written=yes\n", whole(act));
        assert_eq!(answer, (Some(0), said, String::new()), "{act}");
        let after = rows();
        configured::caps_alone(&before, &after);
        let root = Key::Scope(self.scope("triage").id);
        let parted = act.starts_with("cap") && act.contains('/');
        let own = |own: &Key| own == key || parted && *own == root;
        let other = |row: &&Versioned| !own(&row.record().key());
        assert!(
            before.iter().filter(other).all(|row| after.contains(row)),
            "{act}"
        );
        let fresh = after
            .iter()
            .filter(other)
            .filter(|row| !before.contains(row));
        let fresh: Vec<_> = fresh.map(Versioned::record).collect();
        let [Record::Note(note)] = fresh[..] else {
            panic!("one note beside the row of {act}: {fresh:?}");
        };
        let (Key::Spend(scope) | Key::Scope(scope)) = key else {
            panic!("{key:?} is the row of no act");
        };
        let scope = after
            .iter()
            .find(|row| row.record().key() == Key::Scope(*scope));
        let Some(Record::Scope(scope)) = scope.map(Versioned::record) else {
            panic!("no scope of {key:?}");
        };
        let (at, body) = (note.created_at, ContentHash::of(text.as_bytes()));
        assert!((ahead..=now()).contains(&at), "the store's time: {at:?}");
        let (head, _) = body.as_bytes().split_first_chunk().expect("16 bytes");
        let id = NoteId::mint(at, u128::from_be_bytes(*head)).expect("an id");
        let mut want = Note::new(id, body, scope.scope, scope.compartment, at);
        want.sources = vec![key.clone()];
        assert_eq!(*note, want);
        let data = self.case.layout().data().to_path_buf();
        let stores = tod::stores::open_on(&data, self.clock.host()).expect("the stores");
        let stored = stores.blobs.get(scope.compartment, &body);
        assert_eq!(stored, Ok(Some(text.as_bytes().to_vec())));
        drop(stores);
        let (code, lines, _) = word_lines(self, "status");
        assert_eq!(code, Some(0));
        assert!(lines.iter().any(|own| own == line), "{line}: {lines:?}");
        at
    }

    /// A start that names `cap` and `projects` serves, or ends with `found` and writes nothing.
    fn starts(&self, cap: u64, projects: &str, found: &str) {
        let role = format!("cap {cap}|{projects}");
        if !found.is_empty() {
            return crate::projects::refuses(&self.case, &role, found);
        }
        let ran = support::spawn("projects::child", &role, self.case.root(), &support::LINE);
        let started = String::from_utf8_lossy(&ran.stdout).contains(tod::serve::STARTED);
        assert!(ran.status.success() && started, "{ran:?}");
    }

    /// A session of the root's own, under a start that names `cap`, whose calls behind the first `answered` are
    /// denied.
    fn session_of_the_root(&self, cap: u64, id: &str, answered: usize) {
        let delivery = tod::triage::route::route(bundle(id, 1).as_bytes());
        let delivery = delivery.expect("a routed bundle").arrival;
        let appended = self.spool().append(&source("triage"), &delivery);
        appended.expect("a delivery");
        let (keys, tasks) = (support::keys(), support::tasks(&self.records()).len());
        let (client, quiet) = (Client::new(&keys), Box::new(|_: &Door| {}));
        let wait = configured::wait(&keys, vec![quiet]);
        let mut host = support::host(&self.clock, wait, support::no_stops());
        host.on_launch = Arc::new(move |_| denied(answered));
        let mut names = names(BOTH);
        names[4] = Some(cap.to_string().into());
        names[6] = Some("1000000".into());
        let root = self.case.root();
        assert_eq!(configured::entry(root, host, &client.program(), names), 0);
        assert_eq!(client.read("calls").lines().count(), answered, "{id}");
        client.finish();
        let ended = support::tasks(&self.records());
        assert_eq!(ended.len(), tasks + 1, "one task of {id}");
        assert!(ended.iter().all(|task| task.state == TaskState::Done));
    }
}

/// The line of the root, of a root whose projects spent nothing.
fn root_line(service: &Service, settled: u64, held: u64, cap: u64) -> String {
    let line = spend_lines(service, [settled, held], [0; 2], [0; 2]).swap_remove(0);
    let landed = format!("cap_billionths={ROOT_PART}");
    line.replace(&landed, &format!("cap_billionths={cap}"))
}

#[test]
fn a_carry_raises_the_root_s_spend_alone_and_the_next_call_is_judged_against_it() {
    let service = Service::new("paths-carry");
    service.served("fixed", BOTH, Vec::new());
    let root = service.scope("triage");
    let (key, room) = (Key::Spend(root.id), ROOT_PART - HELD - HOLD);
    for (figure, answered) in [(room, 1), (room + 1, 0)] {
        planted(&service.records(), "triage", 20, &[3, 4]);
        let mut row = service.spend("triage").expect("the planted row");
        let text = format!("tod spend v1: carry from 20 to {figure}");
        let line = root_line(&service, figure, HELD, ROOT_PART);
        service.writes(&format!("carry {figure}"), (&line, 20), &text, &key);
        row.settled = Cost::from_billionths(figure);
        assert_eq!(service.spend("triage"), Some(row.clone()));
        service.session_of_the_root(CAP, &format!("k{answered}"), answered);
        let charged = if answered == 1 { CHARGE } else { 0 };
        row.settled = Cost::from_billionths(figure + charged);
        assert_eq!(service.spend("triage"), Some(row), "behind the session");
    }
    service.finish();

    let service = Service::new("paths-carry-first");
    service.served("fixed", BOTH, Vec::new());
    let own = label(ALPHA);
    let first = |of: &str, figure: u64, name: &str, lines: [&str; 2]| {
        let scope = service.scope(of);
        service.repeats(&format!("carry 0{name}"), lines[0], 0);
        let text = format!("tod spend v1: carry from 0 to {figure}");
        let (act, key) = (format!("carry {figure}{name}"), Key::Spend(scope.id));
        let at = service.writes(&act, (lines[1], 0), &text, &key);
        let mut row = Spend::new(scope.id, scope.compartment, at);
        row.settled = Cost::from_billionths(figure);
        assert_eq!(service.spend(of), Some(row));
    };
    let of_alpha = |settled| {
        let lines = spend_lines(&service, [0; 2], [settled, 0], [0; 2]);
        let own = lines.into_iter().find(|line| line.ends_with(ALPHA));
        own.expect("the project's line")
    };
    let name = format!(" {ALPHA}");
    first(&own, 5, &name, [&of_alpha(0), &of_alpha(5)]);
    assert_eq!(service.spend("triage"), None);
    let line = |settled| root_line(&service, settled, 0, ROOT_PART);
    first("triage", 6, "", [&line(0), &line(6)]);
    service.finish();
}

#[test]
fn a_carry_never_lowers_passes_the_cap_and_leaves_every_other_row() {
    let service = Service::new("paths-carry-refused");
    service.served("fixed", BOTH, Vec::new());
    planted(&service.records(), "triage", 20, &[3, 4]);
    let own = label(ALPHA);
    planted(&service.records(), &own, 30, &[5]);
    let below = "the carry 19 is below the stored spend 20; a carry only raises";
    service.refuses("carry 19", below);
    service.repeats("carry 20", &root_line(&service, 20, HELD, ROOT_PART), 20);
    let most = u64::MAX - HELD;
    let (figure, passes) = (most + 1, "passes the range of a spend");
    let passes = format!("the carry {figure} with the reserved sum 7 {passes}");
    service.refuses(&format!("carry {figure}"), &passes);

    let key = |of: &str| Key::Spend(service.scope(of).id);
    let share = SHARES[0] + 1;
    let lines = spend_lines(&service, [20, HELD], [share, 5], [0; 2]);
    let line = lines.iter().find(|line| line.ends_with(ALPHA));
    let line = line.expect("the project's line");
    let text = format!("tod spend v1: carry from 30 to {share}");
    let act = format!("carry {share} {ALPHA}");
    service.writes(&act, (line, 30), &text, &key(&own));
    service.repeats(&act, line, share);
    let below = format!("the carry 30 is below the stored spend {share}; a carry only raises");
    service.refuses(&format!("carry 30 {ALPHA}"), &below);
    let unnamed = "the root holds no project of that name";
    service.refuses("carry 30 acme/other", unnamed);

    let text = format!("tod spend v1: carry from 20 to {most}");
    let line = root_line(&service, most, HELD, ROOT_PART);
    service.writes(&format!("carry {most}"), (&line, 20), &text, &key("triage"));
    service.repeats(&format!("carry {most}"), &line, most);
    planted(&service.records(), "triage", figure, &[3, 4]);
    service.refuses(&format!("carry {figure}"), &passes);
    service.finish();
}

#[test]
fn a_raised_cap_ends_the_root_s_alert_and_a_start_that_names_it_answers_the_next_call() {
    let service = Service::new("paths-cap-word");
    service.served("fixed", BOTH, Vec::new());
    let settled = ROOT_PART - HOLD + 1;
    planted(&service.records(), "triage", settled, &[]);
    service.session_of_the_root(CAP, "denied", 0);
    let mut root = service.scope("triage");
    let alerted = |want: &[&str]| {
        let (code, lines, err) = word_lines(&service, "status");
        assert_eq!((code, err.as_str()), (Some(0), ""));
        assert_eq!(budget_alerts(&lines), want);
    };
    alerted(&[&budget_line(&root)]);
    let cap = CAP + 1;
    let text = format!("tod spend v1: cap from {CAP} to {cap}");
    let line = root_line(&service, settled, 0, ROOT_PART + 1);
    let key = Key::Scope(root.id);
    service.writes(&format!("cap {cap}"), (&line, CAP.into()), &text, &key);
    root.budget = Budget::capped_at(Cost::from_billionths(ROOT_PART + 1));
    assert_eq!(service.scope("triage"), root, "the cap alone");
    alerted(&[]);
    service.starts(CAP, PLAIN, &differs(cap, CAP - ROOT_PART + settled));
    service.session_of_the_root(cap, "answered", 1);
    let row = service.spend("triage").expect("the root's row");
    assert_eq!(row.settled.billionths(), settled + CHARGE);
    service.finish();
}

#[test]
fn a_whole_stands_at_or_above_the_shares_with_what_the_root_spent_and_holds() {
    let service = Service::new("paths-cap-refused");
    service.served("fixed", BOTH, Vec::new());
    planted(&service.records(), "triage", 20, &[3, 4]);
    planted(&service.records(), &label(ALPHA), 30, &[5]);
    let (key, shares) = (Key::Scope(service.scope("triage").id), CAP - ROOT_PART);
    let least = shares + 27;
    for (was, cap) in [(CAP, CAP + 9), (CAP + 9, least), (least, CAP)] {
        let act = format!("cap {cap}");
        let text = format!("tod spend v1: cap from {was} to {cap}");
        let line = root_line(&service, 20, HELD, cap - shares);
        service.writes(&act, (&line, was.into()), &text, &key);
        service.repeats(&act, &line, cap);
        service.starts(cap, PLAIN, "");
    }
    let past = "the triage root's cap with what this share leaves passes the range of a cap";
    let mut earlier = service.scope("triage");
    for (part, sum) in [(CAP, "19000000000"), (u64::MAX, "out of range")] {
        earlier.budget = Budget::capped_at(Cost::from_billionths(part));
        put(&service.records(), Record::Scope(earlier.clone()));
        service.starts(CAP, PLAIN, &differs(sum, least));
        if part > CAP {
            service.refuses(&format!("cap {} {ALPHA}", SHARES[0] - 1), past);
        }
        for cap in [26, shares, least - 1] {
            let below = "the stored projects' shares with the triage root's spend and its";
            let text = format!("the cap {cap} is below {below} reserved sum, {least}");
            service.refuses(&format!("cap {cap}"), &text);
        }
        let was = u128::from(part) + u128::from(shares);
        let text = format!("tod spend v1: cap from {was} to {least}");
        let line = root_line(&service, 20, HELD, 27);
        service.writes(&format!("cap {least}"), (&line, was), &text, &key);
        service.starts(least, PLAIN, "");
    }
    service.finish();
}

#[test]
fn a_carry_above_a_part_is_written_and_no_start_serves_it_ahead_of_a_cap_word_that_makes_room() {
    let service = Service::new("paths-carry-above");
    let starts = |cap, of: &str, end: &str| service.starts(cap, &format!("{ALPHA}:{of}"), end);
    let wrote = |act: &str| assert_eq!(service.says(act).0, Some(0), "{act}");
    let sum = "holds a spend with its reserved sum of";
    starts(100, "40", "");
    wrote(&format!("carry 41 {ALPHA}"));
    let of_alpha = format!("{ABOVE} {ALPHA} {sum} 41 over a cap of 40");
    starts(100, "40", &of_alpha);
    starts(100, "40 acme/beta:5", &of_alpha);
    wrote(&format!("cap 41 {ALPHA}"));
    starts(100, "41", "");
    wrote("carry 60");
    let of_root = format!("{ABOVE} the triage root {sum} 60 over a cap of 59");
    starts(100, "41", &of_root);
    wrote("cap 101");
    starts(101, "41", "");
    service.finish();
}

/// A start ends where the settled spend of any one project with its holds stands above its share.
#[test]
fn a_hold_above_the_share_of_either_project_ends_the_start_and_one_at_it_serves() {
    let service = Service::new("paths-held-above");
    let starts = |found: &str| service.starts(100, &format!("{ALPHA}:40 {BETA}:30"), found);
    starts("");
    for (name, share) in [(ALPHA, 40), (BETA, 30)] {
        planted(&service.records(), &label(name), share - 5, &[4, 2]);
        let sum = format!("reserved sum of {} over a cap of {share}", share + 1);
        starts(&format!("{ABOVE} {name} holds a spend with its {sum}"));
        planted(&service.records(), &label(name), share - 5, &[4, 1]);
        starts("");
    }
    service.finish();
}

#[test]
fn a_spend_word_takes_the_road_of_the_stopped_root_s_words() {
    const USAGE: &str = "usage: tod spend <root> carry <billionths as decimal digits> [<owner>/<name>] | \
                         tod spend <root> cap <billionths as decimal digits> [<owner>/<name>]\n";
    let ended = |code, text: &str| (Some(code), String::new(), format!("tod spend: {text}\n"));
    let service = Service::new("paths-spend-road");
    let (layout, clock) = (service.case.layout(), service.clock.clone());
    let held = Box::new(move |_: &Door| {
        let rows = || support::versioned(&support::open_records(&layout, &clock));
        let before = rows();
        let text = "the root is not stopped: another process holds its lease";
        for act in ["carry 5", "carry 5 acme/alpha", "cap 9000000001"] {
            assert_eq!(said(layout.data(), act), ended(3, text), "{act}");
        }
        assert_eq!(rows(), before);
    });
    service.served("fixed", BOTH, vec![held]);
    let mark = service.case.layout().tod().join("restoring");
    std::fs::write(&mark, "").expect("the mark");
    let bare = service.case.root().join("bare");
    for act in ["carry 5", "cap 9000000001"] {
        let marked = service.says(act);
        assert_eq!(marked, ended(1, "the stores did not open"), "{act}");
        drop(tod::stores::create(&bare).expect("two stores alone"));
        let text = "the root is no data directory of a service";
        assert_eq!(said(&bare, act), ended(1, text), "{act}");
        std::fs::remove_dir_all(&bare).expect("the bare root is removed");
    }
    std::fs::remove_file(mark).expect("the mark is removed");
    let usage = (Some(2), String::new(), USAGE.to_owned());
    assert_eq!(service.says("cap 0"), usage);
    let full = File::options().write(true).open("/dev/full");
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("spend").arg(service.case.layout().data());
    command.args(["carry", "5"]).env_clear();
    let ran = command.stdout(full.expect("the full device")).output();
    let ran = ran.expect("the word");
    let text = String::from_utf8(ran.stderr).expect("UTF-8");
    let unprinted = (ran.status.code(), String::new(), text);
    assert_eq!(unprinted, ended(1, "standard output failed"));
    let row = service.spend("triage").expect("the carry stands");
    assert_eq!(row.settled.billionths(), 5);
    service.finish();

    let service = Service::new("paths-spend-no-triage");
    let (case, clock) = (&service.case, &service.clock);
    configured::served(case, clock, "fixed", Names::default(), Vec::new()).finish();
    for act in ["carry 5", "carry 5 acme/alpha", "cap 5"] {
        let text = "the root holds no triage root, so no spend and no cap";
        service.refuses(act, text);
    }
    service.finish();
}

#[test]
fn a_spend_word_raises_no_store_so_a_carry_below_form_level_3_is_refused_whole() {
    let service = Service::new("paths-spend-level");
    service.served("fixed", BOTH, Vec::new());
    let store = service
        .case
        .layout()
        .data()
        .join(tod::stores::RECORDS)
        .join("store.db");
    let meta = |sql: &str| {
        let store = rusqlite::Connection::open(&store).expect("the case's connection");
        store
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .expect("the meta row")
    };
    meta("UPDATE meta SET form_level = 2 WHERE id = 1 RETURNING form_level");
    let refused = "tod spend: the store refused the commit, and nothing was written\n";
    let data = service.case.layout().data().to_path_buf();
    let rows = || {
        let stores = tod::stores::open_as_found_on(&data, service.clock.host());
        support::versioned(&stores.expect("the stores").records)
    };
    let before = rows();
    let carried = service.says("carry 5");
    assert_eq!(carried, (Some(1), String::new(), refused.to_owned()));
    assert_eq!(rows(), before);
    assert_eq!(service.says(&format!("cap {}", CAP + 1)).0, Some(0));
    assert_eq!(meta("SELECT form_level FROM meta WHERE id = 1"), 2);
    assert_eq!(service.spend("triage"), None);
    assert_eq!(
        service.scope("triage").budget.cap().billionths(),
        ROOT_PART + 1
    );
    service.finish();
}

#[test]
fn a_spend_word_holds_the_root_s_lease_at_each_reading_of_the_store_s_clock() {
    let service = Service::new("paths-spend-lease");
    service.served("fixed", BOTH, Vec::new());
    let data = service.case.layout().data().to_path_buf();
    let lease = tod::stores::lock(&data).expect("a stopped root's lease");
    let mut opened = tod::serve::wire::judged(&data, lease).expect("a sound root");
    let read = Arc::new(Mutex::new(Vec::new()));
    let (own, kept, host) = (data.clone(), Arc::clone(&read), service.clock.host());
    let stores = tod::stores::open_as_found_on(
        &data,
        Arc::new(move || {
            let held = matches!(tod::stores::lock(&own), Err(tod::stores::Unlocked::Held));
            kept.lock().expect("the readings").push(held);
            host()
        }),
    );
    opened.records = Arc::new(stores.expect("the stores").records);
    read.lock().expect("the readings").clear();
    let answer = tod::serve::spend::write(opened, &tod::cli::SpendAct::Carry(5, None));
    assert!(answer.is_ok_and(|line| line.ends_with("written=yes")));
    let read = std::mem::take(&mut *read.lock().expect("the readings"));
    assert!(
        !read.is_empty() && read.iter().all(|held| *held),
        "{read:?}"
    );
    drop(tod::stores::lock(&data).expect("the lease is free behind the word"));
    service.finish();
}

fn share_line(service: &Service, figures: [u64; 2], share: u64) -> String {
    let lines = spend_lines(service, [0; 2], figures, [0; 2]);
    let line = lines.into_iter().find(|line| line.ends_with(ALPHA));
    let (landed, own) = (SHARES[0], format!("cap_billionths={share} "));
    let line = line.expect("the project's line");
    line.replace(&format!("cap_billionths={landed} "), &own)
}

fn moves_share(service: &Service, figures: [u64; 2], was: u64, share: u64) {
    let key = Key::Scope(service.scope(&label(ALPHA)).id);
    let line = share_line(service, figures, share);
    let text = format!("tod spend v1: cap from {was} to {share}");
    let act = format!("cap {share} {ALPHA}");
    service.writes(&act, (&line, was.into()), &text, &key);
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_project_at_its_share_comes_back_behind_the_cap_word_and_its_denied_task_is_done() {
    let service = Service::new("paths-share-word");
    let (former, share, beside) = (HOLD - 1, 2 * HOLD, SHARES[1]);
    let projects = |share| format!("{ALPHA}:{share}:first {BETA}:{beside}:second");
    let both = posts(&[(FIRST, bundle("one", 1)), (SECOND, bundle("two", 2))]);
    let counts = service.sessions(Some(&projects(former)), |_, own| own, vec![both]);
    assert_eq!(counts, [2, 2, 1], "the first project's call is denied");
    assert_eq!(verdicts(&service.lines()), pairs(&[("new", "two")]));
    let mut own = service.scope(&label(ALPHA));
    let task = || {
        let mut tasks = support::tasks(&service.records());
        tasks.retain(|task| task.scope == own.scope);
        let [task] = &tasks[..] else {
            panic!("one task: {tasks:?}");
        };
        (task.id, task.state, task.grants_since_step)
    };
    let denied = task();
    assert_eq!((denied.1, denied.2), (TaskState::Running, 1), "no step");
    let budgets = || {
        let (code, lines, err) = word_lines(&service, "status");
        assert_eq!((code, err.as_str()), (Some(0), ""));
        budget_alerts(&lines).join("\n")
    };
    assert_eq!(budgets(), budget_line(&own));
    moves_share(&service, [0; 2], former, share);
    assert_eq!(budgets(), "", "behind the word");
    let role = format!("none|{ALPHA}:{former} {BETA}:{beside}");
    let dir = service.case.root();
    let ran = support::spawn("projects::child", &role, dir, &support::LINE);
    let line = format!("{ALPHA} in TOD_PROJECTS differs from the stored cap, {share}\n");
    let refused = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(ran.status.code(), Some(1), "a start that names {former}");
    assert!(refused.ends_with(&line), "{refused}");
    let place = service.case.layout().tod().join("agent/work");
    let place = place.join(denied.0.to_string());
    std::fs::remove_dir_all(place).expect("with no unit, a program's files stay on the host");
    let counts = service.sessions(Some(&projects(share)), |_, own| own, vec![posts(&[])]);
    assert_eq!(counts, [1, 1, 1], "the denied task's session");
    let done = pairs(&[("new", "two"), ("new", "one")]);
    assert_eq!(verdicts(&service.lines()), done);
    assert_eq!(task(), (denied.0, TaskState::Done, 0));
    own.budget = Budget::capped_at(Cost::from_billionths(share));
    assert_eq!(service.scope(&label(ALPHA)), own, "the share alone");
    service.finish();
}

#[test]
fn a_share_is_raised_while_the_shares_with_the_root_s_spend_stand_inside_its_cap() {
    let service = Service::new("paths-share-refused");
    service.served("fixed", BOTH, Vec::new());
    let (own, share) = (label(ALPHA), SHARES[0]);
    let act = |figure: u64| format!("cap {figure} {ALPHA}");
    let over = |figure, part: u64| {
        let sum = "this raise and the triage root's spend, 27, sum to more than";
        service.refuses(&act(figure), &format!("{sum} its cap, {part}"));
    };
    service.refuses("cap 5 acme/other", "the root holds no project of that name");
    planted(&service.records(), "triage", 20, &[3, 4]);
    planted(&service.records(), &own, 10, &[1, 2]);
    planted(&service.records(), &label(BETA), 9, &[2]);
    service.repeats(&act(share), &share_line(&service, [10, 3], share), share);
    let before = service.rows();
    let held = tod::stores::lock(service.case.layout().data()).expect("the lease");
    let text = "tod spend: the root is not stopped: another process holds its lease\n";
    let refused = (Some(3), String::new(), text.to_owned());
    assert_eq!(service.says(&act(share - 1)), refused, "a held root");
    drop(held);
    assert_eq!(service.rows(), before, "a held root");
    let (most, spent) = (share + ROOT_PART - 27, share + 9);
    for (was, figure) in [(share, share - 1), (share - 1, most)] {
        over(most + 1, CAP - SHARES[1] - was);
        moves_share(&service, [10, 3], was, figure);
        let projects = PLAIN.replace(&share.to_string(), &figure.to_string());
        service.starts(CAP, &projects, "");
    }
    planted(&service.records(), &own, spent, &[]);
    for figure in [share + 5, spent - 1] {
        let below = "is below the stored spend with its reserved sum";
        let sums = format!("{spent} (settled {spent}, reserved 0)");
        service.refuses(&act(figure), &format!("the cap {figure} {below}, {sums}"));
    }
    service.finish();
}

#[test]
fn a_share_at_the_spend_with_its_reserved_sum_is_written_and_denies_the_next_call() {
    let service = Service::new("paths-share-lowered");
    service.served("fixed", BOTH, Vec::new());
    let own = label(ALPHA);
    planted(&service.records(), &own, 20, &[3, 4]);
    let (row, key) = (service.spend(&own), Key::Scope(service.scope(&own).id));
    let below =
        "the cap 26 is below the stored spend with its reserved sum, 27 (settled 20, reserved 7)";
    service.refuses(&format!("cap 26 {ALPHA}"), below);
    moves_share(&service, [20, 7], SHARES[0], 27);
    let projects = format!("{ALPHA}:27:first {BETA}:{}:second", SHARES[1]);
    let one = vec![posts(&[(FIRST, bundle("one", 1))])];
    let counts = service.sessions(Some(&projects), |_, _| denied(0), one);
    assert_eq!(counts, [1, 0, 0], "the next call is denied");
    assert_eq!(service.spend(&own), row);
    assert_eq!(alerts(&service.records(), AlertKind::Budget), [vec![key]]);
    service.finish();
}
