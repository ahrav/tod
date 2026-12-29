use serde_json::{Value, json};
use tod::serve::projects::label;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::failure_bundles::finding;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::records::{
    Alias, AliasSet, EffectKind, Event, Operation, OperationId, OperationState, SubjectId, Task,
    Timestamp,
};
use tod_core::verbs::LEASE_TERM_MS;

use crate::root::{ALPHA, BETA, BOTH, NEW, Root, START, bundle, envelope, made, private};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn event(root: &Root, key: &str) -> Event {
    let events = root.rows(RecordKind::Event).into_iter();
    let mut own = events.filter_map(|row| match row {
        Record::Event(event) if event.delivery_id.key().as_str() == key => Some(event),
        _ => None,
    });
    own.next().expect("the delivery's event")
}

fn found(seed: u64) -> SubjectId {
    finding("b", seed, "i").expect("a finding")
}

fn report(task: &Task) -> OperationId {
    let kind = EffectKind::new("report").expect("a kind");
    OperationId::derive(task.compartment, task.id, task.serves, &kind, &private())
}

fn task(root: &Root, key: &str) -> Task {
    let id = event(root, key).task.expect("a bound event");
    let tasks = root.rows(RecordKind::Task).into_iter();
    let mut own = tasks.filter_map(|row| match row {
        Record::Task(task) if task.id == id => Some(task),
        _ => None,
    });
    own.next().expect("the event's task")
}

fn delivery(root: &Root, key: &str) -> String {
    let event = event(root, key);
    let payload = hex(event.payload_hash.as_bytes());
    format!(
        r#""delivery":{{"key":"{key}","event":"{}","payload":"{payload}"}}"#,
        event.id
    )
}

fn new(root: &Root, key: &str, seed: u64) -> String {
    let (delivery, finding) = (delivery(root, key), found(seed));
    format!(
        r#"{{"verdict":"new","v":1,{delivery},"finding":"{finding}","observed":{{"build":"b","seed":{seed},"invariant":"i"}},"reproduction":null,"suspected_cause":null}}"#
    )
}

fn repeat(root: &Root, key: &str, seed: u64) -> String {
    let (delivery, finding) = (delivery(root, key), found(seed));
    let operation = hex(report(&task(root, key)).as_bytes());
    format!(
        r#"{{"verdict":"repeat","v":1,{delivery},"ground":"same-key","finding":"{finding}","repeats":{{"finding":"{finding}","operation":"{operation}"}}}}"#
    )
}

fn quiet(root: &Root, key: &str) -> String {
    let delivery = delivery(root, key);
    format!(r#"{{"verdict":"quiet","v":1,{delivery},"ground":"empty"}}"#)
}

fn placed(landed: &str, home: &str, cited: &[&str]) -> String {
    let landed = landed.strip_suffix('}').expect("an object");
    let cited = cited.join(r#"",""#);
    format!(r#"{landed},"home":"{home}","cited":["{cited}"]}}"#)
}

#[test]
fn each_verdict_of_a_project_ends_with_its_members_and_the_triage_root_writes_the_landed_bytes() {
    let posts = [
        (BETA, bundle("beta-7", 7)),
        (ALPHA, bundle("alpha-7", 7)),
        (BETA, bundle("beta-7-again", 7)),
        (ALPHA, bundle("alpha-8", 8)),
        (BETA, bundle("beta-8", 8)),
        (ALPHA, envelope("alpha-empty", "null")),
        ("triage", bundle("triage-7", 7)),
        ("triage", bundle("triage-9", 9)),
        ("triage", envelope("triage-empty", "null")),
        (ALPHA, bundle("alpha-9", 9)),
    ];
    let (root, _) = made("members-forms", &BOTH, &posts);
    let expected = [
        placed(&new(&root, "beta-7", 7), BETA, &[BETA]),
        placed(&repeat(&root, "alpha-7", 7), ALPHA, &BOTH),
        placed(&repeat(&root, "beta-7-again", 7), BETA, &[BETA]),
        placed(&new(&root, "alpha-8", 8), ALPHA, &[ALPHA]),
        placed(&repeat(&root, "beta-8", 8), BETA, &BOTH),
        placed(&quiet(&root, "alpha-empty"), ALPHA, &[ALPHA]),
        repeat(&root, "triage-7", 7),
        new(&root, "triage-9", 9),
        quiet(&root, "triage-empty"),
        placed(&repeat(&root, "alpha-9", 9), ALPHA, &[ALPHA]),
    ];
    assert_eq!(root.lines(), expected);
    root.finish();
}

#[test]
fn names_stand_in_the_order_of_their_bytes_in_a_judgment_and_in_the_document() {
    const UPPER: &str = "acme/Beta";
    let (root, names) = (Root::new("members-bytes"), [ALPHA, UPPER]);
    root.gain(&names);
    root.append(UPPER, &bundle("b", 7));
    root.run(&names, Some(NEW));
    root.append(ALPHA, &bundle("a", 7));
    let document = root.run(&names, Some(NEW));
    assert_eq!(rows(&document, &["name"]), json!([[UPPER], [ALPHA]]));
    let cited = placed(&repeat(&root, "a", 7), ALPHA, &[UPPER, ALPHA]);
    assert_eq!(root.lines()[1], cited);
    root.finish();
}

#[test]
fn texts_that_hold_another_project_s_name_change_no_member() {
    const GAMMA: &str = "acme/gamma";
    let root = Root::new("members-texts");
    root.gain(&[ALPHA, BETA, GAMMA]);
    let named = |id: &str| {
        let members = r#""home":"acme/beta","cited":["acme/beta"],"project":"acme/beta""#;
        let body = format!(
            r#"{{"build":"acme/beta","seed":7,"invariant":"acme/beta","artifacts":[],{members}}}"#
        );
        let envelope = envelope(id, &body);
        let envelope = envelope.strip_suffix('}').expect("an object");
        format!("{envelope},{members}}}")
    };
    let session = r#"{"act":"new","cause":"acme/beta\",\"home\":\"acme/beta"}"#;
    for id in [BETA, GAMMA] {
        root.append(ALPHA, &named(id));
        root.run(&[ALPHA, BETA], Some(session));
    }
    let lines = root.lines();
    let read: Vec<Value> = lines
        .iter()
        .map(|line| serde_json::from_str(line).expect("a judgment"))
        .collect();
    let [new, repeat] = &read[..] else {
        panic!("two lines: {lines:?}");
    };
    assert_eq!(
        (&new["verdict"], &repeat["verdict"]),
        (&"new".into(), &"repeat".into())
    );
    assert_eq!(new["suspected_cause"], r#"acme/beta","home":"acme/beta"#);
    let members = r#","home":"acme/alpha","cited":["acme/alpha"]}"#;
    assert!(
        lines.iter().all(|line| line.ends_with(members)),
        "{lines:?}"
    );
    root.finish();
}

#[test]
fn a_stored_judgment_of_the_landed_bytes_is_resent_as_it_stands_under_a_task_of_a_project() {
    let root = Root::new("members-resend");
    root.gain(&[ALPHA]);
    root.append(ALPHA, &bundle("a", 7));
    root.run(&[ALPHA], None);
    let (task, landed) = (task(&root, "a"), new(&root, "a", 7));
    assert_eq!(task.scope, root.scope(ALPHA).id);
    let stored = root.stores().blobs.put(task.compartment, landed.as_bytes());
    let at = Timestamp::from_millis(START);
    let (id, hash) = (report(&task), stored.expect("the judgment's blob"));
    let mut row = Operation::new(
        id,
        task.id,
        hash,
        private(),
        task.scope,
        task.compartment,
        at,
    );
    row.state = OperationState::Intended;
    root.put(Record::Operation(row));
    root.clock.advance(2 * LEASE_TERM_MS);
    root.run(&[ALPHA], Some(NEW));
    assert_eq!(root.lines(), [landed]);
    let rows = root.rows(RecordKind::Operation);
    let [Record::Operation(row)] = &rows[..] else {
        panic!("one operation: {rows:?}");
    };
    assert_eq!(
        (row.state, row.payload_hash),
        (OperationState::Confirmed, hash)
    );
    root.finish();
}

const GATE: &str = r#""gate":{"refused_direct":0,"refused_verified":0}"#;

fn entry(name: &str, state: &str, accepted: u8) -> String {
    format!(
        r#"{{"name":"{name}","source":"{}","state":"{state}","accepted":{accepted},"pending":0,"oldest_pending_age_ms":null,"append_failure_kind":null,"append_failure_age_ms":null,"unread":0,"pending_after_ms":60000,"old_work":false}}"#,
        label(name)
    )
}

fn ends(document: &str, entries: &[String]) {
    let entries = entries.join(",");
    let end = format!(r#"],{GATE},"projects":[{entries}]}}"#);
    assert!(document.ends_with(&end), "{document}\nends in\n{end}");
}

#[test]
fn the_document_lists_the_stored_projects_last_and_by_name_whatever_the_worker_lists() {
    assert!(
        label(BETA) < label(ALPHA),
        "the labels stand in the other order"
    );
    let root = Root::new("members-health");
    for listed in [&[ALPHA, BETA][..], &[BETA, ALPHA]] {
        let service = root.service(listed, None);
        for document in [service.shown(), service.posted()] {
            assert!(document.ends_with(&format!("],{GATE}}}")), "{document}");
        }
    }
    root.gain(&[BETA]);
    let ahead = root.service(&[ALPHA, BETA], None);
    for document in [ahead.shown(), ahead.posted()] {
        ends(&document, &[entry(BETA, "quiet", 0)]);
    }
    drop(ahead);
    root.gain(&[ALPHA, BETA]);
    let behind = root.service(&[BETA, ALPHA], None);
    ends(
        &behind.shown(),
        &[entry(ALPHA, "quiet", 0), entry(BETA, "quiet", 0)],
    );
    drop(behind);
    root.append(BETA, &bundle("b", 7));
    let document = root.run(&[ALPHA, BETA], Some(NEW));
    ends(
        &document,
        &[entry(ALPHA, "quiet", 0), entry(BETA, "quiet", 1)],
    );
    root.finish();
}

#[test]
fn an_entry_s_state_reads_the_pause_of_the_triage_root_and_of_its_own_scope() {
    let root = Root::new("members-pauses");
    root.gain(&[ALPHA, BETA]);
    let service = root.service(&[ALPHA, BETA], None);
    let pause = |of: &str, at: Option<Timestamp>| {
        let mut scope = root.scope(of);
        scope.paused_at = at;
        root.put(Record::Scope(scope));
    };
    let at = Some(Timestamp::from_millis(START));
    for (of, alpha, beta) in [
        ("triage", "paused", "paused"),
        (ALPHA, "paused", "quiet"),
        (BETA, "quiet", "paused"),
        ("intake", "quiet", "quiet"),
    ] {
        pause(of, at);
        ends(
            &service.posted(),
            &[entry(ALPHA, alpha, 0), entry(BETA, beta, 0)],
        );
        pause(of, None);
    }
    drop(service);
    root.finish();
}

#[test]
fn a_listing_that_stops_reading_leaves_the_projects_that_the_last_one_read() {
    let root = Root::new("members-unread");
    root.gain(&[ALPHA, BETA]);
    let service = root.service(&[ALPHA, BETA], None);
    let mut scope = root.scope(ALPHA);
    let aliases = [ALPHA, "acme/other"].map(|name| Alias::new(name).expect("an alias"));
    scope.aliases = AliasSet::new(aliases).expect("two aliases");
    root.put(Record::Scope(scope));
    let listed = tod::serve::projects::project_sources(&root.stores().records);
    assert_eq!(listed, None, "the listing does not read");
    ends(
        &service.posted(),
        &[entry(ALPHA, "quiet", 0), entry(BETA, "quiet", 0)],
    );
    drop(service);
    root.finish();
}

#[test]
fn a_start_whose_first_listing_does_not_read_shows_no_project_until_a_pass_reads() {
    let root = Root::new("members-unread-start");
    root.gain(&[ALPHA, BETA]);
    let named = |names: &[&str]| {
        let mut scope = root.scope(ALPHA);
        let aliases = names.iter().map(|name| Alias::new(name).expect("an alias"));
        scope.aliases = AliasSet::new(aliases).expect("the aliases");
        root.put(Record::Scope(scope));
    };
    named(&[ALPHA, "acme/other"]);
    let listed = tod::serve::projects::project_sources(&root.stores().records);
    assert_eq!(listed, None, "the listing does not read");
    let service = root.service(&[ALPHA, BETA], None);
    for document in [service.shown(), service.posted()] {
        assert!(document.ends_with(&format!("],{GATE}}}")), "{document}");
    }
    named(&[ALPHA]);
    ends(
        &service.posted(),
        &[entry(ALPHA, "quiet", 0), entry(BETA, "quiet", 0)],
    );
    drop(service);
    root.finish();
}

fn rows(document: &str, members: &[&str]) -> Value {
    let document: Value = serde_json::from_str(document).expect("a document");
    let entries = document["projects"].as_array().expect("the entries").iter();
    let row = |entry: &Value| members.iter().map(|name| entry[name].clone()).collect();
    entries.map(row).collect::<Vec<Value>>().into()
}

#[test]
fn an_entry_whose_scope_or_triage_root_has_another_parent_reads_unreadable_with_no_bound() {
    let root = Root::new("members-parents");
    root.gain(&[ALPHA, BETA]);
    let service = root.service(&[ALPHA, BETA], None);
    let other = root.scope("intake").id;
    let read = || {
        rows(
            &service.posted(),
            &["state", "pending_after_ms", "old_work"],
        )
    };
    let (sound, unread) = (
        json!(["quiet", 60_000, false]),
        json!(["unreadable", null, null]),
    );
    for (of, expected) in [
        (ALPHA, json!([unread, sound])),
        (BETA, json!([sound, unread])),
        ("triage", json!([unread, unread])),
    ] {
        let kept = root.scope(of);
        let mut moved = kept.clone();
        moved.parent = Some(other);
        root.put(Record::Scope(moved));
        assert_eq!(read(), expected, "{of}");
        root.put(Record::Scope(kept));
    }
    assert_eq!(read(), json!([sound, sound]));
    for (of, parent) in [(ALPHA, None), ("triage", Some(other))] {
        let mut moved = root.scope(of);
        moved.parent = parent;
        root.put(Record::Scope(moved));
    }
    assert_eq!(read(), json!([unread, unread]), "both faults at once");
    drop(service);
    root.finish();
}

#[test]
fn an_entry_s_figures_are_those_of_its_own_source() {
    let root = Root::new("members-figures");
    root.gain(&[ALPHA, BETA]);
    let mut paused = root.scope("triage");
    paused.paused_at = Some(Timestamp::from_millis(START));
    root.put(Record::Scope(paused));
    let mut later = root.cursor(BETA);
    later.pending_after_ms = 90_000;
    root.put(Record::SourceCursor(later));
    root.append(BETA, &envelope("b", "null"));
    let mut service = root.service(&[ALPHA, BETA], None);
    let members = [
        "accepted",
        "unread",
        "pending",
        "oldest_pending_age_ms",
        "pending_after_ms",
        "old_work",
    ];
    let rests = json!([0, 0, 0, null, 60_000, false]);
    let taken = json!([rests, [1, 1, 0, null, 90_000, false]]);
    assert_eq!(rows(&service.shown(), &members), taken);
    service.idle();
    for (step, age, old) in [
        (0, 0, false),
        (60_001, 60_001, false),
        (30_000, 90_001, true),
    ] {
        root.clock.advance(step);
        let stored = json!([rests, [1, 0, 1, age, 90_000, old]]);
        assert_eq!(rows(&service.posted(), &members), stored);
    }
    drop(service);
    root.finish();
}
