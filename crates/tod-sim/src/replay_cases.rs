use std::collections::BTreeMap;

use crate::engine::{Point, STORE_START, evaluate};
use crate::faults::Profile;
use crate::plan_tasks::{Rows, Shape, delivery, destination, request, source};
use crate::ports::{SlotId, Verb};
use crate::report::{Case, Failure, FailureId, Oracle, Report, Word};
use crate::roles::step_verb;
use crate::scenarios::tasks::run_shape;
use crate::slot::Mark;
use crate::world::{Fixture, FixtureSource, World};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot, SourceLog};
use tod_core::records::{
    CancelRule, CorrelationId, DeliveryKey, EventKind, EventStatus, FencingToken, Key,
    OperationState, Receipt, TaskId, TaskState, Timestamp, Trigger, WaitState, WorkerId,
};
use tod_core::verbs::{HealthState, IntakeHealth, Lease, Step, StepEnd, WaitRequest};
use tod_kernel::Kernel;

pub const ALL_WORDS: &str = "acceptance::p10::every_word_at_once_passes_the_whole_oracle";
const EDITED: &str = "acceptance::p10::each_edited_value_is_rejected_by_exactly_its_clause";

/// Mixed rows with the pair of goal-serving tasks, a cancel set of one and all four episodes, with all
/// five words enabled whatever the cohort; each row's continuation is carried in its step or registered
/// or requested ahead of it by a draw.
pub const ALL_WORDS_SHAPE: Shape = Shape {
    slots: (2, 3),
    tasks: (1, 2),
    rows: Rows::Mixed,
    goal_pair: true,
    cancel: true,
    both: false,
    ahead: false,
    profile: Profile {
        episodes: &[1, 2, 3, 4],
        drawn_crashes: true,
        all_words: true,
    },
};

/// `ALL_WORDS_SHAPE` with two finding-serving tasks, the first holding a wait row and an effect row at
/// least, and every continuation registered or requested ahead of its step, so a `register_wait` puts
/// its wait in every run.
const REGISTERING_SHAPE: Shape = Shape {
    tasks: (2, 2),
    both: true,
    ahead: true,
    ..ALL_WORDS_SHAPE
};

/// Failure reports use each case's exact name in both replay commands.
pub const CASES: [Case; 2] = [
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
];

/// Two runs of the seed pass: the drawn shape and `REGISTERING_SHAPE`. Between them each predicate and
/// end condition that the `tasks` scenario reaches counts a premise above zero by name, save `i3_a`,
/// `i3_c`, `i3_d` and `i6_h`, whose premises (a correlated event handled, a settled wait in a step, a
/// wait timed out, a task entering `Cancelled`) some seeds' schedules reach in neither run and which are
/// evaluated in the first; the `commit_step` call rule is evaluated in the
/// first run and the registration rule in the second. `i5_e` judges intake
/// probes, which the cases of the intake scenario evaluate and no slot of this scenario makes. The case
/// asserts no word, since some seed's schedule reaches none of a word's faults.
fn all_words(seed: u64, oracle: Oracle) -> Report {
    let mut report = run_shape(&ALL_WORDS_SHAPE, ALL_WORDS, seed, oracle);
    if report.failure.is_some() || oracle == Oracle::Off {
        return report;
    }
    let registering = run_shape(&REGISTERING_SHAPE, ALL_WORDS, seed, Oracle::On);
    if registering.failure.is_some() {
        return registering;
    }
    check_coverage(&mut report, &registering);
    report
}

fn check_coverage(report: &mut Report, registering: &Report) {
    let judged = [
        "i1_a",
        "i1_b",
        "i2_a",
        "i6_c",
        "end_intake",
        "end_operations",
        "end_waits",
        "end_work",
    ];
    let count = |name: &str| {
        let of = |report: &Report| report.premises.get(name).copied().unwrap_or(0);
        of(report) + of(registering)
    };
    let missing: Vec<_> = judged.into_iter().filter(|name| count(name) == 0).collect();
    let evaluated = ["commit_step", "i3_a", "i3_c", "i3_d", "i6_h"].into_iter();
    let mut unjudged: Vec<_> = evaluated
        .filter(|name| !report.premises.contains_key(name))
        .collect();
    let registration = registering.premises.contains_key("registration");
    unjudged.extend(["registration"].into_iter().filter(|_| !registration));
    let required = [
        Word::Crash,
        Word::Duplicate,
        Word::Reorder,
        Word::Delay,
        Word::Skew,
    ]
    .into();
    let words = [&report.enabled_words, &registering.enabled_words];
    if !missing.is_empty() || !unjudged.is_empty() || words.iter().any(|&held| *held != required) {
        report.failure = Some(Failure {
            id: FailureId::Clause("acceptance.coverage".into()),
            detail: format!(
                "no premise: {missing:?}; never evaluated: {unjudged:?}; enabled words: {words:?}, expected {required:?}"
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

/// One edit of a clean value for each of the nine predicate functions (the eight of the specification
/// and `i2_a`), the four end conditions and the two call rules, each passed through the engine's
/// evaluation entry. Each is rejected with exactly its
/// clause, and the failure text holds the seed, the words, the clause and both replay commands.
fn edited_values(seed: u64, _: Oracle) -> Report {
    let path = EDITED;
    let b = base();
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
    evaluate(
        &mut control,
        1,
        &Point::Change {
            before: None,
            after: &b.stepped,
            fence: None,
            step: Some(&step),
            registration: None,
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
    };
    let edits: Vec<(&str, Point<'_>)> = vec![
        ("I1.a", change(None, &no_event)),
        ("I1.b", change(None, &acked)),
        ("I3.a", change(None, &handled)),
        (
            "I5.e",
            Point::Probe {
                at: &b.claimed,
                source: &alpha,
                answer: &quiet,
            },
        ),
        ("I3.c", change(Some(&b.settled), &rewritten)),
        ("I3.d", change(Some(&b.open), &early_timeout)),
        ("I6.h", change(Some(&b.claimed), &cancelled)),
        ("I2.a", change(Some(&b.settled), &rehomed)),
        (
            "I6.c, I6.d",
            Point::Change {
                before: Some(&b.claimed),
                after: &bumped,
                fence: Some((task, stale)),
                step: None,
                registration: None,
            },
        ),
        (
            "end_intake(I1.e)",
            Point::End {
                last: &unpushed,
                expected: &none,
            },
        ),
        (
            "end_operations(I2.e)",
            Point::End {
                last: &confirmed,
                expected: &none,
            },
        ),
        (
            "end_waits(end_waits)",
            Point::End {
                last: &b.open,
                expected: &none,
            },
        ),
        (
            "end_work(I6.i)",
            Point::End {
                last: &b.claimed,
                expected: &planned,
            },
        ),
        (
            "I1.f",
            Point::Change {
                before: None,
                after: &pending,
                fence: None,
                step: Some(&step),
                registration: None,
            },
        ),
        (
            "I3.b",
            Point::Change {
                before: None,
                after: &opened,
                fence: None,
                step: None,
                registration: Some((&registration, &b.claimed)),
            },
        ),
    ];
    for (clause, point) in &edits {
        let mut report = Report::new(path, seed);
        report.words = [Word::Crash, Word::Delay].into();
        evaluate(&mut report, 1, point);
        check_edit(&mut report, clause);
        if report.failure.is_some() {
            return report;
        }
        *control.witnesses.entry("edits.rejected").or_default() += 1;
    }
    control
}

fn check_edit(report: &mut Report, clause: &str) {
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
    let label = |line: &&str| {
        let (_, rest) = line.trim_start().split_once(' ')?;
        Some(rest.split_once(": ")?.0 == bare)
    };
    let lines = text
        .lines()
        .filter(|line| line.starts_with("  ") && !line.starts_with("  #"));
    let (named, others): (Vec<&str>, Vec<&str>) = lines.partition(|line| label(line) == Some(true));
    let replays = [
        format!("replay: TOD_SEED={seed} cargo test -p tod-sim -- {path} --exact"),
        format!(
            "replay: cargo run --release --locked --bin tod-sim -- --seed {seed} --case {path}"
        ),
    ];
    let holds = text.contains(&format!("failed at seed {seed}"))
        && text.contains(&format!("failure: {clause}: "))
        && named.len() == rows
        && text.contains("words: crash,delay")
        && replays.iter().all(|replay| text.contains(replay));
    if id.as_deref() != Some(clause) || !others.is_empty() || !holds {
        report.failure = Some(Failure {
            id: FailureId::Clause("acceptance.edit".into()),
            detail: format!(
                "expected {clause}: got {id:?}, {} of {rows} lines, other lines {others:?}; oracle detail: {}",
                named.len(),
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
    use crate::scenarios::tasks::I2_SHAPE;

    #[test]
    fn missing_premises_return_a_failed_report() {
        let clean = all_words(19, Oracle::On);
        assert!(clean.failure.is_none(), "{}", clean.line());
        let registering = run_shape(&REGISTERING_SHAPE, ALL_WORDS, 19, Oracle::On);
        for name in ["end_work", "end_waits", "commit_step", "registration"] {
            let (mut report, mut second) = (clean.clone(), registering.clone());
            if name == "end_work" {
                report.premises.insert(name, 0);
                second.premises.insert(name, 0);
            } else {
                report.premises.remove(name);
                second.premises.remove(name);
            }
            check_coverage(&mut report, &second);
            check_failure(&report, name);
            assert_eq!(report.trace, clean.trace);
        }
    }

    #[test]
    fn a_cohort_only_profile_fails_even_when_premises_hold() {
        let mut report = run_shape(&I2_SHAPE, ALL_WORDS, 0, Oracle::On);
        assert!(report.failure.is_none());
        let registering = run_shape(&REGISTERING_SHAPE, ALL_WORDS, 0, Oracle::On);
        check_coverage(&mut report, &registering);
        let text = report.failure_text().expect("missing enabled words");
        let premises_held = "no premise: []; never evaluated: []; enabled words:";
        assert!(text.contains(premises_held), "{text}");
    }

    #[test]
    fn an_unrejected_edit_returns_a_failed_report() {
        let mut report = Report::new(EDITED, 19);
        check_edit(&mut report, "I1.f");
        check_failure(&report, "I1.f");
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
