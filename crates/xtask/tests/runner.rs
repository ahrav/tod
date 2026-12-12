//! The tests invoke the built `xtask` binary and intercept its `cargo` calls through `PATH`.
//!
//! The stand-in answers `cargo kani --version` and `cargo kani --harness <name>` with the output and status a
//! case supplies, prints `STAND_BANNER` ahead of a harness call's standard output, and appends one line per
//! call to a log: its argument count and arguments, its physical
//! directory, and the values of `PWD`, `CLICOLOR_FORCE`, `CARGO_PKG_NAME`, `CARGO_MANIFEST_DIR`,
//! `RUSTUP_TOOLCHAIN`, `CARGO`, `RUST_RECURSION_COUNT` and `CARGO_HOME`.
#![cfg(unix)]

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const STAND_IN: &str = "#!/bin/sh\n\
printf '%s:%s|%s|%s|%s|%s|%s|%s|%s|%s|%s\\n' \"$#\" \"$*\" \"$(pwd -P)\" \"$PWD\" \
\"${CLICOLOR_FORCE-unset}\" \"${CARGO_PKG_NAME-unset}\" \"${CARGO_MANIFEST_DIR-unset}\" \
\"${RUSTUP_TOOLCHAIN-unset}\" \"${CARGO-unset}\" \"${RUST_RECURSION_COUNT-unset}\" \
\"${CARGO_HOME-unset}\" >> \"$STAND_DIR/calls\"\n\
case \"$2\" in --version) printf '%s' \"$STAND_PROBE\"; exit \"$STAND_PROBE_STATUS\" ;; esac\n\
printf '%s%s' \"$STAND_BANNER\" \"$STAND_OUT\"; printf '%s' \"$STAND_ERR\" >&2; exit \"$STAND_STATUS\"\n";

const PROBE: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0\n";
const PASS: &str = " ** 7 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
const FAILED: &str = "Failed Checks: \"i3: settled wait refuses every move\"\nVERIFICATION:- FAILED\n\
Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";
const PREFIX: &str = "formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 \
covers] kani 0.68.0 cbmc 6.11.0: ";
const PROBE_CALL: &str = "2:kani --version";
const HARNESS_CALL: &str = "3:kani --harness kani_i3_wait_settles_once";

fn root() -> PathBuf {
    fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
}

/// The plain names a stand makes in its directory: the stand-in, the link to the root and the log the stand-in
/// writes when it runs.
const NAMES: [&str; 3] = ["cargo", "root-link", "calls"];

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
        fs::write(stand.dir.join("cargo"), STAND_IN).unwrap();
        fs::set_permissions(stand.dir.join("cargo"), fs::Permissions::from_mode(0o755)).unwrap();
        symlink(root(), stand.dir.join("root-link")).unwrap();
        stand
    }

    /// The caller's `PWD` names the root through a link while its directory is the script crate's, so a
    /// child that inherits `PWD` logs the link.
    fn command(&self, probe: (&str, i32), run: (&str, &str, i32)) -> Command {
        let path = format!("{}:{}", self.dir.display(), std::env::var("PATH").unwrap());
        let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
        command
            .args(["formal", "--row", "i3-wait-settles-once"])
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
            .env("STAND_BANNER", PROBE)
            .env("STAND_OUT", run.0)
            .env("STAND_ERR", run.1)
            .env("STAND_STATUS", run.2.to_string());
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
    let root = root().display().to_string();
    let unset = "unset";
    for line in stand.log().lines() {
        let fields: Vec<&str> = line.split('|').collect();
        assert_eq!(
            fields[1..],
            [
                &*root,
                &*root,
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
            (PASS, 0),
            off_kani,
        ),
        (
            "cbmc-off",
            format!("{}\n{cbmc}\n", PROBE.lines().next().unwrap()),
            (FAILED, 1),
            off_cbmc,
        ),
        (
            "no-banner",
            String::new(),
            (PASS, 0),
            "kani absent".to_string(),
        ),
        (
            "incomplete",
            String::new(),
            (build, 1),
            "no complete run, exit 1".to_string(),
        ),
    ] {
        let stand = Stand::new(name);
        let output = stand
            .command((PROBE, 0), (run.0, "", run.1))
            .env("STAND_BANNER", &banner)
            .output()
            .unwrap();
        let line = format!("{PREFIX}UNRUN {cause}\n");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{name}");
        let replay = format!("{banner}{}", run.0);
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
    for args in [
        &["formal", "--row", "i3-wait-settles-once"][..],
        &["formal", "--record"],
    ] {
        let mut command = stand.command((PROBE, 0), (PASS, "", 0));
        let output = command
            .args(&args[1..])
            .env("CARGO_MANIFEST_DIR", "/elsewhere/crates/xtask")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stderr), refusal, "{args:?}");
        assert!(output.stdout.is_empty());
        assert_eq!(output.status.code(), Some(2));
        assert!(stand.calls().is_empty());
    }
    let mut direct = stand.command(("", 1), (PASS, "", 0));
    let output = direct.env_remove("CARGO_MANIFEST_DIR").output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("{PREFIX}UNRUN kani absent\n")
    );
}

#[test]
fn a_refusal_ends_with_status_2_where_standard_error_is_unwritable() {
    for args in [
        &["formal", "--record"][..],
        &["formal", "--row", "model-i2"],
    ] {
        let read_only = fs::File::open(root().join("Cargo.toml")).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(args)
            .stdout(Stdio::null())
            .stderr(read_only)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}
