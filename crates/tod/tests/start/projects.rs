use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod::serve::agent::Names;
use tod::serve::health::Status;
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::serve::projects::{gain, judged, label};
use tod::serve::replace::replace;
use tod::serve::stop::Stop;
use tod::serve::{Stops, wire};
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Alias, AliasSet, Authority, Budget, CompartmentId, CorrelationId, Cost, DestinationId,
    GoalVersion, Hold, Key, Position, Scope, ScopeId, ScopeName, SourceCursor, SourceId, Spend,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

use crate::configured::{self, CAP};
use crate::refused_root::kept_files::{Laid, run_keeping};
use crate::support::{self, Case, LINE, START, StandIn, StoreClock};

const COUNT: &str = "the store holds another count of source cursors than one";
const UNSOUND: &str =
    "a project of TOD_PROJECTS holds a scope or a cursor that no gain under the triage root writes";
const UNREAD: &str =
    "the rows that TOD_PROJECTS is compared with did not read as a triage root and its projects";
const CROWDED: &str = "the store holds more than 8 projects, the most that TOD_PROJECTS names";
const UNKNOWN: &str =
    "the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them";
const OTHER_CAP: &str = "TOD_SPEND_CAP is unset or differs from the stored triage cap with the projects' shares, 10000000000; it is 10000000001, and the least that fits is 5000000000";

const ALPHA: &str = "acme/alpha";
const BETA: &str = "acme/beta";
const A: &str = "acme/alpha:5000000000";
const B: &str = "acme/beta:4000000000";

fn names(projects: &str) -> Names {
    let mut names = configured::names();
    names[9] = Some(worded(projects).into());
    names
}

/// Each entry behind the first gains a path word of its own, since a start admits one entry with none.
fn worded(projects: &str) -> String {
    let entries = projects.split(' ').enumerate();
    let entries = entries.map(|(at, entry)| match at {
        0 => entry.to_owned(),
        _ => format!("{entry}:w{at}"),
    });
    entries.collect::<Vec<_>>().join(" ")
}

fn both() -> String {
    format!("{A} {B}")
}

fn opened(case: &Case) -> SqliteStore {
    support::open_records(&case.layout(), &StoreClock::at(START))
}

type Rows = Vec<Vec<Versioned>>;

/// `served` runs one start to its end at status 0 and returns the rows that stood at its settled write.
fn served(case: &Case, names: Names) -> Rows {
    let (rows, layout) = (Arc::new(Mutex::new(None)), case.layout());
    let read = Arc::clone(&rows);
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            let records = support::open_records(&layout, &StoreClock::at(START));
            *read.lock().expect("the rows") = Some(support::versioned(&records));
        }
    });
    let stand_in = StandIn::serving(&support::keys());
    let wait = support::done_at_first_wait();
    let mut host = support::host(&StoreClock::at(START), wait, stops);
    host.on_launch = configured::child("fixed");
    let status = configured::entry(case.root(), host, stand_in.program(), names);
    assert_eq!(status, 0, "the start serves");
    let rows = rows.lock().expect("the rows").take();
    rows.expect("one settled write")
}

fn standing(name: &str, projects: &str) -> Case {
    let case = Case::new(name);
    served(&case, names(projects));
    case
}

#[derive(Debug, PartialEq)]
struct Stood {
    rows: Rows,
    positions: Vec<(Position, Position, u64)>,
    sink: Vec<u8>,
}

fn stood(case: &Case) -> Stood {
    let layout = case.layout();
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's handle");
    let position = |source: String| {
        let source = SourceId::new(&source).expect("a source");
        let last = spool.last(&source).expect("the last position");
        let acked = spool.acked(&source).expect("the acknowledged position");
        let left = spool.left(&source).expect("the positions left");
        (last, acked, left)
    };
    let sources = [
        "intake".to_owned(),
        "triage".to_owned(),
        label(ALPHA),
        label(BETA),
    ];
    Stood {
        rows: support::versioned(&opened(case)),
        positions: sources.into_iter().map(position).collect(),
        sink: std::fs::read(layout.data().join(SINK)).expect("the sink's bytes"),
    }
}

/// A role is `<fault>|<projects>`, and an empty second part leaves `TOD_PROJECTS` unset.
#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    configured::close_inherited();
    let (fault, projects) = role.split_once('|').expect("a fault and the projects");
    let dir = std::env::current_dir().expect("the child's working directory");
    let layout = Layout::new(&dir).expect("the case root resolves");
    let (mut references, client) = support::given();
    let mut names = configured::names();
    names[9] = (!projects.is_empty()).then(|| worded(projects).into());
    let null = std::fs::File::open("/dev/null").expect("the null device");
    let mut stops = support::no_stops();
    let mut behind: Option<fn(&Layout) -> Option<rusqlite::Connection>> = None;
    match fault {
        "none" | "connection" => {}
        "store held" => behind = Some(write_lock),
        "scope moved" => behind = Some(orphaned),
        "intake damaged" => behind = Some(damaged),
        "intake unread" => {
            names = Names::default();
            behind = Some(damaged);
        }
        "killed" => stops = support::stops(killed),
        "unsettled" => stops = unsettled(&layout),
        "key" => references.key = None,
        "chain" => references.chain = None,
        "launcher" => names[0] = Some("/run/none/agent".into()),
        "descriptor" => {
            configured::across_exec(std::os::fd::AsRawFd::as_raw_fd(&null), true);
        }
        "cap" => names[4] = Some((CAP + 1).to_string().into()),
        "unset" => names = Names::default(),
        cap if cap.starts_with("cap ") => names[4] = Some(cap[4..].into()),
        other if other.starts_with("killed at ") => {}
        other => panic!("an unknown fault {other}"),
    }
    let wait = support::done_at_first_wait();
    let mut host = support::host(&StoreClock::at(START), wait, stops);
    host.on_launch = configured::child("fixed");
    if let Some(at) = fault.strip_prefix("killed at ") {
        let (at, calls) = (at.parse::<usize>().expect("a reading"), AtomicUsize::new(1));
        host.store_clock = Arc::new(move || {
            if calls.fetch_add(1, Ordering::SeqCst) == at {
                support::signal(std::process::id(), libc::SIGKILL);
            }
            Timestamp::from_millis(START)
        });
    }
    if fault == "connection" {
        let layout = layout.clone();
        let held = Mutex::new(None);
        host.store_clock = Arc::new(move || {
            held.lock()
                .expect("the connection lock")
                .get_or_insert_with(|| write_lock(&layout).expect("a write lock"));
            Timestamp::from_millis(START)
        });
    }
    if let Some(act) = behind {
        let (read, held) = (support::guarded_read(), Mutex::new(None));
        host.read_wait = Box::new(move |ended, within| {
            let mut held = held.lock().expect("the act's place");
            held.get_or_insert_with(|| act(&layout));
            read(ended, within)
        });
    }
    let status = tod::serve::entry(words, &dir, host, references, &client, names);
    std::process::exit(i32::from(status));
}

fn killed(stop: Stop<'_>) {
    if let Stop::Written(Status::Healthy) = stop {
        support::signal(std::process::id(), libc::SIGKILL);
    }
}

fn unsettled(layout: &Layout) -> Stops {
    let new = layout.health_new().to_path_buf();
    support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            std::fs::remove_file(&new).expect("the settled file ahead of its rename");
        }
    })
}

fn orphaned(layout: &Layout) -> Option<rusqlite::Connection> {
    let records = support::open_records(layout, &StoreClock::at(START));
    let (_, mut scope) = configured::registered(&records, &label(ALPHA));
    scope.parent = Some(configured::registered(&records, "intake").1.id);
    put(&records, Record::Scope(scope));
    None
}

fn store(layout: &Layout) -> rusqlite::Connection {
    let store = layout.data().join("records").join("store.db");
    rusqlite::Connection::open(store).expect("the case's connection")
}

fn damaged(layout: &Layout) -> Option<rusqlite::Connection> {
    let sql =
        "UPDATE record SET body = x'00' WHERE kind = 10 AND instr(key, CAST('intake' AS BLOB)) > 0";
    assert_eq!(
        store(layout).execute(sql, []),
        Ok(1),
        "the cursor of intake"
    );
    None
}

pub fn write_lock(layout: &Layout) -> Option<rusqlite::Connection> {
    let store = store(layout);
    let held = store.execute_batch("BEGIN IMMEDIATE");
    held.expect("the store's write lock");
    Some(store)
}

fn spawned(case: &Case, role: &str, words: &[&str]) -> support::Ran {
    support::spawn("projects::child", role, case.root(), words)
}

fn refused(case: &Case, role: &str, words: &[&str]) -> String {
    let ran = spawned(case, role, words);
    assert_eq!(ran.status.code(), Some(1), "{role}: {ran:?}");
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(!out.contains(tod::serve::STARTED), "no start: {out}");
    let line = String::from_utf8(ran.stderr).expect("UTF-8");
    let one = line.strip_suffix('\n').filter(|line| !line.contains('\n'));
    one.unwrap_or_else(|| panic!("one line: {line}")).to_owned()
}

fn at_records(case: &Case, found: &str) -> String {
    let records = case.layout().data().join(tod::stores::RECORDS);
    format!("stores: {}: {found}", records.display())
}

pub fn refuses(case: &Case, role: &str, found: &str) {
    let before = stood(case);
    let line = refused(case, role, &LINE);
    assert_eq!(line, format!("tod serve: {}", at_records(case, found)));
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"), "{role}: {found}");
    assert_eq!(stood(case), before, "{role}: {found}");
}

fn counts(rows: &Rows) -> (usize, usize) {
    let count = |kind| {
        let rows = rows.iter().flatten();
        rows.filter(|row| row.record().kind() == kind).count()
    };
    (count(RecordKind::Scope), count(RecordKind::SourceCursor))
}

fn pair(case: &Case, name: &str) -> (SourceCursor, Scope) {
    configured::registered(&opened(case), &label(name))
}

#[test]
fn a_fresh_root_gains_both_projects_ahead_of_the_settled_write_in_either_order_of_the_entries() {
    let texts = [both(), format!("{B} {A}")].map(|projects| {
        let case = Case::new("projects-fresh");
        let settled = served(&case, names(&projects));
        assert_eq!(counts(&settled), (4, 4), "{projects}");
        let records = opened(&case);
        let (_, root) = configured::registered(&records, "triage");
        let compartment = CompartmentId::of(root.id);
        let sink = DestinationId::new("private").expect("a destination");
        let own = Authority::empty().with_read(compartment);
        let own = own.with_publish(sink);
        let shares = [(ALPHA, 5_000_000_000), (BETA, 4_000_000_000)];
        let texts = shares.map(|(name, share)| {
            let (cursor, scope) = pair(&case, name);
            let budget = Budget::capped_at(Cost::from_billionths(share));
            assert_eq!((&scope.authority, scope.budget), (&own, budget));
            assert_eq!((scope.parent, scope.scope), (Some(root.id), scope.id));
            assert_eq!(scope.compartment, compartment);
            assert_eq!(scope.goal_version, root.goal_version);
            assert_eq!((cursor.scope, cursor.compartment), (scope.id, compartment));
            let aliases: Vec<_> = scope.aliases.iter().map(Alias::as_str).collect();
            assert_eq!(aliases, [name]);
            (scope.name, cursor.source)
        });
        case.finish();
        texts
    });
    assert_eq!(texts[0], texts[1], "the order of the entries is no input");
}

fn gained(before: &Rows, after: &Rows, added: usize) {
    let (before, after): (Vec<_>, Vec<_>) = (
        before.iter().flatten().collect(),
        after.iter().flatten().collect(),
    );
    assert_eq!(after.len(), before.len() + added);
    let moved = before.iter().filter(|row| !after.contains(row));
    assert_eq!(moved.count(), 1, "the scope of the triage root: {after:?}");
    let whole = |rows: Vec<&Versioned>| rows.into_iter().cloned().collect::<Vec<_>>();
    configured::caps_alone(&whole(before), &whole(after));
}

#[test]
fn a_standing_root_gains_the_projects_that_it_lacks_and_the_next_start_writes_no_row() {
    for (first, added) in [(names(A), 2), (configured::names(), 4)] {
        let case = Case::new("projects-standing");
        served(&case, first);
        let before = stood(&case).rows;
        let settled = served(&case, names(&both()));
        gained(&before, &settled, added);
        let before = stood(&case).rows;
        assert_eq!(counts(&before), (4, 4));
        assert_eq!(served(&case, names(&both())), before, "a second start");
        case.finish();
    }
}

#[test]
fn a_kill_at_the_gain_s_commit_leaves_none_of_it_or_all_and_the_next_start_writes_no_row() {
    use std::os::unix::process::ExitStatusExt;
    let twin = standing("projects-killed-twin", A);
    let (_, last) = clocked(&twin, usize::MAX);
    twin.finish();
    let case = standing("projects-killed", A);
    let before = stood(&case).rows;
    let ran = spawned(&case, &format!("killed at {last}|{}", both()), &LINE);
    assert_eq!(ran.status.signal(), Some(libc::SIGKILL), "{ran:?}");
    assert_eq!(stood(&case).rows, before, "ahead of the commit");
    let ran = spawned(&case, &format!("killed|{}", both()), &LINE);
    assert_eq!(ran.status.signal(), Some(libc::SIGKILL), "{ran:?}");
    assert_eq!(support::status(&case.layout()).0, "starting");
    let left = stood(&case).rows;
    gained(&before, &left, 2);
    assert_eq!(served(&case, names(&both())), left);
    assert_eq!(support::status(&case.layout()), support::healthy());
    case.finish();
}

#[test]
fn a_settled_write_that_fails_leaves_the_gain_whole() {
    let case = standing("projects-unsettled", A);
    let before = stood(&case).rows;
    let line = refused(&case, &format!("unsettled|{}", both()), &LINE);
    let health = case.layout().health().display().to_string();
    let opens = format!("tod serve: root: {health}: ");
    assert!(line.starts_with(&opens), "{line}");
    let left = stood(&case).rows;
    gained(&before, &left, 2);
    assert_eq!(served(&case, names(&both())), left);
    case.finish();
}

#[test]
fn a_gain_whose_commit_the_store_does_not_take_ends_the_start_and_the_next_start_gains() {
    let case = standing("projects-held", A);
    refuses(&case, &format!("store held|{}", both()), UNKNOWN);
    assert_eq!(counts(&served(&case, names(&both()))), (4, 4));
    case.finish();
}

/// On store-clock call `at` (counting from 1), a second handle rewrites the triage root's scope to simulate a
/// concurrent update.
fn clocked(case: &Case, at: usize) -> (u8, usize) {
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    let [calls, settled] = [0; 2].map(|count| Arc::new(AtomicUsize::new(count)));
    let (counted, last) = (Arc::clone(&calls), Arc::clone(&settled));
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy) = stop {
            last.store(counted.load(Ordering::SeqCst), Ordering::SeqCst);
        }
    });
    let stand_in = StandIn::serving(&support::keys());
    let mut host = support::host(&clock, support::done_at_first_wait(), stops);
    host.on_launch = configured::child("fixed");
    let read = clock.host();
    host.store_clock = Arc::new(move || {
        if calls.fetch_add(1, Ordering::SeqCst) + 1 == at {
            let records = support::open_records(&layout, &StoreClock::at(START));
            let (_, root) = configured::registered(&records, "triage");
            put(&records, Record::Scope(root));
        }
        read()
    });
    let names = names(&both());
    let status = configured::entry(case.root(), host, stand_in.program(), names);
    (status, settled.load(Ordering::SeqCst))
}

#[test]
fn a_gain_refused_for_a_row_that_moved_is_tried_once_and_the_next_start_gains() {
    let twin = standing("projects-moved-twin", A);
    let (status, last) = clocked(&twin, usize::MAX);
    assert_eq!((status, counts(&stood(&twin).rows)), (0, (4, 4)));
    twin.finish();
    let case = standing("projects-moved", A);
    assert_eq!(clocked(&case, last), (1, 0), "no settled write");
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    assert_eq!(counts(&stood(&case).rows), (3, 3), "no row of the gain");
    assert_eq!(counts(&served(&case, names(&both()))), (4, 4));
    case.finish();
}

#[test]
fn a_refused_text_of_the_name_ends_the_start_with_one_line_and_touches_no_path() {
    const KEYS: [&str; 10] = [
        "TOD_AGENT",
        "TOD_AGENT_ENV",
        "TOD_UNIT_WRAP",
        "TOD_MODEL",
        "TOD_SPEND_CAP",
        "TOD_MODEL_REGIONS",
        "TOD_REGION_UNITS",
        "TOD_PRICE_IN",
        "TOD_PRICE_OUT",
        "TOD_PROJECTS",
    ];
    let nine: Vec<_> = (0..9).map(|at| format!("acme/p{at}:1")).collect();
    let mut alone = Names::default();
    alone[9] = Some(A.into());
    let bare = crate::intake_paths::names;
    let rows = [
        (names("acme/alpha:1:Word"), "TOD_PROJECTS: outside its form"),
        (bare(&nine.join(" ")), "TOD_PROJECTS: more than 8 entries"),
        (
            bare("acme/alpha:1 acme/alpha:2"),
            "TOD_PROJECTS: one name twice",
        ),
        (
            bare("acme/alpha:5000000000 acme/beta:5000000001"),
            "TOD_PROJECTS: the shares sum to more than TOD_SPEND_CAP",
        ),
        (
            bare("acme/alpha:1:a acme/beta:1:b acme/gamma:1:a"),
            "TOD_PROJECTS: one path word twice",
        ),
        (
            bare("acme/alpha:1 acme/beta:1:b acme/gamma:1"),
            "TOD_PROJECTS: two entries with no path word",
        ),
        (alone, "TOD_AGENT: absent"),
    ];
    let standing = standing("projects-form-standing", A);
    let health = || std::fs::read(standing.layout().health()).expect("the health file");
    let before = (stood(&standing), health());
    for (names, found) in rows {
        let case = Case::new("projects-form");
        for root in [case.root(), standing.root()] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
            command.arg("serve").args(LINE).current_dir(root);
            for (key, value) in KEYS.into_iter().zip(names.clone()) {
                match value {
                    Some(value) => command.env(key, value),
                    None => command.env_remove(key),
                };
            }
            let ran = support::ran_with(command, "tod", "");
            let line = format!("tod serve: agent: {found}\n");
            assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
            assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        }
        assert_eq!(support::listing(case.root()), [], "{found}");
        case.finish();
        assert_eq!((stood(&standing), health()), before, "{found}");
    }
    standing.finish();
}

fn put(records: &SqliteStore, record: Record) {
    let row = records.get(&record.key()).expect("a read");
    let expect = row.map_or(Expect::Absent, |row| Expect::Version(row.version()));
    let planted = Transaction::new().put(record, expect);
    records.commit(planted).expect("the planted row");
}

/// `words` runs `tod status` and `tod replace-spool` over the stopped root and asserts that neither writes a health file.
fn words(case: &Case) -> [(Option<i32>, String); 2] {
    let layout = case.layout();
    std::fs::remove_file(layout.health()).expect("the health file is removed");
    let ran = ["status", "replace-spool"].map(|word| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command.arg(word).arg(layout.data());
        let ran = support::ran_with(command, word, "");
        let line = String::from_utf8(ran.stderr).expect("UTF-8");
        (ran.status.code(), line)
    });
    assert!(!layout.health().exists(), "a word writes no health file");
    ran
}

fn refused_everywhere(case: &Case, projects: &str, found: &str) {
    let before = stood(case);
    let line = at_records(case, found);
    let said = ["status", "replace-spool"].map(|word| {
        (
            Some(1),
            format!("tod {word}: the stores did not open: {line}\n"),
        )
    });
    assert_eq!(words(case), said, "{found}");
    assert_eq!(stood(case), before, "{found}");
    refuses(case, &format!("none|{projects}"), found);
}

#[test]
fn a_project_s_scope_that_no_cursor_names_ends_a_start_a_word_and_a_gain_and_writes_nothing() {
    for (list, gained, last) in [(A, both(), BETA), ("", A.to_owned(), ALPHA)] {
        let case = standing("projects-stray", &gained);
        let (_, mut root) = configured::registered(&opened(&case), "triage");
        root.budget = Budget::capped_at(Cost::from_billionths(CAP));
        put(&opened(&case), Record::Scope(root));
        let (cursor, scope) = pair(&case, last);
        let (cursor, scope) = (Key::SourceCursor(cursor.source), Key::Scope(scope.id));
        let ran = |sql: &str, key: &Key| {
            let sql = format!("{sql} WHERE kind = {} AND key = ?1", key.kind().code());
            let changed = store(&case.layout()).execute(&sql, [key.to_bytes()]);
            assert_eq!(changed, Ok(1), "{key:?} of {last}");
        };
        ran("DELETE FROM record", &cursor);
        refused_everywhere(&case, list, UNSOUND);
        let ports = InMemoryPorts::new(38).worker().ports();
        let (ids, before) = ((&*ports.clock, &*ports.entropy), stood(&case));
        let answer = gain(case.layout().data(), Cost::from_billionths(CAP), ids, &[]);
        assert_eq!(answer, Err(at_records(&case, UNSOUND)), "{list}");
        assert_eq!(stood(&case), before, "{list}");
        ran("UPDATE record SET body = x'00'", &scope);
        let found = at_records(&case, UNREAD);
        let unopened = |(_, line): (_, String)| line.ends_with(&format!("open: {found}\n"));
        assert_eq!(words(&case).map(unopened), [true; 2], "{last}");
        let line = refused(&case, &format!("none|{list}"), &LINE);
        assert_eq!(line, format!("tod serve: {found}"));
        let line = refused(&case, &format!("key|{list}"), &LINE);
        let landed = line == "tod serve: listener: the key reference: absent";
        assert_eq!(landed, list.is_empty(), "{line}");
        case.finish();
    }
}

fn other() -> ScopeId {
    ScopeId::mint(Timestamp::from_millis(START), 99).expect("an id")
}

fn aliases(names: &[&str]) -> AliasSet {
    let alias = |name: &&str| Alias::new(name).expect("an alias");
    AliasSet::new(names.iter().map(alias)).expect("an alias set")
}

type Change = fn(&mut SourceCursor, &mut Scope);

#[test]
fn a_project_whose_scope_or_cursor_differs_from_the_triage_root_s_ends_a_start_and_both_words() {
    let rows: [(&str, Change); 13] = [
        ("a zero cap", |_, scope| {
            scope.budget = Budget::capped_at(Cost::from_billionths(0));
        }),
        ("the scope's own id field", |_, scope| {
            scope.scope = scope.parent.expect("the triage root");
        }),
        ("the scope's compartment", |_, scope| {
            scope.compartment = CompartmentId::of(scope.id);
        }),
        ("the cursor's compartment", |cursor, scope| {
            cursor.compartment = CompartmentId::of(scope.id);
        }),
        ("a further publish id", |_, scope| {
            let another = DestinationId::new("another").expect("a destination");
            scope.authority = scope.authority.clone().with_publish(another);
        }),
        ("an empty publish set", |_, scope| {
            scope.authority = Authority::empty().with_read(scope.compartment);
        }),
        ("a further read grant", |_, scope| {
            let read = CompartmentId::of(other());
            scope.authority = scope.authority.clone().with_read(read);
        }),
        ("another goal version", |_, scope| {
            scope.goal_version = GoalVersion::INITIAL.successor().expect("a version");
        }),
        ("another scope name", |_, scope| {
            scope.name = ScopeName::new(&label("acme/gamma")).expect("a scope's name");
        }),
        ("no alias", |_, scope| scope.aliases = aliases(&[])),
        ("a second alias", |_, scope| {
            scope.aliases = aliases(&[ALPHA, BETA]);
        }),
        ("an alias of two parts more", |_, scope| {
            scope.aliases = aliases(&["/srv/tod/data"]);
        }),
        ("an alias with no owner", |_, scope| {
            scope.aliases = aliases(&["alpha"]);
        }),
    ];
    for (at, (changed, change)) in rows.into_iter().enumerate() {
        let case = standing("projects-planted", &both());
        let (mut cursor, mut scope) = pair(&case, [ALPHA, BETA][at % 2]);
        change(&mut cursor, &mut scope);
        let records = opened(&case);
        put(&records, Record::Scope(scope));
        put(&records, Record::SourceCursor(cursor));
        drop(records);
        println!("{changed}");
        refused_everywhere(&case, &both(), UNSOUND);
        case.finish();
    }
}

fn planted(case: &Case, at: u128, label: &str, name: &str) {
    let records = opened(case);
    let (mut cursor, mut scope) = configured::registered(&records, "triage");
    let root = scope.id;
    let id = ScopeId::mint(Timestamp::from_millis(START), at).expect("an id");
    let part = scope.budget.cap().billionths() - 1;
    scope.budget = Budget::capped_at(Cost::from_billionths(part));
    put(&records, Record::Scope(scope.clone()));
    (scope.id, scope.scope, scope.parent) = (id, id, Some(root));
    scope.name = ScopeName::new(label).expect("a scope's name");
    scope.aliases = aliases(&[name]);
    scope.budget = Budget::capped_at(Cost::from_billionths(1));
    cursor.source = SourceId::new(label).expect("a source");
    (cursor.scope, cursor.position) = (id, Position::START);
    put(&records, Record::Scope(scope));
    put(&records, Record::SourceCursor(cursor));
}

fn admitted(case: &Case) {
    let layout = case.layout();
    let lease = tod::stores::lock(layout.data()).expect("the root's lease");
    let judged = wire::judged(layout.data(), lease).map(drop);
    assert_eq!(judged, Ok(()));
}

fn crowded(case: &Case, further: std::ops::Range<u8>) {
    for at in further {
        let name = format!("acme/p{at}");
        planted(case, u128::from(at) + 1, &label(&name), &name);
    }
}

#[test]
fn a_ninth_and_a_tenth_project_end_a_start_and_both_words() {
    let case = standing("projects-crowded", A);
    crowded(&case, 0..7);
    admitted(&case);
    for at in 7..9 {
        crowded(&case, at..at + 1);
        refused_everywhere(&case, A, CROWDED);
    }
    case.finish();
    let case = standing("projects-full", A);
    crowded(&case, 0..7);
    let (mut cursor, _) = configured::registered(&opened(&case), "triage");
    cursor.source = SourceId::new("zeta").expect("a source");
    put(&opened(&case), Record::SourceCursor(cursor));
    refused_everywhere(&case, A, COUNT);
    case.finish();
}

fn judged_with_intake_used(case: &Case) -> tod::serve::setup::Opened {
    use tod_core::ports::intake::Intake;
    let layout = case.layout();
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's handle");
    let (mut cursor, _) = configured::registered(&opened(case), "intake");
    let at = spool.append(&cursor.source, &support::arrival("a"));
    cursor.position = at.expect("a delivery");
    spool.ack(&cursor.source, cursor.position).expect("the ack");
    put(&opened(case), Record::SourceCursor(cursor));
    drop(spool);
    let lease = tod::stores::lock(layout.data()).expect("the root's lease");
    wire::judged(layout.data(), lease).unwrap_or_else(|refusal| panic!("{refusal}"))
}

const ODD: &str = "p-\nodd";

fn odd(case: &Case) {
    planted(case, 1, &label("acme/odd"), "acme/odd");
    let (mut cursor, _) = pair(case, "acme/odd");
    cursor.source = SourceId::new(ODD).expect("a source");
    put(&opened(case), Record::SourceCursor(cursor));
}

#[test]
fn replace_refuses_projects_that_it_cannot_read_whole_and_makes_nothing() {
    type Plant = fn(&Case);
    let unread = format!("the positions of {} did not read: ", label(ALPHA));
    let ninth = format!("{CROWDED} found=-");
    let rows: [(&str, Plant, &str); 5] = [
        (
            "a project with two aliases",
            |case| {
                let (cursor, mut scope) = pair(case, ALPHA);
                scope.aliases = aliases(&[ALPHA, BETA]);
                put(&opened(case), Record::Scope(scope));
                let spool = case.layout().data().join(SPOOL);
                let spool = IntakeSpool::open(&spool).expect("the case's handle");
                let appended = spool.append(&cursor.source, &support::arrival("b"));
                appended.expect("an unacknowledged delivery");
            },
            "the stored projects did not read found=-",
        ),
        ("a ninth project", |case| crowded(case, 0..7), &ninth),
        (
            "a delivery of no project",
            |case| {
                let (mut cursor, _) = configured::registered(&opened(case), "triage");
                cursor.source = SourceId::new("zeta").expect("a source");
                let spool = case.layout().data().join(SPOOL);
                let spool = IntakeSpool::open(&spool).expect("the case's handle");
                let appended = spool.append(&cursor.source, &support::arrival("b"));
                appended.expect("an unacknowledged delivery");
                put(&opened(case), Record::SourceCursor(cursor));
            },
            "the stored projects did not read found=-",
        ),
        (
            "a delivery with no source row",
            |case| {
                let sql = "INSERT INTO delivery (source, position, key, kind, subjects, payload)
                           VALUES (?1, 1, x'6b', x'6b', x'', x'')";
                let own = support::spool_file(&case.layout());
                assert_eq!(own.execute(sql, [label(ALPHA).as_bytes()]), Ok(1));
            },
            &unread,
        ),
        (
            "a source that holds a line end",
            |case| {
                odd(case);
                let spool = case.layout().data().join(SPOOL);
                let spool = IntakeSpool::open(&spool).expect("the case's handle");
                let source = SourceId::new(ODD).expect("a source");
                let appended = spool.append(&source, &support::arrival("b"));
                appended.expect("an unacknowledged delivery");
            },
            r"deliveries of the spool's source p-\x0aodd are not acknowledged (acknowledged=",
        ),
    ];
    for (fault, plant, opens) in rows {
        let case = standing("projects-replace-direct", &both());
        let (opened, layout) = (judged_with_intake_used(&case), case.layout());
        plant(&case);
        let before = support::listing(layout.data());
        let now = Timestamp::from_millis(START + 2);
        let said = replace(layout.data(), opened, now, |_, _| panic!("an exchange"));
        let said = said.expect_err(fault);
        assert!(said.starts_with(opens), "{fault}: {said}");
        assert!(said.ends_with(" found=-"), "{fault}: {said}");
        assert!(!said.contains('\n'), "{fault}: {said}");
        assert_eq!(support::listing(layout.data()), before, "{fault}");
        case.finish();
    }
}

#[test]
fn replace_reports_one_line_a_project_where_a_stored_source_holds_a_line_end() {
    let case = standing("projects-replace-odd", A);
    let (opened, layout) = (judged_with_intake_used(&case), case.layout());
    odd(&case);
    let now = Timestamp::from_millis(START + 2);
    let said = replace(layout.data(), opened, now, tod_host_os::exchange::names);
    let said = said.expect("a replacement");
    let sources = said.lines().map(|line| line.split(' ').nth(1));
    let sources: BTreeSet<_> = sources.map(|own| own.expect("a source")).collect();
    let labels = [ALPHA, "acme/odd"].map(|name| format!("source={}", label(name)));
    let expected = ["source=intake", &labels[0], &labels[1], r"source=p-\x0aodd"];
    assert_eq!(sources, expected.into(), "{said}");
    assert_eq!(said.lines().count(), 4, "{said}");
    case.finish();
}

#[test]
fn replace_exchanges_the_spool_of_a_root_with_eight_projects() {
    let case = standing("projects-replace-eight", A);
    crowded(&case, 0..7);
    let (opened, layout) = (judged_with_intake_used(&case), case.layout());
    let inode = support::inode(&layout.data().join(SPOOL));
    let now = Timestamp::from_millis(START + 2);
    let said = replace(layout.data(), opened, now, tod_host_os::exchange::names);
    let said = said.expect("a replacement");
    assert_eq!(said.lines().count(), 9, "{said}");
    assert_ne!(support::inode(&layout.data().join(SPOOL)), inode);
    case.finish();
}

#[test]
fn a_third_cursor_whose_scope_is_no_child_of_the_triage_root_reads_the_landed_count_line() {
    type Parent = fn(&Case) -> ScopeId;
    let rows: [(&str, Parent); 3] = [
        ("the triage root", |case| {
            configured::registered(&opened(case), "triage").1.id
        }),
        ("the held root", |case| {
            configured::registered(&opened(case), "intake").1.id
        }),
        ("no stored row", |_| other()),
    ];
    for (named, scope) in rows {
        let case = standing("projects-third", A);
        let (mut cursor, _) = pair(&case, ALPHA);
        cursor.source = SourceId::new("zeta").expect("a source");
        cursor.scope = scope(&case);
        put(&opened(&case), Record::SourceCursor(cursor));
        println!("{named}");
        refused_everywhere(&case, A, COUNT);
        case.finish();
    }
    let case = standing("projects-grandchild", A);
    let (_, mut scope) = pair(&case, ALPHA);
    scope.parent = Some(configured::registered(&opened(&case), "intake").1.id);
    put(&opened(&case), Record::Scope(scope));
    refused_everywhere(&case, A, COUNT);
    case.finish();
}

#[test]
fn a_stored_project_that_the_configuration_lacks_or_gives_another_share_ends_a_start_alone() {
    let case = standing("projects-compared-both", &both());
    for (projects, entry) in [(B, A), (A, B)] {
        let found = format!("TOD_PROJECTS lacks {entry}, which the root holds");
        refuses(&case, &format!("none|{projects}"), &found);
    }
    let line = refused(&case, "none|", &LINE);
    let entries = line.strip_prefix(&format!(
        "tod serve: {}",
        at_records(&case, "TOD_PROJECTS lacks ")
    ));
    let entries = entries.and_then(|line| line.strip_suffix(", which the root holds"));
    let entries = entries.unwrap_or_else(|| panic!("{line}"));
    assert_eq!(entries.split(' ').collect::<BTreeSet<_>>(), [A, B].into());
    let before = stood(&case).rows;
    let bare = tod::serve::projects::judged(Some(entries.as_ref()), Cost::from_billionths(CAP));
    let found = "agent: TOD_PROJECTS: two entries with no path word";
    assert_eq!(bare, Err(found.to_owned()), "the printed entries");
    let worded = served(&case, names(entries));
    assert_eq!(
        worded, before,
        "the printed entries, the second with a word"
    );
    case.finish();
    let case = standing("projects-compared", A);
    admitted(&case);
    let lacks = "TOD_PROJECTS lacks acme/alpha:5000000000, which the root holds";
    let share = "the share of acme/alpha in TOD_PROJECTS differs from the stored cap, 5000000000";
    let rows = [
        ("", lacks),
        ("acme/alpha:5000000001", share),
        ("acme/alpha:4999999999", share),
    ];
    for (projects, found) in rows {
        refuses(&case, &format!("none|{projects}"), found);
    }
    let before = stood(&case).rows;
    assert_eq!(served(&case, names(A)), before, "the stored set serves");
    case.finish();
}

#[test]
fn a_stored_project_that_stops_reading_behind_the_check_ends_the_start_ahead_of_the_gain() {
    let case = standing("projects-orphaned", A);
    let line = refused(&case, "scope moved|acme/alpha:1 acme/beta:1", &LINE);
    assert_eq!(line, format!("tod serve: {}", at_records(&case, UNREAD)));
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    assert_eq!(counts(&stood(&case).rows), (3, 3), "no row of the gain");
    case.finish();
}

fn counted(case: &Case, sql: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM record WHERE {sql}");
    let count = store(&case.layout()).query_row(&sql, [], |row| row.get(0));
    count.expect("a count of rows")
}

#[test]
fn a_listing_that_fails_behind_the_check_ends_a_configured_start_alone() {
    let case = standing("projects-unlisted", A);
    let line = refused(&case, &format!("intake damaged|{}", both()), &LINE);
    assert_eq!(line, format!("tod serve: {}", at_records(&case, UNREAD)));
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    assert_eq!(counted(&case, "kind = 10"), 3, "no cursor of the gain");
    case.finish();
    let case = Case::new("projects-unconfigured");
    served(&case, Names::default());
    let ran = spawned(&case, "intake unread|", &LINE);
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(out.contains(tod::serve::STARTED), "{ran:?}");
    let damaged = counted(&case, "kind = 10 AND body = x'00'");
    assert_eq!(damaged, 1, "the cursor of intake");
    case.finish();
}

#[test]
fn the_word_status_lists_each_project_of_a_stopped_root_and_raises_its_alert() {
    let case = standing("projects-status", &both());
    let notes = || support::rows(&opened(&case), RecordKind::Note);
    assert_eq!(notes(), [], "no alert stands ahead of the word");
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("status").arg(case.layout().data());
    let ran = support::ran_with(command, "status", "");
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let out = String::from_utf8(ran.stdout).expect("UTF-8");
    for name in [ALPHA, BETA] {
        let label = label(name);
        let lines: Vec<_> = out.lines().filter(|line| line.contains(&label)).collect();
        let opens = [
            format!("source={label} state=stale "),
            format!("alert kind=stale subject={label} "),
            format!("spool source={label} "),
            format!("spend source={label} "),
        ];
        let mut pairs = lines.iter().zip(&opens);
        let opened = pairs.all(|(line, opens)| line.starts_with(opens));
        assert!(lines.len() == 4 && opened, "{out}");
    }
    let control = "alert kind=stale subject=triage ";
    assert!(out.lines().any(|line| line.starts_with(control)), "{out}");
    let sources = notes().into_iter().map(|row| match row {
        Record::Note(note) => note.sources,
        other => panic!("{other:?} under a note's key"),
    });
    let mut sources: Vec<_> = sources.collect();
    sources.sort_unstable();
    let mut keys = [&label(ALPHA), &label(BETA), "triage"]
        .map(|own| [Key::SourceCursor(SourceId::new(own).expect("a source"))]);
    keys.sort_unstable();
    assert_eq!(sources, keys, "one alert note a source");
    case.finish();
}

#[test]
fn a_stored_label_of_another_function_ends_a_start_alone() {
    let case = Case::new("projects-label");
    served(&case, configured::names());
    planted(&case, 1, &label("acme/Alpha"), ALPHA);
    admitted(&case);
    let found = "the stored label of acme/alpha, which TOD_PROJECTS names, is not this build's";
    refuses(&case, "none|acme/alpha:1", found);
    case.finish();
}

#[test]
fn a_project_s_cursor_that_the_spool_does_not_cover_ends_a_start_and_the_words() {
    let case = standing("projects-spool", &both());
    let last = stood(&case).positions[2].0.get();
    let above = last + 1;
    let found = format!("the stored cursor {above} stands past the last position {last}");
    unspooled(&case, ALPHA, above, &found);
    case.finish();
    let case = standing("projects-no-event", &both());
    let spool = IntakeSpool::open(&case.layout().data().join(SPOOL)).expect("the case's handle");
    let source = SourceId::new(&label(BETA)).expect("a source");
    let last = spool.append(&source, &support::arrival("a"));
    let last = last.expect("a delivery").get();
    drop(spool);
    let found =
        format!("the delivery at position {last}, under the stored cursor {last}, has no event");
    unspooled(&case, BETA, last, &found);
    case.finish();
}

fn unspooled(case: &Case, name: &str, position: u64, found: &str) {
    let (mut cursor, _) = pair(case, name);
    cursor.position = Position::new(position).expect("a position");
    put(&opened(case), Record::SourceCursor(cursor));
    refused_at_spool(case, found);
}

fn refused_at_spool(case: &Case, found: &str) {
    let before = stood(case);
    let spool = case.layout().data().join(SPOOL);
    let line = format!("spool: {}: {found}", spool.display());
    for ((code, said), word) in words(case).into_iter().zip(["status", "replace-spool"]) {
        assert_eq!(code, Some(1), "{said}");
        assert_eq!(
            said,
            format!("tod {word}: the stores did not open: {line}\n")
        );
    }
    let refused = refused(case, &format!("none|{}", both()), &LINE);
    assert_eq!(refused, format!("tod serve: {line}"));
    assert_eq!(support::status(&case.layout()), support::unhealthy("spool"));
    assert_eq!(stood(case), before);
}

fn spent(case: &Case, settled: u64, held: u64) {
    let records = opened(case);
    let (_, root) = configured::registered(&records, "triage");
    let at = Timestamp::from_millis(START);
    let mut spend = Spend::new(root.id, root.compartment, at);
    spend.settled = Cost::from_billionths(settled);
    let run = CorrelationId::mint(at, 5).expect("an id");
    let held = Cost::from_billionths(held);
    spend.holds.push(Hold::new(run, held, at));
    put(&records, Record::Spend(spend));
}

#[test]
fn a_gain_that_the_triage_root_s_spend_leaves_no_room_for_ends_the_start() {
    let case = standing("projects-spent", A);
    spent(&case, 20, 10);
    let over = "the shares of TOD_PROJECTS and the triage root's spend, 30, sum to more than its cap, 5000000000";
    refuses(
        &case,
        "none|acme/alpha:5000000000 acme/beta:4999999971",
        over,
    );
    let room = names("acme/alpha:5000000000 acme/beta:4999999970");
    assert_eq!(counts(&served(&case, room.clone())), (4, 4));
    spent(&case, 30, 0);
    let before = stood(&case).rows;
    assert_eq!(served(&case, room), before, "a start with nothing to gain");
    case.finish();
}

/// The address-space limit bounds how many listener threads fit their stacks.
#[cfg(target_pointer_width = "64")]
fn unwritten(case: &Case, stacks: usize) -> support::Ran {
    const STACK: usize = 1 << 30;
    let role = format!("none|{}", both());
    let child = support::rerun("projects::child", &role, case.root(), &LINE);
    let limit = format!("ulimit -v {} && exec \"$0\" \"$@\"", stacks * STACK / 1024);
    let mut limited = Command::new("/bin/sh");
    let given = child.get_envs();
    limited
        .args(["-c", &limit])
        .arg(child.get_program())
        .args(child.get_args())
        .envs(given.filter_map(|(name, value)| Some((name, value?))))
        .env("RUST_MIN_STACK", STACK.to_string())
        .current_dir(case.root());
    support::ran(limited, "projects")
}

#[test]
fn refused_listener_reads_and_credentials_leave_the_pending_project_out_of_the_store() {
    use support::{ANCHOR, CHAIN, KEY, answer};

    let case = standing("projects-listener", A);
    let before = stood(&case);
    let role = format!("none|{}", both());
    let keys = support::keys();
    let replies = [
        answer("SecureString", &keys.key_pem),
        answer("String", &keys.chain_pem),
        answer("String", &keys.front_pem),
    ];
    let issuer = keys
        .chain_pem
        .split_once("-----END CERTIFICATE-----\n")
        .expect("the issuer behind the leaf")
        .1;
    let clear = answer("String", &keys.key_pem);
    let mismatched = answer("SecureString", &keys.front_key_pem);
    let junk = answer("String", "no certificate");
    for (at, replacement, reason, found) in [
        (0, &*clear, "listener", "the key reference: clear"),
        (1, "\"text\"", "listener", "the chain reference: answer"),
        (2, "\"text\"", "gate", "the anchor reference: answer"),
        (2, &junk, "gate", "the trust anchor: Anchor"),
        (
            2,
            &answer("String", issuer),
            "gate",
            "the trust anchor: Anchor",
        ),
        (
            0,
            &mismatched,
            "listener",
            "the key and the chain's leaf: Key",
        ),
        (1, &junk, "listener", "the certificate chain: Chain"),
    ] {
        let mut stand_in = StandIn::new();
        let mut answers = replies.each_ref().map(String::as_str);
        answers[at] = replacement;
        for (reference, value) in [KEY, CHAIN, ANCHOR].into_iter().zip(answers) {
            stand_in.answer(reference, value);
        }
        let mut cmd = support::rerun("projects::child", &role, case.root(), &LINE);
        support::give(&mut cmd, &stand_in, &support::references());
        let ran = support::ran_with(cmd, found, "");
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert_eq!(
            String::from_utf8_lossy(&ran.stderr),
            format!("tod serve: {reason}: {found}\n")
        );
        assert_eq!(support::status(&case.layout()), support::unhealthy(reason));
        assert_eq!(stood(&case), before, "{found}");
    }
    assert_eq!(counts(&served(&case, names(&both()))), (4, 4));
    case.finish();
}

#[test]
fn each_landed_refusal_behind_the_open_of_the_stores_leaves_no_row_of_a_project() {
    let case = standing("projects-refused", A);
    let taken = std::net::TcpListener::bind("127.0.0.1:0").expect("a bound port");
    let port = taken.local_addr().expect("its address").port().to_string();
    let mut bound = LINE;
    bound[5] = &port;
    let both = both();
    let rows = [
        (
            "key",
            LINE,
            "listener: the key reference: absent",
            "listener",
        ),
        (
            "none",
            bound,
            &format!("listener: 127.0.0.1:{port}: Bind(AddrInUse)"),
            "listener",
        ),
        (
            "chain",
            LINE,
            "listener: the chain reference: absent",
            "listener",
        ),
        (
            "launcher",
            LINE,
            &format!(
                "stores: {}: TOD_AGENT: no unit under TOD_UNIT_WRAP shows its program",
                case.layout().tod().display()
            ),
            "stores",
        ),
        (
            "descriptor",
            LINE,
            "stores: the process's descriptors: ",
            "stores",
        ),
        ("cap", LINE, &at_records(&case, OTHER_CAP), "stores"),
    ];
    let before = stood(&case);
    for (fault, words, opens, reason) in rows {
        let line = refused(&case, &format!("{fault}|{both}"), &words);
        let found = line.strip_prefix("tod serve: ").unwrap_or(&line);
        assert!(found.starts_with(opens), "{fault}: {line}");
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy(reason), "{fault}");
        assert_eq!(stood(&case), before, "{fault}");
    }
    let layout = case.layout();
    let role = format!("none|{both}");
    let agent = layout.tod().join("agent");
    for (dir, reason) in [
        (layout.client().to_owned(), "listener"),
        (agent.clone(), "stores"),
        (agent.join("sessions"), "stores"),
        (agent.join("work"), "stores"),
        (agent.join("inputs"), "stores"),
        (agent.join("errors"), "stores"),
    ] {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::Permissions::from_mode;
        std::fs::set_permissions(&dir, mode(0o770)).expect("a group-writable directory");
        let line = refused(&case, &role, &LINE);
        assert!(
            line.starts_with(&format!("tod serve: {reason}: {}: ", dir.display())),
            "{line}"
        );
        assert_eq!(support::status(&layout), support::unhealthy(reason));
        assert_eq!(stood(&case), before, "{}", dir.display());
        std::fs::set_permissions(&dir, mode(0o700)).expect("the private directory");
    }
    #[cfg(target_pointer_width = "64")]
    for (stacks, error) in [
        (
            tod_listener_https::WORKERS - 3,
            "Spawn(WouldBlock)".to_owned(),
        ),
        (
            tod_listener_https::WORKERS + 2,
            std::io::Error::from_raw_os_error(libc::EAGAIN).to_string(),
        ),
    ] {
        let ran = unwritten(&case, stacks);
        let line = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        let (port, found) = line
            .strip_prefix("tod serve: listener: 127.0.0.1:")
            .and_then(|line| line.split_once(": "))
            .expect(&line);
        assert!(port.parse::<u16>().is_ok_and(|port| port != 0), "{line}");
        assert_eq!(found, format!("{error}\n"));
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy("listener"), "{error}");
        assert_eq!(stood(&case), before, "{error}");
    }
    assert_eq!(counts(&served(&case, names(&both))), (4, 4), "the control");
    case.finish();
}

#[test]
fn a_refused_connection_commit_leaves_the_pending_project_out_of_the_store() {
    let case = standing("projects-connection", A);
    let layout = case.layout();
    let both = both();
    let removed = store(&layout).execute(
        "DELETE FROM record WHERE kind = ?1 AND key = ?2",
        rusqlite::params![
            RecordKind::Connection.code(),
            tod::connections::TRACKER.id.as_bytes()
        ],
    );
    assert_eq!(removed, Ok(1), "the tracker connection");
    let before = stood(&case);
    let line = refused(&case, &format!("connection|{both}"), &LINE);
    let found = "the record store's commit of the connections returned an error";
    assert!(
        line.starts_with(&format!(
            "tod serve: connections: {}: {found}",
            layout.data().display()
        )),
        "{line}"
    );
    assert_eq!(support::status(&layout), support::unhealthy("connections"));
    assert_eq!(stood(&case), before, "connection admission");
    assert_eq!(counts(&served(&case, names(&both))), (4, 4), "the control");
    case.finish();
}

#[test]
fn replace_spool_retires_a_drained_project_only_spool() {
    project_replacement(false);
}

#[test]
fn replace_spool_keeps_a_spool_with_an_unacknowledged_project_delivery() {
    project_replacement(true);
}

fn project_replacement(pending: bool) {
    use tod_core::ports::intake::Intake;

    let case = standing("projects-replace", &both());
    let path = case.layout().data().join(SPOOL);
    let inode = support::inode(&path);
    let spool = IntakeSpool::open(&path).expect("the case's handle");
    let (mut cursor, _) = if pending {
        configured::registered(&opened(&case), "intake")
    } else {
        pair(&case, ALPHA)
    };
    cursor.position = spool
        .append(&cursor.source, &support::arrival("a"))
        .expect("a delivery");
    spool.ack(&cursor.source, cursor.position).expect("the ack");
    put(&opened(&case), Record::SourceCursor(cursor));
    let (beta, _) = pair(&case, BETA);
    if pending {
        spool
            .append(&beta.source, &support::arrival("b"))
            .expect("an unacknowledged delivery");
    }
    drop(spool);
    let pairs = [ALPHA, BETA].map(|name| pair(&case, name));
    let [_, (code, err)] = words(&case);
    if pending {
        let source = beta.source.as_str();
        assert_eq!(code, Some(1), "{err}");
        assert!(
            err.contains(&format!("source {source} are not acknowledged")),
            "{err}"
        );
        assert_eq!(support::inode(&path), inode);
    } else {
        assert_eq!(code, Some(0), "{err}");
        assert_ne!(support::inode(&path), inode);
        admitted(&case);
    }
    assert_eq!([ALPHA, BETA].map(|name| pair(&case, name)), pairs);
    case.finish();
}

#[test]
fn replace_spool_keeps_a_gained_root_s_spool_that_no_source_used() {
    let case = standing("projects-unused", &both());
    let path = case.layout().data().join(SPOOL);
    let inode = support::inode(&path);
    let [_, (code, err)] = words(&case);
    assert_eq!(code, Some(1), "{err}");
    let whole = "the spool's whole range is left (left=1048576); nothing is to replace";
    assert!(err.contains(whole), "{err}");
    assert_eq!(support::inode(&path), inode);
    case.finish();
}

#[test]
fn a_stored_project_that_the_name_lacks_ends_a_start_ahead_of_the_agent_s_directories() {
    use std::os::unix::fs::PermissionsExt;
    let case = standing("projects-compared-first", A);
    let work = case.layout().tod().join("agent").join("work");
    let mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&work, mode).expect("the directory's mode");
    };
    mode(0o770);
    let line = refused(&case, &format!("none|{A}"), &LINE);
    let opens = format!("tod serve: stores: {}: ", work.display());
    assert!(line.starts_with(&opens), "the control: {line}");
    let lacks = format!("TOD_PROJECTS lacks {A}, which the root holds");
    refuses(&case, &format!("none|{B}"), &lacks);
    mode(0o700);
    case.finish();
}

#[test]
fn a_gain_on_a_stopped_root_refuses_a_link_a_mark_and_a_cursor_past_the_spool() {
    let case = standing("projects-gain", A);
    let (layout, link) = (case.layout(), case.root().join("link"));
    let data = layout.data();
    std::os::unix::fs::symlink(data, &link).expect("a link to data");
    let ports = InMemoryPorts::new(605).worker().ports();
    let list =
        judged(Some(worded(&both()).as_ref()), Cost::from_billionths(CAP)).expect("both projects");
    let whole = Cost::from_billionths(CAP);
    let gain = |data: &Path| gain(data, whole, (&*ports.clock, &*ports.entropy), &list);
    let refuses = |data: &Path, found: String| {
        let before = stood(&case);
        assert_eq!(gain(data), Err(found), "{}", data.display());
        assert_eq!(stood(&case), before, "{}", data.display());
    };
    for spelled in ["", "/", "/."] {
        let path = format!("{}{spelled}", link.display());
        let found = format!("stores: {}: a link", link.display());
        refuses(Path::new(&path), found);
    }
    for (above, path) in [(layout.tod(), data), (case.root(), &link)] {
        let mark = above.join("restoring");
        std::fs::write(&mark, "").expect("the mark of a restore");
        let found = format!(
            "stores: {}: the mark of a root under restore",
            mark.display()
        );
        refuses(path, found.clone());
        if path == data {
            let lease = tod::stores::lock(data).expect("the root's lease");
            assert_eq!(gain(&link), Err(found), "a mark beside the link's target");
            drop(lease);
        }
        std::fs::remove_file(&mark).expect("the mark is removed");
    }
    let (triage, _) = configured::registered(&opened(&case), "triage");
    let last = stood(&case).positions[1].0.get();
    let mut past = triage.clone();
    past.position = Position::new(last + 1).expect("a position");
    put(&opened(&case), Record::SourceCursor(past));
    let (spool, above) = (data.join(SPOOL), last + 1);
    refuses(
        data,
        format!(
            "spool: {}: the stored cursor {above} stands past the last position {last}",
            spool.display()
        ),
    );
    put(&opened(&case), Record::SourceCursor(triage));
    assert_eq!(gain(data), Ok(()), "the directory itself");
    assert_eq!(counts(&stood(&case).rows), (4, 4));
    case.finish();
}

#[test]
fn a_gain_on_a_stopped_root_writes_nothing_where_its_whole_is_not_the_sum_of_the_stored_caps() {
    let case = standing("projects-gain-whole", A);
    let ports = InMemoryPorts::new(790).worker().ports();
    let ids = (&*ports.clock, &*ports.entropy);
    let cost = Cost::from_billionths;
    let list = judged(Some(worded(&both()).as_ref()), cost(CAP)).expect("both projects");
    let refused = |case: &Case, whole: u64, found: &str| {
        let main = case.layout().data().join("records/store.db");
        run_keeping(&main, "UPDATE record SET kind = kind");
        let laid = Laid::of(case);
        assert!(laid.logs().iter().any(|(_, length)| *length > 32));
        let answer = gain(case.layout().data(), cost(whole), ids, &list);
        assert_eq!(answer, Err(found.to_owned()));
        laid.stands(found);
    };
    let bare = Case::new("projects-gain-bare");
    assert!(spawned(&bare, "none|", &LINE).status.success());
    let (_, root) = configured::registered(&opened(&bare), "triage");
    let (elsewhere, at) = (CompartmentId::of(other()), Timestamp::from_millis(START));
    let row = Spend::new(root.id, elsewhere, at);
    put(&opened(&bare), Record::Spend(row));
    refused(&bare, CAP, UNREAD);
    bare.finish();
    let refuses = |whole, found: &str| refused(&case, whole, found);
    refuses(CAP + 1, OTHER_CAP);
    let (_, root) = configured::registered(&opened(&case), "triage");
    let mut earlier = root.clone();
    earlier.budget = Budget::capped_at(cost(CAP));
    put(&opened(&case), Record::Scope(earlier));
    let sum = OTHER_CAP.replace("shares, 10000000000;", "shares, 15000000000;");
    refuses(CAP, &sum.replace("10000000001", "10000000000"));
    put(&opened(&case), Record::Scope(root));
    assert_eq!(gain(case.layout().data(), cost(CAP), ids, &list), Ok(()));
    spent(&case, CAP, 0);
    let above = "a root with projects serves no scope above its cap: the triage root holds a spend with its reserved sum of 10000000000 over a cap of 1000000000";
    refuses(CAP, above);
    case.finish();
}

#[test]
fn disjoint_public_gains_share_the_data_directory_lease() {
    configured::close_inherited();
    let case = Case::new("disjoint-gains");
    let layout = case.layout();
    let mut names = configured::names();
    names[4] = Some("100".into());
    let service = configured::wired(&case, names, Arc::new(std::convert::identity))
        .expect("the configured root");
    let ports = InMemoryPorts::new(612).worker().ports();
    let ids = (&*ports.clock, &*ports.entropy);
    let list = |text: &str| {
        judged(Some(text.as_ref()), Cost::from_billionths(100)).expect("a list in its form")
    };
    let whole = Cost::from_billionths(100);
    let run = |text: &str| gain(layout.data(), whole, ids, &list(text));
    let alpha = "acme/alpha:60";
    let beta = "acme/beta:60";
    assert_eq!(
        run(alpha),
        Err("the project's data directory could not be locked".into())
    );
    drop(service);
    assert_eq!(run(beta), Ok(()));
    let mut duplicate = list(beta);
    duplicate.extend(list("acme/beta:1"));
    for _ in 0..2 {
        assert_eq!(
            gain(layout.data(), whole, ids, &duplicate),
            Err("TOD_PROJECTS: one name twice".into())
        );
        duplicate.reverse();
    }
    assert_eq!(
        run(alpha),
        Err("TOD_PROJECTS lacks acme/beta:60, which the root holds".into())
    );
    let store = opened(&case);
    for (name, present) in [(ALPHA, false), (BETA, true)] {
        let key = Key::SourceCursor(SourceId::new(&label(name)).expect("a source"));
        assert_eq!(store.get(&key).expect("a read").is_some(), present);
    }
    drop(store);
    case.finish();
}

#[test]
fn a_project_whose_alias_holds_a_space_ends_a_start_and_both_words() {
    let case = standing("projects-spaced", &both());
    let (_, mut scope) = pair(&case, ALPHA);
    scope.aliases = aliases(&["acme/al pha"]);
    put(&opened(&case), Record::Scope(scope));
    refused_everywhere(&case, &both(), UNSOUND);
    case.finish();
}

#[test]
fn a_stored_cap_that_differs_ends_a_start_ahead_of_the_comparison_with_the_name() {
    let case = standing("projects-cap-first", A);
    refuses(&case, &format!("cap|{B}"), OTHER_CAP);
    let unset = OTHER_CAP.replace("it is 10000000001", "it is unset");
    refuses(&case, "unset|", &unset);
    case.finish();
}

#[test]
fn a_ninth_project_ends_a_start_and_both_words_ahead_of_a_project_that_differs() {
    let case = standing("projects-crowded-first", A);
    crowded(&case, 0..8);
    let (_, mut scope) = pair(&case, ALPHA);
    scope.goal_version = GoalVersion::INITIAL.successor().expect("a version");
    put(&opened(&case), Record::Scope(scope));
    refused_everywhere(&case, A, CROWDED);
    case.finish();
}

#[test]
fn a_project_that_differs_ends_a_start_and_both_words_ahead_of_its_cursor_past_the_spool() {
    let case = standing("projects-differs-first", &both());
    past_the_spool(&case, &label(ALPHA), 2);
    refused_everywhere(&case, &both(), UNSOUND);
    case.finish();
}

fn past_the_spool(case: &Case, source: &str, at: usize) -> String {
    let last = stood(case).positions[at].0.get();
    let records = opened(case);
    let (_, mut scope) = configured::registered(&records, &label(ALPHA));
    scope.goal_version = GoalVersion::INITIAL.successor().expect("a version");
    let (mut cursor, _) = configured::registered(&records, source);
    cursor.position = Position::new(last + 1).expect("a position");
    put(&records, Record::Scope(scope));
    put(&records, Record::SourceCursor(cursor));
    let above = last + 1;
    format!("the stored cursor {above} stands past the last position {last}")
}

#[test]
fn a_triage_cursor_past_the_spool_ends_a_start_and_both_words_ahead_of_a_project_that_differs() {
    let case = standing("projects-triage-first", &both());
    let (cursor, mut scope) = configured::registered(&opened(&case), "triage");
    let found = past_the_spool(&case, "triage", 1);
    refused_at_spool(&case, &found);
    let another = DestinationId::new("another").expect("a destination");
    scope.authority = scope.authority.clone().with_publish(another);
    put(&opened(&case), Record::SourceCursor(cursor));
    put(&opened(&case), Record::Scope(scope));
    let found = "the registration names another compartment, grant or publish set";
    refused_everywhere(&case, &both(), found);
    case.finish();
}

#[test]
fn a_project_that_differs_ends_a_start_and_both_words_between_intake_s_cursor_and_its_grant() {
    let case = standing("projects-intake-last", &both());
    let (cursor, mut scope) = configured::registered(&opened(&case), "intake");
    let found = past_the_spool(&case, "intake", 0);
    refused_at_spool(&case, &found);
    let another = DestinationId::new("another").expect("a destination");
    scope.authority = scope.authority.clone().with_publish(another);
    put(&opened(&case), Record::SourceCursor(cursor));
    put(&opened(&case), Record::Scope(scope));
    refused_everywhere(&case, &both(), UNSOUND);
    case.finish();
}
