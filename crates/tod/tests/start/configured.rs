use std::ffi::OsString;
use std::fs;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use tod::serve::Host;
use tod::serve::agent::{Names, OnLaunch};
use tod::serve::peer::FixedPeer;
use tod::serve::run::Woke;
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::records::{Key, Scope, SourceCursor, SourceId};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{Step, StepEnd};

use crate::peer::{self, GRACE, Part};
use crate::support::{self, Case, Keys, StandIn, StoreClock};

pub const MODEL: &str = "case.model-1";
pub const CAP: u64 = 9_000_000_000;
pub const PRICE_IN: u64 = 3;
pub const PRICE_OUT: u64 = 7;
pub const BODY: &str = r#"{"anthropic_version":"bedrock-2023-05-31","max_tokens":2000,"messages":[{"role":"user","content":"hi"}]}"#;
pub const ANSWER: &str = r#"{"content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":2,"output_tokens":5}}"#;
/// Each region's budget covers exactly one `BODY` call.
pub const UNITS: u64 = BODY.len() as u64 + 1_024 + 2_000;

pub fn names() -> Names {
    let text = |text: &str| Some(OsString::from(text));
    [
        text("/opt/agent run --port {port}"),
        text("LANG=C PORT={port}"),
        text("/usr/bin/wrap --user"),
        text(MODEL),
        text(&CAP.to_string()),
        text("region-a region-b"),
        text(&UNITS.to_string()),
        text(&PRICE_IN.to_string()),
        text(&PRICE_OUT.to_string()),
    ]
}

const PART: &str = "configured::part";

#[test]
fn part() {
    peer::play(|role, _| {
        let calls = role.strip_prefix("calls ").map(|count| count.parse());
        match calls {
            Some(count) => Part::script(Calls(count.expect("a count of calls"), Vec::new())),
            None => Part::script(FixedPeer),
        }
    });
}

struct Calls(usize, Vec<tod_core::records::EventId>);

impl ScriptedPeer for Calls {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => return PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) => self.1.clone_from(&context.pending_events),
            Some(RunReply::Model(answer)) if answer == ANSWER.as_bytes() => self.0 -= 1,
            Some(_) => return PeerMove::Exit,
        }
        if self.0 > 0 {
            return PeerMove::Ask(RunRequest::ProviderCall(BODY.as_bytes().to_vec()));
        }
        let step = Step::new(self.1.clone(), Vec::new(), Vec::new(), StepEnd::Finish);
        PeerMove::Ask(RunRequest::CommitStep(step))
    }
}

pub fn child(role: &str) -> OnLaunch {
    let role = role.to_owned();
    Arc::new(move |_| peer::launch(PART, &role, 0, GRACE))
}

pub fn close_inherited() {
    for fd in tod::descriptors::inherited().expect("the descriptor table reads") {
        across_exec(i32::try_from(fd).expect("a descriptor"), false);
    }
}

pub fn across_exec(fd: i32, open: bool) {
    let flags = if open { 0 } else { libc::FD_CLOEXEC };
    // SAFETY: `F_SETFD` takes one integer and touches no memory of this process.
    let set = unsafe { libc::fcntl(fd, libc::F_SETFD, flags) };
    assert_eq!(set, 0, "the flags of descriptor {fd} are set");
}

pub struct Client {
    case: Case,
    stand_in: StandIn,
}

impl Client {
    pub fn new(keys: &Keys) -> Self {
        let (case, stand_in) = (Case::new("model-client"), StandIn::serving(keys));
        let (dir, reads) = (case.root().display(), stand_in.program().display());
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" != bedrock-runtime ]; then exec \"{reads}\" \"$@\"; fi\n\
             printf '%s\\n' \"$HOME $*\" >> \"{dir}/calls\"\n\
             /bin/cat >> \"{dir}/bodies\"\n\
             printf '%s' '{ANSWER}'\n"
        );
        let client = Self { case, stand_in };
        fs::write(client.program(), script).expect("the client's script");
        let run = fs::Permissions::from_mode(0o700);
        fs::set_permissions(client.program(), run).expect("the client runs");
        client
    }

    pub fn program(&self) -> PathBuf {
        self.case.root().join("client")
    }

    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.case.root().join(name)).unwrap_or_default()
    }

    pub fn finish(self) {
        drop(self.stand_in);
        self.case.finish();
    }
}

#[derive(Clone)]
pub struct Door(Arc<rustls::ClientConfig>);

impl Door {
    pub fn new(keys: &Keys) -> Self {
        Self(support::client(keys, true))
    }

    fn address() -> SocketAddr {
        let listeners = support::listeners();
        let [address] = listeners[..] else {
            panic!("one listener: {listeners:?}");
        };
        address.into()
    }

    pub fn post(&self, path: &str, body: &[u8]) -> Vec<u8> {
        support::exchange(Self::address(), &self.0, &support::post(path, body))
    }

    pub fn declare(&self, path: &str, length: usize) -> Vec<u8> {
        support::exchange(
            Self::address(),
            &self.0,
            &support::declared(path, b"", length),
        )
    }

    pub fn health(&self) -> serde_json::Value {
        let asked = support::exchange(Self::address(), &self.0, &support::admitted());
        support::document(&asked)
    }

    fn settled(&self) -> bool {
        let health = self.health();
        let rested = health["sources"][0]["pending"] == 0 && health["leases_held"] == 0;
        rested || health["paused"] == true
    }
}

pub type Phase<'a> = Box<dyn FnOnce(&Door) + Send + 'a>;

pub fn wait(keys: &Keys, phases: Vec<Phase<'static>>) -> tod::serve::run::Wait {
    let (door, mut phases) = (Door::new(keys), phases.into_iter());
    let mut since: Option<Instant> = None;
    Box::new(move |_| {
        if let Some(since) = since
            && !door.settled()
        {
            assert!(since.elapsed() < support::DEADLINE, "{}", door.health());
            std::thread::yield_now();
            return Woke::Again;
        }
        since = Some(Instant::now());
        phases.next().map_or(Woke::Done, |phase| {
            phase(&door);
            Woke::Again
        })
    })
}

pub fn entry(root: &Path, host: Host, client: &Path, names: Names) -> u8 {
    close_inherited();
    let references = support::references();
    tod::serve::entry(support::line(), root, host, references, client, names)
}

pub fn served(
    case: &Case,
    clock: &StoreClock,
    role: &str,
    names: Names,
    phases: Vec<Phase<'static>>,
) -> Client {
    let keys = support::keys();
    let client = Client::new(&keys);
    let mut host = support::host(clock, wait(&keys, phases), support::no_stops());
    host.on_launch = child(role);
    assert_eq!(entry(case.root(), host, &client.program(), names), 0);
    client
}

pub fn registered(records: &dyn RecordStore, source: &str) -> (SourceCursor, Scope) {
    let source = SourceId::new(source).expect("a source");
    let read = |key: &Key| {
        records
            .get(key)
            .expect("a read")
            .expect("a row")
            .into_record()
    };
    let Record::SourceCursor(cursor) = read(&Key::SourceCursor(source)) else {
        panic!("a cursor");
    };
    let Record::Scope(scope) = read(&Key::Scope(cursor.scope)) else {
        panic!("a scope");
    };
    (cursor, scope)
}
