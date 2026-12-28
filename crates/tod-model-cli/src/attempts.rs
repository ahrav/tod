use std::fmt;
use std::io::{self, Read};
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::Ending;

/// `Attempts::admit` returns `None` while `in_flight` plus the length of `kept` is `LIVE_ATTEMPTS` or more. An entry in
/// `kept` holds a child, threads that `Kept::stands` finds unfinished, or both. One `Attempts` value owns at most
/// `LIVE_ATTEMPTS` children.
pub const LIVE_ATTEMPTS: usize = 8;

/// From poll `CLOCKED_FROM` on, `ChildClient::attempt` ends the reap of a killed child at the first clock reading that
/// is `REAP_MS` milliseconds or more past the attempt's last reading ahead of the reap, and otherwise at poll `REAPS`.
pub const REAP_MS: u64 = 2_000;

pub(crate) const POLL: Duration = Duration::from_millis(1);

const REAPS: u32 = 1_000;

const CLOCKED_FROM: u32 = 250;

const PART: usize = 8 * 1024;

const ECHILD: i32 = 10;

const EAGAIN: i32 = 11;
const ENOMEM: i32 = 12;
const ENFILE: i32 = 23;
const EMFILE: i32 = 24;

#[derive(Default)]
pub struct Attempts(Mutex<State>);

#[derive(Default)]
struct State {
    in_flight: usize,
    kept: Vec<Kept>,
}

impl fmt::Debug for Attempts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (in_flight, kept) = {
            let state = self.state();
            (state.in_flight, state.kept.len())
        };
        f.debug_struct("Attempts")
            .field("in_flight", &in_flight)
            .field("kept", &kept)
            .finish()
    }
}

impl Attempts {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn admit(&self) -> Option<Flight<'_>> {
        // `admit` holds the state lock across the capacity check and `in_flight += 1`, so at most one concurrent caller
        // takes the last place.
        let mut state = self.state();
        state.kept.retain_mut(Kept::serve);
        if state.in_flight + state.kept.len() >= LIVE_ATTEMPTS {
            return None;
        }
        state.in_flight += 1;
        Some(Flight {
            attempts: self,
            child: None,
            pipes: Pipes::default(),
            reap_ended: false,
        })
    }

    pub(crate) fn start(&self, command: &mut Command) -> Result<Flight<'_>, Ending> {
        let mut flight = self.admit().ok_or(Ending::Held)?;
        let child = spawn(command).map_err(failed_start)?;
        flight.child = Some(Owned {
            child,
            killed: false,
        });
        Ok(flight)
    }
}

fn spawn(command: &mut Command) -> io::Result<Child> {
    #[cfg(all(test, unix))]
    if let Some(error) = tests::start_error() {
        return Err(error);
    }
    command.spawn()
}

fn failed_start(error: io::Error) -> Ending {
    match error.raw_os_error() {
        Some(EAGAIN | ENOMEM | ENFILE | EMFILE) if cfg!(unix) => Ending::Held,
        _ => Ending::NotStarted,
    }
}

/// Returns `false` for a traced child's stop or continue. std caches that status, returns it from each later `try_wait`
/// and treats each later `Child::kill` as a no-op.
#[cfg(unix)]
fn terminated(status: ExitStatus) -> bool {
    status.code().is_some() || status.signal().is_some()
}

#[cfg(not(unix))]
fn terminated(_: ExitStatus) -> bool {
    true
}

/// `end_of` returns `Some(None)` for a running child, `Some(Some(status))` for an ended child, and `None` when
/// `try_wait` failed or returned a traced child's stop or continue.
pub(crate) fn end_of(read: io::Result<Option<ExitStatus>>) -> Option<Option<ExitStatus>> {
    read.ok().filter(|status| status.is_none_or(terminated))
}

struct Kept {
    child: Option<Owned>,
    threads: Vec<JoinHandle<io::Result<()>>>,
}

impl Kept {
    fn serve(&mut self) -> bool {
        self.child.take_if(|child| !child.serve());
        self.stands()
    }

    fn stands(&mut self) -> bool {
        self.threads.retain(|thread| !thread.is_finished());
        self.child.is_some() || !self.threads.is_empty()
    }
}

struct Owned {
    child: Child,
    killed: bool,
}

impl Owned {
    /// `serve` returns `true` while the child must stay in `kept`. It calls `kill` on a running child on each call until
    /// one `kill` succeeds.
    fn serve(&mut self) -> bool {
        let read = self.child.try_wait();
        self.stands(read)
    }

    fn stands(&mut self, read: io::Result<Option<ExitStatus>>) -> bool {
        match read {
            Ok(None) => {
                self.killed = self.killed || kill(&mut self.child).is_ok();
                true
            }
            Ok(Some(status)) => !terminated(status),
            Err(error) => !cfg!(unix) || error.raw_os_error() != Some(ECHILD),
        }
    }

    /// When `child.reap(late)` returns `false`, `Flight` retains the child and transfers it to `state.kept` on drop.
    fn reap(&mut self, late: impl Fn() -> bool) -> bool {
        for poll in 0..REAPS {
            if !self.serve() {
                return true;
            }
            if !self.killed || poll >= CLOCKED_FROM && late() {
                return false;
            }
            thread::sleep(POLL);
        }
        !self.serve()
    }
}

fn kill(child: &mut Child) -> io::Result<()> {
    #[cfg(all(test, unix))]
    if let Some(answer) = tests::kill_answer() {
        return answer;
    }
    child.kill()
}

type Bytes = Mutex<Option<Vec<u8>>>;

pub(crate) struct Pipe {
    thread: JoinHandle<io::Result<()>>,
    bytes: Arc<Bytes>,
}

impl Pipe {
    pub(crate) fn spawn(
        work: impl FnOnce(Weak<Bytes>) -> io::Result<()> + Send + 'static,
    ) -> Option<Self> {
        let bytes = Arc::new(Mutex::new(Some(Vec::new())));
        let lent = Arc::downgrade(&bytes);
        #[cfg(all(test, unix))]
        tests::list(&lent);
        let thread = thread::Builder::new().spawn(move || work(lent)).ok()?;
        Some(Self { thread, bytes })
    }

    fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    pub(crate) fn join(self) -> thread::Result<io::Result<Vec<u8>>> {
        let worked = self.thread.join()?;
        Ok(worked.map(|()| taken(&self.bytes)))
    }

    fn release(self) -> JoinHandle<io::Result<()>> {
        drop(taken(&self.bytes));
        self.thread
    }
}

fn taken(bytes: &Bytes) -> Vec<u8> {
    bytes
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .expect("the pipe owns its buffer")
}

pub(crate) fn hold(mut pipe: impl Read + Send + 'static, most: usize) -> Option<Pipe> {
    Pipe::spawn(move |bytes| {
        let mut part = [0; PART];
        let mut collecting = true;
        loop {
            let read = match pipe.read(&mut part) {
                Ok(0) => return Ok(()),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if collecting {
                collecting = if let Some(bytes) = bytes.upgrade()
                    && let Some(held) = bytes
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_mut()
                {
                    let chunk = &part[..read.min(most - held.len())];
                    held.try_reserve(chunk.len())?;
                    held.extend_from_slice(chunk);
                    held.len() < most
                } else {
                    false
                };
            }
        }
    })
}

#[derive(Default)]
pub(crate) struct Pipes {
    input: Option<Pipe>,
    output: Option<Pipe>,
    error: Option<Pipe>,
}

pub(crate) struct Finished {
    pub(crate) input: Pipe,
    pub(crate) output: Pipe,
    pub(crate) error: Pipe,
}

impl Pipes {
    pub(crate) fn keep_input(&mut self, pipe: Option<Pipe>) -> Option<()> {
        self.input = Some(pipe?);
        Some(())
    }

    pub(crate) fn keep_output(&mut self, pipe: Option<Pipe>) -> Option<()> {
        self.output = Some(pipe?);
        Some(())
    }

    pub(crate) fn keep_error(&mut self, pipe: Option<Pipe>) -> Option<()> {
        self.error = Some(pipe?);
        Some(())
    }

    fn each(&mut self) -> [&mut Option<Pipe>; 3] {
        [&mut self.input, &mut self.output, &mut self.error]
    }

    pub(crate) fn take_finished(&mut self) -> Option<Finished> {
        let finished = |pipe: &mut Option<Pipe>| pipe.as_ref().is_some_and(Pipe::is_finished);
        if !self.each().into_iter().all(finished) {
            return None;
        }
        Some(Finished {
            input: self.input.take()?,
            output: self.output.take()?,
            error: self.error.take()?,
        })
    }
}

pub(crate) struct Flight<'a> {
    attempts: &'a Attempts,
    child: Option<Owned>,
    pipes: Pipes,
    reap_ended: bool,
}

impl Flight<'_> {
    pub(crate) fn parts(&mut self) -> Option<(&mut Child, &mut Pipes)> {
        let owned = self.child.as_mut()?;
        Some((&mut owned.child, &mut self.pipes))
    }

    pub(crate) fn reap(&mut self, late: impl Fn() -> bool) {
        self.child.take_if(|child| child.reap(late));
        self.reap_ended = true;
    }
}

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        if !self.reap_ended {
            // `drop` can run during unwinding, when a second panic would abort the process.
            self.reap(|| false);
        }
        let pipes = self.pipes.each().into_iter().filter_map(Option::take);
        let mut left = Kept {
            child: self.child.take(),
            threads: pipes.map(Pipe::release).collect(),
        };
        // Holding the lock across both updates lets `admit` count `left` in exactly one of `in_flight` and `kept`.
        let mut state = self.attempts.state();
        state.in_flight -= 1;
        state.kept.extend(left.stands().then_some(left));
    }
}

#[cfg(all(test, unix))]
mod tests;
