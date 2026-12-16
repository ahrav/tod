use std::ffi::OsStr;
use std::path::PathBuf;

use tod_sim::eval::replay::{Memory, read_directory, summary};
use tod_sim::eval::version::{DoNothing, Scripted, Version};

fn version() -> Box<dyn Version> {
    Box::new(DoNothing)
}

fn cases_dir() -> PathBuf {
    std::env::var_os("TOD_CASES").map_or_else(|| PathBuf::from("tests/eval_cases"), PathBuf::from)
}

fn memory() -> Memory {
    let value = std::env::var_os("TOD_MEMORY");
    let memory = Memory::of(value.as_deref().map(OsStr::as_encoded_bytes));
    memory.unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn run(version: &dyn Version) {
    let (dir, memory) = (cases_dir(), memory());
    let replayed = read_directory(&dir, memory, version);
    let replayed = replayed.unwrap_or_else(|refusal| panic!("{refusal}"));
    for line in &replayed.lines {
        eprint!("\n{line}\n");
    }
    eprint!("\n{}\n", summary(&dir, memory, &replayed));
}

mod eval {
    #[test]
    fn replay() {
        super::run(&*super::version());
    }
}

mod wire {
    #[test]
    fn the_scripted_version_writes_its_lines_through_the_same_function() {
        super::run(&super::Scripted::MatchKnown);
    }
}

mod acceptance {
    mod p9 {
        mod fixtures {
            use std::path::{Path, PathBuf};

            use tod_sim::eval::case::{Pinned, Verdict};
            use tod_sim::eval::replay::{Memory, Replayed, read_directory};
            use tod_sim::eval::version::{Condition, Design, DoNothing, Scripted, Version};

            struct QuietIsNew;

            impl Version for QuietIsNew {
                fn design(&self) -> Design {
                    Design::default()
                }

                fn attempt(&self, pinned: &Pinned, _: &Condition) -> Option<Verdict> {
                    let first = pinned.inputs().first()?;
                    first.is_empty().then_some(Verdict::New)
                }
            }

            fn dir() -> PathBuf {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/eval_cases")
            }

            #[track_caller]
            fn replayed(version: &dyn Version, lines: &[&str]) {
                for memory in [Memory::Reset, Memory::Frozen, Memory::Updating] {
                    let replayed = read_directory(&dir(), memory, version);
                    let expected = Replayed {
                        lines: lines.iter().map(|line| (*line).to_owned()).collect(),
                        cases: 3,
                        judged: lines.len(),
                        unreplayable: 0,
                    };
                    assert_eq!(replayed, Ok(expected), "{memory:?}");
                }
            }

            #[test]
            fn the_scripted_version_judges_each_fixture_in_id_order() {
                let lines = [
                    r#"tod-verdict {"case": "dev-d0", "verdict": "new"}"#,
                    r#"tod-verdict {"case": "dev-q0", "verdict": "quiet"}"#,
                    r#"tod-verdict {"case": "dev-r0", "verdict": "repeat"}"#,
                ];
                replayed(&Scripted::MatchKnown, &lines);
            }

            #[test]
            fn the_do_nothing_version_gives_three_cases_and_no_line() {
                replayed(&DoNothing, &[]);
            }

            #[test]
            fn a_version_that_judges_one_fixture_gives_its_line_alone() {
                let line = r#"tod-verdict {"case": "dev-q0", "verdict": "new"}"#;
                replayed(&QuietIsNew, &[line]);
            }
        }

        mod child_runs {
            use std::path::{Path, PathBuf};
            use std::process::{Command, Output};

            const REPLAY: &str = "eval::replay";
            const SIBLING: &str =
                "wire::the_scripted_version_writes_its_lines_through_the_same_function";

            fn dir() -> PathBuf {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/eval_cases")
            }

            fn child(name: &str, threads: u8, vars: Option<(&Path, &str)>) -> Output {
                let mut command = Command::new(std::env::current_exe().expect("the test binary"));
                let threads = format!("--test-threads={threads}");
                command.args(["--exact", name, "--nocapture", &threads]);
                match vars {
                    Some((dir, word)) => command.env("TOD_CASES", dir).env("TOD_MEMORY", word),
                    None => command.env_remove("TOD_CASES").env_remove("TOD_MEMORY"),
                };
                command.output().expect("the child runs")
            }

            struct Streams {
                cases: Vec<String>,
                result: String,
                verdicts: [Vec<String>; 2],
                errors: Vec<String>,
            }

            fn streams(child: &Output) -> Streams {
                let out = String::from_utf8_lossy(&child.stdout).into_owned();
                let err = String::from_utf8_lossy(&child.stderr).into_owned();
                let lines = |text: &str| text.lines().map(str::to_owned).collect::<Vec<_>>();
                let (out, errors) = (lines(&out), lines(&err));
                let verdicts = |lines: &[String]| {
                    let lines = lines.iter().filter(|line| line.starts_with("tod-verdict "));
                    lines.cloned().collect::<Vec<_>>()
                };
                let result = out.iter().find(|line| line.starts_with("test result: "));
                Streams {
                    cases: out
                        .iter()
                        .filter(|line| {
                            line.starts_with("test ") && !line.starts_with("test result: ")
                        })
                        .cloned()
                        .collect(),
                    result: result.cloned().unwrap_or_default(),
                    verdicts: [verdicts(&out), verdicts(&errors)],
                    errors,
                }
            }

            #[test]
            fn the_sibling_writes_its_verdict_lines_and_summary_to_standard_error() {
                let lines = [
                    r#"tod-verdict {"case": "dev-d0", "verdict": "new"}"#,
                    r#"tod-verdict {"case": "dev-q0", "verdict": "quiet"}"#,
                    r#"tod-verdict {"case": "dev-r0", "verdict": "repeat"}"#,
                ];
                for threads in [1, 2] {
                    for word in ["reset", "frozen", "updating"] {
                        let child = child(SIBLING, threads, Some((&dir(), word)));
                        let seen = streams(&child);
                        assert_eq!(
                            child.status.code(),
                            Some(0),
                            "{threads} {word}: {}",
                            seen.errors.join("\n")
                        );
                        assert_eq!(seen.cases, [format!("test {SIBLING} ... ok")]);
                        assert!(
                            seen.result
                                .starts_with("test result: ok. 1 passed; 0 failed;")
                        );
                        assert_eq!(
                            seen.verdicts,
                            [Vec::new(), lines.map(str::to_owned).to_vec()]
                        );
                        let dir = dir();
                        let summary = format!(
                            "eval::replay: dir={dir:?} memory={word} cases=3 judged=3 unreplayable=0"
                        );
                        assert!(seen.errors.contains(&summary), "{:?}", seen.errors);
                    }
                }
            }

            #[test]
            fn eval_replay_ends_zero_with_its_summary_and_no_verdict_line() {
                let runs = [
                    (1, Some("reset")),
                    (1, Some("frozen")),
                    (1, Some("updating")),
                ];
                let runs =
                    runs.into_iter()
                        .chain([(2, None), (2, Some("frozen")), (2, Some("updating"))]);
                for (threads, word) in runs {
                    let dir = dir();
                    let child = child(REPLAY, threads, word.map(|word| (dir.as_path(), word)));
                    let seen = streams(&child);
                    assert_eq!(
                        child.status.code(),
                        Some(0),
                        "{threads} {word:?}: {}",
                        seen.errors.join("\n")
                    );
                    assert_eq!(seen.cases, [format!("test {REPLAY} ... ok")]);
                    assert!(
                        seen.result
                            .starts_with("test result: ok. 1 passed; 0 failed;")
                    );
                    assert_eq!(seen.verdicts, [Vec::<String>::new(), Vec::new()]);
                    let summary = match word {
                        Some(word) => format!(
                            "eval::replay: dir={dir:?} memory={word} cases=3 judged=0 unreplayable=0"
                        ),
                        None => r#"eval::replay: dir="tests/eval_cases" memory=reset cases=3 judged=0 unreplayable=0"#.to_owned(),
                    };
                    assert!(seen.errors.contains(&summary), "{:?}", seen.errors);
                }
            }

            #[test]
            fn eval_replay_over_an_absent_path_fails_with_the_path() {
                let absent = dir().join("absent");
                assert!(!absent.exists(), "the path is absent");
                for threads in [1, 2] {
                    let child = child(REPLAY, threads, Some((&absent, "reset")));
                    let seen = streams(&child);
                    assert_eq!(child.status.code(), Some(101));
                    assert_eq!(seen.cases, [format!("test {REPLAY} ... FAILED")]);
                    assert_eq!(seen.verdicts, [Vec::<String>::new(), Vec::new()]);
                    let path = format!("{absent:?}");
                    assert!(
                        seen.errors.iter().any(|line| line.contains(&path)),
                        "{:?}",
                        seen.errors
                    );
                }
            }
        }
    }
}
