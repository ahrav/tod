use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{CommitError, Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryKey, DestinationId, EffectKind, EventKind, Operation,
    OperationId, Position, ScopeId, Serves, SourceId, Subject, SubjectId, SubjectKind, TaskId,
    Timestamp,
};
use tod_destination_file::FileDestination;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

const AT: u64 = 1_700_000_000_000;

static LONG: AtomicBool = AtomicBool::new(false);
/// The schedule of two handles that the store's name asked for: `reader`, `writer`, `plain` or none.
static VARIANT: Mutex<&'static str> = Mutex::new("");

fn variant() -> &'static str {
    *VARIANT.lock().expect("the variant's lock")
}

/// The script of a schedule of two handles. `fill` holds the log's frame counts ahead of the second handle's
/// open and at the checkpoint's bound, then a count of further puts, or is empty where `big` alone carries
/// the log past the engine's bound.
/// `reader` stops a read of the second handle while the checkpoint runs. `writer` stops the first handle
/// inside the checkpoint's copy while the second handle commits `ids[7]`. `plain` runs the same puts with
/// no stop. `process` is `reader` with the second handle in a process of its own. `opener` opens the second
/// handle ahead of the fill, stops its read, commits once more through
/// the first handle and then opens a third handle and puts through it, so that a checkpoint which a
/// handle's first use runs meets a reader's snapshot behind the log's end. `popener` is `opener` with the
/// reader in a process of its own, which opens behind the fill. `pwriter` is `writer` with the committing
/// handle in a process of its own. `prewriter` stops a second process inside its first write to a log,
/// which holds the engine's write lock, while the first handle commits. In `warm`, the second handle puts
/// once ahead of the `writer` schedule's stop, so its commit beside the copy follows its first use.
fn paired(fill: &[u32], big: Option<&'static str>, ids: [&'static str; 8]) -> Option<Vec<Op>> {
    use Op::{Busy, Create, Fill, Hold, Peer, PeerPut, Put, Puts, Release, Third};
    let kind = variant();
    if kind.is_empty() {
        return None;
    }
    if kind == "opener" {
        let mut script = vec![Create];
        script.extend(fill.is_empty().then_some(Put(ids[5])));
        script.push(Peer);
        script.push(fill.first().map_or(Put(ids[6]), |&frames| Fill(frames)));
        script.extend([Put(ids[0]), Hold, Put(ids[7]), Third, Release]);
        match (big, fill.get(1)) {
            (Some(id), _) => script.push(Put(id)),
            (None, Some(&frames)) => script.push(Fill(frames)),
            (None, None) => {}
        }
        script.extend(ids[1..5].iter().copied().map(Put));
        return Some(script);
    }
    let mut script = vec![Create];
    match fill.first() {
        Some(&frames) => script.push(Fill(frames)),
        None => script.extend([Put(ids[5]), Put(ids[6])]),
    }
    if kind == "popener" {
        script.extend([Op::HoldProcess(ids[0]), Put(ids[7]), Third, Release]);
        match (big, fill.get(1)) {
            (Some(id), _) => script.push(Put(id)),
            (None, Some(&frames)) => script.push(Fill(frames)),
            (None, None) => {}
        }
        script.extend(ids[1..5].iter().copied().map(Put));
        return Some(script);
    }
    if kind == "pwriter" {
        script.extend([Op::PeerProcess, Put(ids[0]), Busy(big), Op::PeerGo, Release]);
        script.extend(ids[1..5].iter().copied().map(Put));
        return Some(script);
    }
    if kind == "prewriter" {
        script.push(Op::RewriterProcess(ids[0]));
        script.extend(ids[1..5].iter().copied().map(Put));
        return Some(script);
    }
    script.push(Peer);
    if kind == "warm" {
        script.push(PeerPut(Box::leak(format!("{}8", ids[7]).into_boxed_str())));
    }
    script.push(Put(ids[0]));
    let grow = |script: &mut Vec<Op>| match (big, fill.get(1)) {
        (Some(id), _) => script.push(Put(id)),
        (None, Some(&frames)) => {
            script.push(Fill(frames));
            script.extend(fill.get(2).map(|&more| Puts(more)));
        }
        (None, None) => {}
    };
    if kind == "process" {
        // The second handle belongs to a process of its own, so this process opens none.
        script.truncate(script.len() - 2);
        script.push(Op::HoldProcess(ids[0]));
        grow(&mut script);
        script.push(Release);
        script.extend(ids[1..5].iter().copied().map(Put));
        return Some(script);
    }
    match kind {
        "reader" => {
            script.push(Hold);
            grow(&mut script);
            script.push(Release);
        }
        "writer" | "warm" => script.extend([Busy(big), PeerPut(ids[7]), Release]),
        _ => grow(&mut script),
    }
    script.extend(ids[1..5].iter().copied().map(Put));
    Some(script)
}

fn long(prefix: &str, count: usize, second: [&'static str; 2]) -> Option<Vec<Op>> {
    if !LONG.load(Ordering::SeqCst) {
        return None;
    }
    let puts = (1..=count).map(|at| Op::Put(Box::leak(format!("{prefix}{at}").into_boxed_str())));
    Some(
        std::iter::once(Op::Create)
            .chain(puts)
            .chain(second.map(Op::Put))
            .collect(),
    )
}

fn split(long: Option<Vec<Op>>, phase: &str) -> Option<Vec<Op>> {
    let mut script = long?;
    let late = script.split_off(script.len() - 2);
    if phase == "first" {
        return Some(script);
    }
    Some(std::iter::once(Op::Open).chain(late).collect())
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Create,
    Open,
    Close,
    Put(&'static str),
    /// Puts generated ids until the log holds at least this many frames.
    Fill(u32),
    /// Puts this many generated ids.
    Puts(u32),
    /// Puts generated ids while the id counter stands below this number.
    Records(u32),
    /// Puts this many ids of the form `u<n>` with n from 1 to 600 in turn. The record store reads such an id
    /// as a second put of record n at its stored version, which rewrites the row in place.
    Updates(u32),
    Narrow(u32),
    /// Opens a second handle on the store and reads once through it.
    Peer,
    /// A thread reads through the second handle and stops ahead of its first read of a store file.
    Hold,
    /// A thread puts through the first handle, the named id or generated ids, and stops ahead of its first
    /// write to a main file: the first write of a checkpoint's copy.
    Busy(Option<&'static str>),
    /// A thread rewrites records through the first handle, with ids `u1` to `u600` in turn, and stops as
    /// `Busy` does.
    BusyRewrites,
    /// Puts through the second handle.
    PeerPut(&'static str),
    /// Opens a third handle on the store and puts one generated id through it.
    Third,
    /// Starts a second process that opens the store and reads once, puts this id through the first handle,
    /// and lets the second process read again, which the library stops ahead of its first read of a store
    /// file.
    HoldProcess(&'static str),
    /// Reads once through the first handle.
    Peek,
    /// Starts a second process that opens the store, puts one id of its own and waits.
    PeerProcess,
    /// Lets the second process put a second id of its own, and waits for that process's end.
    PeerGo,
    /// Starts a second process whose first use of the store stops ahead of its first write to a log, with
    /// the engine's write lock held. A thread puts this id through the first handle meanwhile, and the
    /// second process goes on 300 milliseconds later.
    RewriterProcess(&'static str),
    /// Lets the stopped thread go on and waits for its end.
    Release,
}

trait Store: Sized + Send + Sync + 'static {
    /// The prefix of a generated id.
    const FILL: &'static str;
    /// The store's page size in bytes, by which the log's length gives its frame count.
    const PAGE: u64;
    /// One read through the handle.
    fn peek(&self);
    fn create(dir: &Path) -> Result<(Self, String), String>;
    fn open(dir: &Path) -> Result<(Self, String), String>;
    fn put(&self, id: &str) -> Result<String, String>;
    fn present(&self, id: &str, detail: &str) -> bool;
    fn script(phase: &str) -> Vec<Op>;
    const PROBE: &'static str;
    /// `page` returns the page size in bytes for frames in `log`.
    fn page(_log: &Path) -> u64 {
        Self::PAGE
    }
}

/// The rewriting schedules use an id counter target of 700 to cover the rewritten ids 1 to 600 and 650.
const REWRITTEN: u32 = 700;

struct Records(SqliteStore);

fn subject(draw: u128) -> Record {
    let at = Timestamp::from_millis(AT);
    let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
}

fn number(id: &str) -> u128 {
    let digits: String = id.chars().filter(char::is_ascii_digit).collect();
    digits.parse().expect("an id that ends in a number")
}

impl Records {
    fn admitted(
        opened: Result<SqliteStore, tod_store_sqlite::OpenError>,
    ) -> Result<(Self, String), String> {
        let store = opened.map_err(|error| format!("{error:?}"))?;
        let fault = store
            .fault()
            .map_or_else(String::new, |fault| format!("handle quarantined: {fault}"));
        Ok((Self(store), fault))
    }
}

impl Store for Records {
    const PROBE: &'static str = "r900";
    const FILL: &'static str = "r";
    const PAGE: u64 = 4096;

    /// Bytes 8 to 11 of a log's header hold the page size of its frames. `page` returns `PAGE` for a log
    /// shorter than 12 bytes or with a page size of 0.
    fn page(log: &Path) -> u64 {
        let mut head = [0; 12];
        let read = fs::File::open(log).and_then(|mut file| file.read_exact(&mut head));
        let size = u64::from(u32::from_be_bytes([head[8], head[9], head[10], head[11]]));
        if read.is_ok() && size != 0 {
            size
        } else {
            Self::PAGE
        }
    }

    fn peek(&self) {
        let _ = self.0.get(&subject(1).key());
    }

    fn create(dir: &Path) -> Result<(Self, String), String> {
        let clock = Arc::new(tod_store_sqlite::system_clock);
        Self::admitted(SqliteStore::create(&dir.join("records"), clock))
    }

    fn open(dir: &Path) -> Result<(Self, String), String> {
        let clock = Arc::new(tod_store_sqlite::system_clock);
        if variant() == "adopted" {
            // The workload opens the store file itself and hands the connection to the store.
            let file = dir.join("records").join("store.db");
            let connection =
                rusqlite::Connection::open(file).map_err(|error| format!("{error:?}"))?;
            return Self::admitted(SqliteStore::from_connection(connection, clock));
        }
        Self::admitted(SqliteStore::open(&dir.join("records"), clock))
    }

    fn put(&self, id: &str) -> Result<String, String> {
        if id.starts_with('m') {
            // One commit of 64 records, the transaction bound, which writes many pages of the store file.
            let mut transaction = Transaction::new();
            for at in 0..64 {
                transaction = transaction.put(subject(number(id) * 1_000_000 + at), Expect::Absent);
            }
            let done = self.0.commit(transaction);
            // When `retry` meets `CommitError::Conflict`, it returns `repeat` only if the store reports
            // no fault and reads back all 64 records.
            if variant() == "retry"
                && matches!(done, Err(CommitError::Conflict(_)))
                && self.0.fault().is_none()
                && self.present(id, "")
            {
                return Ok("repeat".to_owned());
            }
            return done
                .map(|()| String::new())
                .map_err(|error| format!("{error:?}"));
        }
        let record = subject(number(id));
        let expect = if id.starts_with('u') {
            match self.0.get(&record.key()) {
                Ok(Some(held)) => Expect::Version(held.version()),
                found => return Err(format!("read the record to rewrite: {found:?}")),
            }
        } else {
            Expect::Absent
        };
        let transaction = Transaction::new().put(record.clone(), expect);
        let stored = || match self.0.get(&record.key()) {
            // A rewrite is acknowledged with the version it stored, which the check reads back.
            Ok(Some(held)) if id.starts_with('u') => held.version().to_string(),
            _ => String::new(),
        };
        self.0
            .commit(transaction)
            .map(|()| stored())
            .map_err(|error| {
                let fault = self
                    .0
                    .fault()
                    .map_or_else(String::new, |fault| format!(" ({fault})"));
                format!("{error:?}{fault}")
            })
    }

    fn present(&self, id: &str, detail: &str) -> bool {
        let held = |record: Record, least: u64| {
            let found = self.0.get(&record.key());
            matches!(found, Ok(Some(held)) if held.version() >= least && *held.record() == record)
        };
        if id.starts_with('m') {
            return (0..64).all(|at| held(subject(number(id) * 1_000_000 + at), 0));
        }
        held(subject(number(id)), detail.parse().unwrap_or(0))
    }

    fn script(phase: &str) -> Vec<Op> {
        use Op::{Close, Create, Open, Put};
        if let Some(script) = split(long("r", 740, ["r1001", "r1002"]), phase) {
            return script;
        }
        if variant() == "whole" {
            // Every sync passes. The first process ends with its handle open, so a log of several
            // megabytes stands whole on the device when the second process opens the store.
            return if phase == "first" {
                vec![Create, Op::Fill(900)]
            } else {
                vec![Open, Put("r7001"), Put("r7002")]
            };
        }
        if matches!(variant(), "serve" | "servelong") && phase == "first" {
            let early = [Create, Put("r1"), Put("r2"), Put("m3"), Close, Open];
            let late = if variant() == "serve" {
                vec![Put("r4"), Put("m7"), Put("r5"), Put("m8"), Put("r6")]
            } else {
                vec![Put("r4"), Put("m7"), Put("r5"), Op::Fill(1000)]
            };
            return early.into_iter().chain(late).collect();
        }
        if variant() == "inplace" && phase == "first" {
            // The first automatic checkpoint grows the store file and syncs it. Every later commit rewrites
            // a record, so the checkpoint that the second handle's commit overtakes copies pages into
            // blocks the device already holds.
            let early = [
                Create,
                Op::Fill(1000),
                Op::Records(REWRITTEN),
                Op::Updates(1400),
                Op::Peer,
            ];
            let late = [
                Op::BusyRewrites,
                Op::PeerPut("u650"),
                Op::Release,
                Op::Updates(6),
            ];
            return early.into_iter().chain(late).collect();
        }
        if variant() == "inplain" && phase == "first" {
            let early = [
                Create,
                Op::Fill(1000),
                Op::Records(REWRITTEN),
                Op::Updates(1400),
                Op::Peer,
            ];
            let late = [Op::Updates(600), Op::PeerPut("u650"), Op::Updates(6)];
            return early.into_iter().chain(late).collect();
        }
        if matches!(variant(), "inreader" | "inprocess") && phase == "first" {
            // The reader remains paused while the writer cycles through `u1` to `u50` 14 times.
            let hold = if variant() == "inreader" {
                vec![Op::Peer, Op::Updates(1), Op::Hold]
            } else {
                vec![Op::HoldProcess("u650")]
            };
            let early = [
                Create,
                Op::Fill(1000),
                Op::Records(REWRITTEN),
                Op::Updates(1400),
            ];
            let late = [Op::Narrow(700), Op::Release, Op::Narrow(6)];
            return early.into_iter().chain(hold).chain(late).collect();
        }
        if variant() == "rewrite" && phase == "first" {
            // One handle. The first automatic checkpoint grows the store file and syncs it; the second
            // one, behind the rewrites, copies pages of records the first one wrote.
            return vec![
                Create,
                Op::Fill(1000),
                Op::Records(REWRITTEN),
                Op::Updates(1400),
            ];
        }
        if variant() == "restart" {
            // The second process carries the log to its checkpoint and commits again, which starts the
            // log anew.
            return if phase == "first" {
                vec![Create, Op::Fill(950)]
            } else {
                vec![
                    Open,
                    Op::Fill(1000),
                    Put("r5001"),
                    Put("r5002"),
                    Put("r5003"),
                ]
            };
        }
        if variant() == "torn" && phase == "first" {
            // The commit behind the second open writes many pages, so a log that holds its frames alone
            // is copied into the store file page by page.
            let early = [Create, Put("r1"), Put("r2"), Put("m3"), Close, Open];
            return early.into_iter().chain([Put("m7"), Put("r4")]).collect();
        }
        if variant() == "retry" {
            let early = [Create, Put("r1"), Put("r2"), Put("m3"), Close, Open];
            return if phase == "first" {
                early.into_iter().chain([Put("r4"), Put("m7")]).collect()
            } else {
                vec![Open, Put("m7"), Put("r101")]
            };
        }
        if variant() == "closer" {
            // The second process closes its handle, and the engine's checkpoint at that close copies the
            // six pages of m7's commit from the log into the store file.
            let early = [Create, Put("r1"), Put("r2"), Put("m3"), Close, Open];
            return if phase == "first" {
                early.into_iter().chain([Put("m7"), Put("r4")]).collect()
            } else {
                vec![Open, Put("r101"), Close]
            };
        }
        if matches!(variant(), "prefix" | "idle" | "onward") {
            // A commit of one page stands in the log ahead of m7's commit. In `prefix` the second process
            // puts once and closes. In `idle` it fills the log to the engine's checkpoint bound and ends
            // with its handle open. `onward` adds one put behind that checkpoint.
            let early = [Create, Put("r1"), Put("r2"), Put("m3"), Close, Open];
            return match (phase, variant()) {
                ("first", _) => {
                    let late = [Put("r4"), Put("m7"), Put("r5")];
                    early.into_iter().chain(late).collect()
                }
                (_, "idle") => vec![Open, Op::Fill(1000)],
                (_, "onward") => vec![Open, Op::Fill(1000), Put("r102")],
                _ => vec![Open, Put("r101"), Close],
            };
        }
        let ids = ["r5001", "r5002", "r5003", "r5004", "r5005", "", "", "r5009"];
        // `adopted` runs the plain workload, and each of its opens hands the store a connection.
        let plain = variant().is_empty() || variant() == "adopted";
        if let Some(script) = paired(&[950, 1000], None, ids).filter(|_| phase == "first" && !plain)
        {
            return script;
        }
        if phase == "first" {
            let (r1, r2, r3, r4, r5) = (Put("r1"), Put("r2"), Put("r3"), Put("r4"), Put("r5"));
            vec![Create, r1, r2, Close, Open, r3, r4, Close, Open, r5]
        } else if plain {
            vec![Open, Put("r101"), Put("r102")]
        } else {
            // The schedules of two handles generate r101 themselves.
            vec![Open, Put("r7001"), Put("r7002")]
        }
    }
}

struct Blobs(FsBlobStore);

fn compartment(id: &str) -> CompartmentId {
    let draw = number(id.split(':').next().unwrap_or(id));
    let scope =
        ScopeId::mint(Timestamp::from_millis(AT), draw).expect("an id time inside the id range");
    CompartmentId::of(scope)
}

fn payload(id: &str) -> Vec<u8> {
    let name = id.split(':').nth(1).unwrap_or(id);
    let len = if name.starts_with("big") {
        1_300_000
    } else if name.starts_with("mid") {
        500_000
    } else {
        3_000
    };
    let seed = number(name) as usize;
    (0..len)
        .map(|at| ((at * 31 + seed * 7) % 251) as u8)
        .collect()
}

impl Store for Blobs {
    const PROBE: &'static str = "c1:p900";
    const FILL: &'static str = "c1:p";
    const PAGE: u64 = 1024;

    fn peek(&self) {
        let id = "c1:p5006";
        let _ = self.0.get(compartment(id), &ContentHash::of(&payload(id)));
    }

    fn create(dir: &Path) -> Result<(Self, String), String> {
        let made = FsBlobStore::create(&dir.join("blobs"), Durability::Full);
        made.map(|store| (Self(store), String::new()))
            .map_err(|error| format!("{error:?}"))
    }

    fn open(dir: &Path) -> Result<(Self, String), String> {
        let opened = FsBlobStore::open(&dir.join("blobs"));
        opened
            .map(|store| (Self(store), String::new()))
            .map_err(|error| format!("{error:?}"))
    }

    fn put(&self, id: &str) -> Result<String, String> {
        let put = self.0.put(compartment(id), &payload(id));
        put.map(|_| String::new())
            .map_err(|error| format!("{error:?}"))
    }

    fn present(&self, id: &str, _detail: &str) -> bool {
        let bytes = payload(id);
        let found = self.0.get(compartment(id), &ContentHash::of(&bytes));
        matches!(found, Ok(Some(stored)) if stored == bytes)
    }

    fn script(phase: &str) -> Vec<Op> {
        use Op::{Close, Create, Open, Put};
        let ids = [
            "c1:p5001", "c1:p5002", "c1:p5003", "c1:p5004", "c1:p5005", "c1:p5006", "c1:p5007",
            "c1:p5009",
        ];
        if variant() == "restart" {
            return if phase == "first" {
                vec![Create, Put("c1:p5006"), Put("c1:p5007")]
            } else {
                let late = [Put("c1:p5001"), Put("c1:p5002"), Put("c1:p5003")];
                [Open, Put("c1:big5000")].into_iter().chain(late).collect()
            };
        }
        if variant() == "whole" {
            // Every sync passes. The fill and the large payload behind it give the compartment's log
            // more than two megabytes of frames, which stand whole on the device when the second
            // process opens the store.
            return if phase == "first" {
                vec![Create, Op::Fill(900), Put("c1:big5000")]
            } else {
                vec![Open, Put("c1:p7001"), Put("c1:p7002")]
            };
        }
        if matches!(variant(), "serve" | "serveturn") && phase == "first" {
            let early = [
                Create,
                Put("c1:p1"),
                Put("c1:p2"),
                Put("c2:p3"),
                Close,
                Open,
            ];
            // c1:big5 carries the log past 1,000 frames, the engine's automatic checkpoint bound, so the
            // commit of c1:p6 in `serveturn` starts the log anew.
            let grow = if variant() == "serve" {
                "c1:mid5"
            } else {
                "c1:big5"
            };
            let failed = [Put("c1:p4"), Put("c1:p1"), Put(grow), Put("c1:p6")];
            let late = [Put("c1:p8"), Put("c2:p9"), Put("c1:p10")];
            return early.into_iter().chain(failed).chain(late).collect();
        }
        if variant() == "servepick" && phase == "first" {
            let pick = std::env::var("SYNCFAULT_PICK").unwrap_or_else(|_| "c1:p201".to_owned());
            let pick: &'static str = Box::leak(pick.into_boxed_str());
            let fill = [Create, Op::Puts(150), Close, Open];
            let late = [Put("c1:p151"), Put(pick), Put("c1:p152"), Put("c2:p9")];
            return fill.into_iter().chain(late).collect();
        }
        if variant() == "getter" && phase != "first" {
            // The second process reads and closes, so its handle never reaches a first put.
            return vec![Open, Op::Peek, Close];
        }
        if variant() == "closer" && phase != "first" {
            // The second process puts once and closes, and the engine's checkpoint at that close copies
            // the compartment's log.
            return vec![Open, Put("c1:p101"), Close];
        }
        if variant() == "retry" {
            return if phase == "first" {
                let early = [Create, Put("c1:p1"), Put("c1:p2"), Close, Open];
                early
                    .into_iter()
                    .chain([Put("c1:p4"), Put("c1:p7")])
                    .collect()
            } else {
                vec![Open, Put("c1:p7"), Put("c1:p101")]
            };
        }
        if variant() == "retrypick" {
            let pick = std::env::var("SYNCFAULT_PICK").unwrap_or_else(|_| "c1:p201".to_owned());
            let pick: &'static str = Box::leak(pick.into_boxed_str());
            return if phase == "first" {
                let fill = [Create, Op::Puts(150), Close, Open];
                fill.into_iter()
                    .chain([Put("c1:p151"), Put(pick)])
                    .collect()
            } else {
                vec![Open, Put(pick), Put("c1:p101")]
            };
        }
        if variant() == "prefix" {
            // The commit of c1:p4 stands in the compartment's log ahead of the commit of c1:p7.
            return if phase == "first" {
                let early = [Create, Put("c1:p1"), Put("c1:p2"), Close, Open];
                let late = [Put("c1:p4"), Put("c1:p7"), Put("c1:p8")];
                early.into_iter().chain(late).collect()
            } else {
                vec![Open, Put("c1:p101"), Close]
            };
        }
        let getter = matches!(variant(), "getter" | "closer");
        if let Some(script) =
            paired(&[], Some("c1:big5000"), ids).filter(|_| phase == "first" && !getter)
        {
            return script;
        }
        if phase == "first" {
            let early = [
                Create,
                Put("c1:p1"),
                Put("c1:p2"),
                Put("c2:p3"),
                Close,
                Open,
            ];
            let late = [Put("c1:p4"), Put("c1:p1"), Put("c1:big5"), Put("c1:p6")];
            early.into_iter().chain(late).collect()
        } else {
            vec![Open, Put("c1:p101"), Put("c2:p102"), Put("c1:p2")]
        }
    }
}

struct Spool {
    spool: IntakeSpool,
    positions: Mutex<BTreeMap<u128, u64>>,
}

fn source() -> SourceId {
    SourceId::new("feed").expect("a valid source")
}

/// `arrival` builds the delivery that the spool workload appends for `id`.
fn arrival(id: &str) -> Arrival {
    let key = DeliveryKey::new(id).expect("a valid key");
    let kind = EventKind::new("note").expect("a valid kind");
    let len = if id.starts_with('b') { 300_000 } else { 200 };
    Arrival::new(key, kind, Vec::new(), vec![number(id) as u8; len])
}

impl Spool {
    fn held(spool: IntakeSpool) -> (Self, String) {
        let positions = Mutex::new(BTreeMap::new());
        (Self { spool, positions }, String::new())
    }
}

impl Store for Spool {
    const PROBE: &'static str = "a900";
    const FILL: &'static str = "a";
    const PAGE: u64 = 4096;

    fn peek(&self) {
        let _ = self.spool.acked(&source());
        let _ = self.spool.read(&source(), Position::START, 1);
    }

    fn create(dir: &Path) -> Result<(Self, String), String> {
        let made = IntakeSpool::create(&dir.join("spool"), Timestamp::from_millis(AT));
        made.map(Self::held).map_err(|error| format!("{error:?}"))
    }

    fn open(dir: &Path) -> Result<(Self, String), String> {
        let opened = IntakeSpool::open(&dir.join("spool"));
        opened.map(Self::held).map_err(|error| format!("{error:?}"))
    }

    fn put(&self, id: &str) -> Result<String, String> {
        let mut positions = self.positions.lock().expect("the positions' lock");
        if id.starts_with('k') {
            let Some(&through) = positions.get(&number(id)) else {
                return Err("SKIP: the append this acknowledges returned no position".to_owned());
            };
            let at = Position::new(through).expect("a position above 0");
            let done = self.spool.ack(&source(), at);
            return done
                .map(|()| through.to_string())
                .map_err(|error| format!("{error:?}"));
        }
        let arrival = arrival(id);
        let at = self
            .spool
            .append(&source(), &arrival)
            .map_err(|error| format!("{error:?}"))?;
        positions.insert(number(id), at.get());
        Ok(at.get().to_string())
    }

    fn present(&self, id: &str, detail: &str) -> bool {
        let Ok(at) = detail.parse::<u64>() else {
            return false;
        };
        let Ok(acked) = self.spool.acked(&source()) else {
            return false;
        };
        if id.starts_with('k') || acked.get() >= at {
            return acked.get() >= at;
        }
        let Ok(batch) = self.spool.read(&source(), Position::START, usize::MAX) else {
            return false;
        };
        let arrivals = batch.arrivals();
        let first = batch.position().get() + 1 - arrivals.len() as u64;
        let found = at
            .checked_sub(first)
            .and_then(|index| arrivals.get(usize::try_from(index).ok()?));
        found.is_some_and(|held| *held == arrival(id))
    }

    fn script(phase: &str) -> Vec<Op> {
        use Op::{Close, Create, Open, Put};
        if let Some(script) = split(long("a", 325, ["a1001", "a1002"]), phase) {
            return script;
        }
        if variant() == "restart" {
            return if phase == "first" {
                vec![Create, Op::Fill(950)]
            } else {
                vec![
                    Open,
                    Op::Fill(1000),
                    Put("a5001"),
                    Put("a5002"),
                    Put("a5003"),
                ]
            };
        }
        if variant() == "whole" {
            // Every sync passes. The first process ends with its handle open, so a log of several
            // megabytes stands whole on the device when the second process opens the spool.
            return if phase == "first" {
                vec![Create, Op::Fill(900)]
            } else {
                vec![Open, Put("a7001"), Put("a7002"), Put("k7001")]
            };
        }
        if variant() == "serve" && phase == "first" {
            let early = [
                Create,
                Put("a1"),
                Put("a2"),
                Put("b3"),
                Put("k2"),
                Close,
                Open,
            ];
            let late = [Put("a4"), Put("b7"), Put("a5"), Put("a6"), Put("k5")];
            return early.into_iter().chain(late).collect();
        }
        if variant() == "torn" && phase == "first" {
            let early = [
                Create,
                Put("a1"),
                Put("a2"),
                Put("b3"),
                Put("k2"),
                Close,
                Open,
            ];
            // A second handle stands beside the one that fails, so the failed handle's close leaves the
            // log in place.
            let late = [Op::Peer, Put("b7"), Put("a4")];
            return early.into_iter().chain(late).collect();
        }
        if variant() == "retry" {
            let early = [Create, Put("a1"), Put("a2"), Put("b3"), Put("k2")];
            return if phase == "first" {
                early
                    .into_iter()
                    .chain([Close, Open, Put("a4"), Put("b7")])
                    .collect()
            } else {
                vec![Open, Put("b7"), Put("a101")]
            };
        }
        if matches!(variant(), "closer" | "idle") {
            // One handle a process. The append a4 stands in the log ahead of b7's append of 77 pages.
            return if phase == "first" {
                let early = [Create, Put("a1"), Put("a2"), Put("b3"), Put("k2")];
                let late = [Close, Open, Put("a4"), Put("b7"), Put("a5")];
                early.into_iter().chain(late).collect()
            } else if variant() == "idle" {
                vec![Open, Op::Fill(1000)]
            } else {
                vec![Open, Put("a101"), Close]
            };
        }
        let ids = ["a5001", "a5002", "a5003", "a5004", "a5005", "", "", "a5009"];
        if let Some(script) = paired(&[950, 1000, 4], None, ids).filter(|_| phase == "first") {
            return script;
        }
        if phase == "first" {
            let early = [
                Create,
                Put("a1"),
                Put("a2"),
                Put("a3"),
                Put("k2"),
                Close,
                Open,
            ];
            early
                .into_iter()
                .chain([Put("a4"), Put("a5"), Put("k4")])
                .collect()
        } else if variant().is_empty() {
            vec![Open, Put("a101"), Put("a102"), Put("k101")]
        } else {
            // The schedules of two handles generate a101 themselves.
            vec![Open, Put("a7001"), Put("a7002"), Put("k7001")]
        }
    }
}

/// The file destination, on a file that the workload makes as the destination's contract asks of the file's
/// maker: the file synced, then its directory and the directory above.
struct Lines(FileDestination);

fn operation(id: &str) -> (Operation, Vec<u8>) {
    let at = Timestamp::from_millis(AT);
    let mint = "an id time inside the id range";
    let scope = ScopeId::mint(at, 1).expect(mint);
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, number(id)).expect(mint);
    let kind = EffectKind::new("note").expect("a valid label");
    let file = DestinationId::new("file").expect("a valid destination");
    let key = OperationId::derive(compartment, task, Serves::Goal, &kind, &file);
    let bytes = vec![number(id) as u8; 40];
    let hash = ContentHash::of(&bytes);
    (
        Operation::new(key, task, hash, file, scope, compartment, at),
        bytes,
    )
}

impl Lines {
    fn path(dir: &Path) -> PathBuf {
        dir.join("lines").join("writes.jsonl")
    }

    fn opened(dir: &Path) -> Result<(Self, String), String> {
        let opened = FileDestination::open(&Self::path(dir));
        opened
            .map(|file| (Self(file), String::new()))
            .map_err(|error| format!("{error:?}"))
    }
}

impl Store for Lines {
    const PROBE: &'static str = "d900";
    const FILL: &'static str = "d";
    const PAGE: u64 = 4096;

    fn peek(&self) {}

    fn create(dir: &Path) -> Result<(Self, String), String> {
        let made = || {
            let home = dir.join("lines");
            fs::create_dir(&home)?;
            fs::File::create_new(Self::path(dir))?.sync_all()?;
            fs::File::open(&home)?.sync_all()?;
            fs::File::open(dir)?.sync_all()
        };
        made().map_err(|error| format!("make the destination's file: {error:?}"))?;
        Self::opened(dir)
    }

    fn open(dir: &Path) -> Result<(Self, String), String> {
        Self::opened(dir)
    }

    fn put(&self, id: &str) -> Result<String, String> {
        let (operation, bytes) = operation(id);
        let receipt = self.0.deliver(&operation, &bytes);
        receipt
            .map(|receipt| receipt.as_str().to_owned())
            .map_err(|error| format!("{error:?}"))
    }

    fn present(&self, id: &str, detail: &str) -> bool {
        let found = self.0.lookup(&operation(id).0);
        matches!(found, Ok(Some(receipt)) if receipt.as_str() == detail)
    }

    fn script(phase: &str) -> Vec<Op> {
        use Op::{Close, Create, Open, Put};
        if phase == "first" {
            let early = [Create, Put("d1"), Put("d2"), Put("d1"), Close, Open];
            early
                .into_iter()
                .chain([Put("d3"), Put("d2"), Put("d4")])
                .collect()
        } else {
            // Repeats alone: a deliver that finds its key's line syncs the file and appends nothing.
            vec![Open, Put("d1"), Put("d2"), Put("d4")]
        }
    }
}

struct Log {
    acks: PathBuf,
    step: Option<PathBuf>,
    phase: String,
    /// In the `reopen` and `keep` modes, `again` becomes true before the step that announces the open
    /// after an error.
    again: AtomicBool,
}

impl Log {
    fn label(&self) -> &str {
        if self.again.load(Ordering::SeqCst) {
            "second"
        } else {
            &self.phase
        }
    }

    fn step(&self, label: &str) {
        if let Some(path) = &self.step {
            fs::write(path, format!("{}: {label}", self.label())).expect("write the step");
        }
    }

    fn line(&self, op: &str, id: &str, result: &str, detail: &str) {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.acks)
            .expect("open the acks");
        let detail = detail.replace(['\t', '\n'], " ");
        writeln!(file, "{}\t{op}\t{id}\t{result}\t{detail}", self.label()).expect("write an ack");
    }
}

/// `frames` computes the maximum frame count under `dir` from WAL files. Closing a handle to the store's main
/// file would release the engine's locks on that file.
fn frames<S: Store>(dir: &Path) -> u64 {
    let mut most = 0;
    let mut waiting = vec![dir.to_owned()];
    while let Some(at) = waiting.pop() {
        for entry in fs::read_dir(&at).into_iter().flatten().flatten() {
            let Ok(found) = entry.metadata() else {
                continue;
            };
            if found.is_dir() {
                waiting.push(entry.path());
            } else if entry.file_name().to_string_lossy().ends_with("-wal") {
                let page = S::page(&entry.path());
                most = most.max(found.len().saturating_sub(32) / (page + 24));
            }
        }
    }
    most
}

fn fresh<S: Store>(next: &AtomicUsize) -> &'static str {
    let number = next.fetch_add(1, Ordering::SeqCst) + 1;
    Box::leak(format!("{}{number}", S::FILL).into_boxed_str())
}

fn put<S: Store>(held: Option<&Arc<S>>, log: &Log, id: &str) -> Result<(), String> {
    let answer = held.map_or_else(|| Err("no handle".to_owned()), |held| held.put(id));
    match answer {
        Ok(detail) => {
            log.line("put", id, "OK", &detail);
            let quiet =
                log.label() == "first" && std::env::var_os("SYNCFAULT_ACKED_FIRST").is_none();
            let program = std::env::var_os("SYNCFAULT_ACKED").filter(|_| !quiet);
            if let Some(program) = program {
                let ran = std::process::Command::new(program).arg(id).status();
                assert!(
                    ran.is_ok_and(|status| status.success()),
                    "SYNCFAULT_ACKED ran"
                );
            }
            Ok(())
        }
        Err(text) if text.starts_with("SKIP") => {
            log.line("put", id, "SKIP", &text);
            Ok(())
        }
        Err(text) => Err(text),
    }
}

fn hook(name: &str) {
    if let Some(program) = std::env::var_os(name) {
        let ran = std::process::Command::new(program).status();
        assert!(ran.is_ok_and(|status| status.success()), "{name} ran");
    }
}

/// The gate's files in the shadow directory, or `None` where no library is loaded.
fn gate(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("SYNCFAULT_SHADOW")?).join(name))
}

/// Starts `body` on a thread that names itself and `kind` to the gate, and returns once the thread stands
/// stopped inside the gate or has ended.
fn stop(
    kind: &'static str,
    log: &Arc<Log>,
    body: impl FnOnce() + Send + 'static,
) -> JoinHandle<()> {
    for name in ["hold.reached", "hold.release", "hold.arm"] {
        let _ = gate(name).map(fs::remove_file);
    }
    let thread = std::thread::spawn(move || {
        if let Some(arm) = gate("hold.arm") {
            let own = fs::read_link("/proc/thread-self").expect("the thread's own entry");
            let own = own.file_name().expect("a thread id").to_string_lossy();
            fs::write(&arm, format!("{own} {kind}")).expect("arm the gate");
        }
        body();
        let _ = gate("hold.arm").map(fs::remove_file);
    });
    let started = Instant::now();
    let reached = loop {
        if gate("hold.reached").is_some_and(|mark| mark.exists()) {
            break true;
        }
        if thread.is_finished() {
            break false;
        }
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the stopped thread neither stopped nor ended"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    let at = gate("hold.reached").and_then(|mark| fs::read_to_string(mark).ok());
    let detail = at.map_or_else(
        || "the thread ended with no stop".to_owned(),
        |file| format!("stopped ahead of a {kind} of {file}"),
    );
    log.line(
        "stop",
        kind,
        if reached { "NOTE" } else { "MISSED" },
        &detail,
    );
    thread
}

/// Starts a second process of this binary on the same store and acks file, in the named phase.
fn spawn(dir: &Path, log: &Log, phase: &str) -> std::process::Child {
    let store = std::env::args().nth(2).unwrap_or_default();
    std::process::Command::new(std::env::current_exe().expect("this binary"))
        .args(["work", &store, phase])
        .arg(dir)
        .arg(&log.acks)
        .env("SYNCFAULT_FAIL", "0")
        .env("SYNCFAULT_SKIP", "0")
        .env("SYNCFAULT_CUT", "0")
        .env("SYNCFAULT_CUT_EVENT", "0")
        .env("SYNCFAULT_ROLE", "child")
        .spawn()
        .expect("start the second process")
}

/// Waits for the gate's file `name`. Returns false where the second process ended first.
fn wait(child: &mut std::process::Child, name: &str) -> bool {
    let started = Instant::now();
    loop {
        if gate(name).is_some_and(|mark| mark.exists()) {
            break true;
        }
        if child
            .try_wait()
            .expect("the second process's state")
            .is_some()
        {
            break false;
        }
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the second process neither stopped nor ended"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The second process of the `pwriter` schedule: it opens the store, puts one id, waits for the first
/// process's go, puts a second id and ends with its handle open. Its lines in the acks file carry its own
/// phase, and a refused put is a line of the schedule and no fault.
fn putter<S: Store>(dir: &Path, log: &Log) -> ! {
    let first = std::os::unix::process::parent_id();
    std::thread::spawn(move || {
        while std::os::unix::process::parent_id() == first {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::process::exit(0)
    });
    let store = match S::open(dir) {
        Ok((store, _)) => store,
        Err(text) => {
            log.line("open", "", "REFUSED", &text);
            std::process::exit(3);
        }
    };
    let ids = [format!("{}8001", S::FILL), format!("{}8002", S::FILL)];
    let put = |id: &str| match store.put(id) {
        Ok(detail) => log.line("put", id, "OK", &detail),
        Err(text) => log.line("peer put", id, "BUSY", &text),
    };
    put(&ids[0]);
    let _ = gate("hold.ready").map(|ready| fs::write(ready, ""));
    let started = Instant::now();
    while !gate("hold.go").is_some_and(|go| go.exists()) {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the first process gave no go"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    put(&ids[1]);
    std::process::exit(0)
}

/// The second process of the `prewriter` schedule: it names its own thread to the gate, opens the store,
/// puts one id and ends with its handle open. The library stops it ahead of its first write to a log.
fn rewriter<S: Store>(dir: &Path, log: &Log) -> ! {
    let first = std::os::unix::process::parent_id();
    std::thread::spawn(move || {
        while std::os::unix::process::parent_id() == first {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::process::exit(0)
    });
    if let Some(arm) = gate("hold.arm") {
        let own = fs::read_link("/proc/thread-self").expect("the thread's own entry");
        let own = own.file_name().expect("a thread id").to_string_lossy();
        fs::write(&arm, format!("{own} rewrite")).expect("arm the gate");
    }
    match S::open(dir) {
        Ok((store, _)) => {
            let id = format!("{}8001", S::FILL);
            match store.put(&id) {
                Ok(detail) => log.line("put", &id, "OK", &detail),
                Err(text) => log.line("put", &id, "ERR", &text),
            }
        }
        Err(text) => log.line("open", "", "ERR", &text),
    }
    std::process::exit(0)
}

/// The live peer of the `restart` schedule, a process that the caller starts beside the workload's own. It
/// opens the store, puts once and waits for the mark `peer.go` beside the acks file, which the caller
/// writes once another process has ended inside its restart of the log. It then puts and reads each put
/// back through its own handle: five puts, enough puts to carry the log past the checkpoint's bound, and
/// five more. It ends with its handle open.
fn peer<S: Store>(dir: &Path, log: &Log) -> ! {
    let mark = |name: &str| log.acks.with_file_name(name);
    let store = match S::open(dir) {
        Ok((store, _)) => store,
        Err(text) => {
            log.line("open", "", "ERR", &text);
            std::process::exit(3);
        }
    };
    log.line("open", "", "OK", "");
    let put = |number: usize, read: bool| {
        let id = format!("{}{number}", S::FILL);
        match store.put(&id) {
            Ok(detail) => {
                log.line("put", &id, "OK", &detail);
                if read {
                    let state = if store.present(&id, &detail) {
                        "PRESENT"
                    } else {
                        "ABSENT"
                    };
                    log.line("read back", &id, state, "through the peer's own handle");
                }
            }
            Err(text) => log.line("peer put", &id, "REFUSED", &text),
        }
    };
    put(900_000, true);
    fs::write(mark("peer.ready"), "").expect("write the peer's mark");
    let started = Instant::now();
    while !mark("peer.go").exists() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the caller gave no go"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    for at in 1..=5 {
        put(900_000 + at, true);
    }
    let fill = std::env::var("SYNCFAULT_PEER_PUTS");
    let fill: usize = fill
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(1_100);
    for at in 0..fill {
        put(910_000 + at, false);
    }
    for at in 6..=10 {
        put(900_000 + at, true);
    }
    log.line("end", "", "NOTE", &format!("frames {}", frames::<S>(dir)));
    std::process::exit(0)
}

fn drive<S: Store>(dir: &Path, log: &Arc<Log>, mode: &str) {
    let mut handle: Option<Arc<S>> = None;
    let mut peer: Option<Arc<S>> = None;
    let mut stopped: Option<JoinHandle<()>> = None;
    let mut reader: Option<std::process::Child> = None;
    let later: Option<usize> = std::env::var("SYNCFAULT_START")
        .ok()
        .filter(|_| log.phase != "first")
        .and_then(|text| text.parse().ok());
    let start = if log.phase == "first" && variant() != "servelong" {
        0
    } else {
        100_000 * later.unwrap_or(1)
    };
    let next = Arc::new(AtomicUsize::new(start));
    for op in S::script(&log.phase) {
        let op = match (op, later) {
            (Op::Put(id), Some(number)) => {
                Op::Put(Box::leak(format!("{id}{number}").into_boxed_str()))
            }
            (op, _) => op,
        };
        let (name, id) = match op {
            Op::Create => ("create", ""),
            Op::Open => ("open", ""),
            Op::Close => ("close", ""),
            Op::Put(id) => ("put", id),
            Op::Fill(_) | Op::Puts(_) | Op::Records(_) => ("fill", ""),
            Op::Updates(_) | Op::Narrow(_) => ("rewrite", ""),
            Op::Peer => ("peer", ""),
            Op::Hold => ("hold", ""),
            Op::Busy(id) => ("busy", id.unwrap_or("")),
            Op::BusyRewrites => ("busy rewrite", ""),
            Op::PeerPut(id) => ("peer put", id),
            Op::Release => ("release", ""),
            Op::Third => ("third", ""),
            Op::HoldProcess(id) => ("hold process", id),
            Op::PeerProcess => ("peer process", ""),
            Op::PeerGo => ("peer go", ""),
            Op::RewriterProcess(id) => ("rewriter process", id),
            Op::Peek => ("read", ""),
        };
        log.step(&format!("{name} {id}"));
        let answer = match op {
            Op::Create => {
                S::create(dir).map(|(made, note)| (handle = Some(Arc::new(made)), note).1)
            }
            Op::Open => S::open(dir).map(|(opened, note)| {
                handle = Some(Arc::new(opened));
                if log.phase != "first" {
                    hook("SYNCFAULT_OPENED");
                }
                note
            }),
            Op::Close => Ok((handle = None, String::new()).1),
            Op::Put(id) => put(handle.as_ref(), log, id).map(|()| String::new()),
            Op::Fill(target) => {
                let mut answer = Ok(String::new());
                while answer.is_ok() && frames::<S>(dir) < u64::from(target) {
                    answer = put(handle.as_ref(), log, fresh::<S>(&next)).map(|()| String::new());
                }
                answer
            }
            Op::Puts(count) => {
                let mut answer = Ok(String::new());
                for _ in 0..count {
                    if answer.is_ok() {
                        answer =
                            put(handle.as_ref(), log, fresh::<S>(&next)).map(|()| String::new());
                    }
                }
                answer
            }
            Op::Records(target) => {
                let mut answer = Ok(String::new());
                while answer.is_ok() && next.load(Ordering::SeqCst) < target as usize {
                    answer = put(handle.as_ref(), log, fresh::<S>(&next)).map(|()| String::new());
                }
                answer
            }
            Op::Updates(count) | Op::Narrow(count) => {
                let span = if matches!(op, Op::Narrow(_)) { 50 } else { 600 };
                let mut answer = Ok(String::new());
                for at in 0..count {
                    if answer.is_ok() {
                        let id: &'static str =
                            Box::leak(format!("u{}", at % span + 1).into_boxed_str());
                        answer = put(handle.as_ref(), log, id).map(|()| String::new());
                    }
                }
                answer
            }
            Op::Peer => S::open(dir).map(|(opened, note)| {
                opened.peek();
                peer = Some(Arc::new(opened));
                note
            }),
            Op::Hold => {
                let reader = peer.clone();
                stopped = Some(stop("read", log, move || {
                    if let Some(reader) = reader {
                        reader.peek();
                    }
                }));
                Ok(format!("frames {}", frames::<S>(dir)))
            }
            Op::Busy(_) | Op::BusyRewrites => {
                let id = if let Op::Busy(id) = op { id } else { None };
                let rewrites = op == Op::BusyRewrites;
                let (writer, lines, ids) = (handle.clone(), Arc::clone(log), Arc::clone(&next));
                stopped = Some(stop("copy", log, move || {
                    let armed = || gate("hold.arm").is_some_and(|arm| arm.exists());
                    let mut left = if id.is_some() { 1 } else { 3000 };
                    while left > 0 && armed() {
                        let id = match id {
                            Some(id) => id,
                            None if rewrites => {
                                Box::leak(format!("u{}", (3000 - left) % 600 + 1).into_boxed_str())
                            }
                            None => fresh::<S>(&ids),
                        };
                        lines.step(&format!("busy put {id}"));
                        if let Err(text) = put(writer.as_ref(), &lines, id) {
                            lines.line("put", id, "ERR", &text);
                            return;
                        }
                        left -= 1;
                    }
                }));
                Ok(format!("frames {}", frames::<S>(dir)))
            }
            Op::HoldProcess(id) => {
                for name in [
                    "hold.reached",
                    "hold.release",
                    "hold.arm",
                    "hold.ready",
                    "hold.go",
                ] {
                    let _ = gate(name).map(fs::remove_file);
                }
                let child = reader.insert(spawn(dir, log, "held"));
                let mut wait = |name: &str| wait(child, name);
                let ready = wait("hold.ready");
                let answer = put(handle.as_ref(), log, id);
                let _ = gate("hold.go").map(|go| fs::write(go, ""));
                let reached = ready && wait("hold.reached");
                let state = if reached {
                    "stopped inside a read"
                } else {
                    "ended with no stop"
                };
                answer.map(|()| format!("the second process {state}; frames {}", frames::<S>(dir)))
            }
            Op::Peek => {
                if let Some(held) = &handle {
                    held.peek();
                }
                Ok(String::new())
            }
            Op::PeerProcess => {
                for name in ["hold.ready", "hold.go"] {
                    let _ = gate(name).map(fs::remove_file);
                }
                let child = reader.insert(spawn(dir, log, "putter"));
                let ready = wait(child, "hold.ready");
                Ok(format!(
                    "the second process {}; frames {}",
                    if ready {
                        "put and waits"
                    } else {
                        "ended early"
                    },
                    frames::<S>(dir)
                ))
            }
            Op::PeerGo => {
                let _ = gate("hold.go").map(|go| fs::write(go, ""));
                if let Some(mut child) = reader.take() {
                    child.wait().expect("the second process's end");
                }
                Ok(format!("frames {}", frames::<S>(dir)))
            }
            Op::RewriterProcess(id) => {
                for name in ["hold.reached", "hold.release", "hold.arm"] {
                    let _ = gate(name).map(fs::remove_file);
                }
                let mut child = spawn(dir, log, "rewriter");
                let reached = wait(&mut child, "hold.reached");
                let (writer, lines) = (handle.clone(), Arc::clone(log));
                let thread = std::thread::spawn(move || put(writer.as_ref(), &lines, id));
                std::thread::sleep(Duration::from_millis(300));
                let waited = !thread.is_finished();
                let _ = gate("hold.release").map(|release| fs::write(release, ""));
                let answer = thread.join().expect("the putting thread");
                child.wait().expect("the second process's end");
                answer.map(|()| {
                    format!(
                        "the second process {}; the put of {id} {} behind 300 ms",
                        if reached {
                            "stopped ahead of a write to a log"
                        } else {
                            "ended with no stop"
                        },
                        if waited { "waited" } else { "had answered" }
                    )
                })
            }
            Op::Third => match S::open(dir) {
                Ok((opened, note)) => {
                    let opened = Arc::new(opened);
                    let id = fresh::<S>(&next);
                    let answer = put(Some(&opened), log, id);
                    // The third handle stays open to the workload's end, as a peer process would.
                    std::mem::forget(opened);
                    match answer {
                        Ok(()) => Ok(format!("opened {note}; put {id}")),
                        Err(text) => Ok(format!("opened {note}; put {id} refused: {text}")),
                    }
                }
                Err(text) => Ok(format!("open refused: {text}")),
            },
            Op::PeerPut(id) => {
                // A refused put of the second handle beside the stopped first one is a busy answer
                // of the schedule and no fault.
                if let Err(text) = put(peer.as_ref(), log, id) {
                    log.line("peer put", id, "BUSY", &text);
                }
                Ok(String::new())
            }
            Op::Release => {
                if let Some(mut child) = reader.take() {
                    let _ = gate("hold.release").map(|release| fs::write(release, ""));
                    child.wait().expect("the second process's end");
                }
                if let Some(thread) = stopped.take() {
                    if !thread.is_finished() {
                        let _ = gate("hold.release").map(|release| fs::write(release, ""));
                    }
                    thread.join().expect("the stopped thread");
                }
                Ok(format!("frames {}", frames::<S>(dir)))
            }
        };
        match answer {
            Ok(_)
                if matches!(
                    op,
                    Op::Put(_)
                        | Op::PeerPut(_)
                        | Op::Fill(_)
                        | Op::Puts(_)
                        | Op::Records(_)
                        | Op::Updates(_)
                        | Op::Narrow(_)
                ) => {}
            Ok(detail)
                if matches!(
                    op,
                    Op::Hold
                        | Op::Busy(_)
                        | Op::BusyRewrites
                        | Op::Release
                        | Op::Third
                        | Op::HoldProcess(_)
                        | Op::PeerProcess
                        | Op::PeerGo
                        | Op::RewriterProcess(_)
                        | Op::Peek
                ) =>
            {
                log.line(name, id, "NOTE", &detail);
            }
            Ok(detail) => log.line(name, id, "OK", &detail),
            Err(text) => {
                log.line(name, id, "ERR", &text);
                match mode {
                    "clean" => return,
                    "live" => {
                        if let Some(held) = &handle {
                            log.step("put on the faulted handle");
                            match held.put(S::PROBE) {
                                Ok(detail) => {
                                    log.line("put", S::PROBE, "OK", &detail);
                                    log.line("probe", S::PROBE, "ACKED", &detail);
                                }
                                Err(text) => log.line("probe", S::PROBE, "REFUSED", &text),
                            }
                        }
                        std::mem::forget(handle.take());
                        log.step("open after the error");
                        match S::open(dir) {
                            Ok((opened, note)) => {
                                handle = Some(Arc::new(opened));
                                log.line("open", "", "OK", &note);
                            }
                            Err(text) => {
                                log.line("open", "", "ERR", &text);
                                std::process::exit(0);
                            }
                        }
                    }
                    "reopen" | "keep" => {
                        hook("SYNCFAULT_FAULTED");
                        if let Some(held) = &handle {
                            log.step("put on the faulted handle");
                            match held.put(S::PROBE) {
                                Ok(detail) => {
                                    log.line("put", S::PROBE, "OK", &detail);
                                    log.line("probe", S::PROBE, "ACKED", &detail);
                                }
                                Err(text) => log.line("probe", S::PROBE, "REFUSED", &text),
                            }
                        }
                        log.step("leave the faulted handle");
                        if mode == "reopen" {
                            drop(handle.take());
                        } else {
                            std::mem::forget(handle.take());
                        }
                        if let Some(healed) = gate("healed") {
                            fs::write(healed, "").expect("write the healed marker");
                        }
                        hook("SYNCFAULT_LEFT");
                        log.again.store(true, Ordering::SeqCst);
                        log.step("open after the error");
                        match S::open(dir) {
                            Ok((opened, note)) => {
                                handle = Some(Arc::new(opened));
                                log.line("open", "", "OK", &note);
                            }
                            Err(text) => {
                                log.line("open", "", "ERR", &text);
                                std::process::exit(0);
                            }
                        }
                    }
                    // `abort` raises SIGABRT and `sigkill` sends SIGKILL to this process; both end it
                    // with the handle open.
                    "abort" => std::process::abort(),
                    "sigkill" => {
                        let own = std::process::id().to_string();
                        let sent = std::process::Command::new("kill")
                            .args(["-KILL", &own])
                            .status();
                        assert!(sent.is_ok_and(|status| status.success()), "kill ran");
                        loop {
                            std::thread::sleep(Duration::from_secs(1));
                        }
                    }
                    _ => std::process::exit(0),
                }
            }
        }
    }
    log.step("end");
    log.line("end", "", "NOTE", &format!("frames {}", frames::<S>(dir)));
    if mode != "clean" {
        std::process::exit(0);
    }
}

/// The second process of the `process` schedule: it opens the store, reads once, waits for the first
/// process's put, and reads again with the gate armed for its own thread. It ends with its handle open, as
/// a reader that is killed does.
fn held<S: Store>(dir: &Path) -> ! {
    // The process ends with the first process, so a run that ends early leaves no reader behind.
    let first = std::os::unix::process::parent_id();
    std::thread::spawn(move || {
        while std::os::unix::process::parent_id() == first {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::process::exit(0)
    });
    let Ok((store, _)) = S::open(dir) else {
        std::process::exit(3);
    };
    store.peek();
    let _ = gate("hold.ready").map(|ready| fs::write(ready, ""));
    let started = Instant::now();
    while !gate("hold.go").is_some_and(|go| go.exists()) {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the first process gave no go"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(arm) = gate("hold.arm") {
        let own = fs::read_link("/proc/thread-self").expect("the thread's own entry");
        let own = own.file_name().expect("a thread id").to_string_lossy();
        fs::write(&arm, format!("{own} read")).expect("arm the gate");
    }
    store.peek();
    std::process::exit(0)
}

fn base(store: &str) -> &str {
    for kind in [
        "popener",
        "prewriter",
        "pwriter",
        "reader",
        "writer",
        "warm",
        "inplace",
        "inplain",
        "inreader",
        "inprocess",
        "plain",
        "opener",
        "process",
        "rewrite",
        "torn",
        "getter",
        "restart",
        "closer",
        "prefix",
        "idle",
        "onward",
        "whole",
        "adopted",
        "servelong",
        "serveturn",
        "servepick",
        "retrypick",
        "retry",
        "serve",
    ] {
        if let Some(short) = store
            .strip_suffix(kind)
            .and_then(|short| short.strip_suffix('-'))
        {
            *VARIANT.lock().expect("the variant's lock") = kind;
            return short;
        }
    }
    let short = store.strip_suffix("-long");
    LONG.store(short.is_some(), Ordering::SeqCst);
    short.unwrap_or(store)
}

pub fn run(store: &str, phase: &str, dir: &Path, acks: &Path) {
    let mode = std::env::var("SYNCFAULT_EXIT").unwrap_or_else(|_| "kill".to_owned());
    let next = std::env::var("SYNCFAULT_EXIT_NEXT").unwrap_or_else(|_| "kill".to_owned());
    let mode = if phase == "first" {
        mode.as_str()
    } else {
        next.as_str()
    };
    let log = Arc::new(Log {
        acks: acks.to_owned(),
        step: std::env::var_os("SYNCFAULT_STEP").map(PathBuf::from),
        phase: phase.to_owned(),
        again: AtomicBool::new(false),
    });
    if phase == "held" {
        match base(store) {
            "records" => held::<Records>(dir),
            "blobs" => held::<Blobs>(dir),
            _ => held::<Spool>(dir),
        }
    }
    if phase == "peer" {
        match base(store) {
            "records" => peer::<Records>(dir, &log),
            "blobs" => peer::<Blobs>(dir, &log),
            _ => peer::<Spool>(dir, &log),
        }
    }
    if phase == "rewriter" {
        match base(store) {
            "records" => rewriter::<Records>(dir, &log),
            "blobs" => rewriter::<Blobs>(dir, &log),
            _ => rewriter::<Spool>(dir, &log),
        }
    }
    if phase == "putter" {
        match base(store) {
            "records" => putter::<Records>(dir, &log),
            "blobs" => putter::<Blobs>(dir, &log),
            _ => putter::<Spool>(dir, &log),
        }
    }
    match base(store) {
        "records" => drive::<Records>(dir, &log, mode),
        "blobs" => drive::<Blobs>(dir, &log, mode),
        "spool" => drive::<Spool>(dir, &log, mode),
        "destination" => drive::<Lines>(dir, &log, mode),
        _ => panic!("a store named records, blobs, spool or destination"),
    }
}

fn report<S: Store>(dir: &Path, acks: &str) {
    let puts = acks.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            [phase, "put", id, "OK", detail] => Some((*phase, *id, *detail)),
            _ => None,
        }
    });
    match S::open(dir) {
        Err(text) => println!("OPEN\tERR\t{}", text.replace(['\t', '\n'], " ")),
        Ok((store, note)) => {
            println!("OPEN\tOK\t{note}");
            for (phase, id, detail) in puts {
                let state = if store.present(id, detail) {
                    "PRESENT"
                } else {
                    "ABSENT"
                };
                println!("{phase}\t{id}\t{state}");
            }
        }
    }
}

pub fn check(store: &str, dir: &Path, acks: &Path) {
    let acks = fs::read_to_string(acks).unwrap_or_default();
    match base(store) {
        "records" => report::<Records>(dir, &acks),
        "blobs" => report::<Blobs>(dir, &acks),
        "spool" => report::<Spool>(dir, &acks),
        "destination" => report::<Lines>(dir, &acks),
        _ => panic!("a store named records, blobs, spool or destination"),
    }
}
