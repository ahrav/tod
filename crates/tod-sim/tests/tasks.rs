//! The graded cases of the `tasks` scenario, printed as `sim::i2::` and `acceptance::p10::`, and the sweep of this file's witnesses. Each case reads its seed through
//! `tod_sim::seed::read_seed` and fails by its own assertion with the text that `run_case` returns. A failure
//! replays with `TOD_SEED=<seed> cargo test -p tod-sim -- <case> --exact`.

use std::io;

use tod_sim::report::{Case, Report, run_case};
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
        graded!($name, crate::cases());
    };
    ($name:ident, $cases:expr) => {
        #[test]
        fn $name() {
            let path = crate::path(concat!(module_path!(), "::", stringify!($name)));
            let _report = crate::graded(&$cases, path);
        }
    };
}

mod sim {
    mod i2 {
        graded!(one_action_one_write_across_workers);
    }
}

use tod_sim::replay_cases::{ALL_WORDS, ALL_WORDS_SHAPE};

/// The plan's rules over seeds 0 to 63, and seeds that failed while this file's cases were built.
mod plan {
    use std::collections::BTreeSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_core::predicates::RowKind;
    use tod_core::records::DestinationId;
    use tod_sim::faults::COHORTS;
    use tod_sim::plan_tasks::{Closing, RowPlan, Shape, TaskPlan, delivery, destination};
    use tod_sim::report::{Oracle, Word};
    use tod_sim::roles::tasks::{KIND_RECEIPT_VERB, witness};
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
                    let to: Vec<usize> = task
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
                    let ids: BTreeSet<DestinationId> =
                        to.iter().map(|&to| destination(to)).collect();
                    assert_eq!(ids.len(), task.rows.len(), "{at}: distinct destinations");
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
    fn the_plans_of_the_seeds_reach_the_sizes_of_their_shape() {
        for (shape, case) in [(I2_SHAPE, I2), (crate::ALL_WORDS_SHAPE, crate::ALL_WORDS)] {
            let plans: Vec<TaskPlan> = (0..64)
                .map(|seed| TaskPlan::new(&shape, case, seed))
                .collect();
            let slots: BTreeSet<usize> = plans.iter().map(|plan| plan.slots).collect();
            assert_eq!(slots, BTreeSet::from([2, 3]), "{case}: slots");
            let tasks: BTreeSet<usize> = plans.iter().map(|plan| plan.tasks.len()).collect();
            assert_eq!(tasks, BTreeSet::from([3, 4]), "{case}: tasks");
            let findings = || {
                let tasks = plans.iter().flat_map(|plan| &plan.tasks);
                tasks.filter(|task| task.finding.is_some())
            };
            let rows: BTreeSet<usize> = findings().map(|task| task.rows.len()).collect();
            assert_eq!(rows, BTreeSet::from([1, 2]), "{case}: rows of a task");
            let first = findings().map(|task| {
                let RowPlan::Effect(to) = task.rows[0];
                to
            });
            let first: BTreeSet<usize> = first.collect();
            assert_eq!(
                first,
                BTreeSet::from([0, 1]),
                "{case}: the first row's destination"
            );
            let closing = |verb| plans.iter().any(|plan| plan.closing == verb);
            assert!(
                closing(Closing::RecordReceipt) && closing(Closing::Reconcile),
                "{case}: the closing verbs"
            );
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
            assert!(
                count(witness::ROW_3_SUCCESSOR) <= count(witness::ROW_3_AGAIN),
                "seed {seed}: a successor's credit beside no repeated request"
            );
            let records = report.trace.records().iter();
            let receipts = records.filter(|d| (d.kind, d.value) == (KIND_RECEIPT_VERB, 0));
            let receipts = u64::try_from(receipts.count()).expect("a count fits in u64");
            assert!(
                count(witness::RECEIPT_AGAIN) <= receipts,
                "seed {seed}: a repeated receipt beside no record_receipt draw"
            );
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
    /// failed I2.m at seed 45 of the first draft's schedule; the phase now moves one millisecond past such an
    /// expiry. With each slot's role order drawn, seeds 10 and 15 reach that state, and each fails I2.m where
    /// the phase skips an instant equal to the store's time.
    #[test]
    fn a_lease_expiry_at_the_store_s_time_is_passed() {
        for seed in [45, 10, 15] {
            let report = run_shape(&I2_SHAPE, I2, seed, Oracle::On);
            assert_eq!(
                report.failure,
                None,
                "seed {seed}: {}",
                report.failure_text().unwrap_or_default()
            );
        }
    }
}

mod witness {
    use tod_sim::engine::witness as engine;
    use tod_sim::faults::{KIND_FIRED, Profile};
    use tod_sim::plan_tasks::Shape;
    use tod_sim::report::{Case, Decision, Oracle, sweep};
    use tod_sim::roles::tasks::witness as roles;
    use tod_sim::scenarios::tasks::{I2, I2_SHAPE, run_shape};

    /// The effect-row cases must reach `step.named_stored` in addition to the wrong-kernel table rows.
    const WITNESSES: [(&str, Option<&str>); 19] = [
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
        (engine::EPISODE_4, Some("sim::i2::")),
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

    /// The names of the cases whose run at the oracle seed with the oracle off holds a premise or an accepted
    /// count. A run with the oracle off judges nothing, so both maps of its report are empty.
    fn judged_with_the_oracle_off(cases: &[Case]) -> Vec<&'static str> {
        let judged = |case: &&Case| {
            let off = (case.run)(ORACLE_SEED, Oracle::Off);
            !(off.premises.is_empty() && off.accepted.is_empty())
        };
        cases.iter().filter(judged).map(|case| case.name).collect()
    }

    #[test]
    fn dev_seeds_reach_every_witness() {
        let premises = [("end_work", "sim::i2::")];
        let found = sweep(&crate::cases(), ORACLE_SEED, &WITNESSES, &premises);
        assert!(found.is_empty(), "{}", found.join("\n"));
        let judged = judged_with_the_oracle_off(&crate::cases());
        assert!(judged.is_empty(), "judged with the oracle off: {judged:?}");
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

    #[test]
    fn a_case_that_ignores_its_mode_is_judged_with_the_oracle_off() {
        let always_on = Case {
            name: I2,
            invariant: 2,
            run: |seed, _| run_shape(&I2_SHAPE, I2, seed, Oracle::On),
        };
        assert_eq!(judged_with_the_oracle_off(&[always_on]), [I2]);
    }

    /// `episode4` counts episode 4 firings. The episodes 1 and 3 profile isolates drawn lost answers, which
    /// must leave `episode4` at zero.
    #[test]
    fn episode_4_s_counter_counts_each_firing_of_the_episode() {
        let drawn_alone = Shape {
            profile: Profile {
                episodes: &[1, 3],
                ..I2_SHAPE.profile
            },
            ..I2_SHAPE
        };
        for (shape, name) in [
            (I2_SHAPE, "episodes 1, 3 and 4"),
            (drawn_alone, "episodes 1 and 3"),
        ] {
            for seed in 0..64 {
                let report = run_shape(&shape, I2, seed, Oracle::Off);
                let fires = |d: &&Decision| d.kind == KIND_FIRED && d.value == 4;
                let fired = report.trace.records().iter().filter(fires).count();
                let counted = report.witnesses.get(engine::EPISODE_4).copied();
                let fired = u64::try_from(fired).expect("a count fits in u64");
                assert_eq!(counted.unwrap_or(0), fired, "{name}, seed {seed}");
            }
        }
    }
}

mod setup {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use tod_sim::faults::Profile;
    use tod_sim::plan_tasks::Shape;
    use tod_sim::report::{Case, FailureId, Oracle};
    use tod_sim::scenarios::tasks::{I2_SHAPE, run_shape};
    use tod_sim::seed::read_seed;

    const SIZES: &str = "setup::a_shape_outside_the_sizes";
    const EPISODE: &str = "setup::an_episode_outside_the_four";

    fn outside_the_sizes(seed: u64, oracle: Oracle) -> tod_sim::report::Report {
        let shape = Shape {
            slots: (3, 2),
            ..I2_SHAPE
        };
        run_shape(&shape, SIZES, seed, oracle)
    }

    fn outside_the_episodes(seed: u64, oracle: Oracle) -> tod_sim::report::Report {
        let profile = Profile {
            episodes: &[5],
            ..I2_SHAPE.profile
        };
        let shape = Shape {
            profile,
            ..I2_SHAPE
        };
        run_shape(&shape, EPISODE, seed, oracle)
    }

    #[test]
    fn a_setup_that_panics_inside_graded_yields_its_report() {
        let case = |name, run| Case {
            name,
            invariant: 2,
            run,
        };
        let cases = [
            case(SIZES, outside_the_sizes),
            case(EPISODE, outside_the_episodes),
        ];
        let seed = read_seed().expect("a seed");
        for case in &cases {
            let name = case.name;
            let failed = catch_unwind(AssertUnwindSafe(|| crate::graded(&cases, name)));
            let text = failed
                .err()
                .and_then(|panic| panic.downcast::<String>().ok());
            let text = text.map(|text| *text);
            let report = (case.run)(seed, Oracle::On);
            assert_eq!((report.case, report.seed), (name, seed));
            let id = report.failure.as_ref().map(|failure| &failure.id);
            assert_eq!(id, Some(&FailureId::Panic), "{name}");
            assert_eq!(text, report.failure_text(), "{name}");
            let text = text.unwrap_or_default();
            for part in [
                format!("case {name} failed at seed {seed}\n"),
                "\nfailure: panic: ".to_owned(),
                format!("TOD_SEED={seed} cargo test -p tod-sim -- {name} --exact"),
            ] {
                assert!(text.contains(&part), "{name}: {text}");
            }
        }
        let sizes = outside_the_sizes(seed, Oracle::On).failure;
        let sizes = sizes.map(|failure| failure.detail);
        assert_eq!(sizes.as_deref(), Some("shape.slots 3..=2 outside 2..=3"));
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
