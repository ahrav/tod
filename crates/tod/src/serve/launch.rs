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
use super::setup::{Opened, sink};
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
    HandOver(ErrorKind),
}

impl From<Unlaunched> for PortError {
    fn from(unlaunched: Unlaunched) -> Self {
        let detail = format!("the task's session is not launched: {unlaunched:?}");
        Self::new(PortErrorKind::Unavailable, &detail)
    }
}

pub struct Launcher {
    pub records: Arc<dyn RecordStore>,
    pub blobs: Arc<dyn BlobStore>,
    pub destination: DestinationId,
    settings: Settings,
    inputs: PathBuf,
    unit: Vec<OsString>,
    runtime: String,
}

impl Launcher {
    pub fn new(agent: &Agent, layout: &Layout, opened: &Opened) -> io::Result<Self> {
        let tod = fs::canonicalize(layout.tod())?;
        let (cover, hide) = (tod.join(AGENT), tod.join(DATA));
        let program = PathBuf::from(&agent.program[0]);
        let show = fs::canonicalize(&program).unwrap_or(program);
        let wrap = agent.wrap.iter().map(|word| ("--wrap", word.into()));
        let paths = [
            ("--hide", hide),
            ("--cover", cover.clone()),
            ("--show", show),
        ];
        let paths = paths.map(|(name, path)| (name, path.into_os_string()));
        let limit = ("--output-limit", MAX_OUTPUT.to_string().into());
        let options = wrap.chain(paths).chain([limit]);
        Ok(Self {
            records: opened.records.clone(),
            blobs: opened.blobs.clone(),
            destination: sink(),
            settings: Settings {
                sessions: cover.join(SESSIONS),
                working: cover.join(WORK),
                pairs: agent.pairs.clone(),
                program: agent.program.clone(),
            },
            inputs: cover.join(INPUTS),
            unit: options
                .flat_map(|(name, value)| [name.into(), value])
                .collect(),
            runtime: format!("/run/user/{}", layout.user()),
        })
    }

    pub fn launch(&self, task: TaskId) -> Result<Launch, Unlaunched> {
        if !self
            .publishes_to_the_sink_alone(task)
            .map_err(Unlaunched::Read)?
        {
            return Err(Unlaunched::Publish);
        }
        let failed = |error: io::Error| Unlaunched::HandOver(error.kind());
        let name = task.to_string();
        let session = self.settings.sessions.join(&name);
        cleared(&session, &[PROMPT, BUNDLE]).map_err(failed)?;
        cleared(&self.settings.working.join(&name), &[]).map_err(failed)?;
        let (records, blobs) = (&*self.records, &*self.blobs);
        let launched = session::launch(&self.settings, records, blobs, task);
        let (mut words, read) = launched.map_err(Unlaunched::Session)?;
        let inputs = self.inputs.join(&name);
        handed_over(&session, &inputs, read).map_err(failed)?;
        let own = ["--inputs".into(), inputs.into_os_string()];
        words.splice(3..3, own.into_iter().chain(self.unit.iter().cloned()));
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
    match fs::symlink_metadata(dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
        Ok(found) if !found.is_dir() => return Err(ErrorKind::NotADirectory.into()),
        Ok(_) => {}
    }
    for file in files {
        absent(&dir.join(file))?;
    }
    fs::remove_dir(dir)
}

fn absent(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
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
    absent(inputs)?;
    private(inputs, &read.into_bytes())
}

fn private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut new = OpenOptions::new();
    let file = new.write(true).create_new(true).mode(0o600).open(path);
    file?.write_all(bytes)
}
