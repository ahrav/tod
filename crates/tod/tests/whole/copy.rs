use std::fs::{self, DirBuilder, Permissions};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::{Connection, OpenFlags};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::setup::source as source_id;
use tod::stores::RECORDS;
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::records::Key;
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{SqliteStore, system_clock};

use crate::feed::unix_ms;
use crate::number;

const TO: &str = "TOD_WHOLE_COPY_TO";
const ORDER: &str = "TOD_WHOLE_COPY_ORDER";
const PAUSES: &str = "TOD_WHOLE_COPY_PAUSES_MS";
const LOCK: &str = "TOD_WHOLE_COPY_LOCK";
const LOCK_WAIT_MS: &str = "TOD_WHOLE_COPY_LOCK_WAIT_MS";
const LOCK_STORES: &str = "TOD_WHOLE_COPY_LOCK_STORES";
const FIT: &str = "TOD_WHOLE_COPY_FIT";
const CHECK: &str = "TOD_WHOLE_CHECK";
const LOOP_PAUSE_MS: &str = "TOD_WHOLE_LOOP_PAUSE_MS";
const LOOP_HOLD: &str = "TOD_WHOLE_LOOP_HOLD";
const LOOP_STORES: &str = "TOD_WHOLE_LOOP_STORES";
const LOOP_STOP: &str = "soak.loops.stop";
const LOCK_MS: &str = "TOD_WHOLE_LOCK_MS";
const LOCK_STORE: &str = "TOD_WHOLE_LOCK_STORE";
const ENGINE_FILE: &str = ".db";
const STORES: &str = "records,blobs,spool";

fn data_of(root: &Path) -> PathBuf {
    let layout = Layout::new(root).expect("the root resolves");
    layout.data().to_path_buf()
}

/// `source` opens an engine file that another process may serve. The connection waits up to `wait` for a lock
/// and leaves the file's log in place when it closes.
fn source(path: &Path, wait: Duration) -> rusqlite::Result<Connection> {
    client(path, wait, true)
}

/// With `hold` false the connection runs the engine's close checkpoint, which removes the log and its index
/// when no other connection holds the file.
fn client(path: &Path, wait: Duration, hold: bool) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(path, flags)?;
    connection.busy_timeout(wait)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, hold)?;
    Ok(connection)
}

fn engine_files(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    names.sort();
    let is_log = |path: &PathBuf| {
        let name = path.to_string_lossy();
        name.ends_with("-wal") || name.ends_with("-shm") || name.ends_with("-journal")
    };
    let kept = names.into_iter().filter(|path| !is_log(path));
    kept.partition(|path| path.to_string_lossy().ends_with(ENGINE_FILE))
}

/// `online` copies the engine file behind `from` to `to` in one step of the engine's online backup, so the copy
/// holds the file as one read transaction sees it. `online` waits 10 ms before each retry and returns an error
/// if the step remains busy or locked after 500 retries.
fn online(from: &Connection, to: &Path) -> Result<(i32, u32), String> {
    let mut target = Connection::open(to).map_err(|error| format!("open the copy: {error}"))?;
    let backup = Backup::new(from, &mut target).map_err(|error| format!("begin: {error}"))?;
    let mut again = 0_u32;
    loop {
        match backup.step(-1).map_err(|error| format!("step: {error}"))? {
            StepResult::Done => break,
            _ if again < 500 => {
                again += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => return Err("the step stayed busy through 500 retries".to_owned()),
        }
    }
    Ok((backup.progress().pagecount, again))
}

fn private(path: &Path, like: &Path) {
    let mode = fs::metadata(like).map_or(0o600, |meta| meta.permissions().mode() & 0o777);
    fs::set_permissions(path, Permissions::from_mode(mode)).expect("the copy takes its mode");
}

pub fn backup(root: &Path) -> i32 {
    let to = PathBuf::from(std::env::var_os(TO).expect("the copy's root"));
    backup_to(root, &to)
}

fn backup_to(root: &Path, to: &Path) -> i32 {
    let order = std::env::var(ORDER).unwrap_or_else(|_| STORES.to_owned());
    let pauses = std::env::var(PAUSES).unwrap_or_default();
    let pauses: Vec<u64> = pauses.split(',').filter_map(|text| text.parse().ok()).collect();
    let wait = Duration::from_millis(number(LOCK_WAIT_MS).map_or(30_000, |millis| millis as u64));
    let (data, copy) = (data_of(root), data_of(to));
    let mut made = DirBuilder::new();
    made.recursive(true).mode(0o700);
    made.create(&copy).expect("the copy's data directory");
    let began = Instant::now();
    let records = data.join(RECORDS).join("store.db");
    let mut lock = None;
    if std::env::var_os(LOCK).is_some() {
        let held = source(&records, wait).and_then(|connection| {
            connection.execute_batch("BEGIN IMMEDIATE")?;
            Ok(connection)
        });
        let (waited, now) = (began.elapsed().as_millis(), unix_ms());
        match held {
            Ok(held) => {
                println!("lock records waited_ms={waited} unix_ms={now} taken=yes");
                lock = Some(held);
            }
            Err(error) => {
                println!("lock records waited_ms={waited} unix_ms={now} taken={error}");
                return 3;
            }
        }
    }
    let mut failed = 0;
    let through = number(LOCK_STORES).unwrap_or(usize::MAX);
    for (index, store) in order.split(',').enumerate() {
        let (from, into) = (data.join(store), copy.join(store));
        made.create(&into).expect("the store's directory in the copy");
        let (engine, rest) = engine_files(&from);
        for file in rest {
            let name = file.file_name().expect("a file's name");
            fs::copy(&file, into.join(name)).expect("a plain file copies");
        }
        for file in engine {
            let name = file.file_name().expect("a file's name");
            let target = into.join(name);
            let started = Instant::now();
            let copied = match source(&file, wait) {
                Ok(opened) => online(&opened, &target),
                Err(error) => Err(format!("open: {error}")),
            };
            let bytes = fs::metadata(&target).map_or(0, |meta| meta.len());
            if target.exists() {
                private(&target, &file);
            }
            failed += i32::from(copied.is_err());
            println!(
                "backup store={store} file={name:?} at_ms={} took_ms={} bytes={bytes} result={copied:?}",
                (started - began).as_millis(),
                started.elapsed().as_millis()
            );
        }
        if index + 1 == through {
            free(lock.take(), began);
        }
        std::thread::sleep(Duration::from_millis(pauses.get(index).copied().unwrap_or(0)));
    }
    free(lock, began);
    println!("backup order={order} took_ms={} failed={failed}", began.elapsed().as_millis());
    if failed == 0 && std::env::var_os(FIT).is_some() && !fits(&copy) {
        return 4;
    }
    i32::from(failed > 0)
}

fn free(lock: Option<Connection>, began: Instant) {
    if let Some(held) = lock {
        let freed = held.execute_batch("ROLLBACK");
        let (held_ms, now) = (began.elapsed().as_millis(), unix_ms());
        println!("lock records held_ms={held_ms} unix_ms={now} freed={freed:?}");
    }
}

fn fits(copy: &Path) -> bool {
    let store = SqliteStore::open(&copy.join(RECORDS), Arc::new(system_clock));
    let spool = IntakeSpool::open(&copy.join(SPOOL));
    let (Ok(store), Ok(spool)) = (store, spool) else {
        println!("fit opened=false");
        return false;
    };
    let cursor = match store.get(&Key::SourceCursor(source_id())) {
        Ok(Some(row)) => match row.record() {
            Record::SourceCursor(cursor) => Some(cursor.position),
            _ => None,
        },
        _ => None,
    };
    let ends = (spool.acked(&source_id()), spool.last(&source_id()));
    let fit = match (&ends, cursor) {
        ((Ok(acked), Ok(last)), Some(at)) => *acked <= at && at <= *last,
        ((Ok(_), Ok(_)), None) => true,
        _ => false,
    };
    println!("fit cursor={cursor:?} ends={ends:?} fits={fit}");
    fit
}

fn checked(file: &Path, pragma: &str) -> (String, usize) {
    checked_by(file, pragma, true)
}

fn checked_by(file: &Path, pragma: &str, hold: bool) -> (String, usize) {
    let lines = client(file, Duration::from_secs(30), hold).and_then(|connection| {
        let mut statement = connection.prepare(&format!("PRAGMA {pragma}"))?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()
    });
    match lines {
        Ok(lines) if lines == ["ok"] => ("ok".to_owned(), 0),
        Ok(lines) => (format!("{:?}", lines.first()), lines.len()),
        Err(error) => (format!("error: {error}"), 1),
    }
}

pub fn check(root: &Path) -> i32 {
    let form = std::env::var(CHECK).unwrap_or_else(|_| "integrity".to_owned());
    let pragma = if form == "quick" { "quick_check" } else { "integrity_check" };
    let data = data_of(root);
    let (began, mut refused) = (Instant::now(), 0);
    for store in STORES.split(',') {
        for file in engine_files(&data.join(store)).0 {
            let size = |path: PathBuf| fs::metadata(path).map_or(0, |meta| meta.len());
            let log = PathBuf::from(format!("{}-wal", file.display()));
            let (bytes, log_bytes) = (size(file.clone()), size(log));
            let started = Instant::now();
            let (result, faults) = checked(&file, pragma);
            refused += i32::from(faults > 0);
            println!(
                "check form={form} store={store} bytes={bytes} log_bytes={log_bytes} took_us={} faults={faults} result={result}",
                started.elapsed().as_micros()
            );
        }
    }
    println!("check form={form} took_us={} refused={refused}", began.elapsed().as_micros());
    i32::from(refused > 0)
}

/// `check_loop` runs `integrity_check` on each engine file in the stores listed by `TOD_WHOLE_LOOP_STORES`
/// until `soak.loops.stop` exists in `root`. Each pass resolves the data directory from `root`.
pub fn check_loop(root: &Path) -> i32 {
    let pause = Duration::from_millis(number(LOOP_PAUSE_MS).unwrap_or(0) as u64);
    let hold = std::env::var(LOOP_HOLD).map_or(true, |value| value != "0");
    let stores = std::env::var(LOOP_STORES).unwrap_or_else(|_| SPOOL.to_owned());
    let stop = root.join(LOOP_STOP);
    let (began, mut runs, mut faults, mut errors) = (Instant::now(), 0_u64, 0_u64, 0_u64);
    while !stop.exists() {
        let data = data_of(root);
        for store in stores.split(',') {
            for file in engine_files(&data.join(store)).0 {
                let (result, lines) = checked_by(&file, "integrity_check", hold);
                runs += 1;
                if lines == 0 {
                    continue;
                }
                let error = result.starts_with("error");
                errors += u64::from(error);
                faults += u64::from(!error);
                if faults + errors <= 40 {
                    println!("check-loop t_ms={} store={store} run={runs} result={result}", unix_ms());
                }
            }
        }
        std::thread::sleep(pause);
    }
    let took = began.elapsed().as_millis();
    println!("check-loop hold={hold} stores={stores} runs={runs} faults={faults} errors={errors} took_ms={took}");
    i32::from(faults > 0)
}

/// `backup_loop` calls `backup_to` with destinations `c0`, `c1`, … under `TOD_WHOLE_COPY_TO` until
/// `soak.loops.stop` exists in `root`. On status 0, `backup_loop` attempts to remove the copy and ignores
/// removal errors; otherwise, it keeps the copy.
pub fn backup_loop(root: &Path) -> i32 {
    let to = PathBuf::from(std::env::var_os(TO).expect("the copies' directory"));
    let pause = Duration::from_millis(number(LOOP_PAUSE_MS).unwrap_or(0) as u64);
    let stop = root.join(LOOP_STOP);
    let (began, mut runs, mut kept) = (Instant::now(), 0_u64, 0_u64);
    let mut by_status = [0_u64; 5];
    while !stop.exists() {
        let copy = to.join(format!("c{runs}"));
        let status = backup_to(root, &copy);
        runs += 1;
        by_status[usize::try_from(status).unwrap_or(1).min(4)] += 1;
        if status == 0 {
            let _ = fs::remove_dir_all(&copy);
        } else {
            kept += 1;
            println!("backup-loop t_ms={} run={runs} status={status} kept={}", unix_ms(), copy.display());
        }
        std::thread::sleep(pause);
    }
    let took = began.elapsed().as_millis();
    println!("backup-loop runs={runs} by_status={by_status:?} kept={kept} took_ms={took}");
    i32::from(kept > 0)
}

/// `lock` takes one store's write lock with `BEGIN IMMEDIATE` from a connection of its own process, keeps it
/// for `TOD_WHOLE_LOCK_MS` and releases it with `ROLLBACK`, so the store's rows stay as they were. The store is
/// the record store, or the one `TOD_WHOLE_LOCK_STORE` names (`records`, `blobs` or `spool`). `lock` targets
/// the first engine file that `engine_files` returns for that store's directory and waits up to 60 s for its
/// write lock. On success, `lock` prints request, grant, and release times in Unix milliseconds. Acquisition
/// failure reports a missing engine file or an error and returns 3; rollback failure reports an error in
/// place of the release time.
pub fn lock(root: &Path) -> i32 {
    let lasts = Duration::from_millis(number(LOCK_MS).unwrap_or(1_000) as u64);
    let store = std::env::var(LOCK_STORE).unwrap_or_else(|_| RECORDS.to_owned());
    let (engine, _) = engine_files(&data_of(root).join(&store));
    let Some(file) = engine.first() else {
        println!("lock store={store} no engine file");
        return 3;
    };
    let asked = unix_ms();
    let held = source(file, Duration::from_secs(60)).and_then(|connection| {
        connection.execute_batch("BEGIN IMMEDIATE")?;
        Ok(connection)
    });
    let granted = unix_ms();
    match held {
        Ok(held) => {
            std::thread::sleep(lasts);
            let released = held.execute_batch("ROLLBACK").map(|()| unix_ms());
            println!("lock asked_ms={asked} granted_ms={granted} released={released:?} store={store}");
            i32::from(released.is_err())
        }
        Err(error) => {
            println!("lock asked_ms={asked} refused_ms={granted} error={error} store={store}");
            3
        }
    }
}
