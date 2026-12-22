//! At seed 7, `tod-sim` must emit the same report lines in the same order for `memory` and `sqlite` as when
//! `twin::DIR` is unset.

use std::path::Path;
use std::process::Command;

use tod_sim::twin::{ANSWERS, DIR};

fn run(answers: Option<&str>) -> (Vec<String>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod-sim"));
    command.args(["--seed", "7"]).env_remove(DIR);
    let dir = answers.map(|answers| {
        let name = format!("twin-{answers}-{}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::create_dir_all(&dir).expect("a directory for the stores");
        command.env(DIR, &dir).env(ANSWERS, answers);
        dir
    });
    let output = command.output().expect("the binary runs");
    let errors = String::from_utf8(output.stderr).expect("standard error is UTF-8");
    assert!(output.status.success(), "{answers:?}: {errors}");
    if let Some(dir) = dir {
        std::fs::remove_dir(&dir).expect("each world removed its store directory");
    }
    let lines = String::from_utf8(output.stdout).expect("standard output is UTF-8");
    (lines.lines().map(str::to_owned).collect(), errors)
}

#[test]
fn each_case_keeps_its_line_under_each_store_s_answers() {
    let (plain, errors) = run(None);
    assert!(!plain.is_empty() && !errors.contains("twin:"), "{errors}");
    for answers in ["memory", "sqlite"] {
        let (lines, errors) = run(Some(answers));
        assert_eq!(lines, plain, "{answers}");
        let totals = errors
            .lines()
            .find(|line| line.starts_with("twin: worlds="));
        let totals = totals.expect("the binary prints the totals of the twin");
        assert!(totals.ends_with(" unequal_kinds=0"), "{totals}");
        assert!(!totals.contains(" commit=0 "), "{totals}");
    }
}
