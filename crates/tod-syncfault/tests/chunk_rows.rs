use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_tod-syncfault");
const MASKS: [&str; 6] = ["sss", "lll", "lss", "sls", "ssl", "wss"];
const BATCHES: [&str; 4] = ["2", "3", "31", "2"];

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

fn chunk(verb: &str, paths: &[&Path], words: &[&str]) -> Command {
    let mut command = Command::new(EXE);
    command.args(["chunk", verb]).args(paths).args(words);
    command
}

fn judged(dir: &Path, cut: usize) -> Vec<String> {
    let (case, record) = (dir.join("case"), dir.join("record"));
    let made = chunk("case", &[&case], &[]).status();
    assert!(made.is_ok_and(|status| status.success()), "make the case");
    fs::write(&record, "").expect("empty the record");
    let served = chunk("serve", &[&case.join("world"), &record], &BATCHES)
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_SHADOW", case.join("shadow"))
        .env("SYNCFAULT_EVENTS", "1")
        .env("SYNCFAULT_CUT_EVENT", cut.to_string())
        .env("SYNCFAULT_KERNEL", "skip")
        .env("SYNCFAULT_NAMES", "journal")
        .output()
        .expect("run the service's loop");
    assert!(served.status.success(), "cut {cut}: {served:?}");
    let judge = |mask: &&str| {
        let image = dir.join("image");
        let built = chunk("image", &[&case, &image], &[mask]).status();
        assert!(built.is_ok_and(|status| status.success()), "build {mask}");
        let answer = chunk("judge", &[&image, &record], &[])
            .env("LD_PRELOAD", library())
            .env("SYNCFAULT_UNTRACKED", "skip")
            .output()
            .expect("run the judge");
        String::from_utf8_lossy(&answer.stdout).trim().to_owned()
    };
    MASKS.iter().map(judge).collect()
}

#[test]
fn the_service_keeps_each_accepted_arrival_and_finished_run_in_the_images_of_a_crash() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chunk-rows-kept");
    fs::create_dir_all(&dir).expect("make the test's directory");
    for cut in (300..=2_700).step_by(300) {
        for (mask, line) in MASKS.iter().zip(judged(&dir, cut)) {
            assert!(line.starts_with("OK\t"), "cut {cut}, image {mask}: {line}");
        }
    }
}

#[test]
fn the_rows_of_the_cuts_named_by_the_environment() {
    let (Ok(from), Ok(to)) = (std::env::var("CHUNK_FROM"), std::env::var("CHUNK_TO")) else {
        return;
    };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chunk-rows-named");
    fs::create_dir_all(&dir).expect("make the test's directory");
    let number = |text: String| text.parse::<usize>().expect("an event's number");
    let mut losses = 0;
    for cut in number(from)..=number(to) {
        for (mask, line) in MASKS.iter().zip(judged(&dir, cut)) {
            println!("{cut}\t{mask}\t{line}");
            losses += usize::from(!line.starts_with("OK\t"));
        }
    }
    assert_eq!(losses, 0, "rows with a loss");
}
