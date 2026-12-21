use std::path::PathBuf;
use std::process::Command;

fn rows(program: &str, name: &str, before: &[&str], after: &[&str]) -> Vec<Vec<String>> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{name}-{}-{}",
        after.join("-"),
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("a scratch directory");
    let output = Command::new(program)
        .args(before)
        .arg(&root)
        .args(after)
        .output()
        .expect("the program runs");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{name} {after:?}: {text}");
    std::fs::remove_dir_all(&root).expect("the directory goes");
    let cells = |line: &str| line.split('\t').map(str::to_owned).collect::<Vec<_>>();
    text.lines().skip(1).map(cells).collect()
}

#[test]
fn each_write_returns_behind_the_release_and_the_read_inside_the_hold() {
    let found = rows(env!("CARGO_BIN_EXE_meets"), "meets", &[], &["1", "200"]);
    let calls: Vec<&str> = found.iter().map(|row| row[1].as_str()).collect();
    assert_eq!(
        calls,
        [
            "the spool's append",
            "the spool's read",
            "the spool's ack",
            "the blob store's put",
            "the record store's commit"
        ]
    );
    for row in &found {
        assert_eq!(row.len(), 7, "{row:?}");
        assert_eq!(row[6], "Ok", "{row:?}");
        let late: i64 = row[5].parse().expect("signed microseconds");
        let read = row[1] == "the spool's read";
        assert_eq!(
            late < 0,
            read,
            "only the read returns inside the hold: {row:?}"
        );
    }
}

fn crowd(writers: &str, writes: &str) -> Vec<String> {
    let after = [writers, writes, "1000", "100000", "2"];
    let found = rows(env!("CARGO_BIN_EXE_locked"), "crowd", &["crowd"], &after);
    assert_eq!(found.len(), 1, "{found:?}");
    let row = found.into_iter().next().expect("one row");
    assert_eq!(row.len(), 23, "{row:?}");
    row
}

#[test]
fn a_holder_beside_two_paced_writers_renews_and_keeps_its_lease() {
    let row = crowd("2", "puts");
    let each: Vec<u64> = row[6]
        .split(' ')
        .map(|count| count.parse().expect("a count"))
        .collect();
    assert_eq!(each.len(), 2, "{row:?}");
    assert!(
        each.iter().all(|count| *count > 0),
        "each writer commits: {row:?}"
    );
    assert_eq!(row[12], "0", "no write ends Unavailable: {row:?}");
    let renewals: u64 = row[14].parse().expect("a count");
    assert!(renewals > 0, "{row:?}");
    assert_eq!(row[19], "0", "no renewal ends Unavailable: {row:?}");
    assert_eq!(row[22], "never", "{row:?}");
}

#[test]
fn a_holder_beside_an_idle_worker_renews_and_keeps_its_lease() {
    let row = crowd("1", "passes");
    assert!(row[13].starts_with("Idle "), "every pass is idle: {row:?}");
    assert!(!row[13].contains(','), "every pass is idle: {row:?}");
    let renewals: u64 = row[14].parse().expect("a count");
    assert!(renewals > 0, "{row:?}");
    assert!(row[20].starts_with("Ok "), "{row:?}");
    assert!(!row[20].contains(','), "every renewal is taken: {row:?}");
    assert_eq!(row[22], "never", "{row:?}");
}

fn crew(writers: &str, seeker: &str, seconds: &str) -> Vec<String> {
    let after = [writers, seeker, "200000", seconds];
    let found = rows(env!("CARGO_BIN_EXE_locked"), "crew", &["crew"], &after);
    assert_eq!(found.len(), 1, "{found:?}");
    let row = found.into_iter().next().expect("one row");
    assert_eq!(row.len(), 20, "{row:?}");
    assert_eq!(row[6], "none", "the run stays live: {row:?}");
    row
}

#[test]
fn a_worker_holds_its_run_in_a_process_of_its_own_beside_a_writing_process() {
    let row = crew("1", "none", "3");
    let writes: u64 = row[14].parse().expect("one writer's count");
    assert!(writes > 0, "the writing process commits: {row:?}");
    assert_eq!((row[12].as_str(), row[13].as_str()), ("never", "no seeker"));
}

#[test]
fn a_seeking_process_claims_nothing_while_the_holding_process_keeps_its_lease() {
    let row = crew("0", "1000", "3");
    let passes: u64 = row[13].parse().expect("the seeking worker's passes");
    assert!(passes > 0, "the seeking worker passes: {row:?}");
    assert_eq!(row[12], "never", "{row:?}");
    assert_eq!(row[14], "", "no writer: {row:?}");
}

#[test]
fn a_holding_process_alone_renews_its_run_s_lease_ten_seconds_behind_the_grant() {
    let row = crew("0", "none", "12");
    assert_eq!((row[8].as_str(), row[9].as_str()), ("1", "1"), "{row:?}");
}

#[test]
fn a_second_handle_of_the_compartment_puts_beside_the_paced_handle() {
    let found = rows(
        env!("CARGO_BIN_EXE_meets"),
        "beside",
        &["beside"],
        &["2", "200"],
    );
    assert_eq!(found.len(), 1, "{found:?}");
    let row = &found[0];
    assert_eq!(row.len(), 10, "{row:?}");
    let paced: u64 = row[3].parse().expect("the paced handle's puts");
    let busy: u64 = row[8].parse().expect("the second handle's puts");
    assert!(paced > 0 && busy > 0, "both handles put: {row:?}");
    assert_eq!(row[9], "0", "the second handle's puts all pass: {row:?}");
}

#[test]
fn a_run_that_asks_has_each_request_relayed_and_served() {
    let after = ["0", "none", "200000", "3", "200"];
    let found = rows(env!("CARGO_BIN_EXE_locked"), "crew", &["crew"], &after);
    let row = found.into_iter().next().expect("one row");
    assert_eq!(row.len(), 20, "{row:?}");
    let relayed: u64 = row[17].parse().expect("the relayed requests");
    assert!(relayed > 0, "the worker relays the run's requests: {row:?}");
    assert_eq!((row[18].as_str(), row[19].as_str()), ("0", "0"), "{row:?}");
}
