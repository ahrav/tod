//! `starts` measures the service's start and the `tod status`, `pause`, `resume` and `cancel` commands against
//! one root on disk.
//!
//! `starts made <directory>` creates `made-key`, `made-chain` and an executable `client` that prints the file
//! named by its last argument.
//! `starts serve <root> <client> <arrivals> <offset> <stop file>` runs `tod::serve::entry` over `root` on the
//! system clock. When `arrivals > 0`, the first wait appends `arrivals` deliveries through a second
//! `IntakeSpool` handle and returns `Woke::Again`. The next wait prints `starts: settled` and returns
//! `Woke::Done` once the stop file exists.
//! `starts drive` runs `starts serve` as a child process, ends each run by creating the stop file or by killing
//! the child, and times each start up to the `STARTED` line and each `tod` command that follows an end. A form is
//! `name` or `name:KEY=VALUE,KEY=VALUE`; `drive` sets each `KEY` in the environment of that form's children.
//! When `STARTS_WORDS` holds a form, each `tod` command runs under that form's environment.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, Permissions};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use host_wire::arrival;
use rcgen::{CertificateParams, KeyPair};
use tod::serve::host::HostFns;
use tod::serve::run::{Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, READ_DEADLINE, References, STARTED, setup};
use tod_intake_spool::IntakeSpool;

const DATA: &str = "var/tod/data";
const ABSENT: &str = "0123456789abcdef0123456789abcdef";

fn parameter(kind: &str, value: &str) -> String {
    let value = value.replace('\n', "\\n");
    format!("{{\"Parameter\":{{\"Type\":\"{kind}\",\"Value\":\"{value}\"}}}}\n")
}

fn made(dir: &Path) {
    let mut builder = DirBuilder::new();
    builder.mode(0o700).create(dir).expect("a new directory");
    let key = KeyPair::generate().expect("a key");
    let params = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let certificate = params.self_signed(&key).expect("a certificate");
    let sealed = parameter("SecureString", &key.serialize_pem());
    fs::write(dir.join("made-key"), sealed).expect("the key's answer");
    let plain = parameter("String", &certificate.pem());
    fs::write(dir.join("made-chain"), plain).expect("the chain's answer");
    let path = dir.join("client");
    let answers = dir.display();
    let script = format!(
        "#!/bin/sh\nfor name; do :; done\nwhile IFS= read -r line; do printf '%s\\n' \"$line\"; done < \
         \"{answers}/$name\"\n"
    );
    fs::write(&path, script).expect("the client's stand-in");
    fs::set_permissions(&path, Permissions::from_mode(0o700)).expect("an executable");
}

fn micros(began: Instant) -> u128 {
    began.elapsed().as_micros()
}

fn serve(root: &Path, client: &Path, arrivals: usize, offset: usize, stop: PathBuf) -> u8 {
    let began = Instant::now();
    let spool = root.join(DATA).join("spool");
    let (mut fed, mut settled) = (false, false);
    let paced: Arc<Mutex<(Option<Instant>, u128)>> = Arc::default();
    let (marks, waited) = (Arc::clone(&paced), Arc::clone(&paced));
    let mark = move || {
        let mut held = waited.lock().unwrap_or_else(PoisonError::into_inner);
        held.0 = Some(Instant::now());
        held.1
    };
    let wait: Wait = Box::new(move |_| {
        if !fed {
            fed = true;
            if arrivals > 0 {
                let producer = IntakeSpool::open(&spool).expect("a producer's handle");
                for place in 0..arrivals {
                    let appended = producer.append(&setup::source(), &arrival(offset + place));
                    appended.expect("the spool takes the arrival");
                }
                mark();
                return Woke::Again;
            }
        }
        if !settled {
            settled = true;
            println!("starts: settled {} {}", micros(began), mark());
        }
        while !stop.exists() {
            std::thread::sleep(Duration::from_micros(500));
        }
        Woke::Done
    });
    let host = Host {
        store_clock: Arc::new(tod_store_sqlite::system_clock),
        wait,
        wake: Arc::new(|| {}),
        stops: Arc::new(move |stop| {
            if let Stop::Stepped(_) = stop {
                let mut held = marks.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(since) = held.0 {
                    held.1 = held.1.max(since.elapsed().as_micros());
                    held.0 = Some(Instant::now());
                }
            }
        }),
        fns: HostFns::system(),
        read_deadline: READ_DEADLINE,
        read_wait: Box::new(|ended, deadline| ended.within(deadline)),
    };
    let references = References {
        key: Some("made-key".to_owned()),
        chain: Some("made-chain".to_owned()),
        anchor: None,
    };
    let words = "--mode shadow --port 0 --destination private --region made";
    let words: Vec<OsString> = words.split(' ').map(OsString::from).collect();
    tod::serve::entry(words, root, host, references, client)
}

fn device(name: &str) -> (u64, u64) {
    let text = fs::read_to_string(format!("/sys/block/{name}/stat")).unwrap_or_default();
    let cells: Vec<u64> = text
        .split_whitespace()
        .filter_map(|cell| cell.parse().ok())
        .collect();
    let cell = |at: usize| cells.get(at).copied().unwrap_or(0);
    (cell(4), cell(6))
}

fn logs(data: &Path) -> String {
    let mut found = Vec::new();
    for part in ["records", "spool", "blobs"] {
        let Ok(listing) = fs::read_dir(data.join(part)) else {
            continue;
        };
        for entry in listing.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with("-wal") {
                let length = entry.metadata().map_or(0, |held| held.len());
                found.push(format!("{part}/{name}={length}"));
            }
        }
    }
    found.sort();
    found.join(",")
}

struct Play<'a> {
    tod: &'a Path,
    client: &'a Path,
    root: PathBuf,
    stop: PathBuf,
    form: &'a str,
    envs: Vec<(String, String)>,
    word_envs: Vec<(String, String)>,
    end: &'a str,
    round: usize,
    arrivals: usize,
    device: &'a str,
    lives: usize,
}

impl Play<'_> {
    fn row(&self, what: &str, micros: u128, exit: Option<i32>, wrote: (u64, u64), text: &str) {
        let exit = exit.map_or_else(|| "none".to_owned(), |code| code.to_string());
        let text = text.replace('\t', " ").replace('\n', "\\n");
        println!(
            "row\t{}\t{}\t{}\t{what}\t{micros}\t{exit}\t{}\t{}\t{text}",
            self.form, self.end, self.round, wrote.0, wrote.1
        );
    }

    fn life(&mut self, what: &str) {
        self.lives += 1;
        let offset = self.round * 100_000 + self.lives * 1_000;
        let exe = std::env::current_exe().expect("this program's path");
        let before = device(self.device);
        let began = Instant::now();
        let mut command = Command::new(exe);
        command
            .arg("serve")
            .arg(&self.root)
            .arg(self.client)
            .arg(self.arrivals.to_string())
            .arg(offset.to_string())
            .arg(&self.stop)
            .envs(
                self.envs
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str())),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = command.spawn().expect("the service's process starts");
        let out = child.stdout.take().expect("the child's standard output");
        let (mut started, mut settled, mut wrote) = (None, None, (0, 0));
        let mut longest = None;
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.starts_with(STARTED) {
                started = Some(micros(began));
                let after = device(self.device);
                wrote = (after.0 - before.0, after.1 - before.1);
            }
            if line.starts_with("starts: settled") {
                settled = Some(micros(began));
                longest = line
                    .split(' ')
                    .nth(3)
                    .and_then(|cell| cell.parse::<u128>().ok());
                break;
            }
        }
        let data = self.root.join(DATA);
        let exit = self.finish(&mut child, started.is_some() && settled.is_some());
        match (started, settled) {
            (Some(started), Some(settled)) => {
                self.row(what, started, exit, wrote, "");
                let after = device(self.device);
                let worked = (after.0 - before.0 - wrote.0, after.1 - before.1 - wrote.1);
                self.row("life-work", settled - started, exit, worked, &logs(&data));
                if let Some(longest) = longest {
                    self.row("life-longest-step", longest, exit, (0, 0), "");
                }
            }
            _ => {
                let found = "the start line or the settled line is absent";
                self.row(what, micros(began), exit, wrote, found);
            }
        }
    }

    fn finish(&self, child: &mut Child, live: bool) -> Option<i32> {
        if live && self.end == "kill" {
            child.kill().expect("the kill reaches the child");
        } else {
            fs::write(&self.stop, b"").expect("the stop file");
        }
        let status = child.wait().expect("the child's status");
        let _ = fs::remove_file(&self.stop);
        status.code()
    }

    fn word(&self, what: &str, word: &str) {
        let data = self.root.join(DATA);
        let held = logs(&data);
        let before = device(self.device);
        let began = Instant::now();
        let mut command = Command::new(self.tod);
        command.arg(word).arg(&data);
        command.envs(
            self.word_envs
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_str())),
        );
        if word == "cancel" {
            command.arg(ABSENT);
        }
        let output = command.output().expect("the command runs");
        let taken = micros(began);
        let after = device(self.device);
        let wrote = (after.0 - before.0, after.1 - before.1);
        let out = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        let text = format!("logs before [{held}] stdout [{out}] stderr [{err}]");
        self.row(what, taken, output.status.code(), wrote, &text);
    }

    fn round(&mut self) {
        let first = if self.round == 1 {
            "start-first"
        } else {
            "start-behind-word"
        };
        self.life(first);
        self.life("start-behind-end");
        self.word("status", "status");
        self.word("status-again", "status");
        self.life("start-behind-word");
        self.word("pause", "pause");
        self.life("start-paused");
        self.word("resume", "resume");
        self.life("start-behind-word");
        self.word("cancel", "cancel");
    }
}

struct Set<'a> {
    tod: &'a Path,
    base: &'a Path,
    client: &'a Path,
    rounds: usize,
    arrivals: usize,
    device: &'a str,
}

fn parsed(spec: &str) -> (&str, Vec<(String, String)>) {
    let (name, rest) = spec.split_once(':').unwrap_or((spec, ""));
    let pairs = rest.split(',').filter_map(|pair| pair.split_once('='));
    let envs = pairs.map(|(key, value)| (key.to_owned(), value.to_owned()));
    (name, envs.collect())
}

fn drive(set: &Set<'_>, forms: &[String]) {
    for round in 1..=set.rounds {
        for spec in forms {
            let (form, envs) = parsed(spec);
            let words = std::env::var("STARTS_WORDS").ok();
            let word_envs = words
                .as_deref()
                .map_or_else(|| envs.clone(), |spec| parsed(spec).1);
            for end in ["stop", "kill"] {
                let root = set.base.join(format!("{form}-{end}"));
                if round == 1 {
                    let mut builder = DirBuilder::new();
                    builder.mode(0o700).create(&root).expect("a new root");
                }
                let mut play = Play {
                    tod: set.tod,
                    client: set.client,
                    root,
                    stop: set.base.join(format!("{form}-{end}.stop")),
                    form,
                    envs: envs.clone(),
                    word_envs: word_envs.clone(),
                    end,
                    round,
                    arrivals: set.arrivals,
                    device: set.device,
                    lives: 0,
                };
                play.round();
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |at: usize| args.get(at).and_then(|text| text.parse::<usize>().ok());
    match args.first().map(String::as_str) {
        Some("made") if args.len() == 2 => made(Path::new(&args[1])),
        Some("serve") if args.len() == 6 => {
            let (arrivals, offset) = (number(3).unwrap_or(0), number(4).unwrap_or(0));
            let (root, client) = (Path::new(&args[1]), Path::new(&args[2]));
            let status = serve(root, client, arrivals, offset, PathBuf::from(&args[5]));
            std::process::exit(i32::from(status));
        }
        Some("drive") if args.len() >= 8 => {
            let set = Set {
                tod: Path::new(&args[1]),
                base: Path::new(&args[2]),
                client: Path::new(&args[3]),
                rounds: number(4).unwrap_or(1),
                arrivals: number(5).unwrap_or(0),
                device: &args[6],
            };
            drive(&set, &args[7..]);
        }
        _ => {
            eprintln!(
                "starts made <directory>\nstarts serve <root> <client> <arrivals> <offset> <stop file>\nstarts drive <tod binary> <base directory> <client> <rounds> <arrivals> <block device name> <form>...\na form: name or name:KEY=VALUE,KEY=VALUE"
            );
            std::process::exit(2);
        }
    }
}
