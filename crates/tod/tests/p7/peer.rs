use std::fs::{self, DirBuilder};
use std::io::{self, Cursor, ErrorKind, Sink};
use std::mem;
use std::os::unix::fs::DirBuilderExt;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tod::peer::{self, Cause, HostSide, Hosting, run_course};
use tod::session::{self, Settings};
use tod::triage::course::Triage;
use tod::triage::inputs::{Inputs, Snapshot};
use tod::triage::session::{Unlaunched, launch};
use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::ports::wiring::Ports;
use tod_core::records::{DestinationId, TaskId};
use tod_core::run::{RunReply, RunRequest};

use crate::hosting::Script;

const GUARD: Duration = Duration::from_secs(60);
const HANGS: &str = "the peer's loop hangs";
pub const RELATIVE_ROOT: Unlaunched = Unlaunched::Session(session::Unlaunched::WorkingRoot);

static MADE: AtomicU64 = AtomicU64::new(0);

pub struct Sessions {
    root: PathBuf,
    settings: Settings,
}

impl Sessions {
    pub fn new() -> Self {
        let since = SystemTime::now().duration_since(UNIX_EPOCH);
        let nanos = since.expect("a time after the epoch").as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("p7-{}-{nanos}-{count}", process::id());
        let made = |dir: PathBuf| {
            let made = DirBuilder::new().mode(0o700).create(&dir);
            made.expect("a new directory");
            dir
        };
        let root = made(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name));
        let settings = Settings {
            sessions: made(root.join("sessions")),
            working: made(root.join("working")),
            pairs: Vec::new(),
            program: vec!["/unstarted".into()],
        };
        Self { root, settings }
    }

    pub fn launch(&self, ports: &Ports, task: TaskId) -> Inputs {
        self.snapshot(ports, task).delivered
    }

    pub fn snapshot(&self, ports: &Ports, task: TaskId) -> Snapshot {
        let (records, blobs) = (&*ports.record_store, &*ports.blob_store);
        let launched = launch(&self.settings, records, blobs, task);
        let (words, inputs) = launched.expect("a launch");
        let name = task.to_string();
        let session = self.settings.sessions.join(&name);
        let place = self.settings.working.join(&name);
        let held = |dir: &Path| -> Vec<_> {
            let files = fs::read_dir(dir).expect("a directory of the session");
            files
                .map(|file| file.expect("an entry").file_name())
                .collect()
        };
        assert_eq!(held(&session), ["prompt.md"]);
        assert!(held(&place).is_empty(), "{place:?}");
        let prompt = fs::read(session.join("prompt.md")).expect("the prompt");
        assert_eq!(prompt, include_bytes!("../../goal/triage.md"));
        let expected = ["peer".as_ref(), session.as_os_str(), place.as_os_str()];
        assert_eq!(words[..3], expected);
        assert_eq!(words[3..], ["--", "/unstarted"]);
        inputs
    }

    pub fn at_a_relative_root(mut self) -> Self {
        self.settings.working = "working".into();
        self
    }

    pub fn refused(&self, ports: &Ports, task: TaskId) -> Option<Unlaunched> {
        let (records, blobs) = (&*ports.record_store, &*ports.blob_store);
        launch(&self.settings, records, blobs, task).err()
    }

    pub fn made_no_directory(&self) -> bool {
        [&self.settings.sessions, &self.settings.working]
            .into_iter()
            .all(|root| fs::read_dir(root).expect("a root").next().is_none())
    }
}

impl Drop for Sessions {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.root);
        assert!(removed.is_ok() || thread::panicking(), "{removed:?}");
    }
}

impl Hosting for Script {
    type Input = Sink;
    type Output = Cursor<Vec<u8>>;
    type Child = ();

    fn start(self) -> io::Result<(Sink, Cursor<Vec<u8>>, ())> {
        Ok((io::sink(), Cursor::new(self.frames()), ()))
    }

    fn end((): ()) -> io::Result<bool> {
        Ok(true)
    }
}

struct Turns {
    asks: Sender<RunRequest>,
    replies: Receiver<RunReply>,
    owed: bool,
}

impl HostSide for Turns {
    fn send(&mut self, request: &RunRequest) -> io::Result<()> {
        let owed = mem::replace(&mut self.owed, true);
        assert!(!owed, "{request:?} ahead of the last reply");
        let sent = self.asks.send(request.clone());
        sent.map_err(|_| ErrorKind::BrokenPipe.into())
    }

    fn reply(&mut self) -> io::Result<Option<RunReply>> {
        assert!(mem::take(&mut self.owed), "a reply read with no request");
        Ok(self.replies.recv().ok())
    }
}

#[derive(Clone, Copy)]
pub enum Ended {
    Stepped,
    NoResult(Cause),
}

impl Ended {
    const fn of(self, task: TaskId) -> peer::Ended {
        match self {
            Self::Stepped => peer::Ended::Stepped,
            Self::NoResult(cause) => peer::Ended::NoResult(task, cause),
        }
    }
}

pub struct Looped {
    task: TaskId,
    asked: Receiver<RunRequest>,
    replies: Option<Sender<RunReply>>,
    over: Receiver<()>,
    thread: Option<JoinHandle<peer::Ended>>,
    ends: Option<Ended>,
    at: String,
}

impl Looped {
    pub fn new(
        sessions: &Sessions,
        ports: &Ports,
        destination: DestinationId,
        task: TaskId,
        script: Option<Script>,
    ) -> Self {
        let mut course = Triage::new(destination, sessions.snapshot(ports, task));
        let (asks, asked) = channel();
        let (answers, replies) = channel();
        let owed = false;
        let host = Turns {
            asks,
            replies,
            owed,
        };
        let (running, over) = channel();
        let thread = thread::spawn(move || {
            let _running: Sender<()> = running;
            run_course(host, script, &mut course).0
        });
        Self {
            task,
            asked,
            replies: Some(answers),
            over,
            thread: Some(thread),
            ends: Some(Ended::Stepped),
            at: String::new(),
        }
    }

    pub fn ending(mut self, ends: Option<Ended>, at: &str) -> Self {
        (self.ends, self.at) = (ends, at.into());
        self
    }

    fn join(&mut self) -> Option<peer::Ended> {
        self.replies = None;
        let thread = self.thread.take()?;
        let over = self.over.recv_timeout(GUARD);
        assert_eq!(over, Err(RecvTimeoutError::Disconnected), "{HANGS}");
        let ended = thread.join();
        Some(ended.unwrap_or_else(|panic| resume_unwind(panic)))
    }
}

impl ScriptedPeer for Looped {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        if let (Some(reply), Some(replies)) = (reply, &self.replies) {
            let _ = replies.send(reply.clone());
        }
        match self.asked.recv_timeout(GUARD) {
            Ok(request) => PeerMove::Ask(request),
            Err(RecvTimeoutError::Disconnected) => {
                let ended = self.join();
                if let Some(ends) = self.ends {
                    let expected = Some(ends.of(self.task));
                    assert_eq!(ended, expected, "the loop's end {}", self.at);
                }
                PeerMove::Exit
            }
            Err(RecvTimeoutError::Timeout) => {
                self.thread = None;
                panic!("{HANGS}")
            }
        }
    }
}

impl Drop for Looped {
    fn drop(&mut self) {
        if !thread::panicking() {
            self.join();
        }
    }
}
