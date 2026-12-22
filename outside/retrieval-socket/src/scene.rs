use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use retrieval_port::adapter::Wired;
use retrieval_port::flaw::Flaw;
use tod_core::identity::Identity;
use tod_core::ports::retrieval::{
    Content, Entry, MemoryKey, Provenance, Retrieval, Revision, SourceName, Staging,
};
use tod_kernel::{GatherQuery, Gathered, KernelError, Retriever};
use tod_store_sqlite::SqliteStore;

use crate::desk::{Desk, list, wall, words};
use crate::hooked::Hooked;
use crate::link::{Mend, Reading, Sending, Socket, Wait, Waiting};
use crate::relay::Relay;
use crate::remote::Remote;
use crate::routed::Routed;
use crate::timed::Timed;
use crate::watched::Watched;

pub struct Scene {
    pub remote: Remote,
    pub desk: Desk,
    pub retriever: Retriever,
    pub hook: Arc<Hooked>,
    pub ports: Arc<Timed>,
    pub relay: Option<Relay>,
}

pub fn told(result: &Result<Gathered, KernelError>) -> String {
    let listed = |items: &[tod_kernel::Item]| {
        let named = |item: &tod_kernel::Item| match item {
            tod_kernel::Item::Record { key, version, .. } => format!("tod:{key:?}@{version}"),
            tod_kernel::Item::Memory {
                source,
                key,
                revision,
                ..
            } => format!("{}:{}@{}", source.as_str(), key.as_str(), revision.as_str()),
        };
        items.iter().map(named).collect::<Vec<_>>().join(",")
    };
    match result {
        Ok(Gathered::Whole { items, more }) => format!("whole [{}] more={more}", listed(items)),
        Ok(Gathered::Partial { items, more, gaps }) => {
            format!(
                "partial [{}] more={more} gaps: {}",
                listed(items),
                words(gaps)
            )
        }
        Err(error) => format!("error {error:?}"),
    }
}

pub fn query(text: &str, limit: usize, deadline_ms: u64, sources: &[&str]) -> GatherQuery {
    let named = |name: &&str| SourceName::new(name).expect("a source name");
    let sources = sources.iter().map(named).collect();
    GatherQuery::new(text, limit, deadline_ms, sources, None, None)
        .expect("a query of the kernel's form")
}

pub fn entry(identity: Identity, source: &str, key: &str, text: &str) -> Entry {
    Entry {
        workspace: identity.workspace(),
        source: SourceName::new(source).expect("a source name"),
        key: MemoryKey::new(key).expect("a key"),
        content: Content::new(text.as_bytes().to_vec()),
        readers: [identity.principal()].into(),
        provenance: Provenance::new("session=socket").expect("a provenance"),
    }
}

impl Scene {
    /// The SQLite store uses `wall`; the socket uses the caller's `clock`.
    pub fn new(
        program: &Path,
        dir: &Path,
        people: &[Identity],
        clock: Reading,
        wait: Wait,
        mend: Mend,
    ) -> Self {
        let socket = Socket::new(dir.join("data.sock"), clock, wait, mend);
        Self::over(
            program,
            dir,
            people,
            Arc::new(Wired::new(socket, Flaw::None)),
        )
    }

    /// `watched` wraps the socket adapter in `Watched`, which reads `wall`, the clock of the SQLite store.
    pub fn watched(
        program: &Path,
        dir: &Path,
        people: &[Identity],
        clock: Reading,
        mend: Mend,
        margin: Duration,
    ) -> Self {
        let socket = Socket::new(dir.join("data.sock"), clock, Wait::Clock, mend);
        let inner: Arc<dyn Retrieval> = Arc::new(Wired::new(socket, Flaw::None));
        let port = Watched::new(inner, Arc::new(wall), margin);
        Self::over(program, dir, people, Arc::new(port))
    }

    pub fn routed(program: &Path, dir: &Path, people: &[Identity]) -> Self {
        Self::routed_by(program, dir, people, Waiting::BySocket)
    }

    pub fn routed_by(program: &Path, dir: &Path, people: &[Identity], waiting: Waiting) -> Self {
        let mut routed = Routed::new(dir.join("data.sock"), Arc::new(wall));
        routed.waiting = waiting;
        Self::over(
            program,
            dir,
            people,
            Arc::new(Wired::new(routed, Flaw::None)),
        )
    }

    /// `relayed` starts the relay program from the provider program's directory and connects the socket adapter to
    /// `relay.sock`; with `Some(margin)` the adapter stands inside `Watched`.
    pub fn relayed(
        program: &Path,
        dir: &Path,
        people: &[Identity],
        mend: Mend,
        margin: Option<Duration>,
        sending: Sending,
    ) -> Self {
        let relay = Relay::start(&program.with_file_name("relay"), dir);
        let mut socket = Socket::new(relay.path.clone(), Arc::new(wall), Wait::Clock, mend);
        socket.sending = sending;
        let inner: Arc<dyn Retrieval> = Arc::new(Wired::new(socket, Flaw::None));
        let port = match margin {
            Some(margin) => Arc::new(Watched::new(inner, Arc::new(wall), margin)),
            None => inner,
        };
        let mut scene = Self::over(program, dir, people, port);
        scene.relay = Some(relay);
        scene
    }

    fn over(program: &Path, dir: &Path, people: &[Identity], port: Arc<dyn Retrieval>) -> Self {
        let remote = Remote::start(program, dir);
        let store = SqliteStore::create(&dir.join("store"), Arc::new(wall));
        let store = Arc::new(store.expect("the directory takes a store"));
        let desk = Desk::new(Some(store), people, 7);
        let ports = Arc::new(Timed::new(port));
        let hook = Arc::new(Hooked::new(ports.clone()));
        let retriever = Retriever::new(Some(hook.clone()), list());
        retriever.enable();
        Self {
            remote,
            desk,
            retriever,
            hook,
            ports,
            relay: None,
        }
    }

    pub fn record(&self, seat: usize, source: &str, key: &str, text: &str) -> Option<Revision> {
        let identity = self.desk.seats[seat].identity;
        self.remote
            .lay(&Staging::Record(entry(identity, source, key, text)))
    }

    pub fn timed(&mut self, seat: usize, query: &GatherQuery) -> (String, u128) {
        let began = Instant::now();
        let result = self.desk.gather(&self.retriever, seat, query);
        (told(&result), began.elapsed().as_micros())
    }

    pub fn ported(&mut self, seat: usize, query: &GatherQuery) -> (String, u128, (u64, u64)) {
        self.ports.taken();
        let (told, micros) = self.timed(seat, query);
        (told, micros, self.ports.taken())
    }
}
