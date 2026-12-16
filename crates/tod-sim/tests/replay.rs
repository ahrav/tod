use std::ffi::OsString;
use std::io;
use std::process::Command;

use tod_sim::{cases, cli, report::Oracle};

#[path = "support/nested_panic.rs"]
mod nested;

use nested::NESTED_PANIC;

fn args(seed: &str, case: &str) -> Vec<OsString> {
    ["--seed", seed, "--case", case]
        .map(OsString::from)
        .to_vec()
}

/// `Refused` models standard error redirected to `/dev/full`.
struct Refused;

impl io::Write for Refused {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("refused"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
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
        assert!(output.stdout.is_empty(), "{args:?}");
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
    assert!(output.stdout.is_empty());
    let text = String::from_utf8(output.stderr).unwrap();
    assert_eq!(text, format!("tod-sim: unknown case {case}\n"));
}

/// Passing `[NESTED_PANIC]` to `cli::run` makes the fixture selectable by `--case` in process.
#[test]
fn the_binarys_body_runs_the_nested_panic_in_process_and_returns_failure() {
    let case = NESTED_PANIC.name;
    for (seed, code) in [(1, 1), (0, 0)] {
        let expected = (NESTED_PANIC.run)(seed, Oracle::On);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = cli::run(
            &[NESTED_PANIC],
            &args(&seed.to_string(), case),
            &mut out,
            &mut err,
        );
        assert_eq!(status, code, "seed {seed}");
        let line = String::from_utf8(out).unwrap();
        assert_eq!(line, format!("{}\n", expected.line()), "seed {seed}");
        let text = String::from_utf8(err).unwrap();
        let Some(failure) = expected.failure_text() else {
            assert!(text.is_empty(), "seed {seed}: {text}");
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
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = cli::run(&[engine], &args("1", case), &mut out, &mut err);
    assert_eq!(status, 1, "seed 1 nests the panic");
    let text = String::from_utf8(err).unwrap();
    for field in [
        "failure: panic: the nested step's own panic\n".to_owned(),
        format!("replay: TOD_SEED=1 cargo test -p tod-sim -- {case} --exact\n"),
        format!("replay: cargo run --release --locked --bin tod-sim -- --seed 1 --case {case}\n"),
    ] {
        assert!(text.contains(&field), "{text}");
    }
}

/// `cli::run` preserves the case's exit status and stdout report line when `err` rejects writes.
#[test]
fn a_refused_standard_error_leaves_the_exit_status_and_the_report_line() {
    for (seed, code) in [(0, 0), (1, 1)] {
        let expected = (NESTED_PANIC.run)(seed, Oracle::On);
        assert_eq!(
            expected.failure.is_some(),
            seed == 1,
            "seed 1 nests the panic"
        );
        let mut out = Vec::new();
        let args = args(&seed.to_string(), NESTED_PANIC.name);
        let status = cli::run(&[NESTED_PANIC], &args, &mut out, &mut Refused);
        assert_eq!(status, code, "seed {seed}");
        let line = String::from_utf8(out).unwrap();
        assert_eq!(line, format!("{}\n", expected.line()), "seed {seed}");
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
            assert!(output.stdout.is_empty(), "{args:?}");
        }
    }
}
