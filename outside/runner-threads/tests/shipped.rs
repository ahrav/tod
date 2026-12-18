use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use runner_threads::further::{self, CASES, Harness, SIDES, Script};
use runner_threads::peers;
use runner_threads::rig::tasks;
use tod_core::ports::runner::SuiteScript;
use tod_core::records::TaskId;
use tod_runner_child::{ChildRunner, Launch, wire};

const IDLE_BOUND: u32 = 5_000;
const SETTLE: Duration = Duration::from_millis(100);
const FAILING: [&str; 4] = [
    "M unread exit",
    "N ahead of exit",
    "P frame bound",
    "R silent peer",
];

fn text(script: Script) -> String {
    match script {
        Script::Suite(SuiteScript::Echo { asks }) => format!("echo:{asks}"),
        Script::Suite(SuiteScript::AskThenHang) => "ask-then-hang".to_owned(),
        Script::Digest { asks } => format!("digest:{asks}"),
        Script::Kinds => "kinds".to_owned(),
        Script::Ahead { count } => format!("ahead:{count}"),
        Script::Mute => "mute".to_owned(),
        Script::Late => "late".to_owned(),
        Script::Gone { count } => format!("gone:{count}"),
        Script::Panics => "panics".to_owned(),
    }
}

fn script(text: &str) -> Option<Script> {
    let (name, count) = text.split_once(':').unwrap_or((text, "0"));
    let count: u32 = count.parse().ok()?;
    let short = u8::try_from(count).unwrap_or(u8::MAX);
    Some(match name {
        "echo" => Script::Suite(SuiteScript::Echo { asks: count }),
        "ask-then-hang" => Script::Suite(SuiteScript::AskThenHang),
        "digest" => Script::Digest { asks: count },
        "kinds" => Script::Kinds,
        "ahead" => Script::Ahead { count: short },
        "mute" => Script::Mute,
        "late" => Script::Late,
        "gone" => Script::Gone { count: short },
        "panics" => Script::Panics,
        _ => return None,
    })
}

fn mark(log: &str, byte: &[u8]) {
    let opened = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log);
    if let Ok(mut file) = opened {
        let _ = file.write_all(byte);
    }
}

fn marks(log: &Path, mark: u8) -> u32 {
    let bytes = std::fs::read(log).unwrap_or_default();
    let count = bytes.iter().filter(|byte| **byte == mark).count();
    u32::try_from(count).expect("a short log")
}

fn peer(args: &[String]) {
    let [script_text, task, log] = args else {
        return;
    };
    let Ok(task) = task.parse::<TaskId>() else {
        return;
    };
    mark(log, b"s");
    let (requests, replies, asked, answers) = runner_threads::pipe();
    let writer = std::thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        for request in asked {
            let Ok(frame) = wire::request_frame(&request) else {
                break;
            };
            if out.write_all(&frame).and_then(|()| out.flush()).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        while let Ok(Some(reply)) = wire::read_reply(&mut input) {
            if answers.send(reply).is_err() {
                break;
            }
        }
    });
    let peer = script(script_text).map_or_else(peers::hang, |script| further::plays(script, task));
    peer(requests, replies);
    let _ = writer.join();
    mark(log, b"e");
}

fn pace() {
    std::thread::sleep(Duration::from_millis(1));
}

fn verdict(run: impl FnOnce()) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_else(|| "a panic of another type".to_owned());
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        lines.join(" / ").chars().take(300).collect()
    })
}

fn cases(exe: &Path, scratch: &Path) -> Vec<&'static str> {
    let task = tasks()[0].to_string();
    let mut failing = Vec::new();
    for (run, (name, case, _)) in (1..).zip(CASES.iter().chain(SIDES)) {
        let log: PathBuf = scratch.join(format!("case-{run}"));
        let launch = |script: &str| {
            let launch = Launch::new(exe).arg("peer").arg(script);
            launch.arg(task.as_str()).arg(log.as_os_str())
        };
        let runner = ChildRunner::new(launch("hang"));
        let harness = Harness {
            port: &runner,
            arm: &|script| runner.set_launch(launch(&text(script))),
            pace: &pace,
            idle_bound: IDLE_BOUND,
            tasks: tasks(),
            run,
            peers_made: &|| {
                std::thread::sleep(SETTLE);
                marks(&log, b's')
            },
            peers_ended: &|| marks(&log, b'e'),
        };
        match verdict(|| case(&harness)) {
            Ok(()) => println!("  {name}: passes over the child-process runner"),
            Err(message) => {
                println!("  {name}: fails over the child-process runner ({message})");
                failing.push(*name);
            }
        }
    }
    failing
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|mode| mode == "peer") {
        peer(&args[2..]);
        return ExitCode::SUCCESS;
    }
    let Ok(exe) = std::env::current_exe() else {
        println!("the test's own path is unknown");
        return ExitCode::FAILURE;
    };
    let scratch =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("shipped-{}", std::process::id()));
    if std::fs::create_dir_all(&scratch).is_err() {
        println!("the scratch directory was refused");
        return ExitCode::FAILURE;
    }
    std::panic::set_hook(Box::new(|_| {}));
    let failing = cases(&exe, &scratch);
    println!(
        "{} of {} cases fail over the child-process runner: {failing:?}",
        failing.len(),
        CASES.len() + SIDES.len()
    );
    if failing == FAILING {
        ExitCode::SUCCESS
    } else {
        println!("expected to fail: {FAILING:?}");
        ExitCode::FAILURE
    }
}
