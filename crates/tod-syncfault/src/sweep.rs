use std::collections::BTreeMap;
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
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

struct Tools {
    exe: PathBuf,
    library: PathBuf,
    base: PathBuf,
    kernel: String,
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
        Self { dir }
    }

    fn work(&self, tools: &Tools, setting: &Setting, phase: &str, fail: usize) -> String {
        let status = Command::new(&tools.exe)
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
            .status()
            .expect("start the workload");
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
        let mut placed = BTreeMap::new();
        place(&self.dir.join("shadow"), "1", &image, &mut placed);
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
            if fs::copy(shadow.join(format!("data/{entry}")), &at).is_err() {
                fs::write(&at, b"").expect("make an empty image file");
            }
            fs::set_permissions(&at, Permissions::from_mode(0o600))
                .expect("set an image file's mode");
            placed.insert((*entry).to_owned(), at);
        }
    }
}

fn row(tools: &Tools, setting: &Setting, fail: usize) -> (usize, String) {
    let one = Scratch::new(tools);
    let mut trouble = one.work(tools, setting, "first", fail);
    let log = one.read("shadow/sync.log");
    let calls = log.lines().count();
    let failed = log.lines().find(|line| line.ends_with("\tFAIL"));
    let call = failed.map_or_else(
        || {
            if fail == 0 {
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
        .filter(|fields| fields.get(2).is_some_and(|id| id.ends_with("900")))
        .map(|fields| {
            if fields[3] == "OK" {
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
    let power2 = if setting.exit == "live" {
        "-".to_owned()
    } else {
        let two = Scratch::new(tools);
        trouble.push_str(&two.work(tools, setting, "first", fail));
        trouble.push_str(&two.work(tools, setting, "second", 0));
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
    let line = format!(
        "{store}\t{data}\t{names}\t{exit}\t{shape}\t{fail}\t{call}\t{answer}\t{before}\t{}\t{live}\t{power1}\t{power2}\t{trouble}",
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
    let tools = Tools {
        exe,
        library,
        base,
        kernel,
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
    println!(
        "store\tdata\tnames\texit\tshape\tn\tfailed call\tstep\tanswer at the fault\tacked before\tacked after\tlive\tpower1\tpower2\tharness"
    );
    let mut cases = Vec::new();
    for setting in &settings {
        let (calls, line) = row(&tools, setting, 0);
        println!("{line}");
        let first = tail.map_or(1, |tail| calls.saturating_sub(tail) + 1);
        let range = only.map_or(first..=calls, |fail| fail..=fail);
        cases.extend(range.map(|fail| (setting.clone(), fail)));
    }
    let (next, lines) = (AtomicUsize::new(0), Mutex::new(BTreeMap::new()));
    let workers = std::thread::available_parallelism().map_or(4, |count| count.get().min(16));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some((setting, fail)) = cases.get(at) else {
                        break;
                    };
                    let (_, line) = row(&tools, setting, *fail);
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
