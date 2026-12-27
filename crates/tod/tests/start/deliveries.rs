use std::collections::BTreeSet;
use std::process::Command;

use tod::serve::agent::Names;
use tod::serve::layout::Layout;
use tod_core::ports::record_store::RecordKind;
use tod_core::records::{Alert, Event, EventStatus, SourceId, Timestamp, WorkerId};
use tod_kernel::Kernel;

use crate::configured::{self, Door, Phase};
use crate::support::{self, Case, START, StoreClock};

const ALERT_PERIOD: u64 = 60_001;
const TRIAGE: [(&str, &str, &str); 2] = [
    (
        "dst",
        "bundle",
        r#"{"build":"b","seed":1,"invariant":"i","artifacts":[]}"#,
    ),
    ("dst", "empty", "null"),
];
const HELD: [(&str, &str, &str); 8] = [
    ("tracker", "item", r#"{"item":7}"#),
    ("review", "change", r#"{"change":9}"#),
    ("mail", "letter", r#""hello""#),
    ("issue", "issue", "null"),
    ("dst", "untyped", r#"{"build":"b"}"#),
    ("dst", "text", r#""x""#),
    ("dst", "list", "[]"),
    ("dst", "number", "7"),
];

fn posted(door: &Door, rows: &[(&str, &str, &str)]) {
    for (feed, id, body) in rows {
        let body = format!(r#"{{"v":1,"feed":"{feed}","id":"{id}","body":{body}}}"#);
        let answer = door.post("/v1/intake", body.as_bytes());
        assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted", "{id}");
    }
}

fn word(door: &Door, command: &str) -> Vec<String> {
    let body = format!(r#"{{"v":1,"command":"{command}"}}"#);
    let answer = support::document(&door.post("/v1/operator", body.as_bytes()));
    assert_eq!(answer["exit"], 0, "{answer}");
    let lines = answer["out"].as_array().expect("the lines").iter();
    lines
        .map(|line| line.as_str().expect("a line").to_owned())
        .collect()
}

fn of(events: &[Event], source: &str) -> Vec<Event> {
    let source = SourceId::new(source).expect("a source");
    let own = events
        .iter()
        .filter(|event| event.delivery_id.source() == &source);
    own.cloned().collect()
}

fn figures(health: &serde_json::Value) -> Vec<(&str, u64, u64)> {
    let sources = health["sources"].as_array().expect("the sources").iter();
    let read = |one: &serde_json::Value, name: &str| one[name].as_u64().expect("a figure");
    sources
        .map(|one| {
            let name = one["source"].as_str().expect("a name");
            (name, read(one, "accepted"), read(one, "pending"))
        })
        .collect()
}

fn old_work(layout: &Layout, clock: &StoreClock) -> Vec<(String, bool)> {
    let worker = WorkerId::mint(Timestamp::from_millis(1), 2).expect("an id");
    let kernel = Kernel::new(support::operator_ports(layout, clock), worker);
    let alerts = kernel.status().expect("the status").alerts.into_iter();
    alerts
        .filter_map(|standing| match standing.alert {
            Alert::OldWork { source, .. } => Some((source.as_str().to_owned(), standing.recorded)),
            _ => None,
        })
        .collect()
}

fn pending_alerts(lines: &[String]) -> Vec<&str> {
    let subject = |line: &'_ String| line.starts_with("alert kind=pending ");
    let own = lines.iter().filter(|line| subject(line));
    own.filter_map(|line| line.split(' ').nth(2)).collect()
}

fn run(name: &str, names: Names, mut phases: Vec<Phase<'static>>) -> Case {
    let (case, clock) = (Case::new(name), StoreClock::at(START));
    phases.insert(
        0,
        Box::new(|door| {
            posted(door, &TRIAGE);
            posted(door, &HELD);
        }),
    );
    configured::served(&case, &clock, "fixed", names, phases).finish();
    case
}

#[test]
fn of_ten_deliveries_the_two_of_triage_get_a_run_and_the_eight_others_stand_held() {
    let read = Box::new(|door: &Door| {
        let health = door.health();
        assert_eq!(figures(&health), [("triage", 2, 0), ("intake", 8, 8)]);
    });
    let case = run("start-ten", configured::names(), vec![read]);
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    let (events, tasks) = (support::events(&records), support::tasks(&records));
    let (own, held) = (of(&events, "triage"), of(&events, "intake"));
    assert_eq!((own.len(), held.len(), events.len()), (2, 8, 10));
    assert!(own.iter().all(|one| one.status == EventStatus::Handled));
    let bound = own.iter().map(|one| one.task.expect("a task"));
    let done = tasks.iter().map(|task| task.id);
    assert_eq!(bound.collect::<BTreeSet<_>>(), done.collect());
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    assert_eq!(support::rows(&records, RecordKind::TraceEntry).len(), 4);
    let compartment = configured::registered(&records, "intake").1.compartment;
    for event in &held {
        let read = (event.status, event.task, event.compartment);
        assert_eq!(read, (EventStatus::Pending, None, compartment), "{event:?}");
    }
    drop(records);
    case.finish();
}

#[test]
fn an_unconfigured_service_gives_each_of_the_ten_deliveries_a_run() {
    let read = Box::new(|door: &Door| {
        assert_eq!(figures(&door.health()), [("intake", 10, 0)]);
    });
    let case = run("start-ten-fixed", Names::default(), vec![read]);
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    support::ended(&records, 10);
    drop(records);
    case.finish();
}

#[test]
fn a_failed_append_shows_on_the_row_of_its_own_source() {
    let (case, clock) = (Case::new("start-append"), StoreClock::at(START));
    let layout = case.layout();
    let kinds = |door: &Door| {
        let health = door.health();
        [0, 1].map(|at| health["sources"][at]["append_failure_kind"].clone())
    };
    let phases: Vec<Phase<'static>> = vec![
        Box::new(move |door| {
            let ceiling = i64::try_from((START << 20) + (1 << 20)).expect("a position");
            let planted = support::spool_file(&layout).execute(
                "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
                rusqlite::params![b"triage", ceiling],
            );
            planted.expect("a source at its ceiling");
            let answer = door.post(
                "/v1/intake",
                br#"{"v":1,"feed":"dst","id":"a","body":null}"#,
            );
            assert_eq!(answer, support::UNAVAILABLE);
        }),
        Box::new(move |door| {
            assert_eq!(kinds(door), ["refused".into(), serde_json::Value::Null]);
        }),
    ];
    let names = configured::names();
    configured::served(&case, &clock, "fixed", names, phases).finish();
    case.finish();
}

#[test]
fn an_old_event_raises_an_alert_under_triage_alone_from_the_loop_and_from_the_status_word() {
    let (case, clock) = (Case::new("start-alerts"), StoreClock::at(START));
    let (stepped, read, layout) = (clock.clone(), clock.clone(), case.layout());
    let phases: Vec<Phase<'static>> = vec![
        Box::new(|door| {
            word(door, "pause");
            posted(door, &HELD);
            posted(door, &TRIAGE[1..]);
        }),
        Box::new(move |_| stepped.advance(ALERT_PERIOD)),
        Box::new(move |door| {
            assert_eq!(
                figures(&door.health()),
                [("triage", 1, 1), ("intake", 8, 8)]
            );
            let raised = [("intake".to_owned(), false), ("triage".to_owned(), true)];
            assert_eq!(old_work(&layout, &read), raised, "the loop's own raise");
            assert_eq!(pending_alerts(&word(door, "status")), ["subject=triage"]);
        }),
    ];
    let names = configured::names();
    configured::served(&case, &clock, "fixed", names, phases).finish();
    let layout = case.layout();
    let mut status = Command::new(env!("CARGO_BIN_EXE_tod"));
    status.arg("status").arg(layout.data());
    let ran = support::ran_with(status, "status", "");
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let lines: Vec<String> = String::from_utf8_lossy(&ran.stdout)
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(pending_alerts(&lines), ["subject=triage"], "{lines:?}");
    let held = lines
        .iter()
        .any(|line| line.starts_with("alert ") && line.contains("intake"));
    assert!(!held, "no alert of the held source: {lines:?}");
    let recorded = old_work(&layout, &clock);
    assert_eq!(recorded[0], ("intake".to_owned(), false), "{recorded:?}");
    case.finish();
}
