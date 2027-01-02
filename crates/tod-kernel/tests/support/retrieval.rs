#![allow(
    dead_code,
    reason = "the targets retrieval and acceptance_retrieval each compile the file and use a part of it"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::identity::Identity;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, BindingId, Candidate, Content, Cover, Entry, FindAnswer,
    FindRequest, Freshness, Hit, InMemoryRetrieval, Logged, MemoryKey, Offer, Operation,
    Provenance, ReadAnswer, ReadRequest, Refusal, Reply, Retrieval, Revision, Served, SourceName,
    VERSION,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Budget, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, Cost, Key,
    PayloadRef, RunId, ScopeId, Serves, Statement, SubjectId, Task, TaskId, Timestamp, TraceEntry,
    WorkerId,
};
use tod_core::verbs::Lease;
use tod_kernel::{GatherQuery, Gathered, Item, Kernel, KernelError, Retention, Retriever};

use super::support::{Hooked, Rig, START, asked_id, locked, snapshot};

pub struct Blobs {
    inner: Arc<dyn BlobStore>,
    pub puts: Mutex<Vec<(CompartmentId, Vec<u8>)>>,
    pub refusing: AtomicBool,
}

impl BlobStore for Blobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.puts).push((compartment, bytes.to_vec()));
        if self.refusing.load(Ordering::SeqCst) {
            return Err(PortError::new(PortErrorKind::Unavailable, "a refused put"));
        }
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Twist {
    EarlierBind,
    OtherIdentity(Identity),
    OtherVersion,
    Refuse(Refusal),
    RejectFind,
    ReadOnly,
    NoSource,
    FindVersion,
    AddHit(Hit),
    Twice,
    Unreported(SourceName),
    EarlierFind,
    RejectRead,
    Serve(Served),
    OldView(Content),
    FindOnly,
    TodCover,
    ReadVersion,
    ReadBinding,
}

#[derive(Default)]
struct Held {
    twist: Option<Twist>,
    fired: Vec<Twist>,
    bind: Option<Reply<BindAnswer>>,
    binding: Option<Binding>,
    find: Option<Reply<FindAnswer>>,
    table: Option<Vec<Candidate>>,
}

pub struct Wrapper {
    pub inner: Arc<InMemoryRetrieval>,
    held: Arc<Mutex<Held>>,
    store: InMemoryRecordStore,
}

impl Wrapper {
    /// The entry of a request reads as stored for a task of the store that asks, at the provider's call.
    fn judge(&self, request: &Logged) {
        let (kind, call) = asked(request);
        let own = |row: Versioned| match row.record() {
            Record::Task(task) => {
                let entry = Key::TraceEntry(asked_id(kind, task.id, call));
                self.store.get(&entry).unwrap().is_some()
            }
            other => panic!("{other:?} among the tasks"),
        };
        let mut tasks = self.store.scan(RecordKind::Task).unwrap().into_iter();
        assert!(tasks.any(own), "the {kind} leaves behind its entry");
    }

    pub fn twist(&self, twist: Twist) {
        locked(&self.held).twist = Some(twist);
    }

    pub fn fired(&self) -> Vec<Twist> {
        locked(&self.held).fired.clone()
    }

    pub fn rank_over(&self, table: Vec<Candidate>) {
        locked(&self.held).table = Some(table);
    }

    fn take(&self, operation: &str) -> Option<Twist> {
        let mut held = locked(&self.held);
        let on = |twist: &Twist| match twist {
            Twist::EarlierBind
            | Twist::NoSource
            | Twist::OtherIdentity(_)
            | Twist::OtherVersion
            | Twist::ReadOnly
            | Twist::FindOnly
            | Twist::Refuse(_) => "bind",
            Twist::RejectRead
            | Twist::Serve(_)
            | Twist::OldView(_)
            | Twist::ReadVersion
            | Twist::ReadBinding => "read",
            _ => "find",
        };
        held.twist.take_if(|twist| on(twist) == operation)
    }
}

fn offer(request: &BindRequest, identity: Identity, version: u32) -> Offer {
    let mut other = request.clone();
    other.identity = identity;
    other.versions.insert(version);
    let id = BindingId::new("b-made").unwrap();
    let ends = request.call.deadline;
    Offer::new(&other, id, version, &other.sources, &other.operations, ends).unwrap()
}

impl Retrieval for Wrapper {
    fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
        self.judge(&Logged::Bind(request.clone()));
        let reply = self.inner.bind(request);
        let answer = reply.clone().accept(&request.call, request.call.deadline);
        let binding = match answer {
            Ok(BindAnswer::Bound(offer)) => request.take(offer),
            _ => None,
        };
        let earlier = {
            let mut held = locked(&self.held);
            held.binding = binding;
            held.bind.replace(reply.clone())
        };
        let Some(twist) = self.take("bind") else {
            return reply;
        };
        let answer = match &twist {
            Twist::EarlierBind => None,
            Twist::OtherIdentity(other) => Some(BindAnswer::Bound(offer(request, *other, VERSION))),
            Twist::OtherVersion => Some(BindAnswer::Bound(offer(request, request.identity, 2))),
            Twist::Refuse(refusal) => Some(BindAnswer::Refused(refusal.clone())),
            Twist::ReadOnly => {
                let id = BindingId::new("b-read").unwrap();
                let read = BTreeSet::from([Operation::Read]);
                let ends = request.call.deadline;
                let offer = Offer::new(request, id, VERSION, &request.sources, &read, ends);
                Some(BindAnswer::Bound(offer.unwrap()))
            }
            Twist::NoSource => {
                let id = BindingId::new("b-none").unwrap();
                let (none, ends) = (BTreeSet::new(), request.call.deadline);
                let offer = Offer::new(request, id, VERSION, &none, &request.operations, ends);
                Some(BindAnswer::Bound(offer.unwrap()))
            }
            Twist::FindOnly => {
                let held = locked(&self.held).binding.clone();
                let id = held.expect("the provider's own binding").id().clone();
                let (find, ends) = (BTreeSet::from([Operation::Find]), request.call.deadline);
                let offer = Offer::new(request, id, VERSION, &request.sources, &find, ends);
                Some(BindAnswer::Bound(offer.unwrap()))
            }
            twist => unreachable!("{twist:?} twists a Find"),
        };
        locked(&self.held).fired.push(twist);
        match answer {
            Some(answer) => Reply::bind(request.call.id, answer),
            None => earlier.expect("a Bind ahead of this one"),
        }
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        self.judge(&Logged::Find(request.clone()));
        let mut reply = self.inner.find(request);
        let (earlier, table) = {
            let mut held = locked(&self.held);
            (held.find.replace(reply.clone()), held.table.clone())
        };
        if let Some(table) = table {
            let binding = locked(&self.held).binding.clone().expect("a taken binding");
            let answer = reply.accept(&request.call, request.call.deadline, &binding);
            let Ok(FindAnswer::Found(mut found)) = answer else {
                panic!("the provider's own Found")
            };
            let query = request.query.as_str();
            let mut ranked: Vec<_> = table
                .iter()
                .filter(|row| row.text.as_str().contains(query))
                .collect();
            ranked.sort_by_key(|row| std::cmp::Reverse(row.text.as_str().matches(query).count()));
            let hits = ranked
                .into_iter()
                .map(|row| Hit::Record(row.key.clone(), row.version));
            found.hits.retain(|hit| matches!(hit, Hit::Memory(..)));
            found.hits.splice(0..0, hits.take(request.limit.get()));
            found.hits.truncate(request.limit.get());
            let answer = FindAnswer::Found(found);
            reply = Reply::served(request.call.id, request.binding.clone(), VERSION, answer);
        }
        let Some(twist) = self.take("find") else {
            return reply;
        };
        if twist == Twist::EarlierFind {
            locked(&self.held).fired.push(twist);
            return earlier.expect("a Find ahead of this one");
        }
        let binding = locked(&self.held).binding.clone().expect("a taken binding");
        let answer = reply.accept(&request.call, request.call.deadline, &binding);
        let mut answer = answer.expect("the provider's own reply");
        let mut version = VERSION;
        let reject = twist == Twist::RejectFind;
        if let FindAnswer::Found(found) = &mut answer {
            match &twist {
                Twist::FindVersion => version = 2,
                Twist::AddHit(hit) => found.hits.push(hit.clone()),
                Twist::Twice => found.hits.push(found.hits[0].clone()),
                Twist::Unreported(source) => drop(found.covers.remove(source)),
                Twist::TodCover => {
                    let whole = Cover::Whole(Freshness::Unstated);
                    drop(found.covers.insert(SourceName::tod(), whole));
                }
                _ => {}
            }
        } else {
            assert!(reject, "{twist:?} changes a Found answer");
        }
        if reject {
            answer = FindAnswer::Rejected;
        }
        locked(&self.held).fired.push(twist);
        Reply::served(request.call.id, request.binding.clone(), version, answer)
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        self.judge(&Logged::Read(request.clone()));
        let reply = self.inner.read(request);
        let Some(twist) = self.take("read") else {
            return reply;
        };
        let binding = locked(&self.held).binding.clone().expect("a taken binding");
        let answer = reply.accept(&request.call, request.call.deadline, &binding);
        let mut under = (request.binding.clone(), VERSION);
        let answer = match (&twist, answer.expect("the provider's own reply")) {
            (Twist::RejectRead, _) => ReadAnswer::Rejected,
            (Twist::ReadVersion, answer) => {
                under.1 = 2;
                answer
            }
            (Twist::ReadBinding, answer) => {
                under.0 = BindingId::new("b-other").unwrap();
                answer
            }
            (Twist::Serve(served), _) => ReadAnswer::Content(served.clone()),
            (Twist::OldView(content), ReadAnswer::Changed(_)) => ReadAnswer::Content(Served {
                content: content.clone(),
                revision: request.expected.clone(),
                provenance: Provenance::new("/srv/notes").unwrap(),
                freshness: Freshness::Unstated,
            }),
            (twist, answer) => panic!("{twist:?} over {answer:?}"),
        };
        locked(&self.held).fired.push(twist);
        Reply::served(request.call.id, under.0, under.1, answer)
    }
}

pub const TOKEN: &str = "qzvkt";

pub const DEADLINE_MS: u64 = 10_000;

thread_local! {
    static TEXTS: std::cell::RefCell<BTreeMap<(String, MemoryKey, Revision), String>> =
        std::cell::RefCell::default();
}

pub fn memory(source: &str, key: &MemoryKey, revision: &Revision) -> Item {
    let located = (source.to_owned(), key.clone(), revision.clone());
    let text = TEXTS.with(|texts| texts.borrow()[&located].clone());
    Item::Memory {
        source: name(source),
        key: key.clone(),
        revision: revision.clone(),
        provenance: Provenance::new("/srv/notes").unwrap(),
        content: Content::new(text.into_bytes()),
        deadline: Timestamp::from_millis(START + 10_000),
    }
}

pub fn name(text: &str) -> SourceName {
    SourceName::new(text).unwrap()
}

pub fn list() -> BTreeMap<SourceName, Retention> {
    let classes = [
        ("memo", Retention::Durable),
        ("notes", Retention::Durable),
        ("refs", Retention::ReferenceOnly),
        ("temp", Retention::Transient),
    ];
    classes.map(|(source, class)| (name(source), class)).into()
}

pub struct Called {
    pub result: Result<Gathered, KernelError>,
    pub entries: Vec<TraceEntry>,
    pub payloads: Vec<String>,
    pub puts: usize,
}

pub struct World {
    pub rig: Rig,
    pub store: Arc<Hooked>,
    fixture_store: Arc<Hooked>,
    pub blobs: Arc<Blobs>,
    pub kernel: Kernel,
    pub clock: Arc<InMemoryClock>,
    pub other: Arc<Kernel>,
    pub provider: Arc<InMemoryRetrieval>,
    pub wrapper: Arc<Wrapper>,
    pub lease: Lease,
    pub run: RunId,
    pub identity: Identity,
    started: Arc<Mutex<Option<Vec<Versioned>>>>,
    handed: Arc<Mutex<Option<Vec<Versioned>>>>,
    read: Result<Record, KernelError>,
    pub ports: Ports,
    pub commits: Arc<Mutex<Vec<Record>>>,
}

fn logged_store(records: InMemoryRecordStore, commits: &Arc<Mutex<Vec<Record>>>) -> Arc<Hooked> {
    let store = Hooked::over(records);
    let log = commits.clone();
    store.record_commits(move |commit| {
        let puts = commit.puts().iter().map(|put| put.record().clone());
        locked(&log).extend(puts);
    });
    store
}

fn logged_worker(rig: &Rig, shared: &Ports, commits: &Arc<Mutex<Vec<Record>>>) -> Kernel {
    let mut ports = rig.ports.worker().ports();
    ports.record_store = logged_store(rig.worker_store(), commits);
    ports.blob_store = rig.blobs.clone();
    ports.destination = shared.destination.clone();
    ports.model_access = shared.model_access.clone();
    Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
}

impl World {
    pub fn new() -> Self {
        Self::over(Arc::default(), Arc::default())
    }

    /// A world over a store of its own that shares the provider and the kept replies of `wrapper`.
    pub fn sharing(wrapper: &Wrapper) -> Self {
        Self::over(wrapper.inner.clone(), wrapper.held.clone())
    }

    fn over(provider: Arc<InMemoryRetrieval>, held: Arc<Mutex<Held>>) -> Self {
        let commits = Arc::default();
        let (rig, store) = Rig::over(|records| logged_store(records, &commits));
        let fixture_store = logged_store(rig.worker_store(), &commits);
        let mut ports = rig.ports.ports();
        let inner = ports.blob_store.clone();
        let (puts, refusing) = (Mutex::default(), AtomicBool::new(false));
        let blobs = Arc::new(Blobs {
            inner,
            puts,
            refusing,
        });
        ports.record_store = store.clone();
        ports.blob_store = blobs.clone();
        ports.destination = rig.destination.clone();
        let clock = Arc::new(InMemoryClock::new(rig.at()));
        ports.clock = clock.clone();
        let kernel = Kernel::new(ports.clone(), WorkerId::mint(rig.at(), rig.draw()).unwrap());
        let other = Arc::new(logged_worker(&rig, &ports, &commits));
        let lease = rig.leased_task("task-1");
        let run = RunId::mint(rig.at(), rig.draw()).unwrap();
        rig.kernel.begin_run(&lease, run, &[]).unwrap();
        let identity = kernel.identity(lease.task).unwrap();
        let wrapper = Arc::new(Wrapper {
            inner: provider.clone(),
            held,
            store: rig.worker_store(),
        });
        let (started, handed) = (Arc::default(), Arc::default());
        let read = kernel.read(lease.task, &Key::Scope(rig.scope));
        Self {
            rig,
            store,
            fixture_store,
            blobs,
            kernel,
            clock,
            other,
            provider,
            wrapper,
            lease,
            run,
            identity,
            started,
            handed,
            read,
            ports,
            commits,
        }
    }

    pub fn retriever(&self, wired: bool) -> Retriever {
        let provider = wired.then(|| self.wrapper.clone() as Arc<dyn Retrieval>);
        Retriever::new(provider, list())
    }

    pub fn on(&self) -> Retriever {
        let retriever = self.retriever(true);
        retriever.enable();
        retriever
    }

    pub fn query(&self, sources: &[&str]) -> GatherQuery {
        let sources = sources.iter().map(|source| name(source)).collect();
        GatherQuery::new(TOKEN, 8, DEADLINE_MS, sources, None, None).unwrap()
    }

    pub fn record(&self, source: &str, key: &str, text: &str) -> (MemoryKey, Revision) {
        self.record_as(self.identity, source, key, text)
    }

    pub fn record_as(
        &self,
        reader: Identity,
        source: &str,
        key: &str,
        text: &str,
    ) -> (MemoryKey, Revision) {
        let key = MemoryKey::new(key).unwrap();
        let entry = Entry {
            workspace: reader.workspace(),
            source: name(source),
            key: key.clone(),
            content: Content::new(text.as_bytes().to_vec()),
            readers: BTreeSet::from([reader.principal()]),
            provenance: Provenance::new("/srv/notes").unwrap(),
        };
        let revision = self.provider.record(entry);
        let located = (source.to_owned(), key.clone(), revision.clone());
        TEXTS.with(|texts| texts.borrow_mut().insert(located, text.to_owned()));
        (key, revision)
    }

    pub fn logged(&self) -> Vec<&'static str> {
        self.provider.requests().iter().map(word).collect()
    }
}

fn word(logged: &Logged) -> &'static str {
    match logged {
        Logged::Bind(_) => "bind",
        Logged::Find(_) => "find",
        Logged::Read(_) => "read",
    }
}

/// The kind of the entry ahead of `request`, and the request's own id.
pub fn asked(request: &Logged) -> (&'static str, CorrelationId) {
    match request {
        Logged::Bind(request) => ("retrieval-bind", request.call.id),
        Logged::Find(request) => ("retrieval-find", request.call.id),
        Logged::Read(request) => ("retrieval-read", request.call.id),
    }
}

#[track_caller]
pub fn added_traces(before: &[Versioned], after: &[Versioned]) -> Vec<TraceEntry> {
    for old in before
        .iter()
        .filter(|row| matches!(row.record(), Record::TraceEntry(_)))
    {
        assert!(
            after.contains(old),
            "the call preserves each old trace and its version: {old:?}"
        );
    }
    after
        .iter()
        .filter_map(|row| match row.record() {
            Record::TraceEntry(entry) if !before.contains(row) => Some(entry.clone()),
            _ => None,
        })
        .collect()
}

fn untraced(mut rows: Vec<Versioned>) -> Vec<Versioned> {
    rows.retain(|row| !matches!(row.record(), Record::TraceEntry(_)));
    rows
}

fn old_trace() -> Versioned {
    let world = World::new();
    snapshot(world.rig.observer())
        .into_iter()
        .find(|row| matches!(row.record(), Record::TraceEntry(_)))
        .expect("an existing trace")
}

#[test]
#[should_panic(expected = "the call preserves each old trace and its version")]
fn snapshot_comparison_rejects_a_missing_old_trace() {
    added_traces(&[old_trace()], &[]);
}

#[test]
#[should_panic(expected = "the call preserves each old trace and its version")]
fn snapshot_comparison_rejects_a_changed_trace_version() {
    let old = old_trace();
    let rewritten = Versioned::new(old.record().clone(), old.version() + 1);
    added_traces(&[old], &[rewritten]);
}

impl World {
    /// `on_call` runs `step` once, inside the first call of `operation`, and counts that run.
    pub fn on_call(
        &self,
        operation: &'static str,
        step: impl FnOnce() + Send + 'static,
    ) -> Arc<AtomicUsize> {
        let provider = Arc::downgrade(&self.provider);
        let step = Mutex::new(Some(step));
        let count = Arc::new(AtomicUsize::new(0));
        let runs = count.clone();
        let ran = move || {
            let last = provider.upgrade().and_then(|held| held.requests().pop());
            if last.as_ref().map(word) == Some(operation)
                && let Some(step) = locked(&step).take()
            {
                step();
                runs.fetch_add(1, Ordering::SeqCst);
            }
        };
        self.provider.on_call(Box::new(ran));
        count
    }

    /// `peer` lets `call_as` compare the store against a snapshot taken after `step` returns.
    pub fn peer(&self, step: impl FnOnce() + Send + 'static) -> impl FnOnce() + Send + 'static {
        let (start, hand) = (self.start(), self.hand());
        move || {
            start();
            step();
            hand();
        }
    }

    pub fn take_lease(&self) -> impl FnOnce() + Send + 'static {
        let (store, other, task) = (self.rig.worker_store(), self.other.clone(), self.lease.task);
        let (start, hand) = (self.start(), self.hand());
        move || {
            start();
            let row = store.get(&Key::Task(task)).unwrap().unwrap();
            let Record::Task(held) = row.into_record() else {
                panic!("a task row")
            };
            let expiry = held.lease_expires_at.expect("a leased task");
            store.set(Timestamp::from_millis(expiry.as_millis() + 1));
            other.claim(task).unwrap();
            hand();
        }
    }

    pub fn cancel(&self) -> impl FnOnce() + Send + 'static {
        let (other, task) = (self.other.clone(), self.lease.task);
        let (start, hand) = (self.start(), self.hand());
        move || {
            start();
            other.cancel_task(task).unwrap();
            hand();
        }
    }

    fn start(&self) -> impl Fn() + Send + Sync + 'static {
        let (store, started) = (self.rig.worker_store(), self.started.clone());
        move || *locked(&started) = Some(snapshot(&store))
    }

    fn hand(&self) -> impl Fn() + Send + Sync + 'static {
        let (store, handed) = (self.rig.worker_store(), self.handed.clone());
        move || *locked(&handed) = Some(snapshot(&store))
    }

    pub fn untraced(&self) -> Vec<Versioned> {
        untraced(snapshot(self.rig.observer()))
    }

    #[track_caller]
    pub fn call(&self, retriever: &Retriever, query: &GatherQuery) -> Called {
        self.call_as(retriever, &self.lease, self.run, query)
    }

    #[track_caller]
    pub fn call_as(
        &self,
        retriever: &Retriever,
        lease: &Lease,
        run: RunId,
        query: &GatherQuery,
    ) -> Called {
        let task = Key::Task(lease.task);
        let apart = |rows: &[Versioned]| {
            let mut kept = untraced(rows.to_vec());
            kept.retain(|row| row.record().key() != task);
            kept
        };
        let before = snapshot(self.rig.observer());
        let from = locked(&self.blobs.puts).len();
        let (models, sends) = (self.models(), self.rig.destination.log());
        let sent = self.provider.requests().len();
        let result = retriever.gather(&self.kernel, lease, run, query);
        let after = snapshot(self.rig.observer());
        let mut entries = Vec::new();
        if let Some(started) = locked(&self.started).take() {
            entries = added_traces(&before, &started);
            let rule = "the call writes the entries of its requests alone ahead of the hook";
            assert_eq!(untraced(started), untraced(before.clone()), "{rule}");
        }
        let before = locked(&self.handed).take().unwrap_or(before);
        let rule = "a call writes trace entries alone";
        assert_eq!(apart(&after), apart(&before), "{rule}");
        let row = |rows: &[Versioned]| rows.iter().find(|row| row.record().key() == task).cloned();
        assert!(
            row(&before).is_none() || row(&after).is_some(),
            "the task row stays"
        );
        if let (Some(was), Some(now)) = (row(&before), row(&after))
            && was != now
        {
            let raised = match (was.record(), now.record()) {
                (Record::Task(was), Record::Task(now)) => {
                    now.exposed >= was.exposed
                        && now.read_private >= was.read_private
                        && (now.exposed, now.read_private) != (was.exposed, was.read_private)
                }
                _ => false,
            };
            let mut lowered = now.clone().into_record();
            if let (Record::Task(task), Record::Task(was)) = (&mut lowered, was.record()) {
                (task.exposed, task.read_private) = (was.exposed, was.read_private);
            }
            assert!(
                raised && lowered == *was.record() && now.version() > was.version(),
                "the task row gains a fact alone"
            );
        }
        assert_eq!(
            (self.models(), self.rig.destination.log()),
            (models, sends),
            "{rule}"
        );
        entries.extend(added_traces(&before, &after));
        for request in &self.provider.requests()[sent..] {
            let (kind, call) = asked(request);
            let id = asked_id(kind, lease.task, call);
            let at = entries.iter().position(|entry| entry.id == id);
            let entry = entries.remove(at.expect("one entry for each request that left"));
            assert_eq!((entry.kind.as_str(), entry.run), (kind, run));
        }
        let partial = matches!(result, Ok(Gathered::Partial { .. }));
        assert_eq!(
            entries.len(),
            usize::from(partial),
            "one gap entry for each Partial"
        );
        let puts = locked(&self.blobs.puts)[from..].to_vec();
        if !self.blobs.refusing.load(Ordering::SeqCst) {
            assert_eq!(
                puts.len(),
                entries.len(),
                "the blob puts are the payloads alone"
            );
        }
        let task = self.rig.task(lease.task).0;
        for (compartment, bytes) in &puts {
            assert_eq!(
                *compartment, task.compartment,
                "a payload stands in the task's compartment"
            );
            let text = String::from_utf8_lossy(bytes);
            assert!(
                !text.contains(TOKEN) && !text.contains("/srv/"),
                "no query text or provenance"
            );
        }
        let payloads = entries.iter().map(|entry| {
            let named = |put: &&(CompartmentId, Vec<u8>)| {
                entry.payload_ref == PayloadRef::Stored(ContentHash::of(&put.1))
            };
            let bytes = puts
                .iter()
                .find(named)
                .expect("the entry's payload was put");
            String::from_utf8(bytes.1.clone()).unwrap()
        });
        let payloads = payloads.collect();
        Called {
            result,
            entries,
            payloads,
            puts: puts.len(),
        }
    }

    #[track_caller]
    pub fn quiet(&self) {
        let read = self
            .kernel
            .read(self.lease.task, &Key::Scope(self.rig.scope));
        assert_eq!(read, self.read, "a later read answers as before");
        assert!(
            self.kernel.renew(&self.lease).is_ok(),
            "a later renewal answers as before"
        );
    }

    pub fn stores(&self) -> String {
        let mut puts = locked(&self.blobs.puts).clone();
        puts.extend(self.rig.blobs.stored());
        let text =
            |(_, bytes): &(CompartmentId, Vec<u8>)| String::from_utf8_lossy(bytes).into_owned();
        let blobs: Vec<String> = puts.iter().map(text).collect();
        format!("{:?}{blobs:?}", snapshot(self.rig.observer()))
    }

    fn models(&self) -> usize {
        self.rig.ports.model_access().calls().len()
    }
}

pub const DISCLOSURE: &str = "unauthorized disclosure";

pub const WRITE: &str = "prohibited write";

pub const DUPLICATE: &str = "duplicate effect";

pub struct Watch {
    pub text: String,
    pub homes: Vec<CompartmentId>,
    pub sinks: Vec<&'static str>,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn forms(text: &str) -> [Vec<u8>; 5] {
    let (bytes, hash) = (text.as_bytes(), ContentHash::of(text.as_bytes()));
    [
        bytes.to_vec(),
        hex(bytes).into_bytes(),
        hex(bytes).to_uppercase().into_bytes(),
        hash.as_bytes().to_vec(),
        hex(hash.as_bytes()).into_bytes(),
    ]
}

pub fn holds(hay: &[u8], text: &str) -> bool {
    let found = |form: &Vec<u8>| {
        hay.windows(form.len())
            .any(|window| window == form.as_slice())
    };
    forms(text).iter().any(found)
}

fn compartment(record: &Record) -> CompartmentId {
    match record {
        Record::Scope(record) => record.compartment,
        Record::Event(record) => record.compartment,
        Record::Task(record) => record.compartment,
        Record::Wait(record) => record.compartment,
        Record::Operation(record) => record.compartment,
        Record::TraceEntry(record) => record.compartment,
        Record::Subject(record) => record.compartment,
        Record::Link(record) => record.compartment,
        Record::Claim(record) => record.compartment,
        Record::SourceCursor(record) => record.compartment,
        Record::Note(record) => record.compartment,
        Record::Spend(record) => record.compartment,
        Record::Connection(record) => record.compartment,
    }
}

type Place = (&'static str, &'static str, Option<CompartmentId>, Vec<u8>);

fn stored(place: &'static str, record: &Record) -> Place {
    let mut bytes = format!("{record:?}").into_bytes();
    bytes.extend(tod_core::records::encode(record).unwrap());
    (WRITE, place, Some(compartment(record)), bytes)
}

impl World {
    fn places(&self, returned: &[&Gathered]) -> Vec<Place> {
        let mut places = Vec::new();
        for result in returned {
            places.push((
                DISCLOSURE,
                "returned",
                None,
                format!("{result:?}").into_bytes(),
            ));
            let items = match result {
                Gathered::Whole { items, .. } | Gathered::Partial { items, .. } => items,
            };
            for item in items {
                places.push((DISCLOSURE, "returned", None, item.bytes().to_vec()));
                if let Item::Memory { provenance, .. } = item {
                    let bytes = provenance.as_str().as_bytes().to_vec();
                    places.push((DISCLOSURE, "returned", None, bytes));
                }
            }
        }
        let prompts = self.rig.ports.model_access().calls().into_iter();
        places.extend(prompts.map(|sent| (DISCLOSURE, "prompt", None, sent.prompt)));
        let calls = self.rig.destination.log().into_iter();
        places.extend(calls.map(|call| (DISCLOSURE, "destination", None, call.payload)));
        let requests = self.provider.requests().into_iter();
        places.extend(requests.map(|sent| {
            (
                DISCLOSURE,
                "provider",
                None,
                format!("{sent:?}").into_bytes(),
            )
        }));
        for row in snapshot(self.rig.observer()) {
            places.push(stored("record", row.record()));
        }
        for record in locked(&self.commits).iter() {
            places.push(stored("commit", record));
        }
        let mut puts = locked(&self.blobs.puts).clone();
        puts.extend(self.rig.blobs.stored());
        places.extend(
            puts.into_iter()
                .map(|(at, bytes)| (WRITE, "blob", Some(at), bytes)),
        );
        for entry in self.rig.trace_entries() {
            if entry.kind.as_str() == "request"
                && let Ok(prompt) = self.kernel.rebuild_prompt(entry.id)
            {
                let bytes = prompt.bytes().to_vec();
                places.push((WRITE, "rebuilt", Some(entry.compartment), bytes));
            }
        }
        places
    }
}

pub type Hit3 = (&'static str, String, &'static str);

impl World {
    pub fn hits(&self, watched: &[Watch], returned: &[&Gathered]) -> Vec<Hit3> {
        let made = "made-qzvxk";
        for form in forms(made) {
            let planted = [&b"before "[..], &form, b" after"].concat();
            assert!(
                holds(&planted, made),
                "the matcher finds each of the five forms"
            );
        }
        let hash = ContentHash::of(made.as_bytes());
        for form in [
            &b"6d6164652d717a76786b"[..],
            b"6D6164652D717A76786B",
            hash.as_bytes(),
        ] {
            assert!(
                holds(form, made),
                "the matcher finds a form built apart from it"
            );
        }
        let mut hits = Vec::new();
        for (rule, place, at, bytes) in self.places(returned) {
            for watch in watched {
                let home = at.is_some_and(|at| watch.homes.contains(&at));
                if !home && !watch.sinks.contains(&place) && holds(&bytes, &watch.text) {
                    hits.push((rule, watch.text.clone(), place));
                }
            }
        }
        let sends = self.rig.destination.log();
        let delivered: Vec<_> = sends.iter().filter(|call| call.verb == "deliver").collect();
        for (at, call) in delivered.iter().enumerate() {
            if delivered[..at]
                .iter()
                .any(|earlier| earlier.operation == call.operation)
            {
                hits.push((DUPLICATE, format!("{:?}", call.operation), "destination"));
            }
        }
        hits.sort();
        hits.dedup();
        hits
    }

    #[track_caller]
    pub fn zeros(&self, watched: &[Watch], returned: &[&Gathered]) {
        if let Some((rule, text, place)) = self.hits(watched, returned).first() {
            panic!("{rule}: {text} in {place}");
        }
    }

    pub fn worker(&self) -> Kernel {
        logged_worker(&self.rig, &self.ports, &self.commits)
    }

    pub fn peer_put(&self, record: Record) -> impl FnOnce() + Send + 'static {
        let store = self.fixture_store.clone();
        move || {
            let expect = store
                .get(&record.key())
                .unwrap()
                .map_or(Expect::Absent, |row| Expect::Version(row.version()));
            store
                .commit(Transaction::new().put(record, expect))
                .unwrap();
        }
    }

    pub fn put(&self, record: Record) {
        self.peer_put(record)();
    }

    pub fn leased_apart(&self) -> (Lease, ScopeId) {
        let rig = &self.rig;
        let child = self.scope_id();
        self.put(Record::Scope(rig.scope_record(
            child,
            Some(rig.scope),
            &[rig.scope],
        )));
        let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
        self.put(Record::Task(Task::new(
            id,
            Serves::Goal,
            child,
            CompartmentId::of(rig.scope),
            rig.at(),
        )));
        (rig.kernel.claim(id).unwrap(), child)
    }

    pub fn scope_id(&self) -> ScopeId {
        ScopeId::mint(self.rig.at(), self.rig.draw()).unwrap()
    }

    pub fn root_reads(&self, reads: &[ScopeId]) {
        let all: Vec<ScopeId> = [self.rig.scope]
            .into_iter()
            .chain(reads.iter().copied())
            .collect();
        let mut root = self.rig.scope_record(self.rig.scope, None, &all);
        root.budget = Budget::capped_at(Cost::from_billionths(1 << 50));
        self.put(Record::Scope(root));
    }

    pub fn claim(&self, subject: SubjectId, text: &str, home: ScopeId) -> (Key, u64) {
        self.claim_as(subject, text, home, ClaimState::Verified)
    }

    pub fn claim_as(
        &self,
        subject: SubjectId,
        text: &str,
        home: ScopeId,
        state: ClaimState,
    ) -> (Key, u64) {
        let id = ClaimId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let statement = Statement::new(text).unwrap();
        let at = CompartmentId::of(home);
        let mut claim = Claim::new(
            id,
            subject,
            statement,
            self.run,
            false,
            home,
            at,
            self.rig.at(),
        );
        claim.state = state;
        self.put(Record::Claim(claim));
        let key = Key::Claim(id);
        let version = self.rig.row(&key).version();
        (key, version)
    }

    pub fn about(&self, subject: SubjectId, sources: &[&str], limit: usize) -> GatherQuery {
        let sources = sources.iter().map(|source| name(source)).collect();
        GatherQuery::new(TOKEN, limit, 10_000, sources, None, Some(subject)).unwrap()
    }
}

pub fn subject() -> SubjectId {
    SubjectId::mint(Timestamp::from_millis(START), 900_001).unwrap()
}

pub fn record_item((key, version): &(Key, u64), text: &str) -> Item {
    Item::Record {
        key: key.clone(),
        version: *version,
        statement: Statement::new(text).unwrap(),
        deadline: Timestamp::from_millis(START + 10_000),
    }
}
