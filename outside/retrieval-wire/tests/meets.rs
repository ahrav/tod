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
    let row = crew_with(&[writers, seeker, "200000", seconds]);
    assert_eq!(row[6], "none", "the run stays live: {row:?}");
    row
}

fn crew_with(after: &[&str]) -> Vec<String> {
    let found = rows(env!("CARGO_BIN_EXE_locked"), "crew", &["crew"], after);
    assert_eq!(found.len(), 1, "{found:?}");
    let row = found.into_iter().next().expect("one row");
    assert_eq!(row.len(), 28, "{row:?}");
    row
}

fn last_reading(row: &[String]) -> Vec<u64> {
    row[26]
        .split(' ')
        .map(|count| count.parse().expect("a count"))
        .collect()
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
    let row = crew_with(&["0", "none", "200000", "3", "200"]);
    let relayed: u64 = row[17].parse().expect("the relayed requests");
    assert!(relayed > 0, "the worker relays the run's requests: {row:?}");
    assert_eq!((row[18].as_str(), row[19].as_str()), ("0", "0"), "{row:?}");
    assert_eq!((row[20].as_str(), row[21].as_str()), ("0", "0"), "{row:?}");
}

#[test]
fn a_run_that_commits_steps_moves_the_task_row_once_a_step_under_its_own_token() {
    let row = crew_with(&["0", "none", "200000", "3", "asks=200", "kind=step"]);
    let relayed: u64 = row[17].parse().expect("the relayed requests");
    assert!(relayed > 0, "the worker relays the run's steps: {row:?}");
    assert_eq!(row[21], "1", "the request's kind: {row:?}");
    assert_eq!(row[24], "0", "no step under another token: {row:?}");
    let reading = last_reading(&row);
    assert_eq!(reading.len(), 5, "{row:?}");
    assert!(
        reading[1] > relayed,
        "each served step moved the row's version: {row:?}"
    );
    assert_eq!((reading[2], reading[3]), (0, 0), "no spend: {row:?}");
}

#[test]
fn a_run_that_makes_model_calls_settles_them_on_the_scope_s_spend_row() {
    let row = crew_with(&["0", "none", "200000", "3", "asks=200", "kind=model"]);
    let relayed: u64 = row[17].parse().expect("the relayed requests");
    assert!(relayed > 0, "the worker relays the run's calls: {row:?}");
    assert_eq!(row[21], "2", "the request's kind: {row:?}");
    let reading = last_reading(&row);
    assert!(reading[2] > 0, "a served call settles its cost: {row:?}");
    assert_eq!(reading[3], 0, "no hold is left: {row:?}");
    assert!(
        reading[4] > 1,
        "a served call stores trace entries: {row:?}"
    );
}

#[test]
fn two_seeking_processes_pass_beside_the_holding_process_and_claim_nothing() {
    let row = crew_with(&["0", "1000", "200000", "3", "seekers=2"]);
    let passes: Vec<u64> = row[13]
        .split(' ')
        .map(|count| count.parse().expect("a seeking worker's passes"))
        .collect();
    assert_eq!(passes.len(), 2, "{row:?}");
    assert!(passes.iter().all(|count| *count > 0), "{row:?}");
    assert_eq!((row[12].as_str(), row[20].as_str()), ("never", "2"));
}

#[test]
fn a_holder_that_stalls_past_its_term_loses_the_lease_and_ends_its_run_at_its_return() {
    let row = crew_with(&["0", "1000", "200000", "60", "stall=1000,31000"]);
    assert_eq!(row[6], "LeaseLost", "{row:?}");
    let claimed: u64 = row[12].parse().expect("the seeking worker claims");
    let resumed: u64 = row[23].parse().expect("the holder returns");
    let ended: u64 = row[7].parse().expect("the run's end");
    assert!(claimed >= 29_000, "the claim waits for the term: {row:?}");
    assert!(
        claimed < resumed,
        "the claim comes inside the stall: {row:?}"
    );
    assert!(ended >= resumed, "{row:?}");
    assert!(
        ended - resumed < 5_000,
        "with no writer the first pass behind the return ends the run: {row:?}"
    );
    assert_eq!(
        last_reading(&row)[0],
        3,
        "the claim raised the token: {row:?}"
    );
    assert_eq!(row[27], "", "no further connection: {row:?}");
}

#[test]
fn a_taken_holder_keeps_its_run_while_a_connection_holds_the_write_lock_and_ends_it_at_the_release()
{
    let lay = [
        "0",
        "1000",
        "200000",
        "60",
        "stall=1000,31000",
        "lock=31000,8000",
    ];
    let row = crew_with(&lay);
    assert_eq!(row[6], "LeaseLost", "{row:?}");
    let claimed: u64 = row[12].parse().expect("the seeking worker claims");
    let resumed: u64 = row[23].parse().expect("the holder returns");
    let ended: u64 = row[7].parse().expect("the run's end");
    let lock: Vec<&str> = row[27].split(' ').collect();
    assert_eq!(
        lock[3..],
        ["true", "true"],
        "the lock is taken once: {row:?}"
    );
    let taken: u64 = lock[1].parse().expect("the lock's start");
    let released: u64 = lock[2].parse().expect("the lock's end");
    assert!(
        claimed < taken,
        "the claim comes ahead of the lock: {row:?}"
    );
    assert!(taken < resumed, "the lock stands at the return: {row:?}");
    assert!(
        released - taken >= 7_900,
        "the lock is held for its whole length: {row:?}"
    );
    assert!(
        ended >= released,
        "the run stands until the lock's release: {row:?}"
    );
    assert!(
        ended - released < 5_000,
        "the first renewal behind the release ends the run: {row:?}"
    );
    let asked: u64 = row[8].parse().expect("renewals asked");
    assert!(
        asked >= 2,
        "a renewal with no answer leaves the run: {row:?}"
    );
}
