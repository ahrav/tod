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
use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tod::serve::Host;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Wait, Woke};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{DeliveryKey, EventKind, EventStatus, TaskState};
use tod_intake_spool::IntakeSpool;

use support::{Case, Child, OUT, Ran, Stopped};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const CHILD: &str = "child";

const CHILD_DEADLINE: Duration = Duration::from_secs(900);

const ROOT_REST: Duration = Duration::from_secs(120);

const COPY_REST: Duration = Duration::from_secs(30);

fn note(text: &str) {
    println!("# {text}");
}

fn status(data: &Path) -> (i32, String) {
    let output = Command::new(TOD).arg("status").arg(data).output();
    let output = output.expect("the built binary runs");
    let code = output.status.code().expect("an exit status");
    let shown = data.to_str().expect("a UTF-8 case path");
    let out = String::from_utf8_lossy(&output.stdout).into_owned();
    let err = String::from_utf8_lossy(&output.stderr).replace(shown, "<data>");
    println!("$ tod status <data>");
    println!("status={code}");
    for line in out.lines() {
        println!("stdout: {line}");
    }
    for line in err.lines() {
        println!("stderr: {line}");
    }
    (code, out)
}

#[test]
fn child() {
    let Some((_, words)) = support::role() else {
        return;
    };
    let root = std::env::current_dir().expect("the child's working directory");
    let mut ended: Option<Arc<AtomicBool>> = None;
    let wait: Wait = Box::new(move |_| {
        let ended = ended.get_or_insert_with(|| {
            let flag = Arc::new(AtomicBool::new(false));
            let raised = Arc::clone(&flag);
            std::thread::spawn(move || {
                let mut rest = Vec::new();
                let _ = std::io::stdin().read_to_end(&mut rest);
                raised.store(true, Ordering::SeqCst);
            });
            flag
        });
        std::thread::sleep(Duration::from_millis(50));
        if ended.load(Ordering::SeqCst) {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let tls = support::read_tls();
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops: support::no_stops(),
    };
    let status = tod::serve::entry(words, &root, host, tls);
    std::process::exit(i32::from(status));
}

struct Live(Child);

impl Live {
    fn start(root: &Path) -> Result<Self, Stopped> {
        let mut command = support::rerun(CHILD, "up", root, &support::LINE);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = Child::within(command, "up", CHILD_DEADLINE);
        child.feed(support::keys().text().as_bytes());
        loop {
            let line = child.read_line(OUT, "")?;
            if support::started(&line).is_some() {
                return Ok(Self(child));
            }
        }
    }

    fn running(&mut self) -> bool {
        self.0.running()
    }

    fn id(&self) -> u32 {
        self.0.id()
    }

    fn stop(mut self) -> Ran {
        self.0.close_input();
        self.0.ended()
    }

    fn signal(self, number: i32) -> Ran {
        assert!(self.0.signal(number), "the signal is sent");
        self.stop()
    }
}

fn live_id(nth: usize) -> String {
    format!("live-{nth:06}")
}

fn arrival(id: &str, body: usize) -> Arrival {
    let text = "b".repeat(body);
    let envelope = format!(
        r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"{text}"}}"#
    );
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

struct Producer {
    sent: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Producer {
    fn start(layout: &Layout, pace: Duration, body: usize) -> Self {
        let dir = layout.data().join(SPOOL);
        let sent = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (count, halt) = (Arc::clone(&sent), Arc::clone(&stop));
        let thread = std::thread::spawn(move || {
            let spool = IntakeSpool::open(&dir).expect("the producer's handle");
            while !halt.load(Ordering::SeqCst) {
                let nth = count.load(Ordering::SeqCst) + 1;
                let arrival = arrival(&live_id(nth), body);
                if let Err(refused) = spool.append(&support::source(), &arrival) {
                    println!(
                        "producer: the append of {} answered {refused:?}",
                        live_id(nth)
                    );
                    break;
                }
                count.store(nth, Ordering::SeqCst);
                std::thread::sleep(pace);
            }
        });
        Self { sent, stop, thread }
    }

    /// If `sent()` returns `n`, the spool accepted `live_id(1)` through `live_id(n)` before the read.
    fn sent(&self) -> usize {
        self.sent.load(Ordering::SeqCst)
    }

    fn stop(self) -> usize {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.join().expect("the producer ends");
        self.sent.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Copy)]
enum Form {
    Tree(&'static str, &'static str),
    Archive,
    Restore,
    Named(&'static str, &'static str, [&'static str; 4]),
}

const TREE: Form = Form::Tree("tree", "-av");

const BYTES: Form = Form::Tree("bytes", "-av --reflink=never");

const GLOB: Form = Form::Named("glob", "-a", ["blobs", "records", "sink.jsonl", "spool"]);

const REVERSE: Form = Form::Named("reverse", "-a", ["spool", "sink.jsonl", "records", "blobs"]);

impl Form {
    fn name(self) -> &'static str {
        match self {
            Self::Tree(name, _) => name,
            Self::Archive => "archive",
            Self::Restore => "restore",
            Self::Named(name, _, _) => name,
        }
    }
}

fn run(program: &str, args: &[String], src: &Path, dst: &Path) -> (i32, String) {
    let root = src.to_str().expect("a UTF-8 case path");
    let copy = dst.to_str().expect("a UTF-8 case path");
    let marked = |text: &str| text.replace(root, "<root>").replace(copy, "<copy>");
    let shown: Vec<String> = args.iter().map(|arg| marked(arg)).collect();
    println!("$ {program} {}", shown.join(" "));
    let output = Command::new(program).args(args).output();
    let output = output.expect("the command runs");
    let code = output.status.code().expect("an exit status");
    if code != 0 {
        println!("status={code}");
    }
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        println!("stderr: {}", marked(line));
    }
    (code, String::from_utf8_lossy(&output.stdout).into_owned())
}

fn order(listing: &str) {
    let names = ["health.json", "sink.jsonl", "records", "blobs", "spool"];
    let mut found = Vec::new();
    for line in listing.lines() {
        let line = line.trim_end_matches(['\'', '/']);
        let name = names.into_iter().find(|name| line.ends_with(name));
        found.extend(name.filter(|name| !found.contains(name)));
    }
    println!("order: {}", found.join(" "));
}

fn copy(src: &Path, dst: &Path, form: Form) {
    let path = |base: &Path, rest: &str| {
        let joined = base.join(rest);
        joined.to_str().expect("a UTF-8 case path").to_owned()
    };
    let word = |text: &str| text.to_owned();
    match form {
        Form::Tree(_, flags) => {
            let mut args: Vec<String> = flags.split(' ').map(word).collect();
            args.extend([path(src, "var"), path(dst, "")]);
            let (code, listing) = run("cp", &args, src, dst);
            assert_eq!(code, 0, "cp");
            order(&listing);
        }
        Form::Restore => restore(src, dst),
        Form::Archive => {
            let archive = path(dst, "var.tgz");
            let pack = [
                word("-czf"),
                archive.clone(),
                word("-C"),
                path(src, ""),
                word("var"),
            ];
            let (code, _) = run("tar", &pack, src, dst);
            assert!(code == 0 || code == 1, "tar: {code}");
            let (code, listing) = run("tar", &[word("-tzf"), archive.clone()], src, dst);
            assert_eq!(code, 0, "tar");
            order(&listing);
            let unpack = [word("-xzf"), archive, word("-C"), path(dst, "")];
            assert_eq!(run("tar", &unpack, src, dst).0, 0, "tar");
        }
        Form::Named(_, flags, order) => {
            let mut install = vec![word("-d"), word("-m"), word("700")];
            install.extend(["var", "var/tod", "var/tod/data"].map(|dir| path(dst, dir)));
            assert_eq!(run("install", &install, src, dst).0, 0, "install");
            let mut args: Vec<String> = flags.split(' ').map(word).collect();
            args.extend(order.map(|name| path(src, &format!("var/tod/data/{name}"))));
            args.push(path(dst, "var/tod/data/"));
            assert_eq!(run("cp", &args, src, dst).0, 0, "cp");
        }
    }
}

/// `restore` publishes `LAYOUT` only after syncing the other blob entries, the blob directory, and
/// `.LAYOUT.new`. A final directory sync persists the rename.
fn restore(src: &Path, dst: &Path) {
    let path = |base: &Path, rest: &str| {
        let joined = base.join(rest);
        joined.to_str().expect("a UTF-8 case path").to_owned()
    };
    let word = |text: &str| text.to_owned();
    let done = |program: &str, args: &[String]| {
        assert_eq!(run(program, args, src, dst).0, 0, "{program}");
    };
    let made = ["var", "var/tod", "var/tod/data", "var/tod/data/blobs"];
    let mut install = vec![word("-d"), word("-m"), word("700")];
    install.extend(made.map(|dir| path(dst, dir)));
    done("install", &install);
    let whole = ["records", "spool", "sink.jsonl"];
    let mut stores = vec![word("-a")];
    stores.extend(whole.map(|name| path(src, &format!("var/tod/data/{name}"))));
    stores.push(path(dst, "var/tod/data/"));
    done("cp", &stores);

    let blobs = src.join("var/tod/data/blobs");
    let entries = fs::read_dir(&blobs).expect("the blob store's root lists");
    let mut names: Vec<String> = entries
        .map(|entry| entry.expect("an entry").file_name())
        .map(|name| name.to_str().expect("a UTF-8 name").to_owned())
        .filter(|name| name != "LAYOUT")
        .collect();
    names.sort();
    let placed = |name: &String| path(dst, &format!("var/tod/data/blobs/{name}"));
    let root = path(dst, "var/tod/data/blobs");
    let mut files = vec![word("-a")];
    files.extend(names.iter().map(|name| path(&blobs, name)));
    files.push(root.clone());
    done("cp", &files);
    let mut synced: Vec<String> = names.iter().map(placed).collect();
    synced.push(root.clone());
    done("sync", &synced);
    let (private, marker) = (placed(&word(".LAYOUT.new")), placed(&word("LAYOUT")));
    done("cp", &[word("-a"), path(&blobs, "LAYOUT"), private.clone()]);
    done("sync", std::slice::from_ref(&private));
    done("mv", &[private, marker]);
    done("sync", &[root]);
}

fn files(root: &Path) -> Vec<(String, u64)> {
    let mut found = Vec::new();
    support::files_under(root, &mut found);
    let listed = found.iter().map(|path| {
        let name = path.strip_prefix(root).expect("a path under the root");
        let len = fs::metadata(path).expect("the file reads").len();
        (name.display().to_string(), len)
    });
    let mut listed: Vec<(String, u64)> = listed.collect();
    listed.sort();
    listed
}

fn frames(root: &Path, name: &str, len: u64) -> Option<u64> {
    let main = fs::read(root.join(name.strip_suffix("-wal")?)).ok()?;
    let size = u64::from(u16::from_be_bytes([*main.get(16)?, *main.get(17)?]));
    let page = if size == 1 { 65_536 } else { size };
    Some(len.saturating_sub(32) / (page + 24))
}

fn show(root: &Path, files: &[(String, u64)]) {
    for (name, len) in files {
        match frames(root, name, *len) {
            Some(frames) => println!("file: {len:>9} {name} frames={frames}"),
            None => println!("file: {len:>9} {name}"),
        }
    }
}

fn rests(data: &Path) -> bool {
    rests_within(data, ROOT_REST)
}

/// `rests_within` answers true once two readings in a row find the spool acknowledged through its last position,
/// every event `Handled`, every task `Done` and the same count of events.
fn rests_within(data: &Path, within: Duration) -> bool {
    let source = support::source();
    let spool = match IntakeSpool::open(&data.join(SPOOL)) {
        Ok(spool) => spool,
        Err(refused) => {
            println!("rest: the spool's open: {refused:?}");
            return false;
        }
    };
    let end = Instant::now() + within;
    let mut seen = None;
    loop {
        let ends = (spool.last(&source), spool.acked(&source));
        let drained = matches!(ends, (Ok(last), Ok(acked)) if last == acked);
        let opened = match stores::open_on(data, tod::load::host_clock()) {
            Ok(opened) => opened,
            Err(refused) => {
                println!("rest: the stores' open: {refused}");
                return false;
            }
        };
        let events = support::events(&opened.records);
        let tasks = support::tasks(&opened.records);
        drop(opened);
        let handled = events
            .iter()
            .all(|event| event.status == EventStatus::Handled);
        let done = tasks.iter().all(|task| task.state == TaskState::Done);
        let quiet = drained && handled && done;
        if quiet && seen == Some(events.len()) {
            return true;
        }
        seen = quiet.then_some(events.len());
        if Instant::now() > end {
            println!("rest: none within {within:?}: spool {ends:?}");
            return false;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

#[derive(Debug)]
struct Held {
    last: u64,
    acked: u64,
    cursor: u64,
    events: usize,
    tasks: usize,
}

fn held(data: &Path) -> Result<Held, String> {
    let source = support::source();
    let spool = IntakeSpool::open(&data.join(SPOOL));
    let spool = spool.map_err(|refused| format!("the spool's open: {refused:?}"))?;
    let last = spool.last(&source);
    let last = last.map_err(|failed| format!("the spool's last position: {failed:?}"))?;
    let acked = spool.acked(&source);
    let acked = acked.map_err(|failed| format!("the spool's acknowledged position: {failed:?}"))?;
    drop(spool);
    let opened = stores::open_on(data, tod::load::host_clock());
    let opened = opened.map_err(|refused| format!("the stores' open: {refused}"))?;
    let count = |kind| {
        let rows = opened.records.scan(kind);
        rows.map_err(|failed| format!("a scan of {kind:?}: {failed:?}"))
    };
    let cursors = count(RecordKind::SourceCursor)?.into_iter();
    let mut cursors = cursors.filter_map(|row| match row.into_record() {
        Record::SourceCursor(cursor) => Some(cursor.position.get()),
        _ => None,
    });
    Ok(Held {
        last: last.get(),
        acked: acked.get(),
        cursor: cursors
            .next()
            .ok_or("the record store holds no source cursor")?,
        events: count(RecordKind::Event)?.len(),
        tasks: count(RecordKind::Task)?.len(),
    })
}

#[derive(Default)]
struct Ledger {
    keys: BTreeMap<String, usize>,
    bound: BTreeSet<String>,
    unhandled: usize,
    unfinished: usize,
    no_payload: usize,
    unread_payload: usize,
    tasks: usize,
}

impl Ledger {
    fn events(&self) -> usize {
        self.keys.values().sum()
    }

    fn doubled(&self) -> usize {
        self.keys.values().filter(|count| **count > 1).count()
    }

    fn missing(&self, ids: impl Iterator<Item = String>) -> Vec<String> {
        ids.filter(|id| !self.keys.contains_key(id)).collect()
    }

    fn whole(&self, ids: &[String]) -> bool {
        let once = ids.iter().all(|id| self.keys.get(id) == Some(&1));
        let counts = (self.events(), self.tasks, self.bound.len());
        let rest = (
            self.unhandled,
            self.unfinished,
            self.no_payload,
            self.unread_payload,
        );
        once && counts == (ids.len(), ids.len(), ids.len()) && rest == (0, 0, 0, 0)
    }
}

fn ledger(data: &Path) -> Ledger {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let events = support::events(&opened.records);
    let tasks = support::tasks(&opened.records);
    let done = tasks.iter().filter(|task| task.state == TaskState::Done);
    let done: BTreeSet<String> = done.map(|task| task.id.to_string()).collect();
    let mut ledger = Ledger {
        tasks: tasks.len(),
        ..Ledger::default()
    };
    for event in &events {
        let key = event.delivery_id.key().as_str().to_owned();
        *ledger.keys.entry(key).or_default() += 1;
        let task = event.task.map(|id| id.to_string());
        ledger.unhandled += usize::from(event.status != EventStatus::Handled);
        ledger.unfinished += usize::from(!task.as_ref().is_some_and(|id| done.contains(id)));
        ledger.bound.extend(task);
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        match stored {
            Ok(stored) => ledger.no_payload += usize::from(stored.is_none()),
            Err(failed) => {
                if ledger.unread_payload == 0 {
                    println!("rows: a payload's read failed: {failed:?}");
                }
                ledger.unread_payload += 1;
            }
        }
    }
    println!(
        "rows: events={} tasks={} bound={} unhandled={} unfinished={} no_payload={} unread_payload={} doubled={}",
        ledger.events(),
        ledger.tasks,
        ledger.bound.len(),
        ledger.unhandled,
        ledger.unfinished,
        ledger.no_payload,
        ledger.unread_payload,
        ledger.doubled()
    );
    ledger
}

fn health(layout: &Layout) -> (String, String, u64) {
    let text = fs::read_to_string(layout.health()).expect("the health file reads");
    println!("health.json: {}", text.trim_end());
    let (status, reason) = support::status(layout);
    let pid = support::health(layout)["pid"].as_u64();
    let reason = reason.as_str().unwrap_or("null").to_owned();
    (status, reason, pid.expect("a process id"))
}

fn gate(layout: &Layout, live: &Live) {
    let (status, reason, pid) = health(layout);
    assert_eq!((status.as_str(), reason.as_str()), ("unhealthy", "gate"));
    assert_eq!(pid, u64::from(live.id()), "the line names the live process");
}

fn ids(stem: &str, count: usize) -> Vec<String> {
    (1..=count).map(|nth| format!("{stem}-{nth}")).collect()
}

fn append(layout: &Layout, ids: &[String]) {
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    support::append(layout, &ids);
}

fn up(root: &Path) -> Live {
    Live::start(root).unwrap_or_else(|stopped| panic!("{}", stopped.why))
}

fn a_copy_of_a_stopped_root(name: &str, signal: Option<i32>, form: Form) {
    let src = Case::new(&format!("{name}-root"));
    let layout = src.layout();
    let data = layout.data().to_path_buf();
    note("a service starts over <root> in a process of its own and takes five arrivals");
    let live = up(src.root());
    gate(&layout, &live);
    let first = live.id();
    let taken = ids("taken", 5);
    append(&layout, &taken);
    assert!(rests(&data), "the root comes to rest");
    match signal {
        None => {
            note("the service's wait answers done");
            let ran = live.stop();
            println!("child: {}", ran.status);
            assert_eq!(ran.status.code(), Some(0));
        }
        Some(number) => {
            note(&format!("signal {number} goes to the service's process"));
            let ran = live.signal(number);
            println!("child: {}", ran.status);
            assert_eq!(ran.status.signal(), Some(number));
        }
    }
    note("three arrivals are appended while no service runs");
    let down = ids("down", 3);
    append(&layout, &down);

    note("the copy goes into a new directory while no process holds the root");
    let stood = files(&data);
    show(&data, &stood);
    let dst = Case::new(&format!("{name}-copy"));
    copy(src.root(), dst.root(), form);
    let copied = dst.layout();
    let copy_data = copied.data().to_path_buf();
    assert_eq!(files(&copy_data), stood, "the copy holds the root's files");
    for (file, _) in &stood {
        let here = fs::read(data.join(file)).expect("the root's file reads");
        let there = fs::read(copy_data.join(file)).expect("the copy's file reads");
        assert!(here == there, "{file}: the copy's bytes are the root's");
    }
    if copied.health().exists() {
        note("the copied health file names the root's ended process");
        assert_eq!(health(&copied).2, u64::from(first));
    }

    note("a service starts over <copy>");
    let live = up(dst.root());
    gate(&copied, &live);
    assert!(rests(&copy_data), "the copy comes to rest");
    note("two arrivals are appended to the copy's spool behind its start");
    let after = ids("after", 2);
    append(&copied, &after);
    assert!(rests(&copy_data), "the copy comes to rest again");
    let (code, out) = status(&copy_data);
    assert_eq!(
        (code, out.lines().count()),
        (0, 2),
        "a header and one source"
    );
    let ran = live.stop();
    assert_eq!(ran.status.code(), Some(0));
    let all = [taken.clone(), down.clone(), after].concat();
    let rows = ledger(&copy_data);
    assert!(rows.whole(&all), "each arrival is one event of the copy");

    note("the root, started again, takes the same three arrivals to events of its own");
    let live = up(src.root());
    assert!(rests(&data), "the root comes to rest again");
    let ran = live.stop();
    assert_eq!(ran.status.code(), Some(0));
    let rows = ledger(&data);
    assert!(rows.whole(&[taken, down].concat()), "the root's own rows");
    dst.finish();
    src.finish();
}

#[test]
fn a_copy_of_a_root_behind_a_clean_stop_starts_and_holds_each_arrival_as_one_event() {
    a_copy_of_a_stopped_root("stopped-clean", None, TREE);
}

#[test]
fn a_copy_of_a_root_behind_the_stop_signal_starts_and_holds_each_arrival_as_one_event() {
    a_copy_of_a_stopped_root("stopped-term", Some(support::SIGTERM), TREE);
}

#[test]
fn a_copy_of_a_root_behind_the_kill_signal_starts_and_holds_each_arrival_as_one_event() {
    a_copy_of_a_stopped_root("stopped-kill", Some(9), TREE);
}

#[test]
fn a_copy_in_the_blob_store_s_restore_order_starts_and_holds_each_arrival_as_one_event() {
    a_copy_of_a_stopped_root("stopped-order", Some(support::SIGTERM), Form::Restore);
}

fn refused(root: &Path, layout: &Layout) -> String {
    let Err(stopped) = Live::start(root) else {
        panic!("the start over a root of linked files was not refused");
    };
    println!("start: {}: {}", stopped.why, stopped.status);
    assert_eq!(stopped.status.code(), Some(1));
    let (status, reason, _) = health(layout);
    assert_eq!(status, "unhealthy");
    reason
}

#[test]
fn a_copy_by_hard_links_is_refused_and_keeps_the_root_from_a_start_until_it_is_removed() {
    let src = Case::new("linked-root");
    let layout = src.layout();
    let data = layout.data().to_path_buf();
    let live = up(src.root());
    let taken = ids("taken", 3);
    append(&layout, &taken);
    assert!(rests(&data), "the root comes to rest");
    assert_eq!(live.stop().status.code(), Some(0));
    let down = ids("down", 2);
    append(&layout, &down);

    note("the copy shares each file with the root");
    let dst = Case::new("linked-copy");
    let word = |text: &Path| text.to_str().expect("a UTF-8 case path").to_owned();
    let args = [
        "-al".to_owned(),
        word(&src.root().join("var")),
        word(dst.root()),
    ];
    assert_eq!(run("cp", &args, src.root(), dst.root()).0, 0, "cp");

    note("a start over <copy>, then a start over <root>");
    let over_copy = refused(dst.root(), &dst.layout());
    let over_root = refused(src.root(), &layout);
    println!("reasons: copy={over_copy} root={over_root}");
    assert_eq!(
        (over_copy.as_str(), over_root.as_str()),
        ("stores", "stores")
    );

    note("every name of the copy is removed, and the root starts");
    dst.finish();
    let live = up(src.root());
    gate(&layout, &live);
    assert!(rests(&data), "the root comes to rest");
    assert_eq!(live.stop().status.code(), Some(0));
    assert!(
        ledger(&data).whole(&[taken, down].concat()),
        "the root's rows"
    );
    src.finish();
}

struct Copied {
    dst: Case,
    before: usize,
    after: usize,
    took: Duration,
}

#[derive(Debug, Default)]
struct Sum {
    copies: usize,
    unread: usize,
    cursor_behind_acked: usize,
    cursor_past_last: usize,
    silent: usize,
    started: usize,
    at_rest: usize,
    with_holes: usize,
    holes: usize,
    with_lost: usize,
    lost: usize,
    doubled: usize,
    no_payload: usize,
    unfinished: usize,
    later_lost: usize,
    unread_payload: usize,
    ended_unhealthy: usize,
    broke: usize,
}

fn accepted(layout: &Layout, ids: &[String]) -> usize {
    let Ok(spool) = IntakeSpool::open(&layout.data().join(SPOOL)) else {
        return 0;
    };
    let source = support::source();
    let appends = ids
        .iter()
        .map(|id| spool.append(&source, &support::arrival(id)));
    appends.filter(Result::is_ok).count()
}

fn read_through_a_second_copy(root: &Path, sum: &mut Sum) -> bool {
    note("a second copy of the copy is read through the library and removed");
    let twin = Case::new("live-twin");
    copy(root, twin.root(), GLOB);
    let read = held(twin.layout().data());
    twin.finish();
    match read {
        Ok(held) => {
            let apart = |one: u64, other: u64| i128::from(one) - i128::from(other);
            println!(
                "held: spool last-acked={} cursor-acked={} cursor-last={} events={} tasks={}",
                held.last - held.acked,
                apart(held.cursor, held.acked),
                apart(held.cursor, held.last),
                held.events,
                held.tasks
            );
            sum.cursor_behind_acked += usize::from(held.cursor < held.acked);
            sum.cursor_past_last += usize::from(held.cursor > held.last);
            held.cursor < held.acked
        }
        Err(why) => {
            println!("held: unread: {why}");
            sum.unread += 1;
            false
        }
    }
}

fn examine(nth: usize, copied: &Copied, preload: &[String], sum: &mut Sum) {
    let root = copied.dst.root();
    let (before, after) = (copied.before, copied.after);
    let took = copied.took.as_millis();
    println!("copy {nth}: accepted before={before} after={after} took_ms={took}");
    show(root, &files(root));
    let layout = copied.dst.layout();
    let data = layout.data().to_path_buf();
    sum.copies += 1;
    let behind = read_through_a_second_copy(root, sum);
    note("a service starts over the copy");
    let mut live = match Live::start(root) {
        Ok(live) => live,
        Err(stopped) => {
            println!("start: {}: {}", stopped.why, stopped.status);
            if layout.health().exists() {
                health(&layout);
            }
            return;
        }
    };
    sum.started += 1;
    health(&layout);
    std::thread::sleep(Duration::from_millis(500));
    let rest = live.running() && rests_within(&data, COPY_REST);
    if !rest {
        note("the copy is not at rest; what the status and the health file read then");
        status(&data);
        health(&layout);
        println!("service: running={}", live.running());
    }
    let later = ids(&format!("later-{nth}"), 3);
    let taken = accepted(&layout, &later);
    let again = if rest {
        COPY_REST
    } else {
        Duration::from_secs(5)
    };
    let rest = live.running() && rests_within(&data, again) && rest;
    let (code, said) = status(&data);
    let quiet = code == 0 && said.contains("state=quiet") && said.contains("last_failure_kind=-");
    sum.silent += usize::from(behind && rest && quiet);
    let ran = live.stop();
    println!("child: {}", ran.status);
    note("the health file behind the service's end");
    health(&layout);
    sum.ended_unhealthy += usize::from(ran.status.code() != Some(0));
    let rows = ledger(&data);
    let present = |nth: &usize| rows.keys.contains_key(&live_id(*nth));
    let top = (1..=after + 2).rev().find(present).unwrap_or(0);
    let below = preload.iter().cloned().chain((1..top).map(live_id));
    let holes = rows.missing(below).len();
    let held = preload.iter().cloned().chain((1..=before).map(live_id));
    let lost = rows.missing(held);
    let during = (before + 1..=after).filter(present);
    let later_lost = rows.missing(later.into_iter()).len();
    println!(
        "copy {nth}: rest={rest} top={top} holes={holes} lost={} first_lost={:?} during={}/{} later={taken}/3 later_lost={later_lost}",
        lost.len(),
        lost.first(),
        during.count(),
        after - before
    );
    sum.at_rest += usize::from(rest);
    sum.with_holes += usize::from(holes > 0);
    sum.holes += holes;
    sum.with_lost += usize::from(!lost.is_empty());
    sum.lost += lost.len();
    sum.doubled += rows.doubled();
    sum.no_payload += rows.no_payload;
    sum.unread_payload += rows.unread_payload;
    sum.unfinished += rows.unfinished;
    sum.later_lost += later_lost;
}

fn count() -> usize {
    let set = std::env::var("TOD_COPY_COUNT").ok();
    set.map_or(6, |count| count.parse().expect("a count of copies"))
}

fn preload(layout: &Layout, ids: &[String], body: usize) {
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("a handle on the spool");
    for id in ids {
        let appended = spool.append(&support::source(), &arrival(id, body));
        appended.expect("the append returns");
    }
}

struct Load {
    first: usize,
    body: usize,
    live_body: usize,
}

const SMALL: Load = Load {
    first: 200,
    body: 1,
    live_body: 1,
};

const LARGE_ROOT: Load = Load {
    first: 400,
    body: 65_536,
    live_body: 1,
};

const LARGE_ARRIVALS: Load = Load {
    first: 400,
    body: 65_536,
    live_body: 65_536,
};

fn copies_of_a_live_root(form: Form, load: &Load) -> Sum {
    let name = form.name();
    let src = Case::new(&format!("live-{name}-root"));
    let layout = src.layout();
    let data = layout.data().to_path_buf();
    let (first, body, live_body) = (load.first, load.body, load.live_body);
    note(&format!(
        "a service starts over <root> in a process of its own and takes {first} arrivals, each with a body of {body} bytes"
    ));
    let live = up(src.root());
    let first = ids("first", first);
    preload(&layout, &first, body);
    assert!(rests(&data), "the root comes to rest");
    note(&format!(
        "a producer appends one arrival with a body of {live_body} bytes every 10 ms while the copies run"
    ));
    let producer = Producer::start(&layout, Duration::from_millis(10), live_body);
    let mut copies = Vec::new();
    for _ in 0..count() {
        std::thread::sleep(Duration::from_millis(250));
        let dst = Case::new(&format!("live-{name}-copy"));
        let before = producer.sent();
        let began = Instant::now();
        copy(src.root(), dst.root(), form);
        let took = began.elapsed();
        let after = producer.sent();
        copies.push(Copied {
            dst,
            before,
            after,
            took,
        });
    }
    let sent = producer.stop();
    assert!(rests(&data), "the root comes to rest behind the producer");
    let ran = live.stop();
    assert_eq!(ran.status.code(), Some(0));
    note("the root itself holds each arrival as one event");
    let all = first.iter().cloned().chain((1..=sent).map(live_id));
    let all: Vec<String> = all.collect();
    assert!(ledger(&data).whole(&all), "the root's own rows");
    src.finish();
    let mut sum = Sum::default();
    for (nth, copied) in copies.into_iter().enumerate() {
        let examined = AssertUnwindSafe(|| examine(nth + 1, &copied, &first, &mut sum));
        if std::panic::catch_unwind(examined).is_err() {
            println!("copy {}: the reading of the copy panicked", nth + 1);
            sum.broke += 1;
        }
        copied.dst.finish();
    }
    println!(
        "summary: form={name} first={} body={body} live_body={live_body} sent={sent} {sum:?}",
        first.len()
    );
    sum
}

const SPOOL_FIRST: Form = Form::Named(
    "spool-first",
    "-a --reflink=never",
    ["spool", "blobs", "sink.jsonl", "records"],
);

#[test]
fn copies_of_a_live_root_by_one_command_over_the_tree() {
    copies_of_a_live_root(TREE, &SMALL);
}

#[test]
fn copies_of_a_live_root_with_the_stores_named_in_the_order_of_their_names() {
    copies_of_a_live_root(GLOB, &SMALL);
}

#[test]
fn copies_of_a_live_root_with_the_stores_named_in_the_reverse_order() {
    copies_of_a_live_root(REVERSE, &SMALL);
}

#[test]
fn a_copy_of_a_live_root_through_an_archive_starts_with_arrivals_gone_and_no_word_shows_it() {
    let sum = copies_of_a_live_root(Form::Archive, &SMALL);
    assert_eq!(sum.silent, sum.cursor_behind_acked, "{sum:?}");
}

#[test]
fn copies_of_a_live_root_of_large_payloads_by_one_command_over_the_tree() {
    copies_of_a_live_root(TREE, &LARGE_ROOT);
}

#[test]
fn copies_of_a_live_root_of_large_payloads_by_one_command_that_shares_no_block() {
    copies_of_a_live_root(BYTES, &LARGE_ROOT);
}

#[test]
fn copies_of_a_live_root_of_large_payloads_with_the_spool_named_first() {
    copies_of_a_live_root(SPOOL_FIRST, &LARGE_ROOT);
}

#[test]
fn copies_of_a_live_root_that_takes_large_payloads_through_an_archive() {
    copies_of_a_live_root(Form::Archive, &LARGE_ARRIVALS);
}

#[test]
fn copies_of_a_live_root_that_takes_large_payloads_by_one_command_that_shares_no_block() {
    copies_of_a_live_root(BYTES, &LARGE_ARRIVALS);
}
