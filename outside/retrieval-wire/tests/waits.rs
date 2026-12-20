use std::path::PathBuf;
use std::process::Command;

fn rows(args: &[&str]) -> Vec<Vec<String>> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "waits-{}-{}",
        args.join("-"),
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("a scratch directory");
    let output = Command::new(env!("CARGO_BIN_EXE_waits"))
        .arg(&root)
        .args(args)
        .output()
        .expect("waits runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "waits {args:?}: {text}");
    std::fs::remove_dir_all(&root).expect("the directory goes");
    let cells = |line: &str| line.split('\t').map(str::to_owned).collect::<Vec<_>>();
    text.lines().skip(1).map(cells).collect()
}

#[test]
fn each_waiter_s_commit_waits_out_the_hold_and_is_taken() {
    let found = rows(&["2", "40", "2", "open"]);
    assert_eq!(found.len(), 4, "two rounds of two waiters: {found:?}");
    for row in &found {
        assert_eq!(row.len(), 7, "{row:?}");
        let wall: u64 = row[3].parse().expect("microseconds");
        assert!(wall >= 40_000, "the commit ends behind the hold: {row:?}");
        assert_eq!(row[6], "Ok", "{row:?}");
    }
}

#[test]
fn an_adopted_connection_with_no_timeout_answers_at_once() {
    for own in [
        &["1", "40", "1", "adopt", "0", "3"][..],
        &["1", "40", "1", "adopt", "0", "3", "own"],
    ] {
        let found = rows(own);
        assert_eq!(found.len(), 1, "{found:?}");
        let wall: u64 = found[0][3].parse().expect("microseconds");
        assert!(wall < 40_000, "no wait behind the held lock: {found:?}");
        assert_eq!(found[0][6], "Unavailable", "{found:?}");
    }
}
