use std::collections::BTreeMap;
use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use rusqlite::config::DbConfig;
use tod::serve::layout::SINK;
use tod::stores::{self, BLOBS, RECORDS, beside};
use tod_core::ports::record_store::Record;
use tod_core::records::{Claim, ClaimId, RunId, Statement, SubjectId, Timestamp};
use tod_store_sqlite::FILE_NAME;

use crate::root::{BETA, BOTH, Root, START};
use crate::{NAMES, of_two_projects, prints, ran, refuses};

const HELD: &str = "tod check: the root is not stopped: another process holds its lease";
const UNOPENED: &str = "tod check: the stores did not open";
const UNREAD: &str = "the root did not read: ";

fn main_file(data: &Path) -> PathBuf {
    data.join(RECORDS).join(FILE_NAME)
}

fn change(data: &Path, sql: &str) {
    let engine = Connection::open(main_file(data)).expect("a connection of the case");
    engine.execute_batch(sql).expect("the case's statements");
}

fn logged(data: &Path, commit: impl FnOnce()) {
    let engine = Connection::open(main_file(data)).expect("a connection of the case");
    let kept = engine.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
    assert!(kept.expect("the close keeps the log"));
    let read = engine.query_row("SELECT count(*) FROM record", [], |_| Ok(()));
    read.expect("a read that attaches the connection");
    commit();
}

fn beneath(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(dir).expect("a directory of the root") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(beneath(&path));
            found.insert(path, Vec::new());
        } else {
            let bytes = fs::read(&path).expect("a file of the root");
            found.insert(path, bytes);
        }
    }
    found
}

#[test]
fn a_case_with_the_variable_unset_passes_and_prints_no_line() {
    for measure in NAMES {
        assert_eq!(ran(measure, None), (true, String::new()), "{measure}");
    }
}

#[test]
fn no_case_changes_a_byte_beneath_the_root_it_reads() {
    let root = Root::new("stopped-bytes");
    let data = root.data();
    root.gain(&BOTH);
    change(&data, "PRAGMA wal_checkpoint(TRUNCATE)");
    prints(&data, "projects_onboarded", "2");
    let main = fs::read(main_file(&data)).expect("the main file");
    let mut moved = root.scope(BETA);
    moved.parent = None;
    logged(&data, || root.put(Record::Scope(moved)));
    let index = beside(&main_file(&data), "-shm");
    fs::remove_file(&index).expect("the index file goes");
    let ahead = beneath(&data);
    assert_eq!(ahead[&main_file(&data)], main, "the commit is in the log");
    for measure in NAMES {
        assert!(ran(measure, Some(&data)).0, "{measure}");
        assert!(beneath(&data) == ahead, "{measure} changed the root");
    }
    assert!(!index.exists(), "no index file is made");
    prints(&data, "projects_onboarded", "1");
    root.finish();
}

#[test]
fn a_held_root_refuses_each_case_with_the_word_s_line() {
    let root = Root::new("stopped-held");
    let data = root.data();
    let lock = stores::lock(&data).expect("the root's lock");
    for measure in NAMES {
        assert_eq!(refuses(&data, measure), HELD, "{measure}");
    }
    #[cfg(feature = "listener-https")]
    {
        let mut word = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
        let word = word
            .arg("check")
            .arg(&data)
            .output()
            .expect("the word runs");
        let told = String::from_utf8(word.stderr).expect("a text");
        assert_eq!((word.status.code(), told), (Some(3), format!("{HELD}\n")));
    }
    drop(lock);
    prints(&data, "projects_onboarded", "0");
    root.finish();
}

#[test]
fn a_root_under_the_mark_of_a_restore_refuses_each_case() {
    let root = Root::new("stopped-mark");
    let (data, link) = (root.data(), root.place().join("link"));
    symlink(&data, &link).expect("a link to the root");
    let marks = [
        data.with_file_name("restoring"),
        link.with_file_name("restoring"),
    ];
    for (mark, named) in [(&marks[0], &data), (&marks[0], &link), (&marks[1], &link)] {
        prints(named, "projects_onboarded", "0");
        File::create(mark).expect("the mark");
        for measure in NAMES {
            assert_eq!(refuses(named, measure), UNOPENED, "{measure}");
        }
        fs::remove_file(mark).expect("the mark goes");
    }
    let absent = root.place().join("absent");
    let told = format!("{UNOPENED}: the root: entity not found");
    assert_eq!(refuses(&absent, "projects_onboarded"), told);
    root.finish();
}

#[test]
fn a_store_cut_short_and_a_sink_line_outside_its_form_refuse_each_case() {
    let (root, _) = of_two_projects("stopped-unread");
    let data = root.data();
    change(&data, "PRAGMA wal_checkpoint(TRUNCATE)");
    let all = |reason: &str| {
        for measure in NAMES {
            let told = refuses(&data, measure);
            assert_eq!(told, format!("{UNREAD}{reason}"), "{measure}");
        }
    };
    let main = main_file(&data);
    let whole = fs::read(&main).expect("the main file");
    fs::write(&main, &whole[..whole.len() / 2]).expect("half of the main file");
    all("the first page");
    fs::write(&main, whole).expect("the whole main file");
    let sink = data.join(SINK);
    let lines = fs::read_to_string(&sink).expect("the sink's lines");
    fs::write(&sink, format!("{lines}{{}}\n")).expect("a further line");
    all("line 3 of the sink stands outside its form");
    fs::write(&sink, &lines).expect("the sink's own lines");
    prints(&data, "projects_spanned", "2");
    root.finish();
}

#[test]
fn a_stored_claim_refuses_the_case_of_the_relationships_alone() {
    let root = Root::new("stopped-claim");
    let (data, scope) = (root.data(), root.scope("triage"));
    let at = Timestamp::from_millis(START);
    root.put(Record::Claim(Claim::new(
        ClaimId::mint(at, 1).expect("an id"),
        SubjectId::mint(at, 2).expect("an id"),
        Statement::new("one").expect("a statement"),
        RunId::mint(at, 3).expect("an id"),
        false,
        scope.id,
        scope.compartment,
        at,
    )));
    for measure in NAMES {
        if measure == "relationship_rediscoveries" {
            let told = refuses(&data, measure);
            assert_eq!(told, format!("{UNREAD}a stored claim"));
        } else {
            prints(&data, measure, "0");
        }
    }
    root.finish();
}

#[test]
fn a_root_that_does_not_read_is_refused_with_its_reason() {
    let (root, _) = of_two_projects("stopped-reasons");
    let data = root.data();
    let told = |reason: &str| {
        let told = refuses(&data, "projects_onboarded");
        assert_eq!(told, format!("{UNREAD}{reason}"));
    };
    change(&data, "PRAGMA wal_checkpoint(TRUNCATE)");
    let main = main_file(&data);
    let whole = fs::read(&main).expect("the main file");
    for (sql, reason) in [
        (
            "UPDATE record SET body = x'00' WHERE kind = 2",
            "an undecoded row",
        ),
        (
            "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET rootpage = (SELECT rootpage FROM sqlite_schema
             WHERE name = 'record_delivery') WHERE name = 'record_wait_task'",
            "a fault of the walk: tree=record_wait_task page=2",
        ),
    ] {
        change(&data, sql);
        told(reason);
        fs::write(&main, &whole).expect("the main file");
    }
    let sink = data.join(SINK);
    let lines = fs::read_to_string(&sink).expect("the sink's lines");
    let last = lines.lines().last().expect("a line");
    let third = last.replace("line-2", "line-3");
    fs::write(&sink, format!("{lines}{third}\n")).expect("a line of the form");
    prints(&data, "projects_onboarded", "2");
    let payload = r#""payload":""#;
    for line in [
        String::new(),
        last.to_owned(),
        third.replace(r#""key""#, r#""kei""#),
        third.replace(r#""key":""#, r#""key":"00"#),
        third.replace(payload, &format!("{payload}0")),
        third.replace(payload, &format!("{payload}00")),
        third.replace(payload, &format!("{payload}7B")),
        format!("{third} "),
    ] {
        fs::write(&sink, format!("{lines}{line}\n")).expect("a further line");
        told("line 3 of the sink stands outside its form");
    }
    fs::remove_file(&sink).expect("the sink goes");
    told("the sink: a read failed: entity not found");
    fs::write(&sink, lines).expect("the sink");
    for (part, reason) in [
        (BLOBS, "a read failed: entity not found"),
        (RECORDS, "no record store"),
    ] {
        fs::rename(data.join(part), data.join("aside")).expect("a part goes");
        told(reason);
        symlink("aside", data.join(part)).expect("a link at its name");
        told("a read failed: filesystem loop or indirection limit (e.g. symlink loop)");
        fs::remove_file(data.join(part)).expect("the link goes");
        fs::rename(data.join("aside"), data.join(part)).expect("the part is back");
    }
    prints(&data, "projects_onboarded", "2");
    root.finish();
}
