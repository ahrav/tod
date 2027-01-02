//! The test checks each decision file's name against the `<ticket>-<slug>.md` pattern and its first three lines
//! against `docs/decisions/README.md`. It requires regular files throughout `docs/decisions/` and reports a fault
//! if `docs` lists an entry named `DECISIONS.md`. It finds `decisions` and `DECISIONS.md` among the names that
//! `docs` lists, compared byte for byte, so a volume that folds case counts neither name under another case. Every
//! directory and file it reads is `docs`, `docs/decisions` or an entry of `docs/decisions`. The tests that walk the
//! tree compile on Linux with glibc on aarch64, arm, x86_64, x86 and riscv64, the targets whose `O_PATH` and
//! `O_NOFOLLOW` values the test knows and whose standard library passes those flags through to `open`. There the
//! walk holds each directory and file by an `O_PATH` handle and reads it through the handle's `/proc/self/fd` name,
//! and each tree test fails with one line where that pin cannot be had, such as on a host with no procfs at
//! `/proc`. On every other target `decision_files_keep_their_form` stands ignored with the reason that names those
//! targets, and fails with that reason in a run that includes ignored tests. The tests of the rules run in memory
//! and compile on every host.
//!
//! The test checks each decision file's final line end against `docs/decisions/README.md`.

use std::ffi::OsString;
use std::io::{self, BufRead};

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "riscv64"
    )
))]
mod tree {
    use super::{entry_faults, name_in_form, readme_areas, reserved_names};
    use std::fs::{self, File};
    use std::io::{self, BufReader, ErrorKind};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    #[test]
    fn decision_files_keep_their_form() {
        let report = walk(&checkout_docs()).join("\n");
        assert!(
            report.is_empty(),
            "docs/decisions out of form, by the rules of docs/decisions/README.md:\n{report}"
        );
    }

    /// A walk over `docs/` reports a fault for a listed `DECISIONS.md` and for a listing without `decisions`.
    #[test]
    fn walk_reports_the_names_docs_lists() {
        let scratch = scratch("decisions-walk");
        let docs = scratch.join("docs");
        let legacy = docs.join("DECISIONS.md");
        fs::create_dir(&scratch).unwrap();
        fs::create_dir(&docs).unwrap();
        File::create(&legacy).unwrap();
        let report = walk(&docs);
        fs::remove_file(&legacy).unwrap();
        fs::remove_dir(&docs).unwrap();
        fs::remove_dir(&scratch).unwrap();
        let name = scratch.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            scratch.parent(),
            Some(Path::new(env!("CARGO_TARGET_TMPDIR")))
        );
        assert!(name.starts_with(&format!("decisions-walk-{}-", std::process::id())));
        assert_eq!(
            report,
            [
                "docs/DECISIONS.md: a decision file stands outside docs/decisions/",
                "docs/decisions: missing or no directory",
            ]
        );
    }

    #[test]
    fn walk_reports_the_tail_faults_of_an_entry() {
        let scratch = scratch("decisions-tail");
        let docs = scratch.join("docs");
        let (dir, legacy) = (docs.join("decisions"), docs.join("DECISIONS.md"));
        let (readme, entry) = (dir.join("README.md"), dir.join("12-a.md"));
        let (second, long) = (dir.join("13-B.md"), dir.join("14-c.md"));
        let title = "T".repeat(4094);
        fs::create_dir(&scratch).unwrap();
        fs::create_dir(&docs).unwrap();
        fs::create_dir(&dir).unwrap();
        File::create(&legacy).unwrap();
        fs::write(&readme, format!("# {title}\n- Records\n")).unwrap();
        fs::write(&entry, "# T\nArea: Records\nX\n").unwrap();
        fs::write(&second, "# T\nArea: X\n\nText.").unwrap();
        fs::write(&long, format!("# {title}\nArea: Records\n\nText.\n")).unwrap();
        let report = walk(&docs);
        fs::remove_file(&long).unwrap();
        fs::remove_file(&second).unwrap();
        fs::remove_file(&entry).unwrap();
        fs::remove_file(&readme).unwrap();
        fs::remove_file(&legacy).unwrap();
        fs::remove_dir(&dir).unwrap();
        fs::remove_dir(&docs).unwrap();
        fs::remove_dir(&scratch).unwrap();
        assert_eq!(
            report,
            [
                "12-a.md: line 3 is not empty",
                "13-B.md: line 2 is not `Area: ` and a listed area",
                "13-B.md: the name is not <ticket>-<slug>.md",
                "13-B.md: the text does not end with one line end",
                "14-c.md: line 1 is longer than 4096 bytes",
                "docs/DECISIONS.md: a decision file stands outside docs/decisions/",
                "docs/decisions/README.md: line 1 is longer than 4096 bytes",
            ]
        );
    }

    /// The process id and the time in the scratch name reduce the risk of a collision with a directory that an
    /// earlier run left behind.
    fn scratch(prefix: &str) -> PathBuf {
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{prefix}-{}-{since}", std::process::id()))
    }

    fn checkout_docs() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap()
            .join("docs")
    }

    /// A fault names `docs`, `docs/decisions`, `docs/DECISIONS.md` or `docs/decisions/README.md`, or an entry of
    /// `docs/decisions` by its escaped file name, for any path the walk is given.
    fn walk(docs: &Path) -> Vec<String> {
        let flags = pin_flags(docs);
        let mut faults = Vec::new();
        let visited = in_directory(flags, docs, |docs| {
            let listed = fs::read_dir(docs).and_then(|entries| {
                entries
                    .map(|entry| entry.map(|entry| entry.file_name()))
                    .collect::<io::Result<Vec<_>>>()
            });
            let (decisions, legacy) = match listed {
                Ok(names) => reserved_names(&names),
                Err(error) => return faults.push(format!("docs: cannot be read: {error}")),
            };
            if legacy {
                faults.push(
                    "docs/DECISIONS.md: a decision file stands outside docs/decisions/".to_owned(),
                );
            }
            let decisions = decisions.then(|| {
                in_directory(flags, &docs.join("decisions"), |dir| {
                    check_dir(flags, dir, &mut faults)
                })
            });
            if !decisions.is_some_and(|visited| visited.is_ok()) {
                faults.push("docs/decisions: missing or no directory".to_owned());
            }
        });
        if visited.is_err() {
            faults.push("docs: no directory".to_owned());
        }
        faults.sort();
        faults
    }

    /// `O_PATH | O_NOFOLLOW` for the target. The probe holds `docs` by a handle and requires that the handle's
    /// `/proc/self/fd` name reach the held inode; the test fails with one line where it does not.
    fn pin_flags(docs: &Path) -> i32 {
        let flags = if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
            0o10000000 | 0o100000
        } else {
            0o10000000 | 0o400000
        };
        let pinned = pin(flags, docs).and_then(|probe| {
            Ok(same_inode(
                &probe.metadata()?,
                &fs::metadata(fd_path(&probe))?,
            ))
        });
        match pinned {
            Ok(true) => flags,
            Ok(false) => {
                panic!("the pin cannot be had: /proc/self/fd names another inode than docs")
            }
            Err(error) => {
                panic!("the pin cannot be had: holding docs and its /proc/self/fd name: {error}")
            }
        }
    }

    fn pin(flags: i32, path: &Path) -> io::Result<File> {
        File::options().read(true).custom_flags(flags).open(path)
    }

    /// Procfs resolves this name to the held inode even if its directory entry changes.
    fn fd_path(handle: &File) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
    }

    fn same_inode(a: &fs::Metadata, b: &fs::Metadata) -> bool {
        (a.dev(), a.ino()) == (b.dev(), b.ino())
    }

    /// A no-follow lookup's handle, its metadata and the handle's procfs name, which reaches the held inode.
    struct Found {
        meta: fs::Metadata,
        path: PathBuf,
        handle: File,
    }

    fn find(flags: i32, path: &Path) -> io::Result<Found> {
        let handle = pin(flags, path)?;
        let (meta, path) = (handle.metadata()?, fd_path(&handle));
        Ok(Found { meta, path, handle })
    }

    fn in_directory<T>(flags: i32, path: &Path, visit: impl FnOnce(&Path) -> T) -> io::Result<T> {
        let found = find(flags, path)?;
        if found.meta.is_dir() {
            Ok(visit(&found.path))
        } else {
            Err(io::Error::other("no directory"))
        }
    }

    fn check_dir(flags: i32, dir: &Path, faults: &mut Vec<String>) {
        let readme = open_regular(flags, &dir.join("README.md"));
        let areas = match readme.and_then(|file| {
            file.map(|file| readme_areas(BufReader::new(file)))
                .transpose()
        }) {
            Ok(Some((areas, long))) => {
                faults.extend(
                    long.into_iter()
                        .map(|fault| format!("docs/decisions/README.md: {fault}")),
                );
                areas
            }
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
            let file = open_regular(flags, &entry.path());
            if let Ok(None) = file {
                faults.push(format!("{shown}: no regular file"));
                continue;
            }
            if !name.to_str().is_some_and(name_in_form) {
                faults.push(format!("{shown}: the name is not <ticket>-<slug>.md"));
            }
            let head = file.and_then(|file| {
                file.map(|file| entry_faults(BufReader::new(file), &areas))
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

    /// Opens the object that the no-follow lookup found to be a regular file, and refuses an opened file of another
    /// device or inode.
    fn open_regular(flags: i32, path: &Path) -> io::Result<Option<File>> {
        let found = match find(flags, path) {
            Ok(found) if found.meta.is_file() => found,
            Ok(_) => return Ok(None),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let file = File::open(&found.path)?;
        if same_inode(&file.metadata()?, &found.meta) {
            Ok(Some(file))
        } else {
            Err(io::Error::other("the file changed after its lookup"))
        }
    }

    #[test]
    fn acquiring_file_identity_does_not_open_data() {
        use std::io::Read;

        let docs = checkout_docs();
        let flags = pin_flags(&docs);
        in_directory(flags, &docs, |docs| {
            in_directory(flags, &docs.join("decisions"), |dir| {
                let mut found = find(flags, &dir.join("README.md")).unwrap();
                assert!(found.meta.is_file());
                assert!(found.handle.read(&mut [0]).is_err());
            })
        })
        .unwrap()
        .unwrap();
    }
}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "x86_64",
        target_arch = "x86",
        target_arch = "riscv64"
    )
)))]
mod tree {
    #[test]
    #[ignore = "the tree is judged on Linux with glibc on aarch64, arm, x86_64, x86 and riscv64"]
    fn decision_files_keep_their_form() {
        panic!("the tree is judged on Linux with glibc on aarch64, arm, x86_64, x86 and riscv64");
    }
}

/// Reports whether the names hold `decisions` and whether they hold `DECISIONS.md`, each compared byte for byte.
fn reserved_names(names: &[OsString]) -> (bool, bool) {
    let holds = |wanted: &str| names.iter().any(|name| name == wanted);
    (holds("decisions"), holds("DECISIONS.md"))
}

/// `LINE_MAX` counts bytes through the line end when present.
const LINE_MAX: usize = 4096;

/// `Long` holds the number of a line that exceeds `LINE_MAX`.
struct Long(u64);

impl std::fmt::Display for Long {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {} is longer than {LINE_MAX} bytes", self.0)
    }
}

/// `bounded_line` replaces `line` with the next line, including its line end when present, and returns its byte
/// length. A zero return indicates the end of the text. `line` holds at most `LINE_MAX` bytes. For a longer line,
/// `bounded_line` returns `Long(number)` before it consumes the fill that passes the bound.
fn bounded_line(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    number: u64,
) -> io::Result<Result<usize, Long>> {
    line.clear();
    loop {
        let buffer = match reader.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            buffer => buffer?,
        };
        let end = buffer.iter().position(|&byte| byte == b'\n');
        let taken = end.map_or(buffer.len(), |end| end + 1);
        if line.len() + taken > LINE_MAX {
            return Ok(Err(Long(number)));
        }
        line.extend_from_slice(&buffer[..taken]);
        reader.consume(taken);
        if taken == 0 || end.is_some() {
            return Ok(Ok(line.len()));
        }
    }
}

/// Returns the area list from `readme_areas`.
fn areas(reader: impl BufRead) -> io::Result<Vec<String>> {
    readme_areas(reader).map(|(areas, _)| areas)
}

/// Each nonblank README bullet defines a valid `Area:` value. Matching preserves whitespace after the `- ` prefix.
/// `readme_areas` returns the areas and one fault for each line over the bound. After such a line,
/// `skip_until` reads through that line's end, and area parsing resumes with the next line.
fn readme_areas(mut reader: impl BufRead) -> io::Result<(Vec<String>, Vec<String>)> {
    let (mut areas, mut faults, mut line) = (Vec::new(), Vec::new(), Vec::new());
    let mut number: u64 = 1;
    loop {
        match bounded_line(&mut reader, &mut line, number)? {
            Ok(0) => return Ok((areas, faults)),
            Ok(_) => {
                if let Some(area) = text(&line).and_then(|line| line.strip_prefix("- "))
                    && !area.trim().is_empty()
                {
                    areas.push(area.to_owned());
                }
            }
            Err(long) => {
                faults.push(long.to_string());
                reader.skip_until(b'\n')?;
            }
        }
        number += 1;
    }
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

/// `bounded_line` reads lines 1 and 2 into memory, so `head_faults` reads at most twice `LINE_MAX` bytes.
/// `entry_faults` stops reading the file when a line exceeds `LINE_MAX`.
fn entry_faults(mut reader: impl BufRead, areas: &[String]) -> io::Result<Vec<String>> {
    let (mut head, mut line) = (Vec::new(), Vec::new());
    let (mut absent, mut long) = (2, None);
    for number in 1..=2 {
        match bounded_line(&mut reader, &mut line, number)? {
            Ok(_) => head.extend_from_slice(&line),
            Err(found) => {
                long = Some(found);
                break;
            }
        }
        absent -= 1;
    }
    let mut faults: Vec<_> = head_faults(&head[..], areas)?
        .into_iter()
        .map(str::to_owned)
        .collect();
    match long {
        Some(long) => {
            // `absent` counts the missing lines in `head`.
            faults.truncate(faults.len() - absent);
            faults.push(long.to_string());
        }
        None => faults.extend(tail_faults(reader)?),
    }
    Ok(faults)
}

/// Returns the faults of the text behind line 2: line 3 is present and empty, and the last line ends with one line
/// end and holds a byte besides it. A line end is LF or CRLF. An empty tail has the line 3 fault alone.
/// `tail_faults` retains one line at a time. `open` marks an empty or unterminated last line.
fn tail_faults(mut reader: impl BufRead) -> io::Result<Vec<String>> {
    let empty = |line: &[u8]| matches!(line, b"\n" | b"\r\n");
    let (mut line, mut number, mut open) = (Vec::new(), 3u64, false);
    let mut faults = Vec::new();
    loop {
        if let Err(long) = bounded_line(&mut reader, &mut line, number)? {
            faults.push(long.to_string());
            return Ok(faults);
        }
        if number == 3 && !empty(&line) {
            faults.push("line 3 is not empty".to_owned());
        }
        if line.is_empty() {
            break;
        }
        open = !line.ends_with(b"\n") || empty(&line);
        number += 1;
    }
    if open {
        faults.push("the text does not end with one line end".to_owned());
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
    let docs: [(&[&str], _); 4] = [
        (&["decisions", "DECISIONS.md"], (true, true)),
        (&["README.md", "decisions"], (true, false)),
        (&["Decisions", "decisions.md"], (false, false)),
        (
            &["DECISIONS", "Decisions.md", "decisions.MD"],
            (false, false),
        ),
    ];
    for (names, found) in docs {
        let names: Vec<_> = names.iter().map(OsString::from).collect();
        assert_eq!(reserved_names(&names), found, "{names:?}");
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
    let (line_3, line_end) = (
        "line 3 is not empty",
        "the text does not end with one line end",
    );
    let tails: [(&[u8], &[&str]); 13] = [
        (b"\nText.\n", &[]),
        (b"\r\nText.\r\n", &[]),
        (b"X\n", &[line_3]),
        (b"", &[line_3]),
        (b"\nText.", &[line_end]),
        (b"\nText.\n\n", &[line_end]),
        (b"\n", &[line_end]),
        (b"X", &[line_3, line_end]),
        (b"\nText.\r", &[line_end]),
        (b" \n", &[line_3]),
        (b"\r", &[line_3, line_end]),
        (b"\r\nText.\r\n\r\n", &[line_end]),
        (b"\nText.\n \n", &[]),
    ];
    for (tail, faults) in tails {
        assert_eq!(
            tail_faults(tail).unwrap(),
            faults,
            "{}",
            tail.escape_ascii()
        );
    }
    let (fits, over) = ("a".repeat(4095) + "\n", "a".repeat(4096) + "\n");
    let chunks = |text: String| io::BufReader::with_capacity(7, io::Cursor::new(text));
    let long = |number: u64| format!("line {number} is longer than 4096 bytes");
    let behind = readme_areas(chunks(format!("- Records\n{over}"))).unwrap();
    assert_eq!(behind, (vec!["Records".to_owned()], vec![long(2)]));
    let readme = format!(
        "# Decisions\n{}- Stray\n- Records\n- Ports\n",
        over.trim_end()
    );
    // `- Stray` starts at byte 4097 of line 2; treating that suffix as a new line would add `Stray` to `ahead`.
    let bytes = io::BufReader::with_capacity(1, io::Cursor::new(readme));
    let (ahead, faults) = readme_areas(bytes).unwrap();
    assert_eq!(ahead, ["Records", "Ports"]);
    assert_eq!(faults, [long(2)]);
    let under = entry_faults(&b"# T\nArea: Ports\n\nText.\n"[..], &ahead);
    let head = entry_faults(chunks(format!("# T\n{over}")), &listed);
    let title = entry_faults(chunks(format!("## T\n{over}")), &listed);
    let kept = entry_faults(chunks(format!("# T\nArea: Ports\nX\n{over}")), &listed);
    let tail = tail_faults(chunks(format!("\nText.\n{over}")));
    let entry = format!("# {}Area: Records\n\n{fits}", &fits[2..]);
    let fitting = entry_faults(chunks(entry), &listed);
    let bounds = [
        ("under", under, vec![]),
        ("head", head, vec![long(2)]),
        ("title", title, vec![line_1.to_owned(), long(2)]),
        (
            "kept",
            kept,
            vec![line_2.to_owned(), line_3.to_owned(), long(4)],
        ),
        ("tail", tail, vec![long(5)]),
        ("fitting", fitting, vec![]),
    ];
    for (reader, read, faults) in bounds {
        assert_eq!(read.unwrap(), faults, "{reader}");
    }
}
