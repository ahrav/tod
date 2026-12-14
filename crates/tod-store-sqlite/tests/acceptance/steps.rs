//! `step_commits_with_resume_state`: seeded steps, each one fenced transaction that holds what a run needs to
//! resume. Children write and are killed at each of the three sites of a commit; the parent, which never writes,
//! reopens the store and compares it whole with its own model.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind, RecordStore,
    Transaction, Versioned, index_entries,
};
use tod_core::records::{
    Alias, Authority, Budget, CancelRule, Claim, ClaimId, CompartmentId, ContentHash,
    CorrelationId, Cost, DeliveryId, DeliveryKey, DestinationId, EffectKind, Event, EventId,
    EventKind, EventStatus, FencingToken, Key, Link, LinkId, LinkKind, Locator, Note, NoteId,
    Operation, OperationId, Origin, PayloadRef, RunId, Scope, ScopeId, Serves, SourceCursor,
    SourceId, Statement, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState, Timestamp,
    TraceEntry, TraceId, TraceKind, Trigger, Wait, WaitState, WorkerId,
};
use tod_store_sqlite::{FILE_NAME, HostClock, OpenError, Phase, SqliteStore};

use crate::harness::{self, Child, Draws, fixed};

const CASE: &str = "step_commits_with_resume_state";
pub const TEST: &str = "acceptance::p1::step_commits_with_resume_state::kills_at_three_sites";
/// The time every fixture record carries and every id is minted at.
const AT: u64 = 1_700_000_000_000;
/// A child that plans step `p` starts its host clock at the greater of `WRITER_CLOCK + 10_000 * p` and its floor.
const WRITER_CLOCK: u64 = AT + 1_000_000;
/// A restarted child's floor stands this far above the reading the parent confirmed as the stored mark.
const RESTART_FLOOR: u64 = 2;
/// The reading parent's host clock, below every reading of a writer.
const READER_CLOCK: u64 = 1;
const SITES: [u8; 3] = [1, 2, 3];

/// One step: the task's put, the events it handles, its new waits, its operation intents and its two trace
/// entries.
struct Step {
    task: Task,
    handled: Vec<Event>,
    waits: Vec<Wait>,
    operations: Vec<Operation>,
    traces: [TraceEntry; 2],
}

struct Plan {
    first: Vec<Record>,
    task: Task,
    steps: Vec<Step>,
    stale_fence: usize,
    stale_version: usize,
    extras: Vec<Record>,
    deliveries: Vec<DeliveryId>,
    sources: Vec<SourceId>,
    correlations: Vec<CorrelationId>,
}

struct Ids {
    draws: Draws,
    count: u128,
}

impl Ids {
    fn draw(&mut self) -> u128 {
        self.count += 1;
        (u128::from(self.draws.next()) << 16) | self.count
    }

    fn at() -> Timestamp {
        Timestamp::from_millis(AT)
    }
}

macro_rules! mint {
    ($ids:expr, $type:ty) => {
        <$type>::mint(Ids::at(), $ids.draw()).expect("an id time inside the id range")
    };
}

fn label<T, E: std::fmt::Debug>(text: &str, make: impl FnOnce(&str) -> Result<T, E>) -> T {
    make(text).expect("a valid text")
}

impl Plan {
    /// The whole schedule, drawn from the seed before the first write. Every seed's schedule holds one step with
    /// two waits and one step with two operation intents, and the two stale commits sit at seeded positions of
    /// step 1 to the step two before the last, so a child other than the superseding commit's makes each.
    fn draw(seed: u64) -> Self {
        let mut draws = Draws(seed);
        let count = usize::try_from(draws.within(4, 8)).expect("a small count");
        let mut shape: Vec<[usize; 3]> = (0..count)
            .map(|_| {
                let handled = usize::try_from(draws.within(1, 3)).expect("a small count");
                let waits = usize::try_from(draws.within(0, 2)).expect("a small count");
                let operations = usize::try_from(draws.within(0, 2)).expect("a small count");
                [handled, waits, operations]
            })
            .collect();
        let (two_waits, two_operations) = (draws.below(count), draws.below(count));
        shape[two_waits][1] = 2;
        shape[two_operations][2] = 2;
        let stale_fence = 1 + draws.below(count - 2);
        let stale_version = 1 + draws.below(count - 2);
        let mut ids = Ids { draws, count: 0 };
        let scope_id = mint!(ids, ScopeId);
        let compartment = CompartmentId::of(scope_id);
        let at = Ids::at();
        let budget = Budget::capped_at(Cost::from_billionths(1_000));
        let scope = Scope::new(scope_id, Authority::empty(), budget, compartment, at);
        let mut task = Task::new(mint!(ids, TaskId), Serves::Goal, scope_id, compartment, at);
        task.state = TaskState::Running;
        task.lease_holder = Some(mint!(ids, WorkerId));
        task.lease_expires_at = Some(Timestamp::from_millis(AT + 60_000));
        let source = label("sensor", SourceId::new);
        let correlations = vec![mint!(ids, CorrelationId), mint!(ids, CorrelationId)];
        let handled: usize = shape.iter().map(|[handled, _, _]| handled).sum();
        let events: Vec<Event> = (0..handled + 2)
            .map(|n| {
                let key = label(&format!("delivery-{n}"), DeliveryKey::new);
                let delivery = DeliveryId::new(source.clone(), key);
                let kind = label("report", EventKind::new);
                let hash = ContentHash::of(format!("payload {n}").as_bytes());
                let created = Timestamp::from_millis(AT + 10 * n as u64);
                let mut event = Event::new(
                    mint!(ids, EventId),
                    delivery,
                    kind,
                    hash,
                    scope_id,
                    compartment,
                    created,
                );
                event.correlation_id = match ids.draws.next() % 3 {
                    0 => None,
                    pick => Some(correlations[usize::from(pick == 2)]),
                };
                event
            })
            .collect();
        let subject = Subject::new(
            mint!(ids, SubjectId),
            label("finding", SubjectKind::new),
            scope_id,
            compartment,
            at,
        );
        let mut first = vec![Record::Scope(scope), Record::Task(task.clone())];
        first.extend(events.iter().cloned().map(Record::Event));
        first.push(Record::Wait(wait(&mut ids, &task)));
        first.push(Record::Operation(operation(&task, "first", "first")));
        first.push(Record::TraceEntry(trace(&mut ids, &task, "first", None)));
        first.push(Record::Subject(subject.clone()));
        let link_kind = label("caused_by", LinkKind::new);
        let (from, to) = (subject.id, subject.id);
        let link = Link::new(
            mint!(ids, LinkId),
            from,
            to,
            link_kind,
            Origin::Agent,
            scope_id,
            compartment,
            at,
        );
        first.push(Record::Link(link));
        let statement = label("a finding holds", Statement::new);
        let claim = Claim::new(
            mint!(ids, ClaimId),
            subject.id,
            statement,
            mint!(ids, RunId),
            false,
            scope_id,
            compartment,
            at,
        );
        first.push(Record::Claim(claim));
        first.push(Record::SourceCursor(SourceCursor::new(
            source.clone(),
            60_000,
            scope_id,
            compartment,
            at,
        )));
        let mut note = Note::new(
            mint!(ids, NoteId),
            ContentHash::of(b"note"),
            scope_id,
            compartment,
            at,
        );
        note.subjects.push(subject.id);
        first.push(Record::Note(note));
        let mut queue = events.iter();
        let mut held = task.clone();
        let steps = shape
            .iter()
            .enumerate()
            .map(|(index, &[handled, waits, operations])| {
                let number = index + 1;
                held.lease_expires_at =
                    Some(Timestamp::from_millis(AT + 60_000 + 1_000 * number as u64));
                if number == stale_fence {
                    held.fencing_token = held.fencing_token.successor().expect("a later token");
                    held.lease_holder = Some(mint!(ids, WorkerId));
                }
                let handled = queue.by_ref().take(handled).map(|event| Event {
                    status: EventStatus::Handled,
                    task: Some(task.id),
                    ..event.clone()
                });
                Step {
                    task: held.clone(),
                    handled: handled.collect(),
                    waits: (0..waits).map(|_| wait(&mut ids, &task)).collect(),
                    operations: (0..operations)
                        .map(|n| {
                            operation(
                                &task,
                                &format!("effect-{number}-{n}"),
                                &format!("dest-{number}-{n}"),
                            )
                        })
                        .collect(),
                    traces: [
                        trace(&mut ids, &task, "checkpoint", None),
                        trace(&mut ids, &task, "snapshot", Some(number)),
                    ],
                }
            })
            .collect();
        let extras: Vec<Record> = (0..2)
            .map(|n| {
                let mut extra = subject.clone();
                extra.id = mint!(ids, SubjectId);
                extra.aliases.push(label(&format!("stale {n}"), Alias::new));
                Record::Subject(extra)
            })
            .collect();
        let deliveries = events
            .iter()
            .map(|event| event.delivery_id.clone())
            .collect();
        let mut sources = vec![source];
        sources.push(label("quiet", SourceId::new));
        let mut correlations = correlations;
        correlations.push(mint!(ids, CorrelationId));
        Self {
            first,
            task,
            steps,
            stale_fence,
            stale_version,
            extras,
            deliveries,
            sources,
            correlations,
        }
    }
}

fn wait(ids: &mut Ids, task: &Task) -> Wait {
    let at = Ids::at();
    let deadline = Timestamp::from_millis(AT + 3_600_000);
    let trigger = (Trigger::CompletionEvent, CancelRule::WithTask);
    let id = mint!(ids, CorrelationId);
    Wait::new(
        id,
        task.id,
        trigger.0,
        deadline,
        trigger.1,
        task.scope,
        task.compartment,
        at,
    )
}

/// An operation id is derived from the compartment, the task's id, what the task serves, the effect kind and the
/// destination, so each intent takes an effect kind and a destination of its own.
fn operation(task: &Task, effect: &str, destination: &str) -> Operation {
    let effect = label(effect, EffectKind::new);
    let destination = label(destination, DestinationId::new);
    let id = OperationId::derive(
        task.compartment,
        task.id,
        task.serves,
        &effect,
        &destination,
    );
    let hash = ContentHash::of(destination.as_str().as_bytes());
    Operation::new(
        id,
        task.id,
        hash,
        destination,
        task.scope,
        task.compartment,
        Ids::at(),
    )
}

/// A trace entry with the kind label `kind`; with `snapshot`, its `payload_ref` points at a sandbox snapshot.
fn trace(ids: &mut Ids, task: &Task, kind: &str, snapshot: Option<usize>) -> TraceEntry {
    let payload = match snapshot {
        None => PayloadRef::Stored(ContentHash::of(kind.as_bytes())),
        Some(step) => PayloadRef::Fetchable {
            locator: label(&format!("sandbox://snapshot/step-{step}"), Locator::new),
            hash: ContentHash::of(format!("snapshot {step}").as_bytes()),
        },
    };
    let (id, run) = (mint!(ids, TraceId), mint!(ids, RunId));
    let kind = label(kind, TraceKind::new);
    let cost = Cost::from_billionths(5);
    TraceEntry::new(
        id,
        task.id,
        run,
        kind,
        payload,
        cost,
        task.scope,
        task.compartment,
        Ids::at(),
    )
}

impl Plan {
    fn token_before(&self, step: usize) -> FencingToken {
        match step {
            1 => self.task.fencing_token,
            _ => self.steps[step - 2].task.fencing_token,
        }
    }

    /// Commit 0 puts one record of each of the eleven kinds, and every event the steps handle; step `k` is one
    /// fenced transaction.
    fn transaction(&self, step: usize) -> Transaction {
        if step == 0 {
            return self
                .first
                .iter()
                .cloned()
                .fold(Transaction::new(), |all, record| {
                    all.put(record, Expect::Absent)
                });
        }
        let held = &self.steps[step - 1];
        let version = u64::try_from(step).expect("a small step");
        let mut transaction = Transaction::new()
            .fence(self.task.id, self.token_before(step))
            .put(Record::Task(held.task.clone()), Expect::Version(version));
        for event in &held.handled {
            transaction = transaction.put(Record::Event(event.clone()), Expect::Version(1));
        }
        let fresh = held.waits.iter().cloned().map(Record::Wait);
        let fresh = fresh.chain(held.operations.iter().cloned().map(Record::Operation));
        let fresh = fresh.chain(held.traces.iter().cloned().map(Record::TraceEntry));
        fresh.fold(transaction, |all, record| all.put(record, Expect::Absent))
    }

    /// The stale commits after step `applied`: one under the token the stale-fence step replaced, and one whose
    /// put of the task under the version before the stale-version step stands after valid puts.
    fn stale(&self, applied: usize) -> Vec<(&'static str, Transaction, CommitError)> {
        let mut stale = Vec::new();
        let extra = |n: usize| self.extras[n].clone();
        if applied == self.stale_fence {
            let transaction = Transaction::new()
                .fence(self.task.id, self.token_before(applied))
                .put(extra(0), Expect::Absent);
            stale.push(("fence", transaction, CommitError::Fenced(self.task.id)));
        }
        if applied == self.stale_version {
            let version = u64::try_from(applied).expect("a small step");
            let transaction = Transaction::new()
                .fence(self.task.id, self.steps[applied - 1].task.fencing_token)
                .put(extra(0), Expect::Absent)
                .put(extra(1), Expect::Absent)
                .put(Record::Task(self.task.clone()), Expect::Version(version));
            let key = Key::Task(self.task.id);
            stale.push(("version", transaction, CommitError::Conflict(key)));
        }
        stale
    }

    /// The parent's model after commit 0 and `applied` steps: every record with its version.
    fn model(&self, applied: usize) -> BTreeMap<Key, Versioned> {
        let mut rows = BTreeMap::new();
        for step in 0..=applied {
            for put in self.transaction(step).puts() {
                let version = put.expect().next().expect("a version below the largest");
                rows.insert(put.key(), Versioned::new(put.record().clone(), version));
            }
        }
        rows
    }
}

/// The whole store as a reader sees it: every kind in key order with versions and bodies, and every indexed
/// read the plan names.
#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    kinds: Vec<Vec<Versioned>>,
    deliveries: Vec<Option<Versioned>>,
    summaries: Vec<PendingSummary>,
    correlations: Vec<Vec<Versioned>>,
    waits: Vec<Versioned>,
}

impl Snapshot {
    fn read(store: &dyn RecordStore, plan: &Plan) -> Self {
        let limit = PageLimit::MAX;
        let task = plan.task.id;
        Self {
            kinds: RecordKind::ALL
                .iter()
                .map(|kind| store.scan(*kind).expect("a scan"))
                .collect(),
            deliveries: plan
                .deliveries
                .iter()
                .map(|delivery| store.event_by_delivery(delivery).expect("a delivery read"))
                .collect(),
            summaries: plan
                .sources
                .iter()
                .map(|source| store.pending_event_summary(source).expect("a summary"))
                .collect(),
            correlations: plan
                .correlations
                .iter()
                .map(|id| {
                    let page = store.pending_events_by_correlation(*id, None, limit);
                    page.expect("a correlation read")
                })
                .collect(),
            waits: store
                .open_waits_of_task(task, None, limit)
                .expect("a read of open waits"),
        }
    }

    /// The same reads, answered from the model's rows through `index_entries`.
    fn of_model(rows: &BTreeMap<Key, Versioned>, plan: &Plan) -> Self {
        let holding = |entry: IndexEntry| -> Vec<Versioned> {
            let rows = rows.values();
            rows.filter(|row| index_entries(row.record()).contains(&entry))
                .cloned()
                .collect()
        };
        let summary = |source: &SourceId| {
            let times = holding(IndexEntry::PendingSource(source.clone()));
            let times = times.iter().map(|row| match row.record() {
                Record::Event(event) => event.created_at,
                other => panic!("a pending source names an event, not {other:?}"),
            });
            let times: Vec<Timestamp> = times.collect();
            let oldest = times.iter().min().copied();
            PendingSummary::new(times.len(), oldest).expect("a count and a time agree")
        };
        Self {
            kinds: RecordKind::ALL
                .iter()
                .map(|kind| {
                    let rows = rows.values().filter(|row| row.record().kind() == *kind);
                    rows.cloned().collect()
                })
                .collect(),
            deliveries: plan
                .deliveries
                .iter()
                .map(|delivery| {
                    holding(IndexEntry::Delivery(delivery.clone()))
                        .into_iter()
                        .next()
                })
                .collect(),
            summaries: plan.sources.iter().map(summary).collect(),
            correlations: plan
                .correlations
                .iter()
                .map(|id| holding(IndexEntry::PendingCorrelation(*id)))
                .collect(),
            waits: holding(IndexEntry::OpenWaitTask(plan.task.id)),
        }
    }
}

fn pass_dir(case: &Path, site: u8) -> PathBuf {
    case.join(format!("site-{site}"))
}

/// The step child's connection to the pass's store at `dir`, beneath the case directory that `child_dir` resolved.
/// The child reads `dir` with `symlink_metadata`: it creates the store where `dir` is absent, accepts a real
/// directory and refuses any other kind. It reads `store.db`, and the log and the index where they exist, the same
/// way and accepts a regular file with one link alone. It opens `store.db` read-write without the create flag and
/// with the no-follow flag. The child reports `REFUSED` when the directory check fails, `REFUSED_BY_CHECK` when
/// `plain_store_files` refuses a store file and `REFUSED_BY_ENGINE` when the open meets a link, then panics.
/// `SqliteStore::create` makes the directory and
/// the file by calls that fail where the name exists. The checks and the open are separate calls by name, so they
/// hold for a tree that no other writer changes while the child runs.
pub(crate) fn open_pass(dir: &Path, clock: &HostClock) -> Connection {
    let refuse = |frame: &str, path: &Path, found: &dyn std::fmt::Debug| -> ! {
        harness::report(frame);
        panic!("{path:?} stands as {found:?}, not as the store the child makes or opens");
    };
    match fs::symlink_metadata(dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            drop(SqliteStore::create(dir, Arc::clone(clock)).expect("create the pass's store"));
        }
        Ok(found) if found.is_dir() => {}
        found => refuse(harness::REFUSED, dir, &found),
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let file = dir.join(FILE_NAME);
    harness::plain_store_files(dir);
    match Connection::open_with_flags(&file, flags) {
        Ok(connection) => connection,
        Err(rusqlite::Error::SqliteFailure(error, _))
            if error.extended_code == rusqlite::ffi::SQLITE_CANTOPEN_SYMLINK =>
        {
            refuse(harness::REFUSED_BY_ENGINE, &file, &error)
        }
        Err(error) => panic!("open the store file: {error}"),
    }
}

/// A child: it commits the steps the store lacks up to `planned` without arming, arms the hook of `site` for
/// the planned commit alone and is killed there. The hook counts every firing of the commit hook, armed or not,
/// and the child sends the count with each acknowledgement.
/// A fourth word in `role` specifies the lower bound for the child's host clock.
fn child(role: &str, seed: u64) -> ! {
    let words: Vec<&str> = role.split(' ').collect();
    let (site, planned, floor) = match words[..] {
        ["step", site, planned] => (site, planned, "0"),
        ["step", site, planned, floor] => (site, planned, floor),
        _ => panic!("invalid step child role: {role}"),
    };
    let site: u8 = site.parse().expect("a site number");
    let planned: usize = planned.parse().expect("a step number");
    let floor: u64 = floor.parse().expect("a clock floor");
    let plan = Plan::draw(seed);
    let dir = pass_dir(&harness::child_dir(), site);
    let start = WRITER_CLOCK + 10_000 * u64::try_from(planned).expect("a small step");
    let next = Arc::new(AtomicU64::new(start.max(floor)));
    let ticks = Arc::clone(&next);
    let clock: HostClock =
        Arc::new(move || Timestamp::from_millis(ticks.fetch_add(1, Ordering::SeqCst)));
    let mut connection = open_pass(&dir, &clock);
    let (armed, fired) = (Arc::new(AtomicU8::new(0)), Arc::new(AtomicU64::new(0)));
    let (hook_armed, hook_fired) = (Arc::clone(&armed), Arc::clone(&fired));
    let commit_hook = move || {
        hook_fired.fetch_add(1, Ordering::SeqCst);
        if hook_armed.load(Ordering::SeqCst) == 1 {
            harness::report("site 1");
            harness::block();
        }
        false
    };
    connection
        .commit_hook(Some(commit_hook))
        .expect("install the commit hook");
    let (log_armed, log_fired) = (Arc::clone(&armed), Arc::clone(&fired));
    let log_hook = move |_: &mut rusqlite::hooks::Wal, _: i32| {
        if log_armed.load(Ordering::SeqCst) == 2 {
            harness::report(&format!("site 2 {}", log_fired.load(Ordering::SeqCst)));
            harness::block();
        }
        Ok(())
    };
    connection
        .wal_hook(Some(log_hook))
        .expect("install the log hook");
    let store = SqliteStore::from_connection(connection, clock).expect("a writer's handle");
    let task = store.get(&Key::Task(plan.task.id)).expect("read the task");
    let applied = task.map(|row| usize::try_from(row.version() - 1).expect("a small version"));
    for (name, transaction, expected) in applied
        .map(|applied| plan.stale(applied))
        .unwrap_or_default()
    {
        fired.store(0, Ordering::SeqCst);
        let refused = store.commit(transaction) == Err(expected);
        harness::report(&format!(
            "refused {name} {refused} {}",
            fired.load(Ordering::SeqCst)
        ));
    }
    for step in applied.map_or(0, |applied| applied + 1)..=planned {
        let before = next.load(Ordering::SeqCst);
        let reading = store.now().expect("a reading").as_millis();
        let after = next.load(Ordering::SeqCst);
        assert!(after > before, "step {step}: now calls the host clock");
        assert_eq!(
            reading,
            after - 1,
            "step {step}: now is the host clock's last value"
        );
        harness::report(&format!("reading {step} {reading}"));
        if step == planned {
            armed.store(site, Ordering::SeqCst);
        }
        fired.store(0, Ordering::SeqCst);
        let landed = store.commit(plan.transaction(step)).is_ok();
        armed.store(0, Ordering::SeqCst);
        harness::report(&format!(
            "ack {step} {landed} {}",
            fired.load(Ordering::SeqCst)
        ));
    }
    if site == 3 {
        harness::report("site 3");
    } else {
        harness::report("done");
    }
    harness::block()
}

/// What the parent learned from one child's lines: the readings before each commit, the acknowledged steps
/// and the refused commits.
#[derive(Default)]
struct Heard {
    readings: BTreeMap<usize, u64>,
    acked: Option<usize>,
    refused: Vec<String>,
}

impl Heard {
    /// Reads lines until the site, checking each acknowledgement and refusal on the way, and returns 1 for the
    /// site reached. `within` bounds the whole wait for the site.
    fn until_site(&mut self, child: &Child, site: u8, planned: usize, within: Duration) -> usize {
        let name = format!("site {site} of step {planned}");
        let end = Instant::now() + within;
        loop {
            let line = child.line_by(&name, end, within);
            let words: Vec<&str> = line.split(' ').collect();
            match words[..] {
                ["reading", step, millis] => {
                    let step = step.parse().expect("a step number");
                    self.readings
                        .insert(step, millis.parse().expect("a reading"));
                }
                ["ack", step, landed, fired] => {
                    assert_eq!(landed, "true", "step {step} lands, before {name}");
                    assert_eq!(
                        fired, "1",
                        "an applied commit fires the commit hook once ({name})"
                    );
                    self.acked = Some(step.parse().expect("a step number"));
                }
                ["refused", stale, refused, fired] => {
                    assert_eq!(
                        refused, "true",
                        "the stale {stale} commit is refused whole ({name})"
                    );
                    assert_eq!(fired, "0", "a refused commit fires no commit hook ({name})");
                    self.refused.push(stale.to_owned());
                }
                ["site", "2", fired] if site == 2 => {
                    assert_eq!(fired, "1", "the commit hook fires once before {name}");
                    return 1;
                }
                ["site", reached] if site != 2 && reached == site.to_string() => return 1,
                _ => panic!("the child reached {name}, not {line:?}"),
            }
        }
    }
}

/// After a kill the parent opens without create, compares the whole store with its model after `applied`
/// steps, reads `now` from the stored mark alone, and finds the same state at a second open.
/// It returns the opens it made and the whole-store comparisons that passed.
fn check(dir: &Path, plan: &Plan, applied: usize, heard: &Heard, name: &str) -> [usize; 2] {
    let store = SqliteStore::open(dir, fixed(READER_CLOCK)).expect("open the store without create");
    let state = Snapshot::read(&store, plan);
    let model = Snapshot::of_model(&plan.model(applied), plan);
    assert_eq!(
        state, model,
        "after {name} the store equals the model after {applied} steps"
    );
    // The mark is the reading the writer took before the last applied step, which a reader whose host clock
    // stands below every writer reading returns exactly.
    let now = store.now().expect("now answers").as_millis();
    let last = heard.readings[&applied];
    assert_eq!(
        now, last,
        "after {name} now is the writer's reading before step {applied}"
    );
    drop(store);
    let again = SqliteStore::open(dir, fixed(READER_CLOCK)).expect("open the store again");
    assert_eq!(
        Snapshot::read(&again, plan),
        state,
        "a second open after {name} reads the same state"
    );
    let now = again.now().expect("now answers").as_millis();
    assert_eq!(now, last, "a second open after {name} reads the same mark");
    [2, 2]
}

pub fn case() {
    let seed = harness::seed();
    if let Some(role) = harness::role() {
        child(&role, seed);
    }
    let plan = Plan::draw(seed);
    let mut scratch = harness::case_dir(CASE, seed);
    for site in SITES {
        scratch.store(&format!("site-{site}"));
    }
    let case = scratch.path().to_path_buf();
    let steps = plan.steps.len();
    let (mut reached, mut killed, mut reopened, mut checked) = (0, 0, 0, 0);
    for site in SITES {
        let dir = pass_dir(&case, site);
        let mut heard = Heard::default();
        for planned in 1..=steps {
            let role = match heard.acked {
                None => format!("step {site} {planned}"),
                Some(applied) => {
                    let floor = heard.readings[&applied]
                        .checked_add(RESTART_FLOOR)
                        .expect("a later writer time");
                    format!("step {site} {planned} {floor}")
                }
            };
            let child = Child::spawn(TEST, &role, seed, &case);
            reached += heard.until_site(&child, site, planned, harness::SITE_DEADLINE);
            let name = format!("site {site} of step {planned}");
            killed += child.kill(&name);
            let acked = heard.acked.expect("commit 0 is acknowledged");
            let expected = if site == 1 { planned - 1 } else { planned };
            let in_flight = usize::from(site == 2);
            assert_eq!(
                acked + in_flight,
                expected,
                "the acknowledged steps at {name}"
            );
            let [opens, compared] = check(&dir, &plan, acked + in_flight, &heard, &name);
            // The check found the commit in flight applied, so the next kill's model holds it.
            heard.acked = Some(acked + in_flight);
            reopened += opens / 2;
            checked += compared / 2;
        }
        heard.refused.sort();
        assert_eq!(
            heard.refused,
            ["fence", "version"],
            "both stale commits ran in the pass of site {site}"
        );
    }
    assert!(
        (4..=8).contains(&steps),
        "a schedule holds 4 to 8 steps: {steps}"
    );
    let planned = SITES.len() * steps;
    assert_eq!(
        [reached, killed, reopened, checked],
        [planned; 4],
        "every planned activation ran"
    );
    stored_rows(&pass_dir(&case, 3), &plan, steps);
    raised_form_level(&pass_dir(&case, 3), &plan);
    newer_tag(&pass_dir(&case, 2), &plan);
    scratch.remove();
}

pub const REPEATS: &str = "acceptance::children::end_a_site_wait_that_hears_no_site";

/// Repeated `reading 1 0` lines leave the `until_site` end instant unchanged.
pub fn repeats() {
    if harness::role().is_some() {
        loop {
            harness::report("reading 1 0");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let seed = harness::seed();
    let scratch = harness::case_dir("repeats", seed);
    let child = Child::spawn(REPEATS, "repeat a reading", seed, scratch.path());
    assert_eq!(child.line("the first line"), "reading 1 0");
    let within = Duration::from_secs(1);
    let wait = std::thread::spawn(move || Heard::default().until_site(&child, 1, 1, within));
    let bound = 20 * within;
    let end = Instant::now() + bound;
    while !wait.is_finished() {
        assert!(
            Instant::now() < end,
            "the site wait ends within {bound:?} while the child repeats a reading"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let payload = wait.join().expect_err("the site wait fails");
    let message = payload
        .downcast_ref::<String>()
        .expect("a formatted panic message");
    assert!(
        message.contains("no line by site 1 of step 1 within 1s")
            && message.contains("the last line heard was Some(\"reading 1 0\")"),
        "the timeout names the site, its budget and the last line heard: {message}"
    );
    scratch.remove();
}

/// A handle open across a raise of the form level, made through the case's own connection, is quarantined at
/// its next commit, and `open` then refuses the store with both numbers.
fn raised_form_level(dir: &Path, plan: &Plan) {
    let store = SqliteStore::open(dir, fixed(READER_CLOCK)).expect("open the store");
    let connection = Connection::open(dir.join(FILE_NAME)).expect("the case's own connection");
    let raised = connection.execute(
        "UPDATE meta SET form_level = form_level + 1 WHERE id = 1",
        [],
    );
    assert_eq!(raised, Ok(1), "the case raises the form level");
    drop(connection);
    let transaction = Transaction::new().put(plan.extras[1].clone(), Expect::Absent);
    assert_eq!(
        store.commit(transaction),
        Err(CommitError::Unavailable),
        "a commit across the raise"
    );
    let fault = store
        .fault()
        .expect("the raise quarantines the open handle");
    assert_eq!(
        fault.phase(),
        Phase::Meta,
        "the quarantine names the meta row: {fault}"
    );
    assert_eq!(
        store.get(&plan.extras[1].key()),
        Ok(None),
        "the refused commit applies nothing"
    );
    drop(store);
    let names: Vec<_> = files(dir).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, [FILE_NAME], "the closed store holds its file alone");
    let before = files(dir);
    let refused = SqliteStore::open(dir, fixed(READER_CLOCK)).map(drop);
    assert_eq!(
        refused,
        Err(OpenError::NewerFormLevel { found: 3, known: 2 }),
        "open refuses the raise"
    );
    assert_eq!(files(dir), before, "the refusal leaves the store as it was");
    let refusal = refused.expect_err("the refusal");
    let name = dir
        .parent()
        .and_then(Path::file_name)
        .expect("a case directory name")
        .to_string_lossy()
        .into_owned();
    for text in [refusal.to_string(), format!("{refusal:?}")] {
        let path = dir.to_string_lossy();
        assert!(
            !text.contains(path.as_ref()) && !text.contains(&name),
            "the refusal holds no path: {text}"
        );
    }
}

pub fn files(dir: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .expect("list the store")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let kind = entry.file_type().expect("an entry's own type");
            assert!(kind.is_file(), "{:?} is a regular file", entry.file_name());
            (
                entry.file_name(),
                std::fs::read(entry.path()).expect("read an entry"),
            )
        })
        .collect();
    found.sort();
    found
}

type StoredRow = (
    i64,
    Vec<u8>,
    i64,
    Vec<u8>,
    [Option<Vec<u8>>; 4],
    Option<i64>,
);

/// The model's row as decision 3 of the store file states it, built from the record's fields and the core's
/// encodings: the delivery bytes of every event, the source's text, `created_at`, the correlation id of a
/// pending event, and the task of an open wait; every other index column null.
fn model_row(row: &Versioned) -> StoredRow {
    const CODES: [(RecordKind, i64); 11] = [
        (RecordKind::Scope, 1),
        (RecordKind::Event, 2),
        (RecordKind::Task, 3),
        (RecordKind::Wait, 4),
        (RecordKind::Operation, 5),
        (RecordKind::TraceEntry, 6),
        (RecordKind::Subject, 7),
        (RecordKind::Link, 8),
        (RecordKind::Claim, 9),
        (RecordKind::SourceCursor, 10),
        (RecordKind::Note, 11),
    ];
    let record = row.record();
    let code = CODES
        .iter()
        .find(|(kind, _)| *kind == record.kind())
        .expect("a kind")
        .1;
    let (mut columns, mut since) = ([None, None, None, None], None);
    match record {
        Record::Event(event) => {
            columns[0] = Some(event.delivery_id.to_bytes());
            if event.status == EventStatus::Pending {
                columns[1] = Some(event.delivery_id.source().as_str().as_bytes().to_vec());
                since = Some(i64::try_from(event.created_at.as_millis()).expect("a fixture time"));
                columns[2] = event.correlation_id.map(|id| id.to_bytes().to_vec());
            }
        }
        Record::Wait(wait) if wait.state == WaitState::Open => {
            columns[3] = Some(wait.task.to_bytes().to_vec());
        }
        _ => {}
    }
    let body = tod_core::records::encode(record).expect("a model record encodes");
    let version = i64::try_from(row.version()).expect("a small version");
    (code, record.key().to_bytes(), version, body, columns, since)
}

/// The rows the store holds, read with SQL, equal the model's rows as `model_row` builds them, and each index
/// column the plan fills is set on some row.
fn stored_rows(dir: &Path, plan: &Plan, applied: usize) {
    let connection = Connection::open(dir.join(FILE_NAME)).expect("the case's own connection");
    let sql = "SELECT kind, key, version, body, delivery, pending_source, pending_correlation, \
               open_wait_task, pending_since FROM record ORDER BY kind, key";
    let mut statement = connection.prepare(sql).expect("read the rows");
    let rows = statement.query_map([], |row| {
        let columns = [row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?];
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            columns,
            row.get(8)?,
        ))
    });
    let stored: Vec<StoredRow> = rows
        .expect("the rows")
        .collect::<rusqlite::Result<_>>()
        .expect("the rows");
    let mut expected: Vec<StoredRow> = plan.model(applied).values().map(model_row).collect();
    expected.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    assert_eq!(
        stored, expected,
        "the stored rows follow the store's layout"
    );
    let kinds: std::collections::BTreeSet<i64> = stored.iter().map(|row| row.0).collect();
    assert_eq!(kinds.len(), 11, "the store holds a row of every kind");
    // After the last step no pending event holds a correlation id; a unit test of `src/` covers that column.
    for column in [0, 1, 3] {
        assert!(
            stored.iter().any(|row| row.4[column].is_some()),
            "index column {column} is set on some row"
        );
    }
    assert!(
        stored.iter().any(|row| row.5.is_some()),
        "pending_since is set on some row"
    );
    assert!(
        stored.iter().any(|row| row.0 == 2 && row.4[1].is_none()),
        "a handled event holds no pending columns"
    );
}

/// A row whose tag is above the binary's, stored through the case's own connection, makes `get` refuse with
/// both numbers and `scan` of its kind fail whole.
fn newer_tag(dir: &Path, plan: &Plan) {
    let subject = plan
        .first
        .iter()
        .find(|record| record.kind() == RecordKind::Subject);
    let key = subject.expect("commit 0 holds a subject").key();
    let connection = Connection::open(dir.join(FILE_NAME)).expect("the case's own connection");
    let select = "SELECT body FROM record WHERE kind = 7 AND key = ?1";
    let mut body: Vec<u8> = connection
        .query_row(select, [key.to_bytes()], |row| row.get(0))
        .expect("the body");
    assert_eq!(body[0], 1, "a body at level 1 opens with the tag 1");
    body[0] = 2;
    let update = "UPDATE record SET body = ?1 WHERE kind = 7 AND key = ?2";
    assert_eq!(
        connection.execute(update, rusqlite::params![body, key.to_bytes()]),
        Ok(1)
    );
    drop(connection);
    let store = SqliteStore::open(dir, fixed(READER_CLOCK)).expect("open the store");
    let refusal = store.get(&key).expect_err("a newer tag is refused");
    assert_eq!(refusal.kind(), PortErrorKind::Refused, "{refusal:?}");
    let detail = refusal.detail();
    assert_eq!(
        detail, "a stored Subject body is at form level 2, above this binary's 1",
        "both numbers"
    );
    assert_eq!(
        store
            .scan(RecordKind::Subject)
            .map_err(|error| error.kind()),
        Err(PortErrorKind::Refused),
        "a scan of the kind fails whole"
    );
    assert_eq!(store.fault(), None, "a newer tag quarantines nothing");
    let task = store
        .get(&Key::Task(plan.task.id))
        .expect("another kind still reads");
    assert!(task.is_some(), "the task reads back");
}
