#[path = "service/parent_arms.rs"]
mod parent_arms;
#[path = "service/case.rs"]
mod support;
#[path = "service/watch.rs"]
mod watch;

use std::collections::BTreeSet;
use std::fs::{self, Permissions};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tod::cli::{DRILL_USAGE, USAGE};
use tod::drill::verdict::{Facts, Judge, Judged, Verdict, verdict};
use tod::drill::world::World;
use tod::drill::{self, Drill, Recovery, cancel_wait, stop_intake};
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::predicates::{Snapshot, SourceLog};
use tod_core::records::{Alert, DeliveryKey, EventStatus, Key, Position, Timestamp, WaitState};
use tod_core::verbs::{HealthState, IntakeHealth};

use support::Case;

const SEEDS: std::ops::Range<u64> = 0..12;
const CONTROL_SEEDS: [u64; 4] = [0, 1, 2, 3];

/// `CONTRACT` holds each drill's command word, its line's two lists and its two named predicates.
const CONTRACT: [(&str, Drill, &str, &str, [&str; 2]); 2] = [
    (
        "stop-intake",
        Drill::StopIntake,
        r#"["I5"]"#,
        r#"["delay"]"#,
        ["i5_e", "end_intake"],
    ),
    (
        "cancel-wait",
        Drill::CancelWait,
        r#"["I3"]"#,
        r#"["reorder"]"#,
        ["i3_c", "end_waits"],
    ),
];

/// `capture` reads up to `CAP + 1` bytes per pipe to detect output exceeding `CAP`.
const CAP: u64 = 64 * 1024;

/// `Stream` names the pipe whose first line `capture` reads before it waits for the exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stream {
    Out,
    Err,
}

fn binary(words: &[&str], tmpdir: &Path, cwd: &Path, stream: Stream) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command
        .args(words)
        .env("TMPDIR", tmpdir)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    capture(&mut command, stream)
}

/// `capture` drains the pipe other than `stream` on a thread so a full pipe cannot block the child.
fn capture(command: &mut Command, stream: Stream) -> Output {
    type Pipe = Box<dyn Read + Send>;
    let mut child = command.spawn().expect("the binary runs");
    let out = child.stdout.take().map(|pipe| Box::new(pipe) as Pipe);
    let err = child.stderr.take().map(|pipe| Box::new(pipe) as Pipe);
    let (read, other) = match stream {
        Stream::Out => (out, err),
        Stream::Err => (err, out),
    };
    let drained = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(pipe) = other {
            let read = pipe.take(CAP + 1).read_to_end(&mut bytes);
            read.expect("the other pipe reads");
        }
        bytes
    });
    let mut reader = BufReader::new(read.expect("a pipe").take(CAP + 1));
    let mut first = Vec::new();
    reader
        .read_until(b'\n', &mut first)
        .expect("the line reads");
    let lined = first.ends_with(b"\n");
    reader.read_to_end(&mut first).expect("the rest reads");
    drop(reader);
    let over = first.len() as u64 > CAP;
    if over {
        child.kill().expect("the child is killed");
    }
    let status = child.wait().expect("the binary exits");
    let other = drained.join().expect("the other pipe drains");
    assert!(
        !over && other.len() as u64 <= CAP,
        "a pipe passed {CAP} bytes"
    );
    assert!(lined, "a whole line before the exit: {first:?}");
    let (stdout, stderr) = match stream {
        Stream::Out => (first, other),
        Stream::Err => (other, first),
    };
    Output {
        status,
        stdout,
        stderr,
    }
}

fn dir(case: &Case, name: &str, mode: u32) -> PathBuf {
    let dir = case.root().join(name);
    fs::create_dir(&dir).expect("a new directory");
    fs::set_permissions(&dir, Permissions::from_mode(mode)).expect("the mode is set");
    dir
}

fn one_line(out: &[u8]) -> (String, serde_json::Value) {
    let text = String::from_utf8(out.to_vec()).expect("UTF-8");
    let line = text.strip_suffix('\n').filter(|line| !line.contains('\n'));
    let line = line.unwrap_or_else(|| panic!("one line: {text:?}"));
    let value = serde_json::from_str(line).unwrap_or_else(|_| panic!("JSON: {line}"));
    (line.to_owned(), value)
}

fn tree(root: &Path) -> Vec<(PathBuf, u64, u64)> {
    let mut found = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).expect("a listing") {
            let path = entry.expect("an entry").path();
            let meta = fs::symlink_metadata(&path).expect("the name reads");
            if meta.is_dir() {
                dirs.push(path.clone());
            }
            found.push((path, meta.len(), meta.ino()));
        }
    }
    found.sort();
    found
}

fn line_words(drill: Drill) -> [&'static str; 5] {
    let row = CONTRACT.iter().find(|row| row.1 == drill);
    let name = row.expect("each drill stands in the contract").0;
    ["drill", name, "--destination", "test", "--json"]
}

/// `CONTRACT` supplies the reference values for checking the library's verdict line.
fn expected(drill: Drill, result: &str, seed: u64, violations: &[&str]) -> String {
    let row = CONTRACT.into_iter().find(|row| row.1 == drill);
    let (name, _, invariants, faults, _) = row.expect("each drill stands in the contract");
    let quoted: Vec<String> = violations.iter().map(|id| format!(r#""{id}""#)).collect();
    let violations = quoted.join(",");
    format!(
        r#"{{"v":1,"drill":"{name}","result":"{result}","seed":{seed},"invariants":{invariants},"faults":{faults},"violations":[{violations}]}}"#
    )
}

fn run(
    drill: Drill,
    seed: u64,
    parent: &Path,
    recovery: Recovery,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    let mut err = Vec::new();
    let ran = drill::world::run(drill, seed, parent, recovery, out, &mut err);
    assert_eq!(String::from_utf8_lossy(&err), "", "the error stream");
    ran
}

fn played(
    drill: Drill,
    seed: u64,
    dir: &Path,
    recovery: Recovery,
) -> (drill::world::Played, Judged) {
    let played = drill::world::play(drill, seed, dir, recovery).expect("the world builds");
    let judged = played.judge.judged(drill, played.facts);
    (played, judged)
}

mod dr_2_verdict_is_total {
    use super::*;

    #[test]
    fn the_verdict_over_the_32_combinations_of_its_five_facts_passes_one() {
        let mut counts = [0_usize; 3];
        for bits in 0_u8..32 {
            let fact = |n: u8| bits & (1 << n) != 0;
            let facts = Facts {
                violated: fact(0),
                unbuilt: fact(1),
                unseen: fact(2),
                unpremised: fact(3),
                missed: fact(4),
            };
            let expected = match (fact(0), fact(1) || fact(2), fact(3) || fact(4)) {
                (true, _, _) => Verdict::Fail,
                (false, true, _) => Verdict::Invalid,
                (false, false, true) => Verdict::Fail,
                (false, false, false) => Verdict::Pass,
            };
            let found = verdict(facts);
            assert_eq!(found, expected, "{facts:?}");
            let at = [Verdict::Pass, Verdict::Fail, Verdict::Invalid];
            counts[at.iter().position(|one| *one == found).expect("a verdict")] += 1;
        }
        assert_eq!(counts, [1, 19, 12], "pass, fail and invalid");
        let words = [Verdict::Pass, Verdict::Fail, Verdict::Invalid].map(Verdict::word);
        assert_eq!(words, ["pass", "fail", "invalid"]);
    }

    #[test]
    fn a_judge_that_counted_no_premise_of_a_named_predicate_reads_fail() {
        let case = Case::new("drill-premise");
        for drill in Drill::ALL {
            let world = World::build(case.root(), drill, 0).expect("a world");
            let mut judge = Judge::default();
            world.observe(&mut judge).expect("a snapshot");
            let judged = judge.judged(drill, Facts::default());
            for name in drill.named_predicates() {
                assert_eq!(judge.tally().premise_count(name), 0, "{name}");
            }
            assert!(
                judged.facts().unpremised && !judged.facts().violated,
                "{judged:?}"
            );
            assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
            if drill == Drill::StopIntake {
                let source = tod::serve::setup::source();
                let quiet = IntakeHealth::new(HealthState::Quiet, Position::START, 0);
                judge.health(&source, &quiet);
                assert_eq!(judge.tally().premise_count("i5_e"), 0, "held");
                world.observe(&mut judge).expect("a snapshot");
                assert_eq!(judge.tally().premise_count("i5_e"), 1);
                let judged = judge.judged(drill, Facts::default());
                assert!(
                    judged.facts().unpremised && !judged.facts().violated,
                    "{judged:?}"
                );
                assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
            }
            assert!(world.remove(), "the run's names are removed");
        }
        let source = tod::serve::setup::source();
        let key = DeliveryKey::new("k").expect("a key");
        let log = SourceLog::new(source, vec![key], 0, 0);
        let at = Timestamp::from_millis(1);
        let mut judge = Judge::default();
        judge.step(Snapshot::new(at, Vec::<Versioned>::new(), [log], []));
        judge.end(Drill::StopIntake);
        assert_eq!(judge.tally().premise_count("end_intake"), 1);
        let judged = judge.judged(Drill::StopIntake, Facts::default());
        assert!(
            judged.facts().unpremised,
            "i5_e counted no premise: {judged:?}"
        );
        let (passed, pass) = played(Drill::StopIntake, 0, case.root(), Recovery::Played);
        assert_eq!(pass.verdict(), Verdict::Pass, "{pass:?}");
        let mut ended = Judge::default();
        ended.step(passed.judge.last().expect("a snapshot").clone());
        ended.end(Drill::StopIntake);
        assert!(ended.tally().is_clean(), "{:?}", ended.tally());
        assert!(ended.tally().premise_count("end_intake") > 0, "end_intake");
        assert_eq!(ended.tally().premise_count("i5_e"), 0, "i5_e");
        let judged = ended.judged(Drill::StopIntake, Facts::default());
        let facts = judged.facts();
        assert!(
            facts.unpremised && !facts.violated,
            "a clean tally with no count of i5_e: {judged:?}"
        );
        assert_eq!(judged.verdict(), Verdict::Fail, "end_intake alone");
        assert!(passed.world.remove(), "the run's names are removed");
        let (played, _) = played(Drill::CancelWait, 0, case.root(), Recovery::Played);
        let settled = played.judge.last().expect("a snapshot").clone();
        let wait = settled.waits().next().expect("a settled wait");
        assert_ne!(wait.state, WaitState::Open);
        let mut ended = Judge::default();
        ended.step(settled.clone());
        ended.end(Drill::CancelWait);
        let mut stepped = Judge::default();
        stepped.step(settled.clone());
        stepped.step(settled.clone());
        let key = Key::Wait(wait.correlation_id);
        let moved = settled.records().values().map(|row| match row.record() {
            Record::Wait(_) if settled.records().get(&key) == Some(row) => {
                Versioned::new(row.record().clone(), row.version() + 1)
            }
            _ => row.clone(),
        });
        let sources = settled.sources().values().cloned();
        let sinks = settled.destinations().values().cloned();
        let moved = Snapshot::new(settled.at(), moved.collect::<Vec<_>>(), sources, sinks);
        let mut rewritten = Judge::default();
        rewritten.step(settled.clone());
        rewritten.step(moved);
        let violations = rewritten.tally().violations.iter();
        let clauses: Vec<&str> = violations.map(|violation| violation.clause).collect();
        assert_eq!(
            clauses,
            ["I3.c"],
            "a settled wait put again under a higher version"
        );
        let rows = [(ended, "end_waits", "i3_c"), (stepped, "i3_c", "end_waits")];
        for (judge, counted, absent) in rows {
            assert!(judge.tally().premise_count(counted) > 0, "{counted}");
            assert_eq!(judge.tally().premise_count(absent), 0, "{absent}");
            let judged = judge.judged(Drill::CancelWait, Facts::default());
            let facts = judged.facts();
            assert!(facts.unpremised && !facts.violated, "{judged:?}");
            assert_eq!(judged.verdict(), Verdict::Fail, "{counted} alone");
        }
        assert!(played.world.remove(), "the run's names are removed");
        for (_, drill, _, _, named) in CONTRACT {
            assert_eq!(drill.named_predicates(), named, "{drill:?}");
        }
        case.finish();
    }

    #[test]
    fn stop_intake_without_its_recovery_reads_fail_with_i1_e_at_four_seeds() {
        let case = Case::new("drill-stop-control");
        for seed in CONTROL_SEEDS {
            let judged = drill::world::judge(Drill::StopIntake, seed, case.root(), Recovery::Left);
            assert_eq!(judged.verdict(), Verdict::Fail, "seed {seed}: {judged:?}");
            let schedule = stop_intake::Schedule::draw(&InMemoryEntropy::new(seed));
            let clauses = vec!["I1.e"; schedule.burst + 1];
            assert_eq!(judged.violations(), clauses, "seed {seed}");
        }
        case.finish();
    }

    #[test]
    fn cancel_wait_without_its_settlements_reads_fail_with_one_wait_open_at_four_seeds() {
        let case = Case::new("drill-cancel-control");
        for seed in CONTROL_SEEDS {
            let (played, judged) = played(Drill::CancelWait, seed, case.root(), Recovery::Left);
            assert_eq!(judged.verdict(), Verdict::Fail, "seed {seed}: {judged:?}");
            assert_eq!(judged.violations(), ["end_waits"], "seed {seed}");
            let last = played.judge.last().expect("a snapshot");
            let states: Vec<WaitState> = last.waits().map(|wait| wait.state).collect();
            assert_eq!(states, [WaitState::Open], "seed {seed}");
        }
        case.finish();
    }

    #[test]
    fn the_stop_intake_control_through_run_reads_the_burst_of_the_seed_it_prints() {
        let case = Case::new("drill-stop-run");
        let burst = |seed: u64| stop_intake::Schedule::draw(&InMemoryEntropy::new(seed)).burst;
        let wide = (1..64_u64)
            .map(|k| (k << 32) | 1)
            .find(|seed| burst(*seed) != burst(1));
        let wide = wide.expect("a seed above 2^32 whose low half is 1 draws another burst");
        let seeds = [0, 1, 2, 3, wide];
        let bursts: BTreeSet<usize> = seeds.iter().map(|seed| burst(*seed)).collect();
        assert!(bursts.len() >= 2, "{bursts:?}");
        for seed in seeds {
            let mut out = Vec::new();
            let ran = run(
                Drill::StopIntake,
                seed,
                case.root(),
                Recovery::Left,
                &mut out,
            );
            ran.expect("a line");
            let (line, value) = one_line(&out);
            let printed = value["seed"].as_u64().expect("a whole-number seed");
            assert_eq!(printed, seed, "{line}");
            let clauses = vec!["I1.e"; burst(printed) + 1];
            assert_eq!(value["violations"], serde_json::json!(clauses), "{line}");
            assert_eq!(line, expected(Drill::StopIntake, "fail", seed, &clauses));
        }
        case.finish();
    }
}

mod dr_5_stop_intake_reads_i5 {
    use super::*;

    #[test]
    fn at_seeds_0_to_11_stop_intake_passes_with_a_premise_for_each_reading_and_one_stale_note() {
        let case = Case::new("drill-stop-intake");
        for seed in SEEDS {
            let schedule = stop_intake::Schedule::draw(&InMemoryEntropy::new(seed));
            let (played, judged) = played(Drill::StopIntake, seed, case.root(), Recovery::Played);
            assert_eq!(judged.verdict(), Verdict::Pass, "seed {seed}: {judged:?}");
            let tally = played.judge.tally();
            let readings = schedule.intervals.len() as u64 + 3;
            assert_eq!(tally.premise_count("i5_e"), readings, "seed {seed}");
            let burst = schedule.burst as u64;
            assert_eq!(tally.premise_count("end_intake"), burst, "seed {seed}");
            let last = played.judge.last().expect("a snapshot");
            let notes = last.records().keys();
            let notes: Vec<&Key> = notes.filter(|key| matches!(key, Key::Note(_))).collect();
            let checked = schedule.intervals.iter().sum::<u64>();
            let onset = tod::drill::world::START.as_millis() + checked + 60_000;
            let source = tod::serve::setup::source();
            let onset = Timestamp::from_millis(onset);
            let stale = Alert::StaleIntake { source, onset }
                .id()
                .expect("a note id");
            assert_eq!(
                notes,
                [&Key::Note(stale)],
                "seed {seed}: the one stale note"
            );
            let events = last.records().values();
            let events = events.filter(|row| matches!(row.record(), Record::Event(_)));
            assert_eq!(events.count(), schedule.burst, "seed {seed}");
            assert!(
                played.world.remove(),
                "seed {seed}: the run's names are removed"
            );
        }
        case.finish();
    }
}

mod dr_6_cancel_wait_first_settlement_stands {
    use super::*;

    #[test]
    fn at_seeds_0_to_11_cancel_wait_passes_and_the_wait_keeps_the_first_settlement() {
        let case = Case::new("drill-cancel-wait");
        let (mut early, mut orders) = (BTreeSet::new(), BTreeSet::new());
        for seed in SEEDS {
            let schedule = cancel_wait::Schedule::draw(&InMemoryEntropy::new(seed));
            let (played, judged) = played(Drill::CancelWait, seed, case.root(), Recovery::Played);
            assert_eq!(judged.verdict(), Verdict::Pass, "seed {seed}: {judged:?}");
            let tally = played.judge.tally();
            let settled_before = if schedule.early { 3 } else { 4 };
            assert_eq!(tally.premise_count("i3_c"), settled_before, "seed {seed}");
            assert_eq!(tally.premise_count("end_waits"), 1, "seed {seed}");
            let last = played.judge.last().expect("a snapshot");
            let states: Vec<WaitState> = last.waits().map(|wait| wait.state).collect();
            let first = match schedule.early {
                true => WaitState::Completed,
                false => WaitState::Cancelled,
            };
            assert_eq!(states, [first], "seed {seed}");
            let wait = last.waits().next().expect("the wait");
            let deadline = tod::drill::world::START.as_millis() + schedule.deadline_ms;
            let deadline = Timestamp::from_millis(deadline);
            assert_eq!(
                wait.deadline, deadline,
                "seed {seed}: the scheduled deadline"
            );
            let completion = last.events().find(|event| event.correlation_id.is_some());
            let completion = completion.expect("the completion event");
            let taken = (completion.status, completion.task);
            let handled = (EventStatus::Handled, Some(wait.task));
            assert_eq!(taken, handled, "seed {seed}: the offered completion");
            let before_timeout = completion.created_at < wait.deadline;
            let expected = schedule.early || schedule.completion_first;
            assert_eq!(before_timeout, expected, "seed {seed}: the drawn order");
            early.insert(schedule.early);
            if !schedule.early {
                orders.insert(schedule.completion_first);
            }
            assert!(
                played.world.remove(),
                "seed {seed}: the run's names are removed"
            );
        }
        assert_eq!(
            early,
            BTreeSet::from([false, true]),
            "an early and a late run"
        );
        assert_eq!(
            orders,
            BTreeSet::from([false, true]),
            "both orders behind the cancel in late runs, where the stored completion shows the order"
        );
        case.finish();
    }
}

mod dr_4_one_line_and_status {
    use super::*;

    #[test]
    fn the_built_binary_prints_one_passing_line_whose_seed_replays_byte_for_byte() {
        for (name, drill, _, _, _) in CONTRACT {
            let case = Case::new("drill-binary");
            let (tmp, cwd) = (dir(&case, "tmp", 0o1777), dir(&case, "cwd", 0o700));
            let before = (support::listing(&tmp), support::listing(&cwd));
            let words = ["drill", name, "--destination", "test", "--json"];
            let output = binary(&words, &tmp, &cwd, Stream::Out);
            let err = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(0), "{err}");
            assert_eq!(err, "", "the drill writes nothing to standard error");
            let (line, value) = one_line(&output.stdout);
            let seed = value["seed"].as_u64().unwrap_or_else(|| panic!("{line}"));
            assert!(seed < 1 << 53, "a seed that a double holds exactly: {line}");
            assert_eq!(line, expected(drill, "pass", seed, &[]));
            let after = (support::listing(&tmp), support::listing(&cwd));
            assert_eq!(after, before, "the drill's directory is gone: {line}");
            let mut replay = Vec::new();
            run(drill, seed, &tmp, Recovery::Played, &mut replay).expect("a line");
            assert_eq!(replay, output.stdout);
            assert_eq!(
                support::listing(&tmp),
                before.0,
                "the replay's directory is gone"
            );
            case.finish();
        }
    }

    fn without_comments(text: &str) -> String {
        let lines = text.lines();
        let kept: Vec<&str> = lines
            .map(|line| line.split("//").next().unwrap_or_default())
            .collect();
        kept.join("\n")
    }

    /// The `fnseed(` count catches a second `seed` in a nested module even when the expected clock call still
    /// matches.
    fn host_seeded(text: &str) -> bool {
        let kept: String = without_comments(text).split_whitespace().collect();
        let seed = "pubfnseed()->u64{seed_at(std::time::SystemTime::now())}";
        kept.matches(seed).count() == 1 && kept.matches("fnseed(").count() == 1
    }

    fn drill_arm(text: &str) -> bool {
        parent_arms::two_arms(&without_comments(text))
    }

    #[test]
    fn seed_reads_the_hosts_clock_and_the_drills_arm_of_main_passes_it() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let module = fs::read_to_string(src.join("drill/mod.rs")).expect("the drill module");
        assert!(
            host_seeded(&module),
            "seed() hands SystemTime::now() to seed_at"
        );
        let reading = "seed_at(std::time::SystemTime::now())";
        let refused = [
            module.replacen(reading, "seed_at(std::time::UNIX_EPOCH)", 1),
            module.replacen(reading, "7", 1),
            module.replacen(reading, "seed_at(started())", 1),
            format!("{module}\nmod fixed {{\n    pub fn seed() -> u64 {{\n        7\n    }}\n}}\n"),
        ];
        for planted in &refused {
            assert_ne!(planted, &module);
            assert!(!host_seeded(planted), "{planted}");
        }
        let main = fs::read_to_string(src.join("main.rs")).expect("the binary's source");
        assert!(drill_arm(&main), "the drill's arm passes drill::seed()");
        parent_arms::check_relocations(&main, drill_arm);
        let passed = "drill::seed(),";
        assert_eq!(main.matches(passed).count(), 1, "one seed argument");
        let refused = [
            main.replacen(passed, "7,", 1),
            main.replacen(passed, "drill::SEED_BOUND,", 1),
            main.replacen(passed, "u64::from(std::process::id()),", 1),
        ];
        for planted in &refused {
            assert_ne!(planted, &main);
            assert!(!drill_arm(planted), "{planted}");
        }
    }

    #[test]
    fn the_library_prints_the_seed_it_is_given_and_equal_bytes_at_one_seed() {
        let case = Case::new("drill-library");
        for drill in Drill::ALL {
            for seed in [0, 7, u64::MAX] {
                let runs: Vec<Vec<u8>> = (0..2)
                    .map(|_| {
                        let mut out = Vec::new();
                        run(drill, seed, case.root(), Recovery::Played, &mut out).expect("a line");
                        out
                    })
                    .collect();
                assert_eq!(runs[0], runs[1], "{drill:?} at {seed}");
                let (line, _) = one_line(&runs[0]);
                assert_eq!(line, expected(drill, "pass", seed, &[]));
            }
        }
        assert_eq!(
            support::listing(case.root()),
            Vec::new(),
            "each directory is gone"
        );
        case.finish();
    }

    #[test]
    fn two_plays_at_one_seed_end_in_equal_stores() {
        let case = Case::new("drill-replay");
        for drill in Drill::ALL {
            let last = |seed: u64| {
                let (played, judged) = played(drill, seed, case.root(), Recovery::Played);
                assert_eq!(judged.verdict(), Verdict::Pass, "{drill:?}: {judged:?}");
                let last = played.judge.last().expect("a snapshot").clone();
                assert!(played.world.remove(), "the run's names are removed");
                last
            };
            let (first, again, other) = (last(7), last(7), last(8));
            assert_eq!(
                first, again,
                "{drill:?}: every record, log and time at seed 7"
            );
            assert_ne!(first, other, "{drill:?}: seed 8 plays another world");
        }
        case.finish();
    }

    #[test]
    fn seeds_0_to_11_draw_two_schedules_or_more_for_each_drill() {
        let draws = |seed| InMemoryEntropy::new(seed);
        let mut stop: Vec<stop_intake::Schedule> = Vec::new();
        let mut cancel: Vec<cancel_wait::Schedule> = Vec::new();
        for seed in SEEDS {
            let schedule = stop_intake::Schedule::draw(&draws(seed));
            if !stop.contains(&schedule) {
                stop.push(schedule);
            }
            let schedule = cancel_wait::Schedule::draw(&draws(seed));
            let shape = |one: &cancel_wait::Schedule| (one.early, one.completion_first);
            if !cancel.iter().any(|kept| shape(kept) == shape(&schedule)) {
                cancel.push(schedule);
            }
        }
        assert!(stop.len() >= 2, "{stop:?}");
        assert!(cancel.len() >= 2, "{cancel:?}");
    }

    #[test]
    fn a_world_that_is_not_built_reads_invalid_at_status_0_and_makes_nothing() {
        for drill in Drill::ALL {
            let case = Case::new("drill-unbuilt");
            let (open, cwd) = (dir(&case, "open", 0o777), dir(&case, "cwd", 0o700));
            let output = binary(&line_words(drill), &open, &cwd, Stream::Out);
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            let err = String::from_utf8_lossy(&output.stderr);
            assert_eq!(err, "", "a refused parent writes nothing to standard error");
            let (line, value) = one_line(&output.stdout);
            let seed = value["seed"].as_u64().unwrap_or_else(|| panic!("{line}"));
            assert_eq!(line, expected(drill, "invalid", seed, &[]));
            let mut out = Vec::new();
            run(drill, 3, &open, Recovery::Played, &mut out).expect("a line");
            let (line, _) = one_line(&out);
            assert_eq!(line, expected(drill, "invalid", 3, &[]));
            assert_eq!(support::listing(&open), Vec::new(), "nothing is made");
            case.finish();
        }
    }

    #[test]
    fn a_failed_drill_keeps_its_directory_and_prints_its_line() {
        let case = Case::new("drill-kept");
        let mut out = Vec::new();
        let ran = run(Drill::CancelWait, 2, case.root(), Recovery::Left, &mut out);
        ran.expect("a line");
        let (line, _) = one_line(&out);
        assert_eq!(line, expected(Drill::CancelWait, "fail", 2, &["end_waits"]));
        let kept = support::listing(case.root());
        assert_eq!(kept.len(), 1, "one directory stays: {kept:?}");
        let kept = case.root().join(&kept[0].0);
        let mode = fs::symlink_metadata(&kept)
            .expect("the directory reads")
            .mode();
        assert_eq!(mode & 0o7777, 0o700);
        assert!(!tree(&kept).is_empty(), "the world's files stay");
        case.finish();
    }

    #[test]
    fn a_drill_that_builds_no_world_in_the_directory_it_made_reads_invalid_and_keeps_it() {
        let case = Case::new("drill-made-invalid");
        // The bundled SQLite defines `MAX_PATHNAME` as 512 bytes.
        let mut deep = case.root().to_path_buf();
        for _ in 0..2 {
            deep.push("d".repeat(250));
            fs::create_dir(&deep).expect("a new directory");
            fs::set_permissions(&deep, Permissions::from_mode(0o700)).expect("the mode is set");
        }
        assert!(deep.as_os_str().len() > 512, "a path past the bound");
        for (made, drill) in Drill::ALL.into_iter().enumerate() {
            let mut out = Vec::new();
            run(drill, 5, case.root(), Recovery::Played, &mut out).expect("a line");
            let (line, _) = one_line(&out);
            assert_eq!(line, expected(drill, "pass", 5, &[]), "a short parent");
            let mut out = Vec::new();
            run(drill, 5, &deep, Recovery::Played, &mut out).expect("a line");
            let (line, _) = one_line(&out);
            assert_eq!(line, expected(drill, "invalid", 5, &[]), "a store's path");
            let kept = support::listing(&deep);
            assert_eq!(
                kept.len(),
                made + 1,
                "{drill:?}'s directory stays: {kept:?}"
            );
            for (name, _) in &kept {
                let found = fs::symlink_metadata(deep.join(name)).expect("the directory reads");
                assert!(found.is_dir(), "{name}");
                assert_eq!(found.mode() & 0o7777, 0o700, "{name}");
            }
        }
        case.finish();
    }

    /// `Planting::flush` leaves `planted` in the drill directory so removal fails after the pass line is flushed.
    struct Planting<'a> {
        parent: &'a Path,
        written: Vec<u8>,
    }

    impl std::io::Write for Planting<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.written.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            for (name, _) in support::listing(self.parent) {
                fs::write(self.parent.join(name).join("planted"), b"kept")?;
            }
            Ok(())
        }
    }

    #[test]
    fn a_removal_that_fails_behind_a_flushed_pass_keeps_the_line_and_names_the_directory() {
        let case = Case::new("drill-unremoved-directory");
        for drill in Drill::ALL {
            let parent = dir(&case, drill.name(), 0o700);
            let (parent, written) = (parent.as_path(), Vec::new());
            let (mut out, mut err) = (Planting { parent, written }, Vec::new());
            let ran = drill::world::run(drill, 6, parent, Recovery::Played, &mut out, &mut err);
            assert!(
                ran.is_ok(),
                "the answer that main ends at status 0: {ran:?}"
            );
            let (line, _) = one_line(&out.written);
            assert_eq!(line, expected(drill, "pass", 6, &[]));
            let kept = support::listing(parent);
            assert_eq!(kept.len(), 1, "the drill's directory stays: {kept:?}");
            let made = parent.join(&kept[0].0);
            let named = format!("tod drill: {} was not removed\n", made.display());
            assert_eq!(String::from_utf8_lossy(&err), named, "one line");
            let left: Vec<PathBuf> = tree(&made).into_iter().map(|(path, _, _)| path).collect();
            assert_eq!(left, [made.join("planted")], "the world's names are gone");
        }
        case.finish();
    }

    struct Refuses;

    impl std::io::Write for Refuses {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_passing_drill_whose_line_is_not_written_keeps_its_directory_and_answers_the_error() {
        let case = Case::new("drill-unwritten");
        let ran = run(
            Drill::StopIntake,
            0,
            case.root(),
            Recovery::Played,
            &mut Refuses,
        );
        assert_eq!(
            ran.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::BrokenPipe)
        );
        let kept = support::listing(case.root());
        assert_eq!(kept.len(), 1, "the drill's directory stays: {kept:?}");
        let kept = case.root().join(&kept[0].0);
        assert_eq!(
            tree(&kept),
            Vec::new(),
            "the passing world's names are gone"
        );
        case.finish();
    }

    #[test]
    fn a_line_that_cannot_be_written_reads_status_1_and_one_line_on_standard_error() {
        let case = Case::new("drill-closed-stdout");
        let (tmp, cwd) = (dir(&case, "tmp", 0o700), dir(&case, "cwd", 0o700));
        let (read, write) = std::io::pipe().expect("a pipe");
        drop(read);
        let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
        command
            .args(line_words(Drill::CancelWait))
            .env("TMPDIR", &tmp)
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(write)
            .stderr(Stdio::piped());
        let output = capture(&mut command, Stream::Err);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert_eq!(err, "tod drill: standard output failed\n");
        assert_eq!(
            support::listing(&tmp).len(),
            1,
            "the drill's directory stays"
        );
        case.finish();
    }
}

mod dr_1_own_directory_live_root_unopened {
    use super::*;
    use std::sync::Arc;
    use tod::serve::health::{HealthFile, Status};
    use tod_core::ports::clock::InMemoryClock;

    #[test]
    fn each_drill_run_from_a_wired_root_leaves_its_listing_sizes_and_inodes_unchanged() {
        let (case, elsewhere) = (Case::new("drill-wired-root"), Case::new("drill-tmp"));
        let clock = Arc::new(InMemoryClock::new(drill::world::START));
        let args =
            tod::serve::args::parse(support::LINE.map(Into::into)).expect("service arguments");
        let mut health = HealthFile::new(
            &case.layout(),
            args.region().clone(),
            clock,
            Arc::new(|_| {}),
        );
        health
            .write(Status::Starting)
            .expect("the service health file");
        drop(tod::load::set_up(case.root(), &tod::load::host_clock()).expect("the service stores"));
        let before = tree(case.root());
        assert!(before.len() > 5, "the root is wired: {before:?}");
        let mut watched = vec![case.root().to_path_buf()];
        watched.extend(before.iter().map(|(path, _, _)| path.clone()));
        let end = elsewhere.root().join("watch-end");
        let open = watch::OPEN;
        for drill in Drill::ALL {
            let run = || {
                binary(
                    &line_words(drill),
                    elsewhere.root(),
                    case.root(),
                    Stream::Out,
                )
            };
            let (output, opened) = watch::during(&end, &watched, open, run);
            assert_eq!(
                opened,
                Vec::new(),
                "{drill:?} opens nothing of the wired root"
            );
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            let (line, value) = one_line(&output.stdout);
            assert_eq!(value["result"], "pass", "{line}");
            assert_eq!(tree(case.root()), before, "{drill:?}");
        }
        let sink = before.iter().map(|(path, _, _)| path);
        let sink = sink.clone().find(|path| path.ends_with("sink.jsonl"));
        let sink = sink.expect("the wired root's sink");
        let read = || drop(fs::File::open(sink).expect("the sink opens"));
        let (_, opened) = watch::during(&end, &watched, open, read);
        if cfg!(target_os = "linux") {
            let seen = opened
                .iter()
                .any(|(path, mask, _)| path == sink && mask & open != 0);
            assert!(seen, "the observer reports an open of the sink: {opened:?}");
        }
        assert_eq!(support::listing(elsewhere.root()), Vec::new());
        case.finish();
        elsewhere.finish();
    }
}

mod usage_lines {
    use super::*;

    #[test]
    fn every_other_line_of_drill_reads_status_2_and_the_usage_line_of_drill() {
        let case = Case::new("drill-usage");
        let (tmp, cwd) = (dir(&case, "tmp", 0o700), dir(&case, "cwd", 0o700));
        let lines: [&[&str]; 13] = [
            &["drill"],
            &["drill", "stop-intake"],
            &["drill", "stop-intake", "--json"],
            &["drill", "stop-intake", "--destination", "test"],
            &["drill", "stop-intake", "--destination", "private", "--json"],
            &["drill", "cancel-wait", "--destination", "Test", "--json"],
            &["drill", "stop-intake", "--json", "--destination", "test"],
            &[
                "drill",
                "stop-intake",
                "--destination",
                "test",
                "--json",
                "--json",
            ],
            &[
                "drill",
                "kill-after-accept",
                "--destination",
                "test",
                "--json",
            ],
            &["drill", "Stop-Intake", "--destination", "test", "--json"],
            &["drill", "stop_intake", "--destination", "test", "--json"],
            &["drill", "--destination", "test", "--json", "stop-intake"],
            &["drill", "load", "--destination", "test", "--json"],
        ];
        for words in lines {
            let output = binary(words, &tmp, &cwd, Stream::Err);
            assert_eq!(output.status.code(), Some(2), "{words:?}");
            assert_eq!(output.stdout, b"", "{words:?}");
            let err = String::from_utf8_lossy(&output.stderr);
            assert_eq!(err, format!("{DRILL_USAGE}\n"), "{words:?}");
            assert_eq!(support::listing(&tmp), Vec::new(), "{words:?}");
            assert_eq!(support::listing(&cwd), Vec::new(), "{words:?}");
        }
        assert_eq!(
            DRILL_USAGE,
            "usage: tod drill stop-intake|cancel-wait --destination test --json"
        );
        case.finish();
    }

    #[test]
    fn the_deployments_line_of_serve_still_reads_the_existing_usage_line() {
        let case = Case::new("drill-serve-guard");
        let (tmp, cwd) = (dir(&case, "tmp", 0o700), dir(&case, "cwd", 0o700));
        let mut words = vec!["serve"];
        words.extend(support::LINE);
        let output = binary(&words, &tmp, &cwd, Stream::Err);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(output.stdout, b"");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("{USAGE}\n")
        );
        assert_eq!(
            USAGE,
            "usage: tod status|pause|resume <root> | tod cancel <root> <task id of 32 lowercase hexadecimal digits>"
        );
        assert_eq!(support::listing(&cwd), Vec::new());
        case.finish();
    }

    #[test]
    fn no_source_file_of_the_binary_reads_tod_seed() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let found = fs::symlink_metadata(&src).expect("the sources read");
        assert!(found.is_dir(), "src is a directory");
        let mut dirs = vec![src];
        let mut read = 0;
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).expect("a listing") {
                let entry = entry.expect("an entry");
                let (path, kind) = (entry.path(), entry.file_type().expect("a type"));
                let plain = kind.is_dir() || kind.is_file();
                assert!(plain, "{} is a directory or a regular file", path.display());
                if kind.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    let text = fs::read_to_string(&path).expect("a source file");
                    assert!(!text.contains("TOD_SEED"), "{}", path.display());
                    read += 1;
                }
            }
        }
        assert!(read > 10, "the sources were read");
    }
}
