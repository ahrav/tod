use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tod_core::ports::record_store::{InMemoryRecordStore, RecordStore};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::Timestamp;
use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, OpenError, SqliteStore};

use crate::tally::{Counted, Tally};

static MADE: AtomicU64 = AtomicU64::new(0);

const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];
const OPEN_BOUND: Duration = Duration::from_secs(120);

struct Disk {
    dir: PathBuf,
    clock: Arc<AtomicU64>,
    handles: Mutex<Vec<Arc<SqliteStore>>>,
    busy_opens: AtomicU64,
    open_ms: AtomicU64,
}

impl Disk {
    fn host(&self) -> HostClock {
        let clock = Arc::clone(&self.clock);
        Arc::new(move || Timestamp::from_millis(clock.load(Ordering::SeqCst)))
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Vec<Arc<SqliteStore>>> {
        self.handles.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self) -> Arc<SqliteStore> {
        let started = Instant::now();
        let handle = loop {
            match SqliteStore::open(&self.dir, self.host()) {
                Ok(handle) => break Arc::new(handle),
                Err(OpenError::Failed {
                    class: ErrorClass::Busy,
                    ..
                }) if started.elapsed() < OPEN_BOUND => {
                    self.busy_opens.fetch_add(1, Ordering::SeqCst);
                }
                Err(error) => panic!("a further handle of the store: {error:?}"),
            }
        };
        let took = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.open_ms.fetch_max(took, Ordering::SeqCst);
        self.held().push(Arc::clone(&handle));
        handle
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        self.held().clear();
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

enum Kept {
    Memory(InMemoryRecordStore),
    Disk(Disk),
}

struct Inner {
    kept: Kept,
    tally: Arc<Tally>,
}

#[derive(Clone)]
pub struct Shelf(Arc<Inner>);

impl Shelf {
    #[must_use]
    fn of_kept(kept: Kept) -> Self {
        Self(Arc::new(Inner {
            kept,
            tally: Arc::default(),
        }))
    }

    #[must_use]
    pub fn tally(&self) -> &Tally {
        &self.0.tally
    }

    #[must_use]
    pub fn memory(ports: &InMemoryPorts) -> Self {
        Self::of_kept(Kept::Memory(ports.record_store().worker()))
    }

    #[must_use]
    pub fn disk(root: &Path) -> Self {
        let serial = MADE.fetch_add(1, Ordering::SeqCst);
        let dir = root.join(format!("pair-store-{}-{serial}", std::process::id()));
        let disk = Disk {
            dir,
            clock: Arc::new(AtomicU64::new(0)),
            handles: Mutex::default(),
            busy_opens: AtomicU64::new(0),
            open_ms: AtomicU64::new(0),
        };
        let made = SqliteStore::create(&disk.dir, disk.host());
        let first = Arc::new(made.expect("a new store"));
        disk.held().push(first);
        Self::of_kept(Kept::Disk(disk))
    }

    #[must_use]
    pub fn of(disk: bool, ports: &InMemoryPorts, root: &Path) -> Self {
        if disk {
            Self::disk(root)
        } else {
            Self::memory(ports)
        }
    }

    #[must_use]
    pub fn on_disk(&self) -> bool {
        matches!(self.0.kept, Kept::Disk(_))
    }

    #[must_use]
    pub fn store(&self) -> Arc<dyn RecordStore> {
        match &self.0.kept {
            Kept::Memory(store) => Arc::new(store.worker()),
            Kept::Disk(disk) => disk.held()[0].clone(),
        }
    }

    pub fn hand(&self, ports: &mut Ports) {
        if let Kept::Disk(disk) = &self.0.kept {
            ports.record_store = disk.open();
        }
        let counted = Counted::new(Arc::clone(&ports.record_store), Arc::clone(&self.0.tally));
        ports.record_store = Arc::new(counted);
    }

    #[must_use]
    pub fn now(&self) -> u64 {
        match &self.0.kept {
            Kept::Memory(store) => store.now().map_or(0, Timestamp::as_millis),
            Kept::Disk(disk) => disk.clock.load(Ordering::SeqCst),
        }
    }

    pub fn set(&self, millis: u64) {
        match &self.0.kept {
            Kept::Memory(store) => store.set(Timestamp::from_millis(millis)),
            Kept::Disk(disk) => {
                disk.clock.fetch_max(millis, Ordering::SeqCst);
            }
        }
    }

    pub fn advance(&self, millis: u64) {
        match &self.0.kept {
            Kept::Memory(store) => store.advance(millis),
            Kept::Disk(disk) => {
                disk.clock.fetch_add(millis, Ordering::SeqCst);
            }
        }
    }

    #[must_use]
    pub fn faults(&self) -> (usize, Vec<String>) {
        let Kept::Disk(disk) = &self.0.kept else {
            return (0, Vec::new());
        };
        let held = disk.held();
        let faults = held.iter().filter_map(|handle| handle.fault());
        let named =
            faults.map(|fault| format!("{:?} {:?} {}", fault.phase(), fault.class(), fault.code()));
        (held.len(), named.collect())
    }

    #[must_use]
    pub fn opens(&self) -> (u64, u64) {
        match &self.0.kept {
            Kept::Memory(_) => (0, 0),
            Kept::Disk(disk) => (
                disk.busy_opens.load(Ordering::SeqCst),
                disk.open_ms.load(Ordering::SeqCst),
            ),
        }
    }

    #[must_use]
    pub fn log_len(&self) -> u64 {
        let Kept::Disk(disk) = &self.0.kept else {
            return 0;
        };
        let mut name = disk.dir.join(FILE_NAME).into_os_string();
        name.push(ENGINE_FILES[0]);
        fs::metadata(PathBuf::from(name)).map_or(0, |entry| entry.len())
    }
}
