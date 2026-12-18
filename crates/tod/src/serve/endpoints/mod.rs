pub mod health;
pub mod intake;
pub mod operator;
pub mod reports;

use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::RecordStore;
use tod_intake_spool::IntakeSpool;
use tod_listener_https::{Action, Admission, Answer, Code, Handler};

use super::Stops;
use super::health::Shown;
use super::run::Wake;

pub struct Endpoints {
    pub producer: Arc<IntakeSpool>,
    pub wake: Wake,
    pub stops: Stops,
    pub shown: Shown,
    pub records: Arc<dyn RecordStore>,
    pub blobs: Arc<dyn BlobStore>,
    pub root: PathBuf,
    pub sink: PathBuf,
}

pub fn handler(endpoints: Endpoints) -> Handler {
    Box::new(move |admission, body| match admission.action() {
        Action::Intake => intake::answer(&endpoints, admission, body),
        Action::Operator => operator::answer(&endpoints, admission, body),
        Action::Health => health::answer(&endpoints.shown),
        Action::Reports => reports::answer(&endpoints.sink),
    })
}

fn read(admission: &Admission, body: &mut dyn Read) -> Option<Vec<u8>> {
    let length = usize::try_from(admission.length()).ok()?;
    let mut bytes = vec![0; length];
    body.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn object<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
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
