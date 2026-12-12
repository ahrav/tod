//! The test checks each decision file's name against the `<ticket>-<slug>.md` pattern and its first two lines
//! against `docs/decisions/README.md`. It requires regular files throughout `docs/decisions/` and reports a fault
//! if `docs/DECISIONS.md` exists. Every path it reads lies inside the workspace's `docs` directory.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[test]
fn decision_files_keep_their_form() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let dir = docs.join("decisions");
    let is_dir = |path: &Path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    let mut faults = Vec::new();
    if !is_dir(&docs) {
        faults.push("docs: no directory".to_owned());
    } else {
        match fs::symlink_metadata(docs.join("DECISIONS.md")) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => faults.push(format!("docs/DECISIONS.md: cannot be inspected: {error}")),
            Ok(_) => faults.push(
                "docs/DECISIONS.md: a decision file stands outside docs/decisions/".to_owned(),
            ),
        }
        if is_dir(&dir) {
            check_dir(&dir, &mut faults);
        } else {
            faults.push("docs/decisions: missing or no directory".to_owned());
        }
    }
    faults.sort();
    let report = faults.join("\n");
    assert!(
        report.is_empty(),
        "docs/decisions out of form, by the rules of docs/decisions/README.md:\n{report}"
    );
}

fn check_dir(dir: &Path, faults: &mut Vec<String>) {
    let readme = open_regular(&dir.join("README.md"));
    let areas =
        match readme.and_then(|file| file.map(|file| areas(BufReader::new(file))).transpose()) {
            Ok(Some(areas)) => areas,
            Ok(None) => {
                faults.push("docs/decisions/README.md: missing or no regular file".to_owned());
                Vec::new()
            }
            Err(error) => {
                faults.push(format!("docs/decisions/README.md: cannot be read: {error}"));
                Vec::new()
            }
        };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return faults.push(format!("docs/decisions: cannot be read: {error}")),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                faults.push(format!("docs/decisions: an entry cannot be read: {error}"));
                break;
            }
        };
        let name = entry.file_name();
        if name == "README.md" {
            continue;
        }
        // Escaping keeps each fault on one line and prints distinct names apart.
        let shown = name.as_encoded_bytes().escape_ascii().to_string();
        let file = open_regular(&entry.path());
        if let Ok(None) = file {
            faults.push(format!("{shown}: no regular file"));
            continue;
        }
        if !name.to_str().is_some_and(name_in_form) {
            faults.push(format!("{shown}: the name is not <ticket>-<slug>.md"));
        }
        let head = file.and_then(|file| {
            file.map(|file| head_faults(BufReader::new(file), &areas))
                .transpose()
        });
        match head {
            Ok(head) => faults.extend(
                head.into_iter()
                    .flatten()
                    .map(|fault| format!("{shown}: {fault}")),
            ),
            Err(error) => faults.push(format!("{shown}: cannot be read: {error}")),
        }
    }
}

/// Opens the regular file at `path` and checks that the handle is the file the path named before the open, so a
/// link or special file put in its place is never read. Returns `None` where the path names no regular file.
fn open_regular(path: &Path) -> io::Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(named) if named.is_file() => {
            let file = File::open(path)?;
            let opened = file.metadata()?;
            let same =
                opened.is_file() && (opened.dev(), opened.ino()) == (named.dev(), named.ino());
            Ok(same.then_some(file))
        }
        Ok(_) => Ok(None),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Each nonblank README bullet defines a valid `Area:` value. Matching preserves whitespace after the `- ` prefix.
fn areas(mut reader: impl BufRead) -> io::Result<Vec<String>> {
    let (mut areas, mut line) = (Vec::new(), Vec::new());
    while reader.read_until(b'\n', &mut line)? > 0 {
        if let Some(area) = text(&line).and_then(|line| line.strip_prefix("- "))
            && !area.trim().is_empty()
        {
            areas.push(area.to_owned());
        }
        line.clear();
    }
    Ok(areas)
}

/// Returns the faults of lines 1 and 2 of a decision file, reading up to the second line end.
fn head_faults(mut reader: impl BufRead, areas: &[String]) -> io::Result<Vec<&'static str>> {
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line)?;
    // A visible character is no white space, no control character and none of the common zero-width characters.
    let visible = |c: char| {
        !c.is_whitespace()
            && !c.is_control()
            && !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}')
    };
    let title = text(&line).and_then(|line| line.strip_prefix("# "));
    let title = title.is_some_and(|title| title.chars().any(visible));
    line.clear();
    reader.read_until(b'\n', &mut line)?;
    let area = text(&line).and_then(|line| line.strip_prefix("Area: "));
    let area = area.is_some_and(|area| areas.iter().any(|listed| listed == area));
    let mut faults = Vec::new();
    if !title {
        faults.push("line 1 is not `# ` and a title");
    }
    if !area {
        faults.push("line 2 is not `Area: ` and a listed area");
    }
    Ok(faults)
}

/// Drops a line's LF or CRLF end and returns the rest where it is UTF-8.
fn text(line: &[u8]) -> Option<&str> {
    let line = line
        .strip_suffix(b"\n")
        .map_or(line, |line| line.strip_suffix(b"\r").unwrap_or(line));
    std::str::from_utf8(line).ok()
}

/// Accepts `<ticket>-<slug>.md`: a ticket above 0 with no leading zero, and a slug of at most 60 bytes of `a` to
/// `z`, `0` to `9` and single hyphens, with no hyphen at either end.
fn name_in_form(name: &str) -> bool {
    let (ticket, slug) = name
        .strip_suffix(".md")
        .and_then(|stem| stem.split_once('-'))
        .unwrap_or_default();
    let ticket_ok = !ticket.is_empty()
        && !ticket.starts_with('0')
        && ticket.bytes().all(|byte| byte.is_ascii_digit());
    ticket_ok
        && slug.len() <= 60
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

/// Each rule of the name, line 1, line 2 and the area list refuses its own broken case, so a weakened rule fails here.
#[test]
fn each_rule_refuses_its_broken_case() {
    let (slug_60, slug_61) = ("a".repeat(60), "a".repeat(61));
    let names = [
        ("3-blake3-is-the-core-s-one-dependency.md", true),
        (&format!("12-{slug_60}.md"), true),
        (&format!("12-{slug_61}.md"), false),
        ("0-a.md", false),
        ("012-a.md", false),
        ("x12-a.md", false),
        ("12.md", false),
        ("12-.md", false),
        ("12--a.md", false),
        ("12-a-.md", false),
        ("12-a--b.md", false),
        ("12-A.md", false),
        ("12-a.txt", false),
    ];
    for (name, in_form) in names {
        assert_eq!(name_in_form(name), in_form, "{name}");
    }
    let listed = areas(
        &b"# Decisions\n- Records\r\n- \n-   \n- Formal evidence\n- Bad\xff\nx - Ports\n"[..],
    )
    .unwrap();
    assert_eq!(listed, ["Records", "Formal evidence"]);
    let (line_1, line_2) = (
        "line 1 is not `# ` and a title",
        "line 2 is not `Area: ` and a listed area",
    );
    let heads: [(&[u8], &[&str]); 11] = [
        (b"# T\nArea: Records\n\nText.\n", &[]),
        (b"# T\r\nArea: Records\r\n\r\n", &[]),
        (b"# T\nArea: Formal evidence\n\n\xff\n", &[]),
        (b"## T\nArea: Records\n", &[line_1]),
        (b"# \t\nArea: Records\n", &[line_1]),
        (b"# \xe2\x80\x8b\nArea: Records\n", &[line_1]),
        (b"# \xff\nArea: Records\n", &[line_1]),
        (b"# T\nArea: Ports\n", &[line_2]),
        (b"# T\nArea: Records\rX\n", &[line_2]),
        (b"# T\n\nArea: Records\n", &[line_2]),
        (b"", &[line_1, line_2]),
    ];
    for (head, faults) in heads {
        assert_eq!(
            head_faults(head, &listed).unwrap(),
            faults,
            "{}",
            head.escape_ascii()
        );
    }
}
