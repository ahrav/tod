//! The tests evaluate candidate checks for sole ownership of a store's file at startup while another
//! process holds the file through the engine.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const EXE: &str = env!("CARGO_BIN_EXE_tod-solehold");
const CANDIDATES: [&str; 9] = [
    "empty-log",
    "exclusive",
    "quiescent",
    "locks",
    "locks-ofd",
    "query",
    "directory",
    "lease",
    "lease-locks",
];

static MADE: AtomicU32 = AtomicU32::new(0);

fn scratch(case: &str) -> PathBuf {
    let count = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("sole-hold-{case}-{}-{count}", std::process::id());
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let mut builder = fs::DirBuilder::new();
    builder
        .mode(0o700)
        .create(&dir)
        .expect("a new scratch directory");
    dir
}

struct Part {
    child: Child,
    input: Option<ChildStdin>,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Part {
    fn start(args: &[&str], wait_ms: u32) -> Self {
        let mut command = Command::new(EXE);
        command
            .args(args)
            .env("SOLEHOLD_BUSY_MS", wait_ms.to_string());
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().expect("start the binary");
        let output = BufReader::new(child.stdout.take().expect("the output's pipe"));
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in output.lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let input = child.stdin.take();
        Self {
            child,
            input,
            lines,
            seen: Vec::new(),
        }
    }

    fn line(&mut self, word: &str, within: Duration) -> Option<String> {
        if let Some(found) = self.seen.iter().find(|line| line.starts_with(word)) {
            return Some(found.clone());
        }
        let until = std::time::Instant::now() + within;
        while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
            let Ok(line) = self.lines.recv_timeout(left) else {
                break;
            };
            self.seen.push(line.clone());
            if line.starts_with(word) {
                return Some(line);
            }
        }
        None
    }

    fn tell(&mut self, line: &str) {
        let input = self.input.as_mut().expect("the input's pipe");
        writeln!(input, "{line}")
            .and_then(|()| input.flush())
            .expect("write a line");
    }

    fn kill(mut self) {
        self.child.kill().expect("kill the process");
        self.child.wait().expect("the killed process's status");
    }

    fn end(mut self) -> (Option<i32>, Vec<String>) {
        drop(self.input.take());
        let status = self.child.wait().expect("the process's status");
        while let Ok(line) = self.lines.recv_timeout(Duration::from_secs(5)) {
            self.seen.push(line);
        }
        (status.code(), self.seen)
    }
}

const WAIT: Duration = Duration::from_secs(20);

/// `fixture` makes a store under a new directory through its adapter with 40 puts and returns the
/// directory and the main file. With `killed` the writer ends by a kill, so the log keeps its frames;
/// without it the writer closes its handle.
fn fixture(store: &str, case: &str, killed: bool) -> (PathBuf, PathBuf) {
    let dir = scratch(case);
    let text = dir.to_string_lossy().into_owned();
    let mut maker = Part::start(&["make", store, &text, "40"], 0);
    let file = maker.line("FILE ", WAIT).expect("the maker's file");
    maker.line("READY", WAIT).expect("the maker's puts");
    if killed {
        maker.kill();
    } else {
        assert_eq!(maker.end().0, Some(0), "the maker closes its handle");
    }
    (dir, PathBuf::from(file.trim_start_matches("FILE ")))
}

fn log_bytes(main: &Path) -> u64 {
    let mut name = main.as_os_str().to_owned();
    name.push("-wal");
    fs::metadata(name).map_or(0, |found| found.len())
}

/// The second process of a row: no process, a live one in a state, or one that ended.
fn second(main: &Path, state: &str) -> Option<Part> {
    let file = main.to_string_lossy().into_owned();
    let start = |state: &str| {
        let mut holder = Part::start(&["holder", &file, state], 0);
        holder
            .line("READY", WAIT)
            .expect("the holder reaches its state");
        holder
    };
    match state {
        "none" | "self" => None,
        "killed" => {
            start("wrote").kill();
            None
        }
        "idle-killed" => {
            start("idle").kill();
            None
        }
        "quit" => {
            let mut holder = start("wrote");
            holder.tell("quit");
            holder.line("CLOSED", WAIT).expect("the holder closes");
            holder.end();
            None
        }
        live => Some(start(live)),
    }
}

struct Row {
    pass: bool,
    detail: String,
    log: u64,
    nanos: u64,
}

/// `row` runs one candidate over a new store in one state of a second process.
fn row(store: &str, candidate: &str, state: &str, killed: bool) -> Row {
    let (dir, main) = fixture(store, &format!("{store}-{candidate}-{state}"), killed);
    let holder = second(&main, state);
    let log = log_bytes(&main);
    let file = main.to_string_lossy().into_owned();
    let mut args = vec!["prove", candidate, &file];
    if state == "self" {
        args.push("--self");
    }
    let mut prover = Part::start(&args, 0);
    let proof = prover.line("PROOF ", WAIT).expect("the proof's line");
    let (status, _) = prover.end();
    if let Some(holder) = holder {
        holder.kill();
    }
    let pass = proof.starts_with("PROOF pass");
    assert_eq!(status, Some(if pass { 0 } else { 3 }), "{proof}");
    let detail = proof.splitn(5, ' ').nth(4).unwrap_or_default().to_owned();
    let nanos = proof
        .split_whitespace()
        .find_map(|word| word.strip_prefix("ns="));
    let nanos = nanos.and_then(|text| text.parse().ok()).unwrap_or(0);
    fs::remove_dir_all(&dir).expect("remove the row's directory");
    Row {
        pass,
        detail,
        log,
        nanos,
    }
}

fn runs() -> u32 {
    let given = std::env::var("SOLEHOLD_RUNS").ok();
    given.and_then(|text| text.parse().ok()).unwrap_or(1)
}

fn note(line: &str) {
    println!("{line}");
    if let Some(path) = std::env::var_os("SOLEHOLD_TABLE") {
        let file = fs::OpenOptions::new().append(true).create(true).open(path);
        let row = format!("{line}\n");
        file.expect("open the table")
            .write_all(row.as_bytes())
            .expect("write a row");
    }
}

/// The states of a second process over a log that holds frames, then the two states over a store whose
/// writer closed its handle.
const STATES: [(&str, bool); 15] = [
    ("none", true),
    ("reader", true),
    ("unread", true),
    ("idle", true),
    ("read", true),
    ("write", true),
    ("exclusive", true),
    ("unlocked", true),
    ("unlocked-both", true),
    ("killed", true),
    ("quit", true),
    ("self", true),
    ("none", false),
    ("idle", false),
    ("idle-killed", false),
];

/// Every `records`, `blobs`, and `spool` run must match the same expected verdict for a given `candidate`,
/// second-process `state`, and `killed` value.
fn passes(candidate: &str, state: &str, killed: bool) -> bool {
    let ended = matches!(state, "none" | "killed" | "quit" | "idle-killed");
    let unseen = matches!(state, "reader" | "unread" | "unlocked-both");
    match candidate {
        "empty-log" => state == "idle-killed",
        "exclusive" => ended || unseen || state == "unlocked",
        "quiescent" => ended || unseen || state == "unlocked" || (state == "idle" && !killed),
        "locks" | "query" => ended || unseen || state == "self",
        "locks-ofd" => ended || unseen,
        "directory" => true,
        _ => ended,
    }
}

fn sweep(store: &str) {
    for (state, killed) in STATES {
        for candidate in CANDIDATES {
            for run in 0..runs() {
                let found = row(store, candidate, state, killed);
                let verdict = if found.pass { "pass" } else { "refuse" };
                let writer = if killed { "killed" } else { "closed" };
                note(&format!(
                    "ROW\t{store}\t{writer}\t{state}\t{candidate}\t{run}\t{verdict}\t{}\t{}\t{}",
                    found.log, found.detail, found.nanos
                ));
                assert_eq!(
                    found.pass,
                    passes(candidate, state, killed),
                    "{candidate} over {store}, writer {writer}, second process {state}: {}",
                    found.detail
                );
            }
        }
    }
}

#[test]
fn the_candidates_over_the_record_store() {
    sweep("records");
}

#[test]
fn the_candidates_over_a_blob_compartment() {
    sweep("blobs");
}

#[test]
fn the_candidates_over_the_spool() {
    sweep("spool");
}

fn stamp(line: &str) -> u128 {
    let word = line
        .split_whitespace()
        .find_map(|word| word.strip_prefix("t="));
    word.and_then(|text| text.parse().ok()).unwrap_or(0)
}

fn reached(gate: &Path, stage: &str) {
    let mut name = gate.as_os_str().to_owned();
    name.push(format!(".{stage}"));
    let until = std::time::Instant::now() + WAIT;
    while !Path::new(&name).exists() {
        assert!(
            std::time::Instant::now() < until,
            "the prover reaches {stage}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn release(gate: &Path, stage: &str) {
    let mut name = gate.as_os_str().to_owned();
    name.push(format!(".{stage}.go"));
    fs::write(name, b"").expect("write the gate's file");
}

/// `window` starts a second process between the proof's answer and the advice. The second process opens
/// the file and runs its first read with a busy timeout of twenty seconds. The answer names where that
/// read ended: ahead of the advice, between the release of the proof's hold and the store's open, behind
/// the store's open, or refused.
fn window(store: &str, candidate: &str, hold: &str, through: bool) -> String {
    let (dir, main) = fixture(store, &format!("{store}-{candidate}-window"), true);
    let (file, root) = (
        main.to_string_lossy().into_owned(),
        dir.to_string_lossy().into_owned(),
    );
    let gate = dir.join("gate");
    let gate_text = gate.to_string_lossy().into_owned();
    let mut args = vec![
        "prove", candidate, &file, "--gate", &gate_text, "--open", store, &root,
    ];
    args.extend(["--hold", hold]);
    if through {
        args.push("--through");
    }
    let mut prover = Part::start(&args, 0);
    let proof = prover.line("PROOF ", WAIT).expect("the proof's line");
    assert!(proof.starts_with("PROOF pass"), "{proof}");
    reached(&gate, "proved");
    let mut holder = Part::start(&["holder", &file, "idle"], 20_000);
    let held = hold == "all" && candidate != "directory";
    let early = holder.line(
        "RE",
        if held {
            Duration::from_millis(300)
        } else {
            WAIT
        },
    );
    assert_eq!(
        early.is_none(),
        held,
        "{candidate} with hold {hold}: {early:?}"
    );
    release(&gate, "proved");
    let advised = stamp(&prover.line("ADVISED", WAIT).expect("the advice"));
    reached(&gate, "advised");
    release(&gate, "advised");
    let released = stamp(&prover.line("RELEASED", WAIT).expect("the release"));
    let opened = prover.line("OPEN ", WAIT).expect("the store's open");
    let ready = early
        .or_else(|| holder.line("RE", WAIT))
        .expect("the second process's read");
    let at: u128 = ready
        .split_whitespace()
        .nth(1)
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    let place = if ready.starts_with("REFUSED") {
        "refused"
    } else if at < advised {
        "ahead-of-the-advice"
    } else if at < released {
        "under-the-hold"
    } else if !opened.starts_with("OPEN ok") || at < stamp(&opened) {
        "between-release-and-open"
    } else {
        "behind-the-open"
    };
    let store_open = opened
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_owned();
    if opened.starts_with("OPEN ok") {
        reached(&gate, "opened");
        release(&gate, "opened");
    }
    let (_, lines) = prover.end();
    holder.kill();
    let handed = lines.iter().any(|line| line.starts_with("HANDED"));
    let ahead = place == "ahead-of-the-advice";
    let behind = matches!(place, "between-release-and-open" | "behind-the-open");
    assert!(
        if held { behind } else { ahead },
        "{candidate} with hold {hold}: {place}"
    );
    fs::remove_dir_all(&dir).expect("remove the row's directory");
    format!("{place}\topen={store_open}\thanded={handed}")
}

const WINDOWS: [(&str, &str, bool); 13] = [
    ("exclusive", "none", false),
    ("exclusive", "all", false),
    ("quiescent", "none", false),
    ("quiescent", "files", false),
    ("quiescent", "all", false),
    ("locks", "none", false),
    ("locks", "all", false),
    ("locks", "all", true),
    ("locks-ofd", "none", false),
    ("locks-ofd", "all", false),
    ("lease", "all", false),
    ("lease-locks", "all", true),
    ("directory", "all", false),
];

fn windows(store: &str) {
    for (candidate, hold, through) in WINDOWS {
        for run in 0..runs() {
            let found = window(store, candidate, hold, through);
            note(&format!(
                "WINDOW\t{store}\t{candidate}\t{hold}\t{through}\t{run}\t{found}"
            ));
        }
    }
}

#[test]
fn a_second_open_between_the_proof_and_the_advice_over_the_record_store() {
    windows("records");
}

#[test]
fn a_second_open_between_the_proof_and_the_advice_over_a_blob_compartment() {
    windows("blobs");
}

#[test]
fn a_second_open_between_the_proof_and_the_advice_over_the_spool() {
    windows("spool");
}
