#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::serve::Host;
use tod::serve::host::HostFns;
use tod::serve::layout::SPOOL;
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::stores;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use support::{Case, Child, OUT, Stopped};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const USAGE_DRILL: &str = "usage: tod drill stop-intake|cancel-wait --destination test --json\n";

const USAGE_LOAD: &str = "usage: tod load burst|concurrent|growth|recovery --json\n";

const SEED_BOUND: u64 = (1 << 53) - 1;

const SIGINT: i32 = 2;

const SIGKILL: i32 = 9;

const SIGNALS: [(&str, i32); 3] = [
    ("int", SIGINT),
    ("term", support::SIGTERM),
    ("kill", SIGKILL),
];

const DRILLS: (&str, usize) = ("TOD_PROOFS_DRILLS", 3);

const LOADS: (&str, usize) = ("TOD_PROOFS_LOADS", 1);

const GROWTH: (&str, usize) = ("TOD_PROOFS_GROWTH", 0);

fn knob((name, default): (&str, usize)) -> usize {
    let set = std::env::var(name).ok();
    set.and_then(|text| text.parse().ok()).unwrap_or(default)
}

#[derive(Clone, Copy)]
struct Word {
    name: &'static str,
    args: &'static [&'static str],
    figures: &'static [&'static str],
}

impl Word {
    fn drill(&self) -> bool {
        self.args[0] == "drill"
    }

    fn passed(&self) -> &'static str {
        if self.drill() { "pass" } else { "figures" }
    }

    fn refused(&self) -> &'static str {
        if self.drill() { "invalid" } else { "directory" }
    }

    fn unbuilt(&self) -> &'static str {
        if self.drill() { "invalid" } else { "workload" }
    }

    fn sets_up(&self) -> bool {
        self.drill() || self.name == "concurrent"
    }
}

const fn drill(name: &'static str, args: &'static [&'static str]) -> Word {
    Word {
        name,
        args,
        figures: &[],
    }
}

const fn load(
    name: &'static str,
    args: &'static [&'static str],
    figures: &'static [&'static str],
) -> Word {
    Word {
        name,
        args,
        figures,
    }
}

const STOP_INTAKE: Word = drill(
    "stop-intake",
    &["drill", "stop-intake", "--destination", "test", "--json"],
);

const CANCEL_WAIT: Word = drill(
    "cancel-wait",
    &["drill", "cancel-wait", "--destination", "test", "--json"],
);

const BURST: Word = load(
    "burst",
    &["load", "burst", "--json"],
    &["burst_intake", "oldest_pending_age"],
);

const CONCURRENT: Word = load(
    "concurrent",
    &["load", "concurrent", "--json"],
    &["oldest_pending_age", "runs"],
);

const RECOVERY: Word = load(
    "recovery",
    &["load", "recovery", "--json"],
    &["recovery_throughput", "items"],
);

const GROWTH_WORD: Word = load(
    "growth",
    &["load", "growth", "--json"],
    &["hot_bytes", "bytes_per_event", "events"],
);

const WORDS: [Word; 5] = [STOP_INTAKE, CANCEL_WAIT, BURST, CONCURRENT, RECOVERY];

struct Ran {
    pid: u32,
    code: Option<i32>,
    signal: Option<i32>,
    out: String,
    err: String,
    took: Duration,
}

fn command(word: &Word, parent: Option<&Path>, dir: &Path) -> Command {
    let mut command = Command::new(TOD);
    command
        .args(word.args)
        .current_dir(dir)
        .stdin(Stdio::null());
    match parent {
        Some(parent) => command.env("TMPDIR", parent),
        None => command.env_remove("TMPDIR"),
    };
    command
}

fn ran(mut command: Command) -> Ran {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let began = Instant::now();
    let child = command.spawn().expect("the built binary runs");
    let pid = child.id();
    let output = child.wait_with_output().expect("the command's end");
    Ran {
        pid,
        code: output.status.code(),
        signal: output.status.signal(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: began.elapsed(),
    }
}

fn masked_now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let nanos = now.expect("a clock behind the epoch").as_nanos();
    u64::try_from(nanos & u128::from(SEED_BOUND)).expect("53 bits")
}

fn read(word: &Word, ran: &Ran) -> String {
    let name = word.name;
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (Some(0), ""),
        "tod {name}: standard output {:?}",
        ran.out
    );
    let line = ran.out.strip_suffix('\n').expect("a line's end");
    assert!(!line.contains('\n'), "tod {name}: one line: {line:?}");
    let value: serde_json::Value = serde_json::from_str(line).expect("a JSON object");
    if word.drill() {
        let seed = value["seed"].as_u64().expect("a seed");
        assert!(seed <= SEED_BOUND, "tod {name}: the seed {seed}");
        let result = value["result"].as_str().expect("a result").to_owned();
        let (invariant, fault) = match name {
            "stop-intake" => ("I5", "delay"),
            _ => ("I3", "reorder"),
        };
        let whole = format!(
            r#"{{"v":1,"drill":"{name}","result":"{result}","seed":{seed},"invariants":["{invariant}"],"faults":["{fault}"],"violations":[]}}"#
        );
        assert_eq!(line, whole, "tod {name}: the line's bytes");
        return result;
    }
    if let Some(error) = value.get("error").and_then(serde_json::Value::as_str) {
        let whole = format!(r#"{{"v":1,"load":"{name}","figures":{{}},"error":"{error}"}}"#);
        assert_eq!(line, whole, "tod {name}: the line's bytes");
        return error.to_owned();
    }
    let figures = value["figures"].as_object().expect("the figures");
    assert_eq!(figures.len(), word.figures.len(), "tod {name}: {line}");
    let mut at = 0;
    for figure in word.figures {
        let key = format!(r#""{figure}":"#);
        let found = line[at..].find(&key);
        at += found.unwrap_or_else(|| panic!("tod {name}: {figure} in its place: {line}"));
        let number = figures[*figure].as_f64().expect("a JSON number");
        assert!(number.is_finite() && number > 0.0, "tod {name}: {line}");
    }
    "figures".to_owned()
}

fn made(dir: &Path, name: &str, mode: u32) -> PathBuf {
    let path = dir.join(name);
    fs::create_dir_all(&path).expect("a made directory");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the directory's mode");
    path
}

#[derive(Debug, Default, Clone, Copy)]
struct Tree {
    dirs: u64,
    files: u64,
    bytes: u64,
    disk: u64,
}

fn tree(path: &Path, into: &mut Tree) {
    let Ok(found) = fs::symlink_metadata(path) else {
        return;
    };
    if !found.is_dir() {
        into.files += 1;
        into.bytes += found.len();
        into.disk += found.blocks() * 512;
        return;
    }
    into.dirs += 1;
    let Ok(listing) = fs::read_dir(path) else {
        return;
    };
    for entry in listing.flatten() {
        tree(&entry.path(), into);
    }
}

fn names(dir: &Path) -> BTreeSet<String> {
    let listing = support::listing(dir);
    listing.into_iter().map(|(name, _)| name).collect()
}

fn own_entry(parent: &Path, name: &str, pid: u32) -> Tree {
    let prefix = format!("tod-{pid}-");
    let nanos = name.strip_prefix(&prefix).unwrap_or("");
    let digits = !nanos.is_empty() && nanos.bytes().all(|byte| byte.is_ascii_digit());
    assert!(digits, "the entry {name} of the process {pid}");
    let path = parent.join(name);
    let found = fs::symlink_metadata(&path).expect("the entry reads");
    assert!(found.is_dir(), "{name} is a directory");
    assert_eq!(found.mode() & 0o7777, 0o700, "the mode of {name}");
    let mut held = Tree::default();
    tree(&path, &mut held);
    held
}

fn left(before: &BTreeSet<String>, parent: &Path, pid: u32) -> Option<Tree> {
    let after = names(parent);
    let gone: Vec<&String> = before.difference(&after).collect();
    assert!(gone.is_empty(), "entries that went: {gone:?}");
    let new: Vec<&String> = after.difference(before).collect();
    assert!(new.len() <= 1, "one entry at most: {new:?}");
    new.first().map(|name| own_entry(parent, name, pid))
}

#[test]
fn a_refused_line_of_drill_or_load_ends_at_status_2_with_its_usage_line_and_makes_nothing() {
    let case = Case::new("proofs-usage");
    let parent = made(case.root(), "parent", 0o700);
    let lines: [&[&str]; 22] = [
        &["drill"],
        &["drill", "--json"],
        &["drill", "stop-intake"],
        &["drill", "stop-intake", "--json"],
        &["drill", "stop-intake", "--destination", "test"],
        &["drill", "stop-intake", "--json", "--destination", "test"],
        &["drill", "stop-intake", "--destination", "live", "--json"],
        &["drill", "stop-intake", "--destination", "private", "--json"],
        &[
            "drill",
            "stop-intake",
            "--destination",
            "test",
            "--json",
            "x",
        ],
        &[
            "drill",
            "kill-after-accept",
            "--destination",
            "test",
            "--json",
        ],
        &["drill", "STOP-INTAKE", "--destination", "test", "--json"],
        &["drill", "all", "--destination", "test", "--json"],
        &["drill", "--help"],
        &["load"],
        &["load", "--json"],
        &["load", "burst"],
        &["load", "--json", "burst"],
        &["load", "burst", "--json", "x"],
        &["load", "burst", "recovery", "--json"],
        &["load", "all", "--json"],
        &["load", "BURST", "--json"],
        &["load", "--help"],
    ];
    for line in lines {
        let mut command = Command::new(TOD);
        command.args(line).current_dir(case.root());
        command.env("TMPDIR", &parent).stdin(Stdio::null());
        let ran = ran(command);
        let usage = if line[0] == "drill" {
            USAGE_DRILL
        } else {
            USAGE_LOAD
        };
        assert_eq!(
            (ran.code, ran.out.as_str(), ran.err.as_str()),
            (Some(2), "", usage),
            "tod {}",
            line.join(" ")
        );
        assert!(names(&parent).is_empty(), "tod {}", line.join(" "));
        println!("usage: status=2 line=tod {}", line.join(" "));
    }
    case.finish();
}

fn counted(word: &Word) -> usize {
    let only = std::env::var("TOD_PROOFS_ONLY").ok();
    if only.is_some_and(|only| only.split(',').all(|name| name != word.name)) {
        return 0;
    }
    if word.drill() {
        knob(DRILLS)
    } else if word.name == "growth" {
        knob(GROWTH)
    } else {
        knob(LOADS)
    }
}

fn seed_of(ran: &Ran) -> u64 {
    let value: serde_json::Value = serde_json::from_str(ran.out.trim_end()).expect("a line");
    value["seed"].as_u64().expect("a seed")
}

fn played_again(word: &Word, seed: u64, parent: &Path) -> String {
    let drill = tod::drill::Drill::named(word.name).expect("a drill's name");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let recovery = tod::drill::Recovery::Played;
    let played = tod::drill::world::run(drill, seed, parent, recovery, &mut out, &mut err);
    assert!(
        played.is_ok() && err.is_empty(),
        "the seed {seed} played again"
    );
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn each_word_alone_prints_its_one_line_at_status_0_and_leaves_its_parent_as_it_found_it() {
    let case = Case::new("proofs-alone");
    let parent = made(case.root(), "parent", 0o700);
    let dir = made(case.root(), "dir", 0o700);
    let mut seeds = BTreeSet::new();
    for word in WORDS.iter().chain([&GROWTH_WORD]) {
        for nth in 1..=counted(word) {
            let before = masked_now();
            let mut command = command(word, Some(&parent), &dir);
            command.env("TOD_SEED", "7");
            let ran = ran(command);
            let behind = masked_now();
            let result = read(word, &ran);
            assert_eq!(result, word.passed(), "tod {}: {}", word.name, ran.out);
            assert!(names(&parent).is_empty(), "the parent behind {}", word.name);
            assert!(names(&dir).is_empty(), "the directory of {}", word.name);
            if word.drill() {
                let seed = seed_of(&ran);
                let read = (before..=behind).contains(&seed);
                assert!(
                    read || before > behind,
                    "the seed {seed} of {before}..{behind}"
                );
                assert!(seeds.insert(seed), "a second drill at the seed {seed}");
                assert_eq!(
                    played_again(word, seed, &parent),
                    ran.out,
                    "the seed {seed}"
                );
                assert!(
                    names(&parent).is_empty(),
                    "the parent behind the seed {seed}"
                );
            }
            println!(
                "alone: word={} nth={nth} took_ms={} line={}",
                word.name,
                ran.took.as_millis(),
                ran.out.trim_end()
            );
        }
    }
    case.finish();
}

const POLL: Duration = Duration::from_micros(500);

const DEFAULT: &str = "/var/tmp";

fn stands_in_default(pid: u32) -> bool {
    let prefix = format!("tod-{pid}-");
    let listing = fs::read_dir(DEFAULT).expect("the default parent lists");
    let named = |entry: fs::DirEntry| entry.file_name().to_string_lossy().starts_with(&prefix);
    listing.flatten().any(named)
}

fn seen_in_default(word: &Word, tmpdir: Option<&str>, dir: &Path) -> (Ran, bool) {
    let mut command = command(word, None, dir);
    if let Some(tmpdir) = tmpdir {
        command.env("TMPDIR", tmpdir);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let began = Instant::now();
    let mut child = command.spawn().expect("the built binary runs");
    let pid = child.id();
    let mut seen = false;
    while child.try_wait().expect("the command's status").is_none() {
        seen |= stands_in_default(pid);
        std::thread::sleep(POLL);
    }
    let output = child.wait_with_output().expect("the command's end");
    let ran = Ran {
        pid,
        code: output.status.code(),
        signal: output.status.signal(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: began.elapsed(),
    };
    assert!(!stands_in_default(pid), "an entry of {pid} under {DEFAULT}");
    (ran, seen)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Parent {
    Takes,
    Refuses,
    KeepsEach,
    KeepsSetUp,
}

fn off_xfs() -> Option<PathBuf> {
    let shm = Path::new("/dev/shm");
    let kind = (HostFns::system().file_system)(shm)?;
    if kind == tod::serve::host::XFS {
        return None;
    }
    let path = shm.join(format!(
        "tod-proofs-{}-{}",
        std::process::id(),
        masked_now()
    ));
    fs::create_dir(&path).ok()?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).ok()?;
    Some(path)
}

fn under_mask(word: &Word, mask: &str, parent: &Path, dir: &Path) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", r#"umask "$1" && shift && exec "$0" "$@""#]);
    command.arg(TOD).arg(mask).args(word.args);
    command.current_dir(dir).env("TMPDIR", parent);
    command.stdin(Stdio::null());
    command
}

fn judged(label: &str, word: &Word, kind: Parent, ran: &Ran, left: Option<Tree>) {
    let result = read(word, ran);
    let (wanted, kept) = match kind {
        Parent::Takes => (word.passed(), false),
        Parent::Refuses => (word.refused(), false),
        Parent::KeepsEach => (word.unbuilt(), true),
        Parent::KeepsSetUp if word.sets_up() => (word.unbuilt(), true),
        Parent::KeepsSetUp => (word.passed(), false),
    };
    println!(
        "parent: row={label} word={} result={result} left={left:?} took_ms={} line={}",
        word.name,
        ran.took.as_millis(),
        ran.out.trim_end()
    );
    assert_eq!(result, wanted, "{label}: tod {}: {}", word.name, ran.out);
    assert_eq!(left.is_some(), kept, "{label}: tod {}: {left:?}", word.name);
}

#[test]
fn the_parent_follows_tmpdir_and_a_parent_that_is_refused_takes_no_entry() {
    let case = Case::new("proofs-parents");
    let root = case.root().to_path_buf();
    let dir = made(&root, "dir", 0o700);
    made(&dir, "relative", 0o700);
    let target = made(&root, "target", 0o700);
    made(&target, "under", 0o700);
    std::os::unix::fs::symlink(&target, root.join("link")).expect("a link");
    fs::write(root.join("file"), b"").expect("a file");
    let letters = ["l", "m", "n", "o", "p"];
    let long = letters
        .iter()
        .fold(root.clone(), |path, letter| path.join(letter.repeat(200)));
    fs::create_dir_all(&long).expect("a long path");
    let plain = made(&root, "plain", 0o700);
    let mut rows = vec![
        ("sticky-1777", made(&root, "sticky", 0o1777), Parent::Takes),
        ("plain-0700", plain.clone(), Parent::Takes),
        ("open-0777", made(&root, "open", 0o777), Parent::Refuses),
        ("group-0770", made(&root, "group", 0o770), Parent::Refuses),
        ("link", root.join("link"), Parent::Refuses),
        (
            "under-a-link",
            root.join("link").join("under"),
            Parent::Refuses,
        ),
        ("absent", root.join("absent"), Parent::Refuses),
        ("file", root.join("file"), Parent::Refuses),
        ("long", long, Parent::KeepsEach),
    ];
    let off = off_xfs();
    match &off {
        Some(off) => rows.push(("off-xfs", off.clone(), Parent::KeepsSetUp)),
        None => {
            println!("parent: row=off-xfs left out: /dev/shm stands on XFS or takes no directory")
        }
    }
    for (label, parent, kind) in &rows {
        for word in &WORDS {
            let before = if parent.is_dir() {
                names(parent)
            } else {
                BTreeSet::new()
            };
            let ran = ran(command(word, Some(parent), &dir));
            let left = if parent.is_dir() {
                left(&before, parent, ran.pid)
            } else {
                None
            };
            judged(label, word, *kind, &ran, left);
        }
    }
    let masks = [
        ("mask-0077", "0077", Parent::Takes),
        ("mask-0177", "0177", Parent::KeepsSetUp),
        ("mask-0777", "0777", Parent::KeepsSetUp),
    ];
    for (label, mask, kind) in masks {
        for word in &WORDS {
            let before = names(&plain);
            let ran = ran(under_mask(word, mask, &plain, &dir));
            let left = left(&before, &plain, ran.pid);
            judged(label, word, kind, &ran, left);
        }
    }
    if fs::metadata(DEFAULT).is_ok_and(|found| found.is_dir()) {
        let values = [
            ("absent", None),
            ("empty", Some("")),
            ("relative", Some("relative")),
        ];
        for (label, value) in values {
            for word in [&STOP_INTAKE, &RECOVERY] {
                let (ran, seen) = seen_in_default(word, value, &dir);
                let result = read(word, &ran);
                println!(
                    "parent: row=tmpdir-{label} word={} result={result} seen_under_var_tmp={seen}",
                    word.name
                );
                assert_eq!(result, word.passed(), "TMPDIR {label}: {}", ran.out);
                assert!(
                    seen || word.drill(),
                    "TMPDIR {label}: no entry under {DEFAULT}"
                );
            }
        }
    } else {
        println!("parent: the rows of {DEFAULT} left out: no such directory");
    }
    assert_eq!(names(&dir), BTreeSet::from(["relative".to_owned()]));
    assert!(names(&dir.join("relative")).is_empty(), "a relative TMPDIR");
    if let Some(off) = off {
        owned(&off);
        fs::remove_dir_all(&off).expect("the directory off XFS is removed");
    }
    owned(&root);
    case.finish();
}

fn owned(path: &Path) {
    let Ok(found) = fs::symlink_metadata(path) else {
        return;
    };
    if !found.is_dir() {
        return;
    }
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    let Ok(listing) = fs::read_dir(path) else {
        return;
    };
    for entry in listing.flatten() {
        owned(&entry.path());
    }
}

fn full() -> Stdio {
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    Stdio::from(full.expect("/dev/full opens"))
}

fn unwritten(word: &Word, parent: &Path, dir: &Path, sink: &str) -> (Option<i32>, String, u32) {
    let mut command = if sink == "closed" {
        let mut command = Command::new("sh");
        command.args(["-c", r#"exec "$0" "$@" >&-"#]).arg(TOD);
        command
            .args(word.args)
            .current_dir(dir)
            .env("TMPDIR", parent);
        command.stdin(Stdio::null());
        command
    } else {
        command(word, Some(parent), dir)
    };
    command.stderr(Stdio::piped());
    command.stdout(if sink == "full" {
        full()
    } else {
        Stdio::piped()
    });
    let mut child = command.spawn().expect("the built binary runs");
    drop(child.stdout.take());
    let pid = child.id();
    let output = child.wait_with_output().expect("the command's end");
    let err = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.code(), err, pid)
}

#[test]
fn a_line_that_standard_output_does_not_take_ends_at_status_1_and_a_closed_one_at_status_0() {
    let case = Case::new("proofs-unwritten");
    let parent = made(case.root(), "parent", 0o700);
    let dir = made(case.root(), "dir", 0o700);
    for word in [&STOP_INTAKE, &CANCEL_WAIT, &RECOVERY] {
        let kind = if word.drill() { "drill" } else { "load" };
        for sink in ["full", "reader-gone", "closed"] {
            let before = names(&parent);
            let (code, err, pid) = unwritten(word, &parent, &dir, sink);
            let left = left(&before, &parent, pid);
            println!(
                "unwritten: word={} sink={sink} status={code:?} err={:?} left={left:?}",
                word.name,
                err.trim_end()
            );
            if sink == "closed" {
                assert_eq!((code, err.as_str()), (Some(0), ""), "{}", word.name);
                assert!(left.is_none(), "{}: {left:?}", word.name);
                continue;
            }
            let line = format!("tod {kind}: standard output failed\n");
            assert_eq!((code, err), (Some(1), line), "{} to {sink}", word.name);
            let emptied = left.is_some_and(|tree| (tree.dirs, tree.files) == (1, 0));
            assert_eq!(emptied, word.drill(), "{} to {sink}: {left:?}", word.name);
            assert!(left.is_some() == word.drill(), "{}: {left:?}", word.name);
        }
    }
    case.finish();
}

const STEPS: (&str, usize) = ("TOD_PROOFS_STEPS", 2);

fn ignored(signal: i32) -> bool {
    let status = fs::read_to_string("/proc/self/status").expect("the process's status reads");
    let line = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    let mask = u64::from_str_radix(line.expect("the ignored set").trim(), 16);
    mask.expect("a mask") & (1 << (signal - 1)) != 0
}

fn end_at(word: &Word, parent: &Path, dir: &Path, signal: i32, delay: Duration) -> Ran {
    let mut command = command(word, Some(parent), dir);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().expect("the built binary runs");
    let began = Instant::now();
    let mut ended = false;
    while began.elapsed() < delay && !ended {
        let left = delay.saturating_sub(began.elapsed());
        if left > Duration::from_millis(2) {
            ended = child.try_wait().expect("the command's status").is_some();
            std::thread::sleep(Duration::from_millis(1));
        } else {
            std::hint::spin_loop();
        }
    }
    let pid = child.id();
    assert!(ended || support::signal(pid, signal), "the signal is sent");
    let output = child.wait_with_output().expect("the command's end");
    Ran {
        pid,
        code: output.status.code(),
        signal: output.status.signal(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: began.elapsed(),
    }
}

#[derive(Default)]
struct Ended {
    rounds: u64,
    by_signal: u64,
    silent: u64,
    kept: u64,
    kept_behind_a_line: u64,
    disk: u64,
    largest: u64,
}

fn ended_round(
    word: &Word,
    parent: &Path,
    dir: &Path,
    sent: (&str, i32),
    delay: Duration,
) -> Ended {
    let (signal_name, signal) = sent;
    let before = names(parent);
    let ran = end_at(word, parent, dir, signal, delay);
    let left = left(&before, parent, ran.pid);
    let by_signal = match (ran.signal, ran.code) {
        (Some(ended), _) if ended == signal => true,
        (None, Some(0)) => false,
        other => panic!("tod {} ended {other:?}: {:?}", word.name, ran.err),
    };
    let printed = !ran.out.is_empty();
    assert_eq!(ran.err, "", "tod {}: standard error", word.name);
    assert!(
        !printed || ran.out.ends_with('\n'),
        "a whole line: {:?}",
        ran.out
    );
    if !by_signal {
        assert_eq!(
            read(word, &ran),
            word.passed(),
            "tod {}: {}",
            word.name,
            ran.out
        );
        assert!(
            left.is_none(),
            "tod {} ended by itself: {left:?}",
            word.name
        );
    }
    println!(
        "ended: word={} signal={signal_name} delay_us={} by_signal={by_signal} printed={printed} \
         left={left:?}",
        word.name,
        delay.as_micros()
    );
    let disk = left.map_or(0, |tree| tree.disk);
    Ended {
        rounds: 1,
        by_signal: u64::from(by_signal),
        silent: u64::from(by_signal && !printed),
        kept: u64::from(left.is_some()),
        kept_behind_a_line: u64::from(left.is_some() && printed),
        disk,
        largest: disk,
    }
}

impl Ended {
    fn add(&mut self, other: &Self) {
        self.rounds += other.rounds;
        self.by_signal += other.by_signal;
        self.silent += other.silent;
        self.kept += other.kept;
        self.kept_behind_a_line += other.kept_behind_a_line;
        self.disk += other.disk;
        self.largest = self.largest.max(other.largest);
    }
}

fn sent() -> Vec<(&'static str, i32)> {
    let sent = SIGNALS.iter().filter(|(_, signal)| !ignored(*signal));
    sent.copied().collect()
}

#[test]
fn a_word_that_a_signal_ends_leaves_its_own_directory_and_the_next_word_passes_beside_it() {
    let case = Case::new("proofs-ended");
    let dir = made(case.root(), "dir", 0o700);
    let (steps, signals) = (knob(STEPS).max(1), sent());
    let steps = u32::try_from(steps).expect("a count of steps");
    for word in WORDS.iter().chain([&GROWTH_WORD]) {
        if counted(word) == 0 {
            continue;
        }
        let parent = made(case.root(), word.name, 0o700);
        let whole = ran(command(word, Some(&parent), &dir));
        assert_eq!(read(word, &whole), word.passed(), "{}", whole.out);
        let mut total = Ended::default();
        for step in 0..steps {
            for signal in &signals {
                let delay = whole.took * (2 * step + 1) / (2 * steps);
                total.add(&ended_round(word, &parent, &dir, *signal, delay));
            }
        }
        let before = names(&parent);
        let next = ran(command(word, Some(&parent), &dir));
        assert_eq!(read(word, &next), word.passed(), "{}", next.out);
        assert_eq!(
            names(&parent),
            before,
            "the parent behind the next {}",
            word.name
        );
        println!(
            "ended-total: word={} length_ms={} rounds={} by_signal={} silent={} kept={} \
             kept_behind_a_line={} disk_bytes={} largest_disk_bytes={} standing={}",
            word.name,
            whole.took.as_millis(),
            total.rounds,
            total.by_signal,
            total.silent,
            total.kept,
            total.kept_behind_a_line,
            total.disk,
            total.largest,
            before.len()
        );
        assert_eq!(total.kept, u64::try_from(before.len()).expect("a count"));
    }
    assert!(names(&dir).is_empty(), "the working directory of the words");
    owned(case.root());
    case.finish();
}

const SIGCONT: i32 = 18;

const SIGSTOP: i32 = 19;

const STALLS: (&str, usize) = ("TOD_PROOFS_STALLS", 1);

const STALL_MS: (&str, usize) = ("TOD_PROOFS_STALL_MS", 5_500);

fn stalled(word: &Word, parent: &Path, dir: &Path, delay: Duration, stall: Duration) -> Ran {
    let mut command = command(word, Some(parent), dir);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = command.spawn().expect("the built binary runs");
    let began = Instant::now();
    while began.elapsed() < delay {
        std::hint::spin_loop();
    }
    let pid = child.id();
    assert!(support::signal(pid, SIGSTOP), "the stop is sent");
    std::thread::sleep(stall);
    assert!(support::signal(pid, SIGCONT), "the continue is sent");
    let output = child.wait_with_output().expect("the command's end");
    Ran {
        pid,
        code: output.status.code(),
        signal: output.status.signal(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: began.elapsed(),
    }
}

#[test]
fn a_drill_that_is_suspended_and_continued_prints_a_pass_or_invalid_and_keeps_what_invalid_left() {
    let case = Case::new("proofs-stalled");
    let dir = made(case.root(), "dir", 0o700);
    let rounds = u32::try_from(knob(STALLS).max(1)).expect("a count of rounds");
    let stall = Duration::from_millis(knob(STALL_MS) as u64);
    for word in [&STOP_INTAKE, &CANCEL_WAIT] {
        let parent = made(case.root(), word.name, 0o700);
        let whole = ran(command(word, Some(&parent), &dir));
        assert_eq!(read(word, &whole), word.passed(), "{}", whole.out);
        let mut results: BTreeMap<String, usize> = BTreeMap::new();
        for round in 0..rounds {
            let delay = whole.took * (2 * round + 1) / (2 * rounds);
            let before = names(&parent);
            let ran = stalled(word, &parent, &dir, delay, stall);
            let result = read(word, &ran);
            let left = left(&before, &parent, ran.pid);
            println!(
                "stalled: word={} delay_us={} stall_ms={} result={result} left={left:?}",
                word.name,
                delay.as_micros(),
                stall.as_millis()
            );
            assert!(matches!(result.as_str(), "pass" | "invalid"), "{}", ran.out);
            assert_eq!(left.is_some(), result == "invalid", "{}: {left:?}", ran.out);
            *results.entry(result).or_default() += 1;
        }
        println!(
            "stalled-total: word={} length_ms={} {results:?}",
            word.name,
            whole.took.as_millis()
        );
    }
    owned(case.root());
    case.finish();
}

const AT_ONCE: (&str, usize) = ("TOD_PROOFS_AT_ONCE", 3);

#[test]
fn words_at_once_under_one_parent_each_print_a_pass_and_leave_nothing() {
    let case = Case::new("proofs-at-once");
    let parent = made(case.root(), "parent", 0o700);
    let dir = made(case.root(), "dir", 0o700);
    let count = knob(AT_ONCE).max(1);
    let mut groups: Vec<(&str, Vec<&Word>)> = Vec::new();
    for word in &WORDS {
        groups.push((word.name, vec![word; count]));
    }
    groups.push(("all", WORDS.iter().cycle().take(5 * count).collect()));
    let (mut others, mut seeds, mut drills) = (Vec::new(), BTreeSet::new(), 0);
    for (group, words) in groups {
        let mut started = Vec::new();
        for word in words {
            let mut command = command(word, Some(&parent), &dir);
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            let child = command.spawn().expect("the built binary runs");
            started.push((word, Instant::now(), child));
        }
        for (word, began, child) in started {
            let pid = child.id();
            let output = child.wait_with_output().expect("the command's end");
            let ran = Ran {
                pid,
                code: output.status.code(),
                signal: output.status.signal(),
                out: String::from_utf8_lossy(&output.stdout).into_owned(),
                err: String::from_utf8_lossy(&output.stderr).into_owned(),
                took: began.elapsed(),
            };
            let result = read(word, &ran);
            println!(
                "at-once: group={group} word={} result={result} took_ms={} line={}",
                word.name,
                ran.took.as_millis(),
                ran.out.trim_end()
            );
            if word.drill() {
                drills += 1;
                seeds.insert(seed_of(&ran));
            }
            if result != word.passed() {
                others.push(format!("{group}: {}", ran.out.trim_end()));
            }
        }
        assert!(
            names(&parent).is_empty(),
            "the parent behind the group {group}"
        );
    }
    println!(
        "at-once-total: drills={drills} seeds={} others={}",
        seeds.len(),
        others.len()
    );
    assert!(others.is_empty(), "a word beside others: {others:?}");
    case.finish();
}

const CHILD: &str = "child";

const UP: &str = "up";

const CHILD_DEADLINE: Duration = Duration::from_secs(900);

const WAIT: Duration = Duration::from_millis(50);

#[test]
fn child() {
    let Some((_, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let tls = support::read_tls();
    let runs = Arc::new(AtomicU64::new(0));
    let ended = Arc::new(AtomicBool::new(false));
    let (asked, raised) = (Arc::clone(&runs), Arc::clone(&ended));
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else {
                break;
            };
            if line == "runs" {
                println!("runs e={}", asked.load(Ordering::SeqCst));
            }
        }
        raised.store(true, Ordering::SeqCst);
    });
    let wait: Wait = Box::new(move |_| {
        std::thread::sleep(WAIT);
        if ended.load(Ordering::SeqCst) {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(Stepped::Passed(pass)) = stop
            && matches!(pass.did, PassKind::Ended(_))
        {
            runs.fetch_add(1, Ordering::SeqCst);
        }
    });
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops,
        fns: HostFns::system(),
    };
    let status = tod::serve::entry(words, &root, host, tls);
    std::process::exit(i32::from(status));
}

fn service(root: &Path) -> Child {
    let mut command = support::rerun(CHILD, UP, root, &support::LINE);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = Child::within(command, UP, CHILD_DEADLINE);
    child.feed(support::keys().text().as_bytes());
    child
}

struct Live(Child);

impl Live {
    fn start(root: &Path) -> Result<Self, Stopped> {
        let mut child = service(root);
        loop {
            let line = child.read_line(OUT, "")?;
            if support::started(&line).is_some() {
                return Ok(Self(child));
            }
        }
    }

    fn runs(&mut self) -> u64 {
        self.0
            .write_input(b"runs\n")
            .expect("the service takes a line");
        let line = self.0.read_line(OUT, "runs ");
        let line = line.unwrap_or_else(|stopped| panic!("the service: {}", stopped.why));
        let count = line
            .split_whitespace()
            .find_map(|word| word.strip_prefix("e="));
        count
            .and_then(|count| count.parse().ok())
            .expect("a count of runs")
    }

    fn term(mut self) -> support::Ran {
        assert!(self.0.signal(support::SIGTERM), "the stop signal is sent");
        self.0.ended()
    }
}

fn arrival(id: &str) -> Arrival {
    let text = "b".repeat(64);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

fn whole_rows(data: &Path, ids: &[String]) -> bool {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    for event in &events {
        *keys.entry(event.delivery_id.key().as_str()).or_default() += 1;
    }
    let once = ids.iter().all(|id| keys.get(id.as_str()) == Some(&1));
    let handled = events
        .iter()
        .all(|event| event.status == EventStatus::Handled);
    let done = tasks.iter().all(|task| task.state == TaskState::Done);
    println!(
        "rows: arrivals={} events={} tasks={} once={once} handled={handled} done={done}",
        ids.len(),
        events.len(),
        tasks.len()
    );
    once && handled && done && events.len() == ids.len() && tasks.len() == ids.len()
}

const BATCH: (&str, usize) = ("TOD_PROOFS_BATCH", 200);

const ASK: Duration = Duration::from_millis(100);

const DRAIN: Duration = Duration::from_secs(600);

struct Beside<'a> {
    root: &'a Path,
    parent: &'a Path,
    spool: IntakeSpool,
    live: Live,
    ids: Vec<String>,
    others: Vec<String>,
}

fn collected(word: &Word, child: std::process::Child, began: Instant) -> Option<String> {
    let pid = child.id();
    let output = child.wait_with_output().expect("the command's end");
    let ran = Ran {
        pid,
        code: output.status.code(),
        signal: output.status.signal(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        err: String::from_utf8_lossy(&output.stderr).into_owned(),
        took: began.elapsed(),
    };
    let result = read(word, &ran);
    println!(
        "beside-word: word={} result={result} took_ms={} line={}",
        word.name,
        ran.took.as_millis(),
        ran.out.trim_end()
    );
    (result != word.passed()).then(|| ran.out.trim_end().to_owned())
}

impl Beside<'_> {
    fn finished(&mut self, word: &Word, child: std::process::Child, began: Instant) {
        self.others.extend(collected(word, child, began));
    }

    fn drain(&mut self, label: &str, words: &[&Word]) {
        let batch = knob(BATCH);
        let target = self.live.runs() + u64::try_from(batch).expect("a count");
        let began = Instant::now();
        let mut running: Option<(&Word, std::process::Child, Instant)> = None;
        let mut asked = Instant::now();
        let (mut next, mut fed, mut said) = (0, 0, 0);
        let mut fed_in = Duration::ZERO;
        loop {
            if let Some((word, mut child, since)) = running.take() {
                if child.try_wait().expect("the command's status").is_some() {
                    self.finished(word, child, since);
                } else {
                    running = Some((word, child, since));
                }
            }
            if running.is_none() && !words.is_empty() {
                let word = words[next % words.len()];
                let mut command = command(word, Some(self.parent), self.root);
                command.stdout(Stdio::piped()).stderr(Stdio::piped());
                let child = command.spawn().expect("the built binary runs");
                running = Some((word, child, Instant::now()));
                (next, said) = (next + 1, said + 1);
            }
            for _ in 0..20.min(batch - fed) {
                let id = format!("{label}-{fed:05}");
                let appended = self.spool.append(&support::source(), &arrival(&id));
                appended.expect("the append returns");
                self.ids.push(id);
                fed += 1;
                if fed == batch {
                    fed_in = began.elapsed();
                }
            }
            if fed == batch && asked.elapsed() >= ASK {
                asked = Instant::now();
                if self.live.runs() >= target {
                    break;
                }
            }
            assert!(
                began.elapsed() < DRAIN,
                "{label}: no drain within {DRAIN:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let drained = began.elapsed();
        if let Some((word, child, since)) = running {
            self.finished(word, child, since);
        }
        println!(
            "beside: with={label} arrivals={batch} fed_ms={} fed_and_drained_ms={} words_started={said}",
            fed_in.as_millis(),
            drained.as_millis()
        );
    }
}

#[test]
fn a_word_beside_a_running_service_leaves_the_root_to_the_service() {
    let case = Case::new("proofs-beside");
    let other = Case::new("proofs-beside-parent");
    let parent = made(other.root(), "parent", 0o700);
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    let live = Live::start(case.root());
    let live = live.unwrap_or_else(|stopped| panic!("the first start: {}", stopped.why));
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let mut beside = Beside {
        root: case.root(),
        parent: &parent,
        spool,
        live,
        ids: Vec::new(),
        others: Vec::new(),
    };
    let rounds: [(&str, &[&Word]); 7] = [
        ("alone-1", &[]),
        ("drills", &[&STOP_INTAKE, &CANCEL_WAIT]),
        ("burst", &[&BURST]),
        ("concurrent", &[&CONCURRENT]),
        ("recovery", &[&RECOVERY]),
        (
            "all",
            &[&STOP_INTAKE, &BURST, &CANCEL_WAIT, &CONCURRENT, &RECOVERY],
        ),
        ("alone-2", &[]),
    ];
    for (label, words) in rounds {
        beside.drain(label, words);
    }
    let Beside {
        live, ids, others, ..
    } = beside;
    assert_eq!(names(case.root()), BTreeSet::from(["var".to_owned()]));
    let kept = ["data", "health.json"].map(str::to_owned);
    assert_eq!(
        names(layout.tod()),
        BTreeSet::from(kept),
        "the names of var/tod"
    );
    assert!(names(&parent).is_empty(), "the parent of the words");
    let ran = live.term();
    assert_eq!(
        ran.status.signal(),
        Some(support::SIGTERM),
        "{}",
        ran.status
    );
    assert!(whole_rows(&data, &ids), "the rows behind the words");
    assert!(others.is_empty(), "a word beside the service: {others:?}");
    let again = Live::start(case.root());
    let again = again.unwrap_or_else(|stopped| panic!("the next start: {}", stopped.why));
    let ran = again.term();
    assert_eq!(
        ran.status.signal(),
        Some(support::SIGTERM),
        "{}",
        ran.status
    );
    let mut status = Command::new(TOD);
    status.arg("status").arg(&data).stdin(Stdio::null());
    let said = status.output().expect("the built binary runs");
    assert_eq!(said.status.code(), Some(0), "tod status behind the words");
    other.finish();
    case.finish();
}

const BACKLOG: (&str, usize) = ("TOD_PROOFS_BACKLOG", 100);

fn backlog(
    case: &Case,
    parent: &Path,
    label: &str,
    words: &[&Word],
    ids: &mut Vec<String>,
) -> Vec<String> {
    let batch = knob(BACKLOG);
    let data = case.layout().data().to_path_buf();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    for nth in 0..batch {
        let id = format!("{label}-{nth:05}");
        let appended = spool.append(&support::source(), &arrival(&id));
        appended.expect("the append returns");
        ids.push(id);
    }
    drop(spool);
    let live = Live::start(case.root());
    let mut live = live.unwrap_or_else(|stopped| panic!("{label}: the start: {}", stopped.why));
    let began = Instant::now();
    let target = u64::try_from(batch).expect("a count");
    let mut running: Option<(&Word, std::process::Child, Instant)> = None;
    let (mut next, mut others) = (0, Vec::new());
    loop {
        if let Some((word, mut child, since)) = running.take() {
            if child.try_wait().expect("the command's status").is_some() {
                others.extend(collected(word, child, since));
            } else {
                running = Some((word, child, since));
            }
        }
        if running.is_none() && !words.is_empty() {
            let word = words[next % words.len()];
            let mut command = command(word, Some(parent), case.root());
            command.stdout(Stdio::piped()).stderr(Stdio::piped());
            let child = command.spawn().expect("the built binary runs");
            running = Some((word, child, Instant::now()));
            next += 1;
        }
        if live.runs() >= target {
            break;
        }
        assert!(
            began.elapsed() < DRAIN,
            "{label}: no drain within {DRAIN:?}"
        );
        std::thread::sleep(ASK);
    }
    let drained = began.elapsed();
    if let Some((word, child, since)) = running {
        others.extend(collected(word, child, since));
    }
    let ran = live.term();
    assert_eq!(
        ran.status.signal(),
        Some(support::SIGTERM),
        "{}",
        ran.status
    );
    println!(
        "backlog: with={label} arrivals={batch} drained_ms={} words_started={next}",
        drained.as_millis()
    );
    others
}

#[test]
fn a_backlog_drains_beside_the_words_and_each_arrival_is_handled_once() {
    let case = Case::new("proofs-backlog");
    let other = Case::new("proofs-backlog-parent");
    let parent = made(other.root(), "parent", 0o700);
    let (live, _) = first_start(case.root());
    let ran = live.term();
    assert_eq!(
        ran.status.signal(),
        Some(support::SIGTERM),
        "{}",
        ran.status
    );
    let rounds: [(&str, &[&Word]); 6] = [
        ("alone-1", &[]),
        ("drills", &[&STOP_INTAKE, &CANCEL_WAIT]),
        ("burst", &[&BURST]),
        ("concurrent", &[&CONCURRENT]),
        ("recovery", &[&RECOVERY]),
        ("alone-2", &[]),
    ];
    let (mut ids, mut others) = (Vec::new(), Vec::new());
    for (label, words) in rounds {
        if words.iter().any(|word| counted(word) == 0) {
            continue;
        }
        others.extend(backlog(&case, &parent, label, words, &mut ids));
    }
    if counted(&GROWTH_WORD) > 0 {
        others.extend(backlog(&case, &parent, "growth", &[&GROWTH_WORD], &mut ids));
        others.extend(backlog(&case, &parent, "alone-3", &[], &mut ids));
    }
    assert!(
        whole_rows(case.layout().data(), &ids),
        "the rows behind the words"
    );
    assert!(others.is_empty(), "a word beside the service: {others:?}");
    assert!(names(&parent).is_empty(), "the parent of the words");
    other.finish();
    case.finish();
}

const CUTS: (&str, usize) = ("TOD_PROOFS_CUTS", 12);

const CUT_MAX_US: (&str, usize) = ("TOD_PROOFS_CUT_MAX_US", 0);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Stands {
    stagings: usize,
    data: bool,
    health: bool,
    private: usize,
    disk: u64,
}

fn stands(tod: &Path) -> Stands {
    let mut stands = Stands::default();
    let Ok(listing) = fs::read_dir(tod) else {
        return stands;
    };
    for entry in listing.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        stands.data |= name == "data";
        stands.health |= name == "health.json";
        if !name.starts_with("setup-") {
            continue;
        }
        stands.stagings += 1;
        let mut held = Tree::default();
        tree(&entry.path(), &mut held);
        stands.disk += held.disk;
        let mut files = Vec::new();
        support::files_under(&entry.path(), &mut files);
        let private = |path: &&PathBuf| path.to_string_lossy().contains("/.new-");
        stands.private += files.iter().filter(private).count();
    }
    stands
}

fn cut(root: &Path, delay: Duration) -> bool {
    let mut child = service(root);
    let began = Instant::now();
    while began.elapsed() < delay {
        std::thread::sleep(Duration::from_micros(200));
    }
    let sent = child.signal(SIGKILL);
    let _ = child.ended();
    sent
}

fn first_start(root: &Path) -> (Live, Duration) {
    let mut child = service(root);
    let began = Instant::now();
    loop {
        let line = child.read_line(OUT, "");
        let line = line.unwrap_or_else(|stopped| panic!("the first start: {}", stopped.why));
        if support::started(&line).is_some() {
            return (Live(child), began.elapsed());
        }
    }
}

fn handles_one(root: &Path, data: &Path, id: &str) {
    let live = Live::start(root);
    let mut live = live.unwrap_or_else(|stopped| panic!("{id}: the start: {}", stopped.why));
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let appended = spool.append(&support::source(), &arrival(id));
    appended.expect("the append returns");
    let began = Instant::now();
    while live.runs() < 1 {
        assert!(
            began.elapsed() < DRAIN,
            "{id}: no run ended within {DRAIN:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let ran = live.term();
    assert_eq!(
        ran.status.signal(),
        Some(support::SIGTERM),
        "{}",
        ran.status
    );
    drop(spool);
    assert!(whole_rows(data, &[id.to_owned()]), "{id}: the rows");
}

fn blob_names(data: &Path) -> (usize, u64) {
    let mut files = Vec::new();
    support::files_under(&data.join("blobs"), &mut files);
    let private = |path: &&PathBuf| path.to_string_lossy().contains("/.new-");
    let links = |path: &PathBuf| fs::symlink_metadata(path).map_or(0, |found| found.nlink());
    let most = files.iter().map(links).max().unwrap_or(0);
    (files.iter().filter(private).count(), most)
}

#[test]
fn a_first_start_that_a_kill_ends_leaves_its_staging_directory_and_the_eighth_strands_the_root() {
    let probe = Case::new("proofs-first-start");
    let (live, length) = first_start(probe.root());
    let ran = live.term();
    assert_eq!(
        ran.status.signal(),
        Some(support::SIGTERM),
        "{}",
        ran.status
    );
    probe.finish();
    let rounds = u32::try_from(knob(CUTS).max(1)).expect("a count of rounds");
    let max = match knob(CUT_MAX_US) {
        0 => length + length / 5,
        micros => Duration::from_micros(micros as u64),
    };
    println!(
        "cut-set: first_start_us={} max_us={} rounds={rounds}",
        length.as_micros(),
        max.as_micros()
    );
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut inside = Vec::new();
    for round in 0..rounds {
        let case = Case::new("proofs-first-start-cut");
        let layout = case.layout();
        let delay = max * (2 * round + 1) / (2 * rounds);
        let sent = cut(case.root(), delay);
        let found = stands(layout.tod());
        handles_one(case.root(), layout.data(), &format!("cut-{round:04}"));
        let behind = stands(layout.tod());
        assert!(
            behind.data,
            "round {round}: the data directory behind the start"
        );
        assert_eq!(
            behind.stagings, found.stagings,
            "round {round}: the staging directories"
        );
        let named = blob_names(layout.data());
        assert_eq!(named, (0, 1), "round {round}: the names under data/blobs");
        let class = format!(
            "stagings={} data={} health={} private={}",
            found.stagings, found.data, found.health, found.private
        );
        println!(
            "cut: round={round} delay_us={} sent={sent} {class} disk_bytes={}",
            delay.as_micros(),
            found.disk
        );
        if found.stagings == 1 && !found.data {
            inside.push(delay);
        }
        *classes.entry(class).or_default() += 1;
        case.finish();
    }
    for (class, count) in &classes {
        println!("cut-class: {class} count={count}");
    }
    let Some(delay) = inside.get(inside.len() / 2).copied() else {
        println!("eighth: left out: no cut of the sweep fell inside a set-up");
        return;
    };
    let case = Case::new("proofs-first-start-eighth");
    let layout = case.layout();
    let mut cuts = 0;
    while stands(layout.tod()).stagings < 8 {
        assert!(cuts < 64, "eight leftovers within 64 cut starts");
        cut(case.root(), delay);
        cuts += 1;
        if stands(layout.tod()).data {
            println!("eighth: left out: cut {cuts} at {delay:?} fell behind the rename");
            case.finish();
            return;
        }
    }
    let found = stands(layout.tod());
    let refused = Live::start(case.root()).err();
    let refused = refused.expect("a start over eight leftovers is refused");
    let (status, reason) = support::status(&layout);
    println!(
        "eighth: cuts={cuts} delay_us={} start_status={:?} health={status} reason={reason} \
         disk_bytes={} private={}",
        delay.as_micros(),
        refused.status.code(),
        found.disk,
        found.private
    );
    assert_eq!(refused.status.code(), Some(1), "{}", refused.why);
    assert_eq!(
        (status.as_str(), reason.as_str()),
        ("unhealthy", Some("stores"))
    );
    assert_eq!(
        stands(layout.tod()).stagings,
        8,
        "a refused start makes no ninth"
    );
    let listing = fs::read_dir(layout.tod()).expect("var/tod lists");
    let staging = |entry: &fs::DirEntry| entry.file_name().to_string_lossy().starts_with("setup-");
    let one = listing
        .flatten()
        .find(staging)
        .expect("a staging directory");
    fs::remove_dir_all(one.path()).expect("one leftover is removed");
    handles_one(case.root(), layout.data(), "eighth");
    assert_eq!(
        stands(layout.tod()).stagings,
        7,
        "the start removes no leftover"
    );
    case.finish();
}
