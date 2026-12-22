//! `World` holds one kernel, one task under a lease and one admitted connection.

use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::connector::{Connector, Read, Window};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, Connection, ConnectionId, ConnectionState, ConnectorName,
    ConnectorVersion, ContentHash, Cost, Key, Locator, NoteId, PayloadRef, RunId, Scope, ScopeId,
    Serves, Task, TaskId, Timestamp, TraceId, WorkerId,
};
use tod_core::retention::{Registered, Retention};
use tod_core::verbs::Lease;
use tod_kernel::{Connectors, Kernel, KernelError, Need, Reading, Reuse};

use crate::connector::SourceConnector;
use crate::flaw::Flaw;
use crate::recorded::Recorded;
use crate::source::{Asks, Source};

pub struct World {
    pub kernel: Kernel,
    pub store: Arc<dyn RecordStore>,
    pub blobs: Arc<Recorded>,
    pub lease: Lease,
    pub run: RunId,
    pub home: CompartmentId,
    pub connection: ConnectionId,
    pub list: Connectors,
    pub source: Arc<Source>,
    pub clock: Arc<AtomicU64>,
    names: Mutex<Vec<String>>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Told {
    pub readings: Vec<String>,
    pub statement: Vec<String>,
}

#[must_use]
pub fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

#[must_use]
pub fn asked(resource: &str, window: Option<(u64, u64)>) -> Read {
    let resource = Locator::new(resource).expect("a resource of 1 to 2,048 bytes");
    let window =
        window.map(|(from, to)| Window::new(at(from), at(to)).expect("from lies before to"));
    Read { resource, window }
}

fn span(window: Option<Window>) -> String {
    let bounds =
        |window: Window| format!("{}..{}", window.from().as_millis(), window.to().as_millis());
    window.map_or_else(|| String::from("none"), bounds)
}

impl World {
    #[must_use]
    pub fn new(
        store: Option<Arc<dyn RecordStore>>,
        connector: SourceConnector,
        class: Retention,
    ) -> Self {
        Self::over(
            store,
            Arc::new(Source::default()),
            Arc::new(AtomicU64::new(0)),
            |_, _| connector,
            class,
        )
    }

    #[must_use]
    pub fn with(store: Option<Arc<dyn RecordStore>>, flaw: Option<Flaw>, class: Retention) -> Self {
        let (source, clock) = (Arc::new(Source::default()), Arc::new(AtomicU64::new(0)));
        let make = |source, clock| SourceConnector::new(source, clock, flaw);
        Self::over(store, source, clock, make, class)
    }

    pub fn over(
        store: Option<Arc<dyn RecordStore>>,
        source: Arc<Source>,
        clock: Arc<AtomicU64>,
        make: impl FnOnce(Arc<dyn Asks>, Arc<AtomicU64>) -> SourceConnector,
        class: Retention,
    ) -> Self {
        let connector = Arc::new(make(source.clone(), clock.clone()));
        Self::around(store, source, clock, connector, class)
    }

    pub fn around(
        store: Option<Arc<dyn RecordStore>>,
        source: Arc<Source>,
        clock: Arc<AtomicU64>,
        connector: Arc<dyn Connector>,
        class: Retention,
    ) -> Self {
        let mut ports = InMemoryPorts::new(11).ports();
        let store = store.unwrap_or_else(|| ports.record_store.clone());
        ports.record_store = store.clone();
        let blobs = Arc::new(Recorded::over(ports.blob_store.clone()));
        ports.blob_store = blobs.clone();
        let now = store.now().expect("the store reads its clock");
        let worker = WorkerId::mint(now, 0x300).expect("the clock lies inside the id range");
        let kernel = Kernel::new(ports, worker);
        let put = |record: Record| {
            let put = Transaction::new().put(record, Expect::Absent);
            store.commit(put).expect("the store takes a new row");
        };
        let scope = ScopeId::mint(now, 0x100).expect("the clock lies inside the id range");
        let home = CompartmentId::of(scope);
        let budget = Budget::capped_at(Cost::from_billionths(1));
        put(Record::Scope(Scope::new(
            scope,
            Authority::empty().with_read(home),
            budget,
            home,
            now,
        )));
        let task = TaskId::mint(now, 0x200).expect("the clock lies inside the id range");
        let mut row = Task::new(task, Serves::Goal, scope, home, now);
        row.exposed = true;
        put(Record::Task(row));
        let connection = ConnectionId::new("telemetry").expect("a label");
        let (name, version) = (
            ConnectorName::new("source-wire"),
            ConnectorVersion::new("1"),
        );
        let (name, version) = (name.expect("a label"), version.expect("a version"));
        let manifest = ContentHash::of(b"a manifest");
        let mut row = Connection::new(
            connection.clone(),
            name,
            version,
            manifest,
            scope,
            home,
            now,
        );
        row.state = ConnectionState::Admitted;
        put(Record::Connection(row));
        let lease = kernel.claim(task).expect("a new task is claimable");
        let run = RunId::mint(now, 0x400).expect("the clock lies inside the id range");
        let mut list = Connectors::default();
        assert!(list.register(connection.clone(), Registered::new(connector, class)));
        Self {
            kernel,
            store,
            blobs,
            lease,
            run,
            home,
            connection,
            list,
            source,
            clock,
            names: Mutex::new(Vec::new()),
        }
    }
}

impl World {
    fn name(&self, note: NoteId) -> String {
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        let text = note.to_string();
        let place = names
            .iter()
            .position(|name| *name == text)
            .unwrap_or_else(|| {
                names.push(text);
                names.len() - 1
            });
        format!("n{}", place + 1)
    }

    fn renamed(&self, text: &str) -> String {
        let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        let rename = |text: String, (place, name): (usize, &String)| {
            text.replace(name, &format!("n{}", place + 1))
        };
        names.iter().enumerate().fold(text.to_owned(), rename)
    }

    pub fn told(&self, reading: &Reading) -> String {
        let bytes = match reading.turn_bytes() {
            Some(Ok(bytes)) => format!("{:?}", String::from_utf8_lossy(bytes)),
            Some(Err(withheld)) => format!("withheld({:?})", withheld.declaration),
            None => String::from("-"),
        };
        let revision = |revision: Option<&str>| revision.unwrap_or("none").to_owned();
        match reading {
            Reading::Refused(refusal) => format!("refused {refusal:?}"),
            Reading::Answered { held, kept, .. } => {
                let (cover, window) = (held.cover(), span(held.window()));
                let revision = revision(held.revision().map(|stated| stated.as_str()));
                let (kept, observed) = (
                    kept.map(|note| self.name(note)),
                    held.observed().as_millis(),
                );
                let kept = kept.unwrap_or_else(|| String::from("-"));
                format!(
                    "answered {cover:?} window={window} observed={observed} revision={revision} kept={kept} bytes={bytes}"
                )
            }
            Reading::Reused(kept) => {
                let (note, window) = (self.name(kept.note), span(kept.window));
                let revision = revision(kept.revision.as_ref().map(|stated| stated.as_str()));
                let observed = kept.observed.as_millis();
                format!(
                    "reused {note} window={window} observed={observed} revision={revision} bytes={bytes}"
                )
            }
        }
    }

    pub fn read(&self, read: &Read) -> Result<String, KernelError> {
        let reading =
            self.kernel
                .read_connector(&self.list, &self.lease, &self.connection, read)?;
        Ok(self.told(&reading))
    }

    /// The second kernel shares the record store and the blob store of `self.kernel` under a worker id of its own.
    #[must_use]
    pub fn second(&self) -> Kernel {
        let mut ports = InMemoryPorts::new(12).ports();
        ports.record_store = self.store.clone();
        ports.blob_store = self.blobs.clone();
        let now = self.store.now().expect("the store reads its clock");
        let worker = WorkerId::mint(now, 0x301).expect("the clock lies inside the id range");
        Kernel::new(ports, worker)
    }

    pub fn ask(&self, read: Read, allowance_ms: u64, reuse: Reuse) -> Result<Told, KernelError> {
        self.ask_as(&self.kernel, &self.lease, read, allowance_ms, reuse)
    }

    pub fn ask_as(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        read: Read,
        allowance_ms: u64,
        reuse: Reuse,
    ) -> Result<Told, KernelError> {
        let need = Need {
            connection: self.connection.clone(),
            read,
            allowance_ms,
        };
        let consulted = kernel.consult_connector(&self.list, lease, self.run, &need, reuse)?;
        let readings = consulted
            .readings
            .iter()
            .map(|reading| self.told(reading))
            .collect();
        let statement = self.renamed(&self.statement(consulted.statement));
        Ok(Told {
            readings,
            statement: statement.lines().skip(1).map(str::to_owned).collect(),
        })
    }

    fn blob(&self, hash: &ContentHash) -> Vec<u8> {
        let bytes = self
            .blobs
            .get(self.home, hash)
            .expect("the blob store answers");
        bytes.expect("the blob stands in the task's compartment")
    }

    fn statement(&self, id: TraceId) -> String {
        let row = self
            .store
            .get(&Key::TraceEntry(id))
            .expect("the store answers");
        let Some(Record::TraceEntry(entry)) = row.map(|row| row.into_record()) else {
            panic!("a trace entry stands under the statement's id");
        };
        let PayloadRef::Stored(hash) = entry.payload_ref else {
            panic!("the statement's payload is a stored blob");
        };
        String::from_utf8_lossy(&self.blob(&hash)).into_owned()
    }

    pub fn stored(&self, name: &str) -> Vec<String> {
        let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        let place: usize = name
            .trim_start_matches('n')
            .parse()
            .expect("a name of a kept note");
        let Some(named) = names.get(place.saturating_sub(1)) else {
            return Vec::new();
        };
        let id: NoteId = named.parse().expect("a note id in its standing spelling");
        drop(names);
        let row = self.store.get(&Key::Note(id)).expect("the store answers");
        let Some(Record::Note(note)) = row.map(|row| row.into_record()) else {
            panic!("a note stands under the kept id");
        };
        let text = String::from_utf8_lossy(&self.blob(&note.body)).into_owned();
        text.lines().map(str::to_owned).collect()
    }
}
