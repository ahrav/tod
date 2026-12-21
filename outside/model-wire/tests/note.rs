#![cfg(billed_cost)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, Submitted,
};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EventId,
    InstructionVersion, Key, ModelVersion, Note, RunId, Scope, ScopeId, Serves, SourceId, Spend,
    Task, TaskId, Timestamp, WorkerId,
};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};
use tod_kernel::{Kernel, KernelError};

const START: u64 = 1_800_000_000_000;
const NO_LIMIT: Cost = Cost::from_billionths(u64::MAX);
const ROOMY: u64 = 1 << 50;
const NOTE_TEXT: &[u8] = b"tod alert v1: over quote";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    None,
    ScopeRead,
    NoteRead,
    Clock,
    NoteCommit,
    ScopeMoves,
    SettleCommit,
    BlobWrite,
    EntryCommit,
    EntryTaken,
    HoldTaken,
    NoteTaken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    Answered,
    Settled,
    Spent,
}

struct Staged {
    inner: Arc<dyn RecordStore>,
    refusal: Refusal,
    stage: Mutex<Stage>,
    fired: AtomicBool,
    settled: AtomicBool,
}

impl Staged {
    fn stage(&self) -> Stage {
        *self.stage.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, stage: Stage) {
        *self.stage.lock().unwrap_or_else(PoisonError::into_inner) = stage;
    }

    fn answered(&self) {
        if self.stage() == Stage::Idle {
            self.set(Stage::Answered);
        }
    }

    fn takes(&self, refusal: Refusal) -> bool {
        let due = self.stage() == Stage::Settled && self.refusal == refusal;
        if due {
            self.set(Stage::Spent);
        }
        due
    }
}

fn refused() -> PortError {
    PortError::new(PortErrorKind::Unavailable, "made")
}

fn puts(transaction: &Transaction, kind: RecordKind) -> bool {
    let mut puts = transaction.puts().iter();
    puts.any(|put| put.record().kind() == kind)
}

impl RecordStore for Staged {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        if self.takes(Refusal::Clock) {
            return Err(refused());
        }
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        let refusal = match key {
            Key::Scope(_) => Refusal::ScopeRead,
            Key::Note(_) => Refusal::NoteRead,
            _ => Refusal::None,
        };
        if refusal != Refusal::None && self.takes(refusal) {
            return Err(refused());
        }
        if matches!(key, Key::Spend(_)) && self.stage() == Stage::Answered {
            self.set(Stage::Settled);
        }
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let answered = self.stage() == Stage::Answered;
        if answered && puts(&transaction, RecordKind::TraceEntry) {
            let first = !self.fired.swap(true, Ordering::SeqCst);
            if first && self.refusal == Refusal::EntryCommit {
                return Err(CommitError::Unavailable);
            }
            if first && self.refusal == Refusal::EntryTaken {
                let rows = transaction.puts().iter().map(|put| put.record().clone());
                let rows = rows.filter(|row| row.kind() == RecordKind::TraceEntry);
                let taken = rows.fold(Transaction::new(), |taken, row| {
                    taken.put(row, Expect::Absent)
                });
                assert_eq!(self.inner.commit(taken), Ok(()));
            }
        }
        let after = self.stage() != Stage::Idle && puts(&transaction, RecordKind::Spend);
        if after && !self.settled.swap(true, Ordering::SeqCst) {
            if self.stage() == Stage::Answered {
                self.set(Stage::Settled);
            }
            if self.refusal == Refusal::SettleCommit {
                return Err(CommitError::Unavailable);
            }
        }
        if puts(&transaction, RecordKind::Note) {
            if self.takes(Refusal::NoteCommit) {
                return Err(CommitError::Unavailable);
            }
            if self.takes(Refusal::NoteTaken) {
                let rows = transaction.puts().iter().map(|put| put.record().clone());
                let rows = rows.filter(|row| row.kind() == RecordKind::Note);
                let first = rows.fold(Transaction::new(), |first, row| {
                    first.put(row, Expect::Absent)
                });
                assert_eq!(self.inner.commit(first), Ok(()));
            }
            if self.takes(Refusal::ScopeMoves) {
                let scope = transaction
                    .puts()
                    .iter()
                    .find_map(|put| match put.record() {
                        Record::Note(note) => note.sources.first().cloned(),
                        _ => None,
                    });
                let key = scope.expect("the note names its scope");
                let row = self.inner.get(&key).expect("a read").expect("the scope");
                let version = row.version();
                let again = Transaction::new().put(row.into_record(), Expect::Version(version));
                assert_eq!(self.inner.commit(again), Ok(()));
            }
        }
        self.inner.commit(transaction)
    }
}

struct Blobs {
    inner: Arc<dyn BlobStore>,
    refuse: AtomicBool,
}

impl BlobStore for Blobs {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        if bytes.starts_with(NOTE_TEXT) && self.refuse.swap(false, Ordering::SeqCst) {
            return Err(refused());
        }
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

struct Twice {
    inner: InMemoryModelAccess,
    store: Arc<Staged>,
    seen: Mutex<Vec<(Cost, Cost)>>,
    other: Option<(Kernel, ScopeId)>,
    fault: Mutex<Option<ModelFault>>,
}

impl ModelAccess for Twice {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        self.inner.quote(model, prompt_len, max_output)
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let quote = self.quote(
            request.model,
            request.prompt.len() as u64,
            request.max_output,
        );
        let mut answer = self.inner.call(correlation, request)?;
        answer.cost = Cost::from_billionths(quote.billionths() * 2);
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push((quote, answer.cost));
        if let Some((kernel, scope)) = &self.other {
            let nothing = Cost::from_billionths(0);
            assert_eq!(kernel.settle_spend(*scope, correlation, nothing), Ok(()));
        }
        self.store.answered();
        let fault = *self.fault.lock().unwrap_or_else(PoisonError::into_inner);
        match fault {
            Some(class) => Err(ModelError::new(class, "made").with_cost(answer.cost)),
            None => Ok(answer),
        }
    }
}

struct World {
    memory: InMemoryPorts,
    kernel: Kernel,
    model: Arc<Twice>,
    scope: ScopeId,
    lease: Lease,
    run: RunId,
    policy: ModelPolicy,
}

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

fn world(refusal: Refusal, created: Timestamp) -> World {
    let memory = InMemoryPorts::new(7);
    memory.record_store().set(at());
    place(memory, refusal, created, 0)
}

fn faulting(refusal: Refusal, class: ModelFault) -> World {
    let world = world(refusal, at());
    *world
        .model
        .fault
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(class);
    world
}

fn place(memory: InMemoryPorts, refusal: Refusal, created: Timestamp, base: u128) -> World {
    let scope = ScopeId::mint(at(), base + 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(home);
    let budget = Budget::capped_at(Cost::from_billionths(ROOMY));
    let row = Record::Scope(Scope::new(scope, authority, budget, home, created));
    let put = Transaction::new().put(row, Expect::Absent);
    assert_eq!(memory.record_store().commit(put), Ok(()));
    seat(memory, scope, refusal, base)
}

fn seat(memory: InMemoryPorts, scope: ScopeId, refusal: Refusal, base: u128) -> World {
    let home = CompartmentId::of(scope);
    let task = TaskId::mint(at(), base + 2).expect("a time inside the id range");
    let row = Record::Task(Task::new(task, Serves::Goal, scope, home, at()));
    let put = Transaction::new().put(row, Expect::Absent);
    assert_eq!(memory.record_store().commit(put), Ok(()));
    let mut ports = memory.ports();
    let store = Arc::new(Staged {
        inner: ports.record_store.clone(),
        refusal,
        stage: Mutex::new(Stage::Idle),
        fired: AtomicBool::new(false),
        settled: AtomicBool::new(false),
    });
    let other = WorkerId::mint(at(), base + 5).expect("a time inside the id range");
    let other = Kernel::new(memory.ports(), other);
    let model = Arc::new(Twice {
        inner: InMemoryModelAccess::new(11),
        store: store.clone(),
        seen: Mutex::default(),
        other: (refusal == Refusal::HoldTaken).then_some((other, scope)),
        fault: Mutex::new(None),
    });
    ports.blob_store = Arc::new(Blobs {
        inner: ports.blob_store.clone(),
        refuse: AtomicBool::new(refusal == Refusal::BlobWrite),
    });
    ports.record_store = store;
    ports.model_access = model.clone();
    let worker = WorkerId::mint(at(), base + 3).expect("a time inside the id range");
    let kernel = Kernel::new(ports, worker);
    let lease = kernel.claim(task).expect("a new task is claimable");
    let run = RunId::mint(at(), base + 4).expect("a time inside the id range");
    kernel.begin_run(&lease, run, &[]).expect("the run begins");
    let model_version = ModelVersion::new("small").expect("a model name of 1 to 256 bytes");
    let rules = InstructionVersion::new("rules-1").expect("a version of 1 to 256 bytes");
    let text = b"Answer in one line.\n".to_vec();
    let policy = ModelPolicy::new(model_version, rules, text, 64);
    World {
        memory,
        kernel,
        model,
        scope,
        lease,
        run,
        policy,
    }
}

impl World {
    fn turn(&self, n: usize) -> Result<ModelOutcome, KernelError> {
        let append = format!("turn {n}: what is next?");
        let (kernel, lease) = (&self.kernel, &self.lease);
        kernel.model_call(lease, self.run, &self.policy, append.as_bytes(), NO_LIMIT)
    }

    fn last(&self) -> (Cost, Cost) {
        let seen = self
            .model
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *seen.last().expect("a call reached the adapter")
    }

    fn billed(&self) -> u64 {
        let seen = self
            .model
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        seen.iter().map(|call| call.1.billionths()).sum()
    }

    fn settles_whole(&self, n: usize) -> (Cost, Cost) {
        let outcome = self.turn(n);
        let (quote, cost) = self.last();
        assert!(cost > quote);
        let charge = match outcome {
            Ok(ModelOutcome::Answered { charge, .. } | ModelOutcome::Faulted { charge, .. }) => {
                charge
            }
            other => panic!("turn {n}: {other:?}"),
        };
        assert_eq!(charge, cost, "turn {n}");
        let spend = self.spend();
        assert_eq!(
            (spend.settled.billionths(), spend.holds.len()),
            (self.billed(), 0)
        );
        (quote, cost)
    }

    fn spend(&self) -> Spend {
        let row = self.memory.record_store().get(&Key::Spend(self.scope));
        let Some(Record::Spend(spend)) = row.expect("a read").map(|row| row.into_record()) else {
            panic!("the scope holds a spend row");
        };
        spend
    }

    fn notes(&self) -> Vec<Note> {
        let rows = self.memory.record_store().scan(RecordKind::Note);
        let rows = rows.expect("the store scans its notes").into_iter();
        let notes = rows.filter_map(|row| match row.into_record() {
            Record::Note(note) => Some(note),
            _ => None,
        });
        notes.collect()
    }

    fn texts(&self) -> Vec<String> {
        let blob_store = self.memory.ports().blob_store;
        let text = |note: &Note| {
            let blob = blob_store.get(note.compartment, &note.body);
            let bytes = blob.expect("a read").expect("the note's text");
            String::from_utf8(bytes).expect("a note's text")
        };
        self.notes().iter().map(text).collect()
    }
}

fn states(text: &str, (quote, cost): (Cost, Cost)) -> bool {
    let figures = text.split(|c: char| !c.is_ascii_digit());
    let figures: Vec<u64> = figures.filter_map(|word| word.parse().ok()).collect();
    figures.contains(&quote.billionths()) && figures.contains(&cost.billionths())
}

#[cfg(not(note_in_settle))]
const FAILED: [Refusal; 5] = [
    Refusal::ScopeRead,
    Refusal::NoteRead,
    Refusal::BlobWrite,
    Refusal::Clock,
    Refusal::NoteCommit,
];
#[cfg(not(note_in_settle))]
const MOVED: [Refusal; 1] = [Refusal::ScopeMoves];

#[cfg(note_in_settle)]
const FAILED: [Refusal; 4] = [
    Refusal::ScopeRead,
    Refusal::NoteRead,
    Refusal::BlobWrite,
    Refusal::Clock,
];
#[cfg(note_in_settle)]
const MOVED: [Refusal; 0] = [];

#[test]
fn a_refused_step_of_the_note_leaves_the_turn_and_its_charge_whole() {
    for refusal in FAILED {
        let world = world(refusal, at());
        world.settles_whole(0);
        assert_eq!(world.notes().len(), 0, "{refusal:?}");
        let second = world.settles_whole(1);
        let texts = world.texts();
        println!("{refusal:?}\t{texts:?}");
        assert_eq!(texts.len(), 1, "{refusal:?}");
        assert!(states(&texts[0], second), "{refusal:?}: {texts:?}");
    }
}

#[cfg(not(note_in_settle))]
#[test]
fn a_scope_row_that_moves_under_the_note_leaves_the_note_to_the_next_answer() {
    let world = world(Refusal::ScopeMoves, at());
    world.settles_whole(0);
    assert_eq!(world.notes().len(), 0);
    let second = world.settles_whole(1);
    let texts = world.texts();
    println!("{texts:?}");
    assert_eq!(texts.len(), 1);
    assert!(states(&texts[0], second), "{texts:?}");
    world.settles_whole(2);
    assert_eq!(world.notes().len(), 1);
}

#[test]
fn a_scope_created_past_the_id_range_takes_no_note() {
    let world = world(Refusal::None, Timestamp::from_millis(1 << 48));
    for n in 0..3 {
        world.settles_whole(n);
        assert_eq!(world.notes().len(), 0, "turn {n}");
    }
}

#[test]
fn an_answer_above_its_quote_takes_no_note_where_its_settle_was_refused() {
    let world = world(Refusal::SettleCommit, at());
    let outcome = world.turn(0);
    let (quote, _) = world.last();
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if charge == quote),
        "{outcome:?}"
    );
    let spend = world.spend();
    let holds: Vec<Cost> = spend.holds.iter().map(|hold| hold.amount).collect();
    println!("{outcome:?}\tsettled {:?}\tholds {holds:?}", spend.settled);
    assert_eq!((spend.settled.billionths(), holds), (0, vec![quote]));
    assert_eq!(world.notes().len(), 0);
    let outcome = world.turn(1);
    let second = world.last();
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if charge == second.1),
        "{outcome:?}"
    );
    let spend = world.spend();
    let holds: Vec<Cost> = spend.holds.iter().map(|hold| hold.amount).collect();
    assert_eq!((spend.settled, holds), (second.1, vec![quote]));
    let texts = world.texts();
    println!("{texts:?}");
    assert_eq!(texts.len(), 1);
    assert!(states(&texts[0], second), "{texts:?}");
}

#[test]
fn an_answer_above_its_quote_takes_no_note_where_another_writer_took_its_hold() {
    let world = world(Refusal::HoldTaken, at());
    let outcome = world.turn(0);
    let (quote, _) = world.last();
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if charge == quote),
        "{outcome:?}"
    );
    let spend = world.spend();
    println!("{outcome:?}\tsettled {:?}", spend.settled);
    assert_eq!((spend.settled.billionths(), spend.holds.len()), (0, 0));
    assert_eq!(world.notes().len(), 0);
}

#[test]
fn an_answer_above_its_quote_settles_whole_and_is_noted_where_its_entry_was_refused() {
    for refusal in [Refusal::EntryCommit, Refusal::EntryTaken] {
        let world = world(refusal, at());
        let outcome = world.turn(0);
        let (quote, cost) = world.last();
        println!("{refusal:?}\t{outcome:?}");
        assert!(matches!(outcome, Err(KernelError::Trace(_))), "{outcome:?}");
        let spend = world.spend();
        assert_eq!((spend.settled, spend.holds.len()), (cost, 0), "{refusal:?}");
        let texts = world.texts();
        assert_eq!(texts.len(), 1, "{refusal:?}");
        assert!(states(&texts[0], (quote, cost)), "{refusal:?}: {texts:?}");
    }
}

#[test]
fn a_late_output_above_its_quote_settles_whole_and_is_noted_once() {
    let world = world(Refusal::None, at());
    let mut ports = world.memory.ports();
    ports.model_access = world.model.clone();
    let worker = WorkerId::mint(at(), 3).expect("a time inside the id range");
    let nested = Kernel::new(ports, worker);
    let (lease, run, policy) = (world.lease.clone(), world.run, world.policy.clone());
    let inside = AtomicBool::new(false);
    let outcomes = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&outcomes);
    world.model.inner.on_call(Box::new(move || {
        if inside.swap(true, Ordering::SeqCst) {
            return;
        }
        let outcome = nested.model_call(&lease, run, &policy, b"a turn inside", NO_LIMIT);
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(outcome);
    }));
    let outcome = world.turn(0);
    world.model.inner.on_call(Box::new(|| {}));
    let (_, cost) = world.last();
    let inner = outcomes.lock().unwrap_or_else(PoisonError::into_inner);
    println!("outer {outcome:?}\tinner {inner:?}");
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if charge == cost),
        "{outcome:?}"
    );
    assert!(matches!(
        inner.as_slice(),
        [Ok(ModelOutcome::Answered { .. })]
    ));
    let entry = |label: TraceLabel, position: u64| {
        let key = Key::TraceEntry(run_entry_id(world.run, label, position));
        let row = world.memory.record_store().get(&key).expect("a read");
        row.is_some()
    };
    assert!(entry(TraceLabel::LateOutput, 0) && !entry(TraceLabel::Output, 0));
    assert!(entry(TraceLabel::Output, 1));
    let spend = world.spend();
    assert_eq!(
        (spend.settled.billionths(), spend.holds.len()),
        (world.billed(), 0)
    );
    assert_eq!(world.notes().len(), 1);
}

#[test]
fn the_note_text_is_the_fixed_words_then_the_quote_then_the_cost() {
    let world = world(Refusal::None, at());
    let (quote, cost) = world.settles_whole(0);
    let text = format!(
        "tod alert v1: over quote: quote {} cost {}",
        quote.billionths(),
        cost.billionths()
    );
    assert_eq!(world.texts(), [text]);
    let notes = world.notes();
    assert_eq!(notes[0].sources, [Key::Scope(world.scope)]);
    assert_eq!(notes[0].scope, world.scope);
    assert_eq!(notes[0].compartment, CompartmentId::of(world.scope));
}

#[test]
fn two_scopes_at_one_version_each_take_a_note_of_their_own() {
    let first = world(Refusal::None, at());
    let second = place(first.memory.worker(), Refusal::None, at(), 10);
    let pair = [first.settles_whole(0), second.settles_whole(0)];
    let notes = first.notes();
    let sources: Vec<Vec<Key>> = notes.iter().map(|note| note.sources.clone()).collect();
    println!("{:?}", first.texts());
    assert_eq!(notes.len(), 2);
    for (world, figures) in [&first, &second].into_iter().zip(pair) {
        assert!(sources.contains(&vec![Key::Scope(world.scope)]));
        let texts = world.texts();
        assert!(texts.iter().any(|text| states(text, figures)), "{texts:?}");
    }
}

#[test]
fn status_lists_no_alert_for_a_store_that_holds_the_note() {
    let world = world(Refusal::None, at());
    world.settles_whole(0);
    assert_eq!(world.notes().len(), 1);
    let status = world.kernel.status().expect("the status read");
    println!("{:?}", status.alerts);
    assert!(status.alerts.is_empty());
}

#[test]
fn a_note_that_another_writer_put_first_stands_as_the_one_note() {
    let world = world(Refusal::NoteTaken, at());
    let first = world.settles_whole(0);
    let texts = world.texts();
    assert_eq!(texts.len(), 1);
    assert!(states(&texts[0], first), "{texts:?}");
    world.settles_whole(1);
    assert_eq!(world.notes().len(), 1);
}

#[test]
fn a_fault_above_its_quote_meets_each_refusal_as_an_answer_does() {
    for class in [ModelFault::Server, ModelFault::Throttled] {
        for refusal in FAILED.into_iter().chain(MOVED) {
            let world = faulting(refusal, class);
            world.settles_whole(0);
            assert_eq!(world.notes().len(), 0, "{class:?} {refusal:?}");
            let second = world.settles_whole(1);
            let texts = world.texts();
            assert_eq!(texts.len(), 1, "{class:?} {refusal:?}");
            assert!(
                states(&texts[0], second),
                "{class:?} {refusal:?}: {texts:?}"
            );
        }
        let world = faulting(Refusal::SettleCommit, class);
        let outcome = world.turn(0);
        let (quote, _) = world.last();
        assert!(
            matches!(outcome, Ok(ModelOutcome::Faulted { charge, .. }) if charge == quote),
            "{class:?}: {outcome:?}"
        );
        let spend = world.spend();
        let holds: Vec<Cost> = spend.holds.iter().map(|hold| hold.amount).collect();
        assert_eq!((spend.settled.billionths(), holds), (0, vec![quote]));
        assert_eq!(world.notes().len(), 0, "{class:?}");
        let world = faulting(Refusal::EntryCommit, class);
        let outcome = world.turn(0);
        let (quote, cost) = world.last();
        println!("{class:?}\t{outcome:?}");
        assert!(matches!(outcome, Err(KernelError::Trace(_))), "{outcome:?}");
        let spend = world.spend();
        assert_eq!((spend.settled, spend.holds.len()), (cost, 0), "{class:?}");
        let texts = world.texts();
        assert_eq!(texts.len(), 1, "{class:?}");
        assert!(states(&texts[0], (quote, cost)), "{class:?}: {texts:?}");
    }
}

#[test]
fn two_threads_above_their_quotes_in_one_scope_leave_one_note() {
    for round in 0..8 {
        let first = world(Refusal::None, at());
        let second = seat(first.memory.worker(), first.scope, Refusal::None, 20);
        let start = std::sync::Barrier::new(2);
        let turns = |world: &World| -> usize {
            start.wait();
            let whole = |n: &usize| {
                let outcome = world.turn(*n);
                let (_, cost) = world.last();
                matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if charge == cost)
            };
            (0..16).filter(whole).count()
        };
        let (a, b) = std::thread::scope(|scope| {
            let a = scope.spawn(|| turns(&first));
            let b = scope.spawn(|| turns(&second));
            (a.join().expect("a thread"), b.join().expect("a thread"))
        });
        let spend = first.spend();
        let billed = first.billed() + second.billed();
        let settled = spend.settled.billionths();
        let notes = first.notes().len();
        println!(
            "round {round}\t{a} and {b} of 16 turns whole\tsettled {settled}\tbilled {billed}\t{} holds\t{notes} notes",
            spend.holds.len()
        );
        assert_eq!(notes, 1, "round {round}");
        if a + b == 32 {
            assert_eq!((settled, spend.holds.len()), (billed, 0), "round {round}");
        }
    }
}

#[cfg(note_in_settle)]
#[test]
fn a_scope_row_that_moves_under_the_settle_is_read_again_and_the_note_stands() {
    let world = world(Refusal::ScopeMoves, at());
    let first = world.settles_whole(0);
    let texts = world.texts();
    println!("{texts:?}");
    assert_eq!(texts.len(), 1);
    assert!(states(&texts[0], first), "{texts:?}");
    world.settles_whole(1);
    assert_eq!(world.notes().len(), 1);
}

#[cfg(note_in_settle)]
#[test]
fn a_commit_refused_with_the_note_in_it_leaves_the_hold_and_no_note() {
    let world = world(Refusal::NoteCommit, at());
    let outcome = world.turn(0);
    let (quote, _) = world.last();
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if charge == quote),
        "{outcome:?}"
    );
    let spend = world.spend();
    let holds: Vec<Cost> = spend.holds.iter().map(|hold| hold.amount).collect();
    println!("{outcome:?}\tsettled {:?}\tholds {holds:?}", spend.settled);
    assert_eq!((spend.settled.billionths(), holds), (0, vec![quote]));
    assert_eq!(world.notes().len(), 0);
    let outcome = world.turn(1);
    let second = world.last();
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if charge == second.1),
        "{outcome:?}"
    );
    let texts = world.texts();
    assert_eq!(texts.len(), 1);
    assert!(states(&texts[0], second), "{texts:?}");
}
