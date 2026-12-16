use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::config::DbConfig;
use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};
use tod_store_sqlite::{FILE_NAME, SqliteStore};

use crate::harness::{self, Child};
use crate::level_1;

const CASE: &str = "raise_at_open_is_whole_after_a_kill";
pub const TEST: &str = "acceptance::p1::raise_at_open_is_whole_after_a_kill::kills_at_three_sites";
const SITES: [u8; 3] = [1, 2, 3];
const LOG_HEADER_BYTES: u64 = 32;
const FRAME_HEADER_BYTES: u64 = 24;

/// The child's line at each site ends with the commit hook's count and then the log hook's count.
fn expected(site: u8) -> &'static str {
    match site {
        1 => "site 1 1 0",
        2 => "site 2 1 1",
        _ => "returned 1 1",
    }
}

/// At site 1 or 2 the hook writes the line and blocks inside `from_connection`; at site 3 the child writes
/// the line after the call returned and blocks with the handle alive.
fn child(role: &str) -> ! {
    let words: Vec<&str> = role.split(' ').collect();
    let site: u8 = match words[..] {
        ["raise", site] => site.parse().expect("a site number"),
        _ => panic!("invalid raise child role: {role}"),
    };
    let dir = harness::child_dir().join(format!("site-{site}"));
    let clock = level_1::clock();
    let mut connection = crate::steps::open_pass(&dir, &clock);
    let (commits, logs) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let (hook_commits, hook_logs) = (Arc::clone(&commits), Arc::clone(&logs));
    let commit_hook = move || {
        let fired = hook_commits.fetch_add(1, Ordering::SeqCst) + 1;
        if site == 1 {
            let logged = hook_logs.load(Ordering::SeqCst);
            harness::report(&format!("site 1 {fired} {logged}"));
            harness::block();
        }
        false
    };
    connection
        .commit_hook(Some(commit_hook))
        .expect("install the commit hook");
    let (log_commits, log_logs) = (Arc::clone(&commits), Arc::clone(&logs));
    let log_hook = move |_: &mut rusqlite::hooks::Wal, _: i32| {
        let logged = log_logs.fetch_add(1, Ordering::SeqCst) + 1;
        if site == 2 {
            let fired = log_commits.load(Ordering::SeqCst);
            harness::report(&format!("site 2 {fired} {logged}"));
            harness::block();
        }
        Ok(())
    };
    connection
        .wal_hook(Some(log_hook))
        .expect("install the log hook");
    let _handle = SqliteStore::from_connection(connection, clock).expect("the raised handle");
    let (fired, logged) = (commits.load(Ordering::SeqCst), logs.load(Ordering::SeqCst));
    harness::report(&format!("returned {fired} {logged}"));
    harness::block()
}

fn log_len(dir: &Path) -> u64 {
    match fs::metadata(dir.join(format!("{FILE_NAME}-wal"))) {
        Ok(found) => found.len(),
        Err(error) if error.kind() == ErrorKind::NotFound => 0,
        Err(error) => panic!("read the log's metadata: {error}"),
    }
}

fn one_frame_log_len(dir: &Path) -> u64 {
    let main = fs::read(dir.join(FILE_NAME)).expect("read the main file");
    let page = match u16::from_be_bytes([main[16], main[17]]) {
        1 => 65_536,
        size => u64::from(size),
    };
    LOG_HEADER_BYTES + FRAME_HEADER_BYTES + page
}

/// The peer's close checkpoint is off, so its close leaves the log as the kill left it.
fn held_read(dir: &Path) -> (i64, Vec<Vec<Value>>, [i64; 4]) {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let peer = Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open a peer");
    let held = peer
        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .expect("turn the close checkpoint off");
    assert!(held, "the peer's close checkpoint is off");
    let read = (
        level_1::form_level(&peer),
        level_1::cells(&peer),
        level_1::meta(&peer),
    );
    peer.close()
        .map_err(|(_, error)| error)
        .expect("close the peer");
    read
}

fn closed_read(dir: &Path) -> ([i64; 4], Vec<Vec<Value>>) {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let peer = Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open a reader");
    let read = (level_1::meta(&peer), level_1::cells(&peer));
    peer.close()
        .map_err(|(_, error)| error)
        .expect("close the reader");
    read
}

pub fn case() {
    let seed = harness::seed();
    if let Some(role) = harness::role() {
        child(&role);
    }
    let mut scratch = harness::case_dir(CASE, seed);
    let clean = scratch.store("clean");
    level_1::build(&clean);
    drop(SqliteStore::open(&clean, level_1::clock()).expect("the raise with no kill"));
    let raised = closed_read(&clean);
    assert_eq!(
        raised.0[2], 2,
        "the store raised with no kill stands at level 2"
    );
    let case = scratch.path().to_path_buf();
    let (mut reached, mut killed, mut reopened, mut checked) = (0, 0, 0, 0);
    for site in SITES {
        let dir = scratch.store(&format!("site-{site}"));
        level_1::build(&dir);
        let (meta, cells) = closed_read(&dir);
        assert_eq!(meta[2], 1, "the fixture of site {site} stands at level 1");
        let [id, layout, _, mark] = meta;
        let name = format!("site {site} of the raise");
        let child = Child::spawn(TEST, &format!("raise {site}"), seed, &case);
        assert_eq!(
            child.line(&name),
            expected(site),
            "the child's line at {name}"
        );
        reached += 1;
        killed += child.kill(&name);
        let (log, level) = if site == 1 {
            (0, 1)
        } else {
            (one_frame_log_len(&dir), 2)
        };
        assert_eq!(log_len(&dir), log, "the log after the kill at {name}");
        let read = held_read(&dir);
        assert_eq!(
            read,
            (level, cells.clone(), [id, layout, level, mark]),
            "a peer's read after the kill at {name}"
        );
        assert_eq!(log_len(&dir), log, "the peer leaves the log at {name}");
        drop(SqliteStore::open(&dir, level_1::clock()).expect("a plain open after the kill"));
        reopened += 1;
        let after = closed_read(&dir);
        assert_eq!(
            after,
            ([id, layout, 2, mark], cells),
            "after {name} the plain open keeps each cell and each field of meta beside the level"
        );
        assert_eq!(
            after, raised,
            "after {name} the store equals the store raised with no kill"
        );
        checked += 1;
    }
    assert_eq!(
        [reached, killed, reopened, checked],
        [3; 4],
        "the reached, killed, reopened and checked sites"
    );
    scratch.remove();
}
