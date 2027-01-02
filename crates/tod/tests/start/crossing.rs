use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tod::link::stream::events;
use tod_core::ports::blob_store::BoundedBlob;
use tod_core::ports::record_store::{Record, RecordKind, Versioned};
use tod_core::records::{EventStatus, Key, PayloadRef, TaskState};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_sim::bundle::Bundle;
use tod_sim::report::FailureId;

use crate::agent::{self, Act};
use crate::bundles;
use crate::configured::{self, ANSWER, Client, Door, PRICE_IN, PRICE_OUT, Phase};
use crate::peer_loop::{NO_FIFO, VARIABLE};
use crate::support::{self, Case, START, StoreClock};

const BUNDLE: &str = r#"{"v":1,"feed":"dst","id":"d-1","body":{"build":"b","seed":7,"invariant":"i","artifacts":[]}}"#;
const HELD: &str = r#"{"v":1,"feed":"tracker","id":"t-1","body":{"item":7}}"#;
const ASKED: &str = r#"{"model":"other","max_tokens":9000,"stream":true,"messages":[{"role":"user","content":"one"}]}"#;
const CALLS: u64 = 2;
const TWO_CALLS: &str = r#"{"content":[{"type":"thinking","thinking":"so","signature":"x+/=="},{"type":"text","text":"both 😀"},{"type":"tool_use","id":"t-1","name":"read","input":{"path":"a \"b\"\\\n"}},{"type":"tool_use","id":"t-2","name":"read","input":{"path":"c"}}],"stop_reason":"tool_use","stop_sequence":"s","usage":{"input_tokens":11,"output_tokens":13}}"#;
const CUT: &str = r#" {"type":"message","content":[{"type":"tool_use","id":"t-0","name":"list","input":{"path":"a"}},{"type":"tool_use","id":"t-1","name":"read","input":{}}],"stop_reason":"max_tokens","usage":{"input_tokens":11,"output_tokens":13}} "#;
const WITHHELD: &str = r#"{"type":"error","error":{"type":"api_error","message":"The answer is withheld: it ended at its output limit, and its last block is a tool call."}}"#;
const STREAM: &str = r#"{"type":"message_start","message":{"content":[],"stop_reason":null,"usage":{"input_tokens":2,"output_tokens":1}}}
{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}
{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ok"}}
{"type":"content_block_stop","index":0}
{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}
{"type":"message_stop"}"#;

fn program(root: &Path) -> String {
    let post = Act::Post {
        body: ASKED.to_owned(),
        answer: events(ANSWER.as_bytes()).expect("the answer's stream"),
    };
    let acts = vec![post; usize::try_from(CALLS).expect("a count")];
    scripted(root, acts)
}

fn scripted(root: &Path, mut acts: Vec<Act>) -> String {
    let report = r#"{"act":"new","cause":"a guess"}"#.to_owned();
    acts.extend([Act::Result(report), Act::End("end_turn".to_owned())]);
    let mut words = agent::words(crate::PART, Path::new(NO_FIFO), &acts);
    let port = words.pop().expect("the port's word");
    let quoted = words.iter().map(|word| {
        let word = word.to_str().expect("a UTF-8 word");
        format!("'{}' ", word.replace('\'', r"'\''"))
    });
    let script = format!("exec {}\"$1\"\n", quoted.collect::<String>());
    let file = root.join("program");
    fs::write(&file, script).expect("the program's script");
    let port = port.to_str().expect("a UTF-8 word");
    format!("/bin/sh {} {port}", file.display())
}

fn covered(door: &Door, store: &StoreClock) -> Value {
    const REST: Duration = Duration::from_secs(10);
    const SHARE: u32 = 20;
    let asked = Instant::now();
    let first = door.reports();
    let answered = Instant::now();
    let lines = first["reports"].as_array().expect("a list").iter();
    let facts = lines.map(|line| {
        let key = &line["key"];
        json!({ "key": key, "at_ms": START, "cost_billionths": null })
    });
    let facts: Value = facts.collect();
    assert_eq!(first["facts"], facts, "a scan at the lines' own time");
    store.advance(1);
    let due = answered + REST.max((answered - asked) * SHARE);
    loop {
        let sent = Instant::now();
        let later = door.reports();
        if later != first {
            assert_eq!(later["reports"], first["reports"], "the same lines");
            return later;
        }
        assert!(
            sent < due,
            "no scan 10 s and twenty times its length behind the first: {later}"
        );
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_posted_bundle_crosses_every_process_to_one_report_line_with_its_time_and_its_cost() {
    let (case, clock) = (Case::new("start-crossing"), StoreClock::at(START));
    let (keys, read) = (support::keys(), Arc::new(Mutex::new(None)));
    let (client, reports) = (Client::new(&keys), Arc::clone(&read));
    let store = clock.clone();
    let phases: Vec<Phase<'static>> = vec![
        Box::new(|door: &Door| {
            for body in [HELD, BUNDLE] {
                door.accept(body.as_bytes());
            }
        }),
        Box::new(move |door: &Door| {
            *reports.lock().expect("the answer") = Some(covered(door, &store));
        }),
    ];
    let wait = configured::wait(&keys, phases);
    let mut host = support::host(&clock, wait, support::no_stops());
    host.on_launch = Arc::new(|launch| launch.env(VARIABLE, "1"));
    let mut names = configured::names();
    names[0] = Some(program(case.root()).into());
    names[1] = Some(agent::pairs().join(" ").into());
    names[6] = Some("100000".into());
    let status = configured::entry(case.root(), host, &client.program(), names);
    assert_eq!(status, 0);
    let records = support::open_records(&case.layout(), &clock);
    let tasks = support::tasks(&records);
    let [task] = &tasks[..] else {
        panic!("one task: {tasks:?}");
    };
    assert_eq!(task.state, TaskState::Done);
    let mut events = support::events(&records);
    events.retain(|event| event.delivery_id.source().as_str() == "intake");
    let held: Vec<_> = events.iter().map(|one| (one.status, one.task)).collect();
    assert_eq!(held, [(EventStatus::Pending, None)]);
    let read = read.lock().expect("the answer").take();
    let read = read.expect("the reports are read behind the run");
    let [reports, facts] = ["reports", "facts"].map(|name| read[name].as_array().expect("a list"));
    assert_eq!((reports.len(), facts.len()), (1, 1), "{read}");
    assert_eq!(reports[0]["key"], facts[0]["key"]);
    assert_eq!(facts[0]["at_ms"], START);
    let cost = CALLS * (2 * PRICE_IN + 5 * PRICE_OUT);
    assert_eq!(facts[0]["cost_billionths"], cost);
    drop(records);
    client.finish();
    case.finish();
}

fn payload(line: &serde_json::Value) -> serde_json::Value {
    let digits = line["payload"].as_str().expect("the payload's digits");
    let digit = |at| u8::from_str_radix(&digits[at..at + 2], 16).expect("two digits");
    let bytes: Vec<u8> = (0..digits.len()).step_by(2).map(digit).collect();
    serde_json::from_slice(&bytes).expect("a judgment")
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn two_failures_of_two_cases_get_a_report_each_and_a_failure_sent_again_gets_none() {
    let cases = ["sim::i6::one", "sim::i6::other"];
    let files = cases.map(|case| Bundle::new("b", case, 7, &FailureId::NotLive));
    let files = files.map(|file| file.expect("a bundle"));
    let [first, second] = &files;
    let sent = [
        bundles::envelope(first, &first.name),
        bundles::envelope(second, &second.name),
        bundles::envelope(first, &first.name),
        bundles::envelope(first, "a second source"),
    ];
    let expected: BTreeSet<_> = sent
        .iter()
        .zip([first, second, first, first])
        .map(|((id, _), file)| (id.clone(), file.name.clone()))
        .collect();
    let read = Arc::new(Mutex::new(None));
    let reports = Arc::clone(&read);
    let posts = sent.into_iter().map(|(_, envelope)| -> Phase<'static> {
        Box::new(move |door: &Door| door.accept(envelope.as_bytes()))
    });
    let mut phases: Vec<_> = posts.collect();
    let (case, clock) = (Case::new("start-two-failures"), StoreClock::at(START));
    let store = clock.clone();
    phases.push(Box::new(move |door: &Door| {
        *reports.lock().expect("the answer") = Some(covered(door, &store));
    }));

    let keys = support::keys();
    let client = Client::new(&keys);
    let wait = configured::wait(&keys, phases);
    let mut host = support::host(&clock, wait, support::no_stops());
    host.on_launch = Arc::new(|launch| launch.env(VARIABLE, "1"));
    let mut names = configured::names();
    names[0] = Some(program(case.root()).into());
    names[1] = Some(agent::pairs().join(" ").into());
    names[6] = Some("100000".into());
    let status = configured::entry(case.root(), host, &client.program(), names);
    assert_eq!(status, 0);

    let records = support::open_records(&case.layout(), &clock);
    let events = support::events(&records);
    assert_eq!(events.len(), 3, "{events:?}");
    let mut stored = BTreeSet::new();
    for event in &events {
        assert_eq!(event.delivery_id.source().as_str(), "triage");
        let [subject] = event.subjects.as_slice() else {
            panic!("one subject: {event:?}")
        };
        stored.insert((
            event.delivery_id.key().as_str().to_owned(),
            format!("{subject}.json"),
        ));
    }
    assert_eq!(stored, expected);

    let read = read.lock().expect("the answer").take();
    let read = read.expect("the reports are read behind the run");
    let lines = read["reports"].as_array().expect("a list");
    let judged: Vec<_> = lines.iter().map(payload).collect();
    let [one, other, again] = &judged[..] else {
        panic!("three lines: {read}");
    };
    for (judged, (case, file)) in [one, other].into_iter().zip(cases.iter().zip(&files)) {
        assert_eq!(judged["verdict"], "new");
        assert_eq!(judged["observed"]["invariant"], format!("{case} not-live"));
        let finding = judged["finding"].as_str().expect("a finding");
        assert_eq!(format!("{finding}.json"), file.name);
    }
    assert_eq!(again["verdict"], "repeat");
    assert_eq!(again["repeats"]["finding"], one["finding"]);
    assert_eq!(again["repeats"]["operation"], lines[0]["key"]);
    assert_eq!(
        read["facts"][2]["key"].as_str().expect("a fact key"),
        lines[2]["key"]
    );
    assert_eq!(read["facts"][2]["cost_billionths"], 0);
    drop(records);
    client.finish();
    case.finish();
}

/// One session of one posted bundle whose first call reads `first` and whose later calls read `ANSWER`.
fn ran(name: &str, first: &str, acts: Vec<Act>) -> (Case, StoreClock, Client) {
    let (case, clock, keys) = (Case::new(name), StoreClock::at(START), support::keys());
    let client = Client::new(&keys);
    fs::write(client.program().with_file_name("first"), first).expect("the first answer");
    let post: Phase<'static> = Box::new(|door: &Door| door.accept(BUNDLE.as_bytes()));
    let wait = configured::wait(&keys, vec![post]);
    let mut host = support::host(&clock, wait, support::no_stops());
    host.on_launch = Arc::new(|launch| launch.env(VARIABLE, "1"));
    let mut names = configured::names();
    names[0] = Some(scripted(case.root(), acts).into());
    names[1] = Some(agent::pairs().join(" ").into());
    names[6] = Some("100000".into());
    let status = configured::entry(case.root(), host, &client.program(), names);
    assert_eq!(status, 0);
    (case, clock, client)
}

fn bodies(client: &Client) -> Vec<Value> {
    let bodies = client.read("bodies");
    let bodies = serde_json::Deserializer::from_str(&bodies).into_iter();
    bodies.map(|body| body.expect("a body")).collect()
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn two_calls_of_one_tool_come_back_each_under_its_own_id_in_either_order() {
    let answer: Value = serde_json::from_str(TWO_CALLS).expect("the answer is JSON");
    let result = |id, path| json!({"type": "tool_result", "tool_use_id": id, "content": path});
    let (one, two) = (result("t-1", "a \"b\"\\\n"), result("t-2", "c"));
    for (reversed, results) in [(false, [&one, &two]), (true, [&two, &one])] {
        let turn = Act::Turn(ASKED.to_owned(), TWO_CALLS.to_owned(), reversed);
        let (case, _, client) = ran("start-two-calls", TWO_CALLS, vec![turn]);
        let bodies = bodies(&client);
        assert_eq!(bodies.len(), 2, "{bodies:?}");
        let asked = json!({"role": "assistant", "content": answer["content"]});
        let turns = json!([asked, {"role": "user", "content": results}]);
        assert_eq!(bodies[1]["messages"], turns);
        client.finish();
        case.finish();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_withheld_answer_and_a_second_call_are_each_stored_whole_and_charged_once() {
    let refused = agent::framed("422 Unprocessable Entity", "application/json", WITHHELD);
    let made = agent::framed("200 OK", "text/event-stream", &agent::pinned(STREAM));
    let acts = vec![
        Act::Wire(ASKED.to_owned(), refused),
        Act::Wire(ASKED.replace("one", "two"), made),
    ];
    let (case, clock, client) = ran("start-withheld", CUT, acts);
    assert_eq!(client.read("calls").lines().count(), 2);
    let said = |said| json!([{"role": "user", "content": said}]);
    let bodies = bodies(&client);
    let asked: Vec<_> = bodies.iter().map(|body| &body["messages"]).collect();
    assert_eq!(asked, [&said("one"), &said("two")]);
    let ports = support::operator_ports(&case.layout(), &clock);
    let (records, blobs) = (&*ports.record_store, &ports.blob_store);
    let (mut begun, mut outputs) = (Vec::new(), Vec::new());
    for row in support::rows(records, RecordKind::TraceEntry) {
        let Record::TraceEntry(entry) = row else {
            panic!("a trace entry: {row:?}");
        };
        if entry.kind == TraceLabel::Checkpoint.kind() {
            begun.push(entry.run);
        } else if entry.kind == TraceLabel::Output.kind() {
            let PayloadRef::Stored(hash) = entry.payload_ref else {
                panic!("an output that is not stored: {entry:?}");
            };
            let output = blobs.get_within(entry.compartment, &hash, CUT.len() as u64);
            let (place, cost) = ((entry.run, entry.id), entry.cost.billionths());
            outputs.push((place, cost, output.expect("a read")));
        }
    }
    let [run] = begun[..] else {
        panic!("one run begins: {begun:?}");
    };
    let [first, second] = [0, 1].map(|turn| (run, run_entry_id(run, TraceLabel::Output, turn)));
    outputs.sort_by_key(|(place, ..)| *place != first);
    let sound = 2 * PRICE_IN + 5 * PRICE_OUT;
    let withheld = 11 * PRICE_IN + 13 * PRICE_OUT;
    let [cut, answer] = [CUT, ANSWER].map(|whole| BoundedBlob::Within(whole.into()));
    let turns = [(first, withheld, cut), (second, sound, answer)];
    assert_eq!(outputs, turns);
    let scope = configured::registered(records, "triage").1.id;
    let spend = records.get(&Key::Spend(scope)).expect("a read");
    let Some(Record::Spend(spend)) = spend.map(Versioned::into_record) else {
        panic!("the triage scope's spend");
    };
    assert_eq!(spend.settled.billionths(), sound + withheld);
    assert_eq!(spend.holds, [], "no hold stands");
    drop(ports);
    client.finish();
    case.finish();
}
