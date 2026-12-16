use std::ffi::OsString;
use std::process::Command;

use tod_sim::{cases, cli, report::Oracle};

#[path = "support/nested_panic.rs"]
mod nested;

use nested::NESTED_PANIC;

fn args(seed: &str, case: &str) -> Vec<String> {
    ["--seed", seed, "--case", case].map(String::from).to_vec()
}

/// The binary writes reports, refusal reasons, and failure text to standard output.
fn report_lines(stdout: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter(|line| line.starts_with("tod-sim case="))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_binary_replays_both_acceptance_cases_outside_the_normal_schedule() {
    for case in [
        "acceptance::p10::every_word_at_once_passes_the_whole_oracle",
        "acceptance::p10::each_edited_value_is_rejected_by_exactly_its_clause",
    ] {
        assert!(
            !cases::all()
                .iter()
                .any(|registered| registered.name == case)
        );
        let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
            .args(["--seed", "0", "--case", case])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let line = String::from_utf8(output.stdout).unwrap();
        let registered = tod_sim::replay_cases::CASES
            .iter()
            .find(|entry| entry.name == case)
            .unwrap();
        let expected = (registered.run)(0, Oracle::On);
        assert_eq!(line, format!("{}\n", expected.line()));
        if case.ends_with("each_edited_value_is_rejected_by_exactly_its_clause") {
            assert_eq!(expected.witnesses.get("edits.rejected"), Some(&16));
        }
        assert_eq!(line.lines().count(), 1, "{line}");
        assert!(
            line.starts_with(&format!("tod-sim case={case} seed=0 ")),
            "{line}"
        );
        assert!(line.contains(" verdict=pass "), "{line}");
    }
}

#[test]
fn the_binary_runs_its_listed_cases_alone_where_no_case_is_named() {
    let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
        .args(["--seed", "0"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let listed: Vec<String> = cases::all()
        .iter()
        .map(|case| (case.run)(0, Oracle::On).line())
        .collect();
    assert_eq!(report_lines(&output.stdout), listed);
}

#[test]
fn invalid_replay_arguments_are_refused_without_running_a_case() {
    let mut cases = vec![
        ["--seed", "invalid", "--case", NESTED_PANIC.name].map(OsString::from),
        ["--seed", "1", "--case", "absent"].map(OsString::from),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let mut args = cases[0].clone();
        args[1] = OsString::from_vec(vec![0xff]);
        cases.push(args);
    }
    for args in cases.drain(..) {
        let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(report_lines(&output.stdout).is_empty(), "{args:?}");
    }
}

/// The binary resolves `--case` against `cases::all()`, so it reports `NESTED_PANIC.name` as unknown.
#[test]
fn the_binary_refuses_the_nested_panic_fixtures_name() {
    let case = NESTED_PANIC.name;
    assert!(
        !cases::all()
            .iter()
            .any(|registered| registered.name == case)
    );
    let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
        .args(["--seed", "1", "--case", case])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(report_lines(&output.stdout).is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(
        text,
        format!(
            "tod-sim: no case of the list is named {case}\n{}\n",
            cli::USAGE
        )
    );
    assert!(output.stderr.is_empty());
}

/// Passing `[NESTED_PANIC]` to `cli::run` makes the fixture selectable by `--case` in process.
#[test]
fn the_binarys_body_runs_the_nested_panic_in_process_and_returns_failure() {
    let case = NESTED_PANIC.name;
    for (seed, code) in [(1, 1), (0, 0)] {
        let expected = (NESTED_PANIC.run)(seed, Oracle::On);
        let mut out = Vec::new();
        let status = cli::run(&[NESTED_PANIC], &args(&seed.to_string(), case), &mut out);
        assert_eq!(status, code, "seed {seed}");
        let text = String::from_utf8(out).unwrap();
        let line = format!("{}\n", expected.line());
        assert!(text.starts_with(&line), "seed {seed}: {text}");
        let Some(failure) = expected.failure_text() else {
            assert_eq!(text, line, "seed {seed}");
            continue;
        };
        assert!(text.ends_with(&failure), "{text}");
        assert!(
            text.contains("failure: panic: the nested step's own panic"),
            "{text}"
        );
        let printed: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("replay: "))
            .collect();
        assert_eq!(
            printed,
            [
                "replay: TOD_SEED=1 cargo test -p tod-sim -- engine::tests::nested_panic_fixture --exact --ignored"
            ],
            "seed {seed}: the fixture's failure text prints the line of its replay target alone"
        );
    }
}

#[test]
fn the_engines_own_panic_report_prints_both_replay_commands_through_the_binarys_body() {
    let case = NESTED_PANIC.name;
    let engine = tod_sim::report::Case {
        run: |seed, oracle| {
            tod_sim::engine::run(nested::nested_panic(), NESTED_PANIC.name, seed, oracle)
        },
        ..NESTED_PANIC
    };
    let mut out = Vec::new();
    let status = cli::run(&[engine], &args("1", case), &mut out);
    assert_eq!(status, 1, "seed 1 nests the panic");
    let text = String::from_utf8(out).unwrap();
    for field in [
        "failure: panic: the nested step's own panic\n".to_owned(),
        format!("replay: TOD_SEED=1 cargo test -p tod-sim -- {case} --exact\n"),
        format!("replay: cargo run --release --locked --bin tod-sim -- --seed 1 --case {case}\n"),
    ] {
        assert!(text.contains(&field), "{text}");
    }
}

#[test]
fn one_report_line_in_process_and_none_for_a_refused_command_line_with_standard_error_full() {
    for (seed, code) in [(0, 0), (1, 1)] {
        let expected = (NESTED_PANIC.run)(seed, Oracle::On);
        assert_eq!(
            expected.failure.is_some(),
            seed == 1,
            "seed 1 nests the panic"
        );
        let mut out = Vec::new();
        let args = args(&seed.to_string(), NESTED_PANIC.name);
        let status = cli::run(&[NESTED_PANIC], &args, &mut out);
        assert_eq!(status, code, "seed {seed}");
        assert_eq!(report_lines(&out), [expected.line()], "seed {seed}");
    }
    #[cfg(target_os = "linux")]
    {
        let full = || {
            std::fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .expect("/dev/full opens for writing")
        };
        let refused: [&[&str]; 4] = [
            &["--seed"],
            &["--seed", "invalid", "--case", NESTED_PANIC.name],
            &["--seed", "1", "--case", "absent"],
            &["--seed", "1", "--case", NESTED_PANIC.name],
        ];
        for args in refused {
            let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
                .args(args)
                .stderr(full())
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2), "{args:?}");
            assert!(report_lines(&output.stdout).is_empty(), "{args:?}");
        }
    }
}
