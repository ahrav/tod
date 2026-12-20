use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use retrieval_wire::gate::kernel::LEASES;
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::live::{Lay, set};
use tod_store_sqlite::FILE_NAME;

use crate::child;

pub const EPOCH: &str = "epoch.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Death {
    Lives,
    At(String),
    Drawn(Duration),
}

#[derive(Debug, Default)]
pub struct Play {
    pub marks: Vec<String>,
    pub span: Option<Duration>,
    pub out: Vec<u8>,
    pub signal: Option<i32>,
    pub code: Option<i32>,
    pub found: Vec<String>,
    pub next_error: String,
    pub hits: usize,
    pub files: Vec<String>,
}

pub fn stand(lay: Lay) -> &'static str {
    if lay.home { "at home" } else { "apart" }
}

fn args(dir: &Path, lay: Lay) -> [String; 4] {
    [
        dir.display().to_string(),
        lay.kept.to_string(),
        stand(lay).to_owned(),
        lay.pause_micros.to_string(),
    ]
}

fn hits(dir: &Path, contents: &[String], files: &mut Vec<String>) -> usize {
    let mut hits = 0;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    for entry in entries.flatten() {
        files.push(entry.file_name().to_string_lossy().into_owned());
        let bytes = std::fs::read(entry.path()).unwrap_or_default();
        for content in contents.iter().filter(|content| !content.is_empty()) {
            let found = bytes
                .windows(content.len())
                .any(|window| window == content.as_bytes());
            hits += usize::from(found);
        }
    }
    files.sort();
    hits
}

fn clear(dir: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(dir.join(format!("{FILE_NAME}{suffix}")));
    }
    let _ = std::fs::remove_file(dir.join(LEASES));
    let _ = std::fs::remove_file(dir.join(EPOCH));
    let _ = std::fs::remove_dir(dir);
}

pub fn play(dir: &Path, lay: Lay, death: &Death, same: bool, contents: &[String]) -> Play {
    let who = if same { "same" } else { "peer" };
    play_as(dir, lay, death, who, contents)
}

fn wall_millis() -> u128 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis())
}

pub fn play_as(dir: &Path, lay: Lay, death: &Death, who: &str, contents: &[String]) -> Play {
    drop(set(lay, &Store::Kept(dir.to_path_buf()), &child::ports()));
    let _ = std::fs::write(dir.join(EPOCH), wall_millis().to_string());
    let exe = std::env::current_exe().expect("the program's own path");
    let halt = match death {
        Death::At(place) => place.clone(),
        _ => "-".to_owned(),
    };
    let mut caller = Command::new(&exe)
        .arg("caller")
        .args(args(dir, lay))
        .arg(halt)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the caller starts");
    let errors = caller.stderr.take().expect("the caller's standard error");
    let mut output = caller.stdout.take().expect("the caller's standard output");
    let (send, marks) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(errors).lines().map_while(Result::ok) {
            let _ = send.send((line, Instant::now()));
        }
    });
    let taker = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = output.read_to_end(&mut bytes);
        bytes
    });
    let mut made = Play::default();
    let (mut began, mut killed) = (None, false);
    while let Ok((line, at)) = marks.recv() {
        let place = line.strip_prefix("mark\t").unwrap_or(&line).to_owned();
        match place.as_str() {
            "start" => began = Some(at),
            "handed" => made.span = began.map(|began| at.duration_since(began)),
            _ => {}
        }
        let due = match death {
            Death::At(halt) => *halt == place,
            Death::Drawn(offset) if place == "start" => {
                while at.elapsed() < *offset {
                    std::hint::spin_loop();
                }
                true
            }
            _ => false,
        };
        made.marks.push(place);
        if due && !killed {
            let _ = caller.kill();
            killed = true;
        }
    }
    let status = caller.wait().expect("the caller ends");
    (made.signal, made.code) = (status.signal(), status.code());
    let _ = reader.join();
    made.out = taker.join().unwrap_or_default();
    let next = Command::new(&exe)
        .arg("next")
        .args(args(dir, lay))
        .arg(who)
        .output()
        .expect("the next holder starts");
    let text = String::from_utf8_lossy(&next.stdout);
    match text.lines().find(|line| line.starts_with("found\t")) {
        Some(line) if next.status.success() => {
            made.found = line.split('\t').map(str::to_owned).collect();
        }
        _ => {
            let errors = String::from_utf8_lossy(&next.stderr);
            made.next_error = errors.lines().last().unwrap_or("no line").to_owned();
        }
    }
    made.hits = hits(dir, contents, &mut made.files);
    clear(dir);
    made
}

#[derive(Debug, Default)]
pub struct Raced {
    pub marks: Vec<String>,
    pub stamps: Vec<Vec<String>>,
    pub out: Vec<u8>,
    pub loss: Vec<String>,
    pub row: Vec<String>,
    pub code: Option<i32>,
}

fn cells(line: &str) -> Vec<String> {
    line.trim_end().split('\t').map(str::to_owned).collect()
}

pub fn race(dir: &Path, lay: Lay, take: bool, lead: Duration, at: Duration) -> Raced {
    drop(set(lay, &Store::Kept(dir.to_path_buf()), &child::ports()));
    let exe = std::env::current_exe().expect("the program's own path");
    let mut loser = Command::new(&exe)
        .arg("loser")
        .args(args(dir, lay))
        .arg(if take { "take" } else { "cancel" })
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the second process starts");
    let answers = loser.stdout.take().expect("the second process's output");
    let mut answers = BufReader::new(answers);
    let mut line = String::new();
    let _ = answers.read_line(&mut line);
    let mut caller = Command::new(&exe)
        .arg("caller")
        .args(args(dir, lay))
        .arg("-")
        .env("DIED_STAMPS", "1")
        .env("DIED_WAIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the caller starts");
    let errors = caller.stderr.take().expect("the caller's standard error");
    let mut output = caller.stdout.take().expect("the caller's standard output");
    let (send, marks) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(errors).lines().map_while(Result::ok) {
            let _ = send.send((line, Instant::now()));
        }
    });
    let taker = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = output.read_to_end(&mut bytes);
        bytes
    });
    let mut made = Raced::default();
    let mut first = loser.stdin.take();
    let mut second = caller.stdin.take();
    let gap = if at < lead {
        lead - at
    } else {
        std::mem::swap(&mut first, &mut second);
        at - lead
    };
    while let Ok((line, _)) = marks.recv() {
        if let Some(stamp) = line.strip_prefix("stamp\t") {
            made.stamps.push(cells(stamp));
            continue;
        }
        let place = line.strip_prefix("mark\t").unwrap_or(&line).to_owned();
        if place == "ready" {
            let began = Instant::now();
            if let Some(mut pipe) = first.take() {
                let _ = pipe.write_all(b"go\n");
            }
            while began.elapsed() < gap {
                std::hint::spin_loop();
            }
            if let Some(mut pipe) = second.take() {
                let _ = pipe.write_all(b"go\n");
            }
        }
        made.marks.push(place);
    }
    made.code = caller.wait().expect("the caller ends").code();
    let _ = reader.join();
    made.out = taker.join().unwrap_or_default();
    drop((first, second));
    line.clear();
    let _ = answers.read_line(&mut line);
    made.loss = cells(&line);
    let _ = loser.wait();
    let found = Command::new(&exe)
        .arg("row")
        .args(args(dir, lay))
        .arg("-")
        .output()
        .expect("the row's reader starts");
    made.row = cells(&String::from_utf8_lossy(&found.stdout));
    clear(dir);
    made
}
