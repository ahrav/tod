//! The graded cases of the `tasks` scenario, printed as `sim::i2::` and `acceptance::p10::`, and the sweep of this file's witnesses. Each case reads its seed through
//! `tod_sim::seed::read_seed` and fails by its own assertion with the text that `run_case` returns. A failure
//! replays with `TOD_SEED=<seed> cargo test -p tod-sim -- <case> --exact`.

use std::io;

use tod_sim::faults::Profile;
use tod_sim::plan_tasks::Shape;
use tod_sim::report::{Case, Report, run_case};
use tod_sim::scenarios::tasks::I2_SHAPE;
use tod_sim::scenarios::{tasks, waits};
use tod_sim::seed::read_seed;

/// The cases of this file's `sim::` prefixes.
fn cases() -> Vec<Case> {
    [tasks::cases(), waits::cases()].concat()
}

/// The libtest path of a test of this file: the module path behind the test binary's name.
fn path(full: &'static str) -> &'static str {
    full.strip_prefix("tasks::")
        .expect("a module of this test file")
}

/// Runs the case of `cases` named by the test's own path with the seed that `TOD_SEED` gives.
fn graded(cases: &[Case], path: &'static str) -> Report {
    match run_case(cases, path, read_seed(), &mut io::stderr()) {
        Ok(report) => report,
        Err(text) => panic!("{text}"),
    }
}

macro_rules! graded {
    ($name:ident) => {
        #[test]
        fn $name() {
            let path = crate::path(concat!(module_path!(), "::", stringify!($name)));
            let _report = crate::graded(&crate::cases(), path);
        }
    };
}

mod sim {
    mod i2 {
        graded!(one_action_one_write_across_workers);
    }
}

const ALL_WORDS: &str = "acceptance::p10::every_word_at_once_passes_the_whole_oracle";

const ALL_WORDS_SHAPE: Shape = Shape {
    profile: Profile {
        episodes: &[1, 2, 3, 4],
        drawn_crashes: true,
        all_words: true,
    },
    ..I2_SHAPE
};

/// The plan's rules over seeds 0 to 63, and seeds that failed while this file's cases were built.
mod plan {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_core::predicates::RowKind;
    use tod_core::records::DestinationId;
    use tod_sim::faults::COHORTS;
    use tod_sim::plan_tasks::{RowPlan, Shape, TaskPlan, delivery, destination};
    use tod_sim::report::{Oracle, Word};
    use tod_sim::roles::tasks::witness;
    use tod_sim::scenarios::tasks::{I2, I2_SHAPE, run_shape};
    use tod_sim::seed::cohort;

    /// Literal bounds keep the test's size limits independent of the planner's constants.
    #[test]
    fn each_plan_keeps_its_sizes() {
        for (shape, case) in [(I2_SHAPE, I2), (crate::ALL_WORDS_SHAPE, crate::ALL_WORDS)] {
            for seed in 0..64 {
                let plan = TaskPlan::new(&shape, case, seed);
                let at = format!("{case} seed {seed}");
                let rows: usize = plan.tasks.iter().map(|task| task.rows.len()).sum();
                let tasks = plan.tasks.len();
                assert!(rows <= 8 && (1..=4).contains(&tasks), "{at}");
                assert!((2..=3).contains(&plan.slots), "{at}");
                let bound = tod_sim::liveness::bound(&plan.expected, plan.arrivals().len(), 1);
                assert!(bound <= 600, "{at}: the liveness bound {bound}");
                assert_eq!(plan.expected.tasks.len(), tasks, "{at}");
                for (ordinal, task) in plan.tasks.iter().enumerate() {
                    assert!((1..=3).contains(&task.rows.len()), "{at}");
                    let mut to: Vec<usize> = task
                        .rows
                        .iter()
                        .map(|row| match row {
                            RowPlan::Effect(to) => *to,
                        })
                        .collect();
                    assert!(to.len() <= 2, "{at}: two effect rows at most");
                    let expected = &plan.expected.tasks[ordinal];
                    assert_eq!(expected.cancelled, task.cancelled, "{at}");
                    assert_eq!(expected.rows.len(), to.len(), "{at}");
                    for (row, (planned, &to)) in expected.rows.iter().zip(&to).enumerate() {
                        assert_eq!(planned.delivery, delivery(ordinal, row), "{at}");
                        assert_eq!(planned.kind, RowKind::Effect(destination(to)), "{at}");
                        let named = ["mail", "tracker"].map(|name| DestinationId::new(name).ok());
                        assert!(named.contains(&Some(destination(to))), "{at}");
                    }
                    to.sort_unstable();
                    to.dedup();
                    assert_eq!(to.len(), task.rows.len(), "{at}: distinct destinations");
                }
                let findings: Vec<_> = plan.tasks.iter().filter_map(|task| task.finding).collect();
                assert_eq!(findings, (0..plan.findings).collect::<Vec<_>>(), "{at}");
                let goals = plan.tasks.iter().filter(|task| task.finding.is_none());
                assert!(goals.clone().count() == 2 && goals.clone().all(|task| !task.cancelled));
                let cancelled = plan.tasks.iter().filter(|task| task.cancelled).count();
                assert_eq!(cancelled, 1, "{at}");
            }
        }
    }

    #[test]
    fn a_shape_outside_the_sizes_is_refused() {
        let shapes = [
            (
                Shape {
                    slots: (3, 2),
                    ..I2_SHAPE
                },
                "shape.slots 3..=2 outside 2..=3",
            ),
            (
                Shape {
                    slots: (2, 65_536),
                    ..I2_SHAPE
                },
                "shape.slots 2..=65536 outside 2..=3",
            ),
            (
                Shape {
                    slots: (0, u64::MAX),
                    ..I2_SHAPE
                },
                "shape.slots 0..=18446744073709551615 outside 2..=3",
            ),
            (
                Shape {
                    tasks: (1, 3),
                    ..I2_SHAPE
                },
                "shape.tasks 1..=3 outside 1..=2",
            ),
            (
                Shape {
                    tasks: (0, 1),
                    goal_pair: false,
                    cancel: false,
                    ..I2_SHAPE
                },
                "shape.tasks 0..=1 outside 1..=4",
            ),
        ];
        for (shape, message) in shapes {
            let refused = catch_unwind(AssertUnwindSafe(|| TaskPlan::new(&shape, I2, 0)));
            let text = refused
                .err()
                .and_then(|panic| panic.downcast::<String>().ok());
            assert_eq!(
                text.as_deref().map(String::as_str),
                Some(message),
                "{shape:?}"
            );
        }
    }

    #[test]
    fn a_shape_at_the_edge_of_the_sizes_is_planned() {
        let pair = Shape {
            tasks: (0, 0),
            cancel: false,
            ..I2_SHAPE
        };
        let plan = TaskPlan::new(&pair, I2, 0);
        assert_eq!((plan.tasks.len(), plan.findings), (2, 0));
        let four = Shape {
            tasks: (4, 4),
            goal_pair: false,
            cancel: false,
            ..I2_SHAPE
        };
        let rows = (0..64).map(|seed| {
            let plan = TaskPlan::new(&four, I2, seed);
            assert!(
                plan.tasks.iter().all(|task| !task.rows.is_empty()),
                "seed {seed}"
            );
            plan.tasks.iter().map(|task| task.rows.len()).sum::<usize>()
        });
        assert_eq!(rows.max(), Some(8));
    }

    #[test]
    fn the_repeats_and_the_closing_verb_follow_the_cohort() {
        for seed in 0..64 {
            let report = run_shape(&I2_SHAPE, I2, seed, Oracle::Off);
            let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
            if !COHORTS[usize::from(cohort(seed))].contains(&Word::Duplicate) {
                assert_eq!(count(witness::ROW_3_AGAIN), 0, "seed {seed}");
                assert_eq!(count(witness::RECEIPT_AGAIN), 0, "seed {seed}");
            }
            let other = if cohort(seed) % 2 == 1 {
                witness::ROW_4_RECONCILE
            } else {
                witness::ROW_4_RECORD_RECEIPT
            };
            assert_eq!(count(other), 0, "seed {seed}");
        }
    }

    #[test]
    fn each_code_names_its_own_order() {
        for (count, total) in [(3, 6), (5, 120)] {
            let mut orders = std::collections::BTreeSet::new();
            for code in 0..total {
                let order = tod_sim::roles::tasks::lehmer(code, count);
                let mut sorted = order.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, (0..count).collect::<Vec<_>>(), "code {code}");
                orders.insert(order);
            }
            assert_eq!(orders.len(), usize::try_from(total).expect("small"));
        }
        assert_eq!(tod_sim::roles::tasks::lehmer(1, 3), [1, 0, 2]);
    }

    /// The liveness phase once ended with the store clock on a stored lease expiry, and `end_operations`
    /// failed I2.m at this seed; the phase now moves one millisecond past such an expiry.
    #[test]
    fn a_lease_expiry_at_the_store_s_time_is_passed() {
        let report = run_shape(&I2_SHAPE, I2, 45, Oracle::On);
        assert_eq!(
            report.failure,
            None,
            "{}",
            report.failure_text().unwrap_or_default()
        );
    }
}

mod witness {
    use tod_sim::engine::witness as engine;
    use tod_sim::report::{Oracle, sweep};
    use tod_sim::roles::tasks::witness as roles;

    /// The witnesses that the effect rows reach: rows 2 to 4, 9 to 11 and 14 of the specification's
    /// wrong-kernel table, episodes 1, 3 and 4, the pair of goal-serving tasks and the five fault kinds, each
    /// with the prefix whose cases must reach it. Rows 11 and 4 stand for episodes 1 and 4; episode 3 has a
    /// counter of its own. A receipt recorded a second time is the destination that answers twice or late.
    /// The effect-row cases must reach `step.named_stored` in addition to the wrong-kernel table rows.
    const WITNESSES: [(&str, Option<&str>); 18] = [
        (engine::ROW_2, None),
        (roles::ROW_3_AGAIN, None),
        (roles::ROW_3_SUCCESSOR, None),
        (roles::ROW_4_RECORD_RECEIPT, Some("sim::i2::")),
        (roles::ROW_4_RECONCILE, Some("sim::i2::")),
        (engine::ROW_9, None),
        (engine::ROW_10, None),
        (engine::ROW_11, Some("sim::i2::")),
        (engine::ROW_14, None),
        (engine::EPISODE_3, None),
        (roles::GOAL_PAIR, None),
        (engine::NESTED_COMMIT, None),
        (engine::APPLIED_UNAVAILABLE, None),
        (engine::CRASH_AFTER_COMMIT, None),
        (engine::FAILED_STORE_READ, None),
        (engine::FAILED_ACK, None),
        (roles::RECEIPT_AGAIN, None),
        (roles::NAMED_STORED, None),
    ];

    const ORACLE_SEED: u64 = 15;

    #[test]
    fn dev_seeds_reach_every_witness() {
        let premises = [("end_work", "sim::i2::")];
        let found = sweep(&crate::cases(), ORACLE_SEED, &WITNESSES, &premises);
        assert!(found.is_empty(), "{}", found.join("\n"));
        for case in crate::cases() {
            let report = (case.run)(ORACLE_SEED, Oracle::On);
            let inside = [
                engine::NESTED_COMMIT,
                engine::APPLIED_UNAVAILABLE,
                engine::CRASH_AFTER_COMMIT,
                engine::FAILED_STORE_READ,
                engine::FAILED_ACK,
            ];
            let count = |name: &&str| report.witnesses.get(*name).copied().unwrap_or(0);
            assert!(
                inside.iter().any(|name| count(name) > 0),
                "{}: no fault inside a verb",
                case.name
            );
        }
    }
}

mod acceptance {
    mod p10 {
        use std::collections::BTreeMap;

        use tod_core::ports::intake::Arrival;
        use tod_core::ports::record_store::{Record, Versioned};
        use tod_core::predicates::{ExpectedWork, PlannedTask, Row, RowKind, Snapshot, SourceLog};
        use tod_core::records::{
            CancelRule, CorrelationId, DeliveryKey, EventKind, EventStatus, FencingToken, Key,
            OperationState, Receipt, TaskId, TaskState, Timestamp, Trigger, WaitState, WorkerId,
        };
        use tod_core::verbs::{HealthState, IntakeHealth, Lease, WaitRequest};
        use tod_kernel::Kernel;
        use tod_sim::engine::{Point, STORE_START, evaluate};
        use tod_sim::plan_tasks::{delivery, destination, request, source};
        use tod_sim::ports::{SlotId, Verb};
        use tod_sim::report::{Case, Oracle, Report, Word};
        use tod_sim::scenarios::tasks::run_shape;
        use tod_sim::seed::read_seed;
        use tod_sim::slot::Mark;
        use tod_sim::world::{Fixture, FixtureSource, World};

        fn all_words(seed: u64, oracle: Oracle) -> Report {
            run_shape(&crate::ALL_WORDS_SHAPE, crate::ALL_WORDS, seed, oracle)
        }

        #[test]
        fn every_word_at_once_passes_the_whole_oracle() {
            let case = Case {
                name: crate::ALL_WORDS,
                invariant: 0,
                run: all_words,
            };
            let path = crate::path(concat!(
                module_path!(),
                "::every_word_at_once_passes_the_whole_oracle"
            ));
            let report = crate::graded(&[case], path);
            let held = [
                "i1_a",
                "i1_b",
                "i6_c",
                "i2_a",
                "commit_step",
                "end_intake",
                "end_operations",
                "end_work",
            ];
            let waits = ["i3_a", "i3_c", "i3_d", "i6_h", "end_waits"];
            let count = |name: &&str| report.premises.get(*name).copied();
            let missing: Vec<_> = held
                .iter()
                .filter(|name| count(name).unwrap_or(0) == 0)
                .collect();
            let unjudged: Vec<_> = waits.iter().filter(|name| count(name).is_none()).collect();
            assert!(
                missing.is_empty() && unjudged.is_empty(),
                "no premise: {missing:?}; never evaluated: {unjudged:?}\n{}",
                report.line()
            );
        }

        /// A store after a few verbs of the reference kernel, with the snapshots the edits start from.
        struct Base {
            /// Two pushes stored and acknowledged, the task bound and claimed, the completion pending.
            claimed: Snapshot,
            /// `claimed` with an `Open` wait of another correlation id, which no completion settles.
            open: Snapshot,
            /// `open` with the completion's wait registered, born `Completed`, and an intent stored.
            settled: Snapshot,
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
            let wait =
                |id| WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask);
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
            Base {
                claimed,
                open,
                settled,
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
        fn put(
            records: &mut BTreeMap<Key, Versioned>,
            key: &Key,
            change: impl FnOnce(&mut Record),
        ) {
            let held = records.get(key).expect("the record");
            let (mut record, version) = (held.record().clone(), held.version());
            change(&mut record);
            records.insert(key.clone(), Versioned::new(record, version + 1));
        }

        /// One edit of a clean value for each of the nine predicate functions (the eight of the specification
        /// and `i2_a`), the four end conditions and the two call rules, each passed through the engine's
        /// evaluation entry. Each is rejected with exactly its
        /// clause, and the failure text holds the seed, the words, the clause and both replay commands.
        #[test]
        fn each_edited_value_is_rejected_by_exactly_its_clause() {
            let path = crate::path(concat!(
                module_path!(),
                "::each_edited_value_is_rejected_by_exactly_its_clause"
            ));
            let seed = read_seed().expect("TOD_SEED parses");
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
            let Key::Event(first_id) = first else {
                panic!("an event key")
            };
            let mark = |verb| Mark {
                slot: SlotId(0),
                verb,
                lease: Some(lease.clone()),
            };
            let step = mark(Verb::CommitStep {
                then: tod_core::verbs::StepEnd::Continue,
                handled: vec![first_id],
                waits: Vec::new(),
                destinations: Vec::new(),
            });
            let registration = mark(Verb::RegisterWait(b.completion));
            let quiet =
                IntakeHealth::new(HealthState::Quiet, tod_core::records::Position::START, 0);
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
                        after: &b.claimed,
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
            let mut found = Vec::new();
            for (clause, point) in &edits {
                let mut report = Report::new(path, seed);
                report.words = [Word::Crash, Word::Delay].into();
                evaluate(&mut report, 1, point);
                let text = report.failure_text().unwrap_or_default();
                let id = report
                    .failure
                    .as_ref()
                    .map(|failure| failure.id.to_string());
                let bare = clause
                    .split_once('(')
                    .map_or(*clause, |(_, rest)| rest.trim_end_matches(')'));
                let rows = usize::from(clause.starts_with("end_intake")) + 1;
                let label = |line: &&str| {
                    let (_, rest) = line.trim_start().split_once(' ')?;
                    Some(rest.split_once(": ")?.0 == bare)
                };
                let lines = text
                    .lines()
                    .filter(|line| line.starts_with("  ") && !line.starts_with("  #"));
                let (named, others): (Vec<&str>, Vec<&str>) =
                    lines.partition(|line| label(line) == Some(true));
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
                if id.as_deref() != Some(*clause) || !others.is_empty() || !holds {
                    found.push(format!(
                        "{clause}: id {id:?}, {} of {rows} lines, other lines {others:?}\n{text}",
                        named.len()
                    ));
                }
            }
            assert!(found.is_empty(), "{}", found.join("\n"));
        }
    }
}
