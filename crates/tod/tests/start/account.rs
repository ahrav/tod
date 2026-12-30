use serde_json::json;
use tod::serve::layout::SINK;

use super::*;

fn line(id: &str, project: Option<&str>) -> String {
    json!({"id": id, "project": project}).to_string()
}

fn with(line: &str, member: &str, text: &str) -> String {
    line.replacen('{', &format!(r#"{{"{member}":"{text}","#), 1)
}

fn hashed(line: &str, body: &str) -> String {
    let hash = ContentHash::of(body.as_bytes());
    with(line, "hash", &support::hex(hash.as_bytes()))
}

fn told(service: &Service, lines: &[&str]) -> (Option<i32>, String, String) {
    let record = service.case.root().join("record");
    std::fs::write(&record, lines.join("\n")).expect("the record");
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    let data = service.case.layout().data().to_owned();
    command.arg("check").arg(data).arg(record);
    let ran = support::ran_with(command, "check", "");
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    (ran.status.code(), text(ran.stdout), text(ran.stderr))
}

/// `lines` pairs each record line with its expected `tod check` class. At least one class must differ from `done`,
/// so that `tod check` exits with status 1.
fn accounts(service: &Service, lines: &[(String, &str)]) {
    let record: Vec<_> = lines.iter().map(|(line, _)| &line[..]).collect();
    let (status, rows, counts) = told(service, &record);
    let rows_of = |(at, (_, class)): (i32, &(String, &str))| match *class {
        "done" => String::new(),
        class => format!("line={at} class={class}\n"),
    };
    let expected: String = (1..).zip(lines).map(rows_of).collect();
    assert_eq!((status, rows), (Some(1), expected), "{record:#?} {counts}");
}

fn unjudged(service: &Service, lines: &[&str], reason: &str) {
    let ended = format!("tod check: not judged: {reason}\n");
    let ended = (Some(1), String::new(), ended);
    assert_eq!(told(service, lines), ended, "{lines:#?}");
}

fn ahead_of_the_gain(service: &Service, bodies: &[String]) {
    let rows: Vec<_> = bodies.iter().map(|body| (LANDED, body.clone())).collect();
    let (case, names) = (&service.case, configured::names());
    configured::served(case, &service.clock, "fixed", names, vec![posts(&rows)]).finish();
}

fn set(service: &Service, of: &str, id: &str, state: TaskState) {
    let mut events = service.events(of);
    events.retain(|event| event.delivery_id.key().as_str() == id);
    let (own, records) = (events[0].task, service.records());
    let mut tasks = support::tasks(&records).into_iter();
    let mut task = tasks.find(|task| Some(task.id) == own).expect("a task");
    task.state = state;
    put(&records, Record::Task(task));
}

fn without_spool_and_sink(service: &Service) {
    let data = service.case.layout().data().to_owned();
    std::fs::remove_dir_all(data.join(SPOOL)).expect("the spool goes");
    std::fs::remove_file(data.join(SINK)).expect("the sink goes");
}

#[test]
fn one_id_on_two_paths_and_ahead_of_the_gain_is_three_deliveries_with_a_class_each() {
    let service = Service::new("account-paths");
    let mail = envelope("mail", "alone", "1");
    ahead_of_the_gain(&service, &[bundle("both", 1), bundle("alone", 2), mail]);
    let first = ["two", "both", "ended"].map(|id| (FIRST, bundle(id, 3)));
    let second = ["two", "both"].map(|id| (SECOND, bundle(id, 4)));
    service.served("fixed", BOTH, vec![posts(&first), posts(&second)]);
    set(&service, "triage", "both", TaskState::Pending);
    set(&service, &label(BETA), "two", TaskState::Pending);
    set(&service, &label(ALPHA), "ended", TaskState::Cancelled);
    let mut lines = Vec::new();
    for (id, classes) in [
        ("two", ["done", "open", "absent"]),
        ("both", ["done", "done", "open"]),
        ("alone", ["absent", "absent", "unbound"]),
        ("ended", ["cancelled", "absent", "absent"]),
    ] {
        let each = [Some(ALPHA), Some(BETA), None].map(|project| line(id, project));
        lines.extend(each.into_iter().zip(classes));
    }
    lines.push((with(&line("alone", None), "feed", "dst"), "done"));
    accounts(&service, &lines);
    let whole = told(&service, &[&lines[3].0, &lines[4].0]);
    assert!(whole.1.ends_with(" other=0 done=2\n"), "{whole:?}");
    service.finish();
}

#[test]
fn a_held_body_of_a_path_is_told_by_its_project_s_line_and_parted_from_a_bundle_of_its_id() {
    let service = Service::new("account-held");
    let (sent, mail) = (bundle("one", 1), envelope("mail", "one", "1"));
    let bodies = [sent.clone(), mail.clone(), envelope("mail", "held", "1")];
    let phases = vec![posts(&bodies.map(|body| (FIRST, body)))];
    service.served("fixed", BOTH, phases);
    let key = DeliveryKey::new(&held_key(ALPHA, "waits")).expect("a key");
    let kind = EventKind::new("feed.mail").expect("a kind");
    let waits = Arrival::new(key, kind, Vec::new(), b"1".to_vec());
    let appended = service.spool().append(&source("intake"), &waits);
    appended.expect("a delivery");
    let unread = std::iter::once("unread".to_owned());
    fill(&service.case.layout(), ALPHA, unread);
    let one = line("one", Some(ALPHA));
    let waits = line("waits", Some(ALPHA));
    accounts(
        &service,
        &[
            (line("held", Some(ALPHA)), "unbound"),
            (line("held", Some(BETA)), "absent"),
            (line("held", None), "absent"),
            (waits.clone(), "spooled"),
            (with(&waits, "feed", "dst"), "other"),
            (line("waits", Some(BETA)), "absent"),
            (line("unread", Some(ALPHA)), "spooled"),
            (one.clone(), "unbound"),
            (with(&one, "feed", "mail"), "unbound"),
            (with(&one, "feed", "dst"), "done"),
            (with(&one, "feed", "ci"), "other"),
            (hashed(&one, &mail), "unbound"),
            (hashed(&one, &sent), "done"),
            (hashed(&one, "1"), "other"),
        ],
    );
    service.finish();
}

#[test]
fn a_record_with_a_line_of_no_project_or_with_a_name_that_the_root_lacks_is_not_judged() {
    let service = Service::new("account-unjudged");
    service.served("fixed", BOTH, vec![posts(&[(FIRST, bundle("k", 1))])]);
    let [own, other, null] = [Some(ALPHA), Some(BETA), None].map(|of| line("k", of));
    let judged = [own.clone(), other, null.clone()].into_iter();
    let judged: Vec<_> = judged.zip(["done", "absent", "absent"]).collect();
    let silent = r#"{"id":"k"}"#;
    let [stored, lacking] = ["a stored project", "a project of the record"];
    let ends = || {
        unjudged(&service, &[&own, silent, &null], stored);
        for name in ["acme/gamma", "acme/Alpha"] {
            let further = line("k", Some(name));
            unjudged(&service, &[&own, &further, &null], lacking);
            unjudged(&service, &[&further, silent], stored);
        }
    };
    accounts(&service, &judged);
    ends();
    without_spool_and_sink(&service);
    accounts(&service, &judged);
    ends();
    let store = service.case.layout().data().join("records/store.db");
    let store = rusqlite::Connection::open(store).expect("a connection");
    let tasks = "UPDATE record SET body = x'00' WHERE kind = ?1";
    let undecoded = store.execute(tasks, [RecordKind::Task.code()]);
    assert_eq!(undecoded, Ok(1), "the one task");
    drop(store);
    unjudged(&service, &[&own], "a stored body");
    ends();
    service.finish();

    let bare = Service::new("account-no-project");
    ahead_of_the_gain(&bare, &[bundle("k", 1)]);
    let absent = line("none", None);
    unjudged(&bare, &[silent, &own], lacking);
    without_spool_and_sink(&bare);
    unjudged(&bare, &[silent, &own, &absent], lacking);
    accounts(&bare, &[(silent.to_owned(), "done"), (absent, "absent")]);
    bare.finish();
}
