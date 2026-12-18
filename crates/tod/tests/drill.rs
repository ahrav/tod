#[path = "service/support.rs"]
mod support;

use std::collections::BTreeSet;
use std::fs::{self, Permissions};
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tod::cli::{DRILL_USAGE, HOLDER, LOAD_USAGE, USAGE};
use tod::drill::verdict::{Facts, Judge, Judged, Verdict, line, verdict};
use tod::drill::world::World;
use tod::drill::{self, Drill, Recovery, cancel_wait, kill, stop_intake};
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::predicates::{Snapshot, SourceLog, end_intake};
use tod_core::records::{DeliveryKey, OperationState, Position, Timestamp, WaitState};
use tod_core::verbs::{HealthState, IntakeHealth, LEASE_TERM_MS};
use tod_destination_file::Call;
use tod_kernel::KernelError;

use support::{Case, START, StoreClock};

const SEEDS: std::ops::Range<u64> = 0..12;
const CONTROL_SEEDS: [u64; 4] = [0, 1, 2, 3];

/// The built binary, which a drill starts as its holder.
fn holder() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_tod"))
}

/// `binary` drains stdout and stderr concurrently so a full pipe cannot block the child's exit.
fn binary(words: &[&str], tmpdir: &Path, cwd: &Path) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_tod"))
        .args(words)
        .env("TMPDIR", tmpdir)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary runs");
    let mut err = child.stderr.take().expect("a pipe");
    let drained = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        err.read_to_end(&mut bytes).expect("standard error reads");
        bytes
    });
    let mut out = BufReader::new(child.stdout.take().expect("a pipe"));
    let mut stdout = Vec::new();
    out.read_until(b'\n', &mut stdout).expect("the line reads");
    out.read_to_end(&mut stdout).expect("the rest reads");
    let status = child.wait().expect("the binary exits");
    let stderr = drained.join().expect("standard error drains");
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
    ["drill", drill.name(), "--destination", "test", "--json"]
}

fn played(
    drill: Drill,
    seed: u64,
    dir: &Path,
    recovery: Recovery,
) -> (drill::world::Played, Judged) {
    let played = drill::world::play(drill, seed, dir, recovery, holder());
    let played = played.expect("the world builds");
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
                judged.facts.unpremised && !judged.facts.violated,
                "{judged:?}"
            );
            assert_eq!(judged.verdict(), Verdict::Fail, "{judged:?}");
            if drill == Drill::StopIntake {
                let source = tod::serve::setup::source();
                let quiet = IntakeHealth::new(HealthState::Quiet, Position::START, 0);
                judge.health(&source, &quiet);
                assert_eq!(judge.tally().premise_count("i5_e"), 1);
                let judged = judge.judged(drill, Facts::default());
                assert!(
                    judged.facts.unpremised && !judged.facts.violated,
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
        judge.end(end_intake);
        assert_eq!(judge.tally().premise_count("end_intake"), 1);
        let judged = judge.judged(Drill::StopIntake, Facts::default());
        assert!(
            judged.facts.unpremised,
            "i5_e counted no premise: {judged:?}"
        );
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
            assert_eq!(judged.violations, clauses, "seed {seed}");
            let line = line(Drill::StopIntake, seed, &judged);
            assert!(line.contains(r#""result":"fail""#), "{line}");
        }
        case.finish();
    }

    #[test]
    fn cancel_wait_without_its_settlements_reads_fail_with_one_wait_open_at_four_seeds() {
        let case = Case::new("drill-cancel-control");
        for seed in CONTROL_SEEDS {
            let (played, judged) = played(Drill::CancelWait, seed, case.root(), Recovery::Left);
            assert_eq!(judged.verdict(), Verdict::Fail, "seed {seed}: {judged:?}");
            assert_eq!(judged.violations, ["end_waits"], "seed {seed}");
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
            assert_eq!(judged.violations, ["end_waits"], "seed {seed}");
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
            assert_eq!(judged.violations, ["I2.m", "I2.i"], "seed {seed}");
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
            assert_eq!(judged.violations, ["I2.m", "I2.i"], "seed {seed}");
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
            let notes = last.records().values();
            let notes = notes.filter(|row| matches!(row.record(), Record::Note(_)));
            assert_eq!(notes.count(), 1, "seed {seed}");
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
            let completion = last.events().find(|event| event.correlation_id.is_some());
            let completion = completion.expect("the completion event");
            let before_timeout = completion.created_at < wait.deadline;
            let expected = schedule.early || schedule.completion_first;
            assert_eq!(before_timeout, expected, "seed {seed}: the drawn order");
            early.insert(schedule.early);
            orders.insert(schedule.completion_first);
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
            "both orders behind the cancel"
        );
        case.finish();
    }
}

mod dr_4_one_line_and_status {
    use super::*;

    #[test]
    fn the_built_binary_prints_one_passing_line_whose_seed_replays_byte_for_byte() {
        let rows: [(Drill, &str, &[&str], &[&str]); 3] = [
            (Drill::StopIntake, "stop-intake", &["I5"], &["delay"]),
            (Drill::CancelWait, "cancel-wait", &["I3"], &["reorder"]),
            (
                Drill::KillAfterAccept,
                "kill-after-accept",
                &["I2"],
                &["crash", "duplicate"],
            ),
        ];
        for (drill, name, invariants, faults) in rows {
            let case = Case::new("drill-binary");
            let (tmp, cwd) = (dir(&case, "tmp", 0o1777), dir(&case, "cwd", 0o700));
            let before = (support::listing(&tmp), support::listing(&cwd));
            let words = ["drill", name, "--destination", "test", "--json"];
            let output = binary(&words, &tmp, &cwd);
            let err = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(0), "{err}");
            assert_eq!(err, "", "the drill writes nothing to standard error");
            let (line, value) = one_line(&output.stdout);
            assert_eq!(value["v"], 1, "{line}");
            assert_eq!(value["drill"], name, "{line}");
            assert_eq!(value["result"], "pass", "{line}");
            let seed = value["seed"].as_u64().unwrap_or_else(|| panic!("{line}"));
            assert_eq!(value["invariants"], serde_json::json!(invariants));
            assert_eq!(value["faults"], serde_json::json!(faults));
            assert_eq!(value["violations"], serde_json::json!([]), "{line}");
            let after = (support::listing(&tmp), support::listing(&cwd));
            assert_eq!(after, before, "the drill's directory is gone: {line}");
            let mut replay = Vec::new();
            drill::world::run(drill, seed, &tmp, Recovery::Played, holder(), &mut replay)
                .expect("a line");
            assert_eq!(
                String::from_utf8_lossy(&replay),
                String::from_utf8_lossy(&output.stdout)
            );
            assert_eq!(
                support::listing(&tmp),
                before.0,
                "the replay's directory is gone"
            );
            case.finish();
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
                        drill::world::run(
                            drill,
                            seed,
                            case.root(),
                            Recovery::Played,
                            holder(),
                            &mut out,
                        )
                        .expect("a line");
                        out
                    })
                    .collect();
                assert_eq!(runs[0], runs[1], "{drill:?} at {seed}");
                let (line, value) = one_line(&runs[0]);
                assert!(line.contains(&format!(r#""seed":{seed},"#)), "{line}");
                assert_eq!(value["result"], "pass", "{line}");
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
            let output = binary(&line_words(drill), &open, &cwd);
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            let (line, value) = one_line(&output.stdout);
            assert_eq!(value["result"], "invalid", "{line}");
            assert_eq!(value["violations"], serde_json::json!([]), "{line}");
            let mut out = Vec::new();
            drill::world::run(drill, 3, &open, Recovery::Played, holder(), &mut out)
                .expect("a line");
            let (line, _) = one_line(&out);
            let judged = Judged::unbuilt();
            assert_eq!(line, drill::verdict::line(drill, 3, &judged));
            assert!(line.contains(r#""result":"invalid""#), "{line}");
            assert_eq!(support::listing(&open), Vec::new(), "nothing is made");
            case.finish();
        }
    }

    #[test]
    fn a_failed_drill_keeps_its_directory_and_prints_its_line() {
        let case = Case::new("drill-kept");
        let mut out = Vec::new();
        let ran = drill::world::run(
            Drill::CancelWait,
            2,
            case.root(),
            Recovery::Left,
            holder(),
            &mut out,
        );
        ran.expect("a line");
        let (line, value) = one_line(&out);
        assert_eq!(value["result"], "fail", "{line}");
        assert_eq!(
            value["violations"],
            serde_json::json!(["end_waits"]),
            "{line}"
        );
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
        let ran = drill::world::run(
            Drill::StopIntake,
            0,
            case.root(),
            Recovery::Played,
            holder(),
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
        let output = Command::new(env!("CARGO_BIN_EXE_tod"))
            .args(line_words(Drill::CancelWait))
            .env("TMPDIR", &tmp)
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(write)
            .output()
            .expect("the binary runs");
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

    #[test]
    fn each_drill_run_from_a_wired_root_leaves_its_listing_sizes_and_inodes_unchanged() {
        let (case, elsewhere) = (Case::new("drill-wired-root"), Case::new("drill-tmp"));
        drop(support::wired(&case, &StoreClock::at(START)));
        let before = tree(case.root());
        assert!(before.len() > 5, "the root is wired: {before:?}");
        for drill in Drill::ALL {
            let output = binary(&line_words(drill), elsewhere.root(), case.root());
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            let (line, value) = one_line(&output.stdout);
            assert_eq!(value["result"], "pass", "{line}");
            assert_eq!(tree(case.root()), before, "{drill:?}");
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
            let output = binary(words, &tmp, &cwd);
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
    fn the_deployments_line_of_serve_still_reads_the_existing_usage_line() {
        let case = Case::new("drill-serve-guard");
        let (tmp, cwd) = (dir(&case, "tmp", 0o700), dir(&case, "cwd", 0o700));
        let mut words = vec!["serve"];
        words.extend(support::LINE);
        let output = binary(&words, &tmp, &cwd);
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
        let mut dirs = vec![src];
        let mut read = 0;
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).expect("a listing") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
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

    #[test]
    fn the_hidden_word_given_a_directory_with_no_marker_reads_status_2_and_opens_nothing() {
        let (case, elsewhere) = (Case::new("drill-hidden"), Case::new("drill-hidden-tmp"));
        drop(support::wired(&case, &StoreClock::at(START)));
        let before = tree(case.root());
        let (tmp, cwd) = (dir(&elsewhere, "tmp", 0o700), dir(&elsewhere, "cwd", 0o700));
        let data = case.layout().data().to_path_buf();
        for refused in [case.root().to_path_buf(), data] {
            let refused = refused.to_str().expect("a UTF-8 path");
            let words = [HOLDER, refused, "0", "0"];
            let output = binary(&words, &tmp, &cwd);
            assert_eq!(output.status.code(), Some(2), "{words:?}");
            assert_eq!(output.stdout, b"", "{words:?}");
            let err = String::from_utf8_lossy(&output.stderr);
            assert_eq!(err, format!("{USAGE}\n"), "{words:?}");
            assert_eq!(tree(case.root()), before, "{words:?}");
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
            let output = binary(&[HOLDER, root, "0", "0"], &tmp, &cwd);
            assert_eq!(output.status.code(), Some(2), "{output:?}");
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

    fn marked(root: &Path) -> PathBuf {
        let marker = root.join(kill::MARKER);
        fs::write(&marker, b"").expect("a marker file");
        fs::set_permissions(&marker, Permissions::from_mode(0o600)).expect("the mode is set");
        marker
    }

    fn refused(root: &Path, tmp: &Path, cwd: &Path) {
        let words = [HOLDER, root.to_str().expect("a UTF-8 path"), "0", "0"];
        let output = binary(&words, tmp, cwd);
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
        drop(support::wired(&live, &StoreClock::at(START)));
        let (tmp, cwd) = (dir(&elsewhere, "tmp", 0o700), dir(&elsewhere, "cwd", 0o700));
        marked(linked.root());
        let var = linked.root().join("var");
        std::os::unix::fs::symlink(live.root().join("var"), &var).expect("a link named var");
        let before = tree(live.root());
        refused(linked.root(), &tmp, &cwd);
        assert_eq!(tree(live.root()), before, "the linked root");
        fs::remove_file(&var).expect("the link is removed");
        let outside = elsewhere.root().join("outside.jsonl");
        fs::write(&outside, b"").expect("an outside file");
        let sink = live.layout().data().join(tod::serve::layout::SINK);
        fs::remove_file(&sink).expect("the sink is removed");
        std::os::unix::fs::symlink(&outside, &sink).expect("a link named as the sink");
        let marker = marked(live.root());
        let before = tree(live.root());
        refused(live.root(), &tmp, &cwd);
        assert_eq!(tree(live.root()), before, "the root whose sink is a link");
        assert_eq!(fs::read(&outside).expect("the outside file"), b"");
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
    fn no_file_of_the_service_names_the_hooked_form() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("serve.rs")];
        support::files_under(&src.join("serve"), &mut files);
        assert!(files.len() > 5, "{files:?}");
        for file in files {
            let kind = fs::symlink_metadata(&file).expect("the name reads");
            assert!(kind.is_file(), "{}", file.display());
            let text = fs::read_to_string(&file).expect("a source file");
            assert!(!text.contains("Hooked"), "{}", file.display());
        }
        let world = fs::read_to_string(src.join("drill/world.rs")).expect("a source file");
        assert!(
            world.contains("HookedDestination"),
            "the search reads the name"
        );
    }
}
