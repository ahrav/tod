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
use tod_core::records::{Authority, DestinationId, Key, TaskId};
use tod_sandbox_unit::unit::Unit;

use super::agent::{Agent, Launch, MAX_OUTPUT};
use super::layout::{AGENT, ERRORS, INPUTS, Layout, ROOT, SESSIONS, WORK};
use super::setup::sink;
use crate::session::{PROMPT_MAX, Settings, launch_into_absent};
use crate::triage::inputs::Snapshot;
use crate::triage::session::{self, GOAL};

const IMAGE: &str = "/proc/self/exe";
const PROMPT: &str = "prompt.md";
const BUNDLE: &str = "bundle.json";
const PATH_MAX: usize = 4_096;
const _: () = assert!(GOAL.len() + PATH_MAX < PROMPT_MAX);
const _: () = assert!(matches!(GOAL, [.., b'\n']));

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unlaunched {
    Read(PortError),
    Publish,
    ReadGrant,
    Session(session::Unlaunched),
    Files(ErrorKind),
    /// The program's path leads to an entry that is no regular file.
    Program,
}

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
    /// An error of the kind `InvalidData` refuses `TOD_AGENT_SHOW` or `TOD_UNIT_WRAP`, and its text holds no value.
    pub fn new(
        agent: &Agent,
        layout: &Layout,
        records: Arc<dyn RecordStore>,
        blobs: Arc<dyn BlobStore>,
    ) -> io::Result<Self> {
        let cover = fs::canonicalize(layout.tod())?;
        let own = cover.join(AGENT);
        let (first, rest) = agent.program.split_first().ok_or(ErrorKind::InvalidInput)?;
        let program = fs::canonicalize(first).unwrap_or_else(|_| first.into());
        let mut seen = vec![&*program];
        seen.extend(agent.show.iter().map(Path::new));
        let refused = |kind, found: String| Err(io::Error::new(kind, found));
        // `Unit::words` binds a path below `builds` of the cover. No path of the configuration gets that exception.
        let shown = |path: &Path| {
            !path.starts_with(&cover) && hosted(&["/usr/bin/env".to_owned()], &[path], &cover)
        };
        if !shown(&program) || no_file(&program) {
            let found = "TOD_AGENT: no unit under TOD_UNIT_WRAP shows its program";
            return refused(ErrorKind::InvalidInput, found.to_owned());
        }
        let resolved = |path: &Path| fs::canonicalize(path).is_ok_and(|at| at.as_os_str() == path);
        let listed = |path: &Path| shown(path) && resolved(path) && !broad(path, path.is_file());
        if let Some(at) = agent.show.iter().position(|path| !listed(path.as_ref())) {
            let at = at + 1;
            let found = format!("TOD_AGENT_SHOW: path {at} is none that a session's unit shows");
            return refused(ErrorKind::InvalidData, found);
        }
        // The unit starts the wrapper by its configured path, so a link there leads on below the unit's own root.
        let held = |at: PathBuf| {
            seen.contains(&&*at) || hosted(&[at.display().to_string()], &seen, &cover)
        };
        let led = || fs::canonicalize(&agent.wrap[0]).map_or(true, held);
        if !hosted(&agent.wrap, &seen, &cover) || !led() {
            let found = "TOD_UNIT_WRAP: no session's unit shows its first word";
            return refused(ErrorKind::InvalidData, found.to_owned());
        }
        let mut options: Vec<OsString> = Vec::new();
        for word in &agent.wrap {
            options.extend(["--wrap".into(), word.into()]);
        }
        options.extend(["--cover".into(), cover.clone().into()]);
        for path in &seen {
            options.extend(["--show".into(), path.into()]);
        }
        // `cli::peer` stops at the first word outside its own options, so `--output-limit` stands behind them.
        options.extend(["--output-limit".into(), MAX_OUTPUT.to_string().into()]);
        Ok(Self {
            records,
            blobs,
            settings: Settings {
                sessions: own.join(SESSIONS),
                working: own.join(WORK),
                pairs: agent.pairs.clone(),
                program: [&[program.display().to_string()], rest].concat(),
            },
            inputs: own.join(INPUTS),
            errors: own.join(ERRORS),
            options,
            runtime: format!("/run/user/{}", layout.user()),
        })
    }

    pub fn launch(&self, task: TaskId) -> Result<Launch, Unlaunched> {
        self.granted(task)?;
        if no_file(self.settings.program[0].as_ref()) {
            return Err(Unlaunched::Program);
        }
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

    fn granted(&self, task: TaskId) -> Result<(), Unlaunched> {
        let row = |key| self.records.get(&key).map_err(Unlaunched::Read);
        let task = row(Key::Task(task))?.map(Versioned::into_record);
        let Some(Record::Task(task)) = task else {
            return Err(Unlaunched::Publish);
        };
        let scope = row(Key::Scope(task.scope))?.map(Versioned::into_record);
        let Some(Record::Scope(scope)) = scope else {
            return Err(Unlaunched::Publish);
        };
        if !publishes_alone(&scope.authority, &sink()) {
            return Err(Unlaunched::Publish);
        }
        let own = Authority::empty().with_read(task.compartment);
        if scope.authority != own.with_publish(sink()) {
            return Err(Unlaunched::ReadGrant);
        }
        Ok(())
    }
}

fn publishes_alone(authority: &Authority, to: &DestinationId) -> bool {
    authority.publish_set().eq([to]) && !is_owner_bound(to)
}

/// An absent path passes, since a program can be installed behind the start.
fn no_file(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|found| !found.is_file())
}

/// An entry directly below `/` can show a whole tree of the host, and a directory directly below `/home` a user's home.
fn broad(path: &Path, file: bool) -> bool {
    let directly = |at: &str| path.parent() == Some(at.as_ref());
    directly("/") || (directly("/home") && !file)
}

pub(super) fn hosted(wrap: &[String], seen: &[&Path], cover: &Path) -> bool {
    let own = cover.join(AGENT);
    let [root, session, place, image] = [ROOT, SESSIONS, WORK, "tod"].map(|name| own.join(name));
    let wrap: Vec<OsString> = wrap.iter().map(OsString::from).collect();
    let unit = Unit {
        name: "",
        run_max_ms: 0,
        root: &root,
        cover,
        session: &session,
        image: &image,
        seen,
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

#[cfg(test)]
mod tests {
    use tod_core::message::OWNER;
    use tod_core::records::{Authority, DestinationId};

    use super::publishes_alone;
    use crate::serve::setup::sink;

    #[test]
    fn a_scope_that_publishes_to_the_owner_alone_is_refused_against_the_owner() {
        let owner = DestinationId::new(OWNER).expect("a destination");
        let alone = |to: &DestinationId| Authority::empty().with_publish(to.clone());
        assert!(!publishes_alone(&alone(&owner), &owner));
        assert!(publishes_alone(&alone(&sink()), &sink()));
    }

    /// A file directly below `/home` is no user's home.
    #[test]
    fn an_entry_directly_below_the_root_and_a_directory_directly_below_home_are_broad() {
        for (path, file, broad) in [
            ("/srv", false, true),
            ("/held", true, true),
            ("/home/svc", false, true),
            ("/home/held", true, false),
            ("/home/svc/conf", false, false),
            ("/srv/home/svc", false, false),
        ] {
            assert_eq!(super::broad(path.as_ref(), file), broad, "{path} {file}");
        }
    }
}
