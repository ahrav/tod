use std::sync::{Arc, Mutex, PoisonError};

use model_wire::broken::{FLAWS, Flaw, Sentence};
use model_wire::compare::arm_stand_in;
use model_wire::further::Event;
use model_wire::rig::{self, Subject};
use tod_core::port_error::PortError;
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelRequest, Submitted,
};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, Key, ModelVersion, RunId, Scope,
    ScopeId, Serves, Task, TaskId, Timestamp, WorkerId,
};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};
use tod_kernel::Kernel;

const START: u64 = 1_800_000_000_000;
const NO_LIMIT: Cost = Cost::from_billionths(u64::MAX);
const ROOMY: u64 = 1 << 50;

struct Holds {
    inner: Arc<dyn ModelAccess>,
    last: Mutex<Cost>,
    counts: Mutex<(u64, u64)>,
    over: Mutex<Option<bool>>,
}

impl ModelAccess for Holds {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        let quote = self.inner.quote(model, prompt_len, max_output);
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = quote;
        quote
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let answer = self.inner.call(correlation, request);
        if let Ok(answer) = &answer {
            let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
            counts.0 += answer.usage.input;
            counts.1 += answer.usage.cached;
            let quote = *self.last.lock().unwrap_or_else(PoisonError::into_inner);
            *self.over.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer.cost > quote);
        }
        answer
    }
}

struct World {
    memory: InMemoryPorts,
    kernel: Kernel,
    holds: Arc<Holds>,
    scope: ScopeId,
    lease: Lease,
    run: RunId,
    position: u64,
}

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

fn world(model: Arc<dyn ModelAccess>, cap: u64) -> World {
    let memory = InMemoryPorts::new(7);
    memory.record_store().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(home);
    let budget = Budget::capped_at(Cost::from_billionths(cap));
    let record = Record::Scope(Scope::new(scope, authority, budget, home, at()));
    let put = Transaction::new().put(record, Expect::Absent);
    assert_eq!(memory.record_store().commit(put), Ok(()));
    handle(memory, model, scope, 2)
}

fn handle(memory: InMemoryPorts, model: Arc<dyn ModelAccess>, scope: ScopeId, n: u128) -> World {
    let home = CompartmentId::of(scope);
    let task = TaskId::mint(at(), n).expect("a time inside the id range");
    let record = Record::Task(Task::new(task, Serves::Goal, scope, home, at()));
    let put = Transaction::new().put(record, Expect::Absent);
    assert_eq!(memory.record_store().commit(put), Ok(()));
    let holds = Arc::new(Holds {
        inner: model,
        last: Mutex::new(Cost::from_billionths(0)),
        counts: Mutex::default(),
        over: Mutex::default(),
    });
    let mut ports = memory.ports();
    ports.model_access = holds.clone();
    let worker = WorkerId::mint(at(), n + 1).expect("a time inside the id range");
    let kernel = Kernel::new(ports, worker);
    let lease = kernel.claim(task).expect("a new task is claimable");
    let run = RunId::mint(at(), n + 2).expect("a time inside the id range");
    kernel.begin_run(&lease, run, &[]).expect("the run begins");
    World {
        memory,
        kernel,
        holds,
        scope,
        lease,
        run,
        position: 0,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    event: Event,
    outcome: String,
    charge: &'static str,
    entry: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Figures {
    turns: usize,
    charged: u64,
    held: u64,
    above: usize,
    settled: u64,
    holds_left: usize,
    answered: usize,
    over: usize,
    over_as_output: usize,
    over_as_fault: usize,
    notes: usize,
}

impl World {
    fn entry(&self, label: TraceLabel) -> Option<String> {
        let id = run_entry_id(self.run, label, self.position);
        let row = self.memory.record_store().get(&Key::TraceEntry(id));
        let Record::TraceEntry(entry) = row.expect("a read")?.into_record() else {
            panic!("a trace key holds a trace entry");
        };
        let model = entry.model_version.map(|model| model.as_str().to_owned());
        let cost = entry.cost.billionths();
        Some(format!("{} of {model:?} at {cost}", label.as_str()))
    }

    fn turn(&mut self, event: Event, policy: &ModelPolicy, limit: Cost, sum: &mut Figures) -> Row {
        let append = format!("turn {}: what is next?", self.position);
        let (kernel, lease) = (&self.kernel, &self.lease);
        let outcome = kernel.model_call(lease, self.run, policy, append.as_bytes(), limit);
        let hold = *self
            .holds
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (text, charge) = match &outcome {
            Ok(ModelOutcome::Answered { stop, charge, .. }) => {
                (format!("Answered {stop:?}"), Some(*charge))
            }
            Ok(ModelOutcome::Faulted { recovery, charge }) => {
                (format!("Faulted {recovery:?}"), Some(*charge))
            }
            Ok(ModelOutcome::OverLimit) => ("OverLimit".to_owned(), None),
            Err(error) => (format!("Err({error:?})"), None),
        };
        let class = match charge {
            None => "no charge",
            Some(charge) if charge.billionths() == 0 => "zero",
            Some(charge) if charge == hold => "the hold",
            Some(charge) if charge < hold => "under the hold",
            Some(_) => "above the hold",
        };
        let entries = [
            TraceLabel::Output,
            TraceLabel::Fault,
            TraceLabel::LateOutput,
        ];
        let entries: Vec<String> = entries
            .iter()
            .filter_map(|&label| self.entry(label))
            .collect();
        let over = self
            .holds
            .over
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if over == Some(true) {
            sum.over += 1;
            let stands = |word: &str| entries.iter().any(|entry| entry.contains(word));
            sum.over_as_output += usize::from(stands("output"));
            sum.over_as_fault += usize::from(stands("fault"));
        }
        sum.answered += usize::from(text.starts_with("Answered"));
        let amount = charge.map_or(0, Cost::billionths);
        let entry = entries
            .join(", ")
            .replace(&format!("at {amount}"), "at the charge");
        if self.entry(TraceLabel::Input).is_some() {
            self.position += 1;
        }
        if charge.is_some() {
            sum.turns += 1;
            sum.charged += amount;
            sum.held += hold.billionths();
            sum.above += usize::from(class == "above the hold");
        }
        Row {
            event,
            outcome: text,
            charge: class,
            entry,
        }
    }

    fn close(&self, sum: &mut Figures) {
        let row = self.memory.record_store().get(&Key::Spend(self.scope));
        if let Some(Record::Spend(spend)) = row.expect("a read").map(|row| row.into_record()) {
            sum.settled += spend.settled.billionths();
            sum.holds_left += spend.holds.len();
        }
        let notes = self.memory.record_store().scan(RecordKind::Note);
        sum.notes += notes.expect("the store scans its notes").len();
    }
}

const SHARED: [Event; 11] = [
    Event::Plain,
    Event::Refuses,
    Event::ServedBy("medium"),
    Event::Fills,
    Event::RateLimited,
    Event::Capacity,
    Event::TooLong,
    Event::ServerFailed,
    Event::NoReply,
    Event::Rejected,
    Event::Denied,
];
const WIRE_ALONE: [Event; 2] = [Event::OddStop, Event::Overrun];

fn policy(model: &str, limit: u32) -> ModelPolicy {
    let text = b"Answer in one line.\n".to_vec();
    ModelPolicy::new(rig::model(model), rig::rules(), text, limit)
}

fn scenario(
    model: Arc<dyn ModelAccess>,
    arm: &dyn Fn(Event),
    policy: &ModelPolicy,
    wire: bool,
    sum: &mut Figures,
) -> Vec<Row> {
    let mut world = world(model, ROOMY);
    let extra: &[Event] = if wire { &WIRE_ALONE } else { &[] };
    let mut rows = Vec::new();
    for &event in SHARED.iter().chain(extra) {
        arm(event);
        rows.push(world.turn(event, policy, NO_LIMIT, sum));
    }
    arm(Event::Plain);
    rows.push(world.turn(Event::Plain, policy, Cost::from_billionths(1), sum));
    rows.push(world.turn(Event::Plain, policy, NO_LIMIT, sum));
    world.close(sum);
    rows
}

fn over_the_wire(subject: &Subject, policy: &ModelPolicy, sum: &mut Figures) -> Vec<Row> {
    let provider = &subject.provider;
    let arm = |event| rig::arm(provider, event);
    scenario(subject.model.clone(), &arm, policy, true, sum)
}

#[test]
fn the_kernel_records_the_same_over_the_wire_adapter_and_the_stand_in() {
    let policy = policy("small", 64);
    let stand_in = Arc::new(InMemoryModelAccess::new(11));
    let arm = |event| arm_stand_in(&stand_in, event);
    let mut theirs = Figures::default();
    let reference = scenario(stand_in.clone(), &arm, &policy, false, &mut theirs);
    let subject = rig::sound();
    let provider = &subject.provider;
    let arm = |event| rig::arm(provider, event);
    let mut ours = Figures::default();
    let rows = scenario(subject.model.clone(), &arm, &policy, false, &mut ours);
    for (ours, theirs) in rows.iter().zip(&reference) {
        println!(
            "{:?}\t{}\t{}\t{}",
            ours.event, ours.outcome, ours.charge, ours.entry
        );
        assert_eq!(ours, theirs);
    }
    let billed: u64 = provider.billed().iter().sum();
    println!("in-memory: {theirs:?}");
    println!("wire: {ours:?}, the provider billed {billed}");
    assert_eq!((rows.len(), reference.len()), (13, 13));
    assert_eq!((ours.turns, theirs.turns), (12, 12));
    assert_eq!((ours.settled, ours.holds_left), (ours.charged, 0));
    assert_eq!((theirs.settled, theirs.holds_left), (theirs.charged, 0));
    assert!(billed <= ours.settled && ours.above == 0);
}

#[derive(Default)]
struct Run {
    rows: Vec<Row>,
    sum: Figures,
    billed: u64,
    requests: usize,
    other_roles: usize,
}

fn run_over(make: &dyn Fn() -> Subject) -> Run {
    let mut run = Run::default();
    for policy in [policy("small", 64), policy("small", 8), policy("large", 8)] {
        let subject = make();
        let rows = over_the_wire(&subject, &policy, &mut run.sum);
        run.rows.extend(rows);
        run.billed += subject.provider.billed().iter().sum::<u64>();
        let requests = subject.provider.requests();
        run.requests += requests.len();
        let other = requests
            .iter()
            .filter(|sent| sent.system != policy.instruction_text);
        run.other_roles += other.count();
    }
    run
}

fn the_suites_pass(flaw: Flaw) -> bool {
    let suites = || rig::suites(&|| rig::broken(flaw));
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(suites)).is_ok()
}

const CAP: u64 = 1_500_000;

fn capped(subject: &Subject, event: Event, policy: &ModelPolicy) -> (usize, String, Figures, u64) {
    let mut world = world(subject.model.clone(), CAP);
    let mut sum = Figures::default();
    let mut end = "200 turns".to_owned();
    let mut stop = String::new();
    for _ in 0..200 {
        rig::arm(&subject.provider, event);
        let row = world.turn(event, policy, NO_LIMIT, &mut sum);
        if row.charge == "no charge" {
            end = row.outcome;
            break;
        }
        if stop.is_empty() && row.outcome == "Faulted Stop" {
            let mut so_far = Figures::default();
            world.close(&mut so_far);
            let billed: u64 = subject.provider.billed().iter().sum();
            stop = format!(
                "; told to stop at turn {} with {} settled and {billed} billed",
                sum.turns, so_far.settled
            );
        }
    }
    world.close(&mut sum);
    let counts = *world
        .holds
        .counts
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let end = format!(
        "{end}{stop}; {} input tokens, {} of them cached",
        counts.0, counts.1
    );
    let billed = subject.provider.billed().iter().sum();
    (sum.turns, end, sum, billed)
}

#[test]
fn two_handles_over_one_adapter() {
    let subject = rig::sound();
    let policy = policy("small", 64);
    let mut first = world(subject.model.clone(), ROOMY);
    let mut second = handle(
        first.memory.worker(),
        subject.model.clone(),
        first.scope,
        12,
    );
    let (mut ours, mut theirs) = (Figures::default(), Figures::default());
    let turns = |world: &mut World, sum: &mut Figures| {
        let rows = (0..40).map(|_| world.turn(Event::Plain, &policy, NO_LIMIT, sum));
        rows.map(|row| row.outcome).collect::<Vec<String>>()
    };
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| turns(&mut first, &mut ours));
        let right = scope.spawn(|| turns(&mut second, &mut theirs));
        (
            left.join().expect("a thread"),
            right.join().expect("a thread"),
        )
    });
    first.close(&mut ours);
    let answered = |rows: &[String]| rows.iter().filter(|row| *row == "Answered End").count();
    let other: Vec<&String> = left
        .iter()
        .chain(&right)
        .filter(|row| *row != "Answered End")
        .collect();
    let billed: u64 = subject.provider.billed().iter().sum();
    let requests = subject.provider.requests().len();
    println!(
        "two handles: {} and {} turns answered",
        answered(&left),
        answered(&right)
    );
    println!("two handles: other outcomes {other:?}");
    let charged = ours.charged + theirs.charged;
    let (settled, left_over) = (ours.settled, ours.holds_left);
    println!("two handles: charged {charged}, settled {settled}, holds left {left_over}");
    println!("two handles: the provider billed {billed} for {requests} requests");
}

#[test]
fn one_limit_under_two_units() {
    let policy = policy("small", 8);
    let stand_in: Arc<dyn ModelAccess> = Arc::new(InMemoryModelAccess::new(11));
    let sound = rig::sound();
    for (name, model) in [
        ("in-memory", stand_in),
        ("the wire adapter", sound.model.clone()),
    ] {
        let world = world(model, ROOMY);
        let (kernel, lease) = (&world.kernel, &world.lease);
        let outcome = kernel.model_call(lease, world.run, &policy, b"what is next?", NO_LIMIT);
        let Ok(ModelOutcome::Answered { output, stop, .. }) = outcome else {
            panic!("{name}: {outcome:?}");
        };
        println!("{name}\ta limit of 8\t{stop:?}\t{} bytes", output.len());
    }
}

#[test]
fn a_model_with_no_price_under_the_kernel() {
    let policy = policy("nameless", 64);
    let stand_in: Arc<dyn ModelAccess> = Arc::new(InMemoryModelAccess::new(11));
    let (sound, most) = (rig::sound(), rig::broken(Flaw::UnpricedModelQuotesTheMost));
    let subjects = [
        ("in-memory", stand_in),
        ("the wire adapter", sound.model.clone()),
        ("UnpricedModelQuotesTheMost", most.model.clone()),
    ];
    for (name, model) in subjects {
        let mut world = world(model, ROOMY);
        let mut sum = Figures::default();
        let limits = [NO_LIMIT, Cost::from_billionths(1_000_000)];
        let rows = limits.map(|limit| world.turn(Event::Plain, &policy, limit, &mut sum));
        world.close(&mut sum);
        for row in rows {
            println!("{name}\t{}\t{}\t{}", row.outcome, row.charge, row.entry);
        }
        println!(
            "{name}\tsettled {}, holds left {}",
            sum.settled, sum.holds_left
        );
        let notes = world.memory.record_store().scan(RecordKind::Note);
        let notes = notes.expect("the store scans its notes").len();
        println!("{name}\tnotes in the store: {notes}");
    }
    let sent = sound.provider.requests().len() + most.provider.requests().len();
    assert_eq!(sent, 0);
}

#[test]
fn the_kernel_over_each_variant() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let green: Vec<bool> = FLAWS
        .iter()
        .map(|&(flaw, _)| the_suites_pass(flaw))
        .collect();
    std::panic::set_hook(hook);
    let base = run_over(&rig::sound);
    let line = |name: &str, run: &Run| {
        let sum = &run.sum;
        format!(
            "{name}\tsettled {}\tbilled {}\theld {}\tabove the hold {}\tholds left {}\trequests {}\tof them with another instruction text {}\tanswered {}\tanswers above their quote {}\tof them stored as an output {}\tas a fault {}\tnotes {}",
            sum.settled,
            run.billed,
            sum.held,
            sum.above,
            sum.holds_left,
            run.requests,
            run.other_roles,
            sum.answered,
            sum.over,
            sum.over_as_output,
            sum.over_as_fault,
            sum.notes
        )
    };
    println!("{}", line("the wire adapter", &base));
    assert!(base.billed <= base.sum.settled && base.sum.holds_left == 0);
    let plain = (Event::Plain, policy("small", 64));
    let overrun = (Event::Overrun, policy("large", 8));
    let caps = |make: &dyn Fn() -> Subject| {
        let rows = [&plain, &overrun].map(|(event, policy)| {
            let (turns, end, sum, billed) = capped(&make(), *event, policy);
            let settled = sum.settled;
            let past = settled.saturating_sub(CAP);
            let (answered, over, kept) = (sum.answered, sum.over, sum.over_as_output);
            let notes = sum.notes;
            format!(
                "{event:?}: {turns} turns, then {end}; settled {settled}, {past} past the cap, billed {billed}; {answered} answered, {over} answers above their quote, {kept} of them stored as an output; {notes} notes"
            )
        });
        rows.join(" | ")
    };
    println!("\tunder a cap of {CAP}: {}", caps(&rig::sound));
    for (&(flaw, sentence), green) in FLAWS.iter().zip(green) {
        let run = run_over(&|| rig::broken(flaw));
        let differ = run
            .rows
            .iter()
            .zip(&base.rows)
            .filter(|(ours, theirs)| ours != theirs);
        let differ: Vec<_> = differ.collect();
        let suites = if green { "pass" } else { "red" };
        let name = format!(
            "{sentence:?}\t{flaw:?}\tsuites {suites}\t{} rows differ",
            differ.len()
        );
        println!("{}", line(&name, &run));
        for (ours, theirs) in differ.iter().take(4) {
            let was = format!("{} / {} / {}", theirs.outcome, theirs.charge, theirs.entry);
            let is = format!("{} / {} / {}", ours.outcome, ours.charge, ours.entry);
            println!("\t{:?}: {was} -> {is}", ours.event);
        }
        if sentence != Sentence::Guess || green {
            println!("\tunder a cap of {CAP}: {}", caps(&|| rig::broken(flaw)));
        }
    }
}

#[test]
#[cfg_attr(
    not(billed_cost),
    ignore = "red on main at c65e123f, where a fault carries no billed cost"
)]
fn a_reply_past_its_bounds_settles_the_provider_bill_over_the_wire_adapter() {
    for (model, limit) in [("small", 64), ("small", 8), ("large", 8)] {
        let policy = policy(model, limit);
        let subject = rig::sound();
        let mut world = world(subject.model.clone(), ROOMY);
        let mut sum = Figures::default();
        for _ in 0..3 {
            rig::arm(&subject.provider, Event::Overrun);
            let (before, held) = (sum.charged, sum.held);
            let row = world.turn(Event::Overrun, &policy, NO_LIMIT, &mut sum);
            let (charge, hold) = (sum.charged - before, sum.held - held);
            let bills = subject.provider.billed();
            let bill = *bills.last().expect("a billed request");
            println!(
                "{model} {limit}\t{}\t{}\thold {hold}\tcharge {charge}\tbill {bill}",
                row.outcome, row.charge
            );
            assert_eq!(row.outcome, "Faulted Retry");
            assert_eq!(charge, bill);
        }
        world.close(&mut sum);
        let billed: u64 = subject.provider.billed().iter().sum();
        assert_eq!((sum.settled, sum.holds_left), (billed, 0));
    }
}
