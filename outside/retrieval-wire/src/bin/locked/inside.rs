//! `inside` lays a taking of the lease inside one verb of the holder. The holder's process stops at one place of
//! the verb until a seeking worker's claim stands on the task row, waits half a second and returns to the verb.
//! Each call of a model, destination, compute or sandbox adapter prints the token state of the task row at its
//! start.

use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use job_wire::backend::Backend;
use job_wire::{BOUND, WireCompute, WireSandbox};
use retrieval_wire::cases::ANA;
use retrieval_wire::gate::counted::Counted;
use retrieval_wire::gate::kernel::{START, at, tracker};
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::Ports;
use retrieval_wire::live::{Hands, hands, set};
use retrieval_wire::taps::{DELIVER, HELD, MODEL_CALL, PROVISION, SUBMIT, Tap, Tapped};
use tod_blob_fs::{Durability, FsBlobStore};
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::compute::Compute;
use tod_core::ports::destination::Destination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::sandbox::{COMMAND_V1, Sandbox};
use tod_core::records::{
    CompartmentId, ContentHash, Cost, EffectKind, Key as RowKey, OperationState, RunId, ScopeId,
    TaskId, WaitState, WorkerId,
};
use tod_core::trace::TraceLabel;
use tod_core::verbs::{EffectRequest, ModelOutcome, ToolRequest};
use tod_destination_file::FileDestination;
use tod_kernel::{Kernel, KernelError};

use super::crew::{
    AHEAD, SET_UP, Seat, begin, field, number, policy, roomy, seat, trace, wall_micros,
};
use super::{LAY, second_lease};

pub const KINDS: [&str; 3] = ["model", "effect", "tool"];
pub const PLACES: [&str; 7] = [
    "read",
    "send",
    "reply",
    "commit",
    "held",
    "provision",
    "rebuild",
];
/// The calls that the places `send` and `reply` stall at: one for each verb.
const LEAVES: [&str; 3] = [MODEL_CALL, DELIVER, SUBMIT];
const NONE: u64 = u64::MAX;
const READ: u64 = 0;
const SEND: u64 = 1;
const REPLY: u64 = 2;
const COMMIT: u64 = 3;
const IN_HELD: u64 = 4;
const AT_PROVISION: u64 = 5;
pub(super) const REBUILD: u64 = 6;
pub(super) const SOCKET: &str = "backend.sock";
pub(super) const BLOBS: &str = "blobs";

struct Shared {
    file: FsBlobStore,
    own: Arc<dyn BlobStore>,
}

impl BlobStore for Shared {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.file.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        match self.file.get(compartment, hash)? {
            None => self.own.get(compartment, hash),
            found => Ok(found),
        }
    }
}

pub(super) fn blobs(dir: &Path, own: Arc<dyn BlobStore>) -> Option<Arc<dyn BlobStore>> {
    let file = dir
        .join(SOCKET)
        .exists()
        .then(|| FsBlobStore::open(&dir.join(BLOBS)));
    let file = file?.expect("a handle of the blob store opens");
    Some(Arc::new(Shared { file, own }))
}

type Pair = (Arc<dyn Compute>, Arc<dyn Sandbox>);

fn wire(dir: &Path) -> Option<Pair> {
    let path = dir.join(SOCKET);
    let line = path.exists().then(|| job_wire::far::line(&path));
    let line = line?.expect("the backend's socket connects");
    let compute = WireCompute::new(line.clone(), BOUND);
    Some((Arc::new(compute), Arc::new(WireSandbox::new(line, BOUND))))
}

struct Stamp {
    epoch: u64,
    open: Mutex<u64>,
}

impl Tap for Stamp {
    fn ahead(&self, _: &'static str) {
        let now = wall_micros().saturating_sub(self.epoch);
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = now;
    }

    fn behind(&self, port: &'static str, answer: &str) {
        let ended = wall_micros().saturating_sub(self.epoch);
        let started = *self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let (from, to) = (started / 1_000, ended / 1_000);
        println!("port\t{port}\t{from}\t{to}\t-\t{answer}\t{started}\t{ended}");
    }
}

pub(super) fn far(dir: &Path, epoch: u64) -> Option<Pair> {
    let (compute, sandbox) = wire(dir)?;
    let open = Mutex::new(0);
    let tap: Arc<dyn Tap> = Arc::new(Stamp { epoch, open });
    let compute = Tapped(compute, Arc::clone(&tap));
    Some((Arc::new(compute), Arc::new(Tapped(sandbox, tap))))
}

pub(super) fn waits(observer: &dyn RecordStore) -> String {
    let rows = observer.scan(RecordKind::Wait).unwrap_or_default();
    let cells = rows.iter().filter_map(|row| match row.record() {
        Record::Wait(wait) => Some(format!("{} {:?}", wait.correlation_id, wait.state)),
        _ => None,
    });
    cells.collect::<Vec<_>>().join(", ")
}

/// The `commit` hook treats the first transaction containing a matching put as the adapter-call boundary.
fn leaves(record: &Record) -> bool {
    match record {
        Record::Operation(operation) => operation.state == OperationState::Dispatched,
        Record::TraceEntry(entry) => entry.kind == TraceLabel::Request.kind(),
        Record::Wait(wait) => wait.state == WaitState::Open,
        _ => false,
    }
}

struct Watch {
    observer: Arc<dyn RecordStore>,
    task: TaskId,
    epoch: u64,
    own: AtomicU64,
    bound: u64,
    place: AtomicU64,
    /// `Some(us)` selects 1 ms polling and a post-polling delay of `us` microseconds; `None` selects 50 ms
    /// polling and a 500 ms delay.
    lag: Option<u64>,
    open: Mutex<Option<(u64, &'static str, u64)>>,
    called: AtomicU64,
}

impl Watch {
    fn millis(&self) -> u64 {
        wall_micros().saturating_sub(self.epoch) / 1_000
    }

    fn micros(&self) -> u64 {
        wall_micros().saturating_sub(self.epoch)
    }

    fn token(&self) -> u64 {
        let row = self.observer.get(&RowKey::Task(self.task));
        match row.ok().flatten().map(|row| row.into_record()) {
            Some(Record::Task(task)) => task.fencing_token.get(),
            _ => 0,
        }
    }

    fn holder(&self) -> &'static str {
        if self.token() == self.own.load(Ordering::SeqCst) {
            "own"
        } else {
            "taken"
        }
    }

    /// `stall` polls the task row until it reads another token than the holder's or `bound` milliseconds pass,
    /// and then sleeps for the delay that `lag` selects.
    fn stall(&self, place: &str) {
        let began = self.millis();
        let due = Instant::now() + Duration::from_millis(self.bound);
        let poll = if self.lag.is_some() { 1 } else { 50 };
        while Instant::now() < due && self.holder() == "own" {
            std::thread::sleep(Duration::from_millis(poll));
        }
        std::thread::sleep(Duration::from_micros(self.lag.unwrap_or(500_000)));
        println!(
            "stall\t{place}\t{began}\t{}\t{}",
            self.millis(),
            self.holder()
        );
    }

    fn armed(&self, port: &str, place: u64) -> bool {
        let order = Ordering::SeqCst;
        let here = match place {
            IN_HELD => port == HELD,
            AT_PROVISION => port == PROVISION,
            _ => LEAVES.contains(&port),
        };
        here && self
            .place
            .compare_exchange(place, NONE, order, order)
            .is_ok()
    }
}

impl Tap for Watch {
    fn ahead(&self, port: &'static str) {
        if self.armed(port, SEND) {
            self.stall("send");
        }
        if self.armed(port, IN_HELD) {
            self.stall("held");
        }
        if self.armed(port, AT_PROVISION) {
            self.stall("provision");
        }
        let open = (self.millis(), self.holder(), self.micros());
        if port == MODEL_CALL {
            self.called.store(open.2, Ordering::SeqCst);
        }
        *self.open.lock().unwrap_or_else(PoisonError::into_inner) = Some(open);
    }

    fn behind(&self, port: &'static str, answer: &str) {
        let ended = self.micros();
        if self.armed(port, REPLY) {
            self.stall("reply");
        }
        let open = self
            .open
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (began, state, started) = open.unwrap_or((0, "unread", 0));
        println!(
            "port\t{port}\t{began}\t{}\t{state}\t{answer}\t{started}\t{ended}",
            self.millis()
        );
    }
}

/// `rows` reads the task row's token, version, state and two facts, the scope's settled spend and holds, and
/// the store's trace entries, operations, waits and notes.
pub(super) fn rows(observer: &Arc<dyn RecordStore>, task: TaskId, scope: ScopeId) -> String {
    let read = |key: RowKey| observer.get(&key).ok().flatten();
    let held = read(RowKey::Task(task)).map(|row| (row.version(), row.into_record()));
    let held = match held {
        Some((version, Record::Task(task))) => format!(
            "token {}, version {version}, {:?}, exposed {}, read_private {}",
            task.fencing_token.get(),
            task.state,
            task.exposed,
            task.read_private
        ),
        _ => "no task row".to_owned(),
    };
    let spend = match read(RowKey::Spend(scope)).map(|row| row.into_record()) {
        Some(Record::Spend(spend)) => format!(
            "settled {}, holds {}",
            spend.settled.billionths(),
            spend.holds.len()
        ),
        _ => "no spend row".to_owned(),
    };
    let all = |kind: RecordKind| observer.scan(kind).unwrap_or_default();
    let states = |kind: RecordKind| -> Vec<String> {
        let state = |row: &Record| match row {
            Record::Operation(operation) if operation.receipt.is_some() => {
                format!("{:?} with a receipt", operation.state)
            }
            Record::Operation(operation) => format!("{:?}", operation.state),
            Record::Wait(wait) => format!("{:?}", wait.state),
            _ => String::new(),
        };
        all(kind).iter().map(|row| state(row.record())).collect()
    };
    format!(
        "{held}\t{spend}\t{}\t{}\t{}\t{}",
        all(RecordKind::TraceEntry).len(),
        states(RecordKind::Operation).join(" "),
        states(RecordKind::Wait).join(" "),
        all(RecordKind::Note).len()
    )
}

pub(super) fn outcome(answer: Result<ModelOutcome, KernelError>) -> String {
    match answer {
        Ok(ModelOutcome::Answered { charge, .. }) => {
            format!("Answered, charged {}", charge.billionths())
        }
        Ok(ModelOutcome::Faulted { charge, .. }) => {
            format!("Faulted, charged {}", charge.billionths())
        }
        Ok(ModelOutcome::OverLimit) => "OverLimit".to_owned(),
        Err(error) => format!("{error:?}"),
    }
}

/// The holder's child: `kind` indexes `KINDS`, `place` indexes `PLACES`, and `bound` is the longest stall in
/// milliseconds. When `shared` is nonzero, the holder uses `dir/sink.jsonl` and waits `lag` microseconds after
/// polling ends.
pub fn acts(dir: &Path, [epoch, kind, place, bound, shared, lag, turns]: [u64; 7], ports: &Ports) {
    let (made, stop) = seat(dir, epoch, ports);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let cost = Arc::<Mutex<retrieval_wire::gate::counted::Cost>>::default();
    let counted = Arc::new(Counted::over(
        backed.world().shelf.open(),
        Arc::clone(&cost),
    ));
    let (task, scope, observer, mut wired) = {
        let world = backed.world();
        let store: Arc<dyn RecordStore> = counted.clone();
        let wired = world.shelf.ports_over(store);
        (
            world.tasks[ANA],
            world.scopes[ANA],
            world.shelf.open(),
            wired,
        )
    };
    let watch = Arc::new(Watch {
        observer: Arc::clone(&observer),
        task,
        epoch,
        own: AtomicU64::new(0),
        bound,
        place: AtomicU64::new(NONE),
        lag: (shared != 0).then_some(lag),
        open: Mutex::new(None),
        called: AtomicU64::new(0),
    });
    let tap = || -> Arc<dyn Tap> { watch.clone() };
    wired.entropy = Arc::new(InMemoryEntropy::new(41));
    wired.model_access = Arc::new(Tapped(Arc::clone(&wired.model_access), tap()));
    if shared == 1 {
        wired.destination = sink(dir);
    }
    if let Some((compute, sandbox)) = wire(dir) {
        wired.compute = compute;
        wired.sandbox = sandbox;
    }
    if let Some(blobs) = blobs(dir, Arc::clone(&wired.blob_store)) {
        wired.blob_store = blobs;
    }
    wired.destination = Arc::new(Tapped(Arc::clone(&wired.destination), tap()));
    wired.compute = Arc::new(Tapped(Arc::clone(&wired.compute), tap()));
    wired.sandbox = Arc::new(Tapped(Arc::clone(&wired.sandbox), tap()));
    let worker = WorkerId::mint(at(), 0x900).expect("the start lies inside the id range");
    let kernel = Kernel::new(wired, worker);
    begin(&stop);
    let lease = loop {
        match kernel.claim(task) {
            Ok(lease) => break lease,
            Err(error) => {
                println!("claim\t{}\t{error:?}", watch.millis());
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };
    watch.own.store(lease.token.get(), Ordering::SeqCst);
    let claimed = watch.millis();
    let verb = KINDS[kind as usize % KINDS.len()];
    let run = RunId::mint(at(), 0x901).expect("the start lies inside the id range");
    let effect = EffectKind::new("comment").expect("an effect kind inside its bound");
    let effect = EffectRequest::new(effect, tracker(), b"a report".to_vec());
    let prepared = match verb {
        "model" => kernel.begin_run(&lease, run, &[]).map(|_| None),
        "effect" => kernel.request_effect(&lease, effect).map(Some),
        _ => Ok(None),
    };
    if let Err(error) = &prepared {
        println!("prepare\t{error:?}");
    }
    println!("claimed\t{claimed}\t{}", lease.token.get());
    if place == READ {
        let (watch, mut first) = (Arc::clone(&watch), true);
        let hook = move || {
            if std::mem::take(&mut first) {
                watch.stall("read");
            }
        };
        counted.hooks().after_get = Some((RowKey::Task(task), Box::new(hook)));
    } else if place == COMMIT {
        let (watch, mut first) = (Arc::clone(&watch), true);
        let hook = move |committed: &Transaction| {
            let last = committed.puts().iter().any(|put| leaves(put.record()));
            if last && std::mem::take(&mut first) {
                watch.stall("commit");
            }
        };
        counted.hooks().after_commit = Some(Box::new(hook));
    } else {
        watch.place.store(place, Ordering::SeqCst);
    }
    let entered = Arc::new(AtomicU64::new(0));
    if place == REBUILD {
        let limit = Cost::from_billionths(u64::MAX);
        let (watching, mark) = (Arc::clone(&watch), Arc::clone(&entered));
        let hook = move |committed: &Transaction| {
            if committed.puts().iter().any(|put| leaves(put.record())) {
                mark.store(watching.micros(), Ordering::SeqCst);
            }
        };
        counted.hooks().after_commit = Some(Box::new(hook));
        let (mut answered, mut started) = (0_u64, 0_u64);
        for turn in 0..turns {
            started = watch.micros();
            let asked = kernel.model_call(&lease, run, &policy(), b"Answer in one line.\n", limit);
            answered += u64::from(matches!(asked, Ok(ModelOutcome::Answered { .. })));
            if turn == 0 || turn + 1 == turns {
                println!("turn\t{}\t{}", turn + 1, outcome(asked));
            }
        }
        let entry = entered.swap(0, Ordering::SeqCst);
        let ahead_of_entry = entry.saturating_sub(started);
        let span = watch.called.load(Ordering::SeqCst).saturating_sub(entry);
        println!(
            "turns\t{answered}\t{}\t{ahead_of_entry}\t{span}",
            watch.millis()
        );
        let spent = {
            let cost = cost.lock().unwrap_or_else(PoisonError::into_inner);
            let (mut gets, mut commits, mut nanos) = (0_u64, 0_u64, [0_u64; 3]);
            for (tally, span) in cost.by.iter().zip(&cost.nanos) {
                gets += tally.gets;
                commits += tally.commits;
                nanos[0] += span.gets;
                nanos[1] += span.pages;
                nanos[2] += span.commits;
            }
            let [in_gets, in_pages, in_commits] = nanos.map(|nanos| nanos / 1_000);
            format!("{gets}\t{in_gets}\t{in_pages}\t{commits}\t{in_commits}")
        };
        println!("spent\t{spent}");
        let term = lease.expires_at.as_millis().saturating_sub(START + AHEAD) * 1_000;
        let due = (term + bound + lag).saturating_sub(ahead_of_entry + span / 2);
        while watch.micros() + 2_000 < due {
            std::thread::sleep(Duration::from_micros(500));
        }
        while watch.micros() < due {
            std::hint::spin_loop();
        }
        println!("due\t{due}\t{}\t{term}", watch.micros());
    }
    let began = watch.millis();
    let answer = match (verb, prepared) {
        ("model", Ok(_)) => {
            let limit = Cost::from_billionths(u64::MAX);
            let ask = b"Answer in one line.\n";
            outcome(kernel.model_call(&lease, run, &policy(), ask, limit))
        }
        ("effect", Ok(Some(id))) => match kernel.dispatch(&lease, id) {
            Ok(state) => format!("{state:?}"),
            Err(error) => format!("{error:?}"),
        },
        ("tool", Ok(_)) => match kernel.run_tool(&lease, ToolRequest::new(vec![COMMAND_V1, 7])) {
            Ok(id) => format!("Ok {id}"),
            Err(error) => format!("{error:?}"),
        },
        _ => "not prepared".to_owned(),
    };
    let (ended, state) = (watch.millis(), watch.holder());
    println!("verb\t{answer}\t{began}\t{ended}\t{state}");
    if place == REBUILD {
        let (entry, called) = (entered.load(Ordering::SeqCst), &watch.called);
        println!("entry\t{entry}\t{}", called.load(Ordering::SeqCst));
    }
    println!("rows\t{}", rows(&observer, task, scope));
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("last\t{}", rows(&observer, task, scope));
    println!("waits\t{}", waits(&*observer));
    println!("done");
}

const SINK: &str = "sink.jsonl";

fn sink(dir: &Path) -> Arc<dyn Destination> {
    let opened = FileDestination::open(&dir.join(SINK));
    Arc::new(opened.expect("the destination's file opens"))
}

/// The next holder's child sleeps `lag` microseconds between claiming the lease and requesting the effect.
pub fn follows(dir: &Path, [epoch, _, _, _, _, lag, _]: [u64; 7], ports: &Ports) {
    let (made, stop) = seat(dir, epoch, ports);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let (task, scope, observer, mut wired) = {
        let world = backed.world();
        (
            world.tasks[ANA],
            world.scopes[ANA],
            world.shelf.open(),
            world.shelf.ports(),
        )
    };
    let watch = Arc::new(Watch {
        observer: Arc::clone(&observer),
        task,
        epoch,
        own: AtomicU64::new(0),
        bound: 0,
        place: AtomicU64::new(NONE),
        lag: Some(lag),
        open: Mutex::new(None),
        called: AtomicU64::new(0),
    });
    wired.entropy = Arc::new(InMemoryEntropy::new(43));
    wired.destination = Arc::new(Tapped(sink(dir), watch.clone()));
    let blobs = Arc::clone(&wired.blob_store);
    let worker = WorkerId::mint(at(), 0x910).expect("the start lies inside the id range");
    let kernel = Kernel::new(wired, worker);
    begin(&stop);
    let held = observer.get(&RowKey::Task(task)).ok().flatten();
    if let Some(Record::Task(row)) = held.map(|row| row.into_record()) {
        let put = blobs.put(row.compartment, b"a report");
        println!("payload\t{}", put.is_ok());
    }
    let lease = loop {
        match kernel.claim(task) {
            Ok(lease) => break lease,
            Err(_) if stop.load(Ordering::SeqCst) => return println!("done"),
            Err(_) => std::thread::sleep(Duration::from_micros(500)),
        }
    };
    watch.own.store(lease.token.get(), Ordering::SeqCst);
    let claimed = watch.micros();
    std::thread::sleep(Duration::from_micros(lag));
    let effect = EffectKind::new("comment").expect("an effect kind inside its bound");
    let effect = EffectRequest::new(effect, tracker(), b"a report".to_vec());
    let asked = watch.micros();
    let id = kernel.request_effect(&lease, effect);
    let began = watch.micros();
    let answer = match id.map(|id| kernel.dispatch(&lease, id)) {
        Ok(Ok(state)) => format!("{state:?}"),
        Ok(Err(error)) => format!("{error:?}"),
        Err(error) => format!("at request_effect: {error:?}"),
    };
    let ended = watch.micros();
    println!(
        "claimed\t{}\t{}\t{claimed}\t{asked}",
        claimed / 1_000,
        lease.token.get()
    );
    println!("verb\t{answer}\t{began}\t{ended}");
    println!("rows\t{}", rows(&observer, task, scope));
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("done");
}

pub struct Lay {
    pub writers: usize,
    pub kind: u64,
    pub place: u64,
    pub seconds: u64,
    /// `Some((old, next))` plays both holders over one file destination with these lags in microseconds.
    pub shared: Option<(u64, u64)>,
    pub backend: Option<(u64, u64)>,
}

pub const HEAD: &str = "inside\twriting processes beside the holder\tthe verb\tthe place of the stall\tthe holder claimed at, milliseconds\tthe verb began\tthe stall began\tthe stall ended\tthe seeking worker claimed at\tthe verb ended\tthe verb's answer\tport calls that started while the task row held another token\tevery port call: the port, its start, its end, the task row's token state at its start, its answer\tbehind the verb: the task row\tthe spend row\ttrace entries\toperations\twaits\tnotes\tat the play's end: the task row\tthe spend row\ttrace entries\toperations\twaits\tnotes\twith shared: the old holder's lag, microseconds\tthe next holder's lag\tlines of the destination's file\tkeys on them\tthe next holder's answer\tits dispatch began, microseconds\tended\tthe next holder's port calls\tbehind its verb: the task row\tthe spend row\ttrace entries\toperations\twaits\tnotes\twith backend: the old holder's lag, microseconds\tthe next holder's run asks\tinstances at the backend\tof them live\teach instance\tjobs at the backend\teach job and its instance\tthe store's waits at the play's end\tthe next holder's port calls\tthe next holder's passes\tthe backend's requests in order";

fn after(line: Option<&String>, skip: usize) -> String {
    let cells = line.map(|line| line.split('\t').skip(skip).collect::<Vec<_>>());
    cells.map_or(String::new(), |cells| cells.join("\t"))
}

fn first(lines: &[String], word: &str) -> Option<String> {
    let found = lines.iter().find(|line| line.starts_with(word));
    found.cloned()
}

pub fn inside(root: &Path, lay: &Lay, ports: &Ports) -> String {
    let dir = root.join(format!("inside-{}-{}", std::process::id(), wall_micros()));
    {
        let made = set(LAY, &Store::Kept(dir.clone()), ports);
        let Hands { peer, .. } = hands(&made.gate);
        let (second, _) = second_lease(&made);
        peer.cancel_task(second.task)
            .expect("the second task is cancelled");
        roomy(&made);
    }
    let epoch = wall_micros();
    let (both, old, next) = match (lay.shared, lay.backend) {
        (Some((old, next)), _) => (1, old, next),
        (None, Some((old, next))) => (2, old, next),
        (None, None) => (0, 0, 0),
    };
    let backend = lay.backend.map(|_| {
        let made = FsBlobStore::create(&dir.join(BLOBS), Durability::Full);
        drop(made.expect("the blob store is made"));
        let backend = Arc::new(Backend::start());
        let listener = UnixListener::bind(dir.join(SOCKET)).expect("the backend's socket binds");
        job_wire::far::serve(&backend, listener, BOUND);
        let ticking = Arc::clone(&backend);
        std::thread::spawn(move || {
            loop {
                let elapsed = wall_micros().saturating_sub(epoch) / 1_000;
                ticking.set_clock(START + AHEAD + elapsed);
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        backend
    });
    if lay.shared.is_some() {
        std::fs::File::create(dir.join(SINK)).expect("the destination's file is made empty");
    }
    let numbers = [
        epoch,
        lay.kind,
        lay.place,
        lay.seconds * 1_000,
        both,
        old,
        0,
    ];
    let mut holder = Seat::spawn("inside", &dir, numbers);
    let mut writers: Vec<Seat> = (0..lay.writers)
        .map(|place| Seat::spawn("writer", &dir, [epoch, 0, 10 + place as u64, 0, 0, 0, 0]))
        .collect();
    let mut seeker = match (lay.shared, lay.backend) {
        (Some(_), _) => Seat::spawn("next", &dir, [epoch, 0, 0, 0, 1, next, 0]),
        (None, Some(_)) => Seat::spawn("worker", &dir, [epoch, 100_000, 2, next, 3, 0, 0]),
        (None, None) => Seat::spawn("worker", &dir, [epoch, 100_000, 2, 0, 0, 0, 0]),
    };
    holder.tell("go");
    let claimed = holder.until("claimed", SET_UP);
    for seat in &mut writers {
        seat.tell("go");
    }
    seeker.tell("go");
    let verb = holder.until("verb", Duration::from_secs(lay.seconds + 30));
    std::thread::sleep(Duration::from_secs(3));
    let (_, mut kept) = holder.end();
    kept.extend(claimed.iter().cloned());
    kept.extend(verb.iter().cloned());
    trace("holder", &kept);
    let (_, sought) = seeker.end();
    trace("seeker", &sought);
    for seat in writers {
        let _ = seat.end();
    }
    let wall = first(&sought, "wall").map_or(0, |line| number(&line, 1));
    let taken = first(&sought, "claimed").map_or("never".to_owned(), |line| {
        (wall + number(&line, 1)).to_string()
    });
    let stall = first(&kept, "stall").unwrap_or_default();
    let calls: Vec<&String> = kept
        .iter()
        .filter(|line| line.starts_with("port"))
        .collect();
    let stale = calls
        .iter()
        .filter(|line| field(line, 4) == "taken")
        .count();
    let calls: Vec<String> = calls
        .iter()
        .map(|line| line.split('\t').skip(1).collect::<Vec<_>>().join(" | "))
        .collect();
    let verb = verb.unwrap_or_default();
    let joined = |lines: &[String]| -> String {
        let ports = lines.iter().filter(|line| line.starts_with("port"));
        let ports = ports.map(|line| line.split('\t').skip(1).collect::<Vec<_>>().join(" | "));
        ports.collect::<Vec<_>>().join("; ")
    };
    let shared = lay.shared.map_or(String::new(), |(old, next)| {
        let held = std::fs::read_to_string(dir.join(SINK)).unwrap_or_default();
        let mut keys: Vec<&str> = held
            .lines()
            .filter_map(|line| line.split('"').nth(3))
            .collect();
        let lines = keys.len();
        keys.sort_unstable();
        keys.dedup();
        format!(
            "\t{old}\t{next}\t{lines}\t{}\t{}\t{}\t{}",
            keys.len(),
            after(first(&sought, "verb").as_ref(), 1),
            joined(&sought),
            after(first(&sought, "rows").as_ref(), 1),
        )
    });
    let held = backend.map_or(String::new(), |backend| {
        let instances = backend.instances();
        let live = instances.iter().filter(|row| row.live).count();
        let each = instances.iter().map(|row| {
            let state = if row.live { "live" } else { "ended" };
            format!("{} until {} {state}", row.handle, row.until)
        });
        let each: Vec<String> = each.collect();
        let jobs = backend.jobs();
        let job = |job: &job_wire::backend::JobRow| {
            format!("{} on {}", job_wire::correlation(job.id), job.handle)
        };
        let jobs: Vec<String> = jobs.iter().map(job).collect();
        let passes = sought.iter().filter(|line| {
            let word = line.split('\t').next().unwrap_or("");
            ["claimed", "started", "relayed", "ended", "reply"].contains(&word)
        });
        let passes: Vec<String> = passes.map(|line| line.replace('\t', " ")).collect();
        let filler = if lay.shared.is_some() {
            ""
        } else {
            "\t\t\t\t\t\t\t\t\t\t\t\t\t\t"
        };
        format!(
            "{filler}\t{old}\t{next}\t{}\t{live}\t{}\t{}\t{}\t{}\t{}\t{}\t{:?}",
            instances.len(),
            each.join(", "),
            jobs.len(),
            jobs.join(", "),
            after(first(&sought, "waits").as_ref(), 1),
            joined(&sought),
            passes.join("; "),
            backend.asked(),
        )
    });
    format!(
        "inside\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{taken}\t{}\t{}\t{stale}\t{}\t{}\t{}{shared}{held}",
        lay.writers,
        KINDS[lay.kind as usize % KINDS.len()],
        PLACES[lay.place as usize % PLACES.len()],
        claimed.map_or(0, |line| number(&line, 1)),
        number(&verb, 2),
        number(&stall, 2),
        number(&stall, 3),
        number(&verb, 3),
        field(&verb, 1),
        calls.join("; "),
        after(first(&kept, "rows").as_ref(), 1),
        after(first(&kept, "last").as_ref(), 1),
    )
}

pub const CLOCK_HEAD: &str = "clock\tthe run's label\tcalls that answered\tcalls refused\tthe first refusal\treadings of the store's clock\ta reading: the median, nanoseconds\tthe ninth decile\tthe least\ta call: the median, microseconds\tmedian nanoseconds and count: the verb's first read to compute.held\tthat read to the reading ahead of sandbox_of\tthat reading to compute.held\tthe verb's last fenced commit to its adapter call\tthat commit to the last reading ahead of the call\tthat reading to the adapter call\tcompute.held: its length\tthe reading ahead of sandbox_of to compute.held's return\tthe verb\tthe compute and sandbox adapters\tthe calls' sum, milliseconds\tthe longest call, microseconds";

fn at_tenth(sorted: &[u64], tenths: usize) -> u64 {
    let place = sorted.len().saturating_sub(1) * tenths / 10;
    sorted.get(place).copied().unwrap_or(0)
}

struct Stamps {
    base: Arc<Counted>,
    at: Mutex<Vec<(&'static str, u64)>>,
}

impl Stamps {
    fn push(&self, name: &'static str) {
        let at = self.base.nanos();
        let mut stamped = self.at.lock().unwrap_or_else(PoisonError::into_inner);
        stamped.push((name, at));
    }

    fn take(&self) -> Vec<(&'static str, u64)> {
        std::mem::take(&mut *self.at.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Tap for Stamps {
    fn ahead(&self, port: &'static str) {
        self.push(port);
    }

    fn behind(&self, port: &'static str, _: &str) {
        if port == HELD {
            self.push(HELD_END);
        }
    }
}

const HELD_END: &str = "compute.held returned";

pub fn clock(root: &Path, calls: u64, label: &str, kind: u64, far: bool, ports: &Ports) -> String {
    let dir = root.join(format!("clock-{}-{}", std::process::id(), wall_micros()));
    {
        let made = set(LAY, &Store::Kept(dir.clone()), ports);
        let Hands { peer, .. } = hands(&made.gate);
        let (second, _) = second_lease(&made);
        peer.cancel_task(second.task)
            .expect("the second task is cancelled");
        roomy(&made);
    }
    let (made, stop) = seat(&dir, wall_micros(), ports);
    let backed = made.gate.backed().expect("a gate over the kernel");
    let counted = Arc::new(Counted::over(backed.world().shelf.open(), Arc::default()));
    let (task, mut wired) = {
        let world = backed.world();
        let store: Arc<dyn RecordStore> = counted.clone();
        (world.tasks[ANA], world.shelf.ports_over(store))
    };
    wired.entropy = Arc::new(InMemoryEntropy::new(47));
    let stamps = Arc::new(Stamps {
        base: Arc::clone(&counted),
        at: Mutex::default(),
    });
    let tap = || -> Arc<dyn Tap> { stamps.clone() };
    let _backend = far.then(|| {
        let backend = Backend::start();
        backend.set_clock(START + AHEAD);
        let listener = UnixListener::bind(dir.join(SOCKET)).expect("the backend's socket binds");
        job_wire::far::serve(&backend, listener, BOUND);
        backend
    });
    if let Some((compute, sandbox)) = wire(&dir) {
        wired.compute = compute;
        wired.sandbox = sandbox;
    }
    wired.model_access = Arc::new(Tapped(Arc::clone(&wired.model_access), tap()));
    wired.destination = Arc::new(Tapped(Arc::clone(&wired.destination), tap()));
    wired.compute = Arc::new(Tapped(Arc::clone(&wired.compute), tap()));
    wired.sandbox = Arc::new(Tapped(Arc::clone(&wired.sandbox), tap()));
    let (read, put) = (Arc::clone(&stamps), Arc::clone(&stamps));
    counted.hooks().after_get = Some((RowKey::Task(task), Box::new(move || read.push("get"))));
    let hook = move |_: &Transaction| put.push("commit");
    counted.hooks().after_commit = Some(Box::new(hook));
    let worker = WorkerId::mint(at(), 0x920).expect("the start lies inside the id range");
    let kernel = Kernel::new(wired, worker);
    let lease = loop {
        match kernel.claim(task) {
            Ok(lease) => break lease,
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let before = counted.clock_nanos().len();
    let (mut took, mut refused, mut cause) = (Vec::new(), 0_u64, String::new());
    let mut spans: [Vec<u64>; 8] = Default::default();
    let verb = KINDS[kind as usize % KINDS.len()];
    let leaf = LEAVES[kind as usize % LEAVES.len()];
    let run = RunId::mint(at(), 0x921).expect("the start lies inside the id range");
    if verb == "model"
        && let Err(error) = kernel.begin_run(&lease, run, &[])
    {
        cause = format!("at begin_run: {error:?}");
    }
    for round in 0..calls {
        let effect = EffectKind::new(&format!("comment-{round}"));
        let report = format!("a report {round}").into_bytes();
        let asked = match (verb, effect) {
            ("effect", Ok(effect)) => {
                let request = EffectRequest::new(effect, tracker(), report);
                Some(kernel.request_effect(&lease, request))
            }
            ("effect", Err(_)) => Some(Err(KernelError::Refused)),
            _ => None,
        };
        let seen = counted.clock_nanos().len();
        stamps.take();
        let started = Instant::now();
        let call = match (verb, asked) {
            ("model", _) => {
                let limit = Cost::from_billionths(u64::MAX);
                let ask = b"Answer in one line.\n";
                match kernel.model_call(&lease, run, &policy(), ask, limit) {
                    Ok(ModelOutcome::Answered { .. }) => Ok(()),
                    other => Err(outcome(other)),
                }
            }
            ("effect", Some(Ok(id))) => match kernel.dispatch(&lease, id) {
                Ok(OperationState::Confirmed) => Ok(()),
                other => Err(format!("{other:?}")),
            },
            ("effect", Some(Err(error))) => Err(format!("at request_effect: {error:?}")),
            _ => {
                let call = kernel.run_tool(&lease, ToolRequest::new(vec![COMMAND_V1, 7]));
                call.map(drop).map_err(|error| format!("{error:?}"))
            }
        };
        let micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        match call {
            Ok(()) => took.push(micros),
            Err(error) => {
                refused += 1;
                if cause.is_empty() {
                    cause = error;
                }
            }
        }
        let readings = counted.clock_nanos().split_off(seen);
        let stamped = stamps.take();
        let first = |name: &str| {
            let found = stamped.iter().find(|(port, _)| *port == name);
            found.map(|(_, at)| *at)
        };
        let between = |from: u64, to: u64| -> Vec<(u64, u64)> {
            let inside = readings
                .iter()
                .filter(|(start, end)| *start >= from && *end <= to);
            inside.copied().collect()
        };
        let leave = first(leaf);
        let commits = stamped.iter().filter(|(name, _)| *name == "commit");
        let ahead = commits.filter(|(_, at)| leave.is_some_and(|leave| *at <= leave));
        let commit = ahead.map(|(_, at)| *at).next_back();
        if let (Some(commit), Some(leave)) = (commit, leave) {
            spans[3].push(leave.saturating_sub(commit));
            if let Some((start, end)) = between(commit, leave).last().copied() {
                spans[4].push(start - commit);
                spans[5].push(leave - end);
            }
        }
        let (Some(read), Some(held), Some(back)) = (first("get"), first(HELD), first(HELD_END))
        else {
            continue;
        };
        spans[0].push(held.saturating_sub(read));
        spans[6].push(back.saturating_sub(held));
        if let [_, (start, end)] = between(read, held)[..] {
            spans[1].push(start - read);
            spans[2].push(held - end);
            spans[7].push(back - end);
        }
    }
    stop.store(true, Ordering::SeqCst);
    let readings = counted.clock_nanos().split_off(before);
    let mut readings: Vec<u64> = readings.iter().map(|(start, end)| end - start).collect();
    readings.sort_unstable();
    took.sort_unstable();
    let medians = spans.map(|mut span| {
        span.sort_unstable();
        format!(
            "{} ({} to {}) of {}",
            at_tenth(&span, 5),
            at_tenth(&span, 0),
            at_tenth(&span, 10),
            span.len()
        )
    });
    let wires = if far {
        "job-wire over a socket"
    } else {
        "in memory"
    };
    let (sum, longest) = (took.iter().sum::<u64>() / 1_000, at_tenth(&took, 10));
    format!(
        "clock\t{label}\t{}\t{refused}\t{cause}\t{}\t{}\t{}\t{}\t{}\t{}\t{verb}\t{wires}\t{sum}\t{longest}",
        took.len(),
        readings.len(),
        at_tenth(&readings, 5),
        at_tenth(&readings, 9),
        at_tenth(&readings, 0),
        at_tenth(&took, 5),
        medians.join("\t"),
    )
}
