//! Each host process steps one worker over the five adapters of a single root.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::{descriptors, stores};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{PageLimit, Record, RecordKind, RecordStore, Versioned};
use tod_core::ports::runner::Runner;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{EventStatus, TaskState};
use tod_destination_file::FileDestination;
use tod_intake_spool::IntakeSpool;
use tod_kernel::{PassKind, RunLimits, Worker};
use tod_runner_child::Launch;
use tod_store_sqlite::system_clock;

use crate::sites::{Sited, Sites};
use crate::{DESTINATION_FILE, KILL_AT, LIMIT_MS, ROLE, ROOT, SITE_LOG, SPOOL, STORES, source};

pub const OPEN_STORES: i32 = 20;
pub const OPEN_SPOOL: i32 = 21;
pub const OPEN_DESTINATION: i32 = 22;
pub const OPEN_RUNNER: i32 = 23;
pub const TIMED_OUT: i32 = 3;

fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|text| text.parse().ok())
}

fn settled(store: &dyn RecordStore) -> bool {
    let Ok(tasks) = store.scan(RecordKind::Task) else {
        return false;
    };
    let Ok(events) = store.scan(RecordKind::Event) else {
        return false;
    };
    let done = |row: &Versioned| {
        matches!(row.record(), Record::Task(task) if task.state == TaskState::Done)
    };
    let handled = |row: &Versioned| {
        matches!(row.record(), Record::Event(event) if event.status == EventStatus::Handled)
    };
    !tasks.is_empty() && tasks.iter().all(done) && events.iter().all(handled)
}

/// The exit status is 0 for a settled store, `TIMED_OUT` at the limit, and an `OPEN_*` code for an adapter
/// that refused to open.
pub fn run(root: &Path) -> i32 {
    let limit = Duration::from_millis(number(LIMIT_MS).unwrap_or(90_000));
    let started = Instant::now();
    let sites = Sites::new(&root.join(SITE_LOG), number(KILL_AT));
    let opened = match stores::open(&root.join(STORES)) {
        Ok(opened) => opened,
        Err(error) => {
            eprintln!("host: the stores refused: {error:?}");
            return OPEN_STORES;
        }
    };
    let spool = match IntakeSpool::open(&root.join(SPOOL)) {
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
    let launch = Launch::new(exe).env(ROLE, "peer").env(ROOT, root);
    let runner = match descriptors::child_runner(launch) {
        Ok(runner) => runner,
        Err(refusal) => {
            eprintln!("host: the runner refused: {refusal}");
            return OPEN_RUNNER;
        }
    };
    let records: Arc<dyn RecordStore> = Arc::new(opened.records);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let seed = (nanos as u64) ^ u64::from(std::process::id()).rotate_left(32);
    let compute = Arc::new(InMemoryCompute::default());
    let ports = Ports {
        record_store: Arc::new(Sited {
            inner: Arc::clone(&records),
            sites: Arc::clone(&sites),
        }),
        blob_store: Arc::new(Sited::<dyn tod_core::ports::blob_store::BlobStore> {
            inner: Arc::new(opened.blobs),
            sites: Arc::clone(&sites),
        }),
        clock: Arc::new(InMemoryClock::new(system_clock())),
        entropy: Arc::new(InMemoryEntropy::new(seed)),
        intake: Arc::new(Sited::<dyn tod_core::ports::intake::Intake> {
            inner: Arc::new(spool),
            sites: Arc::clone(&sites),
        }),
        destination: Arc::new(Sited::<dyn tod_core::ports::destination::Destination> {
            inner: Arc::new(file),
            sites: Arc::clone(&sites),
        }),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    };
    let runner: Arc<dyn Runner> = Arc::new(Sited::<dyn Runner> {
        inner: Arc::new(runner),
        sites,
    });
    let page = PageLimit::new(8).expect("a page of eight rows");
    let limits = RunLimits::new(16, 20_000, page);
    let mut worker = match Worker::new(ports, runner, vec![source()], limits) {
        Ok(worker) => worker,
        Err(error) => {
            eprintln!("host: the worker refused: {error}");
            return 24;
        }
    };
    let mut last = None;
    loop {
        let pass = worker.pass();
        if last.as_ref() != Some(&pass.did) {
            eprintln!(
                "host: {:>6} ms {:?}",
                started.elapsed().as_millis(),
                pass.did
            );
            last = Some(pass.did.clone());
        }
        let resting = matches!(pass.did, PassKind::Idle | PassKind::Quiet);
        if matches!(pass.did, PassKind::Idle | PassKind::Ended(_)) && settled(records.as_ref()) {
            drop(worker);
            eprintln!("host: settled at {} ms", started.elapsed().as_millis());
            return 0;
        }
        if started.elapsed() > limit {
            eprintln!("host: unsettled at the limit of {} ms", limit.as_millis());
            return TIMED_OUT;
        }
        if resting {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}
