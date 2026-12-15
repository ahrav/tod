//! The runner `cargo xtask formal [--row <ledger row id> | --record | --line <lane>]`: one line a lane on
//! standard output, a captured tool run on standard error behind the line of a lane that ran its command and
//! did not pass, the subject list's and the digest record's lines behind the lane lines of a full run, and the
//! status of the enrollment specification's decision 10. `--line` is the launcher's form check of one line.

use std::io::Write;
use std::path::{Component, Path};
use std::process::{Command, Output};

use crate::digests;
use crate::kani;
use crate::lanes::{LANES, Lane, Tool};
use crate::model::{self, Scratch};

const USAGE: &str = "usage: cargo xtask formal [--row <ledger row id> | --record | --line <lane>]";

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
    /// `text` returns the lane's line suffix. It escapes each control character in a `FAIL` detail with
    /// `char::escape_debug` (`\t`, `\r`, `\n`, `\0`, else `\u{..}` with the code point in hexadecimal) and keeps
    /// every other character byte-for-byte, so the detail stays on one line and satisfies `line_form`'s
    /// character check.
    pub fn text(&self) -> String {
        match self {
            Verdict::Pass => "pass".to_string(),
            Verdict::Fail(detail) => {
                let mut text = String::from("FAIL ");
                for c in detail.chars() {
                    if c.is_control() {
                        text.extend(c.escape_debug());
                    } else {
                        text.push(c);
                    }
                }
                text
            }
            Verdict::Unrun(cause) => format!("UNRUN {cause}"),
        }
    }
}

/// What a command line asks: every lane with the records compared, one row's lane alone, every lane with the
/// digest record written behind a full pass, or the form check of one line of one lane, which runs no lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Full,
    Row,
    Record,
    Line,
}

/// `main` returns 2 before any lane where the root check, the command line or the scratch setup fails, and
/// otherwise the status that `run` returns. `--line <lane>` runs no lane: it ends 0 with the verdict word on
/// standard output where standard input is one line of the lane in the runner's form, whatever its verdict, so
/// its 0 does not say that the lane passed, and 2 for any other input or a failed write of the word.
pub fn main(args: &[String]) -> u8 {
    let (lanes, mode, root) = match root().and_then(|dir| select(args).map(|(l, m)| (l, m, dir))) {
        Ok(selected) => selected,
        Err(refusal) => {
            let _ = writeln!(std::io::stderr(), "{refusal}");
            return 2;
        }
    };
    let project = project(root);
    let pins = pins(&project);
    let pins = &pins;
    if mode == Mode::Line {
        return line_check(&lanes[0], pins);
    }
    let scratch = match Scratch::of(lanes, Scratch::name) {
        Ok(scratch) => scratch,
        Err(refusal) => {
            let _ = writeln!(std::io::stderr(), "{refusal}");
            return 2;
        }
    };
    // The closure owns the scratch directory, so `run` removes it behind the last lane, before the records.
    let (status, lines) = run(lanes, mode, root, pins, move |lane| {
        let (verdict, run) = match (&lane.tool, &scratch) {
            (Tool::Kani { .. }, _) => run_lane(lane, root, pins),
            (Tool::Model { states }, Some(scratch)) => {
                model::run(lane, root, pins, scratch, *states)
            }
            (Tool::Model { .. }, None) => (Verdict::Unrun("no scratch directory".into()), None),
        };
        // A closed standard output or standard error leaves the verdicts and the status as they are.
        let line = prefix(lane, pins) + &verdict.text();
        let _ = writeln!(std::io::stdout(), "{line}");
        if verdict != Verdict::Pass
            && let Some(run) = &run
        {
            let mut err = std::io::stderr().lock();
            let _ = err
                .write_all(&run.stdout)
                .and_then(|()| err.write_all(&run.stderr));
        }
        verdict
    });
    for line in &lines {
        let _ = writeln!(std::io::stdout(), "{line}");
    }
    status
}

/// `run` gives each lane to `lane`, drops `lane` behind the last, and returns the status and the records' lines.
/// `pins` are the project file's as read at the start. Full and record modes render the entries before the first
/// lane; full compares the record with them, and record renders again and writes where `write_cause` admits.
pub fn run(
    lanes: &[Lane],
    mode: Mode,
    root: &Path,
    pins: &[(&str, &str)],
    lane: impl FnMut(&Lane) -> Verdict,
) -> (u8, Vec<String>) {
    let records = matches!(mode, Mode::Full | Mode::Record);
    let before = records.then(|| digests::entries(pins, root));
    let verdicts: Vec<Verdict> = lanes.iter().map(lane).collect();
    let records = match (mode, before) {
        (Mode::Record, Some(before)) => {
            let after = digests::entries(&self::pins(&project(root)), root);
            digests::record(root, lanes, &verdicts, &before, &after)
        }
        (Mode::Full, Some(before)) => digests::compare(root, &before),
        (Mode::Full | Mode::Record | Mode::Row | Mode::Line, _) => {
            return (status(&verdicts, false, false), Vec::new());
        }
    };
    let status = status(&verdicts, records.stale, records.unwritten);
    (status, records.lines)
}

/// The pin file's text, read through the manifests' guard `plain`; empty, so no pin, where that read refuses
/// it. Every read of the pin file is a call of `project`: `main` makes one for every mode, and a `--record` run
/// makes a second behind its last lane, for the rendering the write compares.
pub fn project(root: &Path) -> String {
    plain(root, PROJECT).unwrap_or_default()
}

/// The most bytes `--line` reads from standard input; the launcher hands it at most 131,072, since its print of
/// a longer line ends 2 first.
const LINE_LIMIT: u64 = 1 << 20;

/// `--line <lane>`: reads standard input, after the command line's refusals, and prints the verdict word where
/// it is one line of `lane` in the runner's form, `line_form`, with status 0; else one line on standard error
/// that names the cause, and status 2, as for a failed write of the word.
fn line_check(lane: &Lane, pins: &[(&str, &str)]) -> u8 {
    let name = lane.name;
    let form = line_input(std::io::stdin().lock()).and_then(|input| {
        line_form(lane, pins, &input)
            .map_err(|cause| format!("no line of the lane {name} in the runner's form: {cause}"))
    });
    let refusal = match form {
        Ok(word) => match writeln!(std::io::stdout(), "{word}") {
            Ok(()) => return 0,
            Err(_) => format!("the verdict word of the lane {name} not written"),
        },
        Err(refusal) => refusal,
    };
    let _ = writeln!(std::io::stderr(), "formal: {refusal}");
    2
}

/// At most `LINE_LIMIT` bytes of `reader`, read to its end, or the cause that refuses them: an input over the
/// limit, which is never judged by a prefix, or a failed read.
fn line_input(reader: impl std::io::Read) -> Result<Vec<u8>, String> {
    let mut input = Vec::new();
    let read = std::io::Read::read_to_end(&mut reader.take(LINE_LIMIT + 1), &mut input);
    match read {
        Err(error) => Err(format!("standard input not read: {error}")),
        Ok(_) if input.len() as u64 > LINE_LIMIT => {
            Err(format!("standard input over {LINE_LIMIT} bytes"))
        }
        Ok(_) => Ok(input),
    }
}

/// The verdict word of `input` where it is exactly the lane's claim prefix, rendered from the table and the
/// pins, followed by `pass`, `FAIL`, `FAIL <detail>` or `UNRUN <cause>` with a non-empty cause, and one line
/// feed, with the input valid UTF-8 and no control character in the line; `pass` and `FAIL` only where each of
/// the lane's tools has a pin, since rule 2 reads `UNRUN` first. A bare `FAIL`, which `Verdict::text` never
/// renders, is taken as the launcher's fourth text took it. Any other bytes give the fixed text of the first
/// rule they break, which echoes none of them.
pub fn line_form(
    lane: &Lane,
    pins: &[(&str, &str)],
    input: &[u8],
) -> Result<&'static str, &'static str> {
    let text = std::str::from_utf8(input).map_err(|_| "not UTF-8")?;
    let line = text.strip_suffix('\n').ok_or("no final line feed")?;
    if line.contains(char::is_control) {
        return Err("a control character or a second line");
    }
    let verdict = line
        .strip_prefix(&prefix(lane, pins))
        .ok_or("another claim prefix")?;
    let word = match verdict.split_once(' ') {
        None if verdict == "pass" => "pass",
        None if verdict == "FAIL" => "FAIL",
        Some(("FAIL", _)) => "FAIL",
        Some(("UNRUN", cause)) if !cause.is_empty() => return Ok("UNRUN"),
        _ => return Err("another verdict"),
    };
    match no_pin(lane.tools, pins) {
        Some(_) => Err("pass or FAIL behind an unpinned tool"),
        None => Ok(word),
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
        [formal, flag, name] if formal == "formal" && flag == "--line" => {
            let lane = LANES.iter().find(|lane| lane.name == name);
            lane.map(|lane| (std::slice::from_ref(lane), Mode::Line))
                .ok_or_else(|| format!("formal: no lane named {}", name.escape_debug()))
        }
        _ => Err(USAGE.to_string()),
    }
}

/// 1 where a lane is `FAIL` or a record line is `stale`, else 2 where a lane is `UNRUN` or the record is
/// `unwritten`, else 0.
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

/// The text of `path`, a relative path of plain components, below the canonical `root` where it is a readable
/// UTF-8 regular file reached by a symlink-free path; the manifests and the pin file are read through it.
pub fn plain(root: &Path, path: &str) -> Option<String> {
    let relative = Path::new(path)
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    let file = root.canonicalize().ok()?.join(path);
    let plain = relative && file.canonicalize().ok()? == file && file.metadata().ok()?.is_file();
    plain.then(|| std::fs::read_to_string(&file).ok()).flatten()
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
/// into a name and a version; a version that is empty or not `digests::plain` (printable ASCII with no quote
/// and no backslash) gives no pin, so a lane's line holds no control character from the pin file. A name that
/// two entries hold gives no pin, whatever their versions, so no entry stands in for another.
pub fn pins(project: &str) -> Vec<(&str, &str)> {
    let entries: Vec<&str> = project
        .lines()
        .skip_while(|line| *line != "tools:")
        .skip(1)
        .map_while(|line| line.strip_prefix("  - "))
        .collect();
    fn name(entry: &str) -> &str {
        entry.split_once(' ').map_or(entry, |(name, _)| name)
    }
    let once = |entry: &str| entries.iter().filter(|e| name(e) == name(entry)).count() == 1;
    entries
        .iter()
        .copied()
        .filter(|entry| once(entry))
        .filter_map(|pin| pin.split_once(' '))
        .filter(|(_, version)| !version.is_empty() && digests::plain(version))
        .collect()
}

/// `pin` returns the version of the first pin line that names `tool`.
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

/// The stream whose version lines rules 3 and 4 read: the probe's standard output, or a run's own.
#[derive(Clone, Copy)]
enum Place {
    Probe,
    Run,
}

/// Rules 3 and 4 over the version lines of `probe`, the standard output of `place`, which is `None` where the
/// probe did not start or ended nonzero and then reads as a stream with no version line. A missing line reads `<tool> absent` in the probe and `<tool> absent from the command's standard output` in a
/// run, since only the worker's setup was measured to print the version lines at a harness run's head. A tool
/// with no pin reads `no pin for <tool>`, which rule 2 decides first on every lane.
fn probe_cause(
    tools: &[&str],
    pins: &[(&str, &str)],
    probe: Option<&str>,
    place: Place,
) -> Option<String> {
    let version_line = |tool: &str| {
        let start = kani::version_line_start(tool)?;
        probe?.lines().find(|line| line.starts_with(start))
    };
    if let Some(tool) = tools.iter().find(|tool| version_line(tool).is_none()) {
        return Some(match place {
            Place::Probe => format!("{tool} absent"),
            Place::Run => format!("{tool} absent from the command's standard output"),
        });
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

/// `run_lane` returns the captured Kani output alongside its verdict.
fn run_lane(lane: &Lane, root: &Path, pins: &[(&str, &str)]) -> (Verdict, Option<Output>) {
    let Tool::Kani {
        harness, covers, ..
    } = lane.tool
    else {
        return (Verdict::Unrun("no Kani lane".into()), None);
    };
    if let Some(cause) = kani::table(root).or_else(|| no_pin(lane.tools, pins)) {
        return (Verdict::Unrun(cause), None);
    }
    let probe = cargo(root, &kani::PROBE).filter(|run| run.status.success());
    let probe = probe
        .as_ref()
        .map(|run| text(&run.stdout, "probe's standard output"));
    let rules_3_and_4 = |probe| probe_cause(lane.tools, pins, probe, Place::Probe);
    if let Some(cause) = probe.transpose().map_or_else(Some, rules_3_and_4) {
        return (Verdict::Unrun(cause), None);
    }
    let Some(run) = cargo(root, &kani::command(harness)) else {
        return (kani::verdict(covers, None, "", ""), None);
    };
    (read(lane, pins, &run), Some(run))
}

/// When `kani::verdict` yields a pass or failure, `read` checks the same run's standard output with
/// `probe_cause`. A reported cause takes precedence over the Kani verdict.
pub fn read(lane: &Lane, pins: &[(&str, &str)], run: &Output) -> Verdict {
    let Tool::Kani { covers, .. } = lane.tool else {
        return Verdict::Unrun("no Kani lane".into());
    };
    let judge = |out: &str, err: &str| kani::verdict(covers, run.status.code(), out, err);
    decide(run, judge, |out| {
        probe_cause(lane.tools, pins, Some(out), Place::Run)
    })
}

/// `decide` calls `judge` only when both streams decode successfully. If both fail to decode, `decide`
/// returns the standard output error as `Verdict::Unrun`. If `judge` returns a pass or failure and
/// `version(out)` returns `Some(cause)`, `decide` returns `Verdict::Unrun(cause)`.
pub fn decide(
    run: &Output,
    judge: impl FnOnce(&str, &str) -> Verdict,
    version: impl FnOnce(&str) -> Option<String>,
) -> Verdict {
    let out = text(&run.stdout, "command's standard output");
    let err = text(&run.stderr, "command's standard error");
    match (out, err) {
        (Ok(out), Ok(err)) => match judge(out, err) {
            Verdict::Unrun(cause) => Verdict::Unrun(cause),
            decided => version(out).map_or(decided, Verdict::Unrun),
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
    use std::path::PathBuf;

    const PINS: &[(&str, &str)] = &[
        ("kani", "0.68.0"),
        ("cbmc", "6.11.0"),
        ("quint", "0.35.0"),
        ("apalache", "0.63.0"),
    ];
    const PROBE: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0\n";

    fn cause(probe: Option<&str>) -> Option<String> {
        probe_cause(&["kani", "cbmc"], PINS, probe, Place::Probe)
    }

    fn line_word(lane: &Lane, pins: &[(&str, &str)], input: &[u8]) -> Option<&'static str> {
        line_form(lane, pins, input).ok()
    }

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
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
                format!("{prefix}FAIL x\ty\n"),
                format!("{prefix}FAIL x\u{85}y\n"),
                format!(" {prefix}pass\n"),
                format!("{}pass\n", super::prefix(other, PINS)),
                format!("{off_pin}pass\n"),
            ] {
                assert_eq!(line_word(lane, PINS, bad.as_bytes()), None, "{bad:?}");
            }
            let invalid = [prefix.as_bytes(), b"FAIL \xff\n"].concat();
            assert_eq!(line_word(lane, PINS, &invalid), None);
            // Each refusal names the first rule its bytes break, in a fixed text.
            for (input, cause) in [
                (invalid, "not UTF-8"),
                (format!("{prefix}pass").into_bytes(), "no final line feed"),
                (
                    format!("{prefix}FAIL x\ty\n").into_bytes(),
                    "a control character or a second line",
                ),
                (
                    format!("{prefix}pass\n\n").into_bytes(),
                    "a control character or a second line",
                ),
                (
                    format!("{off_pin}pass\n").into_bytes(),
                    "another claim prefix",
                ),
                (format!("{prefix}passed\n").into_bytes(), "another verdict"),
            ] {
                assert_eq!(line_form(lane, PINS, &input), Err(cause), "{input:?}");
            }
        }
        assert_eq!(
            select(&words(&["formal", "--line"])).err(),
            Some(USAGE.to_string())
        );
        for lane in LANES {
            let (lanes, mode) = select(&words(&["formal", "--line", lane.name])).unwrap();
            assert_eq!(
                lanes.iter().map(|l| l.name).collect::<Vec<_>>(),
                [lane.name]
            );
            assert_eq!(mode, Mode::Line);
        }
        for (name, shown) in [
            ("kani-i9\nformal: x", "kani-i9\\nformal: x"),
            ("i3-wait-settles-once", "i3-wait-settles-once"),
            ("", ""),
        ] {
            let refusal = select(&words(&["formal", "--line", name])).err();
            assert_eq!(refusal, Some(format!("formal: no lane named {shown}")));
        }
    }

    #[test]
    fn the_line_check_takes_each_line_the_runner_renders_and_no_pass_or_fail_behind_an_unpinned_tool()
     {
        for lane in LANES {
            let rendered = |pins: &[(&str, &str)], verdict: &Verdict| {
                let line = prefix(lane, pins) + &verdict.text() + "\n";
                (line_word(lane, pins, line.as_bytes()), line)
            };
            for (verdict, word) in [
                (Verdict::Pass, Some("pass")),
                (Verdict::Fail(String::new()), Some("FAIL")),
                (Verdict::Fail("\"a\"; \"b\"".into()), Some("FAIL")),
                (Verdict::Unrun("kani absent".into()), Some("UNRUN")),
                (Verdict::Fail("\"a\tb\"".into()), Some("FAIL")),
                (Verdict::Fail("\"a\rb\"".into()), Some("FAIL")),
                (Verdict::Fail("\"a\u{1b}b\"".into()), Some("FAIL")),
                (Verdict::Fail("\"a\u{85}b\"".into()), Some("FAIL")),
            ] {
                let (found, line) = rendered(PINS, &verdict);
                assert_eq!(found, word, "{line:?}");
            }
            let unpinned = lane.tools[1];
            let partial: Vec<_> = PINS.iter().copied().filter(|p| p.0 != unpinned).collect();
            let first: Vec<_> = PINS
                .iter()
                .copied()
                .filter(|p| p.0 != lane.tools[0])
                .collect();
            for pins in [&[][..], &partial, &first] {
                let unrun = Verdict::Unrun(no_pin(lane.tools, pins).unwrap());
                assert_eq!(rendered(pins, &unrun).0, Some("UNRUN"), "{pins:?}");
                for verdict in [Verdict::Pass, Verdict::Fail("\"a\"".into())] {
                    let (found, line) = rendered(pins, &verdict);
                    assert_eq!(found, None, "{line:?}");
                }
                let bare = prefix(lane, pins) + "FAIL\n";
                let unpinned = Err("pass or FAIL behind an unpinned tool");
                assert_eq!(line_form(lane, pins, bare.as_bytes()), unpinned, "{bare:?}");
            }
            let own: Vec<_> = PINS
                .iter()
                .copied()
                .filter(|p| lane.tools.contains(&p.0))
                .collect();
            assert_eq!(
                rendered(&own, &Verdict::Pass).0,
                Some("pass"),
                "{}",
                lane.name
            );
            let tabbed: Vec<_> = own
                .iter()
                .map(|(t, v)| (*t, if *t == unpinned { "6.11.0\t" } else { *v }))
                .collect();
            assert_eq!(rendered(&tabbed, &Verdict::Pass).0, None, "{}", lane.name);
        }
    }

    /// `Verdict::text` escapes each control character of a `FAIL` detail in the language's debug form and keeps
    /// every other character byte-for-byte, including backslashes and quotes. `line_form` returns `FAIL` for
    /// each rendered line. The `pass` and `UNRUN` texts keep their bytes.
    #[test]
    fn a_fail_detail_renders_each_control_character_escaped_and_every_other_character_as_it_stands()
    {
        let lane = &LANES[1];
        let form = |text: &str| {
            let line = prefix(lane, PINS) + text + "\n";
            line_form(lane, PINS, line.as_bytes())
        };
        let controls = [
            ('\t', "\\t"),
            ('\r', "\\r"),
            ('\u{1b}', "\\u{1b}"),
            ('\u{85}', "\\u{85}"),
            ('\n', "\\n"),
            ('\0', "\\0"),
            ('\u{1}', "\\u{1}"),
            ('\u{7f}', "\\u{7f}"),
            ('\u{9f}', "\\u{9f}"),
        ];
        let rendered = |control: char| Verdict::Fail(format!("\"a{control}b\"; \"c\"")).text();
        let refused: Vec<char> = controls
            .iter()
            .map(|(control, _)| *control)
            .filter(|control| form(&rendered(*control)) != Ok("FAIL"))
            .collect();
        assert_eq!(refused, Vec::<char>::new(), "rendered lines out of form");
        for (control, escaped) in controls {
            let text = format!("FAIL \"a{escaped}b\"; \"c\"");
            assert_eq!(rendered(control), text, "{control:?}");
        }
        let every: String = (char::MIN..=char::MAX).collect();
        let text = Verdict::Fail(every.clone()).text();
        assert!(!text.contains(char::is_control));
        assert_eq!(form(&text), Ok("FAIL"));
        let plain: String = every.chars().filter(|c| !c.is_control()).collect();
        assert_eq!(every.chars().count() - plain.chars().count(), 65);
        assert_eq!(Verdict::Fail(plain.clone()).text(), format!("FAIL {plain}"));
        for detail in [
            "",
            "\"a\"; \"b\"",
            "a\\tb \\ 'c' \"\"d\"\" \u{e9}\u{2028}\u{202e}",
            "covers 6 of 7, pinned 7",
        ] {
            let text = Verdict::Fail(detail.to_string()).text();
            assert_eq!(text, format!("FAIL {detail}"), "{detail:?}");
        }
        assert_eq!(Verdict::Pass.text(), "pass");
        assert_eq!(Verdict::Unrun("a\tb".into()).text(), "UNRUN a\tb");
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
        let cbmc = probe_cause(&["kani", "cbmc"], &only_kani, Some(PROBE), Place::Probe);
        assert_eq!(cbmc, Some("no pin for cbmc".to_string()));
        let run = probe_cause(
            &["kani", "cbmc"],
            PINS,
            Some("Kani Rust Verifier 0.68.0\n"),
            Place::Run,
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
        }
        for (id, shown) in [
            ("a\nformal: kani-i3 x: pass", "a\\nformal: kani-i3 x: pass"),
            ("a\rb", "a\\rb"),
            ("q\"b\\c", "q\\\"b\\\\c"),
        ] {
            let refusal = select(&words(&["formal", "--row", id])).err().unwrap();
            assert_eq!(refusal, format!("formal: no lane judges the row {shown}"));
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
    /// reader of one row reads no other. Each row holds exactly one `kind` line, which the caller's filters read,
    /// and no two rows share an id.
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
        let rows: Vec<(&str, &str)> = fragments.into_iter().map(row).collect();
        for (n, (id, _)) in rows.iter().enumerate() {
            assert!(
                rows[..n].iter().all(|(other, _)| other != id),
                "the row id {id} twice"
            );
        }
        rows
    }

    /// A row of another kind under a harness row's id is refused by the reader, which would give the first.
    #[test]
    #[should_panic(expected = "the row id i6-fencing twice")]
    fn the_ledger_reader_refuses_two_rows_with_one_id() {
        let ledger = include_str!("../../../verification/ledger.json");
        let doubled = ledger.replacen("\"id\": \"model-code-link\"", "\"id\": \"i6-fencing\"", 1);
        assert_ne!(doubled, ledger);
        ledger_rows(&doubled);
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
        for (kind, model) in [("harness", false), ("model", true)] {
            let line = format!("\n   \"kind\": \"{kind}\"");
            let of_kind = rows.iter().filter(|(_, text)| text.contains(&line));
            let mut ids: Vec<&str> = of_kind.map(|(id, _)| *id).collect();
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
                let expect = witness_expect(text, id);
                let sentence = format!("{covers} of {covers} cover properties satisfied");
                assert_eq!(expect, Ok(sentence), "{id}");
            }
        }
        // The witness's `expect` is its own member, read whole: a second one, or a longer value, is refused.
        let id = "i3-wait-settles-once";
        let text = ledger_row(ledger, id).unwrap();
        let witness = object(text, id, "witness").unwrap();
        let line = &witness[witness.find("\n    \"expect\": \"").unwrap()..];
        let doubled = text.replacen(witness, &format!("{witness},{line}"), 1);
        assert_eq!(
            witness_expect(&doubled, id),
            Err(format!("{id}: 2 expect members"))
        );
        let longer = text.replacen(
            "7 of 7 cover properties satisfied\"",
            "7 of 7 cover properties satisfied, or\"",
            1,
        );
        assert_ne!(
            witness_expect(&longer, id),
            Ok("7 of 7 cover properties satisfied".to_string())
        );
    }

    /// The whole string value of the row's `witness.expect`, read through `object` and `member`.
    fn witness_expect(row: &str, id: &str) -> Result<String, String> {
        let expect = member(object(row, id, "witness")?, id, "expect")?;
        let value = expect
            .strip_suffix('"')
            .filter(|value| !value.contains('"'));
        value
            .map(str::to_string)
            .ok_or_else(|| format!("{id}: an expect with another end"))
    }

    /// Finds the function `harness` in `proofs`, read as text, and gives its attribute run and body, or the
    /// refusals it found. The attribute run is the consecutive lines that start with `#[` above the header line
    /// `fn <harness>() {`. The scan skips one blank line between the run and the header and stops at a second
    /// blank line or at a comment line; a line that starts with `#` after its indent and stands between the
    /// previous item's closing line `}` and the header outside the run is refused. The body is a
    /// textual slice that ends at the first `\n}\n` after the header line, or at once where the header line is
    /// followed directly by a closing-brace line (an empty body). The helper requires one header, exactly one
    /// proof attribute in the run, at most one run line that is exactly `#[kani::unwind(<n>)]` for digits `n`,
    /// and the name once in `proofs`. It refuses any other run line whole, such as a configuration, a comment's
    /// end or text behind an unwind attribute on its line; a proof line that a block comment or a moved line
    /// keeps out of the run leaves the run with no proof attribute, which is refused. A whole item hidden inside
    /// a block comment or behind a disabled configuration passes the helper;
    /// at run time the prover's filter then matches no harness, which rule 6 reads as an incomplete run, unless
    /// another proof's qualified path holds the name.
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
        let lines: Vec<&str> = before.lines().collect();
        let gap = &lines[lines
            .iter()
            .rposition(|line| *line == "}")
            .map_or(0, |n| n + 1)..];
        let hashes = gap
            .iter()
            .filter(|line| line.trim_start().starts_with('#'))
            .count();
        let proof = concat!("#[kani", "::proof]");
        let mut refusals = Vec::new();
        if hashes != run.len() {
            let outside = hashes - run.len();
            refusals.push(format!(
                "{harness}: {outside} attribute lines outside the run"
            ));
        }
        for line in &run {
            if *line != proof && unwind_of(line).is_none() {
                refusals.push(format!("{harness}: the attribute {line}"));
            }
        }
        let proofs_in_run = run.iter().filter(|line| **line == proof).count();
        if proofs_in_run != 1 {
            refusals.push(format!("{harness}: {proofs_in_run} proof attributes"));
        }
        let unwinds = run.iter().filter_map(|line| unwind_of(line)).count();
        if unwinds > 1 {
            refusals.push(format!("{harness}: {unwinds} unwind attributes"));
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

    fn unwind_of(line: &str) -> Option<&str> {
        let n = line.strip_prefix("#[kani::unwind(")?.strip_suffix(")]")?;
        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
    }

    /// Locates the members of `key` in `row` by the opening `\n   "<key>": {` and the next closing `\n   }`,
    /// the indent of a row's own objects, so a reader of one object reads no sibling. `Err` where the opening
    /// occurs no time or more than once, or the object has no closing line.
    fn object<'a>(row: &'a str, id: &str, key: &str) -> Result<&'a str, String> {
        let header = format!("\n   \"{key}\": {{");
        match row.matches(&header).count() {
            0 => Err(format!("{id}: no {key}")),
            1 => {
                let members = row.split_once(&header).unwrap().1;
                let members = members.split_once("\n   }").map(|(members, _)| members);
                members.ok_or_else(|| format!("{id}: an open {key}"))
            }
            n => Err(format!("{id}: {n} {key} objects")),
        }
    }

    /// Locates the text of the member `name` in `members` by its opening `\n    "<name>": "`, to the end of
    /// `members`. `Err` where the opening occurs no time or more than once.
    fn member<'a>(members: &'a str, id: &str, name: &str) -> Result<&'a str, String> {
        let line = format!("\n    \"{name}\": \"");
        match members.matches(&line).count() {
            0 => Err(format!("{id}: no {name}")),
            1 => Ok(members.split_once(&line).unwrap().1),
            n => Err(format!("{id}: {n} {name} members")),
        }
    }

    /// The source oracle of one Kani lane: its harness in `proofs`, read as text by `enrolled_harness`, held to
    /// the lane and to its ledger rows, each row's text bounded to the row and each field to its own object. It
    /// checks the cover count, the unwind setting of the run's unwind line, the number of assumptions, each
    /// row's mutant message as the quoted message, once in the body, and each row's fixed statement block once,
    /// line by line with the lines trimmed. Its counts read the spellings `kani::cover!(` and `kani::assume(`;
    /// a `cover` or an `assume` in the body that stands apart from such a spelling, in a parenthesized callee,
    /// behind a comment or in a string, is refused, and an alias or a macro that expands to either is unread.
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
        if body.matches("cover").count() != body.matches("kani::cover!(").count()
            || body.matches("assume").count() != body.matches("kani::assume(").count()
        {
            return Err(format!("{harness}: a cover or an assumption spelled apart"));
        }
        let unwind = run.iter().find_map(|line| unwind_of(line));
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
            let expect = member(object(row, id, "mutant")?, id, "expect")?;
            let message = format!("\"{}\"", expect.split('"').next().unwrap());
            if body.matches(&message).count() != 1 {
                return Err(format!("{id}: the message in {harness}"));
            }
            let text = member(object(row, id, "statement")?, id, "text")?;
            let (mut json, mut block) = (text.chars(), String::new());
            loop {
                match json.next().ok_or_else(|| format!("{id}: an open text"))? {
                    '"' => break,
                    '\\' => block.push(match json.next() {
                        Some('n') => '\n',
                        Some(escaped @ ('"' | '\\' | '/')) => escaped,
                        _ => return Err(format!("{id}: an escape the ledger does not use")),
                    }),
                    plain => block.push(plain),
                }
            }
            if block.trim().is_empty() {
                return Err(format!("{id}: an empty text"));
            }
            let fixed: Vec<&str> = block.lines().map(str::trim).collect();
            let places = held.windows(fixed.len()).filter(|lines| *lines == fixed);
            if places.count() != 1 {
                return Err(format!("{id}: the fixed block in {harness}"));
            }
        }
        Ok(())
    }

    /// The source oracle holds at the head, and each of its checks refuses its own change.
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
        // The row's text is bounded to the row and each field to its object: a ledger whose identity row has
        // its statement, or its statement and its mutant, under another key, or a field that moved to a later
        // sibling, fails on that row, where a reader of the ledger's or the row's tail would read another text.
        let (kani_i2, id) = (&LANES[0], "i2-operation-identity");
        let identity = ledger_row(ledger, id).unwrap();
        let in_row = |changed: &str| {
            assert_ne!(changed, identity);
            harness_text_cause(proofs, &ledger.replacen(identity, changed, 1), kani_i2)
        };
        let renamed = |keys: &[&str]| {
            let mut changed = identity.to_string();
            for key in keys {
                let header = format!("\n   \"{key}\": {{");
                assert_eq!(changed.matches(&header).count(), 1, "{key}");
                changed = changed.replacen(&header, &format!("\n   \"{key}_cut\": {{"), 1);
            }
            changed
        };
        let no = |what: &str| Err(format!("{id}: {what}"));
        assert_eq!(in_row(&renamed(&["statement"])), no("no statement"));
        assert_eq!(in_row(&renamed(&["statement", "mutant"])), no("no mutant"));
        let (mutant, statement) = (
            object(identity, id, "mutant"),
            object(identity, id, "statement"),
        );
        let (mutant, statement) = (mutant.unwrap(), statement.unwrap());
        // The member moves under another name, and its line stands in a later sibling object.
        let moved = |members: &str, line: &str, renamed: &str, before: &str| {
            let tail = &members[members.find(line).unwrap()..];
            let later = format!("\n   \"later\": {{{tail}\n   }},\n   \"{before}\":");
            let changed = identity.replacen(&format!("\n   \"{before}\":"), &later, 1);
            changed.replacen(members, &members.replacen(line, renamed, 1), 1)
        };
        let (expect, text) = ("\n    \"expect\": \"", "\n    \"text\": \"");
        let away = moved(mutant, expect, "\n    \"outcome\": \"", "oracle");
        assert_eq!(in_row(&away), no("no expect"));
        let away = moved(statement, text, "\n    \"body\": \"", "judge");
        assert_eq!(in_row(&away), no("no text"));
        let doubled = |key: &str, members: &str| {
            let header = format!("\n   \"{key}\": {{");
            identity.replacen(&header, &format!("{header}{members}\n   }},{header}"), 1)
        };
        assert_eq!(in_row(&doubled("mutant", mutant)), no("2 mutant objects"));
        assert_eq!(
            in_row(&doubled("statement", statement)),
            no("2 statement objects")
        );
        let empty = format!(
            "{}\"",
            &statement[..statement.find(text).unwrap() + text.len()]
        );
        assert_eq!(
            in_row(&identity.replacen(statement, &empty, 1)),
            no("an empty text")
        );
        let twice = |members: &str, line: &str| {
            let tail = &members[members.find(line).unwrap()..];
            identity.replacen(members, &format!("{members},{tail}"), 1)
        };
        assert_eq!(in_row(&twice(mutant, expect)), no("2 expect members"));
        assert_eq!(in_row(&twice(statement, text)), no("2 text members"));
        let tab = statement.replacen("let [", "le\\t [", 1);
        let escaped = no("an escape the ledger does not use");
        assert_eq!(in_row(&identity.replacen(statement, &tab, 1)), escaped);
        let lost = mutant.replacen("i2: distinct", "i2: lost", 1);
        let missing = no("the message in kani_i2_operation_identity");
        assert_eq!(in_row(&identity.replacen(mutant, &lost, 1)), missing);
        let header = "\nfn kani_i2_operation_identity() {\n";
        let (above, body) = proofs.split_once(header).unwrap();
        let state = ledger_row(ledger, "i2-operation-state").unwrap();
        let state_mutant = object(state, "i2-operation-state", "mutant").unwrap();
        let expect = member(state_mutant, "i2-operation-state", "expect").unwrap();
        let message = expect.split('"').next().unwrap();
        let message_line = body
            .lines()
            .find(|l| l.contains(&format!("\"{message}\"")))
            .unwrap();
        let first = member(statement, id, "text")
            .unwrap()
            .split("\\n")
            .find(|l| !l.contains('"') && !l.trim().is_empty())
            .unwrap();
        let harness = "kani_i2_operation_identity";
        let one_line = format!("    assert!(true, \"{message}\");\n");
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
                format!("{one_line}{body}"),
                format!("i2-operation-state: the message in {harness}"),
            ),
            (
                body.replacen(first.trim(), &format!("{} // changed", first.trim()), 1),
                format!("i2-operation-identity: the fixed block in {harness}"),
            ),
            (
                format!("    (kani::assume)(true);\n{body}"),
                format!("{harness}: a cover or an assumption spelled apart"),
            ),
            (
                format!("    kani::assume // note\n    (true);\n{body}"),
                format!("{harness}: a cover or an assumption spelled apart"),
            ),
            (
                format!("    kani::cover !(true, \"i2: x\");\n{body}"),
                format!("{harness}: a cover or an assumption spelled apart"),
            ),
        ] {
            let text = format!("{above}{header}{changed}");
            assert_eq!(
                harness_text_cause(&text, ledger, kani_i2),
                Err(cause.clone()),
                "{cause}"
            );
        }
        let unwind = "\n#[kani::unwind(75)]";
        assert_eq!(above.matches(unwind).count(), 1);
        let unwound = above.replacen(unwind, "\n#[kani::unwind(76)]", 1);
        let text = format!("{unwound}{header}{body}");
        let bounds = format!("{harness}: the bounds text , unwind 76, 2 assumptions");
        assert_eq!(harness_text_cause(&text, ledger, kani_i2), Err(bounds));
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
            let outside = format!("{harness}: 1 attribute lines outside the run");
            for (text, refusals) in [
                (appended, vec![none.clone(), twice.clone()]),
                (directly_above, vec![none.clone(), twice.clone()]),
                (commented, vec![outside, none]),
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
        let unwound = format!("{proof}\n#[kani::unwind(3)]\nfn h() {{\n    work();\n}}\n");
        let (run, _) = enrolled_harness(&unwound, "h").unwrap();
        assert_eq!(run[1], "#[kani::unwind(3)]");
        for line in [
            "#[kani::unwind(3)] #[cfg(any())]",
            "#[kani::unwind(75)] */",
            "#[kani::unwind(75)] // note",
            "#[kani::unwind()]",
            "#[kani::unwind(x)]",
            "#[kani::unwind(3 )]",
        ] {
            let text = format!("{proof}\n{line}\nfn h() {{\n    work();\n}}\n");
            let refusal = Some(vec![format!("h: the attribute {line}")]);
            assert_eq!(enrolled_harness(&text, "h").err(), refusal, "{line}");
        }
        let twice = format!("{proof}\n#[kani::unwind(3)]\n#[kani::unwind(3)]\nfn h() {{\n}}\n");
        let unwinds = Some(vec!["h: 2 unwind attributes".to_string()]);
        assert_eq!(enrolled_harness(&twice, "h").err(), unwinds);
        let one_blank = format!("{proof}\n\nfn h() {{\n    work();\n}}\n");
        assert!(enrolled_harness(&one_blank, "h").is_ok());
        let outside = |n: usize| format!("h: {n} attribute lines outside the run");
        let none = Some(vec![outside(1), "h: 0 proof attributes".to_string()]);
        let two_blanks = format!("{proof}\n\n\nfn h() {{\n    work();\n}}\n");
        assert_eq!(enrolled_harness(&two_blanks, "h").err(), none);
        let commented = format!("{proof}\n// note\nfn h() {{\n    work();\n}}\n");
        assert_eq!(enrolled_harness(&commented, "h").err(), none);
        // An attribute above a comment line, above two blank lines or behind an indent stands outside the run
        // and is refused, beside a proof attribute in the run; the attributes of an item above do not count.
        for (above_run, n) in [
            ("#[kani::unwind(3)]\n// note\n", 1),
            ("#[kani::unwind(3)]\n\n\n", 1),
            ("    #[kani::solver(cadical)]\n", 1),
            ("#[kani::solver(cadical)]\n#[cfg(any())]\n/// a\n", 2),
        ] {
            let text = format!("{above_run}{proof}\nfn h() {{\n    work();\n}}\n");
            let refusal = Some(vec![outside(n)]);
            assert_eq!(enrolled_harness(&text, "h").err(), refusal, "{above_run:?}");
        }
        let below_item =
            format!("{proof}\n#[kani::unwind(3)]\nfn g() {{\n}}\n{proof}\nfn h() {{\n}}\n");
        assert!(enrolled_harness(&below_item, "h").is_ok());
        // A block comment that closes at the end of an unwind line leaves that line out of the exact form.
        let closed_on_unwind =
            format!("/*\n{proof}\n#[kani::unwind(75)] */\nfn h() {{\n    work();\n}}\n");
        let refusal = Some(vec!["h: the attribute #[kani::unwind(75)] */".to_string()]);
        assert_eq!(enrolled_harness(&closed_on_unwind, "h").err(), refusal);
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

    /// Lists each regular file under `dir` by each entry's own file type: the walk enters a plain directory,
    /// lists a regular file and ends at any other entry, a link or a special file, with that entry's path,
    /// unfollowed; `dir` itself must be a plain directory, and a link there ends the walk with its path. The
    /// walk reads a tree that no other process changes while it runs.
    fn regular_files(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), PathBuf> {
        if !std::fs::symlink_metadata(dir).unwrap().is_dir() {
            return Err(dir.to_path_buf());
        }
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                regular_files(&entry.path(), found)?;
            } else if kind.is_file() {
                found.push(entry.path());
            } else {
                return Err(entry.path());
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_artifact_walk_lists_regular_files_and_ends_at_a_link_with_its_path() {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("formal-walk-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let (sub, file, link) = (dir.join("sub"), dir.join("sub/a.rs"), dir.join("sub/link"));
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(&file, "").unwrap();
        let mut found = Vec::new();
        assert_eq!(regular_files(&dir, &mut found), Ok(()));
        assert_eq!(found, std::slice::from_ref(&file));
        std::os::unix::fs::symlink(&sub, &link).unwrap();
        assert_eq!(regular_files(&dir, &mut Vec::new()), Err(link.clone()));
        let mut behind = Vec::new();
        assert_eq!(regular_files(&link, &mut behind), Err(link.clone()));
        assert!(behind.is_empty());
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::remove_dir(&sub).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn no_file_of_the_runner_or_under_verification_holds_the_proof_attributes_text() {
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = crate_dir.parent().and_then(Path::parent).unwrap();
        let (mut found, mut sources) = (Vec::new(), 0);
        for dir in [crate_dir, &root.join("verification"), &root.join(".cargo")] {
            let walked = regular_files(dir, &mut found);
            walked.unwrap_or_else(|path| {
                panic!("{} is no directory or regular file", path.display())
            });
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
        let detail = kani::verdict(7, Some(1), &failed(held), "");
        assert_eq!(detail, Verdict::Fail(format!("\"{held}\"")));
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
        // A version that is not plain is no pin either, so a claim prefix never holds such a character.
        for odd in [
            "0.68\u{1b}.0",
            "0.68\".0",
            "0.68\\.0",
            "0.68\t.0",
            "0.68.\u{e9}",
            "0.68\u{202e}",
        ] {
            let project = format!("tools:\n  - kani {odd}\n  - cbmc 6.11.0\n");
            assert_eq!(pins(&project), [("cbmc", "6.11.0")], "{odd:?}");
        }
        assert_eq!(pins("tools:\n  - kani 0.68.0 x\n"), [("kani", "0.68.0 x")]);
        for control in ["\0", "\t", "\u{1}", "\u{85}"] {
            let project = format!("tools:\n  - kani 0.68.0\n  - cbmc 6.11.0{control}\n");
            let cbmc = pins(&project);
            assert_eq!(cbmc, [("kani", "0.68.0")], "{control:?}");
            let line = prefix(lane, &cbmc);
            assert!(!line.contains(char::is_control), "{line:?}");
        }
        // A name that two entries hold gives no pin, in either order and where one version is no pin itself.
        for (a, b) in [
            ("0.68.0", "0.69.0"),
            ("0.69.0", "0.68.0"),
            ("0.68.0\t", "0.68.0"),
            ("0.68.0", "0.68.0\t"),
        ] {
            let project = format!("tools:\n  - kani {a}\n  - cbmc 6.11.0\n  - kani {b}\n");
            let held = pins(&project);
            assert_eq!(held, [("cbmc", "6.11.0")], "{a:?} {b:?}");
            assert_eq!(
                no_pin(lane.tools, &held),
                Some("no pin for kani".to_string())
            );
            let line = prefix(lane, &held) + "pass\n";
            assert_eq!(line_word(lane, &held, line.as_bytes()), None);
        }
        assert_eq!(pins("tools:\n  - kani\n  - kani 0.68.0\n"), []);
    }

    /// The form check reads at most `LINE_LIMIT` bytes and refuses a longer input whole.
    #[test]
    fn the_line_check_reads_at_most_its_limit_and_refuses_a_longer_input() {
        use std::io::Read;
        let at = line_input(std::io::repeat(b'a').take(LINE_LIMIT)).map(|input| input.len());
        assert_eq!(at, Ok(LINE_LIMIT as usize));
        let over = line_input(std::io::repeat(b'a').take(LINE_LIMIT + 1));
        assert_eq!(over, Err(format!("standard input over {LINE_LIMIT} bytes")));
        let endless = line_input(std::io::repeat(b'a'));
        assert_eq!(
            endless,
            Err(format!("standard input over {LINE_LIMIT} bytes"))
        );
        let line = prefix(&LANES[1], PINS) + "pass\n";
        assert_eq!(line_input(line.as_bytes()), Ok(line.clone().into_bytes()));
    }

    /// The pin file goes through `plain`, the guard of the manifests' read: `project`, which every read of the
    /// pin file calls, gives the text of a regular file below the root, and an empty text, so no pin, for a
    /// link, a directory, a linked directory on the path; `plain` refuses a path that is not relative and plain,
    /// the canonical path of a file outside the root among them. The test calls the helper; that each mode
    /// reads the pin file through it rests on the code.
    #[cfg(unix)]
    #[test]
    fn the_pin_file_is_read_only_as_a_plain_file_below_the_root() {
        use std::os::unix::fs::symlink;
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let name = format!("formal-plain-{}-{nanos}", std::process::id());
        let dir = std::env::temp_dir().join(&name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(dir.join("verification")).unwrap();
        let (real, pinned) = (dir.join("real.yaml"), "tools:\n  - kani 0.67.9\n");
        std::fs::write(&real, pinned).unwrap();
        let outside = real.canonicalize().unwrap();
        symlink(&real, dir.join(PROJECT)).unwrap();
        assert_eq!(project(&dir), "", "a link");
        std::fs::remove_file(dir.join(PROJECT)).unwrap();
        std::fs::create_dir(dir.join(PROJECT)).unwrap();
        assert_eq!(project(&dir), "", "a directory");
        std::fs::remove_dir(dir.join(PROJECT)).unwrap();
        std::fs::write(dir.join(PROJECT), pinned).unwrap();
        assert_eq!(project(&dir), pinned);
        assert_eq!(pins(&project(&dir)), [("kani", "0.67.9")]);
        assert_eq!(plain(&dir, "real.yaml").as_deref(), Some(pinned));
        for path in ["verification/../real.yaml", "./real.yaml"] {
            assert_eq!(plain(&dir, path), None, "{path}");
        }
        // The canonical path of a regular file outside the root that `plain` is given.
        let inner = dir.join("verification");
        assert_eq!(
            plain(&inner, outside.to_str().unwrap()),
            None,
            "an absolute path"
        );
        let other = dir.join("other");
        std::fs::rename(dir.join("verification"), &other).unwrap();
        symlink(&other, dir.join("verification")).unwrap();
        assert_eq!(project(&dir), "", "a linked directory on the path");
        std::fs::remove_file(other.join("project.yaml")).unwrap();
        std::fs::remove_dir(&other).unwrap();
        std::fs::remove_file(dir.join("verification")).unwrap();
        std::fs::remove_file(&real).unwrap();
        std::fs::remove_dir(&dir).unwrap();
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
