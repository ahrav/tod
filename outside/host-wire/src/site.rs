use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use tod::serve::Stops;
use tod::serve::host::HostFns;
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::serve::run::Faults;
use tod::serve::setup::{self, Opened};
use tod::serve::wire::{Fixed, service_ports};
use tod::stores::{self, Lock};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DestinationId, Key, Scope, ScopeId, SourceCursor,
    SourceId, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::HostClock;

pub const START: u64 = 1_800_000_000_000;
pub const SEED: u64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub publish: bool,
    pub cap: u64,
}

impl Grant {
    pub const SERVICE: Self = Self {
        publish: false,
        cap: 0,
    };
}

pub struct Disk {
    producer: OnceLock<IntakeSpool>,
    pub layout: Layout,
    pub opened: Opened,
    pub fixed: Fixed,
    clock: Arc<AtomicU64>,
    pub lock: Lock,
}

pub enum Stores {
    Memory(InMemoryPorts),
    Disk(Box<Disk>),
}

pub struct Site {
    pub stores: Stores,
    pub ports: Ports,
    pub source: SourceId,
    pub scope: ScopeId,
    pub sink: DestinationId,
}

#[must_use]
pub fn sink() -> DestinationId {
    DestinationId::new("sink").expect("a valid destination")
}

fn publish_set(grant: Grant) -> BTreeSet<DestinationId> {
    grant.publish.then(sink).into_iter().collect()
}

fn found(store: &dyn RecordStore, key: &Key) -> (Record, u64) {
    let row = store.get(key).expect("a read of the store");
    let row = row.expect("the row stands");
    let version = row.version();
    (row.into_record(), version)
}

impl Site {
    #[must_use]
    pub fn memory(grant: Grant) -> Self {
        let memory = InMemoryPorts::new(SEED);
        let at = Timestamp::from_millis(START);
        memory.record_store().set(at);
        let ports = memory.ports();
        let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
        let home = CompartmentId::of(scope);
        let authority = publish_set(grant)
            .into_iter()
            .fold(Authority::empty().with_read(home), Authority::with_publish);
        let budget = Budget::capped_at(Cost::from_billionths(grant.cap));
        let source = setup::source();
        let cursor = SourceCursor::new(source.clone(), setup::STALE_AFTER_MS, scope, home, at);
        let registration = Transaction::new()
            .put(
                Record::Scope(Scope::new(scope, authority, budget, home, at)),
                Expect::Absent,
            )
            .put(Record::SourceCursor(cursor), Expect::Absent);
        assert_eq!(ports.record_store.commit(registration), Ok(()));
        Self {
            stores: Stores::Memory(memory),
            ports,
            source,
            scope,
            sink: sink(),
        }
    }

    #[must_use]
    pub fn disk(root: &Path, grant: Grant) -> Self {
        Self::disk_seeded(root, grant, SEED)
    }

    #[must_use]
    pub fn disk_seeded(root: &Path, grant: Grant, seed: u64) -> Self {
        let layout = Layout::new(root).expect("a root that resolves");
        layout.make().expect("var and var/tod");
        let lock = stores::lock(layout.tod()).expect("the lock of var/tod");
        let clock = Arc::new(AtomicU64::new(START));
        let read = Arc::clone(&clock);
        let store_clock: HostClock =
            Arc::new(move || Timestamp::from_millis(read.load(Ordering::SeqCst)));
        let stops: Stops = Arc::new(|_| {});
        let ids = InMemoryClock::new(Timestamp::from_millis(START));
        let entropy = InMemoryEntropy::new(seed);
        let opened = setup::set_up(
            &layout,
            &store_clock,
            &publish_set(grant),
            (&ids, &entropy),
            &stops,
            HostFns::system(),
        );
        let opened = opened.unwrap_or_else(|reason| panic!("the set-up ends with {reason:?}"));
        let source = setup::source();
        let (cursor, _) = found(&*opened.records, &Key::SourceCursor(source.clone()));
        let Record::SourceCursor(cursor) = cursor else {
            panic!("the cursor's key holds another kind");
        };
        let scope = cursor.scope;
        let cap = Budget::capped_at(Cost::from_billionths(grant.cap));
        let (row, version) = found(&*opened.records, &Key::Scope(scope));
        let Record::Scope(mut row) = row else {
            panic!("the scope's key holds another kind");
        };
        if grant.cap > 0 && row.budget != cap {
            row.budget = cap;
            let raise = Transaction::new().put(Record::Scope(row), Expect::Version(version));
            assert_eq!(opened.records.commit(raise), Ok(()));
        }
        let fixed = Fixed::default();
        let ports = service_ports(&opened, &fixed, Arc::new(ids), Arc::new(entropy));
        let disk = Disk {
            producer: OnceLock::new(),
            layout,
            opened,
            fixed,
            clock,
            lock,
        };
        Self {
            stores: Stores::Disk(Box::new(disk)),
            ports,
            source,
            scope,
            sink: sink(),
        }
    }

    #[must_use]
    pub fn with_producer(self) -> Self {
        if let Stores::Disk(disk) = &self.stores {
            let spool = IntakeSpool::open(&disk.layout.data().join(SPOOL));
            let _ = disk.producer.set(spool.expect("a producer's handle"));
        }
        self
    }

    #[must_use]
    pub fn now(&self) -> u64 {
        let now = self.ports.record_store.now();
        now.map_or(0, Timestamp::as_millis)
    }

    pub fn set_clock(&self, millis: u64) {
        match &self.stores {
            Stores::Memory(memory) => memory.record_store().set(Timestamp::from_millis(millis)),
            Stores::Disk(disk) => {
                disk.clock.fetch_max(millis, Ordering::SeqCst);
            }
        }
    }

    pub fn push(&self, arrival: Arrival) {
        match &self.stores {
            Stores::Memory(memory) => {
                let _ = memory.intake().push(&self.source, arrival);
            }
            Stores::Disk(disk) => {
                let spool = disk.producer.get().unwrap_or(&*disk.opened.spool);
                let appended = spool.append(&self.source, &arrival);
                appended.expect("the spool takes the arrival");
            }
        }
    }

    #[must_use]
    pub fn writes(&self) -> Vec<String> {
        match &self.stores {
            Stores::Memory(memory) => {
                let writes = memory.destination().writes(&self.sink);
                let text = |write: &tod_core::ports::destination::Write| {
                    format!("a write of {} bytes", write.payload().len())
                };
                writes.iter().map(text).collect()
            }
            Stores::Disk(disk) => {
                let path = disk.layout.data().join(SINK);
                let text = fs::read_to_string(path).expect("the sink reads");
                let payload = |line: &str| {
                    let at = line.find("\"payload\":\"").map_or(0, |at| at + 11);
                    let hex = line[at..].split('"').next().unwrap_or_default();
                    format!("a write of {} bytes", hex.len() / 2)
                };
                text.lines().map(payload).collect()
            }
        }
    }

    #[must_use]
    pub fn sink_bytes(&self) -> Option<Vec<u8>> {
        match &self.stores {
            Stores::Memory(_) => None,
            Stores::Disk(disk) => fs::read(disk.layout.data().join(SINK)).ok(),
        }
    }

    #[must_use]
    pub fn faults(&self) -> bool {
        match &self.stores {
            Stores::Memory(_) => false,
            Stores::Disk(disk) => Faults::of(&disk.opened, &disk.opened.spool).any(),
        }
    }

    #[must_use]
    pub fn root(&self) -> Option<PathBuf> {
        match &self.stores {
            Stores::Memory(_) => None,
            Stores::Disk(disk) => disk.layout.tod().parent()?.parent().map(Path::to_path_buf),
        }
    }
}
