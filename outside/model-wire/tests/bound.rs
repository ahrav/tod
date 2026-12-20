use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRecovery,
    ModelRequest, Submitted,
};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, InstructionVersion, Key, ModelVersion,
    Note, RunId, Scope, ScopeId, Serves, Spend, Task, TaskId, Timestamp, TraceEntry, WorkerId,
};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};
use tod_kernel::{DenialKind, Kernel, KernelError};

const START: u64 = 1_800_000_000_000;
const NO_LIMIT: Cost = Cost::from_billionths(u64::MAX);
const ROOMY: u64 = 1 << 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flaw {
    Sound,
    CostIsTheQuote,
    CostAboveTheQuoteBy(u64),
    CostIsTwiceTheQuote,
    CostIsZero,
    QuoteIsZero,
    AnswerIsThrottled,
}

#[derive(Debug, Clone, Copy)]
struct Seen {
    quote: Cost,
    reported: Option<Cost>,
}

struct Flawed {
    inner: InMemoryModelAccess,
    flaw: Flaw,
    seen: Mutex<Vec<Seen>>,
}

impl ModelAccess for Flawed {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        match self.flaw {
            Flaw::QuoteIsZero => Cost::from_billionths(0),
            _ => self.inner.quote(model, prompt_len, max_output),
        }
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
        let answer = self.inner.call(correlation, request);
        let answer = answer.and_then(|mut answer| {
            let billionths = quote.billionths();
            answer.cost = match self.flaw {
                Flaw::Sound | Flaw::QuoteIsZero => answer.cost,
                Flaw::CostIsTheQuote => quote,
                Flaw::CostAboveTheQuoteBy(more) => Cost::from_billionths(billionths + more),
                Flaw::CostIsTwiceTheQuote => Cost::from_billionths(billionths * 2),
                Flaw::CostIsZero => Cost::from_billionths(0),
                Flaw::AnswerIsThrottled => {
                    return Err(ModelError::new(ModelFault::Throttled, "made"));
                }
            };
            Ok(answer)
        });
        let reported = answer.as_ref().ok().map(|answer| answer.cost);
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push(Seen { quote, reported });
        answer
    }
}

struct World {
    memory: InMemoryPorts,
    kernel: Kernel,
    model: Arc<Flawed>,
    scope: ScopeId,
    lease: Lease,
    run: RunId,
    policy: ModelPolicy,
}

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

fn world(flaw: Flaw, cap: u64) -> World {
    let memory = InMemoryPorts::new(7);
    memory.record_store().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(home);
    let budget = Budget::capped_at(Cost::from_billionths(cap));
    let row = Record::Scope(Scope::new(scope, authority, budget, home, at()));
    let put = Transaction::new().put(row, Expect::Absent);
    assert_eq!(memory.record_store().commit(put), Ok(()));
    let model = Arc::new(Flawed {
        inner: InMemoryModelAccess::new(11),
        flaw,
        seen: Mutex::default(),
    });
    seat(memory, model, scope, 2)
}

fn seat(memory: InMemoryPorts, model: Arc<Flawed>, scope: ScopeId, n: u128) -> World {
    let home = CompartmentId::of(scope);
    let task = TaskId::mint(at(), n).expect("a time inside the id range");
    let row = Record::Task(Task::new(task, Serves::Goal, scope, home, at()));
    let put = Transaction::new().put(row, Expect::Absent);
    assert_eq!(memory.record_store().commit(put), Ok(()));
    let mut ports = memory.ports();
    ports.model_access = model.clone();
    let worker = WorkerId::mint(at(), n + 1).expect("a time inside the id range");
    let kernel = Kernel::new(ports, worker);
    let lease = kernel.claim(task).expect("a new task is claimable");
    let run = RunId::mint(at(), n + 2).expect("a time inside the id range");
    kernel.begin_run(&lease, run, &[]).expect("the run begins");
    let model_version = ModelVersion::new("small").expect("a model name of 1 to 256 bytes");
    let rules = InstructionVersion::new("rules-1").expect("a version of 1 to 256 bytes");
    let text = b"Answer in one line.\n".to_vec();
    World {
        memory,
        kernel,
        model,
        scope,
        lease,
        run,
        policy: ModelPolicy::new(model_version, rules, text, 64),
    }
}

impl World {
    fn turn(&self, n: usize) -> Result<ModelOutcome, KernelError> {
        let append = format!("turn {n}: what is next?");
        let (kernel, lease) = (&self.kernel, &self.lease);
        kernel.model_call(lease, self.run, &self.policy, append.as_bytes(), NO_LIMIT)
    }

    fn last(&self) -> Seen {
        let seen = self
            .model
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *seen.last().expect("a call reached the adapter")
    }

    fn spend(&self) -> Spend {
        let row = self.memory.record_store().get(&Key::Spend(self.scope));
        let Some(Record::Spend(spend)) = row.expect("a read").map(|row| row.into_record()) else {
            panic!("the scope holds a spend row");
        };
        spend
    }

    fn entry(&self, label: TraceLabel, position: u64) -> Option<TraceEntry> {
        let id = run_entry_id(self.run, label, position);
        let row = self.memory.record_store().get(&Key::TraceEntry(id));
        match row.expect("a read")?.into_record() {
            Record::TraceEntry(entry) => Some(entry),
            other => panic!("a trace key holds {other:?}"),
        }
    }

    fn ends(&self, position: u64) -> [bool; 3] {
        let ends = [
            TraceLabel::Output,
            TraceLabel::Fault,
            TraceLabel::LateOutput,
        ];
        ends.map(|label| self.entry(label, position).is_some())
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

    fn text(&self, note: &Note) -> String {
        let blob_store = self.memory.ports().blob_store;
        let blob = blob_store.get(note.compartment, &note.body);
        let bytes = blob.expect("a read").expect("the note's text");
        String::from_utf8(bytes).expect("a note's text")
    }

    fn billed(&self) -> u64 {
        let seen = self
            .model
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let costs = seen.iter().filter_map(|call| call.reported);
        costs.map(Cost::billionths).sum()
    }
}

#[test]
fn an_answer_within_its_quote_settles_its_cost_and_stands_as_an_output() {
    for flaw in [Flaw::Sound, Flaw::CostIsTheQuote, Flaw::CostIsZero] {
        let world = world(flaw, ROOMY);
        let outcome = world.turn(0);
        let seen = world.last();
        let cost = seen.reported.expect("an answer");
        assert!(cost <= seen.quote, "{flaw:?}");
        let Ok(ModelOutcome::Answered { charge, .. }) = outcome else {
            panic!("{flaw:?}: {outcome:?}");
        };
        assert_eq!(charge, cost, "{flaw:?}");
        let spend = world.spend();
        assert_eq!((spend.settled, spend.holds.len()), (cost, 0), "{flaw:?}");
        assert_eq!(world.ends(0), [true, false, false], "{flaw:?}");
        let output = world.entry(TraceLabel::Output, 0).expect("an output");
        assert_eq!(output.cost, cost, "{flaw:?}");
        assert!(world.notes().is_empty(), "{flaw:?}");
    }
}

const ABOVE: [Flaw; 4] = [
    Flaw::CostAboveTheQuoteBy(1),
    Flaw::CostAboveTheQuoteBy(1 << 40),
    Flaw::CostIsTwiceTheQuote,
    Flaw::QuoteIsZero,
];

fn whole(flaw: Flaw) -> World {
    let world = world(flaw, ROOMY);
    let outcome = world.turn(0);
    let seen = world.last();
    let cost = seen.reported.expect("an answer");
    assert!(cost > seen.quote, "{flaw:?}");
    let Ok(ModelOutcome::Answered { charge, .. }) = outcome else {
        panic!("{flaw:?}: {outcome:?}");
    };
    assert_eq!(charge, cost, "{flaw:?}");
    let spend = world.spend();
    assert_eq!((spend.settled, spend.holds.len()), (cost, 0), "{flaw:?}");
    assert_eq!(world.ends(0), [true, false, false], "{flaw:?}");
    let output = world.entry(TraceLabel::Output, 0).expect("an output");
    assert_eq!(output.cost, cost, "{flaw:?}");
    world
}

#[test]
fn an_answer_above_its_quote_settles_its_cost_whole() {
    for flaw in ABOVE {
        let world = whole(flaw);
        assert_eq!(world.spend().settled.billionths(), world.billed());
    }
}

#[test]
#[cfg_attr(
    not(billed_cost),
    ignore = "red on main at c65e123f, where no alert stands for an answer above its quote"
)]
fn an_answer_above_its_quote_raises_one_alert_with_its_quote_and_its_cost() {
    for flaw in ABOVE {
        let world = whole(flaw);
        let first = world.last();
        for n in 1..3 {
            let outcome = world.turn(n);
            assert!(
                matches!(outcome, Ok(ModelOutcome::Answered { .. })),
                "{outcome:?}"
            );
        }
        let notes = world.notes();
        assert_eq!(notes.len(), 1, "{flaw:?}");
        assert_eq!(notes[0].sources, [Key::Scope(world.scope)], "{flaw:?}");
        let text = world.text(&notes[0]);
        println!("{flaw:?}\t{text}");
        let figures = text.split(|c: char| !c.is_ascii_digit());
        let figures: Vec<u64> = figures.filter_map(|word| word.parse().ok()).collect();
        let cost = first.reported.expect("an answer").billionths();
        assert!(figures.contains(&first.quote.billionths()), "{flaw:?}");
        assert!(figures.contains(&cost), "{flaw:?}: {text}");
        assert_eq!(world.spend().settled.billionths(), world.billed());
    }
}

#[test]
#[cfg_attr(
    not(billed_cost),
    ignore = "red on main at c65e123f, where no alert stands for an answer above its quote"
)]
fn a_second_alert_stands_once_the_scope_row_has_moved() {
    let world = whole(Flaw::CostIsTwiceTheQuote);
    assert_eq!(world.notes().len(), 1);
    let store = world.memory.record_store();
    let row = store.get(&Key::Scope(world.scope)).expect("a read");
    let row = row.expect("the scope's row");
    let version = row.version();
    let put = Transaction::new().put(row.into_record(), Expect::Version(version));
    assert_eq!(store.commit(put), Ok(()));
    let outcome = world.turn(1);
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { .. })),
        "{outcome:?}"
    );
    let cost = world.last().reported.expect("an answer").billionths();
    let notes = world.notes();
    assert_eq!(notes.len(), 2);
    let texts: Vec<String> = notes.iter().map(|note| world.text(note)).collect();
    println!("{texts:?}");
    assert!(texts.iter().any(|text| text.contains(&cost.to_string())));
    let _ = world.turn(2);
    assert_eq!(world.notes().len(), 2);
}

#[test]
fn the_next_reservation_is_refused_where_the_true_sum_passes_the_cap() {
    let probe = world(Flaw::Sound, ROOMY);
    let _ = probe.turn(0);
    let cap = probe.last().quote.billionths() * 4;
    let world = world(Flaw::CostIsTwiceTheQuote, cap);
    let mut denied = None;
    for n in 0..64 {
        let outcome = world.turn(n);
        if outcome == Err(KernelError::Denied(DenialKind::Budget)) {
            denied = Some(n);
            break;
        }
        assert!(
            matches!(outcome, Ok(ModelOutcome::Answered { .. })),
            "turn {n}: {outcome:?}"
        );
        let spend = world.spend();
        let settled = spend.settled.billionths();
        println!("turn {n}\tsettled {settled} under a cap of {cap}");
        assert_eq!(settled, world.billed(), "turn {n}");
        assert!(spend.holds.is_empty(), "turn {n}");
    }
    let turns = denied.expect("the cap denies a turn");
    let settled = world.spend().settled.billionths();
    let notes = world.notes().len();
    println!("denied at turn {turns}\tsettled {settled} under a cap of {cap}\t{notes} notes");
    assert!(settled > cap && settled == world.billed());
    let again = world.turn(turns + 1);
    assert_eq!(again, Err(KernelError::Denied(DenialKind::Budget)));
}

#[test]
fn two_turns_in_flight_settle_their_costs_whole_and_the_scope_is_then_refused() {
    let probe = world(Flaw::Sound, ROOMY);
    let _ = probe.turn(0);
    let quote = probe.last().quote.billionths();
    for holds in 4..=12 {
        let cap = quote * holds;
        let first = world(Flaw::CostIsTwiceTheQuote, cap);
        let (memory, model) = (first.memory.worker(), first.model.clone());
        let other = Mutex::new(seat(memory, model, first.scope, 12));
        let inside = AtomicBool::new(false);
        let sums = Arc::new(Mutex::new(Vec::new()));
        let nested = Arc::clone(&sums);
        first.model.inner.on_call(Box::new(move || {
            if inside.swap(true, Ordering::SeqCst) {
                return;
            }
            let other = other.lock().unwrap_or_else(PoisonError::into_inner);
            let mut sums = nested.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = other.turn(sums.len());
            sums.push(other.spend().sum());
            inside.store(false, Ordering::SeqCst);
        }));
        let mut made = 0;
        for n in 0..64 {
            if first.turn(n) == Err(KernelError::Denied(DenialKind::Budget)) {
                break;
            }
            made += 1;
            let mut sums = sums.lock().unwrap_or_else(PoisonError::into_inner);
            sums.push(first.spend().sum());
        }
        let sums = sums.lock().unwrap_or_else(PoisonError::into_inner);
        first.model.inner.on_call(Box::new(|| {}));
        let most = sums.iter().max().copied().flatten();
        let most = most.expect("a sum inside the range").billionths();
        let spend = first.spend();
        let settled = spend.settled.billionths();
        println!(
            "a cap of {cap}\t{made} turns\tthe greatest sum {most}\tsettled {settled}\t{} past the cap",
            settled.saturating_sub(cap)
        );
        assert!(made >= 1 && spend.holds.is_empty());
        assert_eq!(settled, first.billed(), "a cap of {cap}");
        let again = first.turn(made + 1);
        assert_eq!(again, Err(KernelError::Denied(DenialKind::Budget)));
    }
}

#[test]
fn a_quote_of_zero_is_refused_once_its_scope_stands_above_a_cap_of_zero() {
    let world = world(Flaw::QuoteIsZero, 0);
    let outcome = world.turn(0);
    let seen = world.last();
    assert_eq!(seen.quote.billionths(), 0);
    assert!(
        matches!(outcome, Ok(ModelOutcome::Answered { charge, .. }) if Some(charge) == seen.reported)
    );
    let spend = world.spend();
    println!("{outcome:?}\tsettled {}", spend.settled.billionths());
    assert!(spend.settled.billionths() > 0 && spend.holds.is_empty());
    assert_eq!(spend.settled.billionths(), world.billed());
    let again = world.turn(1);
    assert_eq!(again, Err(KernelError::Denied(DenialKind::Budget)));
}

#[test]
fn a_cost_of_zero_settles_nothing_for_answered_turns() {
    let world = world(Flaw::CostIsZero, ROOMY);
    for n in 0..8 {
        let outcome = world.turn(n);
        assert!(
            matches!(outcome, Ok(ModelOutcome::Answered { .. })),
            "{outcome:?}"
        );
    }
    let spend = world.spend();
    assert_eq!((spend.settled.billionths(), spend.holds.len()), (0, 0));
    assert_eq!(world.model.inner.calls().len(), 8);
}

#[test]
fn a_served_request_reported_as_throttled_settles_nothing() {
    let world = world(Flaw::AnswerIsThrottled, ROOMY);
    for n in 0..8 {
        let outcome = world.turn(n);
        let Ok(ModelOutcome::Faulted { recovery, charge }) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!((recovery, charge.billionths()), (ModelRecovery::BackOff, 0));
    }
    let spend = world.spend();
    assert_eq!((spend.settled.billionths(), spend.holds.len()), (0, 0));
    assert_eq!(world.model.inner.calls().len(), 8);
    assert_eq!(world.ends(7), [false, true, false]);
}

#[test]
fn the_spend_verbs_settle_a_charge_above_its_hold_whole() {
    let world = world(Flaw::Sound, 100);
    let id = CorrelationId::mint(at(), 9).expect("a time inside the id range");
    let (kernel, lease) = (&world.kernel, &world.lease);
    let (hold, charge) = (Cost::from_billionths(10), Cost::from_billionths(1_000));
    assert_eq!(kernel.reserve_spend(lease, id, hold), Ok(()));
    assert_eq!(kernel.settle_spend(world.scope, id, charge), Ok(()));
    let spend = world.spend();
    assert_eq!((spend.settled, spend.holds.len()), (charge, 0));
}
