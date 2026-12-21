//! What the service's start, the service's loop and the operator's words do over a root whose stores' files hold
//! planted damage.
//!
//! Each case makes a root through the service's own set-up, closes it, changes one thing in a store's file
//! through the engine or by bytes, and reads the root again: through `tod::serve::entry` for a start's reads,
//! through `tod::serve::run::run` for the loop, and through the binary `tod` for the words. The file adapters
//! answer the engine's corruption with an error and set a fault on the handle, which the loop reads behind each
//! step; `reader_ends.rs` holds the cases over stores of a case's own.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rusqlite::Connection;
use tod::serve::args;
use tod::serve::health::{HealthFile, Status};
use tod::serve::host::{HostFns, XFS};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Board, Faults, GateCounts, Refused, Stepper, Woke, run};
use tod::serve::setup::{self, Opened, source};
use tod::serve::wire::{Fixed, service_ports};
use tod::serve::{Host, READ_DEADLINE, References, Stops, entry};
use tod::stores::{BLOBS, RECORDS};
use tod_core::port_error::PortError;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryKey, Event, EventKind,
    EventStatus, Key, Position, SourceId, Timestamp, Trigger, WaitState, WorkerId,
};
use tod_core::verbs::{Step, StepEnd, WaitRequest};
use tod_intake_spool::IntakeSpool;
use tod_kernel::Kernel;
use tod_store_sqlite::HostClock;

const TOD: &str = env!("CARGO_BIN_EXE_tod-under-syncfault");

const LINE: [&str; 10] = [
    "--mode",
    "shadow",
    "--bind",
    "127.0.0.1",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "test-1",
];

fn fns() -> HostFns {
    HostFns {
        file_system: |_| Some(XFS.to_owned()),
        umask: || Some(0o022),
        file_limit: HostFns::system().file_limit,
        sync: fs::File::sync_all,
        pause: |_| {},
        sole: |_| Ok(None),
        advise: |_| Ok(false),
        leased: |_| Ok(false),
    }
}

fn quiet() -> Stops {
    Arc::new(|_| {})
}

fn store_clock() -> HostClock {
    Arc::new(tod_store_sqlite::system_clock)
}

/// A service root under the test's scratch directory, with the ports that mint the service's ids.
struct Root {
    dir: PathBuf,
    layout: Layout,
    mem: InMemoryPorts,
}

impl Root {
    /// A root that one set-up made and closed: its stores hold the service's scope, its one source's cursor
    /// and the empty payload of the scope's compartment.
    fn made(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("make the root's directory");
        let layout = Layout::new(&dir).expect("the root's layout");
        let mem = InMemoryPorts::new(7);
        mem.clock().set(tod_store_sqlite::system_clock());
        let root = Self { dir, layout, mem };
        drop(root.open());
        root
    }

    fn open(&self) -> Opened {
        let ports = self.mem.ports();
        let ids = (&*ports.clock, &*ports.entropy);
        let none = BTreeSet::new();
        let opened = setup::set_up(&self.layout, &store_clock(), &none, ids, &quiet(), fns());
        opened.unwrap_or_else(|reason| panic!("the set-up ended with {reason:?}"))
    }

    /// The service's wiring over `opened`, with the root's clock and entropy.
    fn ports(&self, opened: &Opened, fixed: &Fixed) -> Ports {
        let ids = self.mem.ports();
        service_ports(opened, fixed, ids.clock, ids.entropy)
    }

    /// Appends one delivery of `payload` to the spool, takes it in through the kernel and closes the stores:
    /// the event stands `Pending` and unbound, and its payload stands in the compartment's file.
    fn take_in(&self, payload: &[u8]) {
        let opened = self.open();
        let key = DeliveryKey::new("d1").expect("a delivery key");
        let kind = EventKind::new("feed.mail").expect("an event kind");
        let arrival = Arrival::new(key, kind, Vec::new(), payload.to_vec());
        let appended = opened.spool.append(&source(), &arrival);
        appended.expect("the spool takes the delivery");
        let ports = self.ports(&opened, &Fixed::default());
        let at = Timestamp::from_millis(1);
        let worker = WorkerId::mint(at, 2).expect("an id time inside the range");
        let took = Kernel::new(ports, worker).intake(&source(), 8);
        assert_eq!(took.map(|took| took.stored.len()), Ok(1));
    }

    fn records_file(&self) -> PathBuf {
        let records = self.layout.data().join(RECORDS);
        records.join(tod_store_sqlite::FILE_NAME)
    }

    /// The file of the service's one compartment.
    fn compartment_file(&self) -> PathBuf {
        let entries = fs::read_dir(self.layout.data().join(BLOBS));
        let names = entries.expect("read the blob store's directory").flatten();
        let mut files: Vec<PathBuf> = names
            .filter(|entry| tod_blob_fs::is_compartment_file(&entry.file_name()))
            .map(|entry| entry.path())
            .collect();
        assert_eq!(files.len(), 1, "one compartment's file: {files:?}");
        files.remove(0)
    }

    fn health(&self) -> String {
        fs::read_to_string(self.layout.health()).expect("read the health file")
    }

    /// One start of the service with no reference of a key: a start whose reads of the stores pass ends at the
    /// listener, and one whose reads fail ends ahead of it. Returns the status and the health file's line.
    fn start(&self) -> (u8, String) {
        let host = Host {
            store_clock: store_clock(),
            wait: Box::new(|_| Woke::Done),
            wake: Arc::new(|| {}),
            stops: quiet(),
            fns: fns(),
            read_deadline: READ_DEADLINE,
            read_wait: Box::new(tod_reference_reader::Ended::within),
        };
        let references = References {
            key: None,
            chain: None,
            anchor: None,
        };
        let words: Vec<OsString> = LINE.iter().map(OsString::from).collect();
        let status = entry(words, &self.dir, host, references, Path::new("/bin/false"));
        (status, self.health())
    }

    /// The service's loop over the root with the fixed peer, from a health file that reads `healthy`, until
    /// the fourth idle wait. Returns the loop's status, the health file's line, the health document that the
    /// loop posted last, the stored events and
    /// whether a store's handle holds a fault at the end.
    fn serve(&self) -> Served {
        let opened = self.open();
        let fixed = Fixed::default();
        let ports = self.ports(&opened, &fixed);
        let stepper = Stepper::new(ports.clone(), fixed.runner.clone()).expect("a stepper");
        let producer = IntakeSpool::open(&self.layout.data().join(SPOOL));
        let producer = Arc::new(producer.expect("a producer's handle on the spool"));
        let faults = Faults::of(&opened, &producer);
        let words = LINE.iter().map(OsString::from);
        let region = args::parse(words).expect("the service's line");
        let region = region.region().clone();
        let mut health = HealthFile::new(&self.layout, region, ports.clock.clone(), quiet());
        health.write(Status::Starting).expect("write starting");
        health.write(Status::Healthy).expect("write healthy");
        let waits = AtomicUsize::new(0);
        let wait = Box::new(move |_: Duration| {
            if waits.fetch_add(1, Ordering::SeqCst) < 3 {
                Woke::Again
            } else {
                Woke::Done
            }
        });
        let counts: Refused = Box::new(GateCounts::default);
        let board = Board::new(&stepper, &health, opened.spool.clone(), counts);
        board.post(&stepper, &health);
        let status = run(stepper, &faults, wait, &quiet(), &mut health, &board);
        let document = String::from_utf8_lossy(&board.shown.bytes()).into_owned();
        let rows = opened.records.scan(RecordKind::Event);
        let event = |row: tod_core::ports::record_store::Versioned| match row.into_record() {
            Record::Event(event) => event,
            other => panic!("{other:?} under an event key"),
        };
        let events = rows.map(|rows| rows.into_iter().map(event).collect());
        Served {
            status,
            health: self.health(),
            document,
            events: events.unwrap_or_default(),
            faulted: faults.any(),
            opened,
        }
    }
}

struct Served {
    status: u8,
    health: String,
    /// The document that the loop posted last for the health endpoint.
    document: String,
    events: Vec<Event>,
    faulted: bool,
    opened: Opened,
}

impl Served {
    fn handled(&self) -> bool {
        matches!(&self.events[..], [event] if event.status == EventStatus::Handled)
    }

    /// The compartment and the hash of the one event's payload.
    fn payload(&self) -> (CompartmentId, ContentHash) {
        (self.events[0].compartment, self.events[0].payload_hash)
    }
}

/// One statement through the engine on a store's closed file, with the file's log emptied behind it. Returns
/// the count of rows it changed.
fn change(file: &Path, sql: &str) -> usize {
    let connection = Connection::open(file).expect("open the store's file");
    let changed = connection.execute(sql, []);
    let changed = changed.expect("change the store's file");
    let busy: i64 = connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .expect("empty the file's log");
    assert_eq!(busy, 0, "the checkpoint ran to its end");
    changed
}

/// The page size that the file's header names.
fn page_size(file: &Path) -> usize {
    let mut header = [0_u8; 18];
    let read = fs::File::open(file).and_then(|mut file| file.read_exact(&mut header));
    read.expect("read the file's header");
    match u16::from_be_bytes([header[16], header[17]]) {
        1 => 65_536,
        size => usize::from(size),
    }
}

/// Writes zeros over the whole page `index` of the file, counted from 0.
fn zero_page(file: &Path, index: usize) {
    let size = page_size(file);
    let open = fs::OpenOptions::new().write(true).open(file);
    let mut file = open.expect("open the store's file for a write");
    let at = u64::try_from(index * size).expect("an offset inside the file");
    file.seek(SeekFrom::Start(at)).expect("seek to the page");
    file.write_all(&vec![0_u8; size]).expect("write the zeros");
    file.sync_all().expect("sync the file");
}

/// The first page that holds nothing but `letter` behind its first four bytes: an overflow page of a payload
/// of that letter, whose first four bytes name the next page of its chain.
fn overflow_page(file: &Path, letter: u8) -> usize {
    let size = page_size(file);
    let bytes = fs::read(file).expect("read the store's file");
    let whole = |page: &&[u8]| page.len() == size && page[4..].iter().all(|byte| *byte == letter);
    let found = bytes.chunks(size).position(|page| whole(&page));
    found.expect("a page of the payload's letters")
}

/// One operator's word over the root's data directory: its status, its output and its error text.
fn word(root: &Root, word: &str) -> (Option<i32>, String, String) {
    let mut command = Command::new(TOD);
    command.arg(word).arg(root.layout.data());
    let output = command.output().expect("start tod");
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

const STORES: &str = "\"status\":\"unhealthy\",\"reason\":\"stores\"";
const LISTENER: &str = "\"status\":\"unhealthy\",\"reason\":\"listener\"";
const HEALTHY: &str = "\"status\":\"healthy\",\"reason\":null";

// The place: a start's reads.

/// The control of the six cases behind it: over a whole root the start's reads of the stores pass, and the
/// start ends at the listener, for which the case names no key.
#[test]
fn a_start_over_a_whole_root_passes_its_reads_of_the_stores() {
    let root = Root::made("made-start-whole");
    let (status, health) = root.start();
    assert_eq!(status, 1);
    assert!(health.contains(LISTENER), "{health}");
}

/// A start over a root with one change planted in a store's file ends with status 1 and `unhealthy` with
/// `stores`.
fn a_start_ends_with_stores(name: &str, plant: impl FnOnce(&Root)) {
    let root = Root::made(name);
    plant(&root);
    let (status, health) = root.start();
    assert_eq!(status, 1);
    assert!(health.contains(STORES), "{health}");
}

const QUIET: &str = "\"state\":\"quiet\"";
const UNREADABLE: &str = "\"state\":\"unreadable\"";
const NONE_PENDING: &str = "\"pending\":0";

/// Whether the health document holds each of `members`; a document that lacks one fails the case with its
/// text.
fn reads(document: &str, members: &[&str]) -> bool {
    let missing: Vec<&&str> = members
        .iter()
        .filter(|member| !document.contains(**member))
        .collect();
    assert!(missing.is_empty(), "{document} lacks {missing:?}");
    true
}

const CURSOR: &str = "kind = (SELECT max(kind) FROM record)";

/// Removes the row of the source's cursor, the record of the greatest kind in a root that holds its scope and
/// its cursor alone.
fn remove_the_cursor(root: &Root) {
    let removed = change(
        &root.records_file(),
        &format!("DELETE FROM record WHERE {CURSOR}"),
    );
    assert_eq!(removed, 1);
}

fn damage_the_cursors_body(root: &Root) {
    let sql = format!("UPDATE record SET body = x'00' WHERE {CURSOR}");
    assert_eq!(change(&root.records_file(), &sql), 1);
}

#[test]
fn a_start_over_a_root_whose_empty_payload_is_absent_ends_with_stores() {
    a_start_ends_with_stores("made-start-payload-absent", |root| {
        assert_eq!(change(&root.compartment_file(), "DELETE FROM blob"), 1);
    });
}

#[test]
fn a_start_over_a_root_whose_empty_payload_holds_other_bytes_ends_with_stores() {
    a_start_ends_with_stores("made-start-payload-changed", |root| {
        let sql = "UPDATE blob SET data = x'00'";
        assert_eq!(change(&root.compartment_file(), sql), 1);
    });
}

#[test]
fn a_start_over_a_compartment_whose_first_page_holds_zeros_ends_with_stores() {
    a_start_ends_with_stores("made-start-compartment-zeros", |root| {
        zero_page(&root.compartment_file(), 0);
    });
}

#[test]
fn a_start_over_a_root_whose_cursor_is_absent_ends_with_stores() {
    a_start_ends_with_stores("made-start-cursor-absent", remove_the_cursor);
}

#[test]
fn a_start_over_a_cursor_whose_body_is_damaged_ends_with_stores() {
    a_start_ends_with_stores("made-start-cursor-damaged", damage_the_cursors_body);
}

#[test]
fn a_start_over_a_record_store_whose_first_page_holds_zeros_ends_with_stores() {
    a_start_ends_with_stores("made-start-records-zeros", |root| {
        zero_page(&root.records_file(), 0);
    });
}

// The place: a run's event, over the file adapters and the service's loop.

const LETTERS: usize = 16_000;

/// A root whose one event stands pending with a payload of 16,000 letters, which the compartment's file
/// keeps on overflow pages.
fn a_root_with_a_pending_event(name: &str) -> Root {
    let root = Root::made(name);
    root.take_in(&[b'b'; LETTERS]);
    root
}

fn remove_the_payload(root: &Root) {
    let sql = format!("DELETE FROM blob WHERE length(data) = {LETTERS}");
    assert_eq!(change(&root.compartment_file(), &sql), 1);
}

fn change_the_payload(root: &Root) {
    let sql = format!("UPDATE blob SET data = zeroblob({LETTERS}) WHERE length(data) = {LETTERS}");
    assert_eq!(change(&root.compartment_file(), &sql), 1);
}

/// Writes zeros over one overflow page of the payload, so that the page names no next page of its chain.
fn damage_the_payload(root: &Root) {
    let file = root.compartment_file();
    assert_eq!(change(&file, "DELETE FROM blob WHERE 0"), 0);
    zero_page(&file, overflow_page(&file, b'b'));
}

/// The control of the cases behind it.
#[test]
fn the_loop_finishes_a_pending_event_over_a_whole_root() {
    let root = a_root_with_a_pending_event("made-loop-whole");
    let served = root.serve();
    assert_eq!(served.status, 0);
    assert!(served.health.contains(HEALTHY), "{}", served.health);
    assert!(reads(&served.document, &[HEALTHY, QUIET, NONE_PENDING]));
    assert!(served.handled(), "{:?}", served.events);
    assert!(!served.faulted);
    let (compartment, hash) = served.payload();
    let read = served.opened.blobs.get(compartment, &hash);
    assert_eq!(
        read.map(|bytes| bytes.map(|bytes| bytes.len())),
        Ok(Some(LETTERS))
    );
}

/// The loop over a root whose pending event's payload `plant` changed, then one read of that payload by its
/// key through the loop's own handle: what the read answers, and whether the handle holds a fault behind it.
type ReadBehind = (Result<Option<usize>, PortErrorKind>, bool);

fn served_over(name: &str, plant: fn(&Root)) -> (Served, ReadBehind) {
    let root = a_root_with_a_pending_event(name);
    plant(&root);
    let served = root.serve();
    let (compartment, hash) = served.payload();
    let read = served.opened.blobs.get(compartment, &hash);
    let read = read.map(|bytes| bytes.map(|bytes| bytes.len()));
    let read = read.map_err(|error| error.kind());
    let faulted = served.opened.blobs.fault().is_some();
    (served, (read, faulted))
}

/// What a reader of the event's payload would meet, measured behind the loop: `None` and no fault.
#[test]
fn a_read_of_an_absent_payload_answers_none_and_sets_no_fault() {
    let (_, behind) = served_over("made-read-absent", remove_the_payload);
    assert_eq!(behind, (Ok(None), false));
}

/// What a reader would meet: `Refused`, the adapter's answer for bytes that do not match their hash, and no
/// fault.
#[test]
fn a_read_of_a_payload_of_other_bytes_answers_refused_and_sets_no_fault() {
    let (_, behind) = served_over("made-read-changed", change_the_payload);
    assert_eq!(behind, (Err(PortErrorKind::Refused), false));
}

/// What a reader would meet: `Unavailable` with the handle's fault set, which ends the service's loop with
/// `stores` behind its next step.
#[test]
fn a_read_of_a_payload_with_a_page_of_zeros_answers_unavailable_and_sets_the_fault() {
    let (_, behind) = served_over("made-read-damaged", damage_the_payload);
    assert_eq!(behind, (Err(PortErrorKind::Unavailable), true));
}

fn told(served: &Served) -> bool {
    !served.handled() || served.status != 0
}

#[test]
fn the_loop_leaves_unhandled_an_event_whose_payload_is_absent() {
    let (served, _) = served_over("made-loop-absent", remove_the_payload);
    let Served { status, health, .. } = &served;
    assert!(told(&served), "status {status}, {health}");
}

#[test]
fn the_loop_leaves_unhandled_an_event_whose_payload_holds_other_bytes() {
    let (served, _) = served_over("made-loop-changed", change_the_payload);
    let Served { status, health, .. } = &served;
    assert!(told(&served), "status {status}, {health}");
}

#[test]
fn the_loop_leaves_unhandled_an_event_whose_payload_has_a_page_of_zeros() {
    let (served, _) = served_over("made-loop-damaged", damage_the_payload);
    let Served { status, health, .. } = &served;
    assert!(told(&served), "status {status}, {health}");
}

// The place: the operator's words.

#[test]
fn the_status_word_over_a_whole_root_prints_its_one_source() {
    let root = Root::made("made-word-whole");
    let (status, out, err) = word(&root, "status");
    assert_eq!((status, err.as_str()), (Some(0), ""));
    assert!(out.contains(setup::SOURCE), "{out}");
}

/// The store path between `head` and `reason` varies with the test root.
fn refused(err: &str, name: &str, reason: &str) -> bool {
    let head = format!("tod {name}: the stores did not open: stores: ");
    err.starts_with(&head) && err.ends_with(&format!(": {reason}\n")) && err.lines().count() == 1
}

const ONE_CURSOR: &str = "the store holds another count of source cursors than one";

#[test]
fn the_status_word_over_a_root_whose_cursor_is_absent_exits_1_with_the_stores_reason() {
    let root = Root::made("made-word-cursor-absent");
    remove_the_cursor(&root);
    let (status, out, err) = word(&root, "status");
    assert_eq!((status, out.as_str()), (Some(1), ""));
    assert!(refused(&err, "status", ONE_CURSOR), "{err}");
}

#[test]
fn the_status_word_over_a_cursor_whose_body_is_damaged_exits_1_with_the_stores_reason() {
    let root = Root::made("made-word-cursor-damaged");
    damage_the_cursors_body(&root);
    let (status, out, err) = word(&root, "status");
    assert_eq!((status, out.as_str()), (Some(1), ""));
    assert!(refused(&err, "status", ONE_CURSOR), "{err}");
}

/// When an event's payload reads absent, the loop leaves the event pending and the health document counts it.
#[test]
fn the_health_document_reads_healthy_and_busy_behind_an_event_whose_payload_is_absent() {
    let (served, _) = served_over("made-document-absent", remove_the_payload);
    let members = [HEALTHY, "\"state\":\"busy\"", "\"pending\":1"];
    assert!(reads(&served.document, &members));
}

#[test]
fn each_word_over_a_record_store_whose_first_page_holds_zeros_exits_1_with_one_line() {
    let root = Root::made("made-word-records-zeros");
    zero_page(&root.records_file(), 0);
    let reason = "the record store's adapter refused the store: \
                  the store file is damaged or is no database (extended code 26)";
    let (status, out, err) = word(&root, "status");
    assert_eq!((status, out.as_str()), (Some(1), ""));
    assert!(refused(&err, "status", reason), "{err}");
    for name in ["pause", "resume"] {
        let said = word(&root, name);
        let line = format!("tod {name}: the stores did not open: {reason}\n");
        assert_eq!(said, (Some(1), String::new(), line));
    }
}

/// The status word reads no payload: over a root whose pending event's payload is gone it exits 0 and prints
/// the source with its one pending event.
#[test]
fn the_status_word_over_a_root_whose_events_payload_is_absent_exits_0() {
    let root = a_root_with_a_pending_event("made-word-payload-absent");
    remove_the_payload(&root);
    let (status, out, err) = word(&root, "status");
    assert_eq!((status, err.as_str()), (Some(0), ""));
    assert!(out.contains(setup::SOURCE), "{out}");
}

// The place: the take-in, over the spool's file.

impl Root {
    fn spool_file(&self) -> PathBuf {
        let spool = self.layout.data().join(SPOOL);
        spool.join(tod_intake_spool::FILE_NAME)
    }

    /// Appends one delivery of 16,000 letters to the spool and closes the stores with no take-in.
    fn append(&self) {
        let opened = self.open();
        let key = DeliveryKey::new("d1").expect("a delivery key");
        let kind = EventKind::new("feed.mail").expect("an event kind");
        let arrival = Arrival::new(key, kind, Vec::new(), vec![b'b'; LETTERS]);
        let appended = opened.spool.append(&source(), &arrival);
        appended.expect("the spool takes the delivery");
    }
}

/// Told by a health line and by the source's state: the loop over a spool whose unread delivery `plant`
/// changed ends with status 1 and `stores`, stores no event, and leaves the failed read on the cursor, which
/// the status word prints as `unreadable`.
fn the_loop_over_a_spool_ends_with_stores(name: &str, plant: fn(&Path)) {
    let root = Root::made(name);
    root.append();
    plant(&root.spool_file());
    let served = root.serve();
    assert_eq!(served.status, 1);
    assert!(served.health.contains(STORES), "{}", served.health);
    assert!(reads(&served.document, &[STORES, UNREADABLE]));
    assert!(served.events.is_empty(), "{:?}", served.events);
    assert!(served.opened.spool.is_dead());
    drop(served);
    let (status, out, err) = word(&root, "status");
    assert_eq!((status, err.as_str()), (Some(0), ""));
    assert!(out.contains("state=unreadable"), "{out}");
    assert!(out.contains("last_failure_kind=unavailable"), "{out}");
}

#[test]
fn the_loop_over_a_delivery_with_a_page_of_zeros_ends_with_stores() {
    the_loop_over_a_spool_ends_with_stores("made-spool-damaged", |file| {
        assert_eq!(change(file, "DELETE FROM delivery WHERE 0"), 0);
        zero_page(file, overflow_page(file, b'b'));
    });
}

#[test]
fn the_loop_over_a_spool_whose_one_delivery_is_absent_ends_with_stores() {
    the_loop_over_a_spool_ends_with_stores("made-spool-absent", |file| {
        assert_eq!(change(file, "DELETE FROM delivery"), 1);
    });
}

// A store out of reach: another connection holds its file.

/// A connection of another holder in the engine's exclusive locking mode, with the file's lock taken.
fn holder(file: &Path) -> Connection {
    let connection = Connection::open(file).expect("open the store's file");
    let mode: String = connection
        .query_row("PRAGMA locking_mode = EXCLUSIVE", [], |row| row.get(0))
        .expect("set the locking mode");
    assert_eq!(mode, "exclusive");
    let taken = connection.execute_batch("BEGIN IMMEDIATE; COMMIT;");
    taken.expect("take the file's lock");
    connection
}

/// Told to a start and to the operator, each behind the engine's busy timeout of five seconds: a start beside
/// a holder of the record store ends with status 1 and `stores`, and the status word exits 1 with one line.
#[test]
fn a_start_and_a_word_beside_a_holder_of_the_record_store_each_answer_status_1() {
    let root = Root::made("made-held-records");
    let held = holder(&root.records_file());
    let (status, health) = root.start();
    assert_eq!(status, 1);
    assert!(health.contains(STORES), "{health}");
    let (status, out, err) = word(&root, "status");
    let reason = "the record store's adapter refused the store: \
                  set synchronous to FULL failed: busy error, code 5";
    assert_eq!((status, out.as_str()), (Some(1), ""));
    assert!(refused(&err, "status", reason), "{err}");
    drop(held);
}

#[test]
fn a_start_and_a_word_beside_a_holder_of_the_compartment_each_answer_status_1() {
    let root = Root::made("made-held-compartment");
    let held = holder(&root.compartment_file());
    let (status, health) = root.start();
    assert_eq!(status, 1);
    assert!(health.contains(STORES), "{health}");
    let (status, out, err) = word(&root, "status");
    let reason = "the blob of no bytes does not read back: unavailable: the compartment's file: \
                  set the synchronous level failed: busy error, code 5";
    assert_eq!((status, out.as_str()), (Some(1), ""));
    assert!(refused(&err, "status", reason), "{err}");
    drop(held);
}

// The place: the take-in's read of the event of a delivery's key, over the file adapters.

/// With file-backed stores, intake counts a repeated delivery as a duplicate and restores the stored event's
/// missing payload.
#[test]
fn a_repeat_of_a_delivery_over_a_made_root_brings_its_lost_payload_back() {
    let root = a_root_with_a_pending_event("made-repeat");
    remove_the_payload(&root);
    let opened = root.open();
    let key = DeliveryKey::new("d1").expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    let arrival = Arrival::new(key, kind, Vec::new(), vec![b'b'; LETTERS]);
    let appended = opened.spool.append(&source(), &arrival);
    appended.expect("the spool takes the repeat");
    let ports = root.ports(&opened, &Fixed::default());
    let at = Timestamp::from_millis(1);
    let worker = WorkerId::mint(at, 3).expect("an id time inside the range");
    let took = Kernel::new(ports, worker).intake(&source(), 8);
    let took = took.expect("the repeat's take-in");
    let compartment = opened.records.get(&Key::SourceCursor(source()));
    let Ok(Some(Record::SourceCursor(cursor))) =
        compartment.map(|row| row.map(|row| row.into_record()))
    else {
        panic!("no cursor at the source's key");
    };
    let hash = ContentHash::of(&[b'b'; LETTERS]);
    let read = opened.blobs.get(cursor.compartment, &hash);
    let whole = Ok(Some(vec![b'b'; LETTERS]));
    assert_eq!((took.stored.len(), took.duplicates, read), (0, 1, whole));
}

// The place: the take-in and the worker's first reads, over the record store's file and the service's loop.

/// Told by a health line: the loop's first read of a row whose body is damaged sets the record store's fault,
/// and the loop ends with status 1 and `stores` in the health file and in the health document, whose source
/// reads `state`.
fn the_loop_over_a_damaged_row_ends_with_stores(root: &Root, row: &str, state: &str) {
    let sql = format!("UPDATE record SET body = x'00' WHERE {row}");
    assert_eq!(change(&root.records_file(), &sql), 1);
    let served = root.serve();
    assert_eq!(served.status, 1);
    assert!(served.health.contains(STORES), "{}", served.health);
    assert!(reads(&served.document, &[STORES, state]));
    assert!(served.opened.records.fault().is_some());
}

#[test]
fn the_loop_over_a_cursor_whose_body_is_damaged_ends_with_stores() {
    let root = Root::made("made-loop-cursor-damaged");
    the_loop_over_a_damaged_row_ends_with_stores(&root, CURSOR, UNREADABLE);
}

/// The document's figures read on behind the fault: the source stands `busy` with its one pending event.
#[test]
fn the_loop_over_a_pending_event_whose_body_is_damaged_ends_with_stores() {
    let root = a_root_with_a_pending_event("made-loop-event-damaged");
    let row = "pending_source IS NOT NULL";
    the_loop_over_a_damaged_row_ends_with_stores(&root, row, "\"state\":\"busy\"");
}

/// No line tells it: over a root whose pending event's row is gone the loop finds no work, ends 0 and reads
/// healthy. The event's payload stands in the compartment's file, and the spool holds no delivery to read
/// again.
#[test]
fn the_loop_over_a_root_whose_pending_event_is_absent_idles_healthy() {
    let root = a_root_with_a_pending_event("made-loop-event-absent");
    let removed = change(
        &root.records_file(),
        "DELETE FROM record WHERE pending_source IS NOT NULL",
    );
    assert_eq!(removed, 1);
    let served = root.serve();
    assert_eq!(served.status, 0);
    assert!(served.health.contains(HEALTHY), "{}", served.health);
    assert!(reads(&served.document, &[HEALTHY, QUIET, NONE_PENDING]));
    assert!(served.events.is_empty());
    assert!(!served.faulted);
    let hash = ContentHash::of(&[b'b'; LETTERS]);
    drop(served);
    let payloads: i64 = Connection::open(root.compartment_file())
        .and_then(|file| {
            file.query_row(
                "SELECT count(*) FROM blob WHERE hash = ?1",
                [&hash.as_bytes()[..]],
                |row| row.get(0),
            )
        })
        .expect("count the payload's rows");
    assert_eq!(payloads, 1);
    let (status, out, err) = word(&root, "status");
    assert_eq!((status, err.as_str()), (Some(0), ""));
    assert!(out.contains("state=quiet"), "{out}");
    assert!(out.contains("pending=0"), "{out}");
}

// The place: the take-in's settle of a wait by a completion, over the file adapters and the service's loop.

/// A root whose one task is parked on an open wait, with the wait's completion event pending and unbound and
/// its payload of 16,000 letters in the compartment's file.
fn a_root_with_a_pending_completion(name: &str) -> (Root, CorrelationId) {
    let root = Root::made(name);
    let opened = root.open();
    let ports = root.ports(&opened, &Fixed::default());
    let at = Timestamp::from_millis(1);
    let worker = WorkerId::mint(at, 2).expect("an id time inside the range");
    let kernel = Kernel::new(ports, worker);
    let kind = EventKind::new("feed.mail").expect("an event kind");
    let delivery = |key: &str, payload: Vec<u8>| {
        let key = DeliveryKey::new(key).expect("a delivery key");
        Arrival::new(key, kind.clone(), Vec::new(), payload)
    };
    let first = delivery("d0", b"a".to_vec());
    opened.spool.append(&source(), &first).expect("the spool");
    let took = kernel.intake(&source(), 8).expect("the take-in");
    let bound = kernel.bind(took.stored[0]).expect("the bind");
    let task = bound.expect("a new task");
    let lease = kernel.claim(task).expect("the claim");
    let now = opened.records.now().expect("the store's clock");
    let job = CorrelationId::mint(now, 9).expect("an id time inside the range");
    let deadline = Timestamp::from_millis(now.as_millis() + 600_000);
    let wait = WaitRequest::new(
        job,
        Trigger::CompletionEvent,
        deadline,
        CancelRule::WithTask,
    );
    assert_eq!(kernel.register_wait(&lease, wait), Ok(WaitState::Open));
    let context = kernel.wake_context(task).expect("the context");
    let park = Step::new(
        context.pending_events,
        Vec::new(),
        Vec::new(),
        StepEnd::Park,
    );
    kernel.commit_step(&lease, park).expect("the park");
    let done = delivery("d1", vec![b'b'; LETTERS]).with_correlation_id(job);
    opened.spool.append(&source(), &done).expect("the spool");
    let took = kernel.intake(&source(), 8).expect("the take-in");
    assert_eq!(took.stored.len(), 1);
    drop(kernel);
    drop(opened);
    (root, job)
}

/// The loop's status and health line, the wait's state and the completion's status behind the loop.
fn settled_by_the_loop(root: &Root, job: CorrelationId) -> (u8, String, WaitState, EventStatus) {
    let served = root.serve();
    let row = served.opened.records.get(&Key::Wait(job));
    let Ok(Some(Record::Wait(wait))) = row.map(|row| row.map(|row| row.into_record())) else {
        panic!("no wait at the job's key");
    };
    let mut events = served.events.clone();
    events.retain(|event| event.correlation_id == Some(job));
    assert_eq!(events.len(), 1);
    (
        served.status,
        served.health.clone(),
        wait.state,
        events[0].status,
    )
}

/// The control of the case behind it.
#[test]
fn the_loop_settles_a_wait_by_its_pending_completion_over_a_whole_root() {
    let (root, job) = a_root_with_a_pending_completion("made-completion-whole");
    let (status, health, wait, event) = settled_by_the_loop(&root, job);
    assert_eq!(status, 0);
    assert!(health.contains(HEALTHY), "{health}");
    assert_eq!((wait, event), (WaitState::Completed, EventStatus::Handled));
}

#[test]
fn the_loop_leaves_open_a_wait_whose_completions_payload_is_absent() {
    let (root, job) = a_root_with_a_pending_completion("made-completion-absent");
    remove_the_payload(&root);
    let (status, health, wait, event) = settled_by_the_loop(&root, job);
    let open = (wait, event) == (WaitState::Open, EventStatus::Pending);
    assert!(
        open || status != 0,
        "status {status}, {health}, {wait:?}, {event:?}"
    );
}

// The place: the take-in at a second delivery of a key, over the spool's and the stores' files.

fn mail(letter: u8) -> Arrival {
    let key = DeliveryKey::new("d1").expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), vec![letter; LETTERS])
}

fn kernel_over(ports: Ports) -> Kernel {
    let at = Timestamp::from_millis(1);
    let worker = WorkerId::mint(at, 3).expect("an id time inside the range");
    Kernel::new(ports, worker)
}

/// What the stores hold for the key `d1`: the letter of each stored event's payload, and whether the
/// compartment answers a payload of 16,000 letters `c`.
fn stored_for_the_key(opened: &Opened) -> (Vec<u8>, bool) {
    let rows = opened.records.scan(RecordKind::Event);
    let rows = rows.expect("the record store scans its events");
    let mut letters = Vec::new();
    let mut compartment = None;
    for row in rows {
        let Record::Event(event) = row.into_record() else {
            panic!("a row of another kind under an event key");
        };
        let read = opened.blobs.get(event.compartment, &event.payload_hash);
        let bytes = read
            .expect("the payload reads")
            .expect("the payload stands");
        assert_eq!(bytes.len(), LETTERS);
        letters.push(bytes[0]);
        compartment = Some(event.compartment);
    }
    let other = ContentHash::of(&[b'c'; LETTERS]);
    let compartment = compartment.expect("an event");
    let other = opened.blobs.get(compartment, &other);
    (
        letters,
        other.expect("the read of the other bytes").is_some(),
    )
}

/// A repeat with other bytes under the key of a stored event: the take-in counts one duplicate, stores no
/// event and no payload, acknowledges the repeat's position and leaves no failure on the cursor.
#[test]
fn a_repeat_with_other_bytes_is_acknowledged_as_a_duplicate_and_its_bytes_are_stored_nowhere() {
    let root = a_root_with_a_pending_event("made-repeat-other");
    let opened = root.open();
    let repeat = opened.spool.append(&source(), &mail(b'c'));
    let repeat = repeat.expect("the spool takes the repeat");
    let kernel = kernel_over(root.ports(&opened, &Fixed::default()));
    let took = kernel.intake(&source(), 8).expect("the repeat's take-in");
    assert_eq!((took.stored.len(), took.duplicates), (0, 1));
    assert_eq!(opened.spool.acked(&source()), Ok(repeat));
    assert_eq!(stored_for_the_key(&opened), (vec![b'b'], false));
    let health = kernel
        .intake_health(&source())
        .expect("the source's health");
    assert!(health.last_failure.is_none());
    drop(kernel);
    drop(opened);
    let (status, out, _) = word(&root, "status");
    assert_eq!(status, Some(0));
    assert!(out.contains("last_failure_kind=-"), "{out}");
}

/// Two deliveries of one key stand unacknowledged in the spool. One take-in stores the first one's bytes as
/// one event, counts the second a duplicate and acknowledges both positions.
#[test]
fn two_unacknowledged_deliveries_of_one_key_are_one_event_of_the_first_bytes() {
    let root = Root::made("made-repeat-pair");
    let opened = root.open();
    let first = opened.spool.append(&source(), &mail(b'b'));
    let first = first.expect("the spool takes the first delivery");
    let second = opened.spool.append(&source(), &mail(b'c'));
    let second = second.expect("the spool takes the second delivery");
    assert!(
        opened
            .spool
            .acked(&source())
            .expect("the acknowledged position")
            < first
    );
    let kernel = kernel_over(root.ports(&opened, &Fixed::default()));
    let took = kernel.intake(&source(), 8).expect("the take-in");
    assert_eq!((took.stored.len(), took.duplicates), (1, 1));
    assert_eq!(opened.spool.acked(&source()), Ok(second));
    assert_eq!(stored_for_the_key(&opened), (vec![b'b'], false));
}

/// The same pair taken in by chunks of one arrival: the first take-in stores the event and acknowledges the
/// first position, and the second counts the duplicate and acknowledges the second position.
#[test]
fn two_unacknowledged_deliveries_of_one_key_taken_in_one_at_a_time_are_one_event() {
    let root = Root::made("made-repeat-pair-chunks");
    let opened = root.open();
    let first = opened.spool.append(&source(), &mail(b'b'));
    let first = first.expect("the spool takes the first delivery");
    let second = opened.spool.append(&source(), &mail(b'c'));
    let second = second.expect("the spool takes the second delivery");
    let kernel = kernel_over(root.ports(&opened, &Fixed::default()));
    let took = kernel.intake(&source(), 1).expect("the first take-in");
    assert_eq!((took.stored.len(), took.duplicates), (1, 0));
    assert_eq!(opened.spool.acked(&source()), Ok(first));
    let took = kernel.intake(&source(), 1).expect("the second take-in");
    assert_eq!((took.stored.len(), took.duplicates), (0, 1));
    assert_eq!(opened.spool.acked(&source()), Ok(second));
    assert_eq!(stored_for_the_key(&opened), (vec![b'b'], false));
}

/// The spool behind a wrapper whose first acknowledgement answers a failure and reaches no spool.
struct LostAck {
    spool: Arc<IntakeSpool>,
    lost: AtomicUsize,
}

impl Intake for LostAck {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        self.spool.read(source, after, max)
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        if self.lost.fetch_add(1, Ordering::SeqCst) == 0 {
            let lost = "the case's spool loses this acknowledgement";
            return Err(PortError::new(PortErrorKind::Unavailable, lost));
        }
        self.spool.ack(source, through)
    }
}

/// A first delivery whose event is stored and whose acknowledgement failed, so that it stands
/// unacknowledged in the spool. Returns the root, its handles, the kernel and the first position.
fn a_stored_delivery_that_stands_unacknowledged(name: &str) -> (Root, Opened, Kernel, Position) {
    let root = Root::made(name);
    let opened = root.open();
    let first = opened.spool.append(&source(), &mail(b'b'));
    let first = first.expect("the spool takes the first delivery");
    let mut ports = root.ports(&opened, &Fixed::default());
    ports.intake = Arc::new(LostAck {
        spool: opened.spool.clone(),
        lost: AtomicUsize::new(0),
    });
    let kernel = kernel_over(ports);
    let took = kernel.intake(&source(), 8).expect("the first take-in");
    assert_eq!((took.stored.len(), took.duplicates), (1, 0));
    assert!(
        opened
            .spool
            .acked(&source())
            .expect("the acknowledged position")
            < first
    );
    (root, opened, kernel, first)
}

/// A repeat with other bytes arrives while the first delivery, whose event is stored, stands unacknowledged
/// in the spool: the take-in reads the repeat alone, counts it a duplicate and acknowledges both positions.
#[test]
fn a_repeat_beside_a_stored_and_unacknowledged_first_delivery_is_a_duplicate_and_both_are_acknowledged()
 {
    let (_root, opened, kernel, _) =
        a_stored_delivery_that_stands_unacknowledged("made-repeat-unacked");
    let repeat = opened.spool.append(&source(), &mail(b'c'));
    let repeat = repeat.expect("the spool takes the repeat");
    let took = kernel.intake(&source(), 8).expect("the repeat's take-in");
    assert_eq!((took.stored.len(), took.duplicates), (0, 1));
    assert_eq!(opened.spool.acked(&source()), Ok(repeat));
    assert_eq!(stored_for_the_key(&opened), (vec![b'b'], false));
}

/// With no repeat, the next take-in reads no arrival and acknowledges the stored delivery's position.
#[test]
fn an_empty_take_in_acknowledges_a_stored_delivery_whose_acknowledgement_failed() {
    let (_root, opened, kernel, first) =
        a_stored_delivery_that_stands_unacknowledged("made-lost-ack");
    let took = kernel.intake(&source(), 8).expect("the empty take-in");
    assert_eq!((took.stored.len(), took.duplicates), (0, 0));
    assert_eq!(opened.spool.acked(&source()), Ok(first));
    assert_eq!(stored_for_the_key(&opened), (vec![b'b'], false));
}

/// The service's loop over the unacknowledged pair: one event, handled; the health document counts two
/// accepted deliveries and none pending, and reads `healthy`.
#[test]
fn the_loop_over_two_unacknowledged_deliveries_of_one_key_handles_one_event_and_counts_two_accepted()
 {
    let root = Root::made("made-repeat-pair-loop");
    let opened = root.open();
    for letter in *b"bc" {
        let appended = opened.spool.append(&source(), &mail(letter));
        appended.expect("the spool takes the delivery");
    }
    drop(opened);
    let served = root.serve();
    assert_eq!(served.status, 0);
    assert!(served.health.contains(HEALTHY), "{}", served.health);
    assert!(served.handled(), "{:?}", served.events);
    let members = [HEALTHY, QUIET, NONE_PENDING, "\"accepted\":2"];
    assert!(reads(&served.document, &members), "{}", served.document);
    assert_eq!(stored_for_the_key(&served.opened), (vec![b'b'], false));
}

/// A repeat with other bytes behind a lost payload: the repeat is counted a duplicate and acknowledged, the
/// event's own payload stays absent, and the other bytes are stored nowhere.
#[test]
fn a_repeat_with_other_bytes_behind_a_lost_payload_is_a_duplicate_and_restores_nothing() {
    let root = a_root_with_a_pending_event("made-repeat-other-lost");
    remove_the_payload(&root);
    let opened = root.open();
    let repeat = opened.spool.append(&source(), &mail(b'c'));
    let repeat = repeat.expect("the spool takes the repeat");
    let kernel = kernel_over(root.ports(&opened, &Fixed::default()));
    let took = kernel.intake(&source(), 8).expect("the repeat's take-in");
    assert_eq!((took.stored.len(), took.duplicates), (0, 1));
    assert_eq!(opened.spool.acked(&source()), Ok(repeat));
    let rows = opened.records.scan(RecordKind::Event);
    let rows = rows.expect("the record store scans its events");
    let [row] = &rows[..] else {
        panic!("{} events for one key", rows.len());
    };
    let Record::Event(event) = row.record() else {
        panic!("a row of another kind under an event key");
    };
    assert_eq!(event.payload_hash, ContentHash::of(&[b'b'; LETTERS]));
    let first = opened.blobs.get(event.compartment, &event.payload_hash);
    let other = ContentHash::of(&[b'c'; LETTERS]);
    let other = opened.blobs.get(event.compartment, &other);
    assert_eq!((first, other), (Ok(None), Ok(None)));
}
