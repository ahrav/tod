#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use std::{fmt, io, thread};

use crate::Ending;

/// `Attempts::admit` returns `None` while `in_flight` plus the length of `kept` is `LIVE_ATTEMPTS` or more, so one
/// `Attempts` value owns at most `LIVE_ATTEMPTS` children.
pub const LIVE_ATTEMPTS: usize = 8;

/// From poll `CLOCKED_FROM` on, `ChildClient::attempt` ends the reap of a killed child at the first clock reading that
/// is `REAP_MS` milliseconds or more past the attempt's last reading ahead of the reap, and otherwise at poll `REAPS`.
pub const REAP_MS: u64 = 2_000;

pub(crate) const POLL: Duration = Duration::from_millis(1);

const REAPS: u32 = 1_000;

const CLOCKED_FROM: u32 = 250;

const ECHILD: i32 = 10;

#[derive(Default)]
pub struct Attempts(Mutex<State>);

#[derive(Default)]
struct State {
    in_flight: usize,
    kept: Vec<Owned>,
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
        state.kept.retain_mut(Owned::serve);
        if state.in_flight + state.kept.len() >= LIVE_ATTEMPTS {
            return None;
        }
        state.in_flight += 1;
        Some(Flight {
            attempts: self,
            child: None,
            reap_ended: false,
        })
    }

    pub(crate) fn start(&self, command: &mut Command) -> Result<Flight<'_>, Ending> {
        let mut flight = self.admit().ok_or(Ending::Held)?;
        let child = command.spawn().map_err(|_| Ending::NotStarted)?;
        flight.child = Some(Owned {
            child,
            killed: false,
        });
        Ok(flight)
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

pub(crate) struct Flight<'a> {
    attempts: &'a Attempts,
    child: Option<Owned>,
    reap_ended: bool,
}

impl Flight<'_> {
    pub(crate) fn child(&mut self) -> Option<&mut Child> {
        self.child.as_mut().map(|owned| &mut owned.child)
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
        // Holding the lock across both updates lets `admit` count a remaining child in exactly one of `in_flight` and
        // `kept`.
        let mut state = self.attempts.state();
        state.in_flight -= 1;
        state.kept.extend(self.child.take());
    }
}

#[cfg(all(test, unix))]
mod tests;
