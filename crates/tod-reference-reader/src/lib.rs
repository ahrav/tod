#![forbid(unsafe_code)]

use std::cell::OnceCell;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::marker::PhantomData;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};
pub use zeroize::Zeroizing;

/// The largest client output that `Reader::read` accepts, in bytes. The reader consumes at most one additional byte
/// to distinguish an output of exactly `BOUND` bytes from overflow, which returns [`Fault::Long`].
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

/// An operator call accepts at most `OPERATOR_BOUND` bytes of output.
pub const OPERATOR_BOUND: usize = 1024 * 1024;

/// The client's arguments of an operator call ahead of the region's value.
pub const OPERATOR_ARGUMENTS: [&str; 10] = [
    "tod-front",
    "operator",
    "--output",
    "json",
    "--no-cli-pager",
    "--cli-connect-timeout",
    "2",
    "--cli-read-timeout",
    "30",
    "--region",
];

/// `post` appends `self.region` immediately after `INTAKE_ARGUMENTS`.
pub const INTAKE_ARGUMENTS: [&str; 12] = [
    "tod-front",
    "intake",
    "--output",
    "json",
    "--no-cli-pager",
    "--cli-connect-timeout",
    "2",
    "--cli-read-timeout",
    "30",
    "--event",
    "fileb://event",
    "--region",
];

/// `Reader::post` reads at most `ERROR_BOUND` bytes of the child's standard error.
pub const ERROR_BOUND: usize = 4_096;

pub const MODEL: &str = include_str!("operator-model.json");

pub const INTAKE_MODEL: &str = include_str!("intake-model.json");

/// `MODEL_PATH` is relative to the client's home directory.
pub const MODEL_PATH: &str = ".aws/models/tod-front/2026-12-19/service-2.json";

/// The child's environment beside `HOME`.
pub const ENVIRONMENT: [(&str, &str); 7] = [
    ("AWS_CONFIG_FILE", "/dev/null"),
    ("AWS_SHARED_CREDENTIALS_FILE", "/dev/null"),
    ("AWS_METADATA_SERVICE_NUM_ATTEMPTS", "1"),
    ("AWS_METADATA_SERVICE_TIMEOUT", "1"),
    ("AWS_MAX_ATTEMPTS", "1"),
    ("AWS_CLI_SESSION_ID_DISABLED", "true"),
    ("BOTO_CONFIG", "/dev/null"),
];

/// The client loads command aliases from `.aws/cli/alias` and service models from `.aws/models` under its home.
pub const OVERRIDES: [&str; 2] = [".aws/cli/alias", ".aws/models"];

/// The period at which a read checks whether a child that closed its output has exited.
pub const EXIT_POLL: Duration = Duration::from_millis(1);

/// The longest a read waits for a child's exit after it kills the child.
pub const REAP: Duration = Duration::from_secs(1);

/// The answer's `Type` of a sealed value.
pub const SEALED: &str = "SecureString";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A value whose `Type` is [`SEALED`].
    Sealed,
    /// A value of any `Type`.
    Plain,
}

/// `Fault` exposes only the failure category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Reference,
    Home,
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
            Self::Home => "home",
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

/// An operator child's exit status, `None` where a signal ended it, beside its output.
pub type Operated = (Option<i32>, Zeroizing<Vec<u8>>);

/// `status` is `None` where a signal ended the child.
pub struct Posted {
    pub status: Option<i32>,
    pub output: Zeroizing<Vec<u8>>,
    /// `error` holds the first `ERROR_BOUND` bytes of the child's standard error, or all bytes if shorter. A read failure
    /// leaves `error` empty.
    pub error: Zeroizing<Vec<u8>>,
}

pub struct Ended {
    output: Receiver<Output>,
    got: OnceCell<Output>,
    begun: Instant,
}

impl Ended {
    #[must_use]
    pub fn within(&self, deadline: Duration) -> bool {
        let left = deadline.saturating_sub(self.begun.elapsed());
        if self.got.get().is_none()
            && let Ok(output) = self.output.recv_timeout(left)
            && self.begun.elapsed() < deadline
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
        let words = [&ARGUMENTS[..], &[self.region.as_str(), "--name", reference]].concat();
        let ahead = |_: &Path| Ok(((), Stdio::null()));
        let (_, _child, output) = self.run(&words, ended, Fault::Start, ahead)?;
        answer(&output, kind)
    }

    pub fn operate(&self, front: &str, request: &str) -> Result<Operated, Fault> {
        let mut words = OPERATOR_ARGUMENTS.to_vec();
        words.extend([self.region.as_str(), "--endpoint-url", front]);
        words.extend(["--cli-input-json", request]);
        let ahead = |home: &Path| Ok((Placed::new(home, MODEL)?, Stdio::null()));
        let (_model, child, output) = self.run(&words, operated, Fault::Status, ahead)?;
        let status = exited(&child.0).ok().flatten().ok_or(Fault::Status)?;
        Ok((status.code(), output))
    }

    /// `post` starts the client at most once.
    ///
    /// # Errors
    ///
    /// `post` returns `Fault::Home` or `Fault::Start` before the client starts. After `Fault::Long` or `Fault::Status`,
    /// the front may hold the event.
    pub fn post(&self, front: &str, event: &[u8]) -> Result<Posted, Fault> {
        let mut words = INTAKE_ARGUMENTS.to_vec();
        words.extend([self.region.as_str(), "--endpoint-url", front]);
        let ahead = |home: &Path| {
            let model = Placed::new(home, INTAKE_MODEL)?;
            let copy = Copied::new(home, event).map_err(|_| Fault::Home)?;
            let (error, child) = unnamed(&home.join("error")).map_err(|_| Fault::Home)?;
            Ok(((model, copy, error), Stdio::from(child)))
        };
        let ((_model, _copy, error), child, output) =
            self.run(&words, operated, Fault::Status, ahead)?;
        let status = exited(&child.0).ok().flatten().ok_or(Fault::Status)?;
        let told = taken(error.take(ERROR_BOUND as u64), ERROR_BOUND);
        Ok(Posted {
            status: status.code(),
            output,
            error: told.unwrap_or_default(),
        })
    }

    fn run<G>(
        &self,
        words: &[&str],
        end: End,
        unspawned: Fault,
        ahead: impl FnOnce(&Path) -> Result<(G, Stdio), Fault>,
    ) -> Result<(G, Held, Zeroizing<Vec<u8>>), Fault> {
        if !self.client.is_absolute() || !self.home.is_absolute() {
            return Err(Fault::Start);
        }
        // Collecting `components` strips a trailing `/` or `/.` from a named home path, so `is_symlink` checks the
        // home entry itself.
        if self.home.components().collect::<PathBuf>().is_symlink() {
            return Err(Fault::Home);
        }
        let resolved = (fs::canonicalize(&self.client), fs::canonicalize(&self.home));
        if resolved.1.as_ref().is_ok_and(|home| steered(home)) {
            return Err(Fault::Home);
        }
        let (Ok(client), Ok(home)) = resolved else {
            return Err(Fault::Start);
        };
        let (guard, error) = ahead(&home)?;
        let begun = Instant::now();
        let spawned = self.command(&client, &home, words, error).spawn();
        let mut child = spawned.map_err(|_| Fault::Start)?;
        let stdout = child.stdout.take();
        let child = Held(Arc::new(Mutex::new(child)));
        let stdout = stdout.ok_or(Fault::Start)?;
        let output = self.output(stdout, &child.0, begun, end, unspawned)?;
        Ok((guard, child, output))
    }

    fn command(&self, client: &Path, home: &Path, words: &[&str], error: Stdio) -> Command {
        let mut command = Command::new(client);
        command.args(words);
        command.env_clear().envs(ENVIRONMENT).env("HOME", home);
        command.current_dir(home);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(error);
        command
    }

    /// `output` returns `end`'s result if `self.wait` reports completion within `self.deadline`.
    fn output(
        &self,
        stdout: ChildStdout,
        child: &Arc<Mutex<Child>>,
        begun: Instant,
        end: End,
        unspawned: Fault,
    ) -> Output {
        let (sender, output) = mpsc::channel();
        let watched = Arc::clone(child);
        let reading = move || {
            let poll: Poll = Box::new(move || {
                let status = exited(&watched)?;
                if status.is_none() {
                    thread::sleep(EXIT_POLL);
                }
                Ok(status)
            });
            let _ = sender.send(end(stdout, poll));
        };
        let reading = thread::Builder::new()
            .spawn(reading)
            .map_err(|_| unspawned)?;
        let end = Ended {
            output,
            got: OnceCell::new(),
            begun,
        };
        let in_time = (self.wait)(&end, self.deadline);
        match (in_time, end.got.into_inner()) {
            (true, Some(output)) => {
                let _ = reading.join();
                output
            }
            _ => Err(Fault::Late),
        }
    }
}

type Poll = Box<dyn FnMut() -> io::Result<Option<ExitStatus>> + Send>;

type End = fn(ChildStdout, Poll) -> Output;

fn ended(stdout: impl Read, poll: impl FnMut() -> io::Result<Option<ExitStatus>>) -> Output {
    finished(bounded(stdout), BOUND, ExitStatus::success, poll)
}

fn operated(stdout: impl Read, poll: impl FnMut() -> io::Result<Option<ExitStatus>>) -> Output {
    let output = taken(stdout, OPERATOR_BOUND);
    finished(output, OPERATOR_BOUND, |_| true, poll)
}

fn finished(
    output: io::Result<Zeroizing<Vec<u8>>>,
    bound: usize,
    accepted: fn(&ExitStatus) -> bool,
    mut poll: impl FnMut() -> io::Result<Option<ExitStatus>>,
) -> Output {
    let output = output.map_err(|_| Fault::Status)?;
    if output.len() > bound {
        return Err(Fault::Long);
    }
    loop {
        match poll() {
            Ok(Some(status)) if accepted(&status) => return Ok(output),
            Ok(Some(_)) | Err(_) => return Err(Fault::Status),
            Ok(None) => continue,
        }
    }
}

fn answer(output: &[u8], kind: Kind) -> Result<Zeroizing<String>, Fault> {
    let text = std::str::from_utf8(output).map_err(|_| Fault::Answer)?;
    let Answer(Parameter { held, value }) =
        serde_json::from_str(text).map_err(|_| Fault::Answer)?;
    if kind == Kind::Sealed && held != SEALED {
        return Err(Fault::Clear);
    }
    Ok(value)
}

/// `Answer` reads an object that holds `Parameter` exactly once and ignores its other members.
struct Answer(Parameter);

/// `Parameter` reads an object that holds the strings `Type` and `Value` exactly once each and ignores its other
/// members.
struct Parameter {
    held: String,
    value: Zeroizing<String>,
}

impl<'de> Deserialize<'de> for Answer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Members::<Self>(PhantomData))
    }
}

impl<'de> Deserialize<'de> for Parameter {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Members::<Self>(PhantomData))
    }
}

struct Members<T>(PhantomData<T>);

impl<'de> Visitor<'de> for Members<Answer> {
    type Value = Answer;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Err(E::custom("a string in the place of an object"))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Answer, A::Error> {
        let mut parameter = None;
        while let Some(name) = map.next_key::<String>()? {
            if name != "Parameter" {
                map.next_value::<IgnoredAny>()?;
            } else if parameter.replace(map.next_value::<Parameter>()?).is_some() {
                return Err(de::Error::duplicate_field("Parameter"));
            }
        }
        parameter
            .map(Answer)
            .ok_or_else(|| de::Error::missing_field("Parameter"))
    }
}

impl<'de> Visitor<'de> for Members<Parameter> {
    type Value = Parameter;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Err(E::custom("a string in the place of an object"))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Parameter, A::Error> {
        let (mut held, mut value) = (None, None);
        while let Some(name) = map.next_key::<String>()? {
            let repeated = match name.as_str() {
                "Type" => held.replace(map.next_value::<String>()?).is_some(),
                "Value" => value
                    .replace(Zeroizing::new(map.next_value::<String>()?))
                    .is_some(),
                _ => map.next_value::<IgnoredAny>().map(|_| false)?,
            };
            if repeated {
                return Err(de::Error::custom("a repeated member"));
            }
        }
        let held = held.ok_or_else(|| de::Error::missing_field("Type"))?;
        let value = value.ok_or_else(|| de::Error::missing_field("Value"))?;
        Ok(Parameter { held, value })
    }
}

fn named(reference: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"_./-".contains(&byte);
    !reference.is_empty() && !reference.starts_with('-') && reference.bytes().all(allowed)
}

fn locked(child: &Mutex<Child>) -> MutexGuard<'_, Child> {
    child.lock().unwrap_or_else(PoisonError::into_inner)
}

fn exited(child: &Mutex<Child>) -> io::Result<Option<ExitStatus>> {
    locked(child).try_wait()
}

/// `steered` returns `true` if an entry exists at any [`OVERRIDES`] path under `home`, a symlink occupies an
/// intermediate component below `home`, or a lookup fails for a cause other than an absent entry.
fn steered(home: &Path) -> bool {
    let owner = match fs::symlink_metadata(home) {
        Err(error) => return error.kind() != io::ErrorKind::NotFound,
        Ok(held) if held.is_symlink() => return true,
        Ok(held) => held.uid(),
    };
    OVERRIDES.iter().any(|tail| {
        let mut path = home.to_path_buf();
        let mut parts = Path::new(tail).components().peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            match fs::symlink_metadata(&path) {
                Err(error) => return error.kind() != io::ErrorKind::NotFound,
                Ok(_) if parts.peek().is_none() => return true,
                Ok(held) if !held.is_dir() || held.uid() != owner => return true,
                Ok(held) if held.mode() & 0o022 != 0 => return true,
                Ok(_) => {}
            }
        }
        false
    })
}

/// `Held::drop` attempts `kill` when `try_wait` returns `Ok(None)`. After `kill` succeeds, [`REAP`] limits when
/// another [`EXIT_POLL`] sleep can start; the final poll can occur after [`REAP`].
struct Held(Arc<Mutex<Child>>);

impl Drop for Held {
    fn drop(&mut self) {
        if !matches!(exited(&self.0), Ok(None)) || locked(&self.0).kill().is_err() {
            return;
        }
        let begun = Instant::now();
        while matches!(exited(&self.0), Ok(None)) && begun.elapsed() < REAP {
            thread::sleep(EXIT_POLL);
        }
    }
}

struct Placed(PathBuf);

impl Placed {
    fn new(home: &Path, model: &str) -> Result<Self, Fault> {
        fs::create_dir(home.join(".aws")).map_err(|_| Fault::Home)?;
        let placed = Self(home.to_path_buf());
        let file = home.join(MODEL_PATH);
        let dir = file.parent().ok_or(Fault::Home)?;
        let written = fs::create_dir_all(dir).and_then(|()| fs::write(&file, model));
        written.map(|()| placed).map_err(|_| Fault::Home)
    }
}

impl Drop for Placed {
    fn drop(&mut self) {
        let file = self.0.join(MODEL_PATH);
        let _ = fs::remove_file(&file);
        for dir in file.ancestors().skip(1).take_while(|dir| *dir != self.0) {
            let _ = fs::remove_dir(dir);
        }
    }
}

struct Copied(PathBuf);

impl Copied {
    fn new(home: &Path, event: &[u8]) -> io::Result<Self> {
        let path = home.join("event");
        let mut file = private(&path)?;
        let copied = Self(path);
        file.write_all(event)?;
        Ok(copied)
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn private(path: &Path) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true).mode(0o600);
    options.open(path)
}

fn unnamed(path: &Path) -> io::Result<(File, File)> {
    let child = private(path)?;
    let kept = File::open(path);
    fs::remove_file(path)?;
    Ok((kept?, child))
}

fn bounded(stdout: impl Read) -> io::Result<Zeroizing<Vec<u8>>> {
    taken(stdout, BOUND)
}

fn taken(mut stdout: impl Read, bound: usize) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut buffer = Zeroizing::new(vec![0; bound + 1]);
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

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn zeroed<T: zeroize::ZeroizeOnDrop>(_: &T) {}

    #[test]
    fn eof_with_a_running_child_requires_another_exit_poll() {
        use std::os::unix::process::ExitStatusExt;

        let mut polls = [None, Some(ExitStatus::from_raw(0))].into_iter();
        let output = ended(&b"value"[..], || {
            Ok(polls.next().expect("at most two polls"))
        });
        assert_eq!(&**output.expect("the child's output"), b"value");
        assert_eq!(polls.len(), 0, "the worker observed the child's exit");
    }

    #[test]
    fn the_pipe_buffer_takes_one_byte_past_the_bound_and_zeroes_on_drop() {
        let mut source = Cursor::new(vec![b'x'; 4 * BOUND]);
        let taken = bounded(&mut source).expect("a read of the cursor");
        zeroed(&taken);
        assert_eq!(taken.len(), BOUND + 1);
        assert_eq!(
            source.position(),
            u64::try_from(BOUND + 1).expect("a length")
        );
        let output: Output = Ok(taken);
        if let Ok(held) = &output {
            zeroed(held);
        }
    }

    #[test]
    fn a_result_queued_after_the_budget_is_spent_reads_as_late() {
        let queued = |begun| {
            let (sender, output) = mpsc::channel();
            sender
                .send(Ok(Zeroizing::new(b"value".to_vec())))
                .expect("a queued result");
            Ended {
                output,
                got: OnceCell::new(),
                begun,
            }
        };
        let spent = Instant::now()
            .checked_sub(Duration::from_secs(10))
            .expect("an instant ten seconds back");
        assert!(!queued(spent).within(Duration::from_secs(5)));
        assert!(queued(Instant::now()).within(Duration::from_secs(5)));
    }

    #[test]
    fn a_string_in_the_place_of_an_object_stands_in_no_error_text() {
        let marker = "case-marker-text";
        for output in [
            format!("\"{marker}\""),
            format!("{{\"Parameter\":\"{marker}\"}}"),
        ] {
            let error = serde_json::from_str::<Answer>(&output).err();
            let error = error.expect("a string is no answer").to_string();
            assert!(!error.contains(marker), "{error}");
        }
        let control = serde_json::from_str::<Parameter>(&format!("[\"{marker}\"]"));
        assert!(control.is_err(), "the control: an array is no parameter");
    }
}
