use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::TaskId;
use tod_sandbox_unit::unit::Unit;

use super::agent::{Agent, Launch, MAX_OUTPUT};
use super::layout::{AGENT, DATA, ERRORS, INPUTS, Layout, SESSIONS, WORK};
pub use super::peer::Unlaunched;
use super::peer::granted;
use crate::session::{PROMPT_MAX, Settings, launch_into_absent};
use crate::triage::inputs::Snapshot;
use crate::triage::session::{self, GOAL};

const IMAGE: &str = "/proc/self/exe";
const PROMPT: &str = "prompt.md";
const BUNDLE: &str = "bundle.json";
const PATH_MAX: usize = 4_096;
const _: () = assert!(GOAL.len() + PATH_MAX < PROMPT_MAX);
const _: () = assert!(matches!(GOAL, [.., b'\n']));

impl From<Unlaunched> for PortError {
    fn from(_: Unlaunched) -> Self {
        let detail = "the task's session is not launched";
        Self::new(PortErrorKind::Unavailable, detail)
    }
}

pub struct Launcher {
    records: Arc<dyn RecordStore>,
    blobs: Arc<dyn BlobStore>,
    settings: Settings,
    inputs: PathBuf,
    errors: PathBuf,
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
        let show = shown(agent)?;
        let mut options: Vec<OsString> = Vec::new();
        for word in &agent.wrap {
            options.extend(["--wrap".into(), word.into()]);
        }
        options.extend(["--hide".into(), hide.into()]);
        options.extend(["--cover".into(), cover.clone().into()]);
        options.extend(["--show".into(), show.into()]);
        // `cli::peer` stops at the first word outside its own options, so `--output-limit` stands behind them.
        options.extend(["--output-limit".into(), MAX_OUTPUT.to_string().into()]);
        Ok(Self {
            records,
            blobs,
            settings: Settings {
                sessions: cover.join(SESSIONS),
                working: cover.join(WORK),
                pairs: agent.pairs.clone(),
                program: agent.program.clone(),
            },
            inputs: cover.join(INPUTS),
            errors: cover.join(ERRORS),
            options,
            runtime: format!("/run/user/{}", layout.user()),
        })
    }

    pub fn launch(&self, task: TaskId) -> Result<Launch, Unlaunched> {
        granted(&*self.records, task)?;
        let failed = |error: io::Error| Unlaunched::Files(error.kind());
        let name = task.to_string();
        let session = self.settings.sessions.join(&name);
        cleared(&session, &[PROMPT, BUNDLE]).map_err(failed)?;
        cleared(&self.settings.working.join(&name), &[]).map_err(failed)?;
        let (create, stores) = (launch_into_absent, (&*self.records, &*self.blobs));
        let launched = session::launch_with(create, &self.settings, stores, task);
        let (mut words, read) = launched.map_err(Unlaunched::Session)?;
        let inputs = self.inputs.join(&name);
        handed_over(&session, &inputs, read).map_err(failed)?;
        let own = [("--inputs", inputs), ("--errors", self.errors.join(&name))];
        let own = own
            .into_iter()
            .flat_map(|(word, file)| [word.into(), file.into()]);
        words.splice(3..3, own.chain(self.options.iter().cloned()));
        let launch = Launch::new(IMAGE).env("XDG_RUNTIME_DIR", &self.runtime);
        Ok(words.into_iter().fold(launch.host_errors(), Launch::arg))
    }
}

pub(super) fn shown(agent: &Agent) -> io::Result<PathBuf> {
    let program = agent.program.first().ok_or(ErrorKind::InvalidInput)?;
    let program = PathBuf::from(program);
    let show = fs::canonicalize(&program).unwrap_or(program);
    if !hosted(&agent.wrap, &show) {
        let found = "TOD_AGENT: no unit under TOD_UNIT_WRAP shows its program";
        return Err(io::Error::new(ErrorKind::InvalidInput, found));
    }
    Ok(show)
}

pub(super) fn hosted(wrap: &[String], program: &Path) -> bool {
    // `/dev/null` is a character device, so host path resolution fails for its descendants.
    let [hidden, cover, image] = [DATA, AGENT, "tod"].map(|name| Path::new("/dev/null").join(name));
    let [session, place] = [SESSIONS, WORK].map(|name| cover.join(name));
    let wrap: Vec<OsString> = wrap.iter().map(OsString::from).collect();
    let unit = Unit {
        name: "",
        run_max_ms: 0,
        hidden: &hidden,
        cover: &cover,
        session: &session,
        image: &image,
        seen: &[program],
        place: &place,
        wrap: &wrap,
        command: &[(&image).into()],
    };
    unit.words().is_some()
}

/// If `dir` is a symbolic link, `cleared` leaves the target directory's entries intact and calls `fs::remove_dir` on
/// `dir`.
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

#[derive(serde::Serialize)]
struct Handed<'a> {
    build: &'a str,
    seed: String,
    invariant: &'a str,
}

fn handed_over(session: &Path, inputs: &Path, read: Snapshot) -> io::Result<()> {
    let delivered = read.delivered.as_ref();
    if let Some(bundle) = delivered.and_then(|delivered| delivered.bundle.as_ref()) {
        let path = session.join(BUNDLE);
        let typed = serde_json::to_vec(&Handed {
            build: &bundle.observed.build,
            seed: bundle.observed.seed.to_string(),
            invariant: &bundle.observed.invariant,
        });
        private(&path, &typed.expect("three texts have a JSON form"))?;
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
