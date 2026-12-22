//! The harness makes a write-ahead log whose device copy differs from the cached log in bytes 8 to 23 of a frame
//! header alone.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Case {
    dir: PathBuf,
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

fn last_line(command: &mut Command) -> String {
    let text = output(command);
    text.lines().last().unwrap_or_default().to_owned()
}

fn wait_for(path: &Path, what: &str) {
    let began = Instant::now();
    while !path.exists() {
        assert!(began.elapsed() < Duration::from_secs(120), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn ended(child: &mut Child, what: &str) {
    let began = Instant::now();
    while child.try_wait().expect("read the child's state").is_none() {
        if began.elapsed() >= Duration::from_secs(120) {
            child.kill().expect("end the child");
            child.wait().expect("wait for the child");
            panic!("{what} ends within 120 seconds");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn log_under(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let found = if path.is_dir() {
            log_under(&path)
        } else {
            let log = path.to_string_lossy().ends_with("-wal");
            let holds = fs::metadata(&path).is_ok_and(|data| data.len() > 32);
            (log && holds).then_some(path)
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-frame-roads-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        output(Command::new(EXE).arg("scratch").arg(&dir));
        Self { dir }
    }

    fn plain(&self) -> Command {
        let mut command = Command::new(EXE);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy().into_owned();
            if name.starts_with("SYNCFAULT_") || name.starts_with("PASS_") || name == "LD_PRELOAD" {
                command.env_remove(name);
            }
        }
        command
    }

    fn under_the_library(&self) -> Command {
        let mut command = self.plain();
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

    fn world(&self) -> PathBuf {
        self.dir.join("world")
    }

    fn device_copy(&self, log: &Path) -> PathBuf {
        use std::os::unix::fs::MetadataExt;
        let data = fs::metadata(log).expect("read the log's metadata");
        let shadow = self.dir.join("shadow");
        let id = shadow.join(format!("ids/{}-{}", data.dev(), data.ino()));
        let id = fs::read_to_string(id).expect("the log's id in the shadow directory");
        shadow.join("data").join(id.trim())
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

fn big(bytes: &[u8], at: usize) -> usize {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize
}

#[test]
fn a_blob_batch_whose_commit_fails_leaves_frames_with_zeros_at_bytes_8_to_23_on_the_device() {
    let case = Case::new();
    let (world, log) = (case.world(), case.dir.join("log"));
    let mut set_up = case.under_the_library();
    set_up.args(["pass", "puts", "blobs"]).arg(&world).arg(&log);
    output(set_up.arg("30"));
    let shadow = case.dir.join("shadow");
    fs::write(shadow.join("hold.arm"), "any fill").expect("arm the gate");
    let mut batch = case.under_the_library();
    batch
        .env("SYNCFAULT_QUIET", "ahead")
        .env("SYNCFAULT_FAIL", "1")
        .env("SYNCFAULT_FAIL_FILE", "-wal")
        .env("PASS_MANY", "3000")
        .args(["pass", "road", "blobs"])
        .arg(&world)
        .arg(&log)
        .arg("5");
    let mut batch = batch.spawn().expect("start the batch");
    wait_for(
        &shadow.join("hold.reached"),
        "the batch reaches a frame header's fill-in",
    );
    let mut written_out = case.under_the_library();
    output(written_out.args(["pass", "written-out"]).arg(&world));
    fs::remove_file(shadow.join("hold.reached")).expect("clear the gate's mark");
    fs::write(shadow.join("hold.release"), "").expect("release the batch");
    ended(&mut batch, "the batch");
    let said = fs::read_to_string(&log).expect("read the workload's log");
    assert!(
        said.lines().any(|line| line.starts_with("X\tERR")),
        "the batch whose sync is refused answers an error: {said}"
    );
    let live = log_under(&world).expect("a log that holds frames");
    let cached = fs::read(&live).expect("read the live log");
    let device = fs::read(case.device_copy(&live)).expect("read the device's copy");
    let frame = 24 + big(&cached, 8);
    let whole = (cached.len() - 32) / frame;
    let chain = last_line(case.plain().arg("frames").arg(&live));
    assert_eq!(
        chain,
        format!("END\tframes={whole}\tchain={whole}\tcommit={whole}"),
        "the cached log holds the batch whole"
    );
    assert_eq!(
        device.len(),
        cached.len(),
        "the device holds each frame's place"
    );
    let zeros = (0..whole).map(|index| 32 + index * frame).filter(|&at| {
        let covered = device[at..at + 8] == cached[at..at + 8]
            && device[at + 24..at + frame] == cached[at + 24..at + frame];
        covered && device[at + 8..at + 24].iter().all(|byte| *byte == 0)
    });
    assert!(
        zeros.count() > 0,
        "a frame of the device's copy holds the cached frame's first 8 bytes and page behind zeros"
    );
}

#[test]
fn a_laid_log_keeps_the_sum_the_first_use_step_computes() {
    let case = Case::new();
    let (world, log) = (case.world(), case.dir.join("log"));
    let mut puts = case.plain();
    puts.args(["pass", "puts", "records"]).arg(&world).arg(&log);
    output(puts.arg("3"));
    let live = world.join("records/store.db-wal");
    let index = world.join("records/store.db-shm");
    let road =
        |case: &Case| last_line(case.plain().args(["frames", "road"]).arg(&live).arg(&index));
    let whole = road(&case);
    assert!(
        whole.contains("covered=same\tfirst=none\tzeros=0\tother_salts=0\tstale_sums=0"),
        "the log as the engine wrote it: {whole}"
    );
    let frames = whole
        .split('\t')
        .find_map(|field| field.strip_prefix("admitted="))
        .expect("the count of admitted frames");
    assert_eq!(
        last_line(case.plain().args(["frames", "twins"]).arg(&live)),
        format!("TWINS\tframes={frames}\ttwins=0")
    );
    let device = case.dir.join("device");
    let header = fs::read(&live).expect("read the live log");
    fs::write(&device, &header[..32]).expect("write the device's header");
    let mut lay = case.plain();
    lay.args(["frames", "lay"]).arg(&live).arg(&device);
    let laid = last_line(lay.args(["zeros", "1"]));
    assert!(
        laid.contains("laid=1\tkind=zeros"),
        "one frame laid: {laid}"
    );
    let mut lay = case.plain();
    lay.args(["frames", "lay"]).arg(&live).arg(&device);
    let laid = last_line(lay.arg("other"));
    assert!(
        laid.contains(&format!("laid={frames}\tkind=other")),
        "every frame laid: {laid}"
    );
    let mut evict = case.plain();
    let evicted = last_line(evict.args(["frames", "evict"]).arg(&live).arg(&device));
    assert!(evicted.ends_with("written=true"), "{evicted}");
    let laid = road(&case);
    assert!(
        laid.contains(&format!(
            "covered=same\tfirst=1\tzeros=0\tother_salts={frames}\tstale_sums=0"
        )),
        "the laid log: {laid}"
    );
}

/// Behind a restart of a compartment's log by the store's own threshold pass, a commit's first frame holds
/// page 1 at a place where the earlier generation's commit began with page 1, and a 512-byte sector that ends
/// inside that page's fixed first bytes differs from its earlier bytes at the frame's bytes 8 to 23 alone.
#[test]
fn a_restarted_blob_log_holds_a_sector_equal_to_its_earlier_bytes_outside_bytes_8_to_23() {
    let case = Case::new();
    let (world, log, dump) = (case.world(), case.dir.join("log"), case.dir.join("dump"));
    fs::create_dir(&dump).expect("make the directory of the kept bytes");
    let mut places = case.plain();
    places
        .env("PASS_DUMP", &dump)
        .args(["pass", "places", "blobs"]);
    let counts = last_line(places.arg(&world).arg(&log).arg("600"));
    let count = |name: &str| {
        let field = counts
            .split('\t')
            .find_map(|field| field.strip_prefix(name));
        let field = field.unwrap_or_else(|| panic!("{name} in {counts}"));
        field.parse::<usize>().expect("a count")
    };
    assert_eq!(count("puts="), 600, "{counts}");
    assert!(count("generations=") >= 2, "the log starts anew: {counts}");
    let said = fs::read_to_string(&log).expect("read the workload's log");
    let sectors: Vec<(String, usize)> = said
        .lines()
        .filter_map(|line| line.strip_prefix("S\t")?.split_once('\t'))
        .map(|(put, at)| (put.to_owned(), at.parse().expect("a sector's offset")))
        .collect();
    assert_eq!(count("sectors equal="), sectors.len(), "{counts}");
    assert!(!sectors.is_empty(), "one such sector or more: {counts}");
    for (put, at) in sectors {
        let before = fs::read(dump.join(format!("before-{put}.wal"))).expect("the earlier bytes");
        let after = fs::read(dump.join(format!("after-{put}.wal"))).expect("the later bytes");
        let frame = 24 + big(&after, 8);
        let differ: Vec<usize> = (at..at + 512)
            .filter(|&byte| before[byte] != after[byte])
            .collect();
        assert!(!differ.is_empty(), "the put changed the sector at {at}");
        let words = |byte: &usize| (8..24).contains(&((byte - 32) % frame));
        assert!(
            differ.iter().all(words),
            "the sector at {at} differs at bytes 8 to 23 of a frame alone: {differ:?}"
        );
        let header = 32 + (differ[0] - 32) / frame * frame;
        assert_eq!(
            (big(&after, header), big(&after, header + 4)),
            (1, 0),
            "the frame holds page 1 and no commit mark"
        );
        assert_ne!(
            before[header + 8..header + 16],
            after[16..24],
            "the earlier frame at that place holds other salts than the log's header"
        );
    }
}
