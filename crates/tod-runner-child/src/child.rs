use std::ffi::OsString;
use std::fmt;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};

const DEFAULT_GRACE: Duration = Duration::from_secs(2);
const PACE: Duration = Duration::from_millis(1);
/// The system's error number for a status wait that finds no such child.
const ECHILD: i32 = 10;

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
    /// is still running at expiry. The default `grace` is 2 seconds.
    #[must_use]
    pub fn grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    pub(crate) fn grace_of(&self) -> Duration {
        self.grace
    }

    pub(crate) fn start(&self) -> Result<(Child, ChildStdin, ChildStdout), PortError> {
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

/// `Ok` once the child is collected, or once a status wait reports that no such child stands, which sends no
/// kill. A refused kill of a child that still runs returns its error at once and leaves `child` to the caller.
pub(crate) fn reap(child: &mut Child, grace: Duration) -> io::Result<()> {
    let deadline = Instant::now().checked_add(grace);
    loop {
        match status(child)? {
            Some(()) => return Ok(()),
            None if deadline.is_none_or(|deadline| Instant::now() < deadline) => {
                thread::sleep(PACE);
            }
            None => break,
        }
    }
    if let Err(error) = child.kill() {
        return match status(child)? {
            Some(()) => Ok(()),
            None => Err(error),
        };
    }
    match child.wait() {
        Ok(exited) => terminal(exited),
        Err(error) if error.raw_os_error() == Some(ECHILD) => Ok(()),
        Err(error) => Err(error),
    }
}

/// `Ok` for an exit code or a terminating signal; a stop or continue status of a traced child is an error, since
/// std keeps that status and sends the child no later signal.
fn terminal(exited: ExitStatus) -> io::Result<()> {
    if exited.code().is_some() || exited.signal().is_some() {
        Ok(())
    } else {
        Err(io::Error::other("the child stopped rather than exited"))
    }
}

/// `Some` where the child has exited and is collected, or where no such child stands.
fn status(child: &mut Child) -> io::Result<Option<()>> {
    match child.try_wait() {
        Ok(Some(exited)) => terminal(exited).map(|()| Some(())),
        Ok(None) => Ok(None),
        Err(error) if error.raw_os_error() == Some(ECHILD) => Ok(Some(())),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::{Launch, reap};

    #[test]
    fn a_launch_with_no_grace_set_has_two_seconds() {
        assert_eq!(Launch::new("/bin/true").grace_of(), Duration::from_secs(2));
        let set = Launch::new("/bin/true").grace(Duration::from_millis(7));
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

    #[test]
    fn reap_kills_a_child_alone_where_the_grace_expires() {
        let shell = |line: &str| {
            Command::new("/bin/sh")
                .args(["-c", line])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .expect("the shell starts")
        };
        let collected = |child: &Child| {
            !Path::new(&format!("/proc/{}", child.id()))
                .try_exists()
                .expect("the lookup in /proc succeeds")
        };
        let mut exits = shell("read -r line; exit 0");
        drop(exits.stdin.take());
        reap(&mut exits, Duration::from_millis(200)).expect("the reap of an exiting child");
        assert!(collected(&exits), "reap collects the exiting child");
        let status = exits.try_wait().expect("the collected status");
        assert_eq!(
            status.map(|status| (status.code(), status.signal())),
            Some((Some(0), None)),
            "a child that exits at its input's end inside the grace receives no kill"
        );
        let mut stalls = shell("read -r line");
        let held = stalls.stdin.take();
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let reaped = reap(&mut stalls, Duration::ZERO);
            let _ = done.send((reaped, stalls));
        });
        let (reaped, mut stalls) = result
            .recv_timeout(Duration::from_secs(20))
            .expect("the reap of a stalling child returns inside the hang guard");
        reaped.expect("the reap of a stalling child");
        assert!(collected(&stalls), "reap collects the killed child");
        drop(held);
        let status = stalls.try_wait().expect("the collected status");
        assert_eq!(
            status.and_then(|status| status.signal()),
            Some(9),
            "a child that outlives the grace is killed and collected"
        );
    }
}
