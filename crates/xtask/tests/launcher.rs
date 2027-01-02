//! The judge launcher `verification/judges/formal.sh`, run under `sh` with a stand-in for `cargo` on `PATH`.
//!
//! Each test lays out two checkouts in a new directory under Cargo's target directory: `a`, which holds a copy
//! of the launcher, and `b`, whose `verification` is a directory link into `a`. The stand-in records the
//! physical directory it starts in and its arguments, prints the line it is given with the end it is given and
//! ends with the status it is given. A call whose first word is `xtask` and whose third is `--line` it records
//! apart and hands, behind `xtask`, to the built runner unchanged, so the launcher's form check is the runner's
//! own; a case can set that call's word and status instead. The cases hold the launcher's answers that the
//! decision panel's rounds on its text named.
//!
//! When `STAND_KANI` is nonempty, the stand-in forwards the row's invocation to `STAND_XTASK` and answers the
//! `cargo kani` calls of that process: `STAND_PROBE` for `--version`, and `STAND_PROBE` followed by `STAND_KANI`
//! with the status `STAND_STATUS` for a harness.
#![cfg(unix)]

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

const STAND_IN: &str = "#!/bin/sh\nif [ \"$1\" = xtask ] && [ \"$3\" = --line ]; then\n\
pwd -P > \"$STAND_DIR/line-cwd\"\nprintf '%s\\n' \"$#\" \"$@\" > \"$STAND_DIR/line-args\"\nshift\n\
[ -z \"$STAND_LINE_STATUS\" ] || { printf '%s\\n' \"$STAND_WORD\"; exit \"$STAND_LINE_STATUS\"; }\n\
exec \"$STAND_XTASK\" \"$@\"\nfi\n\
if [ \"$1\" = kani ]; then\n[ \"$2\" != --version ] || { printf '%s' \"$STAND_PROBE\"; exit 0; }\n\
printf '%s%s' \"$STAND_PROBE\" \"$STAND_KANI\"; exit \"$STAND_STATUS\"\nfi\n\
pwd -P > \"$STAND_DIR/cwd\"\nprintf '%s\\n' \"$#\" \"$@\" > \"$STAND_DIR/args\"\n\
[ -z \"$STAND_KANI\" ] || { shift; exec \"$STAND_XTASK\" \"$@\"; }\n\
[ -z \"$STAND_LINE\" ] || printf '%s%s' \"$STAND_LINE\" \"$STAND_END\"\nprintf '%s' \"$STAND_ERR\" >&2\n\
exit \"$STAND_STATUS\"\n";

const PASS: &str = "formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 covers] \
kani 0.68.0 cbmc 6.11.0: pass";
const PROBE: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0\n";
const FAIL: &str = "formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 covers] \
kani 0.68.0 cbmc 6.11.0: FAIL \"i3: settled wait refuses every move\"";
const UNRUN: &str = "formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 covers] \
kani 0.68.0 cbmc 6.11.0: UNRUN kani absent";
const I2_PASS: &str = "formal: kani-i2 kani exhaustive-within-bounds [identity, every id, both tags, texts of 0 to 4 \
bytes, unwind 75, 2 assumptions; state, all 15 pairs; 8 covers] kani 0.68.0 cbmc 6.11.0: pass";
const I6_PASS: &str = "formal: kani-i6 kani exhaustive-within-bounds [every pair of 64-bit tokens and row presence, no \
loop, no assumption; 6 covers] kani 0.68.0 cbmc 6.11.0: pass";
const MODEL_PASS: &str = "formal: model quint-tlc exhaustive-within-bounds [2 workers, 1 task, 1 wait, 1 action, tokens \
to 3, 1 kill, 1 send and 1 read a worker, start bound, commits as one step; i2 i3 i6; 5690695 distinct states] quint \
0.35.0 apalache 0.63.0: pass";

/// The directories of a layout, parents first, each with the plain names the layout makes inside it: the
/// launcher's copy, the link `b/verification`, the stand-in, the four files the stand-in writes when it runs,
/// and the `printf` that one case puts ahead on `PATH`.
/// `c` mirrors `a`'s directories, so a case sees whether a caller's `CDPATH` moves the runner's start to `c`.
const TREE: [(&[&str], &[&str]); 9] = [
    (&[], &[]),
    (&["a"], &[]),
    (&["a", "verification"], &[]),
    (&["a", "verification", "judges"], &["formal.sh"]),
    (&["b"], &["verification"]),
    (&["c"], &[]),
    (&["c", "verification"], &[]),
    (&["c", "verification", "judges"], &[]),
    (
        &["stand"],
        &["cargo", "cwd", "args", "line-cwd", "line-args", "printf"],
    ),
];

/// The standard output of the stand-in for `line`: the line and a line end, or nothing for an empty line.
fn runner_output(line: &str) -> String {
    if line.is_empty() {
        String::new()
    } else {
        format!("{line}\n")
    }
}

/// Makes `dir` new: the case fails with a line that names the path where the name already stands.
fn new_dir(dir: &Path) {
    if let Err(error) = fs::create_dir(dir) {
        panic!("a new directory {}: {error}", dir.display());
    }
}

/// Removes each listed name in `dir` as a name, a link unfollowed, then `dir` itself, which fails where an
/// unlisted name stands in it. A listed name that the case never wrote is passed over.
fn remove_by_name(dir: &Path, names: &[&str]) {
    for name in names {
        assert!(!name.contains('/'), "{name} is a plain name");
        let path = dir.join(name);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => panic!("removing {}: {error}", path.display()),
        }
    }
    if let Err(error) = fs::remove_dir(dir) {
        panic!("removing {}: {error}", dir.display());
    }
}

/// The two checkouts and the stand-in's directory. A case that passes removes each of them by name when it
/// ends; a case that fails leaves them for inspection.
struct Layout {
    dir: PathBuf,
}

impl Layout {
    fn new(name: &str) -> Layout {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("launcher-{name}-{}-{nanos}", std::process::id()));
        new_dir(&dir);
        let layout = Layout { dir };
        for (parts, _) in &TREE[1..] {
            new_dir(&layout.path(parts));
        }
        let dir = &layout.dir;
        let launcher =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/judges/formal.sh");
        fs::copy(launcher, dir.join("a/verification/judges/formal.sh")).unwrap();
        symlink(dir.join("a/verification"), dir.join("b/verification")).unwrap();
        let stand_in = dir.join("stand/cargo");
        fs::write(&stand_in, STAND_IN).unwrap();
        fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).unwrap();
        layout
    }

    /// The directory of the layout that `parts` names, one plain name a level.
    fn path(&self, parts: &[&str]) -> PathBuf {
        parts
            .iter()
            .fold(self.dir.clone(), |path, part| path.join(part))
    }

    /// `sh <shell_flags> <script> <args>` in `cwd` with the stand-in ahead on `PATH`.
    fn command(
        &self,
        shell: &[&str],
        cwd: &Path,
        script: &str,
        args: &[&str],
        line: &str,
        status: i32,
    ) -> Command {
        let path = format!(
            "{}:{}",
            self.dir.join("stand").display(),
            std::env::var("PATH").unwrap()
        );
        for name in ["cwd", "args", "line-cwd", "line-args"] {
            let _ = fs::remove_file(self.dir.join("stand").join(name));
        }
        let mut command = Command::new("sh");
        command
            .args(shell)
            .arg(script)
            .args(args)
            .current_dir(cwd)
            .env("PATH", path)
            .env("PWD", cwd)
            .env_remove("CDPATH")
            .env("STAND_DIR", self.dir.join("stand"))
            .env("STAND_LINE", line)
            .env("STAND_END", "\n")
            .env("STAND_STATUS", status.to_string())
            .env_remove("STAND_LINE_STATUS")
            .env_remove("STAND_WORD")
            .env_remove("STAND_KANI")
            .env("STAND_PROBE", PROBE)
            .env("STAND_ERR", "")
            .env("STAND_XTASK", env!("CARGO_BIN_EXE_xtask"))
            .env_remove("CARGO_MANIFEST_DIR");
        command
    }

    fn run(
        &self,
        shell: &[&str],
        cwd: &Path,
        script: &str,
        args: &[&str],
        line: &str,
        status: i32,
    ) -> Output {
        let mut command = self.command(shell, cwd, script, args, line, status);
        command.output().expect("sh starts")
    }

    fn stand_in_cwd(&self) -> Option<PathBuf> {
        let text = fs::read_to_string(self.dir.join("stand/cwd")).ok()?;
        Some(PathBuf::from(text.trim_end()))
    }

    /// The stand-in's argument count and arguments, one a line.
    fn stand_in_args(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("stand/args")).ok()
    }

    /// The physical directory and the argument count and arguments of the form check's call, as the stand-in
    /// logged them before it handed the call on.
    fn line_call(&self) -> Option<(PathBuf, String)> {
        let cwd = fs::read_to_string(self.dir.join("stand/line-cwd")).ok()?;
        let args = fs::read_to_string(self.dir.join("stand/line-args")).ok()?;
        Some((PathBuf::from(cwd.trim_end()), args))
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        if std::thread::panicking() {
            return;
        }
        for (parts, names) in TREE.iter().rev() {
            remove_by_name(&self.path(parts), names);
        }
    }
}

#[test]
fn a_call_through_a_directory_link_starts_the_runner_in_the_launchers_own_checkout() {
    let layout = Layout::new("link");
    let a = fs::canonicalize(layout.dir.join("a")).unwrap();
    let absolute = layout.dir.join("b/verification/judges/formal.sh");
    let run = layout.run(
        &[],
        &layout.dir,
        absolute.to_str().unwrap(),
        &["i3-wait-settles-once"],
        PASS,
        0,
    );
    let args = "4\nxtask\nformal\n--row\ni3-wait-settles-once\n";
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(layout.stand_in_cwd(), Some(a.clone()));
    assert_eq!(layout.stand_in_args().as_deref(), Some(args));
    assert_eq!(String::from_utf8(run.stdout).unwrap(), format!("{PASS}\n"));

    let judges = layout.dir.join("b/verification/judges");
    let run = layout.run(
        &[],
        &judges,
        "./formal.sh",
        &["i3-wait-settles-once"],
        PASS,
        0,
    );
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(layout.stand_in_cwd(), Some(a.clone()));
    assert_eq!(
        layout.stand_in_args().as_deref(),
        Some(args),
        "a relative call"
    );
    assert_eq!(String::from_utf8(run.stdout).unwrap(), format!("{PASS}\n"));

    let mut command = layout.command(
        &[],
        &layout.dir.join("a"),
        "verification/judges/formal.sh",
        &["i3-wait-settles-once"],
        PASS,
        0,
    );
    let run = command.env("CDPATH", layout.dir.join("c")).output();
    let run = run.expect("sh starts");
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(layout.stand_in_cwd(), Some(a.clone()), "a caller's CDPATH");
    assert_eq!(
        layout.stand_in_args().as_deref(),
        Some(args),
        "a caller's CDPATH"
    );
    assert_eq!(String::from_utf8(run.stdout).unwrap(), format!("{PASS}\n"));
    let line_args = "4\nxtask\nformal\n--line\nkani-i3\n".to_string();
    assert_eq!(
        layout.line_call(),
        Some((a, line_args)),
        "the form check's call"
    );
}

#[test]
fn the_launcher_answers_0_1_or_2_for_every_status_of_the_runner() {
    let layout = Layout::new("status");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let cases = [
        (0, PASS, 0),
        (1, FAIL, 1),
        (1, "", 2),
        (2, UNRUN, 2),
        (101, "", 2),
        (127, "", 2),
        (143, "", 2),
    ];
    for shell in [&[][..], &["-e"][..]] {
        for (status, line, expected) in cases {
            let run = layout.run(
                shell,
                &layout.dir,
                script.to_str().unwrap(),
                &["i3-wait-settles-once"],
                line,
                status,
            );
            assert_eq!(
                run.status.code(),
                Some(expected),
                "sh {shell:?}, runner status {status}, line {line:?}"
            );
        }
    }
}

#[test]
fn the_launcher_answers_2_for_a_pass_line_at_status_1_and_a_fail_line_at_status_0() {
    let layout = Layout::new("crossed");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    for (status, line) in [(1, PASS), (0, FAIL), (0, "")] {
        let run = layout.run(
            &[],
            &layout.dir,
            script.to_str().unwrap(),
            &["i3-wait-settles-once"],
            line,
            status,
        );
        let shown = format!("runner status {status}, line {line:?}");
        assert_eq!(run.status.code(), Some(2), "{shown}");
        let stdout = String::from_utf8(run.stdout).unwrap();
        assert_eq!(stdout, runner_output(line), "{shown}");
    }
}

#[test]
fn the_launcher_refuses_a_bad_call_without_starting_the_runner() {
    let layout = Layout::new("refused");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    for args in [
        &["--help"][..],
        &["-x"][..],
        &[""][..],
        &[][..],
        &["i3-wait-settles-once", "extra"][..],
    ] {
        let run = layout.run(&[], &layout.dir, script.to_str().unwrap(), args, PASS, 0);
        assert_eq!(run.status.code(), Some(2), "arguments {args:?}");
        assert_eq!(layout.stand_in_cwd(), None, "arguments {args:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_launcher_answers_2_where_its_line_cannot_reach_standard_output() {
    let layout = Layout::new("full");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let row = ["i3-wait-settles-once"];
    let mut command = layout.command(
        &["-e"],
        &layout.dir,
        script.to_str().unwrap(),
        &row,
        PASS,
        0,
    );
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let status = command.stdout(full).status().expect("sh starts");
    assert_eq!(status.code(), Some(2));
}

#[test]
fn the_launcher_answers_1_or_0_only_for_the_one_line_of_the_requested_rows_lane() {
    let layout = Layout::new("lane");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    let run = |row: &str, line: &str, status: i32| {
        let run = layout.run(&[], &layout.dir, script, &[row], line, status);
        let stdout = String::from_utf8(run.stdout).unwrap();
        assert_eq!(stdout, runner_output(line), "{row}, {line:?}");
        run.status.code()
    };
    let other_lane = FAIL.replace("kani-i3", "kani-i6");
    assert_eq!(run("i3-wait-settles-once", &other_lane, 1), Some(2));
    let i2_fail = I2_PASS.replace(": pass", ": FAIL \"i2\"");
    assert_eq!(run("i2-operation-state", &i2_fail, 1), Some(1));
    assert_eq!(run("i2-operation-identity", &i2_fail, 1), Some(1));
    let check_pass = PASS.replace(": pass", ": FAIL check: pass");
    assert_eq!(run("i3-wait-settles-once", &check_pass, 0), Some(2));
    assert_eq!(run("i3-wait-settles-once", &check_pass, 1), Some(1));
    assert_eq!(
        run("i3-wait-settles-once", &format!("{PASS}\n"), 0),
        Some(2)
    );
    assert_eq!(run("model-code-link", "formal:  x [y] z: pass", 0), Some(2));
    assert!(
        layout.stand_in_cwd().is_some(),
        "the runner started for model-code-link"
    );
    assert_eq!(
        layout.line_call(),
        None,
        "a row with no lane ends before the check"
    );
    let a = fs::canonicalize(layout.dir.join("a")).unwrap();
    let model_call = Some((a, "4\nxtask\nformal\n--line\nmodel\n".to_string()));
    for row in ["model-i2", "model-i3", "model-i6"] {
        assert_eq!(run(row, MODEL_PASS, 0), Some(0), "{row}");
        assert_eq!(layout.line_call(), model_call, "{row}");
        assert_eq!(run(row, PASS, 0), Some(2), "{row}");
    }
    assert_eq!(run("model-code-link", MODEL_PASS, 0), Some(2));
    assert_eq!(
        layout.line_call(),
        None,
        "a row with no lane ends before the check"
    );
    // The model lane's FAIL line, with the model reader's detail for a violation: 1 at status 1, 2 at 0.
    let model_fail = MODEL_PASS.replace(": pass", ": FAIL violation of q_inv");
    for shell in [&[][..], &["-e"][..]] {
        for row in ["model-i2", "model-i3", "model-i6"] {
            for (status, expected) in [(1, 1), (0, 2)] {
                let run = layout.run(shell, &layout.dir, script, &[row], &model_fail, status);
                let shown = format!("sh {shell:?}, {row}, runner status {status}");
                assert_eq!(run.status.code(), Some(expected), "{shown}");
                assert_eq!(
                    String::from_utf8(run.stdout).unwrap(),
                    format!("{model_fail}\n")
                );
            }
        }
    }
}

#[test]
fn the_launcher_keeps_the_runners_standard_error_apart_from_its_line() {
    let layout = Layout::new("replay");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let replay = "Failed Checks: \"i3: settled wait refuses every move\"\nVERIFICATION:- FAILED\n";
    for shell in [&[][..], &["-e"][..]] {
        for (line, status, expected) in [(FAIL, 1, 1), (PASS, 0, 0)] {
            let mut command = layout.command(
                shell,
                &layout.dir,
                script.to_str().unwrap(),
                &["i3-wait-settles-once"],
                line,
                status,
            );
            let run = command
                .env("STAND_ERR", replay)
                .output()
                .expect("sh starts");
            assert_eq!(run.status.code(), Some(expected), "sh {shell:?}, {line:?}");
            assert_eq!(String::from_utf8(run.stdout).unwrap(), format!("{line}\n"));
            assert_eq!(String::from_utf8(run.stderr).unwrap(), replay);
        }
    }
}

#[test]
fn the_launcher_answers_2_for_a_second_line_and_names_kani_i6_for_its_row() {
    let layout = Layout::new("lines");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    let run = |row: &str, line: &str, status: i32| {
        let run = layout.run(&[], &layout.dir, script, &[row], line, status);
        let stdout = String::from_utf8(run.stdout).unwrap();
        assert_eq!(stdout, runner_output(line), "{row}, {line:?}");
        run.status.code()
    };
    assert_eq!(run("i3-wait-settles-once", FAIL, 1), Some(1));
    let second = format!("{FAIL}\nformal: kani-i3 kani x [y] z: FAIL other");
    assert_eq!(run("i3-wait-settles-once", &second, 1), Some(2));
    let i6_fail = I6_PASS.replace(": pass", ": FAIL \"i6\"");
    assert_eq!(run("i6-fencing", &i6_fail, 1), Some(1));
    assert_eq!(run("i6-fencing", I6_PASS, 0), Some(0));
    assert_eq!(run("i6-fencing", FAIL, 1), Some(2));
    let row = ["i3-wait-settles-once"];
    let blank = format!("{FAIL}\n");
    let ended = layout.run(&["-e"], &layout.dir, script, &row, &blank, 1);
    assert_eq!(ended.status.code(), Some(2), "an empty second line, sh -e");
    let stdout = String::from_utf8(ended.stdout).unwrap();
    assert_eq!(stdout, runner_output(&blank), "an empty second line, sh -e");
}

#[test]
fn the_launcher_answers_0_for_a_pass_alone_and_1_for_a_fail_alone_of_its_rows_lane_in_the_runners_form()
 {
    let layout = Layout::new("form");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    let i3 = "i3-wait-settles-once";
    let a = fs::canonicalize(layout.dir.join("a")).unwrap();
    for shell in [&[][..], &["-e"][..]] {
        let run = |row: &str, line: &str, status: i32| {
            let run = layout.run(shell, &layout.dir, script, &[row], line, status);
            let shown = format!("sh {shell:?}, {row}, runner status {status}, line {line:?}");
            assert_eq!(layout.stand_in_cwd(), Some(a.clone()), "{shown}");
            let stdout = String::from_utf8(run.stdout).unwrap();
            assert_eq!(stdout, runner_output(line), "{shown}");
            (run.status.code(), shown)
        };
        for (row, line) in [
            (i3, PASS.replace("kani-i3", "kani-i6")),
            (i3, PASS.replace("kani-i3", "kani-i2")),
            ("i6-fencing", PASS.to_string()),
            ("i2-operation-state", PASS.to_string()),
            ("i2-operation-identity", PASS.replace("kani-i3", "kani-i6")),
        ] {
            let (code, shown) = run(row, &line, 0);
            assert_eq!(code, Some(2), "another lane's pass: {shown}");
        }
        for line in [
            "formal: kani-i3 pass",
            "formal: kani-i3 [y] z: pass",
            "formal: kani-i3 kani [y]: pass",
            "formal: kani-i3 kani [y] : pass",
            "formal: kani-i3  [y] z: pass",
            "formal: kani-i3 kani [all 16 pairs] : pass",
            "formal: kani-i3x kani [y] z: pass",
            "formal:kani-i3 kani [y] z: pass",
            "formal: kani-i3    [b] kani 0.68: pass",
            "formal: kani-i3 \t [b] kani 0.68: pass",
            "formal: kani-i3 x] [b]  : pass",
        ] {
            let (code, shown) = run(i3, line, 0);
            assert_eq!(code, Some(2), "a line out of form: {shown}");
            let fail = line.replace("pass", "FAIL x");
            let (code, shown) = run(i3, &fail, 1);
            assert_eq!(code, Some(2), "a fail line out of form: {shown}");
        }
        for field in ["", " ", "  ", "\t", " \t "] {
            for (line, status) in [(PASS, 0), (FAIL, 1)] {
                let line = line.replace("kani 0.68.0 cbmc 6.11.0", field);
                let (code, shown) = run(i3, &line, status);
                assert_eq!(code, Some(2), "a blank versions field: {shown}");
            }
        }
        let versions = "kani 0.68.0 cbmc 6.11.0";
        for (label, field) in [
            ("   ", versions),
            ("\t", versions),
            ("x]", " "),
            ("x]", versions),
        ] {
            for (line, status) in [(PASS, 0), (FAIL, 1)] {
                let line = line.replace("kani exhaustive-within-bounds", label);
                let line = line.replace(versions, field);
                let (code, shown) = run(i3, &line, status);
                assert_eq!(code, Some(2), "a blank label or a bracket in it: {shown}");
            }
        }
        for row in ["i2-operation-state", "i2-operation-identity"] {
            let (code, shown) = run(row, I2_PASS, 0);
            assert_eq!(code, Some(0), "the i2 lane's pass: {shown}");
        }
        for status in [2, 3, 101, 127, 143] {
            let (code, shown) = run(i3, PASS, status);
            assert_eq!(code, Some(2), "a pass beside another status: {shown}");
        }
        let bare = PASS.replace(": pass", ": FAIL");
        for (line, status, expected) in [
            (bare.clone(), 1, 1),
            (format!("{bare} "), 1, 1),
            (format!("{bare} \"a\"; \"b\""), 1, 1),
            (PASS.replace(": pass", ": FAILED x"), 1, 2),
            (PASS.replace(": pass", ": fail x"), 1, 2),
            (bare.clone(), 0, 2),
            (bare.clone(), 2, 2),
            (PASS.replace(": pass", ": passed"), 0, 2),
            (PASS.replace(": pass", ": pass "), 0, 2),
        ] {
            let (code, shown) = run(i3, &line, status);
            assert_eq!(code, Some(expected), "{shown}");
        }
    }
}

#[test]
fn the_launcher_prints_the_runners_unrun_line_and_passes_its_refusal_through() {
    let layout = Layout::new("unrun");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    for shell in [&[][..], &["-e"][..]] {
        let row = ["i3-wait-settles-once"];
        let run = layout.run(shell, &layout.dir, script, &row, UNRUN, 2);
        assert_eq!(run.status.code(), Some(2), "sh {shell:?}");
        assert_eq!(String::from_utf8(run.stdout).unwrap(), format!("{UNRUN}\n"));
        assert!(run.stderr.is_empty(), "sh {shell:?}");
        for row in ["model-code-link", "i3-wait-settles-once"] {
            let refusal = format!("formal: no lane judges the row {row}\n");
            let mut command = layout.command(shell, &layout.dir, script, &[row], "", 2);
            let run = command
                .env("STAND_ERR", &refusal)
                .output()
                .expect("sh starts");
            assert_eq!(run.status.code(), Some(2), "sh {shell:?}, {row}");
            assert!(run.stdout.is_empty(), "sh {shell:?}, {row}");
            assert_eq!(String::from_utf8(run.stderr).unwrap(), refusal);
            let args = format!("4\nxtask\nformal\n--row\n{row}\n");
            assert_eq!(layout.stand_in_args(), Some(args), "sh {shell:?}, {row}");
        }
    }
}

#[test]
fn the_fifth_text_refuses_each_form_gap_the_fourth_text_accepted() {
    let layout = Layout::new("gaps");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    let prefix = PASS.strip_suffix("pass").unwrap();
    let gaps = [
        (
            "formal: kani-i3 other [all 16 pairs] kani 0.68.0: pass".to_string(),
            0,
        ),
        (
            PASS.replace("[all 16 pairs, no loop, no assumption; 7 covers]", "[x]"),
            0,
        ),
        (PASS.replace("kani 0.68.0", "kani 0.69.0"), 0),
        (PASS.replace("exhaustive-within-bounds", "bounded"), 0),
        ("formal: kani-i3 a [b: FAIL x] y: FAIL z".to_string(), 1),
        ("formal: kani-i3 a [b] x] c: pass".to_string(), 0),
        ("formal: kani-i3 a [b [c] d: pass".to_string(), 0),
        ("formal: kani-i3 a [b]] c: pass".to_string(), 0),
        ("formal: kani-i3 a [b] c\u{1}: pass".to_string(), 0),
        ("formal: kani-i3 a [b] c\r: pass".to_string(), 0),
        ("formal: kani-i3 a [b] c\u{b}: pass".to_string(), 0),
        ("formal: kani-i3 a [b] c\u{c}: pass".to_string(), 0),
        ("formal: kani-i3 \u{e9} [b] c: pass".to_string(), 0),
        ("formal: kani-i3 a [] c: pass".to_string(), 0),
        (format!("{prefix}FAIL x\u{1}y"), 1),
    ];
    for shell in [&[][..], &["-e"][..]] {
        for (line, status) in &gaps {
            let run = layout.run(
                shell,
                &layout.dir,
                script,
                &["i3-wait-settles-once"],
                line,
                *status,
            );
            assert_eq!(run.status.code(), Some(2), "sh {shell:?}, {line:?}");
        }
        for (line, status, expected) in [(PASS, 0, 0), (FAIL, 1, 1)] {
            let run = layout.run(
                shell,
                &layout.dir,
                script,
                &["i3-wait-settles-once"],
                line,
                status,
            );
            assert_eq!(
                run.status.code(),
                Some(expected),
                "sh {shell:?}, the control {line:?}"
            );
        }
    }
}

/// The launcher hands the form check the runner's standard output as the runner wrote it: a pass line or a FAIL
/// line that the runner ended with no line feed is no line of the runner's form, and answers 2, where the fifth
/// text added the line feed and answered 0 or 1. The launcher still prints the line once with its line feed.
#[test]
fn the_launcher_answers_2_for_a_line_the_runner_ended_with_no_line_feed() {
    let layout = Layout::new("unended");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    for shell in [&[][..], &["-e"][..]] {
        for (line, status, ended) in [(PASS, 0, 0), (FAIL, 1, 1)] {
            for (end, expected) in [("\n", ended), ("", 2)] {
                let mut command = layout.command(
                    shell,
                    &layout.dir,
                    script,
                    &["i3-wait-settles-once"],
                    line,
                    status,
                );
                let run = command.env("STAND_END", end).output().expect("sh starts");
                let shown = format!("sh {shell:?}, {line:?}, end {end:?}");
                assert_eq!(run.status.code(), Some(expected), "{shown}");
                let stdout = String::from_utf8(run.stdout).unwrap();
                assert_eq!(stdout, format!("{line}\n"), "{shown}");
            }
        }
    }
}

/// A form check that ends with a status other than 0 answers 2 whatever word it printed, and one that ends 0
/// with no word answers 2: the guard behind the check's call decides, under `sh` as under `sh -e`.
#[test]
fn the_launcher_answers_2_where_the_form_check_itself_ends_nonzero() {
    let layout = Layout::new("check-status");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    for shell in [&[][..], &["-e"][..]] {
        for (line, status, check, word) in [
            (PASS, 0, "1", "pass"),
            (FAIL, 1, "1", "FAIL"),
            (PASS, 0, "101", ""),
            (PASS, 0, "127", ""),
            (PASS, 0, "0", ""),
        ] {
            let row = ["i3-wait-settles-once"];
            let mut command = layout.command(shell, &layout.dir, script, &row, line, status);
            let run = command
                .env("STAND_LINE_STATUS", check)
                .env("STAND_WORD", word)
                .output()
                .expect("sh starts");
            let shown =
                format!("sh {shell:?}, {line:?}, the check's status {check}, word {word:?}");
            assert_eq!(run.status.code(), Some(2), "{shown}");
            assert!(layout.line_call().is_some(), "{shown}");
        }
    }
}

/// The print of the captured line runs as a program found on `PATH`, not as the shell's own `printf`: a
/// `printf` ahead on `PATH` that fails makes a pass at status 0 answer 2 with nothing on standard output.
#[test]
fn the_launchers_print_of_the_line_is_the_program_on_path() {
    let layout = Layout::new("print");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    let failing = layout.dir.join("stand/printf");
    fs::write(&failing, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&failing, fs::Permissions::from_mode(0o755)).unwrap();
    for shell in [&[][..], &["-e"][..]] {
        let run = layout.run(
            shell,
            &layout.dir,
            script,
            &["i3-wait-settles-once"],
            PASS,
            0,
        );
        assert_eq!(run.status.code(), Some(2), "sh {shell:?}");
        assert!(run.stdout.is_empty(), "sh {shell:?}");
        assert_eq!(layout.line_call(), None, "sh {shell:?}");
    }
    fs::remove_file(&failing).unwrap();
    let run = layout.run(&[], &layout.dir, script, &["i3-wait-settles-once"], PASS, 0);
    assert_eq!(run.status.code(), Some(0), "the control");
}

/// The built runner reads a Kani run whose failed check's text holds a tab. Its FAIL line carries the tab as
/// `\t`, so the launcher answers 1 at the runner's status 1 and prints the escaped line once. Standard error
/// carries the run's bytes with the raw tab.
#[test]
fn the_launcher_answers_1_for_the_runners_fail_line_of_a_failed_check_whose_text_holds_a_tab() {
    let layout = Layout::new("tabbed");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let script = script.to_str().unwrap();
    let kani = "Failed Checks: \"i3: settled\twait\"\nVERIFICATION:- FAILED\n\
        Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";
    let escaped = PASS.replace(": pass", ": FAIL \"i3: settled\\twait\"\n");
    assert!(!escaped.contains('\t') && escaped.ends_with("settled\\twait\"\n"));
    let shells = [&[][..], &["-e"][..]];
    let runs = shells.map(|shell| {
        let row = ["i3-wait-settles-once"];
        let mut command = layout.command(shell, &layout.dir, script, &row, "", 1);
        let run = command.env("STAND_KANI", kani).output();
        (
            run.expect("sh starts"),
            layout.stand_in_args(),
            layout.line_call(),
        )
    });
    let codes = runs.each_ref().map(|(run, _, _)| run.status.code());
    assert_eq!(codes, [Some(1), Some(1)], "under sh and sh -e");
    let a = fs::canonicalize(layout.dir.join("a")).unwrap();
    for (shell, (run, args, line_call)) in shells.into_iter().zip(runs) {
        let stdout = String::from_utf8(run.stdout).unwrap();
        assert_eq!(stdout, escaped, "sh {shell:?}");
        let stderr = String::from_utf8(run.stderr).unwrap();
        assert_eq!(stderr, format!("{PROBE}{kani}"), "sh {shell:?}");
        let row_args = "4\nxtask\nformal\n--row\ni3-wait-settles-once\n";
        assert_eq!(args.as_deref(), Some(row_args), "sh {shell:?}");
        let line_args = "4\nxtask\nformal\n--line\nkani-i3\n".to_string();
        assert_eq!(line_call, Some((a.clone(), line_args)), "sh {shell:?}");
    }
}

/// A `dirname` that fails and a launcher directory that cannot be entered each answer 2 before the runner
/// starts, under `sh` as under `sh -e`.
#[test]
fn the_launcher_answers_2_where_its_own_directory_cannot_be_named_or_entered() {
    let layout = Layout::new("own-directory");
    let script = layout.dir.join("a/verification/judges/formal.sh");
    let text = fs::read_to_string(&script).unwrap();
    let script = script.to_str().unwrap();
    let row = ["i3-wait-settles-once"];
    let failing = layout.dir.join("stand/dirname");
    fs::write(&failing, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&failing, fs::Permissions::from_mode(0o755)).unwrap();
    for shell in [&[][..], &["-e"][..]] {
        let run = layout.run(shell, &layout.dir, script, &row, PASS, 0);
        assert_eq!(run.status.code(), Some(2), "dirname, sh {shell:?}");
        assert!(run.stdout.is_empty(), "dirname, sh {shell:?}");
        assert_eq!(layout.stand_in_cwd(), None, "dirname, sh {shell:?}");
    }
    fs::remove_file(&failing).unwrap();
    let gone = layout.dir.join("gone/verification/judges/formal.sh");
    let gone = gone.to_str().unwrap();
    for shell in [&["-c", &text][..], &["-e", "-c", &text][..]] {
        let run = layout.run(shell, &layout.dir, gone, &row, PASS, 0);
        assert_eq!(run.status.code(), Some(2), "cd, sh {:?}", &shell[..1]);
        assert!(run.stdout.is_empty(), "cd, sh {:?}", &shell[..1]);
        assert_eq!(layout.stand_in_cwd(), None, "cd, sh {:?}", &shell[..1]);
    }
    let run = layout.run(&["-c", &text], &layout.dir, script, &row, PASS, 0);
    assert_eq!(run.status.code(), Some(0), "the control");
    assert_eq!(run.stdout, runner_output(PASS).as_bytes(), "the control");
}
