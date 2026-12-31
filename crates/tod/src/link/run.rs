use std::convert::Infallible;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{self, Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use super::{DOCUMENT_MAX, TurnEnd, acp, http, names, read_answer, write_end, write_names};
use crate::cli::Link;
use crate::operator::Exit;
use crate::serve::setup::SINK_FLAGS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unstarted {
    Processes,
    Capability,
    Unadmitted,
    Prompt,
    Listener,
    Program,
}

impl Unstarted {
    #[must_use]
    pub const fn line(self) -> &'static str {
        match self {
            Self::Processes => "tod link: /proc did not read as the link's own process table",
            Self::Capability => "tod link: the link holds a capability",
            Self::Unadmitted => "tod link: the peer admitted no session",
            Self::Prompt => "tod link: the prompt did not read",
            Self::Listener => "tod link: the listener did not bind",
            Self::Program => "tod link: the program did not start",
        }
    }
}

pub fn run(link: Link, test: bool) -> Result<Infallible, Unstarted> {
    // Security boundary: a library caller may pass `true`, and only `test-no-unit` lets `test` skip `admitted`.
    let test = cfg!(feature = "test-no-unit") && test;
    if !test {
        let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
        admitted(&status, &mut io::stdout(), &mut io::stdin())?;
    }
    let prompt = fs::read_to_string(link.session.join("prompt.md"));
    let prompt = prompt.map_err(|_| Unstarted::Prompt)?;
    let (listener, port) = http::link_listener(link.port).map_err(|_| Unstarted::Listener)?;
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
    let limit = link.limit;
    let serves = thread::Builder::new().spawn(move || {
        let accept = || listener.accept().map(|(stream, _)| stream);
        let outside = move || reading.end_from_outside();
        let _ = http::serve_within(limit, accept, io::stdin(), &serving.output, outside);
        serving.end_by_turn(TurnEnd::Failed, None);
    });
    let mut lines = BufReader::new(lines);
    let end = serves.map_or(TurnEnd::Failed, |_| {
        acp::turn(&mut lines, &mut input, &session.place, &prompt)
    });
    session.end_by_turn(end, Some(input))
}

fn admitted(status: &str, output: &mut impl Write, input: &mut impl Read) -> Result<(), Unstarted> {
    if !names::own_table(status) {
        return Err(Unstarted::Processes);
    }
    if !names::no_capability(status) {
        return Err(Unstarted::Capability);
    }
    let reported = names::own().and_then(|own| write_names(output, &own));
    if reported.is_ok() && read_answer(input).is_ok_and(|answer| answer.is_empty()) {
        return Ok(());
    }
    Err(Unstarted::Unadmitted)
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
        let output = self.output.lock().unwrap_or_else(PoisonError::into_inner);
        drop(input);
        let mut held = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        // A refused kill permits a blocking wait only when the status probe has already reaped the child.
        let ended = held
            .take_if(|program| program.kill().is_ok() || matches!(program.try_wait(), Ok(Some(_))));
        // `end_from_outside` takes this lock while `wait` or `write_end` can block.
        drop(held);
        let end = match ended {
            Some(mut program) => program.wait().map_or(TurnEnd::Failed, |_| end),
            None => TurnEnd::Failed,
        };
        let document = match end {
            TurnEnd::Failed => None,
            _ => result(&self.place),
        };
        self.publish(
            output,
            end,
            document.as_deref().unwrap_or_default(),
            |status| process::exit(status as i32),
        )
    }

    fn publish<T>(
        &self,
        mut output: MutexGuard<'_, File>,
        end: TurnEnd,
        document: &[u8],
        exit: impl FnOnce(Exit) -> T,
    ) -> T {
        let status = |written: io::Result<()>| written.map_or(Exit::Failed, |()| Exit::Ran);
        let Ok(metadata) = output.metadata() else {
            return exit(Exit::Failed);
        };
        if !metadata.file_type().is_fifo() {
            return exit(status(write_end(&mut *output, end, document)));
        }
        let Ok(last) = super::frame::write_end_prefix(&mut *output, end, document) else {
            return exit(Exit::Failed);
        };
        if tod_host_os::nowait::wait_writable(output.as_fd()).is_err() {
            return exit(Exit::Failed);
        }
        let _terminal = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        let written = output.write_all(&[last]);
        exit(status(written))
    }

    fn end_from_outside(&self) -> ! {
        let mut held = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = held.as_mut().map(Child::kill);
        process::exit(Exit::Failed as i32)
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "run/admission_tests.rs"]
mod admission_tests;

#[cfg(all(test, target_os = "linux"))]
#[path = "run/terminal_tests.rs"]
mod terminal_tests;

pub fn result(place: &Path) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(SINK_FLAGS?)
        .open(place.join("result.json"))
        .ok()?;
    let found = file.metadata().ok()?;
    if !found.is_file() {
        return None;
    }
    read_document(file, found.len())
}

fn read_document(input: impl Read, observed_len: u64) -> Option<Vec<u8>> {
    const BOUND: u64 = DOCUMENT_MAX as u64;
    if !(1..=BOUND).contains(&observed_len) {
        return None;
    }
    let mut document = Vec::new();
    input.take(BOUND + 1).read_to_end(&mut document).ok()?;
    (1..=DOCUMENT_MAX)
        .contains(&document.len())
        .then_some(document)
}

#[cfg(test)]
mod result_tests {
    use super::*;

    #[test]
    fn growth_after_metadata_reads_only_one_byte_past_the_bound() {
        let bytes = vec![b'd'; DOCUMENT_MAX + 2];
        let mut remaining = bytes.as_slice();
        assert!(
            read_document(&mut remaining, DOCUMENT_MAX as u64).is_none(),
            "a growing document must not return a truncated prefix"
        );
        assert_eq!(remaining, b"d", "one byte remains unread");
    }

    #[test]
    fn rejected_metadata_leaves_the_reader_untouched() {
        for observed_len in [0, DOCUMENT_MAX as u64 + 1] {
            let mut remaining = &b"d"[..];
            assert_eq!(read_document(&mut remaining, observed_len), None);
            assert_eq!(remaining, b"d");
        }
    }
}
