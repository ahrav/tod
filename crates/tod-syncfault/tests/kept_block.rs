use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const HOLD: &str = env!("CARGO_BIN_EXE_tod-solehold");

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

fn said(command: &mut Command) -> String {
    let output = command.output().expect("start the harness");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn plain(program: &str) -> Command {
    let mut command = Command::new(program);
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy().into_owned();
        if name.starts_with("SYNCFAULT_") || name.starts_with("PASS_") || name == "LD_PRELOAD" {
            command.env_remove(name);
        }
    }
    command
}

impl Case {
    fn new() -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let name = format!("tod-kept-block-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let made = plain(EXE).arg("scratch").arg(&dir).status();
        assert!(made.is_ok_and(|status| status.success()), "make the case");
        Self { dir }
    }

    fn under_the_library(&self) -> Command {
        let mut command = plain(EXE);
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

fn number(text: &str) -> usize {
    text.trim().parse().expect("a number")
}

#[test]
fn a_lease_request_answers_einval_under_the_library_s_switch_and_passes_without_it() {
    let case = Case::new();
    let (world, log) = (case.dir.join("world"), case.dir.join("log"));
    let made = plain(EXE)
        .args(["pass", "puts", "records"])
        .arg(&world)
        .arg(&log)
        .arg("3")
        .status();
    assert!(made.is_ok_and(|status| status.success()), "make a store");
    let main = world.join("records/store.db");
    let prove = |switch: bool| {
        let mut command = plain(HOLD);
        command.env("LD_PRELOAD", library());
        if switch {
            command.env("SYNCFAULT_NO_LEASE", "1");
        }
        let text = said(command.args(["prove", "lease"]).arg(&main));
        text.lines().next().unwrap_or_default().to_owned()
    };
    let (granted, refused) = (prove(false), prove(true));
    assert!(
        granted.starts_with("PROOF pass") && granted.ends_with("3 leases"),
        "with no switch the kernel grants the leases: {granted}"
    );
    assert!(
        refused.starts_with("PROOF refuse") && refused.ends_with("Invalid argument (os error 22)"),
        "under the switch the request answers EINVAL: {refused}"
    );
}

#[test]
fn the_library_keeps_one_listed_block_of_the_spool_s_log_at_its_earlier_bytes_and_the_image_lacks_the_appends_behind_it()
 {
    let case = Case::new();
    let (world, log) = (case.dir.join("world"), case.dir.join("log"));
    let linger = case.dir.join("linger");
    let mut owner = case
        .under_the_library()
        .env("SYNCFAULT_PLACES", "1")
        .env("SYNCFAULT_LOSE", "spool.db-wal 1 1")
        .env("PASS_LINGER", &linger)
        .args(["pass", "puts", "spool"])
        .arg(&world)
        .arg(&log)
        .arg("360")
        .stdout(Stdio::null())
        .spawn()
        .expect("start the owner");
    let began = Instant::now();
    while !case.dir.join("linger.reached").exists() {
        assert!(
            began.elapsed() < Duration::from_secs(120),
            "the owner reaches its end"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    owner.kill().expect("end the owner by a kill");
    owner.wait().expect("wait for the owner");
    let shadow = case.dir.join("shadow");
    let lost = fs::read_to_string(shadow.join("lost.log")).expect("the kept block's line");
    let fields: Vec<&str> = lost
        .lines()
        .next()
        .unwrap_or_default()
        .split('\t')
        .collect();
    assert_eq!(
        (lost.lines().count(), fields.len(), fields[1]),
        (1, 5, "spool.db-wal"),
        "one kept block of the spool's log: {lost}"
    );
    let (at, frame) = (number(fields[2]), number(fields[3]));
    let places = fs::read_to_string(shadow.join("places.log")).expect("the syncs' lines");
    let listed = places.lines().filter(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        fields.len() == 12 && number(fields[8]) >= 1
    });
    assert!(
        listed.count() >= 1,
        "a sync lists a block that differs at a frame's bytes 8 to 23 alone"
    );
    let live = fs::read(world.join("spool/spool.db-wal")).expect("read the live log");
    let device = fs::read(case.device_copy(&world.join("spool/spool.db-wal"))).expect("the copy");
    let size = 24 + u32::from_be_bytes([live[8], live[9], live[10], live[11]]) as usize;
    let header = 32 + (frame - 1) * size;
    let differ: Vec<usize> = (0..live.len().min(device.len()))
        .filter(|&byte| live[byte] != device[byte])
        .collect();
    assert!(
        !differ.is_empty()
            && differ
                .iter()
                .all(|byte| (header + 8..header + 24).contains(byte)),
        "the device's copy differs from the live log at bytes 8 to 23 of frame {frame} alone: {differ:?}"
    );
    assert!(
        (at..at + 4096).contains(&header),
        "the kept block at {at} holds the frame's header at {header}"
    );
    assert_eq!(
        (
            &live[header + 8..header + 16],
            device[header + 8..header + 16] == live[16..24]
        ),
        (&live[16..24], false),
        "the live frame holds the log header's salts and the device's frame other salts"
    );
    let image = case.dir.join("image");
    let synced = plain(EXE)
        .args(["image", "synced"])
        .arg(&case.dir)
        .arg(&image)
        .stdout(Stdio::null())
        .status();
    assert!(
        synced.is_ok_and(|status| status.success()),
        "make the image"
    );
    let check = |root: &Path| {
        let text = said(
            plain(EXE)
                .args(["pass", "check", "spool"])
                .arg(root)
                .arg(&log),
        );
        let mut lines = text.lines();
        let sum = lines.next().unwrap_or_default().to_owned();
        let absent = lines.next().unwrap_or_default();
        let absent = absent.strip_prefix("ABSENT\t").unwrap_or_default();
        let absent: Vec<usize> = absent
            .split(',')
            .filter(|text| !text.is_empty())
            .map(number)
            .collect();
        (sum, absent)
    };
    let (sum, absent) = check(&world);
    assert_eq!(
        (sum.as_str(), absent.len()),
        ("SUM\tacked=360\tabsent=0", 0),
        "the live files hold every append that answered Ok"
    );
    let (sum, absent) = check(&image);
    let run: Vec<usize> = (360 - absent.len()..360).collect();
    assert!(
        !absent.is_empty() && absent == run,
        "the image lacks the append whose frame the device holds under other salts and each append behind \
         it: {sum}, {absent:?}"
    );
}
