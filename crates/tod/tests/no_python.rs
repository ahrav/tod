use std::fs;
use std::io::Read;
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
        .map(|word| word.rsplit(|&byte| byte == b'/').next().unwrap_or(word));
    match names.next() {
        Some(b"env") => names.any(|name| name.starts_with(b"python")),
        Some(first) => first.starts_with(b"python"),
        None => false,
    }
}

fn python_in_languages(text: &str) -> Vec<usize> {
    let quoted: Vec<String> = ENDINGS
        .iter()
        .flat_map(|ending| [format!("{ending}\""), format!("{ending}'")])
        .collect();
    text.lines()
        .enumerate()
        .filter(|(_, line)| {
            let line = line.trim_start_matches([' ', '\t']).to_ascii_lowercase();
            !line.starts_with('#')
                && (line.contains("python") || quoted.iter().any(|ending| line.contains(ending)))
        })
        .map(|(index, _)| index + 1)
        .collect()
}

/// Rule 4: the first line is `#!/bin/sh` and the text holds at most 20 lines, an unended last line counted.
fn hook_in_form(text: &[u8]) -> bool {
    let ends = text.iter().filter(|&&byte| byte == b'\n').count();
    let lines = ends + usize::from(!text.is_empty() && !text.ends_with(b"\n"));
    text.split(|&byte| byte == b'\n').next() == Some(b"#!/bin/sh".as_slice()) && lines <= 20
}

/// `Listed` represents a non-directory entry returned by `walk`.
struct Listed {
    path: String,
    file: PathBuf,
    regular: bool,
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
            let name = entry.file_name().to_string_lossy().into_owned();
            if prefix.is_empty() && (name == "target" || name == ".git") {
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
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

/// `report` lists traversal errors first, then one line per violation, including one per matching `languages.toml` line.
fn report(root: &Path, listed: &[Listed], mut faults: Vec<String>) -> Vec<String> {
    for entry in listed {
        if python_by_name(&entry.path) {
            faults.push(format!("{}: a Python file by its name", entry.path));
            continue;
        }
        if !entry.regular {
            continue;
        }
        let hook = entry.file.file_name() == Some("pre-commit".as_ref());
        let read = if hook {
            fs::read(&entry.file)
        } else {
            first_bytes(&entry.file)
        };
        let bytes = match read {
            Ok(bytes) => bytes,
            Err(error) => {
                faults.push(format!("{}: cannot be read: {error}", entry.path));
                continue;
            }
        };
        let head = &bytes[..bytes.len().min(256)];
        if python_by_shebang(head.split(|&byte| byte == b'\n').next().unwrap_or(head)) {
            faults.push(format!("{}: a Python file by its first line", entry.path));
        }
        if hook && !hook_in_form(&bytes) {
            faults.push(format!(
                "{}: a hook that is not sh within 20 lines",
                entry.path
            ));
        }
    }
    match fs::read(root.join("languages.toml")) {
        Ok(bytes) => faults.extend(
            python_in_languages(&String::from_utf8_lossy(&bytes))
                .into_iter()
                .map(|number| format!("languages.toml: line {number} declares Python")),
        ),
        Err(error) => faults.push(format!("languages.toml: cannot be read: {error}")),
    }
    faults
}

/// The first 256 bytes of `file`, or all of them for a shorter file.
fn first_bytes(file: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(file)?.take(256).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[test]
fn the_tree_holds_no_python_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let (listed, faults) = walk(root);
    let paths: Vec<&str> = listed.iter().map(|entry| entry.path.as_str()).collect();
    let report = report(root, &listed, faults);
    assert!(
        report.is_empty(),
        "Python stands in the tree:\n{}",
        report.join("\n")
    );
    assert!(
        paths.contains(&"crates/tod/tests/no_python.rs"),
        "the walk misses crates/tod/tests/no_python.rs"
    );
    let under = |top: &str, path: &str| path == top || path.starts_with(&format!("{top}/"));
    let left_out: Vec<&&str> = paths
        .iter()
        .filter(|path| under("target", path) || under(".git", path))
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
    ];
    assert_eq!(python_in_languages(&languages.join("\n")), [1, 2, 3, 4, 5]);
    let hook = |first: &str, lines: usize| format!("{first}{}", "\n#".repeat(lines - 1));
    assert!(!hook_in_form(hook("#!/bin/bash", 2).as_bytes()));
    assert!(!hook_in_form(hook("#!/bin/sh", 21).as_bytes()));
    assert!(hook_in_form(hook("#!/bin/sh", 20).as_bytes()));
}
