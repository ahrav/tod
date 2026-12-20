use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const BOUND: u64 = tod::serve::setup::STALE_AFTER_MS / 4;
const STEP: u64 = 1_000;
const START: u64 = 1_700_000_000_000;
const BACK: u64 = START - 3_600_000;
/// `chunk quiet` exits abruptly when the host clock reads `ABRUPT`.
const ABRUPT: u64 = 0;

fn library() -> PathBuf {
    let profile = Path::new(EXE).parent().expect("the binary's directory");
    let name = "libtod_syncfault.so";
    let mut found = vec![profile.join(name), profile.join("deps").join(name)];
    let units = fs::read_dir(profile.join("build/tod-syncfault"));
    let units = units.into_iter().flatten().flatten();
    found.extend(units.map(|unit| unit.path().join("out").join(name)));
    let modified = |path: &PathBuf| fs::metadata(path).and_then(|data| data.modified()).ok();
    let dated = found
        .into_iter()
        .filter_map(|path| Some((modified(&path)?, path)));
    let (_, newest) = dated
        .max()
        .expect("the harness's library in the target directory");
    newest
}

fn chunk(verb: &str, paths: &[&Path], words: &[String]) -> Command {
    let mut command = Command::new(EXE);
    command.args(["chunk", verb]).args(paths).args(words);
    command
}

fn case(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    fs::create_dir_all(&dir).expect("make the test's directory");
    let made = chunk("case", &[&dir.join("case")], &[]).status();
    assert!(made.is_ok_and(|status| status.success()), "make the case");
    dir
}

struct Pass {
    host: u64,
    checked: u64,
    syncs: usize,
}

fn passes(dir: &Path, host: &[u64]) -> Vec<Pass> {
    let case = dir.join("case");
    let words: Vec<String> = host.iter().map(u64::to_string).collect();
    let ran = chunk("quiet", &[&case.join("world")], &words)
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_SHADOW", case.join("shadow"))
        .env("SYNCFAULT_EVENTS", "1")
        .env("SYNCFAULT_KERNEL", "skip")
        .env("SYNCFAULT_NAMES", "journal")
        .output()
        .expect("run the quiet passes");
    assert!(ran.status.success(), "the quiet passes: {ran:?}");
    let text = String::from_utf8_lossy(&ran.stdout).into_owned();
    let number = |text: &str| text.parse::<u64>().expect("a number of a pass");
    let mut found = Vec::new();
    for line in text.lines() {
        println!("{line}");
        let fields: Vec<&str> = line.split('\t').collect();
        let ["P", host, checked, syncs, idle] = fields.as_slice() else {
            panic!("a line of a pass: {line}");
        };
        assert_eq!(*idle, "true", "a pass with no arrival is idle: {line}");
        found.push(Pass {
            host: number(host),
            checked: number(checked),
            syncs: syncs.parse().expect("a count of sync calls"),
        });
    }
    let stepped = host.iter().filter(|time| **time != ABRUPT).count();
    assert_eq!(found.len(), stepped, "one line for each pass");
    found
}

/// The power-cut image contains only synced bytes, so its cursor records the durable check time.
fn behind_a_power_cut(dir: &Path) -> u64 {
    let (case, image) = (dir.join("case"), dir.join("image"));
    let built = chunk("image", &[&case, &image], &["sss".to_owned()]).status();
    assert!(
        built.is_ok_and(|status| status.success()),
        "build the image"
    );
    let read = chunk("checked", &[&image], &[])
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_UNTRACKED", "skip")
        .output()
        .expect("read the image");
    let text = String::from_utf8_lossy(&read.stdout).into_owned();
    let line = text.lines().find_map(|line| line.strip_prefix("C\t"));
    let line = line.unwrap_or_else(|| panic!("the image's check time: {read:?}"));
    println!("C\t{line}");
    line.parse().expect("a check time")
}

fn rising(from: u64, count: u64) -> Vec<u64> {
    (0..count).map(|nth| from + nth * STEP).collect()
}

#[test]
fn a_power_cut_behind_quiet_passes_keeps_a_check_time_inside_the_bound_and_one_pass() {
    for count in [1, 2, 5, 16, 17, 31, 46] {
        let dir = case(&format!("quiet-checks-cut-{count}"));
        let mut host = rising(START, count);
        host.push(ABRUPT);
        let ran = passes(&dir, &host);
        let last = ran.last().expect("a pass");
        assert_eq!(last.checked, last.host, "{count} passes: the last check");
        let kept = behind_a_power_cut(&dir);
        println!("CUT\t{count}\t{}\t{}", last.checked - kept, last.syncs);
        assert!(
            kept <= last.checked && last.checked - kept <= BOUND + STEP,
            "{count} passes: the image holds {kept} behind {}",
            last.checked
        );
    }
}

#[test]
fn the_first_quiet_pass_behind_a_start_stands_in_the_image_of_a_power_cut() {
    let dir = case("quiet-checks-start");
    passes(&dir, &rising(START, 6));
    let later = START + 6 * STEP;
    let second = passes(&dir, &[later, ABRUPT]);
    assert_eq!(second[0].checked, later, "the second start's check");
    assert_eq!(behind_a_power_cut(&dir), later);
}

#[test]
fn a_start_behind_an_abrupt_end_syncs_the_check_times_that_the_ended_process_stored() {
    let dir = case("quiet-checks-abrupt");
    let mut host = rising(START, 6);
    host.push(ABRUPT);
    let ran = passes(&dir, &host);
    let last = ran.last().expect("a pass").checked;
    assert_eq!(last, START + 5 * STEP);
    let kept = behind_a_power_cut(&dir);
    println!("CUT\tabrupt\t{}", last - kept);
    assert!(
        kept <= last && last - kept <= BOUND + STEP,
        "the image holds {kept}"
    );
    passes(&dir, &[]);
    assert_eq!(
        behind_a_power_cut(&dir),
        last,
        "behind the next start's open"
    );
}

#[test]
fn a_host_clock_that_steps_back_in_one_process_keeps_the_check_time_inside_the_bound() {
    for ahead in [0, 3, 12] {
        let dir = case(&format!("quiet-checks-back-{ahead}"));
        let mut host = rising(START, 6);
        host.extend(std::iter::repeat_n(BACK, 40));
        host.extend(rising(START + 6 * STEP, ahead));
        host.push(ABRUPT);
        let ran = passes(&dir, &host);
        for pass in &ran[6..46] {
            assert_eq!(pass.checked, START + 5 * STEP, "the store's time stands");
        }
        let last = ran.last().expect("a pass");
        let kept = behind_a_power_cut(&dir);
        println!("CUT\tback-{ahead}\t{}\t{}", last.checked - kept, last.syncs);
        assert!(
            kept <= last.checked && last.checked - kept <= BOUND + STEP,
            "the image holds {kept} behind {}",
            last.checked
        );
    }
}

#[test]
fn a_host_clock_that_steps_back_across_a_start_keeps_the_last_check_time() {
    let dir = case("quiet-checks-back-start");
    passes(&dir, &rising(START, 6));
    let stood = START + 5 * STEP;
    let mut host = vec![BACK; 20];
    host.push(ABRUPT);
    let later = passes(&dir, &host);
    for pass in &later {
        assert_eq!(pass.checked, stood, "the store's time stands at its mark");
    }
    assert_eq!(behind_a_power_cut(&dir), stood);
}
