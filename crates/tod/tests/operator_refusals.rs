#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tod::serve::Host;
use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::SPOOL;
use tod::serve::run::{Wait, Woke};
use tod::serve::stop::Stop;
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState};
use tod_intake_spool::IntakeSpool;

use support::{Case, Child, OUT, Ran};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const START: &str = "TOD_REFUSALS_START";

const PARENT: &str = "TOD_REFUSALS_PARENT";

const OTHER_FS: &str = "TOD_REFUSALS_OTHER_FS";

const ANSWERED: &str = "# child: entry answered";

const CHILD_DEADLINE: Duration = Duration::from_secs(300);

const WAIT: Duration = Duration::from_millis(50);

const STREAK: u64 = 10;

const REST: Duration = Duration::from_secs(120);

const USUAL: &str = "0022";

const CELL_WORDS: [&str; 3] = ["--user", "--map-root-user", "--mount"];

thread_local! {
    /// When `CELL` holds a script, `begin` runs it in the child's new user and mount namespaces before setting
    /// the mask.
    static CELL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Each child runs one service start through `tod::serve::entry`. The entry's wait returns `Woke::Done` once
/// the parent closes the child's standard input.
#[test]
fn child() {
    let Ok(root) = std::env::var(START) else {
        return;
    };
    let parent = std::os::unix::process::parent_id().to_string();
    assert!(
        std::env::var(PARENT).is_ok_and(|marker| marker == parent),
        "{START} is inherited: {PARENT} names another process than the parent {parent}"
    );
    let tls = support::read_tls();
    println!();
    let steps = Arc::new(Mutex::new((0_u64, 0_u64)));
    let ended = Arc::new(AtomicBool::new(false));
    let (asked, raised) = (Arc::clone(&steps), Arc::clone(&ended));
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else {
                break;
            };
            if line == "rest" {
                let (streak, total) = *asked.lock().expect("the steps");
                println!("rest s={streak} t={total}");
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
    let counted = Arc::clone(&steps);
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(stepped) = stop {
            let mut steps = counted.lock().expect("the steps");
            steps.0 = if stepped.idle() { steps.0 + 1 } else { 0 };
            steps.1 += 1;
        }
    });
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops,
        fns: HostFns::system(),
    };
    let status = tod::serve::entry(support::line(), Path::new(&root), host, tls);
    println!("{ANSWERED} {status}");
    std::process::exit(i32::from(status));
}

struct Live(Child);

struct Down {
    pid: u32,
    status: i32,
    out: Vec<String>,
    err: String,
}

enum Began {
    Up(Live),
    Down(Down),
}

fn own_lines(ran: &Ran) -> Vec<String> {
    let text = String::from_utf8_lossy(&ran.stdout);
    let harness = ["running ", "test child ...", ANSWERED, "rest "];
    let kept = |line: &&str| !line.is_empty() && !harness.iter().any(|head| line.starts_with(head));
    text.lines().filter(kept).map(str::to_owned).collect()
}

fn down(pid: u32, ran: &Ran) -> Down {
    Down {
        pid,
        status: ran.status.code().expect("an exit status"),
        out: own_lines(ran),
        err: String::from_utf8_lossy(&ran.stderr).into_owned(),
    }
}

fn begin(root: &Path, mask: &str) -> Began {
    let exe = std::env::current_exe().expect("the test binary's path");
    let masked = format!("umask {mask} && exec \"$@\"");
    let mut command = match CELL.with_borrow(Clone::clone) {
        None => {
            let mut shell = Command::new("sh");
            shell.arg("-c").arg(masked);
            shell
        }
        Some(script) => {
            let mut cell = Command::new("unshare");
            cell.args(CELL_WORDS).args(["sh", "-c"]);
            cell.arg(format!("{script} && {masked}"));
            cell
        }
    };
    command
        .arg("sh")
        .arg(exe)
        .args([CHILD, "--exact", "--nocapture", "--test-threads=1"])
        .env(START, root)
        .env(PARENT, std::process::id().to_string())
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = Child::within(command, "start", CHILD_DEADLINE);
    child.feed(support::keys().text().as_bytes());
    loop {
        let line = child.read_line(OUT, "");
        let line = line.unwrap_or_else(|stopped| panic!("{}", stopped.why));
        if support::started(&line).is_some() {
            return Began::Up(Live(child));
        }
        if line.starts_with(ANSWERED) {
            let pid = child.id();
            child.close_input();
            return Began::Down(down(pid, &child.ended()));
        }
    }
}

fn field<'a>(text: &'a str, name: &str) -> &'a str {
    let found = text
        .split_whitespace()
        .find_map(|word| word.strip_prefix(name));
    found.unwrap_or("-")
}

impl Live {
    fn id(&self) -> u32 {
        self.0.id()
    }

    fn running(&mut self) -> bool {
        self.0.running()
    }

    fn streak(&mut self) -> Option<(u64, u64)> {
        if !self.0.running() {
            return None;
        }
        self.0.write_input(b"rest\n").ok()?;
        let line = self.0.read_line(OUT, "rest ").ok()?;
        let read = |name: &str| field(&line, name).parse().ok();
        Some((read("s=")?, read("t=")?))
    }

    fn stop(mut self) -> Down {
        let pid = self.0.id();
        self.0.close_input();
        down(pid, &self.0.ended())
    }
}

fn act(dir: &Path, script: &str) {
    println!("act: {script}");
    let mut shell = Command::new("sh");
    shell.arg("-c").arg(script).current_dir(dir);
    let ran = shell.stdin(Stdio::null()).output().expect("sh runs");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{script}: {said}");
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Name {
    path: String,
    kind: char,
    mode: u32,
    uid: u32,
    links: u64,
    size: u64,
    ino: u64,
    changed: (i64, i64),
}

fn tree(dir: &Path) -> Vec<Name> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(path) = pending.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let kind = match meta.file_type() {
            kind if kind.is_dir() => 'd',
            kind if kind.is_file() => 'f',
            kind if kind.is_symlink() => 'l',
            _ => 'o',
        };
        if kind == 'd'
            && let Ok(listing) = std::fs::read_dir(&path)
        {
            pending.extend(listing.flatten().map(|entry| entry.path()));
        }
        let shown = path.strip_prefix(dir).unwrap_or(&path).display();
        found.push(Name {
            path: shown.to_string(),
            kind,
            mode: meta.mode() & 0o7777,
            uid: meta.uid(),
            links: meta.nlink(),
            size: meta.size(),
            ino: meta.ino(),
            changed: (meta.mtime(), meta.mtime_nsec()),
        });
    }
    found.sort_by(|left, right| left.path.cmp(&right.path));
    found
}

fn shown(names: &[Name]) -> String {
    let named = names.iter().filter(|name| !name.path.is_empty());
    let named = named.map(|name| format!("{}:{}{:04o}", name.path, name.kind, name.mode));
    named.collect::<Vec<String>>().join(" ")
}

const PARTS: [(&str, bool); 7] = [
    ("var/tod/data", true),
    ("var/tod/data/records", true),
    ("var/tod/data/records/store.db", false),
    ("var/tod/data/blobs", true),
    ("var/tod/data/spool", true),
    ("var/tod/data/spool/spool.db", false),
    ("var/tod/data/sink.jsonl", false),
];

const PARTS_OPEN: &str = "var/tod/data:mode var/tod/data/records:mode var/tod/data/records/store.db:mode \
                          var/tod/data/blobs:mode var/tod/data/spool:mode var/tod/data/spool/spool.db:mode \
                          var/tod/data/sink.jsonl:mode compartment-0:mode";

fn causes(root: &Path) -> Vec<String> {
    let uid = std::fs::metadata("/proc/self")
        .expect("the process's own entry")
        .uid();
    let mut found = Vec::new();
    let read = |path: &str| std::fs::symlink_metadata(root.join(path)).ok();
    for dir in ["var", "var/tod"] {
        match read(dir) {
            Some(meta) if !meta.is_dir() => found.push(format!("{dir}:kind")),
            Some(meta) if meta.uid() != uid => found.push(format!("{dir}:owner")),
            Some(meta) if meta.mode() & 0o077 != 0 => found.push(format!("{dir}:mode")),
            _ => {}
        }
    }
    let built = read("var/tod/data").is_some();
    let judged: &[&str] = if built {
        &[
            "var/tod/data",
            "var/tod/data/records",
            "var/tod/data/blobs",
            "var/tod/data/spool",
        ]
    } else {
        &["var/tod"]
    };
    for dir in judged
        .iter()
        .filter(|dir| read(dir).is_some_and(|meta| meta.is_dir()))
    {
        let kind = tod::serve::host::file_system(&root.join(dir));
        if kind.as_deref() != Some(XFS) {
            found.push(format!("{dir}:file-system"));
        }
    }
    for (part, dir) in PARTS {
        match read(part) {
            Some(meta) if meta.is_dir() != dir || meta.file_type().is_symlink() => {
                found.push(format!("{part}:kind"))
            }
            Some(meta) if meta.uid() != uid => found.push(format!("{part}:owner")),
            Some(meta) if meta.mode() & 0o077 != 0 => found.push(format!("{part}:mode")),
            Some(meta) if !dir && meta.nlink() > 1 => found.push(format!("{part}:names")),
            Some(meta) if meta.mode() & owner_bits(dir) != owner_bits(dir) => {
                found.push(format!("{part}:owner-bits"))
            }
            _ => {}
        }
    }
    let listing = std::fs::read_dir(root.join("var/tod/data/blobs"));
    let names = listing
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name());
    let mut files: Vec<_> = names
        .filter(|name| tod_blob_fs::is_compartment_file(name))
        .collect();
    files.sort();
    for (nth, file) in files.iter().enumerate() {
        let at = format!("var/tod/data/blobs/{}", file.to_string_lossy());
        match read(&at) {
            Some(meta) if !meta.is_file() => found.push(format!("compartment-{nth}:kind")),
            Some(meta) if meta.uid() != uid => found.push(format!("compartment-{nth}:owner")),
            Some(meta) if meta.mode() & 0o077 != 0 => found.push(format!("compartment-{nth}:mode")),
            Some(meta) if meta.mode() & 0o600 != 0o600 => {
                found.push(format!("compartment-{nth}:owner-bits"))
            }
            _ => {}
        }
    }
    found
}

const fn owner_bits(dir: bool) -> u32 {
    if dir { 0o700 } else { 0o600 }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Health {
    status: String,
    reason: String,
    pid: u64,
    ino: u64,
    bytes: Vec<u8>,
}

fn health(root: &Path) -> Option<Health> {
    let file = root.join("var/tod/health.json");
    let bytes = std::fs::read(&file).ok()?;
    let ino = std::fs::symlink_metadata(&file).ok()?.ino();
    let line: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let word = |key: &str| line[key].as_str().unwrap_or("null").to_owned();
    Some(Health {
        status: word("status"),
        reason: word("reason"),
        pid: line["pid"].as_u64()?,
        ino,
        bytes,
    })
}

/// `Answer` is what one refused start leaves: its exit status, its two streams, the health file and the root's names.
struct Answer {
    down: Down,
    before: Vec<Name>,
    after: Vec<Name>,
    health: Option<Health>,
    file: &'static str,
}

impl Answer {
    fn signature(&self) -> String {
        let health = self.health.as_ref();
        let line = health.map_or_else(
            || "none".to_owned(),
            |health| format!("{}/{}", health.status, health.reason),
        );
        let (out, err) = (self.down.out.len(), self.down.err.len());
        let status = self.down.status;
        format!(
            "status={status} out_lines={out} err_bytes={err} health={line} file={}",
            self.file
        )
    }
}

fn refused(case: &str, state: &str, root: &Path, mask: &str, read: &str) -> Answer {
    let (before, earlier) = (tree(root), health(root));
    let Began::Down(down) = begin(root, mask) else {
        panic!("{case} {state}: the start stands, and 304 names the state as refused");
    };
    let (after, health) = (tree(root), health(root));
    let file = match (&earlier, &health) {
        (_, None) => "absent",
        (Some(earlier), Some(now)) if earlier == now => "kept",
        (_, Some(now)) if now.pid == u64::from(down.pid) => "written",
        _ => "other",
    };
    let answer = Answer {
        down,
        before,
        after,
        health,
        file,
    };
    let found = causes(root).join(" ");
    println!(
        "row: case={case} state={state} mask={mask} {} read=[{found}]",
        answer.signature()
    );
    assert_eq!(found, read, "{case} {state}: the read of the root");
    let out = answer.down.out.iter().map(String::as_str);
    for line in out.chain(answer.down.err.lines()) {
        println!("said: {line}");
    }
    answer
}

fn up(case: &str, state: &str, root: &Path, mask: &str) -> Live {
    let Began::Up(live) = begin(root, mask) else {
        let found = health(root).map(|health| format!("{}/{}", health.status, health.reason));
        panic!("{case} {state} mask={mask}: the start ended, health {found:?}");
    };
    let health = health(root).expect("a health file behind a start that stands");
    let line = format!("{}/{}", health.status, health.reason);
    println!(
        "row: case={case} state={state} mask={mask} status=up health={line} file=written read=[]"
    );
    assert_eq!(
        causes(root),
        Vec::<String>::new(),
        "{case} {state}: a root that starts reads clean"
    );
    assert_eq!(line, "unhealthy/gate", "{case} {state}");
    assert_eq!(
        health.pid,
        u64::from(live.id()),
        "{case} {state}: the line names the live process"
    );
    live
}

fn stopped(case: &str, state: &str, live: Live) -> Down {
    let down = live.stop();
    let (status, out, err) = (down.status, down.out.len(), down.err.len());
    println!("stop: case={case} state={state} status={status} out_lines={out} err_bytes={err}");
    down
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

/// `append` adds each delivery id to `ids` after the spool accepts its arrival.
fn append(data: &Path, ids: &mut Vec<String>, name: &str, count: usize) {
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    for nth in 0..count {
        let id = format!("{name}-{nth:03}");
        let appended = spool.append(&support::source(), &arrival(&id));
        appended.expect("the append returns");
        ids.push(id);
    }
    println!("append: {name} count={count} accepted={}", ids.len());
}

fn rest(live: &mut Live, data: &Path) -> bool {
    rest_within(live, data, REST)
}

fn rest_within(live: &mut Live, data: &Path, limit: Duration) -> bool {
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL)).expect("the case's spool handle");
    let began = Instant::now();
    let mut first = None;
    loop {
        let ends = (spool.last(&source), spool.acked(&source));
        let drained = matches!(ends, (Ok(last), Ok(acked)) if last == acked);
        let Some((streak, total)) = live.streak() else {
            return false;
        };
        let first = *first.get_or_insert(total);
        if drained && streak >= STREAK && total >= first + STREAK {
            return true;
        }
        if began.elapsed() > limit {
            println!("rest: none within {limit:?}: spool {ends:?}");
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `whole` holds where each id of `ids` is one event, handled, bound to one task that is `Done`, with its payload
/// in the blob store, and those events are every stored event.
fn whole(case: &str, data: &Path, ids: &[String]) -> bool {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let done = |task: &&tod_core::records::Task| task.state == TaskState::Done;
    let done: Vec<String> = tasks
        .iter()
        .filter(done)
        .map(|task| task.id.to_string())
        .collect();
    let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut unhandled, mut unbound, mut unheld) = (0, 0, 0);
    for event in &events {
        *keys.entry(event.delivery_id.key().as_str()).or_default() += 1;
        unhandled += usize::from(event.status != EventStatus::Handled);
        let task = event.task.map(|id| id.to_string());
        unbound += usize::from(!task.is_some_and(|id| done.contains(&id)));
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        unheld += usize::from(!matches!(stored, Ok(Some(_))));
    }
    let doubled = keys.values().filter(|count| **count > 1).count();
    let missing = ids
        .iter()
        .filter(|id| !keys.contains_key(id.as_str()))
        .count();
    let (arrivals, events, tasks, done) = (ids.len(), events.len(), tasks.len(), done.len());
    println!(
        "rows: case={case} arrivals={arrivals} events={events} tasks={tasks} done={done} unhandled={unhandled} \
         unbound={unbound} unheld={unheld} doubled={doubled} missing={missing}"
    );
    let faults = [unhandled, unbound, unheld, doubled, missing];
    (events, tasks, done) == (arrivals, arrivals, arrivals)
        && faults.iter().all(|count| *count == 0)
}

fn word(case: &str, state: &str, data: &Path) -> i32 {
    let mut command = Command::new(TOD);
    command.arg("status").arg(data).stdin(Stdio::null());
    let output = command.output().expect("the built binary runs");
    let out = String::from_utf8_lossy(&output.stdout);
    let shown = data.to_str().expect("a UTF-8 case path");
    let err = String::from_utf8_lossy(&output.stderr).replace(shown, "<data>");
    let (first, said) = (
        out.lines().next().unwrap_or("-"),
        err.lines().next().unwrap_or("-"),
    );
    let state_word = field(&out, "state=");
    let status = output.status.code().expect("an exit status");
    println!(
        "word: case={case} state={state} tod-status={status} first={first:?} state_word={state_word} stderr={said:?}"
    );
    status
}

fn on_xfs(case: &str, root: &Path) -> bool {
    let kind = tod::serve::host::file_system(root);
    if kind.as_deref() != Some(XFS) {
        println!("row: case={case} state=not-run reason=the-case-root-reads-{kind:?}");
        return false;
    }
    true
}

fn refused_at_the_directories(case: &str, state: &str, root: &Path, read: &str) {
    let answer = refused(case, state, root, USUAL, read);
    assert_eq!(answer.down.status, 1, "{case} {state}");
    assert!(
        answer.down.out.is_empty() && answer.down.err.is_empty(),
        "{case} {state}: a line"
    );
    assert!(
        matches!(answer.file, "absent" | "kept"),
        "{case} {state}: a health write"
    );
    assert_eq!(
        answer.before, answer.after,
        "{case} {state}: a name, a mode or a file changed"
    );
}

fn refused_with(
    case: &str,
    state: &str,
    root: &Path,
    mask: &str,
    reason: &str,
    read: &str,
) -> Answer {
    let answer = refused(case, state, root, mask, read);
    assert_eq!(answer.down.status, 1, "{case} {state}");
    assert!(
        answer.down.out.is_empty() && answer.down.err.is_empty(),
        "{case} {state}: a line"
    );
    let found = answer.health.as_ref().expect("a health file");
    let line = (found.status.as_str(), found.reason.as_str(), answer.file);
    assert_eq!(line, ("unhealthy", reason, "written"), "{case} {state}");
    answer
}

fn under<'a>(names: &'a [Name], dir: &str) -> Vec<&'a Name> {
    let inside = |name: &&Name| name.path == dir || name.path.starts_with(&format!("{dir}/"));
    names.iter().filter(inside).collect()
}

fn data_stands(case: &str, state: &str, answer: &Answer) {
    let (before, after) = (
        under(&answer.before, "var/tod/data"),
        under(&answer.after, "var/tod/data"),
    );
    assert!(!before.is_empty(), "{case} {state}: no data directory");
    for name in before.iter().filter(|name| !after.contains(name)) {
        println!("before: {name:?}");
    }
    for name in after.iter().filter(|name| !before.contains(name)) {
        println!("behind: {name:?}");
    }
    assert_eq!(
        before, after,
        "{case} {state}: a name, a mode or a file under data changed"
    );
}

/// `files_stand` permits the change time of a directory to differ and requires every other field of each `Name`
/// under `var/tod/data` to match.
fn files_stand(case: &str, state: &str, answer: &Answer) {
    let timeless = |names: &[Name]| -> Vec<Name> {
        let inside = under(names, "var/tod/data").into_iter().cloned();
        let still = |mut name: Name| {
            if name.kind == 'd' {
                name.changed = (0, 0);
            }
            name
        };
        inside.map(still).collect()
    };
    let (before, after) = (
        under(&answer.before, "var/tod/data"),
        under(&answer.after, "var/tod/data"),
    );
    let moved = before.iter().filter(|name| !after.contains(name));
    let moved: Vec<&str> = moved.map(|name| name.path.as_str()).collect();
    println!("touched: case={case} state={state} [{}]", moved.join(" "));
    let (before, after) = (timeless(&answer.before), timeless(&answer.after));
    assert!(!before.is_empty(), "{case} {state}: no data directory");
    assert_eq!(
        before, after,
        "{case} {state}: a name, a mode or a file under data changed"
    );
}

fn worked(case: &str, state: &str, root: &Path, ids: &mut Vec<String>, count: usize) {
    let data = root.join("var/tod/data");
    let mut live = up(case, state, root, USUAL);
    append(&data, ids, state, count);
    assert!(
        rest(&mut live, &data),
        "{case} {state}: the service came to no rest"
    );
    assert_eq!(stopped(case, state, live).status, 0, "{case} {state}");
}

#[test]
fn a_var_made_by_hand_under_the_usual_mask_is_refused_until_both_directories_read_0700() {
    let name = "var-by-hand";
    let case = Case::new("refusals-var-by-hand");
    let root = case.root().to_path_buf();
    if on_xfs(name, &root) {
        act(&root, "chmod 555 .");
        refused_at_the_directories(name, "root-0555-and-no-var", &root, "");
        act(&root, "chmod 755 .");
        act(&root, "umask 022 && mkdir var");
        refused_at_the_directories(name, "var-0755-alone", &root, "var:mode");
        act(&root, "umask 022 && mkdir var/tod");
        refused_at_the_directories(name, "var-0755-tod-0755", &root, "var:mode var/tod:mode");
        act(&root, "chmod 700 var");
        refused_at_the_directories(name, "var-0700-tod-0755", &root, "var/tod:mode");
        act(&root, "chmod 700 var/tod && mv var kept && ln -s kept var");
        refused_at_the_directories(name, "var-a-link-to-a-directory", &root, "var:kind");
        unlink(&root, "var");
        act(&root, "mv kept var");
        let mut ids = Vec::new();
        worked(name, "both-0700", &root, &mut ids, 3);
        assert!(whole(name, &root.join("var/tod/data"), &ids));
    }
    case.finish();
}

#[test]
fn a_standing_root_opened_to_a_group_is_refused_and_its_health_file_keeps_the_earlier_line() {
    let name = "opened-to-a-group";
    let case = Case::new("refusals-opened");
    let root = case.root().to_path_buf();
    let data = root.join("var/tod/data");
    if on_xfs(name, &root) {
        let mut ids = Vec::new();
        worked(name, "first", &root, &mut ids, 5);
        let earlier = health(&root).expect("the health file of the stopped service");
        for (state, open, close, read) in [
            ("var-0750", "chmod 750 var", "chmod 700 var", "var:mode"),
            (
                "var-tod-0750",
                "chmod 750 var/tod",
                "chmod 700 var/tod",
                "var/tod:mode",
            ),
            (
                "var-tod-0701",
                "chmod 701 var/tod",
                "chmod 700 var/tod",
                "var/tod:mode",
            ),
        ] {
            append(&data, &mut ids, state, 1);
            act(&root, open);
            refused_at_the_directories(name, state, &root, read);
            assert_eq!(
                health(&root).as_ref(),
                Some(&earlier),
                "{state}: the earlier line"
            );
            act(&root, close);
        }
        if acls(&root) {
            for dir in ["var", "var/tod"] {
                let state = format!("an-acl-entry-for-another-user-on-{}", dir.replace('/', "-"));
                append(&data, &mut ids, &state, 1);
                act(&root, &format!("setfacl -m u:nobody:rx {dir}"));
                refused_at_the_directories(name, &state, &root, &format!("{dir}:mode"));
                act(&root, &format!("setfacl -b {dir}"));
            }
        } else {
            println!("row: case={name} state=acl-not-run reason=setfacl-sets-no-entry-for-nobody");
        }
        append(&data, &mut ids, "var-0055", 1);
        act(&root, "chmod 055 var");
        let Began::Down(down) = begin(&root, USUAL) else {
            panic!("{name} var-0055: the start stands");
        };
        let found = std::fs::symlink_metadata(root.join("var")).expect("the directory reads");
        let (mode, read) = (found.mode() & 0o7777, causes(&root).join(" "));
        act(&root, "chmod 700 var");
        let file = match health(&root) {
            Some(found) if found == earlier => "kept",
            _ => "other",
        };
        let (status, out, err) = (down.status, down.out.len(), down.err.len());
        println!(
            "row: case={name} state=var-0055 mask={USUAL} status={status} out_lines={out} err_bytes={err} \
             health=unhealthy/gate file={file} read=[{read}] mode_behind={mode:04o}"
        );
        assert_eq!(
            (status, out, err, file, mode),
            (1, 0, 0, "kept", 0o055),
            "var-0055"
        );
        assert_eq!(read, "var:mode", "var-0055");
        for (state, open, dir) in [
            ("var-0500", "chmod 500 var", "var"),
            ("var-tod-0300", "chmod 300 var/tod", "var/tod"),
        ] {
            act(&root, open);
            worked(name, state, &root, &mut ids, 1);
            let found = std::fs::symlink_metadata(root.join(dir)).expect("the directory reads");
            let mode = found.mode() & 0o7777;
            println!("row: case={name} state={state}-behind-the-start mode={mode:04o}");
            assert_eq!(
                mode, 0o700,
                "{state}: the start gives the directory mode 0700"
            );
        }
        append(&data, &mut ids, "recursive", 1);
        act(&root, "chmod -R g+rX var");
        let all = format!("var:mode var/tod:mode {PARTS_OPEN}");
        refused_at_the_directories(name, "recursive-g+rX", &root, &all);
        word(name, "recursive-g+rX", &data);
        act(&root, "chmod 700 var var/tod");
        let state = "recursive-then-two-0700";
        let answer = refused_with(name, state, &root, USUAL, "stores", PARTS_OPEN);
        data_stands(name, state, &answer);
        act(&root, "chmod -R go= var");
        worked(name, "closed-again", &root, &mut ids, 1);
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}

#[test]
fn each_part_of_data_opened_to_a_group_ends_the_start_with_its_reason_word() {
    let name = "parts";
    let case = Case::new("refusals-parts");
    let root = case.root().to_path_buf();
    let data = root.join("var/tod/data");
    if on_xfs(name, &root) {
        let mut ids = Vec::new();
        worked(name, "first", &root, &mut ids, 3);
        for (part, reason) in [
            ("var/tod/data", "stores"),
            ("var/tod/data/records", "stores"),
            ("var/tod/data/records/store.db", "stores"),
            ("var/tod/data/blobs", "stores"),
            ("var/tod/data/spool", "spool"),
            ("var/tod/data/spool/spool.db", "spool"),
            ("var/tod/data/sink.jsonl", "sink"),
        ] {
            act(&root, &format!("chmod g+r {part}"));
            let read = format!("{part}:mode");
            let answer = refused_with(name, part, &root, USUAL, reason, &read);
            data_stands(name, part, &answer);
            act(&root, &format!("chmod g-r {part}"));
        }
        worked(name, "closed-again", &root, &mut ids, 1);
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}

#[test]
fn a_directory_opened_under_a_running_service_shows_at_the_next_start_alone() {
    let name = "opened-while-up";
    let case = Case::new("refusals-while-up");
    let root = case.root().to_path_buf();
    let data = root.join("var/tod/data");
    if on_xfs(name, &root) {
        let mut ids = Vec::new();
        let mut acts = vec![(
            "chmod",
            "chmod 750 var var/tod",
            "chmod 700 var var/tod",
            "var:mode var/tod:mode",
        )];
        if acls(&root) {
            let (open, close) = ("setfacl -m u:nobody:rx var/tod", "setfacl -b var/tod");
            acts.push(("acl", open, close, "var/tod:mode"));
        } else {
            println!("row: case={name} state=acl-not-run reason=setfacl-sets-no-entry-for-nobody");
        }
        for (by, open, close, read) in acts {
            let state = format!("opened-while-up-by-{by}");
            let mut live = up(name, &format!("up-ahead-of-{by}"), &root, USUAL);
            let line = health(&root).expect("the health file of the live service");
            append(&data, &mut ids, &format!("before-{by}"), 3);
            assert!(rest(&mut live, &data), "the service came to no rest");
            act(&root, open);
            append(&data, &mut ids, &format!("behind-{by}"), 3);
            let rested = rest(&mut live, &data);
            let (running, kept) = (live.running(), health(&root).as_ref() == Some(&line));
            println!(
                "row: case={name} state={state} running={running} rested={rested} health_kept={kept}"
            );
            assert!(
                running && rested && kept,
                "{state}: the service works on behind the change"
            );
            assert_eq!(stopped(name, &state, live).status, 0, "{state}");
            let found = health(&root);
            assert_eq!(
                found.as_ref(),
                Some(&line),
                "{state}: the stop writes nothing"
            );
            append(&data, &mut ids, &format!("down-{by}"), 1);
            let next = format!("next-start-behind-{by}");
            refused_at_the_directories(name, &next, &root, read);
            let found = health(&root);
            assert_eq!(
                found.as_ref(),
                Some(&line),
                "{next}: the stopped process's line"
            );
            word(name, &next, &data);
            act(&root, close);
        }
        worked(name, "closed-again", &root, &mut ids, 1);
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}

fn acls(root: &Path) -> bool {
    let probe = root.join("acl-probe");
    std::fs::create_dir(&probe).expect("a directory");
    let mut set = Command::new("setfacl");
    set.args(["-m", "u:nobody:rx"]).arg(&probe);
    let set = set
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let able = set.status().is_ok_and(|status| status.success());
    std::fs::remove_dir(&probe).expect("the directory is removed");
    able
}

#[test]
fn a_copy_beside_a_store_and_a_set_group_id_bit_leave_the_start_good() {
    let name = "admitted";
    let case = Case::new("refusals-admitted");
    let root = case.root().to_path_buf();
    let data = root.join("var/tod/data");
    if on_xfs(name, &root) {
        let mut ids = Vec::new();
        act(&root, "chmod g+s .");
        worked(name, "set-group-id-on-the-root", &root, &mut ids, 1);
        println!("made: {}", shown(&tree(&root)));
        let files = compartment_files(&data.join("blobs"));
        assert_eq!(files.len(), 1, "{files:?}: one compartment file");
        for (state, copied) in [
            (
                "a-copy-beside-the-compartment-file",
                format!("var/tod/data/blobs/{}", files[0]),
            ),
            (
                "a-copy-beside-the-record-store",
                "var/tod/data/records/store.db".to_owned(),
            ),
            (
                "a-copy-beside-the-spool",
                "var/tod/data/spool/spool.db".to_owned(),
            ),
            (
                "a-copy-beside-the-sink",
                "var/tod/data/sink.jsonl".to_owned(),
            ),
        ] {
            act(&root, &format!("cp -p {copied} {copied}.bak"));
            worked(name, state, &root, &mut ids, 1);
            unlink(&root, &format!("{copied}.bak"));
        }
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}

fn other_fs() -> Option<(PathBuf, String)> {
    let named = std::env::var(OTHER_FS).ok().map(PathBuf::from);
    let bases = named
        .into_iter()
        .chain(["/dev/shm", "/tmp"].map(PathBuf::from));
    for base in bases {
        let kind = tod::serve::host::file_system(&base);
        if let Some(kind) = kind.filter(|kind| kind != XFS) {
            return Some((base, kind));
        }
    }
    None
}

fn scratch_on(base: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let nanos = now.expect("a time behind the epoch").as_nanos();
    let dir = base.join(format!(
        "tod-refusals-{name}-{}-{nanos}",
        std::process::id()
    ));
    let mut made = std::fs::DirBuilder::new();
    made.mode(0o700).create(&dir).expect("a new directory");
    dir
}

#[test]
fn a_root_on_another_file_system_is_refused_with_stores_and_nothing_is_built() {
    let name = "other-fs";
    let Some((base, kind)) = other_fs() else {
        println!("row: case={name} state=not-run reason=no-other-file-system");
        return;
    };
    println!("set: case={name} base={} type={kind}", base.display());
    let new = scratch_on(&base, "new");
    for nth in 1..=9 {
        let state = format!("new-root-start-{nth}");
        let answer = refused_with(name, &state, &new, USUAL, "stores", "var/tod:file-system");
        let left = shown(&answer.after);
        assert_eq!(
            left, "var:d0700 var/tod:d0700 var/tod/health.json:f0600",
            "start {nth}"
        );
    }
    std::fs::remove_dir_all(&new).expect("the new root is removed");
    let case = Case::new("refusals-other-fs");
    let root = case.root().to_path_buf();
    if on_xfs(name, &root) {
        let mut ids = Vec::new();
        worked(name, "on-xfs", &root, &mut ids, 4);
        let copy = scratch_on(&base, "copy");
        act(&root, &format!("cp -a var {}/", copy.display()));
        let read = "var/tod/data:file-system var/tod/data/records:file-system var/tod/data/blobs:file-system \
                    var/tod/data/spool:file-system";
        let answer = refused_with(name, "copy-of-a-stopped-root", &copy, USUAL, "stores", read);
        data_stands(name, "copy-of-a-stopped-root", &answer);
        let back = Case::new("refusals-other-fs-back");
        act(&copy, &format!("cp -a var {}/", back.root().display()));
        word(name, "copy-of-a-stopped-root", &copy.join("var/tod/data"));
        std::fs::remove_dir_all(&copy).expect("the copy is removed");
        worked(name, "copied-back-to-xfs", back.root(), &mut ids, 1);
        assert!(whole(name, &back.root().join("var/tod/data"), &ids));
        back.finish();
    }
    case.finish();
}

#[test]
fn a_start_under_a_mask_that_takes_an_owner_bit_is_refused_with_stores() {
    let name = "mask";
    let case = Case::new("refusals-mask");
    if on_xfs(name, case.root()) {
        for mask in ["0100", "0200", "0400", "0277", "0700", "0777"] {
            let root = case.root().join(format!("new-{mask}"));
            std::fs::create_dir(&root).expect("a root");
            let answer = refused_with(name, &format!("new-root-{mask}"), &root, mask, "stores", "");
            println!("left: mask={mask} {}", shown(&answer.after));
            let state = format!("new-root-{mask}-then-{USUAL}");
            let live = up(name, &state, &root, USUAL);
            assert_eq!(stopped(name, &state, live).status, 0, "{state}");
        }
        for mask in ["0000", "0002", "0022", "0027", "0077"] {
            let root = case.root().join(format!("pass-{mask}"));
            std::fs::create_dir(&root).expect("a root");
            let (data, state) = (root.join("var/tod/data"), format!("pass-{mask}"));
            let mut ids = Vec::new();
            let mut live = up(name, &state, &root, mask);
            append(&data, &mut ids, &state, 1);
            assert!(
                rest(&mut live, &data),
                "{state}: the service came to no rest"
            );
            assert_eq!(stopped(name, &state, live).status, 0, "{state}");
            println!("made: mask={mask} {}", shown(&tree(&root)));
            worked(name, &format!("{state}-next"), &root, &mut ids, 1);
            assert!(whole(name, &data, &ids), "{state}");
        }
        let root = case.root().join("standing");
        std::fs::create_dir(&root).expect("a root");
        let data = root.join("var/tod/data");
        let mut ids = Vec::new();
        worked(name, "standing-first", &root, &mut ids, 3);
        append(&data, &mut ids, "down", 1);
        let answer = refused_with(name, "standing-root-0277", &root, "0277", "stores", "");
        data_stands(name, "standing-root-0277", &answer);
        worked(name, "standing-usual", &root, &mut ids, 1);
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}

fn compartment_files(blobs: &Path) -> Vec<String> {
    let listing = std::fs::read_dir(blobs).expect("a listing of blobs");
    let names = listing.flatten().map(|entry| entry.file_name());
    let files = names.filter(|name| tod_blob_fs::is_compartment_file(name));
    let mut files: Vec<String> = files
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    files.sort();
    files
}

fn unlink(root: &Path, at: &str) {
    println!("act: unlink {at}");
    std::fs::remove_file(root.join(at)).expect("the name is removed");
}

#[test]
fn a_compartment_file_behind_a_link_or_under_a_directory_is_refused_with_stores() {
    let name = "compartment";
    let case = Case::new("refusals-compartment");
    let root = case.root().to_path_buf();
    let data = root.join("var/tod/data");
    if on_xfs(name, &root) {
        let mut ids = Vec::new();
        worked(name, "first", &root, &mut ids, 4);
        println!("blobs: {}", shown(&tree(&data.join("blobs"))));
        let files = compartment_files(&data.join("blobs"));
        assert_eq!(files.len(), 1, "{files:?}: one compartment file");
        let file = &files[0];
        let at = format!("var/tod/data/blobs/{file}");

        append(&data, &mut ids, "link", 1);
        let moved = format!("mkdir moved && mv {at} moved/ && ln -s \"$PWD/moved/{file}\" {at}");
        act(&root, &moved);
        let answer = refused_with(
            name,
            "a-link-at-its-name",
            &root,
            USUAL,
            "stores",
            "compartment-0:kind",
        );
        data_stands(name, "a-link-at-its-name", &answer);
        word(name, "a-link-at-its-name", &data);
        unlink(&root, &at);
        act(&root, &format!("mv moved/{file} {at} && rmdir moved"));
        worked(name, "moved-back", &root, &mut ids, 1);

        act(&root, &format!("mv {at} {at}.keep && mkdir {at}"));
        let state = "a-directory-at-its-name";
        let answer = refused_with(name, state, &root, USUAL, "stores", "compartment-0:kind");
        data_stands(name, "a-directory-at-its-name", &answer);
        act(&root, &format!("rmdir {at} && mv {at}.keep {at}"));
        worked(name, "put-back", &root, &mut ids, 1);

        act(&root, &format!("chmod 640 {at}"));
        let state = "a-group-bit-on-the-file";
        let answer = refused_with(name, state, &root, USUAL, "stores", "compartment-0:mode");
        files_stand(name, state, &answer);
        act(&root, &format!("chmod 600 {at}"));
        worked(name, "mode-0600-again", &root, &mut ids, 1);
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}

fn cells() -> bool {
    let mut probe = Command::new("unshare");
    probe.args(CELL_WORDS).arg("true");
    let probe = probe
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    probe.status().is_ok_and(|status| status.success())
}

#[test]
fn a_file_system_mounted_over_a_directory_of_data_is_judged_by_its_type() {
    let name = "mount";
    let case = Case::new("refusals-mount");
    let root = case.root().to_path_buf();
    let data = root.join("var/tod/data");
    if !cells() {
        println!("row: case={name} state=not-run reason=no-user-and-mount-namespace");
    } else if on_xfs(name, &root) {
        let mut ids = Vec::new();
        worked(name, "first", &root, &mut ids, 3);
        for (dir, reason) in [
            ("spool", "spool"),
            ("records", "stores"),
            ("blobs", "stores"),
        ] {
            let at = format!("var/tod/data/{dir}");
            act(&root, &format!("cp -a {at} {dir}.copy"));
            let cell =
                format!("mount -t tmpfs -o mode=0700 tmpfs {at} && cp -a {dir}.copy/. {at}/");
            println!("cell: {cell}");
            CELL.set(Some(cell));
            let state = format!("a-tmpfs-mounted-over-{dir}");
            let answer = refused_with(name, &state, &root, USUAL, reason, "");
            data_stands(name, &state, &answer);
            let cell = format!("mount --bind {dir}.copy {at}");
            println!("cell: {cell}");
            CELL.set(Some(cell));
            let state = format!("an-xfs-directory-bound-over-{dir}");
            let live = up(name, &state, &root, USUAL);
            assert_eq!(stopped(name, &state, live).status, 0, "{state}");
            CELL.set(None);
            let copy = root.join(format!("{dir}.copy"));
            std::fs::remove_dir_all(copy).expect("the copy is removed");
        }
        let cell = "mount -t tmpfs tmpfs /proc";
        println!("cell: {cell}");
        CELL.set(Some(cell.to_owned()));
        let state = "a-start-that-finds-no-proc-file-system";
        let answer = refused_with(name, state, &root, USUAL, "stores", "");
        data_stands(name, state, &answer);
        CELL.set(None);
        worked(name, "no-mount", &root, &mut ids, 1);
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}

fn load(parent: &Path, mask: &str) -> (i32, String) {
    let mut shell = Command::new("sh");
    shell
        .arg("-c")
        .arg(format!("umask {mask} && exec \"$@\""))
        .arg("sh")
        .arg(TOD)
        .args(["load", "concurrent", "--json"])
        .env("TMPDIR", parent)
        .stdin(Stdio::null());
    let output = shell.output().expect("the built binary runs");
    let line = String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned();
    (output.status.code().expect("an exit status"), line)
}

#[test]
fn tod_load_concurrent_off_xfs_or_under_an_owner_mask_prints_workload_at_status_0() {
    let name = "load";
    let case = Case::new("refusals-load");
    if on_xfs(name, case.root()) {
        let empty = r#"{"v":1,"load":"concurrent","figures":{},"error":"workload"}"#;
        let (status, line) = load(case.root(), USUAL);
        let left = tree(case.root());
        println!(
            "row: case={name} state=xfs-mask-{USUAL} status={status} line={line} left=[{}]",
            shown(&left)
        );
        assert!(
            status == 0 && line.contains("\"runs\":300") && left.len() == 1,
            "the control"
        );
        let (status, line) = load(case.root(), "0277");
        let left = shown(&tree(case.root()));
        println!("row: case={name} state=xfs-mask-0277 status={status} line={line} left=[{left}]");
        assert_eq!(
            (status, line.as_str()),
            (0, empty),
            "a mask that takes an owner bit"
        );
        if let Some((base, kind)) = other_fs() {
            let parent = scratch_on(&base, "load");
            let (status, line) = load(&parent, USUAL);
            let left = shown(&tree(&parent));
            println!(
                "row: case={name} state={kind}-mask-{USUAL} status={status} line={line} left=[{left}]"
            );
            assert_eq!((status, line.as_str()), (0, empty), "another file system");
            std::fs::remove_dir_all(&parent).expect("the load's parent is removed");
        } else {
            println!("row: case={name} state=not-run reason=no-other-file-system");
        }
    }
    case.finish();
}

/// `OWNER_CELL` changes the owner of its first argument inside a user namespace that maps two users: 0 is the
/// run's user and 1 is the first user of the run's user's range in `/etc/subuid`.
const OWNER_CELL: &str = r#"set -eu
base=$(awk -F: -v user="$(id -un)" '$1 == user { print $2; exit }' /etc/subuid)
gbase=$(awk -F: -v user="$(id -un)" '$1 == user { print $2; exit }' /etc/subgid)
[ -n "$base" ] && [ -n "$gbase" ]
unshare --user sh -c 'n=0
while [ "$(id -u):$(id -g)" != 0:0 ] && [ "$n" -lt 100 ]; do sleep 0.05; n=$((n + 1)); done
chown "$2:$2" "$1"' sh "$1" "$2" &
cell=$!
n=0
until newuidmap "$cell" 0 "$(id -u)" 1 1 "$base" 1 2>/dev/null; do
    n=$((n + 1)); [ "$n" -lt 100 ] || exit 1; sleep 0.05
done
newgidmap "$cell" 0 "$(id -g)" 1 1 "$gbase" 1
wait "$cell"
"#;

fn give(root: &Path, path: &str, to: &str) -> bool {
    println!("cell: chown {to}:{to} {path}");
    let mut shell = Command::new("sh");
    shell.arg("-c").arg(OWNER_CELL).arg("sh").arg(path).arg(to);
    let shell = shell.current_dir(root).stdin(Stdio::null());
    shell.status().is_ok_and(|status| status.success())
}

const STORE: &str = "var/tod/data/records/store.db";
const SPOOL_MAIN: &str = "var/tod/data/spool/spool.db";
const SINK_FILE: &str = "var/tod/data/sink.jsonl";

#[test]
fn a_store_file_with_a_second_name_or_without_an_owner_bit_is_refused_and_tod_status_reads_the_record_store()
 {
    let name = "store-files";
    let case = Case::new("refusals-store-files");
    let root = case.root().to_path_buf();
    let data = root.join("var/tod/data");
    if on_xfs(name, &root) {
        let mut ids = Vec::new();
        worked(name, "first", &root, &mut ids, 3);
        let files = compartment_files(&data.join("blobs"));
        assert_eq!(files.len(), 1, "{files:?}: one compartment file");
        let blob = format!("var/tod/data/blobs/{}", files[0]);
        let chmod =
            |mode: &str, at: &str| (format!("chmod {mode} {at}"), format!("chmod 600 {at}"));
        let link = |at: &str, to: &str| (format!("ln {at} {to}"), format!("unlink {to}"));
        for (state, (make, undo), reason, read, said, whole_data) in [
            (
                "a-second-name-beside-store.db",
                link(STORE, &format!("{STORE}.bak")),
                "stores",
                format!("{STORE}:names"),
                1,
                true,
            ),
            (
                "a-second-name-of-store.db-outside-var",
                link(STORE, "store.db.second"),
                "stores",
                format!("{STORE}:names"),
                1,
                true,
            ),
            (
                "store.db-0400",
                chmod("400", STORE),
                "stores",
                format!("{STORE}:owner-bits"),
                1,
                true,
            ),
            (
                "store.db-0200",
                chmod("200", STORE),
                "stores",
                format!("{STORE}:owner-bits"),
                1,
                true,
            ),
            (
                "a-second-name-beside-spool.db",
                link(SPOOL_MAIN, &format!("{SPOOL_MAIN}.bak")),
                "spool",
                format!("{SPOOL_MAIN}:names"),
                0,
                true,
            ),
            (
                "spool.db-0400",
                chmod("400", SPOOL_MAIN),
                "spool",
                format!("{SPOOL_MAIN}:owner-bits"),
                0,
                true,
            ),
            (
                "sink.jsonl-0400",
                chmod("400", SINK_FILE),
                "sink",
                format!("{SINK_FILE}:owner-bits"),
                0,
                false,
            ),
            (
                "the-compartment-file-0400",
                chmod("400", &blob),
                "stores",
                "compartment-0:owner-bits".to_owned(),
                0,
                false,
            ),
        ] {
            act(&root, &make);
            let answer = refused_with(name, state, &root, USUAL, reason, &read);
            if whole_data {
                data_stands(name, state, &answer);
            } else {
                files_stand(name, state, &answer);
            }
            assert_eq!(word(name, state, &data), said, "{state}: tod status");
            act(&root, &undo);
        }
        let (make, undo) = link(&blob, &format!("{blob}.bak"));
        act(&root, &make);
        worked(
            name,
            "a-second-name-beside-the-compartment-file",
            &root,
            &mut ids,
            1,
        );
        act(&root, &undo);
        for (file, part, reason, said) in [
            (STORE, STORE, "stores", 1),
            (blob.as_str(), "compartment-0", "stores", 0),
            (SPOOL_MAIN, SPOOL_MAIN, "spool", 0),
            (SINK_FILE, SINK_FILE, "sink", 0),
        ] {
            if !give(&root, file, "1") {
                println!(
                    "row: case={name} state=another-user-not-run reason=no-user-namespace-with-a-second-user"
                );
                break;
            }
            let state = format!(
                "another-user-owns-{}",
                part.rsplit('/').next().unwrap_or(part)
            );
            let answer = refused_with(name, &state, &root, USUAL, reason, &format!("{part}:owner"));
            data_stands(name, &state, &answer);
            assert_eq!(word(name, &state, &data), said, "{state}: tod status");
            assert!(give(&root, file, "0"), "{state}: the owner is put back");
        }
        worked(name, "as-made", &root, &mut ids, 1);
        assert!(whole(name, &data, &ids));
    }
    case.finish();
}
