use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const BASE: u64 = 1_700_000_000_000;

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

fn plain() -> Command {
    let mut command = Command::new(EXE);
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
        let name = format!("tod-timed-commits-{}-{number}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let made = plain().arg("scratch").arg(&dir).status();
        assert!(made.is_ok_and(|status| status.success()), "make the case");
        Self { dir }
    }

    fn under_the_library(&self) -> Command {
        let mut command = plain();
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

    fn two_lives(&self, cut: usize) {
        let (world, log) = (self.dir.join("world"), self.dir.join("log"));
        let timed = |command: &mut Command, count: &str, base: u64| {
            command
                .args(["pass", "timed"])
                .arg(&world)
                .arg(&log)
                .args([count, &base.to_string(), "400"])
                .stdout(Stdio::null())
                .status()
                .expect("start the writer")
        };
        let first = timed(&mut self.under_the_library(), "3", BASE);
        assert!(first.success(), "the first life commits");
        let mut second = self.under_the_library();
        second.env("SYNCFAULT_EVENTS", "1");
        if cut > 0 {
            second.env("SYNCFAULT_CUT_EVENT", cut.to_string());
        }
        timed(&mut second, "4", BASE + 100_000);
    }

    fn events(&self) -> usize {
        let logged = fs::read_to_string(self.dir.join("shadow/events.log"));
        logged.unwrap_or_default().lines().count()
    }

    fn checks(&self) -> [Clock; 2] {
        let (image, log) = (self.dir.join("image"), self.dir.join("log"));
        let made = plain()
            .args(["image", "synced"])
            .arg(&self.dir)
            .arg(&image)
            .stdout(Stdio::null())
            .status();
        assert!(made.is_ok_and(|status| status.success()), "make the image");
        let check = |command: &mut Command, root: &Path| {
            let command = command.args(["pass", "timed-check"]).arg(root).arg(&log);
            let output = command.output().expect("start the check");
            let text = String::from_utf8_lossy(&output.stdout).into_owned();
            Clock::read(text.lines().next().unwrap_or_default())
        };
        let live = check(&mut self.under_the_library(), &self.dir.join("world"));
        [check(&mut plain(), &image), live]
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

#[derive(Debug)]
struct Clock {
    first: u64,
    stored: u64,
    acked: u64,
    absent: u64,
}

impl Clock {
    fn read(line: &str) -> Self {
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.first(), Some(&"CLOCK"), "the check's line: {line}");
        let number = |name: &str| -> u64 {
            let field = fields.iter().find_map(|field| field.strip_prefix(name));
            let field = field.and_then(|text| text.strip_prefix('='));
            field
                .and_then(|text| text.parse().ok())
                .unwrap_or_else(|| panic!("{name} in {line}"))
        };
        Self {
            first: number("first"),
            stored: number("stored"),
            acked: number("acked"),
            absent: number("absent"),
        }
    }
}

#[test]
fn a_restart_reads_no_time_under_a_stored_reading_behind_a_stop_at_each_event_of_a_timed_commit() {
    let whole = Case::new();
    whole.two_lives(0);
    let events = whole.events();
    assert!(events > 20, "the second life logs its events: {events}");
    for clock in whole.checks() {
        assert_eq!(clock.absent, 0, "no stop: {clock:?}");
        assert_eq!(clock.acked, BASE + 101_200, "the last reading: {clock:?}");
        assert_eq!(
            (clock.first, clock.stored),
            (clock.acked, clock.acked),
            "with no stop the store's first reading is the last commit's reading: {clock:?}"
        );
    }
    for cut in 1..=events {
        let case = Case::new();
        case.two_lives(cut);
        assert_eq!(
            case.events(),
            cut,
            "the second life ends at its event {cut}"
        );
        for clock in case.checks() {
            assert_eq!(clock.absent, 0, "a stop ahead of event {cut}: {clock:?}");
            assert!(
                clock.first >= clock.stored && clock.stored >= clock.acked,
                "a stop ahead of event {cut}: {clock:?}"
            );
        }
    }
}
