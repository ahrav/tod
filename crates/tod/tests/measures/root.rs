use std::collections::BTreeSet;
use std::fs;
use std::sync::Arc;

use serde_json::Value;
use tod::serve::args;
use tod::serve::health::HealthFile;
use tod::serve::layout::{SINK, SPOOL};
use tod::serve::projects::{gain, judged, label};
use tod::serve::run::{Board, GateCounts, Stepped, Stepper};
use tod::serve::setup::{self, Opened};
use tod::serve::wire::{Fixed, service_ports};
use tod::stores::{self, Stores};
use tod::triage::route::route;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, InstructionVersion, Key, ModelVersion,
    Scope, ScopeId, SourceCursor, SourceId, TaskId, Timestamp,
};
use tod_core::run::RunReply;
use tod_core::verbs::ProviderPolicy;
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use crate::case::{Case, LINE, StoreClock, fns, service_root};
use crate::hosting::Script;
use crate::peer::{Looped, Sessions};

pub const ALPHA: &str = "acme/alpha";
pub const BETA: &str = "acme/beta";
pub const NEW: &str = r#"{"act":"new"}"#;
pub const START: u64 = 4_000_000_000_000;
const CAP: Cost = Cost::from_billionths(100);
const STEPS: usize = 256;

pub fn bundle(id: &str, seed: u64) -> String {
    let body = format!(r#"{{"build":"b","seed":{seed},"invariant":"i","artifacts":[]}}"#);
    envelope(id, &body)
}

pub fn envelope(id: &str, body: &str) -> String {
    format!(r#"{{"v":1,"feed":"dst","id":"{id}","body":{body}}}"#)
}

pub fn source(of: &str) -> SourceId {
    let name = if of.contains('/') {
        label(of)
    } else {
        of.to_owned()
    };
    SourceId::new(&name).expect("a source")
}

pub fn private() -> DestinationId {
    DestinationId::new("private").expect("a destination")
}

struct Exits;

impl ScriptedPeer for Exits {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        PeerMove::Exit
    }
}

pub struct Root {
    case: Case,
    pub clock: StoreClock,
    ids: (Arc<InMemoryClock>, Arc<InMemoryEntropy>),
}

impl Root {
    pub fn new(name: &str) -> Self {
        let (case, clock) = (Case::new(name), StoreClock::at(START));
        drop(service_root(&case, &clock));
        let at = Timestamp::from_millis(START);
        let ids = (InMemoryClock::new(at), InMemoryEntropy::new(607));
        let ids = (Arc::new(ids.0), Arc::new(ids.1));
        let root = Self { case, clock, ids };
        root.plant_triage(at);
        root
    }

    fn plant_triage(&self, at: Timestamp) {
        let id = ScopeId::mint(at, self.ids.1.next_u128()).expect("a scope's id");
        let own = CompartmentId::of(id);
        let authority = Authority::empty().with_read(own).with_publish(private());
        let scope = Scope::new(id, authority, Budget::capped_at(CAP), own, at);
        let cursor = SourceCursor::new(source("triage"), 60_000, id, own, at);
        let stores = self.stores();
        stores.blobs.put(own, &[]).expect("the blob of no bytes");
        let pair = Transaction::new()
            .put(Record::Scope(scope), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
        stores.records.commit(pair).expect("the triage pair");
    }

    pub fn stores(&self) -> Stores {
        let data = self.case.layout();
        stores::open_on(data.data(), self.clock.host()).expect("the stores open")
    }

    pub fn gain(&self, names: &[&str]) {
        let entries = names.iter().enumerate();
        let entries = entries.map(|(at, name)| format!("{name}:1:w{at}"));
        let text = entries.collect::<Vec<_>>().join(" ");
        let projects = judged(Some(text.as_ref()), CAP).expect("the projects' form");
        let ids = (&*self.ids.0 as _, &*self.ids.1 as _);
        gain(self.case.layout().data(), ids, &projects).expect("the gain");
    }

    fn opened(&self) -> Opened {
        let ids = (&*self.ids.0 as _, &*self.ids.1 as _);
        let (layout, clock) = (self.case.layout(), self.clock.host());
        let stops: tod::serve::Stops = Arc::new(|_| {});
        let opened = setup::set_up(&layout, &clock, &BTreeSet::new(), ids, &stops, fns());
        opened.expect("the root opens")
    }

    pub fn append(&self, posts: &[(&str, String)]) {
        let spool = IntakeSpool::open(&self.case.layout().data().join(SPOOL));
        let spool = spool.expect("the spool opens");
        for (of, body) in posts {
            let arrival = route(body.as_bytes()).expect("a routed body").arrival;
            spool.append(&source(of), &arrival).expect("a delivery");
        }
    }

    pub fn service(&self, listed: &[&str], session: Option<&str>) -> Service {
        let (opened, fixed) = (self.opened(), Fixed::default());
        let (clock, entropy) = self.ids.clone();
        let ports = service_ports(&opened, &fixed, clock.clone(), entropy);
        let runner = Arc::new(InMemoryRunner::default());
        let script = session.map(|document| Script {
            bodies: Vec::new(),
            document: document.to_owned(),
        });
        let (sessions, own): (_, Ports) = (Sessions::new(), ports.clone());
        runner.on_submit(Box::new(move |task: TaskId| match &script {
            Some(script) => {
                let script = Some(script.clone());
                Box::new(Looped::new(&sessions, &own, private(), task, script))
            }
            None => Box::new(Exits),
        }));
        let policy = ProviderPolicy::new(
            ModelVersion::new("model-1").expect("a model"),
            InstructionVersion::new("triage-1").expect("a version"),
            64,
        );
        let listed = listed.iter().map(|name| source(name)).collect();
        let stepper = Stepper::for_projects(ports, runner, Some(policy), listed);
        let stepper = stepper.expect("a stepper");
        let line = args::parse(LINE.map(Into::into)).expect("the service's line");
        let region = line.region().clone();
        let health = HealthFile::new(&self.case.layout(), region, clock, Arc::new(|_| {}));
        let refused = Box::new(GateCounts::default);
        let board = Board::new(&stepper, &health, opened.spool.clone(), refused);
        Service {
            board,
            stepper,
            health,
            _opened: opened,
        }
    }

    pub fn run(&self, listed: &[&str], session: Option<&str>) -> String {
        let mut service = self.service(listed, session);
        let last = |stepped: Stepped| match stepped {
            Stepped::Passed(pass) if session.is_none() => matches!(pass.did, PassKind::Ended(_)),
            Stepped::Passed(pass) => pass.did == PassKind::Idle,
            Stepped::Paused(_) | Stepped::Unread => false,
        };
        let rests = (0..STEPS).any(|_| last(service.stepper.step()));
        assert!(rests, "no last step in {STEPS}");
        service.posted()
    }

    pub fn rows(&self, kind: RecordKind) -> Vec<Record> {
        let rows = self.stores().records.scan(kind).expect("a scan");
        rows.into_iter().map(Versioned::into_record).collect()
    }

    pub fn put(&self, record: Record) {
        let records = self.stores().records;
        let row = records.get(&record.key()).expect("a read");
        let expect = row.map_or(Expect::Absent, |row| Expect::Version(row.version()));
        let planted = Transaction::new().put(record, expect);
        records.commit(planted).expect("the planted row");
    }

    pub fn scope(&self, of: &str) -> Scope {
        let cursor = self.stores().records.get(&Key::SourceCursor(source(of)));
        let cursor = cursor.expect("a read").expect("a cursor").into_record();
        let Record::SourceCursor(cursor) = cursor else {
            panic!("a cursor's row: {cursor:?}");
        };
        let scope = self.stores().records.get(&Key::Scope(cursor.scope));
        match scope.expect("a read").expect("a scope").into_record() {
            Record::Scope(scope) => scope,
            other => panic!("a scope's row: {other:?}"),
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let sink = self.case.layout().data().join(SINK);
        let text = fs::read_to_string(sink).expect("the sink's lines");
        let read = |line: &str| {
            let line: Value = serde_json::from_str(line).expect("a line of the sink");
            let digits = line["payload"].as_str().expect("the payload's digits");
            let bytes = (0..digits.len()).step_by(2);
            let bytes = bytes.map(|at| u8::from_str_radix(&digits[at..at + 2], 16));
            let bytes: Result<Vec<_>, _> = bytes.collect();
            String::from_utf8(bytes.expect("bytes")).expect("a judgment")
        };
        text.lines().map(read).collect()
    }

    pub fn finish(self) {
        self.case.finish();
    }
}

pub struct Service {
    pub board: Board,
    stepper: Stepper,
    health: HealthFile,
    _opened: Opened,
}

impl Service {
    pub fn shown(&self) -> String {
        String::from_utf8(self.board.shown.bytes().to_vec()).expect("a text")
    }

    pub fn posted(&self) -> String {
        self.board.post(&self.stepper, &self.health);
        self.shown()
    }
}

pub fn made(name: &str, gained: &[&str], posts: &[(&str, String)]) -> (Root, String) {
    let root = Root::new(name);
    if !gained.is_empty() {
        root.gain(gained);
    }
    let mut document = root.service(gained, None).shown();
    for post in posts {
        root.append(std::slice::from_ref(post));
        document = root.run(gained, Some(NEW));
    }
    (root, document)
}
