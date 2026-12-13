use std::ffi::OsString;
use std::fmt;
use std::io;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use tod_core::port_error::{PortError, PortErrorKind};

const DEFAULT_GRACE: Duration = Duration::from_secs(2);
const PACE: Duration = Duration::from_millis(1);

#[derive(Clone)]
pub struct Launch {
    program: OsString,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    grace: Duration,
}

impl Launch {
    #[must_use]
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            grace: DEFAULT_GRACE,
        }
    }

    #[must_use]
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    #[must_use]
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    #[must_use]
    pub fn grace(mut self, grace: Duration) -> Self {
        self.grace = grace;
        self
    }

    pub(crate) fn grace_of(&self) -> Duration {
        self.grace
    }

    pub(crate) fn start(&self) -> Result<(Child, ChildStdin, ChildStdout), PortError> {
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

pub(crate) fn reap(mut child: Child, grace: Duration) {
    let deadline = Instant::now().checked_add(grace);
    loop {
        match child.try_wait() {
            Ok(None) if deadline.is_none_or(|deadline| Instant::now() < deadline) => {
                thread::sleep(PACE);
            }
            Ok(None) => break,
            Ok(Some(_)) | Err(_) => return,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}
