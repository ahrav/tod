use std::collections::BTreeSet;
use std::sync::Arc;

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryKey, EventId, EventKind, RunId, Scope, ScopeId,
    SourceCursor, SourceId, Statement, Timestamp, WorkerId,
};
use tod_core::trace::{TraceContext, TraceLabel, TracePayload};
use tod_core::verbs::Question;
use tod_kernel::{Kernel, KernelError, RunLimits, Worker};
use wall_clock_urandom::broken::{BrokenClock, BrokenDraws, ClockFault, DrawFault};
use wall_clock_urandom::sequence::{Settable, Stream};
use wall_clock_urandom::{DeviceDraws, SeededDraws, WallClock};

const ARRIVALS: usize = 200;
const CHUNK: usize = 8;
const CALLS: usize = 60;
const TASKS: usize = 40;
const PASSES: usize = 60;
const START: u64 = 1_800_000_000_000;

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Seen {
    events: usize,
    intake_errors: Vec<(String, usize)>,
    prefixes_back: usize,
    tasks: usize,
    bind_errors: Vec<(String, usize)>,
    waits: usize,
    ask_errors: Vec<(String, usize)>,
    entries: usize,
    trace_errors: Vec<(String, usize)>,
    runs: usize,
    runs_on_an_earlier_checkpoint: usize,
    run_errors: Vec<(String, usize)>,
}

fn count(errors: &mut Vec<(String, usize)>, error: &KernelError) {
    let text = format!("{error:?}");
    match errors.iter_mut().find(|(known, _)| *known == text) {
        Some((_, count)) => *count += 1,
        None => errors.push((text, 1)),
    }
}

fn prefix(id: EventId) -> u64 {
    let bytes = id.to_bytes();
    bytes[..6]
        .iter()
        .fold(0, |millis, &byte| (millis << 8) | u64::from(byte))
}

fn world() -> (InMemoryPorts, SourceId, ScopeId, CompartmentId) {
    let ports = InMemoryPorts::new(7);
    ports.record_store().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let compartment = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(compartment);
    let budget = Budget::capped_at(Cost::from_billionths(1));
    let source = SourceId::new("feed").expect("a valid source");
    let cursor = SourceCursor::new(source.clone(), 10_000, scope, compartment, at());
    for record in [
        Record::Scope(Scope::new(scope, authority, budget, compartment, at())),
        Record::SourceCursor(cursor),
    ] {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(ports.record_store().commit(put), Ok(()));
    }
    for n in 0..ARRIVALS {
        let key = DeliveryKey::new(&format!("k-{n}")).expect("a valid key");
        let kind = EventKind::new("feed.a").expect("a valid label");
        let payload = format!("event {n}").into_bytes();
        let _ = ports
            .intake()
            .push(&source, Arrival::new(key, kind, Vec::new(), payload));
    }
    (ports, source, scope, compartment)
}

fn stored(ports: &InMemoryPorts, kind: RecordKind) -> usize {
    ports.record_store().scan(kind).map_or(0, |rows| rows.len())
}

fn passes(clock: Arc<dyn Clock>, entropy: Arc<dyn Entropy>) -> String {
    let (ports, source, _, _) = world();
    let mut wired = ports.ports();
    wired.clock = clock;
    wired.entropy = entropy;
    let limits = RunLimits::new(200, 600_000, PageLimit::new(8).expect("a page of 8 rows"));
    let runner = Arc::new(InMemoryRunner::default());
    let mut worker = match Worker::new(wired, runner, vec![source], limits) {
        Ok(worker) => worker,
        Err(error) => return format!("Worker::new answers {error:?}"),
    };
    let mut kinds: Vec<(String, usize)> = Vec::new();
    for _ in 0..PASSES {
        let text = format!("{:?}", worker.pass().did);
        let text = text.split('(').next().unwrap_or_default().to_owned();
        match kinds.iter_mut().find(|(known, _)| *known == text) {
            Some((_, count)) => *count += 1,
            None => kinds.push((text, 1)),
        }
    }
    format!(
        "{PASSES} passes {kinds:?}; the store holds {} events and {} tasks",
        stored(&ports, RecordKind::Event),
        stored(&ports, RecordKind::Task)
    )
}

fn scenario(clock: Arc<dyn Clock>, entropy: Arc<dyn Entropy>, step: &dyn Fn(u64)) -> Seen {
    let (ports, source, scope, compartment) = world();
    let mut wired = ports.ports();
    wired.clock = Arc::clone(&clock);
    wired.entropy = Arc::clone(&entropy);
    let worker = WorkerId::mint(at(), 2).expect("a time inside the id range");
    let kernel = Kernel::new(wired, worker);

    let mut seen = Seen::default();
    let mut events = Vec::new();
    step(START);
    for call in 0..CALLS {
        if call == ARRIVALS / CHUNK / 2 {
            step(START - 5_000);
        }
        if events.len() == ARRIVALS {
            break;
        }
        match kernel.intake(&source, CHUNK) {
            Ok(outcome) => events.extend(outcome.stored),
            Err(error) => count(&mut seen.intake_errors, &error),
        }
    }
    seen.events = events.len();
    seen.prefixes_back = events
        .windows(2)
        .filter(|pair| prefix(pair[1]) < prefix(pair[0]))
        .count();

    step(START + 10);
    let mut tasks = Vec::new();
    for event in events {
        match kernel.bind(event) {
            Ok(Some(task)) => tasks.push(task),
            Ok(None) => {}
            Err(error) => count(&mut seen.bind_errors, &error),
        }
    }
    seen.tasks = tasks.iter().collect::<BTreeSet<_>>().len();

    let mut checkpoints = BTreeSet::new();
    for task in tasks.into_iter().take(TASKS) {
        let Ok(lease) = kernel.claim(task) else {
            continue;
        };
        for n in 0..2 {
            let text = Statement::new(&format!("which build, {n}?")).expect("a valid statement");
            match kernel.ask_person(&lease, Question::new(text)) {
                Ok(_) => seen.waits += 1,
                Err(error) => count(&mut seen.ask_errors, &error),
            }
            let draw = entropy.next_u128();
            let Some(run) = RunId::mint(clock.now(), draw) else {
                count(&mut seen.run_errors, &KernelError::OutOfRange);
                continue;
            };
            let zero = Cost::from_billionths(0);
            let context = TraceContext::new(task, run, zero, scope, compartment);
            let payload = TracePayload::Bytes(format!("output {n}").into_bytes());
            match kernel.record_trace(&context, TraceLabel::Output.kind(), payload) {
                Ok(_) => seen.entries += 1,
                Err(error) => count(&mut seen.trace_errors, &error),
            }
            match kernel.begin_run(&lease, run, &[]) {
                Ok(checkpoint) => {
                    seen.runs += 1;
                    seen.runs_on_an_earlier_checkpoint +=
                        usize::from(!checkpoints.insert(checkpoint));
                }
                Err(error) => count(&mut seen.run_errors, &error),
            }
        }
    }
    seen
}

fn right() -> Seen {
    Seen {
        events: ARRIVALS,
        tasks: ARRIVALS,
        waits: 2 * TASKS,
        entries: 2 * TASKS,
        runs: 2 * TASKS,
        ..Seen::default()
    }
}

fn line(label: &str, seen: &Seen) {
    let errors = |errors: &Vec<(String, usize)>| {
        if errors.is_empty() {
            String::new()
        } else {
            format!(" {errors:?}")
        }
    };
    println!(
        "  {label}: events {}{}, prefixes back {}; tasks {}{}; waits {}{}; entries {}{}; runs {} ({} on an earlier checkpoint){}{}",
        seen.events,
        errors(&seen.intake_errors),
        seen.prefixes_back,
        seen.tasks,
        errors(&seen.bind_errors),
        seen.waits,
        errors(&seen.ask_errors),
        seen.entries,
        errors(&seen.trace_errors),
        seen.runs,
        seen.runs_on_an_earlier_checkpoint,
        errors(&seen.run_errors),
        if *seen == right() {
            "; as the in-memory adapters"
        } else {
            ""
        },
    );
}

fn fixed_clock() -> Arc<dyn Clock> {
    let time = Settable::default();
    time.set(START);
    Arc::new(WallClock::over(time.source()))
}

fn stepped(build: &dyn Fn(Settable) -> Arc<dyn Clock>, entropy: Arc<dyn Entropy>) -> Seen {
    let time = Settable::default();
    time.set(START);
    scenario(build(time.clone()), entropy, &|at| time.set(at))
}

fn draws(fault: DrawFault) -> Arc<dyn Entropy> {
    match fault {
        DrawFault::OneReadCall => Arc::new(BrokenDraws::over(fault, Stream::new(7, 5))),
        DrawFault::ZeroAfterAFailedRead => {
            let device = Stream::new(7, 16).ending_after(16 * 100);
            Arc::new(BrokenDraws::over(fault, device))
        }
        _ => Arc::new(BrokenDraws::system(fault).expect("the random device opens")),
    }
}

#[test]
fn the_kernel_over_the_adapters() {
    let memory = InMemoryPorts::new(7);
    memory.clock().set(at());
    let ports = memory.ports();
    let over_memory = scenario(ports.clock, ports.entropy, &|_| {});
    line("the in-memory clock and entropy", &over_memory);
    assert_eq!(over_memory, right());

    let device = || Arc::new(DeviceDraws::system().expect("the random device opens"));
    let host = scenario(Arc::new(WallClock::system()), device(), &|_| {});
    line("WallClock over the host's time, DeviceDraws", &host);
    assert_eq!(host, right());

    let back = stepped(&|time| Arc::new(WallClock::over(time.source())), device());
    line(
        "WallClock over a source that steps back, DeviceDraws",
        &back,
    );
    assert_eq!(back, right());

    let one = scenario(fixed_clock(), device(), &|_| {});
    line("WallClock over a source that stands, DeviceDraws", &one);
    assert_eq!(one, right());

    let seeded = scenario(fixed_clock(), Arc::new(SeededDraws::new(7)), &|_| {});
    line("WallClock over a source that stands, SeededDraws", &seeded);
    assert_eq!(seeded, right());
}

#[test]
fn the_kernel_over_each_variant() {
    println!("clock variants over a source that steps back, with the in-memory entropy of seed 7");
    for fault in ClockFault::ALL {
        let seen = stepped(
            &|time| Arc::new(BrokenClock::over(fault, time.source())),
            Arc::new(InMemoryEntropy::new(7)),
        );
        line(&format!("{fault:?}"), &seen);
    }
    println!("draw variants over a clock that stands at one millisecond");
    for fault in DrawFault::ALL {
        let seen = scenario(fixed_clock(), draws(fault), &|_| {});
        line(&format!("{fault:?}"), &seen);
    }
    println!("draw variants over the host's time");
    for fault in DrawFault::ALL {
        let seen = scenario(Arc::new(WallClock::system()), draws(fault), &|_| {});
        line(&format!("{fault:?}"), &seen);
    }
}

#[test]
fn the_worker_s_passes_over_each_variant() {
    let memory = InMemoryPorts::new(7);
    memory.clock().set(at());
    let ports = memory.ports();
    let baseline = passes(ports.clock, ports.entropy);
    println!("  the in-memory clock and entropy: {baseline}");
    let device = Arc::new(DeviceDraws::system().expect("the random device opens"));
    let mine = passes(Arc::new(WallClock::system()), device);
    println!("  WallClock over the host's time, DeviceDraws: {mine}");
    assert_eq!(mine, baseline);
    println!("clock variants over the host's time, with the in-memory entropy of seed 7");
    for fault in ClockFault::ALL {
        let clock = Arc::new(BrokenClock::system(fault));
        let seen = passes(clock, Arc::new(InMemoryEntropy::new(7)));
        println!("  {fault:?}: {seen}");
    }
    println!("draw variants over a clock that stands at one millisecond");
    for fault in DrawFault::ALL {
        println!("  {fault:?}: {}", passes(fixed_clock(), draws(fault)));
    }
    println!("draw variants over the host's time");
    for fault in DrawFault::ALL {
        let seen = passes(Arc::new(WallClock::system()), draws(fault));
        println!("  {fault:?}: {seen}");
    }
}
