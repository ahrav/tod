//! Each file of `docs/decisions/` holds the name, line 1 and line 2 that its `README.md` gives, and the tree holds
//! the decisions there alone. The test reads the workspace's `docs` directory and nothing outside it.

use std::fs;
use std::path::Path;

#[test]
fn decision_files_keep_their_form() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let dir = docs.join("decisions");
    let mut faults = Vec::new();
    if fs::symlink_metadata(docs.join("DECISIONS.md")).is_ok() {
        faults.push("docs/DECISIONS.md: a decision file stands outside docs/decisions/".to_owned());
    }
    let readme = dir.join("README.md");
    let readme = match fs::symlink_metadata(&readme).map(|meta| meta.is_file()) {
        Ok(true) => String::from_utf8_lossy(&fs::read(readme).unwrap_or_default()).into_owned(),
        _ => {
            faults.push("docs/decisions/README.md: missing or no regular file".to_owned());
            String::new()
        }
    };
    let areas: Vec<&str> = readme
        .lines()
        .filter_map(|line| line.strip_prefix("- "))
        .filter(|area| !area.is_empty())
        .collect();
    match fs::read_dir(&dir) {
        Err(error) => faults.push(format!("docs/decisions: cannot be read: {error}")),
        Ok(entries) => {
            for entry in entries {
                let entry = entry.expect("a directory entry of docs/decisions reads");
                let name = entry.file_name().to_string_lossy().into_owned();
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    faults.push(format!("{name}: no regular file"));
                } else if name != "README.md" {
                    check_entry(&name, &entry.path(), &areas, &mut faults);
                }
            }
        }
    }
    faults.sort();
    let report = faults.join("\n");
    assert!(report.is_empty(), "docs/decisions out of form:\n{report}");
}

fn check_entry(name: &str, path: &Path, areas: &[&str], faults: &mut Vec<String>) {
    let (ticket, slug) = name
        .strip_suffix(".md")
        .and_then(|stem| stem.split_once('-'))
        .unwrap_or_default();
    let ticket_ok = !ticket.is_empty()
        && !ticket.starts_with('0')
        && ticket.bytes().all(|byte| byte.is_ascii_digit());
    let slug_ok = slug.len() <= 60
        && slug.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        });
    if !ticket_ok || !slug_ok {
        faults.push(format!("{name}: the name is not <ticket>-<slug>.md"));
    }
    let bytes = fs::read(path).unwrap_or_default();
    let line = |n| {
        bytes
            .split(|&byte| byte == b'\n')
            .nth(n)
            .and_then(|line| std::str::from_utf8(line).ok())
    };
    let title = line(0).and_then(|line| line.strip_prefix("# "));
    if !title.is_some_and(|title| title.chars().any(|c| !c.is_whitespace() && !c.is_control())) {
        faults.push(format!("{name}: line 1 is not `# ` and a title"));
    }
    let area = line(1).and_then(|line| line.strip_prefix("Area: "));
    if !area.is_some_and(|area| areas.contains(&area)) {
        faults.push(format!("{name}: line 2 is not `Area: ` and a listed area"));
    }
}
