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
const ENGINE_FILE: &str = ".db";
const STORES: &str = "records,blobs,spool";

fn data_of(root: &Path) -> PathBuf {
    let layout = Layout::new(root).expect("the root resolves");
    layout.data().to_path_buf()
}

/// `source` opens an engine file that another process may serve. The connection waits up to `wait` for a lock
/// and leaves the file's log in place when it closes.
fn source(path: &Path, wait: Duration) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let connection = Connection::open_with_flags(path, flags)?;
    connection.busy_timeout(wait)?;
    connection.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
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
    let order = std::env::var(ORDER).unwrap_or_else(|_| STORES.to_owned());
    let pauses = std::env::var(PAUSES).unwrap_or_default();
    let pauses: Vec<u64> = pauses.split(',').filter_map(|text| text.parse().ok()).collect();
    let wait = Duration::from_millis(number(LOCK_WAIT_MS).map_or(30_000, |millis| millis as u64));
    let (data, copy) = (data_of(root), data_of(&to));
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
    let lines = source(file, Duration::from_secs(30)).and_then(|connection| {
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
