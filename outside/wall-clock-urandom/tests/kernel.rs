use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::ports::clock::Clock;
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::{Arrival, COMMIT_BOUND};
use tod_core::ports::record_store::{
    CommitError, Expect, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryId, DeliveryKey, Event, EventId, EventKind,
    RunId, Scope, ScopeId, SourceCursor, SourceId, Statement, Timestamp, WorkerId,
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

fn bound_by_four(
    clock: &dyn Fn() -> Arc<dyn Clock>,
    draws: &dyn Fn() -> Arc<dyn Entropy>,
) -> String {
    let (ports, source, _, _) = world();
    let worker = |n: u128| WorkerId::mint(at(), n).expect("a time inside the id range");
    let taker = Kernel::new(ports.ports(), worker(2));
    let mut events = Vec::new();
    while events.len() < ARRIVALS {
        let taken = taker.intake(&source, COMMIT_BOUND);
        events.extend(taken.expect("the intake answers").stored);
    }
    let kernels: Vec<Kernel> = (0..4)
        .map(|n| {
            let mut wired = ports.ports();
            wired.clock = clock();
            wired.entropy = draws();
            Kernel::new(wired, worker(3 + n))
        })
        .collect();
    let answers: Vec<_> = std::thread::scope(|threads| {
        let binding: Vec<_> = kernels
            .into_iter()
            .enumerate()
            .map(|(n, kernel)| {
                let mine: Vec<EventId> = events.iter().copied().skip(n).step_by(4).collect();
                threads.spawn(move || {
                    mine.into_iter()
                        .map(|event| kernel.bind(event))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        binding
            .into_iter()
            .flat_map(|thread| thread.join().expect("no bind panics"))
            .collect()
    });
    let mut errors = Vec::new();
    let mut tasks = BTreeSet::new();
    for answer in answers {
        match answer {
            Ok(Some(task)) => drop(tasks.insert(task)),
            Ok(None) => {}
            Err(error) => count(&mut errors, &error),
        }
    }
    format!(
        "{} of {ARRIVALS} events bound to a task of their own, errors {errors:?}; the store holds {} tasks",
        tasks.len(),
        stored(&ports, RecordKind::Task)
    )
}

#[test]
fn four_kernels_that_bind_at_once_over_each_variant() {
    let shared = |clock: Arc<dyn Clock>, draws: Arc<dyn Entropy>| {
        bound_by_four(&|| Arc::clone(&clock), &|| Arc::clone(&draws))
    };
    let memory = shared(fixed_clock(), Arc::new(InMemoryEntropy::new(7)));
    println!("  one in-memory entropy for the four, a clock that stands: {memory}");
    let device = Arc::new(DeviceDraws::system().expect("the random device opens"));
    let mine = shared(Arc::new(WallClock::system()), device);
    println!("  one WallClock and one DeviceDraws for the four: {mine}");
    assert_eq!(mine, memory);

    println!("clock variants, one value for the four, over a source that moves between two times");
    for fault in ClockFault::ALL {
        let time = Settable::default();
        time.set(START);
        let clock: Arc<dyn Clock> = Arc::new(BrokenClock::over(fault, time.source()));
        let stop = AtomicBool::new(false);
        let seen = std::thread::scope(|threads| {
            threads.spawn(|| {
                while !stop.load(Ordering::SeqCst) {
                    time.set(START - 5_000);
                    time.set(START);
                }
            });
            let seen = shared(Arc::clone(&clock), Arc::new(InMemoryEntropy::new(7)));
            stop.store(true, Ordering::SeqCst);
            seen
        });
        println!("  {fault:?}: {seen}");
    }
    println!("draw variants, one value for the four, at a clock that stands");
    for fault in DrawFault::ALL {
        println!("  {fault:?}: {}", shared(fixed_clock(), draws(fault)));
    }
    println!("draw variants, a value for each of the four, at a clock that stands");
    for fault in DrawFault::ALL {
        let clock = fixed_clock();
        let seen = bound_by_four(&|| Arc::clone(&clock), &|| draws(fault));
        println!("  {fault:?}: {seen}");
    }
}

#[test]
fn two_events_under_one_id_are_an_invalid_transaction() {
    let clock = fixed_clock();
    let draws = draws(DrawFault::Low80Zero);
    let mint =
        || EventId::mint(clock.now(), draws.next_u128()).expect("a time inside the id range");
    let (first, second) = (mint(), mint());
    assert_eq!(
        first, second,
        "two draws that differ above bit 80 alone mint one id at one reading"
    );

    let (ports, source, scope, compartment) = world();
    let hash = ports.ports().blob_store.put(compartment, b"event");
    let hash = hash.expect("the blob store takes the payload");
    let event = |id: EventId, key: &str| {
        let key = DeliveryKey::new(key).expect("a valid key");
        let delivery = DeliveryId::new(source.clone(), key);
        let kind = EventKind::new("feed.a").expect("a valid label");
        Record::Event(Event::new(
            id,
            delivery,
            kind,
            hash,
            scope,
            compartment,
            at(),
        ))
    };
    let put = Transaction::new()
        .put(event(first, "made-a"), Expect::Absent)
        .put(event(second, "made-b"), Expect::Absent);
    assert_eq!(ports.record_store().commit(put), Err(CommitError::Invalid));
}

fn health(clock: Arc<dyn Clock>, entropy: Arc<dyn Entropy>) -> String {
    let (ports, source, _, _) = world();
    let mut wired = ports.ports();
    wired.clock = clock;
    wired.entropy = entropy;
    let worker = WorkerId::mint(at(), 2).expect("a time inside the id range");
    let kernel = Kernel::new(wired, worker);
    let state = |kernel: &Kernel| match kernel.intake_health(&source) {
        Ok(health) => format!("{:?} with {} pending", health.state, health.pending),
        Err(error) => format!("{error:?}"),
    };
    let mut taken = 0;
    for _ in 0..3 {
        taken += kernel
            .intake(&source, CHUNK)
            .map_or(0, |outcome| outcome.stored.len());
    }
    let first = state(&kernel);
    ports.record_store().advance(10_001);
    taken += kernel
        .intake(&source, CHUNK)
        .map_or(0, |outcome| outcome.stored.len());
    let second = state(&kernel);
    let alerts = match kernel.raise_alerts(&source) {
        Ok(notes) => format!("{} notes", notes.len()),
        Err(error) => format!("{error:?}"),
    };
    format!(
        "{taken} events of 4 calls; health {first}; past the staleness bound and one more call: health {second}; alerts: {alerts}"
    )
}

#[test]
fn the_health_of_a_source_behind_an_intake_that_stores_nothing() {
    let memory = InMemoryPorts::new(7);
    memory.clock().set(at());
    let ports = memory.ports();
    println!(
        "  the in-memory clock and entropy: {}",
        health(ports.clock, ports.entropy)
    );
    let device = Arc::new(DeviceDraws::system().expect("the random device opens"));
    println!(
        "  WallClock over the host's time, DeviceDraws: {}",
        health(Arc::new(WallClock::system()), device)
    );
    for fault in [
        DrawFault::Low80Zero,
        DrawFault::OneReadCall,
        DrawFault::Twice,
    ] {
        println!(
            "  {fault:?} at a clock that stands: {}",
            health(fixed_clock(), draws(fault))
        );
        let host = health(Arc::new(WallClock::system()), draws(fault));
        println!("  {fault:?} over the host's time: {host}");
    }
    let micros = Arc::new(BrokenClock::system(ClockFault::Micros));
    println!(
        "  Micros: {}",
        health(micros, Arc::new(InMemoryEntropy::new(7)))
    );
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
