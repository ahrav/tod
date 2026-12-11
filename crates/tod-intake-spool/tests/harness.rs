//! The kill harness's own rules: the seed reader fails a case on a value that does not parse, and the draws
//! of a seed are the same in every process, so a recorded seed replays its plan.
#[path = "support/kill.rs"]
mod kill;

use std::process::{Command, Stdio};

use kill::Draws;

const TEST: &str = "a_seed_that_does_not_parse_fails_the_case";
const CHILD: &str = "TOD_HARNESS_SEED_CHILD";

/// The child reads the seed as a case does and prints it; the parent runs it once for each `TOD_SEED` text.
#[test]
fn a_seed_that_does_not_parse_fails_the_case() {
    if std::env::var_os(CHILD).is_some() {
        println!("seed {}", kill::seed());
        return;
    }
    let run = |text: Option<&str>| {
        let mut command = Command::new(std::env::current_exe().expect("the test binary's path"));
        command
            .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env_remove("TOD_SEED")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if let Some(text) = text {
            command.env("TOD_SEED", text);
        }
        let output = command.output().expect("run the child");
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        (output.status.success(), printed)
    };
    for (text, seed) in [
        (None, 0),
        (Some("0"), 0),
        (Some("7"), 7),
        (Some("4294967296"), 1 << 32),
        (Some("18446744073709551615"), u64::MAX),
    ] {
        let (passed, printed) = run(text);
        assert!(
            passed && printed.contains(&format!("seed {seed}\n")),
            "TOD_SEED {text:?} reads as {seed}: {printed}"
        );
    }
    for text in [
        "",
        " 7",
        "7 ",
        "-1",
        "0x10",
        "1e3",
        "seven",
        "18446744073709551616",
    ] {
        let (passed, printed) = run(Some(text));
        assert!(
            !passed && !printed.contains("seed "),
            "TOD_SEED {text:?} fails the case: {printed}"
        );
    }
}

#[test]
fn a_seeds_draws_are_pinned() {
    let first = |seed| {
        let mut draws = Draws::new(seed);
        [draws.next(), draws.next(), draws.next()]
    };
    assert_eq!(
        first(0),
        [
            0xE220_A839_7B1D_CDAF,
            0x6E78_9E6A_A1B9_65F4,
            0x06C4_5D18_8009_454F
        ],
        "SplitMix64 from 0"
    );
    assert_eq!(
        first(1_234_567),
        [
            0x599E_D017_FB08_FC85,
            0x2C73_F084_5854_0FA5,
            0x883E_BCE5_A3F2_7C77
        ],
        "SplitMix64 from 1234567"
    );
    assert_eq!(
        first(u64::MAX),
        [
            0xE4D9_7177_1B65_2C20,
            0xE99F_F867_DBF6_82C9,
            0x382F_F84C_B272_81E9
        ],
        "SplitMix64 from u64::MAX"
    );
}

#[test]
fn a_draw_covers_its_range_with_both_ends() {
    let mut draws = Draws::new(67);
    for (low, high) in [(0, 0), (5, 5), (u64::MAX, u64::MAX)] {
        assert_eq!(draws.within(low, high), low, "a range of one value");
    }
    for (low, high) in [(0, 1), (3, 6), (u64::MAX - 2, u64::MAX)] {
        let seen: Vec<u64> = (0..256).map(|_| draws.within(low, high)).collect();
        assert!(
            (low..=high).all(|value| seen.contains(&value)),
            "256 draws reach every value from {low} to {high}"
        );
        assert!(
            seen.iter().all(|value| (low..=high).contains(value)),
            "every draw stands from {low} to {high}"
        );
    }
    let (mut ranged, mut plain) = (Draws::new(9), Draws::new(9));
    for _ in 0..8 {
        assert_eq!(
            ranged.within(0, u64::MAX),
            plain.next(),
            "a draw over the full range is the next value itself"
        );
    }
    assert_eq!(draws.count(4, 4), 4, "a count of one value");
}
