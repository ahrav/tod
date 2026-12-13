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
        graded!($name, crate::cases());
    };
    ($name:ident, $cases:expr) => {
        #[test]
        fn $name() {
            let path = crate::path(module_path!(), stringify!($name));
            crate::graded(&$cases, &path);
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

mod plan {
    use std::collections::BTreeSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{
        CancelRule, CompartmentId, CorrelationId, ScopeId, TaskId, Timestamp, Trigger, Wait,
    };
    use tod_sim::engine::STORE_START;
    use tod_sim::faults::{COHORTS, Profile};
    use tod_sim::plan_tasks::{PlanTask, RowPlan, Rows, Shape, TaskPlan, completion, destination};
    use tod_sim::plan_waits::{Arrives, WaitRow};
    use tod_sim::ports::{SlotId, Verb};
    use tod_sim::report::{Oracle, Word};
    use tod_sim::roles::tasks::witness;
    use tod_sim::scenarios::View;
    use tod_sim::scenarios::tasks::{I2, I2_SHAPE, run_shape};
    use tod_sim::scenarios::waits::{
        I3, I3_SHAPE, I6_CRASH, I6_CRASH_SHAPE, I6_STALE, I6_STALE_SHAPE,
    };
    use tod_sim::seed::cohort;
    use tod_sim::slot::Mark;
    use tod_sim::world::{Fixture, FixtureSource, World};

    /// `Sizes` states each case's expectations independently of its `Shape`.
    struct Sizes {
        slots: (u64, u64),
        tasks: (u64, u64),
        goals: usize,
        cancelled: usize,
        rows: Rows,
        both: bool,
        ahead: bool,
        episodes: &'static [u8],
        drawn_crashes: bool,
    }

    const fn sizes(slots: (u64, u64), tasks: (u64, u64), goals: usize, cancelled: usize) -> Sizes {
        Sizes {
            slots,
            tasks,
            goals,
            cancelled,
            rows: Rows::Mixed,
            both: false,
            ahead: false,
            episodes: &[],
            drawn_crashes: true,
        }
    }

    const SHAPES: [(&Shape, &str, Sizes); 4] = [
        (
            &I2_SHAPE,
            I2,
            Sizes {
                rows: Rows::Effects,
                episodes: &[1, 3, 4],
                ..sizes((2, 3), (1, 2), 2, 1)
            },
        ),
        (
            &I3_SHAPE,
            I3,
            Sizes {
                rows: Rows::Waits,
                ..sizes((2, 3), (1, 4), 0, 0)
            },
        ),
        (
            &I6_CRASH_SHAPE,
            I6_CRASH,
            Sizes {
                episodes: &[3],
                ..sizes((2, 2), (1, 3), 0, 0)
            },
        ),
        (
            &I6_STALE_SHAPE,
            I6_STALE,
            Sizes {
                both: true,
                ahead: true,
                episodes: &[2],
                drawn_crashes: false,
                ..sizes((2, 2), (2, 3), 0, 1)
            },
        ),
    ];

    #[test]
    fn each_shape_holds_decision_11_s_sizes() {
        for (shape, case, sizes) in SHAPES {
            let (cancel, goal_pair) = (sizes.cancelled == 1, sizes.goals == 2);
            assert_eq!(
                (shape.slots, shape.tasks),
                (sizes.slots, sizes.tasks),
                "{case}"
            );
            assert_eq!(
                (shape.rows, shape.both, shape.ahead),
                (sizes.rows, sizes.both, sizes.ahead),
                "{case}"
            );
            assert_eq!(
                (shape.cancel, shape.goal_pair),
                (cancel, goal_pair),
                "{case}"
            );
            let profile = (
                shape.profile.episodes,
                shape.profile.drawn_crashes,
                shape.profile.all_words,
            );
            assert_eq!(
                profile,
                (sizes.episodes, sizes.drawn_crashes, false),
                "{case}"
            );
        }
    }

    fn check_task(task: &PlanTask, rows: Rows, reorder: bool, at: &str) {
        let size = task.rows.len();
        assert!((1..=3).contains(&size), "{at}");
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
        assert!(
            to.len() == effects && effects <= 2,
            "{at}: distinct destinations"
        );
        let rows = if task.cancelled { Rows::Effects } else { rows };
        for row in &task.rows {
            match (rows, row) {
                (Rows::Effects, RowPlan::Wait(_)) => panic!("{at}: a wait row"),
                (Rows::Waits, RowPlan::Effect(_)) => panic!("{at}: an effect row"),
                (_, RowPlan::Wait(wait)) => {
                    let before = matches!(wait.arrives, Arrives::Early | Arrives::Racing);
                    assert!(!before || reorder, "{at}: a completion before its wait");
                }
                (_, RowPlan::Effect(_)) => {}
            }
        }
    }

    #[test]
    fn each_plan_keeps_its_sizes() {
        let mut classes = BTreeSet::new();
        let mut kinds = BTreeSet::new();
        for (shape, case, sizes) in SHAPES {
            for seed in 0..64 {
                let plan = TaskPlan::new(shape, case, seed);
                let at = format!("{case} seed {seed}");
                let rows: usize = plan.tasks.iter().map(|task| task.rows.len()).sum();
                let slots = u64::try_from(plan.slots).expect("a small count");
                assert!(rows <= 8 && (1..=4).contains(&plan.tasks.len()), "{at}");
                assert!((sizes.slots.0..=sizes.slots.1).contains(&slots), "{at}");
                let bound = tod_sim::liveness::bound(&plan.expected, plan.arrivals().len(), 1);
                assert!(bound <= 600, "{at}: the liveness bound {bound}");
                assert_eq!(plan.expected.tasks.len(), plan.tasks.len(), "{at}");
                let reorder = shape.profile.words(seed).contains(&Word::Reorder);
                for task in &plan.tasks {
                    check_task(task, sizes.rows, reorder, &at);
                    for row in &task.rows {
                        match row {
                            RowPlan::Wait(wait) if case == I3 => {
                                classes.insert(format!("{:?}", wait.arrives));
                            }
                            RowPlan::Wait(_) if case == I6_CRASH => {
                                kinds.insert("wait");
                            }
                            RowPlan::Effect(_) if case == I6_CRASH => {
                                kinds.insert("effect");
                            }
                            _ => {}
                        }
                    }
                }
                let findings: Vec<_> = plan.tasks.iter().filter_map(|task| task.finding).collect();
                assert_eq!(findings, (0..plan.findings).collect::<Vec<_>>(), "{at}");
                let count = u64::try_from(plan.findings).expect("a small count");
                assert!((sizes.tasks.0..=sizes.tasks.1).contains(&count), "{at}");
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
        let all = ["Early", "Late", "Never", "Racing"].map(String::from);
        assert_eq!(classes, BTreeSet::from(all), "the classes of sim::i3::");
        assert_eq!(
            kinds,
            BTreeSet::from(["effect", "wait"]),
            "the row kinds of the crash case"
        );
    }

    fn refusal(shape: &Shape) -> Option<String> {
        let drawn = catch_unwind(AssertUnwindSafe(|| TaskPlan::new(shape, I6_STALE, 0)));
        let payload = drawn.err()?;
        let text = payload.downcast_ref::<&str>().map(ToString::to_string);
        text.or_else(|| payload.downcast_ref::<String>().cloned())
    }

    const BASE: Shape = Shape {
        slots: (2, 2),
        tasks: (2, 3),
        rows: Rows::Mixed,
        goal_pair: false,
        cancel: false,
        both: false,
        ahead: false,
        profile: Profile {
            episodes: &[],
            drawn_crashes: false,
            all_words: false,
        },
    };

    #[test]
    fn a_shape_that_drops_its_workload_is_refused() {
        const TASKS: &str = "a shape holds one to four tasks";
        const SLOTS: &str = "a shape holds one to three slots";
        const MIXED: &str = "`both` draws mixed rows";
        const ASKED: &str = "`both` and `cancel` ask a finding-serving task each";
        let goals = |tasks| Shape {
            tasks,
            goal_pair: true,
            ..BASE
        };
        let refused = [
            (
                Shape {
                    rows: Rows::Waits,
                    both: true,
                    ..BASE
                },
                MIXED,
            ),
            (
                Shape {
                    rows: Rows::Effects,
                    both: true,
                    ..BASE
                },
                MIXED,
            ),
            (
                Shape {
                    tasks: (1, 2),
                    both: true,
                    cancel: true,
                    ..BASE
                },
                ASKED,
            ),
            (
                Shape {
                    cancel: true,
                    ..goals((0, 2))
                },
                ASKED,
            ),
            (
                Shape {
                    both: true,
                    ..goals((0, 2))
                },
                ASKED,
            ),
            (goals((6, 6)), TASKS),
            (goals((1, 3)), TASKS),
            (goals((u64::MAX, u64::MAX)), TASKS),
            (
                Shape {
                    tasks: (3, 1),
                    ..BASE
                },
                TASKS,
            ),
            (
                Shape {
                    tasks: (8, 8),
                    rows: Rows::Waits,
                    ..BASE
                },
                TASKS,
            ),
            (
                Shape {
                    tasks: (0, 0),
                    ..BASE
                },
                TASKS,
            ),
            (
                Shape {
                    slots: (3, 2),
                    ..BASE
                },
                SLOTS,
            ),
            (
                Shape {
                    slots: (0, 2),
                    ..BASE
                },
                SLOTS,
            ),
            (
                Shape {
                    slots: (2, u64::MAX),
                    ..BASE
                },
                SLOTS,
            ),
        ];
        for (shape, text) in refused {
            assert_eq!(refusal(&shape).as_deref(), Some(text), "{shape:?}");
        }
        assert_eq!(refusal(&BASE), None);
        for (shape, _, _) in SHAPES {
            assert_eq!(refusal(shape), None, "{shape:?}");
        }
    }

    #[test]
    fn a_racing_completion_is_released_by_its_registration_in_flight() {
        let fixture = Fixture {
            sources: vec![FixtureSource {
                source: tod_sim::plan_tasks::source(),
                stale_after_ms: 60_000,
            }],
            destinations: vec![destination(0)],
            subjects: 0,
        };
        let world = World::new(1, STORE_START, fixture);
        let id = |n| CorrelationId::mint(STORE_START, n).expect("an id");
        let (correlation, other) = (id(7), id(8));
        let row = |arrives| WaitRow {
            correlation,
            after_ms: 5_000,
            arrives,
        };
        let ready = |arrives, marks: &[Mark]| {
            let push = row(arrives).completion(&completion(0, 0)).expect("a push");
            let view = View {
                world: &world,
                pushed: 0,
                in_flight: marks,
            };
            (push.ready)(&view)
        };
        let mark = |verb| Mark {
            slot: SlotId(0),
            verb,
            lease: None,
        };
        let step = |waits| Verb::CommitStep {
            then: tod_core::verbs::StepEnd::Continue,
            handled: Vec::new(),
            waits,
            destinations: Vec::new(),
        };
        for marks in [
            vec![mark(Verb::RegisterWait(correlation))],
            vec![mark(step(vec![correlation]))],
        ] {
            assert!(ready(Arrives::Racing, &marks), "{marks:?}");
            assert!(!ready(Arrives::Late, &marks), "{marks:?}");
        }
        for marks in [
            Vec::new(),
            vec![mark(Verb::RegisterWait(other))],
            vec![mark(step(vec![other]))],
        ] {
            assert!(!ready(Arrives::Racing, &marks), "{marks:?}");
            assert!(!ready(Arrives::Late, &marks), "{marks:?}");
        }
        let task = TaskId::mint(STORE_START, 1).expect("an id");
        let scope = ScopeId::mint(STORE_START, 2).expect("an id");
        let deadline = Timestamp::from_millis(STORE_START.as_millis() + 5_000);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let compartment = CompartmentId::of(scope);
        let wait = Wait::new(
            correlation,
            task,
            trigger,
            deadline,
            rule,
            scope,
            compartment,
            STORE_START,
        );
        let put = Transaction::new().put(Record::Wait(wait), Expect::Absent);
        world
            .host()
            .record_store()
            .commit(put)
            .expect("the wait is stored");
        for arrives in [Arrives::Racing, Arrives::Late] {
            assert!(ready(arrives, &[]), "{arrives:?}");
        }
    }

    /// The liveness phase once ended with the store clock on a stored lease expiry, and an end condition
    /// failed at these seeds; the phase now moves one millisecond past such an expiry. These replays are smoke
    /// runs that assert the run passes; the regression of the rule itself is the engine's unit test
    /// `a_lease_expiry_at_the_store_time_moves_the_clock_past_it`, which observes the clock reach the expiry and
    /// move one millisecond past it.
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
    /// time is the destination that answers twice or late. Beside the specification's list stand
    /// `step.named_stored` in `sim::i2::` and again in `sim::i3::`; `wait.racing`, `row12.minus_one`,
    /// `wait.timeout_at_deadline` and `wait.again` in `sim::i3::`; and `wait.park` in any case of the file.
    const WITNESSES: [(&str, Option<&str>); 38] = [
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
        (waits::ROW_6_COMPLETION, Some("sim::i3::")),
        (waits::ROW_6_TIMEOUT, Some("sim::i3::")),
        (waits::ROW_12_CLOCK_ALONE, Some("sim::i3::")),
        (roles::LATE_RECORD_RECEIPT, Some("sim::i2::")),
        (roles::LATE_RECONCILE, Some("sim::i2::")),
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
        graded!(
            every_word_at_once_passes_the_whole_oracle,
            tod_sim::replay_cases::CASES
        );
        graded!(
            each_edited_value_is_rejected_by_exactly_its_clause,
            tod_sim::replay_cases::CASES
        );
    }
}
