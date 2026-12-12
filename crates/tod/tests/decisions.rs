//! The test checks each decision file's name against the `<ticket>-<slug>.md` pattern and its first two lines
//! against `docs/decisions/README.md`. It requires regular files throughout `docs/decisions/` and reports a fault
//! if `docs/DECISIONS.md` exists. Every path it reads lies inside the workspace's `docs` directory.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

#[test]
fn decision_files_keep_their_form() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let mut faults = Vec::new();
    let visited = in_directory(&root.join("docs"), |docs| {
        match fs::symlink_metadata(docs.join("DECISIONS.md")) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => faults.push(format!("docs/DECISIONS.md: cannot be inspected: {error}")),
            Ok(_) => faults.push(
                "docs/DECISIONS.md: a decision file stands outside docs/decisions/".to_owned(),
            ),
        }
        if in_directory(&docs.join("decisions"), |dir| check_dir(dir, &mut faults)).is_err() {
            faults.push("docs/decisions: missing or no directory".to_owned());
        }
    });
    if visited.is_err() {
        faults.push("docs: no directory".to_owned());
    }
    faults.sort();
    let report = faults.join("\n");
    assert!(
        report.is_empty(),
        "docs/decisions out of form, by the rules of docs/decisions/README.md:\n{report}"
    );
}

fn in_directory<T>(path: &Path, visit: impl FnOnce(&Path) -> T) -> io::Result<T> {
    let handle = pin(path)?;
    if handle.metadata()?.is_dir() {
        Ok(visit(&fd_path(&handle)))
    } else {
        Err(io::Error::other("no directory"))
    }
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

/// Reopening through the pinned handle reads the same inode that passed the regular-file check.
fn open_regular(path: &Path) -> io::Result<Option<File>> {
    match pin(path) {
        Ok(handle) if handle.metadata()?.is_file() => File::open(fd_path(&handle)).map(Some),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn pin(path: &Path) -> io::Result<File> {
    // Linux O_PATH acquires the inode for inspection; O_NOFOLLOW pins a final symlink itself.
    #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
    const FLAGS: i32 = 0o10000000 | 0o100000;
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "x86", target_arch = "riscv64")
    ))]
    const FLAGS: i32 = 0o10000000 | 0o400000;
    File::options().read(true).custom_flags(FLAGS).open(path)
}

/// Procfs resolves this name to the held inode even if its directory entry changes.
fn fd_path(handle: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
}

#[test]
fn acquiring_file_identity_does_not_open_data() {
    use std::io::Read;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    in_directory(&root.join("docs"), |docs| {
        in_directory(&docs.join("decisions"), |dir| {
            let mut handle = pin(&dir.join("README.md")).unwrap();
            assert!(handle.metadata().unwrap().is_file());
            assert!(handle.read(&mut [0]).is_err());
        })
    })
    .unwrap()
    .unwrap();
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
    // Unicode 17.0: Cf and Default_Ignorable_Code_Point include format controls and glyph fillers.
    let visible = |c: char| {
        c.is_ascii_graphic()
            || (!c.is_whitespace()
                && !c.is_control()
                && !matches!(c as u32,
            0xad | 0x34f | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f | 0x890..=0x891 | 0x8e2 |
            0x115f..=0x1160 | 0x17b4..=0x17b5 | 0x180b..=0x180f | 0x200b..=0x200f |
            0x202a..=0x202e | 0x2060..=0x206f | 0x3164 | 0xfe00..=0xfe0f | 0xfeff | 0xffa0 |
            0xfff0..=0xfffb | 0x110bd | 0x110cd | 0x13430..=0x1343f | 0x1bca0..=0x1bca3 |
            0x1d173..=0x1d17a | 0xe0000..=0xe0fff))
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
    let heads: [(&[u8], &[&str]); 14] = [
        (b"# T\nArea: Records\n\nText.\n", &[]),
        (b"# T\r\nArea: Records\r\n\r\n", &[]),
        (b"# T\nArea: Formal evidence\n\n\xff\n", &[]),
        (b"## T\nArea: Records\n", &[line_1]),
        (b"# \t\nArea: Records\n", &[line_1]),
        (b"# \xe2\x80\x8b\nArea: Records\n", &[line_1]),
        ("# \u{2066}\nArea: Records\n".as_bytes(), &[line_1]),
        ("# \u{3164}\nArea: Records\n".as_bytes(), &[line_1]),
        ("# \u{301}\nArea: Records\n".as_bytes(), &[]),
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
