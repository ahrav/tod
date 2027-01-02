use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde_json::Value;
use tod::serve::agent::{Names, ruled};
use tod::serve::layout::{AGENT, Layout, SINK};
use tod::serve::run::Woke;
use tod::serve::stop::Stop;
use tod::serve::{Host, Stops};
use tod_core::ports::failure_bundles::finding;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    CancelRule, CorrelationId, Event, Scope, Serves, Task, TaskId, Timestamp, Trigger, Wait,
    WaitState,
};
use tod_core::trace::TraceLabel;

use super::support::{self, Case, Keys, LINE, START, StandIn, StoreClock, by_rule};

const SHOWN: &str = "cargo run --release --locked --bin tod-sim -- --seed {seed}";
const EMPTY: &str = r#"{"v":1,"feed":"dst","id":"empty","body":null}"#;
const NAMES: &str = "TOD_AGENT TOD_AGENT_ENV TOD_UNIT_WRAP TOD_MODEL TOD_SPEND_CAP \
    TOD_MODEL_REGIONS TOD_REGION_UNITS TOD_PRICE_IN TOD_PRICE_OUT TOD_PROJECTS TOD_TRIAGE TOD_REPLAY";

fn bundle(id: &str, seed: u64) -> String {
    let body = format!(r#"{{"build":"b;ls","seed":{seed},"invariant":"i","artifacts":[]}}"#);
    format!(r#"{{"v":1,"feed":"dst","id":"{id}","body":{body}}}"#)
}

fn keys() -> &'static Keys {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    KEYS.get_or_init(support::keys)
}

fn posts(bodies: &[String]) {
    let client = support::client(keys(), true);
    for body in bodies {
        let post = support::post("/v1/intake", body.as_bytes());
        let answer = support::exchange(support::listeners()[0].into(), &client, &post);
        assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted");
    }
}

fn host(mut phases: Vec<Vec<String>>, stops: Stops) -> Host {
    let wait = Box::new(move |_| match phases.pop() {
        Some(bodies) => {
            posts(&bodies);
            Woke::Again
        }
        None => Woke::Done,
    });
    support::host(&StoreClock::at(START), wait, stops)
}

fn entry(root: &Path, host: Host, names: Names) -> u8 {
    let (stand_in, references) = (StandIn::serving(keys()), support::references());
    let client = stand_in.program();
    tod::serve::entry(support::line(), root, host, references, client, names)
}

/// Each entry pairs an operation's id with its judgment, in the sink's order.
fn lines(layout: &Layout) -> Vec<(String, String)> {
    let sink = fs::read_to_string(layout.data().join(SINK)).expect("the sink's lines");
    let read = |line: &str| {
        let line: Value = serde_json::from_str(line).expect("a line of the sink");
        let [key, digits] = ["key", "payload"].map(|name| line[name].as_str().expect("a text"));
        let byte = |at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two digits");
        let bytes = (0..digits.len()).step_by(2).map(byte).collect();
        (key.to_owned(), String::from_utf8(bytes).expect("UTF-8"))
    };
    sink.lines().map(read).collect()
}

/// The children of this process's threads, and the minor faults of the children that it waited for.
fn children() -> String {
    let threads = fs::read_dir("/proc/self/task").expect("the threads");
    let of = |thread: std::io::Result<fs::DirEntry>| thread.expect("a thread").path();
    let live = threads.map(|thread| fs::read_to_string(of(thread).join("children")));
    let live: String = live.map(Result::unwrap_or_default).collect();
    let stat = fs::read_to_string("/proc/self/stat").expect("the process's stat");
    let fields = stat.rsplit_once(')').expect("the command's end").1;
    let waited = fields.split_ascii_whitespace().nth(8);
    format!("{live}waited {}", waited.expect("cminflt"))
}

#[test]
fn the_rule_reports_each_key_once_and_starts_nothing() {
    for replay in [Some(SHOWN), None] {
        let case = Case::new("rule-alone");
        let first = (1..=5).map(|seed| bundle(&format!("new-{seed}"), seed));
        let again = (1..=6).map(|at| bundle(&format!("again-{at}"), at % 5 + 1));
        let phases = vec![again.chain([EMPTY.to_owned()]).collect(), first.collect()];
        let seen = Arc::new(Mutex::new(Vec::new()));
        let passes = Arc::clone(&seen);
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                passes.lock().expect("the readings").push(children());
            }
        });
        let names = by_rule(None, replay);
        assert_eq!(entry(case.root(), host(phases, stops), names), 0);
        let seen = seen.lock().expect("the readings").clone();
        assert!(seen.iter().all(|one| *one == seen[0]), "{seen:?}");
        let own = std::env::current_exe().expect("the test binary");
        let listed = Command::new(own).arg("--list").output();
        assert!(listed.expect("a child").status.success());
        assert_ne!(children(), seen[0], "the control");

        let layout = case.layout();
        assert!(!layout.tod().join(AGENT).exists());
        let records = support::open_records(&layout, &StoreClock::at(START));
        support::ended(&records, 12);
        assert_eq!(support::rows(&records, RecordKind::Spend), []);
        let asks = |row: &Record| matches!(row, Record::TraceEntry(one) if one.kind == TraceLabel::Request.kind());
        let trace = support::rows(&records, RecordKind::TraceEntry);
        assert!(!trace.iter().any(asks), "a provider call");
        let named = |event: Event| (event.delivery_id.key().as_str().to_owned(), event);
        let events = support::events(&records).into_iter().map(named);
        let events: BTreeMap<_, _> = events.collect();
        let (mut reports, mut judged) = (BTreeMap::new(), BTreeSet::new());
        for (operation, line) in lines(&layout) {
            let read: Value = serde_json::from_str(&line).expect("a judgment");
            let key = read["delivery"]["key"].as_str().expect("a key");
            assert_eq!(events[key].delivery_id.source().as_str(), "triage");
            assert!(judged.insert(key.to_owned()), "two lines of {key}");
            if let Some(seed) = key.strip_prefix("new-") {
                let own = finding("b;ls", seed.parse().expect("a seed"), "i").expect("a finding");
                let payload = support::hex(events[key].payload_hash.as_bytes());
                let shown =
                    replay.map(|line| format!(r#","replay":"{}""#, line.replace("{seed}", seed)));
                let expected = format!(
                    r#"{{"verdict":"new","v":1,"delivery":{{"key":"{key}","event":"{}","payload":"{payload}"}},"finding":"{own}","observed":{{"build":"b;ls","seed":{seed},"invariant":"i"}},"reproduction":null,"suspected_cause":null,"by":"rule"{}}}"#,
                    events[key].id,
                    shown.unwrap_or_default()
                );
                assert_eq!(line, expected);
                reports.insert(own.to_string(), operation);
                continue;
            }
            assert_eq!((read.get("by"), read.get("replay")), (None, None), "{line}");
            if key == "empty" {
                assert_eq!([&read["verdict"], &read["ground"]], ["quiet", "empty"]);
            } else {
                let own = &reports[read["finding"].as_str().expect("a finding")];
                let cited = &read["repeats"]["operation"];
                assert_eq!([&read["verdict"], cited], ["repeat", own]);
            }
        }
        assert!(judged.iter().eq(events.keys()), "{judged:?}");
        assert_eq!(reports.len(), 5);
        drop(records);
        case.finish();
    }
}

#[test]
fn a_setting_that_the_rule_does_not_take_ends_the_start_with_one_line_ahead_of_any_path() {
    let keys: Vec<_> = NAMES.split(' ').collect();
    let with = |changes: &[(usize, Option<&str>)]| {
        let mut names = by_rule(None, None);
        for (at, value) in changes {
            names[*at] = value.map(Into::into);
        }
        names
    };
    let form = |at: usize| format!("{}: outside its form", keys[at]);
    let long = format!("{{seed}}{}", "x".repeat(507));
    let forms = [
        (10, "agent"),
        (10, ""),
        (4, "0"),
        (9, "acme"),
        (11, "run --seed 7"),
    ];
    let lines = [(11, "{seed}\n"), (11, "{seed} \u{e9}"), (11, &long)];
    let forms = forms.into_iter().chain(lines);
    let mut rows: Vec<_> = forms
        .map(|(at, text)| (with(&[(at, Some(text))]), form(at)))
        .collect();
    for at in (0..9).filter(|at| *at != 4) {
        let found = format!("TOD_TRIAGE: beside {}", keys[at]);
        rows.push((with(&[(at, Some(""))]), found));
    }
    let alone = with(&[(4, None), (10, None), (11, Some(SHOWN))]);
    rows.push((alone, "TOD_REPLAY: without TOD_TRIAGE".to_owned()));
    rows.push((with(&[(4, None)]), "TOD_SPEND_CAP: absent".to_owned()));
    for (names, found) in rows {
        let case = Case::new("rule-setting");
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg("serve").args(LINE).current_dir(case.root());
        command.envs(
            keys.iter()
                .zip(names)
                .filter_map(|(name, value)| Some((name, value?))),
        );
        let ran = support::ran_with(command, "tod", "");
        let line = format!("tod serve: agent: {found}\n");
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert_eq!(support::listing(case.root()), [], "{found}");
        case.finish();
    }
    assert!(ruled(&with(&[(11, Some(&long[..512]))])).is_ok());
}

const REFUSED: &str =
    "rule::a_root_that_the_rule_cannot_serve_is_refused_with_its_line_and_unchanged";

#[test]
fn a_root_that_the_rule_cannot_serve_is_refused_with_its_line_and_unchanged() {
    let started = |root: &Path, cap: &str, projects| {
        let mut names = by_rule(projects, None);
        names[4] = Some(cap.into());
        entry(root, host(Vec::new(), support::no_stops()), names)
    };
    if let Some((cap, projects)) = support::role() {
        let root = std::env::current_dir().expect("the case's root");
        let projects = projects.first().and_then(|word| word.to_str());
        std::process::exit(started(&root, &cap, projects).into());
    }
    let (case, project) = (Case::new("rule-refused"), "acme/alpha:5");
    assert_eq!(started(case.root(), "9", Some(project)), 0);
    let layout = case.layout();
    let opened = || support::open_records(&layout, &StoreClock::at(START));
    let refused = |cap, projects: &[&str], found: &str| {
        let before = support::versioned(&opened());
        let ran = support::ran_with(support::rerun(REFUSED, cap, case.root(), projects), cap, "");
        let records = layout.data().join("records");
        let line = format!("tod serve: stores: {}: {found}\n", records.display());
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        assert_eq!(ran.status.code(), Some(1));
        assert_eq!(support::versioned(&opened()), before);
    };
    refused(
        "8",
        &[project],
        "TOD_SPEND_CAP is unset or differs from the stored triage cap, 9",
    );
    refused(
        "9",
        &[],
        "TOD_PROJECTS lacks acme/alpha:5, which the root holds",
    );

    let scopes = support::rows(&opened(), RecordKind::Scope).into_iter();
    let child = |row| match row {
        Record::Scope(scope) => Some(scope).filter(|scope: &Scope| scope.parent.is_some()),
        _ => None,
    };
    let own = scopes
        .filter_map(child)
        .next()
        .expect("the project's scope");
    let (home, at) = (own.compartment, Timestamp::from_millis(START));
    let (task, job) = (
        TaskId::mint(at, 7).expect("an id"),
        CorrelationId::mint(at, 8),
    );
    let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let job = job.expect("an id");
    let mut wait = Wait::new(
        job,
        task,
        on,
        Timestamp::from_millis(START + 9),
        rule,
        own.id,
        home,
        at,
    );
    let row = Task::new(task, Serves::Goal, own.id, home, at);
    let held = Transaction::new().put(Record::Task(row), Expect::Absent);
    let held = held.put(Record::Wait(wait.clone()), Expect::Absent);
    opened().commit(held).expect("a task behind an open wait");
    refused(
        "9",
        &[project],
        &format!(
            "task {task} holds an open wait, which TOD_TRIAGE=rule does not carry: the root goes on with the agent until that wait has ended"
        ),
    );
    wait.state = WaitState::Cancelled;
    let ended = Transaction::new().put(Record::Wait(wait), Expect::Version(1));
    opened().commit(ended).expect("the wait's end");
    assert_eq!(started(case.root(), "9", Some(project)), 0);
    case.finish();
}

#[test]
fn each_of_86_bundles_posted_with_no_wait_for_a_judgment_is_reported() {
    let case = Case::new("rule-burst");
    let bodies = (0..86).map(|seed| bundle(&seed.to_string(), seed));
    let mut host = host(vec![bodies.collect()], support::no_stops());
    let reads = Arc::new(Mutex::new([None; 2]));
    let clock = Arc::clone(&reads);
    host.stops = support::stops(move |stop| {
        let [first, last] = &mut *clock.lock().expect("the readings");
        match stop {
            Stop::Appended => _ = first.get_or_insert_with(Instant::now),
            Stop::Stepped(stepped) if !stepped.idle() => *last = Some(Instant::now()),
            _ => {}
        }
    });
    assert_eq!(entry(case.root(), host, by_rule(None, Some(SHOWN))), 0);
    let [first, last] = reads
        .lock()
        .expect("the readings")
        .map(|at| at.expect("a reading"));
    println!(
        "{:?} from the first post to the last report's end",
        last - first
    );
    let judged = lines(&case.layout());
    assert!(
        judged
            .iter()
            .all(|(_, line)| line.starts_with(r#"{"verdict":"new""#))
    );
    let keys: BTreeSet<_> = judged.iter().map(|(key, _)| key).collect();
    assert_eq!((judged.len(), keys.len()), (86, 86), "one report a key");
    case.finish();
}

/// `Rule::line` writes the digits of `seed` at each `{seed}`, and the bundle's other words stay out of `replay`.
#[test]
fn a_line_takes_the_digits_of_the_seed_at_each_place_and_no_word_of_the_sender() {
    let (case, line) = (Case::new("rule-line"), "{seed} {build} {invariant} {seed}");
    let host = host(vec![vec![bundle("new", u64::MAX)]], support::no_stops());
    assert_eq!(entry(case.root(), host, by_rule(None, Some(line))), 0);
    let judged = &lines(&case.layout())[0].1;
    let shown = line.replace("{seed}", "18446744073709551615");
    assert!(judged.ends_with(&format!(r#""replay":"{shown}"}}"#)));
    case.finish();
}
