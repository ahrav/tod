#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;

use tod::serve::health::Status;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{self, Faults, Stepper, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Wired};
use tod_blob_fs::FsBlobStore;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, MAX_BODY_LEN};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

use support::{Case, LINE, START, StoreClock};

const BLOCK: u64 = 512;
const MARGIN: u64 = 64 * 1024;
const INDEX: u64 = 32_768;
const READS: &str = "@reads ";
const DISK: &str = "disk";
const DISK_SIZE: &str = "size=4096k,mode=0700";

#[derive(Clone)]
struct Reads {
    records: Arc<SqliteStore>,
    blobs: Arc<FsBlobStore>,
    spool: Arc<IntakeSpool>,
}

impl Reads {
    fn named(&self) -> bool {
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
    wait: Wait,
    at_step: impl Fn(&Reads) + Send + Sync + 'static,
) -> (u8, Reads) {
    let Wired {
        mut health,
        opened,
        fixed,
        clock: host_clock,
        entropy,
        ..
    } = support::wired_at(root, clock);
    health.write(Status::Healthy).expect("the healthy line");
    let reads = Reads {
        records: Arc::clone(&opened.records),
        blobs: Arc::clone(&opened.blobs),
        spool: Arc::clone(&opened.spool),
    };
    let faults = Faults::of(&opened);
    let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
    let seen = reads.clone();
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(_) = stop {
            at_step(&seen);
        }
    });
    let (wait, stops) = support::guarded(wait, stops);
    (run::run(stepper, &faults, wait, &stops, &mut health), reads)
}

#[test]
fn child() {
    let Some((role, _)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    let clock = StoreClock::at(START);
    match role.as_str() {
        "first host" => {
            let (status, reads) = first_host(&dir, &clock, support::done_at_first_wait(), |_| {});
            println!("{}", reads.line());
            drop(reads);
            std::process::exit(i32::from(status));
        }
        "full disk records" => full_disk(&dir.join(DISK), &clock, &[empty("a"), empty("b")]),
        "full disk blobs" => {
            let arrivals = [support::arrival("a"), support::arrival("b")];
            full_disk(&dir.join(DISK), &clock, &arrivals);
        }
        other => panic!("{other} is no role of this test binary"),
    }
}

fn full_disk(root: &Path, clock: &StoreClock, arrivals: &[Arrival]) {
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
        println!("@filled {}", filled(&path));
        Woke::Again
    });
    let removed = filler.clone();
    let (status, reads) = first_host(root, clock, wait, move |reads| {
        if reads.named() && removed.exists() {
            fs::remove_file(&removed).expect("the filler is removed");
        }
    });
    let (word, reason) = support::status(&layout);
    println!(
        "{} status={status} health={word} reason={reason}",
        reads.line()
    );
    drop(reads);
    assert!(!filler.exists(), "the stop point removed the filler");
    assert_eq!(followed(root, clock), 0, "the host that follows");
    assert_eq!(support::status(&layout).0, "healthy");
    support::delivered_arrivals(&layout, clock, arrivals);
    println!("@settled");
}

fn filled(path: &Path) -> u64 {
    let mut filler = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the filler opens");
    let chunk = vec![0_u8; 64 * 1024];
    let mut written = 0;
    loop {
        match filler.write(&chunk) {
            Ok(count) => written += u64::try_from(count).expect("a count"),
            Err(error) if error.kind() == std::io::ErrorKind::StorageFull => return written,
            Err(error) => panic!("the filler's write: {error}"),
        }
    }
}

fn empty(id: &str) -> Arrival {
    sized(id, &[])
}

fn sized(id: &str, payload: &[u8]) -> Arrival {
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), payload.to_vec())
}

fn producer(layout: &Layout) -> IntakeSpool {
    IntakeSpool::open(&layout.data().join(SPOOL)).expect("a producer's handle")
}

fn append(spool: &IntakeSpool, arrivals: &[Arrival]) {
    for arrival in arrivals {
        let appended = spool.append(&support::source(), arrival);
        appended.expect("the append returns");
    }
}

fn set_up(root: &Path, clock: &StoreClock) {
    let host = support::host(clock, support::done_at_first_wait(), support::no_stops());
    let status = tod::serve::entry(support::line(), root, host);
    assert_eq!(status, 0, "the set-up start");
}

fn followed(root: &Path, clock: &StoreClock) -> u8 {
    let moved = clock.clone();
    let mut waits = 0;
    let wait: Wait = Box::new(move |_| {
        waits += 1;
        if waits > 1 {
            return Woke::Done;
        }
        moved.advance(tod_core::verbs::LEASE_TERM_MS + 1);
        Woke::Again
    });
    let host = support::host(clock, wait, support::no_stops());
    tod::serve::entry(support::line(), root, host)
}

fn shelled(ahead: &[&str], script: &str, command: &Command) -> Command {
    let mut shell = Command::new(ahead.first().copied().unwrap_or("sh"));
    if let Some((_, rest)) = ahead.split_first() {
        shell.args(rest).arg("sh");
    }
    shell
        .arg("-c")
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
        blocks * BLOCK >= INDEX,
        "a limit of {blocks} blocks stands under an index file"
    );
    let script = format!("trap '' XFSZ; ulimit -f {blocks}");
    let proof = Command::new("sh")
        .arg("-c")
        .arg(&script)
        .stdin(Stdio::null())
        .output();
    assert!(
        proof.as_ref().is_ok_and(|ran| ran.status.success()),
        "sh sets no file size limit by `{script}`: {proof:?}"
    );
    script
}

fn first_under(case: &Case, script: &str) -> Output {
    let command = support::rerun("child", "first host", case.root(), &LINE);
    let ran = shelled(&[], script, &command).output();
    ran.expect("the shell starts")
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

fn reads_of(ran: &Output) -> String {
    let out = String::from_utf8_lossy(&ran.stdout);
    let mut found = out
        .lines()
        .filter_map(|line| line.find(READS).map(|at| line[at..].to_owned()));
    let line = found.next();
    let line = line.unwrap_or_else(|| panic!("no line of the reads: {ran:?}"));
    assert!(found.next().is_none(), "one line of the reads: {ran:?}");
    line
}

fn failed(line: &str) -> Vec<&str> {
    let fields = line.trim_start_matches(READS).split(' ');
    let reads = fields.filter_map(|field| field.split_once('='));
    let adapters = reads.filter(|(name, _)| ["records", "blobs", "spool"].contains(name));
    adapters
        .filter(|(_, read)| *read != "-")
        .map(|(name, _)| name)
        .collect()
}

fn ended_first(case: &Case, ran: &Output, adapter: &str) {
    let line = reads_of(ran);
    eprintln!("{line}");
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    let (status, reason) = support::status(&case.layout());
    assert_eq!(
        (status.as_str(), reason.as_str()),
        ("unhealthy", Some("stores")),
        "{ran:?}"
    );
    assert_eq!(failed(&line), [adapter], "{line}");
}

fn settled_after(case: &Case, arrivals: &[Arrival]) {
    let clock = StoreClock::at(START);
    assert_eq!(followed(case.root(), &clock), 0, "the host that follows");
    assert_eq!(support::status(&case.layout()).0, "healthy");
    support::delivered_arrivals(&case.layout(), &clock, arrivals);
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
    ended_first(&case, &ran, "records");
    settled_after(&case, &arrivals);
    case.finish();
}

#[test]
fn a_blob_store_write_past_a_file_size_limit_ends_the_host_and_the_next_host_settles_the_rest() {
    let case = Case::new("serve-limit-blobs");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    set_up(case.root(), &clock);
    let floor = longest(&layout) + MARGIN;
    let length = usize::try_from(floor).expect("a length");
    assert!(
        length <= MAX_BODY_LEN,
        "the floor {floor} passes a payload's bound"
    );
    let arrivals = [
        sized("long", &vec![b'x'; length]),
        support::arrival("small"),
    ];
    append(&producer(&layout), &arrivals);
    let script = limited(floor);
    let ran = first_under(&case, &script);
    eprintln!("@sizes floor={floor} `{script}` {}", sizes(&layout));
    ended_first(&case, &ran, "blobs");
    settled_after(&case, &arrivals);
    case.finish();
}

#[test]
fn a_spool_write_past_a_file_size_limit_ends_the_host_and_the_next_host_binds_each_delivery_once() {
    let case = Case::new("serve-limit-spool");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    set_up(case.root(), &clock);
    let floor = longest(&layout) + MARGIN;
    let payload = vec![b'x'; usize::try_from(floor).expect("a length")];
    let arrivals = ["a", "b", "c"].map(|id| sized(id, &payload));
    let kept = producer(&layout);
    append(&kept, &arrivals);
    let log = layout
        .data()
        .join(SPOOL)
        .join(format!("{}-wal", tod_intake_spool::FILE_NAME));
    let log = fs::metadata(log).expect("the spool's log stands").len();
    let script = limited(log);
    let ran = first_under(&case, &script);
    drop(kept);
    eprintln!(
        "@sizes floor={floor} log={log} `{script}` {}",
        sizes(&layout)
    );
    ended_first(&case, &ran, "spool");
    let records = support::open_records(&layout, &clock);
    assert_eq!(
        support::events(&records).len(),
        3,
        "the chunk's commit stands"
    );
    drop(records);
    let spool = producer(&layout);
    let (acked, last) = (
        spool.acked(&support::source()),
        spool.last(&support::source()),
    );
    let (acked, last) = (acked.expect("acked"), last.expect("last"));
    assert!(
        acked < last,
        "the acknowledgement does not stand: {acked:?} {last:?}"
    );
    drop(spool);
    settled_after(&case, &arrivals);
    case.finish();
}

const RECORDS_ON_DISK: &str =
    "a_record_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest";
const BLOBS_ON_DISK: &str =
    "a_blob_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest";

fn on_a_full_disk(name: &str, test: &str, role: &str, adapter: &str) {
    let case = Case::new(name);
    let disk = case.root().join(DISK);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&disk)
        .expect("the mount's directory");
    let mount = ["mount", "-t", "tmpfs", "-o", DISK_SIZE, "tmpfs"];
    let unshare = ["unshare", "--user", "--map-root-user", "--mount"];
    let mounted = Command::new(unshare[0])
        .args(&unshare[1..])
        .args(mount)
        .arg(&disk)
        .stdin(Stdio::null())
        .output();
    if !mounted.as_ref().is_ok_and(|ran| ran.status.success()) {
        eprintln!("the mount alone: {mounted:?}");
        let arm = format!("{test}: no private memory file system mounts for this user");
        support::waived("full-disk", &arm);
        case.finish();
        return;
    }
    let command = support::rerun("child", role, case.root(), &LINE);
    let script = format!("{} {DISK}", mount.join(" "));
    let ran = shelled(&unshare, &script, &command).output();
    let ran = ran.expect("the child starts");
    let line = reads_of(&ran);
    eprintln!("{line}");
    assert!(ran.status.success(), "{ran:?}");
    assert_eq!(failed(&line), [adapter], "{line}");
    let ended = "status=1 health=unhealthy reason=\"stores\"";
    assert!(line.ends_with(ended), "{line}");
    let out = String::from_utf8_lossy(&ran.stdout);
    let settled = out.lines().any(|line| line.ends_with("@settled"));
    assert!(settled, "{ran:?}");
    case.finish();
}

#[test]
fn a_record_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest() {
    let name = "serve-disk-records";
    on_a_full_disk(name, RECORDS_ON_DISK, "full disk records", "records");
}

#[test]
fn a_blob_store_write_on_a_full_file_system_ends_the_host_and_the_next_host_settles_the_rest() {
    on_a_full_disk(
        "serve-disk-blobs",
        BLOBS_ON_DISK,
        "full disk blobs",
        "blobs",
    );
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
        command.output().expect("the test binary runs")
    };
    let arm = format!("{RECORDS_ON_DISK}: no private memory file system mounts for this user");
    let refused = rerun(None);
    let err = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{refused:?}");
    let named = format!("TOD_SERVE_WAIVED_ARMS does not list the key full-disk: {arm}");
    assert!(err.contains(&named), "{err}");
    let waived = rerun(Some("full-disk"));
    let err = String::from_utf8_lossy(&waived.stderr);
    assert!(waived.status.success(), "{waived:?}");
    let passed = format!("passed over: {arm}");
    assert!(err.lines().any(|line| line == passed), "{err}");
    case.finish();
}
