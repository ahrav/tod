use std::sync::Arc;
use std::time::Instant;

use tod::stores;
use tod_core::port_error::PortError;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::{Batch, Intake};
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{PageLimit, RecordStore};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{DeliveryId, Position, SourceId};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{RunLimits, Worker};
use tod_store_sqlite::system_clock;

use crate::{SPOOL, STORES, Shape, new_run, number, pace, scratch, source};

const SIZES: &str = "TOD_WHOLE_LOOKUP_SIZES";
const TAKEN: &str = "TOD_WHOLE_LOOKUP_TAKEN";
const READ: &str = "TOD_WHOLE_LOOKUP_READ";
const ROUNDS: usize = 3;
const COLD: &str = "TOD_WHOLE_LOOKUP_COLD";

fn uncache(dir: &std::path::Path) {
    for entry in std::fs::read_dir(dir).expect("the directory lists") {
        let path = entry.expect("an entry").path();
        let dropped = std::process::Command::new("dd")
            .arg(format!("if={}", path.display()))
            .args(["iflag=nocache", "count=0", "status=none"])
            .status();
        assert!(dropped.is_ok_and(|status| status.success()), "{path:?}");
    }
}

struct Unacked(Arc<IntakeSpool>);

impl Intake for Unacked {
    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.0.last(source)
    }

    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        self.0.read(source, after, max)
    }

    fn ack(&self, _source: &SourceId, _through: Position) -> Result<(), PortError> {
        Ok(())
    }
}

fn take_in(records: Arc<dyn RecordStore>, blobs: Arc<tod_blob_fs::FsBlobStore>, spool: &Arc<IntakeSpool>, wanted: usize) -> usize {
    let compute = Arc::new(InMemoryCompute::default());
    let ports = Ports {
        record_store: records,
        blob_store: blobs,
        clock: Arc::new(InMemoryClock::new(system_clock())),
        entropy: Arc::new(InMemoryEntropy::new(7)),
        intake: Arc::new(Unacked(Arc::clone(spool))),
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    };
    let page = PageLimit::new(64).expect("a page of 64 rows");
    let limits = RunLimits::new(16, 20_000, page);
    let runner = Arc::new(InMemoryRunner::default());
    let mut worker = Worker::new(ports, runner, vec![source()], limits).expect("a worker");
    let mut stored = 0;
    while stored < wanted {
        let took = worker.take_in().stored;
        if took == 0 {
            break;
        }
        stored += took;
    }
    stored
}

fn walk(spool: &IntakeSpool, records: Option<&dyn RecordStore>, max: usize) -> [usize; 4] {
    let source = source();
    let (mut after, mut reads, mut read, mut found, mut missing) = (Position::START, 0, 0, 0, 0);
    loop {
        let batch = spool.read(&source, after, max).expect("the spool reads");
        reads += 1;
        if batch.arrivals().is_empty() {
            return [reads, read, found, missing];
        }
        for arrival in batch.arrivals() {
            let Some(records) = records else {
                continue;
            };
            let delivery = DeliveryId::new(source.clone(), arrival.key().clone());
            match records.event_by_delivery(&delivery).expect("the lookup answers") {
                Some(_) => found += 1,
                None => missing += 1,
            }
        }
        read += batch.arrivals().len();
        after = batch.position();
    }
}

pub fn cost() {
    let run = new_run();
    let sizes = std::env::var(SIZES).unwrap_or_else(|_| "1000,10000".to_owned());
    let percent = number(TAKEN).unwrap_or(100).min(100);
    let batches = std::env::var(READ).unwrap_or_else(|_| "64".to_owned());
    for size in sizes.split(',') {
        let n: usize = size.parse().expect("a count of deliveries");
        let shape = Shape {
            goals: n,
            ..Shape::of_env()
        };
        let began = Instant::now();
        let root = scratch(&run, &format!("lookup-{n}"), shape);
        let laid = began.elapsed();
        let open = || {
            let opened = stores::open(&root.join(STORES)).expect("the stores open");
            let records: Arc<dyn RecordStore> = Arc::new(opened.records);
            let spool = Arc::new(IntakeSpool::open(&root.join(SPOOL)).expect("the spool opens"));
            (records, Arc::new(opened.blobs), spool)
        };
        let (records, blobs, spool) = open();
        let began = Instant::now();
        let wanted = n * percent / 100;
        let taken = take_in(Arc::clone(&records), blobs, &spool, wanted);
        let took_in = began.elapsed();
        println!(
            "lookup n={n}: laid in {} ms, {taken} taken in with no acknowledgement in {} ms",
            laid.as_millis(),
            took_in.as_millis()
        );
        let cold = std::env::var_os(COLD).is_some();
        let mut handles = Some((records, spool));
        for (round, max) in batches.split(',').flat_map(|max| (1..=ROUNDS).map(move |round| (round, max))) {
            if cold {
                drop(handles.take());
                uncache(&root.join(SPOOL));
                uncache(&root.join(STORES).join(stores::RECORDS));
                let (records, _, spool) = open();
                handles = Some((records, spool));
            }
            let (records, spool) = handles.as_ref().expect("the handles stand");
            let max: usize = max.parse().expect("a batch size");
            let (began, cpu) = (Instant::now(), pace::cpu_ms());
            let [reads, read, ..] = walk(spool, None, max);
            let alone = began.elapsed();
            let began = Instant::now();
            let [_, _, found, missing] = walk(spool, Some(records.as_ref()), max);
            let both = began.elapsed();
            let each = both.as_micros() as f64 / read.max(1) as f64;
            println!(
                "lookup n={n} round={round} batch={max} cold={cold}: {reads} reads of {read} deliveries in {} ms; \
                 with the lookups {} ms, {each:.1} us a delivery, found={found} missing={missing}, cpu_ms={}",
                alone.as_millis(),
                both.as_millis(),
                pace::cpu_ms() - cpu
            );
        }
        let (_, spool) = handles.as_ref().expect("the handles stand");
        let source = source();
        let last = spool.last(&source).expect("the last position reads");
        let began = Instant::now();
        spool.ack(&source, last).expect("the whole acknowledgement");
        println!(
            "lookup n={n}: the whole acknowledgement took {} ms",
            began.elapsed().as_millis()
        );
    }
}
