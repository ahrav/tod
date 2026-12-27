//! `Launcher::launch` gives the launch of one triage session a task.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_core::message::is_owner_bound;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordStore, Versioned};
use tod_core::records::{DestinationId, Key, TaskId};

use super::agent::{Agent, Launch, MAX_OUTPUT};
use super::layout::{AGENT, DATA, INPUTS, Layout, SESSIONS, WORK};
use super::setup::sink;
use crate::session::{PROMPT_MAX, Settings};
use crate::triage::inputs::Snapshot;
use crate::triage::session::{self, GOAL};

const IMAGE: &str = "/proc/self/exe";
const PROMPT: &str = "prompt.md";
const BUNDLE: &str = "bundle.json";
const PATH_MAX: usize = 4_096;
const _: () = assert!(GOAL.len() + PATH_MAX < PROMPT_MAX);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unlaunched {
    Read(PortError),
    Publish,
    Session(session::Unlaunched),
    Files(ErrorKind),
}

impl From<Unlaunched> for PortError {
    fn from(unlaunched: Unlaunched) -> Self {
        let detail = format!("the task's session is not launched: {unlaunched:?}");
        Self::new(PortErrorKind::Unavailable, &detail)
    }
}

pub struct Launcher {
    records: Arc<dyn RecordStore>,
    blobs: Arc<dyn BlobStore>,
    pub destination: DestinationId,
    settings: Settings,
    inputs: PathBuf,
    options: Vec<OsString>,
    runtime: String,
}

impl Launcher {
    pub fn new(
        agent: &Agent,
        layout: &Layout,
        records: Arc<dyn RecordStore>,
        blobs: Arc<dyn BlobStore>,
    ) -> io::Result<Self> {
        let tod = fs::canonicalize(layout.tod())?;
        let (cover, hide) = (tod.join(AGENT), tod.join(DATA));
        let program = PathBuf::from(&agent.program[0]);
        let show = fs::canonicalize(&program).unwrap_or(program);
        let mut options: Vec<OsString> = Vec::new();
        for word in &agent.wrap {
            options.extend(["--wrap".into(), word.into()]);
        }
        options.extend(["--hide".into(), hide.into()]);
        options.extend(["--cover".into(), cover.clone().into()]);
        options.extend(["--show".into(), show.into()]);
        // The peer reads its own options up to the first word of the link, so the link's limit stands last.
        options.extend(["--output-limit".into(), MAX_OUTPUT.to_string().into()]);
        Ok(Self {
            records,
            blobs,
            destination: sink(),
            settings: Settings {
                sessions: cover.join(SESSIONS),
                working: cover.join(WORK),
                pairs: agent.pairs.clone(),
                program: agent.program.clone(),
            },
            inputs: cover.join(INPUTS),
            options,
            runtime: format!("/run/user/{}", layout.user()),
        })
    }

    pub fn launch(&self, task: TaskId) -> Result<Launch, Unlaunched> {
        let published = self.publishes_to_the_sink_alone(task);
        if !published.map_err(Unlaunched::Read)? {
            return Err(Unlaunched::Publish);
        }
        let failed = |error: io::Error| Unlaunched::Files(error.kind());
        let name = task.to_string();
        let session = self.settings.sessions.join(&name);
        cleared(&session, &[PROMPT, BUNDLE]).map_err(failed)?;
        cleared(&self.settings.working.join(&name), &[]).map_err(failed)?;
        let (records, blobs) = (&*self.records, &*self.blobs);
        let launched = session::launch(&self.settings, records, blobs, task);
        let (mut words, read) = launched.map_err(Unlaunched::Session)?;
        let inputs = self.inputs.join(&name);
        handed_over(&session, &inputs, read).map_err(failed)?;
        let own = ["--inputs".into(), inputs.into()];
        words.splice(3..3, own.into_iter().chain(self.options.iter().cloned()));
        let launch = Launch::new(IMAGE).env("XDG_RUNTIME_DIR", &self.runtime);
        Ok(words.into_iter().fold(launch.host_errors(), Launch::arg))
    }

    fn publishes_to_the_sink_alone(&self, task: TaskId) -> Result<bool, PortError> {
        let row = |key| self.records.get(&key);
        let task = row(Key::Task(task))?.map(Versioned::into_record);
        let Some(Record::Task(task)) = task else {
            return Ok(false);
        };
        let scope = row(Key::Scope(task.scope))?.map(Versioned::into_record);
        let Some(Record::Scope(scope)) = scope else {
            return Ok(false);
        };
        let alone = scope.authority.publish_set().eq([&self.destination]);
        Ok(alone && !is_owner_bound(&self.destination))
    }
}

/// `cleared` removes `files` from the directory `dir` and then `dir`. Any other entry stays, and the removal of `dir`
/// fails.
fn cleared(dir: &Path, files: &[&str]) -> io::Result<()> {
    if fs::symlink_metadata(dir).is_ok_and(|found| found.is_dir()) {
        for file in files {
            absent(fs::remove_file(dir.join(file)))?;
        }
    }
    absent(fs::remove_dir(dir))
}

fn absent(removed: io::Result<()>) -> io::Result<()> {
    match removed {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

fn handed_over(session: &Path, inputs: &Path, read: Snapshot) -> io::Result<()> {
    let delivered = read.delivered.as_ref();
    if let Some(bundle) = delivered.and_then(|delivered| delivered.bundle.as_ref()) {
        let path = session.join(BUNDLE);
        let typed = serde_json::to_vec(&bundle.observed);
        private(
            &path,
            &typed.expect("two texts and a number have a JSON form"),
        )?;
        let prompt = OpenOptions::new().append(true).open(session.join(PROMPT));
        prompt?.write_all(format!("{}\n", path.display()).as_bytes())?;
    }
    absent(fs::remove_file(inputs))?;
    private(inputs, &read.into_bytes())
}

fn private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut new = OpenOptions::new();
    let file = new.write(true).create_new(true).mode(0o600).open(path);
    file?.write_all(bytes)
}
