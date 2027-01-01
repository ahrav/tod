use super::*;
use rusqlite::params;
use tod::serve::run::ALERTS_MS;
use tod_core::records::{Event, Scope, Serves, Task, TaskState, WorkerId};
use tod_core::verbs::RESTART_BOUND;

const RESTING: u64 = 64;
const BROKEN: u64 = RESTING + 1;
const SOUND: u64 = BROKEN + 1;

fn id(n: u64) -> TaskId {
    TaskId::mint(Timestamp::from_millis(START - n), u128::from(n)).expect("a task id")
}

fn plant(case: &Case, clock: &StoreClock) {
    let stores = tod::stores::open_on(case.layout().data(), clock.host()).expect("the stores");
    let scope = Key::Scope(support::registered(&stores.records));
    let scope = stores.records.get(&scope).expect("a read").expect("a row");
    let Record::Scope(Scope { id: own, .. }) = *scope.record() else {
        panic!("a scope under its key");
    };
    let home = CompartmentId::of(own);
    let payload = stores.blobs.put(home, b"{}").expect("a payload");
    for n in 1..=SOUND {
        let at = Timestamp::from_millis(START - n);
        let event = EventId::mint(Timestamp::from_millis(START + n), 1).expect("an event id");
        let key = DeliveryKey::new(&format!("made-{n}")).expect("a key");
        let delivery = DeliveryId::new(support::source(), key);
        let kind = EventKind::new("feed.mail").expect("a kind");
        let mut event = Event::new(event, delivery, kind, payload, own, home, at);
        event.task = Some(id(n));
        let mut task = Task::new(id(n), Serves::Goal, own, home, at);
        if n <= RESTING {
            (task.state, task.grants_since_step) = (TaskState::Running, RESTART_BOUND);
            (task.lease_holder, task.lease_expires_at) = (WorkerId::mint(at, 7), Some(at));
        }
        let rows = Transaction::new()
            .put(Record::Task(task), Expect::Absent)
            .put(Record::Event(event), Expect::Absent);
        stores.records.commit(rows).expect("a task and its event");
    }
}

fn row(case: &Case, task: TaskId, body: Option<&str>) -> (i64, Vec<u8>) {
    let main = case.layout().data().join("records/store.db");
    let engine = rusqlite::Connection::open(main).expect("a connection of the case");
    let bound = params![RecordKind::Task.code(), task.to_bytes()];
    if let Some(body) = body {
        let sql = format!("UPDATE record SET body = {body} WHERE kind = ?1 AND key = ?2");
        assert_eq!(engine.execute(&sql, bound), Ok(1));
    }
    let sql = "SELECT version, body FROM record WHERE kind = ?1 AND key = ?2";
    let read = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
    engine.query_row(sql, bound, read).expect("the task's row")
}

fn check(case: &Case) -> (Option<i32>, String, String) {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("check").arg(case.layout().data());
    let ran = support::ran(command, "check");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (ran.status.code(), text(&ran.stdout), text(&ran.stderr))
}

fn said(up: &Up, client: &Arc<rustls::ClientConfig>, word: &str, task: Option<&str>) -> String {
    let ran = support::document(&up.exchange(client, &operator(word, task)));
    assert_eq!(
        (&ran["exit"], &ran["err"]),
        (&0.into(), &serde_json::json!([]))
    );
    let lines = ran["out"].as_array().expect("the lines").iter();
    let lines: Vec<_> = lines.filter_map(serde_json::Value::as_str).collect();
    lines.join("\n")
}

#[test]
fn a_task_that_does_not_decode_is_named_once_at_each_place_until_its_cancel_sets_it_aside() {
    let case = Case::new("undecoded-service");
    settle(&case);
    plant(&case, &StoreClock::at(START));
    let broken = id(BROKEN);
    let kept = row(&case, broken, Some("substr(body, 1, length(body) - 1)"));
    let listed = |pending: &str| format!("check task={broken} undecoded pending={pending}\n");
    let (status, out, err) = check(&case);
    assert_eq!((status, out), (Some(1), listed("yes")));
    let end = format!(" tasks_undecoded=1 pending_undecoded=1 class=task task={broken}\n");
    assert!(err.ends_with(&end), "{err}");

    let keys = support::keys();
    let (stand_in, client) = (
        support::StandIn::serving(&keys),
        support::client(&keys, true),
    );
    let mut up = Up::start(case.root(), "up", &stand_in);
    let member = serde_json::json!({
        "store": "records", "count": 1, "tasks": [broken.to_string()],
    });
    let advance = format!("advance {ALERTS_MS}");
    for period in ["the first period", "the second"] {
        up.idle();
        let document = health(&up, &client);
        let read = ["status", "reason", "undecoded"].map(|name| document[name].clone());
        let told = ["degraded".into(), "task_undecoded".into(), member.clone()];
        assert_eq!(read, told, "{period}");
        assert_eq!(
            intake(&document)["pending"],
            BROKEN,
            "{period}: the sound one is served"
        );
        up.send(&advance);
        up.pass();
    }
    let status = said(&up, &client, "status", None);
    assert!(status.starts_with("status at_ms="), "{status}");
    let task = broken.to_string();
    let aside = format!("task id={broken} state=undecoded");
    for cancel in ["the first cancel", "the second"] {
        assert_eq!(said(&up, &client, "cancel", Some(&task)), aside, "{cancel}");
    }
    up.send(&advance);
    up.pass();
    let document = health(&up, &client);
    assert_eq!(
        (&document["status"], &document["reason"]),
        (&"healthy".into(), &().into())
    );
    assert_eq!(document.get("undecoded"), None);
    let ran = up.finish();
    let text = String::from_utf8_lossy(&ran.stderr).into_owned();
    let lines: Vec<_> = text
        .lines()
        .filter(|line| line.contains("records: "))
        .collect();
    let [begun, ended] = [
        " does not decode and is passed by: its event waits until the task is cancelled",
        ": the service no longer reports it as undecoded",
    ]
    .map(|text| format!("tod serve: records: task {broken}{text}"));
    assert_eq!(lines, [begun, ended]);

    assert_eq!(
        row(&case, broken, None),
        kept,
        "the row's version and bytes"
    );
    let (status, out, err) = check(&case);
    assert_eq!((status, err.as_str()), (Some(0), ""), "{out}");
    let whole = out.strip_prefix(&listed("no")).expect("the task's line");
    assert!(whole.starts_with("check records=whole "), "{whole}");
    assert!(
        whole.ends_with(" tasks_undecoded=1 pending_undecoded=0\n"),
        "{whole}"
    );
    case.finish();
}
