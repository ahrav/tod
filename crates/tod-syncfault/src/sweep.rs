use std::collections::BTreeMap;
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone)]
struct Setting {
    store: String,
    data: String,
    names: String,
    exit: String,
    shape: String,
}

/// What one run of the first process does to its sync calls: call `fail` fails, call `skip` is left out,
/// and the process ends at call `cut`, ahead of it where `ahead` is true.
#[derive(Clone, Copy, Default)]
struct Fault {
    fail: usize,
    skip: usize,
    cut: usize,
    ahead: bool,
    /// The process ends ahead of this write, truncation or sync of a store file; 0 ends at none.
    event: usize,
    /// When `numbered` is true, the library numbers and logs every such event of the process.
    numbered: bool,
}

struct Tools {
    exe: PathBuf,
    library: PathBuf,
    base: PathBuf,
    kernel: String,
    /// The word of a step whose sync calls take no number.
    quiet: String,
}

/// The count of numbered sync calls in a process's log.
fn numbered(log: &str) -> usize {
    let number = |line: &str| line.split('\t').next().and_then(|text| text.parse().ok());
    log.lines().filter_map(number).max().unwrap_or(0)
}

struct Scratch {
    dir: PathBuf,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

impl Scratch {
    fn new(tools: &Tools) -> Self {
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = tools
            .base
            .join(format!("case-{}-{number}", std::process::id()));
        scratch(&dir);
        Self { dir }
    }

    /// `work` waits for both the workload's exit and the end of file on the workload's standard output
    /// pipe. A child that inherits the pipe's write end can delay the end of file beyond the workload's
    /// exit.
    fn work(&self, tools: &Tools, setting: &Setting, phase: &str, fault: Fault) -> String {
        let fail = fault.fail;
        let output = Command::new(&tools.exe)
            .args(["work", &setting.store, phase])
            .arg(self.dir.join("world"))
            .arg(self.dir.join("acks"))
            .env("LD_PRELOAD", &tools.library)
            .env("SYNCFAULT_SHADOW", self.dir.join("shadow"))
            .env("SYNCFAULT_STEP", self.dir.join("step"))
            .env("SYNCFAULT_FAIL", fail.to_string())
            .env("SYNCFAULT_DATA", &setting.data)
            .env("SYNCFAULT_NAMES", &setting.names)
            .env("SYNCFAULT_EXIT", &setting.exit)
            .env(
                "SYNCFAULT_SHAPE",
                if fail == 0 { "once" } else { &setting.shape },
            )
            .env("SYNCFAULT_KERNEL", &tools.kernel)
            .env("SYNCFAULT_QUIET", &tools.quiet)
            .env("SYNCFAULT_SKIP", fault.skip.to_string())
            .env("SYNCFAULT_CUT", fault.cut.to_string())
            .env(
                "SYNCFAULT_SIDE",
                if fault.ahead { "ahead" } else { "behind" },
            )
            .env(
                "SYNCFAULT_EVENTS",
                if fault.numbered || fault.event > 0 {
                    "1"
                } else {
                    ""
                },
            )
            .env("SYNCFAULT_CUT_EVENT", fault.event.to_string())
            .stdout(Stdio::piped())
            .spawn()
            .and_then(std::process::Child::wait_with_output)
            .expect("start the workload");
        if !output.stdout.is_empty() {
            eprint!("{}", String::from_utf8_lossy(&output.stdout));
        }
        let status = output.status;
        if status.success() {
            String::new()
        } else {
            format!("HARNESS: the workload ended with {status}")
        }
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn image(&self) -> PathBuf {
        let image = self.dir.join("image");
        image_of(&self.dir, "synced", &image);
        image
    }

    /// The image a power loss leaves where, of the pages no sync covered, those of one kind of file reached
    /// the device and the others did not: the logs as written beside the main files as synced where `logs`
    /// is true, and the reverse otherwise.
    fn mixed(&self, name: &str, logs: bool) -> PathBuf {
        let image = self.dir.join(name);
        image_of(&self.dir, if logs { "logs" } else { "mains" }, &image);
        image
    }

    fn check(&self, tools: &Tools, setting: &Setting, dir: &Path) -> String {
        let output = Command::new(&tools.exe)
            .args(["check", &setting.store])
            .arg(dir)
            .arg(self.dir.join("acks"))
            .output()
            .expect("start the check");
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.status.success() {
            return format!("HARNESS: the check ended with {}", output.status);
        }
        let acked = self
            .read("acks")
            .lines()
            .filter(|line| line.contains("\tOK\t"))
            .count();
        let absent: Vec<&str> = text
            .lines()
            .filter(|line| line.ends_with("\tABSENT"))
            .filter_map(|line| line.split('\t').nth(1))
            .collect();
        match text
            .lines()
            .next()
            .map(|line| line.split('\t').collect::<Vec<_>>())
            .as_deref()
        {
            Some(["OPEN", "ERR", reason]) if acked == 0 => {
                format!("no store, none acknowledged ({reason})")
            }
            Some(["OPEN", "ERR", reason]) => {
                format!("LOST all {acked}: the store does not open ({reason})")
            }
            Some(["OPEN", "OK", ..]) if absent.is_empty() => "ok".to_owned(),
            Some(["OPEN", "OK", ..]) => format!("LOST {}", absent.join(",")),
            _ => format!("HARNESS: the check printed {text:?}"),
        }
    }
}

/// Makes the directories of one case under `dir` and enrolls its `world` directory, where the workload
/// runs, as the root the library tracks.
pub fn scratch(dir: &Path) {
    for part in [
        "world",
        "shadow/ids",
        "shadow/dirty",
        "shadow/data",
        "shadow/names",
    ] {
        fs::create_dir_all(dir.join(part)).expect("make a scratch directory");
    }
    let world = fs::metadata(dir.join("world")).expect("read the world's metadata");
    let id = dir.join(format!("shadow/ids/{}-{}", world.dev(), world.ino()));
    fs::write(id, "1").expect("enroll the world");
}

/// Builds under `into` an image that a power loss leaves of the case under `dir`. `synced` holds what the
/// passed syncs made durable. `logs` holds the logs as written beside the main files as synced, and `mains`
/// the main files as written beside the logs as synced.
pub fn image_of(dir: &Path, kind: &str, into: &Path) {
    place(&dir.join("shadow"), "1", into, &mut BTreeMap::new());
    match kind {
        "synced" => {}
        "logs" => overlay(&dir.join("world"), into, true),
        "mains" => overlay(&dir.join("world"), into, false),
        _ => panic!("an image named synced, logs or mains"),
    }
}

fn place(shadow: &Path, fid: &str, into: &Path, placed: &mut BTreeMap<String, PathBuf>) {
    fs::create_dir_all(into).expect("make an image directory");
    fs::set_permissions(into, Permissions::from_mode(0o700))
        .expect("set an image directory's mode");
    let names = fs::read_to_string(shadow.join(format!("names/{fid}"))).unwrap_or_default();
    for line in names.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [entry, kind, name] = fields.as_slice() else {
            panic!("a durable name reads {line:?}");
        };
        let at = into.join(name);
        if *kind == "D" {
            place(shadow, entry, &at, placed);
        } else if let Some(first) = placed.get(*entry) {
            fs::hard_link(first, &at).expect("link an image file");
        } else {
            let bytes = fs::read(shadow.join(format!("data/{entry}")));
            if bytes.and_then(|bytes| fs::write(&at, bytes)).is_err() {
                fs::write(&at, b"").expect("make an empty image file");
            }
            fs::set_permissions(&at, Permissions::from_mode(0o600))
                .expect("set an image file's mode");
            placed.insert((*entry).to_owned(), at);
        }
    }
}

/// Copies the live files of one kind over their durable copies in `image`: the logs where `logs` is true,
/// and otherwise each file that has a log beside it. A log that the live directory no longer holds leaves
/// the image too.
fn overlay(live: &Path, image: &Path, logs: bool) {
    let log = |name: &str| name.ends_with("-wal");
    for entry in fs::read_dir(image).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if logs && log(&name) && !live.join(&name).exists() {
            fs::remove_file(entry.path()).expect("remove a log from an image");
        }
    }
    for entry in fs::read_dir(live).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let (from, to) = (entry.path(), image.join(&name));
        if from.is_dir() {
            if to.is_dir() {
                overlay(&from, &to, logs);
            }
            continue;
        }
        let main = !log(&name) && live.join(format!("{name}-wal")).exists();
        if (logs && log(&name)) || (!logs && main) {
            plain_copy(&from, &to).expect("copy a live file into an image");
        }
    }
}

/// `plain_copy` reads all of `from` into memory before opening `to` and applies the source mode after the
/// write succeeds.
pub fn plain_copy(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::write(to, fs::read(from)?)?;
    fs::set_permissions(to, fs::metadata(from)?.permissions())
}

/// One write, truncation or sync of a store file, as `events.log` holds it.
struct Event {
    number: usize,
    text: String,
    step: String,
    write: bool,
}

fn events(log: &str, phase: &str) -> Vec<Event> {
    let mut found = Vec::new();
    for line in log.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [_, number, kind, name, at, count, step, _] = fields.as_slice() else {
            panic!("an event reads {line:?}");
        };
        if !step.starts_with(phase) {
            continue;
        }
        found.push(Event {
            number: number.parse().expect("an event's number"),
            text: format!("{kind} {name} at {at} len {count}"),
            step: (*step).to_owned(),
            write: kind.contains("write"),
        });
    }
    found
}

/// The events ahead of which a run is cut: every truncation and sync, the writes within two events of one or
/// of the process's end, and of each longer run of writes about `spread` more at even distances.
fn pick(all: &[Event], spread: usize) -> Vec<usize> {
    let near = |at: usize| {
        let (from, to) = (at.saturating_sub(2), (at + 3).min(all.len()));
        at < 2 || at + 2 >= all.len() || all[from..to].iter().any(|event| !event.write)
    };
    let stride = (all.len() / spread.max(1)).max(1);
    (0..all.len())
        .filter(|&at| near(at) || at % stride == 0)
        .collect()
}

/// One row of the cut sweep: the first process runs with `first`, the second process ends ahead of the
/// event at `cut` of `all`, or runs to its end where `cut` is `None`, and four images are read.
fn cut_row(
    tools: &Tools,
    setting: &Setting,
    first: Fault,
    all: &[Event],
    cut: Option<usize>,
) -> String {
    let one = Scratch::new(tools);
    let mut trouble = one.work(tools, setting, "first", first);
    let second = Fault {
        event: cut.map_or(0, |at| all[at].number),
        numbered: true,
        ..Fault::default()
    };
    trouble.push_str(&one.work(tools, setting, "second", second));
    if let Some(at) = cut {
        trouble.push_str(&cut_record(&one.read("shadow/events.log"), &all[at]));
    }
    let log = one.read("shadow/sync.log");
    let failed = log.lines().find(|line| line.ends_with("\tFAIL"));
    let failed = failed.map_or_else(
        || "-".to_owned(),
        |line| {
            let fields: Vec<&str> = line.split('\t').collect();
            format!("{} {} {} ({})", fields[0], fields[1], fields[3], fields[4])
        },
    );
    let acks = one.read("acks");
    let refused = acks.lines().find(|line| line.contains("\tERR\t"));
    let refused = refused.map_or_else(|| "-".to_owned(), |line| line.replace('\t', " "));
    let acked = acks
        .lines()
        .filter(|line| line.contains("\tput\t") && line.contains("\tOK\t"))
        .count();
    let synced = one.image();
    let logs = one.mixed("image-logs", true);
    let mains = one.mixed("image-mains", false);
    let answers =
        [synced, logs, mains, one.dir.join("world")].map(|image| one.check(tools, setting, &image));
    let _ = fs::remove_dir_all(&one.dir);
    let at = cut.map_or_else(
        || "end\t-\t-".to_owned(),
        |at| format!("{}\t{}\t{}", all[at].number, all[at].text, all[at].step),
    );
    let Setting {
        store,
        data,
        names,
        exit,
        ..
    } = setting;
    format!(
        "{store}\t{data}\t{names}\t{exit}\t{failed}\t{refused}\t{at}\t{acked}\t{}\t{trouble}",
        answers.join("\t")
    )
}

/// `cut_record` returns a harness error unless `log` holds the mark `CUT` on the event `traced`.
/// Names that differ only in the leading digits after `.new-` compare equal.
fn cut_record(log: &str, traced: &Event) -> String {
    let plain = |text: &str| {
        let (kind, rest) = text.split_once(' ').unwrap_or((text, ""));
        let name = match rest.strip_prefix(".new-") {
            Some(tail) => tail.trim_start_matches(|digit: char| digit.is_ascii_digit()),
            None => rest,
        };
        format!("{kind} {name}")
    };
    let marked = log.lines().find_map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            [_, number, kind, name, at, count, step, "CUT"] => Some((
                number.parse().unwrap_or(0),
                format!("{kind} {name} at {at} len {count}"),
                (*step).to_owned(),
            )),
            _ => None,
        }
    });
    match marked {
        Some((number, text, step))
            if number == traced.number
                && plain(&text) == plain(&traced.text)
                && step == traced.step =>
        {
            String::new()
        }
        Some((number, text, _)) => format!(
            "HARNESS: the run was cut at event {number} ({text}), the row names event {} ({})",
            traced.number, traced.text
        ),
        None => format!(
            "HARNESS: no cut record: the run named event {} and ended at no event",
            traced.number
        ),
    }
}

/// The cut sweep. For each setting and each failed sync call of the first process, none among them, the
/// second process ends ahead of each picked write, truncation and sync of a store file.
fn cuts(tools: &Tools, settings: &[Setting], fails: &[usize], spread: usize) -> ExitCode {
    println!(
        "store\tdata\tnames\texit\tfailed call of the first process\tfirst error\tcut ahead of event\tevent\tstep\tacked\tsynced only\tlogs as written\tmain files as written\tall as written\tharness"
    );
    let mut cases = Vec::new();
    for setting in settings {
        let probe = Scratch::new(tools);
        probe.work(tools, setting, "first", Fault::default());
        let calls = numbered(&probe.read("shadow/sync.log"));
        let _ = fs::remove_dir_all(&probe.dir);
        let chosen: Vec<usize> = if fails.is_empty() {
            (0..=calls).collect()
        } else {
            fails.to_vec()
        };
        for fail in chosen {
            let first = Fault {
                fail,
                ..Fault::default()
            };
            let probe = Scratch::new(tools);
            probe.work(tools, setting, "first", first);
            let numbered = Fault {
                numbered: true,
                ..Fault::default()
            };
            probe.work(tools, setting, "second", numbered);
            let all = std::sync::Arc::new(events(&probe.read("shadow/events.log"), "second"));
            let _ = fs::remove_dir_all(&probe.dir);
            cases.push((setting.clone(), first, std::sync::Arc::clone(&all), None));
            for at in pick(&all, spread) {
                cases.push((
                    setting.clone(),
                    first,
                    std::sync::Arc::clone(&all),
                    Some(at),
                ));
            }
        }
    }
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(BTreeMap::new()));
    let workers = std::thread::available_parallelism().map_or(4, |count| count.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some((setting, first, all, cut)) = cases.get(at) else {
                        break;
                    };
                    let line = cut_row(tools, setting, *first, all, *cut);
                    lines.lock().expect("the lines' lock").insert(at, line);
                }
            });
        }
    });
    let lines = lines.into_inner().expect("the lines' lock");
    for line in lines.values() {
        println!("{line}");
    }
    let _ = fs::remove_dir_all(&tools.base);
    let lost = lines.values().filter(|line| line.contains("LOST")).count();
    let broken = lines
        .values()
        .filter(|line| line.contains("HARNESS"))
        .count();
    eprintln!(
        "{} rows, {lost} with an acknowledged write absent in an image, {broken} with a harness error",
        lines.len()
    );
    if broken == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn row(tools: &Tools, setting: &Setting, fault: Fault) -> (usize, String) {
    let fail = fault.fail;
    let one = Scratch::new(tools);
    let mut trouble = one.work(tools, setting, "first", fault);
    let log = one.read("shadow/sync.log");
    let calls = numbered(&log);
    let failed = log.lines().find(|line| line.ends_with("\tFAIL"));
    let marked = |end: &str| log.lines().find(|line| line.contains(end));
    let touched = failed.or(marked("\tSKIP")).or(marked("\tCUT"));
    let call = touched.map_or_else(
        || {
            if fail + fault.skip + fault.cut == 0 {
                "-\t-".to_owned()
            } else {
                "call not reached\t-".to_owned()
            }
        },
        |line| {
            let fields: Vec<&str> = line.split('\t').collect();
            format!("{} {} {}\t{}", fields[1], fields[2], fields[3], fields[4])
        },
    );
    let acks = one.read("acks");
    let answer = acks
        .lines()
        .find(|line| line.contains("\tERR\t"))
        .map_or_else(
            || {
                let ended = setting.exit == "crash" && failed.is_some();
                let text = if ended {
                    "the process ended inside the call"
                } else {
                    "every call returned Ok"
                };
                text.to_owned()
            },
            |line| {
                let fields: Vec<&str> = line.split('\t').collect();
                format!("{} {}: {}", fields[1], fields[2], fields[4])
            },
        );
    let note = acks.lines().find_map(|line| {
        line.split('\t')
            .nth(4)
            .filter(|detail| detail.contains("quarantined"))
    });
    let answer = note.map_or(answer.clone(), |note| format!("{answer}; {note}"));
    let probed: Vec<&str> = acks
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .filter(|fields| fields.get(1) == Some(&"probe"))
        .map(|fields| {
            if fields[3] == "ACKED" {
                "ACKNOWLEDGED"
            } else {
                "refused"
            }
        })
        .collect();
    let answer = if probed.is_empty() {
        answer
    } else {
        format!(
            "{answer}; a put on the faulted handle: {}",
            probed.join(",")
        )
    };
    let before = acks.lines().take_while(|line| !line.contains("\tERR\t"));
    let before = before
        .filter(|line| line.contains("\tput\t") && line.contains("\tOK\t"))
        .count();
    let total = acks
        .lines()
        .filter(|line| line.contains("\tput\t") && line.contains("\tOK\t"))
        .count();
    let image = one.image();
    let power1 = one.check(tools, setting, &image);
    let live = one.check(tools, setting, &one.dir.join("world"));
    let power2 = if setting.exit == "live" || fault.cut > 0 {
        "-".to_owned()
    } else {
        let two = Scratch::new(tools);
        trouble.push_str(&two.work(tools, setting, "first", fault));
        trouble.push_str(&two.work(tools, setting, "second", Fault::default()));
        let image = two.image();
        let answer = two.check(tools, setting, &image);
        let second = two.read("acks");
        let opened = second
            .lines()
            .find(|line| line.starts_with("second\topen\t"));
        let opened = opened.map_or("second: no open", |line| {
            if line.contains("\tOK\t") { "" } else { line }
        });
        let _ = fs::remove_dir_all(&two.dir);
        format!(
            "{answer}{}{}",
            if opened.is_empty() { "" } else { " | " },
            opened.replace('\t', " ")
        )
    };
    let _ = fs::remove_dir_all(&one.dir);
    let Setting {
        store,
        data,
        names,
        exit,
        shape,
    } = setting;
    let side = if fault.ahead { "ahead of" } else { "behind" };
    let number = match (fault.skip, fault.cut) {
        (0, 0) => fail.to_string(),
        (0, cut) => format!("cut {side} {cut}"),
        (skip, 0) => format!("left out {skip}"),
        (skip, cut) => format!("left out {skip}, cut {side} {cut}"),
    };
    let line = format!(
        "{store}\t{data}\t{names}\t{exit}\t{shape}\t{number}\t{call}\t{answer}\t{before}\t{}\t{live}\t{power1}\t{power2}\t{trouble}",
        total - before
    );
    (calls, line)
}

fn option<'a>(args: &[&'a str], name: &str, default: &[&'a str]) -> Vec<&'a str> {
    let at = args.iter().position(|arg| *arg == name);
    at.and_then(|at| args.get(at + 1))
        .map_or_else(|| default.to_vec(), |value| value.split(',').collect())
}

pub fn run(args: &[&str]) -> ExitCode {
    let exe = std::env::current_exe().expect("the binary's own path");
    let library = exe.with_file_name("libtod_syncfault.so");
    if !library.is_file() {
        eprintln!("build the library first: {} is absent", library.display());
        return ExitCode::FAILURE;
    }
    let base = option(args, "--base", &[])
        .first()
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let base = base.join(format!("tod-syncfault-{}", std::process::id()));
    fs::create_dir_all(&base).expect("make the scratch base");
    let kernel = option(args, "--kernel", &["call"])[0].to_owned();
    let quiet = option(args, "--quiet", &[""])[0].to_owned();
    let tools = Tools {
        exe,
        library,
        base,
        kernel,
        quiet,
    };
    let only: Option<usize> = option(args, "--fail", &[])
        .first()
        .and_then(|text| text.parse().ok());
    let tail: Option<usize> = option(args, "--tail", &[])
        .first()
        .and_then(|text| text.parse().ok());
    let mut settings = Vec::new();
    for store in option(args, "--store", &["records", "blobs", "spool"]) {
        for data in option(args, "--data", &["drop", "keep"]) {
            for names in option(args, "--names", &["strict", "journal"]) {
                for exit in option(args, "--exit", &["kill", "crash", "clean", "live"]) {
                    for shape in option(args, "--shape", &["once"]) {
                        let text = |value: &str| value.to_owned();
                        settings.push(Setting {
                            store: text(store),
                            data: text(data),
                            names: text(names),
                            exit: text(exit),
                            shape: text(shape),
                        });
                    }
                }
            }
        }
    }
    if args.contains(&"--events") {
        // `--fail` then takes a list of the first process's sync calls, 0 for none; by default every call.
        let fails = option(args, "--fail", &[]);
        let fails: Vec<usize> = fails.iter().filter_map(|text| text.parse().ok()).collect();
        let spread = option(args, "--spread", &["40"])[0].parse().unwrap_or(40);
        return cuts(&tools, &settings, &fails, spread);
    }
    println!(
        "store\tdata\tnames\texit\tshape\tn\tfailed call\tstep\tanswer at the fault\tacked before\tacked after\tlive\tpower1\tpower2\tharness"
    );
    let cuts = option(args, "--cut", &[]);
    let window: Option<usize> = option(args, "--skip", &[])
        .first()
        .and_then(|text| text.parse().ok());
    let mut cases = Vec::new();
    for setting in &settings {
        let (calls, line) = row(&tools, setting, Fault::default());
        println!("{line}");
        let first = tail.map_or(1, |tail| calls.saturating_sub(tail) + 1);
        let range = only.map_or(first..=calls, |fail| fail..=fail);
        for at in range {
            let mut add = |fault| cases.push((setting.clone(), fault));
            let none = Fault::default();
            if let Some(window) = window {
                // The mutant: call `at` is left out, and power is lost at the workload's end or ahead of
                // one of the next `window` calls.
                add(Fault { skip: at, ..none });
                for cut in at + 1..=calls.min(at + window) {
                    let ahead = true;
                    add(Fault {
                        skip: at,
                        cut,
                        ahead,
                        ..none
                    });
                }
            } else if cuts.is_empty() {
                add(Fault { fail: at, ..none });
            } else {
                for side in &cuts {
                    let (cut, ahead) = (at, *side == "ahead");
                    add(Fault { cut, ahead, ..none });
                }
            }
        }
    }
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(BTreeMap::new()));
    let workers = std::thread::available_parallelism().map_or(4, |count| count.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some((setting, fault)) = cases.get(at) else {
                        break;
                    };
                    let (_, line) = row(&tools, setting, *fault);
                    lines.lock().expect("the lines' lock").insert(at, line);
                }
            });
        }
    });
    let lines = lines.into_inner().expect("the lines' lock");
    for line in lines.values() {
        println!("{line}");
    }
    let _ = fs::remove_dir_all(&tools.base);
    let lost = lines.values().filter(|line| line.contains("LOST")).count();
    let broken = lines
        .values()
        .filter(|line| line.contains("HARNESS"))
        .count();
    eprintln!(
        "{} rows, {lost} with an acknowledged write absent, {broken} with a harness error",
        lines.len()
    );
    if broken == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
