use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

const ENDINGS: [&str; 4] = [".py", ".pyi", ".pyw", ".ipynb"];

/// Rule 1: the path ends in `.py`, `.pyi`, `.pyw` or `.ipynb`, in any ASCII case.
fn python_by_name(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    ENDINGS.iter().any(|ending| path.ends_with(ending))
}

fn python_by_shebang(line: &[u8]) -> bool {
    let Some(rest) = line.strip_prefix(b"#!") else {
        return false;
    };
    let rest = rest.to_ascii_lowercase();
    let mut names = rest
        .split(|&byte| byte == b' ' || byte == b'\t')
        .filter(|word| !word.is_empty())
        .map(|word| word.rsplit(|&byte| byte == b'/').next().unwrap_or_default());
    match names.next() {
        Some(b"env") => names.any(|name| name.starts_with(b"python")),
        Some(first) => first.starts_with(b"python"),
        None => false,
    }
}

fn python_in_languages(text: &str) -> Vec<usize> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| {
            let line = line.trim_start_matches([' ', '\t']).to_ascii_lowercase();
            let quoted = |ending: &&str| {
                (line.split(ending).skip(1)).any(|after| after.starts_with(['"', '\'']))
            };
            !line.starts_with('#') && (line.contains("python") || ENDINGS.iter().any(quoted))
        })
        .map(|(index, _)| index + 1)
        .collect()
}

/// Rule 4 requires an exact sh header and at most 20 lines, including an unterminated last line.
fn hook_in_form(head: &[u8], lines: usize) -> bool {
    matches!(head, b"#!/bin/sh\n" | b"#!/bin/sh") && lines <= 20
}

/// An invalid header makes the line count irrelevant. For a valid header, 21 means at least 21 lines.
fn hook_line_count(reader: impl Read, head: &mut Vec<u8>) -> io::Result<usize> {
    let mut reader = BufReader::new(reader);
    (&mut reader).take(256).read_until(b'\n', head)?;
    if !hook_in_form(head, 1) || !head.ends_with(b"\n") {
        return Ok(1);
    }
    for lines in 1..20 {
        if reader.skip_until(b'\n')? == 0 {
            return Ok(lines);
        }
    }
    Ok(20 + usize::from(!reader.fill_buf()?.is_empty()))
}

/// `Listed` represents a non-directory entry returned by `walk`.
struct Listed {
    path: String,
    file: PathBuf,
    regular: bool,
}

/// Escapes a name's bytes, so each fault stays on one line and distinct names print apart.
fn escaped(name: &OsStr) -> String {
    name.as_encoded_bytes().escape_ascii().to_string()
}

/// The walk skips entries whose root-relative path equals `target` or `.git`.
fn left_out(path: &str) -> bool {
    path == "target" || path == ".git"
}

fn walk(root: &Path) -> (Vec<Listed>, Vec<String>) {
    let (mut listed, mut faults) = (Vec::new(), Vec::new());
    let mut dirs = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = dirs.pop() {
        let shown = if prefix.is_empty() { "." } else { &prefix };
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                faults.push(format!("{shown}: cannot be listed: {error}"));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    faults.push(format!("{shown}: an entry cannot be listed: {error}"));
                    continue;
                }
            };
            let name = escaped(&entry.file_name());
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if left_out(&path) {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => dirs.push((entry.path(), path)),
                Ok(kind) => listed.push(Listed {
                    path,
                    file: entry.path(),
                    regular: kind.is_file(),
                }),
                Err(error) => faults.push(format!("{path}: cannot be read: {error}")),
            }
        }
    }
    listed.sort_by(|a, b| a.path.cmp(&b.path));
    (listed, faults)
}

/// `report` keeps the walk's faults, adds one for a root with no regular `languages.toml`, then each entry's read fault or `faults_of` lines in list order.
fn report(listed: &[Listed], mut faults: Vec<String>) -> Vec<String> {
    if !listed
        .iter()
        .any(|entry| entry.path == "languages.toml" && entry.regular)
    {
        faults.push("languages.toml: no regular file at the root".to_owned());
    }
    for entry in listed {
        let file = (entry.regular && !python_by_name(&entry.path))
            .then(|| fs::File::open(&entry.file))
            .transpose();
        match file.and_then(|file| faults_of(&entry.path, file)) {
            Ok(lines) => faults.extend(lines),
            Err(error) => faults.push(format!("{}: cannot be read: {error}", entry.path)),
        }
    }
    faults
}

fn faults_of(path: &str, content: Option<impl Read>) -> io::Result<Vec<String>> {
    if python_by_name(path) {
        return Ok(vec![format!("{path}: a Python file by its name")]);
    }
    let Some(mut reader) = content else {
        return Ok(Vec::new());
    };
    let mut bytes = Vec::with_capacity(256);
    let bad_hook = if path.rsplit('/').next() == Some("pre-commit") {
        let lines = hook_line_count(reader, &mut bytes)?;
        !hook_in_form(&bytes, lines)
    } else {
        if path == "languages.toml" {
            reader.read_to_end(&mut bytes)?;
        } else {
            reader.take(256).read_to_end(&mut bytes)?;
        }
        false
    };
    let mut faults = Vec::new();
    let head = &bytes[..bytes.len().min(256)];
    if python_by_shebang(head.split(|&byte| byte == b'\n').next().unwrap_or_default()) {
        faults.push(format!("{path}: a Python file by its first line"));
    }
    if bad_hook {
        faults.push(format!("{path}: a hook that is not sh within 20 lines"));
    }
    if path == "languages.toml" {
        let numbers = python_in_languages(&String::from_utf8_lossy(&bytes));
        faults.extend(
            numbers
                .into_iter()
                .map(|number| format!("languages.toml: line {number} declares Python")),
        );
    }
    Ok(faults)
}

#[test]
fn the_tree_holds_no_python_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let (listed, faults) = walk(root);
    let paths: Vec<&str> = listed.iter().map(|entry| entry.path.as_str()).collect();
    let report = report(&listed, faults);
    assert!(
        report.is_empty(),
        "The tree fails the checks of no_python:\n{}",
        report.join("\n")
    );
    assert!(
        paths.contains(&"crates/tod/tests/no_python.rs"),
        "the walk misses crates/tod/tests/no_python.rs"
    );
    assert!(
        paths.contains(&".githooks/pre-commit"),
        "the walk misses .githooks/pre-commit"
    );
    let left_out: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|path| matches!(path.split('/').next(), Some("target" | ".git")))
        .collect();
    assert!(left_out.is_empty(), "the walk lists {left_out:?}");
}

#[test]
fn each_rule_refuses_its_row() {
    let names = [
        ("tools/a.py", true),
        ("A.PYI", true),
        ("a.pyw", true),
        ("notes/b.IpYnB", true),
        ("a.py.txt", false),
        ("a.copy", false),
    ];
    for (path, refused) in names {
        assert_eq!(python_by_name(path), refused, "rule 1 over {path}");
    }
    let shebangs = [
        ("#!/usr/bin/python3", true),
        ("#! /usr/bin/env python", true),
        ("#!/usr/bin/env -u A /opt/x/Python3.12", true),
        ("#!python3", true),
        ("#!/usr/bin/env sh", false),
        ("#!/opt/python/bin/sh", false),
        ("#!/bin/sh python", false),
        ("#![forbid(unsafe_code)]", false),
        ("python", false),
        ("#!/usr/bin/ENV\tpython3 -u", true),
    ];
    for (line, refused) in shebangs {
        assert_eq!(
            python_by_shebang(line.as_bytes()),
            refused,
            "rule 2 over {line}"
        );
    }
    let languages = [
        "[kinds.python]",
        r#"extensions = [".rs", ".PY"]"#,
        r#"shebangs = ["sh", "python3"]"#,
        r#"language = "Python""#,
        "'.ipynb',",
        r#"extensions = [".rs", ".copy"]"#,
        r#"shebangs = ["sh", "bash"]"#,
        r#"# shebangs = ["python3"]"#,
        " \t# python",
        r#"extensions = [".pyc"]"#,
    ];
    assert_eq!(python_in_languages(&languages.join("\n")), [1, 2, 3, 4, 5]);
    let hook = |first: &str, lines: usize| format!("{first}{}", "\n#".repeat(lines - 1));
    let valid = |s: &str| {
        faults_of("pre-commit", Some(s.as_bytes()))
            .unwrap()
            .is_empty()
    };
    assert!(!valid(&hook("#!/bin/bash", 2)));
    assert!(!valid(&hook("#!/bin/sh", 21)));
    assert!(valid(&hook("#!/bin/sh", 20)));
    let ended = |lines: usize| format!("#!/bin/sh{}", "\n".repeat(lines));
    assert!(!valid(&ended(21)));
    assert!(valid(&ended(20)));
    assert!(valid("#!/bin/sh"));
    assert!(!valid("#!/bin/sh\r\n"));
    assert!(!valid("#!/bin/sh\r"));
    let long = format!("#!/usr/bin/env{}python3", " ".repeat(250));
    let wide = format!("{}\n[kinds.python]", " ".repeat(300));
    type Row<'a> = (&'a str, Option<&'a [u8]>, &'a [&'a str]);
    let entries: [Row; 11] = [
        (
            "scratch/a.IpYnB",
            Some(b"#!/usr/bin/python3"),
            &["scratch/a.IpYnB: a Python file by its name"],
        ),
        (
            "scratch/link.py",
            None,
            &["scratch/link.py: a Python file by its name"],
        ),
        ("scratch/b", None, &[]),
        (
            "scratch/b",
            Some(b"#!/usr/bin/env -S python3 -B\n"),
            &["scratch/b: a Python file by its first line"],
        ),
        ("scratch/b", Some(long.as_bytes()), &[]),
        ("scratch/b", Some(b"#!/bin/sh\n#!/usr/bin/python3"), &[]),
        (
            "scratch/pre-commit",
            Some(b"#!/bin/bash"),
            &["scratch/pre-commit: a hook that is not sh within 20 lines"],
        ),
        ("scratch/a-pre-commit", Some(b"#!/bin/bash"), &[]),
        (
            "languages.toml",
            Some(b"x = 1\n[kinds.python]"),
            &["languages.toml: line 2 declares Python"],
        ),
        (
            "languages.toml",
            Some(wide.as_bytes()),
            &["languages.toml: line 2 declares Python"],
        ),
        ("scratch/languages.toml", Some(b"[kinds.python]"), &[]),
    ];
    for (path, content, lines) in entries {
        assert_eq!(
            faults_of(path, content).unwrap(),
            lines,
            "the faults of {path}"
        );
    }
    assert_eq!(
        faults_of("pre-commit", Some(b"#!/usr/bin/python3".as_slice())).unwrap(),
        [
            "pre-commit: a Python file by its first line",
            "pre-commit: a hook that is not sh within 20 lines"
        ]
    );
    for prefix in [
        "#!/bin/bash\n".to_owned(),
        ended(20) + "x",
        format!("#!/bin/bash{}", "x".repeat(245)),
    ] {
        let tail = io::repeat(b'x').take(1024 * 1024);
        let mut reader = prefix.as_bytes().chain(tail);
        assert_eq!(
            faults_of("pre-commit", Some(&mut reader)).unwrap(),
            ["pre-commit: a hook that is not sh within 20 lines"]
        );
        assert_eq!(
            reader.get_ref().1.limit(),
            1024 * 1024,
            "read past decisive prefix"
        );
    }
    for (spaces, python) in [(245, true), (246, false)] {
        let prefix = format!("#!env{}python", " ".repeat(spaces));
        let reader = prefix.as_bytes().chain(io::repeat(b'x').take(1024 * 1024));
        let faults = faults_of("pre-commit", Some(reader)).unwrap();
        assert_eq!(
            faults.first().unwrap() == "pre-commit: a Python file by its first line",
            python
        );
        assert_eq!(
            faults.last().unwrap(),
            "pre-commit: a hook that is not sh within 20 lines"
        );
    }
    for (tail, valid) in [(b"".as_slice(), true), (b"\n", true), (b"\nx", false)] {
        let prefix = ended(19);
        let reader = prefix
            .as_bytes()
            .chain(io::repeat(b'x').take(1024 * 1024))
            .chain(tail);
        assert_eq!(
            faults_of("pre-commit", Some(reader)).unwrap().is_empty(),
            valid
        );
    }
    let mut reader = b"#!/bin/sh\n".chain(io::repeat(b'x').take(1024 * 1024));
    assert!(
        faults_of("scratch/b", Some(&mut reader))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        reader.get_ref().1.limit(),
        1024 * 1024 - 246,
        "read past 256 bytes"
    );
    let unopened = [Listed {
        path: "x".to_owned(),
        file: PathBuf::new(),
        regular: true,
    }];
    let lines = report(&unopened, Vec::new());
    assert!(
        matches!(&lines[..], [root, line] if root == "languages.toml: no regular file at the root"
            && line.starts_with("x: cannot be read: ")),
        "{lines:?}"
    );
    assert_eq!(escaped("a\nb\"c.PY".as_ref()), r#"a\nb\"c.PY"#);
    assert!(python_by_name(&escaped("a\nb\"c.PY".as_ref())));
    assert!(left_out("target") && left_out(".git"));
    assert!(!left_out("scratch/sub/target") && !left_out("crates/.git"));
}
