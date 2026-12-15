//! The digest record `verification/digests.json` and the subject list `verification/kani/subjects.json`. The
//! record is rendered from the lane table, the pins and the tree, the subject list from the lane table alone, and
//! each rendering is compared as text with its file in the checkout. No JSON reader enters: a record line reads
//! back only in the one form the rendering writes.

use std::io::Write;
use std::path::Path;

use tod_core::records::ContentHash;

use crate::formal::{Verdict, pins, prefix, project};
use crate::lanes::{LANES, PROOFS, Tool};

/// The digest record, from the root.
pub const RECORD: &str = "verification/digests.json";

/// The subject list of the Kani lanes, from the root.
pub const SUBJECTS: &str = "verification/kani/subjects.json";

/// The value of a file of a lane's set whose name stands in the tree and holds no regular file it can read.
pub const UNREADABLE: &str = "unreadable";

/// One entry of the record: the lane, the key `claim` or a path, and the claim prefix or the file's digest.
pub type Entry = (String, String, String);

/// The entries in table order: each lane's claim prefix, then a digest for each file of its set.
pub fn entries(pins: &[(&str, &str)], root: &Path) -> Vec<Entry> {
    let mut entries = Vec::new();
    for lane in LANES {
        entries.push((lane.name.into(), "claim".into(), prefix(lane, pins)));
        for path in lane.files() {
            entries.push((lane.name.into(), path.into(), digest(&root.join(path))));
        }
    }
    entries
}

/// The lowercase hex of the content hash of a file's bytes, `absent` where the tree lacks the name, or
/// `unreadable` where the name holds no regular file or its read fails.
pub fn digest(path: &Path) -> String {
    match read(path) {
        Ok(bytes) => content_hex(&bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "absent".into(),
        Err(_) => UNREADABLE.into(),
    }
}

/// The bytes of a regular file. The name's type is read first, through a link, so a name that holds no regular
/// file, a named pipe among them, is refused unopened with `InvalidInput`, and a name the tree lacks reads
/// `NotFound`. The type check holds for a path that stays in place while it runs.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    if std::fs::metadata(path)?.is_file() {
        std::fs::read(path)
    } else {
        Err(std::io::ErrorKind::InvalidInput.into())
    }
}

/// The lowercase hex of the content hash of `bytes`: 64 digits, two a byte.
fn content_hex(bytes: &[u8]) -> String {
    let hash = ContentHash::of(bytes);
    hash.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// An entry's line, without the comma that separates it from the next; each string in its debug form, which
/// quotes it and escapes a quote and a backslash as JSON does. That form is JSON for a string with no control
/// character and no other character it writes as `\u{..}`: the table's texts, the paths and the digests hold
/// none, and a pin that holds one fails its lane's probe, so no written record holds it.
fn line((lane, key, value): &Entry) -> String {
    format!("[{lane:?}, {key:?}, {value:?}]")
}

/// The record's text: `[`, one entry a line with a comma behind each but the last, `]` and one line feed.
pub fn render(entries: &[Entry]) -> String {
    let lines: Vec<String> = entries.iter().map(line).collect();
    format!("[\n{}\n]\n", lines.join(",\n"))
}

/// The stale lines of a record's bytes against the rendering: none where the bytes are equal, and at least one
/// where they differ or the record is absent. The bytes alone decide; the record's lines are then read as text
/// with each invalid byte replaced. Each line, read without a trailing comma, is a rendered line, a rendered
/// key with another value, an entry whose lane and key the rendering lacks, or a line that stales the file.
pub fn stale(rendered: &[Entry], record: Option<&[u8]>) -> Vec<String> {
    if record == Some(render(rendered).as_bytes()) {
        return Vec::new();
    }
    let ours: Vec<String> = rendered.iter().map(line).collect();
    let text = record.map(String::from_utf8_lossy).unwrap_or_default();
    let count = text.lines().count();
    let (mut held, mut changed) = (vec![false; ours.len()], vec![false; ours.len()]);
    let (mut extra, mut odd) = (Vec::new(), false);
    for (n, raw) in text.lines().enumerate() {
        let bracket = (n == 0 && raw == "[") || (n + 1 == count && raw == "]");
        let entry = raw.strip_suffix(',').unwrap_or(raw);
        if let Some(at) = ours.iter().position(|ours| ours == entry) {
            held[at] = true;
        } else if let Some((lane, key)) = parse(entry) {
            match rendered.iter().position(|(l, k, _)| l == lane && k == key) {
                Some(at) => changed[at] = true,
                None => extra.push((lane, key)),
            }
        } else {
            odd |= !bracket;
        }
    }
    // An entry is current where the record holds its line and no other value for its key. A lane whose claim is
    // not current gets its one line, and no path line; the others get a line for each path that is not current,
    // in the rendering's order.
    let current = |at: usize| held[at] && !changed[at];
    let claimed = |lane: &str| {
        (0..ours.len()).any(|at| rendered[at].0 == lane && rendered[at].1 == "claim" && current(at))
    };
    let mut lines = Vec::new();
    for (at, (lane, key, _)) in rendered.iter().enumerate() {
        if current(at) {
            continue;
        }
        if key == "claim" {
            lines.push(format!("formal: digest stale: {lane}"));
        } else if claimed(lane) {
            lines.push(format!("formal: digest stale: {lane}: {key}"));
        }
    }
    // The record's entries that the rendering lacks, in the record's order, beside a lane that is no stale one.
    let rendered_lane = |lane: &str| rendered.iter().any(|(l, _, _)| l == lane);
    let shown = extra
        .iter()
        .filter(|(lane, _)| claimed(lane) || !rendered_lane(lane));
    lines.extend(shown.map(|(lane, key)| format!("formal: digest stale: {lane}: {key}")));
    // A line that is no entry names the file; so do bytes that differ where every entry is current, as entries
    // in another order, one entry twice, a bracket or a line feed out of place, or an invalid byte.
    if odd || lines.is_empty() {
        lines.push(format!("formal: digest stale: {RECORD}"));
    }
    lines
}

/// The lane and the key of a line in the entry's form: three strings, each the text of its own debug form, so a
/// string that holds a quote, a backslash, a control character or another character the rendering escapes
/// makes the line no entry, and no such string is printed.
fn parse(entry: &str) -> Option<(&str, &str)> {
    let inner = entry.strip_prefix("[\"")?.strip_suffix("\"]")?;
    let (lane, rest) = inner.split_once("\", \"")?;
    let (key, value) = rest.split_once("\", \"")?;
    let plain = |text: &&str| format!("{text:?}") == format!("\"{text}\"");
    [lane, key, value].iter().all(plain).then_some((lane, key))
}

/// Why `--record` leaves the record as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The renderings before the first lane and after the last differ: status 1.
    Changed,
    /// The verdicts are not one `pass` for each lane of the table: the status the lanes give.
    NotPassed,
    /// A file of a lane's set reads `unreadable`: status 2 where nothing gives 1.
    Unreadable,
}

impl Refusal {
    /// The cause the line of the refusal names.
    pub fn cause(self) -> &'static str {
        match self {
            Refusal::Changed => "a lane's file changed during the run",
            Refusal::NotPassed => "a lane did not pass",
            Refusal::Unreadable => "a lane's file cannot be read",
        }
    }
}

/// Whether `--record` writes, a pure function of the verdicts and the two renderings: the renderings are equal,
/// every lane of the table passed, and every file of the sets was read or is absent. The first refusal in that
/// order that holds is the one named.
pub fn write_cause(verdicts: &[Verdict], before: &[Entry], after: &[Entry]) -> Option<Refusal> {
    if before != after {
        Some(Refusal::Changed)
    } else if verdicts.len() != LANES.len() || verdicts.iter().any(|v| *v != Verdict::Pass) {
        Some(Refusal::NotPassed)
    } else if before.iter().any(|(_, _, value)| value == UNREADABLE) {
        Some(Refusal::Unreadable)
    } else {
        None
    }
}

/// What the records left behind the lane lines: the lines themselves, whether one reads stale (status 1), and
/// whether the record could not be taken, by a file that cannot be read or an admitted write that failed
/// (status 2 where nothing gives 1).
pub struct Records {
    pub lines: Vec<String>,
    pub stale: bool,
    pub unwritten: bool,
}

/// A full run's lines: the subject list's stale lines, then the comparison of the record with `before`, the
/// rendering made before the first lane. It writes nothing.
pub fn compare(root: &Path, before: &[Entry]) -> Records {
    let mut lines = subjects_stale(read(&root.join(SUBJECTS)).ok().as_deref());
    let digests = stale(before, read(&root.join(RECORD)).ok().as_deref());
    let stale = !lines.is_empty() || !digests.is_empty();
    if digests.is_empty() {
        lines.push("formal: digests current".to_string());
    }
    lines.extend(digests);
    Records {
        lines,
        stale,
        unwritten: false,
    }
}

/// A `--record` run's lines: the subject list's stale lines, then the write that `write_cause` admits over
/// `before` and a rendering made now, from the project file's pins as they read now, and the write's line. A
/// stale subject list gives status 1 and leaves the write as it is.
pub fn record(root: &Path, verdicts: &[Verdict], before: &[Entry]) -> Records {
    let mut lines = subjects_stale(read(&root.join(SUBJECTS)).ok().as_deref());
    let subjects_stale = !lines.is_empty();
    let project = project(root);
    let after = entries(&pins(&project), root);
    let refused = |refusal: Refusal| format!("formal: digests not recorded: {}", refusal.cause());
    let (line, stale, unwritten) = match write_cause(verdicts, before, &after) {
        Some(refusal @ Refusal::Changed) => (refused(refusal), true, false),
        Some(refusal @ Refusal::NotPassed) => (refused(refusal), false, false),
        Some(refusal @ Refusal::Unreadable) => (refused(refusal), false, true),
        None => match write(root, &render(before)) {
            Ok(()) => ("formal: digests recorded".to_string(), false, false),
            Err(error) => (
                format!("formal: digests not recorded: {RECORD}: {error}"),
                false,
                true,
            ),
        },
    };
    lines.push(line);
    Records {
        lines,
        stale: stale || subjects_stale,
        unwritten,
    }
}

/// Writes `text` as the record: a new file beside it, `.digests.json.<process id>`, made by `create_new`, which
/// fails where the name exists, written whole and synced, then renamed over the record's name. The rename
/// replaces the name, a link there included, and opens nothing that stood there; a write, a sync or a rename
/// that fails removes the new file, and the record keeps its bytes. The record's directory is refused where a
/// link stands on its path below the canonical root. A reader of the name sees the old bytes or the new; the
/// steps hold no promise across a power loss, and a process that a signal ends between them leaves the new
/// file.
fn write(root: &Path, text: &str) -> std::io::Result<()> {
    let record = root.canonicalize()?.join(RECORD);
    let dir = record.parent().unwrap_or(&record);
    if dir.canonicalize()? != dir {
        return Err(std::io::Error::other(
            "its directory is reached through a link",
        ));
    }
    let new = dir.join(format!(".digests.json.{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&new)?;
    let done = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| std::fs::rename(&new, &record));
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

/// The subject list's text: the constant first line, one line a harness of the Kani lanes in table order with
/// its subjects sorted by path, and the constant last line.
pub fn subjects() -> String {
    let lines: Vec<String> = subject_lines().into_iter().map(|(_, line)| line).collect();
    format!(
        "{{\"harnesses\": {{\"{PROOFS}\": {{\n{}\n}}}}}}\n",
        lines.join(",\n")
    )
}

fn subject_lines() -> Vec<(&'static str, String)> {
    let kani = LANES.iter().filter_map(|lane| match lane.tool {
        Tool::Kani {
            harness, subjects, ..
        } => Some((harness, subjects)),
        Tool::Model { .. } => None,
    });
    let line = |(harness, subjects): (&'static str, &[&str])| {
        (harness, format!("{harness:?}: {subjects:?}"))
    };
    kani.map(line).collect()
}

/// The stale lines of the subject list's bytes: none where they equal the rendering, else one for each harness
/// whose line the file lacks, compared without a trailing comma, or else one that names the file, where it is
/// absent or differs otherwise.
pub fn subjects_stale(file: Option<&[u8]>) -> Vec<String> {
    let whole = || vec![format!("formal: subjects stale: {SUBJECTS}")];
    let Some(file) = file else {
        return whole();
    };
    if file == subjects().as_bytes() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(file);
    let held = |line: &str| {
        text.lines()
            .any(|l| l.strip_suffix(',').unwrap_or(l) == line)
    };
    let missing = subject_lines().into_iter().filter(|(_, line)| !held(line));
    let lines: Vec<String> = missing
        .map(|(h, _)| format!("formal: subjects stale: {h}"))
        .collect();
    if lines.is_empty() { whole() } else { lines }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::formal::{self, Mode, PROJECT};

    const PINS: &[(&str, &str)] = &[
        ("kani", "0.68.0"),
        ("cbmc", "6.11.0"),
        ("quint", "0.35.0"),
        ("apalache", "0.63.0"),
    ];

    /// A project file whose `tools` lines give `PINS`.
    const PROJECT_TEXT: &str =
        "tools:\n  - kani 0.68.0\n  - cbmc 6.11.0\n  - quint 0.35.0\n  - apalache 0.63.0\n";

    const BASE_SUBJECTS: &str = include_str!("../../../verification/kani/subjects.json");

    const MACHINES: &str = "crates/tod-core/src/machines.rs";

    /// The published BLAKE3 digest of `abc`; its byte `03` pins the zero of each byte's two digits.
    const ABC: &str = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";

    fn entry(lane: &str, key: &str, value: &str) -> Entry {
        (lane.to_string(), key.to_string(), value.to_string())
    }

    /// The record of `LANES` with the stated digests: every file's value is `<n>` of its place in the table.
    fn rendered() -> Vec<Entry> {
        let mut entries = Vec::new();
        for lane in LANES {
            entries.push(entry(lane.name, "claim", &prefix(lane, PINS)));
            for (n, path) in lane.files().iter().enumerate() {
                entries.push(entry(lane.name, path, &format!("{n:064x}")));
            }
        }
        entries
    }

    fn stale_of(record: &str) -> Vec<String> {
        stale(&rendered(), Some(record.as_bytes()))
    }

    fn file_line() -> String {
        format!("formal: digest stale: {RECORD}")
    }

    /// A new root under the system's temporary directory, made by `create_dir`, which fails where the name
    /// exists, before anything below it; then the directories of the lanes' files, the subject list and the
    /// project file. Each name the tree makes or writes is listed. When a case that passed ends, each listed
    /// name is removed as a name, a link unfollowed, the last listed first, and then the root, which fails where
    /// an unlisted name remains. A case that fails leaves its tree for inspection.
    struct Tree {
        root: PathBuf,
        names: Vec<String>,
    }

    impl Tree {
        fn new(name: &str) -> Tree {
            let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
            let pid = std::process::id();
            Tree::at(std::env::temp_dir().join(format!("digests-{name}-{pid}-{nanos}")))
        }

        fn at(root: PathBuf) -> Tree {
            if let Err(error) = std::fs::create_dir(&root) {
                panic!("a new directory {}: {error}", root.display());
            }
            let mut tree = Tree {
                root,
                names: Vec::new(),
            };
            let dirs = [
                "verification",
                "verification/kani",
                "crates",
                "crates/tod-core",
            ];
            for dir in dirs.into_iter().chain(["crates/tod-core/src", "quint"]) {
                tree.dir(dir);
            }
            tree.write(SUBJECTS, BASE_SUBJECTS);
            tree.write(PROJECT, PROJECT_TEXT);
            tree
        }

        fn path(&self, name: &str) -> PathBuf {
            self.root.join(name)
        }

        /// Lists a name the case makes by other means.
        fn list(&mut self, name: &str) {
            if !self.names.iter().any(|listed| listed == name) {
                self.names.push(name.to_string());
            }
        }

        fn dir(&mut self, name: &str) {
            std::fs::create_dir(self.path(name)).unwrap();
            self.list(name);
        }

        fn write(&mut self, name: &str, bytes: impl AsRef<[u8]>) {
            std::fs::write(self.path(name), bytes).unwrap();
            self.list(name);
        }

        fn bytes(&self, name: &str) -> Vec<u8> {
            std::fs::read(self.path(name)).unwrap()
        }

        /// The tree's entries under `PINS`.
        fn entries(&self) -> Vec<Entry> {
            entries(PINS, &self.root)
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            if std::thread::panicking() {
                return;
            }
            for name in self.names.iter().rev() {
                let path = self.root.join(name);
                let removed = match std::fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_dir() => std::fs::remove_dir(&path),
                    Ok(_) => std::fs::remove_file(&path),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error),
                };
                if let Err(error) = removed {
                    panic!("removing {}: {error}", path.display());
                }
            }
            if let Err(error) = std::fs::remove_dir(&self.root) {
                panic!("removing {}: {error}", self.root.display());
            }
        }
    }

    /// Runs every lane of the table over `tree` in `mode` through `formal::run`, with the project file's pins
    /// as they read at the start; `lane` gives the verdict of the lane at each place.
    fn run(tree: &Tree, mode: Mode, mut lane: impl FnMut(usize) -> Verdict) -> (u8, Vec<String>) {
        let project = formal::project(&tree.root);
        let pins = formal::pins(&project);
        let mut place = 0;
        formal::run(LANES, mode, &tree.root, &pins, |_| {
            place += 1;
            lane(place - 1)
        })
    }

    /// Makes a named pipe at `path` and a writer that waits for a reader: a read that opens the pipe gets
    /// `pipe\n` and the pipe's end, so a case that opens it ends with the wrong bytes and waits on nothing.
    fn pipe(path: &Path) -> std::thread::JoinHandle<std::io::Result<()>> {
        let made = std::process::Command::new("mkfifo").arg(path).status();
        assert!(made.unwrap().success(), "mkfifo");
        let path = path.to_path_buf();
        std::thread::spawn(move || std::fs::write(path, "pipe\n"))
    }

    /// Lets the writer of `pipe` end: a reader opened with Linux's `O_NONBLOCK` returns at once, with a writer
    /// waiting or none.
    fn release(path: &Path, writer: std::thread::JoinHandle<std::io::Result<()>>) {
        use std::os::unix::fs::OpenOptionsExt;
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(0o4000)
            .open(path)
            .unwrap();
        writer.join().unwrap().unwrap();
        drop(reader);
    }

    #[test]
    fn the_hex_of_the_empty_input_is_the_digest_the_cores_test_pins() {
        let empty = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
        assert_eq!(content_hex(b""), empty);
        assert_eq!(content_hex(b"abc"), ABC);
        assert_eq!(digest(Path::new("/nonexistent/tod-file")), "absent");
    }

    #[test]
    fn a_small_list_of_entries_renders_one_entry_a_line_between_the_brackets() {
        let entries = [
            entry("kani-i6", "claim", "formal: kani-i6 kani \"q\" \\ x: "),
            entry("kani-i6", "crates/tod-core/src/records/values.rs", "absent"),
        ];
        let text = "[\n[\"kani-i6\", \"claim\", \"formal: kani-i6 kani \\\"q\\\" \\\\ x: \"],\n\
                    [\"kani-i6\", \"crates/tod-core/src/records/values.rs\", \"absent\"]\n]\n";
        assert_eq!(render(&entries), text);
        assert_eq!(
            render(&[entry("a", "b", "c\n")]),
            "[\n[\"a\", \"b\", \"c\\n\"]\n]\n"
        );
    }

    #[test]
    fn the_table_renders_seventeen_entries_in_table_order_with_each_lanes_files_sorted() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let entries = entries(PINS, &root);
        let src = |file: &str| format!("crates/tod-core/src/{file}");
        let (proofs, values) = (src("proofs.rs"), src("records/values.rs"));
        let (machines, states) = (src("machines.rs"), src("records/states.rs"));
        let mut wanted = vec![
            ("kani-i2", "claim".to_string()),
            ("kani-i2", machines.clone()),
        ];
        wanted.push(("kani-i2", proofs.clone()));
        for file in ["ids", "operation", "refs", "states", "values"] {
            wanted.push(("kani-i2", src(&format!("records/{file}.rs"))));
        }
        wanted.extend([("kani-i3", "claim".into()), ("kani-i3", machines)]);
        wanted.extend([("kani-i3", proofs.clone()), ("kani-i3", states)]);
        wanted.extend([("kani-i6", "claim".into()), ("kani-i6", proofs)]);
        wanted.extend([("kani-i6", values), ("model", "claim".into())]);
        wanted.push(("model", "quint/tod_kernel.qnt".into()));
        let keys: Vec<(&str, String)> = entries
            .iter()
            .map(|(l, k, _)| (l.as_str(), k.clone()))
            .collect();
        assert_eq!(keys, wanted);
        assert_eq!(render(&entries).lines().count(), 19);
        assert!(
            entries[15]
                .2
                .starts_with("formal: model quint-tlc exhaustive-within-bounds [2 workers")
        );
        for (_, key, value) in entries.iter().filter(|(_, k, _)| k != "claim") {
            assert!(
                value.len() == 64
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "{key}"
            );
        }
    }

    #[test]
    fn each_difference_of_the_record_gives_its_stale_line() {
        let text = render(&rendered());
        assert_eq!(stale_of(&text), Vec::<String>::new());
        let every_lane: Vec<String> = LANES
            .iter()
            .map(|l| format!("formal: digest stale: {}", l.name))
            .collect();
        assert_eq!(stale(&rendered(), None), every_lane);
        let without_model: Vec<Entry> = rendered().into_iter().filter(|e| e.0 != "model").collect();
        assert_eq!(
            stale_of(&render(&without_model)),
            ["formal: digest stale: model"]
        );
        let values = "crates/tod-core/src/records/values.rs";
        let changed = text.replacen(
            &format!("{values}\", \"{:064x}", 6),
            &format!("{values}\", \"{:064x}", 9),
            1,
        );
        assert_eq!(
            stale_of(&changed),
            [format!("formal: digest stale: kani-i2: {values}")]
        );
        let claim = text.replace("; 6 covers]", "; 5 covers]");
        assert_eq!(stale_of(&claim), ["formal: digest stale: kani-i6"]);
        let lacking: Vec<Entry> = rendered()
            .into_iter()
            .filter(|e| !(e.0 == "kani-i3" && e.1.ends_with("states.rs")))
            .collect();
        let states = "crates/tod-core/src/records/states.rs";
        assert_eq!(
            stale_of(&render(&lacking)),
            [format!("formal: digest stale: kani-i3: {states}")]
        );
        let mut extra = rendered();
        extra.insert(3, entry("kani-i2", "crates/tod-core/src/lib.rs", "absent"));
        extra.push(entry("link", "claim", "formal: link"));
        let lines = [
            "formal: digest stale: kani-i2: crates/tod-core/src/lib.rs",
            "formal: digest stale: link: claim",
        ];
        assert_eq!(stale_of(&render(&extra)), lines);
        let both = render(&extra).replace("; 8 covers]", "; 9 covers]");
        assert_eq!(
            stale_of(&both),
            [
                "formal: digest stale: kani-i2",
                "formal: digest stale: link: claim"
            ]
        );
    }

    #[test]
    fn another_order_and_a_line_that_is_no_entry_stale_the_record_file() {
        let file = file_line();
        let mut reordered = rendered();
        reordered.swap(1, 2);
        assert_eq!(stale_of(&render(&reordered)), std::slice::from_ref(&file));
        let text = render(&rendered());
        for odd in [
            text.replacen("[\n", "[\n{}\n", 1),
            text.replacen("[\n", "", 1),
            text.replace("\n]\n", "\n]"),
            text.replace("\n]\n", "\n]\n\n"),
            format!("{text}{text}"),
        ] {
            assert_eq!(stale_of(&odd), std::slice::from_ref(&file), "{odd}");
        }
        let spaced = text.replacen("\"],\n", "\"] ,\n", 1);
        assert_eq!(
            stale_of(&spaced),
            ["formal: digest stale: kani-i2".to_string(), file.clone()]
        );
        let model = text.replace("quint/tod_kernel.qnt\", \"", "quint/tod_kernel.qnt\", \"1");
        let lines = [
            "formal: digest stale: model: quint/tod_kernel.qnt".to_string(),
            file.clone(),
        ];
        assert_eq!(stale_of(&format!("{}x\n", model)), lines);
        // A bracket inside the record is no entry, while the first `[` and the last `]` stay in place.
        for stray in [
            model.replacen("[\n", "[\n]\n", 1),
            model.replacen("\n]\n", "\n[\n]\n", 1),
        ] {
            assert_ne!(stray, model);
            assert_eq!(stale_of(&stray), lines, "{stray}");
        }
        // A string that its debug form escapes makes a line no entry, and its text is never printed.
        for name in [
            "li\rnk",
            "li\u{1b}nk",
            "li\0nk",
            "li\u{2028}nk",
            "li\u{202e}nk",
        ] {
            let raw = text.replacen("[\n", &format!("[\n[\"{name}\", \"claim\", \"x\"],\n"), 1);
            assert_eq!(stale_of(&raw), std::slice::from_ref(&file), "{name:?}");
        }
    }

    #[test]
    fn the_bytes_decide_so_an_invalid_byte_never_reads_as_its_replacement() {
        let small = [entry("a", "claim", "x\u{fffd}")];
        let bytes = render(&small).into_bytes();
        assert_eq!(stale(&small, Some(&bytes)), Vec::<String>::new());
        let at = bytes
            .windows(3)
            .position(|w| w == [0xef, 0xbf, 0xbd])
            .unwrap();
        let invalid = [&bytes[..at], &[0xff], &bytes[at + 3..]].concat();
        assert_eq!(String::from_utf8_lossy(&invalid), render(&small));
        assert_eq!(stale(&small, Some(&invalid)), [file_line()]);
    }

    #[test]
    fn a_second_value_for_a_rendered_key_names_its_lane_or_its_path_beside_its_rendered_line() {
        let text = render(&rendered());
        let values = "crates/tod-core/src/records/values.rs";
        let changed = text.replacen(
            &format!("{values}\", \"{:064x}", 6),
            &format!("{values}\", \"{:064x}", 9),
            1,
        );
        assert_ne!(changed, text);
        let claim = line(&rendered()[15]).replace("distinct states]", "distinct states ]");
        let states = "crates/tod-core/src/records/states.rs";
        let digest = format!("[\"kani-i3\", \"{states}\", \"{:064x}\"]", 7);
        assert!(!text.contains(&digest));
        let doubled = changed.replacen("[\n", &format!("[\n{claim},\n{digest},\n"), 1);
        assert_eq!(
            stale_of(&doubled),
            [
                format!("formal: digest stale: kani-i2: {values}"),
                format!("formal: digest stale: kani-i3: {states}"),
                "formal: digest stale: model".to_string(),
            ]
        );
    }

    #[test]
    fn path_lines_stand_in_table_order_ahead_of_the_records_extra_entries_in_the_records_order() {
        let mut stored = rendered();
        let sources = ["machines.rs", "records/ids.rs", "records/states.rs"];
        let [machines, ids, states] = sources.map(|file| format!("crates/tod-core/src/{file}"));
        for (lane, path) in [
            ("kani-i2", &ids),
            ("kani-i2", &machines),
            ("kani-i3", &states),
        ] {
            let at = stored
                .iter()
                .position(|e| e.0 == lane && e.1 == *path)
                .unwrap();
            assert_ne!(stored[at].2, "f".repeat(64));
            stored[at].2 = "f".repeat(64);
        }
        stored.reverse();
        stored.insert(0, entry("link", "claim", "formal: link"));
        stored.insert(1, entry("kani-i2", "crates/tod-core/src/lib.rs", "absent"));
        assert_eq!(
            stale_of(&render(&stored)),
            [
                format!("formal: digest stale: kani-i2: {machines}"),
                format!("formal: digest stale: kani-i2: {ids}"),
                format!("formal: digest stale: kani-i3: {states}"),
                "formal: digest stale: link: claim".to_string(),
                "formal: digest stale: kani-i2: crates/tod-core/src/lib.rs".to_string(),
            ]
        );
        for lane in LANES {
            if let Tool::Kani { subjects, .. } = lane.tool {
                assert!(subjects.is_sorted(), "{}", lane.name);
            }
        }
    }

    #[test]
    fn the_subject_list_renders_the_bases_file_and_names_a_harness_that_lacks_its_line() {
        assert_eq!(subjects(), BASE_SUBJECTS);
        let stale = |text: &str| subjects_stale(Some(text.as_bytes()));
        assert_eq!(stale(BASE_SUBJECTS), Vec::<String>::new());
        let lacking = BASE_SUBJECTS.replace(
            "\"crates/tod-core/src/machines.rs\", \"crates/tod-core/src/records/states.rs\"",
            "\"crates/tod-core/src/machines.rs\"",
        );
        assert_ne!(lacking, BASE_SUBJECTS);
        assert_eq!(
            stale(&lacking),
            ["formal: subjects stale: kani_i3_wait_settles_once"]
        );
        let whole = format!("formal: subjects stale: {SUBJECTS}");
        assert_eq!(subjects_stale(None), std::slice::from_ref(&whole));
        assert_eq!(
            stale(&BASE_SUBJECTS.replace("}}}", "}} }")),
            std::slice::from_ref(&whole)
        );
        let comma = BASE_SUBJECTS.replace("values.rs\"]\n}}}", "values.rs\"],\n}}}");
        assert_eq!(stale(&comma), std::slice::from_ref(&whole));
        let mut invalid = BASE_SUBJECTS.as_bytes().to_vec();
        invalid.push(0xff);
        assert_eq!(subjects_stale(Some(&invalid)), [whole]);
    }

    #[test]
    fn the_record_is_written_only_behind_one_pass_a_lane_over_equal_renderings_of_read_files() {
        let (pass, fail, unrun) = (
            Verdict::Pass,
            Verdict::Fail("x".into()),
            Verdict::Unrun("y".into()),
        );
        let all = |verdict: &Verdict| vec![verdict.clone(); LANES.len()];
        let one_unlike = |verdict: &Verdict| {
            let mut verdicts = all(&pass);
            verdicts[1] = verdict.clone();
            verdicts
        };
        let (before, mut after) = (rendered(), rendered());
        assert_eq!(write_cause(&all(&pass), &before, &after), None);
        let not_passed = Some(Refusal::NotPassed);
        assert_eq!(
            write_cause(&one_unlike(&unrun), &before, &after),
            not_passed
        );
        assert_eq!(write_cause(&one_unlike(&fail), &before, &after), not_passed);
        let short = &all(&pass)[1..];
        for verdicts in [&[][..], short, &[pass.clone(), pass.clone()]] {
            assert_eq!(write_cause(verdicts, &before, &after), not_passed);
        }
        let mut unreadable = rendered();
        unreadable[1].2 = UNREADABLE.into();
        let cause = write_cause(&all(&pass), &unreadable, &unreadable);
        assert_eq!(cause, Some(Refusal::Unreadable));
        assert_eq!(
            write_cause(&one_unlike(&unrun), &unreadable, &unreadable),
            not_passed
        );
        after[1].2 = "absent".into();
        let changed = Some(Refusal::Changed);
        assert_eq!(write_cause(&all(&pass), &before, &after), changed);
        assert_eq!(write_cause(&one_unlike(&unrun), &before, &after), changed);
        assert_eq!(write_cause(&[], &before, &after), changed);
        assert_eq!(
            Refusal::Changed.cause(),
            "a lane's file changed during the run"
        );
        assert_eq!(Refusal::NotPassed.cause(), "a lane did not pass");
        assert_eq!(Refusal::Unreadable.cause(), "a lane's file cannot be read");
    }

    #[test]
    fn a_root_that_already_stands_is_refused_before_any_write() {
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let pid = std::process::id();
        let occupied = std::env::temp_dir().join(format!("digests-occupied-{pid}-{nanos}"));
        std::fs::create_dir(&occupied).unwrap();
        std::fs::write(occupied.join("kept"), "kept\n").unwrap();
        let taken = std::panic::catch_unwind(|| Tree::at(occupied.clone()));
        assert!(taken.is_err());
        assert_eq!(std::fs::read(occupied.join("kept")).unwrap(), b"kept\n");
        assert!(!occupied.join("verification").exists());
        std::fs::remove_file(occupied.join("kept")).unwrap();
        std::fs::remove_dir(&occupied).unwrap();
    }

    #[test]
    fn a_files_digest_is_the_hash_of_its_bytes_and_a_changed_byte_stales_its_lanes() {
        let mut tree = Tree::new("bytes");
        tree.write(MACHINES, "abc");
        let before = tree.entries();
        let digests: Vec<&str> = before
            .iter()
            .filter(|(_, key, _)| key == MACHINES)
            .map(|(_, _, value)| value.as_str())
            .collect();
        assert_eq!(digests, [ABC, ABC]);
        let proofs = before.iter().find(|(_, key, _)| key == PROOFS).unwrap();
        assert_eq!(proofs.2, "absent");
        tree.write(RECORD, render(&before));
        tree.write(MACHINES, "abd");
        let records = compare(&tree.root, &tree.entries());
        assert_eq!(
            records.lines,
            [
                format!("formal: digest stale: kani-i2: {MACHINES}"),
                format!("formal: digest stale: kani-i3: {MACHINES}"),
            ]
        );
        assert!(records.stale && !records.unwritten);
        assert_eq!(tree.bytes(RECORD), render(&before).as_bytes());
    }

    #[test]
    fn a_full_run_judges_each_file_alone_and_puts_the_subject_lines_ahead_and_writes_nothing() {
        let mut tree = Tree::new("full");
        tree.write(MACHINES, "abc");
        let current = render(&tree.entries());
        let pass = |_| Verdict::Pass;
        let digests_current = "formal: digests current".to_string();
        let subjects_line = format!("formal: subjects stale: {SUBJECTS}");
        let every_lane: Vec<String> = LANES
            .iter()
            .map(|l| format!("formal: digest stale: {}", l.name))
            .collect();
        tree.write(RECORD, &current);
        let ran = run(&tree, Mode::Full, pass);
        assert_eq!(ran, (0, vec![digests_current.clone()]));
        tree.write(RECORD, "old\n");
        let mut old = every_lane.clone();
        old.push(file_line());
        assert_eq!(run(&tree, Mode::Full, pass), (1, old));
        assert_eq!(tree.bytes(RECORD), b"old\n");
        std::fs::remove_file(tree.path(RECORD)).unwrap();
        assert_eq!(run(&tree, Mode::Full, pass), (1, every_lane.clone()));
        assert!(!tree.path(RECORD).exists());
        tree.write(RECORD, &current);
        tree.write(SUBJECTS, BASE_SUBJECTS.replace("}}}", "}} }"));
        let lines = vec![subjects_line.clone(), digests_current];
        assert_eq!(run(&tree, Mode::Full, pass), (1, lines));
        assert_eq!(tree.bytes(RECORD), current.as_bytes());
        std::fs::remove_file(tree.path(SUBJECTS)).unwrap();
        std::fs::remove_file(tree.path(RECORD)).unwrap();
        let mut both = vec![subjects_line];
        both.extend(every_lane);
        assert_eq!(run(&tree, Mode::Full, pass), (1, both));
        assert!(!tree.path(RECORD).exists());
    }

    #[test]
    fn a_full_run_compares_the_rendering_made_before_its_first_lane() {
        let mut tree = Tree::new("full-first");
        tree.write(MACHINES, "abc");
        let current = render(&tree.entries());
        tree.write(RECORD, &current);
        let machines = tree.path(MACHINES);
        let changing = |place| {
            if place == 0 {
                std::fs::write(&machines, "abd").unwrap();
            }
            Verdict::Pass
        };
        let ran = run(&tree, Mode::Full, changing);
        assert_eq!(ran, (0, vec!["formal: digests current".to_string()]));
        assert_eq!(tree.bytes(RECORD), current.as_bytes());
        let row = formal::run(&LANES[2..3], Mode::Row, &tree.root, PINS, |_| {
            Verdict::Unrun("kani absent".into())
        });
        assert_eq!(row, (2, Vec::new()));
        assert_eq!(tree.bytes(RECORD), current.as_bytes());
    }

    #[test]
    fn record_writes_the_rendering_behind_every_pass_over_an_unchanged_tree() {
        let mut tree = Tree::new("written");
        tree.write(MACHINES, "abc");
        tree.write(RECORD, "old\n");
        let mut calls = 0;
        let ran = run(&tree, Mode::Record, |_| {
            calls += 1;
            Verdict::Pass
        });
        assert_eq!(ran, (0, vec!["formal: digests recorded".to_string()]));
        assert_eq!(calls, LANES.len());
        assert_eq!(tree.bytes(RECORD), render(&tree.entries()).as_bytes());
        tree.write(SUBJECTS, BASE_SUBJECTS.replace("}}}", "}} }"));
        tree.write(RECORD, "old\n");
        let ran = run(&tree, Mode::Record, |_| Verdict::Pass);
        let lines = vec![
            format!("formal: subjects stale: {SUBJECTS}"),
            "formal: digests recorded".to_string(),
        ];
        assert_eq!(ran, (1, lines));
        assert_eq!(tree.bytes(RECORD), render(&tree.entries()).as_bytes());
    }

    #[test]
    fn record_beside_a_lane_that_did_not_pass_writes_nothing_with_the_lanes_status() {
        let mut tree = Tree::new("not-passed");
        tree.write(RECORD, "old\n");
        let line = vec!["formal: digests not recorded: a lane did not pass".to_string()];
        let unrun = |place| match place {
            1 => Verdict::Unrun("quint absent".into()),
            _ => Verdict::Pass,
        };
        assert_eq!(run(&tree, Mode::Record, unrun), (2, line.clone()));
        let fail = |place| match place {
            3 => Verdict::Fail("violation of q_inv".into()),
            _ => Verdict::Pass,
        };
        assert_eq!(run(&tree, Mode::Record, fail), (1, line));
        assert_eq!(tree.bytes(RECORD), b"old\n");
    }

    #[test]
    fn record_over_a_file_or_a_pin_changed_during_the_run_writes_nothing_with_status_1() {
        let mut tree = Tree::new("changed");
        tree.write(MACHINES, "abc");
        tree.write(RECORD, "old\n");
        let changed = vec![format!(
            "formal: digests not recorded: {}",
            Refusal::Changed.cause()
        )];
        let (machines, project) = (tree.path(MACHINES), tree.path(PROJECT));
        for (at, path, text) in [
            (0, &machines, "abd".to_string()),
            (LANES.len() - 1, &machines, "abe".to_string()),
            (
                2,
                &project,
                PROJECT_TEXT.replace("cbmc 6.11.0", "cbmc 6.12.0"),
            ),
        ] {
            let mut calls = 0;
            let ran = run(&tree, Mode::Record, |place| {
                calls += 1;
                if place == at {
                    std::fs::write(path, &text).unwrap();
                }
                Verdict::Pass
            });
            assert_eq!(ran, (1, changed.clone()), "{at}");
            assert_eq!(calls, LANES.len());
            assert_eq!(tree.bytes(RECORD), b"old\n");
        }
        tree.write(PROJECT, PROJECT_TEXT);
        let unrun_and_changed = |place| {
            if place == 0 {
                std::fs::write(&machines, "abf").unwrap();
            }
            Verdict::Unrun("kani absent".into())
        };
        assert_eq!(run(&tree, Mode::Record, unrun_and_changed), (1, changed));
        assert_eq!(tree.bytes(RECORD), b"old\n");
    }

    #[test]
    fn a_write_that_fails_names_its_cause_keeps_what_stood_and_gives_status_2() {
        let mut tree = Tree::new("unwritable");
        tree.dir(RECORD);
        tree.write(&format!("{RECORD}/inner"), "inner\n");
        let cause = format!("formal: digests not recorded: {RECORD}: ");
        let (status, lines) = run(&tree, Mode::Record, |_| Verdict::Pass);
        let [line] = &lines[..] else {
            panic!("{lines:?}")
        };
        assert!(line.starts_with(&cause), "{line}");
        assert_eq!(status, 2);
        assert_eq!(tree.bytes(&format!("{RECORD}/inner")), b"inner\n");
        tree.write(SUBJECTS, BASE_SUBJECTS.replace("}}}", "}} }"));
        let (status, lines) = run(&tree, Mode::Record, |_| Verdict::Pass);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], format!("formal: subjects stale: {SUBJECTS}"));
        assert!(lines[1].starts_with(&cause), "{lines:?}");
        assert_eq!(status, 1);
    }

    #[test]
    fn a_staging_name_that_stands_refuses_the_write_and_keeps_its_bytes() {
        let mut tree = Tree::new("staged");
        tree.write(RECORD, "old\n");
        let staged = format!("verification/.digests.json.{}", std::process::id());
        tree.write(&staged, "staged\n");
        let (status, lines) = run(&tree, Mode::Record, |_| Verdict::Pass);
        assert_eq!(status, 2, "{lines:?}");
        let cause = format!("formal: digests not recorded: {RECORD}: ");
        assert!(lines[0].starts_with(&cause), "{lines:?}");
        assert_eq!(tree.bytes(RECORD), b"old\n");
        assert_eq!(tree.bytes(&staged), b"staged\n");
    }

    #[test]
    fn the_write_replaces_a_link_at_the_record_and_refuses_a_linked_directory() {
        let mut tree = Tree::new("links");
        tree.write("verification/target", "target\n");
        std::os::unix::fs::symlink("target", tree.path(RECORD)).unwrap();
        tree.list(RECORD);
        let recorded = (0, vec!["formal: digests recorded".to_string()]);
        assert_eq!(run(&tree, Mode::Record, |_| Verdict::Pass), recorded);
        assert_eq!(tree.bytes("verification/target"), b"target\n");
        let rendering = render(&tree.entries());
        assert_eq!(tree.bytes(RECORD), rendering.as_bytes());
        assert!(!tree.path(RECORD).is_symlink());
        std::fs::remove_file(tree.path(RECORD)).unwrap();
        std::fs::hard_link(tree.path("verification/target"), tree.path(RECORD)).unwrap();
        assert_eq!(run(&tree, Mode::Record, |_| Verdict::Pass), recorded);
        assert_eq!(tree.bytes("verification/target"), b"target\n");
        assert_eq!(tree.bytes(RECORD), rendering.as_bytes());
        let real = tree.path("real");
        std::fs::rename(tree.path("verification"), &real).unwrap();
        std::os::unix::fs::symlink("real", tree.path("verification")).unwrap();
        std::fs::write(real.join("digests.json"), "old\n").unwrap();
        let (status, lines) = run(&tree, Mode::Record, |_| Verdict::Pass);
        let refused = format!(
            "formal: digests not recorded: {RECORD}: its directory is reached through a link"
        );
        assert_eq!((status, lines), (2, vec![refused]));
        assert_eq!(std::fs::read(real.join("digests.json")).unwrap(), b"old\n");
        std::fs::remove_file(tree.path("verification")).unwrap();
        std::fs::rename(&real, tree.path("verification")).unwrap();
    }

    #[test]
    fn a_lane_file_that_cannot_be_read_stales_its_lanes_and_refuses_the_record() {
        let mut tree = Tree::new("unreadable");
        let absent = render(&tree.entries());
        tree.dir(MACHINES);
        let entries = tree.entries();
        let machines: Vec<&str> = entries
            .iter()
            .filter(|(_, key, _)| key == MACHINES)
            .map(|(_, _, value)| value.as_str())
            .collect();
        assert_eq!(machines, [UNREADABLE, UNREADABLE]);
        tree.write(RECORD, &absent);
        let stale_lines = vec![
            format!("formal: digest stale: kani-i2: {MACHINES}"),
            format!("formal: digest stale: kani-i3: {MACHINES}"),
        ];
        assert_eq!(run(&tree, Mode::Full, |_| Verdict::Pass), (1, stale_lines));
        let refused = format!(
            "formal: digests not recorded: {}",
            Refusal::Unreadable.cause()
        );
        let ran = run(&tree, Mode::Record, |_| Verdict::Pass);
        assert_eq!(ran, (2, vec![refused]));
        assert_eq!(tree.bytes(RECORD), absent.as_bytes());
    }

    #[test]
    fn a_named_pipe_is_never_opened_and_reads_as_no_file() {
        let mut tree = Tree::new("pipes");
        tree.write(MACHINES, "abc");
        let current = render(&tree.entries());
        tree.write(RECORD, &current);
        std::fs::remove_file(tree.path(MACHINES)).unwrap();
        let writer = pipe(&tree.path(MACHINES));
        assert_eq!(digest(&tree.path(MACHINES)), UNREADABLE);
        release(&tree.path(MACHINES), writer);
        std::fs::remove_file(tree.path(MACHINES)).unwrap();
        tree.write(MACHINES, "abc");
        std::fs::remove_file(tree.path(SUBJECTS)).unwrap();
        let subjects_writer = pipe(&tree.path(SUBJECTS));
        std::fs::remove_file(tree.path(RECORD)).unwrap();
        let record_writer = pipe(&tree.path(RECORD));
        let mut wanted = vec![format!("formal: subjects stale: {SUBJECTS}")];
        wanted.extend(
            LANES
                .iter()
                .map(|l| format!("formal: digest stale: {}", l.name)),
        );
        assert_eq!(run(&tree, Mode::Full, |_| Verdict::Pass), (1, wanted));
        release(&tree.path(SUBJECTS), subjects_writer);
        release(&tree.path(RECORD), record_writer);
        std::fs::remove_file(tree.path(SUBJECTS)).unwrap();
        tree.write(SUBJECTS, BASE_SUBJECTS);
        // A reader held open lets a write that opened the pipe end at once, so a regression reads wrong here.
        use std::os::unix::fs::OpenOptionsExt;
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(0o4000)
            .open(tree.path(RECORD))
            .unwrap();
        let recorded = (0, vec!["formal: digests recorded".to_string()]);
        assert_eq!(run(&tree, Mode::Record, |_| Verdict::Pass), recorded);
        drop(reader);
        assert!(
            std::fs::symlink_metadata(tree.path(RECORD))
                .unwrap()
                .is_file()
        );
        assert_eq!(tree.bytes(RECORD), current.as_bytes());
    }
}
