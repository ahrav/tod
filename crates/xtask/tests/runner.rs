//! The tests invoke the built `xtask` binary and intercept its `cargo` calls through `PATH`.
//!
//! The stand-in answers `cargo kani --version` and `cargo kani --harness <name>` with the output and status a
//! case supplies, the harness's output chosen by its name, prints `STAND_BANNER` ahead of a harness call's
//! standard output, and appends one line per call to a log: its argument count and arguments, its physical
//! directory, the `PWD` its process received, and the values of `CLICOLOR_FORCE`, `CARGO_PKG_NAME`,
//! `CARGO_MANIFEST_DIR`, `RUSTUP_TOOLCHAIN`, `CARGO`, `RUST_RECURSION_COUNT` and `CARGO_HOME`.
//!
//! A shell sets its own `PWD` from its directory where the variable it received is absent or names another
//! directory, so the shell's `$PWD` shows nothing of what the runner passed. The stand-in reads the received
//! value from `/proc/$$/environ`, the environment of its process at its start, and logs `=<value>`, an empty
//! field where the runner passed no `PWD`, or `unread` on a system without that file. Each case that holds the
//! received `PWD` compares every field the stand-in read with the root. On Linux it fails where the stand-in
//! logs `unread`, with a message that names the missing reading; on another unix a field of `unread` goes
//! unchecked, and the case still checks each call's directory and the rest of its environment.
#![cfg(unix)]

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const STAND_IN: &str = "#!/bin/sh\n\
if [ -r /proc/$$/environ ]; then received=$(tr '\\0' '\\n' < /proc/$$/environ | sed -n 's/^PWD=/=/p'); \
else received=unread; fi\n\
printf '%s:%s|%s|%s|%s|%s|%s|%s|%s|%s|%s\\n' \"$#\" \"$*\" \"$(pwd -P)\" \"$received\" \
\"${CLICOLOR_FORCE-unset}\" \"${CARGO_PKG_NAME-unset}\" \"${CARGO_MANIFEST_DIR-unset}\" \
\"${RUSTUP_TOOLCHAIN-unset}\" \"${CARGO-unset}\" \"${RUST_RECURSION_COUNT-unset}\" \
\"${CARGO_HOME-unset}\" >> \"$STAND_DIR/calls\"\n\
case \"$2\" in --version) printf '%s' \"$STAND_PROBE\"; printf '%s' \"$STAND_PROBE_ERR\" >&2; \
exit \"$STAND_PROBE_STATUS\" ;; esac\n\
case \"$3\" in kani_i2_operation_identity) out=$STAND_OUT_I2 ;; kani_i6_fencing) out=$STAND_OUT_I6 ;; \
*) out=$STAND_OUT ;; esac\n\
printf '%s%s' \"$STAND_BANNER\" \"$out\"; printf '%s' \"$STAND_ERR\" >&2; exit \"$STAND_STATUS\"\n";

const PROBE: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0\n";
const PASS: &str = " ** 7 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
const FAILED: &str = "Failed Checks: \"i3: settled wait refuses every move\"\nVERIFICATION:- FAILED\n\
Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";
const PREFIX: &str = "formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 \
covers] kani 0.68.0 cbmc 6.11.0: ";
const PROBE_CALL: &str = "2:kani --version";
const HARNESS_CALL: &str = "3:kani --harness kani_i3_wait_settles_once";
const I2_PASS: &str = " ** 8 of 8 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
const I2_PREFIX: &str = "formal: kani-i2 kani exhaustive-within-bounds [identity, every id, both tags, texts of 0 to \
4 bytes, unwind 75, 2 assumptions; state, all 15 pairs; 8 covers] kani 0.68.0 cbmc 6.11.0: ";
const I2_CALL: &str = "3:kani --harness kani_i2_operation_identity";
const I6_PASS: &str = " ** 6 of 6 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
const I6_PREFIX: &str = "formal: kani-i6 kani exhaustive-within-bounds [every pair of 64-bit tokens and row presence, \
no loop, no assumption; 6 covers] kani 0.68.0 cbmc 6.11.0: ";
const I6_CALL: &str = "3:kani --harness kani_i6_fencing";
const USAGE_LINE: &str =
    "usage: cargo xtask formal [--row <ledger row id> | --record | --line <lane>]\n";

/// The stand-ins of the model's lane: `unshare` logs its call and starts what follows its `--`, `ip` does
/// nothing, `ss` prints `STAND_SS`, and `quint` logs its arguments, its physical directory, its `TMPDIR`, its
/// `FORCE_COLOR` and its `QUINT_HOME`, then answers `--version` with `STAND_QUINT_VERSION` and the status
/// `STAND_QUINT_VERSION_STATUS`, and a check with `STAND_QUINT_OUT`, `STAND_QUINT_ERR` and `STAND_QUINT_STATUS`.
const UNSHARE: &str = "#!/bin/sh\nprintf 'unshare %s\\n' \"$*\" >> \"$STAND_DIR/quint-calls\"\n\
while [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n";
const IP: &str = "#!/bin/sh\nexit 0\n";
const SS: &str = "#!/bin/sh\nprintf '%s' \"$STAND_SS\"\n";
const QUINT: &str = "#!/bin/sh\nprintf '%s|%s|%s|%s|%s\\n' \"$*\" \"$(pwd -P)\" \"$TMPDIR\" \"${FORCE_COLOR-unset}\" \
\"${QUINT_HOME-unset}\" >> \"$STAND_DIR/quint-calls\"\n\
case \"$1\" in --version) printf '%s' \"$STAND_QUINT_VERSION\"; exit \"$STAND_QUINT_VERSION_STATUS\" ;; esac\n\
printf '%s' \"$STAND_QUINT_OUT\"; printf '%s' \"$STAND_QUINT_ERR\" >&2; exit \"$STAND_QUINT_STATUS\"\n";
const APALACHE_LINE: &str =
    "# APALACHE version: 0.63.0 | build: 67b8ec6                       I@20:51:45.792\n";
const MODEL_PASS: &str = "# APALACHE version: 0.63.0 | build: 67b8ec6                       I@20:51:45.792\n\
Model checking completed. No error has been found.\n\
28670429 states generated, 5690695 distinct states found, 0 states left on queue.\n";
const MODEL_PREFIX: &str = "formal: model quint-tlc exhaustive-within-bounds [2 workers, 1 task, 1 wait, 1 action, \
tokens to 3, 1 kill, 1 send and 1 read a worker, start bound, commits as one step; i2 i3 i6; 5690695 distinct states] \
quint 0.35.0 apalache 0.63.0: ";
const SS_HEADER: &str = "State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\n";
/// The pinned distribution's launcher under the stand's Quint home.
const LAUNCHER: &str = "home/apalache-dist-0.63.0/apalache/bin/apalache-mc";

/// The workspace's root, canonicalized once for every case of the process.
fn root() -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let root = || fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap();
    ROOT.get_or_init(root).clone()
}

/// The plain names a stand makes in its directory: the stand-ins, the link to the root and the logs the
/// stand-ins write when they run.
const NAMES: [&str; 8] = [
    "cargo",
    "root-link",
    "calls",
    "unshare",
    "ip",
    "ss",
    "quint",
    "quint-calls",
];

/// The directories a stand makes, each removed empty, the innermost first: the model's scratch directory
/// stands in `tmp` while a run lasts, so a run that leaves it fails the case's end.
const DIRS: [&str; 6] = [
    "home/apalache-dist-0.63.0/apalache/bin",
    "home/apalache-dist-0.63.0/apalache",
    "home/apalache-dist-0.63.0",
    "home",
    "empty-home",
    "tmp",
];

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

/// The stand-in's directory. A case that passes removes each of its names when it ends; a case that fails
/// leaves it for inspection.
struct Stand {
    dir: PathBuf,
}

impl Stand {
    fn new(name: &str) -> Stand {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("runner-{name}-{}-{nanos}", std::process::id()));
        new_dir(&dir);
        let stand = Stand { dir };
        for (name, script) in [
            ("cargo", STAND_IN),
            ("unshare", UNSHARE),
            ("ip", IP),
            ("ss", SS),
            ("quint", QUINT),
        ] {
            fs::write(stand.dir.join(name), script).unwrap();
            fs::set_permissions(stand.dir.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        for dir in DIRS.iter().rev() {
            new_dir(&stand.dir.join(dir));
        }
        fs::write(stand.dir.join(LAUNCHER), "").unwrap();
        symlink(root(), stand.dir.join("root-link")).unwrap();
        stand
    }

    /// The caller's `PWD` names the root through a link while its directory is the script crate's, so a
    /// child that inherits `PWD` logs the link. The command carries no argument.
    fn bare(&self, probe: (&str, i32), run: (&str, &str, i32)) -> Command {
        let path = format!("{}:{}", self.dir.display(), std::env::var("PATH").unwrap());
        let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
        command
            .current_dir(root().join("crates/xtask"))
            .env("PWD", self.dir.join("root-link"))
            .env("PATH", path)
            .env("CLICOLOR_FORCE", "1")
            .env("CARGO_PKG_NAME", "xtask")
            .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
            .env("RUSTUP_TOOLCHAIN", "stand-in")
            .env("CARGO", "/stand-in/cargo")
            .env("RUST_RECURSION_COUNT", "1")
            .env("CARGO_HOME", "kept-home")
            .env("STAND_DIR", &self.dir)
            .env("STAND_PROBE", probe.0)
            .env("STAND_PROBE_STATUS", probe.1.to_string())
            .env("STAND_PROBE_ERR", "")
            .env("STAND_BANNER", PROBE)
            .env("STAND_OUT", run.0)
            .env("STAND_OUT_I2", I2_PASS)
            .env("STAND_OUT_I6", I6_PASS)
            .env("STAND_ERR", run.1)
            .env("STAND_STATUS", run.2.to_string())
            .env("TMPDIR", self.dir.join("tmp"))
            .env("QUINT_HOME", self.dir.join("home"))
            .env("STAND_QUINT_VERSION", "0.35.0\n")
            .env("STAND_QUINT_VERSION_STATUS", "0")
            .env("STAND_QUINT_OUT", MODEL_PASS)
            .env("STAND_QUINT_ERR", "")
            .env("STAND_QUINT_STATUS", "0")
            .env("STAND_SS", SS_HEADER);
        command
    }

    /// The model lane's calls: `quint --version`, then `unshare` with the check behind it, each as logged.
    fn quint_calls(&self) -> Vec<String> {
        let log = fs::read_to_string(self.dir.join("quint-calls")).unwrap_or_default();
        log.lines().map(str::to_string).collect()
    }

    /// The bare command with the arguments `formal --row i3-wait-settles-once`.
    fn command(&self, probe: (&str, i32), run: (&str, &str, i32)) -> Command {
        let mut command = self.bare(probe, run);
        command.args(["formal", "--row", "i3-wait-settles-once"]);
        command
    }

    fn run(&self, probe: (&str, i32), run: (&str, &str, i32)) -> Output {
        self.command(probe, run).output().unwrap()
    }

    fn log(&self) -> String {
        fs::read_to_string(self.dir.join("calls")).unwrap_or_default()
    }

    fn calls(&self) -> Vec<String> {
        let log = self.log();
        log.lines()
            .map(|line| line.split('|').next().unwrap().to_string())
            .collect()
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            fs::remove_file(self.dir.join(LAUNCHER)).unwrap();
            for dir in DIRS {
                let path = self.dir.join(dir);
                if let Err(error) = fs::remove_dir(&path) {
                    panic!("removing {}: {error}", path.display());
                }
            }
            remove_by_name(&self.dir, &NAMES);
        }
    }
}

#[test]
fn a_pass_runs_the_probe_and_the_command_at_the_root_with_the_childs_environment() {
    let stand = Stand::new("pass");
    let output = stand.run((PROBE, 0), (PASS, "", 0));
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{PREFIX}pass\n")
    );
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stand.calls(), [PROBE_CALL, HARNESS_CALL]);
    assert_each_call_ran_at_the_root_with_the_childs_environment(&stand);
}

/// Each logged call started at the root, the variables of a `cargo run` removed and `CARGO_HOME` kept, and with
/// `PWD` naming the root as its process received it wherever the stand-in read it; on Linux an unread one fails.
fn assert_each_call_ran_at_the_root_with_the_childs_environment(stand: &Stand) {
    let root = root().display().to_string();
    let received = format!("={root}");
    let unset = "unset";
    let log = stand.log();
    assert!(!log.is_empty(), "a call was logged");
    for line in log.lines() {
        let fields: Vec<&str> = line.split('|').collect();
        if cfg!(target_os = "linux") {
            assert_ne!(
                fields[2], "unread",
                "the stand-in read no /proc/$$/environ, so the received PWD is unchecked: {line}"
            );
        }
        let pwd = if fields.get(2) == Some(&"unread") {
            "unread"
        } else {
            &*received
        };
        assert_eq!(
            fields[1..],
            [
                &*root,
                pwd,
                unset,
                unset,
                unset,
                unset,
                unset,
                unset,
                "kept-home"
            ],
            "{line}"
        );
    }
}

#[test]
fn a_failed_check_replays_the_run_on_standard_error_behind_its_line() {
    let stand = Stand::new("fail");
    let output = stand.run((PROBE, 0), (FAILED, "tool's standard error\n", 1));
    let fail = format!("{PREFIX}FAIL \"i3: settled wait refuses every move\"\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), fail);
    let replay = format!("{PROBE}{FAILED}tool's standard error\n");
    assert_eq!(String::from_utf8_lossy(&output.stderr), replay);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn an_incomplete_command_is_unrun_and_replays_its_run() {
    let stand = Stand::new("incomplete");
    let build = "error: could not compile `tod-core`\n";
    let output = stand.run((PROBE, 0), ("Compiling tod-core\n", build, 1));
    let line = format!("{PREFIX}UNRUN no complete run, exit 1\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), line);
    let replay = format!("{PROBE}Compiling tod-core\n{build}");
    assert_eq!(String::from_utf8_lossy(&output.stderr), replay);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stand.calls(), [PROBE_CALL, HARNESS_CALL]);
}

#[test]
fn a_probe_that_ends_nonzero_or_off_its_pin_is_unrun_and_starts_no_command() {
    let kani = "Kani Rust Verifier 0.68.0 (cargo plugin)";
    for (name, probe, status, cause) in [
        ("nonzero", PROBE.to_string(), 1, "kani absent".to_string()),
        ("empty", String::new(), 0, "kani absent".to_string()),
        (
            "off",
            "Kani Rust Verifier 0.69.0 (cargo plugin)\nCBMC 6.11.0\n".to_string(),
            0,
            "kani Kani Rust Verifier 0.69.0 (cargo plugin), pinned 0.68.0".to_string(),
        ),
        (
            "suffix",
            format!("{kani}\nCBMC 6.11.0-rc.1\n"),
            0,
            "cbmc CBMC 6.11.0-rc.1, pinned 6.11.0".to_string(),
        ),
        (
            "annotated",
            format!("{kani}\nCBMC 6.12.0 (expected 6.11.0)\n"),
            0,
            "cbmc CBMC 6.12.0 (expected 6.11.0), pinned 6.11.0".to_string(),
        ),
        (
            "annotated-kani",
            "Kani Rust Verifier 0.68.0-rc.1 (based on 0.68.0)\nCBMC 6.11.0\n".to_string(),
            0,
            "kani Kani Rust Verifier 0.68.0-rc.1 (based on 0.68.0), pinned 0.68.0".to_string(),
        ),
    ] {
        let stand = Stand::new(name);
        let output = stand.run((&probe, status), (PASS, "", 0));
        let line = format!("{PREFIX}UNRUN {cause}\n");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{name}");
        assert!(output.stderr.is_empty(), "{name}: {output:?}");
        assert_eq!(output.status.code(), Some(2), "{name}");
        assert_eq!(stand.calls(), [PROBE_CALL], "{name}");
    }
    let stand = Stand::new("probe-on-stderr");
    let mut command = stand.command(("", 0), (PASS, "", 0));
    let output = command.env("STAND_PROBE_ERR", PROBE).output().unwrap();
    let line = format!("{PREFIX}UNRUN kani absent\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), line);
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stand.calls(), [PROBE_CALL]);
}

#[test]
fn a_run_off_its_pin_behind_a_probe_on_it_is_unrun_and_replays_its_run() {
    let kani = "Kani Rust Verifier 0.69.0 (cargo plugin)";
    let cbmc = "CBMC 6.12.0";
    let off_kani = format!("kani {kani}, pinned 0.68.0");
    let off_cbmc = format!("cbmc {cbmc}, pinned 6.11.0");
    let build = "error: could not compile `tod-core`\n";
    for (name, banner, run, cause) in [
        (
            "kani-off",
            format!("{kani}\nCBMC 6.11.0\n"),
            (PASS, "", 0),
            off_kani,
        ),
        (
            "cbmc-off",
            format!("{}\n{cbmc}\n", PROBE.lines().next().unwrap()),
            (FAILED, "", 1),
            off_cbmc,
        ),
        (
            "no-banner",
            String::new(),
            (PASS, "", 0),
            "kani absent from the command's standard output".to_string(),
        ),
        (
            "banner-on-stderr",
            String::new(),
            (PASS, PROBE, 0),
            "kani absent from the command's standard output".to_string(),
        ),
        (
            "failed-banner-on-stderr",
            String::new(),
            (FAILED, PROBE, 1),
            "kani absent from the command's standard output".to_string(),
        ),
        (
            "incomplete",
            String::new(),
            (build, "", 1),
            "no complete run, exit 1".to_string(),
        ),
    ] {
        let stand = Stand::new(name);
        let output = stand
            .command((PROBE, 0), run)
            .env("STAND_BANNER", &banner)
            .output()
            .unwrap();
        let line = format!("{PREFIX}UNRUN {cause}\n");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{name}");
        let replay = format!("{banner}{}{}", run.0, run.1);
        assert_eq!(String::from_utf8_lossy(&output.stderr), replay, "{name}");
        assert_eq!(output.status.code(), Some(2), "{name}");
        assert_eq!(stand.calls(), [PROBE_CALL, HARNESS_CALL], "{name}");
    }
}

#[test]
fn a_binary_built_in_another_checkout_is_refused_before_any_probe() {
    let stand = Stand::new("elsewhere");
    let refusal = format!(
        "formal: built in {:?}, run in \"/elsewhere/crates/xtask\"\n",
        env!("CARGO_MANIFEST_DIR")
    );
    let record = record_bytes();
    for args in [
        &["formal", "--row", "i3-wait-settles-once"][..],
        &["formal"],
        &["formal", "--record"],
        &["formal", "--line", "kani-i3"],
    ] {
        // A failing probe leaves a lane unpassed, so a run past the refusal writes no record either.
        let mut command = stand.bare(("", 1), (PASS, "", 0));
        let output = command
            .args(args)
            .env("CARGO_MANIFEST_DIR", "/elsewhere/crates/xtask")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stderr), refusal, "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stand.calls().is_empty(), "{args:?}");
    }
    assert_eq!(record_bytes(), record);
    let odd = "/else\"where\n\\x/crates/xtask";
    let output = stand
        .bare((PROBE, 0), (PASS, "", 0))
        .arg("formal")
        .env("CARGO_MANIFEST_DIR", odd)
        .output()
        .unwrap();
    let escaped = "run in \"/else\\\"where\\n\\\\x/crates/xtask\"\n";
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.ends_with(escaped) && err.lines().count() == 1, "{err}");
    assert_eq!(output.status.code(), Some(2));
    assert!(stand.calls().is_empty());
    let mut direct = stand.command(("", 1), (PASS, "", 0));
    let output = direct.env_remove("CARGO_MANIFEST_DIR").output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{PREFIX}UNRUN kani absent\n")
    );
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stand.calls(), [PROBE_CALL]);
}

#[test]
fn a_refusal_ends_with_status_2_where_standard_error_is_unwritable() {
    let record = record_bytes();
    for (args, refusal) in [
        (
            &["formal", "--record", "--row", "i6-fencing"][..],
            USAGE_LINE,
        ),
        (
            &["formal", "--row", "model-code-link"],
            "formal: no lane judges the row model-code-link\n",
        ),
        (
            &["formal", "--line", "kani-i9"],
            "formal: no lane named kani-i9\n",
        ),
        (
            &["formal", "--line", "kani-i3"],
            "formal: no line of the lane kani-i3 in the runner's form\n",
        ),
    ] {
        let command = || {
            let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
            // An empty `PATH` starts no tool, so a run past the refusal writes no record either.
            command
                .args(args)
                .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
                .env("PATH", "");
            command
        };
        let output = command().output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stderr), refusal, "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let refused_into = |sink: Stdio, shown: &str| {
            let output = command().stderr(sink).output().unwrap();
            assert_eq!(output.status.code(), Some(2), "{args:?}, {shown}");
            assert!(output.stdout.is_empty(), "{args:?}, {shown}");
        };
        let read_only = fs::File::open(root().join("Cargo.toml")).unwrap();
        refused_into(read_only.into(), "a read-only file");
        let full = fs::OpenOptions::new().write(true).open("/dev/full");
        assert!(
            full.is_ok() || !cfg!(target_os = "linux"),
            "/dev/full opens on Linux"
        );
        if let Ok(full) = full {
            refused_into(full.into(), "/dev/full");
        }
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        refused_into(writer.into(), "a pipe with no reader");
    }
    assert_eq!(record_bytes(), record);
}

/// A full run's standard output holds the lane lines `lanes`, then the digest record's lines. These compare the
/// checkout's own record, so they read current or stale by the tree, and the status follows them: `lane_status`
/// beside `formal: digests current`, 1 beside stale lines. This is a smoke check of a full run's shape: the
/// ordinary tests take no part in the record's currency, and the unit tests of `formal::run` hold the record
/// lines, their order and their status over a temporary tree.
fn assert_full_run(output: &Output, lanes: &str, lane_status: i32) {
    let out = String::from_utf8_lossy(&output.stdout);
    let rest = out.strip_prefix(lanes).unwrap_or_else(|| panic!("{out}"));
    let current = rest == "formal: digests current\n";
    let stale = !rest.is_empty()
        && rest
            .lines()
            .all(|l| l.starts_with("formal: digest stale: "));
    assert!(current || stale, "{rest}");
    let status = if current { lane_status } else { 1 };
    assert_eq!(output.status.code(), Some(status), "{out}");
}

/// The model lane's two quint calls and the `unshare` between them: the probe and the check each in one new
/// scratch directory under the stand's `tmp`, with `TMPDIR` inside it, and the model named by its whole path.
fn assert_model_calls(stand: &Stand) {
    let calls = stand.quint_calls();
    assert_eq!(calls.len(), 3, "{calls:?}");
    let model = root().join("quint/tod_kernel.qnt");
    let check = format!(
        "verify {} --main main --backend tlc --apalache-version 0.63.0 --invariants i2 i3 i6",
        model.display()
    );
    let unshare = format!(
        "unshare --user --map-root-user --net -- sh -c ip link set lo up && exec \"$@\" sh quint {check}"
    );
    assert_eq!(calls[1], unshare);
    let (probe, run) = (
        calls[0].split('|').collect::<Vec<_>>(),
        calls[2].split('|').collect::<Vec<_>>(),
    );
    assert_eq!((probe[0], run[0]), ("--version", check.as_str()));
    let tmp = fs::canonicalize(stand.dir.join("tmp")).unwrap();
    let scratch = probe[1];
    let name = scratch
        .strip_prefix(&format!("{}/", tmp.display()))
        .unwrap_or_else(|| panic!("{scratch}"));
    assert!(
        name.starts_with("tod-formal-") && !name.contains('/'),
        "{name}"
    );
    let home = stand.dir.join("home").display().to_string();
    let fields = [scratch, &format!("{scratch}/tmp"), "0", &home];
    assert_eq!(&probe[1..], fields);
    assert_eq!(&run[1..], fields);
}

#[test]
fn a_run_of_every_row_probes_ahead_of_each_lanes_own_harness_and_reads_each_lanes_own_run() {
    let stand = Stand::new("all");
    let output = stand
        .bare((PROBE, 0), (PASS, "", 0))
        .arg("formal")
        .output()
        .unwrap();
    let lines = format!("{I2_PREFIX}pass\n{PREFIX}pass\n{I6_PREFIX}pass\n{MODEL_PREFIX}pass\n");
    assert_full_run(&output, &lines, 0);
    assert!(output.stderr.is_empty(), "{output:?}");
    let calls = [
        PROBE_CALL,
        I2_CALL,
        PROBE_CALL,
        HARNESS_CALL,
        PROBE_CALL,
        I6_CALL,
    ];
    assert_eq!(stand.calls(), calls);
    assert_each_call_ran_at_the_root_with_the_childs_environment(&stand);
    assert_model_calls(&stand);

    // Each run with a lane that does not pass goes on to its last lane, with its six calls of cargo and the
    // model's three: the third lane failing, the first failing ahead of three passing lanes, and the second
    // reading UNRUN, its harness's standard output empty, ahead of two.
    let (i6_short, i2_short) = (
        I6_PASS.replace("6 of 6", "5 of 6"),
        I2_PASS.replace("8 of 8", "7 of 8"),
    );
    let i6_fail = format!("{I6_PREFIX}FAIL covers 5 of 6, pinned 6\n");
    let i2_fail = format!("{I2_PREFIX}FAIL covers 7 of 8, pinned 8\n");
    let i3_unrun = format!("{PREFIX}UNRUN no complete run, exit 0\n");
    let (i2, i3) = (format!("{I2_PREFIX}pass\n"), format!("{PREFIX}pass\n"));
    let (i6, model) = (
        format!("{I6_PREFIX}pass\n"),
        format!("{MODEL_PREFIX}pass\n"),
    );
    for (name, (variable, out), lanes, lane_status, replay) in [
        (
            "all-one-fails",
            ("STAND_OUT_I6", &*i6_short),
            [&*i2, &i3, &i6_fail, &model].concat(),
            1,
            format!("{PROBE}{i6_short}"),
        ),
        (
            "all-first-fails",
            ("STAND_OUT_I2", &*i2_short),
            [&*i2_fail, &i3, &i6, &model].concat(),
            1,
            format!("{PROBE}{i2_short}"),
        ),
        (
            "all-second-unrun",
            ("STAND_OUT", ""),
            [&*i2, &i3_unrun, &i6, &model].concat(),
            2,
            PROBE.to_string(),
        ),
    ] {
        let stand = Stand::new(name);
        let mut command = stand.bare((PROBE, 0), (PASS, "", 0));
        let output = command.arg("formal").env(variable, out).output().unwrap();
        assert_full_run(&output, &lanes, lane_status);
        assert_eq!(String::from_utf8_lossy(&output.stderr), replay, "{name}");
        assert_eq!(stand.calls(), calls, "{name}");
        assert_model_calls(&stand);
    }

    for (row, prefix, call) in [
        ("i2-operation-identity", I2_PREFIX, I2_CALL),
        ("i2-operation-state", I2_PREFIX, I2_CALL),
        ("i6-fencing", I6_PREFIX, I6_CALL),
    ] {
        let stand = Stand::new(row);
        let output = stand
            .bare((PROBE, 0), (PASS, "", 0))
            .args(["formal", "--row", row])
            .output()
            .unwrap();
        let line = format!("{prefix}pass\n");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{row}");
        assert!(output.stderr.is_empty(), "{row}: {output:?}");
        assert_eq!(output.status.code(), Some(0), "{row}");
        assert_eq!(stand.calls(), [PROBE_CALL, call], "{row}");
        assert_each_call_ran_at_the_root_with_the_childs_environment(&stand);
        assert!(stand.quint_calls().is_empty(), "{row}");
    }
}

/// A case of the model's row: its name, the stand's variables it sets, the lane's verdict text, the status, and
/// the replayed standard output and standard error where the check ran.
type ModelCase<'a> = (
    &'a str,
    Vec<(&'a str, &'a str)>,
    &'a str,
    i32,
    Option<(&'a str, &'a str)>,
);

/// A model row runs the model lane alone, from any directory, and compares no record. A probe that fails, the
/// first in the order quint, apalache, listener, starts no check; a violation, another count, a cut log, the
/// checker's lines on standard error alone and another Apalache in the check's own line each replay the run.
#[test]
fn a_model_row_runs_the_model_lane_alone_and_its_probes_come_before_the_check() {
    for row in ["model-i2", "model-i3", "model-i6"] {
        let stand = Stand::new(row);
        let output = stand
            .bare((PROBE, 0), (PASS, "", 0))
            .current_dir(root().join("crates/tod-core"))
            .args(["formal", "--row", row])
            .output()
            .unwrap();
        let line = format!("{MODEL_PREFIX}pass\n");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line);
        assert!(output.stderr.is_empty(), "{output:?}");
        assert_eq!(output.status.code(), Some(0));
        assert!(stand.calls().is_empty());
        assert_model_calls(&stand);
    }
    let found = "Error: Invariant q_inv is violated.\n[violation] Found an issue (2040ms).\n";
    let violation = format!("{APALACHE_LINE}{found}");
    let other = MODEL_PASS.replace("5690695 distinct", "5690694 distinct");
    let cut = MODEL_PASS.replace("Model checking completed. No error has been found.\n", "");
    let counted = MODEL_PASS.replace(APALACHE_LINE, "");
    let older = MODEL_PASS.replace("0.63.0 |", "0.62.4 |");
    let older_line = format!(
        "UNRUN apalache {}, pinned 0.63.0",
        older.lines().next().unwrap()
    );
    let version_off = ("STAND_QUINT_VERSION", "quint 0.36.0\n");
    let no_home = ("QUINT_HOME", "empty-home");
    let off = "UNRUN quint quint 0.36.0, pinned 0.35.0";
    let listener = ("STAND_SS", "LISTEN 0 4096 *:8822 *:*\n");
    let cases: Vec<ModelCase> = vec![
        ("version", vec![version_off], off, 2, None),
        (
            "version-status",
            vec![("STAND_QUINT_VERSION_STATUS", "1")],
            "UNRUN quint absent",
            2,
            None,
        ),
        ("home", vec![no_home], "UNRUN apalache absent", 2, None),
        ("version-and-home", vec![version_off, no_home], off, 2, None),
        (
            "listener",
            vec![listener],
            "UNRUN a listener on *:8822",
            2,
            None,
        ),
        (
            "violation",
            vec![("STAND_QUINT_OUT", &violation), ("STAND_QUINT_STATUS", "1")],
            "FAIL violation of q_inv",
            1,
            Some((&violation, "")),
        ),
        (
            "count",
            vec![("STAND_QUINT_OUT", &other)],
            "FAIL states 5690694, pinned 5690695",
            1,
            Some((&other, "")),
        ),
        (
            "cut",
            vec![("STAND_QUINT_OUT", &cut)],
            "UNRUN no complete run, exit 0",
            2,
            Some((&cut, "")),
        ),
        (
            "stderr",
            vec![
                ("STAND_QUINT_OUT", APALACHE_LINE),
                ("STAND_QUINT_ERR", &counted),
            ],
            "UNRUN no complete run, exit 0",
            2,
            Some((APALACHE_LINE, &counted)),
        ),
        (
            "apalache",
            vec![("STAND_QUINT_OUT", &older)],
            &older_line,
            2,
            Some((&older, "")),
        ),
    ];
    for (name, envs, line, status, replay) in cases {
        let stand = Stand::new(name);
        let mut command = stand.bare((PROBE, 0), (PASS, "", 0));
        command.args(["formal", "--row", "model-i3"]);
        for (key, value) in envs {
            match key {
                "QUINT_HOME" => command.env(key, stand.dir.join(value)),
                _ => command.env(key, value),
            };
        }
        let output = command.output().unwrap();
        let shown = String::from_utf8_lossy(&output.stdout);
        assert_eq!(shown, format!("{MODEL_PREFIX}{line}\n"), "{name}");
        assert_eq!(output.status.code(), Some(status), "{name}");
        let (out, err) = replay.unwrap_or(("", ""));
        let replayed = format!("{out}{err}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), replayed, "{name}");
        let calls = if replay.is_some() { 3 } else { 1 };
        assert_eq!(stand.quint_calls().len(), calls, "{name}");
    }
}

/// A scratch directory that cannot be made ends the run with its one line and status 2, ahead of any lane,
/// for the model's row and for a full run, whose Kani lanes stand ahead of the model's.
#[test]
fn a_scratch_directory_that_cannot_be_made_ends_the_run_before_any_lane() {
    for args in [&["formal", "--row", "model-i2"][..], &["formal"]] {
        let stand = Stand::new("scratch");
        let missing = stand.dir.join("tmp/missing");
        let output = stand
            .bare((PROBE, 0), (PASS, "", 0))
            .args(args)
            .env("TMPDIR", &missing)
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&output.stderr);
        let start = format!(
            "formal: scratch directory {}/tod-formal-",
            missing.display()
        );
        let end = ": No such file or directory (os error 2)\n";
        assert!(err.starts_with(&start) && err.ends_with(end), "{err}");
        assert_eq!(err.lines().count(), 1, "{err}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert_eq!(output.status.code(), Some(2));
        assert!(stand.calls().is_empty() && stand.quint_calls().is_empty());
    }
}

const I2_FAILED: &str = "Failed Checks: \"i2: one operation id holds one identity\"\nVERIFICATION:- FAILED\n\
Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";

#[test]
fn each_i2_row_reads_the_i2_lanes_own_failed_run_as_fail_beside_other_lanes_passing_text() {
    for row in ["i2-operation-identity", "i2-operation-state"] {
        let stand = Stand::new(row);
        let output = stand
            .bare((PROBE, 0), (PASS, "", 1))
            .args(["formal", "--row", row])
            .env("STAND_OUT_I2", I2_FAILED)
            .output()
            .unwrap();
        let line = format!("{I2_PREFIX}FAIL \"i2: one operation id holds one identity\"\n");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{row}");
        let replay = format!("{PROBE}{I2_FAILED}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), replay, "{row}");
        assert_eq!(output.status.code(), Some(1), "{row}");
        assert_eq!(stand.calls(), [PROBE_CALL, I2_CALL], "{row}");
    }
}

/// The stand-in of the second case answers the probe, then names an interpreter that does not exist on its
/// first line, so the command's `cargo` fails to start. Its one line is read whole before it runs.
const STARTS_ONCE: &str = "#!/bin/sh\nprintf '%s:%s\\n' \"$#\" \"$*\" >> \"$STAND_DIR/calls\"; \
printf '%s' \"$STAND_PROBE\"; printf '#!/nonexistent/interpreter\\n' > \"$0\"; exit 0\n";

#[test]
fn a_cargo_that_fails_to_start_is_unrun_at_the_probe_and_at_the_command() {
    let stand = Stand::new("no-cargo");
    fs::remove_file(stand.dir.join("cargo")).unwrap();
    let output = stand
        .command((PROBE, 0), (PASS, "", 0))
        .env("PATH", &stand.dir)
        .output()
        .unwrap();
    let line = format!("{PREFIX}UNRUN kani absent\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), line);
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.status.code(), Some(2));
    assert!(stand.calls().is_empty());

    let stand = Stand::new("cargo-starts-once");
    fs::write(stand.dir.join("cargo"), STARTS_ONCE).unwrap();
    let output = stand
        .command((PROBE, 0), (PASS, "", 0))
        .env("PATH", &stand.dir)
        .output()
        .unwrap();
    let line = format!("{PREFIX}UNRUN no complete run, exit none\n");
    assert_eq!(String::from_utf8_lossy(&output.stdout), line);
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stand.calls(), [PROBE_CALL]);
}

#[test]
fn a_command_line_out_of_form_is_refused_with_the_usage_line_before_any_probe() {
    let stand = Stand::new("usage");
    for (args, refusal) in [
        (&[][..], USAGE_LINE),
        (&["formal", "--record", "--row", "i6-fencing"], USAGE_LINE),
        (&["formal", "--row", "i6-fencing", "--record"], USAGE_LINE),
        (&["formal", "--row"], USAGE_LINE),
        (
            &["formal", "--row", "i3-wait-settles-once", "x"],
            USAGE_LINE,
        ),
        (
            &["formal", "--row", "model-code-link"],
            "formal: no lane judges the row model-code-link\n",
        ),
        (&["formal", "--line"], USAGE_LINE),
        (&["formal", "--line", "kani-i3", "x"], USAGE_LINE),
        (
            &["formal", "--line", "kani-i9\nx"],
            "formal: no lane named kani-i9\\nx\n",
        ),
    ] {
        let record = record_bytes();
        // A failing probe leaves a lane unpassed, so a run past the refusal writes no record either.
        let mut command = stand.bare(("", 1), (PASS, "", 0));
        let output = command.args(args).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stderr), refusal, "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(stand.calls().is_empty(), "{args:?}");
        assert_eq!(record_bytes(), record, "{args:?}");
    }
}

/// The checkout's digest record as it stands, or `None` where it cannot be read.
fn record_bytes() -> Option<Vec<u8>> {
    fs::read(root().join("verification/digests.json")).ok()
}

/// The stand-in that writes each stream with `%b`, so a case's text names a byte by its octal escape: `\0377`
/// for the byte 255, `\0000` for the byte 0.
fn escaping_stand(name: &str) -> Stand {
    let stand = Stand::new(name);
    let script = STAND_IN
        .replace("printf '%s' ", "printf '%b' ")
        .replace("printf '%s%s' ", "printf '%b%b' ");
    assert_eq!(script.matches("printf '%b").count(), 4);
    fs::write(stand.dir.join("cargo"), script).unwrap();
    stand
}

/// The bytes the escaping stand-in writes for a text: `\0` and three octal digits as one byte.
fn written(text: &str) -> Vec<u8> {
    let mut parts = text.split("\\0");
    let mut bytes = parts.next().unwrap().as_bytes().to_vec();
    for part in parts {
        let (octal, rest) = part.split_at(3);
        bytes.push(u8::from_str_radix(octal, 8).unwrap());
        bytes.extend_from_slice(rest.as_bytes());
    }
    bytes
}

/// Runs one case through the escaping stand and holds its exact line, its status 2 and its calls; a case that
/// ran the command replays the run's bytes on standard error, and the probe's case replays nothing.
fn assert_unrun_naming_the_stream(case: (&str, &str, (&str, &str, i32), &str, &[&str])) {
    let (name, probe, run, cause, calls) = case;
    let stand = escaping_stand(name);
    let output = stand.run((probe, 0), run);
    let line = format!("{PREFIX}UNRUN {cause}\n");
    assert_eq!(output.stdout, line.as_bytes(), "{name}: {output:?}");
    let replay = match calls {
        [_] => Vec::new(),
        _ => written(&format!("{PROBE}{}{}", run.0, run.1)),
    };
    assert_eq!(output.stderr, replay, "{name}");
    assert_eq!(output.status.code(), Some(2), "{name}");
    assert_eq!(stand.calls(), calls, "{name}");
}

/// A stream whose bytes are no valid UTF-8 reads `UNRUN` with the stream's name: the probe's ahead of rules 3
/// and 4 with no command started, the command's ahead of the reader. The byte 255 stands in place of the `I`
/// of the unwinding warning, which a lossy decode let pass.
#[test]
fn a_stream_that_is_no_valid_utf8_is_unrun_and_names_the_stream() {
    let warning =
        "**** WARN\\0377NG: Use --unwinding-assertions to obtain sound verification results\n";
    let (probe, out) = (format!("{PROBE}{warning}"), format!("{PASS}{warning}"));
    let (probe_only, both) = (&[PROBE_CALL][..], &[PROBE_CALL, HARNESS_CALL][..]);
    for case in [
        (
            "probe-utf8",
            &*probe,
            (PASS, "", 0),
            "probe's standard output not UTF-8",
            probe_only,
        ),
        (
            "out-utf8",
            PROBE,
            (&*out, "", 0),
            "command's standard output not UTF-8",
            both,
        ),
        (
            "err-utf8",
            PROBE,
            (PASS, warning, 0),
            "command's standard error not UTF-8",
            both,
        ),
    ] {
        assert_unrun_naming_the_stream(case);
    }
}

/// A stream that holds a byte 0 reads `UNRUN` with the stream's name, so the lane's line holds no NUL: a
/// failed check's detail with the byte on standard output, the byte on standard error behind a failed run,
/// and the byte inside the probe's kani line.
#[test]
fn a_stream_that_holds_a_nul_byte_is_unrun_and_names_the_stream() {
    let held = FAILED.replace("settled wait", "settled\\0000 wait");
    let probe = PROBE.replace("(cargo plugin)", "(cargo\\0000 plugin)");
    let err = "tool's standard error\\0000\n";
    let (probe_only, both) = (&[PROBE_CALL][..], &[PROBE_CALL, HARNESS_CALL][..]);
    for case in [
        (
            "probe-nul",
            &*probe,
            (PASS, "", 0),
            "probe's standard output holds a NUL byte",
            probe_only,
        ),
        (
            "out-nul",
            PROBE,
            (&*held, "", 1),
            "command's standard output holds a NUL byte",
            both,
        ),
        (
            "err-nul",
            PROBE,
            (FAILED, err, 1),
            "command's standard error holds a NUL byte",
            both,
        ),
    ] {
        assert_unrun_naming_the_stream(case);
    }
}

/// `--line <lane>` reads the line on standard input and prints its verdict word with status 0, or refuses it with
/// one line on standard error and status 2; it starts no tool, makes no scratch directory, even for the model's
/// lane, and reads no record. A failed write of the word ends 2.
#[test]
fn the_line_check_judges_its_standard_input_and_starts_no_tool() {
    let stand = Stand::new("line");
    let missing = stand.dir.join("tmp/missing");
    let record = record_bytes();
    let check = |lane: &str, input: &str, sink: Option<Stdio>| {
        let mut command = stand.bare((PROBE, 0), (PASS, "", 0));
        command
            .args(["formal", "--line", lane])
            .env("TMPDIR", &missing)
            .stdin(Stdio::piped())
            .stdout(sink.unwrap_or_else(Stdio::piped))
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        std::io::Write::write_all(&mut stdin, input.as_bytes()).unwrap();
        drop(stdin);
        child.wait_with_output().unwrap()
    };
    let refusal = |lane: &str| format!("formal: no line of the lane {lane} in the runner's form\n");
    for (lane, input, word) in [
        ("kani-i3", format!("{PREFIX}pass\n"), "pass\n"),
        ("kani-i3", format!("{PREFIX}FAIL \"x\"\n"), "FAIL\n"),
        ("kani-i3", format!("{PREFIX}UNRUN kani absent\n"), "UNRUN\n"),
        ("model", format!("{MODEL_PREFIX}pass\n"), "pass\n"),
    ] {
        let output = check(lane, &input, None);
        assert_eq!(String::from_utf8_lossy(&output.stdout), word, "{input}");
        assert!(output.stderr.is_empty(), "{input}: {output:?}");
        assert_eq!(output.status.code(), Some(0), "{input}");
    }
    for (lane, input) in [
        ("kani-i3", format!("{PREFIX}pass")),
        ("kani-i3", format!("{MODEL_PREFIX}pass\n")),
        ("model", format!("{MODEL_PREFIX}pass\n\n")),
        ("kani-i3", String::new()),
    ] {
        let output = check(lane, &input, None);
        assert!(output.stdout.is_empty(), "{input:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            refusal(lane),
            "{input:?}"
        );
        assert_eq!(output.status.code(), Some(2), "{input:?}");
    }
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    assert!(
        full.is_ok() || !cfg!(target_os = "linux"),
        "/dev/full opens on Linux"
    );
    if let Ok(full) = full {
        let output = check("kani-i3", &format!("{PREFIX}pass\n"), Some(full.into()));
        assert_eq!(
            output.status.code(),
            Some(2),
            "a word that standard output does not take"
        );
    }
    assert!(stand.calls().is_empty() && stand.quint_calls().is_empty());
    assert!(!missing.exists());
    assert_eq!(record_bytes(), record);
}
