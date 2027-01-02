use super::facts::{at, operation, put, scope, task};
use super::*;
use tod::cli::{Line, line};
use tod_core::records::{
    CancelRule, DestinationId, EffectKind, Event, OperationState, Serves, Task, Trigger, Wait,
    WaitState,
};
use tod_core::verbs::EffectRequest;

const MARKER: &str = "marker-of-24-bytes-0123x";
const FAILED: &str = "tod show: the read failed";

type Shown = (u64, Vec<String>, Vec<String>);

fn asked(form: &[&str]) -> Vec<u8> {
    let line = line(support::words(&[&["show", "r"], form].concat()));
    let Ok(Line::Show(_, request)) = line else {
        panic!("{form:?}: {line:?}");
    };
    request.into_bytes()
}

fn read(answer: &[u8]) -> Shown {
    let ran = support::document(answer);
    assert!(!ran.to_string().contains(MARKER), "{ran}");
    let lines = |name: &str| serde_json::from_value(ran[name].clone()).expect("lines");
    let exit = ran["exit"].as_u64().expect("an exit");
    (exit, lines("out"), lines("err"))
}

fn shown(served: &Served, form: &[&str]) -> Shown {
    read(&served.exchange(&post("/v1/operator", &asked(form))))
}

fn due(exit: u64, rows: &[String]) -> Shown {
    let unit = format!("unit invocation=- at_ms={START}");
    (exit, [&[unit], rows].concat(), Vec::new())
}

fn wait(task: TaskId, draw: u128) -> Wait {
    let id = CorrelationId::mint(at(START), draw).expect("an id");
    let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let home = CompartmentId::of(scope());
    Wait::new(id, task, on, at(9), rule, scope(), home, at(7))
}

fn report(wired: &Wired) -> Operation {
    let sent = operation("report", task(6), START);
    let kernel = repair::kernel(repair::granted(wired), wired.opened.sink.clone(), 3);
    let lease = kernel.claim(task(6)).expect("the task's lease");
    let (kind, to) = (EffectKind::new("report").unwrap(), sent.destination.clone());
    let request = EffectRequest::new(kind, to, MARKER.into());
    assert_eq!(kernel.request_effect(&lease, request), Ok(sent.id));
    kernel.dispatch(&lease, sent.id).expect("a confirmed send");
    sent
}

#[test]
fn an_operation_and_a_wait_print_each_field_of_their_rows() {
    let (case, clock) = (Case::new("show-rows"), StoreClock::at(START));
    let keys = support::keys();
    let wired = support::wired_with(case.root(), &clock, &keys);
    let sent = report(&wired);
    let served = Served::from_wired(&case, &keys, wired, quiet());
    let records = support::open_records(&served.layout, &clock);
    let (id, owner) = (facts::key(&sent), sent.task);
    let hash = |bytes: &[u8]| support::hex(ContentHash::of(bytes).as_bytes());
    let row = format!(
        "operation id={id} task={owner} state=confirmed receipt=line-1 destination=private \
         payload_hash={} created_at_ms={START} version=3",
        hash(MARKER.as_bytes())
    );
    assert_eq!(shown(&served, &["operation", &id]), due(0, &[row]));
    for (state, word) in [
        (OperationState::Intended, "intended"),
        (OperationState::Dispatched, "dispatched"),
        (OperationState::Failed, "failed"),
        (OperationState::Unknown, "unknown"),
    ] {
        let mut held = operation(word, owner, 7);
        (held.state, held.destination) = (state, DestinationId::new("a b").unwrap());
        held.receipt = (word == "failed").then(|| Receipt::new("c\nd").unwrap());
        let receipt = if word == "failed" { r"c\x0ad" } else { "-" };
        let (id, hash) = (facts::key(&held), hash(facts::REPORT));
        put(&records, [Record::Operation(held)]);
        let row = format!("operation id={id} task={owner} state={word} receipt={receipt}");
        let row = format!(r"{row} destination=a\x20b payload_hash={hash} created_at_ms=7");
        let row = row + " version=1";
        assert_eq!(shown(&served, &["operation", &id]), due(0, &[row]));
    }
    for (draw, (version, state, word)) in (1..).zip([
        (1, WaitState::Open, "open"),
        (2, WaitState::TimedOut, "timed_out"),
        (3, WaitState::TimedOut, "timed_out"),
        (2, WaitState::Completed, "completed"),
        (2, WaitState::Cancelled, "cancelled"),
    ]) {
        let mut held = wait(owner, draw);
        put(&records, [Record::Wait(held.clone())]);
        held.state = state;
        for before in 1..version {
            let again = Transaction::new();
            let again = again.put(Record::Wait(held.clone()), Expect::Version(before));
            records.commit(again).expect("a later put");
        }
        let id = held.correlation_id.to_string();
        let row = format!("wait id={id} task={owner} state={word} deadline_ms=9");
        let row = format!("{row} created_at_ms=7 version={version}");
        assert_eq!(shown(&served, &["wait", &id]), due(0, &[row]));
    }
    drop(records);
    served.close();
    case.finish();
}

#[test]
fn a_post_prints_its_event_its_task_and_at_most_eight_ids_of_a_kind() {
    let (case, clock) = (Case::new("show-post"), StoreClock::at(START));
    let keys = support::keys();
    let wired = support::wired_with(case.root(), &clock, &keys);
    let (home, owner, other) = (CompartmentId::of(scope()), task(6), task(7));
    let body = wired.opened.blobs.put(home, MARKER.as_bytes());
    let body = body.expect("the delivery's body");
    let served = Served::from_wired(&case, &keys, wired, quiet());
    let records = support::open_records(&served.layout, &clock);
    let (source, key) = ("s =\\\u{e9}", "a b=c\\d\u{e9}\"");
    let post = |exit: u64, rows: Vec<String>| {
        assert_eq!(shown(&served, &["post", source, key]), due(exit, &rows));
    };
    post(
        1,
        vec![r#"absent kind=post id=a\x20b=c\x5cd\xc3\xa9""#.into()],
    );
    let source = SourceId::new(source).unwrap();
    let delivery = DeliveryId::new(source, DeliveryKey::new(key).unwrap());
    let event = |draw, task: Option<TaskId>| {
        let id = EventId::mint(at(START), draw).expect("an id");
        let kind = EventKind::new("feed.mail").expect("a label");
        let mut event = Event::new(id, delivery.clone(), kind, body, scope(), home, at(5));
        event.task = task;
        let (status, state, task) = match task {
            Some(task) => (EventStatus::Handled, "handled", task.to_string()),
            None => (EventStatus::Pending, "pending", "-".to_owned()),
        };
        event.status = status;
        put(&records, [Record::Event(event)]);
        let row = format!(r"event id={id} source=s\x20=\x5c\xc3\xa9 status={state} task={task}");
        row + " created_at_ms=5 version=1"
    };
    let bound = [owner, other].map(|id| Task::new(id, Serves::Goal, scope(), home, at(5)));
    put(&records, bound.map(Record::Task));
    let sent = |owner| {
        let mut sent = Vec::from_iter((0..9).map(|n| operation(&format!("k{n}"), owner, START)));
        sent.sort_by_key(|row| row.id);
        sent
    };
    let (own, others) = (sent(owner), sent(other));
    let waits = Vec::from_iter((0..9).map(|draw| wait(owner, draw)));
    let found = |top: &[String], owner, sent: &[Operation], waits: &[Wait], more: &str| {
        let sent = sent.iter().map(facts::key);
        let sent = sent.map(|id| format!("found kind=operation id={id}"));
        let waits = waits.iter().map(|row| row.correlation_id);
        let waits = waits.map(|id| format!("found kind=wait id={id}"));
        let top = top
            .iter()
            .cloned()
            .chain([format!("task id={owner} state=pending")]);
        let rows = top.chain(sent).chain(waits);
        post(0, rows.chain([format!("chain more={more}")]).collect());
    };
    let third = [event(3, Some(owner))];
    found(&third, owner, &[], &[], "no");
    put(
        &records,
        own[..8].iter().rev().cloned().map(Record::Operation),
    );
    put(&records, waits[..8].iter().rev().cloned().map(Record::Wait));
    found(&third, owner, &own[..8], &waits[..8], "no");
    put(&records, [Record::Wait(waits[8].clone())]);
    found(&third, owner, &own[..8], &waits[..8], "yes");
    put(&records, [Record::Operation(own[8].clone())]);
    found(&third, owner, &own[..8], &waits[..8], "yes");
    put(&records, others.iter().cloned().map(Record::Operation));
    let [third] = third;
    let second = event(2, Some(other));
    found(&[second.clone(), third], other, &others[..8], &[], "yes");
    let first = event(1, None);
    post(0, vec![first, second, "chain more=no".to_owned()]);
    drop(records);
    served.close();
    case.finish();
}

#[test]
fn the_unit_line_holds_the_host_values_invocation_id_in_its_one_form() {
    let (case, keys) = (Case::new("show-unit"), support::keys());
    let client = support::client(&keys, true);
    let whole = "0123456789abcdef0123456789abcdef";
    let upper = whole.to_uppercase();
    for (unit, due) in [(whole, whole), (&whole[1..], "-"), (&upper, "-"), ("", "-")] {
        let role = match unit {
            "" => "up".to_owned(),
            _ => format!("unit={unit}"),
        };
        let stand_in = support::StandIn::serving(&keys);
        let up = Up::start(case.root(), &role, &stand_in);
        let answer = up.exchange(&client, &post("/v1/operator", &asked(&[])));
        let line = format!("unit invocation={due} at_ms={START}");
        assert_eq!(read(&answer), (0, vec![line], vec![]), "{role}");
        assert_eq!(up.finish().status.code(), Some(0), "{role}");
    }
    case.finish();
}

#[test]
fn no_form_writes_and_a_failed_read_is_told_apart_from_an_absent_row() {
    const LIST: &str = "records_with";
    let (case, clock) = (Case::new("show-ports"), StoreClock::at(START));
    let keys = support::keys();
    let wired = support::wired_with(case.root(), &clock, &keys);
    let made = unheld::plant(&wired.opened).operation;
    let held = wait(made.task, 1);
    put(&*wired.opened.records, [Record::Wait(held.clone())]);
    let served = Served::from_wired(&case, &keys, wired, quiet());
    let records = support::open_records(&served.layout, &clock);
    support::append(&served.layout, &["unread"]);
    let (id, open) = (facts::key(&made), held.correlation_id.to_string());
    let (no_operation, no_wait) = ("0".repeat(64), "0".repeat(32));
    let stood = || {
        let acked = spool(&served.layout).acked(&support::source());
        let sink = std::fs::read(served.layout.data().join(SINK)).expect("the sink");
        let spooled = (last(&served.layout), acked.expect("a read"));
        (support::versioned(&records), spooled, sink)
    };
    let found = ["now", LIST, "get", LIST, LIST];
    let rows: [(&[&str], u64, &[&str]); 7] = [
        (&[], 0, &["now"]),
        (&["operation", &id], 0, &["now", "get"]),
        (&["operation", &no_operation], 1, &["now", "get"]),
        (&["wait", &open], 0, &["now", "get"]),
        (&["wait", &no_wait], 1, &["now", "get"]),
        (&["post", "intake", "unheld"], 0, &found),
        (&["post", "intake", "none"], 1, &["now", LIST]),
    ];
    for (form, exit, calls) in rows {
        let (before, count) = (stood(), served.calls.count());
        served.calls.log.lock().unwrap().clear();
        let answer = shown(&served, form);
        assert_eq!(answer.0, exit, "{form:?}: {answer:?}");
        assert_eq!(*served.calls.log.lock().unwrap(), calls, "{form:?}");
        let made = served.calls.count() - count;
        assert_eq!(made, calls.len(), "{form:?}: no call of another kind");
        assert!(stood() == before, "{form:?}: each row, the spool, the sink");
        if let ([kind, .., id], 1) = (form, exit) {
            assert_eq!(answer, due(1, &[format!("absent kind={kind} id={id}")]));
        }
    }
    let failed = |form: &[&str], at_ms: &str| {
        let line = format!("unit invocation=- at_ms={at_ms}");
        let due = (1, vec![line], vec![FAILED.to_owned()]);
        assert_eq!(shown(&served, form), due, "{form:?}");
    };
    let start = START.to_string();
    served.calls.fail_get(Key::Operation(made.id));
    failed(&["operation", &id], &start);
    served.calls.fail_get(Key::Task(made.task));
    failed(&["post", "intake", "unheld"], &start);
    *served.calls.key.lock().unwrap() = None;
    for nth in 1..=3 {
        served.calls.listed.store(nth, Ordering::SeqCst);
        failed(&["post", "intake", "unheld"], &start);
    }
    served.calls.fail_now();
    failed(&["wait", &open], "-");
    let before = stood();
    let _ = served.exchange(&operator("status", None));
    assert!(stood() != before, "the control: tod status stores a note");
    drop(records);
    served.close();
    case.finish();
}

#[test]
fn the_request_of_show_is_closed_and_its_members_are_those_of_the_clients_model() {
    let (case, clock) = (Case::new("show-closed"), StoreClock::at(START));
    settle(&case);
    let served = Served::new(&case, &clock, quiet());
    let (op, due) = ("0".repeat(64), "0".repeat(32));
    let post_form = ["post", "intake", "a"];
    let forms: [&[&str]; 4] = [&[], &["operation", &op], &["wait", &due], &post_form];
    let mut admitted = std::collections::BTreeSet::from(["task".to_owned()]);
    let mut refused: Vec<String> = Vec::new();
    for form in forms {
        let whole = String::from_utf8(asked(form)).expect("UTF-8");
        let answer = served.exchange(&post("/v1/operator", whole.as_bytes()));
        assert_eq!(status_line(&answer), "HTTP/1.1 200 OK", "{whole}");
        let held: serde_json::Value = serde_json::from_str(&whole).expect("JSON");
        let add = |member: &str| whole.replace('}', &format!(",{member}}}"));
        refused.extend([r#""task":"x""#, r#""of":"x""#].map(add));
        for name in ["v", "command", "kind", "source", "id"] {
            let Some(value) = held.get(name) else {
                refused
                    .extend([r#""x""#, "null"].map(|value| add(&format!(r#""{name}":{value}"#))));
                continue;
            };
            admitted.insert(name.to_owned());
            let pair = format!(r#""{name}":{value}"#);
            let changed = |to: &str| whole.replace(&pair, to);
            let free = form == post_form && matches!(name, "source" | "id");
            let other = ["null", "7", "[]", "{}", r#""""#, r#""other""#];
            let other = other.iter().take(if free { 5 } else { 6 });
            refused.extend(other.map(|value| changed(&format!(r#""{name}":{value}"#))));
            refused.push(changed(&format!("{pair},{pair}")));
            let lacks = changed("").replace(",,", ",").replace("{,", "{");
            refused.push(lacks.replace(",}", "}"));
        }
    }
    let long = "k".repeat(257);
    for (kind, source, id) in [
        ("operation", "", &op[1..]),
        ("operation", "", &format!("{op}0")),
        ("operation", "", &op.replacen('0', "A", 1)),
        ("wait", "", &due[1..]),
        ("wait", "", &format!("{due}0")),
        ("wait", "", &due.replacen('0', "A", 1)),
        ("post", r#""source":"intake","#, &long),
        ("post", &format!(r#""source":"{long}","#), "a"),
    ] {
        let row = format!(r#""kind":"{kind}",{source}"id":"{id}""#);
        refused.push(format!(r#"{{"v":1,"command":"show",{row}}}"#));
    }
    for members in [
        format!(r#""kind":"wait","source":"{due}""#),
        format!(r#""source":"wait","id":"{due}""#),
    ] {
        refused.push(format!(r#"{{"v":1,"command":"show",{members}}}"#));
    }
    for name in ["kind", "source", "id"] {
        refused.push(format!(r#"{{"v":1,"command":"status","{name}":"x"}}"#));
    }
    for body in refused {
        let calls = served.calls.count();
        let answer = served.exchange(&post("/v1/operator", body.as_bytes()));
        assert_eq!(answer, REFUSED, "{body}");
        assert_eq!(served.calls.count(), calls, "{body}: no store call");
    }
    let model = serde_json::from_str::<serde_json::Value>(tod_reference_reader::MODEL);
    let model = &model.expect("JSON")["shapes"]["OperatorRequest"]["members"];
    assert_eq!(members(model), Vec::from_iter(admitted));
    served.close();
    case.finish();
}
