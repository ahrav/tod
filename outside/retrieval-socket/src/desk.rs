use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use tod_core::identity::Identity;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::retrieval::SourceName;
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, RunId, Scope, Serves, Task, TaskId, Timestamp, WorkerId,
};
use tod_core::verbs::Lease;
use tod_kernel::{
    Gap, GapKind, GatherQuery, Gathered, Kernel, KernelError, Reason, Retention, Retriever,
};

use crate::kept::Kept;
use crate::served::wall_ms;

pub struct Seat {
    pub identity: Identity,
    pub lease: Lease,
    pub run: RunId,
}

pub struct Desk {
    pub kernel: Kernel,
    pub store: Arc<dyn RecordStore>,
    pub blobs: Arc<Kept>,
    pub seats: Vec<Seat>,
}

pub fn wall() -> Timestamp {
    Timestamp::from_millis(wall_ms())
}

pub fn list() -> BTreeMap<SourceName, Retention> {
    let classes = [
        ("notes", Retention::Durable),
        ("decisions", Retention::Durable),
        ("handoffs", Retention::ReferenceOnly),
    ];
    let named = |(name, class)| (SourceName::new(name).expect("a source name"), class);
    classes.into_iter().map(named).collect()
}

impl Desk {
    pub fn new(store: Option<Arc<dyn RecordStore>>, people: &[Identity], seed: u64) -> Self {
        let mut ports = InMemoryPorts::new(seed).ports();
        let store = store.unwrap_or_else(|| ports.record_store.clone());
        ports.record_store = store.clone();
        let blobs = Arc::new(Kept::over(ports.blob_store.clone()));
        ports.blob_store = blobs.clone();
        let at = store.now().expect("the store reads its clock");
        let worker = WorkerId::mint(at, 0x300).expect("the clock lies inside the id range");
        let kernel = Kernel::new(ports, worker);
        let put = |record: Record| {
            let put = Transaction::new().put(record, Expect::Absent);
            store.commit(put).expect("the store takes a new row");
        };
        let mut stored = BTreeSet::new();
        let mut seats = Vec::new();
        for (place, identity) in people.iter().enumerate() {
            let (root, own) = (identity.workspace().scope(), identity.principal().scope());
            let home = CompartmentId::of(root);
            for (id, parent) in [(root, None), (own, Some(root))] {
                if stored.insert(id) {
                    let authority = Authority::empty().with_read(home);
                    let budget = Budget::capped_at(Cost::from_billionths(1));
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
            seats.push(Seat {
                identity: *identity,
                lease,
                run,
            });
        }
        Self {
            kernel,
            store,
            blobs,
            seats,
        }
    }

    /// `gather` attempts to renew the seat's lease before retrieval when the lease expires in less than 20 seconds.
    pub fn gather(
        &mut self,
        retriever: &Retriever,
        seat: usize,
        query: &GatherQuery,
    ) -> Result<Gathered, KernelError> {
        let now = self.store.now().map_or(0, Timestamp::as_millis);
        let seat = &mut self.seats[seat];
        if seat.lease.expires_at.as_millis() < now.saturating_add(20_000) {
            seat.lease = self.kernel.renew(&seat.lease)?;
        }
        retriever.gather(&self.kernel, &seat.lease, seat.run, query)
    }
}

pub fn words(gaps: &BTreeSet<Gap>) -> String {
    let word = |gap: &Gap| {
        let kind = match gap.kind {
            GapKind::Unavailable(Reason::SwitchedOff) => "unavailable switched-off".to_owned(),
            GapKind::Unavailable(reason) => format!("unavailable {reason:?}"),
            GapKind::Withheld(Retention::ReferenceOnly) => "withheld reference-only".to_owned(),
            GapKind::Withheld(class) => format!("withheld {class:?}"),
            kind => format!("{kind:?}"),
        };
        format!("{} {}", gap.source.as_str(), kind.to_lowercase())
    };
    gaps.iter().map(word).collect::<Vec<_>>().join("; ")
}
