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

use tod::cli::{DRILL_USAGE, HOLDER, LOAD_USAGE, USAGE};
use tod::drill::verdict::{Facts, Judge, Judged, Verdict, verdict};
use tod::drill::world::World;
use tod::drill::{self, Drill, Recovery, cancel_wait, kill, stop_intake};
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::predicates::{Snapshot, SourceLog};
use tod_core::records::{
    Alert, DeliveryKey, EventStatus, Key, OperationState, Position, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{HealthState, IntakeHealth, LEASE_TERM_MS};
use tod_destination_file::Call;
use tod_kernel::KernelError;

use support::Case;

const SEEDS: std::ops::Range<u64> = 0..12;
const CONTROL_SEEDS: [u64; 4] = [0, 1, 2, 3];

/// The built binary, which a drill starts as its holder.
fn holder() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_tod"))
}

/// `CONTRACT` holds each drill's command word, its line's two lists and its two named predicates.
const CONTRACT: [(&str, Drill, &str, &str, [&str; 2]); 3] = [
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
    (
        "kill-after-accept",
        Drill::KillAfterAccept,
        r#"["I2"]"#,
        r#"["crash","duplicate"]"#,
        ["i2_a", "end_operations"],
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
    let ran = drill::world::run(drill, seed, parent, recovery, holder(), out, &mut err);
    assert_eq!(String::from_utf8_lossy(&err), "", "the error stream");
    ran
}

fn played(
    drill: Drill,
    seed: u64,
    dir: &Path,
    recovery: Recovery,
) -> (drill::world::Played, Judged) {
    let played =
        drill::world::play(drill, seed, dir, recovery, holder()).expect("the world builds");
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
        for (drill, step, end) in [
            (Drill::CancelWait, "i3_c", "end_waits"),
            (Drill::KillAfterAccept, "i2_a", "end_operations"),
        ] {
            let (played, _) = played(drill, 0, case.root(), Recovery::Played);
            let settled = played.judge.last().expect("a snapshot").clone();
            if drill == Drill::CancelWait {
                let wait = settled.waits().next().expect("a settled wait");
                assert_ne!(wait.state, WaitState::Open);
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
            }
            for (counted, absent) in [(end, step), (step, end)] {
                let mut judge = Judge::default();
                judge.step(settled.clone());
                if counted == end {
                    judge.end(drill);
                } else {
                    judge.step(settled.clone());
                }
                assert!(judge.tally().premise_count(counted) > 0, "{counted}");
                assert_eq!(judge.tally().premise_count(absent), 0, "{absent}");
                let judged = judge.judged(drill, Facts::default());
                let facts = judged.facts();
                assert!(facts.unpremised && !facts.violated, "{judged:?}");
                assert_eq!(judged.verdict(), Verdict::Fail, "{counted} alone");
                assert_eq!(
                    facts,
                    Facts {
                        unpremised: true,
                        ..Facts::default()
                    }
                );
            }
            assert!(played.world.remove(), "the run's names are removed");
        }
        for (_, drill, _, _, named) in CONTRACT {
            assert_eq!(drill.named_predicates(), named, "{drill:?}");
        }
        case.finish();
    }

    #[test]
    fn stop_intake_without_its_recovery_reads_fail_with_i1_e_at_four_seeds() {
        let case = Case::new("drill-stop-control");
        for seed in CONTROL_SEEDS {
            let judged = drill::world::judge(
                Drill::StopIntake,
                seed,
                case.root(),
                Recovery::Left,
                holder(),
            );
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
            let judged = drill::world::judge(
                Drill::CancelWait,
                seed,
                case.root(),
                Recovery::Left,
                holder(),
            );
            assert_eq!(judged.violations(), ["end_waits"], "seed {seed}");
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

    #[test]
    fn kill_after_accept_without_its_successor_reads_fail_with_i2_m_and_i2_i_at_four_seeds() {
        let case = Case::new("drill-kill-control");
        for seed in CONTROL_SEEDS {
            let left = Recovery::Left;
            let (played, judged) = played(Drill::KillAfterAccept, seed, case.root(), left);
            assert_eq!(judged.verdict(), Verdict::Fail, "seed {seed}: {judged:?}");
            assert_eq!(judged.violations(), ["I2.m", "I2.i"], "seed {seed}");
            assert_eq!(
                played.seen.signal,
                Some(9),
                "seed {seed}: the kill is played"
            );
            assert!(played.seen.successor.is_empty() && played.seen.lost.is_empty());
            assert!(played.seen.reported && !played.facts.unseen, "seed {seed}");
            let last = played.judge.last().expect("a snapshot");
            let states: Vec<OperationState> = last.operations().map(|held| held.state).collect();
            assert_eq!(states, [OperationState::Dispatched], "seed {seed}");
            let judged =
                drill::world::judge(Drill::KillAfterAccept, seed, case.root(), left, holder());
            assert_eq!(judged.violations(), ["I2.m", "I2.i"], "seed {seed}");
            let start = drill::world::START;
            let holder = WorkerId::mint(start, InMemoryEntropy::new(seed).next_u128());
            let expiry = Timestamp::from_millis(start.as_millis() + LEASE_TERM_MS);
            let leases: Vec<_> = last
                .tasks()
                .map(|task| (task.lease_holder, task.lease_expires_at))
                .collect();
            assert_eq!(
                leases,
                [(holder, Some(expiry))],
                "seed {seed}: the holder's id from the run's seed, its lease from the given reading"
            );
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
        let mut kills: BTreeSet<(u64, u64)> = BTreeSet::new();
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
            let schedule = kill::Schedule::draw(&draws(seed));
            kills.insert((schedule.held_ms, schedule.past_ms));
        }
        assert!(stop.len() >= 2, "{stop:?}");
        assert!(cancel.len() >= 2, "{cancel:?}");
        assert!(kills.len() >= 2, "{kills:?}");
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
            let ran = drill::world::run(
                drill,
                6,
                parent,
                Recovery::Played,
                holder(),
                &mut out,
                &mut err,
            );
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_run_whose_last_state_is_unread_behind_a_seen_kill_names_it_on_the_error_writer() {
        const FILL: &str = "TOD_DRILL_FILL";
        const BUDGET: i64 = 8 << 20;
        if let Ok(named) = std::env::var(FILL) {
            let (_, store) = named.split_once(' ').expect("a parent and a store");
            let parent = std::os::unix::process::parent_id();
            assert_eq!(named, format!("{parent} {store}"), "this child's parent");
            let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE;
            let store = rusqlite::Connection::open_with_flags(store, flags);
            let store = store.expect("the killed holder's store");
            let size = "SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()";
            let size = || store.query_row(size, [], |row| row.get::<_, i64>(0));
            let row = "INSERT INTO record (kind, key, version, body) SELECT 200, \
                       CAST(printf('%016d', max(rowid)) AS BLOB), 1, zeroblob(4000) FROM record";
            while size().expect("the file's size") < BUDGET {
                assert_eq!(store.execute(row, []), Ok(1));
            }
            assert_eq!(
                size(),
                Ok(BUDGET),
                "the first read passes and a commit more does not"
            );
            return;
        }
        let case = Case::new("drill-unread-run");
        let parent = dir(&case, "runs", 0o700);
        let data = case.layout().data().to_path_buf();
        let data = data.strip_prefix(case.root()).expect("the data directory");
        let store = data.join(tod::stores::RECORDS);
        let store = store.join(tod_store_sqlite::FILE_NAME);
        let planted = case.root().join("holder");
        let lines = format!(
            concat!(
                "#!/bin/sh\n",
                "'{holder}' \"$@\" < /dev/null > \"$0.report\"\n",
                "[ $? -eq 3 ] || exit 1\n",
                "store=\"$2/{store}\"\n",
                "{fill}=\"$$ $store\" '{image}' --exact '{test}' > \"$0.filled\" || exit 1\n",
                "cat \"$0.report\"\n",
                "read end\n",
            ),
            holder = holder().display(),
            store = store.display(),
            fill = FILL,
            image = std::env::current_exe().expect("the test binary").display(),
            test = std::thread::current().name().expect("the case's name"),
        );
        fs::write(&planted, lines).expect("a planted holder");
        fs::set_permissions(&planted, Permissions::from_mode(0o700)).expect("the mode is set");
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let drill = Drill::KillAfterAccept;
        let played = Recovery::Played;
        let ran = drill::world::run(drill, 0, &parent, played, &planted, &mut out, &mut err);
        assert!(ran.is_ok(), "{ran:?}");
        let unread = "tod drill: the last state was not read\n";
        assert_eq!(String::from_utf8_lossy(&err), unread, "one line");
        let (line, _) = one_line(&out);
        assert_eq!(line, expected(drill, "fail", 0, &[]));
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
    use support::StoreClock;

    #[test]
    fn each_drill_run_from_a_wired_root_leaves_its_listing_sizes_and_inodes_unchanged() {
        let (case, elsewhere) = (Case::new("drill-wired-root"), Case::new("drill-tmp"));
        let clock = StoreClock::at(drill::world::START.as_millis());
        let opened = support::service_root(&case, &clock);
        let registered = tod::load::cursor(&*opened.records).expect("the registered cursor");
        assert_eq!(
            registered.created_at,
            drill::world::START,
            "the registration reads the store's fixed clock"
        );
        drop(opened);
        let health = fs::read_to_string(case.layout().health()).expect("the service's health file");
        assert!(health.contains(r#""status":"starting""#), "{health}");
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
        let lines: [&[&str]; 14] = [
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
            &["drill", "Stop-Intake", "--destination", "test", "--json"],
            &["drill", "stop_intake", "--destination", "test", "--json"],
            &[
                "drill",
                "Kill-After-Accept",
                "--destination",
                "test",
                "--json",
            ],
            &[
                "drill",
                "kill_after_accept",
                "--destination",
                "test",
                "--json",
            ],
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
            "usage: tod drill stop-intake|cancel-wait|kill-after-accept --destination test --json"
        );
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

mod dr_7_kill_after_accept_one_write {
    use super::*;

    #[test]
    fn at_seeds_0_to_11_a_killed_holders_write_is_confirmed_by_lookup_and_sent_once() {
        let case = Case::new("drill-kill-after-accept");
        for seed in SEEDS {
            let recovery = Recovery::Played;
            let (played, judged) = played(Drill::KillAfterAccept, seed, case.root(), recovery);
            assert_eq!(judged.verdict(), Verdict::Pass, "seed {seed}: {judged:?}");
            assert_eq!(played.facts, Facts::default(), "seed {seed}");
            let tally = played.judge.tally();
            let named = Drill::KillAfterAccept.named_predicates();
            assert_eq!(named, ["i2_a", "end_operations"]);
            let counts = named.map(|name| tally.premise_count(name));
            assert_eq!(counts, [10, 2], "seed {seed}: the premise counts");
            let seen = &played.seen;
            assert!(seen.reported, "seed {seed}: the holder's hook reported");
            assert_eq!(
                seen.signal,
                Some(9),
                "seed {seed}: SIGKILL ended the holder"
            );
            let killed = seen.killed.as_ref().expect("the holder's operation");
            assert_eq!(killed.state, OperationState::Dispatched, "seed {seed}");
            assert_eq!(killed.receipt, None, "seed {seed}: no outcome was stored");
            assert_eq!(
                killed.created_at,
                drill::world::START,
                "seed {seed}: the given reading"
            );
            assert!(seen.lease_held, "seed {seed}: the successor read LeaseHeld");
            let schedule = kill::Schedule::draw(&InMemoryEntropy::new(seed));
            let start = drill::world::START.as_millis();
            let probed = Timestamp::from_millis(start + schedule.held_ms);
            let taken = Timestamp::from_millis(start + LEASE_TERM_MS + schedule.past_ms);
            let readings = (seen.probed_at, seen.taken_at);
            assert_eq!(readings, (Some(probed), Some(taken)), "seed {seed}");
            assert_eq!(seen.successor, [Call::Lookup(killed.id)], "seed {seed}");
            let retried = Some(Err(KernelError::OutcomeUnknown));
            assert_eq!(seen.retried, retried, "seed {seed}: the lost write's retry");
            let last = played.judge.last().expect("a snapshot");
            let mut ids: Vec<_> = last.operations().map(|held| held.id).collect();
            ids.retain(|id| *id != killed.id);
            let [lost] = ids[..] else {
                panic!("seed {seed}: two operations: {ids:?}");
            };
            let lost_calls = [Call::Deliver(lost), Call::Synced(lost), Call::Lookup(lost)];
            assert_eq!(seen.lost, lost_calls, "seed {seed}");
            for operation in last.operations() {
                assert_eq!(operation.state, OperationState::Confirmed, "seed {seed}");
            }
            let log = last.destinations().values().next().expect("the sink's log");
            let written: Vec<_> = log.writes.iter().map(|write| write.operation).collect();
            assert_eq!(written, [killed.id, lost], "seed {seed}: one line for each");
            assert_eq!(
                log.sends,
                [killed.id, lost],
                "seed {seed}: one send of each"
            );
            assert!(
                played.world.remove(),
                "seed {seed}: the run's names are removed"
            );
        }
        assert_eq!(support::listing(case.root()), Vec::new());
        case.finish();
    }

    /// After the unlink, `std::env::current_exe` reads a path that ends in ` (deleted)` for the drill's process,
    /// so executing the path returned by `current_exe` would start the planted program.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_holder_is_the_running_image_whatever_stands_at_the_binarys_path() {
        assert_eq!(kill::image(), Path::new("/proc/self/exe"));
        let case = Case::new("drill-image");
        let tmp = dir(&case, "tmp", 0o700);
        let copy = case.root().join("tod-copy");
        fs::copy(env!("CARGO_BIN_EXE_tod"), &copy).expect("a copy of the binary");
        let image = fs::File::open(&copy).expect("the copy opens");
        fs::remove_file(&copy).expect("the copy's name is removed");
        let planted = case.root().join("tod-copy (deleted)");
        fs::write(&planted, "#!/bin/sh\n: > \"$0.started\"\n").expect("a planted program");
        fs::set_permissions(&planted, Permissions::from_mode(0o700)).expect("the mode is set");
        let mut command = Command::new("/proc/self/fd/0");
        command
            .args(line_words(Drill::KillAfterAccept))
            .env("TMPDIR", &tmp)
            .current_dir(case.root())
            .stdin(Stdio::from(image))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = capture(&mut command, Stream::Out);
        let (line, value) = one_line(&output.stdout);
        assert_eq!(value["result"], "pass", "{line}");
        assert_eq!(output.status.code(), Some(0), "{line}");
        let witness = case.root().join("tod-copy (deleted).started");
        assert!(!witness.exists(), "the planted program did not start");
        case.finish();
    }

    #[test]
    fn a_holder_that_does_not_start_reads_invalid() {
        let case = Case::new("drill-kill-unreported");
        let absent = case.root().join("absent");
        let played = drill::world::play(
            Drill::KillAfterAccept,
            0,
            case.root(),
            Recovery::Played,
            &absent,
        );
        let played = played.expect("the world builds");
        let judged = played.judge.judged(Drill::KillAfterAccept, played.facts);
        assert!(played.facts.unseen, "{judged:?}");
        assert_eq!(judged.verdict(), Verdict::Invalid, "{judged:?}");
        assert_eq!((played.seen.reported, played.seen.signal), (false, None));
        assert!(played.seen.successor.is_empty());
        case.finish();
    }

    /// Plays the kill behind a planted holder that runs `act` with `$store` as the world's record store, reports and waits.
    /// The path is that of the run's data directory.
    fn played_behind(case: &Case, act: &str) -> (drill::world::Played, PathBuf) {
        let data = case.layout().data().to_path_buf();
        let data = data.strip_prefix(case.root()).expect("the data directory");
        let (runs, planted) = (dir(case, "runs", 0o700), case.root().join("holder"));
        let (named, report) = (data.display(), kill::REPORT.trim_end());
        let act = format!("store=\"$2/{named}/records/store.db\"\n{act}\n");
        let lines = format!("#!/bin/sh\n{act}echo {report}\nread end\n");
        fs::write(&planted, lines).expect("a planted holder");
        fs::set_permissions(&planted, Permissions::from_mode(0o700)).expect("the mode is set");
        let (drill, recovery) = (Drill::KillAfterAccept, Recovery::Played);
        let played = drill::world::play(drill, 0, &runs, recovery, &planted);
        let run = &support::listing(&runs)[0].0;
        (played.expect("the world builds"), runs.join(run).join(data))
    }

    /// The holder leaves the log of a later life, of more pages, beside the world's record store.
    #[test]
    fn a_log_of_another_life_behind_the_holder_ends_the_drill_with_both_files_as_laid() {
        let (case, later) = (Case::new("drill-pair"), Case::new("drill-pair-later"));
        let clock = support::StoreClock::at(drill::world::START.as_millis());
        drop(support::service_root(&later, &clock));
        let main = later.layout().data().join("records/store.db");
        let engine = rusqlite::Connection::open(&main).expect("the later life");
        let row =
            "INSERT INTO record (kind, key, version, body) VALUES (200, ?1, 1, zeroblob(4000))";
        for key in 0..8 {
            assert_eq!(engine.execute(row, [[key]]), Ok(1));
        }
        let last = "PRAGMA wal_checkpoint(TRUNCATE); UPDATE meta SET clock_mark = clock_mark + 1";
        engine.execute_batch(last).expect("a pass and a commit");
        let other = case.root().join("other");
        fs::copy(tod::stores::beside(&main, "-wal"), &other).expect("the later log");
        let act = "cp \"$store\" \"$0.main\"\ncp \"${0%holder}other\" \"$store-wal\"";
        let (played, data) = played_behind(&case, act);
        assert!(played.facts.missed && played.seen.reported);
        let (left, held) = (
            data.join("records/store.db"),
            case.root().join("holder.main"),
        );
        let read = |path: &Path| fs::read(path).expect("a file");
        assert!(read(&left) == read(&held), "the main file");
        let log = tod::stores::beside(&left, "-wal");
        assert!(read(&log) == read(&other), "the log");
        drop((engine, played));
        later.finish();
        case.finish();
    }

    /// Behind such a holder the world finds no store that it can open.
    #[test]
    fn a_killed_holder_is_read_where_the_world_s_store_does_not_open_behind_it() {
        for act in [": > \"$store\"", "truncate -s 8388609 \"$store\""] {
            let case = Case::new("drill-kill-no-store");
            let (played, data) = played_behind(&case, act);
            assert!(played.facts.missed && played.facts.unseen, "{act}");
            let seen = (played.seen.reported, played.seen.signal);
            assert_eq!(seen, (true, Some(kill::SIGKILL)), "{act}");
            assert!(played.world.snapshot().is_err(), "{act}: no store");
            assert!(tod::stores::lock(&data).is_err(), "{act}: the lease");
            drop(played);
            assert!(tod::stores::lock(&data).is_ok(), "{act}: the world's end");
            case.finish();
        }
    }

    /// Closing `writer` lets `rest.read_to_string` reach EOF after draining the remaining bytes.
    #[test]
    fn a_byte_on_the_holders_pipe_ends_its_wait_as_the_end_of_the_stream_does() {
        use std::io::Write as _;
        let case = Case::new("drill-holder-wait");
        let (runs, tmp) = (dir(&case, "runs", 0o700), dir(&case, "tmp", 0o700));
        let absent = case.root().join("absent");
        let at = drill::world::START.as_millis().to_string();
        for (sent, left) in [("", ""), ("xy", "y")] {
            let left_alone = Recovery::Left;
            let played = drill::world::play(Drill::KillAfterAccept, 0, &runs, left_alone, &absent);
            let mut played = played.expect("the world builds");
            let made = support::listing(&runs);
            let [(run, _)] = &made[..] else {
                panic!("{sent:?}: one run directory: {made:?}");
            };
            let (reader, mut writer) = std::io::pipe().expect("a pipe");
            writer.write_all(sent.as_bytes()).expect("the pipe takes");
            drop(writer);
            let mut rest = reader.try_clone().expect("a second handle");
            let mut command = Command::new(holder());
            command
                .arg(HOLDER)
                .arg(runs.join(run))
                .args([at.as_str(), "0"])
                .env("TMPDIR", &tmp)
                .stdin(reader);
            let output = played.world.apart(|_| command.output());
            let output = output
                .expect("the world opens again")
                .expect("the binary runs");
            drop(command);
            assert_eq!(output.status.code(), Some(3), "{sent:?}: {output:?}");
            assert_eq!(output.stdout, kill::REPORT.as_bytes(), "{sent:?}");
            assert_eq!(output.stderr, b"", "{sent:?}");
            let mut unread = String::new();
            rest.read_to_string(&mut unread).expect("the pipe reads");
            assert_eq!(unread, left, "{sent:?}: the wait reads one byte");
            assert!(played.world.remove(), "{sent:?}: the run's names");
        }
        assert_eq!(support::listing(&runs), Vec::new());
        assert_eq!(support::listing(&tmp), Vec::new());
        case.finish();
    }

    #[test]
    fn a_holder_that_prints_a_line_without_a_write_reads_invalid() {
        let case = Case::new("drill-kill-silent");
        let rows = [
            ("", false),
            ("printf accepted", false),
            ("echo accepted.", false),
            ("echo Accepted", false),
            ("echo accepted", true),
        ];
        for (n, (words, reported)) in rows.into_iter().enumerate() {
            let program = case.root().join(format!("holder-{n}"));
            let ran = case.root().join(format!("holder-{n}.ran"));
            let lines = format!("#!/bin/sh\n: > \"$0.ran\"\n{words}\n");
            fs::write(&program, lines).expect("a planted holder");
            fs::set_permissions(&program, Permissions::from_mode(0o700)).expect("the mode is set");
            let played = drill::world::play(
                Drill::KillAfterAccept,
                0,
                case.root(),
                Recovery::Played,
                &program,
            );
            let played = played.expect("the world builds");
            assert!(
                ran.is_file(),
                "{words:?}: the planted holder started and reached its line"
            );
            assert_eq!(played.seen.reported, reported, "{words:?}");
            assert!(played.facts.unseen, "{words:?}");
            assert_eq!(played.seen.killed, None, "{words:?}: no operation");
            assert!(played.seen.successor.is_empty(), "{words:?}");
            let judged = played.judge.judged(Drill::KillAfterAccept, played.facts);
            assert_eq!(judged.verdict(), Verdict::Invalid, "{words:?}: {judged:?}");
            assert!(played.world.remove(), "the run's names are removed");
            fs::remove_file(&program).expect("the planted holder is removed");
            fs::remove_file(&ran).expect("the planted holder's mark is removed");
        }
        case.finish();
    }

    #[test]
    fn the_script_misses_where_one_answer_behind_the_kill_differs_from_the_expected_one() {
        use OperationState::{Confirmed, Dispatched, Failed, Unknown};
        let case = Case::new("drill-kill-missed");
        let (played, judged) = played(Drill::KillAfterAccept, 2, case.root(), Recovery::Played);
        assert_eq!(judged.verdict(), Verdict::Pass, "{judged:?}");
        let seen = played.seen.clone();
        let killed = seen.killed.as_ref().expect("the holder's operation").id;
        let Some(Call::Deliver(lost)) = seen.lost.first().copied() else {
            panic!("the lost write's first call: {seen:?}");
        };
        assert!(!kill::missed(&seen, killed, lost), "the drill's own run");
        let answers = (seen.confirmed, seen.first, seen.reconciled);
        assert_eq!(answers, (Some(Confirmed), Some(Unknown), Some(Confirmed)));
        assert_eq!(seen.resend, [], "the second dispatch called nothing");
        assert_eq!(
            (&seen.written, &seen.sent),
            (&vec![killed, lost], &vec![killed, lost])
        );
        let with = |change: &dyn Fn(&mut kill::Seen)| {
            let mut one = seen.clone();
            change(&mut one);
            one
        };
        let (deliver, synced, lookup) =
            (Call::Deliver(lost), Call::Synced(lost), Call::Lookup(lost));
        let unavailable = Err(KernelError::Unavailable);
        let rows = [
            with(&|one| one.confirmed = None),
            with(&|one| one.confirmed = Some(Dispatched)),
            with(&|one| one.confirmed = Some(Unknown)),
            with(&|one| one.confirmed = Some(Failed)),
            with(&|one| one.successor = vec![]),
            with(&|one| one.successor.push(Call::Deliver(killed))),
            with(&|one| one.successor = vec![lookup]),
            with(&|one| one.first = None),
            with(&|one| one.first = Some(Confirmed)),
            with(&|one| one.first = Some(Dispatched)),
            with(&|one| one.first = Some(Failed)),
            with(&|one| one.retried = None),
            with(&|one| one.retried = Some(Ok(Unknown))),
            with(&|one| one.retried = Some(Ok(Confirmed))),
            with(&|one| one.retried = Some(unavailable.clone())),
            with(&|one| one.resend = vec![lookup]),
            with(&|one| one.resend = vec![deliver]),
            with(&|one| one.reconciled = None),
            with(&|one| one.reconciled = Some(Unknown)),
            with(&|one| one.reconciled = Some(Dispatched)),
            with(&|one| one.lost = vec![deliver, synced]),
            with(&|one| one.lost.push(lookup)),
            with(&|one| one.lost = vec![deliver, synced, deliver]),
            with(&|one| one.lost = vec![deliver, lookup, synced]),
            with(&|one| one.lost = vec![Call::Deliver(killed), Call::Synced(killed), lookup]),
            with(&|one| one.written = vec![killed]),
            with(&|one| one.written = vec![lost, killed]),
            with(&|one| one.written.push(lost)),
            with(&|one| one.sent = vec![killed]),
            with(&|one| one.sent = vec![lost, killed]),
            with(&|one| one.sent.insert(0, killed)),
            with(&|one| one.sent.push(lost)),
        ];
        for (n, row) in rows.iter().enumerate() {
            assert_ne!(row, &seen, "row {n} changes the reading");
            assert!(kill::missed(row, killed, lost), "row {n}: {row:?}");
        }
        assert!(kill::missed(&seen, lost, killed), "the two ids exchanged");
        assert!(played.world.remove(), "the run's names are removed");
        case.finish();
    }

    #[test]
    fn the_fault_is_seen_only_for_a_reported_write_ended_by_signal_9_and_held_unanswered() {
        let case = Case::new("drill-kill-unseen");
        let (played, _) = played(Drill::KillAfterAccept, 0, case.root(), Recovery::Left);
        let operation = played.seen.killed.clone().expect("the holder's operation");
        let seen = played.seen.clone();
        assert!(!kill::unseen(&seen, &operation, 1), "the drill's own run");
        let reported = kill::Seen {
            reported: false,
            ..seen.clone()
        };
        let (returned, other) = (
            kill::Seen {
                signal: None,
                ..seen.clone()
            },
            kill::Seen {
                signal: Some(15),
                ..seen.clone()
            },
        );
        for (row, lines) in [
            (&reported, 1),
            (&returned, 1),
            (&other, 1),
            (&seen, 0),
            (&seen, 2),
        ] {
            assert!(
                kill::unseen(row, &operation, lines),
                "{row:?} with {lines} lines"
            );
        }
        let mut confirmed = operation.clone();
        confirmed.state = OperationState::Confirmed;
        let mut receipted = operation.clone();
        receipted.receipt = Some(tod_core::records::Receipt::new("line-1").expect("a receipt"));
        for held in [confirmed, receipted] {
            assert!(kill::unseen(&seen, &held, 1), "{held:?}");
        }
        case.finish();
    }

    #[test]
    fn the_successor_resends_unless_its_record_is_lookups_of_the_killed_write_alone() {
        let case = Case::new("drill-kill-resent");
        let (played, _) = played(Drill::KillAfterAccept, 1, case.root(), Recovery::Played);
        let id = played
            .seen
            .killed
            .as_ref()
            .expect("the holder's operation")
            .id;
        let other = played.seen.lost[0];
        let Call::Deliver(other) = other else {
            panic!("the lost write's first call: {other:?}");
        };
        for kept in [
            vec![Call::Lookup(id)],
            vec![Call::Lookup(id), Call::Lookup(id)],
        ] {
            assert!(!kill::resent(&kept, id), "{kept:?}");
        }
        for sent in [
            vec![],
            vec![Call::Deliver(id)],
            vec![Call::Lookup(id), Call::Deliver(id)],
            vec![Call::Lookup(id), Call::Synced(id)],
            vec![Call::Lookup(other)],
        ] {
            assert!(kill::resent(&sent, id), "{sent:?}");
        }
        case.finish();
    }

    struct Draws(std::sync::Mutex<Vec<u128>>);

    impl tod_core::ports::entropy::Entropy for Draws {
        fn next_u128(&self) -> u128 {
            self.0.lock().expect("the draws").remove(0)
        }
    }

    #[test]
    fn the_schedule_holds_held_ms_within_the_term_and_past_ms_from_1_to_the_term() {
        let term = u128::from(LEASE_TERM_MS);
        for (draws, held_ms, past_ms) in [
            ([0, 0], 0, 1),
            ([term, term - 1], LEASE_TERM_MS, LEASE_TERM_MS),
            ([term + 1, term], 0, 1),
        ] {
            let schedule = kill::Schedule::draw(&Draws(std::sync::Mutex::new(draws.to_vec())));
            let expected = kill::Schedule { held_ms, past_ms };
            assert_eq!(schedule, expected, "{draws:?}");
        }
    }
}

mod dr_1_the_hidden_word {
    use super::*;

    fn wired(case: &Case) -> tod::serve::setup::Opened {
        let clock = support::StoreClock::at(drill::world::START.as_millis());
        let opened = support::service_root(case, &clock);
        tod::load::cursor(&*opened.records).expect("the service stores");
        let health = fs::read_to_string(case.layout().health()).expect("the service health file");
        assert!(health.contains(r#""status":"starting""#), "{health}");
        opened
    }

    fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("a listing") {
            let path = entry.expect("an entry").path();
            let kind = fs::symlink_metadata(&path).expect("the name reads");
            if kind.is_dir() {
                files_under(&path, found);
            } else {
                found.push(path);
            }
        }
    }

    fn unopened<T>(root: &Path, end: &Path, run: impl FnOnce() -> T) -> T {
        let mut watched = vec![root.to_path_buf()];
        watched.extend(tree(root).into_iter().map(|(path, _, _)| path));
        let (out, opened) = watch::during(end, &watched, watch::OPEN, run);
        let held = match cfg!(target_os = "linux") {
            true => "no open under the root, which the open observer reports",
            false => {
                "the status, both streams and the listing, sizes and inodes, with no open observer"
            }
        };
        assert_eq!(
            opened,
            Vec::new(),
            "{}: the row holds {held}",
            root.display()
        );
        out
    }

    #[test]
    fn the_hidden_word_given_a_directory_with_no_marker_reads_status_2_and_opens_nothing() {
        let (case, elsewhere) = (Case::new("drill-hidden"), Case::new("drill-hidden-tmp"));
        drop(wired(&case));
        let before = tree(case.root());
        let (tmp, cwd) = (dir(&elsewhere, "tmp", 0o700), dir(&elsewhere, "cwd", 0o700));
        let end = elsewhere.root().join("watch-end");
        let data = case.layout().data().to_path_buf();
        for refused in [case.root().to_path_buf(), data] {
            let refused = refused.to_str().expect("a UTF-8 path");
            let lines: [&[&str]; 5] = [
                &[HOLDER, refused, "0", "0"],
                &[HOLDER, refused, "0"],
                &[HOLDER, refused, "0", "0", "0"],
                &[HOLDER, refused, "x", "0"],
                &[HOLDER, refused, "0", "-1"],
            ];
            for words in lines {
                let run = || binary(words, &tmp, &cwd, Stream::Err);
                let output = unopened(case.root(), &end, run);
                assert_eq!(output.status.code(), Some(2), "{words:?}");
                assert_eq!(output.stdout, b"", "{words:?}");
                let err = String::from_utf8_lossy(&output.stderr);
                assert_eq!(err, format!("{USAGE}\n"), "{words:?}");
                assert_eq!(tree(case.root()), before, "{words:?}");
            }
        }
        let sink = case.layout().data().join(tod::serve::layout::SINK);
        let read = || drop(fs::File::open(&sink).expect("the sink opens"));
        let open = watch::OPEN;
        let (_, opened) = watch::during(&end, std::slice::from_ref(&sink), open, read);
        if cfg!(target_os = "linux") {
            let seen = opened
                .iter()
                .any(|(path, mask, _)| path == &sink && mask & open != 0);
            assert!(seen, "the observer reports an open of the sink: {opened:?}");
        }
        let marker = case.root().join(kill::MARKER);
        let regular = case.root().join("regular");
        fs::write(&regular, b"").expect("a regular file");
        for made in [0, 1] {
            match made {
                0 => fs::create_dir(&marker).expect("a directory named drill"),
                _ => std::os::unix::fs::symlink(&regular, &marker).expect("a link named drill"),
            }
            let before = tree(case.root());
            let root = case.root().to_str().expect("a UTF-8 path");
            let run = || binary(&[HOLDER, root, "0", "0"], &tmp, &cwd, Stream::Err);
            let output = unopened(case.root(), &end, run);
            assert_eq!(output.status.code(), Some(2), "{output:?}");
            assert_eq!(output.stdout, b"", "the marker of kind {made}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                format!("{USAGE}\n")
            );
            assert_eq!(tree(case.root()), before, "the marker of kind {made}");
            match made {
                0 => fs::remove_dir(&marker).expect("the directory is removed"),
                _ => fs::remove_file(&marker).expect("the link is removed"),
            }
        }
        fs::remove_file(&regular).expect("the file is removed");
        assert_eq!(support::listing(&tmp), Vec::new());
        assert_eq!(support::listing(&cwd), Vec::new());
        for usage in [USAGE, LOAD_USAGE, DRILL_USAGE] {
            assert!(!usage.contains(HOLDER), "{usage}");
        }
        case.finish();
        elsewhere.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_hidden_word_given_an_unmarked_directory_whose_path_does_not_resolve_reads_status_2() {
        let case = Case::new("drill-hidden-gone");
        let gone = dir(&case, "gone", 0o700);
        let script = r#"cd "$1" && rmdir "$1" && exec "$2" "$3" unmarked 0 0"#;
        let mut command = Command::new("sh");
        command
            .args(["-c", script, "sh"])
            .arg(&gone)
            .args([env!("CARGO_BIN_EXE_tod"), HOLDER])
            .env("TMPDIR", case.root())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = capture(&mut command, Stream::Err);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(output.stdout, b"", "{output:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert_eq!(err, format!("{USAGE}\n"), "the usage line alone");
        let left = support::listing(case.root());
        assert_eq!(left, Vec::new(), "the working directory was removed");
        case.finish();
    }

    fn marked(root: &Path) -> PathBuf {
        let marker = root.join(kill::MARKER);
        fs::write(&marker, b"").expect("a marker file");
        fs::set_permissions(&marker, Permissions::from_mode(0o600)).expect("the mode is set");
        marker
    }

    fn refused(root: &Path, tmp: &Path, cwd: &Path) {
        let words = [HOLDER, root.to_str().expect("a UTF-8 path"), "0", "0"];
        let output = binary(&words, tmp, cwd, Stream::Err);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert_eq!(output.stdout, b"", "{output:?}");
        let err = String::from_utf8_lossy(&output.stderr);
        assert_eq!(err, format!("{USAGE}\n"));
    }

    #[test]
    fn the_hidden_word_refuses_a_marked_directory_whose_stores_or_sink_stand_behind_a_link() {
        let (live, linked) = (
            Case::new("drill-hidden-live"),
            Case::new("drill-hidden-linked"),
        );
        let elsewhere = Case::new("drill-hidden-link-tmp");
        let held = wired(&live);
        let (tmp, cwd) = (dir(&elsewhere, "tmp", 0o700), dir(&elsewhere, "cwd", 0o700));
        let end = elsewhere.root().join("watch-end");
        marked(linked.root());
        let var = linked.root().join("var");
        std::os::unix::fs::symlink(live.root().join("var"), &var).expect("a link named var");
        let before = tree(live.root());
        unopened(live.root(), &end, || refused(linked.root(), &tmp, &cwd));
        assert_eq!(tree(live.root()), before, "the linked root");
        fs::remove_file(&var).expect("the link is removed");
        let outside = elsewhere.root().join("outside.jsonl");
        fs::write(&outside, b"").expect("an outside file");
        let sink = live.layout().data().join(tod::serve::layout::SINK);
        fs::remove_file(&sink).expect("the sink is removed");
        std::os::unix::fs::symlink(&outside, &sink).expect("a link named as the sink");
        let marker = marked(live.root());
        let before = tree(live.root());
        unopened(live.root(), &end, || refused(live.root(), &tmp, &cwd));
        assert_eq!(tree(live.root()), before, "the root whose sink is a link");
        assert_eq!(fs::read(&outside).expect("the outside file"), b"");
        drop(held);
        for made in [marker, sink, outside] {
            fs::remove_file(&made).expect("the case's file is removed");
        }
        assert_eq!(support::listing(&tmp), Vec::new());
        assert_eq!(support::listing(&cwd), Vec::new());
        for case in [live, linked, elsewhere] {
            case.finish();
        }
    }

    #[test]
    fn the_hidden_word_refuses_a_marked_directory_whose_record_log_is_a_link() {
        let (live, elsewhere) = (
            Case::new("drill-hidden-log"),
            Case::new("drill-hidden-log-tmp"),
        );
        let held = wired(&live);
        let (tmp, cwd) = (dir(&elsewhere, "tmp", 0o700), dir(&elsewhere, "cwd", 0o700));
        let end = elsewhere.root().join("watch-end");
        let marker = marked(live.root());
        let at = drill::world::START.as_millis().to_string();
        let mut passing = Command::new(env!("CARGO_BIN_EXE_tod"));
        passing
            .arg(HOLDER)
            .arg(live.root())
            .args([at.as_str(), "0"])
            .env("TMPDIR", &tmp)
            .current_dir(&cwd)
            .stdin(Stdio::null());
        let passed = passing.output().expect("the binary runs");
        let silent = (Some(1), Vec::new(), Vec::new());
        let read = (passed.status.code(), passed.stdout, passed.stderr);
        assert_eq!(read, silent, "the layout passes with the store's own log");
        let records = live.layout().data().join(tod::stores::RECORDS);
        let log = records.join(format!("{}-wal", tod_store_sqlite::FILE_NAME));
        let aside = elsewhere.root().join("log-aside");
        fs::rename(&log, &aside).expect("the log is moved aside");
        let main = fs::metadata(records.join(tod_store_sqlite::FILE_NAME)).expect("the store");
        let (own, other) = (format!("{} {}", main.dev(), main.ino()), "1 1".to_owned());
        for name in [String::new(), other, format!("{own}0"), own.repeat(1_000)] {
            fs::write(&marker, name).expect("a marker");
            refused(live.root(), &tmp, &cwd);
        }
        fs::write(&marker, own).expect("the store's own marker");
        let passed = passing.output().expect("the binary runs");
        let read = (passed.status.code(), passed.stdout, passed.stderr);
        let silent = (Some(1), Vec::new(), Vec::new());
        assert_eq!(read, silent, "the layout passes with no log");
        std::os::unix::fs::symlink(&aside, &log).expect("a link named as the log");
        let before = tree(live.root());
        unopened(live.root(), &end, || refused(live.root(), &tmp, &cwd));
        assert_eq!(tree(live.root()), before, "the root whose log is a link");
        fs::remove_file(&log).expect("the link is removed");
        fs::rename(&aside, &log).expect("the log is moved back");
        drop(held);
        fs::remove_file(&marker).expect("the marker is removed");
        assert_eq!(support::listing(&tmp), Vec::new());
        assert_eq!(support::listing(&cwd), Vec::new());
        for case in [live, elsewhere] {
            case.finish();
        }
    }

    #[test]
    fn the_hidden_word_refuses_a_relative_marked_root_whose_chain_holds_a_sticky_writable_directory()
     {
        let live = Case::new("drill-hidden-relative");
        let elsewhere = Case::new("drill-hidden-relative-tmp");
        let world = World::build(live.root(), Drill::KillAfterAccept, 0).expect("a world");
        let mut made = fs::read_dir(live.root()).expect("a listing");
        let run = made.next().expect("the run directory").expect("an entry");
        let run = run.path();
        assert!(made.next().is_none(), "one run directory");
        let tmp = dir(&elsewhere, "tmp", 0o700);
        let end = elsewhere.root().join("watch-end");
        let marker = marked(&run);
        let name = Path::new(run.file_name().expect("the run directory's name"));
        let spellings = [(run.as_path(), tmp.as_path()), (name, live.root())];
        let at = drill::world::START.as_millis().to_string();
        let held = |root: &Path, cwd: &Path| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
            command
                .arg(HOLDER)
                .arg(root)
                .args([at.as_str(), "0"])
                .env("TMPDIR", &tmp)
                .current_dir(cwd)
                .stdin(Stdio::null());
            let output = command.output().expect("the binary runs");
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            let streams = (text(&output.stdout), text(&output.stderr));
            (output.status.code(), streams)
        };
        let silent = (String::new(), String::new());
        for (root, cwd) in spellings {
            let read = held(root, cwd);
            assert_eq!(read, (Some(1), silent.clone()), "{}", root.display());
        }
        let var = run.join("var");
        fs::set_permissions(&var, Permissions::from_mode(0o1777)).expect("the mode is set");
        let before = tree(&run);
        let usage = (String::new(), format!("{USAGE}\n"));
        for (root, cwd) in spellings {
            let read = held(root, cwd);
            assert_eq!(read, (Some(2), usage.clone()), "{}", root.display());
            unopened(&run, &end, || held(root, cwd));
            assert_eq!(tree(&run), before, "{}", root.display());
        }
        fs::set_permissions(&var, Permissions::from_mode(0o700)).expect("the mode is set back");
        fs::remove_file(&marker).expect("the marker is removed");
        assert!(world.remove(), "the run's names are removed");
        assert_eq!(support::listing(&tmp), Vec::new());
        for case in [live, elsewhere] {
            case.finish();
        }
    }

    #[test]
    fn no_file_of_the_service_names_the_hooked_form() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut service = vec![src.join("serve.rs")];
        files_under(&src.join("serve"), &mut service);
        assert!(service.len() > 5, "{service:?}");
        let mut files = Vec::new();
        files_under(&src, &mut files);
        assert!(files.len() > service.len() + 5, "{files:?}");
        let (mut named, mut read) = (Vec::new(), 0);
        for file in &files {
            let kind = fs::symlink_metadata(file).expect("the name reads");
            assert!(kind.is_file(), "{}", file.display());
            let text = fs::read_to_string(file).expect("a source file");
            if text.contains("Hooked") {
                named.push(file.strip_prefix(&src).expect("a file of src"));
            }
            if service.contains(file) {
                assert!(!text.contains("Hooked"), "{}", file.display());
                assert!(!text.contains("drill::"), "{}", file.display());
                read += 1;
            }
        }
        assert_eq!(read, service.len(), "each file of the service was read");
        named.sort();
        assert_eq!(
            named,
            [Path::new("drill/kill.rs"), Path::new("drill/world.rs")]
        );
        let world = fs::read_to_string(src.join("drill/world.rs")).expect("a source file");
        assert!(
            world.contains("HookedDestination"),
            "the search reads the name"
        );
    }
}
