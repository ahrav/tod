use std::process::Command;

use tod_sim::{cases, cli::NESTED_PANIC, report::Oracle};

#[test]
fn invalid_replay_arguments_are_refused_without_running_a_case() {
    let mut cases = vec![
        ["--seed", "invalid", "--case", NESTED_PANIC.name].map(std::ffi::OsString::from),
        ["--seed", "1", "--case", "absent"].map(std::ffi::OsString::from),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        let mut args = cases[0].clone();
        args[1] = std::ffi::OsString::from_vec(vec![0xff]);
        cases.push(args);
    }
    for args in cases.drain(..) {
        let output = Command::new(env!("CARGO_BIN_EXE_tod-sim"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn the_binary_replays_the_nested_panic_and_returns_failure() {
    let case = NESTED_PANIC.name;
    assert!(
        !cases::all()
            .iter()
            .any(|registered| registered.name == case)
    );
    let expected = (NESTED_PANIC.run)(1, Oracle::On);
    let binary = env!("CARGO_BIN_EXE_tod-sim");
    let output = Command::new(binary)
        .args(["--seed", "1", "--case", case])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let line = String::from_utf8(output.stdout).unwrap();
    assert_eq!(line, format!("{}\n", expected.line()));
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(
        text.ends_with(&expected.failure_text().expect("seed 1 nests")),
        "{text}"
    );
    for field in [
        "failure: panic: the nested step's own panic".to_owned(),
        format!("TOD_SEED=1 cargo test -p tod-sim -- {case} --exact"),
        format!("cargo run --release --locked --bin tod-sim -- --seed 1 --case {case}"),
    ] {
        assert!(text.contains(&field), "{text}");
    }
}

/// With standard error on `/dev/full`, where every write fails, the binary keeps its outcome's exit status: 2
/// for refused arguments and an unknown case, 0 for a passing replay and 1 for a failing one, each replay with
/// the report line of the same run made in this process.
#[cfg(target_os = "linux")]
#[test]
fn a_refused_standard_error_leaves_the_exit_status_and_the_report_line() {
    let full = || {
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("/dev/full opens for writing")
    };
    let binary = env!("CARGO_BIN_EXE_tod-sim");
    let refused: [&[&str]; 3] = [
        &["--seed"],
        &["--seed", "invalid", "--case", NESTED_PANIC.name],
        &["--seed", "1", "--case", "absent"],
    ];
    for args in refused {
        let output = Command::new(binary)
            .args(args)
            .stderr(full())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
    for (seed, code) in [(0, 0), (1, 1)] {
        let expected = (NESTED_PANIC.run)(seed, Oracle::On);
        assert_eq!(
            expected.failure.is_some(),
            seed == 1,
            "seed 1 nests the panic"
        );
        let output = Command::new(binary)
            .args(["--seed", &seed.to_string(), "--case", NESTED_PANIC.name])
            .stderr(full())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "seed {seed}");
        let line = String::from_utf8(output.stdout).unwrap();
        assert_eq!(line, format!("{}\n", expected.line()), "seed {seed}");
    }
}
