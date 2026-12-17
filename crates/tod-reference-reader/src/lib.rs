#![forbid(unsafe_code)]

use std::cell::OnceCell;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Deserializer};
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

type Output = io::Result<Zeroizing<Vec<u8>>>;

pub struct Ended {
    output: Receiver<Output>,
    got: OnceCell<Output>,
}

impl Ended {
    /// `within` waits up to `deadline` for a read result. A result, including an I/O error, makes this and later
    /// calls return `true`.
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
        let mut child = command.spawn().map_err(|_| Fault::Start)?;
        let Some(stdout) = child.stdout.take() else {
            return Err(killed(child, Fault::Start));
        };
        let (sender, output) = mpsc::channel();
        let reading = move || {
            let _ = sender.send(bounded(stdout));
        };
        if thread::Builder::new().spawn(reading).is_err() {
            return Err(killed(child, Fault::Start));
        }
        let ended = Ended {
            output,
            got: OnceCell::new(),
        };
        if !(self.wait)(&ended, self.deadline) {
            return Err(killed(child, Fault::Late));
        }
        let output = match ended.got.into_inner() {
            Some(Ok(output)) => output,
            Some(Err(_)) => return Err(killed(child, Fault::Status)),
            None => return Err(killed(child, Fault::Late)),
        };
        if output.len() > BOUND {
            return Err(killed(child, Fault::Long));
        }
        let ended = child.wait().map_err(|_| Fault::Status)?;
        if !ended.success() {
            return Err(Fault::Status);
        }
        let answer: Answer = serde_json::from_slice(&output).map_err(|_| Fault::Answer)?;
        let Parameter { kind: held, value } = answer.parameter;
        if kind == Kind::Sealed && held != SEALED {
            return Err(Fault::Clear);
        }
        Ok(value.0)
    }
}

fn named(reference: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"_./-".contains(&byte);
    !reference.is_empty() && !reference.starts_with('-') && reference.bytes().all(allowed)
}

fn killed(mut child: Child, fault: Fault) -> Fault {
    let _ = child.kill();
    let _ = child.wait();
    fault
}

fn bounded(mut stdout: ChildStdout) -> Output {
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

#[derive(Deserialize)]
struct Answer {
    #[serde(rename = "Parameter")]
    parameter: Parameter,
}

#[derive(Deserialize)]
struct Parameter {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "Value")]
    value: Value,
}

struct Value(Zeroizing<String>);

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(|text| Self(Zeroizing::new(text)))
    }
}
