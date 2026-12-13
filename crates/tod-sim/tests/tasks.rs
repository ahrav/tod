//! The graded cases of the `tasks` scenario, printed as `sim::i2::`, `sim::i3::`, `sim::i6::` and
//! `acceptance::p10::`, and the sweep of this file's witnesses. Each case reads its seed through
//! `tod_sim::seed::read_seed` and fails by its own assertion with the text that `run_case` returns. A failure
//! replays with `TOD_SEED=<seed> cargo test -p tod-sim -- <case> --exact`.

use std::io;

use tod_sim::report::{Case, run_case};
use tod_sim::scenarios::{tasks, waits};
use tod_sim::seed::read_seed;

/// The cases of this file's `sim::` prefixes.
fn cases() -> Vec<Case> {
    [tasks::cases(), waits::cases()].concat()
}

/// The libtest path of a test of this file: the module path behind the test binary's name.
fn path(module: &'static str, name: &str) -> String {
    let module = module
        .strip_prefix("tasks::")
        .expect("a module of this test file");
    format!("{module}::{name}")
}

/// Runs the case of `cases` named by the test's own path with the seed that `TOD_SEED` gives.
fn graded(cases: &[Case], path: &str) {
    let ran = run_case(cases, path, read_seed(), &mut io::stderr());
    assert!(ran.is_ok(), "{}", ran.err().unwrap_or_default());
}

macro_rules! graded {
    ($name:ident) => {
        #[test]
        fn $name() {
            let path = crate::path(module_path!(), stringify!($name));
            crate::graded(&crate::cases(), &path);
        }
    };
}

mod sim {
    mod i2 {
        graded!(one_action_one_write_across_workers);
    }

    mod i3 {
        graded!(waits_settle_once_under_racing_settlers);
    }

    mod i6 {
        graded!(two_workers_crash_one_other_finishes);
        graded!(stale_holder_is_fenced_inside_a_verb);
    }
}

/// The plan's rules over seeds 0 to 63, the shapes it refuses, and seeds that failed while this file's cases
/// were built.
mod plan {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_sim::faults::Profile;
    use tod_sim::plan_tasks::{
        EFFECT_ROWS, MAX_ROWS, MAX_TASK_ROWS, RowPlan, Rows, Shape, TaskPlan,
    };
    use tod_sim::plan_waits::Arrives;
    use tod_sim::report::{Oracle, Word};
    use tod_sim::scenarios::tasks::{I2, I2_SHAPE, run_shape};
    use tod_sim::scenarios::waits::{
        I3, I3_SHAPE, I6_CRASH, I6_CRASH_SHAPE, I6_STALE, I6_STALE_SHAPE,
    };

    /// Decision 11's sizes of a case, written apart from its shape: the slot bounds, the count of goal-serving
    /// tasks, the size of the cancel set, the row kinds, and whether the first task holds both kinds.
    struct Sizes {
        slots: (u64, u64),
        goals: usize,
        cancelled: usize,
        rows: Rows,
        both: bool,
    }

    const SHAPES: [(&Shape, &str, Sizes); 4] = [
        (
            &I2_SHAPE,
            I2,
            Sizes {
                slots: (2, 3),
                goals: 2,
                cancelled: 1,
                rows: Rows::Effects,
                both: false,
            },
        ),
        (
            &I3_SHAPE,
            I3,
            Sizes {
                slots: (2, 3),
                goals: 0,
                cancelled: 0,
                rows: Rows::Waits,
                both: false,
            },
        ),
        (
            &I6_CRASH_SHAPE,
            I6_CRASH,
            Sizes {
                slots: (2, 2),
                goals: 0,
                cancelled: 0,
                rows: Rows::Mixed,
                both: false,
            },
        ),
        (
            &I6_STALE_SHAPE,
            I6_STALE,
            Sizes {
                slots: (2, 2),
                goals: 0,
                cancelled: 1,
                rows: Rows::Mixed,
                both: true,
            },
        ),
    ];
    /// Each shape holds decision 11's sizes, and each plan of seeds 0 to 63 keeps them: at most `MAX_ROWS`
    /// rows, one to `MAX_TASK_ROWS` in a task, one effect row at most at each destination, a finding of its own
    /// for each finding-serving task, the case's goal-serving tasks outside its cancel set, a cancelled task of
    /// effect rows alone, the case's row kinds, a wait row and an effect row in the first task with `both`, and
    /// a completion before its wait only where the seed's words hold `reorder`.
    #[test]
    fn each_plan_keeps_its_sizes() {
        for (shape, case, sizes) in SHAPES {
            let (cancel, goal_pair) = (sizes.cancelled == 1, sizes.goals == 2);
            assert_eq!(shape.slots, sizes.slots, "{case}");
            assert_eq!((shape.rows, shape.both), (sizes.rows, sizes.both), "{case}");
            assert_eq!(
                (shape.cancel, shape.goal_pair),
                (cancel, goal_pair),
                "{case}"
            );
            for seed in 0..64 {
                let plan = TaskPlan::new(shape, case, seed);
                let at = format!("{case} seed {seed}");
                let rows: usize = plan.tasks.iter().map(|task| task.rows.len()).sum();
                let slots = u64::try_from(plan.slots).expect("a small count");
                assert!(rows <= MAX_ROWS, "{at}");
                assert!((sizes.slots.0..=sizes.slots.1).contains(&slots), "{at}");
                let reorder = shape.profile.words(seed).contains(&Word::Reorder);
                for task in &plan.tasks {
                    let size = u64::try_from(task.rows.len()).expect("a small count");
                    assert!((1..=MAX_TASK_ROWS).contains(&size), "{at}");
                    let mut to: Vec<usize> = task
                        .rows
                        .iter()
                        .filter_map(|row| match row {
                            RowPlan::Effect(to) => Some(*to),
                            RowPlan::Wait(_) => None,
                        })
                        .collect();
                    let effects = to.len();
                    to.sort_unstable();
                    to.dedup();
                    assert_eq!(to.len(), effects, "{at}: distinct destinations");
                    let effects = u64::try_from(effects).expect("small");
                    assert!(effects <= EFFECT_ROWS, "{at}");
                    let kinds = if task.cancelled {
                        Rows::Effects
                    } else {
                        sizes.rows
                    };
                    for row in &task.rows {
                        match (kinds, row) {
                            (Rows::Effects, RowPlan::Wait(_)) => panic!("{at}: a wait row"),
                            (Rows::Waits, RowPlan::Effect(_)) => panic!("{at}: an effect row"),
                            (_, RowPlan::Wait(wait)) => {
                                let before =
                                    matches!(wait.arrives, Arrives::Early | Arrives::Racing);
                                assert!(!before || reorder, "{at}: a completion before its wait");
                            }
                            _ => {}
                        }
                    }
                }
                let findings: Vec<_> = plan.tasks.iter().filter_map(|task| task.finding).collect();
                assert_eq!(findings, (0..plan.findings).collect::<Vec<_>>(), "{at}");
                let goals: Vec<_> = plan
                    .tasks
                    .iter()
                    .filter(|task| task.finding.is_none())
                    .collect();
                assert_eq!(goals.len(), sizes.goals, "{at}");
                assert!(goals.iter().all(|task| !task.cancelled), "{at}");
                let cancelled = plan.tasks.iter().filter(|task| task.cancelled).count();
                assert_eq!(cancelled, sizes.cancelled, "{at}");
                if sizes.both {
                    let first = &plan.tasks[0].rows;
                    let wait = first.iter().any(|row| matches!(row, RowPlan::Wait(_)));
                    let effect = first.iter().any(|row| matches!(row, RowPlan::Effect(_)));
                    assert!(wait && effect, "{at}");
                }
            }
        }
    }

    /// The message of the panic that `TaskPlan::new` raises for `shape`, or `None` where it draws a plan.
    fn refusal(shape: &Shape) -> Option<String> {
        let drawn = catch_unwind(AssertUnwindSafe(|| TaskPlan::new(shape, I6_STALE, 0)));
        let payload = drawn.err()?;
        let text = payload.downcast_ref::<&str>().map(ToString::to_string);
        text.or_else(|| payload.downcast_ref::<String>().cloned())
    }

    /// A shape whose rules leave a promised row or task out is refused before the first draw or at the task
    /// that would lose it: `both` with rows of one kind, `both` and `cancel` with one task, a `both` task with
    /// one row of room, and a task with no row of room.
    #[test]
    fn a_shape_that_drops_its_workload_is_refused() {
        let profile = Profile {
            episodes: &[],
            drawn_crashes: false,
            all_words: false,
        };
        let shape = |tasks, rows, goal_pair, cancel, both| Shape {
            slots: (2, 2),
            tasks,
            rows,
            goal_pair,
            cancel,
            both,
            ahead: false,
            profile,
        };
        let refused = [
            (
                shape((2, 3), Rows::Waits, false, false, true),
                "`both` draws mixed rows",
            ),
            (
                shape((2, 3), Rows::Effects, false, false, true),
                "`both` draws mixed rows",
            ),
            (
                shape((1, 2), Rows::Mixed, false, true, true),
                "`both` and `cancel` ask two tasks",
            ),
            (
                shape((6, 6), Rows::Mixed, true, true, true),
                "a shape fits in MAX_ROWS rows",
            ),
            (
                shape((7, 7), Rows::Effects, true, false, false),
                "a shape fits in MAX_ROWS rows",
            ),
        ];
        for (shape, text) in refused {
            assert_eq!(refusal(&shape).as_deref(), Some(text), "{shape:?}");
        }
        for (shape, _, _) in SHAPES {
            assert_eq!(refusal(shape), None, "{shape:?}");
        }
    }

    /// The liveness phase once ended with the store clock on a stored lease expiry, and an end condition
    /// failed at these seeds; the phase now moves one millisecond past such an expiry. These replays are smoke
    /// runs that assert the run passes; the regression of the rule itself is the engine's unit test
    /// `a_lease_expiry_at_the_store_time_moves_the_clock_past_it`, which observes the clock reach the expiry and
    /// move one millisecond past it.
    #[test]
    fn a_lease_expiry_at_the_store_s_time_is_passed() {
        for (shape, case, seed) in REPLAYS {
            let report = run_shape(shape, case, seed, Oracle::On);
            assert_eq!(
                report.failure,
                None,
                "{}",
                report.failure_text().unwrap_or_default()
            );
        }
    }

    const REPLAYS: [(&Shape, &str, u64); 4] = [
        (&I2_SHAPE, I2, 45),
        (&I3_SHAPE, I3, 10),
        (&I6_CRASH_SHAPE, I6_CRASH, 45),
        (&I6_STALE_SHAPE, I6_STALE, 95),
    ];
}

mod witness {
    use tod_sim::engine::witness as engine;
    use tod_sim::report::sweep;
    use tod_sim::roles::tasks::witness as roles;
    use tod_sim::roles::waits::witness as waits;

    /// Rows 2 to 6 and 9 to 14 of the specification's wrong-kernel table, the four episodes, the pair of
    /// goal-serving tasks and the five fault kinds, each with the prefix whose cases must reach it. Rows 11, 13
    /// and 4 stand for episodes 1, 2 and 4; episode 3 has a counter of its own. A receipt recorded a second
    /// time is the destination that answers twice or late.
    const WITNESSES: [(&str, Option<&str>); 33] = [
        (engine::ROW_2, None),
        (roles::ROW_3_AGAIN, None),
        (roles::ROW_3_SUCCESSOR, None),
        (roles::ROW_4_RECORD_RECEIPT, Some("sim::i2::")),
        (roles::ROW_4_RECONCILE, Some("sim::i2::")),
        (waits::ROW_5_EARLY, None),
        (waits::ROW_5_UNREGISTERED, None),
        (waits::ROW_5_REGISTRATION, None),
        (waits::ROW_6, None),
        (engine::ROW_9, None),
        (engine::ROW_10, None),
        (engine::ROW_11, Some("sim::i2::")),
        (waits::ROW_12_STORE, Some("sim::i3::")),
        (waits::ROW_12_CLOCK, Some("sim::i3::")),
        (engine::ROW_13_REGISTER_WAIT, Some("sim::i6::")),
        (engine::ROW_13_REQUEST_EFFECT, Some("sim::i6::")),
        (engine::ROW_13_DISPATCH, Some("sim::i6::")),
        (engine::ROW_14, Some("sim::i6::")),
        (engine::EPISODE_3, None),
        (roles::GOAL_PAIR, None),
        (engine::NESTED_COMMIT, None),
        (engine::APPLIED_UNAVAILABLE, None),
        (engine::CRASH_AFTER_COMMIT, None),
        (engine::FAILED_STORE_READ, None),
        (engine::FAILED_ACK, None),
        (roles::RECEIPT_AGAIN, None),
        (roles::NAMED_STORED, Some("sim::i2::")),
        (roles::NAMED_STORED, Some("sim::i3::")),
        (waits::RACING, Some("sim::i3::")),
        (waits::ROW_12_MINUS_ONE, Some("sim::i3::")),
        (waits::AT_DEADLINE, Some("sim::i3::")),
        (waits::AGAIN, Some("sim::i3::")),
        (waits::PARK, None),
    ];

    /// `i6_c` must count a premise in each `sim::i6::` case with the oracle on.
    const PREMISES: [(&str, &str); 1] = [("i6_c", "sim::i6::")];

    #[test]
    fn dev_seeds_reach_every_witness() {
        let found = sweep(&crate::cases(), 0, &WITNESSES, &PREMISES);
        assert!(found.is_empty(), "{}", found.join("\n"));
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
        use tod_sim::faults::Profile;
        use tod_sim::plan_tasks::{Rows, Shape, delivery, destination, request, source};
        use tod_sim::ports::{SlotId, Verb};
        use tod_sim::report::{Case, Oracle, Report, Word};
        use tod_sim::scenarios::tasks::run_shape;
        use tod_sim::seed::read_seed;
        use tod_sim::slot::Mark;
        use tod_sim::world::{Fixture, FixtureSource, World};

        const ALL_WORDS: &str = "acceptance::p10::every_word_at_once_passes_the_whole_oracle";

        /// Mixed rows with the pair of goal-serving tasks, two finding-serving tasks (the first with a wait row
        /// and an effect row at least, the second the cancel set of one), every continuation registered or
        /// requested ahead of its step, and all four episodes, with all five words enabled whatever the cohort.
        const ALL_WORDS_SHAPE: Shape = Shape {
            slots: (2, 3),
            tasks: (2, 2),
            rows: Rows::Mixed,
            goal_pair: true,
            cancel: true,
            both: true,
            ahead: true,
            profile: Profile {
                episodes: &[1, 2, 3, 4],
                drawn_crashes: true,
                all_words: true,
            },
        };

        fn all_words(seed: u64, oracle: Oracle) -> Report {
            run_shape(&ALL_WORDS_SHAPE, ALL_WORDS, seed, oracle)
        }

        /// The case passes, and every function that each run of the `tasks` scenario reaches was evaluated: the
        /// state and step functions, the end conditions and both call rules; the first finding-serving task
        /// holds a wait row, which its run step registers ahead of the step, so a `register_wait` applies a put
        /// of its wait in every run. `i5_e` judges probes, which no slot of the scenario makes. The case asserts
        /// no word, since some seed's schedule reaches none of a word's faults.
        #[test]
        fn every_word_at_once_passes_the_whole_oracle() {
            let case = Case {
                name: ALL_WORDS,
                invariant: 0,
                run: all_words,
            };
            let path = crate::path(module_path!(), "every_word_at_once_passes_the_whole_oracle");
            let ran =
                tod_sim::report::run_case(&[case], &path, read_seed(), &mut std::io::stderr());
            let report = match ran {
                Ok(report) => report,
                Err(text) => panic!("{text}"),
            };
            let evaluated = [
                "i1_a",
                "i1_b",
                "i3_a",
                "i3_c",
                "i3_d",
                "i6_h",
                "i6_c",
                "i2_a",
                "commit_step",
                "registration",
                "end_intake",
                "end_operations",
                "end_waits",
                "end_work",
            ];
            let missing: Vec<_> = evaluated
                .iter()
                .filter(|name| !report.premises.contains_key(*name))
                .collect();
            assert!(
                missing.is_empty(),
                "never evaluated: {missing:?}\n{}",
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
            let stored = kernel.intake(&source(), 8).expect("an intake").stored;
            let task = kernel.bind(stored[0]).expect("a bind").expect("a task");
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
            let path = crate::path(
                module_path!(),
                "each_edited_value_is_rejected_by_exactly_its_clause",
            );
            let path: &'static str = Box::leak(path.into_boxed_str());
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
                let lines = text
                    .lines()
                    .filter(|line| line.starts_with("  ") && !line.starts_with("  #"));
                let others: Vec<&str> = lines
                    .filter(|line| !line.contains(&format!(" {bare}: ")))
                    .collect();
                let replays = [
                    format!("replay: TOD_SEED={seed} cargo test -p tod-sim -- {path} --exact"),
                    format!(
                        "replay: cargo run --release --locked --bin tod-sim -- --seed {seed} --case {path}"
                    ),
                ];
                let holds = text.contains(&format!("failed at seed {seed}"))
                    && text.contains("words: crash,delay")
                    && replays.iter().all(|replay| text.contains(replay));
                if id.as_deref() != Some(*clause) || !others.is_empty() || !holds {
                    found.push(format!(
                        "{clause}: id {id:?}, other lines {others:?}\n{text}"
                    ));
                }
            }
            assert!(found.is_empty(), "{}", found.join("\n"));
        }
    }
}
