//! What belongs to the tool `quint`: the scratch directory each `quint` command runs in, the probes of Quint,
//! of the pinned Apalache distribution and of the server's port, decision 7's command and its reader.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::formal::{Verdict, no_pin, pin, text};
use crate::lanes::{Lane, MODEL, Tool};

/// A run's scratch directory, with `tmp` inside it for `TMPDIR`; dropping it, on a return or in a panic's
/// unwinding, removes the path it was made at.
pub struct Scratch(PathBuf);

impl Scratch {
    /// The name `tod-formal-<process id>-<nanoseconds since the epoch>` under the system's temporary directory,
    /// made absolute against the runner's directory, since the children run in the scratch directory.
    pub fn name() -> PathBuf {
        let nanos = std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| since.as_nanos());
        let name = std::env::temp_dir().join(format!("tod-formal-{}-{nanos}", std::process::id()));
        std::path::absolute(&name).unwrap_or(name)
    }

    /// Makes `path` by `create_dir`, which fails where the name exists, then its `tmp`; where the second call
    /// fails, the dropped value removes `path`.
    pub fn new(path: PathBuf) -> std::io::Result<Scratch> {
        std::fs::create_dir(&path)?;
        let scratch = Scratch(path);
        std::fs::create_dir(scratch.0.join("tmp")).map(|()| scratch)
    }

    /// The scratch directory of a run whose lanes include a model's lane, or the line of its refusal.
    pub fn of(lanes: &[Lane]) -> Result<Option<Scratch>, String> {
        if !lanes
            .iter()
            .any(|lane| matches!(lane.tool, Tool::Model { .. }))
        {
            return Ok(None);
        }
        let path = Scratch::name();
        Scratch::new(path.clone())
            .map(Some)
            .map_err(|error| format!("formal: scratch directory {}: {error}", path.display()))
    }

    /// `program` started in the directory, with `PWD` naming it, `TMPDIR` its `tmp`, the Quint home the probe
    /// read, and `FORCE_COLOR=0`, so Quint writes its `[violation]` line with no colour code ahead of it.
    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.0)
            .env("PWD", &self.0)
            .env("TMPDIR", self.0.join("tmp"));
        command.env("FORCE_COLOR", "0");
        if let Some(home) = quint_home() {
            command.env("QUINT_HOME", home);
        }
        command
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The model's lane: rule 2, the probes in order, then decision 7's command and its reader. The captured run
/// comes back where the command started.
pub fn run(
    lane: &Lane,
    root: &Path,
    pins: &[(&str, &str)],
    scratch: &Scratch,
    states: u64,
) -> (Verdict, Option<Output>) {
    let (Some(quint), Some(apalache)) = (pin(pins, "quint"), pin(pins, "apalache")) else {
        let cause = no_pin(lane.tools, pins).unwrap_or_else(|| "no pin".into());
        return (Verdict::Unrun(cause), None);
    };
    let probes = match quint_line(scratch) {
        Err(cause) => Some(cause),
        Ok(line) => quint_cause(line.as_deref(), quint)
            .or_else(|| apalache_cause(quint_home().as_deref(), apalache))
            .or_else(|| listener_cause(listening().as_deref())),
    };
    if let Some(cause) = probes {
        return (Verdict::Unrun(cause), None);
    }
    let Ok(run) = command(scratch, root, apalache).output() else {
        return (verdict(states, None, ""), None);
    };
    let out = text(&run.stdout, "command's standard output");
    let err = text(&run.stderr, "command's standard error");
    let verdict = match (out, err) {
        (Ok(out), Ok(_)) => match verdict(states, run.status.code(), out) {
            Verdict::Unrun(cause) => Verdict::Unrun(cause),
            decided => apalache_run_cause(out, apalache).map_or(decided, Verdict::Unrun),
        },
        (Err(cause), _) | (_, Err(cause)) => Verdict::Unrun(cause),
    };
    (verdict, Some(run))
}

/// The first line of `quint --version` in the scratch directory, `None` where the probe did not start or ended
/// nonzero, or the `UNRUN` cause of a standard output that is no text.
fn quint_line(scratch: &Scratch) -> Result<Option<String>, String> {
    let run = scratch.command("quint").arg("--version").output().ok();
    let Some(run) = run.filter(|run| run.status.success()) else {
        return Ok(None);
    };
    let out = text(&run.stdout, "probe's standard output")?;
    Ok(Some(out.lines().next().unwrap_or("").to_string()))
}

/// The pinned version is the first whitespace field of the probe's first line, behind a leading word `quint`
/// where it stands; `None` is a probe that did not start or ended nonzero.
pub fn quint_cause(line: Option<&str>, pinned: &str) -> Option<String> {
    let Some(line) = line else {
        return Some("quint absent".to_string());
    };
    let mut fields = line.split_whitespace().peekable();
    fields.next_if_eq(&"quint");
    (fields.next() != Some(pinned)).then(|| format!("quint {line}, pinned {pinned}"))
}

/// The Quint home: the directory `QUINT_HOME` names or, unset, `.quint` under the home directory, made absolute
/// against the runner's directory.
pub fn quint_home() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".quint"));
    let path = std::env::var_os("QUINT_HOME")
        .map(PathBuf::from)
        .or_else(home)?;
    Some(std::path::absolute(&path).unwrap_or(path))
}

/// The pinned distribution's `apalache-dist-<version>/apalache/bin/apalache-mc` is a file in the home.
pub fn apalache_cause(home: Option<&Path>, pinned: &str) -> Option<String> {
    let launcher = format!("apalache-dist-{pinned}/apalache/bin/apalache-mc");
    let held = home.is_some_and(|home| home.join(launcher).is_file());
    (!held).then(|| "apalache absent".to_string())
}

/// The standard output of `ss -ltn`, `None` where it did not start or ended nonzero.
fn listening() -> Option<String> {
    let run = Command::new("ss").arg("-ltn").output().ok()?;
    run.status
        .success()
        .then(|| String::from_utf8_lossy(&run.stdout).into_owned())
}

/// A listener that `ss -ltn` shows on port 8822, the server's port at Quint's default endpoint, at a wildcard
/// address, which every interface of the host reaches; `None` is an `ss` that did not start or ended nonzero.
pub fn listener_cause(ss: Option<&str>) -> Option<String> {
    let Some(ss) = ss else {
        return Some("ss absent".to_string());
    };
    let wildcard = |local: &&str| {
        let (address, port) = local.rsplit_once(':').unwrap_or_default();
        port == "8822" && matches!(address, "*" | "0.0.0.0" | "[::]" | "::")
    };
    let mut locals = ss.lines().filter_map(|line| line.split_whitespace().nth(3));
    locals
        .find(wildcard)
        .map(|local| format!("a listener on {local}"))
}

/// The check's own line `# APALACHE version: <version> | ...` names the pinned version, behind a `pass` or a
/// `FAIL`: the server that translated the model is the pinned one.
pub fn apalache_run_cause(out: &str, pinned: &str) -> Option<String> {
    let start = "# APALACHE version: ";
    let Some(line) = out.lines().find(|line| line.starts_with(start)) else {
        return Some("apalache: no version line in the check's output".to_string());
    };
    let version = line[start.len()..].split_whitespace().next();
    (version != Some(pinned)).then(|| format!("apalache {line}, pinned {pinned}"))
}

/// Decision 7's command with the model's path whole from the root, started in the scratch directory inside a
/// new network namespace whose one interface is the loopback: the server listens on no other interface.
pub fn command(scratch: &Scratch, root: &Path, apalache: &str) -> Command {
    let mut command = scratch.command("unshare");
    command.args(["--user", "--map-root-user", "--net", "--"]);
    command.args(["sh", "-c", "ip link set lo up && exec \"$@\"", "sh"]);
    command.args(["quint", "verify"]).arg(root.join(MODEL));
    command.args(["--main", "main", "--backend", "tlc"]);
    command.args(["--apalache-version", apalache]);
    command.args(["--invariants", "i2", "i3", "i6"]);
    command
}

/// Decision 10's reader of the model's run, by the first rule that holds, over the pinned count, the exit
/// status (`None` where the command did not start or a signal ended it) and standard output.
pub fn verdict(states: u64, exit: Option<i32>, out: &str) -> Verdict {
    let lines: Vec<&str> = out.lines().collect();
    if exit == Some(1)
        && lines
            .iter()
            .any(|l| l.starts_with("[violation] Found an issue"))
    {
        return Verdict::Fail("violation of q_inv".to_string());
    }
    let completed = lines.contains(&"Model checking completed. No error has been found.");
    let counts: Vec<u64> = lines.iter().filter_map(|line| distinct(line)).collect();
    match (exit, completed, &counts[..]) {
        (Some(0), true, [n]) if *n == states => Verdict::Pass,
        (Some(0), true, [n]) => Verdict::Fail(format!("states {n}, pinned {states}")),
        _ => {
            let status = exit.map_or_else(|| "none".to_string(), |n| n.to_string());
            Verdict::Unrun(format!("no complete run, exit {status}"))
        }
    }
}

/// `<n>` of the whole line `<g> states generated, <n> distinct states found, 0 states left on queue.`, both
/// counts in decimal with no sign and no leading zero.
fn distinct(line: &str) -> Option<u64> {
    let rest = line.strip_suffix(" distinct states found, 0 states left on queue.")?;
    let (generated, found) = rest.split_once(" states generated, ")?;
    let count = |n: &str| n.parse().ok().filter(|value: &u64| value.to_string() == n);
    count(generated).and(count(found))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The deciding lines of the four stored runs, read with a pinned count of 1000.
    const COMPLETED: &str = "Model checking completed. No error has been found.\n";
    const STATES: &str =
        "5023 states generated, 1000 distinct states found, 0 states left on queue.\n";
    const VIOLATION: &str =
        "Error: Invariant q_inv is violated.\n[violation] Found an issue (2040ms).\n";

    fn read(exit: i32, out: &str) -> String {
        verdict(1000, Some(exit), out).text()
    }

    #[test]
    fn the_four_stored_runs_give_their_lines() {
        assert_eq!(read(0, &format!("{COMPLETED}{STATES}")), "pass");
        assert_eq!(read(1, VIOLATION), "FAIL violation of q_inv");
        let other = STATES.replace("1000 distinct", "999 distinct");
        assert_eq!(
            read(0, &format!("{COMPLETED}{other}")),
            "FAIL states 999, pinned 1000"
        );
        assert_eq!(read(0, STATES), "UNRUN no complete run, exit 0");
    }

    #[test]
    fn an_earlier_rule_decides_and_the_checkers_lines_are_whole_lines() {
        let pass = format!("{COMPLETED}{STATES}");
        assert_eq!(read(1, &pass), "UNRUN no complete run, exit 1");
        assert_eq!(read(0, VIOLATION), "UNRUN no complete run, exit 0");
        assert_eq!(
            read(1, &format!("{pass}{VIOLATION}")),
            "FAIL violation of q_inv"
        );
        let indented = VIOLATION.replace("[violation]", " [violation]");
        assert_eq!(read(1, &indented), "UNRUN no complete run, exit 1");
        assert_eq!(read(2, VIOLATION), "UNRUN no complete run, exit 2");
        assert_eq!(
            verdict(1000, None, VIOLATION).text(),
            "UNRUN no complete run, exit none"
        );
        assert_eq!(
            verdict(1000, None, &pass).text(),
            "UNRUN no complete run, exit none"
        );
        assert_eq!(
            verdict(1000, Some(137), "").text(),
            "UNRUN no complete run, exit 137"
        );
        for cut in [
            STATES.replace("0 states left", "3 states left"),
            STATES.replace("1000 distinct", "01000 distinct"),
            STATES.replace("1000 distinct", "+1000 distinct"),
            STATES.replace("5023 states", "x states"),
            format!(" {STATES}"),
            STATES.replace(".\n", ". \n"),
            format!("{STATES}{STATES}"),
        ] {
            assert_eq!(
                read(0, &format!("{COMPLETED}{cut}")),
                "UNRUN no complete run, exit 0",
                "{cut}"
            );
        }
        let decorated = COMPLETED.replace(".\n", ". (1 worker)\n");
        assert_eq!(
            read(0, &format!("{decorated}{STATES}")),
            "UNRUN no complete run, exit 0"
        );
    }

    #[test]
    fn the_quint_probe_needs_the_pinned_version_as_the_first_field_of_its_line() {
        assert_eq!(quint_cause(Some("0.35.0"), "0.35.0"), None);
        assert_eq!(quint_cause(Some("quint 0.35.0"), "0.35.0"), None);
        assert_eq!(quint_cause(Some("0.35.0 (build 1)"), "0.35.0"), None);
        for line in [
            "0.36.0",
            "v0.35.0",
            "0.35.01",
            "10.35.0",
            "0.35.0.1",
            "0.35.0-rc",
            "0.35.0+local",
            "0.36.0 (0.35.0)",
            "quint quint 0.35.0",
            "",
        ] {
            let off = Some(format!("quint {line}, pinned 0.35.0"));
            assert_eq!(quint_cause(Some(line), "0.35.0"), off, "{line:?}");
        }
        assert_eq!(quint_cause(None, "0.35.0"), Some("quint absent".into()));
    }

    #[test]
    fn the_checks_own_apalache_line_must_name_the_pin() {
        let line =
            "# APALACHE version: 0.63.0 | build: 67b8ec6                       I@20:51:45.792";
        assert_eq!(apalache_run_cause(&format!("x\n{line}\n"), "0.63.0"), None);
        let other = line.replace("0.63.0", "0.62.4");
        let off = Some(format!("apalache {other}, pinned 0.63.0"));
        assert_eq!(
            apalache_run_cause(&format!("{other}\n{line}\n"), "0.63.0"),
            off
        );
        let none = Some("apalache: no version line in the check's output".to_string());
        assert_eq!(apalache_run_cause(&format!(" {line}\n"), "0.63.0"), none);
        let longer = line.replace("0.63.0", "0.63.0.1");
        let off = Some(format!("apalache {longer}, pinned 0.63.0"));
        assert_eq!(apalache_run_cause(&longer, "0.63.0"), off);
    }

    #[test]
    fn the_commands_invariants_are_the_ones_the_lanes_bounds_name() {
        let lane = crate::lanes::LANES
            .iter()
            .find(|l| l.name == "model")
            .unwrap();
        let named = lane.bounds.rsplit("; ").next().unwrap();
        let scratch = Scratch::new(Scratch::name()).unwrap();
        let command = command(&scratch, Path::new("/root"), "0.63.0");
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let at = args.iter().position(|a| a == "--invariants").unwrap();
        assert_eq!(args[at + 1..].join(" "), named);
        assert_eq!(
            args.iter().filter(|a| a.starts_with("--invariant")).count(),
            1
        );
        let rows: Vec<String> = lane.rows.iter().map(|r| r.replace("model-", "")).collect();
        assert_eq!(rows.join(" "), named);
    }

    #[test]
    fn a_missing_pin_is_rule_2_before_any_probe() {
        let lane = crate::lanes::LANES
            .iter()
            .find(|l| l.name == "model")
            .unwrap();
        let scratch = Scratch::new(Scratch::name()).unwrap();
        let root = Path::new("/nonexistent-checkout");
        for (pins, cause) in [
            (&[("quint", "0.35.0")][..], "no pin for apalache"),
            (&[("apalache", "0.63.0")], "no pin for quint"),
            (&[], "no pin for quint"),
        ] {
            let (verdict, run) = run(lane, root, pins, &scratch, 1000);
            assert_eq!(verdict, Verdict::Unrun(cause.to_string()), "{pins:?}");
            assert!(run.is_none());
        }
    }

    #[test]
    fn the_apalache_probe_reads_the_launcher_of_the_pinned_distribution_in_the_quint_home() {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let home = std::env::temp_dir().join(format!("model-home-{}-{nanos}", std::process::id()));
        let bin = home.join("apalache-dist-0.63.0/apalache/bin");
        std::fs::create_dir_all(&bin).unwrap();
        let absent = Some("apalache absent".to_string());
        assert_eq!(apalache_cause(Some(&home), "0.63.0"), absent);
        std::fs::create_dir(bin.join("apalache-mc")).unwrap();
        assert_eq!(apalache_cause(Some(&home), "0.63.0"), absent, "a directory");
        std::fs::remove_dir(bin.join("apalache-mc")).unwrap();
        std::fs::write(bin.join("apalache-mc"), "").unwrap();
        assert_eq!(apalache_cause(Some(&home), "0.63.0"), None);
        assert_eq!(apalache_cause(Some(&home), "0.64.0"), absent);
        assert_eq!(apalache_cause(None, "0.63.0"), absent);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_wildcard_listener_on_the_servers_port_refuses_the_lane() {
        let header = "State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\n";
        assert_eq!(listener_cause(Some(header)), None);
        for local in ["*:8822", "0.0.0.0:8822", "[::]:8822", ":::8822"] {
            let ss = format!("{header}LISTEN 0 4096 {local} *:*\n");
            assert_eq!(
                listener_cause(Some(&ss)),
                Some(format!("a listener on {local}"))
            );
        }
        for local in ["127.0.0.1:8822", "[::1]:8822", "*:8823", "0.0.0.0:88220"] {
            let ss = format!("{header}LISTEN 0 4096 {local} *:*\n");
            assert_eq!(listener_cause(Some(&ss)), None, "{local}");
        }
        assert_eq!(listener_cause(None), Some("ss absent".into()));
    }

    #[test]
    fn the_scratch_directory_is_made_new_and_removed_by_its_name() {
        let path = Scratch::name();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        assert!(
            name.starts_with(&format!("tod-formal-{}-", std::process::id())),
            "{name}"
        );
        let scratch = Scratch::new(path.clone()).unwrap();
        assert!(path.join("tmp").is_dir());
        let again = Scratch::new(path.clone()).err().map(|e| e.kind());
        assert_eq!(again, Some(std::io::ErrorKind::AlreadyExists));
        assert!(
            path.join("tmp").is_dir(),
            "the refused second call removes nothing"
        );
        std::fs::write(path.join("tmp/left"), "").unwrap();
        drop(scratch);
        assert!(!path.exists());
    }
}
