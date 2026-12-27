use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tod::link::stream::events;
use tod_core::records::{EventStatus, TaskState};

use crate::agent::{self, Act};
use crate::configured::{self, ANSWER, Client, Door, PRICE_IN, PRICE_OUT, Phase};
use crate::peer_loop::{NO_FIFO, VARIABLE};
use crate::support::{self, Case, START, StoreClock};

const BUNDLE: &str = r#"{"v":1,"feed":"dst","id":"d-1","body":{"build":"b","seed":7,"invariant":"i","artifacts":[]}}"#;
const HELD: &str = r#"{"v":1,"feed":"tracker","id":"t-1","body":{"item":7}}"#;
const ASKED: &str = r#"{"model":"other","max_tokens":9000,"stream":true,"messages":[{"role":"user","content":"one"}]}"#;
const CALLS: u64 = 2;

fn program(root: &Path) -> String {
    let post = Act::Post {
        body: ASKED.to_owned(),
        answer: events(ANSWER.as_bytes()).expect("the answer's stream"),
    };
    let report = r#"{"act":"new","cause":"a guess"}"#.to_owned();
    let mut acts = vec![post; usize::try_from(CALLS).expect("a count")];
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

#[test]
fn a_posted_bundle_crosses_every_process_to_one_report_line_with_its_time_and_its_cost() {
    let (case, clock) = (Case::new("start-crossing"), StoreClock::at(START));
    let (keys, read) = (support::keys(), Arc::new(Mutex::new(None)));
    let (client, reports) = (Client::new(&keys), Arc::clone(&read));
    let phases: Vec<Phase<'static>> = vec![
        Box::new(|door: &Door| {
            for body in [HELD, BUNDLE] {
                let answer = door.post("/v1/intake", body.as_bytes());
                assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted");
            }
        }),
        Box::new(move |door: &Door| {
            *reports.lock().expect("the answer") = Some(door.reports());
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
