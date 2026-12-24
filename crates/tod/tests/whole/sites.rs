//! `Sited::around` passes two kill sites: `{name}:before` precedes the adapter's call and `{name}:after` follows
//! its return. A host started with a kill site prints `AT <ordinal> <name>` at that site and reads one line of
//! its input: at the input's end it parks, so the driver's kill lands at that site, and a line resumes it.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::{Batch, Intake};
use tod_core::ports::model_access::{ModelAccess, ModelAnswer, ModelError, ModelRequest};
use tod_core::ports::record_store::{
    CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, Record, RecordKind, RecordStore,
    Transaction, Versioned,
};
use tod_core::ports::runner::{RunPoll, Runner, Submitted};
use tod_core::ports::sandbox::{JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, EventId, Key, ModelVersion,
    Operation, Position, Receipt, SourceId, TaskId, Timestamp, WaitState,
};
use tod_core::run::RunReply;

use crate::hold::{HoldRule, commit_under_hold};

/// `TOD_WHOLE_PAGE_FAIL` holds `<nth>,<ms>`. From the process's nth `records_with` call on, `records_with` and
/// `records_due` return `Unavailable` for `ms` milliseconds. The host logs the start time and the time of the
/// first page check that observes expiry.
fn page_fails(counted: bool) -> bool {
    static SET: std::sync::OnceLock<Option<(u64, u128)>> = std::sync::OnceLock::new();
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static FROM: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    static OVER: AtomicBool = AtomicBool::new(false);
    let set = SET.get_or_init(|| {
        let text = std::env::var("TOD_WHOLE_PAGE_FAIL").ok()?;
        let (nth, ms) = text.split_once(',')?;
        Some((nth.parse().ok()?, ms.parse().ok()?))
    });
    let Some((nth, ms)) = *set else { return false };
    let calls = if counted {
        CALLS.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        CALLS.load(Ordering::SeqCst)
    };
    if calls < nth {
        return false;
    }
    let from = FROM.get_or_init(|| {
        eprintln!("host: page reads fail from at_ms={}", crate::feed::unix_ms());
        Instant::now()
    });
    let failing = from.elapsed().as_millis() < ms;
    if !failing && !OVER.swap(true, Ordering::SeqCst) {
        eprintln!("host: page reads answer again at_ms={}", crate::feed::unix_ms());
    }
    failing
}

fn page_failure() -> PortError {
    let kind = tod_core::port_error::PortErrorKind::Unavailable;
    PortError::new(kind, "the row's knob fails this page read")
}
use crate::pace::Tally;

pub const ONE_A_READ: &str = "TOD_WHOLE_ONE_A_READ";
const PROBE_US: &str = "TOD_WHOLE_PROBE_US";

pub struct Sites {
    /// `true` from a commit whose one put is a source cursor to the next commit.
    idle: AtomicBool,
    named: AtomicBool,
    count: AtomicU64,
    kill_at: Option<u64>,
    kill_name: Option<String>,
    /// The ordinal of the commit of a spend row alone that answers `Unavailable` with nothing committed.
    refuse_spend: Option<u64>,
    spends: AtomicU64,
    hold: HoldRule,
    /// The count of idle cursor commits so far.
    cursors: AtomicU64,
    log: Mutex<File>,
    pub tally: Tally,
    pub calls: AtomicU64,
    pub cursor: AtomicU64,
    pub pass_cursor: AtomicU64,
    pub pass_last: AtomicU64,
}

impl Sites {
    /// Each `Sites` value starts its ordinals at 1 and appends one line `<ordinal> <name>` to `log` at each pass.
    /// With `kill_name`, the first pass of a site of that name is the kill site.
    pub fn new(
        log: &Path,
        kill_at: Option<u64>,
        kill_name: Option<String>,
        refuse_spend: Option<u64>,
        hold: HoldRule,
    ) -> Arc<Self> {
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .expect("the site log opens");
        Arc::new(Self {
            idle: AtomicBool::new(false),
            named: AtomicBool::new(false),
            count: AtomicU64::new(0),
            kill_at,
            kill_name,
            refuse_spend,
            spends: AtomicU64::new(0),
            hold,
            cursors: AtomicU64::new(0),
            log: Mutex::new(log),
            tally: Tally::new(),
            calls: AtomicU64::new(0),
            cursor: AtomicU64::new(0),
            pass_cursor: AtomicU64::new(0),
            pass_last: AtomicU64::new(0),
        })
    }

    /// Returns the ordinal of this pass.
    pub fn pass(&self, name: &str) -> u64 {
        let n = self.count.fetch_add(1, Ordering::SeqCst) + 1;
        let mut log = self.log.lock().unwrap_or_else(PoisonError::into_inner);
        writeln!(log, "{n} {name}").expect("the site log takes a line");
        let named =
            self.kill_name.as_deref() == Some(name) && !self.named.swap(true, Ordering::SeqCst);
        if self.kill_at == Some(n) || named {
            println!("AT {n} {name}");
            std::io::stdout().flush().expect("the announcement leaves");
            let mut resume = String::new();
            let read = std::io::stdin().read_line(&mut resume);
            while !read.as_ref().is_ok_and(|read| *read > 0) {
                std::thread::park();
            }
        }
        n
    }
}

pub struct Sited<T: ?Sized> {
    pub inner: Arc<T>,
    pub sites: Arc<Sites>,
}

impl<T: ?Sized> Sited<T> {
    fn around<R>(&self, name: &str, call: impl FnOnce(&T) -> R) -> R {
        self.sites.pass(&format!("{name}:before"));
        let result = call(&self.inner);
        self.sites.pass(&format!("{name}:after"));
        result
    }
}

impl Sited<dyn RecordStore> {
    /// Times one read for the host's tally.
    fn read<R>(
        &self,
        call: impl FnOnce(&dyn RecordStore) -> Result<R, PortError>,
    ) -> Result<R, PortError> {
        let started = Instant::now();
        let answer = call(&*self.inner);
        self.sites.calls.fetch_add(1, Ordering::Relaxed);
        self.sites
            .tally
            .call("read", started.elapsed(), answer.is_err());
        answer
    }
}

impl RecordStore for Sited<dyn RecordStore> {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.read(|store| store.now())
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.read(|store| store.get(key))
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.read(|store| store.scan(kind))
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.read(|store| store.event_by_delivery(delivery))
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.read(|store| store.pending_event_summary(source))
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(|store| store.pending_events_by_correlation(correlation, after, limit))
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read(|store| store.open_waits_of_task(task, after, limit))
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        if page_fails(true) {
            return Err(page_failure());
        }
        self.read(|store| store.records_with(entry, after, limit))
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        if page_fails(false) {
            return Err(page_failure());
        }
        self.read(|store| store.records_due(index, through, after, limit))
    }

    /// A commit whose one put is a source cursor and the acknowledgement behind it pass no site: a seeking
    /// pass with nothing to take in makes that pair, so their count follows the host's idle time.
    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let puts = transaction.puts();
        self.sites.calls.fetch_add(1, Ordering::Relaxed);
        let moved = puts.iter().find_map(|put| match put.record() {
            Record::SourceCursor(cursor) => Some(cursor.position.get()),
            _ => None,
        });
        let timed_out: Vec<(CorrelationId, u64)> = puts
            .iter()
            .filter_map(|put| match put.record() {
                Record::Wait(wait) if wait.state == WaitState::TimedOut => {
                    Some((wait.correlation_id, wait.deadline.as_millis()))
                }
                _ => None,
            })
            .collect();
        let leased: Vec<String> = puts
            .iter()
            .filter_map(|put| match put.record() {
                Record::Task(task) if std::env::var_os("TOD_WHOLE_LEASE_LOG").is_some() => {
                    let expiry = task.lease_expires_at.map_or(0, |at| at.as_millis());
                    Some(format!(
                        "task={} state={:?} lease_expires_at={expiry} token={} grants={}",
                        task.id,
                        task.state,
                        task.fencing_token.get(),
                        task.grants_since_step
                    ))
                }
                _ => None,
            })
            .collect();
        let answer = self.commit_inner(transaction);
        if answer.is_ok() {
            for line in leased {
                eprintln!("host: stored {line} at_ms={}", crate::feed::unix_ms());
            }
            if let Some(position) = moved {
                self.sites.cursor.store(position, Ordering::Relaxed);
            }
            for (wait, deadline) in timed_out {
                eprintln!(
                    "host: timeout wait={wait} at_ms={} deadline={deadline} cursor={} pass_cursor={} pass_last={}",
                    crate::feed::unix_ms(),
                    self.sites.cursor.load(Ordering::Relaxed),
                    self.sites.pass_cursor.load(Ordering::Relaxed),
                    self.sites.pass_last.load(Ordering::Relaxed),
                );
            }
        }
        answer
    }
}

impl Sited<dyn RecordStore> {
    fn commit_inner(&self, transaction: Transaction) -> Result<(), CommitError> {
        let puts = transaction.puts();
        let idle = puts.len() == 1 && matches!(puts[0].key(), Key::SourceCursor(_));
        self.sites.idle.store(idle, Ordering::SeqCst);
        let started = Instant::now();
        if idle {
            let nth = self.sites.cursors.fetch_add(1, Ordering::SeqCst) + 1;
            let answer = if self.sites.hold.cursor == Some(nth) {
                let name = format!("cursor={nth}");
                let commit = || self.inner.commit(transaction);
                commit_under_hold(&self.sites.hold, &name, "cursor", commit)
            } else {
                self.inner.commit(transaction)
            };
            self.sites
                .tally
                .commit("cursor", started.elapsed(), &answer);
            return answer;
        }
        if puts.len() == 1 && matches!(puts[0].key(), Key::Spend(_)) {
            let nth = self.sites.spends.fetch_add(1, Ordering::SeqCst) + 1;
            if self.sites.refuse_spend == Some(nth) {
                eprintln!("host: spend commit {nth} is answered Unavailable and left out");
                return Err(CommitError::Unavailable);
            }
        }
        let kinds: Vec<String> = puts
            .iter()
            .map(|put| format!("{:?}", put.key().kind()))
            .collect();
        let class = if kinds.is_empty() {
            "guards".to_owned()
        } else {
            kinds.join("+")
        };
        let site = self.sites.pass("records.commit:before");
        let started = Instant::now();
        let answer = if self.sites.hold.at == Some(site) {
            let name = format!("site={site}");
            let commit = || self.inner.commit(transaction);
            commit_under_hold(&self.sites.hold, &name, &class, commit)
        } else {
            self.inner.commit(transaction)
        };
        let took = started.elapsed();
        self.sites.pass("records.commit:after");
        self.sites.tally.commit(&class, took, &answer);
        if let Err(error) = &answer {
            eprintln!("host: a commit of {kinds:?} answered {error:?}");
        }
        answer
    }
}

impl BlobStore for Sited<dyn BlobStore> {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.around("blobs.put", |store| store.put(compartment, bytes))
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.inner.get(compartment, hash)
    }
}

impl Intake for Sited<dyn Intake> {
    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.inner.last(source)
    }

    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        static WAIT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
        let wait = WAIT.get_or_init(|| {
            let set = std::env::var("TOD_WHOLE_READ_US").ok();
            set.and_then(|text| text.parse().ok())
        });
        if let Some(micros) = wait {
            std::thread::sleep(std::time::Duration::from_micros(*micros));
        }
        let max = if std::env::var_os(ONE_A_READ).is_some() {
            max.min(1)
        } else {
            max
        };
        self.inner.read(source, after, max)
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        let started = Instant::now();
        let answer = if self.sites.idle.load(Ordering::SeqCst) {
            self.inner.ack(source, through)
        } else {
            self.around("spool.ack", |spool| spool.ack(source, through))
        };
        if let Err(error) = &answer {
            eprintln!(
                "host: ack through {} answered {:?} after {} ms: {}",
                through.get(),
                error.kind(),
                started.elapsed().as_millis(),
                error.detail()
            );
        }
        answer
    }
}

impl Destination for Sited<dyn Destination> {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.around("destination.deliver", |file| {
            file.deliver(operation, payload)
        })
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.inner.lookup(operation)
    }
}

impl Runner for Sited<dyn Runner> {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        self.around("runner.submit", |runner| runner.submit(correlation, task))
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        self.inner.poll(run, task)
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        self.around("runner.answer", |runner| {
            runner.answer(run, task, seq, reply)
        })
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        self.inner.stop(run, task)
    }
}

impl ModelAccess for Sited<dyn ModelAccess> {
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
        self.around("model.call", |model| model.call(correlation, request))
    }
}

impl Compute for Sited<dyn Compute> {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        self.around("compute.provision", |compute| {
            compute.provision(owner, until)
        })
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        self.inner.held(owner)
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        self.around("compute.release", |compute| compute.release(instance))
    }
}

impl Sandbox for Sited<dyn Sandbox> {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        self.around("sandbox.submit", |jobs| {
            jobs.submit(sandbox, correlation, command)
        })
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        self.inner.log(job, from, max)
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        self.inner.recovery(kind)
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        static WAIT: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
        let wait = WAIT.get_or_init(|| {
            let set = std::env::var(PROBE_US).ok();
            set.and_then(|text| text.parse().ok())
        });
        if let Some(micros) = wait {
            std::thread::sleep(std::time::Duration::from_micros(*micros));
        }
        self.inner.probe(handle)
    }
}
