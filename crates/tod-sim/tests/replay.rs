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
