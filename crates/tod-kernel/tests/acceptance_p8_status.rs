use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::record_store::{
    CommitError, DueIndex, InMemoryRecordStore, IndexEntry, PageLimit, PendingSummary, Record,
    RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Alert, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
    EventKind, EventStatus, IntakeFailure, Key, Position, Scope, ScopeId, SourceCursor, SourceId,
    TaskId, Timestamp, WorkerId,
};
use tod_core::verbs::{HealthState, IntakeHealth};
use tod_kernel::{FleetStatus, Kernel, KernelError, SourceState, SourceStatus, StandingAlert};

mod support;

use support::*;

struct World {
    rig: Rig,
    store: Arc<NoScan>,
}

impl World {
    /// `NoScan::scan` panics, so a kernel scan fails the test.
    fn new(ahead: u64) -> Self {
        let (rig, store) = Rig::over(NoScan::over);
        let world = Self { rig, store };
        world.observer().advance(ahead);
        let source = world.rig.source.clone();
        world.edit(&source, |cursor| cursor.checked_at = Some(world.now()));
        world
    }

    fn observer(&self) -> &InMemoryRecordStore {
        self.rig.observer()
    }

    fn now(&self) -> Timestamp {
        self.observer().now().unwrap()
    }

    fn ago(&self, millis: u64) -> Timestamp {
        Timestamp::from_millis(self.now().as_millis() - millis)
    }

    fn status(&self) -> FleetStatus {
        self.rig.kernel.status().unwrap()
    }

    fn commits(&self) -> u64 {
        self.store.records().commits()
    }

    fn source(&self, name: &str, scope: ScopeId) -> SourceId {
        let source = SourceId::new(name).unwrap();
        let compartment = CompartmentId::of(scope);
        let now = self.now();
        let mut cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, scope, compartment, now);
        cursor.checked_at = Some(now);
        self.rig.put(Record::SourceCursor(cursor));
        source
    }

    fn cursor(&self, source: &SourceId) -> SourceCursor {
        cursor_of(&self.rig, source)
    }

    fn edit(&self, source: &SourceId, edit: impl FnOnce(&mut SourceCursor)) {
        let mut cursor = self.cursor(source);
        edit(&mut cursor);
        self.rig.put(Record::SourceCursor(cursor));
    }

    fn pending(&self, source: &SourceId, key: &str, at: Timestamp) -> EventId {
        let id = EventId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let delivery = DeliveryId::new(source.clone(), DeliveryKey::new(key).unwrap());
        let kind = EventKind::new("build").unwrap();
        let compartment = CompartmentId::of(self.rig.scope);
        let hash = ContentHash::of(key.as_bytes());
        let event = Event::new(id, delivery, kind, hash, self.rig.scope, compartment, at);
        self.rig.put(Record::Event(event));
        id
    }

    fn handle(&self, id: EventId) {
        let Record::Event(mut event) = self.rig.row(&Key::Event(id)).into_record() else {
            panic!("no event at {id:?}")
        };
        event.status = EventStatus::Handled;
        self.rig.put(Record::Event(event));
    }
}

fn cursor_of(rig: &Rig, source: &SourceId) -> SourceCursor {
    match rig.row(&Key::SourceCursor(source.clone())).into_record() {
        Record::SourceCursor(cursor) => cursor,
        other => panic!("{other:?} under a cursor key"),
    }
}

fn find<'a>(status: &'a FleetStatus, source: &SourceId) -> &'a SourceStatus {
    let mut found = status.sources.iter().filter(|one| one.source == *source);
    let one = found.next().expect("the read lists the source");
    assert!(found.next().is_none(), "the read lists the source once");
    one
}

const KINDS: [PortErrorKind; 3] = [
    PortErrorKind::Unavailable,
    PortErrorKind::Refused,
    PortErrorKind::OutcomeUnknown,
];

/// `counted` returns `Unavailable` on counted call `fails + 1` and yields `inner` on the other calls. `over`
/// counts every call through `read`; `on_source_page` counts the `records_with` reads of `IndexEntry::Source`
/// alone.
struct FailsAt {
    inner: InMemoryRecordStore,
    fails: usize,
    calls: AtomicUsize,
    pages: bool,
}

impl FailsAt {
    fn over(inner: InMemoryRecordStore, fails: usize) -> Arc<Self> {
        Self::counting(inner, fails, false)
    }

    fn on_source_page(inner: InMemoryRecordStore, page: usize) -> Arc<Self> {
        Self::counting(inner, page, true)
    }

    fn counting(inner: InMemoryRecordStore, fails: usize, pages: bool) -> Arc<Self> {
        let calls = AtomicUsize::new(0);
        Arc::new(Self {
            inner,
            fails,
            calls,
            pages,
        })
    }

    fn fired(&self) -> bool {
        self.calls.load(Ordering::SeqCst) > self.fails
    }

    fn read(&self) -> Result<&InMemoryRecordStore, PortError> {
        self.counted(!self.pages)
    }

    fn counted(&self, counts: bool) -> Result<&InMemoryRecordStore, PortError> {
        if counts && self.calls.fetch_add(1, Ordering::SeqCst) == self.fails {
            return Err(PortError::new(PortErrorKind::Unavailable, "an armed fault"));
        }
        Ok(&self.inner)
    }
}

impl RecordStore for FailsAt {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.read()?.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.read()?.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        panic!("the status read scans the {kind:?} records")
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.read()?.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.read()?.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read()?
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read()?.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let counts = !self.pages || *entry == IndexEntry::Source;
        self.counted(counts)?.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.read()?.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        panic!("the status read commits {transaction:?}")
    }
}

mod budget_alerts {
    use super::*;
    use tod_core::records::{Budget, Cost};
    use tod_core::verbs::Lease;
    use tod_kernel::DenialKind;

    fn alert(world: &World, scope: ScopeId) -> Alert {
        let row = world.rig.row(&Key::Scope(scope));
        let version = row.version();
        let Record::Scope(scope) = row.into_record() else {
            panic!("a scope under its key")
        };
        Alert::Budget {
            scope: scope.id,
            onset: scope.created_at,
            version,
        }
    }

    fn denied(world: &World, lease: &Lease) {
        let amount = Cost::from_billionths(2);
        let answer = world
            .rig
            .kernel
            .reserve_spend(lease, world.rig.correlation(), amount);
        assert_eq!(answer, Err(KernelError::Denied(DenialKind::Budget)));
    }

    #[test]
    fn a_budget_alert_is_listed_where_its_note_stands_and_until_its_scope_row_moves() {
        let world = World::new(2 * STALE_AFTER_MS);
        let lease = world.rig.leased_task("denied");
        let scope = world.rig.scope;
        let late = Some(world.ago(STALE_AFTER_MS + 1));
        let [shared, stale] = ["shared", "stale"].map(|name| world.source(name, scope));
        for source in [&world.rig.source, &stale] {
            world.edit(source, |cursor| cursor.checked_at = late);
        }
        let of = |source: &SourceId| {
            let onset = Timestamp::from_millis(world.now().as_millis() - 1);
            let source = source.clone();
            StandingAlert::new(Alert::StaleIntake { source, onset }, false)
        };
        let source = world.rig.source.clone();
        let threshold = world.cursor(&source).pending_after_ms;
        world.pending(&source, "old", world.ago(threshold + 1));
        let onset = world.ago(1);
        let old = StandingAlert::new(Alert::OldWork { source, onset }, false);
        let others = [of(&world.rig.source), old, of(&stale)];
        assert!(world.rig.source < shared && shared < stale, "the order");
        assert_eq!(world.status().alerts, others, "ahead of a denial");

        denied(&world, &lease);
        denied(&world, &lease);
        let budget = StandingAlert::new(alert(&world, scope), true);
        let [first, old, last] = others.clone();
        let listed = [first, old, budget, last];
        let commits = world.commits();
        for word in ["behind the denials", "a second read"] {
            assert_eq!(world.status().alerts, listed, "{word}");
        }
        assert_eq!(world.commits(), commits, "the read commits nothing");

        let same = world.rig.row(&Key::Scope(scope)).into_record();
        world.rig.put(same);
        assert_eq!(world.status().alerts, others, "the scope row's new version");
        denied(&world, &lease);
        let again = StandingAlert::new(alert(&world, scope), true);
        assert_eq!(world.status().alerts[2], again, "a denial at that version");
    }

    #[test]
    fn a_budget_alert_is_listed_for_the_scope_of_a_source_and_for_no_scope_beside_or_above_it() {
        let world = World::new(STALE_AFTER_MS);
        let (lease, child) = world.rig.leased_apart();
        denied(&world, &lease);
        assert_eq!(world.status().alerts, [], "no source names the child");
        let below = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
        let row = world
            .rig
            .scope_record(below, Some(child), &[world.rig.scope]);
        world.rig.put(Record::Scope(row));
        let lower = world.source("below", below);
        let status = world.status();
        assert_eq!(status.alerts, [], "a source of a scope below the child");
        assert_eq!(find(&status, &lower).state, SourceState::Quiet);
        let under = world.source("under", child);
        let budget = StandingAlert::new(alert(&world, child), true);
        assert_eq!(world.status().alerts, [budget]);

        let mut row = world
            .rig
            .scope_record(child, Some(child), &[world.rig.scope]);
        row.budget = Budget::capped_at(Cost::from_billionths(1));
        world.rig.put(Record::Scope(row));
        let looped = alert(&world, child).note(child, CompartmentId::of(child), world.now());
        world.rig.put(Record::Note(looped.expect("a note")));
        let status = world.status();
        assert_eq!(status.alerts, [], "a chain that the walk cannot resolve");
        assert_eq!(find(&status, &under).state, SourceState::Quiet);
    }
}

mod acceptance {
    mod p8 {
        use super::super::*;

        #[test]
        fn failed_reads_never_read_as_idle() {
            let mut stream = Stream::new(tod_seed(), "failed_reads_never_read_as_idle");
            let pending = stream.between(1, 4);
            let position = stream.between(1, 1 << 40);
            let checked = stream.between(0, STALE_AFTER_MS / 2);
            let failed = stream.between(0, STALE_AFTER_MS / 2);
            let kind = KINDS[stream.index(KINDS.len())];
            let world = World::new(STALE_AFTER_MS);
            let scope = world.rig.scope;
            for (count, idle, state) in [
                (0, HealthState::Quiet, SourceState::Quiet),
                (pending, HealthState::Busy, SourceState::Busy),
            ] {
                let [good, bad] =
                    ["good", "bad"].map(|name| world.source(&format!("{name}-{count}"), scope));
                for source in [&good, &bad] {
                    world.edit(source, |cursor| {
                        cursor.position = Position::new(position).unwrap();
                        cursor.checked_at = Some(world.ago(checked));
                    });
                    for n in 0..count {
                        world.pending(source, &format!("{count}-{n}"), world.ago(n));
                    }
                }
                let reason = PortError::new(kind, "the read failed");
                let failure = IntakeFailure::new(world.ago(failed), reason);
                world.edit(&bad, |cursor| cursor.last_failure = Some(failure.clone()));
                let status = world.status();
                let (good, bad) = (find(&status, &good), find(&status, &bad));
                assert_ne!(
                    good.state, bad.state,
                    "a failing source never reads as an idle one"
                );
                assert_eq!(bad.state, SourceState::Unreadable);
                assert_eq!(
                    good.state, state,
                    "the good source reads as its fixture makes it"
                );
                assert_eq!(good.health.state, idle);
                let seeded = Position::new(position).unwrap();
                let held = IntakeHealth {
                    state: idle,
                    position: seeded,
                    checked_at: Some(world.ago(checked)),
                    last_failure: None,
                    pending: usize::try_from(count).unwrap(),
                    oldest_pending_at: count.checked_sub(1).map(|oldest| world.ago(oldest)),
                };
                let rule = "the good source's answer holds each value its fixture seeded";
                assert_eq!(good.health, held, "{rule}");
                assert_eq!(bad.health.last_failure, Some(failure));
                let mut same = bad.health.clone();
                (same.state, same.last_failure) = (idle, None);
                assert_eq!(
                    same, good.health,
                    "every other field of the health answers is equal"
                );
            }
        }

        #[test]
        fn pause_never_hides_a_broken_source() {
            let mut stream = Stream::new(tod_seed(), "pause_never_hides_a_broken_source");
            let late = stream.between(1, 5 * STALE_AFTER_MS);
            let failed = stream.between(0, STALE_AFTER_MS);
            let kind = KINDS[stream.index(KINDS.len())];
            let world = World::new(10 * STALE_AFTER_MS);
            let scope = world.rig.scope;
            let [healthy, failing, stale] =
                ["healthy", "failing", "stale"].map(|name| world.source(name, scope));
            for n in 0..2 {
                world.pending(&healthy, &format!("held {n}"), world.ago(n));
            }
            let failure = IntakeFailure::new(world.ago(failed), PortError::new(kind, "down"));
            let last = world.ago(STALE_AFTER_MS + late);
            world.edit(&failing, |cursor| {
                cursor.last_failure = Some(failure);
                cursor.checked_at = Some(last);
            });
            world.edit(&stale, |cursor| cursor.checked_at = Some(last));
            let mut store = Scope::store(world.now());
            store.paused_at = Some(world.now());
            world.rig.put(Record::Scope(store.clone()));
            let status = world.status();
            assert_eq!(status.paused_at, Some(world.now()));
            assert_eq!(find(&status, &healthy).state, SourceState::Paused);
            assert_eq!(find(&status, &healthy).health.pending, 2);
            assert_eq!(find(&status, &failing).state, SourceState::Unreadable);
            assert_eq!(find(&status, &stale).state, SourceState::Stale);
            let pause = |expected| Alert::Pause {
                scope: ScopeId::STORE,
                onset: world.now(),
                expected,
            };
            let onset = Timestamp::from_millis(last.as_millis() + STALE_AFTER_MS);
            let down = Alert::StaleIntake {
                source: failing.clone(),
                onset,
            };
            let late = Alert::StaleIntake {
                source: stale.clone(),
                onset,
            };
            let alerts = vec![
                StandingAlert::new(pause(0), false),
                StandingAlert::new(down.clone(), false),
                StandingAlert::new(late.clone(), false),
            ];
            let rule = "the pause's alert stands first, and a source whose reads fail after an old good check \
                        reads unreadable beside its stale-intake alert";
            assert_eq!(status.alerts, alerts, "{rule}");
            world.rig.put(Record::Scope(Scope::store(world.now())));
            world.rig.put(Record::Scope(store));
            let alerts = vec![
                StandingAlert::new(pause(2), false),
                StandingAlert::new(down, false),
                StandingAlert::new(late, false),
            ];
            let rule = "the pause's alert takes the stored version less one";
            assert_eq!(world.status().alerts, alerts, "{rule}");

            let world = World::new(STALE_AFTER_MS);
            let child = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let mut record = world
                .rig
                .scope_record(child, Some(world.rig.scope), &[child]);
            record.paused_at = Some(world.now());
            world.rig.put(Record::Scope(record));
            let leaf = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let below = world.rig.scope_record(leaf, Some(child), &[leaf]);
            world.rig.put(Record::Scope(below));
            let [inside, below, outside] = [
                ("inside", child),
                ("below", leaf),
                ("outside", world.rig.scope),
            ]
            .map(|(name, scope)| world.source(name, scope));
            let status = world.status();
            assert_eq!(status.paused_at, None, "a chain's pause is no store pause");
            assert_eq!(status.alerts, Vec::new(), "a chain's pause raises no alert");
            for source in [&inside, &below] {
                let rule = "a pause on the cursor's scope or an ancestor reads paused";
                assert_eq!(find(&status, source).state, SourceState::Paused, "{rule}");
            }
            for source in [&outside, &world.rig.source] {
                assert_eq!(find(&status, source).state, SourceState::Quiet);
            }
            let missing = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let lost = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let mut adrift = world.rig.scope_record(lost, Some(missing), &[lost]);
            adrift.paused_at = Some(world.now());
            world.rig.put(Record::Scope(adrift));
            let unresolved = [("orphan", missing), ("adrift", lost)]
                .map(|(name, scope)| world.source(name, scope));
            let status = world.status();
            let rule = "a chain the walk cannot resolve is listed and pauses nothing of its own";
            for source in &unresolved {
                assert_eq!(find(&status, source).state, SourceState::Quiet, "{rule}");
            }
            let mut store = Scope::store(world.now());
            store.paused_at = Some(world.now());
            world.rig.put(Record::Scope(store));
            let status = world.status();
            let rule = "the store's pause reaches a chain the walk cannot resolve";
            for source in &unresolved {
                assert_eq!(find(&status, source).state, SourceState::Paused, "{rule}");
            }
            let (stale, unreadable, busy, quiet) = (
                HealthState::Stale,
                HealthState::Unreadable,
                HealthState::Busy,
                HealthState::Quiet,
            );
            let pairs = [
                (stale, false, SourceState::Stale),
                (stale, true, SourceState::Stale),
                (unreadable, false, SourceState::Unreadable),
                (unreadable, true, SourceState::Unreadable),
                (busy, false, SourceState::Busy),
                (busy, true, SourceState::Paused),
                (quiet, false, SourceState::Quiet),
                (quiet, true, SourceState::Paused),
            ];
            for (health, paused, state) in pairs {
                assert_eq!(
                    SourceState::of(health, paused),
                    Some(state),
                    "{health:?} {paused}"
                );
            }
        }

        #[test]
        fn status_reads_by_the_stores_clock() {
            let mut stream = Stream::new(tod_seed(), "status_reads_by_the_stores_clock");
            let skew = stream.between(STALE_AFTER_MS + 1, 1_000 * STALE_AFTER_MS);
            let fresh_age = stream.between(0, STALE_AFTER_MS);
            let late = stream.between(1, STALE_AFTER_MS);
            let over = stream.between(1, STALE_AFTER_MS);
            let world = World::new(10_000 * STALE_AFTER_MS);
            let scope = world.rig.scope;
            let [fresh, stale] = ["fresh", "stale"].map(|name| world.source(name, scope));
            world.edit(&fresh, |cursor| {
                cursor.checked_at = Some(world.ago(fresh_age))
            });
            let checked = world.ago(STALE_AFTER_MS + late);
            world.edit(&stale, |cursor| cursor.checked_at = Some(checked));
            let threshold = world.cursor(&fresh).pending_after_ms;
            let created = world.ago(threshold + over);
            world.pending(&fresh, "old", created);
            let at = world.now();
            let reads = [at.as_millis() + skew, at.as_millis() - skew].map(|millis| {
                let (mut ports, _) = world.rig.worker_ports();
                ports.clock = Arc::new(InMemoryClock::new(Timestamp::from_millis(millis)));
                let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
                Kernel::new(ports, worker).status().unwrap()
            });
            let millis =
                |base: Timestamp, bound: u64| Timestamp::from_millis(base.as_millis() + bound);
            for status in reads {
                assert_eq!(status.at, at, "the read takes the store's time");
                assert_eq!(find(&status, &fresh).state, SourceState::Busy);
                assert_eq!(find(&status, &stale).state, SourceState::Stale);
                assert_eq!(find(&status, &world.rig.source).state, SourceState::Quiet);
                let alerts = vec![
                    StandingAlert::new(
                        Alert::OldWork {
                            source: fresh.clone(),
                            onset: millis(created, threshold),
                        },
                        false,
                    ),
                    StandingAlert::new(
                        Alert::StaleIntake {
                            source: stale.clone(),
                            onset: millis(checked, STALE_AFTER_MS),
                        },
                        false,
                    ),
                ];
                assert_eq!(
                    status.alerts, alerts,
                    "each condition follows the store's time"
                );
            }

            let (rig, hooked) = Rig::over(Hooked::over);
            rig.observer().advance(10 * STALE_AFTER_MS);
            let now = rig.observer().now().unwrap();
            let mut checked = cursor_of(&rig, &rig.source);
            checked.checked_at = Some(now);
            hooked.after_read(peer_put(&rig, Record::SourceCursor(checked)));
            let status = rig.kernel.status().unwrap();
            let rule = "a good check that lands after the page read judges the stale condition";
            assert_eq!(hooked.ran().after_read, 1, "{rule}");
            let one = find(&status, &rig.source);
            assert_eq!(one.health.checked_at, Some(now), "{rule}");
            assert_eq!(one.state, SourceState::Quiet, "{rule}");
            assert_eq!(status.alerts, Vec::new(), "{rule}");

            let (rig, hooked) = Rig::over(Hooked::over);
            rig.observer().advance(10 * STALE_AFTER_MS);
            let at = rig.observer().now().unwrap();
            let mut edge = cursor_of(&rig, &rig.source);
            edge.checked_at = Some(Timestamp::from_millis(at.as_millis() - STALE_AFTER_MS));
            let pending_at = Timestamp::from_millis(at.as_millis() - edge.pending_after_ms);
            let (source, scope, compartment) = (edge.source.clone(), edge.scope, edge.compartment);
            rig.put(Record::SourceCursor(edge));
            let id = EventId::mint(pending_at, rig.draw()).unwrap();
            let delivery = DeliveryId::new(source, DeliveryKey::new("edge").unwrap());
            let kind = EventKind::new("build").unwrap();
            let hash = ContentHash::of(b"edge");
            let event = Event::new(id, delivery, kind, hash, scope, compartment, pending_at);
            rig.put(Record::Event(event));
            let clock = rig.worker_store();
            hooked.before_read(move || clock.advance(1));
            let status = rig.kernel.status().unwrap();
            let rule = "every condition is judged at the one reading taken first";
            assert_eq!(hooked.ran().before_read, 1, "{rule}");
            assert_eq!(status.at, at, "{rule}");
            let one = find(&status, &rig.source);
            assert_eq!(
                one.health.state,
                HealthState::Stale,
                "{rule}: the health answer reads later"
            );
            let rule = format!("{rule}: the oldest pending event stands at its bound");
            assert_eq!(one.health.pending, 1, "{rule}");
            assert_eq!(one.health.oldest_pending_at, Some(pending_at), "{rule}");
            assert_eq!(status.alerts, Vec::new(), "{rule}");

            let (rig, hooked) = Rig::over(Hooked::over);
            rig.observer().advance(10 * STALE_AFTER_MS);
            let now = rig.observer().now().unwrap();
            let mut checked = cursor_of(&rig, &rig.source);
            let later = Timestamp::from_millis(now.as_millis() + STALE_AFTER_MS + 1);
            checked.checked_at = Some(later);
            let (clock, land) = (
                rig.worker_store(),
                peer_put(&rig, Record::SourceCursor(checked)),
            );
            hooked.after_read(move || {
                clock.set(later);
                land();
            });
            let status = rig.kernel.status().unwrap();
            let rule = "a check stamped past the read's time by more than the bound is no age";
            assert_eq!(hooked.ran().after_read, 1, "{rule}");
            assert_eq!(status.at, now, "{rule}");
            let one = find(&status, &rig.source);
            assert_eq!(one.health.checked_at, Some(later), "{rule}");
            assert_eq!(one.state, SourceState::Quiet, "{rule}");
            assert_eq!(status.alerts, Vec::new(), "{rule}");

            let (rig, hooked) = Rig::over(Hooked::over);
            let at = rig.observer().now().unwrap();
            let paused = Timestamp::from_millis(at.as_millis() + late);
            let mut store = Scope::store(paused);
            store.paused_at = Some(paused);
            let second = SourceId::new("second").unwrap();
            let compartment = CompartmentId::of(rig.scope);
            let cursor =
                SourceCursor::new(second.clone(), STALE_AFTER_MS, rig.scope, compartment, at);
            rig.put(Record::SourceCursor(cursor));
            let (clock, put) = (rig.worker_store(), peer_put(&rig, Record::Scope(store)));
            hooked.before_get(Key::Scope(ScopeId::STORE), move || {
                clock.advance(late);
                put();
            });
            let reads = hooked.clock_reads();
            let status = rig.kernel.status().unwrap();
            let reads = hooked.clock_reads() - reads;
            let rule = "a pause committed after the first reading shows with its own, later time";
            assert_eq!(hooked.ran().before_get, 1, "{rule}");
            assert_eq!((status.at, status.paused_at), (at, Some(paused)), "{rule}");
            let alert = Alert::Pause {
                scope: ScopeId::STORE,
                onset: paused,
                expected: 0,
            };
            let standing = vec![StandingAlert::new(alert, false)];
            assert_eq!(status.alerts, standing, "{rule}");
            for source in [&rig.source, &second] {
                assert_eq!(find(&status, source).state, SourceState::Paused, "{rule}");
            }
            let rule = "the store's scope is read once for all sources";
            assert_eq!(hooked.reads(&Key::Scope(ScopeId::STORE)), 1, "{rule}");
            let health = hooked.clock_reads();
            for source in [&rig.source, &second] {
                assert!(rig.kernel.intake_health(source).is_ok());
            }
            let health = hooked.clock_reads() - health;
            let rule = "one status call reads the store's clock once, beside the readings of its health answers";
            assert!(health > 0, "{rule}: each health answer reads the clock");
            assert_eq!(reads, health + 1, "{rule}");

            let bare = InMemoryPorts::new(7);
            let hooked = Hooked::over(bare.record_store().worker());
            let mut ports: Ports = bare.ports();
            ports.record_store = hooked.clone();
            let worker = WorkerId::mint(Timestamp::from_millis(START), 2).unwrap();
            let status = Kernel::new(ports, worker).status().unwrap();
            let rule = "one status call over a store with no source reads the store's clock once";
            assert_eq!(status.sources, Vec::new(), "{rule}");
            assert_eq!(hooked.clock_reads(), 1, "{rule}");

            let (rig, hooked) = Rig::over(Hooked::over);
            let at = rig.observer().now().unwrap();
            let mut store = Scope::store(at);
            store.paused_at = Some(at);
            let under = SourceId::new("under-the-store").unwrap();
            let compartment = CompartmentId::of(ScopeId::STORE);
            let mut cursor = SourceCursor::new(
                under.clone(),
                STALE_AFTER_MS,
                ScopeId::STORE,
                compartment,
                at,
            );
            cursor.checked_at = Some(at);
            rig.put(Record::SourceCursor(cursor));
            let put = peer_put(&rig, Record::Scope(store));
            hooked.after_get(Key::Scope(ScopeId::STORE), put);
            let status = rig.kernel.status().unwrap();
            let rule = "a cursor under the store's scope is judged from the one read of that scope";
            assert_eq!(hooked.ran().after_get, 1, "{rule}");
            assert_eq!(hooked.reads(&Key::Scope(ScopeId::STORE)), 1, "{rule}");
            assert_eq!(status.paused_at, None, "{rule}");
            assert_eq!(status.alerts, Vec::new(), "{rule}");
            assert_eq!(find(&status, &under).state, SourceState::Quiet, "{rule}");
        }

        #[test]
        fn status_commits_nothing() {
            let mut stream = Stream::new(tod_seed(), "status_commits_nothing");
            let late = stream.between(1, STALE_AFTER_MS);
            let over = stream.between(1, STALE_AFTER_MS);
            let gap = stream.between(1, STALE_AFTER_MS);
            let threshold = stream.between(STALE_AFTER_MS, 10 * STALE_AFTER_MS);
            let world = World::new(100 * STALE_AFTER_MS);
            let source = world.source("held", world.rig.scope);
            world.edit(&source, |cursor| {
                cursor.checked_at = Some(world.ago(STALE_AFTER_MS + late));
                cursor.pending_after_ms = threshold;
            });
            world.pending(&source, "old", world.ago(threshold + over));
            let commits = world.commits();
            let status = world.status();
            let kinds: Vec<(bool, bool)> = status
                .alerts
                .iter()
                .map(|one| (matches!(one.alert, Alert::OldWork { .. }), one.recorded))
                .collect();
            assert_eq!(
                kinds,
                vec![(false, false), (true, false)],
                "both hold, neither recorded"
            );
            assert_eq!(world.commits(), commits, "the read commits nothing");

            let world = World::new(STALE_AFTER_MS);
            let source = world.source("draining", world.rig.scope);
            for one in [&source, &world.rig.source] {
                world.edit(one, |cursor| {
                    cursor.stale_after_ms = u64::MAX;
                    cursor.pending_after_ms = threshold;
                });
            }
            let first = world.pending(&source, "first", world.now());
            let onset = Timestamp::from_millis(world.now().as_millis() + threshold);
            world.observer().advance(gap);
            let second = world.pending(&source, "second", world.now());
            world.observer().advance(threshold + 1);
            let raised = world.rig.kernel.raise_alerts(&source).unwrap();
            let note = Alert::OldWork {
                source: source.clone(),
                onset,
            };
            assert_eq!(raised, vec![note.id().unwrap()]);
            world.handle(first);
            let commits = world.commits();
            let status = world.status();
            let standing = vec![StandingAlert::new(note, true)];
            assert_eq!(
                status.alerts, standing,
                "the onset stored on the cursor, as recorded"
            );
            assert_eq!(world.commits(), commits, "the read commits nothing");
            world.handle(second);
            let commits = world.commits();
            let status = world.status();
            let rule = "a stored onset whose backlog has drained raises no alert";
            assert_eq!(status.alerts, Vec::new(), "{rule}");
            assert!(world.cursor(&source).pending_alert_at.is_some(), "{rule}");
            assert_eq!(find(&status, &source).health.pending, 0, "{rule}");
            assert_eq!(world.commits(), commits, "the read commits nothing");

            let world = World::new(STALE_AFTER_MS);
            let source = world.source("unrecorded", world.rig.scope);
            let stored = world.ago(1);
            world.edit(&source, |cursor| {
                cursor.stale_after_ms = u64::MAX;
                cursor.pending_after_ms = threshold;
                cursor.pending_alert_at = Some(stored);
            });
            world.pending(&source, "old", world.ago(threshold + over));
            let onset = stored;
            let alert = Alert::OldWork { source, onset };
            let rule = "an onset on the cursor with no note reads as not recorded";
            let standing = vec![StandingAlert::new(alert, false)];
            let (rows, commits) = (snapshot(world.observer()), world.commits());
            assert_eq!(world.status().alerts, standing, "{rule}");
            let rule = "a read that finds a stored onset with no note writes nothing";
            assert_eq!(snapshot(world.observer()), rows, "{rule}");
            assert_eq!(world.commits(), commits, "{rule}");

            let world = World::new((1 << 48) + 2 * STALE_AFTER_MS);
            let source = world.source("far", world.rig.scope);
            let checked = world.ago(STALE_AFTER_MS + late);
            world.edit(&source, |cursor| cursor.checked_at = Some(checked));
            let onset = Timestamp::from_millis(checked.as_millis() + STALE_AFTER_MS);
            let alert = Alert::StaleIntake { source, onset };
            assert_eq!(alert.id(), None, "the onset lies past the range of an id");
            let rule = "a condition whose id is out of range reads as not recorded";
            let standing = vec![StandingAlert::new(alert, false)];
            assert_eq!(world.status().alerts, standing, "{rule}");

            let world = World::new(2 * STALE_AFTER_MS);
            let source = world.source("unchecked", world.rig.scope);
            let created = world.ago(STALE_AFTER_MS + late);
            world.edit(&source, |cursor| {
                cursor.checked_at = None;
                cursor.created_at = created;
            });
            let onset = Timestamp::from_millis(created.as_millis() + STALE_AFTER_MS);
            let alert = Alert::StaleIntake {
                source: source.clone(),
                onset,
            };
            let status = world.status();
            let rule = "a cursor with no good check ages from its creation";
            let standing = vec![StandingAlert::new(alert, false)];
            assert_eq!(status.alerts, standing, "{rule}");
            assert_eq!(find(&status, &source).state, SourceState::Stale, "{rule}");
        }

        #[test]
        fn status_lists_every_source() {
            let mut stream = Stream::new(tod_seed(), "status_lists_every_source");
            let letters = ['a', 'Z', '0', '~', ' ', '\u{e9}', '\u{10ffff}', '\\'];
            let mut names: Vec<String> = (0..64)
                .map(|n| {
                    let len = stream.between(1, 12);
                    let head: String = (0..len)
                        .map(|_| letters[stream.index(letters.len())])
                        .collect();
                    format!("{head}-{n}")
                })
                .collect();
            let mut order = names.clone();
            stream.shuffle(&mut order);
            let late = stream.between(1, STALE_AFTER_MS);
            let world = World::new(0);
            for name in &order {
                world.source(name, world.rig.scope);
            }
            names.push(world.rig.source.as_str().to_owned());
            names.sort();
            let listed: Vec<String> = world
                .status()
                .sources
                .iter()
                .map(|one| one.source.as_str().to_owned())
                .collect();
            assert_eq!(listed.len(), 65, "one more source than a page");
            assert_eq!(listed, names, "each source once, in name order");
            let failing = FailsAt::on_source_page(world.rig.worker_store(), 1);
            let (mut ports, _) = world.rig.worker_ports();
            ports.record_store = failing.clone();
            let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let read = Kernel::new(ports, worker).status();
            let rule = "a fleet that needs a second page of sources, and whose second page fails, answers no fleet";
            assert!(failing.fired(), "{rule}: the read asks for the second page");
            assert_eq!(read, Err(KernelError::Unavailable), "{rule}");

            let world = World::new(3 * STALE_AFTER_MS);
            let child = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let record = world
                .rig
                .scope_record(child, Some(world.rig.scope), &[child]);
            world.rig.put(Record::Scope(record));
            let source = world.source("late", child);
            world.edit(&source, |cursor| {
                cursor.checked_at = Some(world.ago(STALE_AFTER_MS + late));
            });
            let threshold = world.cursor(&source).pending_after_ms;
            world.pending(&source, "old", world.ago(threshold + late));
            let mut store = Scope::store(world.now());
            store.paused_at = Some(world.now());
            world.rig.put(Record::Scope(store));
            assert!(world.rig.kernel.raise_alerts(&source).is_ok());
            let whole = world.status();
            let recorded: Vec<bool> = whole.alerts.iter().map(|one| one.recorded).collect();
            let rule =
                "the pause with no note, then the source's stale intake and old work with theirs";
            assert_eq!(recorded, [false, true, true], "{rule}");
            let commits = world.commits();
            let mut reads = 0;
            loop {
                let failing = FailsAt::over(world.rig.worker_store(), reads);
                let (mut ports, _) = world.rig.worker_ports();
                ports.record_store = failing.clone();
                let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
                let read = Kernel::new(ports, worker).status();
                if !failing.fired() {
                    assert_eq!(read, Ok(whole), "a read whose every port read passes");
                    break;
                }
                let rule = format!("a read that fails after {reads} port reads answers no fleet");
                assert_eq!(read, Err(KernelError::Unavailable), "{rule}");
                reads += 1;
            }
            let rule =
                "the store's clock, the store's scope, a page, and each source's and alert's reads";
            assert!(reads >= 10, "{rule}: {reads}");
            assert_eq!(world.commits(), commits, "the read commits nothing");
        }
    }
}
