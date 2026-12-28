use std::path::PathBuf;
use std::process::Command;

use tod_sim::eval::replay::{Memory, read_directory, summary};
use tod_sim::eval::version::{Scripted, Version};

#[path = "p7/hosting.rs"]
mod hosting;
#[path = "p7/jobs.rs"]
#[allow(dead_code, reason = "the version runs a part of the mounted world")]
mod jobs;
#[path = "p7/peer.rs"]
#[allow(dead_code, reason = "the version runs a part of the mounted world")]
mod peer;
#[path = "p7/version.rs"]
mod version;
#[path = "p7/world.rs"]
#[allow(dead_code, reason = "the version runs a part of the mounted world")]
mod world;

fn version() -> Box<dyn Version> {
    Box::new(version::Agent { world: 0 })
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

fn child(name: &str, threads: u8) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    let threads = format!("--test-threads={threads}");
    command.args(["--exact", name, "--nocapture", &threads]);
    command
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

    #[cfg(unix)]
    #[test]
    fn each_line_leaves_the_child_in_one_write() {
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixDatagram;
        use std::process::Stdio;

        const SIBLING: &str =
            "wire::the_scripted_version_writes_its_lines_through_the_same_function";
        const END: &[u8] = b"\0";
        let (ours, theirs) = UnixDatagram::pair().expect("a pair of datagram sockets");
        let end = theirs
            .try_clone()
            .expect("a second handle of the child's socket");
        let mut command = super::child(SIBLING, 1);
        command.env_remove("TOD_CASES").env_remove("TOD_MEMORY");
        command.stdout(Stdio::piped()).stderr(OwnedFd::from(theirs));
        let child = command.spawn().expect("the child runs");
        let (status, writes) = std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let (mut writes, mut datagram) = (Vec::new(), vec![0; 1 << 16]);
                loop {
                    let length = ours.recv(&mut datagram).expect("a datagram");
                    if &datagram[..length] == END {
                        return writes;
                    }
                    writes.push(String::from_utf8_lossy(&datagram[..length]).into_owned());
                }
            });
            let output = child.wait_with_output();
            end.send(END).expect("the end mark");
            let status = output.expect("the child ends").status;
            (status, reader.join().expect("the reader ends"))
        });
        assert_eq!(status.code(), Some(0), "{writes:?}");
        let lines = [
            r#"tod-verdict {"case": "dev-d0", "verdict": "new"}"#,
            r#"tod-verdict {"case": "dev-q0", "verdict": "quiet"}"#,
            r#"tod-verdict {"case": "dev-r0", "verdict": "repeat"}"#,
            r#"eval::replay: dir="tests/eval_cases" memory=reset cases=3 judged=3 unreplayable=0"#,
        ];
        assert_eq!(writes, lines.map(|line| format!("\n{line}\n")));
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

            use tod_sim::eval::case::{Label, Pinned, Split, Verdict, read};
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
            fn each_fixture_holds_its_split_its_label_and_its_recording() {
                let rows = [
                    ("dev-d0", Label::Distinct, "atlas", Some(Verdict::Quiet)),
                    ("dev-q0", Label::Quiet, "atlas", None),
                    ("dev-r0", Label::Duplicate, "cedar", Some(Verdict::Repeat)),
                ];
                for (id, label, project, recorded) in rows {
                    let text = std::fs::read_to_string(dir().join(format!("{id}.json")));
                    let case = read(&text.expect("the fixture reads")).expect("a case");
                    let held = (case.id().as_str(), case.split(), case.label());
                    assert_eq!(held, (id, Split::Dev, label));
                    assert_eq!(
                        (case.project(), case.verdict()),
                        (project, recorded),
                        "{id}"
                    );
                }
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
            use std::process::Output;

            use super::{SCRIPTED, dir};

            const REPLAY: &str = "eval::replay";
            const SIBLING: &str =
                "wire::the_scripted_version_writes_its_lines_through_the_same_function";
            const BY_CONDITION: &str =
                "wire::a_version_that_states_its_condition_writes_through_the_same_function";
            const SOUND: &str = r#"{"v": 1, "id": "a-0", "split": "dev", "label": "distinct", "project": "atlas", "inputs": [{"address": "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c", "text": "build 41 of atlas failed: test login_times_out"}], "did": {}}"#;
            const EXPIRED: &str = r#"{"v": 1, "id": "b-1", "split": "dev", "label": "distinct", "project": "atlas", "inputs": [{"address": "16f40bb4a20aad5ff7f803a69c7a53eb97e5f6b3dea89562db2e7d49d189f61c", "text": "build 41 of atlas failed: test login_times_out"}, {"address": "830769eee6342a032a27ee66d06dfed7df956b07874e764340fc3f9bb5f4c73e"}], "did": {"verdict": "new"}}"#;

            #[derive(Debug, Clone, Copy, Default)]
            struct Setting<'a> {
                cases: Option<&'a Path>,
                memory: Option<&'a str>,
                cwd: Option<&'a Path>,
            }

            fn both<'a>(dir: &'a Path, word: &'a str) -> Setting<'a> {
                Setting {
                    cases: Some(dir),
                    memory: Some(word),
                    cwd: None,
                }
            }

            fn child(name: &str, threads: u8, vars: Setting) -> Output {
                let mut command = crate::child(name, threads);
                match vars.cases {
                    Some(dir) => command.env("TOD_CASES", dir),
                    None => command.env_remove("TOD_CASES"),
                };
                match vars.memory {
                    Some(word) => command.env("TOD_MEMORY", word),
                    None => command.env_remove("TOD_MEMORY"),
                };
                if let Some(cwd) = vars.cwd {
                    command.current_dir(cwd);
                }
                command.output().expect("the child runs")
            }

            fn stated(verdict: &str) -> [String; 3] {
                ["dev-d0", "dev-q0", "dev-r0"]
                    .map(|id| format!(r#"tod-verdict {{"case": "{id}", "verdict": "{verdict}"}}"#))
            }

            struct Streams {
                cases: Vec<String>,
                results: Vec<String>,
                out_verdicts: Vec<String>,
                only_harness_stdout: bool,
                err_verdicts: Vec<String>,
                summaries: [Vec<String>; 2],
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
                let summaries = [&out, &errors].map(|lines| {
                    let lines = lines
                        .iter()
                        .filter(|line| line.starts_with("eval::replay: "));
                    lines.cloned().collect::<Vec<_>>()
                });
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
                    summaries,
                    errors,
                }
            }

            #[test]
            fn a_successful_child_cannot_echo_its_summary_to_stdout() {
                let mut output = child(REPLAY, 2, Setting::default());
                assert!(output.status.success());
                let unaltered = streams(&output);
                let out = String::from_utf8_lossy(&output.stdout);
                assert!(unaltered.only_harness_stdout, "{out:?}");
                output.stdout.extend_from_slice(&output.stderr);
                let seen = streams(&output);
                assert!(!seen.only_harness_stdout);
            }

            #[track_caller]
            fn ends_zero(
                (name, threads): (&str, u8),
                vars: Setting,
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
                        let vars = both(&dir, word);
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
                        let lines = stated(verdict);
                        let lines = lines.each_ref().map(String::as_str);
                        let summary = format!(
                            "eval::replay: dir={dir:?} memory={word} cases=3 judged=3 unreplayable=0"
                        );
                        let vars = both(&dir, word);
                        ends_zero((BY_CONDITION, threads), vars, &lines, &summary);
                    }
                }
            }

            #[test]
            fn each_variable_is_read_where_the_other_is_removed() {
                let dir = dir();
                for threads in [1, 2] {
                    for (word, verdict) in [("frozen", "repeat"), ("updating", "quiet")] {
                        let lines = stated(verdict);
                        let lines = lines.each_ref().map(String::as_str);
                        let summary = format!(
                            r#"eval::replay: dir="tests/eval_cases" memory={word} cases=3 judged=3 unreplayable=0"#
                        );
                        let vars = Setting {
                            memory: Some(word),
                            ..Setting::default()
                        };
                        ends_zero((BY_CONDITION, threads), vars, &lines, &summary);
                    }
                    let lines = stated("new");
                    let lines = lines.each_ref().map(String::as_str);
                    let summary = format!(
                        "eval::replay: dir={dir:?} memory=reset cases=3 judged=3 unreplayable=0"
                    );
                    let vars = Setting {
                        cases: Some(&dir),
                        ..Setting::default()
                    };
                    ends_zero((BY_CONDITION, threads), vars, &lines, &summary);
                }
            }

            #[test]
            fn a_child_in_another_directory_replays_it_and_counts_its_expired_case() {
                let base = Path::new(env!("CARGO_TARGET_TMPDIR"));
                let root = base.join(format!("tod-eval-child-{}", std::process::id()));
                let made = [root.join("tests/eval_cases"), root.join("tests"), root];
                for dir in made.iter().rev() {
                    std::fs::create_dir(dir).unwrap_or_else(|error| panic!("{dir:?}: {error}"));
                }
                let [cases, _, root] = &made;
                let files = [("a-0.json", SOUND), ("b-1.json", EXPIRED)];
                let files = files.map(|(name, text)| (cases.join(name), text));
                for (file, text) in &files {
                    std::fs::write(file, text).expect("the case file is written");
                }
                let line = r#"tod-verdict {"case": "a-0", "verdict": "new"}"#;
                for threads in [1, 2] {
                    let summary = format!(
                        "eval::replay: dir={cases:?} memory=updating cases=2 judged=1 unreplayable=1"
                    );
                    let vars = both(cases, "updating");
                    ends_zero((SIBLING, threads), vars, &[line], &summary);
                    let vars = Setting {
                        cwd: Some(root),
                        ..Setting::default()
                    };
                    let summary = r#"eval::replay: dir="tests/eval_cases" memory=reset cases=2 judged=1 unreplayable=1"#;
                    ends_zero((SIBLING, threads), vars, &[line], summary);
                }
                for (file, _) in &files {
                    std::fs::remove_file(file).expect("the case file leaves by its name");
                }
                for dir in &made {
                    std::fs::remove_dir(dir).expect("the directory leaves by its name");
                }
            }

            const LANDED: [&str; 1] = [r#"tod-verdict {"case": "dev-q0", "verdict": "quiet"}"#];
            const TYPED: [&str; 3] = [
                r#"tod-verdict {"case": "p7-d0", "verdict": "new"}"#,
                r#"tod-verdict {"case": "p7-q0", "verdict": "quiet"}"#,
                r#"tod-verdict {"case": "p7-r0", "verdict": "repeat"}"#,
            ];

            #[test]
            fn eval_replay_ends_zero_with_a_verdict_line_for_each_judged_case() {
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
                            "eval::replay: dir={dir:?} memory={word} cases=3 judged=1 unreplayable=0"
                        ),
                        None => r#"eval::replay: dir="tests/eval_cases" memory=reset cases=3 judged=1 unreplayable=0"#.to_owned(),
                    };
                    let vars = Setting {
                        cases: word.map(|_| dir.as_path()),
                        memory: word,
                        cwd: None,
                    };
                    ends_zero((REPLAY, threads), vars, &LANDED, &summary);
                    let dir = dir.with_file_name("eval_cases_p7");
                    let summary = format!(
                        "eval::replay: dir={dir:?} memory={} cases=3 judged=3 unreplayable=0",
                        word.unwrap_or("reset")
                    );
                    let vars = Setting {
                        cases: Some(&dir),
                        memory: word,
                        cwd: None,
                    };
                    ends_zero((REPLAY, threads), vars, &TYPED, &summary);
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
                    let child = child(REPLAY, threads, both(&absent, "reset"));
                    let seen = streams(&child);
                    assert_eq!(child.status.code(), Some(101));
                    assert_eq!(seen.cases, [format!("test {REPLAY} ... FAILED")]);
                    seen.one_result("test result: FAILED. 0 passed; 1 failed;", "an absent path");
                    let verdicts = [seen.out_verdicts, seen.err_verdicts];
                    assert_eq!(verdicts, [Vec::<String>::new(), Vec::new()]);
                    assert_eq!(seen.summaries, [Vec::<String>::new(), Vec::new()]);
                    let refusal = format!("{absent:?} does not read: entity not found");
                    let named = seen.errors.iter().any(|line| line.contains(&refusal));
                    assert!(named, "{:?}", seen.errors);
                }
            }
        }
    }
}
