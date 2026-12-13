//! `publisher::uncertain_write`: the kernel over the in-memory ports and the file destination, with a holder's
//! store handle killed right after the file accepted its write, at two cuts, then a lost response and a dropped
//! request. Each successor's first lookup fails before its second finds the line. The file is the destination's
//! own and ends with three lines of three distinct keys.
//!
//! The wrapper below implements the destination port under the package's `tests/`; the package's `src/`
//! implements no port.

use std::cell::Cell;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordStore, Transaction,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, Cost, DeliveryKey, DestinationId, EffectKind,
    EventKind, Key, Operation, OperationId, OperationState, Receipt, Scope, ScopeId, Serves,
    SourceCursor, SourceId, TaskId, Timestamp, WorkerId,
};
use tod_core::verbs::{EffectRequest, Lease};
use tod_destination_file::FileDestination;
use tod_kernel::{Kernel, KernelError};

/// The store clock's reading when the fixture is made.
const START: u64 = 1_000_000;

/// The fixture's own ids take the draws up to this one, the scope 1; each worker id, the binder's first, takes
/// the next draw.
const FIXTURE_DRAWS: u128 = 1;

/// `TOD_SEED` as a decimal unsigned 64-bit value, 0 when unset; any other text fails the case.
fn tod_seed() -> u64 {
    let Some(text) = std::env::var_os("TOD_SEED") else {
        return 0;
    };
    let text = text.to_string_lossy();
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let seed = text.parse::<u64>().ok().filter(|_| digits);
    seed.unwrap_or_else(|| panic!("TOD_SEED={text:?} is not a decimal unsigned 64-bit value"))
}

/// The case's stream of choices: SplitMix64 over the seed with the case's label folded in by FNV-1a.
fn stream(seed: u64, label: &str) -> InMemoryEntropy {
    let folded = label.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    InMemoryEntropy::new(seed ^ folded)
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The destination file. With `TOD_TEST_DESTINATION` set, the file it names, which the case leaves in place; a
/// relative value resolves against the package's directory, where Cargo runs the case. Unset, a new file in a
/// new directory under the target's temporary directory, which `finish` removes by name after the run. Either
/// file holds zero bytes at the start.
struct Target {
    file: PathBuf,
    made: Option<PathBuf>,
}

impl Target {
    fn new(seed: u64) -> Self {
        match std::env::var_os("TOD_TEST_DESTINATION") {
            Some(named) => {
                let file = PathBuf::from(named);
                let found = fs::metadata(&file).ok().filter(fs::Metadata::is_file);
                let Some(found) = found else {
                    let at = std::env::current_dir();
                    let rule = "TOD_TEST_DESTINATION names a file";
                    panic!("{rule}: {file:?} is no file, read from {at:?}");
                };
                let rule = "the destination file holds no byte at the start";
                assert_eq!(found.len(), 0, "{rule}: {file:?}");
                Self { file, made: None }
            }
            None => {
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .expect("a time after the epoch");
                let pid = std::process::id();
                let name = format!("tod-uncertain-write-{seed}-{pid}-{}", nanos.as_nanos());
                let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
                fs::create_dir(&dir)
                    .unwrap_or_else(|error| panic!("make the new directory {dir:?}: {error}"));
                let file = dir.join("destination.jsonl");
                File::create_new(&file)
                    .unwrap_or_else(|error| panic!("make the new file {file:?}: {error}"));
                Self {
                    file,
                    made: Some(dir),
                }
            }
        }
    }

    fn finish(self) {
        if let Some(dir) = self.made {
            fs::remove_file(&self.file).expect("remove the case's file");
            fs::remove_dir(&dir).expect("remove the case's directory");
        }
    }

    /// Each line of the file, in a file that is empty or ends with a line end. Each line is parsed with
    /// `serde_json` as an object with its five text fields, and the line the test builds from them in their order
    /// equals the line's bytes, so a blank line, a carriage return or a repeated or extra field fails.
    fn lines(&self) -> Vec<Line> {
        let text = fs::read_to_string(&self.file).expect("read the destination file");
        let rule = "the destination file ends with a line end";
        assert!(text.is_empty() || text.ends_with('\n'), "{rule}: {text:?}");
        let parsed = text.split_terminator('\n').map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
            let object = value.as_object().expect("a JSON object");
            let text = |name: &str| {
                let field = object.get(name).and_then(serde_json::Value::as_str);
                field
                    .unwrap_or_else(|| panic!("a line with a text {name}: {line}"))
                    .to_owned()
            };
            let parsed = Line {
                key: text("key"),
                destination: text("destination"),
                payload: text("payload"),
                payload_hash: text("payload_hash"),
                receipt: text("receipt"),
            };
            let built = format!(
                concat!(
                    r#"{{"key":"{}","destination":"{}","payload":"{}","#,
                    r#""payload_hash":"{}","receipt":"{}"}}"#,
                ),
                parsed.key, parsed.destination, parsed.payload, parsed.payload_hash, parsed.receipt,
            );
            assert_eq!(line, built, "the five fields, each once, in their order");
            parsed
        });
        parsed.collect()
    }
}

struct Line {
    key: String,
    destination: String,
    payload: String,
    payload_hash: String,
    receipt: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verb {
    Deliver,
    Lookup,
}

/// Every call of every wrapper of the case: the handle's label, the verb and the operation id.
type Log = Arc<Mutex<Vec<(&'static str, Verb, OperationId)>>>;

/// The fault a wrapper places: `FailLookup` on its next `lookup`, every other one on its next `deliver`.
#[derive(Clone, Copy, Debug)]
enum Fault {
    /// After the file's `deliver` returned `Ok`, the handle's store refuses every commit past its count of
    /// that moment.
    Kill,
    /// The file's `deliver` runs and its answer is replaced by an unknown outcome.
    Lose,
    /// The call answers an unknown outcome before the file is called.
    Drop,
    /// The `lookup` answers `Unavailable` before the file is called.
    FailLookup,
}

/// The destination port over one handle of the file: it logs each call with its handle's label and places
/// the armed fault.
struct Wrapped {
    label: &'static str,
    file: FileDestination,
    store: Arc<InMemoryRecordStore>,
    log: Log,
    fault: Mutex<Option<Fault>>,
}

fn unknown() -> PortError {
    PortError::new(
        PortErrorKind::OutcomeUnknown,
        "the wrapper answers an unknown outcome",
    )
}

impl Destination for Wrapped {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        locked(&self.log).push((self.label, Verb::Deliver, operation.id));
        let fault = locked(&self.fault).take_if(|fault| !matches!(fault, Fault::FailLookup));
        if matches!(fault, Some(Fault::Drop)) {
            return Err(unknown());
        }
        let delivered = self.file.deliver(operation, payload);
        match fault {
            Some(Fault::Kill) if delivered.is_ok() => self.store.kill_after(self.store.commits()),
            Some(Fault::Lose) => {
                let rule = "the file accepts the write whose response is lost";
                assert!(delivered.is_ok(), "{rule}: {delivered:?}");
                return Err(unknown());
            }
            _ => {}
        }
        delivered
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        locked(&self.log).push((self.label, Verb::Lookup, operation.id));
        let failed = locked(&self.fault).take_if(|fault| matches!(fault, Fault::FailLookup));
        if failed.is_some() {
            let detail = "the wrapper fails the lookup";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        }
        self.file.lookup(operation)
    }
}

/// One worker: a kernel over a store handle and a file handle of its own.
struct Handle {
    kernel: Kernel,
    destination: Arc<Wrapped>,
}

impl Handle {
    fn arm(&self, fault: Fault) {
        *locked(&self.destination.fault) = Some(fault);
    }

    #[track_caller]
    fn fired(&self) {
        assert!(
            locked(&self.destination.fault).is_none(),
            "{} took its armed fault",
            self.destination.label
        );
    }
}

/// The four destination texts, one for each operation, so that the four keys differ.
const CUT_DISPATCH: &str = "cut-dispatch";
const CUT_RECONCILE: &str = "cut-reconcile";
const LOST: &str = "lost-response";
const DROPPED: &str = "dropped-request";

/// The fixture: one scope that reads its compartment and publishes to the four destinations, one source, one
/// task bound from one goal event, and the observer handle of the store, over which no kernel runs.
struct World {
    ports: InMemoryPorts,
    target: Target,
    scope: ScopeId,
    task: TaskId,
    kind: EffectKind,
    log: Log,
    /// The last draw a worker id took.
    draws: Cell<u128>,
}

impl World {
    fn new(seed: u64) -> Self {
        let ports = InMemoryPorts::new(seed);
        let at = Timestamp::from_millis(START);
        ports.record_store().set(at);
        let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
        let compartment = CompartmentId::of(scope);
        let texts = [CUT_DISPATCH, CUT_RECONCILE, LOST, DROPPED];
        let authority = texts.iter().fold(
            Authority::empty().with_read(compartment),
            |authority, text| {
                authority.with_publish(DestinationId::new(text).expect("a destination text"))
            },
        );
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let source = SourceId::new("ci").expect("a source name");
        let scope_row = Scope::new(scope, authority, budget, compartment, at);
        let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, at);
        let setup = Transaction::new()
            .put(Record::Scope(scope_row), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
        assert_eq!(
            ports.record_store().commit(setup),
            Ok(()),
            "the fixture's rows"
        );
        let binder = WorkerId::mint(at, FIXTURE_DRAWS + 1).expect("a time inside the id range");
        let binder = Kernel::new(ports.worker().ports(), binder);
        let kind = EventKind::new("build").expect("a valid label");
        let key = DeliveryKey::new("goal-1").expect("a delivery key");
        ports
            .intake()
            .push(&source, Arrival::new(key, kind, vec![], b"goal".to_vec()));
        let outcome = binder.intake(&source, 8).expect("intake answers");
        let [event] = outcome.stored[..] else {
            panic!("intake stored {:?} for one arrival", outcome.stored);
        };
        let task = binder
            .bind(event)
            .expect("bind answers")
            .expect("a new task");
        Self {
            ports,
            target: Target::new(seed),
            scope,
            task,
            kind: EffectKind::new("comment").expect("a valid label"),
            log: Arc::default(),
            draws: Cell::new(FIXTURE_DRAWS + 1),
        }
    }

    fn observer(&self) -> &InMemoryRecordStore {
        self.ports.record_store()
    }

    /// A worker with fresh handles: its own store handle, its own `open` of the file, and its own kernel.
    fn handle(&self, label: &'static str) -> Handle {
        let store = Arc::new(self.observer().worker());
        let file = FileDestination::open(&self.target.file).expect("open the destination file");
        let destination = Arc::new(Wrapped {
            label,
            file,
            store: store.clone(),
            log: self.log.clone(),
            fault: Mutex::new(None),
        });
        let mut ports = self.ports.worker().ports();
        ports.record_store = store;
        ports.destination = destination.clone();
        let draw = self.draws.get() + 1;
        self.draws.set(draw);
        let worker = WorkerId::mint(Timestamp::from_millis(START), draw)
            .expect("a time inside the id range");
        Handle {
            kernel: Kernel::new(ports, worker),
            destination,
        }
    }

    fn operation(&self, id: OperationId) -> Operation {
        let row = self.observer().get(&Key::Operation(id)).expect("a read");
        match row.expect("a stored operation").into_record() {
            Record::Operation(operation) => operation,
            other => panic!("{other:?} under an operation key"),
        }
    }

    /// The id the fixture's own values give the action of `to`: the scope's compartment, the bound task, its
    /// goal, the effect kind and the destination.
    fn derived(&self, to: &DestinationId) -> OperationId {
        let compartment = CompartmentId::of(self.scope);
        OperationId::derive(compartment, self.task, Serves::Goal, &self.kind, to)
    }

    /// The operation's request for `text`, whose id is the derived one and whose intent is stored.
    #[track_caller]
    fn request(&self, handle: &Handle, lease: &Lease, text: &str) -> OperationId {
        let to = DestinationId::new(text).expect("a destination text");
        let payload = format!("the comment for {text}").into_bytes();
        let request = EffectRequest::new(self.kind.clone(), to.clone(), payload.clone());
        let id = self.derived(&to);
        assert_eq!(
            handle.kernel.request_effect(lease, request),
            Ok(id),
            "the derived id"
        );
        let stored = self.operation(id);
        assert_eq!(
            (stored.destination, stored.payload_hash),
            (to, ContentHash::of(&payload))
        );
        id
    }

    #[track_caller]
    fn claimed(&self, handle: &Handle) -> Lease {
        let lease = handle.kernel.claim(self.task).expect("claim answers");
        assert_eq!(lease.task, self.task, "the lease names the task");
        lease
    }

    /// Moves the store clock past the lease's expiry.
    fn expire(&self, lease: &Lease) {
        self.observer()
            .set(Timestamp::from_millis(lease.expires_at.as_millis() + 1));
    }

    fn calls(&self, label: &str) -> Vec<(Verb, OperationId)> {
        let log = locked(&self.log);
        let calls = log.iter().filter(|(by, _, _)| *by == label);
        calls.map(|&(_, verb, id)| (verb, id)).collect()
    }

    /// The receipt of the one line whose key is `id`'s, or `None` where no line holds it.
    #[track_caller]
    fn line_of(&self, id: OperationId) -> Option<String> {
        let key = hex(id.as_bytes());
        let lines = self.target.lines();
        let held: Vec<String> = lines
            .into_iter()
            .filter(|line| line.key == key)
            .map(|line| line.receipt)
            .collect();
        assert!(held.len() <= 1, "one line at most under {key}: {held:?}");
        held.into_iter().next()
    }

    #[track_caller]
    fn assert_confirmed(&self, id: OperationId) {
        let receipt = self
            .line_of(id)
            .expect("the operation's line stands in the file");
        let stored = self.operation(id);
        let confirmed = (
            OperationState::Confirmed,
            Some(Receipt::new(&receipt).expect("a receipt")),
        );
        assert_eq!(
            (stored.state, stored.receipt),
            confirmed,
            "confirmed with its line's receipt"
        );
    }
}

/// What the successor of a kill cut calls first on its taken lease.
#[derive(Clone, Copy, Debug)]
enum Cut {
    /// `dispatch` on the `Dispatched` operation.
    Dispatch,
    /// `reconcile_task`, then the same request again and `dispatch`.
    Reconcile,
}

impl Cut {
    const fn text(self) -> &'static str {
        match self {
            Self::Dispatch => CUT_DISPATCH,
            Self::Reconcile => CUT_RECONCILE,
        }
    }

    const fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Dispatch => ("holder-dispatch", "successor-dispatch"),
            Self::Reconcile => ("holder-reconcile", "successor-reconcile"),
        }
    }
}

/// One kill cut: a holder whose store handle is killed once the file accepted its write, and a successor on
/// fresh handles that confirms the write with no `deliver`. The successor's first lookup fails, which ends its
/// call with `Unavailable` and leaves the operation `Dispatched` with nothing sent; its next call finds the line.
/// The store's clock ends past the successor's lease.
fn kill_cut(world: &World, cut: Cut) -> OperationId {
    let (holder_label, successor_label) = cut.labels();
    let holder = world.handle(holder_label);
    let lease = world.claimed(&holder);
    let id = world.request(&holder, &lease, cut.text());
    holder.arm(Fault::Kill);
    let killed = holder.kernel.dispatch(&lease, id);
    assert_eq!(
        killed,
        Err(KernelError::Unavailable),
        "{cut:?}: the killed holder's dispatch"
    );
    holder.fired();
    assert!(
        holder.destination.store.killed(),
        "{cut:?}: the holder's store handle reads killed"
    );
    let stored = world.operation(id);
    let rule = "the operation reads Dispatched with no receipt";
    assert_eq!(
        (stored.state, stored.receipt),
        (OperationState::Dispatched, None),
        "{cut:?}: {rule}"
    );
    assert!(
        world.line_of(id).is_some(),
        "{cut:?}: the cut's line stands in the file"
    );
    let rule = "the log holds one deliver by the holder";
    assert_eq!(
        world.calls(holder_label),
        [(Verb::Deliver, id)],
        "{cut:?}: {rule}"
    );

    world.expire(&lease);
    let successor = world.handle(successor_label);
    let taken = world.claimed(&successor);
    successor.arm(Fault::FailLookup);
    let failed = match cut {
        Cut::Dispatch => successor.kernel.dispatch(&taken, id).map(drop),
        Cut::Reconcile => successor.kernel.reconcile_task(world.task),
    };
    let rule = "a failed lookup ends the successor's call";
    assert_eq!(failed, Err(KernelError::Unavailable), "{cut:?}: {rule}");
    successor.fired();
    let stored = world.operation(id);
    let rule = "a failed lookup leaves the operation Dispatched with no receipt";
    assert_eq!(
        (stored.state, stored.receipt),
        (OperationState::Dispatched, None),
        "{cut:?}: {rule}"
    );
    let rule = "a failed lookup sends nothing";
    assert_eq!(
        world.calls(successor_label),
        [(Verb::Lookup, id)],
        "{cut:?}: {rule}"
    );
    match cut {
        Cut::Dispatch => {
            let confirmed = successor.kernel.dispatch(&taken, id);
            assert_eq!(
                confirmed,
                Ok(OperationState::Confirmed),
                "the successor's dispatch confirms"
            );
        }
        Cut::Reconcile => {
            assert_eq!(
                successor.kernel.reconcile_task(world.task),
                Ok(()),
                "reconcile_task answers"
            );
        }
    }
    assert!(
        world.calls(successor_label)[1..].contains(&(Verb::Lookup, id)),
        "{cut:?}: the successful retry looks up the operation again"
    );
    if let Cut::Reconcile = cut {
        world.assert_confirmed(id);
        let again = world.request(&successor, &taken, cut.text());
        let confirmed = successor.kernel.dispatch(&taken, again);
        assert_eq!(
            confirmed,
            Ok(OperationState::Confirmed),
            "the request again stands confirmed"
        );
    }
    let calls = world.calls(successor_label);
    let rule = "the successor calls only lookup for this operation";
    assert!(
        calls.iter().all(|&call| call == (Verb::Lookup, id)),
        "{cut:?}: {rule}: {calls:?}"
    );
    world.assert_confirmed(id);
    world.expire(&taken);
    id
}

/// The lost response and the dropped request, on a worker that takes the task after the last successor.
fn unknown_outcomes(world: &World) -> OperationId {
    let worker = world.handle("worker");
    let lease = world.claimed(&worker);
    let lost = world.request(&worker, &lease, LOST);
    worker.arm(Fault::Lose);
    let rule = "a lost response stores Unknown";
    assert_eq!(
        worker.kernel.dispatch(&lease, lost),
        Ok(OperationState::Unknown),
        "{rule}"
    );
    worker.fired();
    assert_eq!(
        world.operation(lost).state,
        OperationState::Unknown,
        "{rule}"
    );
    assert!(
        world.line_of(lost).is_some(),
        "the lost response's line was appended"
    );
    let rule = "a reconcile confirms the lost response";
    assert_eq!(
        worker.kernel.reconcile(lost),
        Ok(OperationState::Confirmed),
        "{rule}"
    );
    world.assert_confirmed(lost);

    let dropped = world.request(&worker, &lease, DROPPED);
    let before = world.target.lines().len();
    worker.arm(Fault::Drop);
    let rule = "a dropped request stores Unknown";
    assert_eq!(
        worker.kernel.dispatch(&lease, dropped),
        Ok(OperationState::Unknown),
        "{rule}"
    );
    worker.fired();
    assert_eq!(
        world.target.lines().len(),
        before,
        "a dropped request appends no line"
    );
    assert_eq!(
        world.line_of(dropped),
        None,
        "no line holds the dropped request's key"
    );
    let rule = "an Unknown operation is never sent again";
    let again = worker.kernel.dispatch(&lease, dropped);
    assert_eq!(again, Err(KernelError::OutcomeUnknown), "{rule}");
    let rule = "a reconcile that finds no line leaves Unknown";
    assert_eq!(
        worker.kernel.reconcile(dropped),
        Ok(OperationState::Unknown),
        "{rule}"
    );
    let stored = world.operation(dropped);
    assert_eq!(
        (stored.state, stored.receipt),
        (OperationState::Unknown, None),
        "{rule}"
    );
    let calls = [
        (Verb::Deliver, lost),
        (Verb::Lookup, lost),
        (Verb::Deliver, dropped),
        (Verb::Lookup, dropped),
    ];
    assert_eq!(
        world.calls("worker"),
        calls,
        "the worker's calls, with no further deliver"
    );
    lost
}

mod publisher {
    use tod_core::ports::entropy::Entropy;
    use tod_core::records::ContentHash;

    use super::{Cut, LOST, World, hex, kill_cut, stream, tod_seed, unknown_outcomes};

    #[test]
    fn uncertain_write() {
        let seed = tod_seed();
        let order = if stream(seed, "publisher::uncertain_write").next_u128() >> 127 == 1 {
            [Cut::Reconcile, Cut::Dispatch]
        } else {
            [Cut::Dispatch, Cut::Reconcile]
        };
        eprintln!("publisher::uncertain_write: TOD_SEED={seed}, cuts {order:?}");
        let world = World::new(seed);
        eprintln!(
            "publisher::uncertain_write: the file {:?}",
            world.target.file
        );
        let first = kill_cut(&world, order[0]);
        let second = kill_cut(&world, order[1]);
        let lost = unknown_outcomes(&world);
        for id in [first, second, lost] {
            world.assert_confirmed(id);
        }

        let lines = world.target.lines();
        let keys: Vec<&str> = lines.iter().map(|line| line.key.as_str()).collect();
        let want = [first, second, lost].map(|id| hex(id.as_bytes()));
        assert_eq!(
            keys, want,
            "three lines of three distinct keys, in the drawn order of the cuts"
        );
        let texts = [order[0].text(), order[1].text(), LOST];
        for (line, text) in lines.iter().zip(texts) {
            let payload = format!("the comment for {text}").into_bytes();
            let fields = [&line.destination, &line.payload, &line.payload_hash];
            let hash = ContentHash::of(&payload);
            let want = [hex(text.as_bytes()), hex(&payload), hex(hash.as_bytes())];
            assert_eq!(
                fields,
                want.each_ref(),
                "the request's destination and payload: {text}"
            );
        }
        let receipts: Vec<&str> = lines.iter().map(|line| line.receipt.as_str()).collect();
        assert_eq!(
            receipts,
            ["line-1", "line-2", "line-3"],
            "the receipts in the order of the lines"
        );
        world.target.finish();
    }
}
