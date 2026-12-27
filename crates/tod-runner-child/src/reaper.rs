#[cfg(test)]
use std::collections::BTreeMap;
use std::io;
use std::process::Child;
#[cfg(test)]
use std::process::ExitStatus;
#[cfg(test)]
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
#[cfg(test)]
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use tod_core::port_error::PortError;

use crate::child::{self, Kill, Status};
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
        if self.kill && self.signal().is_ok() {
            self.kill = false;
        }
        let kill = if self.kill { Kill::Refused } else { Kill::Sent };
        let status = child::status(&mut self.child, kill);
        #[cfg(test)]
        if matches!(status, Ok(Status::Collected))
            && let Some(waited) = child::collected(&mut self.child)
        {
            let mut collected = COLLECTED.lock().unwrap_or_else(PoisonError::into_inner);
            collected.insert(self.child.id(), waited);
        }
        self.settle(status)
    }

    fn signal(&mut self) -> io::Result<()> {
        #[cfg(test)]
        if UNKILLABLE.load(Ordering::SeqCst) == self.child.id() {
            REFUSALS.fetch_add(1, Ordering::SeqCst);
            return Err(io::Error::from_raw_os_error(1));
        }
        child::kill(&mut self.child)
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

/// For the child ID in `UNKILLABLE`, `signal` simulates a refused kill by returning OS error 1.
#[cfg(test)]
static UNKILLABLE: AtomicU32 = AtomicU32::new(0);

#[cfg(test)]
static REFUSALS: AtomicU32 = AtomicU32::new(0);

#[cfg(test)]
static COLLECTED: Mutex<BTreeMap<u32, (child::Wait, ExitStatus)>> = Mutex::new(BTreeMap::new());

#[cfg(test)]
mod tests {
    use std::io;
    use std::os::unix::process::ExitStatusExt;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, PoisonError, mpsc};
    use std::thread;
    use std::time::Duration;

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::runner::{RunEnd, RunPoll};

    use super::{COLLECTED, Handed, PACE, REFUSALS, UNKILLABLE};
    use crate::ChildRunner;
    use crate::child::{self, Launch, Status, Wait};
    use crate::pump::Run;
    use crate::roles::{self, Identity};
    use crate::tests::{N, idle_run, repeats, run_id, stopped_behind};

    const FINAL: &str = "the killed child reported a stop: it is dead or dying, and its process entry stays until the host exits";
    const OVERRUN: &str = "the killed child outlasted the end bound; the adapter finishes its reap";

    struct RefusedKill(u32);

    impl Drop for RefusedKill {
        fn drop(&mut self) {
            child::refuse_kill(self.0, false);
        }
    }

    struct Kept(Option<Handed>);

    impl Kept {
        #[track_caller]
        fn taken(handed: &mpsc::Receiver<Handed>) -> Self {
            Self(Some(
                handed
                    .recv_timeout(roles::HANG_GUARD)
                    .expect("the run hands its child over"),
            ))
        }

        fn entry(&mut self) -> &mut Handed {
            self.0.as_mut().expect("the case holds the entry")
        }

        fn released(mut self) -> Handed {
            self.0.take().expect("the case holds the entry")
        }
    }

    impl Drop for Kept {
        fn drop(&mut self) {
            if let Some(mut handed) = self.0.take() {
                let _ = handed.child.kill();
                let _ = handed.child.wait();
            }
        }
    }

    #[track_caller]
    fn handed_over_exited_under_both_refusals(
        reaper: mpsc::Sender<Handed>,
    ) -> (Arc<Run>, Identity, child::FailedReads, RefusedKill) {
        let launch = Launch::new("/bin/sh")
            .grace(Duration::ZERO)
            .expect("a grace inside the bound");
        let run = roles::guarded("the start", move || Run::start(&launch, reaper))
            .expect("the shell starts");
        let pid = run.pid().expect("the run holds its child");
        let own = Identity::of(pid);
        let failed = child::fail_reads(pid);
        child::refuse_kill(pid, true);
        let refused = RefusedKill(pid);
        run.close(RunEnd::Stopped);
        let mut paces = 0;
        while !roles::exited(pid) {
            paces += 1;
            assert!(
                paces < roles::BOUND && !own.gone(),
                "the shell exits at its input's end and stays waitable"
            );
            thread::sleep(PACE);
        }
        run.abandon();
        (run, own, failed, refused)
    }

    #[track_caller]
    fn collected_code(pid: u32) -> (Wait, Option<i32>, Option<i32>) {
        let (wait, collected) = COLLECTED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&pid)
            .expect("the reaper collected the child's exit status");
        (wait, collected.code(), collected.signal())
    }

    #[track_caller]
    fn stopped_at_its_grace_end(run: &Arc<Run>, pid: u32) -> Result<(), PortError> {
        let (traced, ending) = (Arc::clone(run), Arc::clone(run));
        roles::at_grace_end(
            pid,
            move || traced.trace().first().map(|attempt| attempt.grace_end),
            move || ending.end(RunEnd::Stopped),
        )
    }

    #[track_caller]
    fn marked(run: &Arc<Run>) -> RunPoll {
        let mut polls = 0;
        loop {
            let polled = Arc::clone(run);
            match roles::guarded("a poll", move || polled.poll()) {
                Ok(poll) => return poll,
                Err(error) => assert_eq!(
                    error.kind(),
                    PortErrorKind::Unavailable,
                    "a poll before the reaper marks the run reads the unfinished end"
                ),
            }
            polls += 1;
            assert!(polls < roles::BOUND, "the reaper marks the run reaped");
            thread::sleep(PACE);
        }
    }

    #[test]
    fn a_handed_child_is_killed_and_collected_where_every_state_read_fails() {
        let reaper = super::start().expect("the reaper thread starts");
        for owed in [true, false] {
            let run = Run::start(&roles::lingering(Duration::ZERO), reaper.clone())
                .expect("the shell starts");
            let pid = run.pid().expect("the run holds its child");
            let own = Identity::of(pid);
            let failed = child::fail_reads(pid);
            run.close(RunEnd::Stopped);
            if owed {
                run.abandon();
            } else {
                let ending = Arc::clone(&run);
                let ended = roles::guarded("the attempt", move || {
                    ending.finish(ending.grace(), Duration::ZERO)
                });
                assert!(
                    matches!(&ended, Err(error) if error.kind() == PortErrorKind::Unavailable
                        && error.detail() == OVERRUN),
                    "a failed read is no news to the attempt, which sends its kill and, at a reap bound of zero, hands the killed child over: {ended:?}"
                );
                assert!(
                    run.trace().last().is_some_and(|last| last.killed.is_some()),
                    "the attempt sent the run's kill"
                );
            }
            roles::await_gone(
                own,
                "the reaper collects the handed child with no port call, though each read of its state fails",
            );
            assert_eq!(
                marked(&run),
                RunPoll::Ended(RunEnd::Stopped),
                "a poll behind the reaper's collection reads the run's end"
            );
            assert_eq!(
                collected_code(pid),
                (Wait::Std, None, Some(9)),
                "the kill, the reaper's own where the hand-over owed it ({owed}), ended the child, and behind the kill the wait of the standard library collected it"
            );
            drop(failed);
        }
    }

    #[test]
    fn an_exited_child_is_collected_while_its_kill_and_its_state_read_are_both_refused() {
        let (hand, handed) = mpsc::channel();
        let (run, own, failed, refused) = handed_over_exited_under_both_refusals(hand);
        let pid = own.pid();
        let mut late = Kept::taken(&handed);
        assert!(
            late.entry().kill,
            "a run that sent no kill hands its child over with the kill owed"
        );
        let polled = {
            let run = Arc::clone(&run);
            roles::guarded("a poll", move || run.poll())
        };
        assert!(
            matches!(&polled, Err(error) if error.kind() == PortErrorKind::Unavailable
                && error.detail() == OVERRUN),
            "a poll ahead of the reaper's first pass reads the unfinished end: {polled:?}"
        );
        assert!(
            late.entry().collect(),
            "the first pass collects the exited child, though the system refuses its kill and its state read"
        );
        let entry = late.released();
        assert!(entry.kill, "the refused kill stays unsent");
        assert_eq!(
            child::kills(own),
            (1, 0),
            "the pass tried the owed kill once, and no signal went out"
        );
        drop(entry);
        assert!(
            own.gone(),
            "the wait behind the refused kill and the failed read takes the child out of the process table"
        );
        drop(refused);
        assert!(
            own.gone(),
            "the child stays out of the process table behind the lifted refusal"
        );
        assert_eq!(
            collected_code(pid),
            (Wait::Raw, Some(0), None),
            "the collecting wait, which runs behind the refused kill and the failed read, collects the shell's own exit at its input's end"
        );
        let polled = roles::guarded("the poll", move || run.poll());
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "a poll behind the collection reads the run's end"
        );
        assert_eq!(
            child::kills(own),
            (1, 0),
            "the poll behind the lifted refusal sends no signal to the collected child's id"
        );
        drop(failed);

        let (hand, handed) = mpsc::channel();
        let (run, own, failed, refused) = handed_over_exited_under_both_refusals(hand);
        let pid = own.pid();
        let mut late = Kept::taken(&handed);
        drop(refused);
        assert!(
            late.entry().collect(),
            "once the system permits the kill, the pass behind it collects the child, though its state read still fails"
        );
        assert!(!late.entry().kill, "that pass sent the owed kill");
        assert!(
            own.gone(),
            "the wait behind the kill takes the child out of the process table"
        );
        assert_eq!(
            collected_code(pid),
            (Wait::Std, Some(0), None),
            "the wait of the standard library, which runs behind a kill that went out, collects the shell's own exit at its input's end: the kill reached a child that had exited"
        );
        let polled = roles::guarded("the poll", move || run.poll());
        assert_eq!(
            polled,
            Ok(RunPoll::Ended(RunEnd::Stopped)),
            "a poll behind the collection reads the run's end"
        );
        drop((failed, late));

        let reaper = super::start().expect("the reaper thread starts");
        let (run, own, failed, refused) = handed_over_exited_under_both_refusals(reaper);
        let pid = own.pid();
        roles::await_gone(
            own,
            "the reaper thread collects the exited child while both refusals stand, with no port call",
        );
        drop(refused);
        assert_eq!(
            marked(&run),
            RunPoll::Ended(RunEnd::Stopped),
            "a poll behind the reaper's collection reads the run's end"
        );
        assert_eq!(
            collected_code(pid),
            (Wait::Raw, Some(0), None),
            "the reaper thread collects the shell's own exit by the collecting wait"
        );
        drop(failed);
    }

    #[test]
    fn a_child_that_exits_behind_a_refused_kill_is_collected_with_no_port_call() {
        let reaper = super::start().expect("the reaper thread starts");
        let watched = Run::start(&roles::lingering(Duration::ZERO), reaper.clone())
            .expect("the watched shell starts");
        let watched_pid = watched.pid().expect("the watched run holds its child");
        let launch = roles::watching(Identity::of(watched_pid), Duration::ZERO);
        let run = Run::start(&launch, reaper).expect("the watching shell starts");
        let pid = run.pid().expect("the run holds its child");
        let own = Identity::of(pid);
        UNKILLABLE.store(pid, Ordering::SeqCst);
        run.close(RunEnd::Stopped);
        run.abandon();
        let mut paces = 0;
        while REFUSALS.load(Ordering::SeqCst) < 2 {
            paces += 1;
            assert!(
                paces < roles::BOUND,
                "the reaper sends the kill that the hand-over owes"
            );
            thread::sleep(PACE);
        }
        assert!(
            !own.gone() && !roles::exited(pid),
            "the child whose kill the system refuses runs on in the reaper's hands"
        );
        assert_eq!(
            stopped_at_its_grace_end(&watched, watched_pid),
            Ok(()),
            "the watched child is killed and reaped by an attempt whose clock stands at its grace's end"
        );
        roles::await_gone(
            own,
            "the reaper collects the child that exited by itself behind its refused kill, with no port call",
        );
        assert_eq!(
            marked(&run),
            RunPoll::Ended(RunEnd::Stopped),
            "a poll behind the reaper's collection reads the run's end"
        );
        assert_eq!(
            collected_code(pid),
            (Wait::Std, Some(roles::WATCH_CODE), None),
            "the reaper collects the child with the code of its own exit: no signal ended it, and the wait of the standard library runs behind the read of its exit; a watcher that exits with {expired} read the watched child as standing at every check",
            expired = roles::WATCH_EXPIRED
        );
        UNKILLABLE.store(0, Ordering::SeqCst);
    }

    #[test]
    fn a_child_that_exits_under_both_refusals_is_collected_with_no_port_call() {
        let reaper = super::start().expect("the reaper thread starts");
        let watched = Run::start(&roles::lingering(Duration::ZERO), reaper.clone())
            .expect("the watched shell starts");
        let watched_pid = watched.pid().expect("the watched run holds its child");
        let launch = roles::watching(Identity::of(watched_pid), Duration::ZERO);
        let run = Run::start(&launch, reaper).expect("the watching shell starts");
        let pid = run.pid().expect("the run holds its child");
        let own = Identity::of(pid);
        let failed = child::fail_reads(pid);
        child::refuse_kill(pid, true);
        let refused = RefusedKill(pid);
        run.close(RunEnd::Stopped);
        run.abandon();
        let mut paces = 0;
        while child::kills(own).0 < 2 {
            paces += 1;
            assert!(
                paces < roles::BOUND,
                "the reaper sends the kill that the hand-over owes at each pace"
            );
            thread::sleep(PACE);
        }
        assert!(
            !own.gone() && !roles::exited(pid),
            "the child whose kill and whose state read the system refuses runs on in the reaper's hands"
        );
        assert_eq!(
            stopped_at_its_grace_end(&watched, watched_pid),
            Ok(()),
            "the watched child is killed and reaped by an attempt whose clock stands at its grace's end"
        );
        roles::await_gone(
            own,
            "the reaper collects the child that exited by itself while both refusals stand, with no port call",
        );
        assert_eq!(
            marked(&run),
            RunPoll::Ended(RunEnd::Stopped),
            "a poll behind the reaper's collection reads the run's end"
        );
        assert_eq!(
            collected_code(pid),
            (Wait::Raw, Some(roles::WATCH_CODE), None),
            "the reaper collects the child with the code of its own exit by the collecting wait: no signal ended it; a watcher that exits with {expired} read the watched child as standing at every check",
            expired = roles::WATCH_EXPIRED
        );
        let (refusals, signals) = child::kills(own);
        assert_eq!(
            signals, 0,
            "each kill of the child was refused, so no signal went out"
        );
        drop(refused);
        for call in ["stop", "poll"] {
            let run = Arc::clone(&run);
            let read = roles::guarded("a later call", move || match call {
                "poll" => run.poll().map(|_| ()),
                _ => run.end(RunEnd::Stopped),
            });
            assert_eq!(
                read,
                Ok(()),
                "a later {call} reads the end of the run whose child is collected"
            );
        }
        assert_eq!(
            child::kills(own),
            (refusals, 0),
            "no later call sends a signal to the collected child's id, though the system now permits the kill"
        );
        assert!(
            run.trace().is_empty(),
            "no call made an end attempt: the reaper alone ended the child"
        );
        drop(failed);
    }

    #[test]
    fn a_stop_read_with_the_kill_owed_leaves_the_final_result_of_a_stop() {
        let (hand, handed) = mpsc::channel();
        let run = Run::start(&roles::lingering(Duration::ZERO), hand).expect("the shell starts");
        run.close(RunEnd::Stopped);
        run.abandon();
        let mut late = handed
            .recv_timeout(roles::HANG_GUARD)
            .expect("the run hands its child over");
        assert!(
            late.kill,
            "a run that sent no kill hands its child over with the kill owed"
        );
        let own = Identity::of(late.child.id());
        assert!(
            late.settle(Ok(Status::Stopped)),
            "a stop status takes the entry out of the reaper"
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
                "a later {call} reads the final result of the stop status, as for an entry that owes no kill: {read:?}"
            );
        }
        let status = roles::guarded("the collection", move || {
            late.child.kill().expect("the case kills the child");
            late.child.wait().expect("the case collects the child")
        });
        assert_eq!(
            status.signal(),
            Some(9),
            "the child ran on unkilled until the case's kill"
        );
        assert!(own.gone(), "the case collected the child");
    }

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
        let own = Identity::of(late.child.id());
        let (status, late) = roles::guarded("the collection", move || {
            let status = late
                .child
                .wait()
                .expect("the case collects the killed child");
            (status, late)
        });
        assert!(own.gone(), "the case collected the killed child");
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

    #[test]
    fn a_run_whose_child_the_reaper_holds_joins_the_window_once_it_is_collected() {
        let runner = Arc::new(ChildRunner::new(roles::lingering(Duration::ZERO)));
        let id = run_id(0);
        let (run, own) = idle_run(&runner, id);
        child::refuse_kill(own.pid(), true);
        let refused = RefusedKill(own.pid());
        run.close(RunEnd::Stopped);
        run.abandon();
        assert_eq!(run.pid(), None, "the run handed its child over");
        stopped_behind(&runner, 1..N + 4);
        repeats(&runner, id);
        let polled = Arc::clone(&run);
        let polled = roles::guarded("a poll", move || polled.poll());
        assert!(
            matches!(&polled, Err(error) if error.kind() == PortErrorKind::Unavailable
                && error.detail() == OVERRUN),
            "a poll reads the unfinished end: {polled:?}"
        );
        assert!(!own.gone() && !roles::exited(own.pid()), "the child stands");

        drop(refused);
        roles::await_gone(own, "the reaper collects the child behind the refusal");
        assert_eq!(marked(&run), RunPoll::Ended(RunEnd::Stopped));
        stopped_behind(&runner, N + 4..2 * N + 3);
        repeats(&runner, id);
        stopped_behind(&runner, 2 * N + 3..2 * N + 4);
        idle_run(&runner, id);
    }
}
