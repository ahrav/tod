use std::process::Child;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use tod_core::port_error::PortError;

use crate::child;
use crate::pump::Run;

const PACE: Duration = Duration::from_millis(1);

/// A child that an end attempt left unreaped, with its run and whether the kill is still owed.
pub(crate) struct Handed {
    pub(crate) run: Arc<Run>,
    pub(crate) child: Child,
    pub(crate) kill: bool,
}

pub(crate) fn start() -> Result<mpsc::Sender<Handed>, PortError> {
    let (hand, handed) = mpsc::channel();
    thread()
        .spawn(move || reap(&handed))
        .map_err(|error| child::unavailable("the reaper thread failed to start", &error))?;
    Ok(hand)
}

fn reap(handed: &mpsc::Receiver<Handed>) {
    let mut held: Vec<Handed> = Vec::new();
    let mut open = true;
    loop {
        if held.is_empty() {
            match handed.recv() {
                Ok(one) => held.push(one),
                Err(mpsc::RecvError) => return,
            }
        } else if open {
            match handed.recv_timeout(PACE) {
                Ok(one) => held.push(one),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => open = false,
            }
        } else {
            thread::sleep(PACE);
        }
        held.retain_mut(|one| !one.collect());
    }
}

impl Handed {
    fn collect(&mut self) -> bool {
        if let Ok(Some(())) = child::status(&mut self.child) {
            self.run.collected();
            return true;
        }
        if self.kill && self.child.kill().is_ok() {
            self.kill = false;
        }
        false
    }
}

fn thread() -> thread::Builder {
    let builder = thread::Builder::new().name("tod-runner-child-reaper".into());
    #[cfg(test)]
    let builder = if REFUSED.with(std::cell::Cell::get) {
        builder.stack_size(usize::MAX / 2)
    } else {
        builder
    };
    builder
}

#[cfg(test)]
thread_local! {
    /// When `REFUSED` is true on the calling thread, `thread()` requests a stack of `usize::MAX / 2` bytes to
    /// force a spawn failure.
    pub(crate) static REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
