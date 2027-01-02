use std::collections::{BTreeMap, BTreeSet};

use crate::engine::{Point, STORE_START, evaluate, planted};
use crate::facts::Paths;
use crate::faults::Profile;
use crate::plan_tasks::{Shape, TaskPlan, delivery, destination, request, source};
use crate::plan_waits::{Rows, Waits};
use crate::ports::{SlotId, Uncaused, Verb};
use crate::report::{Case, Failure, FailureId, Oracle, Report, Word};
use crate::roles::step_verb;
use crate::scenarios::tasks::{I2_SHAPE, captured, run_shape, scenario};
use crate::scenarios::waits::I11_SHAPE;
use crate::slot::Mark;
use crate::world::{Fixture, FixtureSource, World};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot, SourceLog};
use tod_core::records::{
    CancelRule, CorrelationId, DeliveryKey, EventId, EventKind, EventStatus, FencingToken, Key,
    OperationState, Receipt, TaskId, TaskState, Timestamp, TraceId, Trigger, WaitState, WorkerId,
};
use tod_core::trace::TraceLabel;
use tod_core::verbs::{HealthState, IntakeHealth, Lease, Step, StepEnd, WaitRequest};
use tod_kernel::Kernel;

pub const ALL_WORDS: &str = "acceptance::p10::every_word_at_once_passes_the_whole_oracle";
const EDITED: &str = "acceptance::p10::each_edited_value_is_rejected_by_exactly_its_clause";
pub const NO_CAUSE: &str = "sim::i11::a_writer_that_records_no_cause_is_rejected";
pub const NO_OUTCOME_CAUSE: &str =
    "sim::i11::a_writer_that_records_no_cause_of_an_outcome_is_rejected";

/// The intake-health probe gives `i5_e` a judged answer to evaluate.
pub const ALL_WORDS_SHAPE: Shape = Shape {
    probe: true,
    waits: Waits {
        rows: Rows::Mixed,
        ahead: false,
        early_first: true,
    },
    profile: Profile {
        episodes: &[1, 2, 3, 4],
        drawn_crashes: true,
        all_words: true,
    },
    ..I2_SHAPE
};

/// Failure reports use each case's exact name in both replay commands.
pub const CASES: [Case; 4] = [
    Case {
        name: ALL_WORDS,
        invariant: 0,
        run: all_words,
    },
    Case {
        name: EDITED,
        invariant: 0,
        run: edited_values,
    },
    Case {
        name: NO_CAUSE,
        invariant: 11,
        run: no_cause_control,
    },
    Case {
        name: NO_OUTCOME_CAUSE,
        invariant: 11,
        run: no_outcome_cause_control,
    },
];

/// The control verifies that the oracle rejects a writer that records no cause under clause `I11.W2`, at the
/// run's first intent.
fn no_cause_control(seed: u64, _: Oracle) -> Report {
    control(NO_CAUSE, Uncaused::Every, "I11.W2", seed)
}

/// The control verifies that the oracle rejects a writer that records no cause on the entries of an outcome
/// under clause `I11.W7`. Each intent ahead of that outcome has its entry with a whole path.
fn no_outcome_cause_control(seed: u64, _: Oracle) -> Report {
    control(NO_OUTCOME_CAUSE, Uncaused::Outcomes, "I11.W7", seed)
}

fn control(name: &'static str, of: Uncaused, clause: &str, seed: u64) -> Report {
    let report = captured(name, seed, || {
        let plan = TaskPlan::new(&I11_SHAPE, name, seed);
        planted(scenario(&plan, &I11_SHAPE), name, seed, of)
    });
    turned(report, clause)
}

fn turned(mut report: Report, expected: &str) -> Report {
    match report.failure.as_ref().map(|failure| &failure.id) {
        Some(FailureId::Clause(clause)) if clause == expected => report.failure = None,
        None => {
            report.failure = Some(Failure {
                id: FailureId::Clause("plant.unrejected".into()),
                detail: format!(
                    "the planted run passed: the oracle rejected no entry by {expected}"
                ),
            });
        }
        Some(_) => {}
    }
    report
}

fn all_words(seed: u64, oracle: Oracle) -> Report {
    covered(&ALL_WORDS_SHAPE, seed, oracle)
}

/// `covered` checks coverage when `run_shape` passes with `Oracle::On`. A failed check sets the report's
/// failure ID to `acceptance.coverage`.
fn covered(shape: &Shape, seed: u64, oracle: Oracle) -> Report {
    let mut report = run_shape(shape, ALL_WORDS, seed, oracle);
    if report.failure.is_none() && oracle == Oracle::On {
        check_coverage(&mut report);
    }
    report
}

fn check_coverage(report: &mut Report) {
    let held = [
        "i1_a",
        "i1_b",
        "i1_c",
        "i6_c",
        "i2_a",
        "i5_e",
        "commit_step",
        "registration",
        "end_intake",
        "end_operations",
        "end_work",
        "fact_paths",
        "effect_entries",
    ];
    let evaluated = ["i3_a", "i3_c", "i3_d", "i6_h", "end_waits", "run_paths"];
    let count = |name: &&str| report.premises.get(*name).copied();
    let missing: Vec<_> = held
        .iter()
        .filter(|name| count(name).unwrap_or(0) == 0)
        .collect();
    let unjudged: Vec<_> = evaluated
        .iter()
        .filter(|name| count(name).is_none())
        .collect();
    let required = [
        Word::Crash,
        Word::Duplicate,
        Word::Reorder,
        Word::Delay,
        Word::Skew,
    ]
    .into();
    if !missing.is_empty() || !unjudged.is_empty() || report.enabled_words != required {
        report.failure = Some(Failure {
            id: FailureId::Clause("acceptance.coverage".into()),
            detail: format!(
                "no premise: {missing:?}; never evaluated: {unjudged:?}; enabled words: {:?}, expected {required:?}",
                report.enabled_words
            ),
        });
    }
}

/// A store after a few verbs of the reference kernel, with the snapshots the edits start from.
struct Base {
    /// Two pushes stored and acknowledged, the task bound and claimed, the completion pending.
    claimed: Snapshot,
    /// `claimed` with an `Open` wait of another correlation id, which no completion settles.
    open: Snapshot,
    /// `open` with the completion's wait registered, born `Completed`, and an intent stored.
    settled: Snapshot,
    stepped: Snapshot,
    step: Verb,
    lease: Lease,
    task: TaskId,
    completion: CorrelationId,
    other: CorrelationId,
}

fn base() -> Base {
    let fixture = Fixture {
        sources: vec![FixtureSource {
            source: source(),
            stale_after_ms: 60_000,
        }],
        destinations: vec![destination(0)],
        subjects: 1,
        ladders: Vec::new(),
        links: 0,
    };
    let world = World::new(1, STORE_START, fixture);
    let id = |n| CorrelationId::mint(STORE_START, n).expect("an id");
    let (completion, other) = (id(7), id(8));
    let kind = |text| EventKind::new(text).expect("a label");
    let key = |text| DeliveryKey::new(text).expect("a key");
    let first = delivery(0, 0).key().clone();
    world.push(
        0,
        Arrival::new(
            first,
            kind("request"),
            vec![world.subject(0)],
            b"a".to_vec(),
        ),
    );
    let done = Arrival::new(key("c"), kind("completion"), Vec::new(), b"c".to_vec());
    world.push(0, done.with_correlation_id(completion));
    let worker = WorkerId::mint(STORE_START, 3).expect("an id");
    let kernel = Kernel::new(world.host().ports(), worker);
    kernel.intake(&source(), 8).expect("an intake");
    let events = world.snapshot();
    let request_event = events
        .events()
        .find(|event| event.delivery_id == delivery(0, 0));
    let request_event = request_event.expect("the request event").id;
    let task = kernel.bind(request_event).expect("a bind").expect("a task");
    let lease = kernel.claim(task).expect("a claim");
    let claimed = world.snapshot();
    let deadline = Timestamp::from_millis(world.store_time().as_millis() + 5_000);
    let wait = |id| WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask);
    kernel
        .register_wait(&lease, wait(other))
        .expect("an open wait");
    let open = world.snapshot();
    kernel
        .register_wait(&lease, wait(completion))
        .expect("a completed wait");
    kernel
        .request_effect(&lease, request(0, b"x".to_vec()))
        .expect("an intent");
    let settled = world.snapshot();
    let step = Step::new(
        vec![request_event],
        vec![wait(other)],
        Vec::new(),
        StepEnd::Continue,
    );
    let verb = step_verb(&step);
    kernel
        .commit_step(&lease, step)
        .expect("a step naming the stored wait");
    Base {
        claimed,
        open,
        settled,
        stepped: world.snapshot(),
        step: verb,
        lease,
        task,
        completion,
        other,
    }
}

/// `snapshot` with `change` applied to its records and its source logs.
fn edited(
    snapshot: &Snapshot,
    change: impl FnOnce(&mut BTreeMap<Key, Versioned>, &mut Vec<SourceLog>),
) -> Snapshot {
    let mut records = snapshot.records().clone();
    let mut sources: Vec<SourceLog> = snapshot.sources().values().cloned().collect();
    change(&mut records, &mut sources);
    let destinations = snapshot.destinations().values().cloned();
    Snapshot::new(snapshot.at(), records.into_values(), sources, destinations)
}

/// The record under `key` put again with `change` and its version raised by one.
fn put(records: &mut BTreeMap<Key, Versioned>, key: &Key, change: impl FnOnce(&mut Record)) {
    let held = records.get(key).expect("the record");
    let (mut record, version) = (held.record().clone(), held.version());
    change(&mut record);
    records.insert(key.clone(), Versioned::new(record, version + 1));
}

/// One edit of a clean value for each of the ten predicate functions, the four end conditions, the two call rules
/// and the two rules of `facts.rs`, each passed through the engine's
/// evaluation entry. Each is rejected with exactly its
/// clause, and the failure text holds the seed, the words, the clause and both replay commands.
fn edited_values(seed: u64, _: Oracle) -> Report {
    judged(seed, evaluate)
}

/// Runs the edited-value case's body with `evaluate` as its evaluation entry, under the engine's panic
/// capture. A panic in the setup, in an edit or in an evaluation returns a failed report of this case at
/// `seed` with the failure id `panic` and the payload's text. The case returns on the first `check_edit`
/// failure, with the id `acceptance.edit` and an empty word set.
fn judged(seed: u64, evaluate: impl Fn(&mut Report, u64, &Point<'_>) -> bool) -> Report {
    judged_from(seed, base, evaluate)
}

fn judged_from(
    seed: u64,
    setup: impl FnOnce() -> Base,
    evaluate: impl Fn(&mut Report, u64, &Point<'_>) -> bool,
) -> Report {
    captured(EDITED, seed, || judge_edits(seed, setup(), evaluate))
}

fn judge_edits(
    seed: u64,
    b: Base,
    evaluate: impl Fn(&mut Report, u64, &Point<'_>) -> bool,
) -> Report {
    let path = EDITED;
    let (task, lease) = (b.task, b.lease.clone());
    let event = |snapshot: &Snapshot, correlated: bool| {
        let mut events = snapshot
            .events()
            .filter(|event| event.correlation_id.is_some() == correlated);
        Key::Event(events.next().expect("the event").id)
    };
    let first = event(&b.claimed, false);
    let done = event(&b.claimed, true);
    let no_event = edited(&b.claimed, |records, _| {
        records.remove(&first);
    });
    let acked = edited(&b.claimed, |_, sources| {
        sources[0].acked = sources[0].stored + 1
    });
    let twice = edited(&b.claimed, |records, _| {
        let Record::Event(mut second) = records[&first].record().clone() else {
            panic!("an event")
        };
        second.id = EventId::mint(STORE_START, 9).expect("an id");
        let key = Key::Event(second.id);
        let held = records.insert(key, Versioned::new(Record::Event(second), 1));
        assert!(held.is_none(), "the second event under a key of its own");
    });
    let handled = edited(&b.claimed, |records, _| {
        put(records, &done, |record| {
            if let Record::Event(event) = record {
                event.status = EventStatus::Handled;
            }
        });
    });
    let completed = Key::Wait(b.completion);
    let rewritten = edited(&b.settled, |records, _| put(records, &completed, |_| {}));
    let early_timeout = edited(&b.open, |records, _| {
        put(records, &Key::Wait(b.other), |record| {
            if let Record::Wait(wait) = record {
                wait.state = WaitState::TimedOut;
            }
        });
    });
    let cancelled = edited(&b.claimed, |records, _| {
        put(records, &Key::Task(task), |record| {
            if let Record::Task(held) = record {
                held.state = TaskState::Cancelled;
            }
        });
    });
    let bumped = edited(&b.claimed, |records, _| put(records, &first, |_| {}));
    let unpushed = edited(&b.claimed, |_, sources| {
        sources[0]
            .pushed
            .push(DeliveryKey::new("late").expect("a key"));
    });
    let confirmed = edited(&b.settled, |records, _| {
        records.remove(&Key::Wait(b.other));
        let operation = records
            .keys()
            .find(|key| matches!(key, Key::Operation(_)))
            .cloned();
        put(records, &operation.expect("the intent"), |record| {
            if let Record::Operation(held) = record {
                held.state = OperationState::Confirmed;
                held.receipt = Some(Receipt::new("r").expect("a receipt"));
            }
        });
    });
    let opened = edited(&b.claimed, |records, _| {
        let open = b.open.records()[&Key::Wait(b.other)].record().clone();
        let Record::Wait(mut wait) = open else {
            panic!("a wait")
        };
        wait.correlation_id = b.completion;
        records.insert(
            Key::Wait(b.completion),
            Versioned::new(Record::Wait(wait), 1),
        );
    });
    let rehomed = edited(&b.settled, |records, _| {
        let operation = records
            .keys()
            .find(|key| matches!(key, Key::Operation(_)))
            .cloned();
        put(records, &operation.expect("the intent"), |record| {
            if let Record::Operation(held) = record {
                held.destination = destination(1);
            }
        });
    });
    let passed_over = edited(&b.claimed, |records, _| {
        let entry = records.values().find_map(|held| match held.record() {
            Record::TraceEntry(entry) => Some(entry.clone()),
            _ => None,
        });
        let mut entry = entry.expect("the task's first entry, which cites the request event");
        entry.id = TraceId::mint(STORE_START, 9).expect("an id");
        entry.kind = TraceLabel::Checkpoint.kind();
        entry.outcome = None;
        let key = Key::TraceEntry(entry.id);
        let held = records.insert(key, Versioned::new(Record::TraceEntry(entry), 1));
        assert!(held.is_none(), "the run's entry under a key of its own");
    });
    let unnamed = edited(&b.settled, |records, _| {
        let effect = |held: &Versioned| match held.record() {
            Record::TraceEntry(entry) => entry.kind.as_str() == "effect",
            _ => false,
        };
        let held = records.len();
        records.retain(|_, held| !effect(held));
        assert!(records.len() + 1 == held, "the one entry of the intent");
    });
    let Key::Event(start) = &first else {
        panic!("an event")
    };
    let first_entry = b.claimed.trace_entries().next().expect("a first entry");
    let started = Paths {
        starts: BTreeMap::from([(task, *start)]),
        firsts: BTreeMap::from([(task, first_entry.id)]),
        ..Paths::default()
    };
    let none = ExpectedWork::new(Vec::new());
    let planned = ExpectedWork::new(vec![PlannedTask::new(
        vec![Row::new(delivery(0, 0), RowKind::Effect(destination(0)))],
        false,
    )]);
    let mark = |verb| Mark {
        slot: SlotId(0),
        verb,
        lease: Some(lease.clone()),
    };
    let step = mark(b.step);
    let registration = mark(Verb::RegisterWait(b.completion));
    let pending = edited(&b.stepped, |records, _| {
        let held = &records[&first];
        let Record::Event(mut event) = held.record().clone() else {
            panic!("an event")
        };
        event.status = EventStatus::Pending;
        records.insert(first, Versioned::new(Record::Event(event), held.version()));
    });
    let mut control = Report::new(path, seed);
    let paths = Paths::default();
    evaluate(
        &mut control,
        1,
        &Point::Change {
            before: None,
            after: &b.stepped,
            fence: None,
            step: Some(&step),
            registration: None,
            paths: None,
        },
    );
    if control.failure.is_some() {
        return control;
    }
    let quiet = IntakeHealth::new(HealthState::Quiet, tod_core::records::Position::START, 0);
    let stale = FencingToken::new(lease.token.get() + 1).expect("a token");
    let alpha = source();
    let change = |before, after| Point::Change {
        before,
        after,
        fence: None,
        step: None,
        registration: None,
        paths: None,
    };
    let edits: Vec<(&str, &str, Point<'_>)> = vec![
        ("i1_a", "I1.a", change(None, &no_event)),
        ("i1_b", "I1.b", change(None, &acked)),
        ("i1_c", "I1.c", change(None, &twice)),
        ("i3_a", "I3.a", change(None, &handled)),
        (
            "i5_e",
            "I5.e",
            Point::Probe {
                at: &b.claimed,
                source: &alpha,
                answer: &quiet,
            },
        ),
        ("i3_c", "I3.c", change(Some(&b.settled), &rewritten)),
        ("i3_d", "I3.d", change(Some(&b.open), &early_timeout)),
        ("i6_h", "I6.h", change(Some(&b.claimed), &cancelled)),
        ("i2_a", "I2.a", change(Some(&b.settled), &rehomed)),
        (
            "i6_c",
            "I6.c, I6.d",
            Point::Change {
                before: Some(&b.claimed),
                after: &bumped,
                fence: Some((task, stale)),
                step: None,
                registration: None,
                paths: None,
            },
        ),
        (
            "end_intake",
            "end_intake(I1.e)",
            Point::End {
                last: &unpushed,
                expected: &none,
            },
        ),
        (
            "end_operations",
            "end_operations(I2.e)",
            Point::End {
                last: &confirmed,
                expected: &none,
            },
        ),
        (
            "end_waits",
            "end_waits(end_waits)",
            Point::End {
                last: &b.open,
                expected: &none,
            },
        ),
        (
            "end_work",
            "end_work(I6.i)",
            Point::End {
                last: &b.claimed,
                expected: &planned,
            },
        ),
        (
            "commit_step",
            "I1.f",
            Point::Change {
                before: None,
                after: &pending,
                fence: None,
                step: Some(&step),
                registration: None,
                paths: None,
            },
        ),
        (
            "registration",
            "I3.b",
            Point::Change {
                before: None,
                after: &opened,
                fence: None,
                step: None,
                registration: Some((&registration, &b.claimed)),
                paths: None,
            },
        ),
        (
            "fact_paths",
            "I11.W5",
            Point::Change {
                before: None,
                after: &confirmed,
                fence: None,
                step: None,
                registration: None,
                paths: Some(&paths),
            },
        ),
        (
            "run_paths",
            "I11.W2",
            Point::Change {
                before: None,
                after: &passed_over,
                fence: None,
                step: None,
                registration: None,
                paths: Some(&started),
            },
        ),
        (
            "effect_entries",
            "I11.W8",
            Point::Change {
                before: None,
                after: &unnamed,
                fence: None,
                step: None,
                registration: None,
                paths: Some(&started),
            },
        ),
    ];
    for (function, clause, point) in &edits {
        let mut report = Report::new(path, seed);
        report.words = [Word::Crash, Word::Delay].into();
        evaluate(&mut report, 1, point);
        check_edit(&mut report, function, clause);
        if report.failure.is_some() {
            report.words.clear();
            return report;
        }
        *control.witnesses.entry("edits.rejected").or_default() += 1;
    }
    control
}

/// Holds the failure text of an edit's report to the edit's clause: its id, its header, the seed, the scratch
/// words and both replay commands. Each violation row, `  <function> <clause>: <state>` at two spaces, names
/// the pair of `function` and the clause, and the rows differ from one another: one row, and two for the
/// `end_intake` edit. Every other line that starts with white space fails the edit, apart from a decision
/// line, which starts with `  #`.
fn check_edit(report: &mut Report, function: &str, clause: &str) {
    let (seed, path) = (report.seed, report.case);
    let text = report.failure_text().unwrap_or_default();
    let id = report
        .failure
        .as_ref()
        .map(|failure| failure.id.to_string());
    let bare = clause
        .split_once('(')
        .map_or(clause, |(_, rest)| rest.trim_end_matches(')'));
    let rows = usize::from(clause.starts_with("end_intake")) + 1;
    fn pair(line: &str) -> Option<(&str, &str)> {
        let (token, rest) = line.strip_prefix("  ")?.split_once(' ')?;
        Some((token, rest.split_once(": ")?.0))
    }
    let lines = text
        .lines()
        .filter(|line| line.starts_with(char::is_whitespace) && !line.starts_with("  #"));
    let (named, others): (Vec<&str>, Vec<&str>) =
        lines.partition(|line| pair(line) == Some((function, bare)));
    let distinct: BTreeSet<&str> = named.iter().copied().collect();
    let replays = [
        format!("replay: TOD_SEED={seed} cargo test -p tod-sim -- {path} --exact"),
        format!(
            "replay: cargo run --release --locked --bin tod-sim -- --seed {seed} --case {path}"
        ),
    ];
    let holds = text.contains(&format!("failed at seed {seed}"))
        && text.contains(&format!("failure: {clause}: "))
        && named.len() == rows
        && distinct.len() == rows
        && text.contains("words: crash,delay")
        && replays.iter().all(|replay| text.contains(replay));
    if id.as_deref() != Some(clause) || !others.is_empty() || !holds {
        report.failure = Some(Failure {
            id: FailureId::Clause("acceptance.edit".into()),
            detail: format!(
                "expected {clause}: got {id:?}, {} of {rows} rows of {function}, other lines {others:?}; oracle detail: {}",
                distinct.len(),
                report
                    .failure
                    .as_ref()
                    .map_or("no failure", |failure| failure.detail.as_str())
            ),
        });
    } else {
        report.failure = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::run_case;

    #[test]
    fn missing_premises_return_a_failed_report() {
        let clean = all_words(19, Oracle::On);
        assert!(clean.failure.is_none(), "{}", clean.line());
        for name in ["end_work", "end_waits", "i5_e", "registration"] {
            let mut report = clean.clone();
            if name == "end_work" || name == "registration" {
                report.premises.insert(name, 0);
            } else {
                report.premises.remove(name);
            }
            check_coverage(&mut report);
            check_failure(&report, name);
            assert_eq!(report.trace, clean.trace);
        }
        let covered = |name: &'static str, count: Option<u64>| {
            let mut report = clean.clone();
            match count {
                Some(count) => report.premises.insert(name, count),
                None => report.premises.remove(name),
            };
            check_coverage(&mut report);
            report.failure_text()
        };
        let held = [
            "i1_a",
            "i1_b",
            "i1_c",
            "i6_c",
            "i2_a",
            "i5_e",
            "commit_step",
            "end_intake",
            "end_operations",
            "end_work",
            "fact_paths",
            "effect_entries",
        ];
        for name in held {
            for count in [Some(0), None] {
                let text = covered(name, count).unwrap_or_default();
                let missing = format!("acceptance.coverage: no premise: [\"{name}\"];");
                assert!(text.contains(&missing), "{name}, {count:?}: {text}");
            }
        }
        for name in ["i3_a", "i3_c", "i3_d", "i6_h", "end_waits", "run_paths"] {
            let text = covered(name, None).unwrap_or_default();
            let unjudged = format!("no premise: []; never evaluated: [\"{name}\"];");
            assert!(text.contains(&unjudged), "{name}: {text}");
            assert_eq!(covered(name, Some(0)), None, "{name}: evaluated");
        }
    }

    #[test]
    fn a_cohort_only_profile_fails_even_when_premises_hold() {
        let probing = Shape {
            profile: Profile {
                all_words: false,
                ..ALL_WORDS_SHAPE.profile
            },
            ..ALL_WORDS_SHAPE
        };
        let mut report = run_shape(&probing, ALL_WORDS, 1, Oracle::On);
        assert!(report.failure.is_none());
        assert_eq!(report.enabled_words, [Word::Crash, Word::Reorder].into());
        check_coverage(&mut report);
        let text = report.failure_text().expect("missing enabled words");
        let premises_held = "no premise: []; never evaluated: []; enabled words:";
        assert!(text.contains(premises_held), "{text}");
    }

    #[test]
    fn the_planted_case_passes_exactly_where_its_run_failed_by_its_clause() {
        let mut clean = Report::new(NO_CAUSE, 3);
        clean.enabled_words = [Word::Crash, Word::Delay].into();
        clean.words = [Word::Crash].into();
        clean.witnesses.insert("row9", 1);
        clean.premises.insert("fact_paths", 4);
        clean.accepted.insert("claim", 2);
        (clean.fault_calls, clean.liveness_calls) = (5, 6);
        clean.trace.push(crate::report::Decision {
            kind: 1,
            slot: 0,
            call: 2,
            value: 3,
        });
        let failed = |id: FailureId| {
            let mut report = clean.clone();
            report.failure = Some(Failure {
                id,
                detail: "a hand-built failure".into(),
            });
            report
        };
        let clause = |id: &str| FailureId::Clause(id.into());
        for (own, other) in [("I11.W2", "I11.W7"), ("I11.W7", "I11.W2")] {
            let turned = |report: Report| turned(report, own);
            assert_eq!(turned(failed(clause(own))), clean);
            let mut passed = turned(clean.clone());
            let id = passed.failure.take().map(|failure| failure.id);
            assert_eq!(id, Some(clause("plant.unrejected")));
            assert_eq!(passed, clean);
            let end = FailureId::End {
                name: "end_work".into(),
                clauses: vec!["I6.i".into()],
            };
            let others = [
                clause(other),
                clause("I6.c"),
                clause("I11.W5"),
                clause("I11.W6"),
                clause("I11.W8"),
                FailureId::Panic,
                FailureId::LivenessBound,
                end,
            ];
            for id in others {
                assert_eq!(turned(failed(id.clone())), failed(id.clone()), "{id:?}");
            }
        }
    }

    /// The run with no cause at all stops at its first intent, ahead of any receipt or error. The run with no
    /// cause on an outcome's entries judges its intents and the entries of its runs, and stops at an outcome.
    #[test]
    fn each_planted_run_fails_by_its_clause_and_its_control_clears_that_failure_alone() {
        type Control = fn(u64, Oracle) -> Report;
        let controls: [(&'static str, Uncaused, &str, bool, Control); 2] = [
            (NO_CAUSE, Uncaused::Every, "I11.W2", false, no_cause_control),
            (
                NO_OUTCOME_CAUSE,
                Uncaused::Outcomes,
                "I11.W7",
                true,
                no_outcome_cause_control,
            ),
        ];
        for (name, of, clause, at_outcome, control) in controls {
            let plan = TaskPlan::new(&I11_SHAPE, name, 0);
            let mut raw = planted(scenario(&plan, &I11_SHAPE), name, 0, of);
            let failure = raw.failure.take().map(|failure| failure.id);
            assert_eq!(failure, Some(FailureId::Clause(clause.into())));
            let judged = |rule: &str| raw.premises.get(rule).is_some_and(|count| *count > 0);
            assert!(judged("run_paths") && judged("effect_entries"), "{name}");
            assert_eq!(judged("fact_paths"), at_outcome, "{name}");
            for oracle in [Oracle::On, Oracle::Off] {
                assert_eq!(control(0, oracle), raw, "{name}, {oracle:?}");
            }
        }
    }

    #[test]
    fn an_unrejected_edit_returns_a_failed_report() {
        let mut report = Report::new(EDITED, 19);
        check_edit(&mut report, "commit_step", "I1.f");
        check_failure(&report, "I1.f");
    }

    fn failure_id(report: &Report) -> Option<String> {
        let failure = report.failure.as_ref();
        failure.map(|failure| failure.id.to_string())
    }

    #[test]
    fn an_entry_that_rejects_nothing_fails_the_case_at_its_first_edit() {
        let report = judged(19, |_, _, _| false);
        assert_eq!((report.case, report.seed), (EDITED, 19));
        assert_eq!(failure_id(&report).as_deref(), Some("acceptance.edit"));
        check_failure(&report, "failure: acceptance.edit: expected I1.a: got None");
        assert!(!report.witnesses.contains_key("edits.rejected"));
    }

    /// Returning `false` at `Point::Probe` makes `I5.e` the first edit to fail.
    #[test]
    fn a_failed_edit_report_holds_no_fault_word() {
        let report = judged(19, |report, ordinal, point| {
            !matches!(point, Point::Probe { .. }) && evaluate(report, ordinal, point)
        });
        assert_eq!(failure_id(&report).as_deref(), Some("acceptance.edit"));
        check_failure(&report, "failure: acceptance.edit: expected I5.e: got None");
        assert!(report.words.is_empty(), "{:?}", report.words);
        let line = report.line();
        assert!(
            line.contains(" words=none verdict=fail:acceptance.edit "),
            "{line}"
        );
        let text = report.failure_text().expect("a failed edit");
        assert!(text.contains("\nwords: none\n"), "{text}");
        assert_eq!(judged(19, evaluate).failure, None);
    }

    #[test]
    fn a_run_short_of_the_coverage_fails_through_the_case_body() {
        let plain = run_shape(&I2_SHAPE, ALL_WORDS, 19, Oracle::On);
        assert_eq!(plain.failure, None, "{}", plain.line());
        let report = covered(&I2_SHAPE, 19, Oracle::On);
        assert_eq!(failure_id(&report).as_deref(), Some("acceptance.coverage"));
        check_failure(
            &report,
            "failure: acceptance.coverage: no premise: [\"i5_e\", \"registration\"];",
        );
        assert_eq!(report.digest(), plain.digest());
        assert_eq!(covered(&I2_SHAPE, 19, Oracle::Off).failure, None);
        let whole = covered(&ALL_WORDS_SHAPE, 19, Oracle::On);
        assert_eq!(whole.failure, None, "{}", whole.line());
    }

    /// Whether `check_edit` passes a report of the case whose failure `id` lists `rows` as its violation rows.
    fn passes(id: FailureId, rows: &[&str], function: &str, clause: &str) -> bool {
        let mut report = Report::new(EDITED, 19);
        report.words = [Word::Crash, Word::Delay].into();
        let detail = format!(
            "{} violation(s) at snapshot 1\n{}",
            rows.len(),
            rows.join("\n")
        );
        report.failure = Some(Failure { id, detail });
        check_edit(&mut report, function, clause);
        let failed = report
            .failure
            .as_ref()
            .map(|failure| failure.id.to_string());
        assert!(matches!(failed.as_deref(), None | Some("acceptance.edit")));
        failed.is_none()
    }

    fn clause(name: &str) -> FailureId {
        FailureId::Clause(name.into())
    }

    #[test]
    fn a_row_listed_twice_is_one_row() {
        let intake = || FailureId::End {
            name: "end_intake".into(),
            clauses: vec!["I1.e".into()],
        };
        let (delivery, source) = (
            "  end_intake I1.e: a delivery",
            "  end_intake I1.e: a source",
        );
        let judged = |rows: &[&str]| passes(intake(), rows, "end_intake", "end_intake(I1.e)");
        assert!(judged(&[delivery, source]) && judged(&[source, delivery]));
        assert!(!judged(&[delivery, delivery]), "the delivery's row twice");
        assert!(!judged(&[source, source]), "the source's row twice");
        assert!(!judged(&[delivery]) && !judged(&[source]), "one row of two");
        let row = "  i1_a I1.a: a delivery";
        assert!(passes(clause("I1.a"), &[row], "i1_a", "I1.a"));
        assert!(!passes(clause("I1.a"), &[row, row], "i1_a", "I1.a"));
        assert!(!passes(clause("I1.a"), &[], "i1_a", "I1.a"));
    }

    #[test]
    fn a_row_of_another_function_is_unexpected() {
        let step = |row: &str| passes(clause("I1.f"), &[row], "commit_step", "I1.f");
        assert!(step("  commit_step I1.f: an event"));
        assert!(!step("  i1_a I1.f: an event"), "another function");
        assert!(!step("  commit_step I1.a: an event"), "another clause");
        let fence = |row: &str| passes(clause("I6.c, I6.d"), &[row], "i6_c", "I6.c, I6.d");
        assert!(fence("  i6_c I6.c, I6.d: a task"));
        assert!(!fence("  i6_c I6.c: a task"), "half of the label");
    }

    #[test]
    fn a_line_at_another_indent_is_unexpected() {
        let row = "  i1_a I1.a: a delivery";
        for other in [
            " i1_a I1.a: a source",
            "   i1_a I1.a: a source",
            "\ti1_a I1.a: a source",
            " #0 kind=1 slot=0 call=0 value=0",
            "  a line with no clause",
        ] {
            assert!(
                !passes(clause("I1.a"), &[row, other], "i1_a", "I1.a"),
                "{other:?}"
            );
            assert!(
                !passes(clause("I1.a"), &[other], "i1_a", "I1.a"),
                "{other:?}"
            );
        }
        let decision = "  #0 kind=1 slot=0 call=0 value=0";
        assert!(passes(clause("I1.a"), &[row, decision], "i1_a", "I1.a"));
    }

    #[test]
    fn a_panic_in_the_case_body_returns_a_failed_report() {
        fn panicking(seed: u64, _: Oracle) -> Report {
            judged(seed, |_, _, _| panic!("a panic inside the case body"))
        }
        let failed = panicking(19, Oracle::On);
        assert_eq!((failed.case, failed.seed), (EDITED, 19));
        assert_eq!(
            failed.failure.as_ref().map(|f| &f.id),
            Some(&FailureId::Panic)
        );
        check_failure(&failed, "failure: panic: a panic inside the case body");
        let cases = [Case {
            name: EDITED,
            invariant: 0,
            run: panicking,
        }];
        let mut line = Vec::new();
        let text = run_case(&cases, EDITED, Ok(19), &mut line).expect_err("a failed case");
        assert_eq!(Some(text), failed.failure_text());
        assert_eq!(line, format!("{}\n", failed.line()).into_bytes());
        let opaque = judged(19, |_, _, _| std::panic::panic_any(7_u8));
        check_failure(&opaque, "failure: panic: a panic payload that is not text");
    }

    #[test]
    fn a_panic_in_the_setup_returns_a_failed_report() {
        let failed = judged_from(19, || panic!("a panic inside the setup"), evaluate);
        assert_eq!((failed.case, failed.seed), (EDITED, 19));
        assert_eq!(
            failed.failure.as_ref().map(|f| &f.id),
            Some(&FailureId::Panic)
        );
        check_failure(&failed, "failure: panic: a panic inside the setup");
        assert_eq!(judged_from(19, base, evaluate).failure, None);
    }

    fn check_failure(report: &Report, detail: &str) {
        let name = report.case;
        assert!(report.line().contains(" verdict=fail:"));
        let text = report.failure_text().expect("acceptance failure");
        for field in [
            detail,
            "digest:",
            "words:",
            "decisions, oldest first:",
            &format!("TOD_SEED=19 cargo test -p tod-sim -- {name} --exact"),
            &format!("--seed 19 --case {name}"),
        ] {
            assert!(text.contains(field), "{text}");
        }
    }
}
