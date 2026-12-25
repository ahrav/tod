use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Case, shell, timed_plain};

const CHILD_DB: &str = "TOD_FAIL_CHILD";
const NAME: &str = "failed_commit::a_commit_whose_sync_fails_is_read_behind_a_shorter_generation";

fn life(db: &Path, arm: &str) -> rusqlite::Result<String> {
    let engine = rusqlite::Connection::open(db)?;
    engine.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA wal_autocheckpoint = 0; \
         CREATE TABLE made(id INTEGER PRIMARY KEY, life INTEGER, body BLOB);",
    )?;
    let mut next = 0_i64;
    let mut commit = |life: i64, rows: i64| -> rusqlite::Result<()> {
        engine.execute_batch("BEGIN IMMEDIATE")?;
        for _ in 0..rows {
            next += 1;
            let insert = "INSERT INTO made(id, life, body) VALUES (?1, ?2, randomblob(1500))";
            engine.execute(insert, (next, life))?;
        }
        engine.execute_batch("COMMIT")
    };
    let pass = || {
        engine.query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
            let (busy, log, copied): (i64, i64, i64) = (row.get(0)?, row.get(1)?, row.get(2)?);
            Ok(format!("busy={busy} log={log} copied={copied}"))
        })
    };
    for _ in 0..40 {
        commit(0, 4)?;
    }
    let first = pass()?;
    for _ in 0..60 {
        commit(1, 4)?;
    }
    if arm == "dry" {
        std::mem::forget(engine);
        return Ok(format!(
            "the first pass: {first}; ended ahead of the marked commit"
        ));
    }
    engine.execute_batch("BEGIN IMMEDIATE")?;
    for id in 1_000..1_012 {
        let insert = "INSERT INTO made(id, life, body) VALUES (?1, 99, randomblob(1500))";
        engine.execute(insert, [id])?;
    }
    engine.execute(
        "UPDATE made SET body = randomblob(1500) WHERE id IN (3, 50, 120, 200, 300)",
        [],
    )?;
    let marked = engine.execute_batch("COMMIT");
    let open = !engine.is_autocommit();
    let undone = open.then(|| engine.execute_batch("ROLLBACK"));
    let second = pass();
    let mut later = Vec::new();
    for _ in 0..5 {
        later.push(commit(2, 2).is_ok());
    }
    std::mem::forget(engine);
    Ok(format!(
        "the first pass: {first}; the marked commit: {marked:?}; a transaction stood open behind it: \
         {open}, rolled back: {undone:?}; the second pass: {second:?}; the five commits behind it: \
         {later:?}"
    ))
}

fn traced(dir: &Path, arm: &str, when: Option<usize>) -> (PathBuf, String, usize) {
    let exe = std::env::current_exe().expect("the test binary's path");
    fs::create_dir_all(dir).expect("the arm's directory");
    let (db, log, trace) = (
        dir.join("made.db"),
        dir.join("made.db-wal"),
        dir.join("trace"),
    );
    File::create(&log).expect("an empty log");
    let mut command = Command::new("strace");
    command.args(["-f", "-qq", "-o"]).arg(&trace);
    command
        .args(["-e", "trace=fsync,fdatasync", "-P"])
        .arg(&log);
    if let Some(when) = when {
        let fault = format!("inject=fsync,fdatasync:error=EIO:when={when}");
        command.arg("-e").arg(fault);
    }
    command.arg(exe);
    command.args(["--exact", NAME, "--nocapture", "--test-threads=1"]);
    command.env(CHILD_DB, &db).env("TOD_FAIL_ARM", arm);
    let ran = command.output().expect("the tracer runs");
    let out = String::from_utf8_lossy(&ran.stdout);
    let said: Vec<&str> = out
        .lines()
        .filter(|line| line.contains("the child"))
        .collect();
    let text = fs::read_to_string(&trace).unwrap_or_default();
    let syncs = text.lines().filter(|line| line.contains("sync(")).count();
    let failed = text.lines().filter(|line| line.contains("EIO")).count();
    let told = format!(
        "status={:?} {said:?}; syncs of the log traced: {syncs}, answered EIO: {failed}",
        ran.status.code()
    );
    (db, told, syncs)
}

fn opened(db: &Path, scratch: &Path) -> String {
    let copy = scratch.join("made.db");
    let mut laid = fs::create_dir_all(scratch).is_ok();
    for end in ["", "-wal", "-shm"] {
        let (source, target) = (db.display(), copy.display());
        laid = laid && shell(&format!("cp --reflink=auto {source}{end} {target}{end}"));
    }
    let read = || -> rusqlite::Result<String> {
        let engine = rusqlite::Connection::open(&copy)?;
        let check: String = engine.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
        let mut query =
            engine.prepare("SELECT life, count(*) FROM made GROUP BY life ORDER BY life")?;
        let rows = query.query_map([], |row| {
            let (life, count): (i64, i64) = (row.get(0)?, row.get(1)?);
            Ok(format!("life {life}: {count}"))
        })?;
        let rows: Vec<String> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(format!("integrity_check={check}; rows by life: {rows:?}"))
    };
    let told = read().unwrap_or_else(|error| format!("the engine's read ended: {error}"));
    format!("laid={laid}; {told}")
}

#[test]
fn a_commit_whose_sync_fails_is_read_behind_a_shorter_generation() {
    let label = "failed-commit";
    if let Some(db) = std::env::var_os(CHILD_DB) {
        let arm = std::env::var("TOD_FAIL_ARM").unwrap_or_default();
        println!("{label}: the child: {:?}", life(Path::new(&db), &arm));
        std::process::exit(0);
    }
    if std::env::var_os("TOD_FAIL_WALK").is_none() {
        return;
    }
    let case = Case::new("failed-commit");
    let root = case.root();
    let (_, dry, syncs) = traced(&root.join("dry"), "dry", None);
    println!("{label}: the dry life: {dry}");
    let arms = [("whole", None), ("failed", Some(syncs + 1))];
    for (arm, when) in arms {
        let (db, told, _) = traced(&root.join(arm), arm, when);
        let pair = timed_plain(&db, root);
        println!("{label}: arm {arm}: {told}");
        println!(
            "{label}: arm {arm}: the pair as the life left it: {}",
            pair.line()
        );
        let engine = opened(&db, &root.join(format!("{arm}-opened")));
        println!("{label}: arm {arm}: a copy of the pair opened by the engine: {engine}");
    }
    case.finish();
}
