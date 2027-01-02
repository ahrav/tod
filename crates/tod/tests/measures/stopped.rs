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
use crate::{NAMES, of_two_projects, outcome, prints, refuses};

const HELD: &str = "tod check: the root is not stopped: another process holds its lease";
const UNOPENED: &str = "tod check: the stores did not open";
const UNREAD: &str = "the root did not read: ";
const LINKED: &str = "a read failed: filesystem loop or indirection limit (e.g. symlink loop)";

fn main_file(data: &Path) -> PathBuf {
    data.join(RECORDS).join(FILE_NAME)
}

fn change(data: &Path, sql: &str) {
    let engine = Connection::open(main_file(data)).expect("a connection of the case");
    engine.execute_batch(sql).expect("the case's statements");
}

fn logged(data: &Path, commit: impl FnOnce()) {
    let flags = rusqlite::OpenFlags::default();
    let engine = Connection::open_with_flags_and_vfs(main_file(data), flags, "unix-excl");
    let engine = engine.expect("a connection that joins the handle's index");
    let kept = engine.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true);
    assert!(kept.expect("the close keeps the log"));
    let read = engine.query_row("SELECT count(*) FROM record", [], |_| Ok(()));
    read.expect("a read that attaches the connection");
    commit();
}

#[cfg(feature = "listener-https")]
#[track_caller]
fn word_ends(root: &Path, status: i32, line: &str) {
    let mut word = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
    let ran = word.arg("check").arg(root).output().expect("the word runs");
    let told = String::from_utf8(ran.stderr).expect("a text");
    assert_eq!(
        (ran.status.code(), told),
        (Some(status), format!("{line}\n"))
    );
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
        assert_eq!(outcome(measure, None), (true, String::new()), "{measure}");
    }
}

#[test]
fn no_case_changes_a_byte_beneath_the_root_it_reads() {
    let root = Root::new("stopped-bytes");
    let data = root.data();
    root.gain(&BOTH);
    let unchanged = |state: &str| {
        let ahead = beneath(&data);
        for measure in NAMES {
            assert!(outcome(measure, Some(&data)).0, "{measure}, {state}");
            let now = beneath(&data);
            assert!(now == ahead, "{measure} changed the root, {state}");
        }
        ahead
    };
    change(&data, "PRAGMA wal_checkpoint(TRUNCATE)");
    let rested = unchanged("at rest");
    let [log, index] = ["-wal", "-shm"].map(|suffix| beside(&main_file(&data), suffix));
    assert!(!rested.contains_key(&log), "a store at rest has no log");
    let mut moved = root.scope(BETA);
    moved.parent = None;
    logged(&data, || root.put(Record::Scope(moved)));
    assert!(!index.exists(), "no index file stands");
    let with_log = unchanged("with a commit in the log");
    let main = main_file(&data);
    assert!(with_log[&main] == rested[&main], "the commit is in the log");
    assert!(!index.exists(), "no index file is made");
    prints(&data, "projects_onboarded", "1");
    root.finish();
}

fn stamped(dir: &Path) -> BTreeMap<PathBuf, stores::Stamp> {
    let paths = beneath(dir).into_keys().chain([dir.to_path_buf()]);
    let stamp = |path: PathBuf| {
        let at = fs::symlink_metadata(&path).expect("an entry of the root");
        (path, stores::stamp(&at))
    };
    paths.map(stamp).collect()
}

#[test]
fn no_case_makes_and_removes_a_name_beneath_the_root_it_reads() {
    let root = Root::new("stopped-stamps");
    let data = root.data();
    change(&data, "PRAGMA wal_checkpoint(TRUNCATE)");
    let ahead = stamped(&data);
    for measure in NAMES {
        assert!(outcome(measure, Some(&data)).0, "{measure}");
        assert_eq!(stamped(&data), ahead, "{measure}");
    }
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
    word_ends(&data, 3, HELD);
    drop(lock);
    prints(&data, "projects_onboarded", "0");
    root.finish();
}

#[cfg(target_os = "linux")]
fn stepped(measure: &str, root: &Path, mut met: impl FnMut() -> bool) -> (bool, String) {
    let mut command = crate::measure_command(measure, Some(root));
    command.stdout(std::process::Stdio::piped());
    command.stderr(std::process::Stdio::piped());
    let traced = || {
        // SAFETY: Linux ignores the arguments behind `PTRACE_TRACEME`.
        match unsafe { libc::ptrace(libc::PTRACE_TRACEME, 0, 0_usize, 0_usize) } {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        }
    };
    // SAFETY: `traced` makes one system call and allocates nothing.
    unsafe { std::os::unix::process::CommandExt::pre_exec(&mut command, traced) };
    let child = command.spawn().expect("the case under its tracer");
    let own = libc::pid_t::try_from(child.id()).expect("a process id");
    let go = |request, thread: libc::pid_t, data: usize| {
        // SAFETY: Each request accepts a null address. For `PTRACE_GETEVENTMSG`, `data` points to a live, writable
        // `c_ulong`; the other requests accept integer data.
        let gone = unsafe { libc::ptrace(request, thread, 0_usize, data) };
        assert_eq!(gone, 0, "{}", std::io::Error::last_os_error());
    };
    let stop = |thread: libc::pid_t| {
        let mut status = 0;
        // SAFETY: `status` is a live `c_int` that `waitpid` writes.
        let waited = unsafe { libc::waitpid(thread, &raw mut status, libc::__WALL) };
        assert_eq!(waited, thread, "{}", std::io::Error::last_os_error());
        assert!(libc::WIFSTOPPED(status), "no such moment: {status:#x}");
        status >> 8
    };
    assert_eq!(stop(own), libc::SIGTRAP, "the stop behind the exec");
    let marks = libc::PTRACE_O_TRACECLONE | libc::PTRACE_O_EXITKILL;
    go(libc::PTRACE_SETOPTIONS, own, marks as usize);
    go(libc::PTRACE_CONT, own, 0);
    let started = libc::SIGTRAP | libc::PTRACE_EVENT_CLONE << 8;
    assert_eq!(stop(own), started, "the start of the case's thread");
    let mut thread: libc::c_ulong = 0;
    go(
        libc::PTRACE_GETEVENTMSG,
        own,
        (&raw mut thread).expose_provenance(),
    );
    let thread = libc::pid_t::try_from(thread).expect("a thread's id");
    assert_eq!(stop(thread), libc::SIGSTOP, "the thread's first stop");
    go(libc::PTRACE_DETACH, own, 0);
    while !met() {
        go(libc::PTRACE_SYSCALL, thread, 0);
        assert_eq!(stop(thread), libc::SIGTRAP, "an end of a call");
    }
    go(libc::PTRACE_DETACH, thread, 0);
    let ran = child.wait_with_output().expect("the case's end");
    let errors = String::from_utf8(ran.stderr).expect("a text");
    (ran.status.success(), errors)
}

#[cfg(target_os = "linux")]
fn held(data: &Path) -> bool {
    matches!(stores::lock(data), Err(stores::Unlocked::Held))
}

#[cfg(target_os = "linux")]
#[test]
fn a_case_holds_the_root_until_its_last_read() {
    let (root, _) = of_two_projects("stopped-last");
    let data = root.data();
    let sink = data.join(SINK);
    let lines = fs::read_to_string(&sink).expect("the sink's lines");
    let large = data.join(BLOBS).join(format!("{}.db", "0a".repeat(16)));
    let mut taken = false;
    let ran = stepped("hot_bytes_over_limit", &data, || {
        let ahead = std::mem::replace(&mut taken, held(&data));
        let freed = ahead && !taken;
        if freed {
            fs::write(&sink, "{}\n").expect("a line outside the form");
            let large = File::create(&large).expect("a further compartment");
            large.set_len(1 << 30).expect("a length past the limit");
        }
        freed
    });
    let line = "tod-measure {\"measure\": \"hot_bytes_over_limit\", \"value\": 0}\n";
    assert_eq!(ran, (true, line.to_owned()));
    let told = refuses(&data, "hot_bytes_over_limit");
    assert!(told.starts_with(UNREAD), "{told}");
    fs::write(&sink, lines).expect("the sink's own lines");
    prints(&data, "hot_bytes_over_limit", "1");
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
        eprintln!("{} under the mark {}", named.display(), mark.display());
        prints(named, "projects_onboarded", "0");
        File::create(mark).expect("the mark");
        let refused = || {
            for measure in NAMES {
                assert_eq!(refuses(named, measure), UNOPENED, "{measure}");
            }
            #[cfg(feature = "listener-https")]
            word_ends(named, 1, UNOPENED);
        };
        refused();
        let lock = stores::lock(&data).expect("the root's lock");
        eprintln!("the same with the root held");
        refused();
        drop(lock);
        fs::remove_file(mark).expect("the mark goes");
    }
    let absent = root.place().join("absent");
    let told = format!("{UNOPENED}: the root: entity not found");
    assert_eq!(refuses(&absent, "projects_onboarded"), told);
    #[cfg(feature = "listener-https")]
    word_ends(&absent, 1, &told);
    root.finish();
}

#[cfg(target_os = "linux")]
#[test]
fn a_mark_or_another_root_laid_behind_the_lock_refuses_the_case() {
    let root = Root::new("stopped-behind");
    let (data, link) = (root.data(), root.place().join("link"));
    symlink(&data, &link).expect("a link to the root");
    let (aside, other) = (root.place().join("aside"), root.place().join("other"));
    fs::create_dir(&other).expect("another directory");
    let refused = |act: &dyn Fn()| {
        let (passed, errors) = stepped("projects_onboarded", &link, || {
            let held = held(&data);
            if held {
                act();
            }
            held
        });
        let told = errors.contains(&format!("\n{UNOPENED}\n"));
        let printed = errors.contains("tod-measure");
        assert!(!passed && told && !printed, "{errors}");
    };
    for named in [&data, &link] {
        let mark = named.with_file_name("restoring");
        refused(&|| _ = File::create(&mark).expect("the mark"));
        fs::remove_file(&mark).expect("the mark goes");
    }
    let moves = |from: &Path, to: &Path| fs::rename(from, to).expect("a directory moves");
    refused(&|| {
        moves(&data, &aside);
        moves(&other, &data);
    });
    moves(&data, &other);
    moves(&aside, &data);
    prints(&link, "projects_onboarded", "0");
    root.finish();
}

#[test]
fn the_reader_takes_the_lock_by_the_steps_of_the_word_in_their_order_by_the_sources() {
    let steps = [
        "READ_FLAGS == 0",
        "if marked(root) || root.canonicalize().is_ok_and(|target| marked(&target)) {",
        "let lock = stores::lock(root)",
        "if marked(root) || !lock.stands(root) {",
        "read_link(",
        "if marked(&named) {",
    ];
    for (source, head) in [
        (include_str!("reader.rs"), "\nfn lock("),
        (include_str!("../../src/main.rs"), "\nfn check("),
    ] {
        let (_, body) = source.split_once(head).expect("the function");
        let (body, _) = body.split_once("\n}\n").expect("its end");
        let found = steps.iter().flat_map(|step| body.match_indices(step));
        let mut found: Vec<_> = found.collect();
        found.sort_unstable();
        let found: Vec<_> = found.into_iter().map(|(_, step)| step).collect();
        assert_eq!(found, steps, "{head}");
    }
}

#[test]
fn a_store_cut_short_and_a_sink_line_outside_its_form_refuse_each_case() {
    let (root, _) = of_two_projects("stopped-unread");
    let data = root.data();
    change(&data, "PRAGMA wal_checkpoint(TRUNCATE)");
    let all = |reason: &str| {
        eprintln!("a root that is refused by {reason}");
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
    let told = |probe: &str, reason: &str| {
        eprintln!("the probe: {probe}");
        let refusal = refuses(&data, "projects_onboarded");
        assert_eq!(refusal, format!("{UNREAD}{reason}"), "{probe}");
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
            "UPDATE record SET kind = 99 WHERE kind = 2",
            "an undecoded row",
        ),
        (
            "PRAGMA writable_schema = ON; UPDATE sqlite_schema SET rootpage = (SELECT rootpage FROM sqlite_schema
             WHERE name = 'record_delivery') WHERE name = 'record_wait_task'",
            "a fault of the walk: tree=record_wait_task page=2",
        ),
    ] {
        change(&data, sql);
        told(sql, reason);
        fs::write(&main, &whole).expect("the main file");
    }
    let log = beside(&main, "-wal");
    symlink("store.db", &log).expect("a link at the log's name");
    told("a link at the log's name", LINKED);
    fs::remove_file(&main).expect("the main file goes");
    let none = "no record store";
    told("no main file beside a link at the log's name", none);
    fs::remove_file(&log).expect("the link goes");
    told("no main file", none);
    fs::write(&main, &whole).expect("the main file");
    let sink = data.join(SINK);
    let lines = fs::read_to_string(&sink).expect("the sink's lines");
    let last = lines.lines().last().expect("a line");
    let third = last.replace("line-2", "line-3");
    fs::write(&sink, format!("{lines}{third}\n")).expect("a line of the form");
    prints(&data, "projects_onboarded", "2");
    let payload = r#""payload":""#;
    let (byte, upper) = ([payload, "7b"].concat(), [payload, "7B"].concat());
    assert!(third.contains(&byte), "a payload that opens with a brace");
    let ended = r#"","payload_hash""#;
    for line in [
        String::new(),
        last.to_owned(),
        third.replace(r#""key""#, r#""kei""#),
        third.replace(r#""key":""#, r#""key":"00"#),
        third.replace(r#""destination":""#, r#""destination":"0"#),
        third.replace(ended, &format!("0{ended}")),
        third.replace(payload, &format!("{payload}00")),
        third.replace(&byte, &upper),
        format!("{third} "),
    ] {
        fs::write(&sink, format!("{lines}{line}\n")).expect("a further line");
        told(&line, "line 3 of the sink stands outside its form");
    }
    let linked = data.join(BLOBS).join(format!("{}.db", "0a".repeat(16)));
    symlink("LAYOUT", &linked).expect("a link at a compartment's name");
    fs::write(&sink, &lines).expect("the sink's own lines");
    let other = "a read failed: invalid input parameter";
    told("a link at a compartment's name", other);
    fs::remove_file(&linked).expect("the link goes");
    fs::remove_file(&sink).expect("the sink goes");
    let absent = "a read failed: entity not found";
    told("no sink", &format!("the sink: {absent}"));
    fs::create_dir(&sink).expect("a directory at the sink's name");
    told(
        "a directory at the sink's name",
        &format!("the sink: {other}"),
    );
    fs::remove_dir(&sink).expect("the directory goes");
    fs::write(&sink, lines).expect("the sink");
    for (part, reason) in [(BLOBS, absent), (RECORDS, none)] {
        let at = data.join(part);
        fs::rename(&at, data.join("aside")).expect("a part goes");
        told(&format!("no {part}"), reason);
        symlink("aside", &at).expect("a link at its name");
        told(&format!("a link at {part}"), LINKED);
        fs::remove_file(&at).expect("the link goes");
        File::create(&at).expect("a file at its name");
        told(&format!("a file at {part}"), other);
        fs::remove_file(&at).expect("the file goes");
        fs::rename(data.join("aside"), &at).expect("the part is back");
    }
    prints(&data, "projects_onboarded", "2");
    root.finish();
}
