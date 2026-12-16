//! The graded cases of the `burst` scenario. `sim::i1::` and `sim::i5::` hold the simulation half of invariants
//! 1 and 5, `acceptance::p10::` two of package 10's acceptance cases, `witness` the sweep over this file's
//! cases, and `binary` the command line and the built binary. The file shares code with the graded file of the
//! `tasks` scenario through the library alone, and every case prints on standard error alone.

use std::io;

use tod_sim::report::{Case, run_case};

#[path = "support/search.rs"]
mod search;

fn cases() -> Vec<Case> {
    tod_sim::cases::all()
}

/// The libtest path of the test `test` of module `module`: the module path without this file's crate name.
fn path(module: &str, test: &str) -> String {
    let inner = module.split_once("::").map_or("", |(_, inner)| inner);
    format!("{inner}::{test}")
}

/// Runs the case named by the test's own libtest path at the seed of `TOD_SEED`, its report line on standard
/// error, and fails with the failure text `run_case` returns.
fn graded(module: &str, test: &str) {
    let name = path(module, test);
    let ran = run_case(
        &cases(),
        &name,
        tod_sim::seed::read_seed(),
        &mut io::stderr(),
    );
    assert!(ran.is_ok(), "{}", ran.err().unwrap_or_default());
}

mod sim {
    mod i1 {
        #[test]
        fn intake_never_runs_ahead_of_stored_events() {
            crate::graded(module_path!(), "intake_never_runs_ahead_of_stored_events");
        }
    }

    mod i5 {
        #[test]
        fn burst_and_health_while_the_service_is_stopped() {
            crate::graded(
                module_path!(),
                "burst_and_health_while_the_service_is_stopped",
            );
        }
    }
}

mod acceptance {
    mod p10 {
        use std::io::{self, Write};

        use tod_sim::report::{Report, run_case};
        use tod_sim::seed::read_seed;

        /// Runs the named case at `seed` into a buffer, copies the buffer to standard error, and returns the
        /// report with the written line.
        fn written(name: &str, seed: Result<u64, String>) -> (Report, String) {
            let mut line = Vec::new();
            let ran = run_case(&crate::cases(), name, seed, &mut line);
            let _ = io::stderr().write_all(&line);
            let report = ran.unwrap_or_else(|text| panic!("{text}"));
            (
                report,
                String::from_utf8(line).expect("a report line is text"),
            )
        }

        /// Two runs of one seed write one report line, and the next seed, which wraps at the largest value,
        /// gives another digest. The case enables all five words, since seed 0 is cohort 0.
        #[test]
        fn two_runs_of_one_seed_give_one_line_and_the_next_another_digest() {
            let name = crate::path(
                module_path!(),
                "two_runs_of_one_seed_give_one_line_and_the_next_another_digest",
            );
            let seed = read_seed();
            let (first, line) = written(&name, seed.clone());
            let (_, again) = written(&name, seed.clone());
            assert_eq!(line, again, "two runs of one seed");
            let next = seed.map(|seed| seed.wrapping_add(1));
            let (after, after_line) = written(&name, next);
            for (report, text) in [(&first, &line), (&first, &again), (&after, &after_line)] {
                assert_eq!(*text, format!("{}\n", report.line()), "one report line");
                assert_eq!(text.lines().count(), 1, "{text:?}");
            }
            assert_ne!(
                first.digest(),
                after.digest(),
                "seed {} and the next seed {} give one digest",
                first.seed,
                after.seed
            );
            assert_eq!(after.seed, first.seed.wrapping_add(1));
        }

        /// `sim/seeds.txt` parses, and every case of the list passes at its entry at `seed % len`.
        #[test]
        fn the_seed_list_parses_and_its_entry_at_the_seed_replays_green() {
            let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../sim/seeds.txt");
            let seeds = tod_sim::cli::read_seeds(file).unwrap_or_else(|error| panic!("{error}"));
            let starters = [0, 9, 18, 27, 36, 45, 54, 63];
            let missing: Vec<u64> = starters
                .into_iter()
                .filter(|starter| !seeds.contains(starter))
                .collect();
            assert!(
                missing.is_empty(),
                "the seed list lacks the starter seeds {missing:?}"
            );
            let seed = read_seed().unwrap_or_else(|error| panic!("TOD_SEED: {error}"));
            let len = u64::try_from(seeds.len()).expect("a length fits in u64");
            let at = usize::try_from(seed % len).expect("an index below the length fits");
            let entry = seeds[at];
            let mut failed = Vec::new();
            let mut names = Vec::new();
            for case in crate::cases() {
                names.push(case.name);
                let ran = run_case(&crate::cases(), case.name, Ok(entry), &mut io::stderr());
                if let Err(text) = ran {
                    failed.push(format!(
                        "the seed list's entry {at}, seed {entry}, case {}:\n{text}",
                        case.name
                    ));
                }
            }
            assert!(failed.is_empty(), "{}", failed.join("\n"));
            let ticket = [
                "sim::i1::intake_never_runs_ahead_of_stored_events",
                "sim::i5::burst_and_health_while_the_service_is_stopped",
                "acceptance::p10::two_runs_of_one_seed_give_one_line_and_the_next_another_digest",
            ];
            let missing: Vec<&str> = ticket
                .into_iter()
                .filter(|name| !names.contains(name))
                .collect();
            assert!(
                missing.is_empty(),
                "the seed list's entry ran none of {missing:?}"
            );
        }
    }
}

mod witness {
    use tod_sim::engine::witness::{
        ACK_AGAIN, CRASH_AFTER_COMMIT, CRASH_BEFORE_ACK, FAILED_ACK, FAILED_INTAKE_STORE_READ,
        FAILED_SOURCE_READ, REPEAT_ACROSS, REPEAT_INSIDE, ROW_1_ACKED, ROW_1_STORED, ROW_7,
        SPLIT_READ,
    };
    use tod_sim::report::Oracle;
    use tod_sim::roles::intake::{PROBE_FAILURE_STORED, ROW_8_AT_BOUND, ROW_8_PAST_BOUND};

    use crate::search::{Reach, ensure};

    /// A9's list for this file: rows 1 and 8 of decision 12 with two counters each, row 7, a failed store read
    /// inside `intake`, a failed source read, a failed acknowledgement, and an acknowledgement lost after its
    /// commit that a later `intake` makes again; beside them, five profile items of the first case: a crash
    /// between a commit and the port call after it, a crash between an `intake` commit and its `ack`, a read the
    /// kernel cut at the commit bound, and a repeated delivery inside one read and across reads; and the
    /// witness of I5.f, a judged probe inside the staleness bound of a source with a stored failure. Each may
    /// occur in any case of the file; `I1_PROFILE` and `I5_PROFILE` check the items each case reaches alone.
    const WITNESSES: [(&str, Option<&str>); 15] = [
        (ROW_1_STORED, None),
        (ROW_1_ACKED, None),
        (ROW_7, None),
        (ROW_8_AT_BOUND, None),
        (ROW_8_PAST_BOUND, None),
        (FAILED_INTAKE_STORE_READ, None),
        (FAILED_SOURCE_READ, None),
        (FAILED_ACK, None),
        (ACK_AGAIN, None),
        (CRASH_AFTER_COMMIT, None),
        (CRASH_BEFORE_ACK, None),
        (SPLIT_READ, None),
        (REPEAT_INSIDE, None),
        (REPEAT_ACROSS, None),
        (PROBE_FAILURE_STORED, None),
    ];

    /// The witnesses that case I1's own runs over seeds 0 to 63 reach: row 1's two counters, its profile's
    /// failed source read, failed acknowledgement, crash behind a commit, split read and two repeats, and the
    /// lost acknowledgement that a later `intake` makes again. The crash on the `ack` behind an `intake` commit
    /// counts in the digest case within those seeds, and the sweep holds it there.
    const I1_PROFILE: [&str; 9] = [
        ROW_1_STORED,
        ROW_1_ACKED,
        FAILED_SOURCE_READ,
        FAILED_ACK,
        ACK_AGAIN,
        CRASH_AFTER_COMMIT,
        SPLIT_READ,
        REPEAT_INSIDE,
        REPEAT_ACROSS,
    ];

    /// The witnesses that case I5's own runs over seeds 0 to 63 reach: row 7's counter, row 8's two counters,
    /// the witness of I5.f, and its profile's failed source read and read cut at the commit bound.
    const I5_PROFILE: [&str; 6] = [
        ROW_7,
        ROW_8_AT_BOUND,
        ROW_8_PAST_BOUND,
        PROBE_FAILURE_STORED,
        FAILED_SOURCE_READ,
        SPLIT_READ,
    ];

    /// The witnesses of `items` that no run of the case `name` over seeds 0 to 63 counts, with the oracle off.
    fn unreached<'a>(name: &str, items: &[&'a str]) -> Vec<&'a str> {
        let cases = tod_sim::scenarios::burst::cases();
        let case = cases.iter().find(|case| case.name == name);
        let case = case.expect("a case of the burst scenario");
        let mut missing = items.to_vec();
        for seed in 0..64 {
            let report = (case.run)(seed, Oracle::Off);
            assert!(
                report.failure.is_none(),
                "seed {seed}: {:?}",
                report.failure_text()
            );
            missing.retain(|item| report.witnesses.get(item).is_none_or(|count| *count == 0));
        }
        missing
    }

    /// Case I1 alone reaches each item of `I1_PROFILE` somewhere in seeds 0 to 63, so a sibling case's hit stands
    /// for none of them.
    #[test]
    fn the_first_case_reaches_its_own_profile_items() {
        let missing = unreached(tod_sim::scenarios::burst::I1, &I1_PROFILE);
        assert!(missing.is_empty(), "case I1 never reached {missing:?}");
    }

    /// At seed 1761, I1 crashes after an `intake` commit but before its `ack`.
    /// A later `intake` retries the acknowledgement.
    #[test]
    fn i1_crashes_before_ack_and_recovers_at_seed_1761() {
        let report = tod_sim::report::run_case(
            &crate::cases(),
            tod_sim::scenarios::burst::I1,
            Ok(1761),
            &mut std::io::stderr(),
        )
        .unwrap_or_else(|text| panic!("{text}"));
        for item in [CRASH_BEFORE_ACK, ACK_AGAIN] {
            assert_eq!(report.witnesses.get(item), Some(&1), "{item}");
        }
        let lost = [FAILED_ACK, tod_sim::engine::witness::APPLIED_UNAVAILABLE];
        for item in lost {
            assert_eq!(
                report.witnesses.get(item).copied().unwrap_or(0),
                0,
                "{item}"
            );
        }
    }

    /// The witnesses of an acknowledgement lost for another cause than a crash.
    const LOST: [&str; 2] = [FAILED_ACK, tod_sim::engine::witness::APPLIED_UNAVAILABLE];

    /// One run of case I1 with the oracle off. The premise: a passing run that counts one crash between an
    /// `intake` commit and its `ack`, no failed acknowledgement and no applied commit answered `Unavailable`.
    /// The value is the run's witnesses.
    fn see_a_crash_before_ack(seed: u64) -> Reach<tod_sim::report::Counts> {
        let cases = crate::cases();
        let case = cases
            .iter()
            .find(|case| case.name == tod_sim::scenarios::burst::I1);
        let case = case.expect("a case of the burst scenario");
        let off = (case.run)(seed, Oracle::Off);
        if let Some(failure) = &off.failure {
            return Reach::Failed(failure.id.to_string());
        }
        let count = |item: &&str| off.witnesses.get(*item).copied().unwrap_or(0);
        if count(&CRASH_BEFORE_ACK) == 1 && LOST.iter().all(|item| count(item) == 0) {
            Reach::Reached(off.witnesses)
        } else {
            Reach::Missed
        }
    }

    /// The conclusion of `i1_crashes_before_ack_and_recovers_at_seed_1761`: the case passes with the oracle
    /// on, whose end condition reads every pushed arrival as acknowledged, and counts the witnesses of the
    /// run with the oracle off.
    fn judge_a_crash_before_ack(seed: u64, off: tod_sim::report::Counts) -> Result<(), String> {
        let mut text = Vec::new();
        let ran = tod_sim::report::run_case(
            &crate::cases(),
            tod_sim::scenarios::burst::I1,
            Ok(seed),
            &mut text,
        );
        let report = ran.map_err(|text| {
            let first = text.lines().nth(1).unwrap_or_default();
            format!("seed {seed}: the case fails with the oracle on: {first}")
        })?;
        ensure!(
            report.witnesses == off,
            "seed {seed}: the oracle switch moves a witness"
        );
        Ok(())
    }

    const CRASH_BEFORE_ACK_RECOVERS: &str =
        "one crash between an intake commit and its ack, and no acknowledgement lost another way";

    /// The search form of `i1_crashes_before_ack_and_recovers_at_seed_1761`: the first seed that reaches the
    /// premise in a run whose later `intake` makes the acknowledgement again.
    #[test]
    fn i1_crashes_before_ack_and_recovers_at_a_searched_seed() {
        const SEARCH_BOUND: u64 = 16_384;
        let recovers = |seed: u64| {
            let off = see_a_crash_before_ack(seed).reached()?;
            (off.get(ACK_AGAIN) == Some(&1)).then_some(off)
        };
        let premise = format!("{CRASH_BEFORE_ACK_RECOVERS}, made again by a later intake");
        let (seed, off) = crate::search::first_seed(0..SEARCH_BOUND, &premise, recovers);
        judge_a_crash_before_ack(seed, off).unwrap_or_else(|text| panic!("{text}"));
    }

    /// The sweep form of `i1_crashes_before_ack_and_recovers_at_seed_1761`, over both ways the lost
    /// acknowledgement is made: again by a later `intake`, or by the acknowledgement of a later chunk.
    #[test]
    fn i1_crashes_before_ack_and_recovers_at_every_seed_that_reaches_it() {
        let seeds = 0..crate::search::bound(4096);
        let swept = crate::search::sweep(
            seeds,
            CRASH_BEFORE_ACK_RECOVERS,
            see_a_crash_before_ack,
            judge_a_crash_before_ack,
        );
        swept.runs_pass();
        swept.holds();
    }

    /// Case I5 alone reaches each item of `I5_PROFILE` somewhere in seeds 0 to 63: the witnesses of rows 7 and 8
    /// stand in runs under `sim::i5::`, the prefix that invariant 5 is read by.
    #[test]
    fn the_fifth_case_reaches_its_own_profile_items() {
        let missing = unreached(tod_sim::scenarios::burst::I5, &I5_PROFILE);
        assert!(missing.is_empty(), "case I5 never reached {missing:?}");
    }

    /// Case I5 draws no crash, so `unreached` reports the crash witness for it and none of the witnesses it
    /// counts.
    #[test]
    fn a_witness_that_a_case_never_counts_is_reported_unreached() {
        let items = [ROW_7, CRASH_AFTER_COMMIT, ROW_1_STORED];
        let missing = unreached(tod_sim::scenarios::burst::I5, &items);
        assert_eq!(missing, [CRASH_AFTER_COMMIT]);
    }

    /// The sweep over seeds 0 to 63 with the oracle off, and at seed 0 the oracle-on run beside the oracle-off
    /// one, where `i5_e` counts one judged probe at least in each case under `sim::i5::`.
    #[test]
    fn dev_seeds_reach_every_witness() {
        let cases = tod_sim::scenarios::burst::cases();
        let found = tod_sim::report::sweep(&cases, 0, &WITNESSES, &[("i5_e", "sim::i5::")]);
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    /// Seed 63 stands in cohort 7, with all five words enabled. At it each case lands a fault, and its digest
    /// and witness counters are equal with the oracle on and off, beside the sweep's comparison at seed 0.
    #[test]
    fn a_fault_seed_gives_one_digest_and_one_count_with_the_oracle_on_and_off() {
        for case in tod_sim::scenarios::burst::cases() {
            let on = (case.run)(63, Oracle::On);
            let off = (case.run)(63, Oracle::Off);
            assert!(on.failure.is_none(), "{:?}", on.failure_text());
            assert!(off.failure.is_none(), "{:?}", off.failure_text());
            let faults = off
                .witnesses
                .iter()
                .filter(|(name, count)| name.starts_with("fault.") && **count > 0);
            assert!(
                faults.count() > 0,
                "{}: a fault lands at seed 63",
                case.name
            );
            assert_eq!(on.digest(), off.digest(), "{}", case.name);
            assert_eq!(on.witnesses, off.witnesses, "{}", case.name);
        }
    }
}

mod binary {
    use std::process::Command;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tod_sim::cli::run;
    use tod_sim::report::{Case, Failure, FailureId, Oracle, Report};
    use tod_sim::scenarios::burst::I5;

    /// Seed 13 stands in cohort 5, with `crash`, `delay` and `skew` enabled.
    const SEED: u64 = 13;

    fn digest(line: &str) -> &str {
        let field = line.split(' ').find(|field| field.starts_with("digest="));
        field.expect("a report line holds its digest")
    }

    /// Two processes of the built binary at one seed of one `burst` case print one line, and its digest is the
    /// library's for that case and seed.
    #[test]
    fn two_processes_print_one_line_with_the_library_digest() {
        let line = || {
            let seed = SEED.to_string();
            let args = ["--seed", seed.as_str(), "--case", I5];
            let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
                .args(args)
                .output()
                .expect("the binary runs");
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).expect("the report line is text")
        };
        let (first, second) = (line(), line());
        assert_eq!(first, second, "two processes at one seed");
        assert_eq!(first.lines().count(), 1, "one line for one case and seed");
        let cases = tod_sim::cases::all();
        let case = cases.iter().find(|case| case.name == I5).expect("the case");
        let report = (case.run)(SEED, Oracle::On);
        assert_eq!(digest(&first), digest(&report.line()));
        assert_eq!(first.trim_end(), report.line());
        eprintln!("{}", report.line());
    }

    fn passing(seed: u64, _: Oracle) -> Report {
        Report::new("binary::passing", seed)
    }

    fn failing(seed: u64, _: Oracle) -> Report {
        let mut report = Report::new("binary::failing", seed);
        report.failure = Some(Failure {
            id: FailureId::Clause("I1.a".to_owned()),
            detail: "the test's own failure".to_owned(),
        });
        report
    }

    fn panicking(_: u64, _: Oracle) -> Report {
        panic!("the test's own panic")
    }

    fn list() -> Vec<Case> {
        let case = |name, run| Case {
            name,
            invariant: 1,
            run,
        };
        vec![
            case("binary::passing", passing),
            case("binary::failing", failing),
            case("binary::panicking", panicking),
        ]
    }

    /// `CALLS[N]` counts the case runs of `counted::<N>()`.
    static CALLS: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];

    fn counting<const N: usize>(seed: u64, oracle: Oracle) -> Report {
        CALLS[N].fetch_add(1, Ordering::SeqCst);
        passing(seed, oracle)
    }

    /// `counted::<N>()` returns the cases of `list()` with the run `counting::<N>`, which increments `CALLS[N]`.
    fn counted<const N: usize>() -> Vec<Case> {
        let count = |case: Case| Case {
            run: counting::<N>,
            ..case
        };
        list().into_iter().map(count).collect()
    }

    fn driven(cases: &[Case], args: &[&str]) -> (u8, String) {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        let mut out = Vec::new();
        let status = run(cases, &args, &mut out);
        (status, String::from_utf8(out).expect("the output is text"))
    }

    #[test]
    fn a_passing_case_writes_its_line_and_returns_0() {
        let (status, out) = driven(&list(), &["--seed", "3", "--case", "binary::passing"]);
        assert_eq!(status, 0);
        assert_eq!(out, format!("{}\n", passing(3, Oracle::On).line()));
    }

    #[test]
    fn a_failing_case_writes_its_line_and_failure_text_and_returns_1() {
        let (status, out) = driven(&list(), &["--seed", "3", "--case", "binary::failing"]);
        assert_eq!(status, 1);
        let report = failing(3, Oracle::On);
        let text = report.failure_text().expect("a failure text");
        assert_eq!(out, format!("{}\n{text}", report.line()));
        assert!(text.contains(
            "replay: TOD_SEED=3 cargo test -p tod-sim -- binary::failing --exact\n\
             replay: cargo run --release --locked --bin tod-sim -- --seed 3 --case binary::failing\n"
        ));
    }

    #[test]
    fn a_panic_outside_the_engine_returns_1_with_its_case_and_seed() {
        let (status, out) = driven(&list(), &["--seed", "4", "--case", "binary::panicking"]);
        assert_eq!(status, 1);
        assert!(out.starts_with("tod-sim: case binary::panicking failed at seed 4\n"));
        assert!(
            out.contains("failure: panic: the test's own panic\n"),
            "{out}"
        );
        assert!(
            out.ends_with(&tod_sim::report::replay("binary::panicking", 4)),
            "{out}"
        );
        // The fixed literal makes this assertion fail when the replay helper drops or alters a replay line.
        assert!(
            out.ends_with(
                "\nreplay: TOD_SEED=4 cargo test -p tod-sim -- binary::panicking --exact\n\
                 replay: cargo run --release --locked --bin tod-sim -- --seed 4 --case binary::panicking\n"
            ),
            "{out}"
        );
    }

    /// The path of the committed seed list `name` of this file's fixtures.
    fn fixture(name: &str) -> String {
        format!("{}/tests/seeds/{name}", env!("CARGO_MANIFEST_DIR"))
    }

    /// A failing case ahead of a passing one, at two seeds of a seed file: all four runs go, in the file's
    /// order, and the status is the failure's, not the last run's.
    #[test]
    fn every_case_runs_at_every_seed_also_after_a_failure() {
        let cases = [list()[1], list()[0]];
        let (status, out) = driven(&cases, &["--seeds", &fixture("order.txt")]);
        assert_eq!(status, 1);
        let field = |line: &str, name: &str| {
            let found = line.split(' ').find(|field| field.starts_with(name));
            found.expect("a report field").to_owned()
        };
        let runs: Vec<(String, String)> = out
            .lines()
            .filter(|line| line.starts_with("tod-sim case="))
            .map(|line| (field(line, "case="), field(line, "seed=")))
            .collect();
        let expected = [
            ("case=binary::failing", "seed=5"),
            ("case=binary::passing", "seed=5"),
            ("case=binary::failing", "seed=6"),
            ("case=binary::passing", "seed=6"),
        ];
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|&(case, seed)| (case.to_owned(), seed.to_owned()))
            .collect();
        assert_eq!(runs, expected, "{out}");
    }

    /// The built binary passes the command line's status on: an argument that does not parse exits with 2.
    #[test]
    fn the_binary_exits_with_the_command_line_status() {
        let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
            .args(["--seed", "x"])
            .output()
            .expect("the binary runs");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("the output is text");
        assert!(
            out.ends_with(&format!("{}\n", tod_sim::cli::USAGE)),
            "{out}"
        );
    }

    /// The built binary takes its seed from its arguments alone. With `TOD_SEED` set, a run with no argument is
    /// refused with 2 and runs nothing, and a run with `--seed` reports that seed.
    #[test]
    fn the_binary_takes_no_seed_from_its_environment() {
        let binary = || {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod-sim"));
            command.env("TOD_SEED", "7");
            command
        };
        let output = binary().output().expect("the binary runs");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("the output is text");
        assert!(
            out.ends_with(&format!("{}\n", tod_sim::cli::USAGE)),
            "{out}"
        );
        assert!(!out.contains("tod-sim case="), "{out}");
        let seed = SEED.to_string();
        let output = binary()
            .args(["--seed", seed.as_str(), "--case", I5])
            .output()
            .expect("the binary runs");
        assert!(output.status.success(), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("the report line is text");
        assert!(
            out.starts_with(&format!("tod-sim case={I5} seed={SEED} ")),
            "{out}"
        );
    }

    #[test]
    fn refused_arguments_an_empty_list_and_an_unknown_case_return_2() {
        let refused = [
            &["--seed"][..],
            &["--sed", "1"],
            &["--seed", "x"],
            &["--seed", "-1"],
            &["--seed", "18446744073709551616"],
            &[],
            &["--seed", "1", "--seed", "2"],
            &["--seed", "1", "--case", "binary::absent"],
            &[
                "--seed",
                "1",
                "--case",
                "binary::passing",
                "--case",
                "binary::passing",
            ],
            &["--seeds", "an/absent/seed/file"],
        ];
        for args in refused {
            let (status, out) = driven(&counted::<0>(), args);
            assert_eq!(status, 2, "{args:?}");
            assert!(
                out.ends_with(&format!("{}\n", tod_sim::cli::USAGE)),
                "{out}"
            );
            assert!(!out.contains("tod-sim case="), "nothing ran for {args:?}");
        }
        let (status, out) = driven(&[], &["--seed", "1"]);
        assert_eq!(status, 2, "an empty case list");
        assert!(
            out.starts_with("tod-sim: the case list is empty\n"),
            "{out}"
        );
        let twice = [counted::<0>()[0], counted::<0>()[0]];
        let (status, out) = driven(&twice, &["--seed", "1"]);
        assert_eq!(status, 2, "two cases of one name");
        assert!(out.contains("two cases named binary::passing"), "{out}");
        assert_eq!(
            CALLS[0].load(Ordering::SeqCst),
            0,
            "a refused command line ran a case"
        );
    }

    #[test]
    fn a_seed_file_that_does_not_parse_returns_2_and_names_its_line() {
        let file = fixture("refused.txt");
        let held = std::fs::read(&file).expect("the fixture reads");
        let (status, out) = driven(
            &counted::<1>(),
            &["--seeds", &file, "--case", "binary::passing"],
        );
        assert_eq!(
            std::fs::read(&file).expect("the fixture reads"),
            held,
            "the refused seed file's bytes"
        );
        assert_eq!(status, 2);
        assert!(
            out.contains("line 3: a seed needs a comment after #: 8"),
            "{out}"
        );
        assert_eq!(
            CALLS[1].load(Ordering::SeqCst),
            0,
            "seed 7 of the valid prefix ran"
        );
    }

    /// The 64 KiB `--seeds` limit counts comment bytes and trailing newlines.
    #[test]
    fn a_seed_file_one_byte_past_the_bound_is_refused_with_2_and_one_at_the_bound_runs() {
        const BOUND: usize = 64 * 1024;
        let tmp = env!("CARGO_TARGET_TMPDIR");
        let dir = format!("{tmp}/seed-bound-{}", std::process::id());
        std::fs::create_dir(&dir).expect("a new scratch directory");
        let (at, past) = (format!("{dir}/at.txt"), format!("{dir}/past.txt"));
        let head = "0 # the one seed of a file at the byte bound\n";
        let text = format!("{head}{}\n", "#".repeat(BOUND - head.len() - 1));
        assert_eq!(text.len(), BOUND);
        let longer = format!("{text}\n");
        std::fs::write(&at, &text).expect("the file at the bound is written");
        std::fs::write(&past, &longer).expect("the file past the bound is written");
        let outputs = [&at, &past].map(|file| {
            Command::new(env!("CARGO_BIN_EXE_tod-sim"))
                .args(["--seeds", file.as_str(), "--case", I5])
                .output()
        });
        let left = [&at, &past].map(std::fs::read);
        std::fs::remove_file(&at).expect("remove the file at the bound");
        std::fs::remove_file(&past).expect("remove the file past the bound");
        std::fs::remove_dir(&dir).expect("remove the scratch directory");
        let [at_bound, past_bound] = outputs.map(|output| output.expect("the binary runs"));
        let [at_left, past_left] = left.map(|bytes| bytes.expect("the seed file reads"));
        assert!(
            at_left == text.as_bytes(),
            "the accepted file holds {} bytes, other than the {BOUND} written",
            at_left.len()
        );
        assert!(
            past_left == longer.as_bytes(),
            "the refused file holds {} bytes, other than the {} written",
            past_left.len(),
            BOUND + 1
        );
        assert!(at_bound.status.success(), "{at_bound:?}");
        let out = String::from_utf8(at_bound.stdout).expect("the report line is text");
        assert!(
            out.starts_with(&format!("tod-sim case={I5} seed=0 ")),
            "{out}"
        );
        assert_eq!(out.lines().count(), 1, "{out}");
        assert_eq!(past_bound.status.code(), Some(2), "{past_bound:?}");
        let out = String::from_utf8(past_bound.stdout).expect("the refusal is text");
        let line =
            format!("tod-sim: --seeds {past}: the file holds more than {BOUND} bytes, its bound");
        assert_eq!(out, format!("{line}\n{}\n", tod_sim::cli::USAGE));
    }

    /// `asked` counts requested bytes, including buffer space left unfilled at EOF.
    struct Asked<'a> {
        text: &'a [u8],
        asked: usize,
    }

    impl std::io::Read for Asked<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.asked += buf.len();
            let n = buf.len().min(self.text.len());
            buf[..n].copy_from_slice(&self.text[..n]);
            self.text = &self.text[n..];
            Ok(n)
        }
    }

    /// `read_seeds_from` accepts the 64 KiB input and rejects both oversized inputs after requesting a total of
    /// 65,537 bytes from each reader.
    #[test]
    fn the_seed_read_asks_its_reader_for_the_bound_and_one_byte() {
        const BOUND: usize = 64 * 1024;
        let head = "0 # the one seed of a text at the byte bound\n";
        let at = format!("{head}{}\n", "#".repeat(BOUND - head.len() - 1));
        let mut input = Asked {
            text: at.as_bytes(),
            asked: 0,
        };
        assert_eq!(tod_sim::cli::read_seeds_from("at", &mut input), Ok(vec![0]));
        assert!(input.text.is_empty(), "the text at the bound is read whole");
        for (name, text) in [("past", format!("{at}\n")), ("far", at.repeat(4))] {
            let mut input = Asked {
                text: text.as_bytes(),
                asked: 0,
            };
            let read = tod_sim::cli::read_seeds_from(name, &mut input);
            let line = format!("--seeds {name}: the file holds more than {BOUND} bytes, its bound");
            assert_eq!(read, Err(line));
            assert_eq!(
                input.asked,
                BOUND + 1,
                "{name}: the bytes asked of the reader"
            );
            assert_eq!(
                input.text.len(),
                text.len() - BOUND - 1,
                "{name}: the bytes left unread"
            );
        }
    }

    /// The test uses a FIFO as the seed file for both an unknown case and an invalid flag. A successful nonblocking
    /// open for writing shows that a reader holds the FIFO open at the time of the probe.
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64"
        )
    ))]
    #[test]
    fn a_refused_command_line_never_opens_its_seed_file() {
        use std::os::unix::fs::OpenOptionsExt;

        /// The test requires a Linux ABI that assigns `0o4000` to `O_NONBLOCK`.
        const O_NONBLOCK: i32 = 0o4000;
        let tmp = env!("CARGO_TARGET_TMPDIR");
        let dir = format!("{tmp}/seed-fifo-{}", std::process::id());
        std::fs::create_dir(&dir).expect("a new scratch directory");
        let fifo = format!("{dir}/seeds.fifo");
        let made = Command::new("mkfifo").arg(&fifo).status();
        if !made.as_ref().is_ok_and(|status| status.success()) {
            std::fs::remove_dir(&dir).expect("remove the scratch directory");
            panic!("mkfifo {fifo}: {made:?}");
        }
        let runs = [["--case", "binary::absent"], ["--sed", "1"]].map(|tail| {
            let path = fifo.clone();
            let run = std::thread::spawn(move || {
                driven(&list(), &["--seeds", path.as_str(), tail[0], tail[1]])
            });
            let opened = loop {
                let finished = run.is_finished();
                let mut writer = std::fs::OpenOptions::new();
                let writer = writer.write(true).custom_flags(O_NONBLOCK).open(&fifo);
                if writer.is_ok() || finished {
                    break writer.is_ok();
                }
                std::thread::yield_now();
            };
            (tail, opened, run.join().expect("the run returns"))
        });
        std::fs::remove_file(&fifo).expect("remove the FIFO");
        std::fs::remove_dir(&dir).expect("remove the scratch directory");
        let expected = [
            "tod-sim: no case of the list is named binary::absent\n",
            "tod-sim: unknown argument --sed\n",
        ];
        for ((tail, opened, (status, out)), expected) in runs.into_iter().zip(expected) {
            assert!(!opened, "{tail:?}: the seed file was opened");
            assert_eq!(status, 2, "{tail:?}");
            assert!(out.starts_with(expected), "{out}");
        }
    }

    /// A thread's blocking open of the FIFO for writing sleeps until an open for reading, and Linux wakes it inside
    /// that open's system call.
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64"
        )
    ))]
    #[test]
    fn a_writer_parked_on_the_seed_file_sleeps_through_a_refused_command_line() {
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::Arc;

        /// The test requires a Linux ABI that assigns `0o4000` to `O_NONBLOCK`.
        const O_NONBLOCK: i32 = 0o4000;
        let tmp = env!("CARGO_TARGET_TMPDIR");
        let dir = format!("{tmp}/seed-audit-{}", std::process::id());
        std::fs::create_dir(&dir).expect("a new scratch directory");
        // Separate FIFOs isolate each writer's blocking open from the other command line's reader.
        let fifos = [0, 1].map(|at| format!("{dir}/seeds-{at}.fifo"));
        let made = Command::new("mkfifo").args(&fifos).status();
        if !made.as_ref().is_ok_and(|status| status.success()) {
            for fifo in &fifos {
                let _ = std::fs::remove_file(fifo);
            }
            std::fs::remove_dir(&dir).expect("remove the scratch directory");
            panic!("mkfifo {fifos:?}: {made:?}");
        }
        let tails = [["--case", "binary::absent"], ["--sed", "1"]];
        let audits = [0, 1].map(|at| {
            let (tail, fifo) = (tails[at], fifos[at].as_str());
            // The `asleep` check uses stage 1 to distinguish a writer sleeping in `open` from one sleeping during
            // setup.
            let stage = Arc::new(AtomicUsize::new(0));
            let (path, at_stage) = (fifo.to_owned(), Arc::clone(&stage));
            let (task, told) = std::sync::mpsc::channel();
            let writer = std::thread::spawn(move || {
                let _ = task.send(std::fs::read_link("/proc/thread-self"));
                let mut options = std::fs::OpenOptions::new();
                options.write(true);
                at_stage.store(1, Ordering::SeqCst);
                let opened = options.open(&path);
                at_stage.store(2, Ordering::SeqCst);
                opened.map(drop)
            });
            let task = told.recv().ok().and_then(Result::ok);
            // In `stat` the state letter follows the thread's name, which ends at the last `)`.
            let state = || {
                let stat = format!("/proc/{}/stat", task.as_ref()?.display());
                let stat = std::fs::read_to_string(stat).ok()?;
                let (_, fields) = stat.rsplit_once(") ")?;
                fields.bytes().next()
            };
            let asleep = || stage.load(Ordering::SeqCst) == 1 && state() == Some(b'S');
            let mut settled = asleep();
            while !settled && state().is_some() && stage.load(Ordering::SeqCst) < 2 {
                std::thread::yield_now();
                settled = asleep();
            }
            let ran = driven(&list(), &["--seeds", fifo, tail[0], tail[1]]);
            let parked = settled && asleep();
            let mut reader = std::fs::OpenOptions::new();
            drop(reader.read(true).custom_flags(O_NONBLOCK).open(fifo));
            let woken = !asleep();
            let opened = writer.join().is_ok_and(|opened| opened.is_ok());
            (tail, settled, parked, woken && opened, ran)
        });
        for fifo in &fifos {
            std::fs::remove_file(fifo).expect("remove the FIFO");
        }
        std::fs::remove_dir(&dir).expect("remove the scratch directory");
        let expected = [
            "tod-sim: no case of the list is named binary::absent\n",
            "tod-sim: unknown argument --sed\n",
        ];
        for ((tail, settled, parked, woken, (status, out)), expected) in
            audits.into_iter().zip(expected)
        {
            assert!(
                settled,
                "{tail:?}: the writer sleeps in its open ahead of the command line"
            );
            assert!(
                parked,
                "{tail:?}: the seed file was opened: its writer woke"
            );
            assert!(
                woken,
                "{tail:?}: the test's open for reading, closed at once, wakes the writer"
            );
            assert_eq!(status, 2, "{tail:?}");
            assert!(out.starts_with(expected), "{out}");
        }
    }

    /// The seed file is read after the flags and the case list are checked: a bad case name or flag beside an
    /// absent file is refused for itself.
    #[test]
    fn a_bad_case_or_flag_is_refused_ahead_of_the_seed_file() {
        let absent = "an/absent/seed/file";
        let (status, out) = driven(&list(), &["--seeds", absent, "--case", "binary::absent"]);
        assert_eq!(status, 2);
        assert!(
            out.starts_with("tod-sim: no case of the list is named binary::absent\n"),
            "{out}"
        );
        let (status, out) = driven(&list(), &["--seeds", absent, "--sed", "1"]);
        assert_eq!(status, 2);
        assert!(
            out.starts_with("tod-sim: unknown argument --sed\n"),
            "{out}"
        );
        let file = fixture("order.txt");
        let held = std::fs::read(&file).expect("the fixture reads");
        let refused = [
            (["--case", "binary::absent"], "no case of the list is named"),
            (["--sed", "1"], "unknown argument --sed"),
        ];
        for (tail, reason) in refused {
            let (status, out) = driven(&list(), &["--seeds", &file, tail[0], tail[1]]);
            assert_eq!(status, 2, "{tail:?}");
            assert!(out.starts_with(&format!("tod-sim: {reason}")), "{out}");
            assert_eq!(
                std::fs::read(&file).expect("the fixture reads"),
                held,
                "{tail:?}: the bytes of a seed file that parses"
            );
        }
    }

    /// A payload whose destructor panics.
    struct Bomb;

    impl Drop for Bomb {
        fn drop(&mut self) {
            panic!("the payload's own destructor");
        }
    }

    fn bombing(_: u64, _: Oracle) -> Report {
        std::panic::panic_any(Bomb)
    }

    /// A case that panics with a payload whose destructor panics fails with the fixed text of a payload that is
    /// not text, and the passing case after it still runs.
    #[test]
    fn a_payload_whose_destructor_panics_fails_its_case_and_the_next_case_runs() {
        let cases = [
            Case {
                name: "binary::bombing",
                invariant: 1,
                run: bombing,
            },
            list()[0],
        ];
        let (status, out) = driven(&cases, &["--seed", "2"]);
        assert_eq!(status, 1);
        assert!(
            out.starts_with("tod-sim: case binary::bombing failed at seed 2\n"),
            "{out}"
        );
        assert!(
            out.contains("failure: panic: a panic payload that is not text\n"),
            "{out}"
        );
        assert!(
            out.ends_with(&format!("{}\n", passing(2, Oracle::On).line())),
            "{out}"
        );
    }

    /// A writer that refuses every write.
    struct Refusing;

    impl std::io::Write for Refusing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("the test's own refusal"))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A passing case whose report line cannot be written fails with 1.
    #[test]
    fn a_line_that_cannot_be_written_returns_1() {
        let args = ["--seed", "3", "--case", "binary::passing"].map(str::to_owned);
        assert_eq!(run(&list(), &args, &mut Refusing), 1);
    }

    /// The built binary refuses a non-Unicode argument with 2, its reason and the usage line.
    #[cfg(unix)]
    #[test]
    fn the_binary_refuses_a_non_unicode_argument_with_2() {
        use std::os::unix::ffi::OsStrExt;

        let argument = std::ffi::OsStr::from_bytes(b"--seed\xff");
        let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
            .arg(argument)
            .output()
            .expect("the binary runs");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("the output is text");
        assert!(out.contains("Unicode"), "{out}");
        assert!(
            out.ends_with(&format!("{}\n", tod_sim::cli::USAGE)),
            "{out}"
        );
        assert!(!out.contains("tod-sim case="), "{out}");
    }

    /// The built binary exits with 1 where its report line cannot be written.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_binary_exits_with_1_where_its_line_cannot_be_written() {
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("the full device opens");
        let seed = SEED.to_string();
        let status = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
            .args(["--seed", seed.as_str(), "--case", I5])
            .stdout(full)
            .stderr(std::process::Stdio::null())
            .status()
            .expect("the binary runs");
        assert_eq!(status.code(), Some(1));
    }

    /// A refused argument that holds a line break or an escape is written on one line, escaped, so it starts no
    /// line of its own.
    #[test]
    fn a_refused_argument_is_written_escaped_on_one_line() {
        let name = "x\ntod-sim case=forged\u{1b}[2J";
        let (status, out) = driven(&list(), &["--seed", "1", "--case", name]);
        assert_eq!(status, 2);
        assert_eq!(
            out,
            format!(
                "tod-sim: no case of the list is named x\\ntod-sim case=forged\\u{{1b}}[2J\n{}\n",
                "usage: tod-sim (--seeds <file> | --seed <n>) [--case <name>]"
            )
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_binary_keeps_a_run_s_verdict_where_standard_error_refuses_writes() {
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("the full device opens");
        let refused = std::io::Write::write_all(&mut &full, b"x");
        assert!(refused.is_err(), "the full device refuses a write");
        let seed = SEED.to_string();
        let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
            .args(["--seed", seed.as_str(), "--case", I5])
            .stderr(full)
            .output()
            .expect("the binary runs");
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("the report line is text");
        assert!(out.starts_with(&format!("tod-sim case={I5} ")), "{out}");
        assert!(!out.contains("failure:"), "{out}");
        let cases = tod_sim::cases::all();
        let case = cases.iter().find(|case| case.name == I5).expect("the case");
        let report = (case.run)(SEED, Oracle::On);
        assert_eq!(out, format!("{}\n", report.line()));
    }
}
