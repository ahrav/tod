use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use tod::serve::agent::Names;
use tod::serve::health::Status;
use tod::serve::layout::SPOOL;
use tod::serve::run::Woke;
use tod::serve::stop::Stop;
use tod::serve::{Stops, wire};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, Key, Position, Scope, ScopeId, SourceId,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

use crate::configured::{self, CAP, Door, Phase};
use crate::support::{self, Case, LINE, START, StandIn, StoreClock};

const COUNT: &str = "the store holds another count of source cursors than one";
const PLACED: &str = "the registration names another compartment, grant or publish set";
const OTHER_CAP: &str = "TOD_SPEND_CAP is unset or differs from the stored triage cap, 9000000000";

fn private(name: &str) -> DestinationId {
    DestinationId::new(name).expect("a destination")
}

fn started(case: &Case, names: Names, stops: Stops, phases: Vec<Phase<'static>>) -> u8 {
    let (keys, clock) = (support::keys(), StoreClock::at(START));
    let stand_in = StandIn::serving(&keys);
    let wait = configured::wait(&keys, phases);
    let mut host = support::host(&clock, wait, stops);
    host.on_launch = configured::child("fixed");
    configured::entry(case.root(), host, stand_in.program(), names)
}

fn wired(case: &Case) {
    configured::close_inherited();
    let mut args = tod::serve::args::parse(support::line()).expect("the deployment's line");
    let stand_in = StandIn::serving(&support::keys());
    let agent = tod::serve::agent::judged(configured::names()).expect("the names stand");
    args.agent = agent.map(|agent| (agent, configured::child("fixed")));
    let wired = wire::wire(
        &args,
        case.root(),
        &StoreClock::at(START).host(),
        &support::no_stops(),
        support::reads(&stand_in),
        support::fns(),
    );
    drop(wired.expect("the configured root wires"));
}

fn opened(case: &Case) -> SqliteStore {
    support::open_records(&case.layout(), &StoreClock::at(START))
}

fn both(records: &dyn RecordStore) {
    let (cursor, scope) = configured::registered(records, "triage");
    let compartment = CompartmentId::of(scope.id);
    let own = Authority::empty().with_read(compartment);
    assert_eq!(scope.authority, own.with_publish(private("private")));
    assert_eq!(scope.budget, Budget::capped_at(Cost::from_billionths(CAP)));
    assert_eq!((scope.parent, scope.compartment), (None, compartment));
    assert_eq!((cursor.scope, cursor.compartment), (scope.id, compartment));
    assert_eq!(cursor.stale_after_ms, 60_000);
    let (_, held) = configured::registered(records, "intake");
    let own = Authority::empty().with_read(CompartmentId::of(held.id));
    assert_eq!(held.authority, own, "the held scope publishes nowhere");
    assert_eq!(held.budget, Budget::capped_at(Cost::from_billionths(0)));
    assert_ne!(held.id, scope.id);
    let count = |kind| support::rows(records, kind).len();
    let counts = (count(RecordKind::Scope), count(RecordKind::SourceCursor));
    assert_eq!(counts, (2, 2));
}

#[test]
fn a_first_configured_start_registers_both_pairs_in_the_staged_store() {
    let case = Case::new("start-first");
    let (staging, read) = (Mutex::new(PathBuf::new()), Arc::new(Mutex::new(0)));
    let reads = Arc::clone(&read);
    let stops = support::stops(move |stop| match stop {
        Stop::Staging(path) => path.clone_into(&mut staging.lock().expect("the path")),
        Stop::Registered => {
            let records = staging.lock().expect("the path").join("records");
            let clock = StoreClock::at(START).host();
            both(&SqliteStore::open(&records, clock).expect("a second handle"));
            *reads.lock().expect("the count") += 1;
        }
        _ => {}
    });
    assert_eq!(started(&case, configured::names(), stops, vec![]), 0);
    assert_eq!(*read.lock().expect("the count"), 1, "one registered point");
    both(&opened(&case));
    case.finish();
}

#[test]
fn a_configured_start_adds_the_triage_pair_to_a_standing_root_and_changes_no_stored_row() {
    let case = Case::new("start-extended");
    let phases: Vec<Phase<'static>> = vec![Box::new(|door| {
        let body = br#"{"v":1,"feed":"mail","id":"a"}"#;
        let answer = door.post("/v1/intake", body);
        assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted");
    })];
    let fixed = started(&case, Names::default(), support::no_stops(), phases);
    assert_eq!(fixed, 0);
    let before = support::versioned(&opened(&case)).concat();
    assert!(
        before.len() > 4,
        "the root holds a handled event: {before:?}"
    );
    let read = Arc::new(Mutex::new(Vec::new()));
    let (reads, layout) = (Arc::clone(&read), case.layout());
    let keys = support::keys();
    let (door, stand_in) = (Door::new(&keys), StandIn::serving(&keys));
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            let clock = StoreClock::at(START);
            let rows = support::versioned(&support::open_records(&layout, &clock));
            let answer = door.post("/v1/intake", br#"{"v":1,"feed":"dst","id":"b"}"#);
            assert_eq!(answer, support::UNAVAILABLE, "ahead of the settled write");
            reads.lock().expect("the rows").extend(rows.concat());
        }
    });
    let clock = StoreClock::at(START);
    let mut host = support::host(&clock, Box::new(|_| Woke::Done), stops);
    host.on_launch = configured::child("fixed");
    let program = stand_in.program();
    let status = configured::entry(case.root(), host, program, configured::names());
    assert_eq!(status, 0);
    let after = read.lock().expect("the rows").clone();
    assert!(
        before.iter().all(|row| after.contains(row)),
        "a changed row"
    );
    let added = after.iter().filter(|row| !before.contains(row));
    let mut added: Vec<Key> = added.map(|row| row.record().key()).collect();
    added.sort();
    let (cursor, scope) = configured::registered(&opened(&case), "triage");
    let mut pair = vec![Key::Scope(scope.id), Key::SourceCursor(cursor.source)];
    pair.sort();
    assert_eq!(added, pair, "the two added rows");
    both(&opened(&case));
    case.finish();
}

#[test]
fn a_second_configured_start_changes_nothing() {
    let case = Case::new("start-second");
    wired(&case);
    let before = support::versioned(&opened(&case));
    wired(&case);
    assert_eq!(support::versioned(&opened(&case)), before);
    case.finish();
}

#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    configured::close_inherited();
    let dir = std::env::current_dir().expect("the child's working directory");
    let (references, client) = support::given();
    let wait = support::done_at_first_wait();
    let mut host = support::host(&StoreClock::at(START), wait, support::no_stops());
    host.on_launch = configured::child("fixed");
    let mut names = configured::names();
    match role.as_str() {
        "configured" => {}
        "another cap" => names[4] = Some((CAP + 1).to_string().into()),
        "unconfigured" => names = Names::default(),
        other => panic!("an unknown role {other}"),
    }
    let status = tod::serve::entry(words, &dir, host, references, &client, names);
    std::process::exit(i32::from(status));
}

fn refuses(case: &Case, role: &str, found: &str) {
    refuses_at(case, role, ("stores", tod::stores::RECORDS), found);
}

fn refuses_at(case: &Case, role: &str, (reason, part): (&str, &str), found: &str) {
    let ran = support::spawn("root::child", role, case.root(), &LINE);
    assert_eq!(ran.status.code(), Some(1), "{found}: {ran:?}");
    let part = case.layout().data().join(part);
    let line = format!("tod serve: {reason}: {}: {found}\n", part.display());
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy(reason), "{found}");
}

fn judged(case: &Case) -> Result<(), String> {
    let layout = case.layout();
    let lease = tod::stores::lock(layout.data()).expect("the root's lease");
    let judged = wire::judged(layout.data(), lease).map(drop);
    judged.map_err(|refusal| {
        let records = layout.data().join(tod::stores::RECORDS);
        let opens = format!("stores: {}: ", records.display());
        let text = refusal.to_string();
        text.strip_prefix(&opens).unwrap_or(&text).to_owned()
    })
}

fn replanted(case: &Case, source: &str, change: impl FnOnce(&mut Scope)) {
    let records = opened(case);
    let (_, scope) = configured::registered(&records, source);
    let row = records.get(&Key::Scope(scope.id)).expect("a read");
    let version = Expect::Version(row.expect("the scope").version());
    let mut scope = scope;
    change(&mut scope);
    let planted = Transaction::new().put(Record::Scope(scope), version);
    records.commit(planted).expect("the planted scope");
}

fn third(case: &Case, name: &str) {
    let records = opened(case);
    let (mut cursor, _) = configured::registered(&records, "intake");
    cursor.source = SourceId::new(name).expect("a source");
    let planted = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
    records.commit(planted).expect("a further cursor");
}

#[test]
fn a_configured_start_and_the_words_admit_the_two_registrations_alone() {
    let case = Case::new("start-other-cap");
    wired(&case);
    assert_eq!(judged(&case), Ok(()), "the words compare no cap");
    refuses(&case, "another cap", OTHER_CAP);
    refuses(&case, "unconfigured", OTHER_CAP);
    third(&case, "zeta");
    refuses(&case, "configured", COUNT);
    assert_eq!(judged(&case), Err(COUNT.to_owned()));
    case.finish();

    let own = |scope: &Scope| Authority::empty().with_read(CompartmentId::of(scope.id));
    let other = ScopeId::mint(Timestamp::from_millis(START), 99).expect("an id");
    type Change = Box<dyn Fn(&mut Scope)>;
    let rows: [(&str, Change); 5] = [
        (
            "triage",
            Box::new(move |scope| scope.authority = own(scope)),
        ),
        (
            "triage",
            Box::new(move |scope| {
                scope.authority = own(scope).with_publish(private("another"));
            }),
        ),
        (
            "triage",
            Box::new(|scope| {
                let more = scope.authority.clone().with_publish(private("another"));
                scope.authority = more;
            }),
        ),
        (
            "triage",
            Box::new(move |scope| {
                let more = scope.authority.clone().with_read(CompartmentId::of(other));
                scope.authority = more;
            }),
        ),
        (
            "intake",
            Box::new(move |scope| {
                scope.authority = own(scope).with_publish(private("private"));
            }),
        ),
    ];
    for (source, change) in rows {
        let case = Case::new("start-planted");
        wired(&case);
        replanted(&case, source, change);
        refuses(&case, "configured", PLACED);
        assert_eq!(judged(&case), Err(PLACED.to_owned()), "{source}");
        case.finish();
    }
}

#[test]
fn a_configured_start_adds_nothing_to_a_root_of_another_registration() {
    let case = Case::new("start-not-extended");
    let fixed = started(&case, Names::default(), support::no_stops(), vec![]);
    assert_eq!(fixed, 0);
    replanted(&case, "intake", |scope| {
        let more = scope.authority.clone().with_publish(private("private"));
        scope.authority = more;
    });
    let before = support::versioned(&opened(&case));
    refuses(&case, "configured", PLACED);
    assert_eq!(support::versioned(&opened(&case)), before);
    case.finish();
}

#[test]
fn a_triage_cursor_past_the_spool_s_last_position_ends_the_start() {
    let case = Case::new("start-cursor-above");
    wired(&case);
    let records = opened(&case);
    let (mut cursor, _) = configured::registered(&records, "triage");
    let spool = case.layout().data().join(SPOOL);
    let spool = IntakeSpool::open(&spool).expect("the case's handle");
    let last = spool.last(&cursor.source).expect("the last position");
    drop(spool);
    let above = last.get() + 1;
    cursor.position = Position::new(above).expect("a position");
    let row = records.get(&Key::SourceCursor(cursor.source.clone()));
    let version = row.expect("a read").expect("the cursor").version();
    let planted = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
    records.commit(planted).expect("the planted cursor");
    drop(records);
    let found = format!(
        "the stored cursor {above} stands past the last position {}",
        last.get()
    );
    refuses_at(&case, "configured", ("spool", SPOOL), &found);
    let words = judged(&case).expect_err("the words refuse the root");
    assert!(words.ends_with(&found), "{words}");
    case.finish();
}

#[test]
fn a_full_page_of_the_held_source_takes_no_idle_wait() {
    let case = Case::new("start-backlog");
    wired(&case);
    let ids: Vec<String> = (0..64).map(|at| format!("one-{at}")).collect();
    let mut ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    ids.insert(1, ids[0]);
    support::append(&case.layout(), &ids);
    let status = started(&case, configured::names(), support::no_stops(), vec![]);
    assert_eq!(status, 0);
    let events = support::events(&opened(&case));
    assert_eq!(events.len(), 64, "the second page's event too");
    case.finish();
}

fn replace_spool(case: &Case) -> (Option<i32>, String, String) {
    let mut word = Command::new(env!("CARGO_BIN_EXE_tod"));
    word.arg("replace-spool").arg(case.layout().data());
    let ran = support::ran_with(word, "replace-spool", "");
    let text = |bytes| String::from_utf8(bytes).expect("UTF-8");
    (ran.status.code(), text(ran.stdout), text(ran.stderr))
}

#[test]
fn the_spool_word_asks_its_drain_of_both_sources() {
    let case = Case::new("start-replace");
    wired(&case);
    let whole = "tod replace-spool: the spool's whole range is left";
    let (code, _, err) = replace_spool(&case);
    assert!(code == Some(1) && err.starts_with(whole), "{err}");
    let spool = case.layout().data().join(SPOOL);
    let triage = SourceId::new("triage").expect("a source");
    let handle = IntakeSpool::open(&spool).expect("the case's handle");
    let at = handle.append(&triage, &support::arrival("a"));
    at.expect("a triage delivery");
    drop(handle);
    let inode = support::inode(&spool);
    let (code, _, err) = replace_spool(&case);
    let undrained =
        "tod replace-spool: deliveries of the spool's source triage are not acknowledged; ";
    assert!(code == Some(1) && err.starts_with(undrained), "{err}");
    assert_eq!(support::inode(&spool), inode, "the spool keeps its place");
    let drained = started(&case, configured::names(), support::no_stops(), vec![]);
    assert_eq!(drained, 0, "a start takes the delivery in");
    support::append(&case.layout(), &["b"]);
    let (code, _, err) = replace_spool(&case);
    let undrained = "tod replace-spool: 1 deliveries of the spool are not acknowledged ";
    assert!(code == Some(1) && err.starts_with(undrained), "{err}");
    let drained = started(&case, configured::names(), support::no_stops(), vec![]);
    assert_eq!(drained, 0, "a start takes the held delivery in");
    let (code, out, err) = replace_spool(&case);
    assert!(
        code == Some(0) && out.starts_with("spool source=intake "),
        "{err}"
    );
    assert_ne!(support::inode(&spool), inode, "a new spool stands");
    let again = started(&case, configured::names(), support::no_stops(), vec![]);
    assert_eq!(again, 0, "a start runs over the new spool");
    third(&case, "zeta");
    let (code, _, err) = replace_spool(&case);
    assert!(code == Some(1) && err.contains(COUNT), "{err}");
    case.finish();
}
