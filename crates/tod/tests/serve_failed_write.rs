#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::panic::AssertUnwindSafe;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::OpenFlags;
use tod::serve::health::{Reason, Status};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Faults, Stepper, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Wired};
use tod_blob_fs::FsBlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{DeliveryKey, EventKind, Key, MAX_BODY_LEN, Position, TaskState};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{Sole, Store};

use support::{Case, LINE, Ran, START, StoreClock};

const BLOCK: u64 = 512;
const MARGIN: u64 = 64 * 1024;
const INDEX_FILE_LEN: u64 = 32_768;
const READS: &str = "@reads ";
const SETTLED: &str = "@settled";
const LOGGED: &str = "@log ";
const DISK: &str = "disk";
const DISK_KIB: u64 = 4096;

#[derive(Clone)]
struct Reads {
    records: Arc<Store<Sole>>,
    blobs: Arc<FsBlobStore>,
    spool: Arc<IntakeSpool>,
}

impl Reads {
    fn any_failed(&self) -> bool {
        self.records.fault().is_some() || self.blobs.fault().is_some() || self.spool.is_dead()
    }

    fn line(&self) -> String {
        let records = self
            .records
            .fault()
            .map(|f| format!("{:?}/{}", f.class(), f.code()));
        let blobs = self
            .blobs
            .fault()
            .map(|f| format!("{:?}/{}", f.class, f.code));
        let spool = self.spool.is_dead().then(|| "dead".to_owned());
        let shown = |read: Option<String>| read.unwrap_or_else(|| "-".to_owned());
        format!(
            "{READS}records={} blobs={} spool={}",
            shown(records),
            shown(blobs),
            shown(spool)
        )
    }
}

fn first_host(
    root: &Path,
    clock: &StoreClock,
    mut wait: Wait,
    at_fault: impl Fn() + Send + Sync + 'static,
) -> (u8, String) {
    let Wired {
        mut health,
        opened,
        fixed,
        clock: host_clock,
        entropy,
        listener,
        producer,
        ..
    } = support::wired_at(root, clock);
    let settled = if listener.wired() {
        Status::Healthy
    } else {
        Status::Unhealthy(Reason::Gate)
    };
    health.write(settled).expect("the start's line");
    let reads = Reads {
        records: Arc::clone(&opened.records),
        blobs: Arc::clone(&opened.blobs),
        spool: Arc::clone(&opened.spool),
    };
    let faults = Faults::of(&opened, &producer);
    let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
    let board = support::board(&stepper, &health, &opened.spool);
    let failed = Arc::new(AtomicBool::new(false));
    let (seen, behind) = (reads.clone(), Arc::clone(&failed));
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(_) = stop {
            assert!(
                !failed.load(Ordering::SeqCst),
                "the loop stepped behind a failed write"
            );
            if seen.any_failed() {
                failed.store(true, Ordering::SeqCst);
                at_fault();
            }
        }
    });
    let wait: Wait = Box::new(move |period| {
        assert!(
            !behind.load(Ordering::SeqCst),
            "the loop waited behind a failed write"
        );
        wait(period)
    });
    let (wait, stops) = support::guarded(wait, stops);
    let status = support::looped(stepper, &faults, wait, &stops, &mut health, &board);
    let line = reads.line();
    println!("{line}");
    println!(
        "{LOGGED}{}",
        spool_log(&Layout::new(root).expect("the root resolves"))
    );
    (status, line)
}

#[test]
fn child() {
    let Some((role, _)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    let clock = StoreClock::at(START);
    if role == "first host" {
        let (status, _) = first_host(&dir, &clock, support::done_at_first_wait(), || {});
        std::process::exit(i32::from(status));
    }
    if let Some(length) = role.strip_prefix("spool host ") {
        let payload = vec![b'x'; length.parse().expect("a payload's length")];
        let arrivals = ["a", "b", "c"].map(|id| sized(id, &payload));
        let at_wait = Layout::new(&dir).expect("the root resolves");
        let mut waits = 0;
        let wait: Wait = Box::new(move |_| {
            waits += 1;
            if waits > 1 {
                return Woke::Done;
            }
            append(&producer(&at_wait), &arrivals);
            Woke::Again
        });
        let (status, _) = first_host(&dir, &clock, wait, || {});
        std::process::exit(i32::from(status));
    }
    let adapter = role.strip_prefix("full disk ");
    let adapter = adapter.unwrap_or_else(|| panic!("{role} is no role of this test binary"));
    let arrivals = match adapter {
        "records" => [sized("a", &[]), sized("b", &[])],
        "blobs" => [support::arrival("a"), support::arrival("b")],
        other => panic!("{other} is no adapter of a full-disk leg"),
    };
    let disk = dir.join(DISK);
    let device = |path: &Path| fs::symlink_metadata(path).expect("a device").dev();
    assert_ne!(
        device(&dir),
        device(&disk),
        "{} is no mount of its own",
        disk.display()
    );
    full_disk(&disk, &clock, adapter, &arrivals);
}

fn full_disk(root: &Path, clock: &StoreClock, adapter: &str, arrivals: &[Arrival]) {
    set_up(root, clock);
    let layout = Layout::new(root).expect("the root resolves");
    let filler = root.join("filler");
    let (appended, at_wait, path) = (arrivals.to_vec(), layout.clone(), filler.clone());
    let mut waits = 0;
    let wait: Wait = Box::new(move |_| {
        waits += 1;
        if waits > 1 {
            return Woke::Done;
        }
        append(&producer(&at_wait), &appended);
        println!("@filled {}", filled(&path, DISK_KIB * 1024));
        Woke::Again
    });
    let removed = filler.clone();
    let (status, line) = first_host(root, clock, wait, move || {
        fs::remove_file(&removed).expect("the filler is removed");
    });
    ended(
        Some(i32::from(status)),
        &layout,
        &line,
        (adapter, "Full/13"),
    );
    assert!(!filler.exists(), "the stop point removed the filler");
    settled_after(root, arrivals);
    println!("{SETTLED} {adapter}");
}

fn filled(path: &Path, cap: u64) -> u64 {
    let mut filler = fs::File::create_new(path).expect("the filler opens");
    let chunk = vec![0_u8; 64 * 1024];
    let mut written = 0;
    loop {
        let room =
            usize::try_from(cap + 1 - written).map_or(chunk.len(), |room| room.min(chunk.len()));
        let count = match filler.write(&chunk[..room]) {
            Ok(count) => u64::try_from(count).expect("a count"),
            Err(error) if error.kind() == std::io::ErrorKind::StorageFull => return written,
            Err(error) => panic!("the filler's write: {error}"),
        };
        written += count;
        if count == 0 || written > cap {
            drop(filler);
            fs::remove_file(path).expect("the filler is removed");
            panic!(
                "the filler wrote {written} bytes, the last write {count}, and met no full file system of {cap} bytes"
            );
        }
    }
}

fn sized(id: &str, payload: &[u8]) -> Arrival {
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), payload.to_vec())
}

fn producer(layout: &Layout) -> IntakeSpool {
    IntakeSpool::open(&layout.data().join(SPOOL)).expect("a producer's handle")
}

fn append(spool: &IntakeSpool, arrivals: &[Arrival]) -> Option<Position> {
    let mut last = None;
    for arrival in arrivals {
        let appended = spool.append(&support::source(), arrival);
        last = Some(appended.expect("the append returns"));
    }
    last
}

fn payload_len(floor: u64) -> usize {
    let length = usize::try_from(floor).expect("a length");
    assert!(
        length <= MAX_BODY_LEN,
        "the floor {floor} passes a payload's bound"
    );
    length
}

fn done_behind_the_start_line() -> Woke {
    drop(std::io::stdout().lock());
    Woke::Done
}

fn set_up(root: &Path, clock: &StoreClock) {
    let wait: Wait = Box::new(|_| done_behind_the_start_line());
    let host = support::host(clock, wait, support::no_stops());
    let status = support::entry(support::line(), root, host);
    assert_eq!(status, 0, "the set-up start");
}

fn followed(root: &Path, clock: &StoreClock, owed: usize) -> u8 {
    let moved = clock.clone();
    let mut waits = 0;
    let wait: Wait = Box::new(move |_| {
        waits += 1;
        if waits > 1 {
            return done_behind_the_start_line();
        }
        moved.advance(tod_core::verbs::LEASE_TERM_MS + 1);
        Woke::Again
    });
    let (layout, at) = (Layout::new(root).expect("the root resolves"), clock.clone());
    let stops = support::stops(move |stop| {
        if let Stop::Written(Status::Healthy | Status::Unhealthy(Reason::Gate)) = stop {
            let records = support::open_records(&layout, &at);
            let tasks = support::tasks(&records);
            let done = tasks.iter().filter(|task| task.state == TaskState::Done);
            let done = done.count();
            assert!(
                done < owed,
                "{done} of {owed} tasks stand done ahead of the first step"
            );
        }
    });
    let host = support::host(clock, wait, stops);
    support::entry(support::line(), root, host)
}

fn shelled(ahead: &[&str], script: &str, command: &Command) -> Command {
    let words = [ahead, &["sh", "-c"]].concat();
    let mut shell = Command::new(words[0]);
    shell
        .args(&words[1..])
        .arg(format!("{script} && exec \"$0\" \"$@\""))
        .arg(command.get_program())
        .args(command.get_args());
    for (key, value) in command.get_envs() {
        if let Some(value) = value {
            shell.env(key, value);
        } else {
            shell.env_remove(key);
        }
    }
    if let Some(dir) = command.get_current_dir() {
        shell.current_dir(dir);
    }
    shell.stdin(Stdio::null());
    shell
}

fn limited(bytes: u64) -> String {
    let blocks = bytes / BLOCK + 1;
    assert!(
        blocks * BLOCK >= INDEX_FILE_LEN,
        "a limit of {blocks} blocks stands under an index file"
    );
    let script = format!("trap '' XFSZ && ulimit -f {blocks}");
    let limits = "while read -r row; do case $row in 'Max file size'*) echo \"$row\";; esac; done";
    let proof = Command::new("sh")
        .arg("-c")
        .arg(format!("{script} && {limits} < /proc/self/limits"))
        .stdin(Stdio::null())
        .output();
    let limit = proof.as_ref().ok().filter(|ran| ran.status.success());
    let limit = limit.and_then(|ran| {
        let out = String::from_utf8_lossy(&ran.stdout);
        out.split_whitespace().nth(3).map(str::to_owned)
    });
    assert_eq!(
        limit,
        Some((blocks * BLOCK).to_string()),
        "sh sets no file size limit of {blocks} blocks by `{script}`, as /proc/self/limits reads it: {proof:?}"
    );
    script
}

fn first_under(case: &Case, script: &str) -> Ran {
    let command = support::rerun("child", "first host", case.root(), &LINE);
    support::ran(shelled(&[], script, &command), "first host")
}

fn spool_host(case: &Case, length: usize, script: Option<&str>) -> Ran {
    let role = format!("spool host {length}");
    let command = support::rerun("child", &role, case.root(), &LINE);
    let command = match script {
        Some(script) => shelled(&[], script, &command),
        None => command,
    };
    support::ran(command, "spool host")
}

fn spool_log(layout: &Layout) -> u64 {
    let log = format!("{}-wal", tod_intake_spool::FILE_NAME);
    let log = fs::metadata(layout.data().join(SPOOL).join(log));
    log.expect("the spool's log stands").len()
}

fn logged(ran: &Ran) -> u64 {
    let out = String::from_utf8_lossy(&ran.stdout);
    let mut found = out.lines().filter_map(|line| {
        line.find(LOGGED)
            .map(|at| line[at + LOGGED.len()..].to_owned())
    });
    let length = found.next();
    let length = length.unwrap_or_else(|| panic!("no length of the spool's log: {}", text(ran)));
    assert!(
        found.next().is_none(),
        "one length of the spool's log: {}",
        text(ran)
    );
    length
        .parse()
        .unwrap_or_else(|_| panic!("the length of the spool's log parses: {}", text(ran)))
}

fn files(layout: &Layout) -> Vec<(String, u64)> {
    let mut found = Vec::new();
    support::files_under(layout.data(), &mut found);
    let named = found.into_iter().map(|file| {
        let length = fs::metadata(&file).expect("a file's length").len();
        let name = file
            .strip_prefix(layout.data())
            .expect("a file of the data directory");
        (name.display().to_string(), length)
    });
    named.collect()
}

fn longest(layout: &Layout) -> u64 {
    let lengths = files(layout).into_iter().map(|(_, length)| length);
    lengths.max().expect("a file under the data directory")
}

fn sizes(layout: &Layout) -> String {
    let shown = files(layout)
        .into_iter()
        .map(|(name, length)| format!("{name}={length}"));
    shown.collect::<Vec<_>>().join(" ")
}

fn text(ran: &Ran) -> String {
    let (out, err) = (
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr),
    );
    format!("{}\nstdout:\n{out}\nstderr:\n{err}", ran.status)
}

fn reads_of(ran: &Ran) -> String {
    let out = String::from_utf8_lossy(&ran.stdout);
    let mut found = out
        .lines()
        .filter_map(|line| line.find(READS).map(|at| line[at..].to_owned()));
    let line = found.next();
    let line = line.unwrap_or_else(|| panic!("no line of the reads: {}", text(ran)));
    assert!(
        found.next().is_none(),
        "one line of the reads: {}",
        text(ran)
    );
    line
}

fn expected(read: (&str, &str)) -> String {
    let shown = |adapter: &str| if adapter == read.0 { read.1 } else { "-" };
    let (records, blobs, spool) = (shown("records"), shown("blobs"), shown("spool"));
    format!("{READS}records={records} blobs={blobs} spool={spool}")
}

fn ended(code: Option<i32>, layout: &Layout, line: &str, read: (&str, &str)) {
    assert_eq!(code, Some(1), "{line}");
    let (status, reason) = support::status(layout);
    assert_eq!(
        (status.as_str(), reason.as_str()),
        ("unhealthy", Some("stores")),
        "{line}"
    );
    assert_eq!(line, expected(read));
}

fn ended_first(case: &Case, ran: &Ran, read: (&str, &str)) {
    let line = reads_of(ran);
    eprintln!("{line}");
    ended(ran.status.code(), &case.layout(), &line, read);
}

fn bounded(layout: &Layout, kind: RecordKind, cap: usize) -> usize {
    let file = layout
        .data()
        .join(tod::stores::RECORDS)
        .join(tod_store_sqlite::FILE_NAME);
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection =
        rusqlite::Connection::open_with_flags(file, flags).expect("a read-only connection");
    let cap = i64::try_from(cap).expect("a cap");
    let count: i64 = connection
        .query_row(
            "SELECT count(*) FROM (SELECT 1 FROM main.record WHERE kind = ?1 LIMIT ?2)",
            rusqlite::params![kind.code(), cap],
            |row| row.get(0),
        )
        .expect("a count of the rows up to the cap");
    usize::try_from(count).expect("a count")
}

fn settled_after(root: &Path, arrivals: &[Arrival]) {
    let (layout, clock) = (
        Layout::new(root).expect("the root resolves"),
        StoreClock::at(START),
    );
    assert_eq!(
        followed(root, &clock, arrivals.len()),
        0,
        "the host that follows"
    );
    assert_eq!(
        support::status(&layout),
        support::healthy(),
        "the line of a start whose parts open"
    );
    for kind in [RecordKind::Event, RecordKind::Task] {
        let count = bounded(&layout, kind, arrivals.len() + 1);
        assert_eq!(
            count,
            arrivals.len(),
            "the {kind:?} rows, counted up to one past the arrivals"
        );
    }
    let events = support::delivered_arrivals(&layout, &clock, arrivals);
    let bound: BTreeSet<_> = events.iter().filter_map(|event| event.task).collect();
    assert_eq!(
        bound.len(),
        arrivals.len(),
        "each arrival's event is bound to a task of its own"
    );
}

#[test]
fn a_record_store_write_past_a_file_size_limit_ends_the_host_and_the_next_host_settles_the_rest() {
    let case = Case::new("serve-limit-records");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    set_up(case.root(), &clock);
    let arrivals = ["a", "b", "c", "d", "e"].map(support::arrival);
    append(&producer(&layout), &arrivals);
    let floor = longest(&layout) + MARGIN;
    let script = limited(floor);
    let ran = first_under(&case, &script);
    eprintln!("@sizes floor={floor} `{script}` {}", sizes(&layout));
    ended_first(&case, &ran, ("records", "Io/778"));
    settled_after(case.root(), &arrivals);
    case.finish();
}

#[test]
fn a_blob_store_write_past_a_file_size_limit_ends_the_host_and_the_next_host_settles_the_rest() {
    let case = Case::new("serve-limit-blobs");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    set_up(case.root(), &clock);
    let floor = longest(&layout) + MARGIN;
    let length = payload_len(floor);
    let arrivals = [
        sized("long", &vec![b'x'; length]),
        support::arrival("small"),
    ];
    append(&producer(&layout), &arrivals);
    let script = limited(floor);
    let ran = first_under(&case, &script);
    eprintln!("@sizes floor={floor} `{script}` {}", sizes(&layout));
    ended_first(&case, &ran, ("blobs", "Io/778"));
    settled_after(case.root(), &arrivals);
    case.finish();
}

#[test]
fn a_spool_write_past_a_file_size_limit_ends_the_host_and_the_next_host_binds_each_delivery_once() {
    let case = Case::new("serve-limit-spool");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    set_up(case.root(), &clock);
    let floor = longest(&layout) + MARGIN;
    let payload = vec![b'x'; payload_len(floor)];
    let arrivals = ["a", "b", "c"].map(|id| sized(id, &payload));
    let before = producer(&layout).acked(&support::source());
    let before = before.expect("acked");
    let issued = Position::new(before.get() + 3).expect("a position");
    let twin = Case::new("serve-limit-spool-twin");
    set_up(twin.root(), &clock);
    let unlimited = spool_host(&twin, payload.len(), None);
    assert_eq!(unlimited.status.code(), Some(0), "{}", text(&unlimited));
    let log = logged(&unlimited);
    assert!(
        log >= 4_096,
        "the twin's log holds a page or more: {}",
        text(&unlimited)
    );
    twin.finish();
    let script = limited(log - 4_096);
    let ran = spool_host(&case, payload.len(), Some(&script));
    let cut = logged(&ran);
    let positions = |spool: &IntakeSpool| {
        let acked = spool.acked(&support::source()).expect("acked");
        (acked, spool.last(&support::source()).expect("last"))
    };
    let kept = producer(&layout);
    let held = positions(&kept);
    let pending = kept.read(&support::source(), before, arrivals.len() + 1);
    let pending = pending.expect("the pending deliveries");
    drop(kept);
    eprintln!(
        "@sizes floor={floor} log={log} `{script}` {}",
        sizes(&layout)
    );
    ended_first(&case, &ran, ("spool", "dead"));
    assert_eq!(
        cut,
        ((log - 4_096) / BLOCK + 1) * BLOCK,
        "the host's write to the spool's log stops at the limit, under the {log} bytes of the twin's log"
    );
    assert_eq!(
        held,
        (before, issued),
        "the acknowledgement stands where it stood ahead of the first host"
    );
    assert_eq!(
        positions(&producer(&layout)),
        (before, issued),
        "a handle opened behind the close of the kept one reads the same positions"
    );
    assert!(before < issued, "{before:?} {issued:?}");
    assert_eq!(
        (pending.arrivals(), pending.position()),
        (&arrivals[..], issued),
        "the spool holds the three deliveries behind the acknowledgement"
    );
    {
        let records = support::open_records(&layout, &clock);
        assert_eq!(
            support::events(&records).len(),
            3,
            "the chunk's commit stands"
        );
        let cursor = records.get(&Key::SourceCursor(support::source()));
        let cursor = cursor.expect("a read").expect("the source's cursor");
        let Record::SourceCursor(cursor) = cursor.record() else {
            panic!("{cursor:?} under the cursor's key");
        };
        assert_eq!(
            cursor.position, issued,
            "the chunk's commit moves the cursor"
        );
    }
    settled_after(case.root(), &arrivals);
    assert_eq!(
        positions(&producer(&layout)),
        (issued, issued),
        "the host that follows acknowledges the chunk through its last position"
    );
    case.finish();
}

#[test]
fn limited_child() {
    let Some((role, _)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    if role == "limited set-ups" {
        let load = match tod::load::set_up(&dir, &tod::load::host_clock()) {
            Ok(_) => 1,
            Err(tod::load::Word::Workload) => 0,
            Err(_) => 4,
        };
        let world = tod::drill::world::World::build(&dir, tod::drill::Drill::StopIntake, 0);
        std::process::exit(SET_UPS + load + 2 * i32::from(world.is_some()));
    }
    let clock = StoreClock::at(START);
    let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    host.fns = tod::serve::host::HostFns {
        file_limit: match role.as_str() {
            "unread limit" => || None,
            "limited start" => tod::serve::host::HostFns::system().file_limit,
            _ => panic!("unknown child role: {role}"),
        },
        ..support::fns()
    };
    let status = support::entry(support::line(), &dir, host);
    std::process::exit(i32::from(status));
}

#[test]
fn a_start_under_a_file_size_limit_is_refused_with_stores_and_builds_no_data() {
    let case = Case::new("serve-limit-start");
    let layout = case.layout();
    let script = limited(1 << 30);
    let command = support::rerun("limited_child", "limited start", case.root(), &LINE);
    let ran = support::ran(shelled(&[], &script, &command), "limited start");
    assert_eq!(ran.status.code(), Some(1), "{}", text(&ran));
    assert_eq!(support::status(&layout), support::unhealthy("stores"));
    let data = fs::symlink_metadata(layout.data()).map_err(|error| error.kind());
    assert_eq!(data.err(), Some(std::io::ErrorKind::NotFound), "no data");
    let line = "tod serve: stores: the process's file size limit: 1073742336 bytes\n";
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    case.finish();
}

const SET_UPS: i32 = 40;

#[test]
fn an_unreadable_limit_is_named_on_standard_error() {
    let case = Case::new("serve-limit-unreadable");
    let ran = support::spawn("limited_child", "unread limit", case.root(), &LINE);
    assert_eq!(ran.status.code(), Some(1));
    assert_eq!(
        ran.stderr,
        b"tod serve: stores: the process's file size limit: unreadable\n"
    );
    assert_eq!(
        support::status(&case.layout()),
        support::unhealthy("stores")
    );
    case.finish();
}

#[test]
fn the_load_and_a_drill_under_a_file_size_limit_set_nothing_up() {
    let case = Case::new("serve-limit-set-ups");
    let role = "limited set-ups";
    let command = support::rerun("limited_child", role, case.root(), &LINE);
    let ran = support::ran(shelled(&[], &limited(1 << 30), &command), role);
    assert_eq!(
        ran.status.code(),
        Some(SET_UPS),
        "under a limit the load answers workload and no world is built: {}",
        text(&ran)
    );
    let ran = support::ran(shelled(&[], "true", &command), role);
    assert_eq!(
        ran.status.code(),
        Some(SET_UPS + 3),
        "with no limit the load sets up and a world is built: {}",
        text(&ran)
    );
    case.finish();
}

const RECORDS_ON_DISK: &str =
    "a_record_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest";
const BLOBS_ON_DISK: &str =
    "a_blob_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest";

fn on_a_full_disk(test: &str, adapter: &str) {
    let case = Case::new(&format!("serve-disk-{adapter}"));
    let disk = case.root().join(DISK);
    fs::create_dir(&disk).expect("the mount's directory");
    let unshare = ["unshare", "--user", "--map-root-user", "--mount"];
    let mount = format!("mount -n -t tmpfs -o size={DISK_KIB}k,mode=0700 tmpfs {DISK}");
    let mounted = Command::new(unshare[0])
        .args(&unshare[1..])
        .args(["sh", "-c", &mount])
        .current_dir(case.root())
        .stdin(Stdio::null())
        .output();
    if !mounted.as_ref().is_ok_and(|ran| ran.status.success()) {
        eprintln!("the mount alone: {mounted:?}");
        case.finish_empty(DISK);
        let arm = format!("{test}: no private memory file system mounts for this user");
        support::waived("full-disk", &arm);
        return;
    }
    let role = format!("full disk {adapter}");
    let command = support::rerun("child", &role, case.root(), &LINE);
    let ran = support::ran(shelled(&unshare, &mount, &command), &role);
    eprintln!("{}", reads_of(&ran));
    assert!(ran.status.success(), "{}", text(&ran));
    let out = String::from_utf8_lossy(&ran.stdout);
    let mark = format!("{SETTLED} {adapter}");
    let marks = out
        .lines()
        .enumerate()
        .filter(|(_, line)| line.ends_with(&mark));
    let marks: Vec<usize> = marks.map(|(at, _)| at).collect();
    let reads = out.lines().position(|line| line.contains(READS));
    assert!(
        matches!(marks[..], [at] if reads.is_some_and(|reads| reads < at)),
        "one completion mark behind the line of the reads: {}",
        text(&ran)
    );
    case.finish_empty(DISK);
}

#[test]
fn a_record_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest() {
    on_a_full_disk(RECORDS_ON_DISK, "records");
}

#[test]
fn a_blob_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest() {
    on_a_full_disk(BLOBS_ON_DISK, "blobs");
}

#[test]
fn a_full_disk_child_over_a_directory_that_is_no_mount_fails_ahead_of_its_first_write() {
    let case = Case::new("serve-disk-unmounted");
    let disk = case.root().join(DISK);
    fs::create_dir(&disk).expect("the directory that stands in for the mount");
    let watched = [disk.clone(), case.root().to_path_buf()];
    let end = case.root().join("end");
    let (ran, made) = support::watch::during(&end, &watched, support::watch::NAMES, || {
        support::spawn("child", "full disk records", case.root(), &LINE)
    });
    let err = String::from_utf8_lossy(&ran.stderr);
    assert!(!ran.status.success(), "{}", text(&ran));
    let named = format!("{} is no mount of its own", disk.display());
    assert!(err.contains(&named), "{err}");
    assert!(
        made.is_empty(),
        "the child made or removed a name ahead of its refusal: {made:?}"
    );
    case.finish_empty(DISK);
}

#[test]
fn a_case_root_that_holds_more_than_its_mount_point_keeps_its_contents() {
    let case = Case::new("serve-disk-sentinel");
    let root = case.root().to_path_buf();
    fs::create_dir(root.join(DISK)).expect("the mount's directory");
    let sentinel = root.join("sentinel");
    fs::write(&sentinel, b"kept").expect("a sentinel");
    let refused = std::panic::catch_unwind(AssertUnwindSafe(|| case.finish_empty(DISK)));
    assert!(
        refused.is_err(),
        "the removal refuses a root that holds a sentinel"
    );
    assert_eq!(fs::read(&sentinel).expect("the sentinel stands"), b"kept");
    fs::remove_file(&sentinel).expect("the sentinel is removed");
    fs::remove_dir(&root).expect("the case's directory is removed");
}

#[test]
fn the_filler_stops_at_its_cap_and_removes_its_file_where_no_file_system_fills() {
    let case = Case::new("serve-filler-cap");
    let filler = case.root().join("filler");
    let cap = 2 * 64 * 1024;
    let stopped = std::panic::catch_unwind(|| filled(&filler, cap));
    let stopped = stopped.expect_err("the filler meets no full file system");
    let message = stopped.downcast_ref::<String>().expect("a panic message");
    let named = format!("the filler wrote {} ", cap + 1);
    assert!(message.starts_with(&named), "{message}");
    assert!(!filler.exists(), "the filler is removed");
    case.finish();
}

#[test]
fn a_full_disk_leg_with_no_mount_program_fails_unless_the_variable_lists_its_key() {
    let case = Case::new("serve-disk-waiver");
    let empty = case.root().join("empty");
    fs::create_dir(&empty).expect("an empty directory");
    let rerun = |keys: Option<&str>| {
        let mut command = Command::new(std::env::current_exe().expect("the test binary"));
        command
            .args([
                RECORDS_ON_DISK,
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("PATH", &empty)
            .env_remove("TOD_SERVE_WAIVED_ARMS")
            .stdin(Stdio::null());
        if let Some(keys) = keys {
            command.env("TOD_SERVE_WAIVED_ARMS", keys);
        }
        support::ran(command, "waiver")
    };
    let arm = format!("{RECORDS_ON_DISK}: no private memory file system mounts for this user");
    let named = format!("TOD_SERVE_WAIVED_ARMS does not list the key full-disk: {arm}");
    for keys in [None, Some("full-disks, a-full-disk,full,disk")] {
        let refused = rerun(keys);
        let err = String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success(), "{keys:?}: {}", text(&refused));
        assert!(err.contains(&named), "{keys:?}: {err}");
    }
    let passed = format!("passed over: {arm}");
    for keys in ["full-disk", "other , full-disk "] {
        let waived = rerun(Some(keys));
        let err = String::from_utf8_lossy(&waived.stderr);
        assert!(waived.status.success(), "{keys:?}: {}", text(&waived));
        let lines = err.lines().filter(|line| *line == passed).count();
        assert_eq!(lines, 1, "{keys:?}: one passed-over line: {err}");
    }
    case.finish();
}

mod the_put_of_a_connection_s_manifest {
    use super::*;

    use tod::connections::{INTAKE, TRACKER};
    use tod_core::ports::{blob_store::BlobStore, clock::InMemoryClock, entropy::InMemoryEntropy};
    use tod_core::records::{Connection, Timestamp};

    /// `limited(PAGE - 1)` sets a limit of `PAGE` bytes. It leaves room for an index file of `INDEX_FILE_LEN` bytes
    /// and falls 56 bytes short of a one-frame log.
    const PAGE: u64 = 65_536;

    #[test]
    fn child() {
        if let Some((_, words)) = support::role() {
            let dir = std::env::current_dir().expect("the child's working directory");
            std::process::exit(i32::from(start(words, &dir)));
        }
    }

    fn start(words: Vec<std::ffi::OsString>, root: &Path) -> u8 {
        let (clock, wait) = (StoreClock::at(START), support::done_at_first_wait());
        let host = support::host(&clock, wait, support::no_stops());
        support::entry(words, root, host)
    }

    fn registered(layout: &Layout) {
        let clock = StoreClock::at(START).host();
        let ids = InMemoryClock::new(Timestamp::from_millis(START));
        let ids = (&ids as _, &InMemoryEntropy::new(223) as _);
        let (none, stops) = (BTreeSet::new(), support::no_stops());
        let opened = tod::serve::setup::set_up(layout, &clock, &none, ids, &stops, support::fns());
        let scope = support::registered(&*opened.expect("the set-up builds").records);
        let file = format!("{}.db", support::hex(&scope.to_bytes()));
        repaged(&layout.data().join(tod::stores::BLOBS).join(file));
    }

    fn repaged(file: &Path) {
        let plain = rusqlite::Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE);
        let plain = plain.expect("the closed compartment opens");
        let pages = format!("PRAGMA journal_mode = DELETE; PRAGMA page_size = {PAGE}; VACUUM;");
        plain.execute_batch(&pages).expect("the pages change");
        let mode = plain.query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0));
        let page = plain.query_one("PRAGMA page_size", [], |row| row.get(0));
        assert_eq!((mode, page), (Ok("wal".to_owned()), Ok(PAGE.cast_signed())));
        plain.close().expect("the compartment closes");
    }

    fn stored(layout: &Layout) -> Vec<Connection> {
        let records = support::open_records(layout, &StoreClock::at(START));
        let rows = support::rows(&records, RecordKind::Connection).into_iter();
        rows.map(|row| match row {
            Record::Connection(connection) => connection,
            other => panic!("{other:?} under a connection's key"),
        })
        .collect()
    }

    #[test]
    fn a_failed_put_ends_the_start_and_the_next_start_on_the_same_root_stores_both_connections() {
        let case = Case::new("serve-limit-manifest");
        let layout = case.layout();
        registered(&layout);
        assert_eq!(stored(&layout), [], "the set-up stores no connection");
        let child = "the_put_of_a_connection_s_manifest::child";
        let command = support::rerun(child, "start", case.root(), &LINE);
        let ran = support::ran(shelled(&[], &limited(PAGE - 1), &command), "start");
        assert_eq!(ran.status.code(), Some(1), "{}", text(&ran));
        assert_eq!(support::status(&layout), support::unhealthy("connections"));
        let line = format!(
            "tod serve: connections: {}: the blob store's put of a manifest returned an error: \
             outcome unknown: commit the payload failed: I/O error, code 778\n",
            layout.data().display()
        );
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        assert_eq!(stored(&layout), [], "no record behind the failed put");
        assert_eq!(start(support::line(), case.root()), 0, "the next start");
        assert_eq!(support::status(&layout), support::healthy());
        let blobs = FsBlobStore::open(&layout.data().join(tod::stores::BLOBS));
        let blobs = blobs.expect("the blob store opens");
        let read = stored(&layout).into_iter().map(|row| {
            let manifest = blobs.get(row.compartment, &row.manifest).expect("a read");
            (row.id.as_str().to_owned(), manifest)
        });
        let listed = [INTAKE, TRACKER].map(|listed| {
            let manifest = listed.manifest.as_bytes().to_vec();
            (listed.id.to_owned(), Some(manifest))
        });
        assert_eq!(read.collect::<Vec<_>>(), listed);
        drop(blobs);
        case.finish();
    }
}
