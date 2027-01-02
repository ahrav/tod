use std::ffi::OsString;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Deserializer};
use tod_core::records::SourceId;
use tod_listener_https::{Admission, Answer, Code};

use super::{Endpoints, read, refused};
use crate::serve::status;
use crate::triage::route::Source;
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
    #[serde(default, deserialize_with = "present")]
    project: Option<String>,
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
pub(crate) fn answer(endpoints: &Endpoints, admission: &Admission, body: &mut dyn Read) -> Answer {
    let (root, ports) = (&endpoints.root, &endpoints.ports);
    let bytes = match read(admission, body) {
        Ok(bytes) => bytes,
        Err(answer) => return answer,
    };
    let Some(command) = words(&bytes, root).and_then(|words| cli::parse(words).ok()) else {
        return refused();
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let clock = ports.clock.clone();
    let failure = |source: &SourceId| endpoints.shown.failure(source);
    let spooled = matches!(command, cli::Command::Status { .. }).then(|| {
        let (failed, since) = failure(&Source::Held.id());
        status::read(&endpoints.spool, failed, since)
    });
    let projects = match &spooled {
        Some(_) => status::projects(&*ports.record_store, &endpoints.spool, failure),
        None => Some(Default::default()),
    };
    let beside = operator::Beside {
        host: Some(Box::new(move || clock.now())),
        service: None,
        spooled,
    };
    let exit = operator::run_over(&command, ports, &beside, &projects, &mut out, &mut err);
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

/// `words` returns `None` for a body outside the closed request: `v` 1, `command`, `task` for `cancel` alone, and
/// `project` for a `resume` that names one.
fn words(bytes: &[u8], root: &Path) -> Option<Vec<OsString>> {
    let request: Request = super::object(bytes)?;
    let word = match (request.v, request.command, &request.task, &request.project) {
        (1, Word::Cancel, Some(_), None) => "cancel",
        (1, Word::Pause, None, None) => "pause",
        (1, Word::Resume, None, _) => "resume",
        (1, Word::Status, None, None) => "status",
        _ => return None,
    };
    let mut words = vec![OsString::from(word), root.into()];
    words.extend(request.task.or(request.project).map(OsString::from));
    Some(words)
}
