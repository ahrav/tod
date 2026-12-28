#[path = "../service/kept_files.rs"]
mod kept_files;

use std::path::PathBuf;

use tod::serve::agent::Names;
use tod::serve::layout::SPOOL;
use tod::serve::run::Woke;
use tod::stores::RECORDS;
use tod_core::ports::record_store::RecordKind;
use tod_core::records::SourceId;
use tod_intake_spool::IntakeSpool;

use crate::configured::{self, CAP};
use crate::support::{self, Case, LINE, Ran, START, StoreClock};
use kept_files::{Laid, files, killed_at_its_first_wait, lay, run_keeping};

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
        let last = spool.append(&triage, &support::arrival(id));
        last.expect("a triage delivery");
    }
    drop(spool);
    killed_at_its_first_wait("refused_root::child", case);
}

/// A root that a first configured start made and whose service took one triage delivery in and ended by signal 9.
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
    assert_eq!(
        framed, 3,
        "the record store, the spool and triage: {logs:?}"
    );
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
        assert!(!laid.around("a start in process", start), "{line}");
        laid.refuses_two_starts(&case, &line, || child_start(&case, "configured"));
        case.finish();
    }
}

fn refused_by_the_cap(case: &Case, role: &str) {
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

#[test]
fn k5_a_start_under_another_cap_stores_no_connection_row() {
    let case = killed("refused-other-cap");
    let main = part(&case, RECORDS).join(tod_store_sqlite::FILE_NAME);
    let sql = format!(
        "DELETE FROM record WHERE kind = {}",
        RecordKind::Connection.code()
    );
    assert_eq!(run_keeping(&main, &sql), 2, "the two connection rows");
    refused_by_the_cap(&case, "another cap");
    assert_eq!(connections(&case), 0);
    case.finish();
}

#[test]
fn k11_a_start_with_no_configuration_keeps_each_file_of_a_configured_root() {
    let case = killed("refused-unconfigured");
    refused_by_the_cap(&case, "unconfigured");
    case.finish();
}
