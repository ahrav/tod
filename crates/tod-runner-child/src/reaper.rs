use std::io;
use std::process::Child;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use tod_core::port_error::PortError;

use crate::child::{self, Status};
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
    loop {
        if held.is_empty() {
            match handed.recv() {
                Ok(one) => held.push(one),
                Err(mpsc::RecvError) => return,
            }
        } else if let Ok(one) = handed.recv_timeout(PACE) {
            held.push(one);
        }
        held.retain_mut(|one| !one.collect());
    }
}

impl Handed {
    fn collect(&mut self) -> bool {
        if self.kill {
            if child::kill(&mut self.child).is_err() {
                return false;
            }
            self.kill = false;
        }
        let status = child::status(&mut self.child);
        self.settle(status)
    }

    /// The entry leaves the reaper once its child is collected or its status reads `Status::Stopped`.
    fn settle(&self, status: io::Result<Status>) -> bool {
        match status {
            Ok(Status::Collected) => self.run.collected(),
            Ok(Status::Stopped) => self.run.stuck(),
            Ok(Status::Running) | Err(_) => return false,
        }
        true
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

#[cfg(test)]
mod tests {
    use std::io;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::runner::{RunEnd, RunPoll};

    use crate::child::Status;
    use crate::pump::Run;
    use crate::roles;

    const FINAL: &str = "the killed child reported a stop: it is dead or dying, and its process entry stays until the host exits";

    #[test]
    fn a_stop_behind_the_kill_leaves_the_reaper_with_a_final_result_that_later_calls_read() {
        let (hand, handed) = mpsc::channel();
        let run = Run::start(&roles::lingering(Duration::ZERO), hand).expect("the shell starts");
        run.close(RunEnd::Stopped);
        let ended = {
            let run = Arc::clone(&run);
            roles::guarded("the attempt", move || {
                run.finish(run.grace(), Duration::ZERO)
            })
        };
        assert!(
            matches!(&ended, Err(error) if error.detail()
                == "the killed child outlasted the end bound; the adapter finishes its reap"),
            "a reap bound of zero hands the killed child over: {ended:?}"
        );
        let mut late = handed
            .recv_timeout(roles::HANG_GUARD)
            .expect("the attempt hands the killed child over");
        assert!(
            !late.kill,
            "the attempt sent the kill, so the hand-over owes none"
        );
        assert!(
            !late.settle(Ok(Status::Running)) && !late.settle(Err(io::Error::from_raw_os_error(4))),
            "the reaper keeps an entry whose child runs on or whose status read failed"
        );
        assert!(
            late.settle(Ok(Status::Stopped)),
            "a stop status behind the kill takes the entry out of the reaper"
        );
        for call in ["poll", "stop"] {
            let run = Arc::clone(&run);
            let read = roles::guarded("a later call", move || match call {
                "poll" => run.poll().map(|_| ()),
                _ => run.end(RunEnd::Stopped),
            });
            assert!(
                matches!(&read, Err(error) if error.kind() == PortErrorKind::Unavailable
                    && error.detail() == FINAL),
                "a later {call} reads the final result of the stop status: {read:?}"
            );
        }
        let status = late
            .child
            .wait()
            .expect("the case collects the killed child");
        assert_eq!(
            status.signal(),
            Some(9),
            "the attempt's kill ended the child"
        );
        assert!(
            late.settle(Ok(Status::Collected)),
            "a collection takes the entry out of the reaper"
        );
        let polled = roles::guarded("the poll", move || run.poll());
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "a poll behind the collection reads the run's end"
        );
    }
}
