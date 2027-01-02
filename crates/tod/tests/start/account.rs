use tod::serve::layout::SINK;

use super::*;

fn line(id: &str, project: Option<&str>) -> String {
    serde_json::json!({"id": id, "project": project}).to_string()
}

fn with(line: &str, member: &str, text: &str) -> String {
    line.replacen('{', &format!(r#"{{"{member}":"{text}","#), 1)
}

fn hashed(line: &str, body: &str) -> String {
    let hash = ContentHash::of(body.as_bytes());
    with(line, "hash", &support::hex(hash.as_bytes()))
}

fn told(service: &Service, lines: &[&str]) -> Ended {
    let record = service.case.root().join("record");
    std::fs::write(&record, lines.join("\n")).expect("the record");
    word_with_record(service, "check", Some(&record))
}

fn counts(lines: &[(String, &str)]) -> String {
    let hashed = lines.iter().filter(|(line, _)| line.contains(r#""hash":"#));
    let mut counts = format!("ids={} hashed={}", lines.len(), hashed.count());
    for name in "absent spooled unbound open halted published cancelled other done".split(' ') {
        let count = lines.iter().filter(|(_, class)| *class == name).count();
        counts += &format!(" {name}={count}");
    }
    counts
}

/// `lines` pairs each record line with its expected `tod check` class. At least one class must differ from `done`,
/// so that `tod check` exits with status 1.
fn accounts(service: &Service, lines: &[(String, &str)]) {
    let record: Vec<_> = lines.iter().map(|(line, _)| &line[..]).collect();
    let ended = told(service, &record);
    let row = |(at, (_, class)): (i32, &(String, &str))| {
        (*class != "done").then(|| format!("line={at} class={class}"))
    };
    let expected = (1..).zip(lines).filter_map(row).collect();
    let line = format!("tod check: {}\n", counts(lines));
    assert_eq!(ended, (Some(1), expected, line), "{record:#?}");
}

fn unjudged(service: &Service, lines: &[&str], reason: &str) {
    let line = format!("tod check: not judged: {reason}\n");
    let ended = (Some(1), Vec::new(), line);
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
    let (status, out, err) = told(&service, &[&lines[3].0, &lines[4].0]);
    assert_eq!((status, out.len(), &err[..]), (Some(0), 1, ""), "{out:?}");
    let done = format!(" {}", counts(&lines[3..5]));
    assert!(out[0].ends_with(&done), "{out:?}");
    service.finish();
}

#[test]
fn a_held_body_of_a_path_is_told_by_its_project_s_line_and_parted_from_a_bundle_of_its_id() {
    let service = Service::new("account-held");
    let (sent, mail) = (bundle("one", 1), envelope("mail", "one", "1"));
    let bodies = [sent.clone(), mail.clone(), envelope("mail", "held", "1")];
    let phases = vec![posts(&bodies.map(|body| (FIRST, body)))];
    service.served("fixed", BOTH, phases);
    let key = held_key(ALPHA, "waits");
    let waits = support::arrival(&key);
    let appended = service.spool().append(&source("intake"), &waits);
    appended.expect("a delivery");
    let unread = std::iter::once("unread".to_owned());
    fill(&service.case.layout(), ALPHA, unread);
    let [one, waits] = ["one", "waits"].map(|id| line(id, Some(ALPHA)));
    accounts(
        &service,
        &[
            (line("held", Some(ALPHA)), "unbound"),
            (line("held", Some(BETA)), "absent"),
            (line("held", None), "absent"),
            (waits.clone(), "spooled"),
            (with(&waits, "feed", "dst"), "other"),
            (line("waits", Some(BETA)), "absent"),
            (line("waits", None), "absent"),
            (line(&key, None), "spooled"),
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
    let service = Service::new("account-project-unjudged");
    service.served("fixed", BOTH, vec![posts(&[(FIRST, bundle("k", 1))])]);
    let [own, other, null] = [Some(ALPHA), Some(BETA), None].map(|of| line("k", of));
    let judged = [own.clone(), other.clone(), null.clone()].into_iter();
    let judged: Vec<_> = judged.zip(["done", "absent", "absent"]).collect();
    let silent = r#"{"id":"k"}"#;
    let [stored, lacking] = ["a stored project", "a project of the record"];
    let ends = |lacking: &str| {
        unjudged(&service, &[&own, silent, &null], stored);
        for name in ["acme/gamma", "acme/Alpha"] {
            let further = line("k", Some(name));
            unjudged(&service, &[&own, &further, &own, &null], lacking);
            unjudged(&service, &[&further, silent], stored);
        }
    };
    accounts(&service, &judged);
    ends(lacking);
    without_spool_and_sink(&service);
    accounts(&service, &judged);
    ends(lacking);
    damaged_of(&service.case.layout(), RecordKind::Task);
    unjudged(&service, &[&own], "a stored body");
    ends("a stored body");
    service.finish();

    let bare = Service::new("account-no-project");
    ahead_of_the_gain(&bare, &[bundle("k", 1)]);
    let unread = std::iter::once("none".to_owned());
    fill(&bare.case.layout(), ALPHA, unread);
    let absent = line("none", None);
    let judged = [(silent.to_owned(), "done"), (absent.clone(), "absent")];
    accounts(&bare, &judged);
    unjudged(&bare, &[silent, &own], lacking);
    without_spool_and_sink(&bare);
    unjudged(&bare, &[silent, &own, &absent], lacking);
    accounts(&bare, &judged);
    bare.finish();
}

#[test]
fn a_cursor_that_is_not_that_of_its_row_ends_the_record_as_a_stored_body() {
    let service = Service::new("account-cursors");
    service.served("fixed", BOTH, vec![posts(&[(FIRST, bundle("k", 1))])]);
    let own = line("k", Some(ALPHA));
    let judged = [(own.clone(), "done"), (line("k", Some(BETA)), "absent")];
    let main = service.case.layout().data().join("records/store.db");
    let rows = "WHERE key BETWEEN CAST('p-' AS BLOB) AND CAST('p.' AS BLOB)";
    let bodies = format!("FROM (SELECT key AS at, body FROM record {rows}) AS other");
    let triage = "(SELECT body FROM record WHERE key = CAST('triage' AS BLOB))";
    let sound = word_lines(&service, "check");
    assert!(sound.1.concat().contains(" cursors=4 "), "{sound:?}");
    for (change, unjudged_line) in [
        (format!("kind = 99 {rows}"), Some(&own[..])),
        (format!("kind = 10 {rows}"), None),
        (
            format!("body = other.body {bodies} {rows} AND at <> key"),
            Some(&own),
        ),
        (format!("body = {triage} {rows}"), Some(r#"{"id":"k"}"#)),
    ] {
        let store = rusqlite::Connection::open(&main).expect("a connection");
        let changed = store.execute(&format!("UPDATE record SET {change}"), []);
        assert_eq!(changed, Ok(2), "the cursors of both projects: {change}");
        drop(store);
        match unjudged_line {
            None => accounts(&service, &judged),
            Some(line) => unjudged(&service, &[line], "a stored body"),
        }
        let ended = word_lines(&service, "check");
        assert_eq!(ended.0, Some(0), "{change}");
        assert!(ended == sound || change.contains("99"), "{ended:?}");
    }
    service.finish();
}

#[test]
fn a_project_s_name_and_an_id_count_to_each_letter_and_space_and_its_lines_are_counted_by_class() {
    let name = format!("Acme/{}", "Alpha-".repeat(16));
    let service = Service::new("account-letters");
    let bodies = [bundle(" Id ", 1), envelope("mail", " Id ", "1")];
    let phases = vec![posts(&bodies.map(|body| (FIRST, body)))];
    service.served("fixed", &format!("{name}:5000000000:first"), phases);
    let [own, trimmed] = [" Id ", "Id"].map(|id| line(id, Some(&name)));
    let [bundled, mailed] = ["dst", "mail"].map(|feed| with(&own, "feed", feed));
    let rows = ["line=2 class=unbound", "line=3 class=absent"].map(str::to_owned);
    let counts = "tod check: ids=3 hashed=0 absent=1 spooled=0 unbound=1 open=0 halted=0 \
                  published=0 cancelled=0 other=0 done=1\n";
    let ended = (Some(1), rows.to_vec(), counts.to_owned());
    assert_eq!(told(&service, &[&bundled, &mailed, &trimmed]), ended);
    let further = line(" Id ", Some(&format!("{name}x")));
    unjudged(&service, &[&own, &further], "a project of the record");
    for spaced in [format!(" {name}"), format!("{name} ")] {
        let line = line(" Id ", Some(&spaced));
        let refused = "tod check: the record: line 1: project\n".to_owned();
        assert_eq!(told(&service, &[&line]), (Some(2), Vec::new(), refused));
    }
    service.finish();
}
