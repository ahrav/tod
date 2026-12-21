use std::process::Command;

fn column(line: &str, at: usize) -> &str {
    line.split('\t').nth(at).unwrap_or_default()
}

fn rows(text: &str) -> Vec<&str> {
    let data = |line: &&str| line.starts_with("died\t") && column(line, 1) != "kept claims";
    text.lines().filter(data).collect()
}

fn row<'a>(rows: &[&'a str], stand: &str, death: &str, who: &str) -> &'a str {
    let named =
        |line: &&&str| (column(line, 2), column(line, 4), column(line, 5)) == (stand, death, who);
    rows.iter().find(named).expect("the cell has a row")
}

#[test]
fn a_caller_killed_at_each_place_hands_nothing_on_that_the_task_row_lacks() {
    let out = Command::new(env!("CARGO_BIN_EXE_died"))
        .args([
            "plays",
            env!("CARGO_TARGET_TMPDIR"),
            "4",
            "1",
            "0",
            "1",
            "1",
        ])
        .output()
        .expect("the program starts");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).expect("the output is text");
    let rows = rows(&text);
    assert!(rows.len() >= 2 * 16, "{text}");
    for line in &rows {
        assert_eq!(column(line, 21), "none", "{line}");
        assert_eq!(column(line, 12), "0", "{line}");
        assert_eq!(column(line, 20), "0", "{line}");
    }
    let second = "a second worker";
    for stand in ["apart", "at home"] {
        let private = if stand == "apart" { "1" } else { "0" };
        let ahead = row(&rows, stand, "killed at put", second);
        assert_eq!(
            (column(ahead, 8), column(ahead, 9)),
            ("0", private),
            "{ahead}"
        );
        assert_eq!(
            (column(ahead, 10), column(ahead, 11)),
            ("1", "0"),
            "{ahead}"
        );
        for death in ["killed at kept", "killed at read 5", "killed at result"] {
            let behind = row(&rows, stand, death, second);
            assert_eq!(
                (column(behind, 8), column(behind, 9)),
                ("1", private),
                "{behind}"
            );
            assert_eq!(
                (column(behind, 10), column(behind, 11)),
                ("1", "0"),
                "{behind}"
            );
            assert_eq!(column(behind, 13), "LeaseHeld 1", "{behind}");
            assert_eq!(column(behind, 14), "LeaseHeld 1", "{behind}");
            assert_eq!(column(behind, 15), "granted token 2 1", "{behind}");
            assert_eq!(column(behind, 16), "1", "{behind}");
            assert_eq!(column(behind, 19), "6 then RestartBound 1", "{behind}");
        }
        let handed = row(&rows, stand, "killed at handed", second);
        assert_eq!(
            (column(handed, 8), column(handed, 11)),
            ("1", "1"),
            "{handed}"
        );
        let same = row(&rows, stand, "killed at kept", "the caller's worker id");
        assert_eq!(column(same, 13), "granted token 2 1", "{same}");
        assert_eq!((column(same, 8), column(same, 16)), ("1", "1"), "{same}");
    }
}

#[test]
fn the_judge_is_red_for_a_caller_that_puts_exposed_behind_its_hand_on() {
    let out = Command::new(env!("CARGO_BIN_EXE_died"))
        .args([
            "plays",
            env!("CARGO_TARGET_TMPDIR"),
            "0",
            "1",
            "0",
            "1",
            "1",
        ])
        .env("DIED_LATE", "1")
        .output()
        .expect("the program starts");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).expect("the output is text");
    let rows = rows(&text);
    let fault = "evidence left the caller and the row holds no exposed 1";
    for stand in ["apart", "at home"] {
        for death in ["killed at handed", "killed at put"] {
            let late = row(&rows, stand, death, "a second worker");
            assert_eq!((column(late, 8), column(late, 11)), ("0", "1"), "{late}");
            assert_eq!(column(late, 21), fault, "{late}");
        }
        let ahead = row(&rows, stand, "killed at result", "a second worker");
        assert_eq!((column(ahead, 8), column(ahead, 10)), ("0", "1"), "{ahead}");
        assert_eq!(column(ahead, 21), "none", "{ahead}");
    }
}

#[test]
fn a_loss_from_a_second_process_ends_the_call_with_the_kernels_answer_or_returns_behind_it() {
    let out = Command::new(env!("CARGO_BIN_EXE_died"))
        .args(["race", env!("CARGO_TARGET_TMPDIR"), "6", "1", "0", "1"])
        .output()
        .expect("the program starts");
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).expect("the output is text");
    let data = |line: &&str| line.starts_with("race\t") && column(line, 1) != "kept claims";
    let rows: Vec<&str> = text.lines().filter(data).collect();
    assert_eq!(rows.len(), 4, "{text}");
    let count = |line: &str, at: usize| column(line, at).parse::<u64>().unwrap_or(u64::MAX);
    for line in rows {
        assert_eq!((column(line, 5), column(line, 6)), ("6", "6"), "{line}");
        assert_eq!(
            (column(line, 7), column(line, 9)),
            ("none", "none"),
            "{line}"
        );
        for at in 16..=21 {
            assert_eq!(column(line, at), "0", "column {at} of {line}");
        }
        let ended = count(line, 8) + count(line, 10) + count(line, 12) + count(line, 14);
        assert_eq!(ended, 6, "{line}");
        assert_eq!(column(line, 22), "6", "{line}");
        assert_eq!(count(line, 23), 6 - count(line, 8), "{line}");
    }
}
