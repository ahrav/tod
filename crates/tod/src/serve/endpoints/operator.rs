use std::ffi::OsString;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Deserializer};
use tod_core::ports::wiring::Ports;
use tod_listener_https::{Admission, Answer, Code};

use super::{read, refused};
use crate::{cli, operator};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase", variant_identifier)]
pub enum Word {
    Status,
    Pause,
    Resume,
    Cancel,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    v: u64,
    command: Word,
    #[serde(default, deserialize_with = "present")]
    task: Option<String>,
}

fn present<'de, D: Deserializer<'de>>(task: D) -> Result<Option<String>, D::Error> {
    String::deserialize(task).map(Some)
}

#[derive(serde::Serialize)]
struct Ran {
    v: u8,
    exit: u8,
    out: Vec<String>,
    err: Vec<String>,
}

/// `answer` returns HTTP 200 for every runner exit status; `exit` carries the command result.
pub(crate) fn answer(
    root: &Path,
    ports: &Ports,
    admission: &Admission,
    body: &mut dyn Read,
) -> Answer {
    let bytes = match read(admission, body) {
        Ok(bytes) => bytes,
        Err(answer) => return answer,
    };
    let Some(command) = words(&bytes, root).and_then(|words| cli::parse(words).ok()) else {
        return refused();
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let clock = ports.clock.clone();
    let beside = operator::Beside {
        host: Some(Box::new(move || clock.now())),
        service: None,
    };
    let exit = operator::run_with(&command, ports, &beside, &mut out, &mut err);
    let lines = |text: &[u8]| {
        let text = String::from_utf8_lossy(text);
        text.lines().map(str::to_owned).collect()
    };
    let ran = Ran {
        v: 1,
        exit: exit as u8,
        out: lines(&out),
        err: lines(&err),
    };
    Answer {
        code: Code::Ok,
        body: serde_json::to_vec(&ran).expect("the answer's members encode"),
    }
}

/// `words` returns `None` for a body outside the closed request: `v` 1, `command`, and `task` for `cancel` alone.
fn words(bytes: &[u8], root: &Path) -> Option<Vec<OsString>> {
    let request: Request = super::object(bytes)?;
    let word = match (request.v, request.command, &request.task) {
        (1, Word::Cancel, Some(_)) => "cancel",
        (1, Word::Pause, None) => "pause",
        (1, Word::Resume, None) => "resume",
        (1, Word::Status, None) => "status",
        _ => return None,
    };
    let mut words = vec![OsString::from(word), root.into()];
    words.extend(request.task.map(OsString::from));
    Some(words)
}
