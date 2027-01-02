//! What belongs to the tool `quint`: the scratch directory each `quint` command runs in, the probes of Quint,
//! of the pinned Apalache distribution and of the server's port, decision 7's command and its reader.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::formal::{Verdict, decide, no_pin, pin, text};
use crate::lanes::{Lane, MODEL, Tool};

/// Rejects oversized models before allocation and bounds the read if the file grows after the size check.
pub(crate) fn read_model(path: &Path, size: u64) -> std::io::Result<Vec<u8>> {
    const LIMIT: u64 = 1 << 20;
    let too_large = std::io::ErrorKind::FileTooLarge;
    if size > LIMIT {
        return Err(too_large.into());
    }
    let mut bytes = Vec::with_capacity(size as usize);
    let mut reader = std::fs::File::open(path)?.take(LIMIT + 1);
    let count = reader.read_to_end(&mut bytes)? as u64;
    (count <= LIMIT).then_some(bytes).ok_or(too_large.into())
}

/// A run's scratch directory, open to its owner alone, with `tmp` inside for `TMPDIR` and `.apalache.json`,
/// an empty Apalache configuration. `Scratch` keeps the Quint home that `quint_home` resolved at creation.
/// On return or panic unwinding, `Scratch::drop` attempts removal only when the path's device and inode match
/// the pair recorded in `entries`.
pub struct Scratch {
    path: PathBuf,
    home: Option<PathBuf>,
    /// Each entry the run made, with its device and inode, in creation order.
    entries: Vec<(PathBuf, (u64, u64))>,
}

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

    /// `Scratch::new` requires a fresh path. If initialization fails after `Scratch` exists, `Scratch::drop`
    /// attempts removal only if the path's device and inode match `made`.
    pub fn new(path: PathBuf) -> std::io::Result<Scratch> {
        Scratch::make(path, "tmp")
    }

    fn make(path: PathBuf, inner: &str) -> std::io::Result<Scratch> {
        let mut private = std::fs::DirBuilder::new();
        private.mode(0o700).create(&path)?;
        let id = |path: &Path| std::fs::symlink_metadata(path).map(|m| (m.dev(), m.ino(), m.uid()));
        let (dev, ino, mine) = id(&path).inspect_err(|_| drop(std::fs::remove_dir(&path)))?;
        let entries = vec![(path.clone(), (dev, ino))];
        let mut scratch = Scratch {
            path,
            home: quint_home(),
            entries,
        };
        scratch.path = std::fs::canonicalize(&scratch.path)?;
        scratch.entries[0].0 = scratch.path.clone();
        let parent = std::fs::metadata(scratch.path.parent().unwrap_or(Path::new("/")))?;
        if foreign(parent.mode(), parent.uid(), mine) {
            return Err(std::io::Error::other(
                "a parent that another account can change",
            ));
        }
        // The Apalache launcher splits its `TMPDIR` at a space, a tab or a line feed.
        if scratch
            .path
            .to_str()
            .is_none_or(|p| p.contains([' ', '\t', '\n']))
        {
            let cause = "a space, a tab, a line feed or no UTF-8 in the path";
            return Err(std::io::Error::other(cause));
        }
        let tmp = scratch.path.join(inner);
        private.create(&tmp)?;
        let (dev, ino, _) = id(&tmp)?;
        scratch.entries.push((tmp, (dev, ino)));
        let config = scratch.path.join(".apalache.json");
        let mut file = std::fs::File::create_new(&config)?;
        let (dev, ino, _) = id(&config)?;
        scratch.entries.push((config, (dev, ino)));
        file.write_all(b"{}\n")?;
        Ok(scratch)
    }

    /// `Scratch::of` calls `name` only when at least one lane uses `Tool::Model`.
    pub fn of(lanes: &[Lane], name: impl FnOnce() -> PathBuf) -> Result<Option<Scratch>, String> {
        let model = |lane: &Lane| matches!(lane.tool, Tool::Model { .. });
        if !lanes.iter().any(model) {
            return Ok(None);
        }
        let path = name();
        Scratch::new(path.clone())
            .map(Some)
            .map_err(|error| format!("formal: scratch directory {}: {error}", path.display()))
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(&self.path)
            .env("PWD", &self.path)
            .env("TMPDIR", self.path.join("tmp"));
        // With `FORCE_COLOR=0`, Quint starts the violation line with the literal `[violation]`.
        command.env("FORCE_COLOR", "0");
        if let Some(home) = &self.home {
            command.env("QUINT_HOME", home);
        }
        command
    }
}

/// `foreign` flags potential directory entry renames by accounts other than `mine` and root.
fn foreign(mode: u32, owner: u32, mine: u32) -> bool {
    (mode & 0o022 != 0 && mode & 0o1000 == 0) || (owner != mine && owner != 0)
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let remove = |(entry, made): &(PathBuf, (u64, u64))| {
            let shown = entry.display();
            let dir = match std::fs::symlink_metadata(entry) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
                Err(error) => return Some(format!("{shown}: {error}")),
                Ok(m) if (m.dev(), m.ino()) != *made => {
                    return Some(format!("{shown}: another entry stays"));
                }
                Ok(m) => m.is_dir(),
            };
            let removed = if dir {
                std::fs::remove_dir(entry)
            } else {
                std::fs::remove_file(entry)
            };
            removed
                .err()
                .map(|e| format!("{shown}: {e}; left in place"))
        };
        if let Some(cause) = self.entries.iter().rev().find_map(remove) {
            let _ = writeln!(std::io::stderr(), "formal: scratch directory {cause}");
        }
    }
}

/// The first pin or probe failure determines the `UNRUN` cause. When `output()` succeeds, `run` returns the
/// captured `Output` alongside the verdict.
pub fn run(
    lane: &Lane,
    root: &Path,
    pins: &[(&str, &str)],
    scratch: &Scratch,
    states: u64,
) -> (Verdict, Option<Output>) {
    if let Some(cause) = no_pin(lane.tools, pins) {
        return (Verdict::Unrun(cause), None);
    }
    let tools = (lane.tools, pin(pins, "quint"), pin(pins, "apalache"));
    let (["quint", "apalache"], Some(quint), Some(apalache)) = tools else {
        return (Verdict::Unrun("no probe for the lane's tools".into()), None);
    };
    let field = |f: &str| !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit());
    if !apalache.split('.').all(field) {
        return (
            Verdict::Unrun(format!("apalache pin {apalache} is no version")),
            None,
        );
    }
    let program = quint_path();
    let probes = match quint_line(scratch, program.as_deref()) {
        Err(cause) => Some(cause),
        Ok(line) => quint_cause(line.as_deref(), quint)
            .or_else(|| apalache_cause(scratch.home.as_deref(), apalache))
            .or_else(|| listening().map_or_else(Some, |ss| listener_cause(&ss)))
            .or_else(|| model_cause(root)),
    };
    if let Some(cause) = probes {
        return (Verdict::Unrun(cause), None);
    }
    let (Some(program), Some(home)) = (program, scratch.home.as_deref()) else {
        return (Verdict::Unrun("quint absent".into()), None);
    };
    let Ok(run) = command(scratch, &program, home, root, apalache).output() else {
        return (verdict(states, None, ""), None);
    };
    let read = |out: &str, _: &str| verdict(states, run.status.code(), out);
    let verdict = decide(&run, read, |out| apalache_run_cause(out, apalache));
    (verdict, Some(run))
}

/// `quint_path` canonicalizes the first `quint` file in `PATH` with any execute bit set, so the probe and
/// the check start one file.
fn quint_path() -> Option<PathBuf> {
    let dirs = std::env::var_os("PATH")?;
    let executable = |file: &PathBuf| {
        std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let mut files = std::env::split_paths(&dirs).map(|dir| dir.join("quint"));
    std::fs::canonicalize(files.find(executable)?).ok()
}

/// `Ok(None)` groups launch failure, unsuccessful exit, and empty stdout into a single probe result.
fn quint_line(scratch: &Scratch, program: Option<&Path>) -> Result<Option<String>, String> {
    let run = program.and_then(|program| scratch.command(program).arg("--version").output().ok());
    let Some(run) = run.filter(|run| run.status.success()) else {
        return Ok(None);
    };
    let out = text(&run.stdout, "probe's standard output")?;
    if out.lines().nth(1).is_some() {
        return Err("probe's standard output holds more than one line".to_string());
    }
    Ok(out.lines().next().map(str::to_string))
}

/// The probe's first line supplies the reported version: the first whitespace-delimited field after an
/// optional `quint` prefix. `None` means the probe supplied no first line; `quint_cause` reports
/// `quint absent`.
pub fn quint_cause(line: Option<&str>, pinned: &str) -> Option<String> {
    let Some(line) = line else {
        return Some("quint absent".to_string());
    };
    let mut fields = line.split_whitespace().peekable();
    fields.next_if_eq(&"quint");
    (fields.next() != Some(pinned)).then(|| format!("quint {line}, pinned {pinned}"))
}

/// An empty `QUINT_HOME` selects the working directory; an unset `QUINT_HOME` selects `.quint` under the
/// account's home directory. The result is absolute. A successful `canonicalize` resolves symlinks; on
/// failure, `quint_home` returns the absolute path.
pub fn quint_home() -> Option<PathBuf> {
    let account = std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(std::env::home_dir);
    let path = std::env::var_os("QUINT_HOME")
        .map(PathBuf::from)
        .or_else(|| account.map(|home| home.join(".quint")))?;
    let empty = path.as_os_str().is_empty();
    let path = std::path::absolute(if empty { ".".into() } else { path }).ok()?;
    Some(std::fs::canonicalize(&path).unwrap_or(path))
}

pub fn apalache_cause(home: Option<&Path>, pinned: &str) -> Option<String> {
    if home.is_some_and(|home| home.to_str().is_none_or(|home| home.contains(':'))) {
        return Some("quint home: a colon or no UTF-8 in the path".to_string());
    }
    let launcher = format!("apalache-dist-{pinned}/apalache/bin/apalache-mc");
    let held = home.is_some_and(|home| home.join(launcher).is_file());
    (!held).then(|| "apalache absent".to_string())
}

fn listening() -> Result<String, String> {
    let run = Command::new("ss").arg("-ltn").output().ok();
    let run = run.filter(|run| run.status.success()).ok_or("ss absent")?;
    text(&run.stdout, "listener probe's standard output").map(str::to_string)
}

/// `listener_cause` reports the first wildcard listener on port 8822, ignoring the interface scope during
/// address comparison. `listener_cause` reports a table error unless the first line starts with `State`.
/// It reports a row error if a scanned row has fewer than four fields.
pub fn listener_cause(ss: &str) -> Option<String> {
    let mut lines = ss.lines();
    if !lines
        .next()
        .is_some_and(|header| header.starts_with("State"))
    {
        return Some("ss: no listener table".to_string());
    }
    for line in lines {
        let Some(local) = line.split_whitespace().nth(3) else {
            return Some("ss: a row with no local address".to_string());
        };
        let (address, port) = local.rsplit_once(':').unwrap_or_default();
        let address = address.split('%').next().unwrap_or_default();
        if port == "8822" && matches!(address, "*" | "0.0.0.0" | "[::]" | "::") {
            return Some(format!("a listener on {local}"));
        }
    }
    None
}

/// The check reads `MODEL` only if its canonical path equals the canonical root joined with `MODEL` and its
/// symlink metadata identifies a regular file. After reading the file, the check reports a file import if a
/// left-trimmed line starts with `import ` or `export ` and contains ` from "`.
pub fn model_cause(root: &Path) -> Option<String> {
    let path = root.join(MODEL);
    let below = std::fs::canonicalize(root)
        .is_ok_and(|real| std::fs::canonicalize(&path).is_ok_and(|file| file == real.join(MODEL)));
    let Some(model) = std::fs::symlink_metadata(&path)
        .ok()
        .filter(|m| below && m.is_file())
        .and_then(|m| read_model(&path, m.len()).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok())
    else {
        return Some(format!(
            "model {MODEL}: no regular text file below the root"
        ));
    };
    let code: Vec<&str> = model
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default())
        .collect();
    let code = code.join("\n");
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut sources = code.match_indices("from").map(|(at, _)| at);
    sources
        .any(|at| !code[..at].ends_with(word) && code[at + 4..].trim_start().starts_with('"'))
        .then(|| format!("model {MODEL}: a file import"))
}

/// `apalache_run_cause` requires at least one line in `out` starting with `# APALACHE version: `. On every
/// such line, the first token after the prefix must equal `pinned`.
pub fn apalache_run_cause(out: &str, pinned: &str) -> Option<String> {
    let start = "# APALACHE version: ";
    let mut lines = out
        .lines()
        .filter(|line| line.starts_with(start.trim_end()))
        .peekable();
    if lines.peek().is_none() {
        return Some("apalache: no version line in the check's output".to_string());
    }
    let off_pin = |line: &&str| {
        let version = line
            .strip_prefix(start)
            .and_then(|v| v.split_whitespace().next());
        version != Some(pinned)
    };
    let mut off = lines.filter(off_pin);
    off.next()
        .map(|line| format!("apalache {line}, pinned {pinned}"))
}

/// The check runs in new user, network and mount namespaces: the network's one interface is the loopback, and
/// the mount namespace keeps writes under `tmp`, including `OUT_DIR`, on a private tmpfs for the namespace's
/// lifetime.
pub fn command(scratch: &Scratch, quint: &Path, home: &Path, root: &Path, pin: &str) -> Command {
    let mut command = scratch.command("unshare");
    for name in "RUN_DIR grpc_proxy https_proxy http_proxy HTTPS_PROXY HTTP_PROXY".split(' ') {
        command.env_remove(name);
    }
    command.env("OUT_DIR", scratch.path.join("tmp/out"));
    command.env("CONFIG_FILE", scratch.path.join(".apalache.json"));
    let jar = format!("apalache-dist-{pin}/apalache/lib/apalache.jar");
    command.env("APALACHE_JAR", home.join(jar));
    command.args(["--user", "--map-root-user", "--net", "--mount", "--"]);
    let shell = "ip link set lo up && mount -t tmpfs -o mode=0700 tmpfs tmp && exec \"$@\"";
    command.args(["sh", "-c", shell, "sh"]);
    command.arg(quint).arg("verify").arg(root.join(MODEL));
    command.args(["--main", "main", "--backend", "tlc"]);
    command.args(["--apalache-version", pin]);
    command.args(["--invariants", "i2", "i3", "i6"]);
    command
}

/// `verdict` treats an exit status of 1 with a `[violation] Found an issue` line prefix as a failure
/// regardless of `states` when `out` also contains one of the two exact lines of `NAMED`.
/// At exit status 0, `verdict` returns `Verdict::Unrun` when `out` contains the completion line and a line
/// that starts with `Error: `, `[violation]`, `[error]` or `[failure]`, in either order.
pub fn verdict(states: u64, exit: Option<i32>, out: &str) -> Verdict {
    let lines: Vec<&str> = out.lines().collect();
    let named = lines.iter().any(|l| NAMED.contains(l));
    if exit == Some(1)
        && named
        && lines
            .iter()
            .any(|l| l.starts_with("[violation] Found an issue"))
    {
        return Verdict::Fail("violation of q_inv".to_string());
    }
    let completed = lines.contains(&"Model checking completed. No error has been found.");
    let starts = |markers: &[&str]| {
        let marked = |l: &&str| markers.iter().any(|m| l.starts_with(m));
        lines.iter().any(marked)
    };
    let veto = ["Error: ", "[violation]", "[error]", "[failure]"];
    if exit == Some(0) && completed && starts(&veto) {
        let violation = starts(&["Error: Invariant ", "[violation]"]);
        let found = if violation {
            "a violation"
        } else {
            "an error line"
        };
        return Verdict::Unrun(format!("{found} beside the completion, exit 0"));
    }
    let census = |line: &&&str| line.contains(" states generated, ");
    let counts: Vec<Option<u64>> = lines
        .iter()
        .filter(census)
        .map(|line| distinct(line))
        .collect();
    match (exit, completed, &counts[..]) {
        (Some(0), true, [Some(n)]) if *n == states => Verdict::Pass,
        (Some(0), true, [Some(n)]) => Verdict::Fail(format!("states {n}, pinned {states}")),
        _ => {
            let status = exit.map_or_else(|| "none".to_string(), |n| n.to_string());
            Verdict::Unrun(format!("no complete run, exit {status}"))
        }
    }
}

/// TLC reports `q_inv` violations with a generic diagnostic or one that names the initial state.
const NAMED: [&str; 2] = [
    "Error: Invariant q_inv is violated.",
    "Error: Invariant q_inv is violated by the initial state:",
];

/// `distinct` returns the distinct-state count from a complete TLC census line with an empty queue. Both
/// counts must match their `u64` decimal rendering, and the distinct count must be at most the generated count.
fn distinct(line: &str) -> Option<u64> {
    let rest = line.strip_suffix(" distinct states found, 0 states left on queue.")?;
    let (generated, found) = rest.split_once(" states generated, ")?;
    let count = |n: &str| n.parse().ok().filter(|value: &u64| value.to_string() == n);
    let (generated, found) = (count(generated)?, count(found)?);
    (found <= generated).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;

    const COMPLETED: &str = "Model checking completed. No error has been found.\n";
    const STATES: &str =
        "5023 states generated, 1000 distinct states found, 0 states left on queue.\n";
    const VIOLATION: &str =
        "Error: Invariant q_inv is violated.\n[violation] Found an issue (2040ms).\n";

    fn read(exit: i32, out: &str) -> String {
        verdict(1000, Some(exit), out).text()
    }

    fn model_lane() -> &'static Lane {
        crate::lanes::LANES
            .iter()
            .find(|l| l.name == "model")
            .unwrap()
    }

    fn fresh(tag: &str) -> PathBuf {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        std::env::temp_dir().join(format!("model-{tag}-{}-{nanos}", std::process::id()))
    }

    fn private(recursive: bool) -> std::fs::DirBuilder {
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700).recursive(recursive);
        builder
    }

    fn owner_only(dir: &Path) {
        private(false).create(dir).unwrap();
        let mode = std::fs::metadata(dir).unwrap().mode();
        assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
    }

    fn remove_named(base: &Path, files: &[&str], dirs: &[&str]) {
        for file in files {
            std::fs::remove_file(base.join(file)).unwrap();
        }
        for dir in dirs.iter().chain([&""]) {
            std::fs::remove_dir(base.join(dir)).unwrap();
        }
    }

    #[test]
    fn a_file_one_byte_past_the_limit_is_refused_under_a_smaller_stated_size() {
        let dir = fresh("limit");
        owner_only(&dir);
        let path = dir.join("model");
        let file = std::fs::File::create_new(&path).unwrap();
        let sized = file.set_len((1 << 20) + 1);
        let answer = read_model(&path, 0).map(|bytes| bytes.len());
        remove_named(&dir, &["model"], &[]);
        sized.unwrap();
        assert_eq!(answer.unwrap_err().kind(), ErrorKind::FileTooLarge);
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
        // The distinct-state count must match the pin exactly; a prefix match in either direction yields `FAIL`.
        let longer = STATES.replace("5023 states", "50230 states");
        let longer = longer.replace("1000 distinct", "10000 distinct");
        assert_eq!(
            read(0, &format!("{COMPLETED}{longer}")),
            "FAIL states 10000, pinned 1000"
        );
        let shorter = STATES.replace("1000 distinct", "100 distinct");
        assert_eq!(
            read(0, &format!("{COMPLETED}{shorter}")),
            "FAIL states 100, pinned 1000"
        );
    }

    /// At exit status 0, `read` returns `UNRUN` for either marker order with a census, and also when the
    /// marker follows completion without a census. At exit status 1, `read` returns `FAIL violation of q_inv`
    /// when `VIOLATION` precedes completion.
    #[test]
    fn a_violation_beside_the_completion_at_exit_0_is_no_pass_in_either_order() {
        let pass = format!("{COMPLETED}{STATES}");
        let conflict = "UNRUN a violation beside the completion, exit 0";
        assert_eq!(read(0, &format!("{pass}{VIOLATION}")), conflict);
        assert_eq!(read(0, &format!("{VIOLATION}{pass}")), conflict);
        let (named, found) = VIOLATION.split_once('\n').unwrap();
        let other = "Error: Invariant i2 is violated.";
        for marker in [named, found.trim_end(), other, "[violation]"] {
            for out in [format!("{pass}{marker}\n"), format!("{marker}\n{pass}")] {
                assert_eq!(read(0, &out), conflict, "{out}");
            }
            let between = format!("{COMPLETED}{marker}\n{STATES}");
            assert_eq!(read(0, &between), conflict, "{between}");
            let uncounted = format!("{COMPLETED}{marker}\n");
            assert_eq!(read(0, &uncounted), conflict, "{uncounted}");
        }
        let wrong = STATES.replace("1000 distinct", "999 distinct");
        assert_eq!(read(0, &format!("{COMPLETED}{wrong}{VIOLATION}")), conflict);
        let error = "UNRUN an error line beside the completion, exit 0";
        for marker in [
            "Error: Deadlock reached.",
            "Error: ",
            "[error] Runtime error",
            "[failure] TLC encountered an error (5ms).",
        ] {
            for out in [format!("{pass}{marker}\n"), format!("{marker}\n{pass}")] {
                assert_eq!(read(0, &out), error, "{out}");
            }
        }
        for line in [
            " [violation] Found an issue",
            " Error: Invariant q_inv is violated.",
            "No Error: Invariant q_inv is violated.",
            " [error] Runtime error",
            " [failure] TLC encountered an error (5ms).",
            "Error:",
            "[ok] No violation found (17069ms).",
        ] {
            assert_eq!(read(0, &format!("{pass}{line}\n")), "pass", "{line}");
        }
        assert_eq!(
            read(0, &format!("{VIOLATION}{STATES}")),
            "UNRUN no complete run, exit 0"
        );
        let unnamed = format!("{pass}[violation] Found an issue\nError: Deadlock reached.\n");
        for (exit, status) in [(Some(1), "1"), (Some(2), "2"), (None, "none")] {
            assert_eq!(
                verdict(1000, exit, &unnamed).text(),
                format!("UNRUN no complete run, exit {status}")
            );
        }
        assert_eq!(
            read(1, &format!("{VIOLATION}{pass}")),
            "FAIL violation of q_inv"
        );
        let failed = format!("{pass}[failure] TLC encountered an error (5ms).\n");
        assert_eq!(read(1, &failed), "UNRUN no complete run, exit 1");
    }

    #[test]
    fn a_violation_by_the_initial_state_at_exit_1_is_a_violation_of_q_inv() {
        const INITIAL: &str = "Error: Invariant q_inv is violated by the initial state:\n\
                               /\\ verdict = \"Init\"\n[violation] Found an issue (563ms).\n";
        assert_eq!(read(1, INITIAL), "FAIL violation of q_inv");
        let pass = format!("{COMPLETED}{STATES}");
        assert_eq!(
            read(1, &format!("{pass}{INITIAL}")),
            "FAIL violation of q_inv"
        );
        for other in [
            INITIAL.replace("q_inv", "i2"),
            INITIAL.replace("state:", "state: x"),
            INITIAL.replace("Error: ", " Error: "),
            INITIAL.replace("[violation] Found an issue", "[violation]"),
        ] {
            assert_eq!(read(1, &other), "UNRUN no complete run, exit 1", "{other}");
        }
        assert_eq!(read(0, INITIAL), "UNRUN no complete run, exit 0");
        assert_eq!(
            read(0, &format!("{pass}{INITIAL}")),
            "UNRUN a violation beside the completion, exit 0"
        );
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
        let unnamed = VIOLATION.replace(
            "Error: Invariant q_inv is violated.\n",
            "Error: Assumption 1 is false.\n",
        );
        assert_eq!(read(1, &unnamed), "UNRUN no complete run, exit 1");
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
        let queued = STATES.replace("0 states left", "3 states left");
        for cut in [
            queued.clone(),
            STATES.replace("1000 distinct", "01000 distinct"),
            STATES.replace("1000 distinct", "+1000 distinct"),
            STATES.replace("5023 states", "x states"),
            STATES.replace("5023 states", "999 states"),
            format!(" {STATES}"),
            STATES.replace(".\n", ". \n"),
            format!("{STATES}{STATES}"),
            format!("{STATES}{queued}"),
            format!("{queued}{STATES}"),
            format!(" {STATES}{STATES}"),
            format!(
                "{STATES}{}",
                STATES.replace(" 0 states left on queue.", " queue unread")
            ),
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
        let equal = STATES.replace("5023 states", "1000 states");
        assert_eq!(read(0, &format!("{COMPLETED}{equal}")), "pass");
        let progress = "Progress(17) at 2026-12-14 21:20:23: 4,556 states generated (4,556 s/min), \
                        1,000 distinct states found (1,000 ds/min), 493 states left on queue.\n";
        assert_eq!(read(0, &format!("{progress}{pass}")), "pass");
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
    fn every_apalache_line_of_the_check_must_name_the_pin() {
        let line =
            "# APALACHE version: 0.63.0 | build: 67b8ec6                       I@20:51:45.792";
        assert_eq!(apalache_run_cause(&format!("x\n{line}\n"), "0.63.0"), None);
        assert_eq!(
            apalache_run_cause(&format!("{line}\n{line}\n"), "0.63.0"),
            None
        );
        let other = line.replace("0.63.0", "0.62.4");
        let off = Some(format!("apalache {other}, pinned 0.63.0"));
        let malformed = line.replace("version: ", "version:");
        let shown = Some(format!("apalache {malformed}, pinned 0.63.0"));
        assert_eq!(
            apalache_run_cause(&format!("{line}\n{malformed}\n"), "0.63.0"),
            shown
        );
        for out in [format!("{other}\n{line}\n"), format!("{line}\n{other}\n")] {
            assert_eq!(apalache_run_cause(&out, "0.63.0"), off, "{out}");
        }
        let none = Some("apalache: no version line in the check's output".to_string());
        assert_eq!(apalache_run_cause(&format!(" {line}\n"), "0.63.0"), none);
        let longer = line.replace("0.63.0", "0.63.0.1");
        let off = Some(format!("apalache {longer}, pinned 0.63.0"));
        assert_eq!(apalache_run_cause(&longer, "0.63.0"), off);
    }

    #[test]
    fn the_command_is_the_check_with_the_lanes_invariants_in_a_loopback_namespace() {
        let lane = model_lane();
        let scratch = Scratch::new(fresh("command")).unwrap();
        let home = Path::new("/the home");
        let quint = Path::new("/the bin/quint");
        let command = command(&scratch, quint, home, Path::new("/a checkout"), "0.64.1");
        let args: Vec<String> = command
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let expected = [
            "--user",
            "--map-root-user",
            "--net",
            "--mount",
            "--",
            "sh",
            "-c",
            "ip link set lo up && mount -t tmpfs -o mode=0700 tmpfs tmp && exec \"$@\"",
            "sh",
            "/the bin/quint",
            "verify",
            "/a checkout/quint/tod_kernel.qnt",
            "--main",
            "main",
            "--backend",
            "tlc",
            "--apalache-version",
            "0.64.1",
            "--invariants",
            "i2",
            "i3",
            "i6",
        ];
        assert_eq!(args, expected);
        let named: Vec<&str> = lane
            .bounds
            .rsplit("; ")
            .next()
            .unwrap()
            .split(' ')
            .collect();
        assert_eq!(&args[args.len() - 3..], named);
        let rows: Vec<String> = lane.rows.iter().map(|r| r.replace("model-", "")).collect();
        assert_eq!(rows, named);
        assert_eq!(command.get_program(), "unshare");
        assert_eq!(command.get_current_dir(), Some(scratch.path.as_path()));
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        let value = |name: &str| envs.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        for name in [
            "RUN_DIR",
            "grpc_proxy",
            "https_proxy",
            "http_proxy",
            "HTTPS_PROXY",
            "HTTP_PROXY",
        ] {
            assert_eq!(value(name), Some(None), "{name}");
        }
        let at = |tail: &str| Some(Some(scratch.path.join(tail).display().to_string()));
        assert_eq!(value("CONFIG_FILE"), at(".apalache.json"));
        assert_eq!(value("OUT_DIR"), at("tmp/out"));
        assert_eq!(value("TMPDIR"), at("tmp"));
        assert_eq!(
            value("PWD"),
            at("").map(|p| p.map(|p| p.trim_end_matches('/').to_string()))
        );
        assert_eq!(value("FORCE_COLOR"), Some(Some("0".into())));
        let jar = "/the home/apalache-dist-0.64.1/apalache/lib/apalache.jar";
        assert_eq!(value("APALACHE_JAR"), Some(Some(jar.into())));
        let config = std::fs::read_to_string(scratch.path.join(".apalache.json")).unwrap();
        assert_eq!(config, "{}\n");
    }

    #[test]
    fn the_lanes_pins_and_tools_are_refused_before_any_probe() {
        let lane = model_lane();
        assert_eq!(lane.tools, ["quint", "apalache"]);
        let extra = Lane {
            tools: &["quint", "apalache", "java"],
            tool: Tool::Model { states: 1000 },
            ..*lane
        };
        let scratch = Scratch::new(fresh("pins")).unwrap();
        let root = Path::new("/nonexistent-checkout");
        let (quint, apalache) = (("quint", "0.35.0"), ("apalache", "0.63.0"));
        for (lane, pins, cause) in [
            (lane, &[quint][..], "no pin for apalache"),
            (lane, &[apalache], "no pin for quint"),
            (lane, &[], "no pin for quint"),
            (&extra, &[quint, apalache], "no pin for java"),
            (
                &extra,
                &[quint, apalache, ("java", "21")],
                "no probe for the lane's tools",
            ),
            (
                lane,
                &[quint, ("apalache", "0.63.0/../..")],
                "apalache pin 0.63.0/../.. is no version",
            ),
            (
                lane,
                &[quint, ("apalache", "0.63.")],
                "apalache pin 0.63. is no version",
            ),
        ] {
            let (verdict, run) = run(lane, root, pins, &scratch, 1000);
            assert_eq!(verdict, Verdict::Unrun(cause.to_string()), "{pins:?}");
            assert!(run.is_none());
        }
    }

    #[test]
    fn refused_pins_and_tools_start_no_probe() {
        let dir = fresh("probes");
        owner_only(&dir);
        let calls = dir.join("calls");
        let script = "#!/bin/sh\nprintf '%s\\n' \"$0 $*\" >> \"$STAND_CALLS\"\n";
        for name in ["quint", "ss"] {
            std::fs::write(dir.join(name), script).unwrap();
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
        let control = Command::new("ss")
            .arg("-ltn")
            .env("PATH", &dir)
            .env("STAND_CALLS", &calls)
            .status();
        assert!(control.unwrap().success(), "the stand-in starts as ss");
        let logged = std::fs::read_to_string(&calls).unwrap();
        assert_eq!(logged, format!("{} -ltn\n", dir.join("ss").display()));
        std::fs::remove_file(&calls).unwrap();
        let name = "model::tests::the_lanes_pins_and_tools_are_refused_before_any_probe";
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
        assert_eq!(
            log.as_ref().err().map(std::io::Error::kind),
            Some(ErrorKind::NotFound),
            "{log:?}"
        );
        remove_named(&dir, &["quint", "ss"], &[]);
    }

    #[test]
    fn the_apalache_probe_reads_the_launcher_of_the_pinned_distribution_in_the_quint_home() {
        let home = fresh("home");
        private(false).create(&home).unwrap();
        let bin = home.join("apalache-dist-0.63.0/apalache/bin");
        private(true).create(&bin).unwrap();
        for dir in [&home, &bin] {
            let mode = std::fs::metadata(dir).unwrap().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
        }
        let absent = Some("apalache absent".to_string());
        assert_eq!(apalache_cause(Some(&home), "0.63.0"), absent);
        private(false).create(bin.join("apalache-mc")).unwrap();
        assert_eq!(apalache_cause(Some(&home), "0.63.0"), absent, "a directory");
        std::fs::remove_dir(bin.join("apalache-mc")).unwrap();
        std::fs::write(bin.join("apalache-mc"), "").unwrap();
        assert_eq!(apalache_cause(Some(&home), "0.63.0"), None);
        assert_eq!(apalache_cause(Some(&home), "0.64.0"), absent);
        assert_eq!(apalache_cause(None, "0.63.0"), absent);
        let dirs = [
            "apalache-dist-0.63.0/apalache/bin",
            "apalache-dist-0.63.0/apalache",
            "apalache-dist-0.63.0",
        ];
        remove_named(
            &home,
            &["apalache-dist-0.63.0/apalache/bin/apalache-mc"],
            &dirs,
        );
    }

    #[test]
    fn a_wildcard_listener_on_the_servers_port_or_an_unread_table_refuses_the_lane() {
        let header = "State Recv-Q Send-Q Local Address:Port Peer Address:Port Process\n";
        assert_eq!(listener_cause(header), None);
        for local in [
            "*:8822",
            "0.0.0.0:8822",
            "[::]:8822",
            ":::8822",
            "*%eth0:8822",
            "[::]%eth0:8822",
        ] {
            let ss = format!("{header}LISTEN 0 4096 {local} *:*\n");
            assert_eq!(
                listener_cause(&ss),
                Some(format!("a listener on {local}")),
                "{local}"
            );
        }
        for local in [
            "127.0.0.1:8822",
            "[::1]:8822",
            "*:8823",
            "0.0.0.0:88220",
            "127.0.0.53%lo:8822",
        ] {
            let ss = format!("{header}LISTEN 0 4096 {local} *:*\n");
            assert_eq!(listener_cause(&ss), None, "{local}");
        }
        let table = Some("ss: no listener table".to_string());
        assert_eq!(listener_cause(""), table);
        assert_eq!(listener_cause("LISTEN 0 4096 127.0.0.1:53 *:*\n"), table);
        let short = format!("{header}LISTEN 0 4096\n");
        assert_eq!(
            listener_cause(&short),
            Some("ss: a row with no local address".into())
        );
    }

    #[test]
    fn the_scratch_directory_is_made_new_owner_only_and_removed_by_its_name() {
        let path = Scratch::name();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        assert!(
            name.starts_with(&format!("tod-formal-{}-", std::process::id())),
            "{name}"
        );
        let path = PathBuf::from(format!("{}-own", path.display()));
        let scratch = Scratch::new(path.clone()).unwrap();
        for dir in [&path, &path.join("tmp")] {
            let mode = std::fs::symlink_metadata(dir).unwrap().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
        }
        let config = std::fs::read_to_string(path.join(".apalache.json")).unwrap();
        assert_eq!(config, "{}\n");
        let again = Scratch::new(path.clone()).err().map(|e| e.kind());
        assert_eq!(again, Some(ErrorKind::AlreadyExists));
        assert!(
            path.join("tmp").is_dir(),
            "the refused second call removes nothing"
        );
        drop(scratch);
        assert!(!path.exists());
    }

    #[test]
    fn an_entry_the_run_did_not_make_keeps_its_directory_and_the_root() {
        let path = fresh("held");
        let scratch = Scratch::new(path.clone()).unwrap();
        owner_only(&path.join("tmp/left"));
        std::fs::write(path.join("tmp/left/file"), "kept").unwrap();
        drop(scratch);
        let kept = std::fs::read_to_string(path.join("tmp/left/file")).unwrap();
        assert_eq!(kept, "kept");
        assert!(!path.join(".apalache.json").exists());
        std::fs::remove_file(path.join("tmp/left/file")).unwrap();
        for dir in [path.join("tmp/left"), path.join("tmp"), path.clone()] {
            std::fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn the_scratch_modes_hold_under_an_open_umask() {
        let name =
            "model::tests::the_scratch_directory_is_made_new_owner_only_and_removed_by_its_name";
        let child = Command::new("sh")
            .args([
                "-c",
                "umask 0 && exec \"$0\" --exact \"$1\" --test-threads 1",
            ])
            .arg(std::env::current_exe().unwrap())
            .arg(name)
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success(), "{shown}");
        assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
    }

    #[test]
    fn the_scratch_directory_goes_on_unwinding_and_after_a_failed_step_and_a_replacement_stays() {
        let path = fresh("unwind");
        let scratch = Scratch::new(path.clone()).unwrap();
        assert!(path.join("tmp").is_dir());
        let unwound = std::panic::catch_unwind(move || {
            let _scratch = scratch;
            panic!("unwinding with the scratch directory held");
        });
        let payload = unwound.expect_err("the closure panics");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"unwinding with the scratch directory held")
        );
        assert!(!path.exists());
        let path = fresh("partial");
        let failed = Scratch::make(path.clone(), "tmp/missing/inner").err();
        assert_eq!(failed.map(|e| e.kind()), Some(ErrorKind::NotFound));
        assert!(!path.exists());
        let spaced = fresh("sp ace");
        owner_only(&spaced);
        let refused = Scratch::new(spaced.join("inner"))
            .err()
            .map(|e| e.to_string());
        assert_eq!(
            refused.as_deref(),
            Some("a space, a tab, a line feed or no UTF-8 in the path")
        );
        assert!(!spaced.join("inner").exists());
        std::fs::remove_dir(&spaced).unwrap();
        let path = fresh("replaced");
        let scratch = Scratch::new(path.clone()).unwrap();
        let moved = fresh("moved");
        std::fs::rename(&path, &moved).unwrap();
        owner_only(&path);
        owner_only(&path.join("tmp"));
        std::fs::write(path.join(".apalache.json"), "kept").unwrap();
        drop(scratch);
        let kept = std::fs::read_to_string(path.join(".apalache.json")).unwrap();
        assert_eq!(kept, "kept");
        assert!(path.join("tmp").is_dir());
        let renamed = fresh("child");
        let scratch = Scratch::new(renamed.clone()).unwrap();
        std::fs::rename(renamed.join("tmp"), moved.join("child-tmp")).unwrap();
        owner_only(&renamed.join("tmp"));
        drop(scratch);
        assert!(renamed.join("tmp").is_dir(), "a replaced child stays");
        assert!(!renamed.join(".apalache.json").exists());
        remove_named(&renamed, &[], &["tmp"]);
        remove_named(&moved, &[".apalache.json"], &["child-tmp", "tmp"]);
        remove_named(&path, &[".apalache.json"], &["tmp"]);
    }

    #[test]
    fn a_link_followed_by_a_parent_step_names_the_physical_directory() {
        let base = fresh("hop");
        private(false).create(&base).unwrap();
        private(true).create(base.join("a/b")).unwrap();
        for dir in [base.clone(), base.join("a"), base.join("a/b")] {
            let mode = std::fs::metadata(&dir).unwrap().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
        }
        std::os::unix::fs::symlink(base.join("a/b"), base.join("link")).unwrap();
        let scratch = Scratch::new(base.join("link/../made")).unwrap();
        let physical = std::fs::canonicalize(&base).unwrap().join("a/made");
        assert_eq!(scratch.path, physical);
        drop(scratch);
        assert!(!physical.exists());
        remove_named(&base, &["link"], &["a/b", "a"]);
    }

    #[test]
    fn a_parent_that_another_account_can_change_refuses_the_scratch_directory() {
        let (mine, third) = (7, 8);
        for (mode, owner, refused) in [
            (0o700, mine, false),
            (0o755, mine, false),
            (0o755, 0, false),
            (0o1777, mine, false),
            (0o1777, 0, false),
            (0o1775, mine, false),
            (0o777, mine, true),
            (0o775, mine, true),
            (0o757, mine, true),
            (0o777, 0, true),
            (0o700, third, true),
            (0o1777, third, true),
        ] {
            assert_eq!(foreign(mode, owner, mine), refused, "{mode:o} {owner}");
        }
        let outer = fresh("open");
        owner_only(&outer);
        let open = outer.join("open");
        owner_only(&open);
        let set = |mode| std::fs::set_permissions(&open, PermissionsExt::from_mode(mode)).unwrap();
        for mode in [0o777, 0o770] {
            set(mode);
            let refused = Scratch::new(open.join("inner")).err();
            assert_eq!(
                refused.map(|e| e.to_string()).as_deref(),
                Some("a parent that another account can change"),
                "{mode:o}"
            );
            assert!(!open.join("inner").exists(), "{mode:o}");
        }
        set(0o1777);
        let scratch = Scratch::new(open.join("inner")).unwrap();
        drop(scratch);
        assert!(!open.join("inner").exists());
        remove_named(&outer, &[], &["open"]);
    }

    /// The parent test runs this test in a child process to capture stderr from `Scratch::drop`.
    #[test]
    fn a_child_drops_a_scratch_directory_it_changed() {
        let Some(case) = std::env::var_os("SCRATCH_DROP") else {
            return;
        };
        let path = PathBuf::from(std::env::var_os("SCRATCH_PATH").unwrap());
        let scratch = Scratch::new(path.clone()).unwrap();
        if case == "gone" {
            std::fs::remove_file(path.join(".apalache.json")).unwrap();
        } else {
            std::fs::rename(&path, path.with_extension("moved")).unwrap();
            std::fs::write(&path, "").unwrap();
        }
        drop(scratch);
    }

    #[test]
    fn an_entry_that_is_gone_draws_no_line_and_an_entry_that_cannot_be_read_draws_its_cause() {
        let child = |case: &str, path: &Path| {
            let name = "model::tests::a_child_drops_a_scratch_directory_it_changed";
            let run = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--test-threads", "1"])
                .env("SCRATCH_DROP", case)
                .env("SCRATCH_PATH", path)
                .output()
                .unwrap();
            let shown = String::from_utf8_lossy(&run.stdout).to_string();
            assert!(shown.contains("test result: ok. 1 passed;"), "{shown}");
            String::from_utf8(run.stderr).unwrap()
        };
        let gone = fresh("gone");
        assert_eq!(child("gone", &gone), "");
        assert!(!gone.exists());
        let file = fresh("file");
        let physical = std::fs::canonicalize(file.parent().unwrap()).unwrap();
        let physical = physical.join(file.file_name().unwrap());
        let line = format!(
            "formal: scratch directory {}/.apalache.json: Not a directory (os error 20)\n",
            physical.display()
        );
        assert_eq!(child("file", &file), line);
        std::fs::remove_file(&file).unwrap();
        remove_named(&file.with_extension("moved"), &[".apalache.json"], &["tmp"]);
    }

    #[test]
    fn a_run_of_kani_lanes_makes_no_scratch_directory_and_a_taken_name_is_refused_once() {
        let kani = &crate::lanes::LANES[..3];
        assert!(
            Scratch::of(kani, || panic!("no name for Kani lanes"))
                .unwrap()
                .is_none()
        );
        let taken = fresh("taken");
        owner_only(&taken);
        std::fs::write(taken.join("sentinel"), "kept").unwrap();
        let mut names = 0;
        let refused = Scratch::of(crate::lanes::LANES, || {
            names += 1;
            taken.clone()
        });
        let line = format!(
            "formal: scratch directory {}: File exists (os error 17)",
            taken.display()
        );
        assert_eq!(refused.err(), Some(line));
        assert_eq!(names, 1);
        assert_eq!(
            std::fs::read_to_string(taken.join("sentinel")).unwrap(),
            "kept"
        );
        remove_named(&taken, &["sentinel"], &[]);
    }

    #[test]
    fn the_model_is_one_regular_file_below_the_root_with_no_file_import() {
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert_eq!(model_cause(&checkout), None);
        let base = fresh("models");
        private(false).create(&base).unwrap();
        let root = |name: &str| {
            let root = base.join(name);
            private(true).create(root.join("quint")).unwrap();
            root
        };
        let no_file = Some(format!(
            "model {MODEL}: no regular text file below the root"
        ));
        let import = Some(format!("model {MODEL}: a file import"));
        for (name, text, cause) in [
            ("same-file", "module m {\n  import tod_kernel.*\n}\n", None),
            ("comment", "// import other.* from \"./other\"\n", None),
            ("word", "module m {\n  val s = xfrom \"y\"\n}\n", None),
            ("name", "module m {\n  val fromOpen = 1\n}\n", None),
            (
                "import",
                "module m {\n  import other.* from \"../other\"\n}\n",
                import.clone(),
            ),
            (
                "export",
                "module m {\n  export other.* from \"./other\"\n}\n",
                import,
            ),
        ] {
            let root = root(name);
            std::fs::write(root.join(MODEL), text).unwrap();
            assert_eq!(model_cause(&root), cause, "{name}");
        }
        let regular = root("regular");
        std::fs::write(regular.join(MODEL), "module m {}\n").unwrap();
        let linked = root("linked");
        std::os::unix::fs::symlink(regular.join(MODEL), linked.join(MODEL)).unwrap();
        assert_eq!(model_cause(&linked), no_file, "a linked file");
        let above = base.join("above");
        private(false).create(&above).unwrap();
        for dir in [base.clone(), regular.join("quint"), above.clone()] {
            let mode = std::fs::metadata(&dir).unwrap().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", dir.display());
        }
        std::os::unix::fs::symlink(regular.join("quint"), above.join("quint")).unwrap();
        assert_eq!(model_cause(&above), no_file, "a linked directory");
        let fifo = root("fifo");
        let made = Command::new("mkfifo")
            .arg(fifo.join(MODEL))
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(model_cause(&fifo), no_file, "a FIFO");
        assert_eq!(model_cause(&root("missing")), no_file, "no file");
        let names = [
            "same-file",
            "comment",
            "word",
            "name",
            "import",
            "export",
            "regular",
            "linked",
            "fifo",
        ];
        let files: Vec<String> = names.iter().map(|n| format!("{n}/{MODEL}")).collect();
        let files: Vec<&str> = files
            .iter()
            .map(String::as_str)
            .chain(["above/quint"])
            .collect();
        let quints: Vec<String> = names
            .iter()
            .chain(&["missing"])
            .map(|n| format!("{n}/quint"))
            .collect();
        let dirs: Vec<&str> = quints
            .iter()
            .map(String::as_str)
            .chain(names)
            .chain(["missing", "above"])
            .collect();
        remove_named(&base, &files, &dirs);
    }

    fn json_text(after_key: &str) -> String {
        let mut json = after_key.split_once(": \"").unwrap().1.chars();
        let mut text = String::new();
        loop {
            match json.next().unwrap() {
                '"' => return text,
                '\\' => text.push(match json.next().unwrap() {
                    'n' => '\n',
                    escaped => escaped,
                }),
                plain => text.push(plain),
            }
        }
    }

    #[test]
    fn each_model_rows_statement_and_mutant_target_stand_once_in_the_model() {
        let model = include_str!("../../../quint/tod_kernel.qnt");
        let ledger = include_str!("../../../verification/ledger.json");
        let places = |model: &str, text: &str| {
            let held: Vec<&str> = model.lines().map(str::trim).collect();
            let fixed: Vec<&str> = text.lines().map(str::trim).collect();
            held.windows(fixed.len())
                .filter(|lines| *lines == fixed)
                .count()
        };
        for id in model_lane().rows {
            let row = ledger
                .split_once(&format!("\n   \"id\": \"{id}\""))
                .unwrap()
                .1;
            let statement = row.split_once("\"statement\": {").unwrap().1;
            let fixed = json_text(statement.split_once("\"text\"").unwrap().1);
            assert_eq!(places(model, &fixed), 1, "the statement of {id}");
            let first = fixed.lines().next().unwrap();
            let weakened = model.replacen(first.trim(), "val weakened = true", 1);
            assert_eq!(places(&weakened, &fixed), 0, "the control of {id}");
            let mutant = row.split_once("\"mutant\": {").unwrap().1;
            let old = json_text(mutant.split_once("\"old\"").unwrap().1);
            assert_eq!(model.matches(&old).count(), 1, "the mutant target of {id}");
        }
    }

    #[test]
    fn the_pinned_count_is_the_one_the_models_check_found_and_shows_in_the_prefix() {
        let entry = include_str!(
            "../../../docs/decisions/96-the-model-is-checked-by-tlc-on-one-finite-instance.md"
        );
        let Tool::Model { states } = model_lane().tool else {
            panic!("the model's lane checks the model");
        };
        let line =
            format!(" states generated, {states} distinct states found, 0 states left on queue.\n");
        assert_eq!(entry.matches(&line).count(), 1);
        let other = Lane {
            tool: Tool::Model { states: 1234 },
            ..*model_lane()
        };
        let pins = [("quint", "0.35.0"), ("apalache", "0.63.0")];
        let prefix = crate::formal::prefix(&other, &pins);
        assert!(
            prefix.ends_with("; i2 i3 i6; 1234 distinct states] quint 0.35.0 apalache 0.63.0: "),
            "{prefix}"
        );
    }
}
