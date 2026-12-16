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
    let value = std::env::var_os("TOD_MEMORY").map(|value| value.to_string_lossy().into_owned());
    let memory = Memory::of(value.as_deref().map(str::as_bytes));
    memory.unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn run(version: &dyn Version) {
    let (dir, memory) = (cases_dir(), memory());
    let replayed = read_directory(&dir, memory, version);
    let replayed = replayed.unwrap_or_else(|refusal| panic!("{refusal}"));
    let summary = summary(&dir, memory, &replayed);
    for line in replayed.lines.iter().chain([&summary]) {
        let text = format!("\n{line}\n");
        eprint!("{text}");
    }
}

mod eval {
    #[test]
    fn replay() {
        super::run(&*super::version());
    }
}

mod wire {
    use tod_sim::eval::case::{Pinned, Verdict};
    use tod_sim::eval::version::{Condition, Design, Version};

    struct ByCondition;

    impl Version for ByCondition {
        fn design(&self) -> Design {
            Design::default()
        }

        fn attempt(&self, _: &Pinned, memory: &Condition) -> Option<Verdict> {
            match memory {
                Condition::Reset => Some(Verdict::New),
                Condition::Frozen(Some(_)) => Some(Verdict::Repeat),
                Condition::Updating(Some(_)) => Some(Verdict::Quiet),
                Condition::Frozen(None) | Condition::Updating(None) => None,
            }
        }
    }

    #[test]
    fn the_scripted_version_writes_its_lines_through_the_same_function() {
        super::run(&super::Scripted::MatchKnown);
    }

    #[test]
    fn a_version_that_states_its_condition_writes_through_the_same_function() {
        super::run(&ByCondition);
    }
}

mod acceptance {
    mod p9 {
        use std::path::{Path, PathBuf};

        const SCRIPTED: [&str; 3] = [
            r#"tod-verdict {"case": "dev-d0", "verdict": "new"}"#,
            r#"tod-verdict {"case": "dev-q0", "verdict": "quiet"}"#,
            r#"tod-verdict {"case": "dev-r0", "verdict": "repeat"}"#,
        ];

        fn dir() -> PathBuf {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/eval_cases")
        }

        mod fixtures {
            use std::cell::RefCell;

            use tod_sim::eval::case::{Pinned, Verdict};
            use tod_sim::eval::replay::{Memory, Replayed, read_directory};
            use tod_sim::eval::version::{Condition, Design, DoNothing, Scripted, Version};

            use super::{SCRIPTED, dir};

            const MEMORY: &[u8] = b"[\"nightly run of cedar: test export_csv fails\"]";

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

            #[derive(Default)]
            struct Conditions(RefCell<Vec<Condition>>);

            impl Version for Conditions {
                fn design(&self) -> Design {
                    Design::default()
                }

                fn attempt(&self, _: &Pinned, memory: &Condition) -> Option<Verdict> {
                    self.0.borrow_mut().push(memory.clone());
                    None
                }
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
                replayed(&Scripted::MatchKnown, &SCRIPTED);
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

            #[test]
            fn each_fixture_receives_the_memory_file_as_its_word_reads_it() {
                let rows = [
                    (Memory::Reset, Condition::Reset),
                    (Memory::Frozen, Condition::Frozen(Some(MEMORY.to_vec()))),
                    (Memory::Updating, Condition::Updating(Some(MEMORY.to_vec()))),
                ];
                for (memory, condition) in rows {
                    let seen = Conditions::default();
                    let replayed = read_directory(&dir(), memory, &seen);
                    assert_eq!(replayed.map(|replayed| replayed.cases), Ok(3));
                    assert_eq!(
                        seen.0.take(),
                        [condition.clone(), condition.clone(), condition]
                    );
                }
            }
        }

        mod child_runs {
            use std::io::ErrorKind;
            use std::path::Path;
            use std::process::{Command, Output};

            use super::{SCRIPTED, dir};

            const REPLAY: &str = "eval::replay";
            const SIBLING: &str =
                "wire::the_scripted_version_writes_its_lines_through_the_same_function";
            const BY_CONDITION: &str =
                "wire::a_version_that_states_its_condition_writes_through_the_same_function";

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
                results: Vec<String>,
                out_verdicts: Vec<String>,
                only_harness_stdout: bool,
                err_verdicts: Vec<String>,
                errors: Vec<String>,
            }

            impl Streams {
                #[track_caller]
                fn one_result(&self, counts: &str, run: &str) {
                    let [result] = &self.results[..] else {
                        panic!(
                            "{run}: one result line, and the child wrote {:?}",
                            self.results
                        );
                    };
                    assert!(result.starts_with(counts), "{run}: {result}");
                }
            }

            fn streams(child: &Output) -> Streams {
                let lines = |stream: &str, bytes: &[u8]| {
                    let text = std::str::from_utf8(bytes);
                    let text = text.unwrap_or_else(|error| panic!("{stream} is no UTF-8: {error}"));
                    text.lines().map(str::to_owned).collect::<Vec<_>>()
                };
                let out = lines("standard output", &child.stdout);
                let errors = lines("standard error", &child.stderr);
                let verdicts = |lines: &[String]| {
                    let lines = lines.iter().filter(|line| line.starts_with("tod-verdict "));
                    lines.cloned().collect::<Vec<_>>()
                };
                let results = out.iter().filter(|line| line.starts_with("test result: "));
                let cases = out
                    .iter()
                    .filter(|line| line.starts_with("test ") && !line.starts_with("test result: "));
                let only_harness_stdout = matches!(out.as_slice(), [start, header, case, gap, result, end]
                    if start.is_empty() && header == "running 1 test" && case.starts_with("test ")
                        && gap.is_empty() && result.starts_with("test result: ") && end.is_empty());
                Streams {
                    only_harness_stdout,
                    cases: cases.cloned().collect(),
                    results: results.cloned().collect(),
                    out_verdicts: verdicts(&out),
                    err_verdicts: verdicts(&errors),
                    errors,
                }
            }

            #[test]
            fn a_successful_child_cannot_echo_its_summary_to_stdout() {
                let mut output = child(REPLAY, 2, None);
                assert!(output.status.success());
                output.stdout.extend_from_slice(&output.stderr);
                let seen = streams(&output);
                assert!(!seen.only_harness_stdout);
            }

            #[track_caller]
            fn ends_zero(
                (name, threads): (&str, u8),
                vars: Option<(&Path, &str)>,
                verdicts: &[&str],
                summary: &str,
            ) {
                let child = child(name, threads, vars);
                let seen = streams(&child);
                let run = format!("{name} at {threads} threads with {vars:?}");
                let errors = seen.errors.join("\n");
                assert_eq!(child.status.code(), Some(0), "{run}: {errors}");
                assert_eq!(seen.cases, [format!("test {name} ... ok")], "{run}");
                seen.one_result("test result: ok. 1 passed; 0 failed;", &run);
                assert!(seen.only_harness_stdout, "{run}: {:?}", child.stdout);
                let lines = verdicts.iter().chain([&summary]);
                let written: String = lines.map(|line| format!("\n{line}\n")).collect();
                assert_eq!(child.stderr, written.as_bytes(), "{run}: {errors}");
            }

            #[test]
            fn the_sibling_writes_its_verdict_lines_and_summary_to_standard_error() {
                let dir = dir();
                for threads in [1, 2] {
                    for word in ["reset", "frozen", "updating"] {
                        let summary = format!(
                            "eval::replay: dir={dir:?} memory={word} cases=3 judged=3 unreplayable=0"
                        );
                        let vars = Some((dir.as_path(), word));
                        ends_zero((SIBLING, threads), vars, &SCRIPTED, &summary);
                    }
                }
            }

            #[test]
            fn the_replay_runs_under_the_memory_word_that_the_summary_prints() {
                let dir = dir();
                for threads in [1, 2] {
                    for (word, verdict) in [
                        ("reset", "new"),
                        ("frozen", "repeat"),
                        ("updating", "quiet"),
                    ] {
                        let lines = ["dev-d0", "dev-q0", "dev-r0"].map(|id| {
                            format!(r#"tod-verdict {{"case": "{id}", "verdict": "{verdict}"}}"#)
                        });
                        let lines = lines.each_ref().map(String::as_str);
                        let summary = format!(
                            "eval::replay: dir={dir:?} memory={word} cases=3 judged=3 unreplayable=0"
                        );
                        let vars = Some((dir.as_path(), word));
                        ends_zero((BY_CONDITION, threads), vars, &lines, &summary);
                    }
                }
            }

            #[test]
            fn eval_replay_ends_zero_with_its_summary_and_no_verdict_line() {
                let dir = dir();
                let runs = [
                    (1, Some("reset")),
                    (1, Some("frozen")),
                    (1, Some("updating")),
                    (2, None),
                    (2, Some("frozen")),
                    (2, Some("updating")),
                ];
                for (threads, word) in runs {
                    let summary = match word {
                        Some(word) => format!(
                            "eval::replay: dir={dir:?} memory={word} cases=3 judged=0 unreplayable=0"
                        ),
                        None => r#"eval::replay: dir="tests/eval_cases" memory=reset cases=3 judged=0 unreplayable=0"#.to_owned(),
                    };
                    let vars = word.map(|word| (dir.as_path(), word));
                    ends_zero((REPLAY, threads), vars, &[], &summary);
                }
            }

            #[test]
            fn eval_replay_over_an_absent_path_fails_with_the_path() {
                let absent = dir().join("absent");
                let lookup = std::fs::symlink_metadata(&absent).map_err(|error| error.kind());
                assert_eq!(
                    lookup.err(),
                    Some(ErrorKind::NotFound),
                    "the path is absent"
                );
                for threads in [1, 2] {
                    let child = child(REPLAY, threads, Some((&absent, "reset")));
                    let seen = streams(&child);
                    assert_eq!(child.status.code(), Some(101));
                    assert_eq!(seen.cases, [format!("test {REPLAY} ... FAILED")]);
                    seen.one_result("test result: FAILED. 0 passed; 1 failed;", "an absent path");
                    let verdicts = [seen.out_verdicts, seen.err_verdicts];
                    assert_eq!(verdicts, [Vec::<String>::new(), Vec::new()]);
                    let refusal = format!("{absent:?} does not read: entity not found");
                    let named = seen.errors.iter().any(|line| line.contains(&refusal));
                    assert!(named, "{:?}", seen.errors);
                }
            }
        }
    }
}
