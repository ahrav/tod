//! `fact_paths` checks invariant 11 for one snapshot. It derives receipt and error facts from the snapshot's
//! operations and `Paths::open`, finds the trace entries that stand for each fact, and walks each such entry's
//! causal path with the core's `causal_root`.

use std::collections::{BTreeMap, BTreeSet};

use tod_core::predicates::{Concern, Root, Snapshot, Tally, Violation, causal_root};
use tod_core::records::{EventId, Key, OperationId, OperationState, Outcome, TaskId, TraceEntry};

pub const NAME: &str = "fact_paths";

/// `Paths` supplies the expected causal roots and the operation IDs used to classify errors.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paths {
    /// The event at which each entry's path must end, keyed by the entry's task.
    pub starts: BTreeMap<TaskId, EventId>,
    /// The attempts left open. `fact_paths` uses `open` and the snapshot's operations to derive error facts.
    pub open: BTreeSet<OperationId>,
}

fn failed(entry: &TraceEntry) -> bool {
    matches!(entry.outcome, Some(Outcome::Failed { .. }))
}

/// Each operation with a receipt contributes one receipt fact. Each operation that is `Failed` or `Unknown`, or
/// that stands in `paths.open` outside `Dispatched`, contributes one error fact. A fact with no standing entry
/// fails `I11.W5` for a receipt or `I11.W6` for an error at the operation's key. A standing entry fails `I11.W7`
/// at its own key when `causal_root` returns an error, when the root differs from the event in `paths.starts`
/// for the entry's task, or when `paths.starts` lacks that task. The premise counts the facts.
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
        let root = paths
            .starts
            .get(&task)
            .map(|event| Root::Record(Key::Event(*event)));
        if root.is_none() || causal_root(after, entry).ok() != root {
            let concern = Concern::Key(Key::TraceEntry(entry));
            violations.push(Violation::new(NAME, "I11.W7", concern));
        }
    }
    Tally::new(violations, BTreeMap::from([(NAME, facts)]), BTreeMap::new())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use tod_core::ports::record_store::{Record, Versioned};
    use tod_core::predicates::{Concern, Snapshot, Tally};
    use tod_core::records::{
        Cause, CompartmentId, ContentHash, Cost, DeliveryId, DeliveryKey, DestinationId,
        EffectKind, Event, EventId, EventKind, FaultClass, FaultCode, Key, Operation, OperationId,
        OperationState, Outcome, PayloadRef, Receipt, RunId, ScopeId, Serves, SourceId, Task,
        TaskId, Timestamp, TraceEntry, TraceId, TraceKind,
    };

    use super::{NAME, Paths, fact_paths};

    const AT: Timestamp = Timestamp::from_millis(1_000_000);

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
            if let Some(Record::Operation(held)) = self.records.get_mut(&key) {
                change(held);
            }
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
            if let Some(Record::TraceEntry(held)) = self.records.get_mut(&key) {
                change(held);
            }
        }

        fn unwrite(&mut self, n: u128) {
            self.records.remove(&Key::TraceEntry(entry_id(n)));
        }

        fn judged(&self) -> Tally {
            let held = self
                .records
                .values()
                .map(|record| Versioned::new(record.clone(), 1));
            fact_paths(
                &Snapshot::new(AT, held, Vec::new(), Vec::new()),
                &self.paths,
            )
        }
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
        let edits: [(&str, Edit, &str, Concern); 17] = [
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
        ];
        for (name, edit, clause, concern) in edits {
            let mut fixture = Fixture::new();
            edit(&mut fixture);
            assert_eq!(found(&fixture.judged()), [(clause, concern)], "{name}");
        }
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
