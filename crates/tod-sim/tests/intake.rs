//! The graded cases of the `burst` scenario. `sim::i1::` and `sim::i5::` hold the simulation half of invariants
//! 1 and 5, `acceptance::p10::` two of package 10's acceptance cases, `witness` the sweep over this file's
//! cases, and `binary` the command line and the built binary. The file shares code with the graded file of the
//! `tasks` scenario through the library alone, and every case prints on standard error alone.

use std::io;

use tod_sim::report::{Case, run_case};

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
            let (after, _) = written(&name, next);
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
            let text = std::fs::read_to_string(file).expect("the seed list reads");
            let seeds = tod_sim::cli::parse_seeds(&text).unwrap_or_else(|error| panic!("{error}"));
            let seed = read_seed().unwrap_or_else(|error| panic!("TOD_SEED: {error}"));
            let len = u64::try_from(seeds.len()).expect("a length fits in u64");
            let at = usize::try_from(seed % len).expect("an index below the length fits");
            let entry = seeds[at];
            let mut failed = Vec::new();
            for case in crate::cases() {
                let ran = run_case(&crate::cases(), case.name, Ok(entry), &mut io::stderr());
                if let Err(text) = ran {
                    failed.push(format!(
                        "the seed list's entry {at}, seed {entry}, case {}:\n{text}",
                        case.name
                    ));
                }
            }
            assert!(failed.is_empty(), "{}", failed.join("\n"));
        }
    }
}

mod witness {
    use tod_sim::engine::witness::{
        ACK_AGAIN, CRASH_AFTER_COMMIT, FAILED_ACK, FAILED_INTAKE_STORE_READ, FAILED_SOURCE_READ,
        ROW_1_ACKED, ROW_1_STORED, ROW_7,
    };
    use tod_sim::roles::intake::{ROW_8_AT_BOUND, ROW_8_PAST_BOUND, SPLIT_READ};

    /// A9's list for this file: rows 1 and 8 of decision 12 with two counters each, row 7, a failed store read
    /// inside `intake`, a failed source read, a failed acknowledgement, and an acknowledgement lost after its
    /// commit that a later `intake` makes again; beside them, two profile items of the first case: a crash
    /// between a commit and the port call after it, and a read the kernel cut at the commit bound. Each may
    /// occur in any case of the file.
    const WITNESSES: [(&str, Option<&str>); 11] = [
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
        (SPLIT_READ, None),
    ];

    /// The sweep over seeds 0 to 63 with the oracle off, and at seed 0 the oracle-on run beside the oracle-off
    /// one, where `i5_e` counts one judged probe at least in each case under `sim::i5::`.
    #[test]
    fn dev_seeds_reach_every_witness() {
        let cases = tod_sim::scenarios::burst::cases();
        let found = tod_sim::report::sweep(&cases, 0, &WITNESSES, &[("i5_e", "sim::i5::")]);
        assert!(found.is_empty(), "{}", found.join("\n"));
    }
}

mod binary {
    use std::process::Command;

    use tod_sim::cli::{FAILED, PASSED, REFUSED, run};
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
        eprint!("{first}");
        assert_eq!(first, second, "two processes at one seed");
        assert_eq!(first.lines().count(), 1, "one line for one case and seed");
        let cases = tod_sim::cases::all();
        let case = cases.iter().find(|case| case.name == I5).expect("the case");
        let report = (case.run)(SEED, Oracle::On);
        assert_eq!(digest(&first), digest(&report.line()));
        assert_eq!(first.trim_end(), report.line());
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

    fn driven(cases: &[Case], args: &[&str]) -> (u8, String) {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        let mut out = Vec::new();
        let status = run(cases, &args, &mut out);
        (status, String::from_utf8(out).expect("the output is text"))
    }

    #[test]
    fn a_passing_case_writes_its_line_and_returns_0() {
        let (status, out) = driven(&list(), &["--seed", "3", "--case", "binary::passing"]);
        assert_eq!(status, PASSED);
        assert_eq!(out, format!("{}\n", passing(3, Oracle::On).line()));
    }

    #[test]
    fn a_failing_case_writes_its_line_and_failure_text_and_returns_1() {
        let (status, out) = driven(&list(), &["--seed", "3", "--case", "binary::failing"]);
        assert_eq!(status, FAILED);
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
        assert_eq!(status, FAILED);
        assert!(out.starts_with("tod-sim: case binary::panicking failed at seed 4\n"));
        assert!(
            out.contains("failure: panic: the test's own panic\n"),
            "{out}"
        );
        assert!(
            out.ends_with(&tod_sim::report::replay("binary::panicking", 4)),
            "{out}"
        );
    }

    /// A scratch directory named by its test and this process, made new and removed by name; a leftover of an
    /// interrupted earlier run under the same name is removed first.
    fn scratch(test: &str, text: &str, run: impl FnOnce(&str) -> (u8, String)) -> (u8, String) {
        let dir = format!(
            "{}/tod-sim-intake-{test}-{}",
            env!("CARGO_TARGET_TMPDIR"),
            std::process::id()
        );
        let file = format!("{dir}/seeds.txt");
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir(&dir);
        std::fs::create_dir(&dir).expect("a new scratch directory");
        let ran = std::fs::write(&file, text).map(|()| run(&file));
        let removed = std::fs::remove_file(&file).and_then(|()| std::fs::remove_dir(&dir));
        let ran = ran.expect("the scratch seed file is written");
        removed.expect("the scratch file and directory are removed");
        ran
    }

    /// A failing case ahead of a passing one, at two seeds of a seed file: all four runs go, in the file's
    /// order, and the status is the failure's, not the last run's.
    #[test]
    fn every_case_runs_at_every_seed_also_after_a_failure() {
        let cases = [list()[1], list()[0]];
        let (status, out) = scratch("order", "5 # first\n6 # second\n", |file| {
            driven(&cases, &["--seeds", file])
        });
        assert_eq!(status, FAILED);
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
        assert_eq!(output.status.code(), Some(i32::from(REFUSED)), "{output:?}");
        let out = String::from_utf8(output.stdout).expect("the output is text");
        assert!(
            out.ends_with(&format!("{}\n", tod_sim::cli::USAGE)),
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
            let (status, out) = driven(&list(), args);
            assert_eq!(status, REFUSED, "{args:?}");
            assert!(
                out.ends_with(&format!("{}\n", tod_sim::cli::USAGE)),
                "{out}"
            );
            assert!(!out.contains("tod-sim case="), "nothing ran for {args:?}");
        }
        let (status, out) = driven(&[], &["--seed", "1"]);
        assert_eq!(status, REFUSED, "an empty case list");
        assert!(
            out.starts_with("tod-sim: the case list is empty\n"),
            "{out}"
        );
        let twice = [list()[0], list()[0]];
        let (status, out) = driven(&twice, &["--seed", "1"]);
        assert_eq!(status, REFUSED, "two cases of one name");
        assert!(out.contains("two cases named binary::passing"), "{out}");
    }

    #[test]
    fn a_seed_file_that_does_not_parse_returns_2_and_names_its_line() {
        let (status, out) = scratch("refused", "# a list\n7 # found: a seed\n8\n", |file| {
            driven(&list(), &["--seeds", file, "--case", "binary::passing"])
        });
        assert_eq!(status, REFUSED);
        assert!(
            out.contains("line 3: a seed needs a comment after #: 8"),
            "{out}"
        );
    }
}
