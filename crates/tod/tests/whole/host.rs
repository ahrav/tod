//! Each host process steps one worker over the five adapters of a single root.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::{descriptors, stores};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::{Compute, InMemoryCompute};
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::Arrival;
use tod_core::ports::model_access::ModelAccess;
use tod_core::ports::record_store::{
    DueIndex, PageLimit, Record, RecordKind, RecordStore, Versioned,
};
use tod_core::ports::runner::{Runner, Submitted};
use tod_core::ports::sandbox::{InMemorySandbox, Sandbox};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CorrelationId, Cost, DeliveryId, EventKind, EventStatus, InstructionVersion, Key, ModelVersion,
    TaskState, Timestamp,
};
use tod_core::verbs::ModelPolicy;
use tod_destination_file::FileDestination;
use tod_intake_spool::IntakeSpool;
use tod_kernel::{PassKind, RunLimits, Worker};
use tod_runner_child::Launch;
use tod_store_sqlite::system_clock;

use crate::fixture::completion_key;
use crate::hold::{self, HoldRule};
use crate::pace::{self, IDLE_MS, QUIET_MS, STAY_MS, Tally};
use crate::sites::{Sited, Sites};
use crate::standins::{FileCompute, FileSandbox, ModelStandIn};
use crate::{
    ADAPTERS, CLAIM_WOKEN, DESTINATION_FILE, GOALS, JOB_MS, KILL_AT, KILL_NAME, LIMIT_MS, NAP_MS,
    PLAN, REFUSE_SPEND, RETOOL, ROLE, ROOT, SITE_LOG, SPOOL, STORES, goals, plan,
    source, waits,
};

pub const OPEN_STORES: i32 = 20;
pub const OPEN_SPOOL: i32 = 21;
pub const OPEN_DESTINATION: i32 = 22;
pub const OPEN_RUNNER: i32 = 23;
pub const TIMED_OUT: i32 = 3;
const PRODUCE_ONCE: &str = "TOD_WHOLE_PRODUCE_ONCE";
const PRODUCED: &str = "produced.log";
const TIDY_ANY: &str = "TOD_WHOLE_TIDY_ANY";
/// With `free`, the serve host locks a side directory and leaves the stores' directory to the commands.
const LEASE: &str = "TOD_WHOLE_LEASE";
/// With `TOD_WHOLE_TAKE_ONLY` set, the host calls `Worker::take_in` until three calls in a row store and bind
/// nothing, then returns 0.
const TAKE_ONLY: &str = "TOD_WHOLE_TAKE_ONLY";

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|text| text.parse().ok())
}

/// A root with a cancelled task is settled once the cursor stands at the spool's last position, so each
/// completion the producer appended has been taken in.
pub fn settled(root: &Path, store: &dyn RecordStore, spool: &IntakeSpool) -> bool {
    let Ok(tasks) = store.scan(RecordKind::Task) else {
        return false;
    };
    let Ok(events) = store.scan(RecordKind::Event) else {
        return false;
    };
    let cancelled = |row: &Versioned| matches!(row.record(), Record::Task(task) if task.state == TaskState::Cancelled);
    let done = |row: &Versioned| {
        matches!(row.record(), Record::Task(task) if task.state == TaskState::Done)
            || cancelled(row)
    };
    let handled = |row: &Versioned| matches!(row.record(), Record::Event(event) if event.status == EventStatus::Handled);
    let arrivals = if waits() { 2 * goals() } else { goals() };
    let ended = tasks.len() == goals() && tasks.iter().all(done);
    let taken = events.len() == arrivals && events.iter().all(handled);
    let drained = || {
        let cursor = store.get(&Key::SourceCursor(source())).ok().flatten();
        let at = cursor.and_then(|row| match row.record() {
            Record::SourceCursor(cursor) => Some(cursor.position),
            _ => None,
        });
        // The sandbox publishes a completion for each job it accepted, also for a job of a cancelled task.
        let published = !plan().tools()
            || FileSandbox::new(root).accepted().iter().all(|(job, _)| {
                let key = job.parse().ok().map(completion_key);
                key.is_some_and(|key| {
                    let delivery = DeliveryId::new(source(), key);
                    matches!(store.event_by_delivery(&delivery), Ok(Some(_)))
                })
            });
        published && at.is_some() && at == spool.last(&source()).ok()
    };
    ended && (taken || (tasks.iter().any(cancelled) && drained()))
}

/// Appends one completion to the spool for each stored wait whose completion's delivery key has no stored
/// event, through the producer's own spool handle. A wait the producer already served in this process is
/// skipped, so a restarted host can append a completion a second time under the same delivery key.
fn produce(
    root: &Path,
    records: &Arc<dyn RecordStore>,
    memory: Option<&InMemorySandbox>,
    stop: &AtomicBool,
) {
    let mut pointed = crate::replace::after().map(|_| crate::replace::Producer::new(root));
    let spool = match pointed {
        Some(_) => None,
        None => Some(IntakeSpool::open(&root.join(SPOOL)).expect("the producer's spool handle opens")),
    };
    let kind = EventKind::new("answer").expect("a label");
    let mut served = BTreeSet::new();
    let once = std::env::var_os(PRODUCE_ONCE).is_some();
    if once {
        let text = std::fs::read_to_string(root.join(PRODUCED)).unwrap_or_default();
        served.extend(
            text.lines()
                .filter_map(|line| line.parse::<CorrelationId>().ok()),
        );
    }
    let jobs = FileSandbox::new(root);
    let lasts = Duration::from_millis(number(JOB_MS).unwrap_or(0));
    let mut seen: BTreeMap<CorrelationId, Instant> = BTreeMap::new();
    while !stop.load(Ordering::Relaxed) {
        // Under the tool plan the producer stands for the sandbox: it publishes a completion for each job the
        // sandbox accepted, once the job has lasted `TOD_WHOLE_JOB_MS` in this host's sight.
        let due: Vec<CorrelationId> = if plan().tools() {
            let accepted: Vec<CorrelationId> = match memory {
                Some(sandbox) => {
                    let calls = sandbox.submitted();
                    let taken = calls
                        .iter()
                        .filter(|call| call.answer == Ok(Submitted::New));
                    taken.map(|call| call.correlation).collect()
                }
                None => {
                    let accepted = jobs.accepted();
                    let ids = accepted.iter().filter_map(|(job, _)| job.parse().ok());
                    ids.collect()
                }
            };
            let ended = accepted.into_iter().filter(|job| {
                let first = *seen.entry(*job).or_insert_with(Instant::now);
                first.elapsed() >= lasts
            });
            ended.collect()
        } else if number(JOB_MS).is_some() {
            // Under the wait plan, the producer starts the `TOD_WHOLE_JOB_MS` timer when it first observes an
            // unserved open wait.
            let page = PageLimit::new(64).expect("a page inside the bound");
            let through = Timestamp::from_millis(8_000_000_000_000);
            let mut after = None;
            loop {
                let index = DueIndex::OpenWaitDeadline;
                let rows = records.records_due(index, through, after.as_ref(), page);
                let rows = rows.unwrap_or_default();
                for row in &rows {
                    if let Record::Wait(wait) = row.record() {
                        after = Some((wait.deadline, Key::Wait(wait.correlation_id)));
                        if !served.contains(&wait.correlation_id) {
                            seen.entry(wait.correlation_id).or_insert_with(Instant::now);
                        }
                    }
                }
                if rows.len() < page.get() {
                    break;
                }
            }
            let ended: Vec<CorrelationId> = seen
                .iter()
                .filter(|(_, first)| first.elapsed() >= lasts)
                .map(|(wait, _)| *wait)
                .collect();
            for wait in &ended {
                seen.remove(wait);
            }
            ended
        } else {
            let rows = records.scan(RecordKind::Wait).unwrap_or_default();
            let ids = rows.iter().filter_map(|row| match row.record() {
                Record::Wait(wait) => Some(wait.correlation_id),
                _ => None,
            });
            ids.collect()
        };
        for correlation in due {
            if !served.insert(correlation) {
                continue;
            }
            let key = completion_key(correlation);
            let delivery = DeliveryId::new(source(), key.clone());
            if matches!(records.event_by_delivery(&delivery), Ok(Some(_))) {
                continue;
            }
            let arrival = Arrival::new(key, kind.clone(), vec![], b"answer".to_vec())
                .with_correlation_id(correlation);
            let appended = match &mut pointed {
                Some(producer) => producer.append(&source(), &arrival).map(|_| None),
                None => {
                    let spool = spool.as_ref().expect("the producer's spool handle");
                    spool.append(&source(), &arrival).map(Some)
                }
            };
            if let (Ok(Some(position)), true) = (&appended, crate::feed::timed()) {
                eprintln!(
                    "host: answer wait={correlation} position={} at_ms={}",
                    position.get(),
                    crate::feed::unix_ms()
                );
            }
            if appended.is_err() {
                served.remove(&correlation);
            } else if once {
                let mut options = std::fs::OpenOptions::new();
                options.create(true).append(true);
                let mut log = options
                    .open(root.join(PRODUCED))
                    .expect("the producer's log opens");
                writeln!(log, "{correlation}").expect("the producer's log takes a line");
            }
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// The exit status is 0 for a settled store, `TIMED_OUT` at the limit, and an `OPEN_*` code for an adapter
/// that refused to open.
pub fn run(root: &Path) -> i32 {
    let mut knobs: Vec<String> = std::env::vars()
        .filter(|(name, _)| name.starts_with("TOD_WHOLE_") || name == "TOD_SEED")
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    knobs.sort();
    eprintln!("host: knobs {}", knobs.join(" "));
    let limit = Duration::from_millis(number(LIMIT_MS).unwrap_or(150_000));
    let started = Instant::now();
    let kill_name = std::env::var(KILL_NAME).ok();
    let sites = Sites::new(
        &root.join(SITE_LOG),
        number(KILL_AT),
        kill_name,
        number(REFUSE_SPEND),
        HoldRule::of_env(root),
    );
    let opened = match stores::open(&root.join(STORES)) {
        Ok(opened) => opened,
        Err(error) => {
            eprintln!("host: the stores refused: {error:?}");
            return OPEN_STORES;
        }
    };
    let mut steps = match crate::replace::Steps::start(root, &sites, &opened.records) {
        Ok(steps) => steps,
        Err(error) => {
            eprintln!("host: a listed spool refused: {error:?}");
            return OPEN_SPOOL;
        }
    };
    let first = match &steps {
        Some(steps) => steps.kernel_spool(),
        None => IntakeSpool::open(&root.join(SPOOL)),
    };
    let spool = match first {
        Ok(spool) => spool,
        Err(error) => {
            eprintln!("host: the spool refused: {error:?}");
            return OPEN_SPOOL;
        }
    };
    let file = match FileDestination::open(&root.join(DESTINATION_FILE)) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("host: the destination file refused: {error:?}");
            return OPEN_DESTINATION;
        }
    };
    eprintln!(
        "host: descriptors open across exec: {:?}",
        descriptors::inherited()
    );
    let exe = std::env::current_exe().expect("the test binary's path");
    let plan = std::env::var(PLAN).unwrap_or_default();
    let launch = Launch::new(exe)
        .env(ROLE, "peer")
        .env(ROOT, root)
        .env(GOALS, goals().to_string())
        .env(NAP_MS, std::env::var(NAP_MS).unwrap_or_default())
        .env(
            crate::WAIT_MS,
            std::env::var(crate::WAIT_MS).unwrap_or_default(),
        )
        .env(RETOOL, std::env::var(RETOOL).unwrap_or_default())
        .env(
            crate::feed::TIMES,
            std::env::var(crate::feed::TIMES).unwrap_or_default(),
        )
        .env(
            crate::feed::TURNS,
            std::env::var(crate::feed::TURNS).unwrap_or_default(),
        )
        .env(
            crate::feed::THINK_MS,
            std::env::var(crate::feed::THINK_MS).unwrap_or_default(),
        )
        .env(PLAN, plan);
    let pass = |launch: Launch, name: &str| launch.env(name, std::env::var(name).unwrap_or_default());
    let launch = pass(launch, crate::agent::WORK);
    let launch = pass(launch, crate::RECALL);
    let launch = pass(launch, crate::agent::THINK);
    let launch = pass(launch, crate::agent::STEP_EVERY);
    let launch = pass(launch, crate::agent::HANDLE_FIRST);
    let launch = pass(launch, crate::agent::TURN_MODEL);
    let launch = pass(launch, "TOD_SEED");
    let runner = match descriptors::child_runner(launch) {
        Ok(runner) => runner,
        Err(refusal) => {
            eprintln!("host: the runner refused: {refusal}");
            return OPEN_RUNNER;
        }
    };
    // With a busy rule in the environment the host's record store handle stands on a connection under it.
    let (records, blobs) = (opened.records, opened.blobs);
    let records = match pace::records_under_rule(root) {
        Some(ruled) => {
            drop(records);
            ruled
        }
        None => records,
    };
    let records = hold::asking_again(records);
    let (store, blobs) = (Arc::new(records), Arc::new(blobs));
    let (spool, file) = (Arc::new(spool), Arc::new(file));
    let records: Arc<dyn RecordStore> = store.clone();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let seed = (nanos as u64) ^ u64::from(std::process::id()).rotate_left(32);
    // `TOD_WHOLE_ADAPTERS=memory` wires the workspace's in-memory compute and sandbox adapters.
    let memory = std::env::var(ADAPTERS).is_ok_and(|kind| kind == "memory");
    let in_memory = memory.then(|| {
        let compute = Arc::new(InMemoryCompute::default());
        let sandbox = Arc::new(InMemorySandbox::new(Arc::clone(&compute)));
        (compute, sandbox)
    });
    let (compute, sandbox): (Arc<dyn Compute>, Arc<dyn Sandbox>) = match &in_memory {
        Some((compute, sandbox)) => (compute.clone(), sandbox.clone()),
        None => (
            Arc::new(FileCompute::new(root)),
            Arc::new(FileSandbox::new(root)),
        ),
    };
    let ports = Ports {
        record_store: Arc::new(Sited {
            inner: Arc::clone(&records),
            sites: Arc::clone(&sites),
        }),
        blob_store: Arc::new(Sited::<dyn tod_core::ports::blob_store::BlobStore> {
            inner: blobs.clone(),
            sites: Arc::clone(&sites),
        }),
        clock: Arc::new(InMemoryClock::new(system_clock())),
        entropy: Arc::new(InMemoryEntropy::new(seed)),
        intake: Arc::new(Sited::<dyn tod_core::ports::intake::Intake> {
            inner: spool.clone(),
            sites: Arc::clone(&sites),
        }),
        destination: Arc::new(Sited::<dyn tod_core::ports::destination::Destination> {
            inner: file.clone(),
            sites: Arc::clone(&sites),
        }),
        sandbox: Arc::new(Sited::<dyn Sandbox> {
            inner: sandbox,
            sites: Arc::clone(&sites),
        }),
        compute: Arc::new(Sited::<dyn Compute> {
            inner: compute,
            sites: Arc::clone(&sites),
        }),
        model_access: Arc::new(Sited::<dyn ModelAccess> {
            inner: Arc::new(ModelStandIn::new(root)),
            sites: Arc::clone(&sites),
        }),
    };
    let policy = ModelPolicy::new(
        ModelVersion::new("stand-in-1").expect("a model's name"),
        InstructionVersion::new("rules-1").expect("a policy's name"),
        b"Answer the question in one line.".to_vec(),
        32,
    );
    let runner: Arc<dyn Runner> = Arc::new(Sited::<dyn Runner> {
        inner: Arc::new(runner),
        sites: Arc::clone(&sites),
    });
    let page = PageLimit::new(crate::number(crate::feed::PAGE).unwrap_or(8)).expect("a page inside the bound");
    let limits = RunLimits::new(16, 20_000, page);
    let build = |spool: Option<IntakeSpool>| -> Result<Worker, String> {
        let mut ports = ports.clone();
        if let Some(spool) = spool {
            ports.intake = Arc::new(Sited::<dyn tod_core::ports::intake::Intake> {
                inner: Arc::new(spool),
                sites: Arc::clone(&sites),
            });
        }
        let taken = if std::env::var_os(crate::replace::NAMED_KERNEL).is_some() {
            crate::replace::named()
        } else {
            crate::sources()
        };
        let built = Worker::new(ports, Arc::clone(&runner), taken, limits);
        let worker = built.map_err(|error| error.to_string())?;
        let worker = worker.with_model(policy.clone(), Cost::from_billionths(0));
        Ok(if std::env::var_os(CLAIM_WOKEN).is_some() {
            worker.claiming_woken()
        } else {
            worker
        })
    };
    let stop = AtomicBool::new(false);
    if std::env::var_os(TAKE_ONLY).is_some() {
        let mut worker = match build(None) {
            Ok(worker) => worker,
            Err(error) => {
                eprintln!("host: the worker refused: {error}");
                return 24;
            }
        };
        let (mut stored, mut bound, mut empty) = (0, 0, 0);
        while empty < 3 {
            let done = worker.take_in();
            stored += done.stored;
            bound += done.bound;
            empty = if done.stored + done.bound == 0 { empty + 1 } else { 0 };
        }
        eprintln!("host: took in alone: stored={stored} bound={bound}");
        return 0;
    }
    std::thread::scope(|scope| {
        if waits() {
            let memory = in_memory.as_ref().map(|(_, sandbox)| sandbox.as_ref());
            let (records, stop) = (&records, &stop);
            scope.spawn(move || produce(root, records, memory, stop));
        }
        let watch = match steps.as_ref() {
            Some(steps) if crate::retire::first() => steps.kernel_spool(),
            _ => IntakeSpool::open(&root.join(SPOOL)),
        };
        let watch = watch.expect("the watcher's spool handle opens");
        let tally = &sites.tally;
        let status = if crate::serve::chosen() {
            let free = std::env::var(LEASE).is_ok_and(|kind| kind == "free");
            let held = if free {
                root.join("lease")
            } else {
                root.join(crate::STORES)
            };
            let _ = std::fs::create_dir_all(&held);
            let waited = Instant::now();
            let lease = loop {
                match tod::stores::lock(&held) {
                    Ok(lease) => break lease,
                    Err(refusal) if waited.elapsed() > Duration::from_secs(5) => {
                        eprintln!("host: the lease refused: {refusal:?}");
                        std::process::exit(OPEN_RUNNER);
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            };
            let sink = std::fs::metadata(root.join(DESTINATION_FILE)).expect("the sink's file stands");
            let opened = tod::serve::setup::Opened {
                records: store.clone(),
                blobs: blobs.clone(),
                spool: spool.clone(),
                sink: file.clone(),
                sink_identity: (sink.dev(), sink.ino(), sink.uid()),
                lease,
            };
            let (ports, runner) = (ports.clone(), Arc::clone(&runner));
            let records = Arc::clone(&records);
            crate::serve::run(
                root, ports, runner, &opened, records, watch, started, limit, &sites,
            )
        } else {
            match build(None) {
                Ok(worker) => step(
                    worker,
                    &build,
                    steps.as_mut(),
                    root,
                    records.as_ref(),
                    &watch,
                    started,
                    limit,
                    tally,
                ),
                Err(error) => {
                    eprintln!("host: the worker refused: {error}");
                    24
                }
            }
        };
        stop.store(true, Ordering::Relaxed);
        tally.print();
        eprintln!("host: cpu_ms={}", pace::cpu_ms());
        eprintln!(
            "host: faults at the end: records {:?}, blobs {:?}",
            store.fault(),
            blobs.fault()
        );
        status
    })
}

/// Each task's state with the whole seconds its stored lease has left, and each wait's state.
fn stored_states(records: &dyn RecordStore) -> String {
    let now = records.now().map_or(0, |now| now.as_millis());
    let mut states = Vec::new();
    for row in records.scan(RecordKind::Task).unwrap_or_default() {
        if let Record::Task(task) = row.record() {
            let left = task
                .lease_expires_at
                .map(|expiry| expiry.as_millis().saturating_sub(now) / 1_000);
            states.push(format!("task {:?} lease-left-s {left:?}", task.state));
        }
    }
    for row in records.scan(RecordKind::Wait).unwrap_or_default() {
        if let Record::Wait(wait) = row.record() {
            states.push(format!("wait {:?}", wait.state));
        }
    }
    states.join(", ")
}

#[allow(clippy::too_many_arguments)]
fn step(
    mut worker: Worker,
    build: &dyn Fn(Option<IntakeSpool>) -> Result<Worker, String>,
    mut steps: Option<&mut crate::replace::Steps>,
    root: &Path,
    records: &dyn RecordStore,
    spool: &IntakeSpool,
    started: Instant,
    limit: Duration,
    tally: &Tally,
) -> i32 {
    let mut last = None;
    let mut stored = String::new();
    // An idle pass is followed by a sleep of `TOD_WHOLE_IDLE_MS` milliseconds, 2 where unset, and a quiet
    // pass of a held run by `TOD_WHOLE_QUIET_MS` milliseconds, the idle sleep where unset. With
    // `TOD_WHOLE_STAY_MS` the host steps on behind a settled root until that many milliseconds from its start.
    let rest = Duration::from_millis(number(IDLE_MS).unwrap_or(2));
    let quiet = number(QUIET_MS).map_or(rest, Duration::from_millis);
    let stay = number(STAY_MS).map(Duration::from_millis);
    let tidies = std::env::var(crate::replace::TIDY)
        .is_ok_and(|rule| rule == "always" || rule == "carry" || rule == "refuse");
    let tidies_any = std::env::var_os(TIDY_ANY).is_some();
    let mut settled_at = None;
    let gap = crate::feed::settled_gap();
    let mut checked: Option<Instant> = None;
    loop {
        let began = Instant::now();
        let pass = worker.pass();
        let kind = format!("{:?}", pass.did);
        let name = kind.split(['(', ' ', '{']).next().unwrap_or_default();
        tally.call(&format!("pass:{name}"), began.elapsed(), false);
        if goals() == 1 && pass.did == PassKind::Idle {
            let states = stored_states(records);
            if states != stored {
                eprintln!(
                    "host: {:>6} ms stored: {states}",
                    started.elapsed().as_millis()
                );
                stored = states;
            }
        }
        if last.as_ref() != Some(&pass.did) {
            eprintln!(
                "host: {:>6} ms {:?}",
                started.elapsed().as_millis(),
                pass.did
            );
            last = Some(pass.did.clone());
        }
        let rest = match pass.did {
            PassKind::Idle => rest,
            PassKind::Quiet => quiet,
            _ => Duration::ZERO,
        };
        let seeking = matches!(pass.did, PassKind::Idle | PassKind::Ended(_));
        let mut moved = false;
        if let Some(steps) = steps.as_deref_mut()
            && steps.after_pass(seeking, records)
        {
            moved = true;
            steps.sites().pass("replace.move:before");
            drop(worker);
            steps.sites().pass("replace.move:dropped");
            steps.moved();
            let mut next = steps.kernel_spool();
            if next.is_err() && matches!(steps.scan(records), Ok(Some(_))) {
                eprintln!("host: the spool behind the move went, and the host took its place anew");
                next = steps.kernel_spool();
            }
            let next = next.map_err(|error| format!("{error:?}"));
            worker = match next.and_then(|spool| build(Some(spool))) {
                Ok(worker) => worker,
                Err(error) => {
                    eprintln!("host: no worker over the next spool: {error}");
                    return OPEN_SPOOL;
                }
            };
            steps.sites().pass("replace.move:after");
        }
        if seeking
            && !moved
            && let Some(steps) = steps.as_deref_mut()
        {
            match steps.scan(records) {
                Ok(None) => {}
                Ok(Some(changed)) => {
                    moved = true;
                    settled_at = None;
                    if changed {
                        drop(worker);
                        let next = steps.kernel_spool().map_err(|error| format!("{error:?}"));
                        worker = match next.and_then(|spool| build(Some(spool))) {
                            Ok(worker) => worker,
                            Err(error) => {
                                eprintln!("host: no worker over the kernel's spool: {error}");
                                return OPEN_SPOOL;
                            }
                        };
                    }
                }
                Err(error) => {
                    eprintln!("host: a listed spool refused: {error:?}");
                    return OPEN_SPOOL;
                }
            }
        }
        if tidies
            && (seeking || tidies_any)
            && let Some(steps) = steps.as_deref_mut()
        {
            steps.tidy(records);
        }
        let mut retire_rests = crate::retire::form().is_none();
        if seeking
            && !moved
            && let Some(steps) = steps.as_deref_mut()
        {
            retire_rests = steps.retire(records);
        }
        // The host checks `rested` after the carry so an unread copy appended during the pass keeps the
        // host stepping.
        let rested = !moved && steps.as_deref().is_none_or(|steps| steps.at_rest(records));
        let due = gap.is_none_or(|gap| checked.is_none_or(|at| at.elapsed() >= gap));
        if settled_at.is_none() && seeking && rested && due {
            checked = Some(Instant::now());
            if settled(root, records, spool) {
                eprintln!("host: settled at {} ms", started.elapsed().as_millis());
                settled_at = Some(started.elapsed());
            }
        }
        if settled_at.is_some()
            && retire_rests
            && stay.is_none_or(|stay| started.elapsed() >= stay)
            && steps.as_deref_mut().is_none_or(|steps| steps.tidy(records))
        {
            return 0;
        }
        if started.elapsed() > limit {
            eprintln!("host: unsettled at the limit of {} ms", limit.as_millis());
            return TIMED_OUT;
        }
        if !rest.is_zero() {
            std::thread::sleep(rest);
        }
    }
}
