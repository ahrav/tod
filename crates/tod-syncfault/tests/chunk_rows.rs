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

fn tracked(mut command: Command, case: &Path) -> Command {
    command
        .env("LD_PRELOAD", library())
        .env("SYNCFAULT_SHADOW", case.join("shadow"))
        .env("SYNCFAULT_EVENTS", "1")
        .env("SYNCFAULT_KERNEL", "skip")
        .env("SYNCFAULT_NAMES", "journal");
    command
}

fn found(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(inner) = found(&path, name) {
                return Some(inner);
            }
        } else if entry.file_name().to_string_lossy() == name {
            return Some(path);
        }
    }
    None
}

/// A match means the log holds a frame, the chain covers every frame and the last frame is a commit.
fn ends_at_a_commit(log: &Path) -> bool {
    let read = Command::new(EXE).arg("frames").arg(log).output();
    let text = String::from_utf8_lossy(&read.expect("read the log's frames").stdout).into_owned();
    let Some(end) = text.lines().find(|line| line.starts_with("END\t")) else {
        return false;
    };
    let counts: Vec<u64> = end
        .split('\t')
        .filter_map(|field| field.split_once('=')?.1.parse().ok())
        .collect();
    matches!(counts.as_slice(), [frames, chain, commit] if *frames >= 1 && chain == frames && commit == frames)
}

fn a_producer_ends_ahead_of_its_sync(case: &Path, record: &Path, writes: usize) -> bool {
    let made = chunk("case", &[case], &[]).status();
    assert!(made.is_ok_and(|status| status.success()), "make the case");
    fs::write(record, "").expect("empty the record");
    let world = case.join("world");
    let served = tracked(chunk("serve", &[&world, record], &["2"]), case).output();
    let served = served.expect("run the service's loop");
    assert!(served.status.success(), "the first start: {served:?}");
    let produced = tracked(chunk("produce", &[&world, record], &["1"]), case)
        .env("CHUNK_FIRST", "100")
        .env("SYNCFAULT_CUT_LOG_WRITES", writes.to_string())
        .env("SYNCFAULT_CUT_LOG", "spool.db-wal")
        .status();
    assert!(produced.is_ok(), "run the producer");
    let answered = fs::read_to_string(record).is_ok_and(|text| text.contains("\tchunk-100\t"));
    let log = found(&world, "spool.db-wal");
    !answered && log.is_some_and(|log| ends_at_a_commit(&log))
}

#[test]
fn the_service_keeps_each_accepted_arrival_behind_a_producer_that_a_kill_ended_at_its_commits_sync()
{
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chunk-rows-dead-producer");
    fs::create_dir_all(&dir).expect("make the test's directory");
    let (case, record) = (dir.join("case"), dir.join("record"));
    let writes = (2..=24).step_by(2);
    let writes: Vec<usize> = writes
        .filter(|writes| a_producer_ends_ahead_of_its_sync(&case, &record, *writes))
        .collect();
    let [writes] = writes[..] else {
        panic!("the producer's commit ends ahead of its sync at {writes:?} writes");
    };
    for cut in (62..=158).step_by(4).chain((170..=410).step_by(40)) {
        assert!(a_producer_ends_ahead_of_its_sync(&case, &record, writes));
        let world = case.join("world");
        let served = tracked(chunk("serve", &[&world, &record], &["0", "3", "2"]), &case)
            .env("CHUNK_FIRST", "200")
            .env("SYNCFAULT_CUT_EVENT", cut.to_string())
            .output()
            .expect("run the later start");
        assert!(served.status.success(), "cut {cut}: {served:?}");
        for mask in MASKS {
            let (image, later) = (dir.join("image"), dir.join("record-later"));
            let built = chunk("image", &[&case, &image], &[mask]).status();
            assert!(built.is_ok_and(|status| status.success()), "build {mask}");
            fs::copy(&record, &later).expect("copy the record");
            let appended = chunk("serve", &[&image, &later], &["2"])
                .env("LD_PRELOAD", library())
                .env("SYNCFAULT_UNTRACKED", "skip")
                .env("CHUNK_FIRST", "300")
                .status();
            assert!(appended.is_ok(), "run the start behind the image");
            let answer = chunk("judge", &[&image, &later], &[])
                .env("LD_PRELOAD", library())
                .env("SYNCFAULT_UNTRACKED", "skip")
                .output()
                .expect("run the judge");
            let line = String::from_utf8_lossy(&answer.stdout).trim().to_owned();
            assert!(line.starts_with("OK\t"), "cut {cut}, image {mask}: {line}");
        }
    }
}

const TO_THE_THRESHOLD: [&str; 10] = ["30", "30", "30", "30", "30", "30", "30", "26", "30", "30"];

fn at_the_threshold(case: &Path, record: &Path) -> Command {
    let world = case.join("world");
    let mut command = tracked(chunk("serve", &[&world, record], &TO_THE_THRESHOLD), case);
    command
        .env("CHUNK_PRODUCER", "1")
        .env("CHUNK_KEYS", "6")
        .env("CHUNK_FRESH_FROM", "236")
        .env("CHUNK_READER", "8");
    command
}

fn fields(line: &str) -> Vec<&str> {
    line.split('\t').collect()
}

fn synced(event: &&Vec<&str>) -> bool {
    matches!(
        event.as_slice(),
        [_, _, "fsync" | "fdatasync", "spool.db-wal", ..]
    )
}

fn uncut(case: &Path, record: &Path, serve: fn(&Path, &Path) -> Command) -> String {
    let made = chunk("case", &[case], &[]).status();
    assert!(made.is_ok_and(|status| status.success()), "make the case");
    fs::write(record, "").expect("empty the record");
    let served = serve(case, record).output();
    let served = served.expect("run the service's loop");
    assert!(served.status.success(), "the uncut run: {served:?}");
    fs::read_to_string(case.join("shadow").join("events.log")).expect("a log")
}

fn recorded_events(record: &Path, prefix: &str) -> usize {
    fs::read_to_string(record)
        .expect("the record")
        .lines()
        .find_map(|line| line.strip_prefix(prefix)?.parse().ok())
        .expect("the record's line")
}

fn call_and_event(case: &Path, events: &[Vec<&str>], sync: usize) -> (usize, usize) {
    let nth = events[..=sync].iter().filter(synced).count();
    let syncs = fs::read_to_string(case.join("shadow").join("sync.log")).expect("a log");
    let call = syncs
        .lines()
        .map(fields)
        .filter(|line| line.get(3) == Some(&"spool.db-wal"))
        .nth(nth - 1)
        .and_then(|line| line[0].parse().ok());
    let event = events[sync][1].parse().expect("an event's number");
    (call.expect("the sync call's number"), event)
}

/// Returns the sync call number and the event number of the spool log's sync that starts the handle's first
/// threshold checkpoint in an uncut run.
fn threshold_checkpoint_sync(case: &Path, record: &Path) -> (usize, usize) {
    let events = uncut(case, record, at_the_threshold);
    let start = recorded_events(record, "B\t");
    let events: Vec<Vec<&str>> = events.lines().map(fields).collect();
    let copy = events.iter().position(|event| {
        let number = event[1].parse::<usize>().unwrap_or(0);
        number > start && event[2] == "pwrite" && event[3] == "spool.db"
    });
    let copy = copy.expect("the checkpoint's first copy");
    let sync = events[..copy].iter().rposition(|event| synced(&event));
    call_and_event(
        case,
        &events,
        sync.expect("the checkpoint's sync of the log"),
    )
}

const TO_THE_THIRD_BATCH: [&str; 3] = ["30", "30", "30"];

fn beside_a_producer_that_opens_again(case: &Path, record: &Path) -> Command {
    let world = case.join("world");
    let mut command = tracked(chunk("serve", &[&world, record], &TO_THE_THIRD_BATCH), case);
    command
        .env("CHUNK_PRODUCER", "1")
        .env("CHUNK_KEYS", "6")
        .env("CHUNK_FRESH_FROM", "60")
        .env("CHUNK_RETRY", "2");
    command
}

/// Returns the sync call number and the event number of the commit's sync of the third batch's first append in
/// an uncut run.
fn third_batch_commit_sync(case: &Path, record: &Path) -> (usize, usize) {
    let events = uncut(case, record, beside_a_producer_that_opens_again);
    let start = recorded_events(record, "N\t2\t");
    let events: Vec<Vec<&str>> = events.lines().map(fields).collect();
    let sync = events.iter().position(|event| {
        let number = event[1].parse::<usize>().unwrap_or(0);
        number > start && synced(&event)
    });
    call_and_event(case, &events, sync.expect("the append's sync of the log"))
}

/// With sync call `call` of the spool's log refused and its pages dropped, `each_image_reads_ok` cuts the run 40 to
/// 240 events behind `event` and asserts that the judge answers `OK` for every image.
fn each_image_reads_ok(
    dir: &Path,
    serve: fn(&Path, &Path) -> Command,
    (call, event): (usize, usize),
) {
    let (case, record) = (dir.join("case"), dir.join("record"));
    for cut in (event + 40..=event + 240).step_by(40) {
        let made = chunk("case", &[&case], &[]).status();
        assert!(made.is_ok_and(|status| status.success()), "make the case");
        fs::write(&record, "").expect("empty the record");
        let served = serve(&case, &record)
            .env("SYNCFAULT_FAIL", call.to_string())
            .env("SYNCFAULT_FAIL_FILE", "spool.db-wal")
            .env("SYNCFAULT_DATA", "drop")
            .env("SYNCFAULT_CUT_EVENT", cut.to_string())
            .output()
            .expect("run the service's loop");
        // A host that ends at an append's error exits with status 2.
        assert!(served.status.code().is_some(), "cut {cut}: {served:?}");
        for mask in MASKS {
            let image = dir.join("image");
            let built = chunk("image", &[&case, &image], &[mask]).status();
            assert!(built.is_ok_and(|status| status.success()), "build {mask}");
            let answer = chunk("judge", &[&image, &record], &[])
                .env("LD_PRELOAD", library())
                .env("SYNCFAULT_UNTRACKED", "skip")
                .output()
                .expect("run the judge");
            let line = String::from_utf8_lossy(&answer.stdout).trim().to_owned();
            assert!(
                line.starts_with("OK\t"),
                "sync call {call}, cut {cut}, image {mask}: {line}"
            );
        }
    }
}

#[test]
fn the_service_keeps_each_accepted_arrival_behind_a_refused_sync_of_the_spools_threshold_checkpoint()
 {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chunk-rows-threshold");
    fs::create_dir_all(&dir).expect("make the test's directory");
    let found = threshold_checkpoint_sync(&dir.join("case"), &dir.join("record"));
    each_image_reads_ok(&dir, at_the_threshold, found);
}

#[test]
fn the_service_keeps_each_accepted_arrival_behind_a_refused_commit_sync_and_a_producer_that_opens_again()
 {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chunk-rows-commit");
    fs::create_dir_all(&dir).expect("make the test's directory");
    let found = third_batch_commit_sync(&dir.join("case"), &dir.join("record"));
    each_image_reads_ok(&dir, beside_a_producer_that_opens_again, found);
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

const ADVISED: [&str; 4] = ["sss", "lll", "sws", "sms"];

fn store_log_syncs(case: &Path) -> Vec<usize> {
    let log = fs::read_to_string(case.join("shadow").join("sync.log")).expect("the sync log");
    let lines: Vec<Vec<&str>> = log.lines().map(fields).collect();
    let number = |line: &Vec<&str>| line[0].parse::<usize>().expect("a call's number");
    let last = lines.iter().rposition(|line| number(line) == 1);
    let own = &lines[last.expect("a process's first call")..];
    let named = own
        .iter()
        .filter(|line| line.get(3) == Some(&"store.db-wal"));
    named.map(number).collect()
}

fn serve_once(case: &Path, record: &Path, first: &str) -> Command {
    let mut command = tracked(
        chunk("serve", &[&case.join("world"), record], &["30"]),
        case,
    );
    command.env("CHUNK_FIRST", first);
    command
}

fn behind_a_refused_first_commit(
    dir: &Path,
    advice: &str,
    cut: usize,
) -> (Vec<String>, Vec<String>) {
    let (case, record) = (dir.join("case"), dir.join("record"));
    let made = chunk("case", &[&case], &[]).status();
    assert!(made.is_ok_and(|status| status.success()), "make the case");
    fs::write(&record, "").expect("empty the record");
    for first in ["0", "500"] {
        let served = serve_once(&case, &record, first).output();
        assert!(
            served.is_ok_and(|served| served.status.success()),
            "run {first}"
        );
    }
    let call = store_log_syncs(&case)[2];
    let made = chunk("case", &[&case], &[]).status();
    assert!(
        made.is_ok_and(|status| status.success()),
        "make the case again"
    );
    fs::write(&record, "").expect("empty the record");
    let served = serve_once(&case, &record, "0").output();
    assert!(
        served.is_ok_and(|served| served.status.success()),
        "the first process"
    );
    let refused = serve_once(&case, &record, "500")
        .env("SYNCFAULT_FAIL", call.to_string())
        .env("SYNCFAULT_FAIL_FILE", "store.db-wal")
        .env("SYNCFAULT_DATA", "drop")
        .env("SYNCFAULT_EXIT", "crash")
        .output()
        .expect("run the second process");
    assert!(refused.status.success(), "call {call}: {refused:?}");
    let synced = fs::read_to_string(case.join("shadow").join("sync.log")).expect("the sync log");
    let failed = |line: &str| fields(line)[3..] == ["store.db-wal", "-", "FAIL"];
    assert!(synced.lines().any(failed), "call {call}: no refused sync");
    let advised = case.join("shadow").join("advice.log");
    let before = fs::read_to_string(&advised)
        .unwrap_or_default()
        .lines()
        .count();
    let started = serve_once(&case, &record, "1000")
        .env("SYNCFAULT_ADVICE", advice)
        .env("SYNCFAULT_CUT_EVENT", cut.to_string())
        .output()
        .expect("run the third process");
    assert!(started.status.success(), "cut {cut}: {started:?}");
    let log = fs::read_to_string(&advised).expect("the advice log");
    let lines = log.lines().skip(before).map(str::to_owned).collect();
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
    (lines, ADVISED.iter().map(judge).collect())
}

#[test]
fn a_start_behind_a_refused_first_commit_reads_the_record_stores_log_as_the_device_holds_it() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chunk-rows-advised");
    fs::create_dir_all(&dir).expect("make the test's directory");
    for cut in (10..=24).step_by(2) {
        let (advice, judged) = behind_a_refused_first_commit(&dir, "evict", cut);
        let evicted = advice.iter().any(|line| {
            let line = fields(line);
            let pages = line.get(3).and_then(|pages| pages.parse::<usize>().ok());
            line[1..3] == ["store.db-wal", "evicted"] && pages.is_some_and(|pages| pages > 0)
        });
        assert!(evicted, "cut {cut}: {advice:?}");
        for (mask, line) in ADVISED.iter().zip(judged) {
            assert!(line.starts_with("OK\t"), "cut {cut}, image {mask}: {line}");
        }
    }
}

#[test]
fn a_start_behind_a_refused_first_commit_keeps_the_record_store_where_the_advice_evicts_no_page() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("chunk-rows-kept-pages");
    fs::create_dir_all(&dir).expect("make the test's directory");
    for cut in (10..=24).step_by(2) {
        let (advice, judged) = behind_a_refused_first_commit(&dir, "keep", cut);
        let kept = advice
            .iter()
            .any(|line| fields(line)[1..] == ["store.db-wal", "kept"]);
        let evicted = advice.iter().any(|line| fields(line).contains(&"evicted"));
        assert!(kept && !evicted, "cut {cut}: {advice:?}");
        for (mask, line) in ADVISED.iter().zip(judged) {
            assert!(line.starts_with("OK\t"), "cut {cut}, image {mask}: {line}");
        }
    }
}
