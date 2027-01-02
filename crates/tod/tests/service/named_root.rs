use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;

use tod::serve::{Stops, health::Status, layout::SINK, stop::Stop};
use tod::stores::{self, Unlocked};

use super::kept_files::{files, lay, named_start, run_keeping, unmoved};
use crate::support::{self, Case, START, StandIn, StoreClock};

const DATA: &str = "var/tod/data";
const RECORDS: &str = "var/tod/data/records";
const MAIN: &str = "var/tod/data/records/store.db";

fn made(name: &str) -> (Case, String) {
    let case = Case::new(name);
    assert_eq!(crate::start(&case), 0);
    let records = support::open_records(&case.layout(), &StoreClock::at(START));
    (case, support::registered(&records).to_string())
}

fn at(case: &Case, part: &str, found: &str) -> String {
    format!("stores: {}: {found}", case.root().join(part).display())
}

fn differs(case: &Case, id: &str) -> String {
    let found = format!("TOD_ROOT differs from the stored root, {id}");
    at(case, RECORDS, &found)
}

/// Today's start goes on behind the look and ends at the first reference that it lacks.
fn goes_on(case: &Case, name: Option<&str>) {
    let ran = named_start(case, name.map(OsStr::new), &[]);
    let line = "tod serve: listener: the key reference: absent\n";
    assert_eq!(crate::stderr(&ran), line);
}

/// The service wires the root under `name`, its listener bound and both locks held.
fn serves(case: &Case, name: &str, stops: Stops) -> bool {
    let mut args = tod::serve::args::parse(support::line()).expect("the line");
    args.root = Some(name.parse().expect("an id"));
    let stand_in = StandIn::serving(&support::keys());
    let (clock, reads) = (StoreClock::at(START).host(), support::reads(&stand_in));
    let (root, layout, fns) = (case.root(), case.layout(), support::fns());
    let wired = tod::serve::wire::wire(&args, root, &clock, &stops, reads, fns);
    let held = [layout.tod(), layout.data()].map(|dir| stores::lock(dir).err());
    wired.is_some_and(|_| held == [Some(Unlocked::Held); 2])
}

#[test]
fn a_named_start_over_an_absent_root_changes_nothing_and_an_unnamed_one_makes_a_root() {
    for (standing, absent) in [("", "var"), ("var", "var/tod"), ("var/tod", DATA)] {
        let case = Case::new("named-absent");
        support::private_dirs(&case.root().join(standing));
        let found = "absent, and TOD_ROOT names a root that stands";
        unmoved(&case, "1".repeat(32), &[], &at(&case, absent, found));
        goes_on(&case, None);
        assert!(case.layout().data().is_dir(), "a fresh root");
        case.finish();
    }
}

#[test]
fn a_name_outside_its_form_ends_the_start_ahead_of_any_path_and_is_not_printed() {
    let case = Case::new("named-form");
    let digits = "0123456789abcdef".repeat(2);
    let (short, capital) = (digits[1..].to_owned(), digits.replace('f', "F"));
    let bytes = OsString::from_vec([short.as_bytes(), b"\xff"].concat());
    let (long, spaced) = (format!("{digits}0"), format!("{digits} "));
    let texts = ["".into(), short, long, capital, spaced].map(OsString::from);
    for name in texts.into_iter().chain([bytes]) {
        unmoved(&case, name, &[], "root: TOD_ROOT: outside its form");
    }
    case.finish();
}

#[test]
fn a_named_start_serves_its_root_and_a_copy_of_it_and_changes_nothing_of_another_root() {
    let ((case, id), (other, others)) = (made("named-own"), made("named-other"));
    for sql in [
        "DROP INDEX record_at_restart_bound",
        "ALTER TABLE record DROP COLUMN at_restart_bound",
        "PRAGMA user_version = 3",
        "UPDATE meta SET layout = 3",
    ] {
        run_keeping(&case.root().join(MAIN), sql);
    }
    let beside = |end: &str| case.root().join(format!("{MAIN}{end}"));
    fs::remove_file(beside("-shm")).expect("the log's index");
    assert!(fs::metadata(beside("-wal")).expect("the log").len() > 32);
    fs::write(case.root().join(DATA).join(SINK), "{\"key\"").expect("a torn line");
    unmoved(&case, &others, &[], &differs(&case, &id));
    unmoved(&case, "f".repeat(32), &[], &differs(&case, &id));
    let lock = stores::lock(case.layout().tod()).expect("the root's lock");
    unmoved(&case, &id, &[], "another process holds the root");
    drop(lock);
    let copy = Case::new("named-copy");
    for part in [RECORDS, "var/tod/data/blobs", "var/tod/data/spool"] {
        support::private_dirs(&copy.root().join(part));
    }
    let moved = files(case.root()).into_iter().map(|(at, bytes)| {
        let at = at.strip_prefix(case.root()).expect("a file of the root");
        (copy.root().join(at), bytes)
    });
    lay(&moved.collect());
    for case in [&copy, &case] {
        assert!(serves(case, &id, support::no_stops()));
        goes_on(case, Some(&id));
        unmoved(case, &others, &[], &differs(case, &id));
    }
    assert!(serves(&other, &others, support::no_stops()));
    [case, other, copy].into_iter().for_each(Case::finish);
}

#[test]
fn a_root_that_tells_no_id_ends_a_named_start_with_a_line_of_its_own_and_changes_nothing() {
    let (case, id) = made("named-untold");
    let [main, data, aside] = [MAIN, DATA, "aside"].map(|part| case.root().join(part));
    let told = |part, found| unmoved(&case, &id, &[], &at(&case, part, found));
    let whole = fs::read(&main).expect("the store");
    fs::write(&main, &whole[..whole.len() - 4_096]).expect("a cut store");
    told(RECORDS, "not read: the first page");
    fs::remove_file(&main).expect("the cut store");
    told(RECORDS, "no record store");
    fs::write(&main, &whole).expect("the store");
    let kind = tod_core::ports::record_store::RecordKind::SourceCursor.code();
    let gone = format!("DELETE FROM record WHERE kind = {kind}");
    assert_eq!(run_keeping(&main, &gone), 1, "the cursor of intake");
    let rootless = "the cursor of intake or its scope does not read as a root scope";
    told(RECORDS, rootless);
    let journal = case.root().join(format!("{MAIN}-journal"));
    fs::write(&journal, "").expect("a journal");
    told(RECORDS, "a rollback journal stands beside the store");
    fs::rename(&data, &aside).expect("data is moved");
    symlink(&aside, &data).expect("a link");
    told(DATA, "a link");
    case.finish();
}

#[test]
fn a_named_root_that_leaves_behind_the_look_is_not_made_anew() {
    let (case, id) = made("named-leaves");
    let [data, aside] = [DATA, "aside"].map(|part| case.root().join(part));
    let from = data.clone();
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Starting) = stop {
            fs::rename(&from, &aside).expect("data leaves");
        }
    });
    assert!(!serves(&case, &id, stops));
    assert!(!data.exists(), "no fresh root");
    let health = support::status(&case.layout());
    assert_eq!(health, support::unhealthy("stores"));
    case.finish();
}
