use std::ffi::OsString;
use std::fmt;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::verbs::LEASE_TERM_MS;

use crate::status::{self, State};

/// One end attempt of a run takes at most `END_BOUND`, 10,000 ms, a third of the lease term
/// `tod_core::verbs::LEASE_TERM_MS`: the launch's grace, then `REAP_BOUND` for the kill and the reap.
pub(crate) const END_BOUND: Duration = Duration::from_millis(LEASE_TERM_MS / 3);
/// The kill and the reap behind the grace take at most `REAP_BOUND`, 2,000 ms, of the end bound.
pub(crate) const REAP_BOUND: Duration = Duration::from_millis(2_000);
/// The longest grace a launch takes, 8,000 ms: the end bound less the reap bound.
pub(crate) const MAX_GRACE: Duration = END_BOUND.saturating_sub(REAP_BOUND);

const DEFAULT_GRACE: Duration = Duration::from_secs(2);
const PACE: Duration = Duration::from_millis(1);
/// The system's error number for a status wait that finds no such child.
const ECHILD: i32 = 10;
/// The system's error number for a kill whose target id names no process.
const ESRCH: i32 = 3;

/// The child runs as the host's user, in the host's working directory and process group. The `exec` closes each
/// host descriptor marked close-on-exec; any descriptor open in the host without that mark at a
/// `ChildRunner::submit`, whether inherited from the host's parent or opened by code outside std, reaches the
/// child. The host must close or mark such descriptors close-on-exec before every submit if they must remain
/// private. The end sequence reaps the direct child alone.
#[derive(Clone)]
pub struct Launch {
    program: OsString,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    grace: Duration,
}

impl Launch {
    /// `Command` treats `program` as a path when it holds a slash and searches a bare name on the `PATH` pair
    /// given through `env`, falling back to the system's default search path.
    #[must_use]
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            grace: DEFAULT_GRACE,
        }
    }

    /// The child receives `arg` verbatim as one argument.
    #[must_use]
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// A start returns `Unavailable` where `key` is empty or holds `=` or a NUL byte.
    #[must_use]
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// After closing the child's input, the end sequence waits up to `grace` for exit and kills the child if it
    /// is still running at expiry. The default `grace` is 2 seconds. A `grace` above 8,000 ms returns `Refused`,
    /// so the grace and the 2,000 ms for the kill and the reap fit the end bound of 10,000 ms.
    pub fn grace(mut self, grace: Duration) -> Result<Self, PortError> {
        if grace > MAX_GRACE {
            return Err(PortError::new(
                PortErrorKind::Refused,
                "the grace passes the end bound less the reap bound",
            ));
        }
        self.grace = grace;
        Ok(self)
    }

    pub(crate) fn grace_of(&self) -> Duration {
        self.grace
    }

    pub(crate) fn start(&self) -> Result<(Child, ChildStdin, ChildStdout), PortError> {
        #[cfg(test)]
        STARTS.with(|starts| starts.set(starts.get() + 1));
        let malformed = |key: &OsString| key.is_empty() || key.as_bytes().contains(&b'=');
        if self.env.iter().any(|(key, _)| malformed(key)) {
            return Err(PortError::new(
                PortErrorKind::Unavailable,
                "an environment name is empty or holds '='",
            ));
        }
        let mut child = Command::new(&self.program)
            .args(&self.args)
            .env_clear()
            .envs(self.env.iter().map(|(key, value)| (key, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| unavailable("the child failed to start", &error))?;
        let input = child.stdin.take().expect("the child's input is piped");
        let output = child.stdout.take().expect("the child's output is piped");
        Ok((child, input, output))
    }
}

/// The debug form holds the argument count, the pair count and the grace alone.
impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launch")
            .field("args", &self.args.len())
            .field("env", &self.env.len())
            .field("grace", &self.grace)
            .finish_non_exhaustive()
    }
}

pub(crate) fn unavailable(reason: &str, error: &io::Error) -> PortError {
    let detail = match error.raw_os_error() {
        Some(number) => format!("{reason} (os error {number})"),
        None => reason.to_owned(),
    };
    PortError::new(PortErrorKind::Unavailable, &detail)
}

/// What one end attempt left of the child.
pub(crate) enum Outcome {
    /// The child is collected, or a status wait reported that no such child stands.
    Reaped,
    /// The child stood at the deadline behind a sent kill.
    Late,
    /// The system refused the kill or a status wait, and the child stays with the caller.
    Failed(io::Error),
    /// `status` returned `Status::Stopped`.
    Stuck,
}

pub(crate) fn end(
    child: &mut Child,
    grace_end: Instant,
    deadline: Instant,
    kill: bool,
) -> (Option<Instant>, Outcome) {
    #[cfg(test)]
    let pid = child.id();
    let ahead = if kill { Kill::Owed } else { Kill::Sent };
    loop {
        match status(child, ahead) {
            Ok(Status::Collected) => return (None, Outcome::Reaped),
            Ok(Status::Stopped) => return (None, Outcome::Stuck),
            Ok(Status::Running) | Err(_) => {}
        }
        let now = Instant::now();
        #[cfg(test)]
        let now = clock(pid).unwrap_or(now);
        if now >= grace_end {
            break;
        }
        thread::sleep(PACE.min(grace_end - now));
    }
    let killed = if kill {
        if let Err(error) = self::kill(child) {
            let outcome = match status(child, Kill::Refused) {
                Ok(Status::Collected) => Outcome::Reaped,
                _ => Outcome::Failed(error),
            };
            return (None, outcome);
        }
        Some(Instant::now())
    } else {
        None
    };
    loop {
        let now = Instant::now();
        #[cfg(test)]
        let now = clock(pid).unwrap_or(now);
        if now >= deadline {
            return (killed, Outcome::Late);
        }
        match status(child, Kill::Sent) {
            Ok(Status::Collected) => return (killed, Outcome::Reaped),
            Ok(Status::Stopped) => return (killed, Outcome::Stuck),
            Ok(Status::Running) => thread::sleep(PACE.min(deadline - now)),
            Err(error) => return (killed, Outcome::Failed(error)),
        }
    }
}

/// `kill` treats `ESRCH` as success because the target process is already gone.
pub(crate) fn kill(child: &mut Child) -> io::Result<()> {
    #[cfg(test)]
    if kill_refused(child.id()) {
        return Err(io::Error::from_raw_os_error(1));
    }
    match child.kill() {
        Err(error) if error.raw_os_error() != Some(ESRCH) => Err(error),
        _ => Ok(()),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Running,
    /// The child exited and is collected, or no such child stands.
    Collected,
    /// A traced child's stop or continue. std caches this status, returns it from each later wait and skips the
    /// signal of each later `Child::kill`.
    Stopped,
}

fn classify(waited: ExitStatus) -> Status {
    if waited.code().is_some() || waited.signal().is_some() {
        Status::Collected
    } else {
        Status::Stopped
    }
}

/// `Kill` determines how `status` handles a failed state read.
#[derive(Clone, Copy)]
pub(crate) enum Kill {
    Owed,
    Refused,
    Sent,
}

pub(crate) fn status(child: &mut Child, kill: Kill) -> io::Result<Status> {
    #[cfg(test)]
    if STOP_READ.with(std::cell::Cell::get) {
        child.wait()?;
        return Ok(Status::Stopped);
    }
    let read = status::read(child.id());
    #[cfg(test)]
    let read = if read_fails(child.id()) {
        Err(io::Error::from_raw_os_error(1))
    } else {
        read
    };
    let waited = match read {
        Ok(State::Running | State::Other) => Ok(None),
        Ok(State::Exited(_)) => child.try_wait(),
        Err(error) => match kill {
            Kill::Owed => Err(error),
            Kill::Refused => collect(child),
            Kill::Sent => child.try_wait(),
        },
    };
    match waited {
        Ok(Some(waited)) => Ok(classify(waited)),
        Ok(None) => Ok(Status::Running),
        Err(error) if error.raw_os_error() == Some(ECHILD) => Ok(Status::Collected),
        Err(error) => Err(error),
    }
}

/// `collect` returns `Some(exit)` when it reaps the child and `None` when the child continues running or reports a
/// traced stop. Direct reaping leaves `child`'s cached status unchanged. After `Some(exit)`, `child.id()` may
/// identify another process.
fn collect(child: &Child) -> io::Result<Option<ExitStatus>> {
    let exit = status::collect(child.id())?.and_then(exit);
    #[cfg(test)]
    if let Some(exit) = exit {
        RAW_EXITS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(child.id(), exit);
    }
    Ok(exit)
}

fn exit(raw: i32) -> Option<ExitStatus> {
    let waited = ExitStatus::from_raw(raw);
    (classify(waited) == Status::Collected).then_some(waited)
}

#[cfg(test)]
thread_local! {
    pub(crate) static STOP_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Reaper-refusal tests use `STARTS` to verify that refusal precedes any launch attempt on the calling thread.
    pub(crate) static STARTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// When `CLOCKS` contains `pid`, `end` uses the stored instant for both the `grace_end` and `deadline` checks.
#[cfg(test)]
static CLOCKS: std::sync::Mutex<std::collections::BTreeMap<u32, Instant>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(test)]
fn clock(pid: u32) -> Option<Instant> {
    let clocks = CLOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    clocks.get(&pid).copied()
}

/// `set_clock(pid, None)` returns the end sequence of the child `pid` to the system clock.
#[cfg(test)]
pub(crate) fn set_clock(pid: u32, at: Option<Instant>) {
    let mut clocks = CLOCKS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match at {
        Some(at) => clocks.insert(pid, at),
        None => clocks.remove(&pid),
    };
}

/// While `REFUSED_KILLS` holds a child's id, `kill` simulates a refused kill of that child by returning OS error 1.
#[cfg(test)]
static REFUSED_KILLS: std::sync::Mutex<std::collections::BTreeSet<u32>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

#[cfg(test)]
fn kill_refused(pid: u32) -> bool {
    let refused = REFUSED_KILLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&pid);
    let mut kills = KILLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (refusals, signals) = kills.entry(pid).or_default();
    *(if refused { refusals } else { signals }) += 1;
    refused
}

#[cfg(test)]
static KILLS: std::sync::Mutex<std::collections::BTreeMap<u32, (u32, u32)>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(test)]
pub(crate) fn kills(pid: u32) -> (u32, u32) {
    let kills = KILLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    kills.get(&pid).copied().unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn refuse_kill(pid: u32, refused: bool) {
    let mut kills = REFUSED_KILLS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if refused {
        kills.insert(pid);
    } else {
        kills.remove(&pid);
    }
}

/// While `FAILED_READS` holds a child's id, `status` replaces each state read of that child with OS error 1.
#[cfg(test)]
static FAILED_READS: std::sync::Mutex<std::collections::BTreeSet<u32>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

#[cfg(test)]
fn read_fails(pid: u32) -> bool {
    FAILED_READS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&pid)
}

/// `fail_reads` adds `pid` to `FAILED_READS`; dropping the returned guard removes it.
#[cfg(test)]
pub(crate) fn fail_reads(pid: u32) -> FailedReads {
    FAILED_READS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(pid);
    FailedReads(pid)
}

#[cfg(test)]
pub(crate) struct FailedReads(u32);

#[cfg(test)]
impl Drop for FailedReads {
    fn drop(&mut self) {
        FAILED_READS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// `RAW_EXITS` preserves directly reaped exit statuses for test assertions.
#[cfg(test)]
static RAW_EXITS: std::sync::Mutex<std::collections::BTreeMap<u32, ExitStatus>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

#[cfg(test)]
pub(crate) fn raw_exit(pid: u32) -> Option<ExitStatus> {
    RAW_EXITS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&pid)
}

/// Tests use `collected` to recover an available exit status after `Status::Collected`.
#[cfg(test)]
pub(crate) fn collected(child: &mut Child) -> Option<ExitStatus> {
    raw_exit(child.id()).or_else(|| child.try_wait().ok().flatten())
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use tod_core::port_error::PortErrorKind;

    use super::{END_BOUND, Launch, MAX_GRACE, Outcome, REAP_BOUND, Status, classify, end, exit};
    use crate::roles;
    use std::process::ExitStatus;

    const PACE: Duration = Duration::from_millis(1);

    #[test]
    fn a_stop_or_continue_status_classifies_as_stopped() {
        for (raw, expected) in [
            (0x137f, Status::Stopped),
            (0x057f, Status::Stopped),
            (0xffff, Status::Stopped),
            (0x0009, Status::Collected),
            (0x0086, Status::Collected),
            (0x0000, Status::Collected),
            (0x0100, Status::Collected),
        ] {
            assert_eq!(
                classify(ExitStatus::from_raw(raw)),
                expected,
                "the wait status {raw:#06x}: an exit code or a terminating signal alone is a collection"
            );
        }
    }

    #[test]
    fn a_wait_status_is_an_exit_by_its_code_or_its_terminating_signal_alone() {
        for (raw, expected) in [
            (0x137f, None),
            (0x057f, None),
            (0xffff, None),
            (0x0009, Some((None, Some(9)))),
            (0x0086, Some((None, Some(6)))),
            (0x0000, Some((Some(0), None))),
            (0x0100, Some((Some(1), None))),
        ] {
            assert_eq!(
                exit(raw).map(|exit| (exit.code(), exit.signal())),
                expected,
                "the wait status {raw:#06x}: a stop or a continue is no exit, and an exit holds its code or its terminating signal"
            );
        }
    }

    #[test]
    fn a_launch_refuses_a_grace_one_millisecond_above_the_bound() {
        assert_eq!(
            (END_BOUND, REAP_BOUND, MAX_GRACE),
            (
                Duration::from_millis(10_000),
                Duration::from_millis(2_000),
                Duration::from_millis(8_000)
            ),
            "the end bound is a third of the lease term, and the grace takes what the reap bound leaves of it"
        );
        let refused = Launch::new("/bin/true").grace(Duration::from_millis(8_001));
        assert!(
            matches!(&refused, Err(error) if error.kind() == PortErrorKind::Refused
                && error.detail() == "the grace passes the end bound less the reap bound"),
            "a grace one millisecond above 8,000 ms is Refused with the named reason: {refused:?}"
        );
        let taken = Launch::new("/bin/true")
            .grace(Duration::from_millis(8_000))
            .expect("a grace of 8,000 ms is taken");
        assert_eq!(
            taken.grace_of(),
            Duration::from_millis(8_000),
            "the launch holds the bound as its grace"
        );
    }

    #[test]
    fn a_launch_with_no_grace_set_has_two_seconds() {
        assert_eq!(Launch::new("/bin/true").grace_of(), Duration::from_secs(2));
        let set = Launch::new("/bin/true")
            .grace(Duration::from_millis(7))
            .expect("a grace inside the bound");
        assert_eq!(
            set.grace_of(),
            Duration::from_millis(7),
            "a launch holds the grace it was given"
        );
    }

    #[test]
    fn a_launch_debug_form_holds_counts_and_the_grace_alone() {
        let launch = Launch::new("/bin/programword")
            .arg("argword")
            .env("NAMEWORD", "valueword");
        let form = format!("{launch:?}");
        for word in ["programword", "argword", "NAMEWORD", "valueword"] {
            assert!(
                !form.contains(word),
                "the debug form holds no program, argument or pair: {form}"
            );
        }
        assert!(
            form.contains("args: 1") && form.contains("env: 1") && form.contains("grace: 2s"),
            "the debug form holds the two counts and the grace: {form}"
        );
    }

    struct HeldClock(u32);

    impl Drop for HeldClock {
        fn drop(&mut self) {
            super::set_clock(self.0, None);
        }
    }

    #[test]
    fn end_kills_a_child_alone_where_the_grace_expires() {
        let guard = Duration::from_secs(20);
        for (hold_input, grace, expected) in [
            (false, Duration::from_millis(200), (false, Some(0), None)),
            (true, Duration::ZERO, (true, None, Some(9))),
        ] {
            let (mut child, input, _output) =
                Launch::new("/bin/sh").start().expect("the shell starts");
            let held = hold_input.then_some(input);
            let clock = HeldClock(child.id());
            if !hold_input {
                super::set_clock(clock.0, Some(Instant::now()));
            }
            let (done, result) = mpsc::channel();
            thread::spawn(move || {
                let grace_end = Instant::now() + grace;
                let ended = end(&mut child, grace_end, grace_end + REAP_BOUND, true);
                let _ = done.send((ended, child));
            });
            let ((killed, outcome), mut child) = result
                .recv_timeout(guard)
                .expect("end returns inside the hang guard");
            drop(clock);
            assert!(
                matches!(outcome, Outcome::Reaped),
                "end collects the child inside its deadline"
            );
            assert!(
                !Path::new(&format!("/proc/{}", child.id()))
                    .try_exists()
                    .expect("the lookup in /proc succeeds"),
                "end collected the child before returning"
            );
            let status = child
                .try_wait()
                .expect("the collected status")
                .expect("the child exited");
            assert_eq!((killed.is_some(), status.code(), status.signal()), expected);
            drop(held);
        }
    }

    #[test]
    fn end_sends_the_kill_only_where_its_flag_holds() {
        let (mut child, input, _output) = Launch::new("/bin/sh").start().expect("the shell starts");
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let now = Instant::now();
            let unkilled = end(&mut child, now, now, false);
            let standing = child.try_wait().map(|status| status.is_none());
            let now = Instant::now();
            let killed = end(&mut child, now, now + REAP_BOUND, true);
            let _ = done.send((unkilled, standing, killed, child));
        });
        let ((first_kill, first), standing, (second_kill, second), mut child) = result
            .recv_timeout(Duration::from_secs(20))
            .expect("both calls return inside the hang guard");
        assert!(
            first_kill.is_none() && matches!(first, Outcome::Late),
            "with its flag unset, end sends no kill and returns at the deadline"
        );
        assert!(
            matches!(standing, Ok(true)),
            "the shell, whose input stays open, runs on behind the first call"
        );
        assert!(
            second_kill.is_some() && matches!(second, Outcome::Reaped),
            "with its flag set, end kills and reaps the child"
        );
        let status = child
            .try_wait()
            .expect("the collected status")
            .expect("the child exited");
        assert_eq!(
            status.signal(),
            Some(9),
            "the second call's kill ends the child"
        );
        drop(input);
    }

    #[test]
    fn end_counts_a_child_that_another_wait_collected_as_reaped_and_sends_no_kill() {
        let (mut child, input, _output) = Launch::new("/bin/sh").start().expect("the shell starts");
        drop(input);
        let pid = child.id();
        let (waited, read, (killed, outcome)) = roles::guarded("the wait and the end", move || {
            let waited = child.wait();
            let read = crate::status::read(pid);
            let now = Instant::now();
            (waited, read, end(&mut child, now, now + REAP_BOUND, true))
        });
        assert!(
            matches!(&waited, Ok(status) if status.code() == Some(0)),
            "the case's own wait collects the shell's exit at its input's end: {waited:?}"
        );
        assert!(
            roles::gone(pid),
            "the case's wait takes the id out of the process table"
        );
        assert!(
            matches!(&read, Err(error) if error.raw_os_error() == Some(super::ECHILD)),
            "a read of the state of an id that is no child of the host fails with ECHILD: {read:?}"
        );
        assert!(
            matches!(outcome, Outcome::Reaped),
            "end counts an id that is no child of the host as collected"
        );
        assert!(
            killed.is_none(),
            "end, with its kill owed, sends no kill to an id that is no child of the host"
        );
    }

    #[test]
    fn end_sends_the_owed_kill_and_collects_the_child_where_every_state_read_fails() {
        let grace = Duration::from_millis(20);
        let (mut child, input, _output) = Launch::new("/bin/sh").start().expect("the shell starts");
        let pid = child.id();
        let failed = super::fail_reads(pid);
        let ((killed, outcome), grace_end, mut child) =
            roles::guarded("the end attempt", move || {
                let grace_end = Instant::now() + grace;
                let ended = end(&mut child, grace_end, grace_end + REAP_BOUND, true);
                (ended, grace_end, child)
            });
        assert!(
            matches!(outcome, Outcome::Reaped),
            "the attempt collects the child that runs on, though each read of its state fails"
        );
        assert!(
            killed.is_some_and(|killed| killed >= grace_end),
            "a failed read inside the grace is no news: the owed kill goes out at the grace's end"
        );
        assert!(
            roles::gone(pid),
            "the wait behind the kill takes the child's id out of the process table"
        );
        let status = child
            .try_wait()
            .expect("the collected status")
            .expect("the child exited");
        assert_eq!(
            (status.code(), status.signal()),
            (None, Some(9)),
            "the attempt's kill ended the shell, whose input stays open"
        );
        drop((failed, input));

        let grace = Duration::from_millis(200);
        let (mut child, input, _output) = Launch::new("/bin/sh").start().expect("the shell starts");
        drop(input);
        let pid = child.id();
        let failed = super::fail_reads(pid);
        let clock = HeldClock(pid);
        let begun = Instant::now();
        super::set_clock(pid, Some(begun));
        let grace_end = begun + grace;
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let ended = end(&mut child, grace_end, grace_end + REAP_BOUND, true);
            let _ = done.send((ended, child));
        });
        let mut paces = 0;
        while !roles::exited(pid) && !roles::gone(pid) {
            paces += 1;
            assert!(paces < roles::BOUND, "the shell exits at its input's end");
            thread::sleep(PACE);
        }
        while Instant::now() < grace_end {
            thread::sleep(PACE);
        }
        super::set_clock(pid, Some(grace_end));
        let ((killed, outcome), mut child) = result
            .recv_timeout(roles::HANG_GUARD)
            .expect("end returns inside the hang guard");
        drop(clock);
        assert!(
            matches!(outcome, Outcome::Reaped),
            "the attempt collects the child that exited inside its grace, though each read of its state fails"
        );
        assert!(
            killed.is_some_and(|killed| killed >= grace_end),
            "while the kill is owed a failed read opens no wait: the attempt, whose clock stood inside its grace until the shell had exited, sends its kill at the grace's end"
        );
        assert!(
            roles::gone(pid),
            "the wait behind the kill takes the child's id out of the process table"
        );
        let status = child
            .try_wait()
            .expect("the collected status")
            .expect("the child exited");
        assert_eq!(
            (status.code(), status.signal()),
            (Some(0), None),
            "the wait behind the kill collects the shell's own exit at its input's end"
        );
        drop(failed);
    }
}
