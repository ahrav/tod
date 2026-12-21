use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::identity::Identity;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, BindingId, Content, Entry, FindAnswer, FindRequest, Hit,
    InMemoryRetrieval, Logged, MemoryKey, Offer, Provenance, ReadAnswer, ReadRequest, Refusal,
    Reply, Retrieval, Revision, SourceName, VERSION,
};
use tod_core::records::{CompartmentId, ContentHash, Key, PayloadRef, RunId, TraceEntry, WorkerId};
use tod_core::verbs::{LEASE_TERM_MS, Lease};
use tod_kernel::{GatherQuery, Gathered, Kernel, KernelError, Retention, Retriever};

use super::support::{Hooked, Rig, locked, snapshot};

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
    FindVersion,
    AddHit(Hit),
    Twice,
    Unreported(SourceName),
}

#[derive(Default)]
struct Held {
    twist: Option<Twist>,
    fired: Vec<Twist>,
    bind: Option<Reply<BindAnswer>>,
    binding: Option<Binding>,
}

pub struct Wrapper {
    pub inner: Arc<InMemoryRetrieval>,
    held: Mutex<Held>,
}

impl Wrapper {
    pub fn twist(&self, twist: Twist) {
        locked(&self.held).twist = Some(twist);
    }

    pub fn fired(&self) -> Vec<Twist> {
        locked(&self.held).fired.clone()
    }

    fn take(&self, bind: bool) -> Option<Twist> {
        let mut held = locked(&self.held);
        let on_bind = |twist: &Twist| {
            use Twist::{EarlierBind, OtherIdentity, OtherVersion, Refuse};
            matches!(
                twist,
                EarlierBind | OtherIdentity(_) | OtherVersion | Refuse(_)
            )
        };
        let twist = held.twist.take_if(|twist| on_bind(twist) == bind)?;
        held.fired.push(twist.clone());
        Some(twist)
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
        let answer = match self.take(true) {
            None => return reply,
            Some(Twist::EarlierBind) => return earlier.expect("a Bind ahead of this one"),
            Some(Twist::OtherIdentity(other)) => BindAnswer::Bound(offer(request, other, VERSION)),
            Some(Twist::OtherVersion) => BindAnswer::Bound(offer(request, request.identity, 2)),
            Some(Twist::Refuse(refusal)) => BindAnswer::Refused(refusal),
            Some(twist) => unreachable!("{twist:?} twists a Find"),
        };
        Reply::bind(request.call.id, answer)
    }

    fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
        let reply = self.inner.find(request);
        let Some(twist) = self.take(false) else {
            return reply;
        };
        let binding = locked(&self.held).binding.clone().expect("a taken binding");
        let answer = reply.accept(&request.call, request.call.deadline, &binding);
        let mut answer = answer.expect("the provider's own reply");
        let mut version = VERSION;
        let reject = twist == Twist::RejectFind;
        if let FindAnswer::Found(found) = &mut answer {
            match twist {
                Twist::FindVersion => version = 2,
                Twist::AddHit(hit) => found.hits.push(hit),
                Twist::Twice => found.hits.push(found.hits[0].clone()),
                Twist::Unreported(source) => {
                    found.covers.remove(&source);
                    found
                        .hits
                        .retain(|hit| !matches!(hit, Hit::Memory(held, ..) if *held == source));
                }
                _ => {}
            }
        }
        if reject {
            answer = FindAnswer::Rejected;
        }
        Reply::served(request.call.id, request.binding.clone(), version, answer)
    }

    fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
        self.inner.read(request)
    }
}

pub const TOKEN: &str = "qzvkt";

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
    pub blobs: Arc<Blobs>,
    pub kernel: Kernel,
    pub other: Arc<Kernel>,
    pub provider: Arc<InMemoryRetrieval>,
    pub wrapper: Arc<Wrapper>,
    pub lease: Lease,
    pub run: RunId,
    pub identity: Identity,
    handed: Arc<Mutex<Option<Vec<Versioned>>>>,
    read: Result<Record, KernelError>,
}

impl World {
    pub fn new() -> Self {
        let (rig, store) = Rig::over(Hooked::over);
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
        let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
        let other = Arc::new(rig.other_worker());
        let lease = rig.leased_task("task-1");
        let run = RunId::mint(rig.at(), rig.draw()).unwrap();
        rig.kernel.begin_run(&lease, run, &[]).unwrap();
        let identity = kernel.identity(lease.task).unwrap();
        let provider = Arc::new(InMemoryRetrieval::default());
        let held = Mutex::default();
        let wrapper = Arc::new(Wrapper {
            inner: provider.clone(),
            held,
        });
        let handed = Arc::default();
        let read = kernel.read(lease.task, &Key::Scope(rig.scope));
        Self {
            rig,
            store,
            blobs,
            kernel,
            other,
            provider,
            wrapper,
            lease,
            run,
            identity,
            handed,
            read,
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
        GatherQuery::new(TOKEN, 8, 10_000, sources, None).unwrap()
    }

    pub fn record(&self, source: &str, key: &str, text: &str) -> (MemoryKey, Revision) {
        let key = MemoryKey::new(key).unwrap();
        let entry = Entry {
            workspace: self.identity.workspace(),
            source: name(source),
            key: key.clone(),
            content: Content::new(text.as_bytes().to_vec()),
            readers: BTreeSet::from([self.identity.principal()]),
            provenance: Provenance::new("/srv/notes").unwrap(),
        };
        (key, self.provider.record(entry))
    }

    pub fn logged(&self) -> Vec<&'static str> {
        let word = |logged: &Logged| match logged {
            Logged::Bind(_) => "bind",
            Logged::Find(_) => "find",
            Logged::Read(_) => "read",
        };
        self.provider.requests().iter().map(word).collect()
    }
}

impl World {
    pub fn on_call(&self, operation: &'static str, step: impl FnOnce() + Send + 'static) {
        let provider = Arc::downgrade(&self.provider);
        let step = Mutex::new(Some(step));
        let ran = move || {
            let last = provider.upgrade().and_then(|held| held.requests().pop());
            let named = match last {
                Some(Logged::Bind(_)) => "bind",
                Some(Logged::Find(_)) => "find",
                _ => "read",
            };
            if named == operation
                && let Some(step) = locked(&step).take()
            {
                step();
            }
        };
        self.provider.on_call(Box::new(ran));
    }

    pub fn take_lease(&self) -> impl FnOnce() + Send + 'static {
        let (store, other, task) = (self.rig.worker_store(), self.other.clone(), self.lease.task);
        let hand = self.hand();
        move || {
            store.advance(LEASE_TERM_MS + 1);
            other.claim(task).unwrap();
            hand();
        }
    }

    pub fn cancel(&self) -> impl FnOnce() + Send + 'static {
        let (other, task, hand) = (self.other.clone(), self.lease.task, self.hand());
        move || {
            other.cancel_task(task).unwrap();
            hand();
        }
    }

    pub fn hand(&self) -> impl Fn() + Send + Sync + 'static {
        let (store, handed) = (self.rig.worker_store(), self.handed.clone());
        move || *locked(&handed) = Some(snapshot(&store))
    }

    #[track_caller]
    pub fn call(&self, retriever: &Retriever, query: &GatherQuery) -> Called {
        let apart = |rows: &[Versioned]| {
            let kept = rows
                .iter()
                .filter(|row| !matches!(row.record(), Record::TraceEntry(_)));
            kept.cloned().collect::<Vec<_>>()
        };
        let before = snapshot(self.rig.observer());
        let from = locked(&self.blobs.puts).len();
        let (models, sends) = (self.models(), self.rig.destination.log());
        let result = retriever.gather(&self.kernel, &self.lease, self.run, query);
        let after = snapshot(self.rig.observer());
        let before = locked(&self.handed).take().unwrap_or(before);
        let rule = "a call writes trace entries alone";
        assert_eq!(apart(&after), apart(&before), "{rule}");
        assert_eq!(
            (self.models(), self.rig.destination.log()),
            (models, sends),
            "{rule}"
        );
        let mut entries = self.rig.trace_entries();
        let old = |entry: &TraceEntry| {
            let at =
                |row: &Versioned| matches!(row.record(), Record::TraceEntry(held) if held == entry);
            before.iter().any(at)
        };
        entries.retain(|entry| !old(entry));
        let partial = matches!(result, Ok(Gathered::Partial { .. }));
        assert_eq!(
            entries.len(),
            usize::from(partial),
            "one gap entry for each Partial"
        );
        let puts = locked(&self.blobs.puts)[from..].to_vec();
        let task = self.rig.task(self.lease.task).0;
        for (compartment, _) in &puts {
            assert_eq!(
                *compartment, task.compartment,
                "a payload stands in the task's compartment"
            );
        }
        let payloads = entries.iter().map(|entry| {
            let named = |put: &&(CompartmentId, Vec<u8>)| {
                entry.payload_ref == PayloadRef::Stored(ContentHash::of(&put.1))
            };
            let bytes = puts
                .iter()
                .find(named)
                .expect("the entry's payload was put")
                .1
                .clone();
            String::from_utf8(bytes).unwrap()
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
