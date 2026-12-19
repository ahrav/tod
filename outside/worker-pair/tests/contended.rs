use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use model_wire::rig;
use model_wire::wire::{Outcome, WireRequest};
use tod_core::port_error::PortError;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryId, DeliveryKey, EventId,
    EventKind, Key, Scope, ScopeId, SourceCursor, SourceId, TaskId, Timestamp,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{ModelPolicy, Step, StepEnd};
use worker_pair::rows::{self, Spent};
use worker_pair::shelf::Shelf;
use worker_pair::{Crew, Order, START, Site, drive, limits, on_disk};

const TEXT: &[u8] = b"Answer in one line.\n";

struct Losing {
    inner: Arc<dyn RecordStore>,
    from: usize,
    streak: usize,
    spend_commits: AtomicUsize,
    lost: AtomicUsize,
    commits: AtomicUsize,
    kinds: Mutex<BTreeMap<String, usize>>,
}

impl RecordStore for Losing {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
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
        self.commits.fetch_add(1, Ordering::SeqCst);
        let mut kinds = self.kinds.lock().unwrap_or_else(PoisonError::into_inner);
        for put in transaction.puts() {
            *kinds
                .entry(format!("{:?}", put.record().kind()))
                .or_default() += 1;
        }
        drop(kinds);
        let spend = transaction
            .puts()
            .iter()
            .find_map(|put| match put.record() {
                Record::Spend(spend) => Some(spend.scope),
                _ => None,
            });
        if let Some(scope) = spend {
            let nth = self.spend_commits.fetch_add(1, Ordering::SeqCst) + 1;
            if nth >= self.from && self.lost.load(Ordering::SeqCst) < self.streak {
                self.lost.fetch_add(1, Ordering::SeqCst);
                return Err(CommitError::Conflict(Key::Spend(scope)));
            }
        }
        self.inner.commit(transaction)
    }
}

type Heard = Arc<Mutex<Vec<String>>>;

struct Asker {
    asked: u8,
    heard: Heard,
}

impl ScriptedPeer for Asker {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let line = match reply {
            None => "a peer starts".to_owned(),
            Some(RunReply::Model(_)) => "Model".to_owned(),
            Some(RunReply::Refused(refusal)) => format!("Refused({refusal:?})"),
            Some(RunReply::WakeContext(context)) => {
                let handled = context.pending_events.clone();
                let step = Step::new(handled, vec![], vec![], StepEnd::Finish);
                return PeerMove::Ask(RunRequest::CommitStep(step));
            }
            Some(_) => return PeerMove::Exit,
        };
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.push(line);
        self.asked += 1;
        if self.asked > 2 {
            return PeerMove::Ask(RunRequest::WakeContext);
        }
        let text = format!("question {}", self.asked);
        PeerMove::Ask(RunRequest::ModelCall(text.into_bytes()))
    }
}

fn played(streak: usize, disk: bool) -> (Spent, u64, Vec<String>, usize, Vec<String>) {
    let (rows, _, _, _) = staged(streak, disk, true);
    rows
}

type Played = (Spent, u64, Vec<String>, usize, Vec<String>);
type Puts = BTreeMap<String, usize>;

fn staged(streak: usize, disk: bool, arrives: bool) -> (Played, usize, usize, Puts) {
    let memory = InMemoryPorts::new(7);
    let shelf = Shelf::of(disk, &memory, Path::new(env!("CARGO_TARGET_TMPDIR")));
    let at = Timestamp::from_millis(START);
    shelf.set(START);
    let scope = ScopeId::mint(at, 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(home);
    let budget = Budget::capped_at(Cost::from_billionths(1 << 50));
    let feed = SourceId::new("feed").expect("a valid source");
    let cursor = SourceCursor::new(feed.clone(), 10_000, scope, home, at);
    for record in [
        Record::Scope(Scope::new(scope, authority, budget, home, at)),
        Record::SourceCursor(cursor),
    ] {
        let put = Transaction::new().put(record, Expect::Absent);
        assert_eq!(shelf.store().commit(put), Ok(()));
    }
    let key = DeliveryKey::new("k-0").expect("a valid key");
    let kind = EventKind::new("feed.a").expect("a valid label");
    if arrives {
        let _ = memory
            .intake()
            .push(&feed, Arrival::new(key, kind, Vec::new(), rows::payload(0)));
    }
    let subject = rig::sound();
    subject.provider.warm(TEXT);
    subject.provider.rule(Arc::new(|request: &WireRequest| {
        let first = request.data.ends_with(b"question 1");
        Some(if first {
            Outcome::Overrun
        } else {
            Outcome::Fixed(16)
        })
    }));
    let runner = Arc::new(InMemoryRunner::default());
    let heard = Heard::default();
    let notes = Arc::clone(&heard);
    runner.on_submit(Box::new(move |_| {
        Box::new(Asker {
            asked: 0,
            heard: Arc::clone(&notes),
        })
    }));
    let losing = Arc::new(Losing {
        inner: shelf.store(),
        from: 2,
        streak,
        spend_commits: AtomicUsize::new(0),
        lost: AtomicUsize::new(0),
        commits: AtomicUsize::new(0),
        kinds: Mutex::default(),
    });
    let (model, store) = (Arc::clone(&subject.model), Arc::clone(&losing));
    let policy = ModelPolicy::new(rig::model("large"), rig::rules(), TEXT.to_vec(), 8);
    let site = Site {
        memory,
        shelf,
        runner,
        sources: vec![feed],
        limits: limits(300, 600_000),
        model: Some((policy, Cost::from_billionths(0))),
        wire: Arc::new(move |ports| {
            ports.model_access = Arc::clone(&model);
            ports.record_store = store.clone();
        }),
    };
    let trace = drive(&site, Crew::new(1, Order::Seeded(0)).on(disk), &mut |_| {});
    let store = site.shelf.store();
    let spent = rows::spent(&*store, scope);
    let billed = subject.provider.billed().iter().sum();
    let heard = heard.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let mut entries = Vec::new();
    for record in rows::records(&*store, RecordKind::TraceEntry) {
        let Record::TraceEntry(entry) = record else {
            continue;
        };
        if matches!(entry.kind.as_str(), "fault" | "output") {
            entries.push(format!(
                "{} {}",
                entry.kind.as_str(),
                entry.cost.billionths()
            ));
        }
    }
    entries.sort();
    let lost = losing.lost.load(Ordering::SeqCst);
    let commits = losing.commits.load(Ordering::SeqCst);
    let kinds = losing.kinds.lock().unwrap_or_else(PoisonError::into_inner);
    let kinds = kinds.clone();
    (
        (spent, billed, heard, lost, entries),
        commits,
        trace.passes,
        kinds,
    )
}

#[test]
fn a_settle_that_loses_eight_commits_in_a_row_leaves_its_hold() {
    for (store, disk) in [("memory", false), ("SQLite", true)] {
        if disk && !on_disk() {
            continue;
        }
        for streak in [7, 8] {
            let (spent, billed, heard, lost, entries) = played(streak, disk);
            println!(
                "{store}: {streak} conflicts in a row at the first turn's settle\t{spent:?}\tbilled {billed}\t\
                 commits lost {lost}\theard {heard:?}\tthe costs the entries hold {entries:?}"
            );
            assert_eq!(lost, streak, "the made store refused that many commits");
            assert_eq!(spent.holds, usize::from(streak == 8), "holds left");
        }
    }
}

#[test]
fn the_commits_of_a_worker_with_no_arrival() {
    for (store, disk) in [("memory", false), ("SQLite", true)] {
        if disk && !on_disk() {
            continue;
        }
        let started = std::time::Instant::now();
        let (_, commits, passes, kinds) = staged(0, disk, false);
        let took = started.elapsed().as_millis();
        println!(
            "{store}: no arrival: {passes} passes, {commits} commits through the worker's handle, puts by kind {kinds:?}, {took} ms"
        );
        let started = std::time::Instant::now();
        let (_, commits, passes, kinds) = staged(0, disk, true);
        let took = started.elapsed().as_millis();
        println!(
            "{store}: one arrival, two model calls: {passes} passes, {commits} commits, puts by kind {kinds:?}, {took} ms"
        );
    }
}
