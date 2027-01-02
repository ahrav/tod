//! The digest record, rendered from the lane table, the pins and the tree, and the subject list, rendered from the
//! lane table; equal bytes decide each is current, and a line reads back only in the form the rendering writes.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use tod_core::records::ContentHash;

use crate::formal::{Verdict, prefix};
use crate::lanes::{LANES, Lane, PROOFS, Tool};

pub const RECORD: &str = "verification/digests.json";
pub const SUBJECTS: &str = "verification/kani/subjects.json";

/// The value of a file of a lane's set whose name stands in the tree and holds no regular file it can read.
pub const UNREADABLE: &str = "unreadable";

/// Whether `text` is printable ASCII with no quote and no backslash, the alphabet of every string the records
/// hold: its debug form and its JSON form are the text between two quotes.
pub fn plain(text: &str) -> bool {
    text.bytes()
        .all(|b| (b' '..=b'~').contains(&b) && b != b'"' && b != b'\\')
}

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

/// The lowercase hex of the content hash of a file's bytes, `absent` where the tree holds no entry at the name
/// (a link on a directory of the path to nothing included), or `unreadable` for every other failed read.
pub fn digest(path: &Path) -> String {
    match read(path) {
        Ok(bytes) => content_hex(&bytes),
        Err(error) if absent(path, &error) => "absent".into(),
        Err(_) => UNREADABLE.into(),
    }
}

/// Whether a failed read found no entry at the name: `NotFound`, with no link standing at the name itself.
fn absent(path: &Path, error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound && std::fs::symlink_metadata(path).is_err()
}

/// Reads regular files through symlinks. For a stable path, the metadata check rejects other file types
/// before opening them. The model's size limit also applies if the file grows during the read.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        Err(std::io::ErrorKind::InvalidInput.into())
    } else if path.ends_with(crate::lanes::MODEL) {
        crate::model::read_model(path, meta.len())
    } else {
        std::fs::read(path)
    }
}

fn content_hex(bytes: &[u8]) -> String {
    let hash = ContentHash::of(bytes);
    hash.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// An entry's line without its comma: three strings in their debug form, which is their JSON form, since each is
/// `plain` (the table's texts, the paths, the digests and the pins that `formal::pins` admits).
fn line((lane, key, value): &Entry) -> String {
    format!("[{lane:?}, {key:?}, {value:?}]")
}

pub fn render(entries: &[Entry]) -> String {
    let lines: Vec<String> = entries.iter().map(line).collect();
    format!("[\n{}\n]\n", lines.join(",\n"))
}

/// The stale lines of a record's bytes: none where they equal the rendering and it holds no `unreadable` file,
/// else at least one. Each line, read as text without a trailing comma, is a rendered line, a rendered key with
/// another value, an entry the rendering lacks, or a line that stales the file, as one with an invalid byte.
pub fn stale(rendered: &[Entry], record: Option<&[u8]>) -> Vec<String> {
    let unread = |at: usize| rendered[at].2 == UNREADABLE;
    let same_bytes = record == Some(render(rendered).as_bytes());
    if same_bytes && !(0..rendered.len()).any(unread) {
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
    // An entry is current where the record holds its line, no other value for its key, and its file was read. A
    // lane's claim stands ahead of its paths: a claim not current gives its lane's one line, and no path line.
    let matches = |at: usize| held[at] && !changed[at];
    let (mut lines, mut stale_claims) = (Vec::new(), Vec::new());
    for (at, (lane, key, _)) in rendered.iter().enumerate() {
        if matches(at) && !unread(at) {
            continue;
        }
        if key == "claim" {
            stale_claims.push(lane.as_str());
            lines.push(format!("formal: digest stale: {lane}"));
        } else if !stale_claims.contains(&lane.as_str()) {
            lines.push(format!("formal: digest stale: {lane}: {key}"));
        }
    }
    // The record's entries that the rendering lacks, in the record's order, beside no stale claim; a line that is
    // no entry names the file.
    let shown = extra
        .iter()
        .filter(|(lane, _)| !stale_claims.contains(lane));
    lines.extend(shown.map(|(lane, key)| format!("formal: digest stale: {lane}: {key}")));
    if odd || (!same_bytes && extra.is_empty() && (0..rendered.len()).all(matches)) {
        lines.push(format!("formal: digest stale: {RECORD}"));
    }
    lines
}

/// The lane and the key of a line of three `plain` strings in the entry's form; any other string makes the line
/// no entry, so a control or a non-ASCII character is never printed.
fn parse(entry: &str) -> Option<(&str, &str)> {
    let inner = entry.strip_prefix("[\"")?.strip_suffix("\"]")?;
    let (lane, rest) = inner.split_once("\", \"")?;
    let (key, value) = rest.split_once("\", \"")?;
    [lane, key, value]
        .into_iter()
        .all(plain)
        .then_some((lane, key))
}

/// Why `--record` leaves the record as it is: status 1 for `Changed`, else 2 where no lane is `FAIL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Changed,
    NotPassed,
    Unreadable,
}

impl Refusal {
    pub fn cause(self) -> &'static str {
        match self {
            Refusal::Changed => "a lane's file changed during the run",
            Refusal::NotPassed => "a lane did not pass",
            Refusal::Unreadable => "a lane's file cannot be read",
        }
    }
}

pub fn write_cause(
    lanes: &[Lane],
    verdicts: &[Verdict],
    before: &[Entry],
    after: &[Entry],
) -> Option<Refusal> {
    let claims = |lanes: &[Lane]| lanes.iter().map(|l| prefix(l, &[])).collect::<Vec<_>>();
    let complete = claims(lanes) == claims(LANES) && verdicts.len() == LANES.len();
    if before != after {
        Some(Refusal::Changed)
    } else if !complete || verdicts.iter().any(|v| *v != Verdict::Pass) {
        Some(Refusal::NotPassed)
    } else if before.iter().any(|(_, _, value)| value == UNREADABLE) {
        Some(Refusal::Unreadable)
    } else {
        None
    }
}

/// The records' lines behind the lane lines, whether one reads stale (status 1), and whether the record could
/// not be taken: a refusal other than `Changed` or a failed write (status 2 where nothing gives 1).
pub struct Records {
    pub lines: Vec<String>,
    pub stale: bool,
    pub unwritten: bool,
}

/// A full run's lines: the subject list's stale lines, then the record against `before`, the rendering made before
/// the first lane; a record that stands and cannot be read stales the file.
pub fn compare(root: &Path, before: &[Entry]) -> Records {
    let mut lines = subjects_stale(read(&root.join(SUBJECTS)).ok().as_deref());
    let path = root.join(RECORD);
    let digests = match read(&path) {
        Ok(bytes) => stale(before, Some(&bytes)),
        Err(error) if absent(&path, &error) => stale(before, None),
        Err(_) => vec![format!("formal: digest stale: {RECORD}")],
    };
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

pub fn record(
    root: &Path,
    lanes: &[Lane],
    verdicts: &[Verdict],
    before: &[Entry],
    after: &[Entry],
) -> Records {
    let mut lines = subjects_stale(read(&root.join(SUBJECTS)).ok().as_deref());
    let subjects_stale = !lines.is_empty();
    let refused = |refusal: Refusal| format!("formal: digests not recorded: {}", refusal.cause());
    let (line, stale, unwritten) = match write_cause(lanes, verdicts, before, after) {
        Some(refusal @ Refusal::Changed) => (refused(refusal), true, false),
        Some(refusal @ (Refusal::NotPassed | Refusal::Unreadable)) => {
            (refused(refusal), false, true)
        }
        None => match write(root, &render(before), &stage(), File::sync_all) {
            Ok(()) => ("formal: digests recorded".to_string(), false, false),
            Err(e) => (
                format!("formal: digests not recorded: {RECORD}: {e}"),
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

fn stage() -> String {
    let nanos = std::time::UNIX_EPOCH.elapsed().map_or(0, |t| t.as_nanos());
    format!(".digests.json.{}-{nanos}", std::process::id())
}

/// Writes `text` by a new file `stage` beside the record, made by `create_new`, synced by `sync` and renamed over
/// the record's name, which opens nothing that stood there; a failed step attempts the new file's removal. A
/// linked directory is refused; the decision entry states what the steps hold.
fn write(
    root: &Path,
    text: &str,
    stage: &str,
    sync: impl FnOnce(&File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let record = root.canonicalize()?.join(RECORD);
    let dir = record.parent().expect("a directory");
    if dir.canonicalize()? != dir {
        return Err(std::io::Error::other(
            "its directory is reached through a link",
        ));
    }
    let new = dir.join(stage);
    let named = |error: std::io::Error| {
        std::io::Error::new(error.kind(), format!("verification/{stage}: {error}"))
    };
    let mut file = File::create_new(&new).map_err(named)?;
    let done = file
        .write_all(text.as_bytes())
        .and_then(|()| sync(&file))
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

/// The subject list's stale lines: none for the rendering's bytes, else one for each harness whose line the file
/// lacks without a trailing comma, or else one that names the file.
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

    const MODEL: &str = "quint/tod_kernel.qnt";

    /// The published BLAKE3 digest of `abc`; its byte `03` pins the zero of each byte's two digits.
    const ABC: &str = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";

    /// The published BLAKE3 digest of the empty input, which the core's own test pins.
    const EMPTY: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

    /// The published BLAKE3 digest of the one byte 0, which the simulation's report test pins.
    const ZERO: &str = "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213";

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

    fn refused(refusal: Refusal) -> Vec<String> {
        vec![format!("formal: digests not recorded: {}", refusal.cause())]
    }

    /// A new root under the system's temporary directory, made by `create_dir`, which fails where the name
    /// exists, before anything below it; then the directories of the lanes' files, the subject list and the
    /// project file. Each name the tree makes or writes is listed. When a case that passed ends, each listed
    /// name is removed as a name, a link unfollowed, the last listed first, and then the root, which fails where
    /// an unlisted name remains. Each removal resolves its name from the root again, so the teardown trusts the
    /// root and the directories under it to stay in place after setup. A case that fails leaves its tree for
    /// inspection.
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
                "crates/tod-core/src",
                "quint",
            ];
            for dir in dirs {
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

        /// The tree's value for `key` in the entry of `lane`.
        fn value(&self, lane: &str, key: &str) -> String {
            let entries = self.entries();
            let found = entries.into_iter().find(|(l, k, _)| l == lane && k == key);
            found.unwrap().2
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

    /// Runs every lane of the table over the root `root` in `mode` through `formal::run`, with the project
    /// file's pins as they read at the start; `lane` gives the verdict of the lane at each place.
    fn run_at(
        root: &Path,
        mode: Mode,
        mut lane: impl FnMut(usize) -> Verdict,
    ) -> (u8, Vec<String>) {
        let project = formal::project(root);
        let pins = formal::pins(&project);
        let mut place = 0;
        formal::run(LANES, mode, root, &pins, |_| {
            place += 1;
            lane(place - 1)
        })
    }

    fn run(tree: &Tree, mode: Mode, lane: impl FnMut(usize) -> Verdict) -> (u8, Vec<String>) {
        run_at(&tree.root, mode, lane)
    }

    #[test]
    fn the_hex_of_the_empty_input_is_the_digest_the_cores_test_pins() {
        assert_eq!(content_hex(b""), EMPTY);
        assert_eq!(content_hex(b"abc"), ABC);
        assert_eq!(content_hex(&[0]), ZERO);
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
        assert!(plain(" ~'abc") && !plain("a\"b") && !plain("a\\b"));
        for odd in [
            "\u{1b}", "\0", "\t", "\u{7f}", "\u{e9}", "\u{2028}", "\u{202e}",
        ] {
            assert!(!plain(odd), "{odd:?}");
        }
    }

    #[test]
    fn the_table_renders_seventeen_entries_in_table_order_with_each_lanes_files_sorted() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let entries = entries(PINS, &root);
        let (i2, i3, i6) = ("kani-i2", "kani-i3", "kani-i6");
        let src = "crates/tod-core/src";
        let wanted = [
            (i2, "claim".to_string()),
            (i2, format!("{src}/machines.rs")),
            (i2, format!("{src}/proofs.rs")),
            (i2, format!("{src}/records/ids.rs")),
            (i2, format!("{src}/records/operation.rs")),
            (i2, format!("{src}/records/refs.rs")),
            (i2, format!("{src}/records/states.rs")),
            (i2, format!("{src}/records/values.rs")),
            (i3, "claim".to_string()),
            (i3, format!("{src}/machines.rs")),
            (i3, format!("{src}/proofs.rs")),
            (i3, format!("{src}/records/states.rs")),
            (i6, "claim".to_string()),
            (i6, format!("{src}/proofs.rs")),
            (i6, format!("{src}/records/values.rs")),
            ("model", "claim".to_string()),
            ("model", MODEL.to_string()),
        ];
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
        assert!(
            entries[15]
                .2
                .ends_with("; i2 i3 i6; 5690695 distinct states] quint 0.35.0 apalache 0.63.0: ")
        );
        let project = PROJECT_TEXT.replace("quint 0.35.0", "quint 0.36.0");
        let repinned = super::entries(&formal::pins(&project), &root);
        let mut expected = entries.clone();
        expected[15].2 = expected[15].2.replace("quint 0.35.0", "quint 0.36.0");
        assert_eq!(repinned, expected);
        assert_eq!(
            stale(&repinned, Some(render(&entries).as_bytes())),
            ["formal: digest stale: model"]
        );
        for (lane, key, value) in &entries {
            assert!(plain(lane) && plain(key) && plain(value), "{lane} {key}");
        }
        for (_, key, value) in entries.iter().filter(|(_, k, _)| k != "claim") {
            assert!(
                value.len() == 64
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "{key}"
            );
        }
        for lane in LANES {
            if let Tool::Kani {
                harness, subjects, ..
            } = lane.tool
            {
                assert!(
                    plain(harness) && subjects.iter().all(|s| plain(s)),
                    "{harness}"
                );
                assert!(subjects.is_sorted(), "{}", lane.name);
            }
        }
        assert!(plain(PROOFS));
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
        // A string of an extra entry that is not plain, in any of its three places, makes the line no entry, and
        // its text is never printed; the same entry with plain strings is named.
        let with = |line: &str| text.replacen("[\n", &format!("[\n{line},\n"), 1);
        let named = ["formal: digest stale: link: claim".to_string()];
        assert_eq!(stale_of(&with("[\"link\", \"claim\", \"x\"]")), named);
        for odd in [
            "\r", "\u{1b}", "\0", "\u{2028}", "\u{202e}", "\u{e9}", "\\", "\"",
        ] {
            for line in [
                format!("[\"li{odd}nk\", \"claim\", \"x\"]"),
                format!("[\"link\", \"cl{odd}aim\", \"x\"]"),
                format!("[\"link\", \"claim\", \"x{odd}\"]"),
            ] {
                assert_eq!(
                    stale_of(&with(&line)),
                    std::slice::from_ref(&file),
                    "{line:?}"
                );
            }
        }
    }

    #[test]
    fn the_bytes_decide_and_a_line_that_is_no_utf8_is_no_entry() {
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
        // In a plain rendering an invalid byte makes its line no entry: beside another changed digest, the line of
        // each, then the file's.
        let text = render(&rendered());
        let values = "crates/tod-core/src/records/values.rs";
        let i6_values = format!("[\"kani-i6\", \"{values}\", \"{:064x}\"]", 1);
        let changed = text.replacen(&format!("{:064x}\"]", 0), &format!("{:064x}\"]", 7), 1);
        assert_ne!(changed, text);
        let at = changed.find(&i6_values).unwrap() + i6_values.len() - 3;
        let mut invalid = changed.into_bytes();
        invalid[at] = 0xff;
        assert_eq!(
            stale(&rendered(), Some(&invalid)),
            [
                format!("formal: digest stale: kani-i2: {MACHINES}"),
                format!("formal: digest stale: kani-i6: {values}"),
                file_line(),
            ]
        );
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
        let model = rendered()[16].clone();
        let other_model = line(&entry("model", MODEL, &"e".repeat(64)));
        let stale_model = changed.replace(&line(&model), &other_model);
        assert_ne!(stale_model, changed);
        let claim = line(&rendered()[15]).replace("distinct states]", "distinct states ]");
        let states = "crates/tod-core/src/records/states.rs";
        let digest = format!("[\"kani-i3\", \"{states}\", \"{:064x}\"]", 7);
        assert!(!text.contains(&digest));
        let wanted = [
            format!("formal: digest stale: kani-i2: {values}"),
            format!("formal: digest stale: kani-i3: {states}"),
            "formal: digest stale: model".to_string(),
        ];
        // The second value stands ahead of the rendered line, then behind it; a doubled claim also hides its
        // lane's stale path and its extra entry.
        let extra = line(&entry("model", "quint/old.qnt", "absent"));
        for base in [&changed, &stale_model] {
            let ahead = base.replacen("[\n", &format!("[\n{claim},\n{digest},\n{extra},\n"), 1);
            let behind = base.replace("\n]\n", &format!(",\n{claim},\n{digest},\n{extra}\n]\n"));
            for doubled in [ahead, behind] {
                assert_eq!(stale_of(&doubled), wanted, "{doubled}");
            }
        }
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
        let cause = |lanes: &[Lane], verdicts: &[Verdict], before: &[Entry], after: &[Entry]| {
            write_cause(lanes, verdicts, before, after)
        };
        let (before, mut after) = (rendered(), rendered());
        assert_eq!(cause(LANES, &all(&pass), &before, &after), None);
        let not_passed = Some(Refusal::NotPassed);
        assert_eq!(
            cause(LANES, &one_unlike(&unrun), &before, &after),
            not_passed
        );
        assert_eq!(
            cause(LANES, &one_unlike(&fail), &before, &after),
            not_passed
        );
        let short = &all(&pass)[1..];
        for verdicts in [&[][..], short, &[pass.clone(), pass.clone()]] {
            assert_eq!(cause(LANES, verdicts, &before, &after), not_passed);
        }
        // Lanes other than the table's never record, whatever their verdicts: a part of it, a lane twice, and a
        // lane with another count.
        let copy = |lane: &Lane, more: u32| Lane {
            tool: match lane.tool {
                Tool::Kani {
                    harness,
                    covers,
                    subjects,
                } => Tool::Kani {
                    harness,
                    covers: covers + more,
                    subjects,
                },
                Tool::Model { states } => Tool::Model { states },
            },
            ..*lane
        };
        let same: Vec<Lane> = LANES.iter().map(|lane| copy(lane, 0)).collect();
        assert_eq!(cause(&same, &all(&pass), &before, &after), None);
        let part = &LANES[..LANES.len() - 1];
        assert_eq!(cause(part, &all(&pass)[1..], &before, &after), not_passed);
        let twice: Vec<Lane> = [0, 0, 2, 3].map(|at| copy(&LANES[at], 0)).into();
        assert_eq!(cause(&twice, &all(&pass), &before, &after), not_passed);
        let counted: Vec<Lane> = LANES.iter().map(|lane| copy(lane, 1)).collect();
        assert_eq!(cause(&counted, &all(&pass), &before, &after), not_passed);
        let mut unreadable = rendered();
        unreadable[1].2 = UNREADABLE.into();
        let both = cause(LANES, &all(&pass), &unreadable, &unreadable);
        assert_eq!(both, Some(Refusal::Unreadable));
        let beside_unrun = cause(LANES, &one_unlike(&unrun), &unreadable, &unreadable);
        assert_eq!(beside_unrun, not_passed);
        // An unreadable file at one end alone is a changed file.
        let changed = Some(Refusal::Changed);
        assert_eq!(cause(LANES, &all(&pass), &unreadable, &before), changed);
        assert_eq!(cause(LANES, &all(&pass), &before, &unreadable), changed);
        after[1].2 = "absent".into();
        assert_eq!(cause(LANES, &all(&pass), &before, &after), changed);
        assert_eq!(cause(LANES, &one_unlike(&unrun), &before, &after), changed);
        assert_eq!(cause(LANES, &[], &before, &after), changed);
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
    fn model_digest_accepts_one_mib_and_refuses_one_byte_more() {
        let mut tree = Tree::new("model-size");
        let mut bytes = vec![0; 1 << 20];
        tree.write(MODEL, &bytes);
        assert_eq!(tree.value("model", MODEL), content_hex(&bytes));
        bytes.push(0);
        tree.write(MODEL, &bytes);
        tree.write(MACHINES, &bytes);
        assert_eq!(tree.value("model", MODEL), UNREADABLE);
        assert_eq!(tree.value("kani-i2", MACHINES), content_hex(&bytes));
    }

    #[test]
    fn a_files_digest_is_the_hash_of_its_bytes_and_a_changed_byte_stales_its_lanes() {
        let mut tree = Tree::new("bytes");
        tree.write(MACHINES, "abc");
        tree.write(PROOFS, "");
        tree.write(MODEL, [0]);
        for lane in ["kani-i2", "kani-i3"] {
            assert_eq!(tree.value(lane, MACHINES), ABC);
        }
        for lane in ["kani-i2", "kani-i3", "kani-i6"] {
            assert_eq!(tree.value(lane, PROOFS), EMPTY);
        }
        assert_eq!(tree.value("model", MODEL), ZERO);
        let states = "crates/tod-core/src/records/states.rs";
        assert_eq!(tree.value("kani-i3", states), "absent");
        let before = tree.entries();
        tree.write(RECORD, render(&before));
        let edits: [(&str, &[u8], &[&str]); 3] = [
            (MACHINES, b"abc\n", &["kani-i2", "kani-i3"]),
            (PROOFS, b"\n", &["kani-i2", "kani-i3", "kani-i6"]),
            (MODEL, b"\0\n", &["model"]),
        ];
        for (path, bytes, lanes) in edits {
            let kept = tree.bytes(path);
            tree.write(path, bytes);
            let records = compare(&tree.root, &tree.entries());
            let wanted: Vec<String> = lanes
                .iter()
                .map(|lane| format!("formal: digest stale: {lane}: {path}"))
                .collect();
            assert_eq!(records.lines, wanted, "{path}");
            assert!(records.stale && !records.unwritten);
            tree.write(path, kept);
        }
        assert_eq!(tree.bytes(RECORD), render(&before).as_bytes());
        let records = compare(&tree.root, &tree.entries());
        assert_eq!(records.lines, ["formal: digests current"]);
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
        tree.write(SUBJECTS, "old\n");
        let args = ["formal", "--row", "i3-wait-settles-once"].map(str::to_owned);
        let (lanes, mode) = formal::select(&args).unwrap();
        let mut called = Vec::new();
        let row = formal::run(lanes, mode, &tree.root, PINS, |lane| {
            called.push(lane.name);
            Verdict::Pass
        });
        assert_eq!(called, ["kani-i3"]);
        assert_eq!(row, (0, Vec::new()));
        assert_eq!(tree.bytes(SUBJECTS), b"old\n");
        assert_eq!(tree.bytes(RECORD), current.as_bytes());
    }

    #[test]
    fn a_full_run_reads_the_saved_record_after_the_final_lane() {
        let mut tree = Tree::new("full-last");
        let current = render(&tree.entries());
        tree.write(RECORD, &current);
        let changed = current.strip_suffix('\n').unwrap();
        let ran = run(&tree, Mode::Full, |place| {
            if place == LANES.len() - 1 {
                std::fs::write(tree.path(RECORD), changed).unwrap();
            }
            Verdict::Pass
        });
        assert_eq!(ran, (1, vec![file_line()]));
        assert_eq!(tree.bytes(RECORD), changed.as_bytes());
    }

    #[test]
    fn record_writes_the_rendering_behind_every_pass_over_an_unchanged_tree() {
        let mut tree = Tree::new("written");
        tree.write(MACHINES, "abc");
        assert!(std::fs::symlink_metadata(tree.path(RECORD)).is_err());
        let mut calls = 0;
        let ran = run(&tree, Mode::Record, |_| {
            calls += 1;
            Verdict::Pass
        });
        assert_eq!(ran, (0, vec!["formal: digests recorded".to_string()]));
        assert_eq!(calls, LANES.len());
        tree.list(RECORD);
        assert_eq!(tree.bytes(RECORD), render(&tree.entries()).as_bytes());
        tree.write(RECORD, "old\n");
        let ran = run(&tree, Mode::Record, |_| Verdict::Pass);
        assert_eq!(ran, (0, vec!["formal: digests recorded".to_string()]));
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
        assert_eq!(run(&tree, Mode::Record, fail), (1, line.clone()));
        assert_eq!(tree.bytes(RECORD), b"old\n");
        // A part of the table never records, though each of its lanes passes.
        let pins = formal::pins(PROJECT_TEXT);
        for part in [&LANES[..0], &LANES[..LANES.len() - 1], &LANES[1..]] {
            let ran = formal::run(part, Mode::Record, &tree.root, &pins, |_| Verdict::Pass);
            assert_eq!(ran, (2, line.clone()), "{}", part.len());
        }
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
    fn a_staging_name_that_stands_refuses_the_write_by_its_name_and_keeps_its_bytes() {
        let mut tree = Tree::new("staged");
        tree.write(RECORD, "old\n");
        let leftover = format!("verification/.digests.json.{}", std::process::id());
        tree.write(&leftover, "leftover\n");
        let ran = run(&tree, Mode::Record, |_| Verdict::Pass);
        assert_eq!(ran, (0, vec!["formal: digests recorded".to_string()]));
        tree.write(RECORD, "old\n");
        tree.write("verification/.stage", "staged\n");
        let error = write(&tree.root, "new\n", ".stage", File::sync_all).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert!(
            error.to_string().starts_with("verification/.stage: "),
            "{error}"
        );
        assert_eq!(tree.bytes(RECORD), b"old\n");
        assert_eq!(tree.bytes("verification/.stage"), b"staged\n");
        assert_eq!(tree.bytes(&leftover), b"leftover\n");
        let name = stage();
        let nanos = name.strip_prefix(&format!(".digests.json.{}-", std::process::id()));
        assert!(
            nanos.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
            "{name}"
        );
    }

    #[test]
    fn a_failed_sync_leaves_the_record_and_removes_the_staged_file() {
        let mut tree = Tree::new("sync");
        tree.write(RECORD, "old\n");
        let (record, staged) = (tree.path(RECORD), tree.path("verification/.stage"));
        let mut synced = false;
        let failed = write(&tree.root, "new\n", ".stage", |file| {
            synced = true;
            assert_eq!(file.metadata()?.len(), 4);
            assert_eq!(std::fs::read(&staged)?, b"new\n");
            assert_eq!(std::fs::read(&record)?, b"old\n");
            Err(std::io::Error::other("sync refused"))
        });
        assert!(synced);
        assert_eq!(failed.unwrap_err().to_string(), "sync refused");
        assert_eq!(tree.bytes(RECORD), b"old\n");
        assert!(std::fs::symlink_metadata(&staged).is_err());
        assert_eq!(
            write(&tree.root, "new\n", ".stage", |_| Ok(())).ok(),
            Some(())
        );
        assert_eq!(tree.bytes(RECORD), b"new\n");
        assert!(std::fs::symlink_metadata(&staged).is_err());
    }

    #[test]
    fn the_scratch_of_the_lanes_is_dropped_before_the_record_is_rendered_again() {
        struct Guard(PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                std::fs::write(&self.0, "dropped").unwrap();
            }
        }
        let mut tree = Tree::new("dropped");
        tree.write(MACHINES, "abc");
        tree.write(RECORD, "old\n");
        let pins = formal::pins(PROJECT_TEXT);
        let guard = Guard(tree.path(MACHINES));
        let ran = formal::run(LANES, Mode::Record, &tree.root, &pins, move |_| {
            let _held = &guard;
            Verdict::Pass
        });
        assert_eq!(ran, (1, refused(Refusal::Changed)));
        assert_eq!(tree.bytes(RECORD), b"old\n");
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
        let stale_lines = vec![
            format!("formal: digest stale: kani-i2: {MACHINES}"),
            format!("formal: digest stale: kani-i3: {MACHINES}"),
        ];
        // A record that holds `absent`, or `unreadable` itself, never reads current for a file it never read.
        let unreadable = render(&entries);
        for (text, also) in [
            (absent.as_str(), None),
            (&unreadable, None),
            (&format!("{unreadable}\n"), Some(file_line())),
            (unreadable.strip_suffix('\n').unwrap(), Some(file_line())),
        ] {
            tree.write(RECORD, text);
            let mut wanted = stale_lines.clone();
            wanted.extend(also);
            assert_eq!(run(&tree, Mode::Full, |_| Verdict::Pass), (1, wanted));
        }
        tree.write(RECORD, &absent);
        let ran = run(&tree, Mode::Record, |_| Verdict::Pass);
        assert_eq!(ran, (2, refused(Refusal::Unreadable)));
        assert_eq!(tree.bytes(RECORD), absent.as_bytes());
        // A file that turns readable during the run, or unreadable, is a changed file.
        let machines = tree.path(MACHINES);
        let turned = |place| {
            if place == 0 {
                std::fs::remove_dir(&machines).unwrap();
                std::fs::write(&machines, "abc").unwrap();
            }
            Verdict::Pass
        };
        assert_eq!(
            run(&tree, Mode::Record, turned),
            (1, refused(Refusal::Changed))
        );
        let turned_back = |place| {
            if place == 0 {
                std::fs::remove_file(&machines).unwrap();
                std::fs::create_dir(&machines).unwrap();
            }
            Verdict::Pass
        };
        assert_eq!(
            run(&tree, Mode::Record, turned_back),
            (1, refused(Refusal::Changed))
        );
        assert_eq!(tree.bytes(RECORD), absent.as_bytes());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_at_a_lane_file_reads_its_target_and_a_link_to_nothing_reads_unreadable() {
        use std::os::unix::fs::symlink;
        let mut tree = Tree::new("lane-links");
        tree.write("crates/tod-core/src/target.rs", "abc");
        symlink("target.rs", tree.path(MACHINES)).unwrap();
        tree.list(MACHINES);
        assert_eq!(digest(&tree.path(MACHINES)), ABC);
        std::fs::remove_file(tree.path("crates/tod-core/src/target.rs")).unwrap();
        assert_eq!(digest(&tree.path(MACHINES)), UNREADABLE);
        assert_eq!(digest(&tree.path(PROOFS)), "absent");
        let absent = {
            std::fs::remove_file(tree.path(MACHINES)).unwrap();
            render(&tree.entries())
        };
        symlink("target.rs", tree.path(MACHINES)).unwrap();
        tree.write(RECORD, &absent);
        let stale_lines = vec![
            format!("formal: digest stale: kani-i2: {MACHINES}"),
            format!("formal: digest stale: kani-i3: {MACHINES}"),
        ];
        assert_eq!(run(&tree, Mode::Full, |_| Verdict::Pass), (1, stale_lines));
        let ran = run(&tree, Mode::Record, |_| Verdict::Pass);
        assert_eq!(ran, (2, refused(Refusal::Unreadable)));
        assert_eq!(tree.bytes(RECORD), absent.as_bytes());
        // A link on a directory of the path whose target is missing reads `absent`, the stated limit.
        tree.dir("records-target");
        symlink(
            "../../../records-target/gone",
            tree.path("crates/tod-core/src/records"),
        )
        .unwrap();
        tree.list("crates/tod-core/src/records");
        assert_eq!(
            digest(&tree.path("crates/tod-core/src/records/states.rs")),
            "absent"
        );
    }

    #[cfg(unix)]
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
        // A root named through a link is the root it names; the write goes to that root's record.
        std::os::unix::fs::symlink(".", tree.path("alias")).unwrap();
        tree.list("alias");
        tree.write(RECORD, "old\n");
        assert_eq!(
            run_at(&tree.path("alias"), Mode::Record, |_| Verdict::Pass),
            recorded
        );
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

    /// The named-pipe cases, on the Linux targets whose `O_NONBLOCK` is `0o4000`.
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64"
        )
    ))]
    mod pipes {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        use std::thread::JoinHandle;

        use super::*;

        /// A reader of the pipe at `path` opened with `O_NONBLOCK`, which returns at once with a writer waiting
        /// or none.
        fn reader(path: &Path) -> File {
            let open = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(0o4000)
                .open(path);
            open.unwrap()
        }

        /// Makes a named pipe at `path` and a writer that waits for a reader and writes `pipe\n`.
        fn pipe(path: &Path) -> JoinHandle<std::io::Result<()>> {
            let made = std::process::Command::new("mkfifo").arg(path).status();
            assert!(made.unwrap().success(), "mkfifo");
            let path = path.to_path_buf();
            std::thread::spawn(move || std::fs::write(path, "pipe\n"))
        }

        /// Lets the writer of `pipe` end and requires that its bytes stood in the pipe unread: a read that opened
        /// the pipe took them or ended the writer early, whichever came first.
        fn release(path: &Path, writer: JoinHandle<std::io::Result<()>>) {
            let mut reader = reader(path);
            let written = writer.join().unwrap();
            let mut bytes = Vec::new();
            let drained = reader.read_to_end(&mut bytes);
            let unopened = written.is_ok() && drained.is_ok() && bytes == b"pipe\n";
            assert!(unopened, "the pipe at {} was opened", path.display());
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
            // A record that stands in the tree and cannot be read names the file.
            let wanted = vec![format!("formal: subjects stale: {SUBJECTS}"), file_line()];
            assert_eq!(run(&tree, Mode::Full, |_| Verdict::Pass), (1, wanted));
            release(&tree.path(SUBJECTS), subjects_writer);
            release(&tree.path(RECORD), record_writer);
            std::fs::remove_file(tree.path(SUBJECTS)).unwrap();
            tree.write(SUBJECTS, BASE_SUBJECTS);
            // A reader held open lets a write that opened the pipe end at once, so a regression reads wrong here.
            let held = reader(&tree.path(RECORD));
            let recorded = (0, vec!["formal: digests recorded".to_string()]);
            assert_eq!(run(&tree, Mode::Record, |_| Verdict::Pass), recorded);
            drop(held);
            assert!(
                std::fs::symlink_metadata(tree.path(RECORD))
                    .unwrap()
                    .is_file()
            );
            assert_eq!(tree.bytes(RECORD), current.as_bytes());
        }

        #[test]
        fn a_named_pipe_at_the_project_file_gives_no_pins_and_is_never_opened() {
            let mut tree = Tree::new("pipe-project");
            tree.write(RECORD, "old\n");
            std::fs::remove_file(tree.path(PROJECT)).unwrap();
            let writer = pipe(&tree.path(PROJECT));
            assert_eq!(formal::project(&tree.root), "");
            release(&tree.path(PROJECT), writer);
            std::fs::remove_file(tree.path(PROJECT)).unwrap();
            tree.write(PROJECT, PROJECT_TEXT);
            let project = tree.path(PROJECT);
            let mut writer = None;
            let replaced = |place| {
                if place == LANES.len() - 1 {
                    std::fs::remove_file(&project).unwrap();
                    writer = Some(pipe(&project));
                }
                Verdict::Pass
            };
            assert_eq!(
                run(&tree, Mode::Record, replaced),
                (1, refused(Refusal::Changed))
            );
            release(&project, writer.unwrap());
            assert_eq!(tree.bytes(RECORD), b"old\n");
        }
    }
}
