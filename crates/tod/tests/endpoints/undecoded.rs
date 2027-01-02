use super::*;
use task_cells::{FORMS, lay, row};
use tod::serve::run::{ALERTS_MS, Told};
use tod_core::records::{
    CancelRule, Event, Scope, ScopeId, Serves, Task, TaskState, Trigger, Wait, WorkerId,
};
use tod_core::verbs::RESTART_BOUND;

#[path = "../../../tod-store-sqlite/tests/support/task_cells.rs"]
mod task_cells;

fn id(n: u64) -> TaskId {
    TaskId::mint(Timestamp::from_millis(START - n), u128::from(n)).expect("a task id")
}

fn open(case: &Case, clock: &StoreClock) -> tod::stores::Stores {
    tod::stores::open_on(case.layout().data(), clock.host()).expect("the stores")
}

fn cut(case: &Case, task: TaskId) {
    lay(&case.layout().data().join("records"), task, FORMS[1]);
}

/// A root of the tasks from 1 on, each with a pending event of its own. The first `resting` stand at their restart bound.
fn planted(name: &str, tasks: u64, resting: u64) -> (Case, StoreClock) {
    let (case, clock) = (Case::new(name), StoreClock::at(START));
    settle(&case);
    let stores = open(&case, &clock);
    let scope = Key::Scope(support::registered(&stores.records));
    let scope = stores.records.get(&scope).expect("a read").expect("a row");
    let Record::Scope(Scope { id: own, .. }) = *scope.record() else {
        panic!("a scope under its key");
    };
    let home = CompartmentId::of(own);
    let payload = stores.blobs.put(home, b"{}").expect("a payload");
    for n in 1..=tasks {
        let at = Timestamp::from_millis(START - n);
        let event = EventId::mint(Timestamp::from_millis(START + n), 1).expect("an event id");
        let key = DeliveryKey::new(&format!("made-{n}")).expect("a key");
        let delivery = DeliveryId::new(support::source(), key);
        let kind = EventKind::new("feed.mail").expect("a kind");
        let mut event = Event::new(event, delivery, kind, payload, own, home, at);
        event.task = Some(id(n));
        let mut task = Task::new(id(n), Serves::Goal, own, home, at);
        if n <= resting {
            (task.state, task.grants_since_step) = (TaskState::Running, RESTART_BOUND);
            (task.lease_holder, task.lease_expires_at) = (WorkerId::mint(at, 7), Some(at));
        }
        let rows = Transaction::new()
            .put(Record::Task(task), Expect::Absent)
            .put(Record::Event(event), Expect::Absent);
        stores.records.commit(rows).expect("a task and its event");
    }
    drop(stores);
    (case, clock)
}

type Said = (Option<i32>, String, String);

fn check(case: &Case) -> Said {
    word(case, "check", None)
}

fn word(case: &Case, word: &str, task: Option<TaskId>) -> Said {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg(word).arg(case.layout().data());
    command.args(task.map(|task| task.to_string()));
    let ran = support::ran(command, word);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (ran.status.code(), text(&ran.stdout), text(&ran.stderr))
}

/// The exit, and each line of standard output and of standard error.
fn said(answer: &[u8]) -> (u64, Vec<String>, Vec<String>) {
    let ran = support::document(answer);
    let lines = |name: &str| serde_json::from_value(ran[name].clone()).expect("a list of lines");
    let exit = ran["exit"].as_u64().expect("an exit");
    (exit, lines("out"), lines("err"))
}

/// The lines of the service at the begin and at the end of `task`.
fn lines(task: TaskId) -> [String; 2] {
    [
        " does not decode and is passed by: its event waits until the task is cancelled",
        ": the service no longer reports it as undecoded",
    ]
    .map(|text| format!("tod serve: records: task {task}{text}"))
}

#[test]
fn a_task_that_does_not_decode_is_named_once_at_each_place_until_its_cancel_sets_it_aside() {
    const RESTING: u64 = 64;
    let (case, _) = planted("undecoded-service", RESTING + 2, RESTING);
    let (resting, broken) = (id(1), id(RESTING + 1));
    cut(&case, broken);
    let records = case.layout().data().join("records");
    let kept = row(&records, broken);
    let listed = |task, pending: &str| format!("check task={task} undecoded pending={pending}\n");
    let (status, out, err) = check(&case);
    assert_eq!((status, out), (Some(1), listed(broken, "yes")));
    let end = format!(" tasks_undecoded=1 pending_undecoded=1 class=task task={broken}\n");
    assert!(err.ends_with(&end), "{err}");

    let keys = support::keys();
    let (stand_in, client) = (
        support::StandIn::serving(&keys),
        support::client(&keys, true),
    );
    let mut up = Up::start(case.root(), "up", &stand_in);
    let told = |up: &mut Up| up.child.line(support::ERR, "tod serve: records: ");
    let period = |up: &mut Up| {
        up.send(&format!("advance {ALERTS_MS}"));
        up.pass();
    };
    let names = |up: &Up, task: Option<TaskId>| {
        let document = health(up, &client);
        let member = task.map(|task| {
            serde_json::json!({ "store": "records", "count": 1, "tasks": [task.to_string()] })
        });
        assert_eq!(document.get("undecoded"), member.as_ref());
        let read = (document["status"].as_str(), document["reason"].as_str());
        let word = task.map_or("healthy", |_| "degraded");
        assert_eq!(read, (Some(word), task.map(|_| "task_undecoded")));
        document
    };
    let word = |up: &Up, word, task: Option<TaskId>| {
        let task = task.map(|task| task.to_string());
        said(&up.exchange(&client, &operator(word, task.as_deref())))
    };
    let aside = |task| (0, vec![format!("task id={task} state=undecoded")], vec![]);
    let [begun, ended] = lines(broken);
    up.idle();
    assert_eq!(told(&mut up), begun, "at the first period");
    let document = names(&up, Some(broken));
    let pending = &intake(&document)["pending"];
    assert_eq!(*pending, RESTING + 1, "the sound one is served");
    period(&mut up);
    names(&up, Some(broken));
    let (exit, out, _) = word(&up, "status", None);
    let head = &out[0];
    assert!(exit == 0 && head.starts_with("status at_ms="), "{head}");
    for _ in 0..2 {
        assert_eq!(word(&up, "cancel", Some(broken)), aside(broken));
    }
    period(&mut up);
    assert_eq!(told(&mut up), ended, "no line at the second period");
    names(&up, None);

    // The paused loop claims nothing, so its read of the alerts alone meets the resting task.
    assert_eq!(word(&up, "pause", None).0, 0);
    up.idle();
    cut(&case, resting);
    period(&mut up);
    names(&up, Some(resting));
    assert_eq!(told(&mut up), lines(resting)[0]);
    assert_eq!(word(&up, "cancel", Some(resting)), aside(resting));
    let text = String::from_utf8(up.finish().stderr).expect("UTF-8");
    assert_eq!(text.matches("tod serve: records: ").count(), 3, "{text}");

    assert_eq!(row(&records, broken), kept, "the version and the bytes");
    let (status, out, err) = check(&case);
    assert_eq!((status, err.as_str()), (Some(0), ""), "{out}");
    let both = listed(resting, "no") + &listed(broken, "no");
    let whole = out.strip_prefix(&both).expect("the tasks' lines");
    assert!(whole.starts_with("check records=whole "), "{whole}");
    let end = " tasks_undecoded=2 pending_undecoded=0\n";
    assert!(whole.ends_with(end), "{whole}");
    case.finish();
}

#[test]
fn a_body_that_breaks_behind_its_cancel_fails_the_word_and_the_next_post_is_answered() {
    let (case, clock) = planted("undecoded-cancel", 1, 0);
    let served = Served::new(&case, &clock, quiet());
    let (records, task) = (case.layout().data().join("records"), id(1));
    // The cancel lists the children of the task behind its commit.
    let breaks = move || lay(&records, task, FORMS[1]);
    *served.calls.listed.lock().unwrap() = Some(Box::new(breaks));
    let answer = served.exchange(&operator("cancel", Some(&task.to_string())));
    let broken = "the task is cancelled, and its stored body no longer decodes";
    let err = format!("tod cancel: {task}: {broken}");
    assert_eq!(said(&answer), (1, vec![], vec![err]));
    let opened = served.opened.as_ref().expect("the stores");
    assert!(opened.records.fault().is_none(), "the handle stands");
    let posted = served.exchange(&post("/v1/intake", &event("mail", "a", "x")));
    assert_eq!(posted, ACCEPTED);
    served.close();
    case.finish();
}

#[test]
fn the_document_stands_ahead_of_each_line_and_a_failed_line_is_told_at_the_next_period() {
    let (case, clock) = planted("undecoded-told", 2, 2);
    for n in [1, 2] {
        cut(&case, id(n));
    }
    let mut served = Served::new(&case, &clock, quiet());
    let _ = served.stepper.step();
    let (address, client, mut told) = (served.address, served.client.clone(), Told::default());
    let mut period = |count: Option<u64>, failing: usize| {
        let mut lines = Vec::new();
        let mut say = |line: String, until| {
            let document = support::exchange(address, &client, &get("/v1/health"));
            let shown = support::document(&document)["undecoded"]["count"].as_u64();
            assert_eq!(shown, count, "the document stands ahead of {line}");
            lines.push((format!("tod serve: {line}"), until));
            lines.len() > failing
        };
        let (stepper, health) = (&served.stepper, &mut served.health);
        served
            .board
            .tell(stepper, health, &mut told, true, &mut say);
        let one = lines.windows(2).all(|pair| pair[0].1 == pair[1].1);
        assert!(one, "one deadline for the lines of a period");
        Vec::from_iter(lines.into_iter().map(|(line, _)| line))
    };
    let [[begun, ended], [begun_later, ended_later]] = [2, 1].map(|n| lines(id(n)));
    assert_eq!(period(Some(2), 1), [&begun[..], &begun_later]);
    assert_eq!(period(Some(2), 0), [begun]);
    assert_eq!(period(Some(2), 0), [""; 0]);
    for n in [1, 2] {
        let cancel = operator("cancel", Some(&id(n).to_string()));
        assert_eq!(said(&support::exchange(address, &client, &cancel)).0, 0);
    }
    assert_eq!(period(None, 1), [&ended[..], &ended_later]);
    assert_eq!(period(None, 0), [ended]);
    served.close();
    case.finish();
}

#[test]
fn a_line_that_a_full_standard_error_holds_back_is_written_at_the_next_period() {
    let (case, _) = planted("undecoded-held-back", 1, 0);
    cut(&case, id(1));
    let (reader, writer) = std::io::pipe().expect("a pipe");
    let filled = support::fill(&writer);
    let stand_in = support::StandIn::serving(&support::keys());
    let child = spawned_over(case.root(), "up", &stand_in, writer.into());
    let mut up = Up::of(child);
    up.idle();
    let most = filled + support::CAPTURE;
    up.child.attach(support::ERR, reader, most);
    up.send(&format!("advance {ALERTS_MS}"));
    up.pass();
    let line = up.child.line(support::ERR, "tod serve: records: ");
    assert_eq!(line, lines(id(1))[0]);
    assert_eq!(up.finish().status.code(), Some(0));
    case.finish();
}

/// The task and the event of `id(1)`.
fn first(case: &Case, clock: &StoreClock) -> (Task, Event) {
    let stores = open(case, clock);
    let held = |kind| support::rows(&stores.records, kind).pop();
    match (held(RecordKind::Task), held(RecordKind::Event)) {
        (Some(Record::Task(task)), Some(Record::Event(event))) => (task, event),
        rows => panic!("a task and its event: {rows:?}"),
    }
}

/// Commits `record` as a new row or over the row of its key.
fn put(case: &Case, clock: &StoreClock, record: Record) {
    let records = open(case, clock).records;
    let row = records.get(&record.key()).expect("a read");
    let expect = row.map_or(Expect::Absent, |row| Expect::Version(row.version()));
    let row = records.commit(Transaction::new().put(record, expect));
    row.expect("a row of the case");
}

/// Runs `sql` on the record store with no check of a cell.
fn run_sql(case: &Case, sql: &str) {
    let sql = format!("PRAGMA ignore_check_constraints = ON; {sql}");
    let engine = task_cells::engine(&case.layout().data().join("records"));
    engine.execute_batch(&sql).expect("the case's statement");
}

fn wait(n: u128, task: &Task) -> Wait {
    let (made, due) = (task.created_at, Timestamp::from_millis(2 * START));
    let (own, home) = (task.scope, task.compartment);
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let id = CorrelationId::mint(made, n).expect("a wait's id");
    Wait::new(id, task.id, trigger, due, rule, own, home, made)
}

/// A pending completion waits on the task that its open wait names, so the word refuses the root as for a bound event.
#[test]
fn a_pending_completion_of_a_parked_task_that_does_not_decode_refuses_the_root() {
    let (case, clock) = planted("undecoded-completion", 1, 0);
    let (mut task, mut event) = first(&case, &clock);
    let own = wait(5, &task);
    let elsewhere = ScopeId::mint(task.created_at, 9).expect("a scope's id");
    let (home, elsewhere) = (task.compartment, CompartmentId::of(elsewhere));
    (event.task, event.correlation_id) = (None, Some(own.correlation_id));
    task.state = TaskState::Waiting;
    put(&case, &clock, Record::Task(task));
    put(&case, &clock, Record::Wait(own));
    cut(&case, id(1));
    let counted = |pending: &str| {
        let (status, out, err) = check(&case);
        let line = format!("check task={} undecoded pending={pending}\n", id(1));
        assert!(out.starts_with(&line), "{pending}: {out}{err}");
        let class = format!(" class=task task={}\n", id(1));
        assert_eq!(err.ends_with(&class), pending == "yes", "{err}");
        let alone = (status, out) == (Some(1), line);
        assert!(alone || pending == "no", "{err}");
    };
    // The kernel takes no event of another compartment or of another task for the wait.
    for (task, compartment, pending) in [
        (Some(id(1)), home, "yes"),
        (None, elsewhere, "no"),
        (Some(id(9)), home, "no"),
        (None, home, "yes"),
    ] {
        (event.task, event.compartment) = (task, compartment);
        put(&case, &clock, Record::Event(event.clone()));
        counted(pending);
    }
    // A wait's row under another key, or at no version, is no evidence of the wait that its body names.
    for (cell, pending) in [
        (
            "key = CAST(substr(key, 2) || substr(key, 1, 1) AS BLOB)",
            "no",
        ),
        (
            "key = CAST(substr(key, 16) || substr(key, 1, 15) AS BLOB)",
            "yes",
        ),
        ("version = 0", "no"),
        ("version = 1", "yes"),
    ] {
        let kind = RecordKind::Wait.code();
        let sql = format!("UPDATE record SET {cell} WHERE kind = {kind}");
        run_sql(&case, &sql);
        counted(pending);
    }
    case.finish();
}

/// The root stands as one that a build from before the event's level made, and no start of this build has raised it.
#[test]
fn a_cancel_below_the_form_level_of_an_event_changes_no_row_until_the_root_is_raised() {
    let (case, clock) = planted("undecoded-level", 1, 0);
    let (task, _) = first(&case, &clock);
    let mut waiting = task.clone();
    waiting.id = id(2);
    for record in [wait(1, &task), wait(2, &waiting)].map(Record::Wait) {
        put(&case, &clock, record);
    }
    put(&case, &clock, Record::Task(waiting));
    (1..=2).for_each(|n| cut(&case, id(n)));
    run_sql(&case, "UPDATE meta SET form_level = 1");
    // The form level, and the cells of each row or the versions of the event and of the two waits.
    let read = |cells: &str| {
        let rows = format!("(SELECT * FROM record WHERE {cells} IS NOT NULL ORDER BY kind, key)");
        let sql = format!("SELECT form_level || ':' || group_concat({cells}) FROM meta, {rows}");
        let engine = task_cells::engine(&case.layout().data().join("records"));
        let text = engine.query_one(&sql, [], |row| row.get::<_, String>(0));
        text.expect("the rows")
    };
    let rows = || read("kind || hex(key) || version || hex(body)");
    let (own, other) = (RecordKind::Event.code(), RecordKind::Wait.code());
    let versions = format!("CASE WHEN kind IN ({own}, {other}) THEN version END");
    let cancel = |n| word(&case, "cancel", Some(id(n)));
    let aside = |n| format!("task id={} state=undecoded\n", id(n));
    let kept = rows();
    assert_eq!(read(&versions), "1:1,1,1");
    let line = "the root's form level takes no event, and nothing is changed: start the service once, then say this again";
    let line = format!("tod cancel: {}: {line}\n", id(1));
    for _ in 0..2 {
        assert_eq!(cancel(1), (Some(1), String::new(), line.clone()));
        assert_eq!(rows(), kept, "no wait and no event");
    }
    assert_eq!(cancel(2), (Some(0), aside(2), String::new()));
    assert_eq!(read(&versions), "1:1,1,2", "open waits alone");
    // An open of the service raises the level.
    drop(open(&case, &clock));
    assert_eq!(cancel(1), (Some(0), aside(1), String::new()));
    assert_eq!(read(&versions), "3:2,2,2");
    case.finish();
}
