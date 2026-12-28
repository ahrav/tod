use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use super::cut_rows::{NAMES, copied, said};
use super::{Case, Side, build, built_read, data, free_port, memory_of, up_over};

const CHILD: &str = "TOD_FOURTH_CHILD";
const NAME: &str =
    "fourth_read::the_built_read_is_counted_timed_and_weighed_over_made_logs_of_new_rows";
const NOTE: i64 = 11;

fn key(nth: u64, length: usize) -> Vec<u8> {
    let bytes = nth.to_be_bytes();
    let mut key = vec![0; length.saturating_sub(8)];
    key.extend(&bytes[8 - length.min(8)..]);
    key
}

fn laid(base: &Path, dir: &Path, rows: u64, length: usize, each: u64) -> rusqlite::Result<u64> {
    let (live, to) = (dir.join("live"), dir.join("laid"));
    assert!(copied(base, &live), "the base store is copied");
    let engine = rusqlite::Connection::open(live.join(NAMES[0]))?;
    engine.execute_batch("PRAGMA wal_autocheckpoint = 0")?;
    let pass = "PRAGMA wal_checkpoint(TRUNCATE)";
    let busy: i64 = engine.query_row(pass, [], |row| row.get(0))?;
    assert_eq!(busy, 0, "the checkpoint ahead of the rows ran");
    let insert = "INSERT INTO record (kind, key, version, body) VALUES (?1, ?2, 1, x'00')";
    let mut nth = 0;
    while nth < rows {
        engine.execute_batch("BEGIN IMMEDIATE")?;
        {
            let mut put = engine.prepare_cached(insert)?;
            for _ in 0..each.min(rows - nth) {
                nth += 1;
                put.execute((NOTE, key(nth, length)))?;
            }
        }
        engine.execute_batch("COMMIT")?;
    }
    assert!(
        copied(&live, &to),
        "the pair with the rows in its log is copied"
    );
    let log = fs::metadata(to.join(NAMES[1])).map_or(0, |found| found.len());
    Ok(log.saturating_sub(32) / 4_120)
}

fn child(main: &Path) -> String {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command.args(["--exact", NAME, "--nocapture", "--test-threads=1"]);
    command.env(CHILD, main).env("TOD_SCRATCH_ROWS", "1");
    let ran = command.output().expect("the child runs");
    let (out, err) = (
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr),
    );
    let mut lines: Vec<&str> = out
        .lines()
        .filter(|line| line.contains("the child"))
        .collect();
    lines.extend(err.lines().filter(|line| line.contains("scratch-time:")));
    let shown = main
        .parent()
        .map_or_else(String::new, |dir| dir.display().to_string());
    lines.join(" | ").replace(&shown, "<pair>")
}

fn started(label: &str, what: &str, root: &Path, side: &Side, from: &Path, base: &Path) {
    let store = data(root).join("records");
    let laid = copied(from, &store);
    let said = side.text("err").len();
    let up = up_over(root, side);
    let memory = up
        .tried
        .process
        .as_ref()
        .map(|process| memory_of(process.id()));
    let err = side.text("err");
    let lines: Vec<&str> = err.get(said..).unwrap_or("").lines().collect();
    let rows: Vec<&&str> = lines
        .iter()
        .filter(|line| line.contains("scratch-time:"))
        .collect();
    let shown = root.display().to_string();
    println!(
        "{label}: {what}: laid={laid}; the start: came={} up_ms={:?} end_ms={:?} code={:?}; memory at its first \
         line: {memory:?}; its lines: {}",
        up.came,
        up.tried.up,
        up.tried.end,
        up.tried.code,
        format!("{rows:?} {:?}", up.tried.err).replace(&shown, "<root>")
    );
    up.tried.stop();
    assert!(
        copied(base, &store),
        "{label}: the root's own store is laid back"
    );
}

fn other_id(main: &Path) -> bool {
    let file = File::options().write(true).open(main);
    file.is_ok_and(|file| {
        file.write_all_at(&0x1234_5678_u32.to_be_bytes(), 68)
            .is_ok()
    })
}

fn newer(dir: &Path) -> rusqlite::Result<bool> {
    let (live, laid, to) = (dir.join("live"), dir.join("laid"), dir.join("newer"));
    let engine = rusqlite::Connection::open(live.join(NAMES[0]))?;
    let update = "UPDATE record SET version = 2 WHERE kind = ?1 AND key = ?2";
    let changed = engine.execute(update, (NOTE, key(1, 16)))?;
    let busy: i64 = engine.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    drop(engine);
    let laid = copied(&laid, &to) && fs::copy(live.join(NAMES[0]), to.join(NAMES[0])).is_ok();
    Ok(changed == 1 && busy == 0 && laid)
}

fn short(dir: &Path) -> bool {
    let (laid, to) = (dir.join("laid"), dir.join("short"));
    let cut = || -> std::io::Result<()> {
        let file = File::options().write(true).open(to.join(NAMES[0]))?;
        let pages = file.metadata()?.len() / 4_096;
        file.set_len(pages / 2 * 4_096)
    };
    copied(&laid, &to) && cut().is_ok()
}

#[test]
fn the_built_read_is_counted_timed_and_weighed_over_made_logs_of_new_rows() {
    let label = "fourth";
    if let Some(main) = std::env::var_os(CHILD).map(PathBuf::from) {
        let (ahead, from) = (memory_of(std::process::id()), Instant::now());
        let answer = built_read(&main);
        println!(
            "{label}: the child: answer={answer:?} in {} us; memory ahead: {ahead}; behind: {}",
            from.elapsed().as_micros(),
            memory_of(std::process::id())
        );
        std::process::exit(0);
    }
    if std::env::var_os("TOD_FOURTH_WALK").is_none() {
        return;
    }
    let (case, held) = (Case::new("fourth-root"), Case::new("fourth-side"));
    let root = case.root();
    let mut side = Side::new(held.root(), root);
    side.port = free_port();
    let side = side;
    build(root, &side);
    let base = held.root().join("fourth-base");
    assert!(
        copied(&data(root).join("records"), &base),
        "{label}: the store is copied"
    );
    started(
        label,
        "the root as the first start left it (control)",
        root,
        &side,
        &base,
        &base,
    );
    let spec = std::env::var("TOD_FOURTH_ROWS").unwrap_or_default();
    for (nth, one) in spec.split(',').filter(|one| !one.is_empty()).enumerate() {
        let parts: Vec<u64> = one
            .split(':')
            .filter_map(|part| part.parse().ok())
            .collect();
        let [rows, length, each] = parts[..] else {
            println!("{label}: laying {nth}: {one}: not rows:key:each");
            continue;
        };
        let dir = held.root().join(format!("laying-{nth}"));
        let length = usize::try_from(length).unwrap_or(16);
        let made = Instant::now();
        let frames = laid(&base, &dir, rows, length, each);
        let what = format!(
            "laying {nth}: {rows} new rows with keys of {length} bytes, {each} a commit: log frames \
             {frames:?}, made in {} ms",
            made.elapsed().as_millis()
        );
        let main = dir.join("laid").join(NAMES[0]);
        for turn in 0..2 {
            println!("{label}: {what}: read {turn} by a child: {}", child(&main));
        }
        if std::env::var_os("TOD_FOURTH_NO_START").is_none() {
            started(label, &what, root, &side, &dir.join("laid"), &base);
        }
        let _ = fs::remove_dir_all(&dir);
    }
    if std::env::var_os("TOD_FOURTH_OTHER_ID").is_some() {
        let dir = held.root().join("other-id");
        let frames = laid(&base, &dir, 2_000, 16, 500);
        let made = (newer(&dir), short(&dir));
        println!(
            "{label}: other id: log frames {frames:?}; the newer and the short laying made: {made:?}"
        );
        for name in ["laid", "newer", "short"] {
            let pair = dir.join(name);
            let main = pair.join(NAMES[0]);
            let ahead = said(&main);
            started(
                label,
                &format!("other id: {name}, the store's own id"),
                root,
                &side,
                &pair,
                &base,
            );
            let wrote = other_id(&main);
            println!(
                "{label}: other id: the pair {name}: the built read with the store's own id: {ahead}; with \
                 the id 0x12345678 (written={wrote}): {}",
                said(&main)
            );
            started(
                label,
                &format!("other id: {name}, the id 0x12345678"),
                root,
                &side,
                &pair,
                &base,
            );
        }
    }
    case.finish();
    held.finish();
}
