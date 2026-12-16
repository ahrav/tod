use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ContentHash, DeliveryKey, EventKind, Position, ScopeId, SourceId, Subject,
    SubjectId, SubjectKind, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

const AT: u64 = 1_700_000_000_000;

static LONG: AtomicBool = AtomicBool::new(false);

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
}

trait Store: Sized {
    fn create(dir: &Path) -> Result<(Self, String), String>;
    fn open(dir: &Path) -> Result<(Self, String), String>;
    fn put(&self, id: &str) -> Result<String, String>;
    fn present(&self, id: &str, detail: &str) -> bool;
    fn script(phase: &str) -> Vec<Op>;
    const PROBE: &'static str;
}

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

    fn create(dir: &Path) -> Result<(Self, String), String> {
        let clock = Arc::new(tod_store_sqlite::system_clock);
        Self::admitted(SqliteStore::create(&dir.join("records"), clock))
    }

    fn open(dir: &Path) -> Result<(Self, String), String> {
        let clock = Arc::new(tod_store_sqlite::system_clock);
        Self::admitted(SqliteStore::open(&dir.join("records"), clock))
    }

    fn put(&self, id: &str) -> Result<String, String> {
        let transaction = Transaction::new().put(subject(number(id)), Expect::Absent);
        self.0
            .commit(transaction)
            .map(|()| String::new())
            .map_err(|error| {
                let fault = self
                    .0
                    .fault()
                    .map_or_else(String::new, |fault| format!(" ({fault})"));
                format!("{error:?}{fault}")
            })
    }

    fn present(&self, id: &str, _detail: &str) -> bool {
        matches!(self.0.get(&subject(number(id)).key()), Ok(Some(_)))
    }

    fn script(phase: &str) -> Vec<Op> {
        use Op::{Close, Create, Open, Put};
        if let Some(script) = split(long("r", 740, ["r1001", "r1002"]), phase) {
            return script;
        }
        if phase == "first" {
            let (r1, r2, r3, r4, r5) = (Put("r1"), Put("r2"), Put("r3"), Put("r4"), Put("r5"));
            vec![Create, r1, r2, Close, Open, r3, r4, Close, Open, r5]
        } else {
            vec![Open, Put("r101"), Put("r102")]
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

impl Spool {
    fn held(spool: IntakeSpool) -> (Self, String) {
        let positions = Mutex::new(BTreeMap::new());
        (Self { spool, positions }, String::new())
    }
}

impl Store for Spool {
    const PROBE: &'static str = "a900";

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
        let key = DeliveryKey::new(id).expect("a valid key");
        let kind = EventKind::new("note").expect("a valid kind");
        let arrival = Arrival::new(key, kind, Vec::new(), vec![number(id) as u8; 200]);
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
        found.is_some_and(|arrival| arrival.key().as_str() == id)
    }

    fn script(phase: &str) -> Vec<Op> {
        use Op::{Close, Create, Open, Put};
        if let Some(script) = split(long("a", 325, ["a1001", "a1002"]), phase) {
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
        } else {
            vec![Open, Put("a101"), Put("a102"), Put("k101")]
        }
    }
}

struct Log {
    acks: PathBuf,
    step: Option<PathBuf>,
    phase: String,
}

impl Log {
    fn step(&self, label: &str) {
        if let Some(path) = &self.step {
            fs::write(path, format!("{}: {label}", self.phase)).expect("write the step");
        }
    }

    fn line(&self, op: &str, id: &str, result: &str, detail: &str) {
        let mut file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.acks)
            .expect("open the acks");
        let detail = detail.replace(['\t', '\n'], " ");
        writeln!(file, "{}\t{op}\t{id}\t{result}\t{detail}", self.phase).expect("write an ack");
    }
}

fn drive<S: Store>(dir: &Path, log: &Log, mode: &str) {
    let mut handle: Option<S> = None;
    for op in S::script(&log.phase) {
        let (name, id) = match op {
            Op::Create => ("create", ""),
            Op::Open => ("open", ""),
            Op::Close => ("close", ""),
            Op::Put(id) => ("put", id),
        };
        log.step(&format!("{name} {id}"));
        let answer = match op {
            Op::Create => S::create(dir).map(|(made, note)| (handle = Some(made), note).1),
            Op::Open => S::open(dir).map(|(opened, note)| (handle = Some(opened), note).1),
            Op::Close => Ok((handle = None, String::new()).1),
            Op::Put(id) => handle
                .as_ref()
                .map_or_else(|| Err("no handle".to_owned()), |held| held.put(id)),
        };
        match answer {
            Ok(detail) => log.line(name, id, "OK", &detail),
            Err(text) if text.starts_with("SKIP") => log.line(name, id, "SKIP", &text),
            Err(text) => {
                log.line(name, id, "ERR", &text);
                match mode {
                    "clean" => return,
                    "live" => {
                        if let Some(held) = &handle {
                            log.step("put on the faulted handle");
                            match held.put(S::PROBE) {
                                Ok(detail) => log.line("put", S::PROBE, "OK", &detail),
                                Err(text) => log.line("probe", S::PROBE, "REFUSED", &text),
                            }
                        }
                        std::mem::forget(handle.take());
                        log.step("open after the error");
                        match S::open(dir) {
                            Ok((opened, note)) => {
                                (handle = Some(opened), log.line("open", "", "OK", &note)).1
                            }
                            Err(text) => {
                                log.line("open", "", "ERR", &text);
                                std::process::exit(0);
                            }
                        }
                    }
                    _ => std::process::exit(0),
                }
            }
        }
    }
    log.step("end");
    if mode != "clean" {
        std::process::exit(0);
    }
}

fn base(store: &str) -> &str {
    let short = store.strip_suffix("-long");
    LONG.store(short.is_some(), Ordering::SeqCst);
    short.unwrap_or(store)
}

pub fn run(store: &str, phase: &str, dir: &Path, acks: &Path) {
    let mode = std::env::var("SYNCFAULT_EXIT").unwrap_or_else(|_| "kill".to_owned());
    let mode = if phase == "first" {
        mode.as_str()
    } else {
        "kill"
    };
    let log = Log {
        acks: acks.to_owned(),
        step: std::env::var_os("SYNCFAULT_STEP").map(PathBuf::from),
        phase: phase.to_owned(),
    };
    match base(store) {
        "records" => drive::<Records>(dir, &log, mode),
        "blobs" => drive::<Blobs>(dir, &log, mode),
        "spool" => drive::<Spool>(dir, &log, mode),
        _ => panic!("a store named records, blobs or spool"),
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
        _ => panic!("a store named records, blobs or spool"),
    }
}
