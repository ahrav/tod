//! The digest record `verification/digests.json` and the subject list `verification/kani/subjects.json`, each
//! rendered from the lane table, the pins and the tree and compared as text with its file. No JSON reader
//! enters: a record line reads back only in the one form the rendering writes.

use std::path::Path;

use tod_core::records::ContentHash;

use crate::formal::{Verdict, prefix};
use crate::lanes::{LANES, PROOFS, Tool};

/// The digest record, from the root.
pub const RECORD: &str = "verification/digests.json";

/// The subject list of the Kani lanes, from the root.
pub const SUBJECTS: &str = "verification/kani/subjects.json";

/// The cause that leaves the record as it is where a lane's file changed between the two renderings.
pub const CHANGED: &str = "a lane's file changed during the run";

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

/// The lowercase hex of the content hash of a file's bytes, or `absent` where the file cannot be read.
pub fn digest(path: &Path) -> String {
    std::fs::read(path).map_or_else(|_| "absent".into(), |bytes| hex(&bytes))
}

/// The lowercase hex of the content hash of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    let hash = ContentHash::of(bytes);
    hash.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// An entry's line, without the comma that separates it from the next; each string in its debug form, which
/// quotes it and escapes a quote and a backslash as JSON does.
fn line((lane, key, value): &Entry) -> String {
    format!("[{lane:?}, {key:?}, {value:?}]")
}

/// The record's text: `[`, one entry a line with a comma behind each but the last, `]` and one line feed.
pub fn render(entries: &[Entry]) -> String {
    let lines: Vec<String> = entries.iter().map(line).collect();
    format!("[\n{}\n]\n", lines.join(",\n"))
}

/// The stale lines of a record against the rendering, none where the bytes are equal; an absent record holds
/// no entry. Each line is read without a trailing comma as a rendered line, as a line of the entry's form with
/// another value or key, or as a line that stales the file; a lane whose claim differs gets one line alone.
pub fn stale(rendered: &[Entry], record: Option<&str>) -> Vec<String> {
    if record == Some(render(rendered).as_str()) {
        return Vec::new();
    }
    let ours: Vec<String> = rendered.iter().map(line).collect();
    let body: Vec<&str> = record.map_or(Vec::new(), |text| text.lines().collect());
    let (mut held, mut other, mut odd) = (Vec::new(), Vec::new(), false);
    for (n, raw) in body.iter().enumerate() {
        let entry = raw.strip_suffix(',').unwrap_or(raw);
        if let Some(at) = ours.iter().position(|ours| ours == entry) {
            held.push((rendered[at].0.as_str(), rendered[at].1.as_str()));
        } else if let Some(key) = parse(entry) {
            other.push(key);
        } else {
            odd |= !(n == 0 && *raw == "[" || n + 1 == body.len() && *raw == "]");
        }
    }
    let mut lines = Vec::new();
    for lane in LANES {
        if !held.contains(&(lane.name, "claim")) {
            lines.push(format!("formal: digest stale: {}", lane.name));
            continue;
        }
        let paths = lane
            .files()
            .into_iter()
            .filter(|p| !held.contains(&(lane.name, p)));
        lines.extend(paths.map(|path| format!("formal: digest stale: {}: {path}", lane.name)));
    }
    let open = |lane: &str| held.contains(&(lane, "claim")) || LANES.iter().all(|l| l.name != lane);
    let new = |(lane, key): &&(String, String)| {
        open(lane) && !rendered.iter().any(|(l, k, _)| l == lane && k == key)
    };
    lines.extend(
        other
            .iter()
            .filter(new)
            .map(|(l, k)| format!("formal: digest stale: {l}: {k}")),
    );
    if odd || (lines.is_empty() && record.is_some()) {
        lines.push(format!("formal: digest stale: {RECORD}"));
    }
    lines
}

/// The lane and the key of a line in the entry's form whose three strings hold no quote and no backslash.
fn parse(entry: &str) -> Option<(String, String)> {
    let inner = entry.strip_prefix("[\"")?.strip_suffix("\"]")?;
    match inner.split("\", \"").collect::<Vec<_>>()[..] {
        [lane, key, value] if ![lane, key, value].iter().any(|f| f.contains(['"', '\\'])) => {
            Some((lane.to_string(), key.to_string()))
        }
        _ => None,
    }
}

/// Whether `--record` writes: every lane passed and the renderings before the first lane and after the last
/// are equal. A refusal names its cause.
pub fn write_cause(
    verdicts: &[Verdict],
    before: &[Entry],
    after: &[Entry],
) -> Option<&'static str> {
    if verdicts.iter().any(|v| *v != Verdict::Pass) {
        Some("a lane did not pass")
    } else if before != after {
        Some(CHANGED)
    } else {
        None
    }
}

/// The lines behind a full run's lane lines and whether one reads stale: the subject list's stale lines, then
/// the digest record's comparison, or with `record` the write that `write_cause` admits and its line.
pub fn lines(
    record: bool,
    root: &Path,
    verdicts: &[Verdict],
    before: &[Entry],
    pins: &[(&str, &str)],
) -> (Vec<String>, bool) {
    let read =
        |path| Some(String::from_utf8_lossy(&std::fs::read(root.join(path)).ok()?).into_owned());
    let mut lines = subjects_stale(read(SUBJECTS).as_deref());
    let mut stale = !lines.is_empty();
    if !record {
        let digests = self::stale(before, read(RECORD).as_deref());
        stale |= !digests.is_empty();
        lines.extend(
            digests
                .is_empty()
                .then(|| "formal: digests current".to_string()),
        );
        return (lines.into_iter().chain(digests).collect(), stale);
    }
    let cause = write_cause(verdicts, before, &entries(pins, root));
    stale |= cause == Some(CHANGED);
    let written = match cause {
        Some(cause) => Err(cause.to_string()),
        None => {
            std::fs::write(root.join(RECORD), render(before)).map_err(|e| format!("{RECORD}: {e}"))
        }
    };
    lines.push(match written {
        Ok(()) => "formal: digests recorded".to_string(),
        Err(cause) => format!("formal: digests not recorded: {cause}"),
    });
    (lines, stale)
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
        let mut paths = subjects.to_vec();
        paths.sort_unstable();
        (harness, format!("{harness:?}: {paths:?}"))
    };
    kani.map(line).collect()
}

/// The stale lines of the subject list: one for each harness whose line the file lacks, compared without a
/// trailing comma, or else one that names the file, where it is absent or differs otherwise.
pub fn subjects_stale(file: Option<&str>) -> Vec<String> {
    let whole = || vec![format!("formal: subjects stale: {SUBJECTS}")];
    let Some(file) = file else {
        return whole();
    };
    if file == subjects() {
        return Vec::new();
    }
    let held: Vec<&str> = file
        .lines()
        .map(|l| l.strip_suffix(',').unwrap_or(l))
        .collect();
    let missing = subject_lines()
        .into_iter()
        .filter(|(_, line)| !held.contains(&line.as_str()));
    let lines: Vec<String> = missing
        .map(|(h, _)| format!("formal: subjects stale: {h}"))
        .collect();
    if lines.is_empty() { whole() } else { lines }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINS: &[(&str, &str)] = &[
        ("kani", "0.68.0"),
        ("cbmc", "6.11.0"),
        ("quint", "0.35.0"),
        ("apalache", "0.63.0"),
    ];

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
        stale(&rendered(), Some(record))
    }

    #[test]
    fn the_hex_of_the_empty_input_is_the_digest_the_cores_test_pins() {
        let empty = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
        assert_eq!(hex(b""), empty);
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
        assert_eq!(entries.len(), 17);
        assert_eq!(render(&entries).lines().count(), 19);
        let first: Vec<(&str, &str)> = entries
            .iter()
            .take(2)
            .map(|(l, k, _)| (l.as_str(), k.as_str()))
            .collect();
        assert_eq!(
            first,
            [
                ("kani-i2", "claim"),
                ("kani-i2", "crates/tod-core/src/machines.rs")
            ]
        );
        let last = &entries[15..];
        assert_eq!((last[0].0.as_str(), last[0].1.as_str()), ("model", "claim"));
        assert_eq!(
            (last[1].0.as_str(), last[1].1.as_str()),
            ("model", "quint/tod_kernel.qnt")
        );
        assert!(
            last[0]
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
        let file = format!("formal: digest stale: {RECORD}");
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
            file,
        ];
        assert_eq!(stale_of(&format!("{}x\n", model)), lines);
    }

    #[test]
    fn the_subject_list_renders_the_bases_file_and_names_a_harness_that_lacks_its_line() {
        let file = include_str!("../../../verification/kani/subjects.json");
        assert_eq!(subjects(), file);
        assert_eq!(subjects_stale(Some(file)), Vec::<String>::new());
        let lacking = file.replace(
            "\"crates/tod-core/src/machines.rs\", \"crates/tod-core/src/records/states.rs\"",
            "\"crates/tod-core/src/machines.rs\"",
        );
        assert_ne!(lacking, file);
        assert_eq!(
            subjects_stale(Some(&lacking)),
            ["formal: subjects stale: kani_i3_wait_settles_once"]
        );
        let whole = format!("formal: subjects stale: {SUBJECTS}");
        assert_eq!(subjects_stale(None), std::slice::from_ref(&whole));
        assert_eq!(
            subjects_stale(Some(&file.replace("}}}", "}} }"))),
            std::slice::from_ref(&whole)
        );
        let comma = file.replace("values.rs\"]\n}}}", "values.rs\"],\n}}}");
        assert_eq!(subjects_stale(Some(&comma)), [whole]);
    }

    #[test]
    fn the_record_is_written_only_behind_every_pass_over_equal_renderings() {
        let (pass, fail, unrun) = (
            Verdict::Pass,
            Verdict::Fail("x".into()),
            Verdict::Unrun("y".into()),
        );
        let (before, mut after) = (rendered(), rendered());
        assert_eq!(
            write_cause(&[pass.clone(), pass.clone()], &before, &after),
            None
        );
        let not_passed = Some("a lane did not pass");
        assert_eq!(
            write_cause(&[pass.clone(), unrun.clone()], &before, &after),
            not_passed
        );
        assert_eq!(
            write_cause(&[fail.clone(), pass.clone()], &before, &after),
            not_passed
        );
        after[1].2 = "absent".into();
        assert_eq!(
            write_cause(&[pass.clone(), pass.clone()], &before, &after),
            Some(CHANGED)
        );
        assert_eq!(write_cause(&[unrun, pass], &before, &after), not_passed);
    }
}
