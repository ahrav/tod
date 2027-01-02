mod health;
mod intake;
mod operator;
mod reports;
mod show;

pub use reports::Sink;

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::de::DeserializeOwned;
use tod_core::ports::wiring::Ports;
use tod_intake_spool::IntakeSpool;
use tod_listener_https::{Action, Admission, Answer, Code, Handler};

use super::Stops;
use super::health::Shown;
use super::run::Wake;
use super::wire::Gated;

pub struct Endpoints {
    /// The intake's handler appends through `producer`.
    pub producer: Arc<IntakeSpool>,
    /// `status` reads through `spool`, which shares the `IntakeSpool` behind `wired.opened.spool`.
    pub spool: Arc<IntakeSpool>,
    pub wake: Wake,
    pub stops: Stops,
    pub shown: Shown,
    pub ports: Ports,
    pub root: PathBuf,
    /// The unit line of `show` holds `invocation` where it is 32 lower-case hex digits, and `-` otherwise.
    pub invocation: Option<String>,
    pub sink: Sink,
    pub settled: Arc<AtomicBool>,
}

/// The returned `Handler` answers every `Action::ProjectIntake(place)` with `unavailable()`.
pub fn handler(endpoints: Endpoints) -> Handler {
    handler_for(endpoints, Gated::default())
}

pub fn handler_for(endpoints: Endpoints, projects: Gated) -> Handler {
    Box::new(move |admission, body| match admission.action() {
        Action::Intake | Action::ProjectIntake(_) | Action::Operator
            if !endpoints.settled.load(Ordering::Acquire) =>
        {
            read_unavailable(admission, body)
        }
        Action::Intake => intake::answer(&endpoints, None, admission, body),
        Action::ProjectIntake(place) => match projects.get(place) {
            Some(project) => intake::answer(&endpoints, Some(project), admission, body),
            None => read_unavailable(admission, body),
        },
        Action::Operator => {
            let answer = operator::answer(&endpoints, admission, body);
            (endpoints.wake)();
            answer
        }
        Action::Health => health::answer(&endpoints.shown),
        Action::Reports => reports::answer(&endpoints, admission.query()),
    })
}

/// `read` returns `Err(unavailable())` if the body ends before its declared length.
fn read(admission: &Admission, body: &mut dyn Read) -> Result<Vec<u8>, Answer> {
    let length = usize::try_from(admission.length()).map_err(|_| unavailable())?;
    let mut bytes = vec![0; length];
    body.read_exact(&mut bytes).map_err(|_| unavailable())?;
    Ok(bytes)
}

fn read_unavailable(admission: &Admission, body: &mut dyn Read) -> Answer {
    let _ = read(admission, body);
    unavailable()
}

pub(crate) fn object<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str(text).ok()
}

const fn empty(code: Code) -> Answer {
    Answer {
        code,
        body: Vec::new(),
    }
}

const fn refused() -> Answer {
    empty(Code::BadRequest)
}

const fn unavailable() -> Answer {
    empty(Code::Unavailable)
}
