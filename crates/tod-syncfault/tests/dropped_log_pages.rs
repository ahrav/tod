//! The harness models clean WAL page eviction during store startup by restoring WAL bytes from the synced
//! image. Two cases model a device that holds WAL frames from a refused transaction: a record store commit
//! and a blob store batch.

use std::fs;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

struct Case {
    dir: PathBuf,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// `EVICTED` pairs each recorded log path with the number of byte offsets where the live and device copies
    /// differ.
    static EVICTED: std::cell::RefCell<Vec<(String, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// `SAID` stores lines from `said` that contain `\tERR`.
    static SAID: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

const COMPARED: &str = "compare the log with the engine's index";

fn evicted(part: &str) -> usize {
    EVICTED.with_borrow(|logs| {
        let named = logs.iter().filter(|(name, _)| name.contains(part));
        named.map(|(_, changed)| changed).sum()
    })
}

fn refused_at_the_comparison(part: &str) {
    assert!(
        evicted(part) > 0,
        "the eviction changes a byte of a log whose path holds {part}"
    );
    let said = SAID.with_borrow(Clone::clone);
    assert!(
        said.iter().any(|line| line.contains(COMPARED)),
        "a call of the later start answers the comparison's refusal: {said:?}"
    );
}

fn library() -> PathBuf {
    let profile = Path::new(EXE).parent().expect("the binary's directory");
    let name = "libtod_syncfault.so";
    let mut found = vec![profile.join(name), profile.join("deps").join(name)];
    let units = fs::read_dir(profile.join("build/tod-syncfault"));
    let units = units.into_iter().flatten().flatten();
    found.extend(units.map(|unit| unit.path().join("out").join(name)));
    let modified = |path: &PathBuf| fs::metadata(path).and_then(|data| data.modified()).ok();
    let dated = found
        .into_iter()
        .filter_map(|path| Some((modified(&path)?, path)));
    let (_, newest) = dated
        .max()
        .expect("the harness's library in the target directory");
    newest
}

fn output(command: &mut Command) -> String {
    let output = command.output().expect("start the harness");
    assert!(
        output.status.success(),
        "{command:?} ended with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn logs(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            logs(&path, found);
        } else if path.to_string_lossy().ends_with("-wal") {
            found.push(path);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Window {
    Step,
    Copy,
    Reads,
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-dropped-log-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        output(Command::new(EXE).arg("scratch").arg(&dir));
        Self { dir }
    }

    fn under_the_library(&self) -> Command {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("PASS_") {
                command.env_remove(name);
            }
        }
        command
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0");
        command
    }

    fn puts(&self, store: &str, count: &str) -> Command {
        let mut command = self.under_the_library();
        command
            .args(["pass", "puts", store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .arg(count);
        command
    }

    fn restore_the_logs_from_the_synced_image(&self) {
        let image = self.dir.join("image");
        let mut command = Command::new(EXE);
        output(command.args(["image", "synced"]).arg(&self.dir).arg(&image));
        let world = self.dir.join("world");
        let mut found = Vec::new();
        logs(&world, &mut found);
        assert!(!found.is_empty(), "the world holds a log");
        for live in found {
            let held = live.strip_prefix(&world).expect("a path under the world");
            let mut device = fs::read(image.join(held)).unwrap_or_default();
            let length = fs::metadata(&live).expect("read the log's length").len();
            device.resize(usize::try_from(length).expect("a log's length"), 0);
            let cached = fs::read(&live).expect("read the live log");
            let changed = cached.iter().zip(&device).filter(|(a, b)| a != b).count();
            println!(
                "EVICT\t{}\tchanged={changed}\tlength={length}",
                held.display()
            );
            EVICTED.with_borrow_mut(|logs| logs.push((held.display().to_string(), changed)));
            let file = fs::OpenOptions::new().write(true).open(&live);
            let file = file.expect("open the live log");
            file.write_all_at(&device, 0).expect("write the log");
        }
    }

    fn check(&self, store: &str) -> String {
        let said = fs::read_to_string(self.dir.join("log")).unwrap_or_default();
        for line in said.lines().filter(|line| line.contains("\tERR")) {
            println!("WITNESS\t{line}");
            SAID.with_borrow_mut(|lines| lines.push(line.to_owned()));
        }
        let mut command = Command::new(EXE);
        command
            .args(["pass", "check", store])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"));
        let output = command.output().expect("start the check");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        text.lines().next().unwrap_or_default().to_owned()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn wait_for(path: &Path, what: &str) {
    let began = Instant::now();
    while !path.exists() {
        assert!(began.elapsed() < Duration::from_secs(60), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ended_within_120_seconds(child: &mut Child, what: &str) -> std::process::ExitStatus {
    let began = Instant::now();
    loop {
        if let Some(ended) = child.try_wait().expect("read the child's state") {
            return ended;
        }
        if began.elapsed() >= Duration::from_secs(120) {
            child.kill().expect("end the child");
            child.wait().expect("wait for the child");
            panic!("{what}");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The function returns `true` with `child` paused before its `nth` one-byte read of a log whose name ends
/// with `log`, and `false` when `child` ends first. The caller arms `any byte` before it starts `child`.
fn stand_ahead_of_a_one_byte_read(shadow: &Path, log: &str, nth: usize, child: &mut Child) -> bool {
    let (arm, reached) = (shadow.join("hold.arm"), shadow.join("hold.reached"));
    let began = Instant::now();
    let mut seen = 0;
    loop {
        let name = fs::read_to_string(&reached).unwrap_or_default();
        if name.is_empty() {
            if child.try_wait().expect("the process's state").is_some() {
                return false;
            }
            assert!(
                began.elapsed() < Duration::from_secs(120),
                "the process reaches a one-byte read of a log or ends"
            );
            std::thread::sleep(Duration::from_millis(2));
            continue;
        }
        seen += usize::from(name.ends_with(log));
        if seen == nth {
            return true;
        }
        fs::remove_file(&reached).expect("clear the gate's mark");
        fs::write(&arm, "any byte").expect("arm the gate");
        fs::write(shadow.join("hold.release"), "").expect("release the process");
    }
}

fn behind_a_later_start(store: &str, fail: &str, window: Window, evict: bool) -> String {
    let case = Case::new();
    let (suffix, nth) = if store == "records" {
        ("store.db-wal", 2)
    } else {
        (".db-wal", 1)
    };
    let started = case.puts(store, "30").status().expect("start the set-up");
    assert!(started.success(), "the set-up start puts 30 times");
    let faulted = case
        .puts(store, "40")
        .env("SYNCFAULT_FAIL", fail)
        .env("SYNCFAULT_FAIL_FILE", suffix)
        .status()
        .expect("start the faulted process");
    assert!(!faulted.success(), "a put of the faulted process fails");
    let mut found = Vec::new();
    logs(&case.dir.join("world"), &mut found);
    let framed = |log: &PathBuf| fs::metadata(log).is_ok_and(|log| log.len() > 32);
    assert!(
        found.iter().any(framed),
        "a log holds a frame behind its header"
    );
    let shadow = case.dir.join("shadow");
    let peek = case.dir.join("peek");
    let mut later = case.puts(store, "20");
    later.env("PASS_ON", "3");
    match window {
        Window::Step => fs::write(shadow.join("hold.arm"), "any byte").expect("arm the gate"),
        Window::Copy => fs::write(shadow.join("hold.arm"), "any copy").expect("arm the gate"),
        Window::Reads => drop(later.env("PASS_PEEK", &peek)),
    }
    let mut child = later.spawn().expect("start the later process");
    match window {
        Window::Step => assert!(
            stand_ahead_of_a_one_byte_read(&shadow, suffix, nth, &mut child),
            "the later start reaches its stop"
        ),
        Window::Copy => wait_for(
            &shadow.join("hold.reached"),
            "the later start reaches its stop",
        ),
        Window::Reads => wait_for(
            &case.dir.join("peek.reached"),
            "the later start reaches its stop",
        ),
    }
    if evict {
        case.restore_the_logs_from_the_synced_image();
    }
    let release = match window {
        Window::Step | Window::Copy => shadow.join("hold.release"),
        Window::Reads => peek,
    };
    fs::write(release, "").expect("release the later start");
    child.wait().expect("wait for the later process");
    case.check(store)
}

fn reads_every_put(sum: &str) {
    assert!(
        sum.starts_with("SUM\t") && sum.ends_with("\tabsent=0"),
        "the live files, with no power loss: {sum}"
    );
}

#[test]
fn record_store_reads_every_commit_behind_a_stop_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("records", "16", Window::Step, false));
}

#[test]
fn record_store_reads_every_commit_where_the_logs_pages_leave_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("records", "16", Window::Step, true));
    refused_at_the_comparison("store.db-wal");
}

#[test]
fn record_store_reads_every_commit_where_the_logs_pages_leave_behind_the_second_write_of_its_first_use_step()
 {
    reads_every_put(&behind_a_later_start("records", "16", Window::Copy, true));
}

#[test]
fn blob_store_reads_every_payload_where_the_logs_pages_leave_behind_the_second_write_of_its_first_use_step()
 {
    reads_every_put(&behind_a_later_start("blobs", "12", Window::Copy, true));
}

#[test]
fn blob_store_reads_every_payload_behind_a_stop_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("blobs", "12", Window::Step, false));
}

#[test]
fn blob_store_reads_every_payload_where_the_logs_pages_leave_inside_its_first_use_step() {
    reads_every_put(&behind_a_later_start("blobs", "12", Window::Step, true));
    refused_at_the_comparison(".db-wal");
}

#[test]
fn blob_store_reads_every_payload_behind_a_handle_that_reads_ahead_of_its_first_put() {
    reads_every_put(&behind_a_later_start("blobs", "12", Window::Reads, false));
}

#[test]
#[ignore = "void on main at 99558568: the handle's first read runs the first-use step, which empties the log, and the eviction at this gate changes no byte"]
fn blob_store_reads_every_payload_where_the_logs_pages_leave_between_a_read_and_the_first_put() {
    reads_every_put(&behind_a_later_start("blobs", "12", Window::Reads, true));
}

impl Case {
    fn spill(&self) -> Command {
        let mut command = self.under_the_library();
        command
            .args(["pass", "spill"])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("log"))
            .args(["5", "3"]);
        command
    }

    fn log(&self) -> PathBuf {
        self.dir.join("world/records/store.db-wal")
    }

    fn judged(&self) -> String {
        let index = self.dir.join("world/records/store.db-shm");
        let mut command = Command::new(EXE);
        let text = output(command.arg("frames").arg(self.log()).arg(index));
        text.lines().last().unwrap_or_default().to_owned()
    }
}

/// `stand_behind_recovery` returns just before a store-file read that follows a WAL read: the first such
/// read where `recoveries` is 1, and the one behind the next run of WAL reads where it is 2.
fn stand_behind_recovery(shadow: &Path, main: &str, recoveries: usize) {
    let (arm, reached) = (shadow.join("hold.arm"), shadow.join("hold.reached"));
    let (mut log_read, mut left) = (false, recoveries);
    loop {
        wait_for(&reached, "the later start reaches a read of a store file");
        let name = fs::read_to_string(&reached).expect("read the gate's mark");
        if log_read && name.ends_with(main) {
            left -= 1;
            if left == 0 {
                return;
            }
            log_read = false;
        } else {
            log_read |= name.ends_with("-wal");
        }
        fs::remove_file(&reached).expect("clear the gate's mark");
        fs::write(&arm, "any read").expect("arm the gate");
        fs::write(shadow.join("hold.release"), "").expect("release the later start");
    }
}

fn behind_a_turned_back_transaction(evict: bool) -> String {
    let case = Case::new();
    let started = case
        .puts("records", "30")
        .status()
        .expect("start the set-up");
    assert!(started.success(), "the set-up start puts 30 times");
    let gate = case.dir.join("written-back");
    let mut faulted = case.spill();
    faulted
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", "1")
        .env("SYNCFAULT_FAIL_FILE", "store.db-wal")
        .env("PASS_WAIT", &gate);
    let mut faulted = faulted.spawn().expect("start the faulted process");
    wait_for(
        &case.dir.join("written-back.reached"),
        "the refused transaction ends",
    );
    let device = fs::read(case.log()).expect("read the log behind the refused transaction");
    fs::write(&gate, "").expect("release the faulted process");
    let ended = faulted.wait().expect("wait for the faulted process");
    assert!(!ended.success(), "a put of the faulted process fails");
    let shadow = case.dir.join("shadow");
    fs::write(shadow.join("hold.arm"), "any read").expect("arm the gate");
    let mut later = case.puts("records", "20");
    let mut later = later
        .env("PASS_ON", "3")
        .spawn()
        .expect("start the later process");
    stand_behind_recovery(&shadow, "store.db", 1);
    let judged = case.judged();
    assert_eq!(
        judged, "JUDGE\tchain=holds\tsum=same\tsalts=same",
        "the page cache holds the frames the engine admitted"
    );
    if evict {
        let live = fs::OpenOptions::new().write(true).open(case.log());
        let live = live.expect("open the live log");
        let cached = fs::read(case.log()).expect("read the live log");
        let changed = cached.iter().zip(&device).filter(|(a, b)| a != b).count();
        EVICTED.with_borrow_mut(|logs| logs.push(("records/store.db-wal".to_owned(), changed)));
        live.write_all_at(&device, 0).expect("write the log");
        assert_eq!(
            case.judged(),
            "JUDGE\tchain=holds\tsum=differs\tsalts=same",
            "the device's frames chain up to the admitted count and are other frames"
        );
    }
    fs::write(shadow.join("hold.release"), "").expect("release the later start");
    later.wait().expect("wait for the later process");
    case.check("records")
}

#[test]
fn record_store_reads_every_commit_behind_a_refused_transaction_that_spilled() {
    reads_every_put(&behind_a_turned_back_transaction(false));
}

#[test]
fn record_store_reads_every_commit_where_the_device_holds_a_refused_transactions_frames() {
    reads_every_put(&behind_a_turned_back_transaction(true));
    refused_at_the_comparison("store.db-wal");
}

fn blob_log(world: &Path) -> PathBuf {
    let mut found = Vec::new();
    logs(&world.join("blobs"), &mut found);
    assert_eq!(found.len(), 1, "the blob store holds one compartment's log");
    found.remove(0)
}

/// `ends` returns the log's frame count, the count of frames whose checksum chain holds and the number of the
/// last frame with a commit mark.
fn ends(log: &Path) -> (u64, u64, u64) {
    let mut command = Command::new(EXE);
    let text = output(command.arg("frames").arg(log));
    let line = text.lines().find(|line| line.starts_with("END\t"));
    let line = line.expect("the END line of a log");
    let count = |name: &str| {
        let field = line.split('\t').find_map(|field| field.strip_prefix(name));
        field
            .and_then(|text| text.parse::<u64>().ok())
            .expect("a count of the END line")
    };
    (count("frames="), count("chain="), count("commit="))
}

/// The faulted process syncs the log behind its batch, which stands for the kernel's write-out. The later
/// start stops behind the engine's recovery of the log, ahead of its first-use step.
fn behind_a_turned_back_batch(refused: bool, evict: bool) -> String {
    let case = Case::new();
    let started = case.puts("blobs", "30").status().expect("start the set-up");
    assert!(started.success(), "the set-up start puts 30 times");
    let gate = case.dir.join("written-out");
    let mut faulted = case.under_the_library();
    faulted
        .args(["pass", "batch"])
        .arg(case.dir.join("world"))
        .arg(case.dir.join("log"))
        .args(["5", "3"])
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", "1")
        .env("SYNCFAULT_FAIL_FILE", ".db-wal")
        .env("PASS_WRITTEN_OUT", "1")
        .env("PASS_WAIT", &gate);
    if !refused {
        faulted.env("PASS_NO_SPILL", "1");
    }
    let mut faulted = faulted.spawn().expect("start the faulted process");
    let reached = case.dir.join("written-out.reached");
    let began = Instant::now();
    while !reached.exists() {
        let ended = faulted.try_wait().expect("read the faulted process");
        assert!(
            ended.is_none(),
            "the faulted process ended ahead of its gate"
        );
        assert!(began.elapsed() < Duration::from_secs(600), "the batch ends");
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::write(&gate, "").expect("release the faulted process");
    let ended = faulted.wait().expect("wait for the faulted process");
    assert!(!ended.success(), "a put of the faulted process fails");
    let device = case.dir.join("device");
    let mut command = Command::new(EXE);
    output(
        command
            .args(["image", "synced"])
            .arg(&case.dir)
            .arg(&device),
    );
    let (_, cached_chain, cached_commit) = ends(&blob_log(&case.dir.join("world")));
    let (_, device_chain, device_commit) = ends(&blob_log(&device));
    assert_eq!(
        cached_chain, cached_commit,
        "the page cache holds the failed commit's frames"
    );
    assert!(
        device_commit < cached_commit,
        "the device lacks the failed commit: {device_commit} and {cached_commit}"
    );
    assert_eq!(
        device_chain >= cached_commit,
        refused,
        "the device's chain holds up to the failed commit's last frame behind a refused batch alone"
    );
    let shadow = case.dir.join("shadow");
    fs::write(shadow.join("hold.arm"), "any read").expect("arm the gate");
    let mut later = case.puts("blobs", "20");
    let mut later = later
        .env("PASS_ON", "3")
        .spawn()
        .expect("start the later process");
    stand_behind_recovery(&shadow, ".db", 1);
    if evict {
        case.restore_the_logs_from_the_synced_image();
    }
    fs::write(shadow.join("hold.release"), "").expect("release the later start");
    later.wait().expect("wait for the later process");
    case.check("blobs")
}

#[test]
fn blob_store_reads_every_payload_behind_a_failed_put_and_no_batch() {
    reads_every_put(&behind_a_turned_back_batch(false, false));
}

#[test]
fn blob_store_reads_every_payload_behind_a_refused_batch_that_spilled() {
    reads_every_put(&behind_a_turned_back_batch(true, false));
}

#[test]
fn blob_store_reads_every_payload_where_the_device_holds_a_refused_batchs_frames() {
    reads_every_put(&behind_a_turned_back_batch(true, true));
    refused_at_the_comparison(".db-wal");
}

/// A holder puts once and stands. A second process puts a batch through a handle of its own and ends inside
/// the batch, behind 744 frames that the batch spilled. The holder's next put syncs the log's header, which
/// writes those frames out, and its commit meets the failed sync.
fn behind_a_batch_that_a_kill_ended(evict: bool) -> String {
    let case = Case::new();
    let started = case.puts("blobs", "30").status().expect("start the set-up");
    assert!(started.success(), "the set-up start puts 30 times");
    let (step, gate) = (case.dir.join("step"), case.dir.join("holder"));
    fs::write(&step, "ahead").expect("write the holder's step");
    let mut holder = case.puts("blobs", "4");
    let mut holder = holder
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", "2")
        .env("SYNCFAULT_FAIL_FILE", ".db-wal")
        .env("PASS_WAIT", &gate)
        .spawn()
        .expect("start the holder");
    wait_for(&case.dir.join("holder.reached"), "the holder puts once");
    let mut batch = case.under_the_library();
    let ended = batch
        .args(["pass", "batch"])
        .arg(case.dir.join("world"))
        .arg(case.dir.join("log"))
        .args(["0", "0"])
        .env("PASS_COMMIT", "1")
        .env("SYNCFAULT_STEP", case.dir.join("step-of-the-batch"))
        .env("SYNCFAULT_EVENTS", "1")
        .env("SYNCFAULT_CUT_EVENT", "1500")
        .status()
        .expect("start the batch's process");
    assert!(ended.success(), "the batch's process ends at its cut");
    let live = blob_log(&case.dir.join("world"));
    let (spilled, spilled_chain, no_commit) = ends(&live);
    assert!(
        spilled > 6 && spilled_chain == spilled && no_commit == 0,
        "the log holds the batch's frames and no commit: {spilled}, {spilled_chain}, {no_commit}"
    );
    fs::write(&step, "behind").expect("write the holder's step");
    fs::write(&gate, "").expect("release the holder");
    let ended = holder.wait().expect("wait for the holder");
    assert!(!ended.success(), "the holder's put fails");
    let device = case.dir.join("device");
    let mut command = Command::new(EXE);
    output(
        command
            .args(["image", "synced"])
            .arg(&case.dir)
            .arg(&device),
    );
    let (_, cached_chain, cached_commit) = ends(&live);
    let (_, device_chain, device_commit) = ends(&blob_log(&device));
    assert_eq!(
        cached_chain, cached_commit,
        "the page cache holds the failed commit's frames"
    );
    assert!(
        device_commit < cached_commit && device_chain >= cached_commit,
        "the device holds the batch's frames under the failed commit: {device_chain}, {device_commit}"
    );
    let shadow = case.dir.join("shadow");
    fs::write(shadow.join("hold.arm"), "any read").expect("arm the gate");
    let mut later = case.puts("blobs", "20");
    let mut later = later
        .env("PASS_ON", "3")
        .spawn()
        .expect("start the later process");
    stand_behind_recovery(&shadow, ".db", 1);
    if evict {
        case.restore_the_logs_from_the_synced_image();
    }
    fs::write(shadow.join("hold.release"), "").expect("release the later start");
    later.wait().expect("wait for the later process");
    case.check("blobs")
}

#[test]
fn blob_store_reads_every_payload_behind_a_batch_that_a_kill_ended_beside_a_holder() {
    reads_every_put(&behind_a_batch_that_a_kill_ended(false));
}

#[test]
fn blob_store_reads_every_payload_where_the_device_holds_the_frames_of_a_batch_that_a_kill_ended() {
    reads_every_put(&behind_a_batch_that_a_kill_ended(true));
    refused_at_the_comparison(".db-wal");
}

fn spool_log(world: &Path) -> PathBuf {
    world.join("spool/spool.db-wal")
}

/// The holder waits after its first append. A second process opens the same log, exits during an append
/// and leaves uncommitted frames after the log's last commit.
/// The log sync models kernel write-out. The holder's next append overwrites the first of those frames,
/// and the sync of its commit fails.
/// With `exit` set to `crash` the holder's process ends inside that sync. When `second` is
/// true, a second producer appends once before the 1,048,576-byte append and keeps the spool open after the
/// holder exits; the test then kills the second producer.
fn a_holder_fails_behind_a_producer_that_a_kill_ended(
    case: &Case,
    exit: &str,
    second: bool,
) -> bool {
    let started = case.puts("spool", "30").status().expect("start the set-up");
    assert!(started.success(), "the set-up start appends 30 times");
    let (step, gate) = (case.dir.join("step"), case.dir.join("holder"));
    fs::write(&step, "ahead").expect("write the holder's step");
    let mut holder = case.puts("spool", "4");
    let mut holder = holder
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", "1")
        .env("SYNCFAULT_FAIL_FILE", ".db-wal")
        .env("SYNCFAULT_EXIT", exit)
        .env("PASS_WAIT", &gate)
        .spawn()
        .expect("start the holder");
    wait_for(&case.dir.join("holder.reached"), "the holder appends once");
    let mut kept = None;
    if second {
        let mut producer = case.puts("spool", "2");
        let producer = producer
            .env("SYNCFAULT_STEP", case.dir.join("step-of-the-second"))
            .env("PASS_WAIT", case.dir.join("second"))
            .spawn()
            .expect("start the second producer");
        wait_for(
            &case.dir.join("second.reached"),
            "the second producer appends once",
        );
        kept = Some(producer);
    }
    let mut producer = case.puts("spool", "1");
    let ended = producer
        .env("PASS_BODY", "1048576")
        .env("SYNCFAULT_STEP", case.dir.join("step-of-the-producer"))
        .env("SYNCFAULT_EVENTS", "1")
        .env("SYNCFAULT_CUT_EVENT", "300")
        .status()
        .expect("start the producer");
    assert!(ended.success(), "the producer ends at its cut");
    let (left, left_chain, last_commit) = ends(&spool_log(&case.dir.join("world")));
    assert!(
        left > last_commit + 5 && left_chain == left && last_commit > 0,
        "the log holds the producer's frames behind its last commit: {left}, {left_chain}, {last_commit}"
    );
    let mut written_out = case.under_the_library();
    let ended = written_out
        .args(["pass", "written-out"])
        .arg(case.dir.join("world"))
        .env("SYNCFAULT_STEP", case.dir.join("step-of-the-write-out"))
        .status()
        .expect("start the write-out");
    assert!(ended.success(), "the log's sync passes");
    fs::write(&step, "behind").expect("write the holder's step");
    fs::write(&gate, "").expect("release the holder");
    let ended = holder.wait().expect("wait for the holder");
    if let Some(mut producer) = kept {
        producer.kill().expect("end the second producer");
        producer.wait().expect("wait for the second producer");
    }
    ended.success()
}

fn behind_a_producer_that_a_kill_ended(exit: &str, second: bool, evict: bool) -> String {
    let case = Case::new();
    a_holder_fails_behind_a_producer_that_a_kill_ended(&case, exit, second);
    let live = spool_log(&case.dir.join("world"));
    let device = case.dir.join("device");
    let mut command = Command::new(EXE);
    output(
        command
            .args(["image", "synced"])
            .arg(&case.dir)
            .arg(&device),
    );
    let (_, cached_chain, cached_commit) = ends(&live);
    let (_, device_chain, device_commit) = ends(&spool_log(&device));
    assert_eq!(
        cached_chain, cached_commit,
        "the page cache holds the failed commit's frames"
    );
    assert!(
        device_commit < cached_commit && device_chain >= cached_commit,
        "the device holds the producer's frames under the failed commit: {device_chain}, {device_commit}"
    );
    let shadow = case.dir.join("shadow");
    fs::write(shadow.join("hold.arm"), "any read").expect("arm the gate");
    let mut later = case.puts("spool", "20");
    let mut later = later
        .env("PASS_ON", "3")
        .spawn()
        .expect("start the later process");
    stand_behind_recovery(&shadow, "spool.db", 2);
    if evict {
        case.restore_the_logs_from_the_synced_image();
    }
    fs::write(shadow.join("hold.release"), "").expect("release the later start");
    later.wait().expect("wait for the later process");
    case.check("spool")
}

#[test]
fn spool_reads_every_delivery_behind_a_holder_that_closes_on_its_failed_append() {
    let case = Case::new();
    let passed = a_holder_fails_behind_a_producer_that_a_kill_ended(&case, "", false);
    assert!(!passed, "the holder's append fails");
    let live = spool_log(&case.dir.join("world"));
    assert!(!live.exists(), "the holder's close removes the log");
    let later = case
        .puts("spool", "20")
        .status()
        .expect("start the later process");
    assert!(later.success(), "the later start appends 20 times");
    reads_every_put(&case.check("spool"));
}

#[test]
fn spool_reads_every_delivery_behind_a_producer_that_a_kill_ended_beside_a_holder() {
    reads_every_put(&behind_a_producer_that_a_kill_ended("crash", false, false));
}

#[test]
fn spool_reads_every_delivery_where_the_device_holds_the_frames_of_an_append_that_a_kill_ended() {
    reads_every_put(&behind_a_producer_that_a_kill_ended("crash", false, true));
}

#[test]
fn spool_reads_every_delivery_behind_a_second_producer_that_kept_the_log_past_a_failed_append() {
    reads_every_put(&behind_a_producer_that_a_kill_ended("", true, false));
}

#[test]
fn spool_reads_every_delivery_where_a_signal_ends_the_producer_that_kept_the_log_past_a_failed_append()
 {
    reads_every_put(&behind_a_producer_that_a_kill_ended("", true, true));
}

/// `large` is the count of large notes in the second process's commit, `cut` names where the library ends
/// that process, and `whole` indicates whether the last log frame carries a commit mark after the cut.
#[derive(Clone, Copy)]
struct Dead {
    large: &'static str,
    cut: Cut,
    whole: bool,
}

#[derive(Clone, Copy)]
enum Cut {
    /// The library ends the process before the numbered event.
    Event(&'static str),
    /// The library ends the process after as many log frames as a commit of one record writes.
    OneRecord,
    /// The library ends the process after the commit's last frame and before its sync.
    EveryFrame,
}

const SPILLED: Dead = Dead {
    large: "4",
    cut: Cut::Event("700"),
    whole: false,
};

const FIRST_FRAME: Dead = Dead {
    large: "1",
    cut: Cut::OneRecord,
    whole: false,
};

const EVERY_FRAME: Dead = Dead {
    large: "1",
    cut: Cut::EveryFrame,
    whole: true,
};

const ONE_FRAME: Dead = Dead {
    large: "0",
    cut: Cut::EveryFrame,
    whole: true,
};

fn first_frame(log: &Path) -> Vec<u8> {
    let bytes = fs::read(log).unwrap_or_default();
    let page = bytes.get(8..12).map_or(0, |size| {
        u32::from_be_bytes([size[0], size[1], size[2], size[3]]) as usize
    });
    bytes.get(32..32 + 24 + page).unwrap_or_default().to_vec()
}

fn a_second_process_commits_beside_a_holder(
    case: &Case,
    large: &str,
    cut: Option<(&str, String)>,
) -> (Child, (u64, u64, u64)) {
    let started = case
        .puts("records", "30")
        .status()
        .expect("start the set-up");
    assert!(started.success(), "the set-up start puts 30 times");
    let (step, gate) = (case.dir.join("step"), case.dir.join("holder"));
    fs::write(&step, "ahead").expect("write the holder's step");
    let mut holder = case.puts("records", "4");
    let holder = holder
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", "2")
        .env("SYNCFAULT_FAIL_FILE", "store.db-wal")
        .env("PASS_WAIT", &gate)
        .spawn()
        .expect("start the holder");
    wait_for(&case.dir.join("holder.reached"), "the holder commits once");
    let mut second = case.under_the_library();
    second
        .args(["pass", "spill"])
        .arg(case.dir.join("world"))
        .arg(case.dir.join("log"))
        .args(["0", "0"])
        .env("PASS_COMMIT", "1")
        .env("PASS_LARGE", large)
        .env("SYNCFAULT_STEP", case.dir.join("step-of-the-transaction"))
        .env("SYNCFAULT_EVENTS", "1");
    if let Some((name, value)) = cut {
        second.env(name, value);
    }
    let ended = second.status().expect("start the second process");
    assert!(ended.success(), "the second process ends");
    (holder, ends(&case.log()))
}

fn release_the_holder(case: &Case, mut holder: Child) {
    fs::write(case.dir.join("step"), "behind").expect("write the holder's step");
    fs::write(case.dir.join("holder"), "").expect("release the holder");
    let ended = holder.wait().expect("wait for the holder");
    assert!(!ended.success(), "the holder's commit fails");
}

fn committed_frames(large: &str) -> u64 {
    let case = Case::new();
    let (holder, (frames, chain, commit)) =
        a_second_process_commits_beside_a_holder(&case, large, None);
    assert!(
        frames >= 1 && chain == frames && commit == frames,
        "the log holds the second process's commit: {frames}, {chain}, {commit}"
    );
    release_the_holder(&case, holder);
    frames
}

/// The holder remains open while the second process attempts the commit specified by `dead`.
fn behind_a_transaction_that_a_kill_ended(dead: Dead, evict: bool) -> String {
    let writes = |frames: u64| ("SYNCFAULT_CUT_LOG_WRITES", (2 * frames).to_string());
    let cut = match dead.cut {
        Cut::Event(number) => ("SYNCFAULT_CUT_EVENT", number.to_owned()),
        Cut::OneRecord => writes(committed_frames("0")),
        Cut::EveryFrame => writes(committed_frames(dead.large)),
    };
    let case = Case::new();
    let (holder, (left, left_chain, last_commit)) =
        a_second_process_commits_beside_a_holder(&case, dead.large, Some(cut));
    let marked = if dead.whole { left } else { 0 };
    assert!(
        left >= 1 && left_chain == left && last_commit == marked,
        "the log holds the transaction's frames: {left}, {left_chain}, {last_commit}"
    );
    release_the_holder(&case, holder);
    let device = case.dir.join("device");
    let mut command = Command::new(EXE);
    output(
        command
            .args(["image", "synced"])
            .arg(&case.dir)
            .arg(&device),
    );
    let (_, cached_chain, cached_commit) = ends(&case.log());
    let held = device.join("records/store.db-wal");
    let (_, device_chain, device_commit) = ends(&held);
    assert_eq!(
        cached_chain, cached_commit,
        "the page cache holds the failed commit's frames"
    );
    assert!(
        device_commit == marked && device_chain >= cached_commit,
        "the device holds the transaction's frames under the failed commit: {device_chain}, {device_commit}"
    );
    assert_ne!(
        first_frame(&held),
        first_frame(&case.log()),
        "the device's first frame is the second process's"
    );
    let shadow = case.dir.join("shadow");
    fs::write(shadow.join("hold.arm"), "any read").expect("arm the gate");
    let mut later = case.puts("records", "20");
    let mut later = later
        .env("PASS_ON", "3")
        .spawn()
        .expect("start the later process");
    stand_behind_recovery(&shadow, "store.db", 1);
    if evict {
        case.restore_the_logs_from_the_synced_image();
    }
    fs::write(shadow.join("hold.release"), "").expect("release the later start");
    later.wait().expect("wait for the later process");
    case.check("records")
}

#[test]
fn record_store_reads_every_commit_behind_a_transaction_that_a_kill_ended_beside_a_holder() {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(SPILLED, false));
}

#[test]
fn record_store_reads_every_commit_where_the_device_holds_the_frames_of_a_transaction_that_a_kill_ended()
 {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(SPILLED, true));
    refused_at_the_comparison("store.db-wal");
}

#[test]
fn record_store_reads_every_commit_behind_a_transaction_that_a_kill_ended_behind_its_first_frame() {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(FIRST_FRAME, false));
}

#[test]
fn record_store_reads_every_commit_where_the_device_holds_the_first_frame_of_a_transaction_that_a_kill_ended()
 {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(FIRST_FRAME, true));
    refused_at_the_comparison("store.db-wal");
}

#[test]
fn record_store_reads_every_commit_behind_a_transaction_that_a_kill_ended_ahead_of_its_sync() {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(EVERY_FRAME, false));
}

#[test]
fn record_store_reads_every_commit_where_the_device_holds_every_frame_of_a_transaction_that_a_kill_ended()
 {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(EVERY_FRAME, true));
    refused_at_the_comparison("store.db-wal");
}

#[test]
fn record_store_reads_every_commit_behind_a_one_frame_commit_that_a_kill_ended_ahead_of_its_sync() {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(ONE_FRAME, false));
}

#[test]
fn record_store_reads_every_commit_where_the_device_holds_a_one_frame_commit_that_a_kill_ended() {
    reads_every_put(&behind_a_transaction_that_a_kill_ended(ONE_FRAME, true));
}

/// The binary crate's `main.rs`, built as a target of this package.
const TOD: &str = env!("CARGO_BIN_EXE_tod-under-syncfault");

/// `tod pause` on a root made by the wiring, beside a holder of the root's record store. The library ends the
/// command behind the first frame of its commit to that store, ahead of the frame with the commit mark.
/// With `emptied` a start of 30 puts ends ahead of the holder, so the holder's own open empties a log.
/// `behind_a_pause_that_a_kill_ended` returns the check's line for the acknowledged puts and the first
/// line that `tod status` prints.
fn behind_a_pause_that_a_kill_ended(emptied: bool, evict: bool) -> (String, String) {
    let case = Case::new();
    let root = case.dir.join("world/root");
    let log = case.dir.join("log");
    let wal = root.join("records/store.db-wal");
    output(case.under_the_library().arg("root").arg(&root));
    let puts = |count: &str| {
        let mut command = case.under_the_library();
        command.args(["pass", "puts", "records"]);
        command.arg(&root).arg(&log).arg(count);
        command
    };
    if emptied {
        let started = puts("30").status().expect("start the set-up");
        assert!(started.success(), "the set-up start puts 30 times");
    }
    let (step, gate) = (case.dir.join("step"), case.dir.join("holder"));
    fs::write(&step, "ahead").expect("write the holder's step");
    let mut holder = puts("4")
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", "2")
        .env("SYNCFAULT_FAIL_FILE", "store.db-wal")
        .env("PASS_WAIT", &gate)
        .spawn()
        .expect("start the holder");
    wait_for(&case.dir.join("holder.reached"), "the holder commits once");
    let mut pause = Command::new(TOD);
    pause.arg("pause").arg(&root);
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("SYNCFAULT_") {
            pause.env_remove(name);
        }
    }
    let ended = pause
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_SHADOW", case.dir.join("shadow"))
        .env("SYNCFAULT_STEP", case.dir.join("step-of-the-command"))
        .env("SYNCFAULT_KERNEL", "skip")
        .env("SYNCFAULT_NAMES", "journal")
        .env("SYNCFAULT_DATA", "drop")
        .env("SYNCFAULT_FAIL", "0")
        .env("SYNCFAULT_CUT_LOG_WRITES", "2")
        .env("SYNCFAULT_CUT_LOG", "store.db-wal")
        .status()
        .expect("start the command");
    assert!(ended.success(), "the command ends at its cut");
    let (left, left_chain, last_commit) = ends(&wal);
    assert!(
        left == 1 && left_chain == 1 && last_commit == 0,
        "the log holds the command's first frame and no commit mark: {left}, {left_chain}, {last_commit}"
    );
    fs::write(&step, "behind").expect("write the holder's step");
    fs::write(&gate, "").expect("release the holder");
    let ended = holder.wait().expect("wait for the holder");
    assert!(!ended.success(), "the holder's commit fails");
    let device = case.dir.join("device");
    let mut command = Command::new(EXE);
    output(
        command
            .args(["image", "synced"])
            .arg(&case.dir)
            .arg(&device),
    );
    assert_ne!(
        first_frame(&device.join("root/records/store.db-wal")),
        first_frame(&wal),
        "the device's first frame is the command's"
    );
    let shadow = case.dir.join("shadow");
    fs::write(shadow.join("hold.arm"), "any read").expect("arm the gate");
    let mut later = puts("20");
    let mut later = later
        .env("PASS_ON", "3")
        .spawn()
        .expect("start the later process");
    stand_behind_recovery(&shadow, "store.db", 1);
    if evict {
        case.restore_the_logs_from_the_synced_image();
    }
    fs::write(shadow.join("hold.release"), "").expect("release the later start");
    later.wait().expect("wait for the later process");
    let mut check = Command::new(EXE);
    check
        .args(["pass", "check", "records"])
        .arg(&root)
        .arg(&log);
    let sum = check.output().expect("start the check");
    let sum = String::from_utf8_lossy(&sum.stdout).into_owned();
    let status = Command::new(TOD).arg("status").arg(&root).output();
    let status = status.expect("start tod status");
    let said = String::from_utf8_lossy(&status.stdout).into_owned();
    (
        sum.lines().next().unwrap_or_default().to_owned(),
        said.lines().next().unwrap_or_default().to_owned(),
    )
}

#[test]
#[ignore = "void on main at 40084621: tod pause beside the live holder ends with no sole lease on store.db or its log and writes no frame, so the command never reaches its cut"]
fn record_store_reads_every_commit_behind_a_pause_that_a_kill_ended_beside_a_holder() {
    let (sum, said) = behind_a_pause_that_a_kill_ended(true, false);
    reads_every_put(&sum);
    assert!(said.contains(" paused=no "), "tod status: {said}");
}

#[test]
#[ignore = "void on main at 40084621: tod pause beside the live holder ends with no sole lease on store.db or its log and writes no frame, so the device never holds a first frame of the command"]
fn record_store_reads_every_commit_where_the_device_holds_the_first_frame_of_a_pause_that_a_kill_ended()
 {
    let (sum, said) = behind_a_pause_that_a_kill_ended(true, true);
    reads_every_put(&sum);
    assert!(said.contains(" paused=no "), "tod status: {said}");
}

#[test]
#[ignore = "void on main at 40084621: tod pause beside the live holder ends with no sole lease on store.db or its log and writes no frame, so the command never reaches its cut"]
fn no_pause_stands_behind_a_pause_that_a_kill_ended_ahead_of_its_commit_mark() {
    let (sum, said) = behind_a_pause_that_a_kill_ended(false, false);
    reads_every_put(&sum);
    assert!(said.contains(" paused=no "), "tod status: {said}");
}

#[test]
#[ignore = "void on main at 40084621: tod pause beside the live holder ends with no sole lease on store.db or its log and writes no frame, so the device never holds a first frame of the command"]
fn no_pause_stands_where_the_device_holds_the_first_frame_of_a_pause_that_a_kill_ended() {
    let (sum, said) = behind_a_pause_that_a_kill_ended(false, true);
    reads_every_put(&sum);
    assert!(said.contains(" paused=no "), "tod status: {said}");
}

/// What the root holds behind the starts of `behind_a_service_whose_commit_failed`.
struct Root {
    /// The later start ended with the stores unopened.
    refused: bool,
    /// The later start opened the stores, or the start behind it did.
    opened: bool,
    /// `tod status` ended with status 0.
    answered: bool,
    said: String,
    /// The lines of the harness's dump that hold an error or a failed integrity check.
    damage: Vec<String>,
    events: usize,
    word: Option<i32>,
}

fn held(notes: &Path, word: &str) -> usize {
    let text = fs::read_to_string(notes).unwrap_or_default();
    text.lines().filter(|line| line.contains(word)).count()
}

#[derive(Clone, Copy, PartialEq)]
enum Opener {
    /// The service pauses after its connection recovers the record store.
    Service,
    Status,
    Unadvised,
    Refused,
    Alone,
    /// The service opens alone and pauses before its open's one-byte read of the record store's log,
    /// behind its connection's recovery and ahead of its validation.
    Checked,
    Blob,
    /// The holder fails to sync `spool.db-wal`. The service opens alone.
    Spool,
    /// The service opens alone. After at least three more loop waits, the holder accepts one more delivery
    /// and fails the sync of that commit.
    Fed,
    /// After the `Fed` sequence, the holder exits its loop and pauses during close before the checkpoint's first
    /// write to `store.db`. With `evict`, the test restores the logs from the synced image at that pause.
    Closed,
    /// After the `Fed` sequence, the holder exits its loop and closes. If `evict` is set and `wal` still exists
    /// after close, the test restores the logs from the synced image before starting the later service.
    Left,
}

/// The service is the holder: `tod-syncfault serve` runs `tod::serve::entry` over a root. A first start takes
/// in 12 deliveries and a kill ends it, so the holder's own open empties a log. The holder takes in 2 and
/// stands in a wait of its loop. The library ends `tod pause` behind the first frame of its commit. The
/// holder's next step commits its cursor, and the sync of that commit fails with its pages left clean.
/// With `killed` the holder's process ends inside the failed call; otherwise its loop returns and its
/// handles close. A later start stops behind its connection's recovery, and with `evict` the logs' pages
/// leave there.
fn behind_a_service_whose_commit_failed(killed: bool, evict: bool, opener: Opener) -> Root {
    let case = Case::new();
    let world = case.dir.join("world");
    let data = world.join("var/tod/data");
    let wal = data.join("records/store.db-wal");
    let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]);
    let made = made.expect("a key and its certificate");
    let (key, chain) = (case.dir.join("key.pem"), case.dir.join("chain.pem"));
    fs::write(&key, made.signing_key.serialize_pem()).expect("write the key");
    fs::write(&chain, made.cert.pem()).expect("write the certificate");
    let notes = |label: &str| case.dir.join(format!("notes-{label}"));
    let serve = |label: &str| {
        let mut command = case.under_the_library();
        command.arg("serve").arg(&world).arg(&key).arg(&chain);
        command
            .arg(case.dir.join(format!("stop-{label}")))
            .arg(notes(label))
            .arg("fixed")
            .env("SYNCFAULT_STEP", case.dir.join(format!("step-{label}")))
            .stdout(std::process::Stdio::null());
        command
    };
    let until = |what: &str, met: &dyn Fn() -> bool| {
        let began = Instant::now();
        while !met() {
            assert!(began.elapsed() < Duration::from_secs(120), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let feed = |ids: &[String]| {
        let mut command = case.under_the_library();
        command.arg("feed").arg(&world).args(ids);
        command.env("SYNCFAULT_STEP", case.dir.join("step-feed"));
        output(&mut command);
    };
    let ids = |prefix: &str, count: usize| -> Vec<String> {
        (1..=count).map(|at| format!("{prefix}{at}")).collect()
    };
    let stand = |label: &str| {
        fs::write(notes(label).with_extension("hold"), "").expect("hold the loop");
        wait_for(
            &notes(label).with_extension("held"),
            "the loop stands in a wait",
        );
    };
    let started = "Written(Unhealthy(Gate))";

    let mut first = serve("first").spawn().expect("start the first service");
    until("the first start opens", &|| {
        held(&notes("first"), started) == 1
    });
    let fill = if opener == Opener::Service { 12 } else { 3 };
    feed(&ids("a", fill));
    until("the first start runs its tasks", &|| {
        held(&notes("first"), "Ended(Finished)") == fill
    });
    stand("first");
    first.kill().expect("end the first start");
    first.wait().expect("wait for the first start");

    fs::write(case.dir.join("step-holder"), "ahead").expect("write the holder's step");
    let alone = matches!(
        opener,
        Opener::Alone
            | Opener::Checked
            | Opener::Blob
            | Opener::Spool
            | Opener::Fed
            | Opener::Closed
            | Opener::Left
    );
    let fed = matches!(opener, Opener::Fed | Opener::Closed | Opener::Left);
    let plain = matches!(opener, Opener::Closed | Opener::Left);
    let failed = if opener == Opener::Blob {
        let listed = fs::read_dir(data.join("blobs")).expect("list the blob store");
        let mut names = listed.filter_map(Result::ok).map(|entry| entry.file_name());
        let file = names.find(|name| name.to_string_lossy().ends_with(".db"));
        let file = file.expect("the source's compartment");
        format!("{}-wal", file.to_string_lossy())
    } else if opener == Opener::Spool {
        "spool.db-wal".to_owned()
    } else {
        "store.db-wal".to_owned()
    };
    let logged = || fs::read_to_string(case.dir.join("shadow/sync.log")).unwrap_or_default();
    let ahead_of_the_holder = logged().lines().count();
    let mut holder = serve("holder");
    let failing = if alone { "1" } else { "2" };
    holder
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", failing)
        .env("SYNCFAULT_FAIL_FILE", &failed);
    if killed {
        holder.env("SYNCFAULT_EXIT", "crash");
    }
    let mut holder = holder.spawn().expect("start the holder");
    until("the holder opens", &|| held(&notes("holder"), started) == 1);
    feed(&ids("b", 2));
    until("the holder runs 2 tasks", &|| {
        held(&notes("holder"), "Ended(Finished)") == 2
    });
    if fed {
        let waits = || {
            let count = fs::read_to_string(notes("holder").with_extension("waits"));
            count
                .ok()
                .and_then(|text| text.trim().parse::<usize>().ok())
        };
        let seen = waits().unwrap_or(0);
        until("the holder passes three more waits", &|| {
            waits().is_some_and(|now| now >= seen + 3)
        });
    }
    stand("holder");

    let tod = |word: &str| {
        let mut command = Command::new(TOD);
        command.arg(word).arg(&data);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("SYNCFAULT_") {
                command.env_remove(name);
            }
        }
        command
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_SHADOW", case.dir.join("shadow"))
            .env("SYNCFAULT_STEP", case.dir.join("step-of-the-command"))
            .env("SYNCFAULT_KERNEL", "skip")
            .env("SYNCFAULT_NAMES", "journal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_FAIL", "0")
            .stdout(std::process::Stdio::null());
        command
    };
    let mut leased = false;
    if !alone {
        let before = ends(&wal);
        let ended = tod("pause")
            .env("SYNCFAULT_CUT_LOG_WRITES", "2")
            .env("SYNCFAULT_CUT_LOG", "store.db-wal")
            .status()
            .expect("start the command");
        leased = ended.code() == Some(3);
        println!("PAUSE\tleased={leased}");
        if leased {
            assert_eq!(
                ends(&wal),
                before,
                "a command that the root's lock refuses writes no frame"
            );
        } else {
            assert!(ended.success(), "the command ends at its cut");
            let (left, left_chain, last_commit) = ends(&wal);
            assert!(
                left == 1 && left_chain == 1 && last_commit == 0,
                "the log holds the command's first frame and no commit mark: {left}, {left_chain}, {last_commit}"
            );
        }
    }

    if fed || matches!(opener, Opener::Blob | Opener::Spool) {
        feed(&["b3".to_owned()]);
    }
    let shadow = case.dir.join("shadow");
    if opener == Opener::Closed {
        fs::write(shadow.join("hold.arm"), "any copy").expect("arm the gate");
    }
    fs::write(case.dir.join("step-holder"), "behind").expect("write the holder's step");
    fs::remove_file(notes("holder").with_extension("hold")).expect("release the holder");
    let mut late = None;
    if opener == Opener::Spool {
        until("the holder runs its third task", &|| {
            held(&notes("holder"), "Ended(Finished)") == 3
        });
        let mut command = case.under_the_library();
        command.arg("feed").arg(&world).arg("b4");
        command
            .env("SYNCFAULT_STEP", case.dir.join("step-feed"))
            .stdout(std::process::Stdio::null());
        late = Some(command.spawn().expect("start the feeder"));
    }
    if opener == Opener::Closed {
        let reached = shadow.join("hold.reached");
        wait_for(&reached, "the holder's close reaches its copy");
        let at = fs::read_to_string(&reached).expect("read the gate's mark");
        assert_eq!(
            at, "store.db",
            "the first copied page goes to the record store"
        );
        if evict {
            case.restore_the_logs_from_the_synced_image();
        }
        fs::remove_file(&reached).expect("remove the gate's mark");
        fs::write(shadow.join("hold.release"), "").expect("release the holder's close");
    }
    let ended = ended_within_120_seconds(&mut holder, "the holder ends");
    if let Some(mut late) = late {
        late.kill().expect("end the feeder");
        late.wait().expect("wait for the feeder");
        let logged = logged();
        let numbered = |line: &&str| line.contains("\tspool.db-wal\t") && !line.starts_with("0\t");
        let syncs: Vec<&str> = logged
            .lines()
            .skip(ahead_of_the_holder)
            .filter(numbered)
            .collect();
        println!("WITNESS\t{syncs:?}");
        assert!(
            syncs.len() == 1 && syncs[0].ends_with("FAIL"),
            "behind the acknowledgement the append's sync is the first of the spool's log: {syncs:?}"
        );
    }
    if killed {
        assert!(wal.exists(), "the holder's process ended and its log stays");
        let (cached, _, commit) = ends(&wal);
        let whole = match opener {
            Opener::Alone | Opener::Checked | Opener::Fed => cached > 2 && commit == cached,
            Opener::Blob => data.join("blobs").join(&failed).exists(),
            Opener::Spool => data.join("spool").join(&failed).exists(),
            _ if leased => cached > 2 && commit == cached,
            _ => cached == 2 && commit == 2,
        };
        assert!(
            whole,
            "the page cache holds the holder's failed commit: {cached}, {commit}"
        );
    } else {
        assert_eq!(ended.code(), Some(1), "the holder's loop returns 1");
        println!("CLOSED\tlog={}", wal.exists());
        assert!(plain || !wal.exists(), "the holder's close removed the log");
        if opener == Opener::Left && evict && wal.exists() {
            case.restore_the_logs_from_the_synced_image();
        }
    }

    let mut start = if plain {
        serve("later").spawn().expect("start the later service")
    } else if matches!(opener, Opener::Service | Opener::Spool) {
        fs::write(shadow.join("hold.arm"), "any read").expect("arm the gate");
        let start = serve("later").spawn().expect("start the later service");
        if opener == Opener::Spool {
            stand_behind_recovery(&shadow, "spool.db", 3);
        } else {
            stand_behind_recovery(&shadow, "store.db", 1);
        }
        start
    } else {
        let (log, nth) = match opener {
            Opener::Blob => (failed.as_str(), 1),
            Opener::Checked => ("store.db-wal", 1),
            _ => ("store.db-wal", 2),
        };
        fs::write(shadow.join("hold.arm"), "any byte").expect("arm the gate");
        let mut first = match opener {
            Opener::Status => tod("status"),
            Opener::Unadvised => {
                let mut unadvised = tod("status");
                unadvised
                    .env("SYNCFAULT_ADVICE", "keep")
                    .stderr(std::process::Stdio::piped());
                unadvised
            }
            Opener::Refused => {
                let mut refused = serve("later");
                refused
                    .env("SYNCFAULT_FAIL", "1")
                    .env("SYNCFAULT_FAIL_FILE", "spool.db-wal");
                refused
            }
            _ => serve("later"),
        };
        let mut first = first.spawn().expect("start the first opener");
        assert!(
            stand_ahead_of_a_one_byte_read(&shadow, log, nth, &mut first),
            "the first opener reaches its stop"
        );
        first
    };
    if !plain {
        if evict {
            case.restore_the_logs_from_the_synced_image();
        }
        fs::write(shadow.join("hold.release"), "").expect("release the later start");
    }
    let mut labels = vec!["later", "further"];
    let mut word = None;
    if matches!(opener, Opener::Status | Opener::Unadvised) {
        word = start.wait().expect("wait for tod status").code();
        println!("WORD\t{word:?}");
        if let Some(mut told) = start.stderr.take() {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut told, &mut text).expect("read the word's text");
            println!("WITNESS\t{}", text.trim());
            SAID.with_borrow_mut(|lines| lines.push(text));
        }
        start = serve("further").spawn().expect("start the service");
        labels.remove(0);
    }
    let mut opened = false;
    let mut refused = false;
    for label in labels {
        until("the start opens or ends", &|| {
            held(&notes(label), started) == 1 || held(&notes(label), "end\t") == 1
        });
        opened = held(&notes(label), started) == 1;
        refused |= label == "later" && !opened;
        assert!(
            !(opened && opener == Opener::Refused && label == "later"),
            "the start whose spool's sync fails ends"
        );
        if opened {
            fs::write(case.dir.join(format!("stop-{label}")), "").expect("stop the start");
        }
        start.wait().expect("wait for the start");
        if opened || label == "further" {
            break;
        }
        start = serve("further").spawn().expect("start a further service");
    }

    if opener == Opener::Spool {
        feed(&["c1".to_owned()]);
    }
    let status = Command::new(TOD).arg("status").arg(&data).output();
    let status = status.expect("start tod status");
    let said = String::from_utf8_lossy(&status.stdout).into_owned();
    let mut dump = Command::new(EXE);
    let dump = dump
        .arg("dump")
        .arg(&data)
        .output()
        .expect("start the dump");
    let dump = String::from_utf8_lossy(&dump.stdout).into_owned();
    let damaged = |line: &&str| {
        line.contains("\tERR") || (line.starts_with("integrity\t") && !line.ends_with("\tok"))
    };
    let damage: Vec<String> = dump.lines().filter(damaged).map(str::to_owned).collect();
    let said = said.lines().next().unwrap_or_default().to_owned();
    let events = dump
        .lines()
        .filter(|line| line.starts_with("record\tEvent("));
    let events = events.count();
    println!("ROOT\topened={opened}\trefused={refused}\tevents={events}\t{said}\t{damage:?}");
    Root {
        opened,
        refused,
        answered: status.status.success(),
        word,
        said,
        damage,
        events,
    }
}

fn refused_once_over_a_changed_log(root: &Root, part: &str) {
    assert!(
        evicted(part) > 0,
        "the eviction changes a byte of a log whose path holds {part}"
    );
    assert!(
        root.refused,
        "the later start ends with the stores unopened"
    );
}

fn opens_whole_with_no_pause(root: &Root) {
    assert!(root.opened, "no start of the service opened the stores");
    assert!(root.answered, "tod status failed: {}", root.said);
    assert!(
        root.said.contains(" paused=no "),
        "tod status: {}",
        root.said
    );
    assert!(root.damage.is_empty(), "the root's dump: {:?}", root.damage);
}

#[test]
fn the_service_opens_behind_its_return_on_a_failed_commit_beside_a_pause_that_a_kill_ended() {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        false,
        true,
        Opener::Service,
    ));
}

#[test]
fn the_service_opens_behind_a_kill_inside_its_failed_commit_beside_a_pause_that_a_kill_ended() {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        false,
        Opener::Service,
    ));
}

#[test]
fn the_service_opens_where_the_device_holds_the_first_frame_of_a_pause_behind_a_kill_inside_its_failed_commit()
 {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        true,
        Opener::Service,
    ));
}

#[test]
fn the_service_opens_behind_a_tod_status_that_opened_first_behind_a_kill_inside_its_failed_commit()
{
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        false,
        Opener::Status,
    ));
}

#[test]
fn the_service_opens_behind_a_start_that_ended_ahead_of_its_first_commit_behind_a_kill_inside_its_failed_commit()
 {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        false,
        Opener::Refused,
    ));
}

#[test]
fn the_service_opens_where_the_logs_pages_leave_under_a_start_that_ended_ahead_of_its_first_commit_behind_a_kill_inside_its_failed_commit()
 {
    let root = behind_a_service_whose_commit_failed(true, true, Opener::Refused);
    assert!(
        evicted("records/store.db-wal") > 0,
        "the eviction changes the record store's log"
    );
    opens_whole_with_no_pause(&root);
}

#[test]
fn the_service_alone_opens_behind_a_kill_inside_its_failed_commit() {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        false,
        Opener::Alone,
    ));
}

#[test]
fn the_service_alone_opens_behind_a_stop_ahead_of_its_validation_behind_a_kill_inside_its_failed_commit()
 {
    let root = behind_a_service_whose_commit_failed(true, false, Opener::Checked);
    assert!(!root.refused, "the later start opens the stores");
    opens_whole_with_no_pause(&root);
}

/// The failed commit holds the page of the table `meta`, which the open's validation reads through the
/// log. With the log's pages gone at this stop the later start's open of the record store fails in
/// that validation, ahead of its first-use step, and copies nothing. The start behind it recovers the
/// log that the device holds and opens with every acknowledged delivery's event.
#[test]
fn the_service_alone_refuses_once_and_opens_where_the_logs_pages_leave_ahead_of_its_validation_behind_a_kill_inside_its_failed_commit()
 {
    let root = behind_a_service_whose_commit_failed(true, true, Opener::Checked);
    assert!(
        root.refused,
        "the later start's open refuses the record store"
    );
    opens_whole_with_no_pause(&root);
}

#[test]
fn the_service_alone_opens_where_the_logs_pages_leave_behind_its_validation_behind_a_kill_inside_its_failed_commit()
 {
    let root = behind_a_service_whose_commit_failed(true, true, Opener::Alone);
    refused_once_over_a_changed_log(&root, "records/store.db-wal");
    opens_whole_with_no_pause(&root);
}

#[test]
fn the_service_alone_opens_behind_a_kill_inside_the_failed_sync_of_a_blob_put() {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        false,
        Opener::Blob,
    ));
}

#[test]
fn the_service_alone_opens_where_a_compartments_log_pages_leave_behind_a_kill_inside_the_failed_sync_of_a_blob_put()
 {
    let root = behind_a_service_whose_commit_failed(true, true, Opener::Blob);
    refused_once_over_a_changed_log(&root, "blobs/");
    opens_whole_with_no_pause(&root);
}

#[test]
fn the_service_alone_opens_behind_a_kill_inside_the_failed_sync_of_the_append_behind_its_spool_acknowledgement()
 {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        false,
        Opener::Spool,
    ));
}

#[test]
fn the_service_alone_opens_where_the_spools_log_pages_leave_behind_a_kill_inside_the_failed_sync_of_the_append_behind_its_acknowledgement()
 {
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        true,
        Opener::Spool,
    ));
}

#[test]
#[ignore = "void on main at 99558568: the root's lock refuses the pause, which writes no frame, and the status word drops the log's cached pages ahead of its open, so the eviction at this gate changes no byte"]
fn the_service_opens_where_tod_status_opened_first_and_the_device_holds_the_first_frame_of_a_pause()
{
    opens_whole_with_no_pause(&behind_a_service_whose_commit_failed(
        true,
        true,
        Opener::Status,
    ));
}

#[test]
fn the_service_opens_where_the_logs_pages_leave_under_a_tod_status_whose_advice_evicts_nothing_behind_a_kill_inside_its_failed_commit()
 {
    let root = behind_a_service_whose_commit_failed(true, true, Opener::Unadvised);
    refused_at_the_comparison("records/store.db-wal");
    assert_eq!(root.word, Some(1), "the status word's exit status");
    opens_whole_with_no_pause(&root);
}

#[test]
fn the_service_alone_opens_behind_a_kill_inside_the_failed_commit_of_a_delivery_behind_quiet_passes()
 {
    let root = behind_a_service_whose_commit_failed(true, false, Opener::Fed);
    opens_whole_with_no_pause(&root);
    assert!(root.events >= 5, "the acknowledged deliveries' events");
}

#[test]
fn the_service_alone_opens_where_the_logs_pages_leave_behind_a_kill_inside_the_failed_commit_of_a_delivery_behind_quiet_passes()
 {
    let root = behind_a_service_whose_commit_failed(true, true, Opener::Fed);
    refused_once_over_a_changed_log(&root, "records/store.db-wal");
    opens_whole_with_no_pause(&root);
    assert!(root.events >= 5, "the acknowledged deliveries' events");
}

#[test]
fn the_service_alone_opens_behind_its_return_on_the_failed_commit_of_a_delivery_behind_quiet_passes()
 {
    let root = behind_a_service_whose_commit_failed(false, false, Opener::Closed);
    opens_whole_with_no_pause(&root);
    assert!(root.events >= 5, "the acknowledged deliveries' events");
}

#[test]
fn the_service_alone_opens_where_the_logs_pages_leave_inside_its_close_behind_the_failed_commit_of_a_delivery_behind_quiet_passes()
 {
    let root = behind_a_service_whose_commit_failed(false, true, Opener::Closed);
    opens_whole_with_no_pause(&root);
    assert!(root.events >= 5, "the acknowledged deliveries' events");
}

#[test]
fn the_service_alone_opens_where_the_logs_pages_leave_behind_its_close_behind_the_failed_commit_of_a_delivery_behind_quiet_passes()
 {
    let root = behind_a_service_whose_commit_failed(false, true, Opener::Left);
    opens_whole_with_no_pause(&root);
    assert!(root.events >= 5, "the acknowledged deliveries' events");
}
