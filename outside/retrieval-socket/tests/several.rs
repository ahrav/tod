use std::path::Path;
use std::process::Command;

const DROPPED: &str = "partial [] more=false gaps: notes unavailable dropped";

/// The 100 ms deadline margin applies to individual port calls within a gather.
const ON_TIME: &str = "port calls past their deadline and 100 ms: 0\t";

fn played(name: &str, numbers: &[&str]) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}{}", std::process::id()));
    let play = Command::new(env!("CARGO_BIN_EXE_several"))
        .arg(&dir)
        .args(numbers)
        .output()
        .expect("the play runs");
    assert!(play.status.success(), "the play ends with status 0");
    String::from_utf8(play.stdout).expect("the play prints text")
}

#[test]
fn each_of_three_and_of_four_calls_at_once_returns_its_own_keys() {
    for (name, count) in [("three", 3), ("four", 4)] {
        let rows = played(name, &["100", "50", "0", "0", "100", &count.to_string()]);
        for letter in &["a", "b", "c", "d"][..count] {
            let own = format!("\t50\twhole [notes:{letter}1@r1,notes:{letter}2@r1] more=false\n");
            assert!(rows.contains(&own), "{letter} in {rows}");
        }
        assert!(
            rows.contains("results with another call's keys 0\n"),
            "{rows}"
        );
        assert!(!rows.contains("no return"), "{rows}");
    }
}

#[test]
fn behind_a_peer_that_reads_no_connection_each_of_four_calls_ends_by_its_deadline() {
    let rows = played("deaf", &["20", "100", "0", "4", "100", "4"]);
    let dropped = format!("\t100\t{DROPPED}\n");
    assert_eq!(rows.matches(&dropped).count(), 4, "{rows}");
    assert_eq!(rows.matches(ON_TIME).count(), 4, "{rows}");
    assert!(!rows.contains("no return"), "{rows}");
}

#[test]
fn with_a_reading_thread_each_of_four_calls_ends_inside_25_ms_of_its_deadline() {
    let own = ["a", "b", "c", "d"];
    let rows = played("quiet-thread", &["100", "50", "4", "0", "25", "4"]);
    for letter in own {
        let whole = format!("\t50\twhole [notes:{letter}1@r1,notes:{letter}2@r1] more=false\n");
        assert!(rows.contains(&whole), "{letter} in {rows}");
    }
    for (name, lay) in [("deaf-one-thread", "1"), ("deaf-thread", "4")] {
        let rows = played(name, &["20", "100", "4", lay, "25", "4"]);
        let inside = "port calls past their deadline and 25 ms: 0\t";
        assert_eq!(rows.matches(inside).count(), 4, "{rows}");
        assert!(rows.contains(DROPPED), "{rows}");
        assert!(
            rows.contains("results with another call's keys 0\n"),
            "{rows}"
        );
        assert!(!rows.contains("no return"), "{rows}");
    }
}

#[test]
fn behind_a_listener_that_accepts_no_connection_each_of_three_calls_ends_by_its_deadline() {
    let rows = played("stalled", &["20", "30", "0", "5", "100", "3"]);
    let dropped = format!("\t30\t{DROPPED}\n");
    assert_eq!(rows.matches(&dropped).count(), 3, "{rows}");
    assert_eq!(rows.matches(ON_TIME).count(), 3, "{rows}");
    assert!(!rows.contains("no return"), "{rows}");
}
