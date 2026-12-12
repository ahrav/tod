//! The tests invoke the built `xtask` binary and intercept its `cargo` calls through `PATH`.
//!
//! The stand-in answers `cargo kani --version` and `cargo kani --harness <name>` with the output and status a
//! case gives, and appends one line per call to a log: its arguments, its physical directory, and the values
//! of `PWD`, `CLICOLOR_FORCE`, `CARGO_PKG_NAME`, `CARGO_MANIFEST_DIR`, `RUSTUP_TOOLCHAIN` and `CARGO_HOME`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const STAND_IN: &str = "#!/bin/sh\n\
printf '%s|%s|%s|%s|%s|%s|%s|%s\\n' \"$*\" \"$(pwd -P)\" \"$PWD\" \"${CLICOLOR_FORCE-unset}\" \
\"${CARGO_PKG_NAME-unset}\" \"${CARGO_MANIFEST_DIR-unset}\" \"${RUSTUP_TOOLCHAIN-unset}\" \
\"${CARGO_HOME-unset}\" >> \"$STAND_DIR/calls\"\n\
case \"$2\" in --version) printf '%s' \"$STAND_PROBE\"; exit \"$STAND_PROBE_STATUS\" ;; esac\n\
printf '%s' \"$STAND_OUT\"; printf '%s' \"$STAND_ERR\" >&2; exit \"$STAND_STATUS\"\n";

const PROBE: &str = "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0\n";
const PASS: &str = " ** 7 of 7 cover properties satisfied\nVERIFICATION:- SUCCESSFUL\n\
Complete - 1 successfully verified harnesses, 0 failures, 1 total.\n";
const FAILED: &str = "Failed Checks: \"i3: settled wait refuses every move\"\nVERIFICATION:- FAILED\n\
Complete - 0 successfully verified harnesses, 1 failures, 1 total.\n";
const PREFIX: &str = "formal: kani-i3 kani exhaustive-within-bounds [all 16 pairs, no loop, no assumption; 7 \
covers] kani 0.68.0 cbmc 6.11.0: ";

fn root() -> PathBuf {
    fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap()
}

struct Stand {
    dir: PathBuf,
}

impl Stand {
    fn new(name: &str) -> Stand {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("runner-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("cargo"), STAND_IN).unwrap();
        fs::set_permissions(dir.join("cargo"), fs::Permissions::from_mode(0o755)).unwrap();
        Stand { dir }
    }

    fn command(&self, probe: (&str, i32), run: (&str, &str, i32)) -> Command {
        let path = format!("{}:{}", self.dir.display(), std::env::var("PATH").unwrap());
        let crate_dir = root().join("crates/xtask");
        let mut command = Command::new(env!("CARGO_BIN_EXE_xtask"));
        command
            .args(["formal", "--row", "i3-wait-settles-once"])
            .current_dir(&crate_dir)
            .env("PWD", &crate_dir)
            .env("PATH", path)
            .env("CLICOLOR_FORCE", "1")
            .env("CARGO_PKG_NAME", "xtask")
            .env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR"))
            .env("RUSTUP_TOOLCHAIN", "stand-in")
            .env("CARGO_HOME", "kept-home")
            .env("STAND_DIR", &self.dir)
            .env("STAND_PROBE", probe.0)
            .env("STAND_PROBE_STATUS", probe.1.to_string())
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
        let _ = fs::remove_dir_all(&self.dir);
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
    assert_eq!(
        stand.calls(),
        ["kani --version", "kani --harness kani_i3_wait_settles_once"]
    );
    let root = root().display().to_string();
    for line in stand.log().lines() {
        let fields: Vec<&str> = line.split('|').collect();
        assert_eq!(
            fields[1..],
            [&*root, &*root, "0", "unset", "unset", "unset", "kept-home"],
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
    let replay = format!("{FAILED}tool's standard error\n");
    assert_eq!(String::from_utf8_lossy(&output.stderr), replay);
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn a_probe_that_ends_nonzero_or_off_its_pin_is_unrun_and_starts_no_command() {
    for (name, probe, status, cause) in [
        ("nonzero", PROBE, 1, "kani absent"),
        ("empty", "", 0, "kani absent"),
        (
            "off",
            "Kani Rust Verifier 0.69.0 (cargo plugin)\nCBMC 6.11.0\n",
            0,
            "kani Kani Rust Verifier 0.69.0 (cargo plugin), pinned 0.68.0",
        ),
        (
            "suffix",
            "Kani Rust Verifier 0.68.0 (cargo plugin)\nCBMC 6.11.0-rc.1\n",
            0,
            "cbmc CBMC 6.11.0-rc.1, pinned 6.11.0",
        ),
    ] {
        let stand = Stand::new(name);
        let output = stand.run((probe, status), (PASS, "", 0));
        let line = format!("{PREFIX}UNRUN {cause}\n");
        assert_eq!(String::from_utf8_lossy(&output.stdout), line, "{name}");
        assert!(output.stderr.is_empty(), "{name}: {output:?}");
        assert_eq!(output.status.code(), Some(2), "{name}");
        assert_eq!(stand.calls(), ["kani --version"], "{name}");
    }
}

#[test]
fn a_binary_built_in_another_checkout_is_refused_before_any_probe() {
    let stand = Stand::new("elsewhere");
    let mut command = stand.command((PROBE, 0), (PASS, "", 0));
    let output = command
        .env("CARGO_MANIFEST_DIR", "/elsewhere/crates/xtask")
        .output()
        .unwrap();
    let refusal = format!(
        "formal: built in {}, run in \"/elsewhere/crates/xtask\"\n",
        env!("CARGO_MANIFEST_DIR")
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), refusal);
    assert!(output.stdout.is_empty());
    assert_eq!(output.status.code(), Some(2));
    assert!(stand.calls().is_empty());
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
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(args)
            .stdout(Stdio::null())
            .stderr(full)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
    }
}
