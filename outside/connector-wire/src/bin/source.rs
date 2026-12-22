use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use connector_wire::source::{Mode, Source};
use connector_wire::wire::{query_of, reply_text, unhex};

#[derive(Default)]
struct Served {
    source: Source,
    delay: AtomicU64,
    queries: AtomicU64,
    waiting: AtomicU64,
    holding: Mutex<(bool, Option<String>)>,
    released: Condvar,
}

impl Served {
    fn held(&self, all: bool, name: Option<String>) {
        *self.holding.lock().unwrap_or_else(PoisonError::into_inner) = (all, name);
        self.released.notify_all();
    }

    fn answer(&self, words: &[&str]) -> Option<String> {
        let number = |text: &str| text.parse::<u64>().ok();
        let ok = || Some(String::from("ok\n"));
        match words {
            ["query", rest @ ..] => {
                let query = query_of(rest)?;
                self.queries.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(self.delay.load(Ordering::SeqCst)));
                self.waiting.fetch_add(1, Ordering::SeqCst);
                let mut holding = self.holding.lock().unwrap_or_else(PoisonError::into_inner);
                while holding.0 || holding.1.as_deref() == Some(query.name.as_str()) {
                    let waited = self.released.wait(holding);
                    holding = waited.unwrap_or_else(PoisonError::into_inner);
                }
                drop(holding);
                self.waiting.fetch_sub(1, Ordering::SeqCst);
                Some(reply_text(&self.source.ask(&query)))
            }
            ["write", name, at, body] => {
                let name = String::from_utf8(unhex(name)?).ok()?;
                self.source.write(&name, number(at)?, unhex(body)?);
                ok()
            }
            ["mode", word] => {
                let mode = match *word {
                    "up" => Mode::Up,
                    "refuses" => Mode::Refuses,
                    "down" => Mode::Down,
                    "garbled" => Mode::Garbled,
                    "cut" => Mode::Cut,
                    "lagging" => Mode::Lagging,
                    "cutlagging" => Mode::CutAndLagging,
                    _ => return None,
                };
                self.source.set(mode);
                ok()
            }
            ["delay", millis] => {
                self.delay.store(number(millis)?, Ordering::SeqCst);
                ok()
            }
            ["hold"] => {
                self.held(true, None);
                ok()
            }
            ["holdname", name] => {
                let name = String::from_utf8(unhex(name)?).ok()?;
                self.held(false, Some(name));
                ok()
            }
            ["release"] => {
                self.held(false, None);
                ok()
            }
            ["waiting"] => Some(format!("{}\n", self.waiting.load(Ordering::SeqCst))),
            ["queries"] => Some(format!("{}\n", self.queries.load(Ordering::SeqCst))),
            _ => None,
        }
    }
}

fn serve(served: &Served, stream: UnixStream) {
    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let words: Vec<&str> = line.trim_end().split(' ').collect();
    let stop = words == ["stop"];
    let reply = if stop {
        Some(String::from("ok\n"))
    } else {
        served.answer(&words)
    };
    let reply = reply.unwrap_or_else(|| String::from("garbled\n"));
    let _ = reader.get_mut().write_all(reply.as_bytes());
    drop(reader);
    if stop {
        std::process::exit(0);
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("the socket's path");
    let listener = UnixListener::bind(&path).expect("the socket binds");
    let served = Arc::new(Served::default());
    for stream in listener.incoming().flatten() {
        let served = served.clone();
        std::thread::spawn(move || serve(&served, stream));
    }
}
