#![forbid(unsafe_code)]

use std::cell::OnceCell;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use serde_json::{Map, Value};
pub use zeroize::Zeroizing;

/// A read accepts at most `BOUND` bytes of client output.
pub const BOUND: usize = 16 * 1024;

/// The client's arguments ahead of the region's value.
pub const ARGUMENTS: [&str; 11] = [
    "ssm",
    "get-parameter",
    "--with-decryption",
    "--output",
    "json",
    "--no-cli-pager",
    "--cli-connect-timeout",
    "2",
    "--cli-read-timeout",
    "5",
    "--region",
];

/// The child's environment beside `HOME`.
pub const ENVIRONMENT: [(&str, &str); 6] = [
    ("AWS_CONFIG_FILE", "/dev/null"),
    ("AWS_SHARED_CREDENTIALS_FILE", "/dev/null"),
    ("AWS_METADATA_SERVICE_NUM_ATTEMPTS", "1"),
    ("AWS_METADATA_SERVICE_TIMEOUT", "1"),
    ("AWS_MAX_ATTEMPTS", "1"),
    ("AWS_CLI_SESSION_ID_DISABLED", "true"),
];

/// The period at which a read checks whether a child that closed its output has exited.
pub const EXIT_POLL: Duration = Duration::from_millis(1);

/// The answer's `Type` of a sealed value.
pub const SEALED: &str = "SecureString";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sealed,
    Plain,
}

/// `Fault` exposes only the failure category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Reference,
    Start,
    Late,
    Status,
    Long,
    Answer,
    Clear,
}

impl Fault {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Start => "start",
            Self::Late => "late",
            Self::Status => "status",
            Self::Long => "long",
            Self::Answer => "answer",
            Self::Clear => "clear",
        }
    }
}

type Output = Result<Zeroizing<Vec<u8>>, Fault>;

pub struct Ended {
    output: Receiver<Output>,
    got: OnceCell<Output>,
}

impl Ended {
    /// `within` waits up to `deadline` for a read result. A result, including a fault, makes this and later calls
    /// return `true`.
    #[must_use]
    pub fn within(&self, deadline: Duration) -> bool {
        if self.got.get().is_none()
            && let Ok(output) = self.output.recv_timeout(deadline)
        {
            let _ = self.got.set(output);
        }
        self.got.get().is_some()
    }
}

/// `Box::new(Ended::within)` waits on the system's clock.
pub type Wait = Box<dyn Fn(&Ended, Duration) -> bool + Send + Sync>;

pub struct Reader {
    client: PathBuf,
    region: String,
    home: PathBuf,
    deadline: Duration,
    wait: Wait,
}

impl Reader {
    #[must_use]
    pub fn new(
        client: PathBuf,
        region: String,
        home: PathBuf,
        deadline: Duration,
        wait: Wait,
    ) -> Self {
        Self {
            client,
            region,
            home,
            deadline,
            wait,
        }
    }

    /// `read` requests `reference` as a decrypted parameter of the reader's region.
    ///
    /// # Errors
    ///
    /// `read` returns `Fault::Reference` before starting the client when `named(reference)` returns `false`.
    pub fn read(&self, reference: &str, kind: Kind) -> Result<Zeroizing<String>, Fault> {
        if !named(reference) {
            return Err(Fault::Reference);
        }
        let mut child = self.command(reference).spawn().map_err(|_| Fault::Start)?;
        let stdout = child.stdout.take();
        let child = Arc::new(Mutex::new(child));
        let output = stdout.ok_or(Fault::Start);
        let output = output.and_then(|stdout| self.output(stdout, &child));
        let output = output.map_err(|fault| killed(&child, fault))?;
        answer(&output, kind)
    }

    fn command(&self, reference: &str) -> Command {
        let mut command = Command::new(&self.client);
        command
            .args(ARGUMENTS)
            .args([self.region.as_str(), "--name", reference]);
        command
            .env_clear()
            .envs(ENVIRONMENT)
            .env("HOME", &self.home);
        command.current_dir(&self.home);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command
    }

    /// `output` returns the child's output once the child has ended with status 0, inside the wait's deadline.
    fn output(&self, stdout: ChildStdout, child: &Arc<Mutex<Child>>) -> Output {
        let (sender, output) = mpsc::channel();
        let watched = Arc::clone(child);
        let reading = move || {
            let _ = sender.send(ended(stdout, &watched));
        };
        thread::Builder::new()
            .spawn(reading)
            .map_err(|_| Fault::Start)?;
        let ended = Ended {
            output,
            got: OnceCell::new(),
        };
        let passed = (self.wait)(&ended, self.deadline);
        match (passed, ended.got.into_inner()) {
            (true, Some(output)) => output,
            _ => Err(Fault::Late),
        }
    }
}

/// `ended` reads the child's output to its end and then polls the child every `EXIT_POLL` until it has exited.
fn ended(stdout: ChildStdout, child: &Mutex<Child>) -> Output {
    let output = bounded(stdout).map_err(|_| Fault::Status)?;
    if output.len() > BOUND {
        return Err(Fault::Long);
    }
    loop {
        let exited = locked(child).try_wait();
        match exited {
            Ok(Some(status)) if status.success() => return Ok(output),
            Ok(Some(_)) | Err(_) => return Err(Fault::Status),
            Ok(None) => thread::sleep(EXIT_POLL),
        }
    }
}

fn answer(output: &[u8], kind: Kind) -> Result<Zeroizing<String>, Fault> {
    let mut answer: Map<String, Value> =
        serde_json::from_slice(output).map_err(|_| Fault::Answer)?;
    let Some(Value::Object(mut parameter)) = answer.remove("Parameter") else {
        return Err(Fault::Answer);
    };
    let value = match parameter.remove("Value") {
        Some(Value::String(value)) => Zeroizing::new(value),
        _ => return Err(Fault::Answer),
    };
    let Some(Value::String(held)) = parameter.remove("Type") else {
        return Err(Fault::Answer);
    };
    if kind == Kind::Sealed && held != SEALED {
        return Err(Fault::Clear);
    }
    Ok(value)
}

fn named(reference: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"_./-".contains(&byte);
    !reference.is_empty() && !reference.starts_with('-') && reference.bytes().all(allowed)
}

fn locked(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

fn killed(child: &Mutex<Child>, fault: Fault) -> Fault {
    let mut child = locked(child);
    match child.kill() {
        Ok(()) => drop(child.wait()),
        Err(_) => drop(child.try_wait()),
    }
    fault
}

fn bounded(mut stdout: ChildStdout) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut buffer = Zeroizing::new(vec![0; BOUND + 1]);
    let mut filled = 0;
    while filled < buffer.len() {
        match stdout.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    buffer.truncate(filled);
    Ok(buffer)
}
