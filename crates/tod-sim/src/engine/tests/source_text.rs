use std::path::{Path, PathBuf};

/// Splitting the literal prevents the source search from matching the definition of `LOCK_CALL`.
const LOCK_CALL: &str = concat!(".lo", "ck()");

/// Splitting the literal keeps the source search from matching the definition of `CATCH`.
const CATCH: &str = concat!("catch", "_unwind");

fn src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(at) = pending.pop() {
        for entry in std::fs::read_dir(&at).expect("a source directory reads") {
            let path = entry.expect("a directory entry reads").path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn matches(files: &[PathBuf], needle: &str) -> Vec<(PathBuf, usize)> {
    files
        .iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(path).expect("a source file reads");
            let count = text.matches(needle).count();
            (count > 0).then(|| (path.clone(), count))
        })
        .collect()
}

/// The test counts `LOCK_CALL` in comments and string literals as well as in executable code.
#[test]
fn no_lock_call_stands_in_the_crate_source() {
    let files = sources(&src());
    assert!(
        files.contains(&src().join("engine.rs")),
        "the search reads the engine's file"
    );
    assert_eq!(matches(&files, LOCK_CALL), Vec::new());
}

#[test]
fn the_engine_unit_holds_one_panic_catch() {
    let mut files = sources(&src().join("engine"));
    files.extend([src().join("engine.rs"), src().join("liveness.rs")]);
    assert!(
        files.contains(&src().join("engine").join("tests.rs")),
        "the search reads the engine's tests"
    );
    assert_eq!(matches(&files, CATCH), vec![(src().join("engine.rs"), 1)]);
}
