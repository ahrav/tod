use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("starts-{name}-{}", std::process::id()));
    let mut builder = DirBuilder::new();
    builder.mode(0o700).create(&dir).expect("a new directory");
    dir
}

#[test]
fn made_writes_a_key_a_chain_and_a_client_and_serve_ends_at_the_stop_file() {
    let dir = scratch("serve");
    let made = dir.join("made");
    let ran = Command::new(env!("CARGO_BIN_EXE_starts"))
        .arg("made")
        .arg(&made)
        .status()
        .expect("starts made runs");
    assert!(ran.success(), "starts made ends with success");
    for name in ["made-key", "made-chain"] {
        let text = fs::read_to_string(made.join(name)).expect("the answer reads");
        assert!(text.starts_with("{\"Parameter\":"), "{name}: {text}");
    }
    let client = made.join("client");
    let mode = fs::metadata(&client)
        .expect("the client's metadata")
        .permissions();
    assert_eq!(
        mode.mode() & 0o777,
        0o700,
        "the client is the owner's alone"
    );

    let root = dir.join("root");
    let mut builder = DirBuilder::new();
    builder.mode(0o700).create(&root).expect("a new root");
    let stop = dir.join("stop");
    fs::write(&stop, b"").expect("the stop file");
    let served = Command::new(env!("CARGO_BIN_EXE_starts"))
        .arg("serve")
        .arg(&root)
        .arg(&client)
        .args(["2", "0"])
        .arg(&stop)
        .output()
        .expect("starts serve runs");
    let out = String::from_utf8_lossy(&served.stdout);
    let err = String::from_utf8_lossy(&served.stderr);
    assert_eq!(served.status.code(), Some(0), "{out}{err}");
    assert!(out.contains("tod serve: started on"), "{out}{err}");
    let settled = out.lines().find(|line| line.starts_with("starts: settled"));
    let cells: Vec<&str> = settled.unwrap_or_default().split(' ').collect();
    assert_eq!(cells.len(), 4, "the settled line: {out}");
    assert!(
        cells[3].parse::<u64>().is_ok_and(|longest| longest > 0),
        "the two deliveries take a step: {out}"
    );
    let log = root.join("var/tod/data/records/store.db-wal");
    assert!(!log.exists(), "a stop leaves no log: {}", log.display());
    fs::remove_dir_all(&dir).expect("the directory goes");
}
