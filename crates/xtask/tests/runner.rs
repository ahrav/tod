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
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "../src/lanes.rs"]
#[allow(dead_code, reason = "the tests read each lane's name and file set")]
mod lanes;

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
const USAGE_LINE: &str = "usage: cargo xtask formal [--row <ledger row id> | --record]\n";

/// `quint-calls` records invocations of `unshare`, `ss`, and `quint` in execution order, each argument in
/// angle brackets. `quint` appends `|`-separated fields for its physical working directory and selected
/// environment variables.
const UNSHARE: &str = "#!/bin/sh\nprintf 'unshare' >> \"$STAND_DIR/quint-calls\"\n\
printf ' <%s>' \"$@\" >> \"$STAND_DIR/quint-calls\"\necho >> \"$STAND_DIR/quint-calls\"\n\
while [ \"$#\" -gt 0 ] && [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n";
const IP: &str = "#!/bin/sh\nexit 0\n";
const MOUNT: &str = "#!/bin/sh\nprintf 'mount' >> \"$STAND_DIR/quint-calls\"\n\
printf ' <%s>' \"$@\" >> \"$STAND_DIR/quint-calls\"\necho >> \"$STAND_DIR/quint-calls\"\n";
const SS: &str = "#!/bin/sh\nprintf 'ss' >> \"$STAND_DIR/quint-calls\"\n\
printf ' <%s>' \"$@\" >> \"$STAND_DIR/quint-calls\"\necho >> \"$STAND_DIR/quint-calls\"\n\
printf '%b' \"$STAND_SS\"\nexit \"${STAND_SS_STATUS-0}\"\n";
const QUINT: &str = "#!/bin/sh\n\
if [ -r /proc/$$/environ ]; then received=$(tr '\\0' '\\n' < /proc/$$/environ | sed -n 's/^PWD=/=/p'); \
else received=unread; fi\n\
{ printf '%s' \"$0\"; printf ' <%s>' \"$@\"; \
printf '|%s|%s|%s|%s|%s|%s|%s|%s|%s|%s|%s|%s\\n' \"$(pwd -P)\" \"$received\" \"$TMPDIR\" \"${FORCE_COLOR-unset}\" \
\"${QUINT_HOME-unset}\" \"${OUT_DIR-unset}\" \"${RUN_DIR-unset}\" \"${CONFIG_FILE-unset}\" \"${APALACHE_JAR-unset}\" \
\"${grpc_proxy-unset}\" \"${https_proxy-unset}\" \"${http_proxy-unset}\"; } >> \"$STAND_DIR/quint-calls\"\n\
case \"$1\" in --version) printf '%b' \"$STAND_QUINT_VERSION\"; exit \"$STAND_QUINT_VERSION_STATUS\" ;; esac\n\
printf '%b' \"$STAND_QUINT_OUT\"; printf '%b' \"$STAND_QUINT_ERR\" >&2; exit \"$STAND_QUINT_STATUS\"\n";
const INHERITED: [(&str, &str); 7] = [
    ("OUT_DIR", "/stand-out"),
    ("RUN_DIR", "/stand-run"),
    ("CONFIG_FILE", "/stand-config.json"),
    ("APALACHE_JAR", "/stand.jar"),
    ("grpc_proxy", "http://proxy.invalid:3128"),
    ("https_proxy", "http://proxy.invalid:3129"),
    ("http_proxy", "http://proxy.invalid:3130"),
];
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
    let parents = || Path::new(env!("CARGO_MANIFEST_DIR")).parent()?.parent();
    let root = || fs::canonicalize(parents().unwrap()).unwrap();
    ROOT.get_or_init(root).clone()
}

/// The plain names a stand makes in its directory: the stand-ins, the link to the root and the logs the
/// stand-ins write when they run.
const NAMES: [&str; 12] = [
    "cargo",
    "mount",
    "root-link",
    "calls",
    "unshare",
    "ip",
    "ss",
    "quint",
    "quint-calls",
    ".quint",
    "hop",
    "hop-home",
];

/// The directories a stand makes, each removed empty, the innermost first: the model's scratch directory
/// stands in `tmp` while a run lasts, so a run that leaves it fails the case's end.
const DIRS: [&str; 8] = [
    "home/apalache-dist-0.63.0/apalache/bin",
    "home/apalache-dist-0.63.0/apalache",
    "home/apalache-dist-0.63.0",
    "home",
    "empty-home",
    "tmp/deep",
    "tmp",
    "sp ace",
];

/// Makes `dir` new: the case fails with a line that names the path where the name already stands.
fn new_dir(dir: &Path) {
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(dir) {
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
    made: (u64, u64),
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
        let made = fs::symlink_metadata(&dir)
            .map(|m| (m.dev(), m.ino()))
            .unwrap();
        let stand = Stand { dir, made };
        for (name, script) in [
            ("cargo", STAND_IN),
            ("unshare", UNSHARE),
            ("ip", IP),
            ("mount", MOUNT),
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
        fs::write(stand.dir.join("calls"), "").unwrap();
        fs::write(stand.dir.join("quint-calls"), "").unwrap();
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
            .env("STAND_SS", SS_HEADER)
            .envs(INHERITED);
        command
    }

    fn quint_calls(&self) -> Vec<String> {
        let log = fs::read_to_string(self.dir.join("quint-calls")).unwrap();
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
        fs::read_to_string(self.dir.join("calls")).unwrap()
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
            let root = fs::symlink_metadata(&self.dir).map(|m| (m.dev(), m.ino()));
            assert_eq!(
                root.ok(),
                Some(self.made),
                "the stand's root is the one it made"
            );
            for dir in DIRS {
                let kind = fs::symlink_metadata(self.dir.join(dir)).map(|m| m.file_type());
                assert!(kind.is_ok_and(|kind| kind.is_dir()), "{dir}");
            }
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
        assert!(stand.quint_calls().is_empty(), "{args:?}");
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
            "formal: no line of the lane kani-i3 in the runner's form: no final line feed\n",
        ),
    ] {
        let command = || {
            let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
            // A `PATH` of one directory that does not exist starts no tool, so a run past the refusal writes no
            // record either.
            command
                .args(args)
                .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
                .env("PATH", "/nonexistent-tod-path");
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
        // The read end of a pipe is a descriptor open for reading alone; once it is gone, the write end has no
        // reader.
        let (reader, writer) = std::io::pipe().unwrap();
        refused_into(reader.into(), "the read end of a pipe");
        if let Some(full) = dev_full() {
            refused_into(full.into(), "/dev/full");
        }
        refused_into(writer.into(), "a pipe with no reader");
    }
    assert_eq!(record_bytes(), record);
}

/// After `lanes`, a current digest record preserves `lane_status`; one or more stale diagnostics yield exit
/// status 1.
fn assert_full_run(output: &Output, lanes: &str, lane_status: i32) {
    let out = String::from_utf8_lossy(&output.stdout);
    let rest = out.strip_prefix(lanes).unwrap_or_else(|| panic!("{out}"));
    let current = rest == "formal: digests current\n";
    let stale = !rest.is_empty() && rest.ends_with('\n') && rest.lines().all(stale_line);
    assert!(current || stale, "{rest}");
    let status = if current { lane_status } else { 1 };
    assert_eq!(output.status.code(), Some(status), "{out}");
}

/// `stale_line` accepts `formal: digest stale: ` followed by `<lane>`, `<lane>: <key>`, or
/// `verification/digests.json`. `lanes::LANES` supplies the lane names. A key contains one or more printable ASCII
/// characters other than `"` and `\`. The `<lane>: <key>` form allows exactly one `: ` separator.
fn stale_line(line: &str) -> bool {
    let plain = |text: &str| {
        let printable = |b: u8| (b' '..=b'~').contains(&b) && b != b'"' && b != b'\\';
        !text.is_empty() && text.bytes().all(printable)
    };
    let lane = |name: &str| lanes::LANES.iter().any(|lane| lane.name == name);
    match line.strip_prefix("formal: digest stale: ") {
        Some(named) => match named.split_once(": ") {
            Some((name, key)) => lane(name) && plain(key) && !key.contains(": "),
            None => lane(named) || named == "verification/digests.json",
        },
        None => false,
    }
}

#[test]
fn a_stale_line_names_a_lane_a_lanes_key_or_the_record_file() {
    for named in [
        "model",
        "model: claim",
        "model: quint/tod_kernel.qnt",
        "verification/digests.json",
    ] {
        assert!(
            stale_line(&format!("formal: digest stale: {named}")),
            "{named}"
        );
    }
    for lane in lanes::LANES {
        let (name, path) = (lane.name, lane.files()[0]);
        for named in [name.to_string(), format!("{name}: {path}")] {
            assert!(
                stale_line(&format!("formal: digest stale: {named}")),
                "{named}"
            );
        }
    }
    for line in [
        "formal: digest stale: not-a-lane",
        "formal: digest stale: not-a-lane: claim",
        "formal: digest stale: not-a-lane: quint/tod_kernel.qnt",
        "formal: digest stale: kani-i9: claim",
        "formal: digest stale: Model",
        "formal: digest stale: model ",
        "formal: digest stale: verification/digests.json: claim",
        "formal: digest stale: ",
        "formal: digest stale: model: ",
        "formal: digest stale: : claim",
        "formal: digest stale: model: a: b",
        "formal: digest stale: mo\"del",
        "formal: digest stale: model\t",
        "formal: digest stale: model: quint/tod\"kernel.qnt",
        "formal: digest stale: model: quint/tod_kernel.qnt\t",
        "formal: digests stale: model",
        "formal: subjects stale: kani_i6_fencing",
        "formal: digests current",
        " formal: digest stale: model",
    ] {
        assert!(!stale_line(line), "{line}");
    }
}

#[test]
fn a_full_run_whose_stale_line_names_no_lane_of_the_table_fails_the_check() {
    use std::os::unix::process::ExitStatusExt;
    let lanes = format!("{MODEL_PREFIX}pass\n");
    let run = |rest: &str| Output {
        status: std::process::ExitStatus::from_raw(1 << 8),
        stdout: format!("{lanes}{rest}").into_bytes(),
        stderr: Vec::new(),
    };
    let valid = "formal: digest stale: model\nformal: digest stale: model: claim\n\
                 formal: digest stale: model: quint/tod_kernel.qnt\n\
                 formal: digest stale: verification/digests.json\n";
    assert_full_run(&run(valid), &lanes, 0);
    let rest = format!("{valid}formal: digest stale: not-a-lane\n");
    let refused = run(&rest);
    let caught = std::panic::catch_unwind(|| assert_full_run(&refused, &lanes, 0));
    assert_eq!(*caught.unwrap_err().downcast::<String>().unwrap(), rest);
}

#[cfg(target_os = "linux")]
fn system_tool(name: &str) -> PathBuf {
    let dirs = std::env::var_os("PATH").unwrap();
    let executable = |file: &PathBuf| {
        fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let mut files = std::env::split_paths(&dirs).map(|dir| dir.join(name));
    let found = files.find(executable);
    std::path::absolute(found.unwrap_or_else(|| panic!("no {name} on the PATH"))).unwrap()
}

/// `sh -c` runs `BOUND` behind `unshare` with `mount` as `$0`, the bind's source as `$1`, its target as `$2`, the
/// test's mount namespace ID as `$3`, and the command and its arguments starting at `$4`. `BOUND` exits with
/// status 125 before `mount` if `readlink` fails, `ns` is empty or `ns` equals `$3`, and before the command if
/// `mount` fails or `$1` and `$2` name different directories.
#[cfg(target_os = "linux")]
const BOUND: &str = "ns=$(readlink /proc/self/ns/mnt) && [ -n \"$ns\" ] && [ \"$ns\" != \"$3\" ] || exit 125; \
\"$0\" --bind \"$1\" \"$2\" || exit 125; [ \"$1\" -ef \"$2\" ] || exit 125; shift 3; exec \"$@\"";

#[cfg(target_os = "linux")]
const NO_USER_NAMESPACE: &str = "TOD_TEST_NO_USER_NAMESPACE";
#[cfg(target_os = "linux")]
const PINS: &str =
    "tools:\n  - kani 0.68.0\n  - cbmc 6.11.0\n  - quint 0.35.0\n  - apalache 0.63.0\n";
#[cfg(target_os = "linux")]
const SUBJECTS: &str = "{\"harnesses\": {\"crates/tod-core/src/proofs.rs\": {\n\
\"kani_i2_operation_identity\": [\"crates/tod-core/src/machines.rs\", \"crates/tod-core/src/records/ids.rs\", \
\"crates/tod-core/src/records/operation.rs\", \"crates/tod-core/src/records/refs.rs\", \
\"crates/tod-core/src/records/states.rs\", \"crates/tod-core/src/records/values.rs\"],\n\
\"kani_i3_wait_settles_once\": [\"crates/tod-core/src/machines.rs\", \"crates/tod-core/src/records/states.rs\"],\n\
\"kani_i6_fencing\": [\"crates/tod-core/src/records/values.rs\"]\n\
}}}\n";

/// Each run starts the built runner in a user and mount namespace where `mount --bind` puts the stand's
/// `verification` directory over the checkout's.
#[cfg(target_os = "linux")]
#[test]
fn a_full_run_over_a_controlled_tree_whose_record_is_current_prints_digests_current_with_status_0()
{
    let stand = Stand::new("controlled");
    let record = record_bytes();
    let (held, ahead) = (stand.dir.join("verification"), stand.dir.join("ahead"));
    new_dir(&held);
    new_dir(&held.join("kani"));
    new_dir(&ahead);
    fs::write(held.join("project.yaml"), PINS).unwrap();
    fs::write(held.join("kani/subjects.json"), SUBJECTS).unwrap();
    let remove_held = || {
        remove_by_name(&ahead, &["readlink"]);
        remove_by_name(&held.join("kani"), &["subjects.json"]);
        remove_by_name(&held, &["project.yaml", "digests.json"]);
    };
    let (unshare, mount) = (system_tool("unshare"), system_tool("mount"));
    let (passing, logging) = (stand.dir.join("unshare"), stand.dir.join("mount"));
    let (over, spare) = (root().join("verification"), stand.dir.join("empty-home"));
    let own = fs::read_link("/proc/self/ns/mnt").unwrap();
    let in_tree = |unshare: &Path, mount: &Path, onto: &Path, command: Command| {
        let mut outer = Command::new(unshare);
        outer.args(["--user", "--map-root-user", "--mount", "--"]);
        outer.args(["sh", "-c", BOUND]).arg(mount);
        outer.arg(&held).arg(onto).arg(&own);
        outer.arg(command.get_program()).args(command.get_args());
        if let Some(dir) = command.get_current_dir() {
            outer.current_dir(dir);
        }
        for (key, value) in command.get_envs() {
            match value {
                Some(value) => outer.env(key, value),
                None => outer.env_remove(key),
            };
        }
        let (out, err, status) = captured(&mut outer);
        (String::from_utf8_lossy(&out).into_owned(), status, err)
    };
    let runner = |mode: &[&str]| {
        let mut command = stand.bare((PROBE, 0), (PASS, "", 0));
        command.args(mode);
        command
    };
    let prints = |path: &str| {
        let mut command = Command::new("sh");
        command.args(["-c", "echo started"]);
        command.env("STAND_DIR", &stand.dir).env("PATH", path);
        command
    };
    let mounts = || {
        let calls = stand.quint_calls();
        let mounts = calls.into_iter().filter(|call| call.starts_with("mount "));
        mounts.collect::<Vec<_>>()
    };
    let path = std::env::var("PATH").unwrap();
    let refused = (String::new(), Some(125), Vec::new());
    // The stand's `unshare` preserves the test's mount namespace, so `BOUND` exits at the namespace check.
    let same = in_tree(&passing, &logging, &spare, prints(&path));
    assert_eq!(same, refused);
    assert_eq!(mounts(), [""; 0]);
    assert!(stand.calls().is_empty(), "no runner started");
    assert_eq!(record_bytes(), record);
    let (_, probed, cause) = in_tree(&unshare, &mount, &spare, Command::new("true"));
    if probed != Some(0) {
        let cause = String::from_utf8_lossy(&cause);
        let waived = std::env::var_os(NO_USER_NAMESPACE).is_some_and(|set| set == "1");
        assert!(
            waived,
            "`unshare` gave no namespace with a mount, so no full run over the controlled tree ran: {}\n\
             set {NO_USER_NAMESPACE}=1 on a host that is known to give no such namespace",
            cause.trim_end()
        );
        eprintln!(
            "no namespace with a mount, so no full run over the controlled tree ran: {cause}"
        );
        remove_held();
        return;
    }
    let (failing, silent) = ("#!/bin/sh\necho 'mnt:[1]'\nexit 1\n", "#!/bin/sh\n");
    for readlink in [failing, silent] {
        fs::write(ahead.join("readlink"), readlink).unwrap();
        fs::set_permissions(ahead.join("readlink"), fs::Permissions::from_mode(0o755)).unwrap();
        let first = format!("{}:{path}", ahead.display());
        let unread = in_tree(&unshare, &logging, &spare, prints(&first));
        assert_eq!(unread, refused, "{readlink}");
        assert_eq!(mounts(), [""; 0], "{readlink}");
    }
    // If `mount` succeeds while source and target still name distinct directories, `BOUND` exits with status 125
    // before running the command.
    let unbound = in_tree(&unshare, &logging, &spare, prints(&path));
    assert_eq!(unbound, refused);
    let bind = format!("mount <--bind> <{}> <{}>", held.display(), spare.display());
    assert_eq!(mounts(), [bind]);
    assert!(stand.calls().is_empty(), "no runner started");
    assert_eq!(record_bytes(), record);
    let in_tree = |mode: &[&str]| {
        let (out, status, err) = in_tree(&unshare, &mount, &over, runner(mode));
        assert!(
            err.is_empty(),
            "{mode:?}: {}",
            String::from_utf8_lossy(&err)
        );
        (out, status)
    };
    let lanes = format!("{I2_PREFIX}pass\n{PREFIX}pass\n{I6_PREFIX}pass\n{MODEL_PREFIX}pass\n");
    let recorded = in_tree(&["formal", "--record"]);
    let written = format!("{lanes}formal: digests recorded\n");
    assert_eq!(recorded, (written, Some(0)));
    let current = format!("{lanes}formal: digests current\n");
    assert_eq!(in_tree(&["formal"]), (current, Some(0)));

    let text = String::from_utf8(bounded(&held.join("digests.json")).unwrap()).unwrap();
    let model = "[\"model\", \"quint/tod_kernel.qnt\", \"";
    let (head, rest) = text.split_once(model).unwrap();
    let (digest, tail) = rest.split_once('"').unwrap();
    let hex = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    assert!(digest.len() == 64 && digest.bytes().all(hex), "{digest}");
    let changed = format!("{head}{model}{}\"{tail}", "0".repeat(64));
    assert_ne!(changed, text);
    fs::write(held.join("digests.json"), changed).unwrap();
    let stale = format!("{lanes}formal: digest stale: model: quint/tod_kernel.qnt\n");
    assert_eq!(in_tree(&["formal"]), (stale, Some(1)));
    assert_eq!(record_bytes(), record);
    remove_held();
}

fn assert_model_calls(stand: &Stand) {
    let calls = stand.quint_calls();
    assert_eq!(calls.len(), 5, "{calls:?}");
    let quint = fs::canonicalize(stand.dir.join("quint")).unwrap();
    let quint = quint.display().to_string();
    let model = root().join("quint/tod_kernel.qnt").display().to_string();
    let check = [
        "verify",
        &model,
        "--main",
        "main",
        "--backend",
        "tlc",
        "--apalache-version",
        "0.63.0",
        "--invariants",
        "i2",
        "i3",
        "i6",
    ];
    let wrapped = |words: &[&str]| words.iter().map(|w| format!(" <{w}>")).collect::<String>();
    assert_eq!(calls[1], format!("ss{}", wrapped(&["-ltn"])));
    let shell = [
        "--user",
        "--map-root-user",
        "--net",
        "--mount",
        "--",
        "sh",
        "-c",
    ];
    let shell = [
        &shell[..],
        &[
            "ip link set lo up && mount -t tmpfs -o mode=0700 tmpfs tmp && exec \"$@\"",
            "sh",
            &quint,
        ],
    ]
    .concat();
    assert_eq!(
        calls[2],
        format!("unshare{}{}", wrapped(&shell), wrapped(&check))
    );
    let mount = ["-t", "tmpfs", "-o", "mode=0700", "tmpfs", "tmp"];
    assert_eq!(calls[3], format!("mount{}", wrapped(&mount)));
    let (probe, run) = (
        calls[0].split('|').collect::<Vec<_>>(),
        calls[4].split('|').collect::<Vec<_>>(),
    );
    assert_eq!(probe[0], format!("{quint}{}", wrapped(&["--version"])));
    assert_eq!(run[0], format!("{quint}{}", wrapped(&check)));
    let tmp = fs::canonicalize(stand.dir.join("tmp")).unwrap();
    let scratch = probe[1];
    let name = scratch
        .strip_prefix(&format!("{}/", tmp.display()))
        .unwrap_or_else(|| panic!("{scratch}"));
    assert!(
        name.starts_with("tod-formal-") && !name.contains('/'),
        "{name}"
    );
    let received = format!("={scratch}");
    let home = fs::canonicalize(stand.dir.join("home")).unwrap();
    let home = home.display().to_string();
    let fields = [scratch, &format!("{scratch}/tmp"), "0", &home];
    for call in [&probe, &run] {
        assert_eq!(call[1], scratch);
        assert!(call[2] == received || call[2] == "unread", "{call:?}");
        assert_eq!(&call[3..6], &fields[1..]);
    }
    let kept: Vec<&str> = INHERITED.iter().map(|(_, value)| *value).collect();
    assert_eq!(&probe[6..], kept);
    let config = format!("{scratch}/.apalache.json");
    let jar = format!("{home}/apalache-dist-0.63.0/apalache/lib/apalache.jar");
    let out = format!("{scratch}/tmp/out");
    let set = [&out, "unset", &config, &jar, "unset", "unset", "unset"];
    assert_eq!(&run[6..], set);
}

#[test]
fn a_run_of_every_row_probes_ahead_of_each_lanes_own_harness_and_reads_each_lanes_own_run() {
    let stand = Stand::new("all");
    let record = record_bytes();
    let output = stand
        .bare((PROBE, 0), (PASS, "", 0))
        .arg("formal")
        .output()
        .unwrap();
    let lines = format!("{I2_PREFIX}pass\n{PREFIX}pass\n{I6_PREFIX}pass\n{MODEL_PREFIX}pass\n");
    assert_full_run(&output, &lines, 0);
    assert_eq!(record_bytes(), record);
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
        assert_eq!(record_bytes(), record, "{name}");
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

struct ModelCase<'a> {
    name: &'a str,
    envs: Vec<(&'a str, String)>,
    line: String,
    status: i32,
    replay: Option<(String, String)>,
    calls: usize,
}

fn case<'a>(name: &'a str, envs: &[(&'a str, &str)], line: &str, status: i32) -> ModelCase<'a> {
    let envs = envs.iter().map(|(k, v)| (*k, v.to_string())).collect();
    let line = line.to_string();
    ModelCase {
        name,
        envs,
        line,
        status,
        replay: None,
        calls: 1,
    }
}

fn ran<'a>(mut case: ModelCase<'a>, out: &str, err: &str) -> ModelCase<'a> {
    case.replay = Some((out.to_string(), err.to_string()));
    case.calls = 5;
    case
}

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
    let longer = MODEL_PASS.replace("28670429 states", "286704290 states");
    let longer = longer.replace("5690695 distinct", "56906950 distinct");
    let shorter = MODEL_PASS.replace("5690695 distinct", "569069 distinct");
    let found_last = format!("{MODEL_PASS}{found}");
    let found_first = format!("{violation}{}", MODEL_PASS.replace(APALACHE_LINE, ""));
    let conflict = "UNRUN a violation beside the completion, exit 0";
    let error_last = format!("{MODEL_PASS}Error: Deadlock reached.\n");
    let failure_last = format!("{MODEL_PASS}[failure] TLC encountered an error (12ms).\n");
    let initial = format!(
        "{APALACHE_LINE}Error: Invariant q_inv is violated by the initial state:\n\
         verdict = \"Init\"\n[violation] Found an issue (563ms).\n"
    );
    let cut = MODEL_PASS.replace("Model checking completed. No error has been found.\n", "");
    let counted = MODEL_PASS.replace(APALACHE_LINE, "");
    let older = MODEL_PASS.replace("0.63.0 |", "0.62.4 |");
    let older_banner = older.lines().next().unwrap().to_string();
    let older_line = format!("UNRUN apalache {older_banner}, pinned 0.63.0");
    let older_violation = violation.replace("0.63.0 |", "0.62.4 |");
    let second = format!("{MODEL_PASS}{older_banner}\n");
    let fewer = MODEL_PASS.replace("28670429 states", "5690694 states");
    let queued = format!(
        "{MODEL_PASS}28670429 states generated, 5690695 distinct states found, 3 states left on queue.\n"
    );
    let damaged = MODEL_PASS.replace("build:", "build\\0377");
    let header_wildcard = format!("{SS_HEADER}LISTEN 0 4096 *:8822 *:*\n");
    let scoped = format!("{SS_HEADER}LISTEN 0 4096 [::]%eth0:8822 *:*\n");
    let ss_utf8 = format!("{SS_HEADER}LISTEN 0 4096 127.0.0.1:88\\0377 *:*\n");
    let ss_nul = format!("{SS_HEADER}LISTEN 0 4096 127.0.0.1:88\\0000 *:*\n");
    let version_off = ("STAND_QUINT_VERSION", "quint 0.36.0\n");
    let no_home = ("QUINT_HOME", "empty-home");
    let off = "UNRUN quint quint 0.36.0, pinned 0.35.0";
    let mut listener = case(
        "listener",
        &[("STAND_SS", &header_wildcard)],
        "UNRUN a listener on *:8822",
        2,
    );
    listener.calls = 2;
    let mut scoped_listener = case(
        "scoped",
        &[("STAND_SS", &scoped)],
        "UNRUN a listener on [::]%eth0:8822",
        2,
    );
    scoped_listener.calls = 2;
    let mut ss_status = case(
        "ss-status",
        &[("STAND_SS_STATUS", "1")],
        "UNRUN ss absent",
        2,
    );
    ss_status.calls = 2;
    let utf8 = "UNRUN listener probe's standard output not UTF-8";
    let mut ss_bad = case("ss-utf8", &[("STAND_SS", &ss_utf8)], utf8, 2);
    ss_bad.calls = 2;
    let nul = "UNRUN listener probe's standard output holds a NUL byte";
    let mut ss_zero = case("ss-nul", &[("STAND_SS", &ss_nul)], nul, 2);
    ss_zero.calls = 2;
    let unrun = "UNRUN no complete run, exit 0";
    let cases = vec![
        case("version", &[version_off], off, 2),
        case(
            "version-status",
            &[("STAND_QUINT_VERSION_STATUS", "1")],
            "UNRUN quint absent",
            2,
        ),
        case(
            "version-empty",
            &[("STAND_QUINT_VERSION", "")],
            "UNRUN quint absent",
            2,
        ),
        case(
            "probe-nul",
            &[("STAND_QUINT_VERSION", "0.35.0\\0000\n")],
            "UNRUN probe's standard output holds a NUL byte",
            2,
        ),
        case(
            "probe-utf8",
            &[("STAND_QUINT_VERSION", "0.35.0\\0377\n")],
            "UNRUN probe's standard output not UTF-8",
            2,
        ),
        case("home", &[no_home], "UNRUN apalache absent", 2),
        case("version-and-home", &[version_off, no_home], off, 2),
        case(
            "home-and-listener",
            &[no_home, ("STAND_SS", &header_wildcard)],
            "UNRUN apalache absent",
            2,
        ),
        listener,
        scoped_listener,
        ss_status,
        ss_bad,
        ss_zero,
        ran(
            case(
                "violation",
                &[("STAND_QUINT_OUT", &violation), ("STAND_QUINT_STATUS", "1")],
                "FAIL violation of q_inv",
                1,
            ),
            &violation,
            "",
        ),
        ran(
            case(
                "count",
                &[("STAND_QUINT_OUT", &other)],
                "FAIL states 5690694, pinned 5690695",
                1,
            ),
            &other,
            "",
        ),
        ran(
            case(
                "count-longer",
                &[("STAND_QUINT_OUT", &longer)],
                "FAIL states 56906950, pinned 5690695",
                1,
            ),
            &longer,
            "",
        ),
        ran(
            case(
                "count-prefix",
                &[("STAND_QUINT_OUT", &shorter)],
                "FAIL states 569069, pinned 5690695",
                1,
            ),
            &shorter,
            "",
        ),
        ran(
            case(
                "violation-last",
                &[("STAND_QUINT_OUT", &found_last)],
                conflict,
                2,
            ),
            &found_last,
            "",
        ),
        ran(
            case(
                "violation-first",
                &[("STAND_QUINT_OUT", &found_first)],
                conflict,
                2,
            ),
            &found_first,
            "",
        ),
        ran(
            case(
                "violation-first-exit-1",
                &[
                    ("STAND_QUINT_OUT", &found_first),
                    ("STAND_QUINT_STATUS", "1"),
                ],
                "FAIL violation of q_inv",
                1,
            ),
            &found_first,
            "",
        ),
        ran(
            case(
                "error-last",
                &[("STAND_QUINT_OUT", &error_last)],
                "UNRUN an error line beside the completion, exit 0",
                2,
            ),
            &error_last,
            "",
        ),
        ran(
            case(
                "failure-last",
                &[("STAND_QUINT_OUT", &failure_last)],
                "UNRUN an error line beside the completion, exit 0",
                2,
            ),
            &failure_last,
            "",
        ),
        ran(
            case(
                "initial-violation",
                &[("STAND_QUINT_OUT", &initial), ("STAND_QUINT_STATUS", "1")],
                "FAIL violation of q_inv",
                1,
            ),
            &initial,
            "",
        ),
        ran(
            case("cut", &[("STAND_QUINT_OUT", &cut)], unrun, 2),
            &cut,
            "",
        ),
        ran(
            case(
                "stderr",
                &[
                    ("STAND_QUINT_OUT", APALACHE_LINE),
                    ("STAND_QUINT_ERR", &counted),
                ],
                unrun,
                2,
            ),
            APALACHE_LINE,
            &counted,
        ),
        ran(
            case("apalache", &[("STAND_QUINT_OUT", &older)], &older_line, 2),
            &older,
            "",
        ),
        ran(
            case(
                "apalache-fail",
                &[
                    ("STAND_QUINT_OUT", &older_violation),
                    ("STAND_QUINT_STATUS", "1"),
                ],
                &older_line,
                2,
            ),
            &older_violation,
            "",
        ),
        ran(
            case(
                "no-banner",
                &[("STAND_QUINT_OUT", &counted)],
                "UNRUN apalache: no version line in the check's output",
                2,
            ),
            &counted,
            "",
        ),
        ran(
            case(
                "second-banner",
                &[("STAND_QUINT_OUT", &second)],
                &older_line,
                2,
            ),
            &second,
            "",
        ),
        ran(
            case("fewer-generated", &[("STAND_QUINT_OUT", &fewer)], unrun, 2),
            &fewer,
            "",
        ),
        ran(
            case("queued", &[("STAND_QUINT_OUT", &queued)], unrun, 2),
            &queued,
            "",
        ),
        ran(
            case(
                "out-utf8",
                &[("STAND_QUINT_OUT", &damaged)],
                "UNRUN command's standard output not UTF-8",
                2,
            ),
            &damaged,
            "",
        ),
        ran(
            case(
                "err-nul",
                &[("STAND_QUINT_ERR", "warning\\0000\n")],
                "UNRUN command's standard error holds a NUL byte",
                2,
            ),
            MODEL_PASS,
            "warning\\0000\n",
        ),
    ];
    for case in cases {
        let name = case.name;
        let stand = Stand::new(name);
        let mut command = stand.bare((PROBE, 0), (PASS, "", 0));
        command.args(["formal", "--row", "model-i3"]);
        for (key, value) in &case.envs {
            match *key {
                "QUINT_HOME" => command.env(key, stand.dir.join(value)),
                _ => command.env(key, value),
            };
        }
        let output = command.output().unwrap();
        let shown = String::from_utf8_lossy(&output.stdout);
        assert_eq!(shown, format!("{MODEL_PREFIX}{}\n", case.line), "{name}");
        assert_eq!(output.status.code(), Some(case.status), "{name}");
        let (out, err) = case.replay.unwrap_or_default();
        assert_eq!(
            output.stderr,
            [written(&out), written(&err)].concat(),
            "{name}"
        );
        assert_eq!(stand.quint_calls().len(), case.calls, "{name}");
        if case.calls == 5 {
            assert_model_calls(&stand);
        }
    }
}

#[test]
fn a_quint_or_an_unshare_that_fails_to_start_is_unrun() {
    for (name, missing, line, calls) in [
        ("no-quint", "quint", "UNRUN quint absent", 0),
        (
            "no-unshare",
            "unshare",
            "UNRUN no complete run, exit none",
            2,
        ),
    ] {
        let stand = Stand::new(name);
        fs::remove_file(stand.dir.join(missing)).unwrap();
        let output = stand
            .bare((PROBE, 0), (PASS, "", 0))
            .args(["formal", "--row", "model-i3"])
            .env("PATH", &stand.dir)
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&output.stdout);
        assert_eq!(shown, format!("{MODEL_PREFIX}{line}\n"), "{name}");
        assert!(output.stderr.is_empty(), "{name}: {output:?}");
        assert_eq!(output.status.code(), Some(2), "{name}");
        assert_eq!(stand.quint_calls().len(), calls, "{name}");
    }
}

#[test]
fn a_quint_ahead_on_the_path_that_is_no_executable_file_is_passed_over() {
    for (name, directory) in [("plain-quint", false), ("dir-quint", true)] {
        let stand = Stand::new(name);
        let ahead = stand.dir.join("empty-home");
        let decoy = ahead.join("quint");
        if directory {
            new_dir(&decoy);
        } else {
            fs::write(&decoy, QUINT).unwrap();
            fs::set_permissions(&decoy, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let path = format!(
            "{}:{}:{}",
            ahead.display(),
            stand.dir.display(),
            std::env::var("PATH").unwrap()
        );
        let output = stand
            .bare((PROBE, 0), (PASS, "", 0))
            .args(["formal", "--row", "model-i3"])
            .env("PATH", path)
            .output()
            .unwrap();
        if directory {
            fs::remove_dir(&decoy).unwrap();
        } else {
            fs::remove_file(&decoy).unwrap();
        }
        assert_eq!(
            output.stdout,
            format!("{MODEL_PREFIX}pass\n").as_bytes(),
            "{name}: {output:?}"
        );
        assert_model_calls(&stand);
    }
}

#[test]
fn relative_and_default_homes_and_links_reach_the_children_as_one_physical_path() {
    let stand = Stand::new("relative");
    let output = stand
        .bare((PROBE, 0), (PASS, "", 0))
        .args(["formal", "--row", "model-i3"])
        .current_dir(&stand.dir)
        .env("TMPDIR", "tmp")
        .env("QUINT_HOME", "home")
        .output()
        .unwrap();
    assert_eq!(
        output.stdout,
        format!("{MODEL_PREFIX}pass\n").as_bytes(),
        "{output:?}"
    );
    assert_model_calls(&stand);

    let stand = Stand::new("empty-home");
    let output = stand
        .bare((PROBE, 0), (PASS, "", 0))
        .args(["formal", "--row", "model-i3"])
        .current_dir(stand.dir.join("home"))
        .env("QUINT_HOME", "")
        .output()
        .unwrap();
    assert_eq!(
        output.stdout,
        format!("{MODEL_PREFIX}pass\n").as_bytes(),
        "{output:?}"
    );
    assert_model_calls(&stand);

    let stand = Stand::new("default-home");
    symlink(stand.dir.join("home"), stand.dir.join(".quint")).unwrap();
    let output = stand
        .bare((PROBE, 0), (PASS, "", 0))
        .args(["formal", "--row", "model-i3"])
        .env_remove("QUINT_HOME")
        .env("HOME", &stand.dir)
        .output()
        .unwrap();
    assert_eq!(
        output.stdout,
        format!("{MODEL_PREFIX}pass\n").as_bytes(),
        "{output:?}"
    );
    assert_model_calls(&stand);

    let stand = Stand::new("hops");
    symlink(stand.dir.join("tmp/deep"), stand.dir.join("hop")).unwrap();
    let distribution = stand.dir.join("home/apalache-dist-0.63.0");
    symlink(distribution, stand.dir.join("hop-home")).unwrap();
    let output = stand
        .bare((PROBE, 0), (PASS, "", 0))
        .args(["formal", "--row", "model-i3"])
        .env("TMPDIR", stand.dir.join("hop/.."))
        .env("QUINT_HOME", stand.dir.join("hop-home/.."))
        .output()
        .unwrap();
    assert_eq!(
        output.stdout,
        format!("{MODEL_PREFIX}pass\n").as_bytes(),
        "{output:?}"
    );
    assert_model_calls(&stand);
}

#[test]
fn a_scratch_directory_that_cannot_be_made_ends_the_run_before_any_lane() {
    for args in [&["formal", "--row", "model-i2"][..], &["formal"]] {
        for (parent, end) in [
            ("tmp/missing", ": No such file or directory (os error 2)\n"),
            (
                "sp ace",
                ": a space, a tab, a line feed or no UTF-8 in the path\n",
            ),
        ] {
            let stand = Stand::new("scratch");
            let parent = stand.dir.join(parent);
            let output = stand
                .bare((PROBE, 0), (PASS, "", 0))
                .args(args)
                .env("TMPDIR", &parent)
                .output()
                .unwrap();
            let err = String::from_utf8_lossy(&output.stderr);
            let start = format!("formal: scratch directory {}/tod-formal-", parent.display());
            assert!(err.starts_with(&start) && err.ends_with(end), "{err}");
            assert_eq!(err.lines().count(), 1, "{err}");
            assert!(output.stdout.is_empty(), "{output:?}");
            assert_eq!(output.status.code(), Some(2));
            assert!(stand.calls().is_empty() && stand.quint_calls().is_empty());
        }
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
        (&["formal", "--record", "--record"], USAGE_LINE),
        (
            &["formal", "--row", "i3-wait-settles-once", "--record"],
            USAGE_LINE,
        ),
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
        (&["formal", "extra"], USAGE_LINE),
        (&["lint"], USAGE_LINE),
        (&["formal", "--rows", "i3-wait-settles-once"], USAGE_LINE),
        (&["lint", "--row", "i3-wait-settles-once"], USAGE_LINE),
        (
            &["formal", "--row", ""],
            "formal: no lane judges the row \n",
        ),
        (
            &["formal", "--row", "-x"],
            "formal: no lane judges the row -x\n",
        ),
        // The refusal prints a row id in the language's debug escapes, so each id stays on the one line.
        (
            &["formal", "--row", "a\nformal: kani-i3 x: pass"],
            "formal: no lane judges the row a\\nformal: kani-i3 x: pass\n",
        ),
        (
            &["formal", "--row", "a\rb"],
            "formal: no lane judges the row a\\rb\n",
        ),
        (
            &["formal", "--row", "q\"b\\c"],
            "formal: no lane judges the row q\\\"b\\\\c\n",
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
        assert!(stand.quint_calls().is_empty(), "{args:?}");
        assert_eq!(record_bytes(), record, "{args:?}");
    }
}

/// `/dev/full`, which opens on Linux, where the case requires it, and may open elsewhere.
fn dev_full() -> Option<fs::File> {
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    assert!(
        full.is_ok() || !cfg!(target_os = "linux"),
        "/dev/full opens on Linux"
    );
    full.ok()
}

/// The checkout's digest record as it stands, or `None` where the tree holds no entry at its name. Its type is
/// read first, so the case fails on a name that holds no regular file and never opens it.
fn record_bytes() -> Option<Vec<u8>> {
    bounded(&root().join("verification/digests.json"))
}

const RECORD_LIMIT: u64 = 1 << 20;

/// `bounded` panics for an entry that is not a regular file and for a regular file over `RECORD_LIMIT` bytes.
fn bounded(path: &Path) -> Option<Vec<u8>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Ok(meta) if meta.is_file() => {
            let file = fs::File::open(path).unwrap();
            Some(capped(file, &path.display().to_string()))
        }
        other => panic!("{}: {other:?}", path.display()),
    }
}

fn capped(stream: impl std::io::Read, name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut limited = stream.take(RECORD_LIMIT + 1);
    std::io::Read::read_to_end(&mut limited, &mut bytes).unwrap();
    drop(limited);
    let size = bytes.len() as u64;
    assert!(size <= RECORD_LIMIT, "{name}: over {RECORD_LIMIT} bytes");
    bytes
}

/// Draining stdout and stderr concurrently prevents a full pipe from blocking the child while the parent reads
/// the other pipe.
fn captured(command: &mut Command) -> (Vec<u8>, Vec<u8>, Option<i32>) {
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (out, err) = std::thread::scope(|scope| {
        let err = scope.spawn(move || capped(err, "standard error"));
        let out = capped(out, "standard output");
        let err = err.join();
        (
            out,
            err.unwrap_or_else(|over| std::panic::resume_unwind(over)),
        )
    });
    (out, err, child.wait().unwrap().code())
}

#[test]
fn a_childs_stream_at_the_bound_is_captured_whole_and_one_byte_more_fails_the_case() {
    let printed = |count: u64, to: &str| {
        let mut command = Command::new("sh");
        command.args(["-c", &format!("head -c {count} /dev/zero{to}")]);
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| captured(&mut command)))
    };
    let cases = [
        ("", "standard output", [RECORD_LIMIT, 0]),
        (" >&2", "standard error", [0, RECORD_LIMIT]),
    ];
    for (to, name, whole) in cases {
        let (out, err, status) = printed(RECORD_LIMIT, to).unwrap();
        let sizes = [out.len() as u64, err.len() as u64];
        assert_eq!((sizes, status), (whole, Some(0)), "{name}");
        let over = printed(RECORD_LIMIT + 1, to).expect_err(name);
        let message = over.downcast_ref::<String>().unwrap();
        assert_eq!(message, &format!("{name}: over {RECORD_LIMIT} bytes"));
    }
}

#[test]
fn a_stand_makes_each_of_its_directories_owner_only() {
    let stand = Stand::new("modes");
    for dir in [""].iter().chain(&DIRS) {
        let mode = fs::metadata(stand.dir.join(dir))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "{dir}");
    }
}

#[test]
fn the_record_snapshot_reads_a_file_at_its_bound_and_refuses_one_byte_more() {
    let stand = Stand::new("bound");
    let file = stand.dir.join("hop");
    assert_eq!(bounded(&file), None);
    fs::write(&file, vec![b'a'; RECORD_LIMIT as usize]).unwrap();
    assert_eq!(
        bounded(&file).map(|bytes| bytes.len() as u64),
        Some(RECORD_LIMIT)
    );
    fs::write(&file, vec![b'a'; RECORD_LIMIT as usize + 1]).unwrap();
    let over = std::panic::catch_unwind(|| bounded(&file));
    let message = over.expect_err("a file over the bound");
    let message = message.downcast_ref::<String>().unwrap();
    assert!(
        message.ends_with(&format!(": over {RECORD_LIMIT} bytes")),
        "{message}"
    );
}

#[test]
fn an_accepted_record_beside_a_lane_that_did_not_pass_runs_every_lane_and_writes_nothing() {
    let stand = Stand::new("record");
    let record = record_bytes();
    // The failing probe leaves the Kani lanes unpassed, so the run can write no record.
    let output = stand
        .bare(("", 1), (PASS, "", 0))
        .args(["formal", "--record"])
        .output()
        .unwrap();
    let unrun = "UNRUN kani absent\n";
    let lines = format!(
        "{I2_PREFIX}{unrun}{PREFIX}{unrun}{I6_PREFIX}{unrun}{MODEL_PREFIX}pass\n\
         formal: digests not recorded: a lane did not pass\n"
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), lines);
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stand.calls(), [PROBE_CALL, PROBE_CALL, PROBE_CALL]);
    assert_model_calls(&stand);
    assert_eq!(record_bytes(), record);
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
    let refusal = |lane: &str, cause: &str| {
        format!("formal: no line of the lane {lane} in the runner's form: {cause}\n")
    };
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
    for (lane, input, cause) in [
        ("kani-i3", format!("{PREFIX}pass"), "no final line feed"),
        (
            "kani-i3",
            format!("{MODEL_PREFIX}pass\n"),
            "another claim prefix",
        ),
        (
            "model",
            format!("{MODEL_PREFIX}pass\n\n"),
            "a control character or a second line",
        ),
        ("kani-i3", String::new(), "no final line feed"),
        ("kani-i3", format!("{PREFIX}passed\n"), "another verdict"),
    ] {
        let output = check(lane, &input, None);
        assert!(output.stdout.is_empty(), "{input:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            refusal(lane, cause),
            "{input:?}"
        );
        assert_eq!(output.status.code(), Some(2), "{input:?}");
    }
    // A word that standard output does not take ends 2 with its own line, behind a full device where one opens
    // and behind a pipe whose read end is gone before the child starts.
    let unwritten = "formal: the verdict word of the lane kani-i3 not written\n";
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let sinks: Vec<Stdio> = dev_full()
        .map(Stdio::from)
        .into_iter()
        .chain([writer.into()])
        .collect();
    for sink in sinks {
        let output = check("kani-i3", &format!("{PREFIX}pass\n"), Some(sink));
        assert_eq!(
            output.status.code(),
            Some(2),
            "a word that standard output does not take"
        );
        assert_eq!(String::from_utf8_lossy(&output.stderr), unwritten);
    }
    assert!(stand.calls().is_empty() && stand.quint_calls().is_empty());
    assert!(!missing.exists());
    assert_eq!(record_bytes(), record);
}
