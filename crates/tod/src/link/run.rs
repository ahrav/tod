use std::convert::Infallible;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use super::{DOCUMENT_MAX, TurnEnd, acp, http, write_end};
use crate::cli::Link;
use crate::operator::Exit;
use crate::serve::setup::SINK_FLAGS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unstarted {
    OutsideTest,
    Prompt,
    Listener,
    Program,
}

impl Unstarted {
    #[must_use]
    pub const fn line(self) -> &'static str {
        match self {
            Self::OutsideTest => "tod link: no session runs outside a test",
            Self::Prompt => "tod link: the prompt did not read",
            Self::Listener => "tod link: the listener did not bind",
            Self::Program => "tod link: the program did not start",
        }
    }
}

pub fn run(link: Link, test: bool) -> Result<Infallible, Unstarted> {
    if !test {
        return Err(Unstarted::OutsideTest);
    }
    let prompt = fs::read_to_string(link.session.join("prompt.md"));
    let prompt = prompt.map_err(|_| Unstarted::Prompt)?;
    let (listener, port) = http::link_listener().map_err(|_| Unstarted::Listener)?;
    let output = io::stdout().as_fd().try_clone_to_owned();
    let output = output.map_err(|_| Unstarted::Program)?;
    let mut program = started(&link, port).map_err(|_| Unstarted::Program)?;
    let mut input = program.stdin.take().expect("a piped input");
    let lines = program.stdout.take().expect("a piped output");
    let session = Arc::new(Session {
        output: Mutex::new(File::from(output)),
        program: Mutex::new(Some(program)),
        place: link.place,
    });
    let (serving, reading) = (Arc::clone(&session), Arc::clone(&session));
    let serves = thread::Builder::new().spawn(move || {
        let outside = move || reading.end_from_outside();
        let _ = http::serve(&listener, io::stdin(), &serving.output, outside);
        serving.end_by_turn(TurnEnd::Failed, None);
    });
    let mut lines = BufReader::new(lines);
    let end = serves.map_or(TurnEnd::Failed, |_| {
        acp::turn(&mut lines, &mut input, &session.place, &prompt)
    });
    session.end_by_turn(end, Some(input))
}

fn started(link: &Link, port: u16) -> io::Result<Child> {
    let port = port.to_string();
    let ported = |text: &String| text.replace("{port}", &port);
    let pairs = link.pairs.iter();
    // With the default action an exited program keeps its process id until `wait`, so `kill` reaches it alone.
    tod_host_os::sigchld::restore_default()?;
    Command::new(&link.program)
        .args(link.words.iter().map(ported))
        .env_clear()
        .envs(pairs.map(|(name, value)| (name, ported(value))))
        .current_dir(&link.place)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

/// `output` bypasses Rust's stdout buffer.
struct Session {
    output: Mutex<File>,
    program: Mutex<Option<Child>>,
    place: PathBuf,
}

impl Session {
    fn end_by_turn(&self, end: TurnEnd, input: Option<ChildStdin>) -> ! {
        // The guard lives until `process::exit`, so the end frame is the last frame.
        let mut output = self.output.lock().unwrap_or_else(PoisonError::into_inner);
        drop(input);
        let mut held = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        // If `kill` fails and the child keeps running, `wait` would block until the child exits.
        let ended = held
            .take_if(|program| program.kill().is_ok() || !matches!(program.try_wait(), Ok(None)));
        // `end_from_outside` takes this lock while `wait` or `write_end` can block.
        drop(held);
        let end = ended.map_or(TurnEnd::Failed, |mut program| {
            let _ = program.wait();
            end
        });
        let document = match end {
            TurnEnd::Failed => None,
            _ => result(&self.place),
        };
        let written = write_end(&mut *output, end, &document.unwrap_or_default());
        process::exit(written.map_or(Exit::Failed, |()| Exit::Ran) as i32)
    }

    /// If `end_from_outside` acquires `self.program` first, it holds the lock until `process::exit`, preventing
    /// `end_by_turn` from reaching `write_end`.
    fn end_from_outside(&self) -> ! {
        let mut held = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = held.as_mut().map(Child::kill);
        process::exit(Exit::Failed as i32)
    }
}

pub fn result(place: &Path) -> Option<Vec<u8>> {
    const BOUND: u64 = DOCUMENT_MAX as u64;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(SINK_FLAGS?)
        .open(place.join("result.json"))
        .ok()?;
    let found = file.metadata().ok()?;
    if !found.is_file() || !(1..=BOUND).contains(&found.len()) {
        return None;
    }
    let mut document = Vec::new();
    file.take(BOUND + 1).read_to_end(&mut document).ok()?;
    (1..=DOCUMENT_MAX)
        .contains(&document.len())
        .then_some(document)
}
