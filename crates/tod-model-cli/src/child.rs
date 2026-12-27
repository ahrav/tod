use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, PoisonError};
use std::{mem, thread};

use tod_core::ports::clock::Clock;
use tod_core::records::ModelVersion;

use crate::attempts::{Attempts, Flight, POLL, Pipe, REAP_MS, end_of};
use crate::{Client, Ending, Exchange, MAX_ANSWER_LEN};

const ARGUMENTS: [&str; 15] = [
    "bedrock-runtime",
    "invoke-model",
    "--body",
    "fileb:///dev/stdin",
    "--content-type",
    "application/json",
    "--accept",
    "application/json",
    "--output",
    "off",
    "--no-cli-pager",
    "--cli-error-format",
    "json",
    "--cli-read-timeout",
    "0",
];

const ENVIRONMENT: [(&str, &str); 7] = [
    ("AWS_CONFIG_FILE", "/dev/null"),
    ("AWS_SHARED_CREDENTIALS_FILE", "/dev/null"),
    ("AWS_METADATA_SERVICE_NUM_ATTEMPTS", "1"),
    ("AWS_METADATA_SERVICE_TIMEOUT", "1"),
    ("AWS_MAX_ATTEMPTS", "1"),
    ("AWS_CLI_SESSION_ID_DISABLED", "true"),
    ("BOTO_CONFIG", "/dev/null"),
];

const OUTPUT_HELD: usize = MAX_ANSWER_LEN + 1;

const ERROR_HELD: usize = 16 * 1024 + 1;

const PART: usize = 8 * 1024;

pub(crate) fn fits_region(text: &str) -> bool {
    let label = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    (1..=63).contains(&text.len())
        && text.bytes().all(label)
        && !text.starts_with('-')
        && !text.ends_with('-')
        && !text.contains("fips-")
        && !text.contains("-fips")
}

pub(crate) fn fits_model(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('-') && !text.contains('\0') && !text.contains("://")
}

/// While `ChildClient` holds a child, including between calls when `attempts` keeps it, the host must keep the default
/// `SIGCHLD` action, keep `SA_NOCLDWAIT` clear and leave `ChildClient` as that child's only waiter. `try_wait` can then
/// read the child's exit status after its exit, and a later attempt's `try_wait` or `kill` still targets the kept child.
pub struct ChildClient {
    /// `start` returns `Err(Ending::NotStarted)` when `path` or `home` is relative, `fits_region(region)` or
    /// `fits_model(model.as_str())` is `false`, or `failed_start` maps the error of `spawn` to `Ending::NotStarted`.
    pub path: PathBuf,
    /// `ChildClient` uses `home` for both the child's `HOME` and its working directory.
    pub home: PathBuf,
    pub deadline_ms: u64,
    pub clock: Arc<dyn Clock>,
    /// `start` returns `Err(Ending::Held)` when `in_flight + kept.len() >= LIVE_ATTEMPTS` after `admit` serves `kept`,
    /// or when `failed_start` maps the error of `spawn` to `Ending::Held`.
    /// Dropping or replacing `attempts` drops the handle of each child in `kept`.
    pub attempts: Attempts,
}

impl ChildClient {
    fn start(&self, region: &str, model: &ModelVersion) -> Result<Flight<'_>, Ending> {
        let absolute = self.path.is_absolute() && self.home.is_absolute();
        if !absolute || !fits_region(region) || !fits_model(model.as_str()) {
            return Err(Ending::NotStarted);
        }
        let mut command = Command::new(&self.path);
        command
            .args(ARGUMENTS)
            .args(["--region", region, "--model-id", model.as_str()])
            .arg("/dev/stdout")
            .env_clear()
            .envs(ENVIRONMENT)
            .env("HOME", &self.home)
            .current_dir(&self.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        self.attempts.start(&mut command)
    }

    fn wait(&self, flight: &mut Flight<'_>, last: &mut u64, body: &[u8]) -> Option<Exchange> {
        let (child, pipes) = flight.parts()?;
        // If the writer thread fails to spawn, `wait` drops all three pipe handles before returning `None`.
        let (mut input, body) = (child.stdin.take()?, body.to_vec());
        let (output, error) = (child.stdout.take()?, child.stderr.take()?);
        pipes.push(Pipe::spawn(move |_| input.write_all(&body))?);
        pipes.push(hold(output, OUTPUT_HELD)?);
        pipes.push(hold(error, ERROR_HELD)?);
        let deadline = last.saturating_add(self.deadline_ms);
        loop {
            if let Some(status) = end_of(child.try_wait())?
                && pipes.iter().all(Pipe::is_finished)
            {
                let [written, output, error] = <[Pipe; 3]>::try_from(mem::take(pipes)).ok()?;
                written.join().ok()?.ok()?;
                return Some(Exchange {
                    ending: status.code().map_or(Ending::Killed, Ending::Exited),
                    output: output.join().ok()?.ok()?,
                    error: error
                        .join()
                        .ok()?
                        .ok()
                        .filter(|held| held.len() < ERROR_HELD),
                });
            }
            *last = self.clock.now().as_millis();
            if *last >= deadline {
                return None;
            }
            thread::sleep(POLL);
        }
    }
}

pub(crate) fn hold(mut pipe: impl Read + Send + 'static, most: usize) -> Option<Pipe> {
    Pipe::spawn(move |bytes| {
        let mut part = [0; PART];
        loop {
            let read = match pipe.read(&mut part) {
                Ok(0) => return Ok(()),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if let Some(bytes) = bytes.upgrade() {
                let mut held = bytes.lock().unwrap_or_else(PoisonError::into_inner);
                let room = most - held.len();
                held.extend_from_slice(&part[..read.min(room)]);
            }
        }
    })
}

impl Client for ChildClient {
    fn attempt(&self, region: &str, model: &ModelVersion, body: &[u8]) -> Exchange {
        let bare = |ending| Exchange {
            ending,
            output: Vec::new(),
            error: None,
        };
        let mut last = self.clock.now().as_millis();
        let mut flight = match self.start(region, model) {
            Ok(flight) => flight,
            Err(ending) => return bare(ending),
        };
        let ended = self.wait(&mut flight, &mut last, body);
        flight.reap(|| self.clock.now().as_millis().saturating_sub(last) >= REAP_MS);
        ended.unwrap_or_else(|| bare(Ending::Killed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_error_reader_returns_only_the_bounded_prefix() {
        let bytes = vec![b'e'; 1 << 20];
        let held = hold(io::Cursor::new(bytes), ERROR_HELD)
            .unwrap()
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(held.len(), 16_385);
    }

    #[test]
    fn a_read_that_fails_behind_some_bytes_gives_its_error_and_no_bytes() {
        struct Failing;
        impl Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::ConnectionReset.into())
            }
        }
        let pipe = io::Cursor::new(b"held").chain(Failing);
        let read = hold(pipe, ERROR_HELD).unwrap().join().unwrap();
        let read = read.map_err(|error| error.kind());
        assert_eq!(read, Err(io::ErrorKind::ConnectionReset));
    }

    #[test]
    fn a_read_that_a_signal_interrupts_is_tried_again() {
        struct Interrupted(bool);
        impl Read for Interrupted {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                self.0 = !self.0;
                let interrupted = Err(io::ErrorKind::Interrupted.into());
                if self.0 { interrupted } else { Ok(0) }
            }
        }
        let pipe = Interrupted(false).chain(io::Cursor::new(b"held"));
        let read = hold(pipe, ERROR_HELD).unwrap().join().unwrap();
        assert_eq!(read.unwrap(), b"held");
    }
}
