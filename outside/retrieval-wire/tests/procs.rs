use std::process::Command;

fn column(line: &str, at: usize) -> &str {
    line.split('\t').nth(at).unwrap_or_default()
}

#[test]
fn two_processes_and_a_process_ended_at_each_point_over_a_made_directory() {
    let out = Command::new(env!("CARGO_BIN_EXE_procs"))
        .args(["1", "20"])
        .output()
        .expect("the program starts");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).expect("the output is text");
    let kills: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("kill\t"))
        .collect();
    assert_eq!(kills.len(), 50);
    assert!(kills[1..].iter().all(|line| column(line, 5) == "the same"));
    let races: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("procs\t"))
        .collect();
    assert_eq!(races.len(), 10);
    for way in [
        "synced and renamed under a lock file",
        "one claim file for each number, the directory synced",
        "one claim file for each number, no sync",
    ] {
        let row = races.iter().find(|line| column(line, 1) == way);
        let row = row.expect("the way has a row");
        assert_eq!((column(row, 3), column(row, 4)), ("40", "0"), "{way}");
    }
}
