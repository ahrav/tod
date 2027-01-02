#[path = "../service/kept_files.rs"]
pub mod kept_files;

use std::ffi::OsString;
use std::fs::DirBuilder;
use std::os::fd::AsRawFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once, OnceLock};

use tod::serve::Host;
use tod::serve::agent::Names;
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::serve::projects::label;
use tod::serve::replace::{replace, replaceable};
use tod::serve::run::Woke;
use tod::serve::setup::Handles;
use tod::serve::stop::Stop;
use tod::serve::wire;
use tod::stores::{BLOBS, RECORDS};
use tod_core::ports::intake::Intake;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    Alias, AliasSet, Budget, Cost, GoalVersion, Key, Position, Scope, SourceId, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

use crate::configured::{self, CAP};
use crate::support::{self, Case, LINE, Ran, START, StoreClock};
use kept_files::{Laid, close_keeping, files, killed_at_its_first_wait, lay, run_keeping, word};

/// The base of the spool that a first start at the store time `START` makes.
const BASE: u64 = START << 20;
const OTHER_CAP: &str = "TOD_SPEND_CAP is unset or differs from the stored triage cap, ";
const ALPHA: &str = "acme/alpha:5000000000";
const BETA: &str = "acme/beta:4000000000";
const OTHER_BETA: &str = "acme/beta:3999999999";
const SHARE: &str =
    "the share of acme/beta in TOD_PROJECTS differs from the stored cap, 4000000000";

/// `w1` is the second project's path word.
fn with_projects(projects: &str) -> Names {
    let mut names = configured::names();
    names[9] = Some(format!("{projects}:w1").into());
    names
}

fn both() -> String {
    format!("{ALPHA} {BETA}")
}

fn stored_order() -> String {
    let mut stored = [("acme/alpha", ALPHA), ("acme/beta", BETA)];
    stored.sort_by_key(|(name, _)| label(name));
    stored.map(|(_, entry)| entry).join(" ")
}

fn here() -> PathBuf {
    std::env::current_dir().expect("the child's working directory")
}

fn ended(words: Vec<OsString>, mut host: Host, names: Names) -> u8 {
    configured::close_inherited();
    let (references, client) = support::given();
    host.on_launch = configured::child("fixed");
    tod::serve::entry(words, &here(), host, references, &client, names)
}

/// The configured service of a life that `killed_at_its_first_wait` ends.
#[test]
fn child() {
    waits(configured::names());
}

#[test]
fn child_with_both_projects() {
    waits(with_projects(&both()));
}

fn waits(names: Names) {
    let Some((_, words)) = support::role() else {
        return;
    };
    let wait = Box::new(|_| {
        println!("\n@waiting");
        let (mut input, mut sink) = (std::io::stdin().lock(), std::io::sink());
        std::io::copy(&mut input, &mut sink).expect("the parent closes its input");
        Woke::Done
    });
    let host = support::host(&StoreClock::at(START), wait, support::no_stops());
    std::process::exit(i32::from(ended(words, host, names)));
}

fn started(case: &Case, names: Names) -> bool {
    configured::close_inherited();
    configured::wired(case, names, configured::child("fixed")).is_some()
}

fn part(case: &Case, part: &str) -> PathBuf {
    case.layout().data().join(part)
}

fn triage() -> SourceId {
    SourceId::new("triage").expect("a source")
}

fn killed_life(case: &Case, ids: &[&str]) {
    life(
        "refused_root::child",
        case,
        &[triage(), support::source()],
        ids,
    );
}

fn life(child: &str, case: &Case, sources: &[SourceId], ids: &[&str]) {
    let spool = IntakeSpool::open(&part(case, SPOOL)).expect("the case's handle");
    for id in ids {
        for source in sources {
            let last = spool.append(source, &support::arrival(id));
            last.expect("a delivery");
        }
    }
    drop(spool);
    killed_at_its_first_wait(child, case);
}

/// The first configured start creates the root. The service ingests one delivery per source before SIGKILL terminates it.
fn killed(name: &str) -> Case {
    let case = Case::new(name);
    assert!(started(&case, configured::names()), "a first start");
    killed_life(&case, &["a"]);
    case
}

fn laid(case: &Case) -> Laid {
    let laid = Laid::of(case);
    let logs = laid.logs();
    let framed = logs.iter().filter(|(_, length)| *length > 32).count();
    assert_eq!((logs.len(), framed), (4, 4), "{logs:?}");
    laid
}

fn child_start(case: &Case, role: &str) -> Ran {
    support::spawn("root::child", role, case.root(), &LINE)
}

#[test]
fn k1t_a_root_of_two_lives_is_refused_by_its_triage_positions_and_keeps_each_file() {
    let above = format!(
        "the acknowledged position {} stands above the stored cursor {}",
        BASE + 3,
        BASE + 1
    );
    let past = format!(
        "the stored cursor {} stands past the last position {}",
        BASE + 3,
        BASE + 1
    );
    for (older, found) in [(RECORDS, above), (SPOOL, past)] {
        let case = killed("refused-triage-lives");
        let kept = files(&part(&case, older));
        life("refused_root::child", &case, &[triage()], &["b", "c"]);
        lay(&kept);
        frame_each_log(&case);
        let laid = laid(&case);
        let line = format!("spool: {}: {found}", part(&case, SPOOL).display());
        laid.refuses_the_words(&line);
        let start =
            || crate::root::started(&case, configured::names(), support::no_stops(), vec![]);
        laid.refuses_in_process(&case, &line, start);
        laid.refuses_two_starts(&case, &line, || child_start(&case, "configured"));
        case.finish();
    }
}

/// Stopping the child at its first wait leaves all 1,048,576 spool positions available.
fn unused(name: &str) -> Case {
    let case = Case::new(name);
    killed_at_its_first_wait("refused_root::child", &case);
    frame_each_log(&case);
    case
}

fn frame_each_log(case: &Case) {
    for (log, _) in Laid::of(case).logs() {
        let main = log.to_str().and_then(|name| name.strip_suffix("-wal"));
        let spool = log.starts_with(part(case, SPOOL));
        let table = if spool { "base" } else { "meta" };
        let same_value = format!("UPDATE {table} SET id = id");
        let framed = run_keeping(main.expect("a UTF-8 name").as_ref(), &same_value);
        assert_eq!(framed, 1, "{table}");
    }
}

fn unacknowledged(source: &str) -> Case {
    undrained(killed("refused-replacement"), source)
}

fn undrained(case: Case, source: &str) -> Case {
    let dir = part(&case, SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let source = SourceId::new(source).expect("a source");
    let last = spool.append(&source, &support::arrival("b"));
    last.expect("a delivery");
    close_keeping(&dir, spool);
    case
}

fn replace_spool_ends_with(case: Case, line: &str) {
    let ran = laid(&case).around(line, || word("replace-spool", case.layout().data()));
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert!(ran.stdout.is_empty(), "{ran:?}");
    let line = format!("tod replace-spool: {line}\n");
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    case.finish();
}

#[test]
fn replace_spool_refused_by_an_unacknowledged_delivery_of_triage_keeps_each_file() {
    let (acked, last) = (BASE + 1, BASE + 2);
    let line = format!(
        "deliveries of the spool's source triage are not acknowledged (acknowledged={acked} last={last}); \
         run the configured service to acknowledge the deliveries, stop it, and retry replace-spool found=-"
    );
    replace_spool_ends_with(unacknowledged("triage"), &line);
}

#[test]
fn replace_spool_refused_by_an_unacknowledged_delivery_of_intake_keeps_each_file() {
    let (acked, last) = (BASE + 1, BASE + 2);
    let line = format!(
        "1 deliveries of the spool are not acknowledged (acknowledged={acked} last={last}); start the \
         service, stop it once it has taken the spool in and tod status reads unread=0, and say the word \
         again found=-"
    );
    replace_spool_ends_with(unacknowledged("intake"), &line);
}

#[test]
fn replace_spool_refused_by_a_whole_range_keeps_each_file() {
    let line = "the spool's whole range is left (left=1048576); nothing is to replace found=-";
    replace_spool_ends_with(unused("refused-whole-range"), line);
}

#[test]
fn a_replacement_refused_by_a_taken_retired_name_keeps_each_file() {
    let case = killed("refused-retired-name");
    let root = case.layout().data().to_path_buf();
    let name = format!("spool-retired-{}", START + 2);
    std::fs::write(root.join(&name), "kept").expect("an entry at the retired name");
    let now = Timestamp::from_millis(START + 2);
    let answer = laid(&case).around("a taken retired name", || {
        let lease = tod::stores::lock(&root).expect("the root's lease");
        let judge = |handles: Handles<'_>| replaceable(&root, handles, now);
        let opened = wire::judged_where(&root, lease, judge).expect("a root that opens");
        replace(&root, opened, now, |_, _| panic!("an exchange"))
    });
    let text = format!("an entry stands at {name}; nothing was made found={name}");
    assert_eq!(answer, Err(text));
    case.finish();
}

#[test]
fn replace_spool_over_a_spool_that_triage_alone_used_empties_each_log() {
    let case = unused("passed-triage-alone");
    let spool = IntakeSpool::open(&part(&case, SPOOL)).expect("the case's handle");
    let triage = SourceId::new("triage").expect("a source");
    let last = spool.append(&triage, &support::arrival("a"));
    last.expect("a delivery");
    drop(spool);
    killed_at_its_first_wait("refused_root::child", &case);
    let held = Laid::of(&case);
    assert!(held.logs().iter().any(|(_, length)| *length > 32));
    let ran = word("replace-spool", case.layout().data());
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let left = Laid::of(&case);
    let logs = left.logs();
    assert!(logs.iter().all(|(_, length)| *length == 0), "{logs:?}");
    case.finish();
}

fn refused_by_the_cap(case: &Case, role: &str) {
    std::fs::write(part(case, SINK), br#"{"key":"torn"#).expect("a part line");
    let line = format!(
        "stores: {}: {OTHER_CAP}{CAP}",
        part(case, RECORDS).display()
    );
    laid(case).refuses_two_starts(case, &line, || child_start(case, role));
}

fn connections(case: &Case) -> usize {
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    support::rows(&records, RecordKind::Connection).len()
}

fn without_connections(name: &str) -> Case {
    let case = killed(name);
    remove_connections(&case);
    case
}

fn remove_connections(case: &Case) {
    let main = part(case, RECORDS).join(tod_store_sqlite::FILE_NAME);
    let sql = format!(
        "DELETE FROM record WHERE kind = {}",
        RecordKind::Connection.code()
    );
    assert_eq!(run_keeping(&main, &sql), 2, "the two connection rows");
}

#[test]
fn k5_a_start_under_another_cap_stores_no_connection_row() {
    let case = without_connections("refused-other-cap");
    refused_by_the_cap(&case, "another cap");
    assert_eq!(connections(&case), 0);
    case.finish();
}

#[test]
fn a_start_with_no_key_reference_has_stored_the_connection_rows_and_raised_the_level() {
    let case = without_connections("refused-key");
    let main = part(&case, RECORDS).join(tod_store_sqlite::FILE_NAME);
    let lowered = run_keeping(&main, "UPDATE meta SET form_level = 2");
    assert_eq!(lowered, 1, "the meta row");
    laid(&case);
    let mut command = support::rerun("root::child", "configured", case.root(), &LINE);
    let mut references = support::references();
    references.key = None;
    let stand_in = support::StandIn::serving(&support::keys());
    support::give(&mut command, &stand_in, &references);
    let ran = support::ran_with(command, "configured", "");
    let line = "tod serve: listener: the key reference: absent\n";
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    let left = Laid::of(&case);
    let logs = left.logs();
    assert!(logs.iter().all(|(_, length)| *length == 0), "{logs:?}");
    let store = rusqlite::Connection::open(main).expect("a connection of the case");
    let read = |sql: &str| store.query_row(sql, [], |row| row.get::<_, i64>(0));
    let level = read("SELECT form_level FROM meta");
    assert_eq!(
        level.map(i64::cast_unsigned),
        Ok(tod_core::records::FORM_LEVEL.get())
    );
    drop(store);
    assert_eq!(connections(&case), 2);
    case.finish();
}

#[test]
fn a_start_by_both_that_a_read_of_the_agent_refuses_keeps_each_file() {
    let case = without_connections("refused-agent-read");
    let main = part(&case, RECORDS).join(tod_store_sqlite::FILE_NAME);
    let lowered = run_keeping(&main, "UPDATE meta SET form_level = 2");
    assert_eq!(lowered, 1, "the meta row");
    std::fs::write(part(&case, SINK), br#"{"key":"torn"#).expect("a part line");
    let laid = laid(&case);
    configured::close_inherited();
    let refused = |line: &str, names: Names| {
        laid.refuses_in_process(&case, line, || {
            let wired = configured::wired(&case, names, configured::child("fixed"));
            u8::from(wired.is_none())
        });
    };
    let mut unseen = configured::both();
    unseen[0] = Some("/run/none/agent".into());
    let tod = case.layout().tod().display().to_string();
    let found = "TOD_AGENT: no unit under TOD_UNIT_WRAP shows its program";
    refused(&format!("stores: {tod}: {found}"), unseen);
    let null = std::fs::File::open("/dev/null").expect("the null device");
    configured::across_exec(null.as_raw_fd(), true);
    let found = format!(
        "stores: the process's descriptors: descriptor {} is open with close-on-exec clear, and a child would hold it",
        null.as_raw_fd()
    );
    refused(&found, configured::both());
    drop(null);
    assert!(started(&case, configured::both()));
    assert_eq!(connections(&case), 2);
    case.finish();
}

/// A start by both that a read of the agent refuses leaves a pending layout step of the records unrun.
#[test]
fn a_start_by_both_that_a_read_of_the_agent_refuses_runs_no_layout_step() {
    let (case, mut unseen) = (killed("refused-agent-layout"), configured::both());
    kept_files::step_back(&part(&case, RECORDS).join(tod_store_sqlite::FILE_NAME));
    unseen[0] = Some("/run/none/agent".into());
    laid(&case).around("a start", || assert!(!started(&case, unseen)));
    case.finish();
}

#[test]
fn k11_a_start_with_no_configuration_keeps_each_file_of_a_configured_root() {
    let case = killed("refused-unconfigured");
    refused_by_the_cap(&case, "unconfigured");
    case.finish();
}

#[test]
fn k11_a_start_with_no_configuration_is_refused_by_the_cap_ahead_of_a_sink_that_does_not_open() {
    let case = killed("refused-cap-sink");
    let sink = part(&case, SINK);
    std::fs::write(&sink, br#"{"key":"torn"#).expect("a part line");
    let line = format!(
        "stores: {}: {OTHER_CAP}{CAP}",
        part(&case, RECORDS).display()
    );
    let mut laid = laid(&case);
    laid.masked = Some((sink, 0o400));
    laid.refuses_two_starts(&case, &line, || child_start(&case, "unconfigured"));
    case.finish();
}

#[test]
fn k11_a_configured_start_keeps_each_file_of_a_root_of_intake_alone() {
    let case = Case::new("refused-intake-alone");
    assert!(started(&case, Names::default()), "a first start");
    let main = part(&case, RECORDS).join(tod_store_sqlite::FILE_NAME);
    let lowered = run_keeping(&main, "UPDATE meta SET form_level = 2");
    assert_eq!(lowered, 1, "the meta row");
    std::fs::write(part(&case, SINK), br#"{"key":"torn"#).expect("a part line");
    let found = "the root holds intake alone, and a configured service needs a fresh root";
    let line = format!("stores: {}: {found}", part(&case, RECORDS).display());
    let laid = Laid::of(&case);
    laid.refuses_two_starts(&case, &line, || child_start(&case, "configured"));
    case.finish();
}

#[test]
fn k5_a_start_that_the_sink_refuses_stores_no_connection_row() {
    let case = without_connections("refused-sink-rows");
    let sink = part(&case, SINK);
    let found = "the destination file could not be opened: Permission denied (os error 13)";
    let line = format!("sink: {}: {found}", sink.display());
    let mut laid = laid(&case);
    laid.masked = Some((sink, 0o400));
    laid.refuses_two_starts(&case, &line, || child_start(&case, "configured"));
    assert_eq!(connections(&case), 0);
    case.finish();
}

fn killed_with_projects(name: &str) -> Case {
    let (case, child) = (Case::new(name), "refused_root::child_with_both_projects");
    killed_at_its_first_wait(child, &case);
    life(child, &case, &[triage(), support::source()], &["a"]);
    remove_connections(&case);
    std::fs::write(part(&case, SINK), br#"{"key":"torn"#).expect("a part line");
    case
}

fn start_with(case: &Case, projects: &str) -> Ran {
    child_of_projects(case, &format!("none|{projects}"))
}

fn child_of_projects(case: &Case, role: &str) -> Ran {
    support::spawn("projects::child", role, case.root(), &LINE)
}

fn refused_by_a_project(case: &Case, projects: &str, found: &str) {
    let line = format!("stores: {}: {found}", part(case, RECORDS).display());
    laid(case).refuses_two_starts(case, &line, || start_with(case, projects));
}

fn serves(case: &Case, projects: &str) {
    let ran = start_with(case, projects);
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    assert_eq!(support::status(&case.layout()), support::healthy());
    assert_eq!(connections(case), 2);
}

fn rescoped(records: &SqliteStore, change: impl FnOnce(&mut Scope)) {
    let (_, mut scope) = configured::registered(records, &label("acme/beta"));
    change(&mut scope);
    let row = records.get(&Key::Scope(scope.id)).expect("a read");
    let version = row.expect("the scope").version();
    let planted = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
    records.commit(planted).expect("the planted scope");
}

fn replanted(case: &Case, change: impl FnOnce(&mut Scope)) {
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    rescoped(&records, change);
    close_keeping(&part(case, RECORDS), records);
}

#[test]
fn a_start_refused_by_a_project_s_share_keeps_each_file() {
    let case = killed_with_projects("refused-share");
    refused_by_a_project(&case, &format!("{ALPHA} {OTHER_BETA}"), SHARE);
    serves(&case, &both());
    case.finish();
}

#[test]
fn a_start_that_lacks_a_stored_project_keeps_each_file() {
    let case = killed_with_projects("refused-lacking");
    let stored = stored_order();
    for (projects, lacking) in [(ALPHA, BETA), ("", &stored)] {
        let found = format!("TOD_PROJECTS lacks {lacking}, which the root holds");
        refused_by_a_project(&case, projects, &found);
    }
    serves(&case, &both());
    case.finish();
}

fn aliased(scope: &mut Scope, name: &str) {
    let alias = Alias::new(name).expect("an alias");
    scope.aliases = AliasSet::new([alias]).expect("one alias");
}

#[test]
fn a_start_refused_by_the_label_of_another_build_keeps_each_file() {
    let case = killed_with_projects("refused-label");
    replanted(&case, |scope| aliased(scope, "acme/Beta"));
    let found = "the stored label of acme/Beta, which TOD_PROJECTS names, is not this build's";
    refused_by_a_project(&case, &format!("{ALPHA} acme/Beta:4000000000"), found);
    replanted(&case, |scope| aliased(scope, "acme/beta"));
    serves(&case, &both());
    case.finish();
}

#[test]
fn a_start_refused_at_the_registration_by_a_project_s_scope_keeps_each_file() {
    let case = killed_with_projects("refused-unsound");
    let another = GoalVersion::INITIAL.successor().expect("a version");
    replanted(&case, |scope| scope.goal_version = another);
    let found = "a project of TOD_PROJECTS holds a scope or a cursor that no gain under the triage root writes";
    let line = format!("stores: {}: {found}", part(&case, RECORDS).display());
    laid(&case).refuses_the_words(&line);
    refused_by_a_project(&case, &both(), found);
    replanted(&case, |scope| scope.goal_version = GoalVersion::INITIAL);
    serves(&case, &both());
    case.finish();
}

#[test]
fn a_listener_s_refusal_is_named_ahead_of_a_project_s_and_keeps_each_file() {
    let case = killed_with_projects("refused-key-ahead");
    let role = format!("key|{ALPHA} {OTHER_BETA}");
    let line = "listener: the key reference: absent";
    laid(&case).refuses_two_starts(&case, line, || child_of_projects(&case, &role));
    case.finish();
}

fn row_of(key: &Key) -> String {
    let (kind, bytes) = (key.kind().code(), support::hex(&key.to_bytes()));
    format!("kind = {kind} AND key = x'{bytes}'")
}

fn damaged(data: &Path, row: &str) {
    let main = data.join(RECORDS).join(tod_store_sqlite::FILE_NAME);
    let sql = format!("UPDATE record SET body = x'00' WHERE {row}");
    assert_eq!(run_keeping(&main, &sql), 1, "{row}");
}

/// The child makes `damage` with its role at the second `Stop::Cleared`, in the walk of a source's deliveries, and
/// compares the files as they stood behind it.
fn damaged_in_the_walk(names: Names, damage: fn(&Path, &str)) {
    let Some((role, words)) = support::role() else {
        return;
    };
    let layout = Layout::new(&here()).expect("the case root resolves");
    let (clears, laid) = (AtomicUsize::new(0), Arc::new(OnceLock::new()));
    let behind = Arc::clone(&laid);
    let stops = support::stops(move |stop| {
        if let Stop::Cleared = stop
            && clears.fetch_add(1, Ordering::SeqCst) == 1
        {
            damage(layout.data(), &role);
            let laid = Laid::at(layout.data()).aged();
            assert!(behind.set(laid).is_ok(), "one damage");
        }
    });
    let host = support::host(&StoreClock::at(START), support::done_at_first_wait(), stops);
    let status = ended(words, host, names);
    let laid = laid.get().expect("a walk of deliveries");
    laid.stands_unwritten("a start whose rows stop reading");
    std::process::exit(i32::from(status));
}

#[test]
fn child_with_both_projects_whose_row_is_damaged_in_the_walk() {
    damaged_in_the_walk(with_projects(&both()), damaged);
}

#[test]
fn child_with_no_configuration_whose_row_is_damaged_in_the_walk() {
    damaged_in_the_walk(Names::default(), damaged);
}

/// Lays a delivery of `source` between its acknowledged position and its stored cursor, so a start walks it.
fn walked(case: &Case, child: &str, source: &SourceId) {
    let dir = part(case, SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let last = spool.append(source, &support::arrival("b"));
    last.expect("a delivery");
    close_keeping(&dir, spool);
    let unread = files(&dir);
    killed_at_its_first_wait(child, case);
    lay(&unread);
    frame_each_log(case);
    laid(case);
}

#[test]
fn a_start_whose_projects_stop_reading_behind_the_registration_keeps_each_file() {
    let case = killed_with_projects("refused-unread");
    let child = "refused_root::child_with_both_projects";
    walked(&case, child, &support::source());
    let child = "refused_root::child_with_both_projects_whose_row_is_damaged_in_the_walk";
    let row = row_of(&Key::SourceCursor(support::source()));
    let found = "the rows that TOD_PROJECTS is compared with did not read as a triage root and its projects";
    ends_with(&case, (child, &row), found);
    case.finish();
}

#[test]
fn k11_a_start_whose_stored_cap_stops_reading_behind_the_registration_keeps_each_file() {
    let case = killed("refused-unread-cap");
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    let (cursor, scope) = configured::registered(&records, "triage");
    drop(records);
    std::fs::write(part(&case, SINK), br#"{"key":"torn"#).expect("a part line");
    walked(&case, "refused_root::child", &support::source());
    let stood = Laid::of(&case);
    let child = "refused_root::child_with_no_configuration_whose_row_is_damaged_in_the_walk";
    let unread = format!("{OTHER_CAP}unread");
    for (key, found) in [
        (Key::Scope(scope.id), unread.as_str()),
        (
            Key::SourceCursor(cursor.source),
            "unavailable: a stored record is damaged",
        ),
    ] {
        stood.lay();
        ends_with(&case, (child, &row_of(&key)), found);
    }
    case.finish();
}

fn ends_with(case: &Case, (child, role): (&str, &str), found: &str) {
    let ran = support::spawn(child, role, case.root(), &LINE);
    let line = format!(
        "tod serve: stores: {}: {found}\n",
        part(case, RECORDS).display()
    );
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    let out = String::from_utf8_lossy(&ran.stdout);
    assert!(!out.contains(tod::serve::STARTED), "no start: {out}");
    assert_eq!(
        support::status(&case.layout()),
        support::unhealthy("stores")
    );
}

#[test]
fn child_whose_stored_share_moves_at_the_first_read() {
    let Some((_, words)) = support::role() else {
        return;
    };
    let layout = Layout::new(&here()).expect("the case root resolves");
    let wait = support::done_at_first_wait();
    let mut host = support::host(&StoreClock::at(START), wait, support::no_stops());
    let (read, once) = (support::guarded_read(), Once::new());
    host.read_wait = Box::new(move |ended, within| {
        once.call_once(|| {
            let records = support::open_records(&layout, &StoreClock::at(START));
            let share = Budget::capped_at(Cost::from_billionths(3_999_999_999));
            rescoped(&records, |scope| scope.budget = share);
        });
        read(ended, within)
    });
    let names = with_projects(&format!("{ALPHA} {OTHER_BETA}"));
    std::process::exit(i32::from(ended(words, host, names)));
}

#[test]
fn a_start_that_a_project_refuses_never_serves_where_the_stored_share_moves_to_its_own() {
    let case = killed_with_projects("refused-moved");
    laid(&case);
    let child = "refused_root::child_whose_stored_share_moves_at_the_first_read";
    ends_with(&case, (child, "changed"), SHARE);
    assert_eq!(connections(&case), 0);
    serves(&case, &format!("{ALPHA} {OTHER_BETA}"));
    case.finish();
}

#[test]
fn replace_spool_refused_by_an_unacknowledged_delivery_of_a_project_keeps_each_file() {
    let source = label("acme/beta");
    let line = format!(
        "deliveries of the spool's source {source} are not acknowledged (acknowledged={BASE} last={} \
         project=acme/beta); run the configured service to acknowledge the deliveries, stop it, and retry \
         replace-spool found=-",
        BASE + 1
    );
    let case = undrained(killed_with_projects("refused-project-delivery"), &source);
    replace_spool_ends_with(case, &line);
}

#[test]
fn a_word_whose_first_judgment_refused_exchanges_no_spool_whose_log_stands() {
    let case = killed("refused-first-judgment");
    let root = case.layout().data().to_path_buf();
    let now = Timestamp::from_millis(START + 2);
    let through_a_file = part(&case, RECORDS).join(tod_store_sqlite::FILE_NAME);
    let answer = laid(&case).around("a refusal by the first judgment", || {
        let lease = tod::stores::lock(&root).expect("the root's lease");
        let judge = |handles: Handles<'_>| {
            assert!(replaceable(&root, handles, now), "the root's own names");
            replaceable(&through_a_file, handles, now)
        };
        let opened = wire::judged_where(&root, lease, judge).expect("a root that opens");
        replace(&root, opened, now, |_, _| panic!("an exchange"))
    });
    let text = format!(
        "the library made no replacement at spool-next-{}: begin the write failed with code 5 found=-",
        START + 2
    );
    assert_eq!(answer, Err(text));
    case.finish();
}

#[test]
fn a_word_whose_source_cursors_stop_reading_keeps_each_file() {
    let case = killed("refused-unread-cursors");
    laid(&case);
    let root = case.layout().data().to_path_buf();
    let now = Timestamp::from_millis(START + 2);
    let stood = OnceLock::new();
    let lease = tod::stores::lock(&root).expect("the root's lease");
    let judge = |handles: Handles<'_>| {
        assert!(replaceable(&root, handles, now), "the cursors as laid");
        damaged(&root, &row_of(&Key::SourceCursor(support::source())));
        assert!(stood.set(Laid::at(&root).aged()).is_ok(), "one damage");
        replaceable(&root, handles, now)
    };
    let opened = wire::judged_where(&root, lease, judge).expect("a root that opens");
    let answer = replace(&root, opened, now, |_, _| panic!("an exchange"));
    let text = "the stored projects did not read found=-";
    assert_eq!(answer, Err(text.to_owned()));
    let stood = stood.get().expect("the judgment ran");
    stood.stands_unwritten("a word whose cursors do not read");
    case.finish();
}

fn recursored(case: &Case, name: &str, position: Position) {
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    let (mut cursor, _) = configured::registered(&records, &label(name));
    cursor.position = position;
    let row = records.get(&Key::SourceCursor(cursor.source.clone()));
    let version = row.expect("a read").expect("the cursor").version();
    let moved = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
    records.commit(moved).expect("the moved cursor");
    close_keeping(&part(case, RECORDS), records);
}

#[test]
fn replace_spool_over_a_spool_that_a_project_alone_used_empties_each_log() {
    let case = Case::new("passed-project-alone");
    killed_at_its_first_wait("refused_root::child_with_both_projects", &case);
    let dir = part(&case, SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let source = SourceId::new(&label("acme/alpha")).expect("a source");
    let last = spool.append(&source, &support::arrival("a"));
    let last = last.expect("a delivery");
    spool.ack(&source, last).expect("the acknowledgement");
    close_keeping(&dir, spool);
    recursored(&case, "acme/alpha", last);
    frame_each_log(&case);
    laid(&case);
    let ran = word("replace-spool", case.layout().data());
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let line = String::from_utf8_lossy(&ran.stdout).into_owned();
    assert!(line.contains(" retired=spool-retired-"), "{line}");
    let left = Laid::of(&case);
    let logs = left.logs();
    assert!(logs.iter().all(|(_, length)| *length == 0), "{logs:?}");
    case.finish();
}

#[test]
fn a_root_refused_by_a_project_s_position_keeps_each_file() {
    let case = killed_with_projects("refused-project-position");
    let past = Position::new(BASE + 1).expect("a position");
    recursored(&case, "acme/beta", past);
    let found = format!(
        "the stored cursor {} stands past the last position {BASE}",
        BASE + 1
    );
    refuses_project_position(&case, &found);
    case.finish();
}

fn refuses_project_position(case: &Case, found: &str) {
    let line = format!("spool: {}: {found}", part(case, SPOOL).display());
    let laid = laid(case);
    laid.refuses_the_words(&line);
    laid.refuses_in_process(case, &line, || {
        crate::root::started(case, with_projects(&both()), support::no_stops(), vec![])
    });
    laid.refuses_two_starts(case, &line, || start_with(case, &both()));
}

#[test]
fn a_project_acknowledged_past_its_stored_cursor_refuses_words_and_starts() {
    let case = killed_with_projects("refused-project-ack");
    let name = "acme/beta";
    let dir = part(&case, SPOOL);
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let source = SourceId::new(&label(name)).expect("a project source");
    let last = spool
        .append(&source, &support::arrival("b"))
        .expect("a delivery");
    spool.ack(&source, last).expect("the acknowledgement");
    close_keeping(&dir, spool);
    assert_eq!(last.get(), BASE + 1);
    let found = format!(
        "the acknowledged position {} stands above the stored cursor {BASE}",
        BASE + 1
    );
    refuses_project_position(&case, &found);
    recursored(&case, name, last);
    serves(&case, &both());
    case.finish();
}

#[cfg(target_os = "linux")]
#[test]
fn a_start_that_the_projects_refuse_closes_each_held_store_ahead_of_the_lease() {
    use support::watch::{CLOSE_NOWRITE, CLOSE_WRITE, Queue};
    let case = killed_with_projects("refused-close-order");
    let data = case.layout().data().to_path_buf();
    let laid = laid(&case);
    let logs = laid.logs().into_iter();
    let mains = logs.map(|(log, _)| log.to_str().and_then(|name| name.strip_suffix("-wal")));
    let mains: Vec<PathBuf> = mains.map(|main| main.expect("a name").into()).collect();
    let mut watched = vec![data.clone()];
    watched.extend([RECORDS, BLOBS, SPOOL].map(|part| data.join(part)));
    let mut events = Vec::new();
    let found = format!(
        "TOD_PROJECTS lacks {}, which the root holds",
        stored_order()
    );
    let line = format!("stores: {}: {found}", part(&case, RECORDS).display());
    laid.refuses_in_process(&case, &line, || {
        let mut queue = Queue::new(watched, CLOSE_WRITE | CLOSE_NOWRITE);
        let status = crate::root::started(&case, configured::names(), support::no_stops(), vec![]);
        events = queue.drain();
        status
    });
    let last = |at: &Path| {
        let closes = |(dir, _, name): &(PathBuf, u32, String)| dir.join(name) == *at;
        events.iter().rposition(closes).expect("a close")
    };
    for main in mains {
        assert!(last(&main) < last(&data), "{}: {events:?}", main.display());
    }
    case.finish();
}

fn replaced_root(data: &Path, away: &str) {
    let (root, away) = (data.join(BLOBS), data.join(away));
    std::fs::rename(&root, &away).expect("the blob root moves away");
    let made = DirBuilder::new().mode(0o700).create(&root);
    made.expect("a directory at its path");
    for (at, _) in files(&away) {
        let name = at.file_name().expect("a file's name");
        std::fs::copy(&at, root.join(name)).expect("a file of the replacement");
    }
}

#[test]
fn child_whose_blob_root_is_replaced_in_the_walk() {
    damaged_in_the_walk(configured::names(), replaced_root);
}

#[test]
fn a_start_whose_blob_root_is_replaced_ahead_of_a_held_read_keeps_each_file() {
    let case = killed("refused-replaced-blobs");
    std::fs::write(part(&case, SINK), br#"{"key":"torn"#).expect("a part line");
    walked(&case, "refused_root::child", &triage());
    let child = "refused_root::child_whose_blob_root_is_replaced_in_the_walk";
    let ran = support::spawn(child, "blobs-away", case.root(), &LINE);
    let line = format!(
        "tod serve: stores: {}: the blob of no bytes does not read back: unavailable: sync the root failed: \
         other error, code 0\n",
        part(&case, BLOBS).display()
    );
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    case.finish();
}

#[test]
fn a_sink_that_does_not_open_is_named_ahead_of_a_project_s_refusal_and_keeps_each_file() {
    let case = killed_with_projects("refused-sink-ahead");
    let sink = part(&case, SINK);
    let found = "the destination file could not be opened: Permission denied (os error 13)";
    let line = format!("sink: {}: {found}", sink.display());
    let mut laid = laid(&case);
    laid.masked = Some((sink, 0o400));
    let start = || start_with(&case, &format!("{ALPHA} {OTHER_BETA}"));
    laid.refuses_two_starts(&case, &line, start);
    assert_eq!(connections(&case), 0);
    case.finish();
}

/// After `refuses_the_words` returns, each refusal must preserve every byte of the record store's database, `-wal`, and
/// `-shm` files.
#[test]
fn a_spool_log_with_answered_appends_behind_a_failing_frame_keeps_each_file_of_the_root() {
    const FRAME: u64 = 4_120;
    let case = killed("refused-failing-frame");
    let data = case.layout().data().to_path_buf();
    let dir = part(&case, SPOOL);
    let log = dir.join(format!("{}-wal", tod_intake_spool::FILE_NAME));
    let spool = IntakeSpool::open(&dir).expect("the case's handle");
    let ends = ["b", "c", "d", "e", "f", "g", "h", "i", "j", "k"].map(|id| {
        let last = spool.append(&support::source(), &support::arrival(id));
        last.expect("the append returns");
        std::fs::metadata(&log).expect("the spool's log").len()
    });
    close_keeping(&dir, spool);
    assert!(ends[4] >= ends[3] + 2 * FRAME, "the fifth: {ends:?}");
    let mut frames = std::fs::read(&log).expect("the spool's log");
    frames[usize::try_from(ends[3] + FRAME + 124).expect("a place")] ^= 1;
    std::fs::write(&log, frames).expect("one changed byte");
    let line = format!(
        "spool: {}: whole commits stand in the spool's log behind a frame that fails; copy the data \
         directory aside with the service stopped and run no word on this root",
        dir.display()
    );
    laid(&case).refuses_the_words(&line);
    let record_store = || {
        ["", "-wal", "-shm"].map(|end| {
            let name = format!("{}{end}", tod_store_sqlite::FILE_NAME);
            std::fs::read(part(&case, RECORDS).join(name)).expect("a file of the record store")
        })
    };
    let refused = |run: &dyn Fn() -> Ran| {
        let before = record_store();
        assert!(before[1].len() > 32, "the record store's log holds frames");
        let ran = run();
        assert!(record_store() == before, "the record store's three files");
        ran
    };
    let laid = laid(&case);
    for name in ["status", "replace-spool"] {
        let ran = laid.around(name, || refused(&|| word(name, &data)));
        assert_eq!(ran.status.code(), Some(1), "{name}: {ran:?}");
        let line = format!("tod {name}: the stores did not open: {line}\n");
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    }
    let start = || refused(&|| child_start(&case, "configured"));
    laid.refuses_two_starts(&case, &line, start);
    case.finish();
}
