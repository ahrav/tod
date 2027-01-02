//! `fact_paths` checks invariant 11 for one snapshot. It derives receipt and error facts from the snapshot's
//! operations and `Paths::open`, finds the trace entries that stand for each fact, and walks each such entry's
//! causal path once with the core's `causal_root`. `run_paths` judges the cause and the causal path of each entry of
//! a run. `effect_entries` asks that an `effect` entry of its task names each stored operation of a task in
//! `Paths::starts`.

use std::collections::{BTreeMap, BTreeSet};

use tod_core::predicates::{Concern, PathFault, Root, Snapshot, Tally, Violation, causal_root};
use tod_core::records::{
    Cause, EventId, Key, Operation, OperationId, OperationState, Outcome, TaskId, TraceEntry,
    TraceId,
};

pub const NAME: &str = "fact_paths";

/// `run_paths` counts each entry that it judges under `RUN`.
pub const RUN: &str = "run_paths";

/// `effect_entries` counts each operation that it judges under `EFFECT`.
pub const EFFECT: &str = "effect_entries";

/// `Paths` holds the expected causal roots, the first trace entries and the attempts left open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paths {
    /// `starts` identifies the expected causal root event for each task.
    pub starts: BTreeMap<TaskId, EventId>,
    /// `firsts` holds the id of the trace entry that the commit which created the task stored for it.
    pub firsts: BTreeMap<TaskId, TraceId>,
    /// An operation in `open` contributes an error fact when its state differs from `Dispatched`.
    pub open: BTreeSet<OperationId>,
}

fn failed(entry: &TraceEntry) -> bool {
    matches!(entry.outcome, Some(Outcome::Failed { .. }))
}

/// `traced` walks once from `entry`, before it reads `start`. `traced` returns true where the walk ends at the event
/// `start` and the snapshot associates that event with `task`.
fn traced(after: &Snapshot, start: Option<&EventId>, entry: TraceId, task: TaskId) -> bool {
    let root = walk(after, entry);
    start.is_some_and(|start| {
        let owner = after.event(*start).and_then(|event| event.task);
        owner == Some(task) && root == Ok(Root::Record(Key::Event(*start)))
    })
}

fn walk(after: &Snapshot, entry: TraceId) -> Result<Root, PathFault> {
    #[cfg(test)]
    tests::WALKS.set(tests::WALKS.get() + 1);
    causal_root(after, entry)
}

/// Each operation with a receipt contributes one receipt fact. Each operation that is `Failed` or `Unknown`, or
/// that stands in `paths.open` outside `Dispatched`, contributes one error fact. A fact with no standing entry
/// fails `I11.W5` for a receipt or `I11.W6` for an error at the operation's key. A standing entry fails `I11.W7`
/// at the entry's key unless it traces to the event recorded in `paths.starts` for its task and the snapshot
/// associates that event with the same task.
pub fn fact_paths(after: &Snapshot, paths: &Paths) -> Tally {
    let mut violations = Vec::new();
    let mut facts = 0;
    let mut standing = BTreeSet::new();
    for operation in after.operations() {
        let key = Key::Operation(operation.id);
        let state = operation.state;
        let left_open = paths.open.contains(&operation.id) && state != OperationState::Dispatched;
        let error = left_open || matches!(state, OperationState::Failed | OperationState::Unknown);
        let receipt = operation.receipt.is_some();
        let owed = [(receipt, false, "I11.W5"), (error, true, "I11.W6")];
        for (_, is_error, clause) in owed.into_iter().filter(|(fact, ..)| *fact) {
            facts += 1;
            let stands = |entry: &&TraceEntry| {
                let own = entry.task == operation.task && entry.inputs.contains(&key);
                let fits = if is_error {
                    failed(entry)
                } else {
                    entry.kind.as_str() == "receipt" && !failed(entry)
                };
                own && fits
            };
            let mut found = false;
            for entry in after.trace_entries().filter(stands) {
                found = true;
                standing.insert((entry.id, entry.task));
            }
            if !found {
                violations.push(Violation::new(NAME, clause, Concern::Key(key.clone())));
            }
        }
    }
    for (entry, task) in standing {
        if !traced(after, paths.starts.get(&task), entry, task) {
            let concern = Concern::Key(Key::TraceEntry(entry));
            violations.push(Violation::new(NAME, "I11.W7", concern));
        }
    }
    Tally::new(violations, BTreeMap::from([(NAME, facts)]), BTreeMap::new())
}

/// `run_paths` judges each trace entry whose task `paths.starts` holds, apart from the entries with an `outcome`
/// under the labels `bind`, `receipt` and `send`. An entry fails `I11.W2` at its key unless its cause is the entry
/// that `paths.firsts` holds for its task, stored with that task, and the entry traces to the task's event.
pub fn run_paths(after: &Snapshot, paths: &Paths) -> Tally {
    let mut violations = Vec::new();
    let mut judged = 0;
    for entry in after.trace_entries() {
        let of_a_verb =
            entry.outcome.is_some() && matches!(entry.kind.as_str(), "bind" | "receipt" | "send");
        let start = paths.starts.get(&entry.task);
        if of_a_verb || start.is_none() {
            continue;
        }
        judged += 1;
        let first = paths.firsts.get(&entry.task);
        let by_first = first.is_some_and(|first| {
            let own = after
                .trace_entry(*first)
                .is_some_and(|first| first.task == entry.task);
            own && entry.cause == Cause::By(Key::TraceEntry(*first))
        });
        if !by_first || !traced(after, start, entry.id, entry.task) {
            let concern = Concern::Key(Key::TraceEntry(entry.id));
            violations.push(Violation::new(RUN, "I11.W2", concern));
        }
    }
    Tally::new(violations, BTreeMap::from([(RUN, judged)]), BTreeMap::new())
}

/// `effect_entries` judges each operation whose task `paths.starts` holds, in every state. An operation fails
/// `I11.W8` at its key unless an entry of its task with the kind label `effect` holds that key in `inputs`.
pub fn effect_entries(after: &Snapshot, paths: &Paths) -> Tally {
    let (mut named, mut violations, mut judged) = (BTreeSet::new(), Vec::new(), 0);
    let effect = |entry: &&TraceEntry| entry.kind.as_str() == "effect";
    for entry in after.trace_entries().filter(effect) {
        named.extend(entry.inputs.iter().map(|key| (entry.task, key)));
    }
    let begun = |held: &&Operation| paths.starts.contains_key(&held.task);
    for operation in after.operations().filter(begun) {
        judged += 1;
        let key = Key::Operation(operation.id);
        if !named.contains(&(operation.task, &key)) {
            violations.push(Violation::new(EFFECT, "I11.W8", Concern::Key(key)));
        }
    }
    let counted = BTreeMap::from([(EFFECT, judged)]);
    Tally::new(violations, counted, BTreeMap::new())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::{BTreeMap, BTreeSet};

    use tod_core::ports::record_store::{Record, Versioned};
    use tod_core::predicates::{Concern, Snapshot, Tally};
    use tod_core::records::{
        Cause, CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, DestinationId,
        EffectKind, Event, EventId, EventKind, FaultClass, FaultCode, Key, Operation, OperationId,
        OperationState, Outcome, PayloadRef, Receipt, RunId, ScopeId, Serves, SourceId, Task,
        TaskId, Timestamp, TraceEntry, TraceId, TraceKind,
    };

    use super::{EFFECT, NAME, Paths, RUN, effect_entries, fact_paths, run_paths};

    const AT: Timestamp = Timestamp::from_millis(1_000_000);
    thread_local!(pub(super) static WALKS: Cell<usize> = const { Cell::new(0) });

    fn scope() -> ScopeId {
        ScopeId::mint(AT, 1).expect("an id")
    }

    fn task(n: u128) -> TaskId {
        TaskId::mint(AT, n).expect("an id")
    }

    fn event(n: u128) -> EventId {
        EventId::mint(AT, n).expect("an id")
    }

    fn entry_id(n: u128) -> TraceId {
        TraceId::mint(AT, n).expect("an id")
    }

    fn operation_id(n: u128) -> OperationId {
        let kind = EffectKind::new("send").expect("a label");
        let to = DestinationId::new("mail").expect("a destination");
        OperationId::derive(
            CompartmentId::of(scope()),
            task(n),
            Serves::Goal,
            &kind,
            &to,
        )
    }

    /// Event 2 belongs to task 1, whose path starts at event 1; task 2's path starts at event 3. Operation 1 of
    /// task 1 holds a receipt and operation 2 of task 2 is `Unknown`, each with one entry behind its task's first
    /// entry.
    struct Fixture {
        records: BTreeMap<Key, Record>,
        paths: Paths,
    }

    impl Fixture {
        fn new() -> Self {
            let mut fixture = Self {
                records: BTreeMap::new(),
                paths: Paths {
                    starts: BTreeMap::from([(task(1), event(1)), (task(2), event(3))]),
                    firsts: BTreeMap::from([(task(1), entry_id(11)), (task(2), entry_id(12))]),
                    open: BTreeSet::new(),
                },
            };
            for (n, bound) in [(1, 1), (2, 1), (3, 2)] {
                let key = DeliveryKey::new(&format!("k{n}")).expect("a key");
                let delivery = DeliveryId::new(SourceId::new("alpha").expect("a source"), key);
                let kind = EventKind::new("request").expect("a label");
                let compartment = CompartmentId::of(scope());
                let hash = ContentHash::of(&[]);
                let mut held = Event::new(event(n), delivery, kind, hash, scope(), compartment, AT);
                held.task = Some(task(bound));
                fixture.put(Record::Event(held));
            }
            for n in [1, 2] {
                let held = Task::new(
                    task(n),
                    Serves::Goal,
                    scope(),
                    CompartmentId::of(scope()),
                    AT,
                );
                fixture.put(Record::Task(held));
                let first = Key::Event(event(2 * n - 1));
                fixture.entry(
                    10 + n,
                    n,
                    "bind",
                    Cause::By(first),
                    Vec::new(),
                    Some(Outcome::Completed),
                );
                let to = DestinationId::new("mail").expect("a destination");
                let compartment = CompartmentId::of(scope());
                let hash = ContentHash::of(&[]);
                let held =
                    Operation::new(operation_id(n), task(n), hash, to, scope(), compartment, AT);
                fixture.put(Record::Operation(held));
            }
            fixture.operation(1, |held| {
                held.state = OperationState::Confirmed;
                held.receipt = Some(Receipt::new("r").expect("a receipt"));
            });
            fixture.operation(2, |held| held.state = OperationState::Unknown);
            let by = |n| Cause::By(Key::TraceEntry(entry_id(n)));
            fixture.entry(21, 1, "receipt", by(11), ops(1), Some(Outcome::Completed));
            fixture.entry(22, 2, "send", by(12), ops(2), Some(failure()));
            fixture
        }

        fn put(&mut self, record: Record) {
            self.records.insert(record.key(), record);
        }

        fn operation(&mut self, n: u128, change: impl FnOnce(&mut Operation)) {
            let key = Key::Operation(operation_id(n));
            let Some(Record::Operation(held)) = self.records.get_mut(&key) else {
                panic!("operation {n} is stored")
            };
            change(held);
        }

        fn entry(
            &mut self,
            n: u128,
            of: u128,
            label: &str,
            cause: Cause,
            inputs: Vec<Key>,
            outcome: Option<Outcome>,
        ) {
            let kind = TraceKind::new(label).expect("a label");
            let run = RunId::mint(AT, 1).expect("an id");
            let payload = PayloadRef::Stored(ContentHash::of(&[]));
            let (cost, compartment) = (Cost::from_billionths(0), CompartmentId::of(scope()));
            let id = entry_id(n);
            let mut held = TraceEntry::new(
                id,
                task(of),
                run,
                kind,
                payload,
                cost,
                scope(),
                compartment,
                AT,
            );
            held.cause = cause;
            held.inputs = inputs;
            held.outcome = outcome;
            self.put(Record::TraceEntry(held));
        }

        fn traced(&mut self, n: u128, change: impl FnOnce(&mut TraceEntry)) {
            let key = Key::TraceEntry(entry_id(n));
            let Some(Record::TraceEntry(held)) = self.records.get_mut(&key) else {
                panic!("entry {n} is stored")
            };
            change(held);
        }

        fn bound(&mut self, n: u128, to: Option<u128>) {
            let key = Key::Event(event(n));
            let Some(Record::Event(held)) = self.records.get_mut(&key) else {
                panic!("event {n} is stored")
            };
            held.task = to.map(task);
        }

        fn unwrite(&mut self, n: u128) {
            self.records.remove(&Key::TraceEntry(entry_id(n)));
        }

        fn snapshot(&self) -> Snapshot {
            let held = self
                .records
                .values()
                .map(|record| Versioned::new(record.clone(), 1));
            Snapshot::new(AT, held, Vec::new(), Vec::new())
        }

        fn judged(&self) -> Tally {
            fact_paths(&self.snapshot(), &self.paths)
        }

        /// Entries 31 and 32 are entries of a run; each cites the first entry of its task.
        fn of_runs() -> Self {
            let mut fixture = Self::new();
            fixture.entry(31, 1, "checkpoint", by(11), Vec::new(), None);
            fixture.entry(32, 2, "fault", by(12), vec![by_key(31)], None);
            fixture
        }

        fn cites(&mut self, n: u128, cause: Cause) {
            self.traced(n, |e| e.cause = cause);
        }

        /// The count of `run_paths` and the entries that it rejects, each by `I11.W2`.
        fn run_judged(&self) -> (u64, Vec<Concern>) {
            let tally = run_paths(&self.snapshot(), &self.paths);
            let found = tally.violations.iter().map(|held| {
                assert_eq!((held.function, held.clause), (RUN, "I11.W2"));
                held.concern.clone()
            });
            (tally.premise_count(RUN), found.collect())
        }
    }

    fn by_key(n: u128) -> Key {
        Key::TraceEntry(entry_id(n))
    }

    fn by(n: u128) -> Cause {
        Cause::By(by_key(n))
    }

    fn by_event(n: u128) -> Cause {
        Cause::By(Key::Event(event(n)))
    }

    fn ops(n: u128) -> Vec<Key> {
        vec![Key::Operation(operation_id(n))]
    }

    fn failure() -> Outcome {
        let code = FaultCode::new("mark-without-outcome").expect("a code");
        Outcome::failed(FaultClass::UnknownOutcome, code)
    }

    fn found(tally: &Tally) -> Vec<(&'static str, Concern)> {
        let found = tally
            .violations
            .iter()
            .inspect(|held| assert_eq!(held.function, NAME));
        found
            .map(|held| (held.clause, held.concern.clone()))
            .collect()
    }

    /// Completed receipt entry 21 satisfies `I11.W5` for operation 1; failed send entry 22 satisfies `I11.W6`
    /// for operation 2.
    #[test]
    fn the_clean_fixture_judges_a_receipt_and_an_error_and_rejects_nothing() {
        let tally = Fixture::new().judged();
        assert_eq!(found(&tally), []);
        assert_eq!(tally.premise_count(NAME), 2);
    }

    type Edit = fn(&mut Fixture);

    #[test]
    fn each_edit_is_rejected_by_exactly_its_clause_at_its_concern() {
        let receipt = || Concern::Key(Key::Operation(operation_id(1)));
        let error = || Concern::Key(Key::Operation(operation_id(2)));
        let entry = |n| Concern::Key(Key::TraceEntry(entry_id(n)));
        let edits: [(&str, Edit, &str, Concern); 23] = [
            ("no receipt entry", |f| f.unwrite(21), "I11.W5", receipt()),
            (
                "another task",
                |f| f.traced(21, |e| e.task = task(2)),
                "I11.W5",
                receipt(),
            ),
            (
                "another key",
                |f| f.traced(21, |e| e.inputs = ops(2)),
                "I11.W5",
                receipt(),
            ),
            (
                "another label",
                |f| f.traced(21, |e| e.kind = TraceKind::new("send").expect("a label")),
                "I11.W5",
                receipt(),
            ),
            (
                "a failed receipt",
                |f| f.traced(21, |e| e.outcome = Some(failure())),
                "I11.W5",
                receipt(),
            ),
            (
                "a completed error",
                |f| f.traced(22, |e| e.outcome = Some(Outcome::Completed)),
                "I11.W6",
                error(),
            ),
            (
                "an error with no outcome",
                |f| f.traced(22, |e| e.outcome = None),
                "I11.W6",
                error(),
            ),
            (
                "unknown with no entry",
                |f| f.unwrite(22),
                "I11.W6",
                error(),
            ),
            (
                "failed with no entry",
                |f| {
                    f.unwrite(22);
                    f.operation(2, |held| held.state = OperationState::Failed);
                },
                "I11.W6",
                error(),
            ),
            (
                "confirmed in the set",
                |f| {
                    f.paths.open.insert(operation_id(1));
                },
                "I11.W6",
                receipt(),
            ),
            (
                "a later event",
                |f| f.traced(21, |e| e.cause = Cause::By(Key::Event(event(2)))),
                "I11.W7",
                entry(21),
            ),
            (
                "a legacy root",
                |f| f.traced(21, |e| e.cause = Cause::Legacy),
                "I11.W7",
                entry(21),
            ),
            (
                "a second entry with no cause",
                |f| {
                    f.entry(
                        23,
                        1,
                        "receipt",
                        Cause::Unrecorded,
                        ops(1),
                        Some(Outcome::Completed),
                    )
                },
                "I11.W7",
                entry(23),
            ),
            (
                "a second entry with no cause ahead of the whole path",
                |f| {
                    f.entry(
                        20,
                        1,
                        "receipt",
                        Cause::Unrecorded,
                        ops(1),
                        Some(Outcome::Completed),
                    )
                },
                "I11.W7",
                entry(20),
            ),
            (
                "another task's first event",
                |f| f.traced(21, |e| e.cause = Cause::By(Key::Event(event(3)))),
                "I11.W7",
                entry(21),
            ),
            (
                "a path through another task's first entry",
                |f| f.traced(21, |e| e.cause = Cause::By(Key::TraceEntry(entry_id(12)))),
                "I11.W7",
                entry(21),
            ),
            (
                "an unmapped task",
                |f| {
                    f.paths.starts.remove(&task(2));
                },
                "I11.W7",
                entry(22),
            ),
            (
                "an unmapped task whose entry has no cause",
                |f| {
                    f.paths.starts.remove(&task(2));
                    f.traced(22, |e| e.cause = Cause::Unrecorded);
                },
                "I11.W7",
                entry(22),
            ),
            (
                "the mapped event stored for another task",
                |f| f.bound(1, Some(2)),
                "I11.W7",
                entry(21),
            ),
            (
                "the mapped event stored for no task",
                |f| f.bound(1, None),
                "I11.W7",
                entry(21),
            ),
            (
                "an error entry of another task",
                |f| {
                    let by = Cause::By(Key::TraceEntry(entry_id(11)));
                    f.traced(22, |e| (e.task, e.cause) = (task(1), by));
                },
                "I11.W6",
                error(),
            ),
            (
                "an error entry of another operation",
                |f| f.traced(22, |e| e.inputs = ops(1)),
                "I11.W6",
                error(),
            ),
            (
                "a receipt outside Confirmed with no entry",
                |f| {
                    f.operation(1, |held| held.state = OperationState::Dispatched);
                    f.unwrite(21);
                },
                "I11.W5",
                receipt(),
            ),
        ];
        for (name, edit, clause, concern) in edits {
            let mut fixture = Fixture::new();
            edit(&mut fixture);
            WALKS.set(0);
            assert_eq!(found(&fixture.judged()), [(clause, concern)], "{name}");
            let walks = fixture.snapshot().trace_entries().count() - 2;
            assert!(clause != "I11.W7" || WALKS.get() == walks, "{name}");
        }
    }

    /// Each edit preserves a complete path for each fact.
    #[test]
    fn each_legal_edit_judges_two_facts_and_rejects_nothing() {
        let edits: [(&str, Edit); 6] = [
            (
                "a receipt entry with the operation between two stored keys",
                |f| {
                    let inputs = [ops(2), ops(1), vec![Key::Task(task(1))]].concat();
                    f.traced(21, |e| e.inputs = inputs);
                },
            ),
            (
                "an error entry with the operation between two stored keys",
                |f| {
                    let inputs = [ops(1), ops(2), vec![Key::Task(task(2))]].concat();
                    f.traced(22, |e| e.inputs = inputs);
                },
            ),
            ("an error entry under another label", |f| {
                f.traced(22, |e| {
                    e.kind = TraceKind::new("reconcile").expect("a label");
                });
            }),
            ("a failed error entry under the receipt label", |f| {
                f.traced(22, |e| {
                    e.kind = TraceKind::new("receipt").expect("a label");
                });
            }),
            ("a failed operation with its failed entry", |f| {
                f.operation(2, |held| held.state = OperationState::Failed);
            }),
            ("a receipt outside Confirmed with its entry", |f| {
                f.operation(1, |held| held.state = OperationState::Dispatched);
            }),
        ];
        for (name, edit) in edits {
            let mut fixture = Fixture::new();
            edit(&mut fixture);
            let tally = fixture.judged();
            assert_eq!(found(&tally), [], "{name}");
            assert_eq!(tally.premise_count(NAME), 2, "{name}");
        }
    }

    /// Each edit leaves entry 32 whole.
    #[test]
    fn a_run_s_entry_passes_by_its_task_s_first_entry_alone() {
        assert_eq!(Fixture::of_runs().run_judged(), (2, Vec::new()));
        let edits: [(&str, Edit); 15] = [
            ("no cause", |f| f.cites(31, Cause::Unrecorded)),
            ("a legacy root", |f| f.cites(31, Cause::Legacy)),
            ("the entry itself", |f| f.cites(31, by(31))),
            ("the task's event", |f| f.cites(31, by_event(1))),
            ("another task's first entry", |f| f.cites(31, by(12))),
            ("an absent entry", |f| f.cites(31, by(99))),
            ("a receipt that cites the event", |f| {
                f.cites(21, by_event(1));
                f.cites(31, by(21));
            }),
            ("a second bind entry behind the first", |f| {
                f.entry(13, 1, "bind", by(11), Vec::new(), Some(Outcome::Completed));
                f.cites(31, by(13));
            }),
            ("a second bind entry of the task's event", |f| {
                f.entry(13, 1, "bind", by_event(1), vec![], Some(Outcome::Completed));
                f.cites(31, by(13));
            }),
            ("a first entry of another task", |f| {
                f.traced(11, |e| e.task = task(2));
            }),
            ("no first entry from the commit", |f| {
                f.paths.firsts.remove(&task(1));
            }),
            ("an absent input", |f| {
                f.traced(31, |e| e.inputs = vec![by_key(99)]);
            }),
            ("an event of another task", |f| f.bound(1, Some(2))),
            ("a receipt label with no outcome", |f| {
                f.entry(31, 1, "receipt", Cause::Unrecorded, Vec::new(), None);
            }),
            ("an outcome under a run's label", |f| {
                let cause = Cause::Unrecorded;
                f.entry(31, 1, "fault", cause, Vec::new(), Some(failure()));
            }),
        ];
        for (name, edit) in edits {
            let mut fixture = Fixture::of_runs();
            edit(&mut fixture);
            let rejected = vec![Concern::Key(by_key(31))];
            assert_eq!(fixture.run_judged(), (2, rejected), "{name}");
        }
    }

    #[test]
    fn an_outcome_s_entry_and_an_unmapped_task_s_entry_stay_outside_the_rule_of_a_run() {
        let mut fixture = Fixture::of_runs();
        for n in [22, 31] {
            fixture.cites(n, Cause::Unrecorded);
        }
        fixture.paths.starts.remove(&task(1));
        assert_eq!(fixture.run_judged(), (1, Vec::new()));
    }

    /// Each row leaves the effect entry of operation 2 whole. The first row rejects nothing.
    #[test]
    fn an_operation_passes_by_an_effect_entry_of_its_task_that_names_it_in_every_state() {
        use OperationState::{Confirmed, Dispatched, Failed, Intended, Unknown};
        let edits: [(&str, Edit); 7] = [
            ("an entry between two keys", |f| {
                f.traced(41, |e| {
                    e.inputs = [ops(2), ops(1), vec![by_key(11)]].concat()
                })
            }),
            ("no entry", |f| f.unwrite(41)),
            ("no input", |f| f.traced(41, |e| e.inputs.clear())),
            ("another input", |f| f.traced(41, |e| e.inputs = ops(2))),
            ("another task", |f| f.traced(41, |e| e.task = task(2))),
            ("another label", |f| {
                f.traced(41, |e| e.kind = TraceKind::new("send").expect("a label"));
            }),
            ("a later task", |f| f.operation(1, |o| o.task = task(2))),
        ];
        for (nth, (name, edit)) in edits.into_iter().enumerate() {
            for state in [Intended, Dispatched, Unknown, Confirmed, Failed] {
                let mut fixture = Fixture::new();
                fixture.entry(41, 1, "effect", by(11), ops(1), None);
                fixture.entry(42, 2, "effect", by(12), ops(2), None);
                fixture.operation(1, |held| held.state = state);
                edit(&mut fixture);
                let tally = effect_entries(&fixture.snapshot(), &fixture.paths);
                let held = tally.violations.iter();
                let held = held.map(|held| (held.function, held.clause, held.concern.clone()));
                let at = Concern::Key(ops(1).remove(0));
                let want = (nth > 0).then_some((EFFECT, "I11.W8", at));
                assert!(held.eq(want), "{name}, {state:?}: {:?}", tally.violations);
                assert_eq!(tally.premise_count(EFFECT), 2, "{name}, {state:?}");
            }
        }
        let mut fixture = Fixture::new();
        for (unmapped, judged) in [(task(1), &[2][..]), (task(2), &[])] {
            fixture.paths.starts.remove(&unmapped);
            let tally = effect_entries(&fixture.snapshot(), &fixture.paths);
            let held: Vec<_> = tally.violations.iter().map(|held| &held.concern).collect();
            let want: Vec<_> = judged
                .iter()
                .flat_map(|&n| ops(n))
                .map(Concern::Key)
                .collect();
            assert_eq!(held, want.iter().collect::<Vec<_>>(), "{unmapped:?}");
            assert_eq!(tally.premise_count(EFFECT), judged.len() as u64);
        }
    }

    /// Operation 1 has separate receipt and error obligations; failed entry 23 stands for its error.
    #[test]
    fn a_receipt_and_an_error_of_one_operation_are_judged_apart() {
        let mut fixture = Fixture::new();
        fixture.paths.open.insert(operation_id(1));
        let by = Cause::By(Key::TraceEntry(entry_id(11)));
        fixture.entry(23, 1, "send", by, ops(1), Some(failure()));
        let tally = fixture.judged();
        assert_eq!((found(&tally), tally.premise_count(NAME)), (Vec::new(), 3));
        fixture.unwrite(21);
        let tally = fixture.judged();
        let receipt = Concern::Key(Key::Operation(operation_id(1)));
        assert_eq!(found(&tally), [("I11.W5", receipt)]);
        assert_eq!(tally.premise_count(NAME), 3);
    }

    /// Failed send entry 22 satisfies `I11.W6` for operation 2 in state `Unknown` in `open`.
    #[test]
    fn an_attempt_left_open_is_one_error_once_it_leaves_dispatched() {
        let mut fixture = Fixture::new();
        fixture.paths.open.insert(operation_id(2));
        let tally = fixture.judged();
        assert_eq!((found(&tally), tally.premise_count(NAME)), (Vec::new(), 2));
        let mut fixture = Fixture::new();
        fixture.traced(21, |entry| entry.outcome = None);
        let tally = fixture.judged();
        assert_eq!((found(&tally), tally.premise_count(NAME)), (Vec::new(), 2));
        for (state, open) in [
            (OperationState::Dispatched, true),
            (OperationState::Intended, false),
        ] {
            let mut fixture = Fixture::new();
            fixture.unwrite(22);
            fixture.operation(2, |held| held.state = state);
            if open {
                fixture.paths.open.insert(operation_id(2));
            }
            let tally = fixture.judged();
            assert_eq!(
                (found(&tally), tally.premise_count(NAME)),
                (Vec::new(), 1),
                "{state:?}"
            );
        }
    }
}
