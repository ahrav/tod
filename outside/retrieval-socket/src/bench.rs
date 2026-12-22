//! `Bench` wires the kernel's `gather` and `evidence_turn` over the socket adapter and the model adapter of the
//! crate `model-wire`. The record store, the kernel and the socket adapter read one clock: the wall clock plus a
//! skew that a play steps.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use model_wire::WireModel;
use model_wire::wire::{Prices, Provider as ModelProvider};
use retrieval_port::adapter::Wired;
use retrieval_port::flaw::Flaw;
use tod_core::identity::Identity;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::retrieval::{Retrieval, SourceName};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, Claim, ClaimId, CompartmentId, Cost, Key, RunId, Scope, ScopeId, Serves,
    Statement, SubjectId, Task, TaskId, Timestamp, WorkerId,
};
use tod_core::verbs::{Lease, ModelPolicy};
use tod_kernel::{
    EvidenceTurn, GatherQuery, Gathered, Item, Kernel, KernelError, Retention, Retriever,
    evidence_turn,
};
use tod_store_sqlite::SqliteStore;

use crate::desk::list;
use crate::hooked::Hooked;
use crate::kept::Kept;
use crate::link::{Mend, Reading, Socket, Wait};
use crate::remote::Remote;
use crate::served::wall_ms;
use crate::tally::Tallied;

pub struct Place {
    pub identity: Identity,
    pub task: TaskId,
    pub lease: Lease,
    pub run: RunId,
}

pub struct Bench {
    pub remote: Remote,
    pub store: Arc<dyn RecordStore>,
    pub tally: Arc<Tallied>,
    pub kernel: Arc<Kernel>,
    /// `other` is a second worker over the same record store.
    pub other: Arc<Kernel>,
    pub blobs: Arc<Kept>,
    pub retriever: Arc<Retriever>,
    pub hook: Arc<Hooked>,
    pub model: ModelProvider,
    pub skew: Arc<AtomicU64>,
    pub clock: Reading,
    pub places: Vec<Place>,
}

pub fn policy() -> ModelPolicy {
    let model = model_wire::rig::model("small");
    ModelPolicy::new(
        model,
        model_wire::rig::rules(),
        b"Answer in one line.\n".to_vec(),
        64,
    )
}

/// `rehome` panics if the task's version changes between the read and the commit.
pub fn rehome(store: &dyn RecordStore, task: TaskId, scope: ScopeId) {
    let row = store.get(&Key::Task(task)).expect("the store reads");
    let row = row.expect("the task row stands");
    let version = row.version();
    let Record::Task(mut moved) = row.into_record() else {
        panic!("a task key holds a task");
    };
    moved.scope = scope;
    let put = Transaction::new().put(Record::Task(moved), Expect::Version(version));
    store.commit(put).expect("the store takes the moved row");
}

impl Bench {
    pub fn new(program: &Path, dir: &Path, people: &[Identity], cap: u64) -> Self {
        Self::over(program, dir, people, cap, None)
    }

    /// With `Some(make)`, the retriever uses the port that `make` builds with the record store's clock.
    pub fn over(
        program: &Path,
        dir: &Path,
        people: &[Identity],
        cap: u64,
        make: Option<&dyn Fn(Reading) -> Arc<dyn Retrieval>>,
    ) -> Self {
        Self::listed(program, dir, people, cap, make, false)
    }

    /// With `ranked`, the host's list holds Tod's source `tod` as durable, so a Find ranks the kept claims.
    pub fn listed(
        program: &Path,
        dir: &Path,
        people: &[Identity],
        cap: u64,
        make: Option<&dyn Fn(Reading) -> Arc<dyn Retrieval>>,
        ranked: bool,
    ) -> Self {
        let skew = Arc::new(AtomicU64::new(0));
        let stepped = skew.clone();
        let clock: Reading = Arc::new(move || {
            Timestamp::from_millis(wall_ms().saturating_add(stepped.load(Ordering::SeqCst)))
        });
        let remote = Remote::start(program, dir);
        let port = match make {
            Some(make) => make(clock.clone()),
            None => {
                let path = dir.join("data.sock");
                let socket = Socket::new(path, clock.clone(), Wait::Clock, Mend::Fresh);
                Arc::new(Wired::new(socket, Flaw::None))
            }
        };
        let hook = Arc::new(Hooked::new(port));
        let store = SqliteStore::create(&dir.join("store"), clock.clone());
        let store: Arc<dyn RecordStore> = Arc::new(store.expect("the directory takes a store"));
        let tally = Arc::new(Tallied::over(store));
        let store: Arc<dyn RecordStore> = tally.clone();
        let prices = Prices::default();
        let (model, line) = ModelProvider::start(prices.clone());
        let adapter = WireModel::new(line, prices, Duration::from_millis(1_000));
        let mut ports = InMemoryPorts::new(7).ports();
        ports.record_store = store.clone();
        let blobs = Arc::new(Kept::over(ports.blob_store.clone()));
        ports.blob_store = blobs.clone();
        ports.model_access = Arc::new(adapter);
        let mut second = InMemoryPorts::new(8).ports();
        second.record_store = store.clone();
        second.blob_store = blobs.clone();
        let at = store.now().expect("the store reads its clock");
        let mint = |draw| WorkerId::mint(at, draw).expect("the clock lies inside the id range");
        let kernel = Arc::new(Kernel::new(ports, mint(0x300)));
        let other = Arc::new(Kernel::new(second, mint(0x301)));
        let put = |record: Record| {
            let put = Transaction::new().put(record, Expect::Absent);
            store.commit(put).expect("the store takes a new row");
        };
        let mut stored = std::collections::BTreeSet::new();
        let mut places = Vec::new();
        for (place, identity) in people.iter().enumerate() {
            let (root, own) = (identity.workspace().scope(), identity.principal().scope());
            let home = CompartmentId::of(root);
            for (id, parent) in [(root, None), (own, Some(root))] {
                if stored.insert(id) {
                    let authority = Authority::empty().with_read(home);
                    let budget = Budget::capped_at(Cost::from_billionths(cap));
                    let mut scope = Scope::new(id, authority, budget, CompartmentId::of(id), at);
                    scope.parent = parent;
                    put(Record::Scope(scope));
                }
            }
            let draw = place as u128;
            let task = TaskId::mint(at, 0x200 + draw).expect("the clock lies inside the id range");
            put(Record::Task(Task::new(task, Serves::Goal, own, home, at)));
            let lease = kernel.claim(task).expect("a new task is claimable");
            let run = RunId::mint(at, 0x400 + draw).expect("the clock lies inside the id range");
            kernel.begin_run(&lease, run, &[]).expect("the run begins");
            places.push(Place {
                identity: *identity,
                task,
                lease,
                run,
            });
        }
        let mut sources = list();
        if ranked {
            sources.insert(SourceName::tod(), Retention::Durable);
        }
        let retriever = Arc::new(Retriever::new(Some(hook.clone()), sources));
        retriever.enable();
        Self {
            remote,
            store,
            tally,
            kernel,
            other,
            blobs,
            retriever,
            hook,
            model,
            skew,
            clock,
            places,
        }
    }

    pub fn gather(&self, place: usize, query: &GatherQuery) -> Result<Gathered, KernelError> {
        let place = &self.places[place];
        self.retriever
            .gather(&self.kernel, &place.lease, place.run, query)
    }

    pub fn turn(
        &self,
        place: usize,
        own: &[u8],
        evidence: &[Item],
    ) -> Result<EvidenceTurn, KernelError> {
        self.turn_within(place, own, evidence, u64::MAX)
    }

    pub fn turn_within(
        &self,
        place: usize,
        own: &[u8],
        evidence: &[Item],
        limit: u64,
    ) -> Result<EvidenceTurn, KernelError> {
        let place = &self.places[place];
        let limit = Cost::from_billionths(limit);
        evidence_turn(
            &self.kernel,
            &place.lease,
            place.run,
            &policy(),
            own,
            evidence,
            limit,
        )
    }

    pub fn task(&self, place: usize) -> Task {
        let row = self.store.get(&Key::Task(self.places[place].task));
        match row.expect("the store reads").map(|row| row.into_record()) {
            Some(Record::Task(task)) => task,
            _ => panic!("the task row stands"),
        }
    }

    /// `spend` returns `(0, 0)` for a scope with no spend row.
    pub fn spend(&self, scope: ScopeId) -> (u64, usize) {
        let row = self.store.get(&Key::Spend(scope)).expect("the store reads");
        match row.map(|row| row.into_record()) {
            Some(Record::Spend(spend)) => (spend.settled.billionths(), spend.holds.len()),
            _ => (0, 0),
        }
    }
}

impl Bench {
    /// `claim` puts a `Verified` claim of `subject` whose origin run is the first place's run.
    pub fn claim(
        &self,
        draw: u128,
        subject: SubjectId,
        text: &str,
        (scope, compartment): (ScopeId, CompartmentId),
        untrusted: bool,
    ) -> Key {
        let at = self.store.now().expect("the store reads its clock");
        let id = ClaimId::mint(at, draw).expect("the clock lies inside the id range");
        let statement = Statement::new(text).expect("a statement inside its bound");
        let run = self.places[0].run;
        let mut claim = Claim::new(
            id,
            subject,
            statement,
            run,
            untrusted,
            scope,
            compartment,
            at,
        );
        claim.state = tod_core::records::ClaimState::Verified;
        let put = Transaction::new().put(Record::Claim(claim), Expect::Absent);
        self.store.commit(put).expect("the store takes a new claim");
        Key::Claim(id)
    }

    /// `rewrite` panics if the claim's version changes between the read and the commit.
    pub fn rewrite(&self, key: &Key, change: impl FnOnce(&mut Claim)) {
        let row = self.store.get(key).expect("the store reads");
        let row = row.expect("the claim row stands");
        let version = row.version();
        let Record::Claim(mut claim) = row.into_record() else {
            panic!("a claim key holds a claim");
        };
        change(&mut claim);
        let put = Transaction::new().put(Record::Claim(claim), Expect::Version(version));
        self.store.commit(put).expect("the store takes the claim");
    }

    /// `grant` panics if the scope's version changes between the read and the commit.
    pub fn grant(&self, scope: ScopeId, compartment: CompartmentId) {
        let row = self.store.get(&Key::Scope(scope)).expect("the store reads");
        let row = row.expect("the scope row stands");
        let version = row.version();
        let Record::Scope(mut held) = row.into_record() else {
            panic!("a scope key holds a scope");
        };
        held.authority = held.authority.with_read(compartment);
        let put = Transaction::new().put(Record::Scope(held), Expect::Version(version));
        self.store.commit(put).expect("the store takes the scope");
    }

    pub fn subject(&self) -> SubjectId {
        let at = self.store.now().expect("the store reads its clock");
        SubjectId::mint(at, 0x900).expect("the clock lies inside the id range")
    }
}
