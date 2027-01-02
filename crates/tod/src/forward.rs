//! `forward` sends an operator command on a root that another process holds to the operator endpoint, through
//! the front that the environment names for that root. The platform's command-line client makes the signed call
//! as one child of `tod_reference_reader::Reader::operate`, and `held` prints the endpoint's answer.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use tod_reference_reader::{Ended, Fault, Reader, Wait};

use crate::cli::Command;
use crate::operator::Exit;
use crate::{load, stores};

/// The client's exit status where the front or the service answered with an HTTP status outside 200 to 299.
pub const REFUSED: i32 = 254;

/// The reader kills the client process when the call reaches `DEADLINE`.
pub const DEADLINE: Duration = Duration::from_secs(40);

pub const UNNAMED: &str = "another process holds the root, and no front is named for it";

pub const UNSENT: &str = "another process holds the root, and the client sent nothing to its front";

pub const REFUSAL: &str = "the front or the service answered with a refusal or an error; the command was sent once, and tod status shows what stands";

pub const UNREAD: &str =
    "no answer was read; the command was sent at most once, and tod status shows what stands";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Front {
    pub address: String,
    pub region: String,
}

/// `values` supplies `TOD_FRONT_FOR`, `TOD_FRONT` and `TOD_FRONT_REGION`, in that order.
pub fn named(root: &Path, values: [Option<OsString>; 3]) -> Option<Front> {
    let [served, address, region] = values;
    let same_root = stores::resolved(Path::new(&served?)).ok()? == stores::resolved(root).ok()?;
    front([address, region]).filter(|_| same_root)
}

pub(crate) fn front(values: [Option<OsString>; 2]) -> Option<Front> {
    let [address, region] = values;
    let (address, region) = (address?.into_string().ok()?, region?.into_string().ok()?);
    let visible = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_graphic());
    let sound = address.starts_with("https://")
        && visible(&address)
        && !address.contains('@')
        && visible(&region)
        && !region.starts_with('-');
    sound.then_some(Front { address, region })
}

/// `held` makes each call's home under `scratch`.
pub struct Client {
    pub program: PathBuf,
    pub scratch: PathBuf,
    pub deadline: Duration,
    pub wait: Wait,
}

impl Client {
    pub fn system() -> Self {
        Self {
            program: PathBuf::from(crate::serve::CLIENT_PROGRAM),
            scratch: PathBuf::from(load::FALLBACK),
            deadline: DEADLINE,
            wait: Box::new(Ended::within),
        }
    }
}

/// `Answer` reads an object that holds `v`, `exit`, `out` and `err` once each and ignores its other members.
#[derive(Deserialize)]
struct Answer {
    v: u64,
    exit: u64,
    out: Vec<String>,
    err: Vec<String>,
}

/// `held` runs `command` on a root that another process holds. With no front named it prints `UNNAMED` at
/// `Exit::Held`. When `named` returns a front, `held` uses a per-call home under `client.scratch` and attempts at
/// most one client invocation.
pub fn held(
    command: &Command,
    values: [Option<OsString>; 3],
    client: Client,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Exit {
    let word = command.word();
    let Some(front) = named(command.root(), values) else {
        let _ = writeln!(err, "tod {word}: {UNNAMED}");
        return Exit::Held;
    };
    let request = match command {
        Command::Cancel { task, .. } => format!(r#"{{"v":1,"command":"cancel","task":"{task}"}}"#),
        Command::ResumeProject(_, project) => {
            format!(r#"{{"v":1,"command":"resume","project":"{project}"}}"#)
        }
        _ => format!(r#"{{"v":1,"command":"{word}"}}"#),
    };
    let mut ended = None;
    if let (Ok(scratch), Ok(root)) = (client.scratch.canonicalize(), command.root().canonicalize())
        && !scratch.starts_with(root)
    {
        let _ = load::within(&client.scratch, |home| {
            let (home, region) = (home.to_path_buf(), front.region);
            let reader = Reader::new(client.program, region, home, client.deadline, client.wait);
            ended = Some(reader.operate(&front.address, &request));
            Ok::<(), io::Error>(())
        });
    }
    let (exit, line) = match ended {
        None | Some(Err(Fault::Start | Fault::Home)) => (Exit::Held, UNSENT),
        Some(Ok((Some(0), output))) => match answer(&output) {
            Some(answer) => return printed(word, &answer, out, err),
            None => (Exit::Failed, UNREAD),
        },
        Some(Ok((Some(REFUSED), _))) => (Exit::Failed, REFUSAL),
        Some(_) => (Exit::Failed, UNREAD),
    };
    let _ = writeln!(err, "tod {word}: {line}");
    exit
}

fn answer(output: &[u8]) -> Option<Answer> {
    let answer: Answer = serde_json::from_slice(output).ok()?;
    let clean = |lines: &[String]| lines.iter().all(|line| !line.contains(char::is_control));
    let valid = answer.v == 1 && answer.exit <= 1 && clean(&answer.out) && clean(&answer.err);
    (valid && output.trim_ascii_start().starts_with(b"{")).then_some(answer)
}

fn printed(word: &str, answer: &Answer, out: &mut dyn Write, err: &mut dyn Write) -> Exit {
    let text: String = answer.out.iter().map(|line| format!("{line}\n")).collect();
    let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    if written.is_err() {
        let _ = writeln!(err, "tod {word}: standard output failed");
        return Exit::Failed;
    }
    for line in &answer.err {
        let _ = writeln!(err, "{line}");
    }
    match answer.exit {
        0 => Exit::Ran,
        _ => Exit::Failed,
    }
}
