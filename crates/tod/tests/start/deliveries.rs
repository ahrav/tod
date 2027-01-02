use std::collections::BTreeSet;
use std::process::Command;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tod::serve::agent::Names;
use tod::serve::health::Status;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Faults, GateCounts, Stepped, Stepper, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::service_ports;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    Alert, Event, EventStatus, Key, Position, ScopeId, ScopeName, SourceId, Timestamp, WorkerId,
};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{Kernel, PassKind};

use crate::configured::{self, Client, Door, Phase};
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

fn post(door: &Door, (feed, id, body): (&str, &str, &str)) -> Vec<u8> {
    let body = format!(r#"{{"v":1,"feed":"{feed}","id":"{id}","body":{body}}}"#);
    door.post("/v1/intake", body.as_bytes())
}

fn posted(door: &Door, rows: &[(&str, &str, &str)]) {
    for row in rows {
        let answer = post(door, *row);
        let id = row.1;
        assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted", "{id}");
    }
}

fn members(health: &Value, name: &str) -> [Value; 2] {
    [0, 1].map(|at| health["sources"][at].get(name).expect(name).clone())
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
        let states = members(&health, "state");
        assert_eq!(states, [Value::from("quiet"), "busy".into()]);
        let ages = members(&health, "oldest_pending_age_ms");
        assert_eq!(ages, [Value::Null, 0.into()]);
        assert_eq!(members(&health, "unread"), [Value::from(0), 0.into()]);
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
fn each_row_s_unread_is_read_from_its_own_source() {
    let (case, clock) = (Case::new("start-unread"), StoreClock::at(START));
    let layout = case.layout();
    let held: Phase<'static> = Box::new(|door| posted(door, &HELD));
    let names = configured::names;
    configured::served(&case, &clock, "fixed", names(), vec![held]).finish();
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's handle");
    let triage = SourceId::new("triage").expect("a source");
    let appended = spool.append(&triage, &support::arrival("a"));
    appended.expect("a triage delivery");
    drop(spool);

    let keys = support::keys();
    let (door, client) = (Door::new(&keys), Client::new(&keys));
    let reads = Arc::new(Mutex::new(Vec::new()));
    let read = Arc::clone(&reads);
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            let mut read = read.lock().expect("the reads");
            read.push(members(&door.health(), "unread"));
        }
    });
    let settled: Phase<'static> = Box::new(|door| {
        let read = members(&door.health(), "unread");
        assert_eq!(read, [Value::from(0), 0.into()], "behind the take-in");
    });
    let phases: Vec<Phase<'static>> = vec![Box::new(|_| {}), settled];
    let mut host = support::host(&clock, configured::wait(&keys, phases), stops);
    host.on_launch = configured::child("fixed");
    let status = configured::entry(case.root(), host, &client.program(), names());
    assert_eq!(status, 0);
    let reads = reads.lock().expect("the reads").clone();
    assert_eq!(reads, [[Value::from(1), 0.into()]], "ahead of the take-in");
    client.finish();
    case.finish();
}

#[test]
fn each_row_s_bound_and_old_work_are_read_from_its_own_cursor() {
    let (case, clock) = (Case::new("start-bound"), StoreClock::at(START));
    let (stepped, stored, layout) = (clock.clone(), clock.clone(), case.layout());
    let phases: Vec<Phase<'static>> = vec![
        Box::new(|door| {
            word(door, "pause");
            posted(door, &HELD[..1]);
            posted(door, &TRIAGE[1..]);
        }),
        Box::new(move |_| stepped.advance(ALERT_PERIOD)),
        Box::new(move |door| {
            let health = door.health();
            let ages = members(&health, "oldest_pending_age_ms");
            assert_eq!(ages, [ALERT_PERIOD, ALERT_PERIOD].map(Value::from));
            assert_eq!(members(&health, "old_work"), [true, true].map(Value::from));
            let records = support::open_records(&layout, &stored);
            let (mut cursor, _) = configured::registered(&records, "triage");
            let row = records.get(&Key::SourceCursor(cursor.source.clone()));
            let version = row.expect("a read").expect("the cursor").version();
            cursor.pending_after_ms = ALERT_PERIOD;
            let raised = Record::SourceCursor(cursor);
            let raised = Transaction::new().put(raised, Expect::Version(version));
            records.commit(raised).expect("the raised bound");
        }),
        Box::new(|door| {
            let health = door.health();
            let bounds = members(&health, "pending_after_ms");
            assert_eq!(bounds, [ALERT_PERIOD, ALERT_PERIOD - 1].map(Value::from));
            assert_eq!(members(&health, "old_work"), [false, true].map(Value::from));
        }),
    ];
    let names = configured::names();
    configured::served(&case, &clock, "fixed", names, phases).finish();
    case.finish();
}

#[test]
fn each_row_s_old_work_is_judged_by_the_age_of_its_own_oldest_pending_event() {
    let (case, clock) = (Case::new("start-ages"), StoreClock::at(START));
    let (later, stepped) = (clock.clone(), clock.clone());
    let phases: Vec<Phase<'static>> = vec![
        Box::new(|door| {
            word(door, "pause");
            posted(door, &HELD[..1]);
        }),
        Box::new(move |door| {
            later.advance(1);
            posted(door, &TRIAGE[1..]);
        }),
        Box::new(move |_| stepped.advance(ALERT_PERIOD - 1)),
        Box::new(|door| {
            let health = door.health();
            let ages = members(&health, "oldest_pending_age_ms");
            assert_eq!(ages, [ALERT_PERIOD - 1, ALERT_PERIOD].map(Value::from));
            let bounds = members(&health, "pending_after_ms");
            assert_eq!(bounds, [ALERT_PERIOD - 1; 2].map(Value::from));
            assert_eq!(members(&health, "old_work"), [false, true].map(Value::from));
        }),
    ];
    let names = configured::names();
    configured::served(&case, &clock, "fixed", names, phases).finish();
    case.finish();
}

#[test]
fn each_row_s_state_reads_the_store_s_pause_and_the_pause_of_its_own_scope() {
    let (case, clock) = (Case::new("start-paused"), StoreClock::at(START));
    let pause = |layout: &Layout, clock: &StoreClock, source: &str, at: Option<Timestamp>| {
        let records = support::open_records(layout, clock);
        let (_, mut scope) = configured::registered(&records, source);
        let row = records.get(&Key::Scope(scope.id));
        let version = row.expect("a read").expect("the scope").version();
        scope.paused_at = at;
        let paused = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
        records.commit(paused).expect("the scope's change");
    };
    let states = |door: &Door, store: bool| {
        let health = door.health();
        assert_eq!(health["paused"], store, "the store's own pause");
        members(&health, "state")
    };
    let own = || (case.layout(), clock.clone());
    let (first, second, third) = (own(), own(), own());
    let at = Some(Timestamp::from_millis(START));
    let phases: Vec<Phase<'static>> = vec![
        Box::new(move |_| pause(&first.0, &first.1, "triage", at)),
        Box::new(move |door| {
            let read = states(door, false);
            assert_eq!(read, [Value::from("paused"), "quiet".into()]);
            pause(&second.0, &second.1, "triage", None);
            pause(&second.0, &second.1, "intake", at);
        }),
        Box::new(move |door| {
            let read = states(door, false);
            assert_eq!(read, [Value::from("quiet"), "paused".into()]);
            pause(&third.0, &third.1, "intake", None);
            word(door, "pause");
        }),
        Box::new(move |door| {
            let read = states(door, true);
            assert_eq!(read, [Value::from("paused"), "paused".into()]);
        }),
    ];
    let names = configured::names();
    configured::served(&case, &clock, "fixed", names, phases).finish();
    case.finish();
}

#[test]
fn the_figures_of_a_configured_stepper_are_those_of_the_row_that_the_document_names() {
    configured::close_inherited();
    let case = Case::new("start-figures");
    let wired = configured::wired(&case, configured::names(), configured::child("fixed"));
    let wired = wired.expect("the configured root wires");
    let append = |source: &str, id: &str| {
        let source = SourceId::new(source).expect("a source");
        let appended = wired.producer.append(&source, &support::arrival(id));
        appended.expect("a delivery");
    };
    append("triage", "a");
    append("intake", "b");
    append("intake", "c");
    let (clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
    let ports = service_ports(&wired.opened, &wired.fixed, clock, entropy);
    let made = wired.agent.as_ref().expect("the site's three values");
    let (runner, policy) = (made.runner.clone(), made.policy.clone());
    let stepper = Stepper::under(ports, runner, Some(policy)).expect("a stepper");
    let figures = stepper.figures(&wired.opened.spool, GateCounts::default());
    let document = wired.health.document(&figures);
    let document: Value = serde_json::from_slice(document.bytes()).expect("a document");
    let row = &document["sources"][0];
    assert_eq!(
        (&row["source"], &row["accepted"]),
        (&"intake".into(), &2.into())
    );
    drop(stepper);
    drop(wired);
    case.finish();
}

#[test]
fn a_failed_append_shows_on_the_row_of_its_own_source() {
    let refused = |own: usize| {
        let mut kinds = [Value::Null, Value::Null];
        kinds[own] = "refused".into();
        kinds
    };
    for (own, source, failing, other) in [
        (0, "triage", ("dst", "a", "null"), ("mail", "b", "null")),
        (1, "intake", ("mail", "a", "null"), ("dst", "b", "null")),
    ] {
        let (case, clock) = (Case::new("start-append"), StoreClock::at(START));
        let (layout, stepped) = (case.layout(), clock.clone());
        let phases: Vec<Phase<'static>> = vec![
            Box::new(move |door| {
                let ceiling = i64::try_from((START << 20) + (1 << 20)).expect("a position");
                let planted = support::spool_file(&layout).execute(
                    "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
                    rusqlite::params![source.as_bytes(), ceiling],
                );
                planted.expect("a source at its ceiling");
                assert_eq!(post(door, failing), support::UNAVAILABLE);
            }),
            Box::new(move |door| {
                let health = door.health();
                let kinds = members(&health, "append_failure_kind");
                assert_eq!(kinds, refused(own), "{source}");
                let word = [&health["status"], &health["reason"]];
                assert_eq!(word, ["degraded", "source_refuses_posts"], "{source}");
                posted(door, &[other]);
                stepped.advance(7);
            }),
            Box::new(move |door| {
                let health = door.health();
                let kinds = members(&health, "append_failure_kind");
                assert_eq!(kinds, refused(own), "behind the other's success");
                let word = [&health["status"], &health["reason"]];
                assert_eq!(word, ["degraded", "source_refuses_posts"], "{source}");
                let mut ages = [Value::Null, Value::Null];
                ages[own] = 7.into();
                assert_eq!(members(&health, "append_failure_age_ms"), ages);
            }),
        ];
        let names = configured::names();
        configured::served(&case, &clock, "fixed", names, phases).finish();
        case.finish();
    }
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

/// Finding 309: a source at the end of its range fails the append, and the next pass shows it in `status` and `reason`.
#[test]
fn a_failed_append_of_the_held_source_shows_on_the_row_of_intake() {
    let (case, clock) = (Case::new("start-append-held"), StoreClock::at(START));
    let (layout, (sent, ahead)) = (case.layout(), std::sync::mpsc::channel());
    let told = |health: &Value| {
        assert_eq!(health["sources"].as_array().map(Vec::len), Some(2));
        let word = ["status", "reason"].map(|name| health.get(name).expect(name).clone());
        let kinds = members(health, "append_failure_kind");
        serde_json::json!([word, members(health, "source"), kinds])
    };
    let phases: Vec<Phase<'static>> = vec![
        Box::new(move |door| {
            let ceiling = i64::try_from((START << 20) + (1 << 20)).expect("a position");
            let planted = support::spool_file(&layout).execute(
                "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
                rusqlite::params![b"intake", ceiling - 1],
            );
            planted.expect("a source with one position left");
            posted(door, &[("mail", "last", "null")]);
        }),
        Box::new(move |door| {
            sent.send(door.health()).expect("the document ahead");
            let answer = door.post(
                "/v1/intake",
                br#"{"v":1,"feed":"mail","id":"a","body":null}"#,
            );
            assert_eq!(answer, support::UNAVAILABLE);
        }),
        Box::new(move |door| {
            let health = door.health();
            let ahead = ahead.recv().expect("a document");
            let (named, word) = (["triage", "intake"], ["degraded", "source_refuses_posts"]);
            let healthy = serde_json::json!([["healthy", null], named, [null, null]]);
            assert_eq!(told(&ahead), healthy);
            assert_eq!(health["passes"], ahead["passes"].as_u64().unwrap() + 1);
            let refuses = serde_json::json!([word, named, [null, "refused"]]);
            assert_eq!(told(&health), refuses);
        }),
    ];
    let names = configured::names();
    configured::served(&case, &clock, "fixed", names, phases).finish();
    case.finish();
}

pub type Sent = (&'static str, &'static str);

pub fn sent(spool: &IntakeSpool, rows: &[Sent]) {
    for (source, id) in rows {
        let source = SourceId::new(source).expect("a source");
        let appended = spool.append(&source, &support::arrival(id));
        appended.expect("a delivery");
    }
}

/// `notes_at_waits` appends `ahead` before the loop starts, `then` after sampling the first wait's note count, and
/// `late` after the first `PassKind::Claimed` pass.
fn notes_at_waits(
    name: &str,
    ahead: &[Sent],
    then: &'static [Sent],
    late: &'static [Sent],
) -> [u64; 3] {
    notes_with(name, &[], ahead, then, late)
}

pub fn gained(records: &dyn RecordStore, project: &str, draw: u128) {
    let (mut cursor, mut scope) = configured::registered(records, "triage");
    let id = ScopeId::mint(Timestamp::from_millis(START), draw).expect("an id");
    (scope.parent, scope.id, scope.scope) = (Some(scope.id), id, id);
    scope.name = ScopeName::new(project).expect("a scope's name");
    let alias = tod_core::records::Alias::new(["acme/alpha", "acme/beta"][draw as usize - 1]);
    let aliases = tod_core::records::AliasSet::new([alias.expect("an alias")]);
    scope.aliases = aliases.expect("one alias");
    cursor.source = SourceId::new(project).expect("a source");
    (cursor.scope, cursor.position) = (id, Position::START);
    let rows = Transaction::new()
        .put(Record::Scope(scope), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    records.commit(rows).expect("the project's rows");
}

fn notes_with(
    name: &str,
    projects: &[&str],
    ahead: &[Sent],
    then: &'static [Sent],
    late: &'static [Sent],
) -> [u64; 3] {
    configured::close_inherited();
    let case = Case::new(name);
    let wired = configured::wired(&case, configured::names(), configured::child("fixed"));
    let mut wired = wired.expect("the configured root wires");
    for (draw, project) in (1..).zip(projects) {
        gained(&*wired.opened.records, project, draw);
    }
    sent(&wired.producer, ahead);
    let settled = wired.health.write(Status::Healthy);
    settled.expect("the settled line");
    let (clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
    let ports = service_ports(&wired.opened, &wired.fixed, clock, entropy);
    let made = wired.agent.as_ref().expect("the site's three values");
    let runner = wired.fixed.runner.clone();
    let policy = Some((made.policy.clone(), None));
    let listed = projects
        .iter()
        .map(|one| SourceId::new(one).expect("a source"));
    let stepper = Stepper::for_projects(ports, runner, policy, Some(listed.collect()));
    let stepper = stepper.expect("a stepper");
    let faults = Faults::of(&wired.opened, &wired.producer);
    let board = support::board(&stepper, &wired.health, &wired.opened.spool);
    let read = Arc::new(Mutex::new(Vec::new()));
    let (notes, blobs) = (Arc::clone(&read), wired.opened.blobs.clone());
    let spool = wired.producer.clone();
    let wait = Box::new(move |_| {
        let mut notes = notes.lock().expect("the notes");
        notes.push(blobs.notes());
        if notes.len() == 1 {
            sent(&spool, then);
        }
        if notes.len() < 3 {
            Woke::Again
        } else {
            Woke::Done
        }
    });
    let spool = wired.producer.clone();
    let unsent = Arc::new(Mutex::new(late));
    let late = Arc::clone(&unsent);
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(Stepped::Passed(pass)) = stop
            && pass.did == PassKind::Claimed
        {
            sent(&spool, std::mem::take(&mut *late.lock().expect("the rows")));
        }
    });
    let (wait, stops) = support::guarded(wait, stops);
    let status = support::looped(stepper, &faults, wait, &stops, &mut wired.health, &board);
    assert_eq!(status, 0, "{name}");
    let unsent = *unsent.lock().expect("the rows");
    assert!(unsent.is_empty(), "{name}: never sent: {unsent:?}");
    for source in ["triage", "intake"].iter().chain(projects) {
        let (cursor, _) = configured::registered(&*wired.opened.records, source);
        let last = wired.opened.spool.last(&cursor.source);
        let last = last.expect("the spool's last position");
        assert_eq!(cursor.position, last, "{name}: {source} is taken in");
    }
    let read = read.lock().expect("the notes").clone();
    drop((stops, board, faults, wired));
    case.finish();
    read.try_into().expect("three waits")
}

#[test]
fn a_configured_service_makes_one_note_of_an_arrival_under_each_of_its_sources() {
    type Row = (
        &'static str,
        &'static [Sent],
        &'static [Sent],
        &'static [Sent],
        u64,
    );
    const FULL_PAGE: [Sent; 64] = [("intake", "a"); 64];
    let rows: [Row; 7] = [
        ("start-note-held", &[], &[("intake", "a")], &[], 1),
        ("start-note-triage", &[], &[("triage", "a")], &[], 1),
        (
            "start-note-repeat",
            &[("intake", "a")],
            &[("intake", "a")],
            &[],
            1,
        ),
        ("start-note-full-page", &[], &FULL_PAGE, &[], 1),
        (
            "start-note-claiming-step",
            &[],
            &[("triage", "a"), ("intake", "b")],
            &[],
            2,
        ),
        (
            "start-note-one-idle-step",
            &[("triage", "a")],
            &[("triage", "a"), ("intake", "b")],
            &[],
            1,
        ),
        (
            "start-note-one-pass",
            &[],
            &[("triage", "a")],
            &[("intake", "b")],
            2,
        ),
    ];
    for (name, ahead, then, late, notes) in rows {
        let [settled, taken, rested] = notes_at_waits(name, ahead, then, late);
        assert_eq!(
            (taken - settled, rested - settled),
            (notes, notes),
            "{name}: the notes by the next wait and none behind it"
        );
    }
}

#[test]
fn a_reading_that_finds_one_or_both_sources_of_the_worker_moved_makes_one_note() {
    const PROJECT: &str = "p-e34aecf15fe84f1e11c304b7";
    const OWN: [Sent; 1] = [(PROJECT, "a")];
    const BOTH: [Sent; 2] = [("triage", "a"), (PROJECT, "a")];
    let rows: [(&str, &[Sent], &'static [Sent]); 3] = [
        ("start-note-project", &[], &OWN),
        ("start-note-both-claiming-step", &[], &BOTH),
        ("start-note-both-idle-step", &BOTH, &BOTH),
    ];
    for (name, ahead, then) in rows {
        let [settled, taken, rested] = notes_with(name, &[PROJECT], ahead, then, &[]);
        assert_eq!(
            (taken - settled, rested - settled),
            (1, 1),
            "{name}: one note by the next wait and none behind it"
        );
    }
}

use std::sync::atomic::{AtomicUsize, Ordering};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CompartmentId, ContentHash};

struct Refusing(Arc<AtomicUsize>);

impl tod_core::ports::blob_store::BlobStore for Refusing {
    fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let refusal = "the case refuses each put";
        Err(PortError::new(PortErrorKind::Unavailable, refusal))
    }

    fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        Ok(None)
    }
}

#[test]
fn a_held_take_in_that_fails_at_its_first_put_makes_no_note() {
    configured::close_inherited();
    let case = Case::new("start-note-failed-take-in");
    let wired = configured::wired(&case, configured::names(), configured::child("fixed"));
    let mut wired = wired.expect("the configured root wires");
    sent(&wired.producer, &[("intake", "a")]);
    let settled = wired.health.write(Status::Healthy);
    settled.expect("the settled line");
    let (clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
    let mut ports = service_ports(&wired.opened, &wired.fixed, clock, entropy);
    let refused = Arc::new(AtomicUsize::new(0));
    ports.blob_store = Arc::new(Refusing(Arc::clone(&refused)));
    let made = wired.agent.as_ref().expect("the site's three values");
    let runner = wired.fixed.runner.clone();
    let stepper = Stepper::under(ports, runner, Some(made.policy.clone())).expect("a stepper");
    let faults = Faults::of(&wired.opened, &wired.producer);
    let board = support::board(&stepper, &wired.health, &wired.opened.spool);
    let read = Arc::new(Mutex::new(Vec::new()));
    let (notes, blobs) = (Arc::clone(&read), wired.opened.blobs.clone());
    let wait = Box::new(move |_| {
        let mut notes = notes.lock().expect("the notes");
        notes.push((blobs.notes(), refused.load(Ordering::SeqCst)));
        if notes.len() < 3 {
            Woke::Again
        } else {
            Woke::Done
        }
    });
    let (wait, stops) = support::guarded(wait, support::no_stops());
    let status = support::looped(stepper, &faults, wait, &stops, &mut wired.health, &board);
    assert_eq!(status, 0);
    let events = support::events(&*wired.opened.records);
    assert!(events.is_empty(), "the take-in stored nothing: {events:?}");
    let read = read.lock().expect("the notes").clone();
    let [(settled, first), (taken, second), (rested, third)] = read[..] else {
        panic!("three waits: {read:?}");
    };
    assert!(
        0 < first && first < second && second < third,
        "each step's take-in fails at its put: {read:?}"
    );
    assert_eq!(
        (taken - settled, rested - settled),
        (0, 0),
        "no note behind a failed take-in: {read:?}"
    );
    drop((stops, board, faults, wired));
    case.finish();
}
