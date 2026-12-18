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

impl Word {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Cancel => "cancel",
        }
    }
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
    let Some(words) = words(&bytes, root) else {
        return refused();
    };
    let Ok(command) = cli::parse(words) else {
        return refused();
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = operator::run(&command, ports, &mut out, &mut err);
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
    let task = match (request.v, request.command, request.task) {
        (1, Word::Cancel, Some(task)) => Some(task),
        (1, Word::Status | Word::Pause | Word::Resume, None) => None,
        _ => return None,
    };
    let word = OsString::from(request.command.as_str());
    let root = root.as_os_str().to_owned();
    Some(
        [word, root]
            .into_iter()
            .chain(task.map(OsString::from))
            .collect(),
    )
}
