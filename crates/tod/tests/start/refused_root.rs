#[path = "../service/kept_files.rs"]
mod kept_files;

use std::path::PathBuf;

use tod::serve::agent::Names;
use tod::serve::layout::{SINK, SPOOL};
use tod::serve::run::Woke;
use tod::stores::RECORDS;
use tod_core::ports::record_store::RecordKind;
use tod_core::records::SourceId;
use tod_intake_spool::IntakeSpool;

use crate::configured::{self, CAP};
use crate::support::{self, Case, LINE, Ran, START, StoreClock};
use kept_files::{Laid, close_keeping, files, killed_at_its_first_wait, lay, run_keeping, word};

/// The base of the spool that a first start at the store time `START` makes.
const BASE: u64 = START << 20;
const OTHER_CAP: &str = "TOD_SPEND_CAP is unset or differs from the stored triage cap, ";

/// The configured service of a life that `killed_at_its_first_wait` ends.
#[test]
fn child() {
    let Some((_, words)) = support::role() else {
        return;
    };
    configured::close_inherited();
    let dir = std::env::current_dir().expect("the child's working directory");
    let (references, client) = support::given();
    let wait = Box::new(|_| {
        println!("\n@waiting");
        let (mut input, mut sink) = (std::io::stdin().lock(), std::io::sink());
        std::io::copy(&mut input, &mut sink).expect("the parent closes its input");
        Woke::Done
    });
    let mut host = support::host(&StoreClock::at(START), wait, support::no_stops());
    host.on_launch = configured::child("fixed");
    let names = configured::names();
    let status = tod::serve::entry(words, &dir, host, references, &client, names);
    std::process::exit(i32::from(status));
}

fn started(case: &Case, names: Names) -> bool {
    configured::close_inherited();
    configured::wired(case, names, configured::child("fixed")).is_some()
}

fn part(case: &Case, part: &str) -> PathBuf {
    case.layout().data().join(part)
}

fn killed_life(case: &Case, ids: &[&str]) {
    let spool = IntakeSpool::open(&part(case, SPOOL)).expect("the case's handle");
    let triage = SourceId::new("triage").expect("a source");
    for id in ids {
        for source in [&triage, &support::source()] {
            let last = spool.append(source, &support::arrival(id));
            last.expect("a delivery");
        }
    }
    drop(spool);
    killed_at_its_first_wait("refused_root::child", case);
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
        killed_life(&case, &["b", "c"]);
        lay(&kept);
        let laid = laid(&case);
        let line = format!("spool: {}: {found}", part(&case, SPOOL).display());
        laid.refuses_the_words(&line);
        let start = || started(&case, configured::names());
        laid.refuses_in_process(&case, &line, start);
        laid.refuses_two_starts(&case, &line, || child_start(&case, "configured"));
        case.finish();
    }
}

#[test]
fn replace_spool_refused_by_an_unacknowledged_source_keeps_each_file() {
    let positions = format!("(acknowledged={} last={})", BASE + 1, BASE + 2);
    let triage = format!(
        "deliveries of the spool's source triage are not acknowledged {positions}; run the configured \
         service to acknowledge the deliveries, stop it, and retry replace-spool found=-"
    );
    let intake = format!(
        "1 deliveries of the spool are not acknowledged {positions}; start the service, stop it once it \
         has taken the spool in and tod status reads unread=0, and say the word again found=-"
    );
    for (source, line) in [("triage", triage), ("intake", intake)] {
        let case = killed("refused-replacement");
        let dir = part(&case, SPOOL);
        let spool = IntakeSpool::open(&dir).expect("the case's handle");
        let source = SourceId::new(source).expect("a source");
        let last = spool.append(&source, &support::arrival("b"));
        last.expect("a delivery");
        close_keeping(&dir, spool);
        let ran = laid(&case).around(&line, || word("replace-spool", case.layout().data()));
        assert_eq!(ran.status.code(), Some(1), "{ran:?}");
        assert!(ran.stdout.is_empty(), "{ran:?}");
        let line = format!("tod replace-spool: {line}\n");
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        case.finish();
    }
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
    let main = part(&case, RECORDS).join(tod_store_sqlite::FILE_NAME);
    let sql = format!(
        "DELETE FROM record WHERE kind = {}",
        RecordKind::Connection.code()
    );
    assert_eq!(run_keeping(&main, &sql), 2, "the two connection rows");
    case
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
