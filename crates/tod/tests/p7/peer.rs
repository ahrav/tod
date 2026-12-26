use std::fs;
use std::io::{self, Cursor, ErrorKind, Sink};
use std::panic::resume_unwind;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use tod::peer::{Ended, HostSide, Hosting, run_course};
use tod::session::{self, Settings};
use tod::stores::Scratch;
use tod::triage::course::Triage;
use tod::triage::inputs::Inputs;
use tod::triage::session::{Unlaunched, launch};
use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::ports::wiring::Ports;
use tod_core::records::{DestinationId, TaskId};
use tod_core::run::{RunReply, RunRequest};

use crate::hosting::Script;

const GUARD: Duration = Duration::from_secs(60);
pub const RELATIVE_ROOT: Unlaunched = Unlaunched::Session(session::Unlaunched::WorkingRoot);

pub struct Sessions {
    scratch: Scratch,
    settings: Settings,
}

impl Sessions {
    pub fn new() -> Self {
        let scratch = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "p7");
        let scratch = scratch.expect("a scratch directory");
        let root = |name: &str| {
            let root = scratch.path().join(name);
            fs::create_dir(&root).expect("a root");
            root
        };
        let settings = Settings {
            sessions: root("sessions"),
            working: root("working"),
            pairs: Vec::new(),
            program: vec!["/unstarted".into()],
        };
        Self { scratch, settings }
    }

    pub fn launch(&self, ports: &Ports, task: TaskId) -> Inputs {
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
}

impl Drop for Sessions {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(self.scratch.path());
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

    fn end((): ()) -> io::Result<()> {
        Ok(())
    }
}

struct Turns {
    asks: Sender<RunRequest>,
    replies: Receiver<RunReply>,
}

impl HostSide for Turns {
    fn send(&mut self, request: &RunRequest) -> io::Result<()> {
        let sent = self.asks.send(request.clone());
        sent.map_err(|_| ErrorKind::BrokenPipe.into())
    }

    fn reply(&mut self) -> io::Result<Option<RunReply>> {
        Ok(self.replies.recv().ok())
    }
}

pub struct Looped {
    asked: Receiver<RunRequest>,
    replies: Option<Sender<RunReply>>,
    thread: Option<JoinHandle<Ended>>,
}

impl Looped {
    pub fn new(
        sessions: &Sessions,
        ports: &Ports,
        destination: DestinationId,
        task: TaskId,
        script: Option<Script>,
    ) -> Self {
        let mut course = Triage::new(destination, sessions.launch(ports, task));
        let (asks, asked) = channel();
        let (answers, replies) = channel();
        let host = Turns { asks, replies };
        let thread = thread::spawn(move || run_course(host, script, &mut course));
        Self {
            asked,
            replies: Some(answers),
            thread: Some(thread),
        }
    }

    fn join(&mut self) -> Option<Ended> {
        self.replies = None;
        let joined = self.thread.take().map(JoinHandle::join);
        joined.map(|ended| ended.unwrap_or_else(|panic| resume_unwind(panic)))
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
                assert_eq!(self.join(), Some(Ended::Stepped), "the loop's end");
                PeerMove::Exit
            }
            Err(RecvTimeoutError::Timeout) => panic!("the peer's loop hangs"),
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
