use std::ffi::{c_char, c_int};
use std::sync::atomic::AtomicBool;

use rusqlite::auto_extension::{
    cancel_auto_extension, init_auto_extension, register_auto_extension,
};
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, ffi};
use tod::serve::health::HealthFile;
use tod::serve::run::{Stepped, Stepper, Woke};
use tod_core::records::{
    Alias, AliasSet, DestinationId, EffectKind, Operation, OperationId, OperationState, Task,
};
use tod_core::verbs::LEASE_TERM_MS;
use tod_kernel::PassKind;

use super::*;

fn judgments(lines: &[String]) -> Vec<Value> {
    let read = |line: &String| serde_json::from_str(line).expect("a judgment");
    lines.iter().map(read).collect()
}

fn projects(health: &Value) -> Vec<&Value> {
    health["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .collect()
}

fn named(health: &Value) -> Vec<&str> {
    projects(health)
        .into_iter()
        .map(|entry| entry["name"].as_str().expect("a name"))
        .collect()
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_bundle_cites_its_path_s_project_and_a_repeat_also_the_project_of_the_report_that_it_names() {
    let service = Service::new("members-lines");
    let shown = Arc::new(Mutex::new(Value::Null));
    let kept = Arc::clone(&shown);
    let texts = r#""invariant":"acme/beta","home":"acme/beta","cited":["acme/beta"]"#;
    let body = format!(r#"{{"build":"acme/beta","seed":3,"artifacts":[],{texts}}}"#);
    let texts = envelope("dst", "texts", &body);
    let phases = vec![
        posts(&[(SECOND, bundle("b-1", 1)), (FIRST, bundle("a-2", 2))]),
        posts(&[(FIRST, bundle("a-1", 1)), (SECOND, bundle("b-2", 2))]),
        posts(&[(FIRST, bundle("acme/beta", 2)), (FIRST, texts)]),
        Box::new(move |door: &Door| *kept.lock().expect("the document") = door.health()),
    ];
    let counts = service.sessions(Some(BOTH), |_, own| own, phases);
    assert_eq!(counts, [6, 3, 3]);
    let lines = judgments(&service.lines());
    let own = |key: &str| {
        let mut own = lines.iter().filter(|line| line["delivery"]["key"] == key);
        let (line, further) = (own.next().expect("the delivery's line"), own.next());
        assert_eq!(further, None, "one line of {key}");
        (
            line["verdict"].clone(),
            line["home"].clone(),
            line["cited"].clone(),
        )
    };
    let expected = |verdict: &str, home: &str, cited: &[&str]| {
        (Value::from(verdict), Value::from(home), Value::from(cited))
    };
    assert_eq!(own("b-1"), expected("new", BETA, &[BETA]));
    assert_eq!(own("a-2"), expected("new", ALPHA, &[ALPHA]));
    assert_eq!(own("a-1"), expected("repeat", ALPHA, &[ALPHA, BETA]));
    assert_eq!(own("b-2"), expected("repeat", BETA, &[ALPHA, BETA]));
    assert_eq!(own("acme/beta"), expected("repeat", ALPHA, &[ALPHA]));
    assert_eq!(own("texts"), expected("new", ALPHA, &[ALPHA]));
    assert_eq!(lines.len(), 6);
    let health = shown.lock().expect("the document");
    assert_eq!(named(&health), [ALPHA, BETA]);
    assert_eq!(health.as_object().expect("an object").len(), 16);
    let sources = health["sources"].as_array().expect("the sources");
    let sources: Vec<_> = sources.iter().map(|row| &row["source"]).collect();
    assert_eq!(sources, ["triage", "intake"]);
    for (entry, name, accepted) in [(0, ALPHA, 4), (1, BETA, 2)] {
        let entry = projects(&health)[entry];
        assert_eq!(entry["source"], label(name));
        assert_eq!(entry["accepted"], accepted);
        assert_ne!(entry["state"], "unreadable", "{entry}");
    }
    drop(health);
    service.finish();
}

#[test]
fn the_first_document_of_a_start_that_gains_a_project_lists_what_the_root_held() {
    const TURNED: &str = "acme/beta:4000000000:second acme/alpha:5000000000:first";
    let service = Service::new("members-gain");
    let ahead = |projects: Names, listed: &'static [&'static str], path, gaining| {
        let (ahead, keys) = (Arc::new(Mutex::new(Value::Null)), support::keys());
        let armed = Arc::new(AtomicBool::new(false));
        let written = Arc::clone(&armed);
        let stops = support::stops(move |stop| {
            if let Stop::Written(Status::Healthy) = stop {
                written.store(true, Ordering::SeqCst);
            }
        });
        let behind: Phase<'static> = Box::new(move |door| {
            assert_eq!(named(&door.health()), listed);
            accept(door, path, &bundle("settled", 1));
        });
        let (client, wait) = (Client::new(&keys), configured::wait(&keys, vec![behind]));
        let mut host = support::host(&service.clock, wait, stops);
        let (kept, door, read) = (Arc::clone(&ahead), Door::new(&keys), host.store_clock);
        host.store_clock = Arc::new(move || {
            // Board::post reads the store clock while collecting the settled document.
            if armed.swap(false, Ordering::SeqCst) {
                *kept.lock().expect("the document") = door.health();
                let reply = door.post(path, bundle("during-publication", 1).as_bytes());
                if gaining {
                    assert_eq!(reply, support::UNAVAILABLE);
                } else {
                    assert_eq!(support::parts(&reply).0, ACCEPTED);
                }
            }
            read()
        });
        host.on_launch = configured::child("fixed");
        let root = service.case.root();
        let status = configured::entry(root, host, &client.program(), projects);
        assert_eq!(status, 0);
        client.finish();
        let ahead = ahead.lock().expect("the document");
        named(&ahead)
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert!(ahead(configured::names(), &[], LANDED, false).is_empty());
    service.served("fixed", "acme/beta:4000000000:second", Vec::new());
    assert_eq!(ahead(names(TURNED), &[ALPHA, BETA], FIRST, true), [BETA]);
    assert_eq!(
        ahead(names(TURNED), &[ALPHA, BETA], FIRST, false),
        [ALPHA, BETA]
    );
    service.finish();
}

#[test]
fn a_failed_append_of_a_project_shows_in_its_own_entry_of_the_document() {
    static AHEAD: std::sync::OnceLock<Vec<Value>> = std::sync::OnceLock::new();
    let service = Service::new("members-append");
    let (layout, stepped) = (service.case.layout(), service.clock.clone());
    let (sent, ahead) = std::sync::mpsc::channel();
    let shown = |door: &Door| {
        let health = door.health();
        let of = |entry: &Value, name: &str| entry.get(name).expect("a member").clone();
        let row = |entry: &Value| {
            let members = ["state", "append_failure_kind", "append_failure_age_ms"];
            members.map(|name| of(entry, name))
        };
        let sources = health["sources"].as_array().expect("the sources").iter();
        let rows = Vec::from_iter(sources.chain(projects(&health)).cloned());
        assert_eq!(rows[..3], AHEAD.get_or_init(|| rows.clone())[..3]);
        assert_eq!([&rows[3]["name"], &rows[3]["source"]], [BETA, &label(BETA)]);
        let rows = Vec::from_iter(rows.iter().map(row));
        (of(&health, "status"), of(&health, "reason"), rows)
    };
    let sound = || [Value::from("quiet"), Value::Null, Value::Null];
    let healthy = move || ("healthy".into(), Value::Null, vec![sound(); 4]);
    let refuses = move |age: u64| {
        let failed = ["unreadable".into(), "unavailable".into(), age.into()];
        let rows = vec![sound(), sound(), sound(), failed];
        ("degraded".into(), "source_refuses_posts".into(), rows)
    };
    let phases: Vec<Phase<'static>> = vec![
        Box::new(move |door| {
            assert_eq!(shown(door), healthy());
            sent.send(door.health()["passes"].as_u64()).unwrap();
            let lock = support::spool_file(&layout);
            lock.execute_batch("BEGIN IMMEDIATE").expect("the lock");
            let answer = door.post(SECOND, envelope("dst", "a", "null").as_bytes());
            assert_eq!(answer, support::UNAVAILABLE);
        }),
        Box::new(move |door| {
            assert_eq!(shown(door), refuses(0));
            assert_eq!(door.health()["passes"], ahead.recv().unwrap().unwrap() + 1);
            stepped.advance(7);
        }),
        Box::new(move |door| {
            assert_eq!(shown(door), refuses(7));
            accept(door, SECOND, &envelope("dst", "a", "null"));
        }),
        Box::new(move |door| assert_eq!(shown(door), healthy())),
    ];
    service.served("fixed", BOTH, phases);
    service.finish();
}

fn twice(mut scope: Scope) -> Scope {
    let aliases = [ALPHA, "acme/other"].map(|name| Alias::new(name).expect("an alias"));
    scope.aliases = AliasSet::new(aliases).expect("two aliases");
    scope
}

#[test]
fn a_start_whose_first_listing_does_not_read_ends_there_and_no_document_of_it_holds_projects() {
    const CASE: &str = "intake_paths::members::a_start_whose_first_listing_does_not_read_ends_there_and_no_document_of_it_holds_projects";
    const UNREAD: &str = "the rows that TOD_PROJECTS is compared with did not read as a triage root and its projects";
    const UNSOUND: &str = "a project of TOD_PROJECTS holds a scope or a cursor that no gain under \
        the triage root writes";
    if support::role().is_some() {
        let root = std::env::current_dir().expect("the case root");
        let layout = Layout::new(&root).expect("the layout");
        FIRST_LISTING
            .set(layout.health_next().to_owned())
            .expect("one staged path");
        // SAFETY: `on_open` installs callbacks without opening or closing a connection.
        unsafe { register_auto_extension(on_open) }.expect("the fault is registered");
        let (_, client) = support::given();
        let host = support::host(
            &StoreClock::at(START),
            support::done_at_first_wait(),
            support::no_stops(),
        );
        let status = configured::entry(&root, host, &client, names(BOTH));
        assert!(
            INTERRUPTED.load(Ordering::SeqCst),
            "a records statement ran after wiring"
        );
        std::process::exit(i32::from(status));
    }
    let service = Service::new("members-unlisted");
    service.served("fixed", BOTH, Vec::new());
    let layout = service.case.layout();

    let refuses = |test, role, reason| {
        let ran = support::spawn(test, role, service.case.root(), &support::LINE);
        let records = layout.data().join(tod::stores::RECORDS);
        let line = format!("tod serve: stores: {}: {reason}\n", records.display());
        assert_eq!(String::from_utf8(ran.stderr).expect("UTF-8"), line);
        assert_eq!(ran.status.code(), Some(1));
        let out = String::from_utf8(ran.stdout).expect("UTF-8");
        assert!(!out.contains(tod::serve::STARTED), "{out}");
        assert_eq!(support::status(&layout), support::unhealthy("stores"));
    };
    refuses(CASE, "first listing", UNREAD);

    let scope = service.scope(&label(ALPHA));
    put(&service.records(), Record::Scope(twice(scope)));
    refuses(
        "projects::child",
        "none|acme/alpha:5000000000 acme/beta:4000000000",
        UNSOUND,
    );
    let ports = support::operator_ports(&layout, &service.clock);
    let (clock, runner) = (ports.clock.clone(), Arc::new(tod::serve::peer::runner()));
    let sources = [ALPHA, BETA].map(|name| source(&label(name)));
    let stepper = Stepper::for_projects(ports, runner, None, Some(sources.into()));
    let mut stepper = stepper.expect("a stepper");
    assert_eq!(stepper.list_projects(), Err(UNSOUND));
    let line = tod::serve::args::parse(support::line()).expect("the service's line");
    let health = HealthFile::new(&layout, line.region().clone(), clock, support::no_stops());
    let board = support::board(&stepper, &health, &Arc::new(service.spool()));
    let document: Value = serde_json::from_slice(&board.shown.bytes()).expect("a document");
    assert_eq!(document.get("projects"), None, "{document}");
    drop((board, stepper));
    service.finish();
}

static GAINED: AtomicBool = AtomicBool::new(false);
static STEPS_BEHIND: AtomicUsize = AtomicUsize::new(0);
static FIRST_LISTING: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// The `COMMIT` that follows an `INSERT` with the hex label of `ALPHA` sets `GAINED`. While `GAINED` is set, the
/// progress handler of the records' connection adds 1 to `STEPS_BEHIND` and interrupts the running statement.
fn watched(mut connection: Connection) -> rusqlite::Result<()> {
    let records = format!("/{}/{}", tod::stores::RECORDS, tod_store_sqlite::FILE_NAME);
    if !connection
        .path()
        .is_some_and(|path| path.ends_with(&records))
    {
        return Ok(());
    }
    if let Some(staged) = FIRST_LISTING.get() {
        // `served` stages the health file after `wire` succeeds and before the first roster read.
        return connection.progress_handler(
            1,
            Some(move || staged.exists() && !INTERRUPTED.swap(true, Ordering::SeqCst)),
        );
    }
    let (gained, mut put) = (support::hex(label(ALPHA).as_bytes()), false);
    let ended = move |event: TraceEvent<'_>| {
        let TraceEvent::Profile(statement, _) = event else {
            return;
        };
        if statement.sql() == "COMMIT" {
            GAINED.fetch_or(std::mem::take(&mut put), Ordering::SeqCst);
        } else if let Some(sql) = statement.expanded_sql() {
            put |= sql.starts_with("INSERT") && sql.contains(&gained);
        }
    };
    connection.trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(ended))?;
    let faulty = || {
        let gained = GAINED.load(Ordering::SeqCst);
        STEPS_BEHIND.fetch_add(usize::from(gained), Ordering::SeqCst);
        gained
    };
    connection.progress_handler(1, Some(faulty))
}

unsafe extern "C" fn on_open(
    db: *mut ffi::sqlite3,
    error: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    // SAFETY: SQLite passes the connection that it opens, and `watched` opens and closes no connection.
    unsafe { init_auto_extension(db, error, watched) }
}

#[test]
fn a_start_reads_no_row_between_its_gain_s_commit_and_its_settled_write_and_lists_both_projects() {
    let service = Service::new("members-behind");
    service.served("fixed", "acme/beta:4000000000:second", Vec::new());
    let settled = Arc::new(Mutex::new(Vec::new()));
    let (kept, keys) = (Arc::clone(&settled), support::keys());
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            let gained = GAINED.swap(false, Ordering::SeqCst);
            let steps = STEPS_BEHIND.load(Ordering::SeqCst);
            kept.lock()
                .expect("the settled writes")
                .push((gained, steps));
        }
    });
    let listed: Phase<'static> = Box::new(|door| {
        assert_eq!(named(&door.health()), [ALPHA, BETA]);
    });
    let (client, wait) = (Client::new(&keys), configured::wait(&keys, vec![listed]));
    let mut host = support::host(&service.clock, wait, stops);
    host.on_launch = configured::child("fixed");
    // SAFETY: `on_open` opens and closes no connection and leaves the list of extensions as it is.
    unsafe { register_auto_extension(on_open) }.expect("the watch is registered");
    let turned = names("acme/beta:4000000000:second acme/alpha:5000000000:first");
    let status = configured::entry(service.case.root(), host, &client.program(), turned);
    assert!(cancel_auto_extension(on_open), "the watch is taken off");
    let settled = settled.lock().expect("the settled writes").clone();
    assert_eq!((status, settled), (0, vec![(true, 0)]));
    client.finish();
    let triage = service.scope("triage").id;
    let parents = [ALPHA, BETA].map(|name| service.scope(&label(name)).parent);
    assert_eq!(parents, [Some(triage); 2]);
    service.finish();
}

const STALLED: &str = "intake_paths::members::an_unread_project_ends_each_launch_and_its_repair_lets_a_stored_judgment_go";
const JUDGED: &str = r#"{"stored":"ahead of the repair"}"#;

fn report(task: &Task) -> OperationId {
    let kind = EffectKind::new("report").expect("a kind");
    let sink = DestinationId::new("private").expect("a destination");
    OperationId::derive(task.compartment, task.id, task.serves, &kind, &sink)
}

fn report_state(records: &dyn RecordStore, task: &Task) -> OperationState {
    let row = records.get(&Key::Operation(report(task))).expect("a read");
    match row.map(Versioned::into_record) {
        Some(Record::Operation(row)) => row.state,
        other => panic!("the report's row: {other:?}"),
    }
}

fn stalled() -> ! {
    let layout = Layout::new(&std::env::current_dir().expect("the case's root"));
    let layout = layout.expect("the case root resolves");
    let (keys, log, clock) = (support::keys(), Log::default(), StoreClock::at(START));
    let (client, door) = (Client::new(&keys), Door::new(&keys));
    let launches = Arc::new(AtomicUsize::new(0));
    let (place, seen, counted) = (layout.clone(), log.clone(), Arc::clone(&launches));
    let (own, mut phase) = (clock.clone(), 0);
    let wait = Box::new(move |_| {
        let ended = |step: &Stepped| matches!(step, Stepped::Passed(pass) if matches!(pass.did, PassKind::Ended(_)));
        if seen.steps().into_iter().filter(ended).count() < phase {
            std::thread::yield_now();
            return Woke::Again;
        }
        let ports = support::operator_ports(&place, &own);
        let records = &*ports.record_store;
        let (_, mut scope) = configured::registered(records, &label(ALPHA));
        assert_eq!(
            counted.load(Ordering::SeqCst),
            phase / 3,
            "behind end {phase}"
        );
        match phase {
            0 => {
                put(records, Record::Scope(twice(scope)));
                accept(&door, SECOND, &bundle("b", 7));
            }
            1 => {
                let task = support::tasks(records).remove(0);
                let (home, at) = (task.compartment, Timestamp::from_millis(START));
                let hash = ports.blob_store.put(home, JUDGED.as_bytes());
                let hash = hash.expect("the judgment's blob");
                let sink = DestinationId::new("private").expect("a destination");
                let id = report(&task);
                let mut row = Operation::new(id, task.id, hash, sink, task.scope, home, at);
                row.state = OperationState::Intended;
                put(records, Record::Operation(row));
            }
            2 => {
                let task = support::tasks(records).remove(0);
                assert_eq!(report_state(records, &task), OperationState::Intended);
                let alias = Alias::new(ALPHA).expect("an alias");
                scope.aliases = AliasSet::new([alias]).expect("one alias");
                put(records, Record::Scope(scope));
            }
            _ => return Woke::Done,
        }
        if phase > 0 {
            own.advance(LEASE_TERM_MS + 1);
        }
        phase += 1;
        Woke::Again
    });
    let mut host = support::host(&clock, wait, log.stops());
    host.on_launch = Arc::new(move |launch| {
        launches.fetch_add(1, Ordering::SeqCst);
        launch.env(VARIABLE, "1")
    });
    let root = std::env::current_dir().expect("the case's root");
    let status = configured::entry(&root, host, &client.program(), names(BOTH));
    client.finish();
    std::process::exit(i32::from(status));
}

#[test]
fn an_unread_project_ends_each_launch_and_its_repair_lets_a_stored_judgment_go() {
    if support::role().is_some() {
        stalled();
    }
    let service = Service::new("members-stalled");
    service.served("fixed", BOTH, Vec::new());
    let unread = service.scope(&label(ALPHA)).id.to_string();
    let command = support::rerun(STALLED, "stalled", service.case.root(), &[]);
    let ran = support::ran_with(command, "the service", "");
    let errors = String::from_utf8(ran.stderr).expect("UTF-8");
    assert_eq!(ran.status.code(), Some(0), "{errors}");
    let records = service.records();
    let tasks = support::tasks(&records);
    let [task] = &tasks[..] else {
        panic!("one task: {tasks:?}");
    };
    assert_eq!(task.scope, service.scope(&label(BETA)).id);
    let refused = format!(
        "tod serve: task {}: no session is launched: Session(Read(",
        task.id
    );
    let lines: Vec<_> = errors.lines().collect();
    assert_eq!(lines.len(), 2, "{errors}");
    let named = |line: &&str| line.starts_with(&refused) && line.contains(&unread);
    assert!(lines.iter().all(named), "{errors}");
    assert_eq!(service.lines(), [JUDGED]);
    assert_eq!(report_state(&records, task), OperationState::Confirmed);
    drop(records);
    service.finish();
}
