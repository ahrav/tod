//! The graded cases of the `tasks` scenario, printed as `sim::i2::` and `acceptance::p10::`, and the sweep of this file's witnesses. Each case reads its seed through
//! `tod_sim::seed::read_seed` and fails by its own assertion with the text that `run_case` returns. A failure
//! replays with `TOD_SEED=<seed> cargo test -p tod-sim -- <case> --exact`.

use std::io::{self, Write as _};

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
        Err(text) => {
            // Libtest captures the panic. Write to process stderr for graders that read it directly.
            let detail = text.strip_suffix('\n').unwrap_or(&text);
            let _ = writeln!(io::stderr().lock(), "{detail}");
            panic!("{text}");
        }
    }
}

#[test]
fn graded_failure_reaches_stderr_under_capture() {
    use tod_sim::report::{Decision, Failure, FailureId, Oracle};

    const NAME: &str = "graded_failure_reaches_stderr_under_capture";
    const CHILD: &str = "TOD_SIM_GRADED_STDERR_CHILD";
    let case = Case {
        name: NAME,
        invariant: 2,
        run: |seed, _| {
            let mut report = Report::new(NAME, seed);
            report.trace.push(Decision {
                kind: 1,
                slot: 0,
                call: 1,
                value: 2,
            });
            report.failure = Some(Failure {
                id: FailureId::NotLive,
                detail: "fixture did not settle".into(),
            });
            report
        },
    };
    if std::env::var_os(CHILD).is_some() {
        let _report = graded(&[case], NAME);
        return;
    }
    let seed = 7;
    let child = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", NAME])
        .env(CHILD, "1")
        .env("TOD_SEED", seed.to_string())
        .env_remove("RUST_TEST_NOCAPTURE")
        .output()
        .expect("run the graded failure under libtest capture");
    assert!(
        !child.status.success(),
        "the graded failure must fail the test"
    );
    let report = (case.run)(seed, Oracle::On);
    let detail = report.failure_text().expect("the fixture fails");
    assert_eq!(
        String::from_utf8_lossy(&child.stderr),
        format!("{}\n{detail}", report.line())
    );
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
    mod i3 {
        graded!(waits_settle_once_under_racing_settlers);
    }
    mod i4 {
        graded!(
            a_bind_and_a_send_commit_under_the_stored_authority,
            tod_sim::cases::all()
        );
        graded!(
            a_size_refusal_rests_on_one_state_of_the_chain,
            tod_sim::cases::all()
        );
        graded!(
            a_finish_reads_again_the_counted_rows_its_commit_has_no_room_for,
            tod_sim::cases::all()
        );
    }
    mod i6 {
        graded!(two_workers_crash_one_other_finishes);
        graded!(stale_holder_is_fenced_inside_a_verb);
        graded!(a_step_over_the_bound_is_refused_under_its_lease);
        graded!(a_worker_runs_the_plan_s_rows);
        graded!(a_worker_runs_the_plan_s_rows_by_pages_of_two);
        graded!(a_worker_runs_a_task_at_the_restart_bound_behind_its_rest);
    }
    mod i11 {
        graded!(each_receipt_and_error_walks_to_the_event_that_started_its_task);
        graded!(
            a_writer_that_records_no_cause_is_rejected,
            tod_sim::replay_cases::CASES
        );
    }
}

#[test]
fn each_listed_case_outside_the_burst_scenario_is_a_test_of_this_file() {
    let list = |only_ignored: bool| {
        let exe = std::env::current_exe().expect("the test binary");
        let mut command = std::process::Command::new(exe);
        command.args(["--list", "--format", "terse"]);
        if only_ignored {
            command.arg("--ignored");
        }
        let listing = command.output().expect("list the tests of this binary");
        assert!(listing.status.success(), "the listing failed: {listing:?}");
        String::from_utf8(listing.stdout).expect("a listing in UTF-8")
    };
    let (listed, ignored) = (list(false), list(true));
    let names = |listed: &str| -> Vec<String> {
        let names = listed
            .lines()
            .filter_map(|line| line.strip_suffix(": test"));
        names.map(str::to_owned).collect()
    };
    let ignored = names(&ignored);
    let tests: Vec<String> = names(&listed)
        .into_iter()
        .filter(|name| !ignored.contains(name))
        .collect();
    let burst = tod_sim::scenarios::burst::cases();
    let graded = |name: &str| {
        burst.iter().any(|case| case.name == name) || tests.iter().any(|test| test == name)
    };
    let cases = tod_sim::cases::all();
    let missing: Vec<&str> = cases.iter().map(|case| case.name).collect();
    let missing: Vec<&str> = missing.into_iter().filter(|name| !graded(name)).collect();
    assert_eq!(
        missing,
        Vec::<&str>::new(),
        "a replay command of these runs no test"
    );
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
    use tod_sim::plan_waits::{Class, DEADLINES_MS, Rows, WaitRow, Waits, correlation};
    use tod_sim::report::{Decision, Oracle, Word};
    use tod_sim::roles::tasks::{KIND_RECEIPT_VERB, witness};
    use tod_sim::roles::waits::witness::WAIT_AGAIN;
    use tod_sim::scenarios::tasks::{I2, I2_SHAPE, run_shape};
    use tod_sim::scenarios::waits;
    use tod_sim::seed::cohort;

    fn registered(name: &str) -> tod_sim::report::Case {
        let mut cases = waits::cases().into_iter();
        let case = cases.find(|case| case.name == name);
        case.unwrap_or_else(|| panic!("{name} is registered"))
    }

    /// Literal bounds keep the test's size limits independent of the planner's constants.
    #[test]
    fn each_plan_keeps_its_sizes() {
        let by_cohort = Shape {
            profile: tod_sim::faults::Profile {
                all_words: false,
                ..crate::ALL_WORDS_SHAPE.profile
            },
            ..crate::ALL_WORDS_SHAPE
        };
        let shapes = [
            (I2_SHAPE, I2, 2, 1),
            (crate::ALL_WORDS_SHAPE, crate::ALL_WORDS, 2, 1),
            (by_cohort, "plan::early_first_by_cohort", 2, 1),
            (waits::I3_SHAPE, waits::I3, 0, 0),
            (waits::I6_CRASH_SHAPE, waits::I6_CRASH, 0, 0),
            (waits::I6_STALE_SHAPE, waits::I6_STALE, 0, 1),
            (waits::I11_SHAPE, waits::I11, 0, 0),
        ];
        for (shape, case, goal_tasks, cancel_set) in shapes {
            let mut forced_rows = BTreeSet::new();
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
                assert_eq!(plan.ahead, shape.waits.ahead, "{at}");
                let reorder = shape.profile.words(seed).contains(&Word::Reorder);
                let mut kinds = BTreeSet::new();
                let mut ids = BTreeSet::new();
                for (ordinal, task) in plan.tasks.iter().enumerate() {
                    assert!((1..=3).contains(&task.rows.len()), "{at}");
                    let expected = &plan.expected.tasks[ordinal];
                    assert_eq!(expected.cancelled, task.cancelled, "{at}");
                    assert_eq!(expected.rows.len(), task.rows.len(), "{at}");
                    let mut to = Vec::new();
                    for (row, (planned, kind)) in expected.rows.iter().zip(&task.rows).enumerate() {
                        assert_eq!(planned.delivery, delivery(ordinal, row), "{at}");
                        let named = match *kind {
                            RowPlan::Effect(at) => {
                                to.push(destination(at));
                                kinds.insert("effect");
                                RowKind::Effect(destination(at))
                            }
                            RowPlan::Wait(wait) => {
                                kinds.insert("wait");
                                assert!(ids.insert(wait.correlation), "{at}: a shared id");
                                let forced = shape.waits.early_first
                                    && reorder
                                    && task.finding == Some(0)
                                    && row == 0;
                                check_wait(
                                    &at,
                                    wait,
                                    (ordinal, row),
                                    shape.waits.ahead,
                                    reorder,
                                    forced,
                                );
                                RowKind::Wait(wait.correlation)
                            }
                        };
                        assert_eq!(planned.kind, named, "{at}");
                    }
                    let named = ["mail", "tracker"].map(|name| DestinationId::new(name).ok());
                    assert!(
                        to.iter().all(|to| named.contains(&Some(to.clone()))),
                        "{at}"
                    );
                    let ids: BTreeSet<&DestinationId> = to.iter().collect();
                    assert!(
                        to.len() <= 2 && ids.len() == to.len(),
                        "{at}: distinct destinations"
                    );
                    if task.cancelled {
                        assert!(!to.is_empty(), "{at}: a cancelled task has an effect row");
                    }
                }
                let expected_kinds: BTreeSet<&str> = match shape.waits.rows {
                    Rows::Effects => ["effect"].into(),
                    Rows::Waits => ["wait"].into(),
                    Rows::Mixed => ["effect", "wait"].into(),
                };
                assert_eq!(kinds, expected_kinds, "{at}");
                if shape.waits.early_first {
                    let first = plan.tasks.iter().find(|task| task.finding == Some(0));
                    let row = first.and_then(|task| task.rows.first()).copied();
                    let early =
                        matches!(row, Some(RowPlan::Wait(w)) if w.class == Class::Early && w.ahead);
                    assert_eq!(
                        early, reorder,
                        "{at}: the first wait row is early and ahead where the run enables reorder"
                    );
                    assert!(
                        reorder || !shape.profile.all_words,
                        "{at}: every word is enabled"
                    );
                    forced_rows.insert(early);
                }
                let findings: Vec<_> = plan.tasks.iter().filter_map(|task| task.finding).collect();
                assert_eq!(findings, (0..plan.findings).collect::<Vec<_>>(), "{at}");
                let goals = plan.tasks.iter().filter(|task| task.finding.is_none());
                assert_eq!(
                    goals.clone().count(),
                    if shape.goal_pair { 2 } else { 0 },
                    "{at}"
                );
                assert_eq!(
                    goals.clone().count(),
                    goal_tasks,
                    "{at}: goal-serving tasks"
                );
                assert!(goals.clone().all(|task| !task.cancelled), "{at}");
                let cancelled = plan.tasks.iter().filter(|task| task.cancelled).count();
                assert_eq!(cancelled, usize::from(shape.cancel), "{at}");
                assert_eq!(cancelled, cancel_set, "{at}: cancelled tasks");
            }
            let expected_rows: BTreeSet<bool> = match shape.waits.early_first {
                true if shape.profile.all_words => [true].into(),
                true => [false, true].into(),
                false => BTreeSet::new(),
            };
            assert_eq!(
                forced_rows, expected_rows,
                "{case}: the seeds with a forced early row and those without"
            );
        }
    }

    fn check_wait(
        at: &str,
        wait: WaitRow,
        (ordinal, row): (usize, usize),
        ahead: bool,
        reorder: bool,
        forced: bool,
    ) {
        assert_eq!(wait.correlation, correlation(ordinal, row), "{at}");
        assert!(DEADLINES_MS.contains(&wait.deadline_ms), "{at}");
        assert_eq!(wait.ahead, ahead || forced, "{at}: row {ordinal}.{row}");
        if forced {
            assert_eq!(wait.class, Class::Early, "{at}: the forced early row");
        } else if !reorder {
            assert_ne!(wait.class, Class::Early, "{at}: reorder is off");
            let short = wait.deadline_ms < 20_000;
            assert!(wait.class == Class::Never || !short, "{at}: reorder is off");
        }
    }

    #[test]
    fn the_wait_rows_draw_each_class_and_deadline_and_the_trace_holds_the_plan() {
        use tod_sim::plan_waits::{KIND_PLAN, KIND_PLAN_DEADLINE};
        let (mut classes, mut deadlines) = (BTreeSet::new(), BTreeSet::new());
        for seed in 0..64 {
            let plan = TaskPlan::new(&waits::I3_SHAPE, waits::I3, seed);
            for row in plan.tasks.iter().flat_map(|task| &task.rows) {
                if let RowPlan::Wait(wait) = row {
                    classes.insert(wait.class);
                    deadlines.insert(wait.deadline_ms);
                }
            }
            let report = run_shape(&waits::I3_SHAPE, waits::I3, seed, Oracle::Off);
            let plans =
                |d: &&tod_sim::report::Decision| (KIND_PLAN..=KIND_PLAN_DEADLINE).contains(&d.kind);
            let recorded: Vec<(u16, u64)> = report
                .trace
                .records()
                .iter()
                .filter(plans)
                .map(|d| (d.kind, d.value))
                .collect();
            assert_eq!(recorded, plan.decisions(), "seed {seed}");
        }
        assert_eq!(classes.len(), 4, "{classes:?}");
        assert_eq!(deadlines.into_iter().collect::<Vec<_>>(), DEADLINES_MS);
    }

    /// Each `Profile` describes one wait-row case.
    struct Profile {
        name: &'static str,
        shape: Shape,
        mixed: bool,
        ahead: bool,
        cancels: usize,
        episodes: &'static [u8],
        crashes: bool,
        slots: (usize, usize),
        tasks: (usize, usize),
    }

    const PROFILES: [Profile; 4] = [
        Profile {
            name: waits::I3,
            shape: waits::I3_SHAPE,
            mixed: false,
            ahead: false,
            cancels: 0,
            episodes: &[],
            crashes: true,
            slots: (2, 3),
            tasks: (1, 4),
        },
        Profile {
            name: waits::I6_CRASH,
            shape: waits::I6_CRASH_SHAPE,
            mixed: true,
            ahead: false,
            cancels: 0,
            episodes: &[3],
            crashes: true,
            slots: (2, 2),
            tasks: (1, 4),
        },
        Profile {
            name: waits::I6_STALE,
            shape: waits::I6_STALE_SHAPE,
            mixed: true,
            ahead: true,
            cancels: 1,
            episodes: &[2],
            crashes: false,
            slots: (2, 2),
            tasks: (1, 4),
        },
        Profile {
            name: waits::I11,
            shape: waits::I11_SHAPE,
            mixed: true,
            ahead: false,
            cancels: 0,
            episodes: &[3],
            crashes: true,
            slots: (2, 2),
            tasks: (2, 4),
        },
    ];

    #[test]
    fn each_wait_case_records_its_plan_and_runs_its_profile() {
        use tod_sim::faults::KIND_EPISODE;
        use tod_sim::plan_tasks::Closing;
        use tod_sim::plan_waits::{KIND_PLAN, KIND_PLAN_DEADLINE, KIND_PLAN_ROW, KIND_PLAN_TASK};
        let codes = [Class::Early, Class::Racing, Class::Late, Class::Never];
        let registered = waits::cases();
        for profile in PROFILES {
            let Profile {
                name,
                shape,
                mixed,
                ahead,
                cancels,
                episodes,
                crashes,
                slots,
                tasks,
            } = profile;
            let case = registered.iter().find(|case| case.name == name);
            let case = case.unwrap_or_else(|| panic!("{name} is registered"));
            assert_eq!(shape.profile.episodes, episodes, "{name}");
            assert_eq!(shape.profile.drawn_crashes, crashes, "{name}");
            let (mut slot_counts, mut task_counts) = (BTreeSet::new(), BTreeSet::new());
            let (mut selected, mut drawn) = (BTreeSet::new(), false);
            for seed in 0..64 {
                let at = format!("{name} seed {seed}");
                let report = (case.run)(seed, Oracle::Off);
                let cohort_words = COHORTS[usize::from(cohort(seed))].iter().copied();
                assert_eq!(
                    report.enabled_words,
                    cohort_words.collect(),
                    "{at}: enabled words"
                );
                let digit = (seed / 8) % 8;
                let number: u8 = match digit {
                    1 => 1,
                    2..=4 => 2,
                    5 => 3,
                    6 => 4,
                    _ => 0,
                };
                let aimed = seed % 8 != 0 && episodes.contains(&number);
                let mut plan_records = report.trace.records().iter();
                let episode = plan_records.find(|d| d.kind == KIND_EPISODE);
                assert_eq!(
                    episode.map(|d| d.value),
                    Some(if aimed { digit } else { 0 }),
                    "{at}: the episode the registered case selects"
                );
                let crashed = report.words.contains(&Word::Crash);
                if aimed {
                    selected.insert(number);
                }
                if !(aimed && matches!(number, 1 | 3)) {
                    assert!(crashes || !crashed, "{at}: a drawn crash");
                    drawn |= crashed;
                }
                let plan = TaskPlan::new(&shape, name, seed);
                assert!((slots.0..=slots.1).contains(&plan.slots), "{at}");
                slot_counts.insert(plan.slots);
                task_counts.insert(plan.tasks.len());
                let records = report.trace.records();
                let used: BTreeSet<u16> = records.iter().map(|d| d.slot).collect();
                let used: Vec<usize> = used
                    .into_iter()
                    .filter(|&slot| slot != Decision::NO_SLOT)
                    .map(usize::from)
                    .collect();
                assert_eq!(used, (0..plan.slots).collect::<Vec<_>>(), "{at}");
                let kinds = KIND_PLAN..=KIND_PLAN_DEADLINE;
                let mut plans = records.iter().filter(|d| kinds.contains(&d.kind));
                let mut next = |kind: u16| {
                    let record = plans.next().unwrap_or_else(|| panic!("{at}: no record"));
                    assert_eq!(record.kind, kind, "{at}");
                    record.value
                };
                let wide = |value: usize| u64::try_from(value).expect("small");
                let head = next(KIND_PLAN);
                let closing = u64::from(plan.closing == Closing::Reconcile);
                assert_eq!(head, (wide(plan.slots) << 32) | closing, "{at}");
                let mut found = BTreeSet::new();
                for (ordinal, task) in plan.tasks.iter().enumerate() {
                    let value = next(KIND_PLAN_TASK);
                    let finding = task.finding.map_or(0, |finding| wide(finding) + 1);
                    assert_eq!(value >> 32, finding, "{at}");
                    assert_eq!((value >> 16) & 0xffff, u64::from(task.cancelled), "{at}");
                    assert_eq!(value & 0xffff, wide(task.rows.len()), "{at}");
                    for (row, kind) in task.rows.iter().enumerate() {
                        let value = next(KIND_PLAN_ROW);
                        let place = (wide(ordinal) << 40) | (wide(row) << 32);
                        assert_eq!(value & !0xffff_ffff, place, "{at}");
                        match *kind {
                            RowPlan::Effect(to) => {
                                found.insert("effect");
                                assert_eq!(value & 0xffff_ffff, wide(to), "{at}");
                            }
                            RowPlan::Wait(wait) => {
                                found.insert("wait");
                                assert_eq!(wait.ahead, ahead, "{at}");
                                let code = (value >> 8) & 0xff;
                                let class = codes[usize::try_from(code).expect("small")];
                                let bits = (1 << 31) | (code << 8) | u64::from(wait.ahead);
                                assert_eq!(
                                    (value & 0xffff_ffff, class),
                                    (bits, wait.class),
                                    "{at}"
                                );
                                assert_eq!(next(KIND_PLAN_DEADLINE), wait.deadline_ms, "{at}");
                            }
                        }
                    }
                }
                assert!(plans.next().is_none(), "{at}: a record outside the plan");
                let expected: BTreeSet<&str> = if mixed {
                    ["effect", "wait"].into()
                } else {
                    ["wait"].into()
                };
                assert_eq!(found, expected, "{at}");
                assert_eq!(plan.ahead, ahead, "{at}");
                let cancelled = plan.tasks.iter().filter(|task| task.cancelled).count();
                assert_eq!(cancelled, cancels, "{at}");
            }
            assert_eq!(slot_counts, (slots.0..=slots.1).collect(), "{name}: slots");
            assert_eq!(task_counts, (tasks.0..=tasks.1).collect(), "{name}: tasks");
            assert_eq!(
                selected,
                episodes.iter().copied().collect(),
                "{name}: each listed episode is selected at some seed"
            );
            assert_eq!(
                drawn, crashes,
                "{name}: a crash at some seed whose episode crashes no slot"
            );
        }
    }

    #[test]
    fn the_plans_of_the_seeds_reach_the_sizes_of_their_shape() {
        let shapes = [
            (I2_SHAPE, I2, 2),
            (crate::ALL_WORDS_SHAPE, crate::ALL_WORDS, 3),
        ];
        for (shape, case, most) in shapes {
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
            assert_eq!(rows, (1..=most).collect(), "{case}: rows of a task");
            let first = findings().filter_map(|task| {
                task.rows.iter().find_map(|row| match row {
                    RowPlan::Effect(to) => Some(*to),
                    RowPlan::Wait(_) => None,
                })
            });
            let first: BTreeSet<usize> = first.collect();
            assert_eq!(
                first,
                BTreeSet::from([0, 1]),
                "{case}: the first effect row's destination"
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
            (
                Shape {
                    waits: Waits {
                        rows: Rows::Waits,
                        ahead: false,
                        early_first: false,
                    },
                    ..I2_SHAPE
                },
                "shape.waits: wait rows alone beside a cancel set or a goal pair",
            ),
            (
                Shape {
                    goal_pair: false,
                    tasks: (1, 4),
                    waits: Waits {
                        rows: Rows::Waits,
                        ahead: false,
                        early_first: false,
                    },
                    ..I2_SHAPE
                },
                "shape.waits: wait rows alone beside a cancel set or a goal pair",
            ),
            (
                Shape {
                    waits: Waits {
                        rows: Rows::Effects,
                        ahead: true,
                        early_first: true,
                    },
                    ..I2_SHAPE
                },
                "shape.waits: early_first without wait rows",
            ),
            (
                Shape {
                    tasks: (0, 2),
                    goal_pair: false,
                    cancel: false,
                    waits: Waits {
                        rows: Rows::Mixed,
                        ahead: false,
                        early_first: false,
                    },
                    ..I2_SHAPE
                },
                "shape.tasks 0..=2 outside 1..=4",
            ),
        ];
        for (shape, message) in shapes {
            let refused = catch_unwind(AssertUnwindSafe(|| TaskPlan::new(&shape, I2, 0)));
            let text = refused
                .err()
                .and_then(|panic| match panic.downcast::<String>() {
                    Ok(text) => Some(*text),
                    Err(panic) => panic.downcast::<&str>().ok().map(|text| (*text).to_owned()),
                });
            assert_eq!(text.as_deref(), Some(message), "{shape:?}");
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
        for case in [waits::I3, waits::I6_CRASH, waits::I6_STALE, waits::I11] {
            let run = registered(case).run;
            let mut repeated = false;
            for seed in 0..64 {
                let report = run(seed, Oracle::Off);
                let again = report.witnesses.get(WAIT_AGAIN).copied().unwrap_or(0);
                let enabled = COHORTS[usize::from(cohort(seed))].contains(&Word::Duplicate);
                assert!(enabled || again == 0, "{case} seed {seed}: {again}");
                repeated |= again > 0;
            }
            assert!(repeated, "{case}: no run repeats a registration");
        }
    }

    #[test]
    fn a_run_without_reorder_reports_no_reorder() {
        for case in [waits::I3, waits::I6_CRASH, waits::I11] {
            let run = registered(case).run;
            let mut reported = false;
            for seed in 0..64 {
                let report = run(seed, Oracle::Off);
                let enabled = COHORTS[usize::from(cohort(seed))].contains(&Word::Reorder);
                let words = report.words.contains(&Word::Reorder);
                assert!(enabled || !words, "{case} seed {seed}: {:?}", report.words);
                reported |= words;
            }
            assert!(reported, "{case}: no run reports reorder");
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

    /// When the store clock equals a stored lease expiry, the liveness phase advances the clock one millisecond
    /// past the expiry. `next_move` targets one millisecond past an instant equal to `now` and below `u64::MAX`, and
    /// `sim/seeds.txt` names each seed of this case with its failure id, `end_operations(I2.m)` or `end_work(I6.i)`.
    #[test]
    fn a_lease_expiry_at_the_store_s_time_is_passed() {
        for seed in [45, 10, 15, 31, 199, 75, 93, 253, 602, 2] {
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
    use std::collections::BTreeSet;

    use tod_sim::engine::witness as engine;
    use tod_sim::faults::{KIND_FIRED, Profile};
    use tod_sim::plan_tasks::Shape;
    use tod_sim::report::{Case, Decision, Oracle, sweep};
    use tod_sim::roles::restarts::witness as restarts;
    use tod_sim::roles::tasks::witness as roles;
    use tod_sim::roles::waits::witness as waits;
    use tod_sim::roles::worker::witness as worker;
    use tod_sim::scenarios::tasks::{I2, I2_SHAPE, run_shape};
    use tod_sim::scenarios::waits as wait_cases;

    /// The effect-row cases must reach `step.named_stored` in addition to the wrong-kernel table rows.
    const WITNESSES: [(&str, Option<&str>); 55] = [
        (engine::ROW_2, None),
        (roles::ROW_3_AGAIN, None),
        (roles::ROW_3_SUCCESSOR, None),
        (roles::ROW_4_RECORD_RECEIPT, Some("sim::i2::")),
        (roles::ROW_4_RECONCILE, Some("sim::i2::")),
        (waits::ROW_5_EARLY, None),
        (waits::ROW_5_NO_WAIT, None),
        (waits::ROW_5_REGISTER, None),
        (engine::PUSH_DURING_REGISTRATION, Some("sim::i3::")),
        (waits::WAIT_AGAIN, Some("sim::i3::")),
        (waits::ROW_6_AFTER_TIMEOUT, None),
        (waits::ROW_6_AFTER_COMPLETION, None),
        (engine::ROW_9, None),
        (engine::ROW_10, None),
        (engine::ROW_11, Some("sim::i2::")),
        (waits::ROW_12_STORE, Some("sim::i3::")),
        (waits::ROW_12_SLOT_CLOCK, Some("sim::i3::")),
        (engine::ROW_13_REGISTER_WAIT, Some("sim::i6::")),
        (engine::ROW_13_REQUEST_EFFECT, Some("sim::i6::")),
        (engine::ROW_13_DISPATCH, Some("sim::i6::")),
        (engine::ROW_14, Some("sim::i6::")),
        (engine::EPISODE_3, None),
        (engine::EPISODE_3, Some(tod_sim::scenarios::waits::I6_CRASH)),
        (engine::ROW_9, Some(tod_sim::scenarios::waits::I6_CRASH)),
        (engine::EPISODE_4, Some("sim::i2::")),
        (roles::GOAL_PAIR, None),
        (engine::NESTED_COMMIT, None),
        (engine::APPLIED_UNAVAILABLE, None),
        (engine::CRASH_AFTER_COMMIT, None),
        (engine::FAILED_STORE_READ, None),
        (engine::FAILED_ACK, None),
        (roles::RECEIPT_AGAIN, None),
        (roles::NAMED_STORED, None),
        (waits::PARK_NO_OPEN_WAIT, Some(wait_cases::I3)),
        (waits::PARK_NO_OPEN_WAIT, Some(wait_cases::I6_CRASH)),
        (waits::PARK_NO_OPEN_WAIT, Some(wait_cases::I6_STALE)),
        (engine::ROW_9, Some(wait_cases::I11)),
        (engine::FACT_AFTER_TAKEOVER, Some(wait_cases::I11)),
        (engine::WAIT_RESUMED_ELSEWHERE, Some(wait_cases::I11)),
        (roles::STEP_TOO_LARGE[0], Some(wait_cases::I6_BOUND)),
        (roles::STEP_TOO_LARGE[1], Some(wait_cases::I6_BOUND)),
        (roles::STEP_TOO_LARGE[2], Some(wait_cases::I6_BOUND)),
        (roles::STEP_OTHER, Some(wait_cases::I6_BOUND)),
        (worker::IDLE, Some(wait_cases::I6_WORKER)),
        (worker::CLAIMED, Some(wait_cases::I6_WORKER)),
        (worker::STARTED, Some(wait_cases::I6_WORKER)),
        (worker::RELAYED, Some(wait_cases::I6_WORKER)),
        (worker::ENDED, Some(wait_cases::I6_WORKER)),
        (worker::SWEPT, Some(wait_cases::I6_WORKER)),
        (engine::RENEWAL_OWED, Some(wait_cases::I6_WORKER)),
        (engine::RENEWAL_SPARED, Some(wait_cases::I6_WORKER)),
        (engine::RESUME_OWED, Some(wait_cases::I6_WORKER)),
        (engine::BIND_OWED, Some(wait_cases::I6_WORKER)),
        (engine::TAKE_IN_OWED, Some(wait_cases::I6_WORKER)),
        (restarts::BOUND, Some(wait_cases::I6_RESTED)),
    ];

    /// The sweep uses `ORACLE_SEED` to compare `Oracle::On` with `Oracle::Off` and check the expected premises.
    const ORACLE_SEED: u64 = 0;
    const FAULT_SEED: u64 = 7;
    /// Each case of `tasks::cases()` must meet a fault inside a verb at seed 15.
    const HELD_FAULT_SEED: u64 = 15;

    /// The names of the cases whose run at the oracle seed with the oracle off holds a premise or an accepted
    /// count. A run with the oracle off judges nothing, so both maps of its report are empty.
    fn judged_with_the_oracle_off(cases: &[Case], seed: u64) -> Vec<&'static str> {
        let judged = |case: &&Case| {
            let off = (case.run)(seed, Oracle::Off);
            !(off.premises.is_empty() && off.accepted.is_empty())
        };
        cases.iter().filter(judged).map(|case| case.name).collect()
    }

    fn swept_alone(cases: &[Case]) -> Vec<String> {
        let begins_another = |case: &&Case| {
            let mut others = cases.iter().filter(|other| other.name != case.name);
            others.any(|other| other.name.starts_with(case.name))
        };
        let swept = cases.iter().filter(begins_another).flat_map(|case| {
            let rows = WITNESSES.iter().filter(|row| row.1 == Some(case.name));
            let rows: Vec<_> = rows.copied().collect();
            sweep(&[*case], ORACLE_SEED, &rows, &[])
        });
        swept.collect()
    }

    #[test]
    fn a_case_whose_name_begins_another_s_meets_its_witness_rows_itself() {
        use tod_sim::report::Report;
        let silent = Case {
            name: wait_cases::I6_WORKER,
            invariant: 6,
            run: |seed, _| Report::new(wait_cases::I6_WORKER, seed),
        };
        let mut cases = wait_cases::cases().into_iter();
        let paged = cases.find(|case| case.name == wait_cases::I6_PAGED);
        let missed = swept_alone(&[silent, paged.expect("a listed case")]);
        let rows = WITNESSES.iter();
        let asked: Vec<_> = rows
            .filter(|row| row.1 == Some(wait_cases::I6_WORKER))
            .map(|(witness, _)| format!("the witness {witness} never occurred in"))
            .collect();
        assert_eq!(missed.len(), asked.len(), "{missed:?}");
        for (missed, asked) in missed.iter().zip(&asked) {
            assert!(missed.starts_with(asked), "{missed}");
        }
    }

    #[test]
    fn each_case_whose_name_begins_another_s_reaches_its_own_witnesses() {
        let found = swept_alone(&crate::cases());
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    #[test]
    fn dev_seeds_reach_every_witness() {
        let premises = [
            ("end_work", "sim::i2::"),
            ("i6_c", "sim::i6::"),
            ("fact_paths", "sim::i11::"),
            ("effect_entries", "sim::i2::"),
        ];
        let found = sweep(&crate::cases(), ORACLE_SEED, &WITNESSES, &premises);
        assert!(found.is_empty(), "{}", found.join("\n"));
        for seed in [ORACLE_SEED, FAULT_SEED] {
            let judged = judged_with_the_oracle_off(&crate::cases(), seed);
            assert!(
                judged.is_empty(),
                "seed {seed}: judged with the oracle off: {judged:?}"
            );
        }
        let inside = [
            engine::NESTED_COMMIT,
            engine::APPLIED_UNAVAILABLE,
            engine::CRASH_AFTER_COMMIT,
            engine::FAILED_STORE_READ,
            engine::FAILED_ACK,
        ];
        let held = crate::tasks::cases();
        for case in crate::cases() {
            let mut faulted = Vec::new();
            for seed in (FAULT_SEED..64).step_by(8) {
                let report = (case.run)(seed, Oracle::On);
                let off = (case.run)(seed, Oracle::Off);
                assert_eq!(report.failure, None, "{} at seed {seed}", case.name);
                assert!(
                    off.premises.is_empty() && off.accepted.is_empty(),
                    "{} at seed {seed}: judged with the oracle off",
                    case.name
                );
                for (premise, prefix) in premises {
                    if case.name.starts_with(prefix) {
                        let held = report.premises.get(premise).copied().unwrap_or(0);
                        assert!(
                            held > 0,
                            "{} at seed {seed}: no premise of {premise}",
                            case.name
                        );
                    }
                }
                assert_eq!(
                    report.digest(),
                    off.digest(),
                    "{} at seed {seed}",
                    case.name
                );
                assert_eq!(
                    report.witnesses, off.witnesses,
                    "{} at seed {seed}",
                    case.name
                );
                let count = |name: &&str| report.witnesses.get(*name).copied().unwrap_or(0);
                if inside.iter().any(|name| count(name) > 0) {
                    faulted.push(seed);
                }
            }
            assert!(
                !faulted.is_empty(),
                "{}: no fault inside a verb at the seeds of cohort 7",
                case.name
            );
            if held.iter().any(|held| held.name == case.name) {
                assert!(
                    faulted.contains(&HELD_FAULT_SEED),
                    "{}: no fault inside a verb at seed {HELD_FAULT_SEED}, one at the seeds {faulted:?}",
                    case.name
                );
            }
        }
    }

    /// Decision 11 of issue 17 gives `sim::i3::` a completion during registration. At `RACING_SEED` the engine
    /// pushes a planned completion while the call that creates its wait is in flight.
    const RACING_SEED: u64 = 0;

    #[test]
    fn a_named_seed_pushes_a_completion_while_its_registration_is_in_flight() {
        let report = run_shape(
            &wait_cases::I3_SHAPE,
            wait_cases::I3,
            RACING_SEED,
            Oracle::On,
        );
        assert_eq!(report.failure, None, "seed {RACING_SEED}");
        let pushed = report.witnesses.get(engine::PUSH_DURING_REGISTRATION);
        assert!(
            pushed.is_some_and(|count| *count > 0),
            "seed {RACING_SEED}: no completion pushed during its registration"
        );
    }

    #[test]
    fn a_case_that_ignores_its_mode_is_judged_with_the_oracle_off() {
        let always_on = Case {
            name: I2,
            invariant: 2,
            run: |seed, _| run_shape(&I2_SHAPE, I2, seed, Oracle::On),
        };
        assert_eq!(judged_with_the_oracle_off(&[always_on], ORACLE_SEED), [I2]);
    }

    /// Each tuple names a wait case. The first list identifies oracle functions that must record a premise for
    /// every seed in `0..64`; the second list identifies those that must record one for one seed at least.
    const JUDGED: [(&str, &[&str], &[&str]); 7] = [
        (
            wait_cases::I3,
            &["i3_c", "end_waits", "commit_step", "end_work"],
            &["i3_a", "i3_d", "registration"],
        ),
        (
            wait_cases::I6_CRASH,
            &["effect_entries", "i6_c", "commit_step", "end_work"],
            &[],
        ),
        (
            wait_cases::I6_STALE,
            &["effect_entries", "i6_c", "commit_step", "end_work"],
            &["i6_h"],
        ),
        (
            wait_cases::I11,
            &[
                "fact_paths",
                "effect_entries",
                "i6_c",
                "commit_step",
                "end_work",
            ],
            &[],
        ),
        (
            wait_cases::I6_WORKER,
            &[
                "pass_fence",
                "i6_c",
                "end_work",
                "run_paths",
                "effect_entries",
            ],
            &[],
        ),
        (
            wait_cases::I6_PAGED,
            &[
                "pass_fence",
                "i6_c",
                "end_work",
                "run_paths",
                "effect_entries",
            ],
            &[],
        ),
        (
            wait_cases::I6_RESTED,
            &[
                "pass_fence",
                "i6_c",
                "end_work",
                "run_paths",
                "effect_entries",
            ],
            &["rests"],
        ),
    ];

    /// For each seed in `0..64`, `unjudged` reports one line per `every` premise that lacks a positive count.
    /// It reports one more line per `some` premise that lacks a positive count at all 64 seeds.
    fn unjudged(case: &Case, every: &[&str], some: &[&str]) -> Vec<String> {
        let mut found = Vec::new();
        let mut reached = BTreeSet::new();
        for seed in 0..64 {
            let report = (case.run)(seed, Oracle::On);
            assert_eq!(report.failure, None, "{} seed {seed}", case.name);
            let held = |premise: &&str| report.premises.get(*premise).is_some_and(|n| *n > 0);
            let zero = every.iter().filter(|premise| !held(premise));
            found.extend(zero.map(|premise| format!("seed {seed}: no premise of {premise}")));
            reached.extend(some.iter().copied().filter(|premise| held(premise)));
        }
        let never = some.iter().filter(|premise| !reached.contains(*premise));
        found.extend(never.map(|premise| format!("seeds 0 to 63: no premise of {premise}")));
        found
    }

    #[test]
    fn each_wait_case_judges_the_functions_of_its_invariant() {
        let cases = wait_cases::cases();
        for (name, every, some) in JUDGED {
            let case = cases.iter().find(|case| case.name == name);
            let case = case.unwrap_or_else(|| panic!("{name} is registered"));
            let found = unjudged(case, every, some);
            assert!(found.is_empty(), "{name}:\n{}", found.join("\n"));
        }
    }

    #[test]
    fn a_wait_case_that_runs_with_the_oracle_off_judges_no_function() {
        use wait_cases::{I3, I3_SHAPE};
        let off = Case {
            name: I3,
            invariant: 3,
            run: |seed, _| run_shape(&I3_SHAPE, I3, seed, Oracle::Off),
        };
        let (_, every, some) = JUDGED[0];
        let found = unjudged(&off, every, some);
        assert_eq!(found.len(), 64 * every.len() + some.len(), "{found:?}");
        assert_eq!(found[0], "seed 0: no premise of i3_c");
        assert_eq!(
            found.last().map(String::as_str),
            Some("seeds 0 to 63: no premise of registration")
        );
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
