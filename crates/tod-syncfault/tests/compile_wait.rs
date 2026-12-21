//! The probe measures how another connection's exclusive lock affects preparation time for two successive
//! statements.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode};

type Seen = Arc<Mutex<Vec<i32>>>;

const WAIT: Duration = Duration::from_secs(5);

fn poll(connection: &mut Connection, wait: Duration, seen: Seen) {
    let mut began = Instant::now();
    let handler = move |count| {
        if count == 0 {
            began = Instant::now();
        }
        let waiting = began.elapsed() < wait;
        seen.lock().expect("the record's lock").push(count);
        if waiting {
            std::thread::sleep(Duration::from_millis(1));
        }
        waiting
    };
    connection
        .busy_handler(Some(handler))
        .expect("install the handler");
}

fn made(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).expect("make the directory");
    let path = dir.join("probe.db");
    let first = Connection::open(&path).expect("make the file");
    let mode: String = first
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .expect("set the journal mode");
    assert_eq!(mode, "wal");
    first
        .execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
        .expect("make a table");
    path
}

fn holder(path: &Path) -> Connection {
    let held = Connection::open(path).expect("open the holder");
    held.execute_batch("PRAGMA locking_mode = EXCLUSIVE")
        .expect("set the locking mode");
    let rows: i64 = held
        .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
        .expect("read in the exclusive mode");
    assert_eq!(rows, 1);
    held
}

struct Row {
    first: rusqlite::Result<()>,
    first_ms: u128,
    second: rusqlite::Result<()>,
    second_ms: u128,
    counts: Vec<i32>,
}

fn row(name: &str, own: bool, hold: Duration) -> Row {
    let dir = std::env::temp_dir().join(format!("tod-compile-wait-{}-{name}", std::process::id()));
    let path = made(&dir);
    let held = holder(&path);
    let seen = Seen::default();
    let mut waiter = Connection::open(&path).expect("open the waiter");
    if own {
        poll(&mut waiter, WAIT, Arc::clone(&seen));
    } else {
        waiter.busy_timeout(WAIT).expect("set the busy timeout");
    }
    let release = std::thread::spawn(move || {
        std::thread::sleep(hold);
        drop(held);
    });
    let began = Instant::now();
    let first = waiter.prepare("SELECT x FROM t").map(drop);
    let first_ms = began.elapsed().as_millis();
    let again = Instant::now();
    let second = waiter.prepare("SELECT x FROM t WHERE x = 1").map(drop);
    let second_ms = again.elapsed().as_millis();
    release.join().expect("the holder's thread");
    drop(waiter);
    std::fs::remove_dir_all(&dir).expect("remove the directory");
    let counts = seen.lock().expect("the record's lock").clone();
    let zeros = counts.iter().filter(|count| **count == 0).count();
    println!(
        "ROW|{name}|own={own}|hold={}|first={first:?}|first_ms={first_ms}|second={second:?}|second_ms={second_ms}|\
         calls={}|counts of 0={zeros}|greatest count={:?}",
        hold.as_millis(),
        counts.len(),
        counts.iter().max(),
    );
    Row {
        first,
        first_ms,
        second,
        second_ms,
        counts,
    }
}

fn busy(answer: &rusqlite::Result<()>) -> bool {
    matches!(answer, Err(error) if error.sqlite_error_code() == Some(ErrorCode::DatabaseBusy))
}

#[test]
#[ignore = "takes about 22 s: prints the rows of a compile beside a holder in the exclusive locking mode, under the engine's busy timeout and under a handler that reads the engine's count"]
fn a_compile_waits_for_an_exclusive_holder_and_each_compile_starts_its_count_at_0() {
    for own in [false, true] {
        for hold in [150, 1_500] {
            let name = format!("{own}-{hold}");
            let waited = row(&name, own, Duration::from_millis(hold));
            assert_eq!(
                (waited.first.is_ok(), waited.second.is_ok()),
                (true, true),
                "{name}: both compiles pass behind the release"
            );
            assert!(
                waited.first_ms >= u128::from(hold) && waited.first_ms < u128::from(hold) + 1_000,
                "{name}: the first compile waits for the release"
            );
            if own {
                let zeros = waited.counts.iter().filter(|count| **count == 0).count();
                assert_eq!(
                    (waited.counts.first(), zeros),
                    (Some(&0), 1),
                    "{name}: the one compile that waited starts its count at 0"
                );
            }
        }
        let name = format!("{own}-past");
        let waited = row(&name, own, Duration::from_millis(5_600));
        assert!(
            busy(&waited.first) && (5_000..5_300).contains(&waited.first_ms),
            "{name}: the first compile answers a busy lock at the bound"
        );
        assert!(
            waited.second.is_ok() && waited.second_ms >= 300,
            "{name}: the second compile waits anew and passes behind the release"
        );
        if own {
            let zeros = waited.counts.iter().filter(|count| **count == 0).count();
            assert_eq!(
                (waited.counts.first(), zeros),
                (Some(&0), 2),
                "{name}: each compile starts its count at 0"
            );
        }
    }
}
