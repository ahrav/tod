use std::sync::{Arc, Mutex};

use tod::serve::layout::{Layout, SPOOL};
use tod_core::ports::failure_bundles::finding;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, SubjectId};
use tod_intake_spool::IntakeSpool;
use tod_sim::bundle::Bundle;
use tod_sim::report::FailureId;

use crate::bundles::{self, Sent};
use crate::configured::{self, Door, Phase};
use crate::support::{self, Case, START, StoreClock};

const ACCEPTED: &str = "HTTP/1.1 202 Accepted";
const REFUSED: &str = "HTTP/1.1 400 Bad Request";
const BUNDLE: &str = r#"{"build":"build-7","seed":300,"invariant":"i2","artifacts":["a/b"]}"#;
const BOUND: usize = 1_048_576;

fn envelope(feed: &str, id: &str, body: &str) -> String {
    format!(r#"{{"v":1,"feed":"{feed}","id":"{id}","body":{body}}}"#)
}

type Row = (&'static str, String, &'static str, Vec<SubjectId>);

fn accepted() -> Vec<Row> {
    let found = || vec![finding("build-7", 300, "i2").expect("a finding")];
    let twice = r#"{"v":1,"feed":"dst","id":"twice","body":null,"body":null}"#;
    let mut rows = vec![
        (
            "bundle",
            envelope("dst", "bundle", BUNDLE),
            "triage",
            found(),
        ),
        ("empty", envelope("dst", "empty", "null"), "triage", vec![]),
        ("twice", twice.to_owned(), "intake", vec![]),
        (
            "other",
            envelope("issue", "other", BUNDLE),
            "intake",
            vec![],
        ),
        (
            "bodiless",
            r#"{"v":1,"feed":"dst","id":"bodiless"}"#.into(),
            "intake",
            vec![],
        ),
    ];
    let spaced = format!(" \t{} \r\n", envelope("dst", "spaced", BUNDLE));
    rows.push(("spaced", spaced, "triage", found()));
    let typed = [
        ("text", r#""x""#),
        ("number", "7"),
        ("bool", "true"),
        ("list", "[]"),
        ("object", r#"{"build":"build-7"}"#),
    ];
    let typed = typed.map(|(id, body)| (id, envelope("dst", id, body), "intake", vec![]));
    rows.extend(typed);
    rows
}

fn refused() -> Vec<String> {
    let whole = envelope("dst", "refused", BUNDLE);
    let changed = [
        (r#""v":1"#, r#""v":2"#),
        (r#""v":1"#, r#""v":1,"v":1"#),
        (r#""feed":"dst""#, r#""feed":"""#),
        (r#""feed":"dst""#, r#""feed":"Dst""#),
        (r#""feed":"dst""#, r#""feed":"dst","feed":"dst""#),
        (r#""id":"refused""#, r#""id":"""#),
        (r#""id":"refused","#, ""),
    ];
    let mut rows = vec![String::new(), "[]".to_owned(), format!("{whole}x")];
    rows.extend(changed.map(|(from, to)| whole.replacen(from, to, 1)));
    rows
}

fn status(answer: &[u8]) -> String {
    support::parts(answer).0
}

fn appended(layout: &Layout, source: &str) -> Vec<Arrival> {
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's handle");
    let source = SourceId::new(source).expect("a source");
    let read = spool.read(&source, Position::START, 64).expect("a read");
    read.arrivals().to_vec()
}

fn arrival((_, body, _, subjects): &Row, routed: bool) -> Arrival {
    let read: serde_json::Value = serde_json::from_str(body).expect("an envelope");
    let member = |name: &str| read[name].as_str().expect("a text").to_owned();
    let key = DeliveryKey::new(&member("id")).expect("a key");
    let kind = EventKind::new(&format!("feed.{}", member("feed"))).expect("a kind");
    let subjects = if routed { subjects.clone() } else { Vec::new() };
    Arrival::new(key, kind, subjects, body.clone().into_bytes())
}

type Stored = Arc<Mutex<Vec<(&'static str, Vec<Arrival>)>>>;

fn table(layout: Layout, stored: Stored) -> Phase<'static> {
    Box::new(move |door: &Door| {
        for body in refused() {
            let answer = door.post("/v1/intake", body.as_bytes());
            assert_eq!(status(&answer), REFUSED, "{body}");
        }
        let over = door.declare("/v1/intake", BOUND + 1);
        assert!(support::refused(&over), "a body over the listener's bound");
        for (row, body, ..) in accepted() {
            let answer = door.post("/v1/intake", body.as_bytes());
            assert_eq!(status(&answer), ACCEPTED, "{row}");
        }
        let read = ["triage", "intake"].map(|source| (source, appended(&layout, source)));
        stored.lock().expect("the case's rows").extend(read);
    })
}

fn read(configured: bool) -> Vec<(&'static str, Vec<Arrival>)> {
    let case = Case::new("start-door");
    let (clock, stored) = (StoreClock::at(START), Stored::default());
    let phases = vec![table(case.layout(), Arc::clone(&stored))];
    let names = if configured {
        configured::names()
    } else {
        Default::default()
    };
    configured::served(&case, &clock, "fixed", names, phases).finish();
    case.finish();
    std::mem::take(&mut stored.lock().expect("the case's rows"))
}

#[test]
fn a_configured_door_refuses_what_the_other_refuses_and_appends_each_body_under_its_route() {
    let rows = accepted();
    let of = |source: &str| {
        let own = rows.iter().filter(|(_, _, own, _)| *own == source);
        own.map(|row| arrival(row, true)).collect::<Vec<_>>()
    };
    assert_eq!(
        read(true),
        [("triage", of("triage")), ("intake", of("intake"))]
    );
    let all = rows.iter().map(|row| arrival(row, false)).collect();
    assert_eq!(read(false), [("triage", vec![]), ("intake", all)]);
}

#[test]
fn a_bundle_of_the_simulation_stands_under_triage_with_its_sender_s_key_and_its_file_s_finding() {
    const BUILD: &str = "0123456789abcdef0123456789abcdef01234567";
    const SEED: u64 = 9_007_199_254_740_993;
    let failure = FailureId::Clause("I6.c".to_owned());
    let bundle = Bundle::new(BUILD, "sim::i6::case", SEED, &failure).expect("a bundle");
    let Sent { id, envelope } = bundles::sent(&bundle, &bundle.name);
    let (case, clock) = (Case::new("start-bundle"), StoreClock::at(START));
    let (stored, layout, body) = (Stored::default(), case.layout(), envelope.clone());
    let read = Arc::clone(&stored);
    let phase: Phase<'static> = Box::new(move |door: &Door| {
        door.accept(body.as_bytes());
        let found = ["triage", "intake"].map(|source| (source, appended(&layout, source)));
        read.lock().expect("the case's rows").extend(found);
    });
    configured::served(&case, &clock, "fixed", configured::names(), vec![phase]).finish();
    case.finish();
    let found = finding(BUILD, SEED, "sim::i6::case I6.c").expect("a finding");
    assert_eq!(format!("{found}.json"), bundle.name);
    let arrival = Arrival::new(
        DeliveryKey::new(&id).expect("a key"),
        EventKind::new("feed.dst").expect("a kind"),
        vec![found],
        envelope.into_bytes(),
    );
    let stored = stored.lock().expect("the case's rows");
    assert_eq!(*stored, [("triage", vec![arrival]), ("intake", vec![])]);
}
