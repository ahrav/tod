//! Handles from a `Shelf` share a record store and clock. For SQLite, `Shelf` creates a dedicated store directory and attempts to remove its database files and directory on drop.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::record_store::{InMemoryRecordStore, RecordStore};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::Timestamp;
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

static MADE: AtomicU64 = AtomicU64::new(0);

const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];

/// `Store::Sqlite` specifies the parent directory under which each `Shelf` creates its store directory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Store {
    #[default]
    Memory,
    Sqlite(PathBuf),
}

impl Store {
    pub fn name(&self) -> &'static str {
        match self {
            Store::Memory => "in memory",
            Store::Sqlite(_) => "SQLite",
        }
    }
}

struct Disk {
    dir: PathBuf,
    clock: Arc<AtomicU64>,
}

impl Disk {
    fn host(&self) -> HostClock {
        let clock = Arc::clone(&self.clock);
        Arc::new(move || Timestamp::from_millis(clock.load(Ordering::SeqCst)))
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let main = self.dir.join(FILE_NAME);
        for suffix in ENGINE_FILES {
            let mut name = main.clone().into_os_string();
            name.push(suffix);
            let _ = fs::remove_file(PathBuf::from(name));
        }
        let _ = fs::remove_file(main);
        let _ = fs::remove_dir(&self.dir);
    }
}

#[derive(Clone)]
pub enum StoreClock {
    Memory(Arc<InMemoryRecordStore>),
    Disk(Arc<AtomicU64>),
}

impl StoreClock {
    pub fn advance(&self, millis: u64) {
        match self {
            StoreClock::Memory(store) => store.advance(millis),
            StoreClock::Disk(clock) => {
                clock.fetch_add(millis, Ordering::SeqCst);
            }
        }
    }
}

pub struct Shelf {
    memory: InMemoryPorts,
    disk: Option<Disk>,
    first: Option<Arc<SqliteStore>>,
}

impl Shelf {
    pub fn of(store: &Store, start: Timestamp) -> Self {
        let memory = InMemoryPorts::new(7);
        memory.record_store().set(start);
        let Store::Sqlite(root) = store else {
            return Shelf {
                memory,
                disk: None,
                first: None,
            };
        };
        let disk = Disk {
            dir: Self::fresh(root),
            clock: Arc::new(AtomicU64::new(start.as_millis())),
        };
        let made = SqliteStore::create(&disk.dir, disk.host());
        let first = Arc::new(made.expect("a new store directory takes a new store"));
        Shelf {
            memory,
            disk: Some(disk),
            first: Some(first),
        }
    }

    fn fresh(root: &Path) -> PathBuf {
        let serial = MADE.fetch_add(1, Ordering::SeqCst);
        root.join(format!("gate-store-{}-{serial}", std::process::id()))
    }

    pub fn on_disk(&self) -> bool {
        self.disk.is_some()
    }

    pub fn handle(&mut self) -> Arc<dyn RecordStore> {
        if let Some(first) = self.first.take() {
            return first;
        }
        self.open()
    }

    pub fn open(&self) -> Arc<dyn RecordStore> {
        match &self.disk {
            None => Arc::new(self.memory.record_store().worker()),
            Some(disk) => {
                let opened = SqliteStore::open(&disk.dir, disk.host());
                Arc::new(opened.expect("a further handle opens the store"))
            }
        }
    }

    pub fn ports_over(&self, store: Arc<dyn RecordStore>) -> Ports {
        let mut ports = self.memory.ports();
        ports.record_store = store;
        ports
    }

    pub fn ports(&self) -> Ports {
        self.ports_over(self.open())
    }

    pub fn clock(&self) -> StoreClock {
        match &self.disk {
            None => StoreClock::Memory(Arc::new(self.memory.record_store().worker())),
            Some(disk) => StoreClock::Disk(Arc::clone(&disk.clock)),
        }
    }

    pub fn advance(&self, millis: u64) {
        self.clock().advance(millis);
    }
}
