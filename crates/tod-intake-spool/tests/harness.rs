//! The rules of the kill harness and of the scratch module themselves: the seed reader fails a case on a value
//! that does not parse, the draws of a seed are the same in every process, so a recorded seed replays its
//! plan, a tally fails unless every planned site is checked, and a case's teardown removes by name alone.
#[path = "support/kill.rs"]
mod kill;
#[path = "support/scratch.rs"]
mod scratch;

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::process::{Command, Stdio};

use kill::{Draws, Tally};
use scratch::Scratch;

const TEST: &str = "a_seed_that_does_not_parse_fails_the_case";
const CHILD: &str = "TOD_HARNESS_SEED_CHILD";
/// A process with `CHILD` set exits with this status after it prints the seed, so an inherited `CHILD` fails the run.
const HELPER: i32 = 67;

/// The child reads the seed as a case does and prints it; the parent runs it once for each `TOD_SEED` text.
#[test]
fn a_seed_that_does_not_parse_fails_the_case() {
    if std::env::var_os(CHILD).is_some() {
        println!("seed {}", kill::seed());
        std::process::exit(HELPER);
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
        (output.status.code(), printed)
    };
    for (text, seed) in [
        (None, 0),
        (Some("0"), 0),
        (Some("7"), 7),
        (Some("4294967296"), 1 << 32),
        (Some("18446744073709551615"), u64::MAX),
    ] {
        let (status, printed) = run(text);
        assert!(
            status == Some(HELPER) && printed.contains(&format!("seed {seed}\n")),
            "TOD_SEED {text:?} reads as {seed} in the helper, which exits {HELPER}: {status:?} {printed}"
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
        let (status, printed) = run(Some(text));
        assert!(
            !matches!(status, Some(0 | HELPER)) && !printed.contains("seed "),
            "TOD_SEED {text:?} fails the case: {status:?} {printed}"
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
    let (mut counted, mut plain) = (Draws::new(11), Draws::new(11));
    for _ in 0..8 {
        let expected = usize::try_from(plain.within(0, usize::MAX as u64)).expect("fits");
        assert_eq!(
            counted.count(0, usize::MAX),
            expected,
            "a count over every usize is the draw over that range"
        );
    }
}

const INHERITED: &str = "an_inherited_role_fails_the_case";

/// A process acts on the kill harness's role only where `TOD_KILL_PARENT` names its parent process, which
/// `Child::start` sets.
#[test]
fn an_inherited_role_fails_the_case() {
    if kill::role().is_some() {
        kill::report("started");
        kill::block();
    }
    let case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "inherited-role");
    for marker in [None, Some("1")] {
        let mut command = Command::new(std::env::current_exe().expect("the test binary's path"));
        command
            .args([INHERITED, "--exact", "--nocapture", "--test-threads=1"])
            .env("TOD_KILL_ROLE", "child")
            .env("TOD_KILL_DIR", case.path())
            .env_remove("TOD_KILL_PARENT")
            .stdin(Stdio::null());
        if let Some(marker) = marker {
            command.env("TOD_KILL_PARENT", marker);
        }
        let output = command.output().expect("run the child");
        let printed = String::from_utf8_lossy(&output.stdout);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success()
                && !printed.contains("@tod-kill started")
                && format!("{printed}{errors}").contains("TOD_KILL_PARENT names another process"),
            "an inherited role with the marker {marker:?} fails before its work: {} {printed} {errors}",
            output.status
        );
    }
    case.remove();
}

#[test]
fn a_tally_fails_unless_every_planned_site_is_reached_killed_and_checked() {
    let tally = |planned, reached, killed, checked| Tally {
        planned,
        reached,
        killed,
        checked,
    };
    tally(3, 3, 3, 3).close();
    for short in [
        tally(0, 0, 0, 0),
        tally(3, 2, 2, 2),
        tally(3, 3, 2, 2),
        tally(3, 3, 3, 2),
        tally(2, 3, 3, 3),
    ] {
        assert!(
            catch_unwind(|| short.close()).is_err(),
            "the tally {short:?} fails its case"
        );
    }
}

#[test]
fn scratch_refuses_to_record_a_child_of_a_linked_directory() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "linked-parent");
    let empty = case.path().join("empty");
    let link = case.path().join("link");
    fs::create_dir(&empty).expect("make an empty directory inside the case");
    std::os::unix::fs::symlink("empty", &link).expect("link to the empty directory");
    let refused = catch_unwind(AssertUnwindSafe(|| case.file(link.join("unused"))));
    fs::remove_file(link).expect("unlink the fixture");
    fs::remove_dir(empty).expect("remove the empty directory");
    fs::remove_dir(case.path()).expect("remove the empty case");
    assert!(refused.is_err(), "registration must reject a linked parent");
}

#[test]
fn a_scratch_teardown_removes_by_name_and_fails_on_an_unrecorded_entry() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "unrecorded");
    let root = case.path().to_path_buf();
    for outside in [
        root.clone(),
        root.join(".."),
        root.join("inner/../../sibling"),
        root.with_file_name("sibling"),
    ] {
        let refused = catch_unwind(AssertUnwindSafe(|| case.file(outside.clone())));
        assert!(
            refused.is_err(),
            "the case records no path outside its directory: {}",
            outside.display()
        );
    }
    let inner = case.dir(root.join("inner"));
    fs::create_dir(&inner).expect("make a recorded directory");
    let recorded = case.file(inner.join("recorded"));
    fs::write(&recorded, b"recorded").expect("write a recorded file");
    let stray = root.join("stray");
    fs::write(&stray, b"stray").expect("write a file the case did not record");
    let torn = catch_unwind(AssertUnwindSafe(|| case.remove()));
    assert!(
        torn.is_err(),
        "the teardown fails on an entry the case did not record"
    );
    assert!(
        !inner.exists() && stray.is_file() && root.is_dir(),
        "the teardown removed the recorded entries by name and walked no directory"
    );
    fs::remove_file(&stray).expect("remove the stray file by name");
    fs::remove_dir(&root).expect("remove the case's directory by name");
}
