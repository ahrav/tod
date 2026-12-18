use std::ffi::OsString;
use std::io::Read;

use serde::{Deserialize, Deserializer};
use tod_listener_https::{Admission, Answer, Code};

use super::{Endpoints, read, refused};
use crate::{cli, operator};

/// `Word` restricts the command name the endpoint passes to `cli::parse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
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
pub fn answer(endpoints: &Endpoints, admission: &Admission, body: &mut dyn Read) -> Answer {
    let Some(words) = read(admission, body).and_then(|bytes| words(&bytes, endpoints)) else {
        return refused();
    };
    let Ok(command) = cli::parse(words) else {
        return refused();
    };
    let ports = operator::ports(endpoints.records.clone(), endpoints.blobs.clone());
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = operator::run(&command, &ports, &mut out, &mut err);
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
fn words(bytes: &[u8], endpoints: &Endpoints) -> Option<Vec<OsString>> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.trim_start().starts_with('{') {
        return None;
    }
    let request: Request = serde_json::from_str(text).ok()?;
    let task = match (request.v, request.command, request.task) {
        (1, Word::Cancel, Some(task)) => Some(task),
        (1, Word::Status | Word::Pause | Word::Resume, None) => None,
        _ => return None,
    };
    let word = OsString::from(request.command.as_str());
    let root = endpoints.root.clone().into_os_string();
    Some(
        [word, root]
            .into_iter()
            .chain(task.map(OsString::from))
            .collect(),
    )
}
