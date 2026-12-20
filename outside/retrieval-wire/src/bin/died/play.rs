use std::io::{BufRead, BufReader, Read};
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
