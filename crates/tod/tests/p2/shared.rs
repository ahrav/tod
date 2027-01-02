//! Both hand-over cases use the case directory, held clock, producer children, reported-position ledger,
//! snapshot and oracle defined here; the burst also holds the watch of the stores' directories on Linux.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(target_os = "linux")]
use std::sync::{Mutex, MutexGuard, PoisonError};

use tod::stores::{self, BLOBS, RECORDS};
use tod_blob_fs::FsBlobStore;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::failure_bundles::{BundleKey, FailureBundle};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::predicates::{
    DestinationLog, Snapshot, SourceLog, Tally, end_intake, i1_a, i1_b, i5_e,
};
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryKey, Event, Locator, Position,
    Scope, ScopeId, SourceCursor, SourceId, Timestamp, WorkerId,
};
use tod_core::verbs::IntakeHealth;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

use crate::kill::{Child, Draws};
use crate::scratch::{ENGINE_SUFFIXES, Scratch};

pub const SPOOL: &str = "spool";
pub const STORES: &str = "stores";
pub const HOUR: u64 = 3_600_000;
pub const STALE_AFTER_MS: u64 = HOUR;
pub const SCRATCH_ROOT: &str = env!("CARGO_TARGET_TMPDIR");

pub fn source(name: &str) -> SourceId {
    SourceId::new(name).expect("a valid source")
}

/// Spool creation times range from 1_690_000_000_000 to 1_790_000_000_000 milliseconds inclusive.
pub fn spool_time(draws: &mut Draws) -> u64 {
    draws.within(1_690_000_000_000, 1_790_000_000_000)
}

/// Minted ids use this draw as their random component.
pub fn id(draws: &mut Draws) -> u128 {
    u128::from(draws.next()) << 64 | u128::from(draws.next())
}

pub fn entropy(seed: u64, ordinal: u64) -> u64 {
    Draws::new(seed ^ ordinal.wrapping_mul(0xd1b5_4a32_d192_ed03)).next()
}

pub fn worker(seed: u64) -> WorkerId {
    let draw = u128::from(seed) << 64 | u128::from(entropy(seed, 1));
    WorkerId::mint(Timestamp::from_millis(1), draw).expect("a worker id")
}

/// `CASES` serializes the cases of a test process from `Case::under` to the case's drop, so only the case's own
/// children inherit its descriptors. The kernel queues `close-nowrite` when the last reference to the listing's open
/// file description closes.
#[cfg(target_os = "linux")]
static CASES: Mutex<()> = Mutex::new(());

pub struct Case {
    #[cfg(target_os = "linux")]
    _turn: MutexGuard<'static, ()>,
    scratch: Scratch,
    pub spool: PathBuf,
    pub root: PathBuf,
}

#[cfg(not(target_os = "linux"))]
const _: () = {
    const fn movable<T: Send>() {}
    movable::<Case>();
};

/// On Linux, `store-watch` monitors the stores while a producer runs.
pub fn unwatched(case: &str) {
    let arm = "the watch of the stores while a producer runs: it stands on Linux targets alone";
    let keys = std::env::var("TOD_P2_WAIVED_ARMS").unwrap_or_default();
    let waived = keys.split(',').any(|key| key.trim() == "store-watch");
    assert!(
        waived,
        "TOD_P2_WAIVED_ARMS does not list the key store-watch: {case}: {arm}"
    );
    // Preformatting the line limits opportunities for child output to interleave on stderr.
    let line = format!("passed over: {case}: {arm}\n");
    eprint!("{line}");
}

impl Case {
    pub fn new(name: &str) -> Self {
        Self::under(Path::new(SCRATCH_ROOT), name)
    }

    pub fn under(parent: &Path, name: &str) -> Self {
        let scratch = scratch_under(parent, name);
        let spool = scratch.path().join(SPOOL);
        let root = scratch.path().join(STORES);
        Self {
            #[cfg(target_os = "linux")]
            _turn: CASES.lock().unwrap_or_else(PoisonError::into_inner),
            scratch,
            spool,
            root,
        }
    }

    pub fn dir(&self) -> &Path {
        self.scratch.path()
    }

    /// Reopening the record store on `held` lets the case control the time the parent's handle reads.
    pub fn stores(&self, held: &Held) -> (SqliteStore, FsBlobStore) {
        let made = stores::create(&self.root).expect("both stores are made");
        drop(made.records);
        let records = SqliteStore::open(&self.root.join(RECORDS), held.clock());
        (records.expect("the record store opens"), made.blobs)
    }

    /// For complete teardown, `compartments` must include every compartment where the case stored blobs.
    pub fn names(&self, compartments: &[CompartmentId]) -> Names {
        let records = self.root.join(RECORDS);
        let blobs = self.root.join(BLOBS);
        let mut databases = vec![
            self.spool.join(tod_intake_spool::FILE_NAME),
            records.join(tod_store_sqlite::FILE_NAME),
        ];
        for compartment in compartments {
            let bytes = compartment.scope().to_bytes();
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            databases.push(blobs.join(format!("{hex}.db")));
        }
        let mut files = vec![
            self.spool.join(tod_intake_spool::LOCK_FILE),
            blobs.join("LAYOUT"),
        ];
        for database in databases {
            let engine = ENGINE_SUFFIXES.map(|suffix| {
                let mut name = database.clone().into_os_string();
                name.push(suffix);
                PathBuf::from(name)
            });
            files.push(database);
            files.extend(engine);
        }
        let dirs = vec![self.spool.clone(), self.root.clone(), records, blobs];
        Names { dirs, files }
    }

    /// `remove` requires every parent path to pass `Names::private` under `SCRATCH_ROOT` before teardown begins.
    pub fn remove(mut self, compartments: &[CompartmentId]) {
        let names = self.names(compartments);
        if let Err(fault) = names.private(Path::new(SCRATCH_ROOT)) {
            panic!("the teardown removes nothing: {fault}");
        }
        names.record(&mut self.scratch);
        self.scratch.remove();
    }
}

/// `dirs` lists parents before their children; `files` lists each database with the engine's files beside it.
pub struct Names {
    pub dirs: Vec<PathBuf>,
    pub files: Vec<PathBuf>,
}

pub fn scratch_under(parent: &Path, name: &str) -> Scratch {
    if let Err(fault) = private_dir(Path::new(SCRATCH_ROOT), parent) {
        panic!("the setup creates nothing: {fault}");
    }
    Scratch::new(parent, name)
}

impl Names {
    /// For each name's parent under `top`, `private` checks the metadata of `top` and of each successive path
    /// component, treating a symlink as a link rather than its target. It reports the first path that is absent,
    /// a link or another file, owned by a user other than the process's effective user, or writable by a group
    /// or other user.
    pub fn private(&self, top: &Path) -> Result<(), String> {
        let names = self.dirs.iter().chain(&self.files);
        let parents: BTreeSet<&Path> = names.filter_map(|name| name.parent()).collect();
        for parent in parents {
            private_dir(top, parent)?;
        }
        Ok(())
    }

    pub fn record(&self, scratch: &mut Scratch) {
        for dir in &self.dirs {
            scratch.dir(dir.clone());
        }
        for file in &self.files {
            scratch.file(file.clone());
        }
    }
}

fn private_dir(top: &Path, parent: &Path) -> Result<(), String> {
    let Ok(rest) = parent.strip_prefix(top) else {
        let (parent, top) = (parent.display(), top.display());
        return Err(format!("{parent} lies outside the scratch root {top}"));
    };
    let user = geteuid();
    let mut dir = top.to_path_buf();
    owned(&dir, user)?;
    for part in rest.components() {
        let Component::Normal(name) = part else {
            return Err(format!("{} holds {part:?}", parent.display()));
        };
        dir.push(name);
        owned(&dir, user)?;
    }
    Ok(())
}

unsafe extern "C" {
    /// POSIX guarantees that `geteuid` always succeeds.
    safe fn geteuid() -> u32;
    /// `inotify_init1` returns the descriptor of a new inotify queue made with `flags`, or -1 on error.
    #[cfg(target_os = "linux")]
    safe fn inotify_init1(flags: i32) -> i32;
    /// `inotify_add_watch` returns the watch descriptor of the C string `path` on the queue `fd`, or -1 on error.
    #[cfg(target_os = "linux")]
    fn inotify_add_watch(fd: i32, path: *const std::ffi::c_char, mask: u32) -> i32;
}

/// `StoreWatch` holds one Linux inotify queue with a watch of the stores' root and of each store's directory.
/// The queue is close-on-exec: a successful `exec` closes the child's queue descriptor.
#[cfg(target_os = "linux")]
pub struct StoreWatch {
    queue: fs::File,
    dirs: Vec<(i32, PathBuf)>,
}

#[cfg(target_os = "linux")]
impl StoreWatch {
    /// `QUEUE_FLAGS` is `IN_NONBLOCK | IN_CLOEXEC`, which equal the target's `O_NONBLOCK | O_CLOEXEC`. The mips and
    /// sparc arms use those architectures' values; the default matches x86, x86_64, arm, aarch64, riscv, powerpc,
    /// s390x and loongarch64. On a target with other values, `inotify_init1` refuses the flags and the case fails.
    const QUEUE_FLAGS: i32 = match std::env::consts::ARCH.as_bytes() {
        [b'm', b'i', b'p', b's', ..] => 0x0080 | 0o2_000_000,
        b"sparc" | b"sparc64" => 0x4000 | 0x40_0000,
        _ => 0o4000 | 0o2_000_000,
    };
    /// `KINDS` names mask bits 0 to 15, with bit 12 unused; bits 0 to 11 form `ALL_EVENTS`, the kernel reports bits 13
    /// to 15 unasked, and `events` drops the higher bits, `IN_ISDIR` among them, so a directory's open reads `["open"]`.
    const KINDS: &str = "access modify attrib close-write close-nowrite open moved-from moved-to create delete delete-self move-self unused unmount overflow ignored";
    const ALL_EVENTS: u32 = 0xfff;

    /// `new` makes the three watches and lists each store's directory once as a positive control. The listing
    /// requires regular files alone, so the three watches cover every entry of the stores. The root's watch and the
    /// directory's own must each report the listing's `open` and `close-nowrite` once, with any count of `access`,
    /// and every other event fails the case. Listing a directory preserves the process's database locks.
    pub fn new(case: &Case) -> Self {
        use std::{ffi::CString, os::fd::FromRawFd, os::unix::ffi::OsStrExt};
        let fd = inotify_init1(Self::QUEUE_FLAGS);
        let error = std::io::Error::last_os_error();
        assert!(fd >= 0, "the system makes a watch queue: {error}");
        // SAFETY: `inotify_init1` returned a new open descriptor, and nothing else in this process owns it.
        let queue = unsafe { fs::File::from_raw_fd(fd) };
        let (root, mut dirs) = (&case.root, Vec::new());
        for dir in [root.clone(), root.join(RECORDS), root.join(BLOBS)] {
            let path = CString::new(dir.as_os_str().as_bytes()).expect("a path without NUL");
            // SAFETY: `path` is a NUL-terminated string that outlives the call, and `queue` keeps `fd` open.
            let wd = unsafe { inotify_add_watch(fd, path.as_ptr(), Self::ALL_EVENTS) };
            let error = std::io::Error::last_os_error();
            assert!(wd >= 0, "the system watches {}: {error}", dir.display());
            let shown = dir.strip_prefix(case.dir()).expect("a path in the case");
            dirs.push((wd, shown.to_path_buf()));
        }
        let (top, records, blobs) = (dirs[0].0, dirs[1].0, dirs[2].0);
        let mut watch = Self { queue, dirs };
        for (name, own) in [(RECORDS, records), (BLOBS, blobs)] {
            for entry in fs::read_dir(root.join(name)).expect("a listing") {
                let kind = entry.and_then(|at| at.file_type()).expect("a type");
                assert!(kind.is_file(), "{name} holds files alone");
            }
            let of = |kind| [top, own].map(|wd| (wd, Path::new(STORES).join(name), vec![kind]));
            let [opens, access, closes] = ["open", "access", "close-nowrite"].map(of);
            let mut missing = [opens, closes].concat();
            loop {
                let batch = watch.events();
                if batch.is_empty() {
                    break;
                }
                for event in batch {
                    if !access.contains(&event) {
                        let at = missing.iter().position(|expected| *expected == event);
                        missing.swap_remove(
                            at.unwrap_or_else(|| panic!("unexpected listing event: {event:?}")),
                        );
                    }
                }
            }
            assert!(
                missing.is_empty(),
                "missing listing events for {name}: {missing:?}"
            );
        }
        watch
    }

    pub fn quiet(mut self, site: &str) {
        let events = self.events();
        let shown: Vec<_> = events.iter().map(|(_, at, kinds)| (at, kinds)).collect();
        assert!(
            events.is_empty(),
            "{site} touched the stores (an open by another process under the same root reads the same); \
             the path and mask kinds of each event: {shown:?}"
        );
    }

    fn events(&mut self) -> Vec<(i32, PathBuf, Vec<&'static str>)> {
        use std::io::{ErrorKind, Read};
        let (mut events, mut buffer) = (Vec::new(), [0; 4096]);
        let length = match self.queue.read(&mut buffer) {
            Ok(length) => length,
            Err(error) if error.kind() == ErrorKind::WouldBlock => return events,
            Err(error) => panic!("read the watch queue: {error}"),
        };
        assert!(length > 0, "a read of the watch queue returns bytes");
        let mut rest = &buffer[..length];
        // Each `struct inotify_event` holds wd, mask, cookie and len, 4 bytes each, then len bytes of name.
        while !rest.is_empty() {
            let word = |at: usize| -> [u8; 4] { rest[at..at + 4].try_into().expect("a word") };
            let (wd, mask) = (i32::from_ne_bytes(word(0)), u32::from_ne_bytes(word(4)));
            let end = 16 + u32::from_ne_bytes(word(12)) as usize;
            let name = String::from_utf8_lossy(&rest[16..end]).replace('\0', "");
            let found = self.dirs.iter().find(|(at, _)| *at == wd);
            let path = found.map_or_else(PathBuf::new, |(_, dir)| dir.join(&name));
            let kinds = Self::KINDS.split(' ').enumerate();
            let kinds = kinds.filter(|(bit, _)| (mask >> bit) & 1 == 1);
            events.push((wd, path, kinds.map(|(_, kind)| kind).collect()));
            rest = &rest[end..];
        }
        events
    }
}

#[cfg(target_os = "linux")]
#[test]
fn quiet_rejects_the_first_batch_before_reading_another() {
    use std::{os::fd::OwnedFd, os::unix::net::UnixDatagram};
    let (input, output) = UnixDatagram::pair().unwrap();
    input.set_nonblocking(true).unwrap();
    let watch = StoreWatch {
        queue: fs::File::from(OwnedFd::from(input.try_clone().unwrap())),
        dirs: vec![(1, PathBuf::from(STORES))],
    };
    let [open, close] = [0x20_u32, 0x10].map(|mask| [1, mask, 0, 0].map(u32::to_ne_bytes).concat());
    output.send(&open).unwrap();
    output.send(&close).unwrap();
    let failure = std::panic::catch_unwind(|| watch.quiet("producer")).unwrap_err();
    assert_eq!(
        failure.downcast_ref::<String>().unwrap(),
        "producer touched the stores (an open by another process under the same root reads the same); \
         the path and mask kinds of each event: [(\"stores/\", [\"open\"])]"
    );
    let mut next = [0; 16];
    assert_eq!(input.recv(&mut next).unwrap(), close.len());
    assert_eq!(next.as_slice(), close);
}

fn owned(dir: &Path, user: u32) -> Result<(), String> {
    let shown = dir.display();
    let metadata = fs::symlink_metadata(dir).map_err(|error| format!("read {shown}: {error}"))?;
    if !metadata.is_dir() {
        return Err(format!(
            "{shown} is a link or a file other than a directory"
        ));
    }
    let owner = metadata.uid();
    if owner != user {
        return Err(format!(
            "{shown} belongs to user {owner}, the process runs as {user}"
        ));
    }
    let mode = metadata.mode() & 0o7777;
    if mode & 0o022 != 0 {
        return Err(format!(
            "{shown} lets a group or other user write, mode {mode:o}"
        ));
    }
    Ok(())
}

#[derive(Clone)]
pub struct Held(Arc<AtomicU64>);

impl Held {
    pub fn new(millis: u64) -> Self {
        Self(Arc::new(AtomicU64::new(millis)))
    }

    pub fn set(&self, millis: u64) {
        self.0.store(millis, Ordering::SeqCst);
    }

    pub fn clock(&self) -> HostClock {
        let held = Arc::clone(&self.0);
        Arc::new(move || Timestamp::from_millis(held.load(Ordering::SeqCst)))
    }
}
pub fn text(draws: &mut Draws, low: usize, high: usize) -> String {
    let len = draws.count(low, high);
    (0..len)
        .map(|_| char::from(b'a' + (draws.next() % 26) as u8))
        .collect()
}

pub fn bundle(draws: &mut Draws, key: &str) -> Arrival {
    let build = text(draws, 1, 40);
    let invariant = text(draws, 1, 40);
    let artifacts = (0..draws.count(0, 3))
        .map(|_| Locator::new(&text(draws, 1, 40)).expect("a valid locator"))
        .collect();
    let bundle = FailureBundle::new(
        BundleKey::new(key),
        build,
        draws.next(),
        invariant,
        artifacts,
    );
    bundle.arrival().expect("a bundle's arrival")
}

pub fn register(records: &dyn RecordStore, source: &SourceId, draw: u128) -> CompartmentId {
    let now = records.now().expect("the store's time");
    let scope = ScopeId::mint(now, draw).expect("a scope id");
    let compartment = CompartmentId::of(scope);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let record = Scope::new(scope, Authority::empty(), budget, compartment, now);
    let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, now);
    let fixture = Transaction::new()
        .put(Record::Scope(record), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    records.commit(fixture).expect("the fixture commit");
    compartment
}

pub fn cursor(records: &SqliteStore, source: &SourceId) -> (SourceCursor, u64) {
    let row = records.get(&tod_core::records::Key::SourceCursor(source.clone()));
    let row = row
        .expect("a read of the cursor")
        .expect("a registered source");
    match row.record() {
        Record::SourceCursor(cursor) => (cursor.clone(), row.version()),
        other => panic!("{other:?} under a cursor key"),
    }
}

pub fn producer(dir: &Path, deliveries: &[(SourceId, Arrival)]) -> ! {
    let spool = IntakeSpool::open(&dir.join(SPOOL)).expect("the producer opens the spool");
    for (index, (source, arrival)) in deliveries.iter().enumerate() {
        let position = spool.append(source, arrival).expect("append");
        crate::kill::report(&format!("at {index} {}", position.get()));
    }
    drop(spool);
    crate::kill::block()
}

/// The ledger lists each source's deliveries as the producers reported them, in the order of their positions.
#[derive(Debug, Default)]
pub struct Ledger(BTreeMap<SourceId, Vec<(u64, Arrival)>>);

impl Ledger {
    pub fn produce(
        &mut self,
        test: &str,
        role: &str,
        case: &Case,
        deliveries: &[(SourceId, Arrival)],
    ) {
        let child = Child::spawn(test, role, crate::kill::seed(), case.dir());
        for (index, (source, arrival)) in deliveries.iter().enumerate() {
            let line = child.line("an append's return");
            let reported = line.strip_prefix(&format!("at {index} "));
            let position: u64 = reported.and_then(|at| at.parse().ok()).expect("a position");
            let list = self.0.entry(source.clone()).or_default();
            let rising = list.last().is_none_or(|(last, _)| *last < position);
            assert!(rising, "a source's positions rise across its appends");
            list.push((position, arrival.clone()));
        }
        child.finish("the producer's end");
    }

    pub fn deliveries(&self, source: &SourceId) -> &[(u64, Arrival)] {
        self.0.get(source).map_or(&[], Vec::as_slice)
    }

    pub fn through(&self, source: &SourceId, through: Position) -> &[(u64, Arrival)] {
        let list = self.deliveries(source);
        &list[..count(list, through)]
    }

    pub fn after(&self, source: &SourceId, through: Position) -> Vec<Arrival> {
        let list = self.deliveries(source);
        list[count(list, through)..]
            .iter()
            .map(|(_, arrival)| arrival.clone())
            .collect()
    }
}

/// `count` requires `list` in rising position order, as the ledger keeps it.
pub fn count(list: &[(u64, Arrival)], through: Position) -> usize {
    list.partition_point(|(at, _)| *at <= through.get())
}

pub fn first<'a>(list: &'a [(u64, Arrival)], key: &DeliveryKey) -> Option<&'a Arrival> {
    let found = list.iter().find(|(_, arrival)| arrival.key() == key);
    found.map(|(_, arrival)| arrival)
}

/// `firsts` returns the first arrival for each distinct key, in order of first position.
pub fn firsts(deliveries: &[(u64, Arrival)]) -> Vec<&Arrival> {
    let mut seen = BTreeSet::new();
    let arrivals = deliveries.iter().map(|(_, arrival)| arrival);
    arrivals
        .filter(|arrival| seen.insert(arrival.key()))
        .collect()
}
/// `events` preserves separate event records with the same delivery id.
pub fn events(snapshot: &Snapshot) -> impl Iterator<Item = &Event> {
    let records = snapshot.records().values();
    records.filter_map(|row| match row.record() {
        Record::Event(event) => Some(event),
        _ => None,
    })
}

/// Each `SourceLog` counts ledger entries through the source cursor for its stored length and through
/// `spool.acked(source)` for its acknowledged length. `view` reads the record store and the spool one after the
/// other, so its caller keeps both still while it reads, with every completed append in the ledger.
pub fn view(records: &SqliteStore, spool: &IntakeSpool, ledger: &Ledger) -> Snapshot {
    let at = records.now().expect("the store's time");
    let scans = RecordKind::ALL
        .into_iter()
        .map(|kind| records.scan(kind).expect("a scan"));
    let rows: Vec<_> = scans.flatten().collect();
    let mut cursors = BTreeMap::new();
    for row in &rows {
        if let Record::SourceCursor(cursor) = row.record() {
            cursors.insert(cursor.source.clone(), cursor.position);
        }
    }
    let logs = ledger.0.iter().map(|(source, list)| {
        let stored = *cursors
            .get(source)
            .expect("a cursor for each ledger source");
        let acked = spool.acked(source).expect("the spool's acked");
        let reported = |position: Position| list.iter().any(|(at, _)| *at == position.get());
        let legal = stored == Position::START || reported(stored);
        assert!(
            legal,
            "{source:?}'s cursor at {stored:?} is a reported position"
        );
        assert!(
            legal_ack(list, acked),
            "{source:?}'s acked {acked:?} is the base or a reported position"
        );
        let keys = list
            .iter()
            .map(|(_, arrival)| arrival.key().clone())
            .collect();
        SourceLog::new(
            source.clone(),
            keys,
            count(list, stored),
            count(list, acked),
        )
    });
    Snapshot::new(at, rows, logs, Vec::<DestinationLog>::new())
}

fn legal_ack(list: &[(u64, Arrival)], acked: Position) -> bool {
    list.first()
        .is_some_and(|(at, _)| at.checked_sub(1) == Some(acked.get()))
        || list.iter().any(|(at, _)| *at == acked.get())
}

#[test]
fn acknowledged_position_is_the_base_or_a_reported_append() {
    let arrival = bundle(&mut Draws::new(0), "bundle");
    let list = [(11, arrival.clone()), (12, arrival)];
    for (at, expected) in [
        (0, false),
        (9, false),
        (10, true),
        (11, true),
        (12, true),
        (13, false),
    ] {
        let position = Position::new(at).unwrap_or(Position::START);
        assert_eq!(legal_ack(&list, position), expected, "acknowledged {at}");
    }
    let arrival = bundle(&mut Draws::new(1), "bundle");
    let gapped = [(11, arrival.clone()), (14, arrival.clone()), (15, arrival)];
    for (at, expected) in [
        (10, true),
        (11, true),
        (12, false),
        (13, false),
        (14, true),
        (15, true),
        (16, false),
    ] {
        let position = Position::new(at).expect("a position above the start");
        let found = legal_ack(&gapped, position);
        assert_eq!(
            found, expected,
            "acknowledged {at} among reports with a gap"
        );
    }
}

/// `payloads` reads the referenced bytes through `blobs` and checks them against the first reported payload of
/// the event's delivery key.
pub fn payloads(
    snapshot: &Snapshot,
    ledger: &Ledger,
    blobs: &FsBlobStore,
    compartments: &BTreeMap<SourceId, CompartmentId>,
    site: &str,
) {
    for event in events(snapshot) {
        let source = event.delivery_id.source();
        let list = ledger.deliveries(source);
        let found = first(list, event.delivery_id.key()).expect("a reported delivery");
        let hash = ContentHash::of(found.payload());
        let expected = (hash, compartments[source]);
        let named = (event.payload_hash, event.compartment);
        assert_eq!(named, expected, "the event's payload reference at {site}");
        let bytes = blobs
            .get(event.compartment, &event.payload_hash)
            .expect("a read of the payload");
        let read = bytes.as_deref();
        assert_eq!(read, Some(found.payload()), "a stored payload at {site}");
    }
}

#[derive(Debug, Default)]
pub struct Oracle(Tally);

impl Oracle {
    fn take(&mut self, tally: Tally, site: &str) {
        assert!(
            tally.is_clean(),
            "the predicates at {site}: {:?}",
            tally.violations
        );
        self.0 = std::mem::take(&mut self.0).join(tally);
    }

    pub fn judge(&mut self, snapshot: &Snapshot, site: &str) {
        self.take(i1_a(snapshot).join(i1_b(snapshot)), site);
        let mut seen = BTreeSet::new();
        for event in events(snapshot) {
            let first = seen.insert(&event.delivery_id);
            assert!(first, "a second event of {:?} at {site}", event.delivery_id);
        }
    }

    pub fn probe(
        &mut self,
        snapshot: &Snapshot,
        source: &SourceId,
        answer: &IntakeHealth,
        site: &str,
    ) {
        self.judge(snapshot, site);
        self.take(i5_e(snapshot, source, answer), site);
    }

    pub fn end(&mut self, snapshot: &Snapshot, site: &str) {
        self.judge(snapshot, site);
        self.take(end_intake(snapshot), site);
    }

    pub fn close(&self, functions: &[&str]) {
        for function in functions {
            let count = self.0.premise_count(function);
            assert!(count > 0, "{function} counts a premise over the case");
        }
    }
}
