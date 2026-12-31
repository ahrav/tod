use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, Once};

use tod::serve::agent::Names;
use tod::serve::health::Status;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{PAGE, Stepped, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Stops, wire};
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, Key, Position, Scope, ScopeId, SourceId,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;
use tod_store_sqlite::SqliteStore;

use crate::configured::{self, CAP, Door, Phase};
use crate::support::{self, Case, LINE, Log, START, Seen, StandIn, StoreClock};

const COUNT: &str = "the store holds another count of source cursors than one";
const PLACED: &str = "the registration names another compartment, grant or publish set";
const OTHER_CAP: &str = "TOD_SPEND_CAP is unset or differs from the stored triage cap, 9000000000";
const FRESH: &str = "the root holds intake alone, and a configured service needs a fresh root";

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
    let wired = configured::wired(case, configured::names(), configured::child("fixed"));
    drop(wired.expect("the configured root wires"));
}

fn unconfigured(case: &Case) {
    let status = started(case, Names::default(), support::no_stops(), vec![]);
    assert_eq!(status, 0, "an unconfigured start serves");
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
fn a_post_ahead_of_a_first_configured_start_s_settled_write_reads_503_over_both_pairs() {
    let case = Case::new("start-unsettled");
    let (layout, read) = (case.layout(), Arc::new(Mutex::new(0)));
    let (reads, keys) = (Arc::clone(&read), support::keys());
    let (door, stand_in) = (Door::new(&keys), StandIn::serving(&keys));
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            both(&support::open_records(&layout, &StoreClock::at(START)));
            let answer = door.post("/v1/intake", br#"{"v":1,"feed":"dst","id":"b"}"#);
            assert_eq!(answer, support::UNAVAILABLE);
            *reads.lock().expect("the count") += 1;
        }
    });
    let clock = StoreClock::at(START);
    let mut host = support::host(&clock, Box::new(|_| Woke::Done), stops);
    host.on_launch = configured::child("fixed");
    let names = configured::names();
    let status = configured::entry(case.root(), host, stand_in.program(), names);
    assert_eq!(status, 0);
    assert_eq!(*read.lock().expect("the count"), 1, "one settled write");
    case.finish();
}

fn posting(id: &'static str) -> Phase<'static> {
    Box::new(move |door| {
        let body = format!(r#"{{"v":1,"feed":"dst","id":"{id}","body":null}}"#);
        let answer = door.post("/v1/intake", body.as_bytes());
        assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted");
    })
}

struct Stood {
    files: Vec<(PathBuf, Vec<u8>)>,
    rows: Vec<Vec<Versioned>>,
    positions: [(Position, Position, u64); 2],
}

fn stood(case: &Case) -> Stood {
    let (layout, mut files) = (case.layout(), Vec::new());
    for part in [SPOOL, tod::stores::BLOBS] {
        support::files_under(&layout.data().join(part), &mut files);
    }
    files.sort();
    let bytes = |file: PathBuf| {
        let bytes = std::fs::read(&file).expect("a file of the root");
        (file, bytes)
    };
    let files = files.into_iter().map(bytes);
    let engine = |(file, bytes): &(PathBuf, Vec<u8>)| {
        let name = file.to_string_lossy();
        name.ends_with("-shm") || name.ends_with("-wal") && bytes.is_empty()
    };
    let files = files.filter(|file| !engine(file)).collect();
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's handle");
    let positions = ["intake", "triage"].map(|source| {
        let source = SourceId::new(source).expect("a source");
        let last = spool.last(&source).expect("the last position");
        let acked = spool.acked(&source).expect("the acknowledged position");
        (
            last,
            acked,
            spool.left(&source).expect("the positions left"),
        )
    });
    let rows = support::versioned(&opened(case));
    Stood {
        files,
        rows,
        positions,
    }
}

fn refuses_a_root_of_intake_alone(case: &Case) {
    let before = stood(case);
    refuses(case, "configured", FRESH);
    let after = stood(case);
    assert_eq!(after.rows, before.rows, "every stored row");
    assert_eq!(after.positions, before.positions, "every position");
    let same = after.files == before.files;
    assert!(same, "every file of the spool and of a compartment");
}

#[test]
fn a_configured_start_refuses_a_root_with_unread_intake_work_that_an_unconfigured_one_binds() {
    let case = Case::new("start-unread-intake");
    unconfigured(&case);
    support::append(&case.layout(), &["old"]);
    refuses_a_root_of_intake_alone(&case);
    assert_eq!(support::events(&opened(&case)), [], "the work is unread");
    unconfigured(&case);
    support::ended(&opened(&case), 1);
    case.finish();
}

#[test]
fn a_configured_start_refuses_a_root_with_an_acknowledged_event_that_no_task_is_bound_to() {
    let (case, clock) = (Case::new("start-unbound-intake"), StoreClock::at(START));
    unconfigured(&case);
    support::pause(&case.layout(), &clock);
    support::append(&case.layout(), &["old"]);
    unconfigured(&case);
    support::resume(&case.layout(), &clock);
    let events = support::events(&opened(&case));
    let unbound = matches!(&events[..], [event] if event.task.is_none());
    assert!(unbound, "{events:?}");
    let [(last, acked, _), _] = stood(&case).positions;
    assert_eq!(acked, last, "the spool holds no unread delivery");
    refuses_a_root_of_intake_alone(&case);
    unconfigured(&case);
    support::ended(&opened(&case), 1);
    case.finish();
}

#[test]
fn a_configured_start_refuses_a_root_with_a_handled_delivery_whose_second_send_is_a_repeat() {
    let case = Case::new("start-sent-again");
    let sent = |phases| {
        let status = started(&case, Names::default(), support::no_stops(), phases);
        assert_eq!(status, 0, "an unconfigured start serves");
        let records = opened(&case);
        support::ended(&records, 1);
        (support::events(&records), support::tasks(&records))
    };
    let first = sent(vec![posting("a")]);
    refuses_a_root_of_intake_alone(&case);
    assert_eq!(sent(vec![posting("a")]), first, "one event and one task");
    case.finish();
}

#[test]
fn child_holding_a_descriptor() {
    let Some((_, words)) = support::role() else {
        return;
    };
    configured::close_inherited();
    let null = std::fs::File::open("/dev/null").expect("the null device");
    configured::across_exec(std::os::fd::AsRawFd::as_raw_fd(&null), true);
    let dir = std::env::current_dir().expect("the child's working directory");
    let (references, client) = support::given();
    let wait = support::done_at_first_wait();
    let mut host = support::host(&StoreClock::at(START), wait, support::no_stops());
    host.on_launch = configured::child("fixed");
    let names = configured::names();
    let status = tod::serve::entry(words, &dir, host, references, &client, names);
    std::process::exit(i32::from(status));
}

#[test]
fn a_descriptor_open_across_exec_is_named_ahead_of_a_root_of_intake_alone() {
    let case = Case::new("start-inherited-alone");
    unconfigured(&case);
    let before = support::versioned(&opened(&case));
    let test = "root::child_holding_a_descriptor";
    let ran = support::spawn(test, "configured", case.root(), &LINE);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    let line = String::from_utf8_lossy(&ran.stderr);
    let named = line.starts_with("tod serve: stores: the process's descriptors: ");
    assert!(named, "{line}");
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    assert_eq!(support::versioned(&opened(&case)), before);
    refuses_a_root_of_intake_alone(&case);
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
        "scope unread behind the check" | "cursor unread behind the check" => {
            names = Names::default();
            let layout = Layout::new(&dir).expect("the case root resolves");
            let read = support::guarded_read();
            let once = Once::new();
            host.read_wait = Box::new(move |ended, within| {
                once.call_once(|| unread(&layout, role.starts_with("scope")));
                read(ended, within)
            });
        }
        other => panic!("an unknown role {other}"),
    }
    let status = tod::serve::entry(words, &dir, host, references, &client, names);
    std::process::exit(i32::from(status));
}

fn unread(layout: &Layout, scope: bool) {
    if scope {
        let records = support::open_records(layout, &StoreClock::at(START));
        let parent = configured::registered(&records, "intake").1.id;
        return replanted_in(&records, "triage", |scope| scope.parent = Some(parent));
    }
    let store = layout.data().join("records").join("store.db");
    let store = rusqlite::Connection::open(store).expect("the case's connection");
    let sql = "UPDATE record SET body = x'00' WHERE instr(key, CAST('triage' AS BLOB)) > 0";
    assert_eq!(store.execute(sql, []), Ok(1), "the cursor of triage");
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
    replanted_in(&opened(case), source, change);
}

fn replanted_in(records: &SqliteStore, source: &str, change: impl FnOnce(&mut Scope)) {
    let (_, scope) = configured::registered(records, source);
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
fn an_extra_intake_read_grant_is_admitted_only_on_a_single_source_root() {
    let case = Case::new("start-extra-read");
    unconfigured(&case);
    let other = ScopeId::mint(Timestamp::from_millis(START), 99).expect("an id");
    let add_read = |scope: &mut Scope, id| {
        scope.authority = scope.authority.clone().with_read(CompartmentId::of(id));
    };
    replanted(&case, "intake", |scope| add_read(scope, other));
    assert_eq!(judged(&case), Ok(()));
    unconfigured(&case);
    let before = support::versioned(&opened(&case));
    refuses(&case, "configured", FRESH);
    assert_eq!(support::versioned(&opened(&case)), before);
    case.finish();

    let case = Case::new("start-cross-read");
    wired(&case);
    let triage = configured::registered(&opened(&case), "triage").1.id;
    replanted(&case, "intake", |scope| add_read(scope, triage));
    assert_eq!(judged(&case), Err(PLACED.to_owned()));
    refuses(&case, "configured", PLACED);
    case.finish();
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

fn moved(case: &Case, source: &str, position: Position) {
    let records = opened(case);
    let (mut cursor, _) = configured::registered(&records, source);
    let row = records.get(&Key::SourceCursor(cursor.source.clone()));
    let version = row.expect("a read").expect("the cursor").version();
    cursor.position = position;
    let planted = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
    records.commit(planted).expect("the planted cursor");
}

#[test]
fn a_cursor_of_either_source_past_its_last_position_keeps_the_spool_s_log() {
    let case = Case::new("start-cursor-log-kept");
    wired(&case);
    let dir = case.layout().data().join(SPOOL);
    let main = dir.join(tod_intake_spool::FILE_NAME);
    let log = dir.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let [held, triage] = ["intake", "triage"].map(|name| SourceId::new(name).expect("a source"));
    let append = |id| spool.append(&triage, &support::arrival(id));
    let base = spool.last(&held).expect("the last position");
    let last = append("a").expect("a triage delivery");
    let admitted = std::fs::read(&log).expect("the log").len();
    let lost = append("b").expect("a second triage delivery");
    let [file, mut bytes] = [&main, &log].map(|path| std::fs::read(path).expect("a file"));
    drop(spool);
    bytes.pop();
    assert!(bytes.len() > admitted, "bytes behind the admitted frames");
    std::fs::write(&main, &file).expect("the spool's file");
    std::fs::write(&log, &bytes).expect("the log short of its last byte");
    let found = IntakeSpool::last_as_found(&dir, &triage).expect("a sound log");
    assert_eq!(
        found, last,
        "the second append is behind the admitted frames"
    );

    let files = || {
        let mut names = Vec::new();
        support::files_under(&dir, &mut names);
        names.retain(|name| !name.to_string_lossy().ends_with("-shm"));
        names.sort();
        let read = |name: PathBuf| (std::fs::read(&name).expect("a file"), name);
        names.into_iter().map(read).collect::<Vec<_>>()
    };
    let laid = files();
    let refused = |stored: Position, last: Position| {
        let (stored, last) = (stored.get(), last.get());
        let found = format!("the stored cursor {stored} stands past the last position {last}");
        refuses_at(&case, "configured", ("spool", SPOOL), &found);
        assert!(files() == laid, "the spool's files behind a start: {found}");
        for name in ["status", "replace-spool"] {
            let mut word = Command::new(env!("CARGO_BIN_EXE_tod"));
            word.arg(name).arg(case.layout().data());
            let ran = support::ran_with(word, name, "");
            let at = dir.display();
            let line = format!("tod {name}: the stores did not open: spool: {at}: {found}\n");
            assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
            assert_eq!(ran.status.code(), Some(1), "{name}: {found}");
            assert!(files() == laid, "the spool's files behind {name}: {found}");
        }
    };
    moved(&case, "triage", lost);
    refused(lost, last);
    moved(&case, "intake", last);
    refused(last, base);
    moved(&case, "intake", Position::START);
    moved(&case, "triage", Position::START);
    assert_eq!(judged(&case), Ok(()), "the cursors alone were refused");
    case.finish();
}

#[test]
fn a_cursor_past_its_last_position_is_refused_beside_a_held_lock_file_of_the_spool() {
    let case = Case::new("start-cursor-lock-held");
    wired(&case);
    let dir = case.layout().data().join(SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let triage = SourceId::new("triage").expect("a source");
    let last = spool.last(&triage).expect("the last position");
    drop(spool);
    let above = Position::new(last.get() + 1).expect("a position");
    moved(&case, "triage", above);
    let lock = std::fs::File::open(dir.join(tod_intake_spool::LOCK_FILE));
    let lock = lock.expect("the spool's lock file");
    lock.lock().expect("the case holds the lock file");
    let (stored, last) = (above.get(), last.get());
    let found = format!("the stored cursor {stored} stands past the last position {last}");
    refuses_at(&case, "configured", ("spool", SPOOL), &found);
    drop(lock);
    case.finish();
}

#[test]
fn a_triage_acknowledgement_above_the_stored_cursor_ends_the_start() {
    use tod_core::ports::intake::Intake;
    let case = Case::new("start-acked-above");
    wired(&case);
    let acked = delivered(&case, &["a"]);
    wired(&case);
    let spool = IntakeSpool::open(&case.layout().data().join(SPOOL)).expect("the case's handle");
    let triage = SourceId::new("triage").expect("a source");
    spool.ack(&triage, acked).expect("the acknowledgement");
    drop(spool);
    let before = support::versioned(&opened(&case));
    let acked = acked.get();
    let found = format!("the acknowledged position {acked} stands above the stored cursor 0");
    refuses_at(&case, "configured", ("spool", SPOOL), &found);
    assert_eq!(support::versioned(&opened(&case)), before);
    let words = judged(&case).expect_err("the words refuse the root");
    assert!(words.ends_with(&found), "{words}");
    case.finish();
}

#[test]
fn a_triage_delivery_under_the_stored_cursor_that_has_no_event_ends_the_start() {
    let case = Case::new("start-no-event");
    wired(&case);
    let last = delivered(&case, &["a"]);
    let records = opened(&case);
    let (mut cursor, _) = configured::registered(&records, "triage");
    cursor.position = last;
    let row = records.get(&Key::SourceCursor(cursor.source.clone()));
    let version = row.expect("a read").expect("the cursor").version();
    let planted = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
    records.commit(planted).expect("the planted cursor");
    drop(records);
    let last = last.get();
    let found =
        format!("the delivery at position {last}, under the stored cursor {last}, has no event");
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

fn delivered(case: &Case, ids: &[&str]) -> Position {
    let spool = case.layout().data().join(SPOOL);
    let spool = IntakeSpool::open(&spool).expect("the case's handle");
    let triage = SourceId::new("triage").expect("a source");
    let append = |id: &&str| spool.append(&triage, &support::arrival(id));
    let last = ids.iter().map(append).last().expect("a delivery");
    last.expect("a triage delivery")
}

#[test]
fn a_triage_registration_that_stops_reading_behind_the_check_ends_an_unconfigured_start() {
    let case = Case::new("start-scope-unread");
    wired(&case);
    let found = "TOD_SPEND_CAP is unset or differs from the stored triage cap, unread";
    refuses(&case, "scope unread behind the check", found);
    case.finish();

    let case = Case::new("start-cursor-unread");
    wired(&case);
    let role = "cursor unread behind the check";
    let ran = support::spawn("root::child", role, case.root(), &LINE);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    let line = String::from_utf8_lossy(&ran.stderr);
    let records = case.layout().data().join(tod::stores::RECORDS);
    let opens = format!("tod serve: stores: {}: ", records.display());
    assert!(line.starts_with(&opens), "{line}");
    assert!(
        !line.contains("TOD_SPEND_CAP"),
        "the read's own error: {line}"
    );
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(!out.contains(tod::serve::STARTED), "no start: {out}");
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    case.finish();
}

#[test]
fn child_of_a_triage_scope_that_fails_to_read() {
    let Some((_, words)) = support::role() else {
        return;
    };
    configured::close_inherited();
    let dir = std::env::current_dir().expect("the child's working directory");
    let (references, client) = support::given();
    let wait = support::done_at_first_wait();
    let mut host = support::host(&StoreClock::at(START), wait, support::no_stops());
    host.on_launch = configured::child("fixed");
    let layout = Layout::new(&dir).expect("the case root resolves");
    let read = support::guarded_read();
    let once = Once::new();
    host.read_wait = Box::new(move |ended, within| {
        once.call_once(|| {
            let records = support::open_records(&layout, &StoreClock::at(START));
            let scope = Key::Scope(configured::registered(&records, "triage").1.id);
            drop(records);
            let store = layout.data().join("records").join("store.db");
            let store = rusqlite::Connection::open(store).expect("the case's connection");
            let sql = "UPDATE record SET body = x'00' WHERE kind = ?1 AND key = ?2";
            let row = rusqlite::params![scope.kind().code(), scope.to_bytes()];
            assert_eq!(store.execute(sql, row), Ok(1), "the scope of triage");
        });
        read(ended, within)
    });
    let status = tod::serve::entry(words, &dir, host, references, &client, Names::default());
    std::process::exit(i32::from(status));
}

#[test]
fn a_triage_scope_that_fails_to_read_behind_the_check_answers_the_cap_s_line() {
    let case = Case::new("start-scope-bytes");
    wired(&case);
    let child = "root::child_of_a_triage_scope_that_fails_to_read";
    let ran = support::spawn(child, "a scope that fails to read", case.root(), &LINE);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    let records = case.layout().data().join(tod::stores::RECORDS);
    let found = "TOD_SPEND_CAP is unset or differs from the stored triage cap, unread";
    let line = format!("tod serve: stores: {}: {found}\n", records.display());
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    case.finish();
}

#[test]
fn a_page_of_repeats_under_triage_ahead_of_a_new_delivery_is_followed_by_no_wait() {
    let case = Case::new("start-repeats");
    wired(&case);
    delivered(&case, &["a"]);
    let phases: Vec<Phase<'static>> = vec![Box::new(|_| {})];
    let status = started(&case, configured::names(), support::no_stops(), phases);
    assert_eq!(status, 0);
    support::ended(&opened(&case), 1);
    let page = vec!["a"; PAGE.get()];
    delivered(&case, &[&page[..], &["b"]].concat());
    let (log, clock) = (Log::default(), StoreClock::at(START));
    let mut host = support::host(&clock, log.wait(|_| Woke::Done), log.stops());
    host.on_launch = configured::child("fixed");
    let stand_in = StandIn::serving(&support::keys());
    let names = configured::names();
    let status = configured::entry(case.root(), host, stand_in.program(), names);
    assert_eq!(status, 0);
    let seen = log.seen();
    let claimed =
        |step: &Stepped| matches!(step, Stepped::Passed(pass) if pass.did == PassKind::Claimed);
    assert!(
        matches!(&seen[..2], [Seen::Stepped(first), Seen::Stepped(second)]
            if support::idle(first) && claimed(second)),
        "{seen:?}"
    );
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
    let acked = handle
        .acked(&triage)
        .expect("the acknowledged position")
        .get();
    let last = handle
        .append(&triage, &support::arrival("a"))
        .expect("a triage delivery")
        .get();
    drop(handle);
    let inode = support::inode(&spool);
    let (code, _, err) = replace_spool(&case);
    let undrained = format!(
        "tod replace-spool: deliveries of the spool's source triage are not acknowledged \
        (acknowledged={acked} last={last}); run the configured service to acknowledge the deliveries, \
        stop it, and retry replace-spool found=-\n"
    );
    assert_eq!((code, err), (Some(1), undrained));
    assert_eq!(support::inode(&spool), inode, "the spool keeps its place");
    let status_reads = |unread: u64, pending: &str| {
        let mut word = Command::new(env!("CARGO_BIN_EXE_tod"));
        word.arg("status").arg(case.layout().data());
        let ran = support::ran_with(word, "status", "");
        let out = String::from_utf8(ran.stdout).expect("UTF-8");
        let spool = format!("\nspool source=triage layout=1 left=1048575 unread={unread} ");
        assert!(ran.status.success() && out.contains(&spool), "{out}");
        let own = |line: &str| line.starts_with("source=triage ") && line.contains(pending);
        assert!(out.lines().any(own), "{out}");
    };
    status_reads(1, " pending=0 ");
    let drained = started(&case, configured::names(), support::no_stops(), vec![]);
    assert_eq!(drained, 0, "a start takes the delivery in");
    let [event]: [_; 1] = support::events(&opened(&case)).try_into().expect("one row");
    let undone = event.status == tod_core::records::EventStatus::Pending;
    status_reads(0, &format!(" pending={} ", u8::from(undone)));
    let (code, out, err) = replace_spool(&case);
    assert!(
        code == Some(0) && out.starts_with("spool source=intake "),
        "{err}"
    );
    assert_ne!(support::inode(&spool), inode, "a new spool stands");
    let again = started(&case, configured::names(), support::no_stops(), vec![]);
    assert_eq!(again, 0, "a start runs over the new spool");
    support::append(&case.layout(), &["b"]);
    let (code, _, err) = replace_spool(&case);
    let undrained = "tod replace-spool: 1 deliveries of the spool are not acknowledged ";
    assert!(code == Some(1) && err.starts_with(undrained), "{err}");
    third(&case, "zeta");
    let (code, _, err) = replace_spool(&case);
    assert!(code == Some(1) && err.contains(COUNT), "{err}");
    case.finish();
}

#[test]
fn a_triage_compartment_that_holds_no_blob_of_no_bytes_ends_the_start() {
    let case = Case::new("start-triage-blob");
    wired(&case);
    let scope = configured::registered(&opened(&case), "triage").1.id;
    let bytes = CompartmentId::of(scope).scope().to_bytes();
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let blobs = case.layout().data().join(tod::stores::BLOBS);
    let compartment = rusqlite::Connection::open(blobs.join(format!("{hex}.db")));
    let compartment = compartment.expect("the compartment opens");
    let removed = compartment.execute("DELETE FROM blob WHERE length(data) = 0", []);
    assert_eq!(removed.expect("the delete"), 1, "the blob of no bytes");
    drop(compartment);
    let found = "the blob of no bytes does not read back: absent";
    refuses_at(&case, "configured", ("stores", tod::stores::BLOBS), found);
    let words = judged(&case).expect_err("the words refuse the root");
    assert!(words.ends_with(found), "{words}");
    case.finish();
}

#[test]
fn the_held_source_s_take_in_stores_one_page_of_64_in_a_pass() {
    let case = Case::new("start-held-page");
    wired(&case);
    let ids: Vec<String> = (0..65).map(|at| format!("one-{at}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    support::append(&case.layout(), &ids);
    let (first, layout) = (Arc::new(Mutex::new(None)), case.layout());
    let read = Arc::clone(&first);
    let stops = support::stops(move |stop| {
        let mut first = read.lock().expect("the count");
        if matches!(stop, Stop::Stepped(_)) && first.is_none() {
            let records = support::open_records(&layout, &StoreClock::at(START));
            *first = Some(support::events(&records).len());
        }
    });
    assert_eq!(started(&case, configured::names(), stops, vec![]), 0);
    let first = *first.lock().expect("the count");
    assert_eq!(first, Some(64), "one page in the first pass");
    let events = support::events(&opened(&case));
    assert_eq!(events.len(), 65, "a later pass takes the rest");
    case.finish();
}
