use std::convert::Infallible;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, ErrorKind, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{self, Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use tod_host_os::nowait;

use super::{
    DOCUMENT_MAX, ProgramEnd, TurnEnd, WORDS_MAX, acp, http, names, read_answer, write_end,
    write_failed, write_names,
};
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
    let (errors, stream) = Errors::piped().map_err(|_| Unstarted::Program)?;
    let (stdout, lines) = nowait::pipe().map_err(|_| Unstarted::Program)?;
    let mut program = started(&link, port, lines, stream).map_err(|_| Unstarted::Program)?;
    let mut input = program.stdin.take().expect("a piped input");
    let session = Arc::new(Session {
        output: Mutex::new(File::from(output)),
        program: Mutex::new(Some(program)),
        errors,
        place: link.place,
    });
    let following = Arc::clone(&session);
    let follows = thread::Builder::new().spawn(move || {
        // With no reader the program would wait on a full pipe.
        if !following.errors.follow() {
            following.end_by_turn(TurnEnd::Failed, None);
        }
    });
    let (serving, reading) = (Arc::clone(&session), Arc::clone(&session));
    let limit = link.limit;
    let serves = thread::Builder::new().spawn(move || {
        let accept = || listener.accept().map(|(stream, _)| stream);
        let outside = move || reading.end_from_outside();
        let _ = http::serve_within(limit, accept, io::stdin(), &serving.output, outside);
        serving.end_by_turn(TurnEnd::Failed, None);
    });
    let lines = Lines(stdout, || session.has_failed(), Instant::now(), None);
    let mut lines = BufReader::new(lines);
    let end = follows.and(serves).map_or(TurnEnd::Failed, |_| {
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

fn started(link: &Link, port: u16, lines: PipeWriter, errors: PipeWriter) -> io::Result<Child> {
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
        .stdout(lines)
        .stderr(errors)
        .spawn()
}

/// The most bytes of one read: a stream that carries packets holds no longer one, and a shorter read loses a packet's rest.
const PIECE: usize = 4_096;

/// The program's error stream and the last `WORDS_MAX` bytes read from it. No read of `stream` waits for a byte.
struct Errors {
    stream: File,
    kept: Mutex<Vec<u8>>,
}

impl Errors {
    /// Returns the write end for the program.
    fn piped() -> io::Result<(Self, PipeWriter)> {
        let (stream, errors) = nowait::pipe()?;
        let (stream, kept) = (OwnedFd::from(stream).into(), Mutex::default());
        Ok((Self { stream, kept }, errors))
    }

    fn kept(&self) -> MutexGuard<'_, Vec<u8>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `follow` waits for the stream with `kept` unlocked, so `rest` never waits for a program that writes nothing. It
    /// returns whether the stream ended, and `false` where the system refuses a wait or a read.
    fn follow(&self) -> bool {
        while nowait::wait_readable(self.stream.as_fd()).is_ok() {
            if let Some(ended) = self.step() {
                return ended;
            }
        }
        false
    }

    /// Reads once, and answers `None` where the stream goes on, also where it holds no byte now.
    fn step(&self) -> Option<bool> {
        use ErrorKind::{Interrupted, WouldBlock};
        match self.take(&mut self.kept(), PIECE as u64) {
            Ok(0) => Some(true),
            Err(error) if !matches!(error.kind(), WouldBlock | Interrupted) => Some(false),
            _ => None,
        }
    }

    /// Takes at most `most` bytes by one read and returns their count, 0 at the stream's end.
    fn take(&self, kept: &mut Vec<u8>, most: u64) -> io::Result<u64> {
        let mut piece = [0; PIECE];
        let read = (&self.stream).take(most).read(&mut piece)?;
        kept.extend_from_slice(&piece[..read]);
        kept.drain(..kept.len().saturating_sub(WORDS_MAX));
        Ok(read as u64)
    }

    /// `rest` takes what the stream holds behind the program's end, by one count, since a process that the program left
    /// behind can write on.
    fn rest(&self) -> MutexGuard<'_, Vec<u8>> {
        let mut kept = self.kept();
        self.drain(&mut kept, nowait::held(self.stream.as_fd()));
        kept
    }

    /// Takes `held` bytes of the stream, or fewer where it holds fewer.
    fn drain(&self, kept: &mut Vec<u8>, mut held: u64) {
        loop {
            match self.take(kept, held) {
                Ok(read @ 1..) => held -= read,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                _ => return,
            }
        }
    }
}

/// `before` says that the program had ended ahead of the link's kill. Without it signal 9 can be that kill.
fn ended(status: ExitStatus, before: bool) -> ProgramEnd {
    const KILL: i32 = 9;
    match (status.code(), status.signal().unwrap_or_default()) {
        (Some(code), _) => ProgramEnd::Exit(code),
        (None, KILL) if !before => ProgramEnd::Killed,
        (None, signal) => ProgramEnd::Signal(signal),
    }
}

/// The time from one look at the program to the next.
const STEP: Duration = Duration::from_secs(1);

/// The program's output: its stream, whose read waits for no byte, the look that says whether the program has failed, the
/// time of the last look and, behind the look that saw the failure, the bytes still to read of those that the stream then
/// held. The output also ends a `STEP` behind that look, once those bytes are read, since a process that the program left
/// behind can hold the stream open and write on.
struct Lines<L>(PipeReader, L, Instant, Option<u64>);

impl<L: FnMut() -> bool> Read for Lines<L> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let Self(stream, look, looked, left) = self;
        loop {
            let wait = STEP.saturating_sub(looked.elapsed());
            if wait.is_zero() && left.is_none() {
                *left = look().then(|| nowait::held(stream.as_fd()));
                *looked = Instant::now();
                continue;
            }
            if wait.is_zero() && *left == Some(0) {
                return Ok(0);
            }
            // A refused wait becomes a sleep, so the looks go on.
            if nowait::readable_within(stream.as_fd(), wait).is_err() {
                thread::sleep(wait);
            }
            match stream.read(into) {
                Err(error) if error.kind() == ErrorKind::WouldBlock && !wait.is_zero() => {}
                read => {
                    let taken = *read.as_ref().unwrap_or(&0) as u64;
                    *left = left.map(|left| left.saturating_sub(taken));
                    return read;
                }
            }
        }
    }
}

/// `Child::try_wait` would take a traced program's stop for its end, and `Child::kill` would then send nothing.
fn has_ended(program: &Child) -> bool {
    tod_host_os::sigchld::end_of(program.id()).is_some()
}

/// A refused kill permits a blocking wait only where a look has found the program's end. `before` is the look ahead of it.
fn reached(held: &mut Option<Child>, before: bool) -> Option<Child> {
    held.take_if(|program| program.kill().is_ok() || before || has_ended(program))
}

/// `output` bypasses Rust's stdout buffer.
struct Session {
    output: Mutex<File>,
    program: Mutex<Option<Child>>,
    errors: Errors,
    place: PathBuf,
}

impl Session {
    /// Returns whether the program has ended by a signal or by a status other than 0.
    fn has_failed(&self) -> bool {
        let held = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        let program = held.as_ref().map(Child::id);
        program.and_then(tod_host_os::sigchld::end_of) == Some(false)
    }

    fn end_by_turn(&self, end: TurnEnd, input: Option<ChildStdin>) -> ! {
        // The guard lives until `process::exit`, so this frame is the last frame.
        let output = self.output.lock().unwrap_or_else(PoisonError::into_inner);
        drop(input);
        let mut held = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        let before = held.as_ref().is_some_and(has_ended);
        let reached = reached(&mut held, before);
        // `end_from_outside` takes this lock while `wait` or `publish` can block.
        drop(held);
        let waited = reached.and_then(|mut program| program.wait().ok());
        let mut frame = Vec::new();
        let framed = match (waited, end) {
            (None, _) => write_end(&mut frame, TurnEnd::Failed, &[]),
            (Some(status), TurnEnd::Failed) => {
                write_failed(&mut frame, ended(status, before), &self.errors.rest())
            }
            (Some(_), end) => {
                let document = result(&self.place).unwrap_or_default();
                write_end(&mut frame, end, &document)
            }
        };
        framed.expect("a frame inside its bound");
        self.publish(output, &frame, |status| process::exit(status as i32))
    }

    fn publish<T>(
        &self,
        mut output: MutexGuard<'_, File>,
        frame: &[u8],
        exit: impl FnOnce(Exit) -> T,
    ) -> T {
        let status = |written: io::Result<()>| written.map_or(Exit::Failed, |()| Exit::Ran);
        let Ok(metadata) = output.metadata() else {
            return exit(Exit::Failed);
        };
        if !metadata.file_type().is_fifo() {
            return exit(status(output.write_all(frame)));
        }
        let (prefix, last) = frame.split_at(frame.len().saturating_sub(1));
        if output.write_all(prefix).is_err() || nowait::wait_writable(output.as_fd()).is_err() {
            return exit(Exit::Failed);
        }
        let _terminal = self.program.lock().unwrap_or_else(PoisonError::into_inner);
        let written = output.write_all(last);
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
