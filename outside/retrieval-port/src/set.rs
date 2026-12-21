use std::path::{Path, PathBuf};

use tod_core::ports::retrieval::fixture::Set;

pub const FILES: [&str; 6] = [
    "records.json",
    "cases/outcomes.json",
    "cases/hidden-match.json",
    "cases/changed-revision.json",
    "cases/replay-and-fresh.json",
    "cases/faults-and-recovery.json",
];

pub fn directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/retrieval/v1")
}

pub fn load(root: &Path) -> Result<Set, String> {
    let mut records = None;
    let mut files = Vec::new();
    for name in FILES {
        let text =
            std::fs::read_to_string(root.join(name)).map_err(|error| format!("{name}: {error}"))?;
        let malformed = |error: serde_json::Error| format!("{name}: {error}");
        let head: serde_json::Value = serde_json::from_str(&text).map_err(malformed)?;
        if head.get("format") != Some(&serde_json::Value::from(1)) {
            return Err(format!("{name}: the fixture's format is 1"));
        }
        if head.get("contract") != Some(&serde_json::Value::from(1)) {
            return Err(format!("{name}: the fixture's contract version is 1"));
        }
        if name == FILES[0] {
            records = Some(serde_json::from_str(&text).map_err(malformed)?);
        } else {
            files.push((
                name.to_owned(),
                serde_json::from_str(&text).map_err(malformed)?,
            ));
        }
    }
    let records = records.ok_or_else(|| format!("the set holds {}", FILES[0]))?;
    Ok(Set { records, files })
}
