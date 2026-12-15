//! The runner `cargo xtask formal [--row <ledger row id> | --record | --line <lane>]`: one line a lane on
//! standard output, a captured tool run on standard error behind the line of a lane that ran its command and
//! did not pass, the subject list's and the digest record's lines behind the lane lines of a full run, and the
//! status of the enrollment specification's decision 10. `--line` is the launcher's form check of one line.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output};

use crate::digests;
use crate::kani;
use crate::lanes::{LANES, Lane, Tool};
use crate::model::{self, Scratch};

const USAGE: &str = "usage: cargo xtask formal [--row <ledger row id> | --record | --line <lane>]";

/// What follows the cause of a version line missing from a run's own standard output.
const RUN_OUTPUT: &str = " from the command's standard output";

/// The project file whose `tools` lines hold the pins, from the root.
pub const PROJECT: &str = "verification/project.yaml";

/// A lane's verdict: `pass`, `FAIL` with its detail, or `UNRUN` with its cause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail(String),
    Unrun(String),
}

impl Verdict {
    /// The text that ends the lane's line.
    pub fn text(&self) -> String {
        match self {
            Verdict::Pass => "pass".to_string(),
            Verdict::Fail(detail) => format!("FAIL {detail}"),
            Verdict::Unrun(cause) => format!("UNRUN {cause}"),
        }
    }
}

/// What a command line asks: every lane with the records compared, one row's lane alone, or every lane with
/// the digest record written behind a full pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Full,
    Row,
    Record,
}

/// `main` returns 2 before any lane where the root check, the command line or the scratch setup fails, and
/// otherwise the status that `run` returns.
pub fn main(args: &[String]) -> u8 {
    if let [formal, flag, name] = args
        && formal == "formal"
        && flag == "--line"
    {
        return line_check(name);
    }
    let (lanes, mode, root) = match root().and_then(|dir| select(args).map(|(l, m)| (l, m, dir))) {
        Ok(selected) => selected,
        Err(refusal) => {
            let _ = writeln!(std::io::stderr(), "{refusal}");
            return 2;
        }
    };
    let project = project(root);
    let pins = pins(&project);
    let scratch = match Scratch::of(lanes) {
        Ok(scratch) => scratch,
        Err(refusal) => {
            let _ = writeln!(std::io::stderr(), "{refusal}");
            return 2;
        }
    };
    let (status, lines) = run(lanes, mode, root, &pins, |lane| {
        let (verdict, output) = match (&lane.tool, &scratch) {
            (Tool::Model { states }, Some(scratch)) => {
                model::run(lane, root, &pins, scratch, *states)
            }
            _ => run_lane(lane, root, &pins),
        };
        // A closed standard output or standard error leaves the verdicts and the status as they are.
        let line = prefix(lane, &pins) + &verdict.text();
        let _ = writeln!(std::io::stdout(), "{line}");
        if verdict != Verdict::Pass
            && let Some(output) = &output
        {
            let mut err = std::io::stderr().lock();
            let _ = err
                .write_all(&output.stdout)
                .and_then(|()| err.write_all(&output.stderr));
        }
        verdict
    });
    drop(scratch);
    for line in &lines {
        let _ = writeln!(std::io::stdout(), "{line}");
    }
    status
}

/// In `Mode::Full` and `Mode::Record`, `run` renders the entries before the first lane and reads the records
/// after the last. In `Mode::Row`, `run` derives the status solely from the lanes' verdicts and returns an
/// empty line list.
pub fn run(
    lanes: &[Lane],
    mode: Mode,
    root: &Path,
    pins: &[(&str, &str)],
    lane: impl FnMut(&Lane) -> Verdict,
) -> (u8, Vec<String>) {
    let before = (mode != Mode::Row).then(|| digests::entries(pins, root));
    let verdicts: Vec<Verdict> = lanes.iter().map(lane).collect();
    let records = match (mode, before) {
        (Mode::Record, Some(before)) => digests::record(root, &verdicts, &before),
        (_, Some(before)) => digests::compare(root, &before),
        (_, None) => return (status(&verdicts, false, false), Vec::new()),
    };
    let status = status(&verdicts, records.stale, records.unwritten);
    (status, records.lines)
}

/// The pin file's text, read through the manifests' guard `kani::plain`; empty where that read refuses it.
pub fn project(root: &Path) -> String {
    kani::plain(root, PROJECT).unwrap_or_default()
}

/// `--line <lane>`: reads standard input whole and prints the verdict word where it is one line of the lane
/// `name` in the runner's form, `line_word`, with status 0; else one line on standard error and status 2.
fn line_check(name: &str) -> u8 {
    let refuse = |line: String| {
        let _ = writeln!(std::io::stderr(), "{line}");
        2
    };
    let root = match root() {
        Ok(root) => root,
        Err(refusal) => return refuse(refusal),
    };
    let Some(lane) = LANES.iter().find(|lane| lane.name == name) else {
        return refuse(format!("formal: no lane named {}", name.escape_debug()));
    };
    let project = project(root);
    let mut input = Vec::new();
    let read = std::io::Read::read_to_end(&mut std::io::stdin(), &mut input);
    match read.ok().and(line_word(lane, &pins(&project), &input)) {
        Some(word) => match writeln!(std::io::stdout(), "{word}") {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => refuse(format!(
            "formal: no line of the lane {name} in the runner's form"
        )),
    }
}

/// The verdict word of `input` where it is exactly the lane's claim prefix, rendered from the table and the
/// pins, followed by `pass`, `FAIL`, `FAIL <detail>` or `UNRUN <cause>`, and one line feed, with no control
/// character in the verdict's text and the input valid UTF-8; `None` for any other bytes.
pub fn line_word(lane: &Lane, pins: &[(&str, &str)], input: &[u8]) -> Option<&'static str> {
    let line = std::str::from_utf8(input).ok()?.strip_suffix('\n')?;
    let verdict = line.strip_prefix(&prefix(lane, pins))?;
    if verdict.chars().any(char::is_control) {
        return None;
    }
    match verdict.split_once(' ') {
        None if verdict == "pass" => Some("pass"),
        None if verdict == "FAIL" => Some("FAIL"),
        Some(("FAIL", _)) => Some("FAIL"),
        Some(("UNRUN", cause)) if !cause.is_empty() => Some("UNRUN"),
        _ => None,
    }
}

/// The lanes and the mode a command line selects, or the one line of its refusal.
pub fn select(args: &[String]) -> Result<(&'static [Lane], Mode), String> {
    match args {
        [formal] if formal == "formal" => Ok((LANES, Mode::Full)),
        [formal, flag] if formal == "formal" && flag == "--record" => Ok((LANES, Mode::Record)),
        [formal, flag, id] if formal == "formal" && flag == "--row" => {
            let lane = LANES.iter().find(|lane| lane.rows.contains(&id.as_str()));
            lane.map(|lane| (std::slice::from_ref(lane), Mode::Row))
                .ok_or_else(|| format!("formal: no lane judges the row {}", id.escape_debug()))
        }
        _ => Err(USAGE.to_string()),
    }
}

pub fn status(verdicts: &[Verdict], stale: bool, unwritten: bool) -> u8 {
    if stale || verdicts.iter().any(|v| matches!(v, Verdict::Fail(_))) {
        1
    } else if unwritten || verdicts.iter().any(|v| matches!(v, Verdict::Unrun(_))) {
        2
    } else {
        0
    }
}

/// The workspace's root: two directories above the script crate's manifest directory, fixed at build time.
/// `root` returns `Err` if `cargo run` supplies a `CARGO_MANIFEST_DIR` that differs from the build-time value.
fn root() -> Result<&'static Path, String> {
    let built = env!("CARGO_MANIFEST_DIR");
    match std::env::var_os("CARGO_MANIFEST_DIR").filter(|run| run != built) {
        Some(run) => Err(format!("formal: built in {built:?}, run in {run:?}")),
        None => Ok(Path::new(built).parent().and_then(Path::parent).unwrap()),
    }
}

/// The claim prefix of a lane's line, rendered from the table and the pins and ending with `: `.
pub fn prefix(lane: &Lane, pins: &[(&str, &str)]) -> String {
    let versions: Vec<String> = lane
        .tools
        .iter()
        .map(|tool| format!("{tool} {}", pin(pins, tool).unwrap_or("unpinned")))
        .collect();
    let (tool, counts) = match lane.tool {
        Tool::Kani { covers, .. } => ("kani", format!("{covers} covers")),
        Tool::Model { states } => ("quint-tlc", format!("{states} distinct states")),
    };
    format!(
        "formal: {} {tool} {} [{}; {counts}] {}: ",
        lane.name,
        lane.label,
        lane.bounds,
        versions.join(" ")
    )
}

/// The pins: the lines behind the line `tools:` while each starts `  - `, each split at its first space
/// into a name and a version; a version that is empty or holds a byte 0 gives no pin.
pub fn pins(project: &str) -> Vec<(&str, &str)> {
    project
        .lines()
        .skip_while(|line| *line != "tools:")
        .skip(1)
        .map_while(|line| line.strip_prefix("  - "))
        .filter_map(|pin| pin.split_once(' '))
        .filter(|(_, version)| !version.is_empty() && !version.contains('\0'))
        .collect()
}

pub fn pin<'a>(pins: &[(&str, &'a str)], tool: &str) -> Option<&'a str> {
    pins.iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, version)| *version)
}

/// Rule 2: the first of the lane's tools that has no pin line.
pub fn no_pin(tools: &[&str], pins: &[(&str, &str)]) -> Option<String> {
    tools
        .iter()
        .find(|tool| pin(pins, tool).is_none())
        .map(|tool| format!("no pin for {tool}"))
}

/// Rules 3 and 4 over the probe's standard output, `None` where the probe did not start or ended nonzero.
/// `place` follows the cause of a missing version line: empty for the probe, and the stream's name for a run's
/// own standard output, since only the worker's setup was measured to print the version lines at a harness
/// run's head. A tool with no pin reads `no pin for <tool>`, which rule 2 decides first on every lane.
pub fn probe_cause(
    tools: &[&str],
    pins: &[(&str, &str)],
    probe: Option<&str>,
    place: &str,
) -> Option<String> {
    let version_line = |tool: &str| {
        let start = kani::version_line_start(tool)?;
        probe?.lines().find(|line| line.starts_with(start))
    };
    if let Some(tool) = tools.iter().find(|tool| version_line(tool).is_none()) {
        return Some(format!("{tool} absent{place}"));
    }
    tools.iter().find_map(|tool| {
        let line = version_line(tool)?;
        let Some(version) = pin(pins, tool) else {
            return Some(format!("no pin for {tool}"));
        };
        let rest = &line[kani::version_line_start(tool)?.len()..];
        let field = rest
            .strip_prefix("version ")
            .unwrap_or(rest)
            .split_whitespace()
            .next();
        (field != Some(version)).then(|| format!("{tool} {line}, pinned {version}"))
    })
}

/// One lane: the rules before its command, then its command and the tool's reader. The captured run comes
/// back where the command started.
fn run_lane(lane: &Lane, root: &Path, pins: &[(&str, &str)]) -> (Verdict, Option<Output>) {
    let Tool::Kani {
        harness, covers, ..
    } = lane.tool
    else {
        return (Verdict::Unrun("no scratch directory".into()), None);
    };
    if let Some(cause) = kani::table(root).or_else(|| no_pin(lane.tools, pins)) {
        return (Verdict::Unrun(cause), None);
    }
    let probe = cargo(root, &kani::PROBE).filter(|run| run.status.success());
    let probe = probe
        .as_ref()
        .map(|run| text(&run.stdout, "probe's standard output"));
    let rules_3_and_4 = |probe| probe_cause(lane.tools, pins, probe, "");
    if let Some(cause) = probe.transpose().map_or_else(Some, rules_3_and_4) {
        return (Verdict::Unrun(cause), None);
    }
    let Some(run) = cargo(root, &kani::command(harness)) else {
        return (kani::verdict(covers, None, "", ""), None);
    };
    (read(lane, pins, &run), Some(run))
}

/// The verdict of one captured run: both streams decoded strictly, standard output first, then the tool's
/// reader, and rules 3 and 4 over the run's own standard output behind a `pass` or `FAIL`.
pub fn read(lane: &Lane, pins: &[(&str, &str)], run: &Output) -> Verdict {
    let Tool::Kani { covers, .. } = lane.tool else {
        return Verdict::Unrun("no Kani lane".into());
    };
    let out = text(&run.stdout, "command's standard output");
    let err = text(&run.stderr, "command's standard error");
    match (out, err) {
        (Ok(out), Ok(err)) => match kani::verdict(covers, run.status.code(), out, err) {
            Verdict::Unrun(cause) => Verdict::Unrun(cause),
            decided => {
                probe_cause(lane.tools, pins, Some(out), RUN_OUTPUT).map_or(decided, Verdict::Unrun)
            }
        },
        (Err(cause), _) | (_, Err(cause)) => Verdict::Unrun(cause),
    }
}

/// A captured stream as text, or the `UNRUN` cause that names it: a byte 0 in it, or no valid UTF-8.
pub fn text<'a>(bytes: &'a [u8], name: &str) -> Result<&'a str, String> {
    if bytes.contains(&0) {
        return Err(format!("{name} holds a NUL byte"));
    }
    std::str::from_utf8(bytes).map_err(|_| format!("{name} not UTF-8"))
}

/// Runs `cargo <args>` at the root and returns its captured output, or `None` if the process fails to start.
/// The child's `PWD` names the root.
fn cargo(root: &Path, args: &[&str]) -> Option<Output> {
    let mut command = Command::new("cargo");
    command.args(args).current_dir(root).env("PWD", root);
    let prefixes = ["CARGO_PKG_", "CARGO_MANIFEST_", "RUSTUP_TOOLCHAIN"];
    let names = ["CARGO", "RUST_RECURSION_COUNT", "CLICOLOR_FORCE"];
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if prefixes.iter().any(|p| name.starts_with(p)) || names.contains(&&*name) {
            command.env_remove(&key);
        }
    }
    command.output().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINS: &[(&str, &str)] = &[
        ("kani", "0.68.0"),
        ("cbmc", "6.11.0"),
        ("quint", "0.35.0"),
        ("apalache", "0.63.0"),
    ];
    const PROBE: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0\n";

    fn cause(probe: Option<&str>) -> Option<String> {
        probe_cause(&["kani", "cbmc"], PINS, probe, "")
    }

    #[test]
    fn a_pass_prints_the_four_lane_lines() {
        let lines: Vec<String> = LANES
            .iter()
            .map(|lane| prefix(lane, PINS) + &Verdict::Pass.text())
            .collect();
        assert_eq!(
            lines,
            [
                "formal: kani-i2 kani exhaustive-within-bounds [identity, every id, both tags, texts of 0 to 4 bytes, \
                 unwind 75, 2 assumptions; state, all 15 pairs; 8 covers] kani 0.68.0 cbmc 6.11.0: pass",
                "formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 covers] kani \
                 0.68.0 cbmc 6.11.0: pass",
                "formal: kani-i6 kani exhaustive-within-bounds [every pair of 64-bit tokens and row presence, no loop, \
                 no assumption; 6 covers] kani 0.68.0 cbmc 6.11.0: pass",
                "formal: model quint-tlc exhaustive-within-bounds [2 workers, 1 task, 1 wait, 1 action, tokens to 3, \
                 1 kill, 1 send and 1 read a worker, start bound, commits as one step; i2 i3 i6; 5690695 distinct \
                 states] quint 0.35.0 apalache 0.63.0: pass",
            ]
        );
    }

    #[test]
    fn the_line_check_takes_each_lanes_rendered_prefix_whole_and_a_verdict_of_the_runners_form() {
        for lane in LANES {
            let prefix = prefix(lane, PINS);
            for (verdict, word) in [
                ("pass", "pass"),
                ("FAIL", "FAIL"),
                ("FAIL ", "FAIL"),
                ("FAIL \"a\"; \"b\"", "FAIL"),
                ("UNRUN kani absent", "UNRUN"),
            ] {
                let line = format!("{prefix}{verdict}\n");
                assert_eq!(line_word(lane, PINS, line.as_bytes()), Some(word), "{line}");
            }
            let other = LANES.iter().find(|l| l.name != lane.name).unwrap();
            let off_pin = prefix.replace(" 0.", " 9.");
            for bad in [
                format!("{prefix}pass"),
                format!("{prefix}pass\n\n"),
                format!("{prefix}pass\n{prefix}pass\n"),
                format!("{prefix}pass \n"),
                format!("{prefix}passed\n"),
                format!("{prefix}UNRUN\n"),
                format!("{prefix}UNRUN \n"),
                format!("{prefix}fail x\n"),
                format!("{prefix}FAIL x\ry\n"),
                format!("{prefix}FAIL x\u{1}y\n"),
                format!(" {prefix}pass\n"),
                format!("{}pass\n", super::prefix(other, PINS)),
                format!("{off_pin}pass\n"),
            ] {
                assert_eq!(line_word(lane, PINS, bad.as_bytes()), None, "{bad:?}");
            }
            let invalid = [prefix.as_bytes(), b"FAIL \xff\n"].concat();
            assert_eq!(line_word(lane, PINS, &invalid), None);
        }
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(main(&words(&["formal", "--line", "kani-i9"])), 2);
        assert_eq!(
            select(&words(&["formal", "--line"])).err(),
            Some(USAGE.to_string())
        );
    }

    #[test]
    fn another_pinned_count_or_pin_gives_another_claim_prefix() {
        let lane = &LANES[1];
        let other = Lane {
            tool: Tool::Kani {
                harness: "kani_i3_wait_settles_once",
                covers: 8,
                subjects: &[],
            },
            ..*lane
        };
        assert_ne!(prefix(&other, PINS), prefix(lane, PINS));
        assert!(prefix(&other, PINS).contains("; 8 covers] "));
        let off = prefix(lane, &[("kani", "0.69.0")]);
        assert!(off.ends_with("] kani 0.69.0 cbmc unpinned: "), "{off}");
    }

    #[test]
    fn the_pins_are_the_tools_lines_of_the_project_file() {
        let project = include_str!("../../../verification/project.yaml");
        let read = pins(project);
        assert_eq!(
            read,
            [
                ("kani", "0.68.0"),
                ("cbmc", "6.11.0"),
                ("quint", "0.35.0"),
                ("apalache", "0.63.0"),
                ("quint-evaluator", "0.8.0")
            ]
        );
        assert_eq!(
            pins("tools:\n  - kani\n  - cbmc 6.11.0\nnext:\n  - kani 0.68.0\n"),
            [("cbmc", "6.11.0")]
        );
        assert_eq!(
            pins("tools:\n  - kani \n  - cbmc 6.11.0\n"),
            [("cbmc", "6.11.0")]
        );
    }

    #[test]
    fn a_probe_passes_only_on_a_version_line_that_holds_the_pinned_version_as_a_token() {
        assert_eq!(cause(Some(PROBE)), None);
        assert_eq!(
            cause(Some("Kani Rust Verifier 0.68.0\nCBMC version 6.11.0\n")),
            None
        );
        let longer = "Kani Rust Verifier 0.68.01 (cargo plugin)";
        assert_eq!(
            cause(Some(&format!("{longer}\nCBMC 6.11.0\n"))),
            Some(format!("kani {longer}, pinned 0.68.0"))
        );
        let other = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.12.0\n";
        assert_eq!(
            cause(Some(other)),
            Some("cbmc CBMC 6.12.0, pinned 6.11.0".to_string())
        );
        assert_eq!(
            cause(Some("CBMC v6.11.0\nKani Rust Verifier 0.68.0\n")),
            Some("cbmc CBMC v6.11.0, pinned 6.11.0".to_string())
        );
        let dotted = "Kani Rust Verifier 0.68.0\nCBMC 6.11.0.1\n";
        assert_eq!(
            cause(Some(dotted)),
            Some("cbmc CBMC 6.11.0.1, pinned 6.11.0".to_string())
        );
        for suffix in ["-rc.1", "-dirty", "+local"] {
            let kani = format!("Kani Rust Verifier 0.68.0{suffix} (cargo plugin)");
            let expected = Some(format!("kani {kani}, pinned 0.68.0"));
            assert_eq!(cause(Some(&format!("{kani}\nCBMC 6.11.0\n"))), expected);
            let cbmc = format!("CBMC 6.11.0{suffix}");
            let expected = Some(format!("cbmc {cbmc}, pinned 6.11.0"));
            let probe = format!("Kani Rust Verifier 0.68.0\n{cbmc}\n");
            assert_eq!(cause(Some(&probe)), expected);
        }
        for (kani, cbmc) in [
            ("Kani Rust Verifier 0.68.0", "CBMC 6.12.0 (expected 6.11.0)"),
            (
                "Kani Rust Verifier 0.68.0-rc.1 (based on 0.68.0)",
                "CBMC 6.11.0",
            ),
        ] {
            let off = if cbmc.starts_with("CBMC 6.12") {
                format!("cbmc {cbmc}, pinned 6.11.0")
            } else {
                format!("kani {kani}, pinned 0.68.0")
            };
            assert_eq!(cause(Some(&format!("{kani}\n{cbmc}\n"))), Some(off));
        }
        for left in ["1", "."] {
            let kani = format!("Kani Rust Verifier {left}0.68.0 (cargo plugin)");
            let expected = Some(format!("kani {kani}, pinned 0.68.0"));
            assert_eq!(cause(Some(&format!("{kani}\nCBMC 6.11.0\n"))), expected);
            let cbmc = format!("CBMC {left}6.11.0");
            let probe = format!("Kani Rust Verifier 0.68.0\n{cbmc}\n");
            assert_eq!(
                cause(Some(&probe)),
                Some(format!("cbmc {cbmc}, pinned 6.11.0"))
            );
        }
        assert_eq!(
            cause(Some("Kani Rust Verifier 0.69.0 (cargo plugin)\n")),
            Some("cbmc absent".to_string())
        );
        assert_eq!(cause(None), Some("kani absent".to_string()));
        assert_eq!(cause(Some("")), Some("kani absent".to_string()));
        assert_eq!(
            cause(Some("Kani Rust Verifier 0.68.0\n")),
            Some("cbmc absent".to_string())
        );
        assert_eq!(
            no_pin(&["kani", "cbmc"], &[("cbmc", "6.11.0")]),
            Some("no pin for kani".to_string())
        );
        assert_eq!(
            no_pin(&["kani", "cbmc"], &[("kani", "0.68.0")]),
            Some("no pin for cbmc".to_string())
        );
        assert_eq!(no_pin(&["kani", "cbmc"], PINS), None);
        let only_kani = [("kani", "0.68.0")];
        let cbmc = probe_cause(&["kani", "cbmc"], &only_kani, Some(PROBE), "");
        assert_eq!(cbmc, Some("no pin for cbmc".to_string()));
        let run = probe_cause(
            &["kani", "cbmc"],
            PINS,
            Some("Kani Rust Verifier 0.68.0\n"),
            RUN_OUTPUT,
        );
        let absent = "cbmc absent from the command's standard output";
        assert_eq!(run, Some(absent.to_string()));
    }

    #[test]
    fn a_fail_comes_before_an_unrun_and_an_unrun_before_a_pass() {
        let (pass, fail, unrun) = (
            Verdict::Pass,
            Verdict::Fail(String::new()),
            Verdict::Unrun("kani absent".into()),
        );
        let three = |a: &Verdict, b: &Verdict, c: &Verdict| [a.clone(), b.clone(), c.clone()];
        assert_eq!(status(&three(&pass, &pass, &pass), false, false), 0);
        assert_eq!(status(&three(&unrun, &fail, &pass), false, false), 1);
        assert_eq!(status(&three(&fail, &unrun, &pass), false, false), 1);
        assert_eq!(status(&three(&pass, &unrun, &pass), false, false), 2);
        assert_eq!(status(&[pass.clone(), pass.clone()], true, false), 1);
        assert_eq!(status(&[unrun.clone(), unrun.clone()], true, false), 1);
        // On recording failure, `status` returns 1 if a line is stale or a lane fails; otherwise it returns 2.
        assert_eq!(status(&[pass.clone(), pass.clone()], false, true), 2);
        assert_eq!(status(&[pass.clone(), pass.clone()], true, true), 1);
        assert_eq!(status(&[fail, pass.clone()], false, true), 1);
        assert_eq!(status(&[unrun, pass], false, true), 2);
    }

    #[test]
    fn a_refused_command_line_and_a_row_no_lane_judges_give_their_one_line() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let no_lane = |id: &str| Err(format!("formal: no lane judges the row {id}"));
        for id in ["model-code-link", "", "-x"] {
            assert_eq!(
                select(&words(&["formal", "--row", id])).map(|l| l.0.len()),
                no_lane(id),
                "{id:?}"
            );
        }
        for args in [
            &[][..],
            &["formal", "--record", "--row", "i6-fencing"],
            &["formal", "--record", "--record"],
            &["formal", "--row"],
            &["formal", "extra"],
            &["lint"],
            &["formal", "--row", "i3-wait-settles-once", "--record"],
            &["formal", "--rows", "i3-wait-settles-once"],
            &["lint", "--row", "i3-wait-settles-once"],
        ] {
            assert_eq!(
                select(&words(args)).map(|l| l.0.len()),
                Err(
                    "usage: cargo xtask formal [--row <ledger row id> | --record | --line <lane>]"
                        .to_string()
                ),
                "{args:?}"
            );
            assert_eq!(main(&words(args)), 2, "{args:?}");
        }
        for (id, shown) in [
            ("a\nformal: kani-i3 x: pass", "a\\nformal: kani-i3 x: pass"),
            ("a\rb", "a\\rb"),
            ("q\"b\\c", "q\\\"b\\\\c"),
        ] {
            let refusal = select(&words(&["formal", "--row", id])).err().unwrap();
            assert_eq!(refusal, format!("formal: no lane judges the row {shown}"));
            assert_eq!(main(&words(&["formal", "--row", id])), 2);
        }
        let row = select(&words(&["formal", "--row", "i2-operation-state"])).unwrap();
        assert_eq!(
            row.0.iter().map(|l| l.name).collect::<Vec<_>>(),
            ["kani-i2"]
        );
        assert_eq!(row.1, Mode::Row);
        for id in ["model-i2", "model-i3", "model-i6"] {
            let (lanes, mode) = select(&words(&["formal", "--row", id])).unwrap();
            assert_eq!(lanes.iter().map(|l| l.name).collect::<Vec<_>>(), ["model"]);
            assert_eq!(mode, Mode::Row);
        }
        for (args, wanted) in [
            (&["formal"][..], Mode::Full),
            (&["formal", "--record"], Mode::Record),
        ] {
            let (lanes, mode) = select(&words(args)).unwrap();
            let names: Vec<&str> = lanes.iter().map(|l| l.name).collect();
            assert_eq!(
                names,
                ["kani-i2", "kani-i3", "kani-i6", "model"],
                "{args:?}"
            );
            assert_eq!(mode, wanted, "{args:?}");
        }
    }

    /// The rows of the ledger as text: each row from its id line to the next row's start or the rows' end, so a
    /// reader of one row reads no other. Each row holds exactly one `kind` line, which the caller's filters read.
    fn ledger_rows(ledger: &str) -> Vec<(&str, &str)> {
        let rows = ledger.split_once("\"rows\": [").unwrap().1;
        let rows = rows.split_once("\n ],\n").unwrap().0;
        let fragments: Vec<&str> = rows.split("\n  {\n").skip(1).collect();
        assert_eq!(fragments.len(), rows.matches("\n   \"id\": \"").count());
        let row = |text| {
            let id = <str>::strip_prefix(text, "   \"id\": \"").expect("a row starts with its id");
            let kinds = text.matches("\n   \"kind\": \"").count();
            assert_eq!(kinds, 1, "one kind line in {text}");
            (id.split('"').next().unwrap(), text)
        };
        fragments.into_iter().map(row).collect()
    }

    /// A row with a second `kind` line is refused by the reader, whose filters read that line.
    #[test]
    #[should_panic(expected = "one kind line")]
    fn the_ledger_reader_refuses_a_row_with_two_kind_lines() {
        let ledger = include_str!("../../../verification/ledger.json");
        let doubled = ledger.replacen(
            "\n   \"kind\": \"harness\",",
            "\n   \"kind\": \"harness\",\n   \"kind\": \"model\",",
            1,
        );
        assert_ne!(doubled, ledger);
        ledger_rows(&doubled);
    }

    /// The text of the ledger row `id`, bounded to that row.
    fn ledger_row<'a>(ledger: &'a str, id: &str) -> Option<&'a str> {
        let rows = ledger_rows(ledger);
        rows.into_iter()
            .find(|(row, _)| *row == id)
            .map(|(_, text)| text)
    }

    #[test]
    fn each_row_has_one_lane_and_each_lane_pins_its_rows_cover_count() {
        let ledger = include_str!("../../../verification/ledger.json");
        let rows = ledger_rows(ledger);
        let of_kind = |kind: &str| -> Vec<(&str, &str)> {
            let line = format!("\n   \"kind\": \"{kind}\"");
            rows.iter()
                .copied()
                .filter(|(_, text)| text.contains(&line))
                .collect()
        };
        for (kind, model) in [("harness", false), ("model", true)] {
            let mut ids: Vec<&str> = of_kind(kind).iter().map(|(id, _)| *id).collect();
            let lanes = LANES
                .iter()
                .filter(|l| matches!(l.tool, Tool::Model { .. }) == model);
            let mut lane_rows: Vec<&str> =
                lanes.flat_map(|lane| lane.rows.iter().copied()).collect();
            ids.sort_unstable();
            lane_rows.sort_unstable();
            assert_eq!(lane_rows, ids, "{kind}");
        }
        for lane in LANES {
            let bad = |c: char| c == '"' || c == '\\' || c == ']' || c.is_control();
            assert!(!lane.bounds.contains(bad), "{}", lane.name);
            let Tool::Kani { covers, .. } = lane.tool else {
                continue;
            };
            for id in lane.rows {
                let text = ledger_row(ledger, id).unwrap();
                assert_eq!(text.matches("\"witness\"").count(), 1, "{id}");
                let witness = &text[text.find("\"witness\"").unwrap()..];
                let expect =
                    format!("\"expect\": \"{covers} of {covers} cover properties satisfied\"");
                assert!(
                    witness[..witness.find('}').unwrap()].contains(&expect),
                    "{id}"
                );
            }
        }
    }

    /// Reads `proofs` as text and returns the attribute run and body of the function `harness`, or its
    /// refusals. The attribute run is the consecutive lines above the header line `fn <harness>() {` that start
    /// with `#[`; one blank line between the run and the header is passed over and two end it, so an attribute
    /// above two blank lines or a comment line over the run is unread. The body is a textual slice: it ends at
    /// the first literal line feed, closing brace, line feed after the header line, or at once where the header
    /// line is followed directly by a line that is a closing brace (an empty body). The helper requires one
    /// header, exactly one proof attribute in the run with only lines that start `#[kani::unwind(` beside it,
    /// and the name once in `proofs`. A configuration on a run line of its own is refused; one behind the
    /// unwind prefix on the same line is accepted, since the line starts with that prefix. A proof line moved
    /// apart from the run, or inside a block comment that closes on a line of its own, is refused; a block
    /// comment that closes at the end of an unwind line keeps the commented proof line in the run and is
    /// accepted. Hiding the whole item (inside a block comment, or behind a disabled configuration above a
    /// blank or comment line) is accepted, and so is a proof in another file in every hiding layout: the
    /// runner's rule 8 judges what the prover's filter matched at run time.
    fn enrolled_harness<'a>(
        proofs: &'a str,
        harness: &str,
    ) -> Result<(Vec<&'a str>, &'a str), Vec<String>> {
        let start = format!("\nfn {harness}() {{\n");
        let headers = proofs.matches(&start).count();
        if headers != 1 {
            return Err(vec![format!("{harness}: {headers} headers")]);
        }
        let (before, after) = proofs.split_once(&start).unwrap();
        let body = if after.starts_with("}\n") {
            ""
        } else {
            let Some((body, _)) = after.split_once("\n}\n") else {
                return Err(vec![format!("{harness}: no closing brace")]);
            };
            body
        };
        let mut run: Vec<&str> = before
            .lines()
            .rev()
            .take_while(|line| line.starts_with("#["))
            .collect();
        run.reverse();
        let proof = concat!("#[kani", "::proof]");
        let mut refusals = Vec::new();
        for line in &run {
            if *line != proof && !line.starts_with("#[kani::unwind(") {
                refusals.push(format!("{harness}: the attribute {line}"));
            }
        }
        let proofs_in_run = run.iter().filter(|line| **line == proof).count();
        if proofs_in_run != 1 {
            refusals.push(format!("{harness}: {proofs_in_run} proof attributes"));
        }
        let named = proofs.matches(harness).count();
        if named != 1 {
            refusals.push(format!("{harness}: the name {named} times"));
        }
        if refusals.is_empty() {
            Ok((run, body))
        } else {
            Err(refusals)
        }
    }

    /// The source oracle of one Kani lane: its harness in `proofs`, read as text by `enrolled_harness`, held to
    /// the lane and to its ledger rows, each row's text bounded to the row. It checks the cover count, the
    /// unwind setting of the first run line that starts `#[kani::unwind(` (the raw text between that prefix and
    /// a final `)]`), the number of assumptions, each row's mutant message as a text match of the quoted message
    /// followed by a line feed, once in the body, and each row's fixed statement block once, line by line with
    /// the lines trimmed.
    fn harness_text_cause(proofs: &str, ledger: &str, lane: &Lane) -> Result<(), String> {
        let Tool::Kani {
            harness, covers, ..
        } = lane.tool
        else {
            return Ok(());
        };
        let (run, body) = enrolled_harness(proofs, harness).map_err(|r| r.join("; "))?;
        if body.matches("kani::cover!(").count() != covers as usize {
            return Err(format!("{harness}: the cover count"));
        }
        let unwind = run
            .iter()
            .find_map(|line| line.strip_prefix("#[kani::unwind(")?.strip_suffix(")]"));
        let loops = unwind.map_or("no loop".to_string(), |n| format!("unwind {n}"));
        let assumptions = match body.matches("kani::assume(").count() {
            0 => "no assumption".to_string(),
            n => format!("{n} assumptions"),
        };
        let stated = format!(", {loops}, {assumptions}");
        if lane.bounds.matches(&stated).count() != 1
            || lane.bounds.matches("unwind ").count() != unwind.iter().len()
            || lane.bounds.matches("assumption").count() != 1
        {
            return Err(format!("{harness}: the bounds text {stated}"));
        }
        let held: Vec<&str> = body.lines().map(str::trim).collect();
        for id in lane.rows {
            let row = ledger_row(ledger, id).ok_or_else(|| format!("{id}: no row"))?;
            let field = |key: &str| {
                row.split_once(&format!("\n   \"{key}\": {{"))
                    .map(|(_, rest)| rest)
            };
            let mutant = field("mutant").ok_or_else(|| format!("{id}: no mutant"))?;
            let expect = mutant
                .split_once("\"expect\": \"")
                .ok_or_else(|| format!("{id}: no expect"))?;
            let message = format!("\"{}\"\n", expect.1.split('"').next().unwrap());
            if body.matches(&message).count() != 1 {
                return Err(format!("{id}: the message in {harness}"));
            }
            let statement = field("statement").ok_or_else(|| format!("{id}: no statement"))?;
            let text = statement
                .split_once("\"text\": \"")
                .ok_or_else(|| format!("{id}: no text"))?;
            let (mut json, mut block) = (text.1.chars(), String::new());
            loop {
                match json.next().ok_or_else(|| format!("{id}: an open text"))? {
                    '"' => break,
                    '\\' => block.push(match json.next().unwrap_or('\\') {
                        'n' => '\n',
                        escaped => escaped,
                    }),
                    plain => block.push(plain),
                }
            }
            let fixed: Vec<&str> = block.lines().map(str::trim).collect();
            let places = held.windows(fixed.len()).filter(|lines| *lines == fixed);
            if places.count() != 1 {
                return Err(format!("{id}: the fixed block in {harness}"));
            }
        }
        Ok(())
    }

    /// The source oracle holds at the head, and a ledger whose identity row lacks its statement and its mutant
    /// fails it on that row, where a reader of the ledger's tail would read the state row's text.
    #[test]
    fn each_lanes_harness_text_holds_its_covers_unwind_assumptions_messages_and_fixed_blocks() {
        let proofs = include_str!("../../tod-core/src/proofs.rs");
        let ledger = include_str!("../../../verification/ledger.json");
        for lane in LANES {
            assert_eq!(
                harness_text_cause(proofs, ledger, lane),
                Ok(()),
                "{}",
                lane.name
            );
        }
        // Each check of the oracle refuses its own change, and the row's text is bounded: a ledger whose
        // identity row lacks its statement, or its statement and its mutant, fails on that row, where a reader
        // of the ledger's tail would read the state row's text.
        let kani_i2 = LANES.iter().find(|l| l.name == "kani-i2").unwrap();
        let identity = ledger_row(ledger, "i2-operation-identity").unwrap();
        let cut = |keys: &[&str]| {
            let (mut kept, mut skipping) = (String::new(), false);
            for line in identity.split_inclusive('\n') {
                if keys
                    .iter()
                    .any(|key| line.starts_with(&format!("   \"{key}\": {{")))
                {
                    skipping = true;
                } else if !skipping {
                    kept.push_str(line);
                }
                if skipping && (line == "   },\n" || line == "   }\n") {
                    skipping = false;
                }
            }
            assert!(
                keys.iter().all(|key| !kept.contains(&format!("\"{key}\""))),
                "{kept}"
            );
            ledger.replacen(identity, &kept, 1)
        };
        for (keys, cause) in [
            (&["statement"][..], "i2-operation-identity: no statement"),
            (&["statement", "mutant"], "i2-operation-identity: no mutant"),
        ] {
            let lacking = cut(keys);
            let found = harness_text_cause(proofs, &lacking, kani_i2);
            assert_eq!(found, Err(cause.to_string()), "{keys:?}");
        }
        let header = "\nfn kani_i2_operation_identity() {\n";
        let (above, body) = proofs.split_once(header).unwrap();
        let state = ledger_row(ledger, "i2-operation-state").unwrap();
        let expect = state.split_once("\"mutant\"").unwrap().1;
        let message = expect
            .split_once("\"expect\": \"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let message_line = body
            .lines()
            .find(|l| l.contains(&format!("\"{message}\"")))
            .unwrap();
        let statement = identity.split_once("\"statement\": {").unwrap().1;
        let text = statement.split_once("\"text\": \"").unwrap().1;
        let first = text
            .split("\\n")
            .find(|l| !l.contains('"') && !l.trim().is_empty())
            .unwrap();
        let harness = "kani_i2_operation_identity";
        for (changed, cause) in [
            (
                body.replacen("kani::cover!(", "kani::cover_none!(", 1),
                format!("{harness}: the cover count"),
            ),
            (
                format!("    kani::assume(true);\n{body}"),
                format!("{harness}: the bounds text , unwind 75, 3 assumptions"),
            ),
            (
                body.replacen(message_line, &format!("{message_line}\n{message_line}"), 1),
                format!("i2-operation-state: the message in {harness}"),
            ),
            (
                body.replacen(first.trim(), &format!("{} // changed", first.trim()), 1),
                format!("i2-operation-identity: the fixed block in {harness}"),
            ),
        ] {
            let text = format!("{above}{header}{changed}");
            assert_eq!(
                harness_text_cause(&text, ledger, kani_i2),
                Err(cause.clone()),
                "{cause}"
            );
        }
    }

    #[test]
    fn the_helper_refuses_each_text_that_hides_or_doubles_a_proof_line() {
        let proofs = include_str!("../../tod-core/src/proofs.rs");
        let proof = concat!("#[kani", "::proof]");
        for lane in LANES {
            let Tool::Kani { harness, .. } = lane.tool else {
                continue;
            };
            assert!(enrolled_harness(proofs, harness).is_ok(), "{harness}");
            let start = format!("\nfn {harness}() {{\n");
            let (before, after) = proofs.split_once(&start).unwrap();
            let (above, below) = before.rsplit_once(&format!("\n{proof}")).unwrap();
            let shadow = format!("{proof}\nfn {harness}_shadow() {{\n}}");
            let appended = format!("{above}{below}{start}{after}\n{shadow}\n");
            let directly_above = format!("{above}\n{shadow}{below}{start}{after}");
            let commented = format!("{above}\n/*\n{proof}\n*/{below}{start}{after}");
            let doubled = format!("{above}\n{proof}\n{proof}{below}{start}{after}");
            let forbidden = format!("{above}\n{proof}\n#[should_panic]{below}{start}{after}");
            let configured = format!("{above}\n{proof}\n#[cfg(any())]{below}{start}{after}");
            let two_headers = format!("{before}{start}{after}\n{start}}}\n");
            let named = format!("{before}{start}{after}\n// {harness}\n");
            let none = format!("{harness}: 0 proof attributes");
            let twice = format!("{harness}: the name 2 times");
            for (text, refusals) in [
                (appended, vec![none.clone(), twice.clone()]),
                (directly_above, vec![none.clone(), twice.clone()]),
                (commented, vec![none]),
                (doubled, vec![format!("{harness}: 2 proof attributes")]),
                (
                    forbidden,
                    vec![format!("{harness}: the attribute #[should_panic]")],
                ),
                (
                    configured,
                    vec![format!("{harness}: the attribute #[cfg(any())]")],
                ),
                (two_headers, vec![format!("{harness}: 2 headers")]),
                (named, vec![twice]),
            ] {
                assert_eq!(
                    enrolled_harness(&text, harness).err(),
                    Some(refusals),
                    "{text}"
                );
            }
        }
        let empty = format!("{proof}\nfn h() {{\n}}\nfn later() {{\n    work();\n}}\n");
        assert_eq!(enrolled_harness(&empty, "h").unwrap().1, "");
        let open = format!("{proof}\nfn h() {{\n    work();");
        assert_eq!(
            enrolled_harness(&open, "h").err(),
            Some(vec!["h: no closing brace".to_string()])
        );
        let unwound =
            format!("{proof}\n#[kani::unwind(3)] #[cfg(any())]\nfn h() {{\n    work();\n}}\n");
        let (run, _) = enrolled_harness(&unwound, "h").unwrap();
        assert_eq!(run[1], "#[kani::unwind(3)] #[cfg(any())]");
        let one_blank = format!("{proof}\n\nfn h() {{\n    work();\n}}\n");
        assert!(enrolled_harness(&one_blank, "h").is_ok());
        let none = Some(vec!["h: 0 proof attributes".to_string()]);
        let two_blanks = format!("{proof}\n\n\nfn h() {{\n    work();\n}}\n");
        assert_eq!(enrolled_harness(&two_blanks, "h").err(), none);
        let commented = format!("{proof}\n// note\nfn h() {{\n    work();\n}}\n");
        assert_eq!(enrolled_harness(&commented, "h").err(), none);
        // A known limit, stated in the decision entry: a block comment that closes at the end of an unwind
        // line keeps the commented proof line in the run.
        let closed_on_unwind =
            format!("/*\n{proof}\n#[kani::unwind(3)] */\nfn h() {{\n    work();\n}}\n");
        assert!(enrolled_harness(&closed_on_unwind, "h").is_ok());
    }

    #[test]
    fn the_launcher_names_each_lane_for_its_rows() {
        let launcher = include_str!("../../../verification/judges/formal.sh");
        let arms = launcher.split_once("case \"$1\" in").unwrap().1;
        let arms = arms.split_once("esac").unwrap().0;
        for lane in LANES {
            for id in lane.rows {
                let arm = arms
                    .split(";;")
                    .find(|arm| {
                        arm.split(')')
                            .next()
                            .unwrap()
                            .split('|')
                            .any(|p| p.trim() == *id)
                    })
                    .unwrap_or_else(|| panic!("an arm for {id}"));
                assert!(
                    arm.trim_end().ends_with(&format!("lane={}", lane.name)),
                    "{id}: {arm}"
                );
            }
        }
    }

    fn holds_proof_attribute(text: &str) -> bool {
        text.contains(concat!("#[kani", "::proof"))
            || text
                .split("#[cfg_attr(kani,")
                .skip(1)
                .any(|rest| rest.trim_start_matches(' ').starts_with("kani::proof"))
    }

    #[test]
    fn only_conditional_proof_attributes_match_the_artifact_map() {
        assert!(!holds_proof_attribute(
            "#[cfg_attr(kani, allow(dead_code))]"
        ));
        for spaces in ["", " ", "   "] {
            let proof = format!("#[cfg_attr(kani,{spaces}kani::proof)]");
            assert!(holds_proof_attribute(&proof), "{proof}");
        }
        assert!(holds_proof_attribute(concat!("#[kani", "::proof]")));
    }

    #[test]
    fn no_file_of_the_runner_or_under_verification_holds_the_proof_attributes_text() {
        /// Each regular file under `dir`, by each entry's own file type: a plain directory is entered, a link
        /// is neither entered nor read.
        fn files(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    files(&entry.path(), found);
                } else if kind.is_file() {
                    found.push(entry.path());
                }
            }
        }
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = crate_dir.parent().and_then(Path::parent).unwrap();
        let (mut found, mut sources) = (Vec::new(), 0);
        for dir in [crate_dir, &root.join("verification"), &root.join(".cargo")] {
            files(dir, &mut found);
        }
        for path in &found {
            let text = String::from_utf8_lossy(&std::fs::read(path).unwrap()).into_owned();
            let shown = path.display();
            assert!(!holds_proof_attribute(&text), "{shown}");
            if path.starts_with(crate_dir) && path.extension().is_some_and(|e| e == "rs") {
                assert!(!text.contains(concat!("cfg(", "kani)")), "{shown}");
                sources += 1;
            }
        }
        assert!(sources >= 6 && found.contains(&root.join("verification/ledger.json")));
    }

    #[test]
    fn rule_1_comes_before_rule_2_and_both_before_any_probe() {
        let lane = &LANES[1];
        let nowhere = Path::new("/nonexistent-checkout");
        let unrun = |cause: &str| Verdict::Unrun(cause.to_string());
        let (verdict, run) = run_lane(lane, nowhere, &[]);
        assert_eq!(verdict, unrun("kani table: Cargo.toml unreadable"));
        assert!(run.is_none());
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let (verdict, _) = run_lane(lane, crate_dir, &[]);
        assert_eq!(
            verdict,
            unrun("kani table: crates/tod-core/Cargo.toml unreadable")
        );
        let root = crate_dir.parent().and_then(Path::parent).unwrap();
        let (verdict, run) = run_lane(lane, root, &[("kani", "0.68.0")]);
        assert_eq!(verdict, unrun("no pin for cbmc"));
        assert!(run.is_none());
        let pins = [("kani", "0.68.0"), ("cbmc", "6.11.0")];
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let name = format!("formal-no-manifest-{}-{nanos}", std::process::id());
        let empty = std::env::temp_dir().join(name);
        std::fs::create_dir(&empty).unwrap();
        for (dir, cause) in [
            (&*empty, "kani table: Cargo.toml unreadable"),
            (
                crate_dir,
                "kani table: crates/tod-core/Cargo.toml unreadable",
            ),
        ] {
            let (verdict, run) = run_lane(lane, dir, &pins);
            assert_eq!(verdict, unrun(cause), "{}", dir.display());
            assert!(run.is_none(), "{}", dir.display());
        }
        std::fs::remove_dir(&empty).unwrap();
    }

    /// The stand-in's log exposes an early `cargo` probe even when the verdict stays the same. The child
    /// process isolates the stand-in's `PATH` from other tests, and the stand-in stands beside the test binary
    /// in the target tree, where the build's own outputs stand.
    #[cfg(unix)]
    #[test]
    fn rules_1_and_2_start_no_cargo_process() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let beside = std::env::current_exe().unwrap();
        let name = format!("formal-rules-{}-{nanos}", std::process::id());
        let dir = beside.parent().unwrap().join(name);
        std::fs::create_dir(&dir).unwrap();
        let (stand_in, calls) = (dir.join("cargo"), dir.join("calls"));
        let script = "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$STAND_CALLS\"\n";
        std::fs::write(&stand_in, script).unwrap();
        std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
        let control = Command::new("cargo")
            .args(kani::PROBE)
            .env("PATH", &dir)
            .env("STAND_CALLS", &calls)
            .status();
        assert!(control.unwrap().success(), "the stand-in starts as cargo");
        let logged = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(logged, "kani --version\n", "the stand-in logs its call");
        std::fs::remove_file(&calls).unwrap();
        let name = "formal::tests::rule_1_comes_before_rule_2_and_both_before_any_probe";
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads", "1"])
            .env("PATH", &dir)
            .env("STAND_CALLS", &calls)
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success(), "{shown}");
        assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
        let log = std::fs::read_to_string(&calls);
        let unwritten = log.as_ref().err().map(std::io::Error::kind);
        assert_eq!(unwritten, Some(std::io::ErrorKind::NotFound), "{log:?}");
        std::fs::remove_file(&stand_in).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    /// A passing run of `kani-i3` with the probe's two lines ahead, and the unwinding warning of the pinned
    /// Kani with the byte 255 in place of the `I` of `WARNING`.
    fn i3_run() -> (String, Vec<u8>) {
        let pass = format!(
            "{PROBE} ** 7 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
             Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n"
        );
        let mut damaged = UNWINDING.to_vec();
        damaged[9] = 0xff;
        (pass, damaged)
    }

    const UNWINDING: &[u8] =
        b"**** WARNING: Use --unwinding-assertions to obtain sound verification results\n";

    #[test]
    fn a_run_stream_that_is_no_valid_utf8_reads_unrun_where_a_lossy_decode_would_pass() {
        let (lane, unrun) = (&LANES[1], |cause: &str| Verdict::Unrun(cause.to_string()));
        let read = |out: &[u8], err: &[u8]| {
            let (stdout, stderr) = (out.to_vec(), err.to_vec());
            read(
                lane,
                PINS,
                &Output {
                    status: Default::default(),
                    stdout,
                    stderr,
                },
            )
        };
        let (pass, damaged) = i3_run();
        let pass = pass.as_bytes();
        let unbroken: Vec<u8> = damaged.iter().copied().filter(|b| *b != 0xff).collect();
        assert!(unbroken.starts_with(b"**** WARNNG: "));
        assert_eq!(read(&[pass, &unbroken].concat(), b""), Verdict::Pass);
        assert_eq!(read(pass, &unbroken), Verdict::Pass);
        let warned = Verdict::Fail("unwinding checks off".to_string());
        assert_eq!(read(&[pass, UNWINDING].concat(), b""), warned);
        let out = [pass, &damaged].concat();
        let lossy = String::from_utf8_lossy(&out);
        assert_eq!(kani::verdict(7, Some(0), &lossy, ""), Verdict::Pass);
        let (on_out, on_err) = (
            unrun("command's standard output not UTF-8"),
            unrun("command's standard error not UTF-8"),
        );
        assert_eq!(read(&out, b""), on_out);
        assert_eq!(read(pass, &damaged), on_err);
        assert_eq!(read(&out, &damaged), on_out);
    }

    /// A failed check's detail that holds a byte 0 reads `UNRUN`, so the lane's line holds no NUL that a
    /// shell's capture of the line drops.
    #[cfg(unix)]
    #[test]
    fn a_run_stream_that_holds_a_nul_byte_reads_unrun_where_its_fail_detail_would_carry_the_byte() {
        use std::os::unix::process::ExitStatusExt;
        let (lane, unrun) = (&LANES[1], |cause: &str| Verdict::Unrun(cause.to_string()));
        let read_failed = |stdout: String, err: &str| {
            let (status, stderr) = (ExitStatusExt::from_raw(256), err.as_bytes().to_vec());
            read(
                lane,
                PINS,
                &Output {
                    status,
                    stdout: stdout.into_bytes(),
                    stderr,
                },
            )
        };
        let failed = |message: &str| {
            format!(
                "{PROBE}Failed Checks: \"{message}\"\nVERIFICATION:- FAILED\n\
                 Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n"
            )
        };
        let (message, held) = (
            "i3: settled wait refuses every move",
            "i3: settled wait\0 refuses every move",
        );
        let fail = Verdict::Fail(format!("\"{message}\""));
        assert_eq!(read_failed(failed(message), ""), fail);
        assert_eq!(
            read_failed(failed(message), "tool's standard error\n"),
            fail
        );
        let detail = kani::verdict(7, Some(1), &failed(held), "").text();
        assert_eq!(detail, format!("FAIL \"{held}\""));
        let on_out = unrun("command's standard output holds a NUL byte");
        assert_eq!(read_failed(failed(held), ""), on_out);
        let on_err = unrun("command's standard error holds a NUL byte");
        assert_eq!(
            read_failed(failed(message), "tool's\0 standard error\n"),
            on_err
        );
        assert_eq!(read_failed(failed(held), "\0"), on_out);
        let invalid = [failed(message).as_bytes(), b"\xff\0\n"].concat();
        let output = Output {
            status: ExitStatusExt::from_raw(256),
            stdout: invalid,
            stderr: vec![],
        };
        assert_eq!(read(lane, PINS, &output), on_out);
    }

    #[test]
    fn a_pin_whose_value_holds_a_nul_byte_is_no_pin_and_the_lane_line_holds_no_nul() {
        let held = pins("tools:\n  - kani 0.68\0.0\n  - cbmc 6.11.0\n");
        assert_eq!(held, [("cbmc", "6.11.0")]);
        let lane = &LANES[1];
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = crate_dir.parent().and_then(Path::parent).unwrap();
        let (verdict, run) = run_lane(lane, root, &held);
        assert_eq!(verdict, Verdict::Unrun("no pin for kani".to_string()));
        assert!(run.is_none());
        let line = prefix(lane, &held) + &verdict.text();
        assert!(!line.contains('\0'), "{line:?}");
        let end = "; 7 covers] kani unpinned cbmc 6.11.0: UNRUN no pin for kani";
        assert!(line.ends_with(end), "{line}");
        let cbmc = pins("tools:\n  - kani 0.68.0\n  - cbmc 6.11.0\0\n");
        assert_eq!(
            no_pin(lane.tools, &cbmc),
            Some("no pin for cbmc".to_string())
        );
        assert!(!prefix(lane, &cbmc).contains('\0'));
    }

    #[test]
    fn the_first_version_line_of_a_tool_decides_where_two_disagree() {
        let kani = "Kani Rust Verifier 0.68.0 (cargo plugin)";
        let off_kani = "Kani Rust Verifier 0.69.0 (cargo plugin)";
        assert_eq!(
            cause(Some(&format!("{kani}\nCBMC 6.11.0\nCBMC 6.12.0\n"))),
            None
        );
        assert_eq!(
            cause(Some(&format!("{kani}\nCBMC 6.12.0\nCBMC 6.11.0\n"))),
            Some("cbmc CBMC 6.12.0, pinned 6.11.0".to_string())
        );
        assert_eq!(
            cause(Some(&format!("{kani}\n{off_kani}\nCBMC 6.11.0\n"))),
            None
        );
        assert_eq!(
            cause(Some(&format!("{off_kani}\n{kani}\nCBMC 6.11.0\n"))),
            Some(format!("kani {off_kani}, pinned 0.68.0"))
        );
    }
}
