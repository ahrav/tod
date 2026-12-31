use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

use crate::file::open_file;
use crate::{Durability, FsBlobStore, OpenError};

mod held;
mod held_log;
#[path = "../tests/support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;
#[cfg(target_os = "linux")]
mod slices;

use scratch::Scratch;

thread_local! {
    static SYNCED: std::cell::RefCell<Vec<(u64, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn failed_sync(file: &fs::File) -> std::io::Result<()> {
    let held = file.metadata()?;
    SYNCED.with_borrow_mut(|synced| synced.push((held.dev(), held.ino())));
    Err(std::io::Error::from_raw_os_error(22))
}

fn entry_at(path: &Path) -> Option<(u64, u64)> {
    fs::symlink_metadata(path)
        .ok()
        .map(|found| (found.dev(), found.ino()))
}

/// The unit tests' scratch base, found at compile time.
const SCRATCH_BASE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp");

fn fresh(name: &str) -> Scratch {
    let base = PathBuf::from(SCRATCH_BASE);
    fs::create_dir_all(&base).expect("make the scratch base");
    Scratch::new(&base, name, None)
}

fn deep(dir: &Scratch, len: usize) -> PathBuf {
    let mut path = dir.to_path_buf();
    let scratch = path.as_os_str().len();
    assert!(
        scratch + 2 <= len,
        "the scratch directory's path holds {scratch} bytes and leaves no room for a path of {len} bytes"
    );
    while path.as_os_str().len() < len {
        let room = len - path.as_os_str().len() - 1;
        let part = if room > 200 { 200.min(room - 2) } else { room };
        path.push("d".repeat(part));
        fs::create_dir(&path).expect("make a directory of the deep path");
        dir.made_dir(&path);
    }
    path
}

fn made_store(dir: &Scratch, root: &Path, compartments: &[CompartmentId]) {
    dir.made_dir(root);
    dir.made_file(root.join(crate::root::MARKER));
    for &at in compartments {
        dir.made_database(root.join(crate::hex(at) + ".db"));
    }
}

/// `created` makes a store at a root the case recorded, then records the root's device and inode.
fn created(dir: &Scratch, root: &Path, durability: Durability) -> FsBlobStore {
    let store = FsBlobStore::create(root, durability).expect("create a store");
    dir.made_dir(root);
    store
}

fn compartment(draw: u128) -> CompartmentId {
    CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(7), draw).expect("time 7 lies inside the id range"),
    )
}

fn pragma(store: &FsBlobStore, compartment: CompartmentId, name: &str) -> i64 {
    store.lock().open[&compartment]
        .connection
        .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
        .expect("read a setting of the handle's connection")
}

fn synchronous(store: &FsBlobStore, compartment: CompartmentId) -> i64 {
    pragma(store, compartment, "synchronous")
}

fn busy_timeout(store: &FsBlobStore, compartment: CompartmentId) -> i64 {
    pragma(store, compartment, "busy_timeout")
}

/// `held_briefly` acquires the compartment's write lock before returning, so a writer on another connection meets
/// a held lock until the worker rolls back after sleeping for at least 100 ms.
fn held_briefly(path: &Path) -> std::thread::JoinHandle<()> {
    let holder = open_file(path).expect("open a further connection");
    holder
        .execute_batch("BEGIN IMMEDIATE")
        .expect("take the write lock");
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        holder
            .execute_batch("ROLLBACK")
            .expect("give the write lock back");
    })
}

fn set_wait(entry: &mut crate::Compartment, wait: std::time::Duration) {
    entry.wait = Some(wait);
    crate::write::poll(&mut entry.connection, wait).expect("install the handler");
}

#[test]
fn adopt_sets_the_synchronous_level_of_the_marker() {
    for (durability, level) in [(Durability::Full, 2), (Durability::NoSync, 1)] {
        let dir = fresh(&format!(
            "adopt_sets_the_synchronous_level_of_the_marker_{level}"
        ));
        let root = dir.join("root");
        let (adopted, lazy) = (compartment(1), compartment(2));
        made_store(&dir, &root, &[adopted, lazy]);
        {
            let store = created(&dir, &root, durability);
            for at in [adopted, lazy] {
                assert_eq!(store.put(at, b"x"), Ok(ContentHash::of(b"x")));
            }
            assert_eq!(store.durability(), durability);
            assert_eq!(
                synchronous(&store, lazy),
                level,
                "{durability:?}, the handle that create returned"
            );
        }
        let store = FsBlobStore::open(&root).expect("open the store");
        assert_eq!(store.durability(), durability);
        let connection = open_file(&store.path(adopted)).expect("open the file");
        connection
            .execute_batch("PRAGMA synchronous = OFF")
            .expect("lower the setting");
        store
            .adopt(adopted, connection)
            .expect("adopt the connection");
        assert_eq!(synchronous(&store, adopted), level, "{durability:?}");
        assert_eq!(
            store.get(lazy, &ContentHash::of(b"x")),
            Ok(Some(b"x".to_vec()))
        );
        assert_eq!(
            synchronous(&store, lazy),
            level,
            "{durability:?}, a lazy open"
        );
        drop(store);
        dir.finish();
    }
}

#[test]
fn each_compartments_log_has_no_size_limit_as_the_tail_read_of_a_start_takes_it() {
    let dir = fresh("each_compartments_log_has_no_size_limit");
    let root = dir.join("root");
    let (made, adopted) = (compartment(1), compartment(2));
    made_store(&dir, &root, &[made, adopted]);
    let unlimited = |store: &FsBlobStore, at, by: &str| {
        assert_eq!(
            pragma(store, at, "journal_size_limit"),
            -1,
            "{by}: under a limit the `tail` read of `tod_store_sqlite::read_pair` can refuse a sound store"
        );
    };
    let store = created(&dir, &root, Durability::Full);
    for at in [made, adopted] {
        assert_eq!(store.put(at, b"x"), Ok(ContentHash::of(b"x")));
        unlimited(&store, at, "create");
    }
    drop(store);
    let store = FsBlobStore::open(&root).expect("open the store");
    let found = store.get(made, &ContentHash::of(b"x"));
    assert_eq!(found, Ok(Some(b"x".to_vec())));
    unlimited(&store, made, "open");
    let connection = open_file(&store.path(adopted)).expect("open the file");
    store.adopt(adopted, connection).expect("adopt");
    unlimited(&store, adopted, "adopt");
    drop(store);
    dir.finish();
}

#[test]
fn adopt_refuses_a_compartment_the_handle_holds_open() {
    let dir = fresh("adopt_refuses_a_compartment_the_handle_holds_open");
    let root = dir.join("root");
    let (lazy, adopted) = (compartment(3), compartment(4));
    made_store(&dir, &root, &[lazy, adopted]);
    {
        let store = created(&dir, &root, Durability::Full);
        for at in [lazy, adopted] {
            assert_eq!(store.put(at, b"y"), Ok(ContentHash::of(b"y")));
        }
    }
    let store = FsBlobStore::open(&root).expect("open the store");
    assert_eq!(
        store.get(lazy, &ContentHash::of(b"y")),
        Ok(Some(b"y".to_vec()))
    );
    let idle = open_file(&store.path(lazy)).expect("open the file");
    assert_eq!(store.adopt(lazy, idle), Err(OpenError::AlreadyOpen));
    let again = open_file(&store.path(lazy)).expect("open the file");
    again
        .execute_batch("BEGIN IMMEDIATE")
        .expect("begin a transaction");
    assert_eq!(
        store.adopt(lazy, again),
        Err(OpenError::AlreadyOpen),
        "AlreadyOpen comes before InTransaction"
    );
    let first = open_file(&store.path(adopted)).expect("open the file");
    store
        .adopt(adopted, first)
        .expect("adopt a first connection");
    let second = open_file(&store.path(adopted)).expect("open the file");
    assert_eq!(store.adopt(adopted, second), Err(OpenError::AlreadyOpen));
    assert_eq!(
        store.get(adopted, &ContentHash::of(b"y")),
        Ok(Some(b"y".to_vec()))
    );
    drop(store);
    dir.finish();
}

#[test]
fn adopt_refuses_a_connection_it_cannot_own() {
    use rusqlite::hooks::{AuthAction, Authorization};
    use std::sync::{Arc, Mutex};
    let dir = fresh("adopt_refuses_a_connection_it_cannot_own");
    let root = dir.join("root");
    let at = compartment(5);
    made_store(&dir, &root, &[at]);
    assert_eq!(
        created(&dir, &root, Durability::Full).put(at, b"z"),
        Ok(ContentHash::of(b"z"))
    );
    let store = FsBlobStore::open(&root).expect("open the store");
    let path = store.path(at);
    let refused = |sql: &str| {
        let connection = open_file(&path).expect("open the file");
        connection
            .execute_batch(sql)
            .expect("prepare the connection");
        store.adopt(at, connection)
    };
    assert_eq!(refused("BEGIN IMMEDIATE"), Err(OpenError::InTransaction));
    let active = open_file(&path).expect("open the file");
    {
        let mut statement = active
            .prepare("SELECT id FROM blob")
            .expect("prepare a read");
        let mut rows = statement.query([]).expect("start the read");
        assert!(rows.next().expect("step the read").is_some());
        std::mem::forget(rows);
        std::mem::forget(statement);
    }
    assert_eq!(
        store.adopt(at, active),
        Err(OpenError::InTransaction),
        "a connection with an active statement"
    );
    assert_eq!(
        refused("PRAGMA query_only = 1"),
        Err(OpenError::Unsupported {
            check: "check that the connection writes"
        })
    );
    assert_eq!(
        refused("CREATE TEMP TABLE blob (hash BLOB, data BLOB)"),
        Err(OpenError::Unsupported {
            check: "check the temporary schema"
        })
    );
    let setup = "PRAGMA synchronous = OFF; CREATE TEMP TABLE t (x);";
    let mut connection = open_file(&path).expect("open the file");
    connection
        .execute_batch(setup)
        .expect("prepare the connection");
    let pragmas = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&pragmas);
    connection
        .authorizer(Some(move |context: rusqlite::hooks::AuthContext<'_>| {
            if let AuthAction::Pragma {
                pragma_name,
                pragma_value,
            } = context.action
            {
                seen.lock()
                    .expect("the log's lock")
                    .push(format!("{pragma_name}={}", pragma_value.unwrap_or("")));
            }
            Authorization::Allow
        }))
        .expect("install the authorizer");
    assert_eq!(
        store.adopt(at, connection),
        Err(OpenError::Unsupported {
            check: "check the temporary schema"
        }),
        "{setup}"
    );
    let pragmas = pragmas.lock().expect("the log's lock");
    assert!(
        pragmas.iter().any(|pragma| pragma == "synchronous=2"),
        "{setup}: {pragmas:?}"
    );
    assert_eq!(
        store.get(at, &ContentHash::of(b"z")),
        Ok(Some(b"z".to_vec()))
    );
    drop(store);
    dir.finish();
}

#[test]
fn a_payload_over_the_length_limit_is_refused() {
    let dir = fresh("a_payload_over_the_length_limit_is_refused");
    let root = dir.join("root");
    let at = compartment(6);
    made_store(&dir, &root, &[at]);
    drop(created(&dir, &root, Durability::Full));
    let store = FsBlobStore::open(&root).expect("open the store");
    assert_eq!(store.put(at, b"small"), Ok(ContentHash::of(b"small")));
    drop(store);
    let store = FsBlobStore::open(&root).expect("open the store");
    let connection = open_file(&store.path(at)).expect("open the file");
    connection
        .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1000)
        .expect("lower the length limit");
    store.adopt(at, connection).expect("adopt the connection");
    let large = vec![7; 2000];
    let error = store
        .put(at, &large)
        .expect_err("an oversized payload fails");
    assert_eq!(error.kind(), PortErrorKind::Refused, "{error}");
    assert_eq!(
        store.fault(),
        None,
        "an oversized payload quarantines nothing"
    );
    assert_eq!(
        open(&root).get(at, &ContentHash::of(&large)),
        Ok(None),
        "an unrestricted handle finds no row"
    );
    assert_eq!(store.put(at, b"after"), Ok(ContentHash::of(b"after")));
    drop(store);
    assert_eq!(open(&root).put(at, &large), Ok(ContentHash::of(&large)));
    let store = open(&root);
    let connection = open_file(&store.path(at)).expect("open the file");
    connection
        .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1000)
        .expect("lower the length limit");
    store.adopt(at, connection).expect("adopt the connection");
    let error = store
        .get(at, &ContentHash::of(&large))
        .expect_err("a stored row over the limit fails the read");
    assert_eq!(error.kind(), PortErrorKind::Refused, "{error}");
    assert_eq!(
        error.detail(),
        "read the payload failed: other error, code 18"
    );
    assert_eq!(store.fault(), None, "an oversized row quarantines nothing");
    assert_eq!(
        store.get(at, &ContentHash::of(b"after")),
        Ok(Some(b"after".to_vec()))
    );
    drop(store);
    dir.finish();
}

fn stored(name: &str, at: CompartmentId, bytes: &[u8]) -> (Scratch, PathBuf) {
    let dir = fresh(name);
    let root = dir.join("root");
    made_store(&dir, &root, &[at]);
    let store = created(&dir, &root, Durability::Full);
    assert_eq!(store.put(at, bytes), Ok(ContentHash::of(bytes)));
    (dir, root)
}

fn open(root: &Path) -> FsBlobStore {
    FsBlobStore::open(root).expect("open the store")
}

#[test]
fn a_handle_counts_each_put_and_batch_it_took() {
    let at = compartment(41);
    let (dir, root) = stored("a_handle_counts_each_put_and_batch_it_took", at, b"a");
    let store = open(&root);
    assert_eq!(store.puts(), 0, "a new handle took no put");
    assert_eq!(store.put(at, b"b"), Ok(ContentHash::of(b"b")));
    assert_eq!(store.puts(), 1);
    assert_eq!(store.put_batch(at, &[b"a", b"c"]).map(|b| b.len()), Ok(2));
    assert_eq!(store.puts(), 2, "a batch of two payloads is one call");
    assert_eq!(store.put_batch(at, &[]), Ok(Vec::new()));
    assert_eq!(store.puts(), 3, "an empty batch counts as a call");
    drop(store);
    let mut failing = open(&root);
    failing.sync = failed_sync;
    let quarantine = "the handle is quarantined by its first fault: sync the compartment's log failed: I/O \
                      error, code 22";
    let answers = [
        failing.put(at, b"d").map(drop),
        failing.put(at, b"e").map(drop),
        failing.put_batch(at, &[b"f"]).map(drop),
        failing.put_batch(at, &[]).map(drop),
    ]
    .map(|answer| answer.map_err(|error| error.detail().to_owned()));
    assert_eq!(
        answers,
        [
            Err("sync the compartment's log failed: I/O error, code 22".to_owned()),
            Err(quarantine.to_owned()),
            Err(quarantine.to_owned()),
            Ok(())
        ],
        "the first put quarantines the handle, and a put and a batch behind it answer the quarantine"
    );
    assert_eq!(
        failing.puts(),
        4,
        "a put that fails, a put and a batch on a quarantined handle and an empty batch there each count"
    );
    drop(failing);
    dir.finish();
}

#[test]
fn adopt_refuses_the_same_compartment_under_another_root() {
    let at = compartment(7);
    let (dir, first) = stored("adopt_refuses_another_root", at, b"a");
    let second = dir.join("second");
    made_store(&dir, &second, &[at]);
    assert_eq!(
        created(&dir, &second, Durability::Full).put(at, b"b"),
        Ok(ContentHash::of(b"b"))
    );
    let store = open(&first);
    let foreign = open_file(&open(&second).path(at)).expect("open the second root's file");
    assert_eq!(store.adopt(at, foreign), Err(OpenError::OtherFile));
    let alias = dir.made_database(first.join(".new-alias.db"));
    fs::hard_link(store.path(at), &alias).expect("link a second name to the file");
    let aliased = open_file(&alias).expect("open the alias");
    assert_eq!(store.adopt(at, aliased), Err(OpenError::OtherFile));
    fs::remove_file(&alias).expect("remove the alias");
    let memory = rusqlite::Connection::open_in_memory().expect("open a memory database");
    assert_eq!(store.adopt(at, memory), Err(OpenError::OtherFile));
    let second_path = open(&second).path(at);
    let foreign = |sql: &str| {
        let connection = open_file(&second_path).expect("open the second root's file");
        connection
            .execute_batch(sql)
            .expect("prepare the foreign connection");
        store.adopt(at, connection)
    };
    assert_eq!(
        foreign("BEGIN IMMEDIATE"),
        Err(OpenError::InTransaction),
        "a transaction is judged before the connection's file"
    );
    assert_eq!(
        foreign("PRAGMA query_only = 1"),
        Err(OpenError::OtherFile),
        "the connection's file is judged before its settings"
    );
    assert_eq!(
        foreign("PRAGMA main.locking_mode = EXCLUSIVE"),
        Err(OpenError::OtherFile)
    );
    assert_eq!(store.put(at, b"c"), Ok(ContentHash::of(b"c")));
    drop(store);
    assert_eq!(
        open(&first).get(at, &ContentHash::of(b"c")),
        Ok(Some(b"c".to_vec()))
    );
    assert_eq!(open(&second).get(at, &ContentHash::of(b"c")), Ok(None));
    assert_eq!(
        open(&second).get(at, &ContentHash::of(b"b")),
        Ok(Some(b"b".to_vec()))
    );
    dir.finish();
}

#[test]
fn adopt_turns_off_uncommitted_reads_on_a_shared_cache() {
    use rusqlite::{Connection, OpenFlags};
    let at = compartment(9);
    let (dir, root) = stored("adopt_turns_off_uncommitted_reads", at, b"warm");
    let store = open(&root);
    let path = store.path(at);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
    let peer = Connection::open_with_flags(&path, flags).expect("open the peer");
    let adopted = Connection::open_with_flags(&path, flags).expect("open the adopted connection");
    adopted
        .execute_batch("PRAGMA read_uncommitted = 1")
        .expect("allow uncommitted reads");
    store.adopt(at, adopted).expect("adopt the connection");
    let hash = ContentHash::of(b"uncommitted");
    peer.execute_batch("BEGIN IMMEDIATE")
        .expect("begin the peer's write");
    peer.execute(
        "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
        rusqlite::params![&hash.as_bytes()[..], &b"uncommitted"[..]],
    )
    .expect("stage the peer's row");
    let locked = store
        .get(at, &hash)
        .expect_err("a read the peer's write locks out answers neither bytes nor none");
    assert_eq!(locked.kind(), PortErrorKind::Unavailable, "{locked}");
    assert_eq!(
        locked.detail(),
        "read the payload failed: busy error, code 262"
    );
    assert_eq!(store.fault(), None, "a locked read quarantines nothing");
    let locked = store
        .put(at, b"uncommitted")
        .expect_err("the peer's row is uncommitted");
    assert_eq!(locked.kind(), PortErrorKind::Unavailable, "{locked}");
    assert_eq!(store.fault(), None, "a locked probe quarantines nothing");
    peer.execute_batch("ROLLBACK").expect("roll back the peer");
    drop((store, peer));
    assert_eq!(open(&root).get(at, &hash), Ok(None));
    dir.finish();
}

#[test]
fn adopt_refuses_attached_databases_and_exclusive_locking() {
    let at = compartment(11);
    let (dir, root) = stored("adopt_refuses_attached_databases", at, b"w");
    let store = open(&root);
    let other = dir.made_database(dir.join("other.db"));
    drop(rusqlite::Connection::open(&other).expect("make a second file"));
    let attached = open_file(&store.path(at)).expect("open the file");
    attached
        .execute_batch(&format!(
            "ATTACH '{}' AS other",
            dir.join("other.db").display()
        ))
        .expect("attach a second file");
    assert_eq!(
        store.adopt(at, attached),
        Err(OpenError::Unsupported {
            check: "check for attached databases"
        })
    );
    let undecodable = open_file(&store.path(at)).expect("open the file");
    undecodable
        .execute(
            "ATTACH DATABASE ?1 AS ?2",
            rusqlite::params![
                dir.join("other.db").to_str().expect("a UTF-8 path"),
                &b"other-\xff"[..]
            ],
        )
        .expect("attach a second file under an alias that is no UTF-8");
    assert!(
        matches!(undecodable.db_name(2), Err(rusqlite::Error::Utf8Error(..))),
        "the third slot holds an alias that does not decode"
    );
    assert_eq!(
        store.adopt(at, undecodable),
        Err(OpenError::Unsupported {
            check: "check for attached databases"
        })
    );
    let exclusive = open_file(&store.path(at)).expect("open the file");
    exclusive
        .execute_batch("PRAGMA main.locking_mode = EXCLUSIVE")
        .expect("ask for exclusive locking");
    assert_eq!(
        store.adopt(at, exclusive),
        Err(OpenError::Unsupported {
            check: "check the locking mode"
        })
    );
    let read_only = rusqlite::Connection::open_with_flags(
        store.path(at),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("open the file read-only");
    assert_eq!(
        store.adopt(at, read_only),
        Err(OpenError::Unsupported {
            check: "check that the connection writes"
        })
    );
    let plain = open_file(&store.path(at)).expect("open the file");
    store
        .adopt(at, plain)
        .expect("a main-only connection adopts");
    assert_eq!(store.put(at, b"after"), Ok(ContentHash::of(b"after")));
    drop(store);
    dir.finish();
}

#[test]
fn the_first_put_syncs_the_compartments_log_under_full_alone() {
    for durability in [Durability::Full, Durability::NoSync] {
        let at = compartment(12);
        let dir = fresh(&format!("the_first_put_syncs_the_log_{durability:?}"));
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let created = created(&dir, &root, durability);
        assert_eq!(created.put(at, b"w"), Ok(ContentHash::of(b"w")));
        drop(created);
        let mut store = open(&root);
        let connection =
            open_file(&root.join(crate::hex(at) + ".db")).expect("open the connection");
        store.adopt(at, connection).expect("adopt the connection");
        store.sync = failed_sync;
        let log = root.join(crate::hex(at) + ".db-wal");
        let entry = entry_at(&log).filter(|_| durability == Durability::Full);
        SYNCED.take();
        let put = store.put(at, b"w");
        assert_eq!(
            SYNCED.take(),
            entry.into_iter().collect::<Vec<_>>(),
            "under Full the first use syncs the entry at the log's name, read ahead of the put; NoSync syncs nothing"
        );
        if durability == Durability::Full {
            let error = put.expect_err("a device refuses the sync");
            assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
            let fault = store
                .fault()
                .expect("a failed log sync quarantines the handle");
            assert_eq!(fault.step, "sync the compartment's log", "{fault}");
            assert_eq!(fault.code, 22, "{fault}");
            let read = store
                .get(at, &ContentHash::of(b"w"))
                .map_err(|error| error.detail().to_owned());
            assert_eq!(
                read,
                Err(format!(
                    "the handle is quarantined by its first fault: {fault}"
                )),
                "a get of the compartment whose block failed answers the quarantine"
            );
            assert_eq!(first_use::warm(&store, at, &ContentHash::of(b"w")), b"w");
        } else {
            assert_eq!(put, Ok(ContentHash::of(b"w")), "NoSync runs no log sync");
            assert_eq!(store.fault(), None);
            assert_eq!(
                store.get(at, &ContentHash::of(b"w")),
                Ok(Some(b"w".to_vec()))
            );
        }
        drop(store);
        dir.finish();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_first_put_answers_a_log_that_cannot_be_opened() {
    use std::os::unix::fs::OpenOptionsExt;
    let at = compartment(12);
    let (dir, root) = stored(
        "the_first_put_answers_a_log_that_cannot_be_opened",
        at,
        b"w",
    );
    let store = open(&root);
    let connection = open_file(&store.path(at)).expect("open the connection");
    store.adopt(at, connection).expect("adopt the connection");
    let log = crate::file::sidecar(&store.path(at), "-wal");
    let aside = dir.made_file(dir.join("log-aside"));
    fs::rename(&log, &aside).expect("move the log's name aside");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o000)
        .open(&log)
        .expect("make a file of mode 0000 at the log's name");
    assert_eq!(
        fs::File::open(&log).map(drop).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::PermissionDenied),
        "the system denies a read open of {}",
        log.display()
    );
    let put = store.put(at, b"w");
    fs::remove_file(&log).expect("remove the file of mode 0000");
    fs::rename(&aside, &log).expect("restore the log's name");
    let error = put.expect_err("the log cannot be opened");
    assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
    let fault = store
        .fault()
        .expect("a failed open of the log quarantines the handle");
    assert_eq!(
        (fault.step, fault.class, fault.code),
        ("sync the compartment's log", crate::ErrorClass::Io, 13),
        "{fault}"
    );
    let read = store
        .get(at, &ContentHash::of(b"w"))
        .map_err(|error| error.detail().to_owned());
    assert_eq!(
        read,
        Err(format!(
            "the handle is quarantined by its first fault: {fault}"
        ))
    );
    assert_eq!(first_use::warm(&store, at, &ContentHash::of(b"w")), b"w");
    drop(store);
    dir.finish();
}

#[test]
fn a_busy_begin_leaves_the_handle_usable_and_a_repeat_takes_no_lock() {
    let (at, lazy) = (compartment(13), compartment(14));
    let (dir, root) = stored("a_busy_begin_leaves_the_handle_usable", at, b"stored");
    made_store(&dir, &root, &[lazy]);
    assert_eq!(open(&root).put(lazy, b"l"), Ok(ContentHash::of(b"l")));
    let store = open(&root);
    assert_eq!(
        store.get(lazy, &ContentHash::of(b"l")),
        Ok(Some(b"l".to_vec()))
    );
    assert_eq!(
        store.lock().open[&lazy].wait,
        Some(std::time::Duration::from_millis(5_000)),
        "the lazy open's wait, where its busy timeout read 5000"
    );
    assert_eq!(
        busy_timeout(&store, lazy),
        0,
        "the lazy open's busy timeout reads 0 under the handler"
    );
    let connection = open_file(&store.path(at)).expect("open the file");
    connection
        .busy_timeout(std::time::Duration::ZERO)
        .expect("set no busy timeout");
    store.adopt(at, connection).expect("adopt the connection");
    assert_eq!(
        busy_timeout(&store, at),
        0,
        "adopt keeps the caller's busy timeout"
    );
    assert_eq!(store.put(at, b"stored"), Ok(ContentHash::of(b"stored")));
    let writer = open_file(&store.path(at)).expect("open a second writer");
    writer
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold the write lock");
    assert_eq!(
        store.put(at, b"stored"),
        Ok(ContentHash::of(b"stored")),
        "a repeat takes no write lock"
    );
    assert_eq!(
        store.get(at, &ContentHash::of(b"stored")),
        Ok(Some(b"stored".to_vec())),
        "a get answers while another connection holds the write lock"
    );
    assert_eq!(
        store.get(at, &ContentHash::of(b"fresh")),
        Ok(None),
        "a get of an absent hash answers none while another connection holds the write lock"
    );
    let error = store
        .put(at, b"fresh")
        .expect_err("a new payload meets the lock");
    assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
    assert_eq!(error.detail(), "begin the write failed: busy error, code 5");
    assert_eq!(store.fault(), None, "a busy BEGIN quarantines nothing");
    writer
        .execute_batch("ROLLBACK")
        .expect("release the write lock");
    assert_eq!(store.put(at, b"fresh"), Ok(ContentHash::of(b"fresh")));
    assert_eq!(
        store.get(at, &ContentHash::of(b"fresh")),
        Ok(Some(b"fresh".to_vec()))
    );
    drop((store, writer));
    dir.finish();
}

#[test]
fn a_builder_that_finds_the_name_published_keeps_the_winners_file() {
    let at = compartment(15);
    let (dir, root) = stored("a_builder_keeps_the_winners_file", at, b"winner");
    let loser = open(&root);
    assert!(loser.build(at).is_ok(), "the loser's building succeeds");
    drop(loser);
    assert_eq!(
        open(&root).get(at, &ContentHash::of(b"winner")),
        Ok(Some(b"winner".to_vec()))
    );
    let names: Vec<String> = fs::read_dir(&root)
        .expect("read the root")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with(".new-"))
        .collect();
    assert!(
        names.is_empty(),
        "the loser removed its private name: {names:?}"
    );
    dir.finish();
}

#[test]
fn a_row_over_the_length_limit_at_the_write_is_refused() {
    let at = compartment(16);
    let (dir, root) = stored("a_row_over_the_length_limit_at_the_write", at, b"small");
    let store = open(&root);
    let connection = open_file(&store.path(at)).expect("open the file");
    connection
        .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1000)
        .expect("lower the length limit");
    store.adopt(at, connection).expect("adopt the connection");
    let near = vec![9; 990];
    let error = store.put(at, &near).expect_err("the row passes the limit");
    assert_eq!(error.kind(), PortErrorKind::Refused, "{error}");
    assert_eq!(store.fault(), None, "an oversized row quarantines nothing");
    assert_eq!(store.get(at, &ContentHash::of(&near)), Ok(None));
    assert_eq!(store.put(at, b"after"), Ok(ContentHash::of(b"after")));
    drop(store);
    dir.finish();
}

fn rewrite_schema(path: &Path, sql: &str) {
    let connection = rusqlite::Connection::open(path).expect("open the file for the fixture");
    connection
        .execute_batch("PRAGMA writable_schema = ON")
        .expect("allow schema edits");
    connection
        .execute(
            "UPDATE sqlite_schema SET sql = ?1 WHERE name = 'blob'",
            [sql],
        )
        .expect("rewrite the blob table's text");
}

#[test]
fn a_cell_of_another_type_is_refused_and_repaired() {
    const LOOSE: &str = "CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32), data)";
    let strict = crate::file::LAYOUT
        .lines()
        .next()
        .expect("the blob table's text");
    let strict = strict
        .strip_suffix(';')
        .expect("a statement ends with a semicolon");
    for (name, cell) in [
        ("null", "NULL"),
        ("text", "'text'"),
        ("integer", "7"),
        ("same", "'payload same'"),
    ] {
        let at = compartment(17);
        let (dir, root) = stored(&format!("a_cell_of_another_type_{name}"), at, b"other");
        let bytes = format!("payload {name}").into_bytes();
        let hash = ContentHash::of(&bytes);
        let path = open(&root).path(at);
        rewrite_schema(&path, LOOSE);
        rusqlite::Connection::open(&path)
            .expect("open the loosened file")
            .execute(
                &format!("INSERT INTO blob (hash, data) VALUES (?1, {cell})"),
                [&hash.as_bytes()[..]],
            )
            .expect("plant a cell of another type");
        rewrite_schema(&path, strict);
        let store = open(&root);
        let error = store
            .get(at, &hash)
            .expect_err("a cell of another type is refused");
        assert_eq!(error.kind(), PortErrorKind::Refused, "{name}: {error}");
        assert_eq!(store.fault(), None, "{name}");
        assert_eq!(
            store.put(at, &bytes),
            Ok(hash),
            "{name}: the put repairs the row"
        );
        assert_eq!(store.get(at, &hash), Ok(Some(bytes.clone())), "{name}");
        drop(store);
        assert_eq!(
            open(&root).get(at, &hash),
            Ok(Some(bytes.clone())),
            "{name}"
        );
        dir.finish();
    }
}

#[test]
fn a_read_within_a_bound_refuses_a_cell_of_another_type_and_a_put_repairs_it() {
    let strict = crate::file::LAYOUT
        .lines()
        .next()
        .and_then(|line| line.strip_suffix(';'))
        .expect("the blob table's text");
    let loose = strict.replace("data BLOB NOT NULL) STRICT", "data)");
    assert_ne!(loose, strict, "the loosened table takes any cell");
    for (name, kind, cell, len) in [
        ("null", "null", "NULL", None),
        ("text", "text", "'text'", Some(4)),
        ("integer", "integer", "7", Some(1)),
        ("real", "real", "1.5", Some(3)),
        ("same", "text", "'payload same'", Some(12)),
    ] {
        let at = compartment(17);
        let (dir, root) = stored(
            &format!("a_read_within_a_cell_of_another_type_{name}"),
            at,
            b"other",
        );
        let bytes = format!("payload {name}").into_bytes();
        let hash = ContentHash::of(&bytes);
        let key = &hash.as_bytes()[..];
        let path = open(&root).path(at);
        rewrite_schema(&path, &loose);
        rusqlite::Connection::open(&path)
            .expect("open the loosened file")
            .execute(
                &format!("INSERT INTO blob (hash, data) VALUES (?1, {cell})"),
                [key],
            )
            .expect("plant a cell of another type");
        rewrite_schema(&path, strict);
        let store = open(&root);
        let within = |hash: &ContentHash, bound| {
            store
                .get_within(at, hash, bound)
                .map_err(|error| (error.kind(), error.detail().to_owned()))
        };
        let stands = || -> String {
            store.lock().open[&at]
                .connection
                .query_row(
                    "SELECT typeof(data) FROM blob WHERE hash = ?1",
                    [key],
                    |row| row.get(0),
                )
                .expect("read the cell's type")
        };
        let refused = Err((MISMATCH.0, MISMATCH.1.to_owned()));
        for bound in [len.unwrap_or(0), len.map_or(1, |len| len + 1), u64::MAX] {
            assert_eq!(within(&hash, bound), refused, "{name} within {bound}");
        }
        for (bound, len) in len.into_iter().flat_map(|len| [(len - 1, len), (0, len)]) {
            assert_eq!(
                within(&hash, bound),
                Ok(BoundedBlob::Longer(len)),
                "{name} within {bound}"
            );
        }
        assert_eq!(stands(), kind, "{name}: no read changes the cell");
        assert_eq!(
            within(&ContentHash::of(b"absent"), 0),
            Ok(BoundedBlob::Absent),
            "{name}: a key with no row"
        );
        assert_eq!(
            within(&ContentHash::of(b"other"), 5),
            Ok(BoundedBlob::Within(b"other".to_vec())),
            "{name}: the handle reads on"
        );
        assert_eq!(store.fault(), None, "{name}");
        assert_eq!(store.put(at, &bytes), Ok(hash), "{name}");
        assert_eq!(stands(), "blob", "{name}: the put repairs the row");
        assert_eq!(
            within(&hash, bytes.len() as u64),
            Ok(BoundedBlob::Within(bytes.clone())),
            "{name}: the repaired row"
        );
        drop(store);
        dir.finish();
    }
}

/// The hash index still maps `ContentHash::of(named)` to the row after `misindex` replaces its hash and data
/// with `key` and `bytes`.
fn misindex(path: &Path, named: &[u8], key: &ContentHash, bytes: &[u8]) -> i64 {
    const INDEX: &str = "sqlite_autoindex_blob_1";
    let strict = crate::file::LAYOUT
        .lines()
        .next()
        .and_then(|line| line.strip_suffix(';'))
        .expect("the blob table's text");
    let connection = rusqlite::Connection::open(path).expect("open the file for the fixture");
    let page: i64 = connection
        .query_row(
            "SELECT rootpage FROM sqlite_schema WHERE name = ?1",
            [INDEX],
            |row| row.get(0),
        )
        .expect("read the index's root page");
    let id: i64 = connection
        .query_row(
            "SELECT id FROM blob WHERE hash = ?1",
            [&ContentHash::of(named).as_bytes()[..]],
            |row| row.get(0),
        )
        .expect("find the named row");
    connection
        .execute_batch("PRAGMA writable_schema = ON")
        .expect("allow schema edits");
    connection
        .execute("DELETE FROM sqlite_schema WHERE name = ?1", [INDEX])
        .expect("take the hash index out of the schema");
    drop(connection);
    rewrite_schema(path, &strict.replace(" UNIQUE", ""));
    rusqlite::Connection::open(path)
        .expect("open the file without its index")
        .execute(
            "UPDATE blob SET hash = ?1, data = ?2 WHERE id = ?3",
            rusqlite::params![&key.as_bytes()[..], bytes, id],
        )
        .expect("rewrite the row behind the index");
    rewrite_schema(path, strict);
    let connection = rusqlite::Connection::open(path).expect("open the file to restore its index");
    connection
        .execute_batch("PRAGMA writable_schema = ON")
        .expect("allow schema edits");
    connection
        .execute(
            "INSERT INTO sqlite_schema (type, name, tbl_name, rootpage, sql) VALUES ('index', ?1, 'blob', ?2, NULL)",
            rusqlite::params![INDEX, page],
        )
        .expect("put the hash index back");
    id
}

const NAMED: &[u8] = b"named payload";
const TWIN: &[u8] = b"twin payload";
const LATER: &[u8] = b"later payload";
const MISMATCH: (PortErrorKind, &str) = (
    PortErrorKind::Refused,
    "the stored bytes do not match their hash",
);

fn put_over_a_misindexed_row(
    name: &str,
    (key, bytes): (&ContentHash, &[u8]),
    length_limit: Option<i32>,
    twin: bool,
    expected_get: Result<Option<&[u8]>, (PortErrorKind, &str)>,
) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    let at = compartment(66);
    let (dir, root) = stored(name, at, NAMED);
    let path = open(&root).path(at);
    let named = ContentHash::of(NAMED);
    if twin {
        assert_eq!(open(&root).put(at, TWIN), Ok(ContentHash::of(TWIN)));
    }
    let mut rows = vec![(misindex(&path, NAMED, key, bytes), key, bytes)];
    if twin {
        rows.push((misindex(&path, TWIN, &named, NAMED), &named, NAMED));
    }
    let (beside, unbuilt) = (compartment(70), compartment(71));
    dir.made_database(open(&root).path(beside));
    assert_eq!(open(&root).put(beside, NAMED), Ok(named));
    let store = open(&root);
    let mut connection = open_file(&path).expect("open the file");
    let progress_calls = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&progress_calls);
    connection
        .progress_handler(
            1,
            Some(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                false
            }),
        )
        .expect("install the SQLite progress counter");
    if let Some(limit) = length_limit {
        connection
            .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, limit)
            .expect("lower the length limit");
    }
    store.adopt(at, connection).expect("adopt the connection");
    let before = store.lock().open[&at].connection.total_changes();
    let error = store
        .put(at, NAMED)
        .expect_err("the hash index names a row of another stored hash");
    assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
    let fault = store
        .fault()
        .expect("the failed check quarantines the handle");
    assert_eq!(
        (fault.step, fault.class, fault.code),
        ("check the written payload", crate::ErrorClass::Other, 0),
        "{fault}"
    );
    let before_retry = progress_calls.load(Ordering::SeqCst);
    assert!(store.lock().open[&at].connection.is_autocommit());
    let installed = store.lock().open[&at]
        .connection
        .limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH);
    assert!(
        length_limit.is_none_or(|limit| installed == Ok(limit)),
        "the failed put leaves the adopted connection its length limit: {installed:?}"
    );
    let later = store
        .put(at, NAMED)
        .expect_err("a quarantined handle puts nothing");
    assert_eq!(
        (
            later.kind(),
            later.detail(),
            progress_calls.load(Ordering::SeqCst)
        ),
        (
            PortErrorKind::Unavailable,
            &*format!("the handle is quarantined by its first fault: {fault}"),
            before_retry
        ),
        "the later put returns the quarantine error without SQLite VM progress"
    );
    let refusal = format!("the handle is quarantined by its first fault: {fault}");
    let refused = |behind: &str| {
        for (put, compartment, bytes) in [
            ("the named payload", at, NAMED),
            ("another payload", at, LATER),
            ("the named payload into a sound compartment", beside, NAMED),
            ("another payload into a sound compartment", beside, LATER),
            ("a payload into a compartment with no file", unbuilt, LATER),
        ] {
            let (held, progress) = (store.fault(), progress_calls.load(Ordering::SeqCst));
            let answer = store.put(compartment, bytes);
            assert_eq!(
                (
                    held,
                    answer
                        .as_ref()
                        .map_err(|error| (error.kind(), error.detail())),
                    progress_calls.load(Ordering::SeqCst),
                    store.fault()
                ),
                (
                    Some(fault),
                    Err((PortErrorKind::Unavailable, &*refusal)),
                    progress,
                    Some(fault)
                ),
                "{behind}, the quarantined handle refuses {put} and keeps its fault"
            );
        }
        assert!(
            !store.path(unbuilt).exists(),
            "{behind}, the quarantined handle builds no file"
        );
    };
    refused("behind the failed check");
    let over_the_limit = (
        PortErrorKind::Refused,
        "read the payload failed: other error, code 18",
    );
    let adopted_get = length_limit.map_or(expected_get, |_| Err(over_the_limit));
    for (handle, expected) in [(&store, adopted_get), (&open(&root), expected_get)] {
        assert_eq!(
            handle
                .get(at, &named)
                .as_ref()
                .map(Option::as_deref)
                .map_err(|error| (error.kind(), error.detail())),
            expected,
            "a get reads the row the index names and checks its bytes against the key"
        );
    }
    assert!(
        progress_calls.load(Ordering::SeqCst) > before_retry,
        "the quarantined handle's get ran on the counted connection"
    );
    assert_eq!(
        store.get(beside, &named),
        Ok(Some(NAMED.to_vec())),
        "the quarantined handle answers the bytes of a sound row"
    );
    refused("behind a get that answered its bytes");
    {
        let state = store.lock();
        let connection = &state.open[&at].connection;
        assert_eq!(
            (connection.total_changes(), connection.is_autocommit()),
            (before, true),
            "the put changed no row, inside its transaction or behind it, and ended its transaction"
        );
        let installed = connection.limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH);
        assert!(
            length_limit.is_none_or(|limit| installed == Ok(limit)),
            "the adopted connection keeps its length limit: {installed:?}"
        );
    }
    for (id, key, bytes) in rows {
        let row: (Vec<u8>, Vec<u8>) = open_file(&path)
            .expect("open the file")
            .query_row("SELECT hash, data FROM blob WHERE id = ?1", [id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .expect("read the row by its id");
        assert_eq!(
            row,
            (key.as_bytes().to_vec(), bytes.to_vec()),
            "row {id} keeps its hash and its bytes"
        );
    }
    for compartment in [at, beside] {
        assert_eq!(
            open(&root).get(compartment, &ContentHash::of(LATER)),
            Ok(None),
            "the refused puts stored nothing"
        );
    }
    drop(store);
    dir.finish();
}

#[test]
fn a_put_over_a_hash_index_that_names_another_payloads_row_fails_and_keeps_that_row() {
    let other = b"other payload";
    put_over_a_misindexed_row(
        "a_put_over_another_payloads_row",
        (&ContentHash::of(other), other),
        None,
        false,
        Err(MISMATCH),
    );
}

#[test]
fn a_put_over_a_hash_index_that_names_another_row_fails_beside_a_row_that_stores_its_hash() {
    let other = b"other payload";
    put_over_a_misindexed_row(
        "a_put_beside_a_row_that_stores_its_hash",
        (&ContentHash::of(other), other),
        None,
        true,
        Err(MISMATCH),
    );
}

#[test]
fn a_put_over_a_hash_index_that_names_its_bytes_under_another_hash_fails_and_keeps_that_row() {
    put_over_a_misindexed_row(
        "a_put_over_its_bytes_under_another_hash",
        (&ContentHash::of(b"other payload"), NAMED),
        None,
        false,
        Ok(Some(NAMED)),
    );
}

#[test]
fn a_put_over_a_hash_index_that_names_a_row_past_the_length_limit_fails_and_keeps_that_row() {
    let large = vec![7; 2000];
    put_over_a_misindexed_row(
        "a_put_over_a_row_past_the_length_limit",
        (&ContentHash::of(&large), &large),
        Some(1000),
        false,
        Err(MISMATCH),
    );
}

#[test]
fn a_read_within_a_bound_checks_the_bytes_it_returns_against_the_key() {
    let at = compartment(72);
    let (dir, root) = stored("a_read_within_a_bound_checks_the_bytes", at, NAMED);
    let other = b"the other bytes of the misindexed row";
    misindex(&open(&root).path(at), NAMED, &ContentHash::of(other), other);
    let store = open(&root);
    let named = ContentHash::of(NAMED);
    let len = other.len() as u64;
    assert_eq!(
        store
            .get(at, &named)
            .map_err(|error| (error.kind(), error.detail().to_owned())),
        Err((MISMATCH.0, MISMATCH.1.to_owned())),
        "get checks the bytes against the key"
    );
    for bound in [len, len + 1, u64::MAX] {
        assert_eq!(
            store
                .get_within(at, &named, bound)
                .map_err(|error| (error.kind(), error.detail().to_owned())),
            Err((MISMATCH.0, MISMATCH.1.to_owned())),
            "a read within {bound} checks the bytes it returns against the key"
        );
    }
    for bound in [len - 1, 0] {
        assert_eq!(
            store.get_within(at, &named, bound),
            Ok(BoundedBlob::Longer(len)),
            "a read within {bound} answers the row's length"
        );
    }
    assert_eq!(store.fault(), None, "no read quarantines the handle");
    drop(store);
    dir.finish();
}

#[test]
fn a_read_within_a_bound_judges_the_cell_it_is_handed_under_a_replaced_byte_count() {
    let at = compartment(76);
    let payload = vec![0x4f_u8; 32];
    let hash = ContentHash::of(&payload);
    let (dir, root) = stored("a_read_within_under_a_replaced_byte_count", at, &payload);
    let store = open(&root);
    assert_eq!(store.get(at, &hash), Ok(Some(payload.clone())));
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = std::sync::Arc::clone(&calls);
    store.lock().open[&at]
        .connection
        .create_scalar_function(
            "octet_length",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8,
            move |_| {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(0_i64)
            },
        )
        .expect("replace the byte count behind the admission");
    let replaced =
        store.lock().open[&at]
            .connection
            .query_row("SELECT octet_length(x'00')", [], |row| row.get::<_, i64>(0));
    assert_eq!(
        replaced,
        Ok(0),
        "the handle's connection answers the replaced byte count"
    );
    let projected = store.lock().open[&at].connection.query_row(
        &crate::read::read_within(31),
        [&hash.as_bytes()[..]],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)),
    );
    assert_eq!(
        projected,
        Ok((0, payload.clone())),
        "the statement reports zero for the full cell"
    );
    for bound in [31, 0] {
        let before = calls.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            store.get_within(at, &hash, bound),
            Ok(BoundedBlob::Longer(32)),
            "a read within {bound} answers the length of the cell it is handed"
        );
        assert!(
            calls.load(std::sync::atomic::Ordering::SeqCst) > before,
            "a read within {bound} calls the replaced byte count on the handle's connection"
        );
    }
    let before = calls.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        store.get_within(at, &hash, 32),
        Ok(BoundedBlob::Within(payload.clone()))
    );
    assert!(
        calls.load(std::sync::atomic::Ordering::SeqCst) > before,
        "a read within 32 calls the replaced byte count on the handle's connection"
    );
    assert_eq!(store.fault(), None, "no read quarantines the handle");
    drop(store);
    dir.finish();
}

#[test]
fn a_read_within_less_than_a_payload_on_its_rows_page_projects_no_byte() {
    for (page, len) in [(1024, 500), (512, 400)] {
        let at = compartment(75);
        let short = vec![0x3e_u8; usize::try_from(len).expect("a length fits usize")];
        let (dir, root) = stored(
            &format!("a_read_within_less_projects_no_byte_{page}"),
            at,
            &short,
        );
        if page != 512 {
            repaged(&root.join(crate::hex(at) + ".db"), page);
        }
        let store = open(&root);
        let connection = open_file(&store.path(at)).expect("open the compartment's file");
        store.adopt(at, connection).expect("adopt the connection");
        let state = store.lock();
        let connection = &state.open[&at].connection;
        let found: i64 = connection
            .query_row("PRAGMA page_size", [], |row| row.get(0))
            .expect("read the page size");
        assert_eq!(
            found, page,
            "the payload of {len} bytes lies on its row's page"
        );
        let hash = ContentHash::of(&short);
        let key = &hash.as_bytes()[..];
        let projected = |bound: i64| {
            connection
                .query_row(&crate::read::read_within(bound), [key], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Option<Vec<u8>>>(1)?))
                })
                .expect("the statement reads the row")
        };
        assert_eq!(
            projected(len - 1),
            (len, None),
            "a read within {} projects no byte of the payload",
            len - 1
        );
        assert_eq!(
            projected(len),
            (len, Some(short.clone())),
            "a read within {len} projects the payload"
        );
        drop(state);
        drop(store);
        dir.finish();
    }
}

const TEXT_LIMIT: Option<(rusqlite::limits::Limit, i32)> =
    Some((rusqlite::limits::Limit::SQLITE_LIMIT_SQL_LENGTH, 85));
const REFUSED_AT_THE_WRITE: (PortErrorKind, &str) = (
    PortErrorKind::Refused,
    "write the payload failed: other error, code 18",
);

/// `damage`, when supplied, must accept the ID from `misindex` as its sole parameter and affect exactly one row.
fn put_that_ends_before_its_check(
    name: &str,
    damage: Option<&str>,
    limit: Option<(rusqlite::limits::Limit, i32)>,
    expected: (PortErrorKind, &str),
    expected_fault: Option<(&str, crate::ErrorClass, i32)>,
) {
    use rusqlite::OptionalExtension;
    let at = compartment(68);
    let (dir, root) = stored(name, at, NAMED);
    let path = open(&root).path(at);
    let id = misindex(&path, NAMED, &ContentHash::of(b"other payload"), NAMED);
    if let Some(sql) = damage {
        let fixture = rusqlite::Connection::open(&path).expect("open the file for the fixture");
        fixture
            .execute_batch("PRAGMA writable_schema = ON; PRAGMA ignore_check_constraints = ON")
            .expect("allow the damage");
        assert_eq!(fixture.execute(sql, [id]).expect("damage the row"), 1);
    }
    let witness = || {
        let connection = open_file(&path).expect("open the file");
        let named: i64 = connection
            .query_row(
                "SELECT id FROM blob INDEXED BY sqlite_autoindex_blob_1 WHERE hash = ?1",
                [&ContentHash::of(NAMED).as_bytes()[..]],
                |row| row.get(0),
            )
            .expect("read the id that the hash index names");
        let row: Option<(Vec<u8>, Vec<u8>)> = connection
            .query_row("SELECT hash, data FROM blob WHERE id = ?1", [id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()
            .expect("read the row by its id");
        (named, row)
    };
    let left = witness();
    assert_eq!(left.0, id, "{name}: the hash index names the row");
    let store = open(&root);
    let connection = open_file(&path).expect("open the file");
    let _: i64 = connection
        .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
        .expect("load the schema while the table's text fits the length limit");
    if let Some((limit, value)) = limit {
        connection.set_limit(limit, value).expect("lower a limit");
    }
    store.adopt(at, connection).expect("adopt the connection");
    let before = store.lock().open[&at].connection.total_changes();
    // A usable handle answers a second put as it answered the first.
    let puts = if expected_fault.is_some() { 1 } else { 2 };
    for attempt in 0..puts {
        let error = store
            .put(at, NAMED)
            .expect_err("the put ends before its check");
        assert_eq!(
            (error.kind(), error.detail()),
            expected,
            "{name}: {attempt}"
        );
    }
    assert_eq!(
        store
            .fault()
            .map(|fault| (fault.step, fault.class, fault.code)),
        expected_fault,
        "{name}"
    );
    if let Some(fault) = store.fault() {
        let refusal = format!("the handle is quarantined by its first fault: {fault}");
        for (put, bytes) in [("the named payload", NAMED), ("another payload", LATER)] {
            let answer = store.put(at, bytes);
            assert_eq!(
                (
                    answer
                        .as_ref()
                        .map_err(|error| (error.kind(), error.detail())),
                    store.fault()
                ),
                (Err((PortErrorKind::Unavailable, &*refusal)), Some(fault)),
                "{name}: the quarantined handle refuses {put} and keeps its fault"
            );
        }
    }
    {
        let state = store.lock();
        let connection = &state.open[&at].connection;
        assert_eq!(
            (connection.total_changes(), connection.is_autocommit()),
            (before, true),
            "{name}: the put changed no row and ended its transaction"
        );
    }
    assert_eq!(
        witness(),
        left,
        "{name}: the index entry and the row stand as the fixture left them"
    );
    drop(store);
    dir.finish();
}

#[test]
fn a_put_over_a_misindexed_row_under_a_text_limit_below_the_upsert_is_refused_at_the_write() {
    put_that_ends_before_its_check(
        "a_put_over_a_misindexed_row_under_a_text_limit",
        None,
        TEXT_LIMIT,
        REFUSED_AT_THE_WRITE,
        None,
    );
}

const DANGLE: Option<&str> = Some("DELETE FROM blob WHERE id = ?1");

#[test]
fn a_put_over_a_hash_index_that_names_a_missing_row_fails_at_the_write() {
    put_that_ends_before_its_check(
        "a_put_over_a_missing_row",
        DANGLE,
        None,
        (
            PortErrorKind::Unavailable,
            "write the payload failed: corrupt error, code 11",
        ),
        Some(("write the payload", crate::ErrorClass::Corrupt, 11)),
    );
}

#[test]
fn a_put_over_a_missing_row_under_a_text_limit_below_the_upsert_is_refused_at_the_write() {
    put_that_ends_before_its_check(
        "a_put_over_a_missing_row_under_a_text_limit",
        DANGLE,
        TEXT_LIMIT,
        REFUSED_AT_THE_WRITE,
        None,
    );
}

#[test]
fn a_put_over_a_misindexed_row_whose_hash_cell_passes_the_length_limit_is_refused_at_the_probe() {
    put_that_ends_before_its_check(
        "a_put_over_a_hash_cell_past_the_length_limit",
        Some("UPDATE blob SET hash = zeroblob(2000) WHERE id = ?1"),
        Some((rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1000)),
        (
            PortErrorKind::Refused,
            "probe for the payload failed: other error, code 18",
        ),
        None,
    );
}

#[test]
fn a_put_that_loses_a_race_for_its_payload_changes_no_row() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    let at = compartment(69);
    let (dir, root) = stored("a_put_that_loses_a_race", at, b"stored");
    let store = open(&root);
    let path = store.path(at);
    let hash = ContentHash::of(NAMED);
    let rival = open_file(&path).expect("open the file for the rival");
    let armed = Arc::new(AtomicBool::new(false));
    let begins = Arc::clone(&armed);
    let route = Arc::new(Mutex::new(Vec::new()));
    let (compiled, ran) = (Arc::clone(&route), Arc::clone(&route));
    let mut connection = open_file(&path).expect("open the file");
    connection
        .authorizer(Some(move |context: AuthContext<'_>| {
            let begin = TransactionOperation::Begin;
            let statement = match context.action {
                AuthAction::Select => Some("select"),
                AuthAction::Insert { .. } => Some("insert"),
                AuthAction::Transaction { operation } => Some(match operation {
                    TransactionOperation::Begin => "begin",
                    TransactionOperation::Rollback => "rollback",
                    _ => "commit",
                }),
                _ => None,
            };
            // A compile's first listed action names its statement in the record.
            {
                let mut route = compiled.lock().expect("the route");
                if route.last().is_none_or(|last| *last == "ran") {
                    route.extend(statement);
                }
            }
            if matches!(context.action, AuthAction::Transaction { operation } if operation == begin)
                && begins.swap(false, Ordering::SeqCst)
            {
                rival
                    .execute(
                        "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
                        rusqlite::params![&hash.as_bytes()[..], NAMED],
                    )
                    .expect("the rival stores the payload behind the put's probe");
                compiled.lock().expect("the route").push("rival");
            }
            Authorization::Allow
        }))
        .expect("install the authorizer");
    connection
        .progress_handler(
            1,
            Some(move || {
                let mut route = ran.lock().expect("the route");
                if route.last() != Some(&"ran") {
                    route.push("ran");
                }
                false
            }),
        )
        .expect("install the progress handler");
    store.adopt(at, connection).expect("adopt the connection");
    let changes = || {
        let state = store.lock();
        let connection = &state.open[&at].connection;
        (connection.total_changes(), connection.is_autocommit())
    };
    let before = changes();
    route.lock().expect("the route").clear();
    armed.store(true, Ordering::SeqCst);
    assert_eq!(store.put(at, NAMED), Ok(hash));
    let route = std::mem::take(&mut *route.lock().expect("the route"));
    assert_eq!(
        (armed.load(Ordering::SeqCst), changes()),
        (false, before),
        "the rival stored the payload between the probe and the write lock, and the upsert changed no row"
    );
    assert_eq!(
        route,
        [
            "select", "ran", "begin", "rival", "ran", "insert", "ran", "commit", "ran"
        ],
        "the put's first probe ran ahead of the rival's write, and one upsert ran behind its BEGIN"
    );
    assert_eq!(store.get(at, &hash), Ok(Some(NAMED.to_vec())));
    assert_eq!(store.fault(), None);
    drop(store);
    dir.finish();
}

#[test]
fn a_put_runs_on_an_adopted_connection_at_the_least_limits() {
    use rusqlite::limits::Limit;
    let payload = b"stored";
    let hash = ContentHash::of(payload);
    for (length, writes_new) in [(137, true), (85, false)] {
        let at = compartment(67);
        let (dir, root) = stored(&format!("a_put_at_the_least_limits_{length}"), at, payload);
        let store = open(&root);
        let connection = open_file(&store.path(at)).expect("open the file");
        let _: i64 = connection
            .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
            .expect("load the schema while the table's text fits the length limit");
        let limits = [
            (Limit::SQLITE_LIMIT_EXPR_DEPTH, 6),
            (Limit::SQLITE_LIMIT_FUNCTION_ARG, 1),
            (Limit::SQLITE_LIMIT_SQL_LENGTH, length),
        ];
        for (limit, value) in limits {
            connection.set_limit(limit, value).expect("lower a limit");
        }
        store.adopt(at, connection).expect("adopt the connection");
        let installed = || {
            let state = store.lock();
            limits.map(|(limit, _)| state.open[&at].connection.limit(limit))
        };
        let lowered = limits.map(|(_, value)| Ok(value));
        assert_eq!(installed(), lowered, "{length}: adoption keeps the limits");
        assert_eq!(store.put(at, payload), Ok(hash), "{length}: a repeat");
        assert_eq!(store.get(at, &hash), Ok(Some(payload.to_vec())), "{length}");
        if writes_new {
            let new = numbered(1, 64);
            assert_eq!(
                store.put(at, &new),
                Ok(ContentHash::of(&new)),
                "a new payload"
            );
            assert_eq!(open(&root).get(at, &ContentHash::of(&new)), Ok(Some(new)));
        } else {
            let changes = || {
                let state = store.lock();
                let connection = &state.open[&at].connection;
                (connection.total_changes(), connection.is_autocommit())
            };
            let before = changes();
            let refused = store
                .put(at, b"absent")
                .expect_err("the upsert's text passes 85 bytes");
            assert_eq!((refused.kind(), refused.detail()), REFUSED_AT_THE_WRITE);
            assert_eq!(
                changes(),
                (before.0, true),
                "the refused put changed no row"
            );
            assert_eq!(open(&root).get(at, &ContentHash::of(b"absent")), Ok(None));
        }
        assert_eq!(installed(), lowered, "{length}: the leg keeps the limits");
        assert_eq!(store.fault(), None, "{length}");
        drop(store);
        dir.finish();
    }
}

#[test]
fn a_file_the_engine_opens_read_only_is_refused() {
    let at = compartment(18);
    let (dir, root) = stored("a_file_the_engine_opens_read_only", at, b"r");
    let path = open(&root).path(at);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).expect("set 0400");
    let store = open(&root);
    for refused in [
        store.get(at, &ContentHash::of(b"r")).map(|_| ()),
        store.put(at, b"s").map(|_| ()),
    ] {
        let refused = refused.expect_err("a read-only file is refused");
        assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
        assert!(refused.detail().contains("Unsupported"), "{refused}");
        assert!(
            !refused.detail().contains(&*root.to_string_lossy()),
            "{refused}"
        );
    }
    assert_eq!(store.fault(), None);
    for suffix in ["-wal", "-shm"] {
        assert!(
            !crate::file::sidecar(&path, suffix).exists(),
            "the refusal leaves no {suffix} file"
        );
    }
    drop(store);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set 0600");
    assert_eq!(
        open(&root).get(at, &ContentHash::of(b"r")),
        Ok(Some(b"r".to_vec()))
    );
    dir.finish();
}

#[test]
fn a_built_file_holds_the_tickets_layout() {
    let at = compartment(20);
    let (dir, root) = stored("a_built_file_holds_the_tickets_layout", at, b"l");
    let path = open(&root).path(at);
    let connection =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("open the closed file");
    let pragma = |name: &str| -> i64 {
        connection
            .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
            .expect("read a pragma")
    };
    assert_eq!(pragma("application_id"), 1_416_586_306);
    assert_eq!(pragma("user_version"), 1);
    assert_eq!(pragma("page_size"), 512);
    let mode: String = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("read the journal mode");
    assert_eq!(mode, "wal");
    let mut statement = connection
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
        .expect("prepare the schema read");
    type Row = (String, String, String, Option<String>);
    let rows: Vec<Row> = statement
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .expect("read the schema")
        .collect::<Result<_, _>>()
        .expect("read every schema row");
    let row = |kind: &str, name: &str, table: &str, sql: Option<&str>| -> Row {
        (
            kind.to_owned(),
            name.to_owned(),
            table.to_owned(),
            sql.map(str::to_owned),
        )
    };
    assert_eq!(
        rows,
        [
            row("index", "sqlite_autoindex_blob_1", "blob", None),
            row(
                "table",
                "blob",
                "blob",
                Some(
                    "CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32), data BLOB NOT NULL) STRICT"
                )
            ),
            row(
                "table",
                "meta",
                "meta",
                Some(
                    "CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), compartment BLOB NOT NULL CHECK (length(compartment) = 16)) STRICT"
                )
            ),
        ]
    );
    let meta: Vec<u8> = connection
        .query_row("SELECT compartment FROM meta WHERE id = 1", [], |row| {
            row.get(0)
        })
        .expect("read the meta row");
    assert_eq!(meta, at.scope().to_bytes());
    drop(statement);
    drop(connection);
    dir.finish();
}

fn rewrite_meta(path: &Path, sql: &str) {
    let connection = rusqlite::Connection::open(path).expect("open the file for the fixture");
    connection
        .execute_batch("PRAGMA writable_schema = ON")
        .expect("allow schema edits");
    connection
        .execute(
            "UPDATE sqlite_schema SET sql = ?1 WHERE name = 'meta'",
            [sql],
        )
        .expect("rewrite the meta table's text");
}

#[test]
fn a_null_meta_compartment_is_refused() {
    const LOOSE: &str = "CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), compartment)";
    let strict = crate::file::LAYOUT
        .lines()
        .nth(1)
        .expect("the meta table's text");
    let strict = strict
        .strip_suffix(';')
        .expect("a statement ends with a semicolon");
    let (at, other) = (compartment(21), compartment(22));
    let (dir, root) = stored("a_null_meta_compartment_is_refused", at, b"m");
    made_store(&dir, &root, &[other]);
    assert_eq!(open(&root).put(other, b"o"), Ok(ContentHash::of(b"o")));
    let path = open(&root).path(at);
    rewrite_meta(&path, LOOSE);
    rusqlite::Connection::open(&path)
        .expect("open the loosened file")
        .execute_batch("UPDATE meta SET compartment = NULL")
        .expect("plant a NULL compartment");
    rewrite_meta(&path, strict);
    let store = open(&root);
    let connection = open_file(&path).expect("open the file");
    assert_eq!(store.adopt(at, connection), Err(OpenError::Meta));
    for refused in [
        store.get(at, &ContentHash::of(b"m")).map(|_| ()),
        store.put(at, b"n").map(|_| ()),
    ] {
        let refused = refused.expect_err("a NULL compartment is refused");
        assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
        assert!(refused.detail().contains("Meta"), "{refused}");
    }
    assert_eq!(store.fault(), None);
    assert_eq!(
        store.get(other, &ContentHash::of(b"o")),
        Ok(Some(b"o".to_vec()))
    );
    drop(store);
    dir.finish();
}

#[test]
fn adopt_refuses_a_connection_whose_file_moved() {
    let at = compartment(23);
    let (dir, root) = stored("adopt_refuses_a_connection_whose_file_moved", at, b"old");
    let stale = open_file(&open(&root).path(at)).expect("open the old file");
    made_store(&dir, &dir.join("away"), &[at]);
    fs::rename(&root, dir.join("away")).expect("move the old root away");
    dir.made_dir(dir.join("away"));
    assert_eq!(
        FsBlobStore::create(&root, Durability::Full)
            .expect("create a new root at the same path")
            .put(at, b"new"),
        Ok(ContentHash::of(b"new"))
    );
    dir.remade_dir(&root);
    let store = open(&root);
    assert_eq!(store.adopt(at, stale), Err(OpenError::OtherFile));
    for suffix in crate::file::ENGINE_FILES {
        let name = crate::file::sidecar(&store.path(at), suffix);
        assert!(
            fs::symlink_metadata(&name)
                .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
            "the refused connection left no {suffix} in the new root"
        );
    }
    drop(store);
    let fresh = open(&root);
    assert_eq!(
        fresh.get(at, &ContentHash::of(b"new")),
        Ok(Some(b"new".to_vec()))
    );
    assert_eq!(fresh.get(at, &ContentHash::of(b"old")), Ok(None));
    drop(fresh);
    dir.finish();
}

#[test]
fn adopt_reads_the_file_name_past_a_temp_table_of_the_pragmas_name() {
    let at = compartment(25);
    let (dir, root) = stored("adopt_reads_the_file_name_past_a_temp_table", at, b"t");
    let second = dir.join("second");
    made_store(&dir, &second, &[at]);
    assert_eq!(
        created(&dir, &second, Durability::Full).put(at, b"s"),
        Ok(ContentHash::of(b"s"))
    );
    let store = open(&root);
    let shadowed = open_file(&store.path(at)).expect("open the file");
    shadowed
        .execute_batch("CREATE TEMP TABLE pragma_database_list (x)")
        .expect("make a temp table of the pragma's name");
    assert_eq!(
        store.adopt(at, shadowed),
        Err(OpenError::Unsupported {
            check: "check the temporary schema"
        }),
        "the file's own connection reaches the temp-schema check"
    );
    let expected = store.path(at);
    let foreign = open_file(&open(&second).path(at)).expect("open the second root's file");
    foreign
        .execute("CREATE TEMP TABLE pragma_database_list (name, file)", [])
        .expect("make a temp table of the pragma's name");
    foreign
        .execute(
            "INSERT INTO temp.pragma_database_list VALUES ('main', ?1)",
            [expected.to_str().expect("a UTF-8 path")],
        )
        .expect("plant the recipient's path");
    assert_eq!(
        store.adopt(at, foreign),
        Err(OpenError::OtherFile),
        "a temp table supplies no file name"
    );
    assert_eq!(store.put(at, b"u"), Ok(ContentHash::of(b"u")));
    drop(store);
    assert_eq!(open(&second).get(at, &ContentHash::of(b"u")), Ok(None));
    dir.finish();
}

#[test]
fn adopt_accepts_its_file_under_a_root_whose_name_is_no_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let at = compartment(24);
    let dir = fresh("adopt_accepts_a_root_whose_name_is_no_utf8");
    let root = dir.join(std::ffi::OsStr::from_bytes(b"root-\xff"));
    made_store(&dir, &root, &[at]);
    assert_eq!(
        created(&dir, &root, Durability::Full).put(at, b"u"),
        Ok(ContentHash::of(b"u"))
    );
    let store = open(&root);
    let connection = open_file(&store.path(at)).expect("open the file");
    store
        .adopt(at, connection)
        .expect("the compartment's own file adopts");
    assert_eq!(
        store.get(at, &ContentHash::of(b"u")),
        Ok(Some(b"u".to_vec()))
    );
    drop(store);
    dir.finish();
}

#[test]
fn adopt_refuses_a_utf16_connection_on_a_root_whose_name_reads_as_another_root() {
    use std::os::unix::ffi::OsStrExt;
    let at = compartment(26);
    let dir = fresh("adopt_refuses_a_utf16_connection_on_another_root");
    // SQLite reads the lone 0xA9 byte as U+00A9, whose UTF-8 encoding (C2 A9) is the suffix of `spelled`.
    let lone = dir.join(std::ffi::OsStr::from_bytes(b"root-\xa9"));
    let spelled = dir.join(std::ffi::OsStr::from_bytes(b"root-\xc2\xa9"));
    for (root, bytes) in [(&lone, b"lone"), (&spelled, b"utf8")] {
        made_store(&dir, root, &[at]);
        assert_eq!(
            created(&dir, root, Durability::Full).put(at, bytes),
            Ok(ContentHash::of(bytes))
        );
    }
    let store = open(&spelled);
    let foreign = open_file(&open(&lone).path(at)).expect("open the other root's file");
    foreign
        .execute_batch("PRAGMA encoding = 'UTF-16le'")
        .expect("make the connection's text UTF-16 before its schema loads");
    assert_eq!(store.adopt(at, foreign), Err(OpenError::OtherFile));
    let own = open_file(&open(&lone).path(at)).expect("open the lone root's file");
    own.execute_batch("PRAGMA encoding = 'UTF-16le'")
        .expect("make the connection's text UTF-16");
    assert_eq!(
        open(&lone).adopt(at, own),
        Err(OpenError::OtherFile),
        "a converted name is refused on its own root as well"
    );
    assert_eq!(store.put(at, b"kept"), Ok(ContentHash::of(b"kept")));
    assert_eq!(
        store.get(at, &ContentHash::of(b"utf8")),
        Ok(Some(b"utf8".to_vec()))
    );
    assert_eq!(store.get(at, &ContentHash::of(b"lone")), Ok(None));
    drop(store);
    let other = open(&lone);
    assert_eq!(other.get(at, &ContentHash::of(b"kept")), Ok(None));
    assert_eq!(
        other.get(at, &ContentHash::of(b"lone")),
        Ok(Some(b"lone".to_vec()))
    );
    drop(other);
    dir.finish();
}

#[test]
fn an_error_takes_the_class_of_its_primary_code() {
    use crate::error::{ErrorClass, Fault};
    for (code, class) in [
        (5, ErrorClass::Busy),
        (6, ErrorClass::Busy),
        (261, ErrorClass::Busy),
        (262, ErrorClass::Busy),
        (13, ErrorClass::Full),
        (10, ErrorClass::Io),
        (1034, ErrorClass::Io),
        (11, ErrorClass::Corrupt),
        (267, ErrorClass::Corrupt),
        (26, ErrorClass::Corrupt),
        (1, ErrorClass::Other),
        (19, ErrorClass::Other),
        (531, ErrorClass::Other),
        (14, ErrorClass::Other),
        (18, ErrorClass::Other),
        (0, ErrorClass::Other),
    ] {
        assert_eq!(ErrorClass::of_code(code), class, "engine code {code}");
    }
    for (number, class) in [
        (28, ErrorClass::Full),
        (122, ErrorClass::Full),
        (5, ErrorClass::Io),
        (13, ErrorClass::Io),
        (2, ErrorClass::Io),
    ] {
        let fault = Fault::io("a step", &std::io::Error::from_raw_os_error(number));
        assert_eq!(
            (fault.class, fault.code),
            (class, number),
            "error number {number}"
        );
        assert_eq!(
            fault.to_string(),
            format!("a step failed: {class} error, code {number}")
        );
    }
    let texts = [
        (ErrorClass::Busy, "busy"),
        (ErrorClass::Full, "full"),
        (ErrorClass::Io, "I/O"),
        (ErrorClass::Corrupt, "corrupt"),
        (ErrorClass::Other, "other"),
    ];
    for (class, text) in texts {
        assert_eq!(class.to_string(), text);
    }
}

#[test]
fn a_locked_upsert_after_the_write_began_quarantines_the_handle() {
    use rusqlite::{Connection, OpenFlags};
    let at = compartment(25);
    let (dir, root) = stored("a_locked_upsert_after_the_write_began", at, b"warm");
    let store = open(&root);
    let path = store.path(at);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
    let peer = Connection::open_with_flags(&path, flags).expect("open the peer");
    let adopted = Connection::open_with_flags(&path, flags).expect("open the adopted connection");
    store.adopt(at, adopted).expect("adopt the connection");
    let mut statement = peer.prepare("SELECT id FROM blob").expect("prepare a read");
    let mut rows = statement.query([]).expect("start the read");
    assert!(rows.next().expect("step the read").is_some());
    let error = store
        .put(at, b"fresh")
        .expect_err("the peer's read holds the table's lock");
    assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
    assert_eq!(
        error.detail(),
        "write the payload failed: busy error, code 262"
    );
    let fault = store
        .fault()
        .expect("a locked upsert is no busy start, so it quarantines");
    assert_eq!(fault.step, "write the payload", "{fault}");
    drop(rows);
    drop(statement);
    drop((store, peer));
    assert_eq!(open(&root).get(at, &ContentHash::of(b"fresh")), Ok(None));
    dir.finish();
}

#[test]
fn the_log_of_an_open_compartment_stays_near_the_engines_checkpoint_threshold() {
    const MIB: usize = 1 << 20;
    let at = compartment(26);
    let (dir, root) = stored("the_log_of_an_open_compartment", at, b"warm");
    let store = open(&root);
    let log = crate::file::sidecar(&store.path(at), "-wal");
    for fill in 1..=4_u8 {
        let bytes = vec![fill; MIB];
        assert_eq!(store.put(at, &bytes), Ok(ContentHash::of(&bytes)));
    }
    let len = fs::metadata(&log).expect("stat the open log").len();
    assert!(
        len > MIB as u64 && len < 2 * MIB as u64,
        "after four puts of 1 MiB the open log holds {len} bytes: the engine's automatic checkpoint lets each commit start the log again"
    );
    drop(store);
    dir.finish();
}

#[test]
fn a_teardown_removes_the_names_it_recorded_and_leaves_what_they_point_to() {
    let outside = fresh("a_teardown_outside");
    let sentinel = outside.made_file(outside.join("sentinel"));
    fs::write(&sentinel, b"kept").expect("write the sentinel");
    let outside_dir = outside.owner_dir(outside.join("kept"));
    let dir = fresh("a_teardown_removes_the_names_it_recorded");
    std::os::unix::fs::symlink(&outside_dir, dir.made_file(dir.join("dir-link")))
        .expect("link to a directory outside the case");
    std::os::unix::fs::symlink(&sentinel, dir.made_file(dir.join("file-link")))
        .expect("link to a file outside the case");
    dir.made_file(dir.join("never-made"));
    let case = dir.to_path_buf();
    dir.finish();
    assert!(!case.exists(), "the teardown removed the case's directory");
    assert_eq!(fs::read(&sentinel).expect("read the sentinel"), b"kept");
    assert!(outside_dir.is_dir(), "the linked directory stays");
    outside.finish();
}

#[test]
fn a_teardown_that_meets_an_entry_it_did_not_record_fails_and_leaves_it() {
    let dir = fresh("a_teardown_that_meets_an_entry_it_did_not_record");
    let sub = dir.owner_dir(dir.join("sub"));
    let known = dir.made_file(sub.join("known"));
    fs::write(&known, b"known").expect("write a recorded file");
    let stranger = sub.join("stranger");
    fs::write(&stranger, b"stranger").expect("write a file the case leaves unrecorded");
    let case = dir.to_path_buf();
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dir.finish()))
        .expect_err("the teardown fails");
    let text = failed
        .downcast_ref::<String>()
        .expect("a formatted panic message");
    assert!(
        text.contains(&format!("{sub:?}")),
        "the failure names the directory: {text}"
    );
    assert!(!known.exists(), "the recorded file is unlinked");
    assert_eq!(fs::read(&stranger).expect("read the stranger"), b"stranger");
    assert!(case.is_dir(), "the case's directory stays");
    fs::remove_file(&stranger).expect("remove the stranger by name");
    fs::remove_dir(&sub).expect("remove the emptied directory");
    fs::remove_dir(&case).expect("remove the case's directory");
}

#[test]
fn a_teardown_forgets_a_planted_child_when_its_parent_is_planted() {
    let dir = fresh("a_teardown_forgets_a_planted_child");
    let parent = dir.owner_dir(dir.join("parent"));
    let child = parent.join("child");
    fs::File::create_new(&child).expect("make the child file");
    dir.planted(&child);
    fs::remove_file(&child).expect("remove the child file");
    fs::remove_dir(&parent).expect("remove the empty parent directory");
    fs::File::create_new(&parent).expect("make a file at the parent's name");
    dir.planted(&parent);

    let case = dir.to_path_buf();
    dir.finish();
    assert!(!case.exists(), "the teardown removed the case's directory");
}

#[test]
fn a_teardown_refuses_a_planted_entry_that_left_its_name_or_changed_its_type() {
    for (link_recorded, replaced) in [(true, true), (false, true), (true, false)] {
        let dir = fresh("a_teardown_refuses_a_changed_planted_entry");
        let kept = dir.join("a-kept");
        fs::File::create_new(&kept).expect("make a recorded file");
        let (planted, other) = (dir.join("planted"), dir.join("other"));
        let (link, file) = if link_recorded {
            (&planted, &other)
        } else {
            (&other, &planted)
        };
        std::os::unix::fs::symlink(&kept, link).expect("make a link");
        fs::File::create_new(file).expect("make a regular file");
        dir.planted(&planted);
        dir.planted(&kept);
        let (from, stands) = if replaced {
            (&other, &planted)
        } else {
            (&planted, &other)
        };
        fs::rename(from, stands).expect("move one entry to the other's name");
        let case = dir.to_path_buf();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dir.finish()))
            .expect_err("the teardown refuses the planted name");
        let text = failed
            .downcast_ref::<String>()
            .expect("a formatted panic message");
        assert!(
            text.contains(&format!("{planted:?}")),
            "the failure names the entry: {text}"
        );
        let found = fs::symlink_metadata(stands).expect("the moved entry stands");
        assert_eq!(
            found.is_symlink(),
            link_recorded != replaced,
            "the moved entry keeps its type"
        );
        assert!(kept.is_file(), "the recorded file stands");
        fs::remove_file(stands).expect("remove the moved entry by name");
        fs::remove_file(&kept).expect("remove the recorded file by name");
        fs::remove_dir(&case).expect("remove the case's directory");
    }
}

#[test]
fn a_case_under_a_linked_ancestor_removes_only_what_it_made() {
    let outside = fresh("a_linked_ancestor_outside");
    let elsewhere = outside.owner_dir(outside.join("elsewhere"));
    let sentinel = outside.made_file(elsewhere.join("sentinel"));
    fs::write(&sentinel, b"kept").expect("write the sentinel");
    let dir = fresh("a_case_under_a_linked_ancestor");
    let ancestor = dir.made_file(dir.join("ancestor"));
    std::os::unix::fs::symlink(&elsewhere, &ancestor).expect("link the ancestor elsewhere");
    let inner = Scratch::new(&ancestor, "inner", None);
    fs::write(inner.made_file(inner.join("made")), b"made").expect("write a file");
    let made: Vec<_> = fs::read_dir(&elsewhere)
        .expect("read the link's target")
        .map(|entry| entry.expect("an entry").file_name())
        .filter(|name| name != "sentinel")
        .collect();
    assert_eq!(
        made.len(),
        1,
        "the inner case's directory stands in the target"
    );
    inner.finish();
    assert_eq!(fs::read(&sentinel).expect("read the sentinel"), b"kept");
    let left: Vec<_> = fs::read_dir(&elsewhere)
        .expect("read the link's target")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(
        left,
        ["sentinel"],
        "the teardown removed what the case made"
    );
    dir.finish();
    assert!(elsewhere.is_dir(), "the link's target stays");
    outside.finish();
}

#[test]
fn the_length_check_refuses_a_file_the_engine_can_read_as_empty() {
    use crate::file::BOUND;
    const LONGEST: u64 = BOUND.longest;
    let length = |len| BOUND.length(len);
    // The engine's page count at its smallest page: the length rounded up to 512-byte pages, cut to 32 bits.
    let pages = |len: u64| len.div_ceil(512) % (1 << 32);
    assert_eq!(LONGEST, (1 << 41) - 512);
    assert_ne!(
        pages(LONGEST),
        0,
        "the longest passed file counts its pages"
    );
    assert_eq!(pages(LONGEST + 1), 0, "one byte more counts 0 pages");
    assert_eq!(pages(1 << 41), 0, "2^41 bytes count 0 pages");
    for len in [0, 1] {
        assert_eq!(
            length(len),
            Err(OpenError::ApplicationId { found: 0 }),
            "{len}"
        );
    }
    for len in [2, 1024, LONGEST - 1, LONGEST] {
        assert_eq!(length(len), Ok(()), "{len}");
    }
    for len in [LONGEST + 1, (1 << 41) - 1, 1 << 41, (1 << 41) + 1, u64::MAX] {
        assert_eq!(length(len), Err(OpenError::Length { found: len }), "{len}");
    }
}

#[test]
fn a_released_close_copies_no_frame_and_removes_only_an_idle_log() {
    use rusqlite::config::DbConfig;

    use crate::file::{release, sidecar};
    let dir = fresh("released-close");
    let path = dir.made_database(dir.join("file.db"));
    rusqlite::Connection::open(&path)
        .and_then(|made| {
            made.execute_batch(
                "PRAGMA journal_mode = WAL; CREATE TABLE t (x); INSERT INTO t VALUES (1);",
            )
        })
        .expect("make a file in the write-ahead log mode");
    let [log, index] = ["-wal", "-shm"].map(|suffix| sidecar(&path, suffix));
    let held = |connection: &rusqlite::Connection| {
        connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("hold the close checkpoint");
        let _: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("read the file");
    };
    let before = fs::read(&path).expect("read the file");
    let refused = open_file(&path).expect("open the file");
    held(&refused);
    open_file(&path)
        .and_then(|peer| {
            peer.execute_batch("INSERT INTO t VALUES (2);")
                .map_err(OpenError::engine("commit as a peer"))
        })
        .expect("a peer commits after the refused connection read the file");
    let frames = fs::read(&log).expect("read the log");
    assert!(!frames.is_empty(), "the peer's frames wait in the log");
    release(&refused);
    drop(refused);
    assert!(
        fs::read(&path).expect("read the file") == before,
        "the close copies no frame"
    );
    assert!(
        fs::read(&log).expect("read the log") == frames,
        "the log keeps the frames"
    );
    assert!(
        index.exists(),
        "the index stays beside a log that holds frames"
    );
    let control = open_file(&path).expect("open the file");
    let _: i64 = control
        .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
        .expect("read the rows");
    drop(control);
    assert!(
        fs::read(&path).expect("read the file") != before,
        "the control: a close with its checkpoint copies the frames"
    );
    let before = fs::read(&path).expect("read the file");
    let refused = open_file(&path).expect("open the file");
    held(&refused);
    assert!(
        log.exists() && index.exists(),
        "the open made a log and an index"
    );
    release(&refused);
    drop(refused);
    assert!(
        fs::read(&path).expect("read the file") == before,
        "the file's bytes stay"
    );
    assert!(
        !log.exists() && !index.exists(),
        "the last close with no frame waiting removes the log and index"
    );
    dir.finish();
}

const PEER: &str = "tod-blob-fs-lock-peer=";

/// `peer_path` returns the path named by the first `PEER`-prefixed argument, or `None` if no argument has
/// that prefix. A child opens the path as a peer file with `Connection::open_with_flags` or as a store root
/// with `open`. The path must resolve beneath the unit tests' scratch base before the engine opens it.
fn peer_path() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let argument =
        std::env::args_os().find(|argument| argument.as_bytes().starts_with(PEER.as_bytes()))?;
    let path = Path::new(std::ffi::OsStr::from_bytes(
        &argument.as_bytes()[PEER.len()..],
    ));
    let base = fs::canonicalize(SCRATCH_BASE).expect("resolve the scratch base");
    let resolved = fs::canonicalize(path).expect("resolve the peer's file");
    assert!(
        resolved.starts_with(&base) && resolved != base,
        "the peer's file {} lies outside the scratch base {}",
        resolved.display(),
        base.display()
    );
    Some(resolved)
}

/// The repair of an engine file's mode runs while a second handle of the same process holds the writer's
/// lock through the compartment's index. The call takes the metadata of the index from when it stood empty,
/// as a lazy open that read it in the engine's create window does, and finds it at 0600 with the index's
/// bytes. A descriptor opened and closed on the index there would release every POSIX lock the process
/// holds on it, so a peer process would take the writer's lock; the peer finds it busy, and the handle then
/// commits.
#[test]
fn the_repair_of_a_mode_keeps_the_locks_a_handle_holds_on_the_index() {
    use rusqlite::config::DbConfig;
    use rusqlite::{Connection, OpenFlags, params};

    use crate::file::{owner_only, sidecar};
    const CASE: &str = "tests::the_repair_of_a_mode_keeps_the_locks_a_handle_holds_on_the_index";
    if let Some(path) = peer_path() {
        let peer = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .expect("open the file as a peer");
        peer.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("hold the peer's close checkpoint");
        peer.busy_timeout(std::time::Duration::ZERO)
            .expect("ask once for the lock");
        let taken = peer.execute_batch("BEGIN IMMEDIATE").is_ok();
        println!(
            "peer: {}",
            if taken {
                "took the writer's lock"
            } else {
                "busy"
            }
        );
        return;
    }
    let home = compartment(41);
    let dir = fresh("repair-keeps-locks");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    let (first, second) = (b"first".as_slice(), b"second".as_slice());
    let made = created(&dir, &root, Durability::Full);
    assert_eq!(made.put(home, first), Ok(ContentHash::of(first)));
    drop(made);
    let store = open(&root);
    let path = store.path(home);
    let index = sidecar(&path, "-shm");
    assert!(!index.exists(), "the last close removed the index");
    fs::File::create(&index).expect("make an empty index");
    fs::set_permissions(&index, fs::Permissions::from_mode(0o600)).expect("set 0600");
    let empty = fs::symlink_metadata(&index).expect("read the empty index");
    assert_eq!(
        store.get(home, &ContentHash::of(first)),
        Ok(Some(first.to_vec()))
    );
    let held = |sql: &str| {
        let state = store.lock();
        let connection = &state.open[&home].connection;
        connection
            .execute(
                sql,
                params![&ContentHash::of(second).as_bytes()[..], second],
            )
            .map(|_| ())
    };
    store.lock().open[&home]
        .connection
        .execute_batch("BEGIN IMMEDIATE")
        .expect("take the writer's lock");
    let now = fs::symlink_metadata(&index).expect("read the index");
    assert!(
        now.len() > 0 && now.ino() == empty.ino(),
        "the engine maps the same index"
    );
    assert_eq!(
        owner_only(&index, &empty),
        Ok(()),
        "an index at 0600 with bytes passes"
    );
    let mut tagged = std::ffi::OsString::from(PEER);
    tagged.push(&path);
    let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", CASE, "--nocapture", "--test-threads=1"])
        .arg(tagged)
        .output()
        .expect("run the peer");
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "the peer runs: {said}");
    assert!(
        said.contains("peer: busy"),
        "the handle keeps the writer's lock: {said}"
    );
    held("INSERT INTO blob (hash, data) VALUES (?1, ?2)").expect("write through the handle");
    store.lock().open[&home]
        .connection
        .execute_batch("COMMIT")
        .expect("commit through the handle");
    drop(store);
    let reader = open(&root);
    for bytes in [first, second] {
        assert_eq!(
            reader.get(home, &ContentHash::of(bytes)),
            Ok(Some(bytes.to_vec()))
        );
    }
    drop(reader);
    dir.finish();
}

/// `owner_only` gives 0600 by path to an empty file of one link that the first metadata read found, a file
/// at 0000 included, which no open of its owner could read or write; it passes a name that vanished and
/// refuses a file that meanwhile holds bytes at another mode, a replaced file and a second link.
#[test]
fn the_repair_of_a_mode_sets_0600_by_path_and_checks_the_file() {
    use crate::file::owner_only;
    let dir = fresh("repair-by-path");
    let at = dir.made_file(dir.join("index"));
    let mode = |at: &Path| fs::symlink_metadata(at).expect("stat").permissions().mode() & 0o777;
    let planted = |bits: u32| {
        fs::File::create(&at).expect("make the file");
        fs::set_permissions(&at, fs::Permissions::from_mode(bits)).expect("set the mode");
        fs::symlink_metadata(&at).expect("read the file")
    };
    let refused = Err(OpenError::unsupported("check that the files write"));
    for bits in [0o000, 0o200, 0o400] {
        let found = planted(bits);
        assert_eq!(owner_only(&at, &found), Ok(()), "{bits:03o}");
        assert_eq!(mode(&at), 0o600, "{bits:03o}: 0600");
        fs::remove_file(&at).expect("remove the file");
    }
    let found = planted(0o400);
    fs::remove_file(&at).expect("remove the file");
    assert_eq!(owner_only(&at, &found), Ok(()), "a vanished name passes");
    assert!(!at.exists(), "the vanished name stays absent");
    for bits in [0o400, 0o600] {
        let found = planted(0o400);
        fs::set_permissions(&at, fs::Permissions::from_mode(0o600)).expect("set 0600");
        fs::write(&at, b"index").expect("write bytes");
        fs::set_permissions(&at, fs::Permissions::from_mode(bits)).expect("set the mode");
        let expected = if bits == 0o600 {
            Ok(())
        } else {
            refused.clone()
        };
        assert_eq!(owner_only(&at, &found), expected, "bytes at {bits:03o}");
        assert_eq!(mode(&at), bits, "bytes at {bits:03o}: the mode stays");
        assert_eq!(fs::read(&at).expect("read"), b"index", "the bytes stay");
        fs::set_permissions(&at, fs::Permissions::from_mode(0o600)).expect("set 0600");
        fs::remove_file(&at).expect("remove the file");
    }
    let found = planted(0o400);
    let other = dir.made_file(dir.join("other"));
    fs::File::create(&other).expect("make another file");
    fs::rename(&other, &at).expect("replace the file");
    assert_ne!(fs::symlink_metadata(&at).expect("stat").ino(), found.ino());
    assert_eq!(owner_only(&at, &found), refused, "a replaced file");
    fs::remove_file(&at).expect("remove the file");
    let found = planted(0o400);
    let link = dir.made_file(dir.join("link"));
    fs::hard_link(&at, &link).expect("link the file");
    assert_eq!(owner_only(&at, &found), refused, "a second link");
    assert_eq!(mode(&at), 0o400, "a linked file keeps its mode");
    for name in [&at, &link] {
        fs::remove_file(name).expect("remove the file");
    }
    dir.finish();
}

/// The lazy open and `adopt` set the engine's page limit at the length bound in pages, and an adopted
/// connection keeps a lower limit of its own. Under a lowered limit a put that would grow the file past it
/// fails as a full file ahead of its commit, and a new handle opens the compartment and reads the earlier
/// payloads.
#[test]
fn a_put_past_the_page_limit_fails_and_the_compartment_reopens() {
    use crate::ErrorClass;
    use crate::file::BOUND;
    let bound = BOUND.pages(1024);
    assert_eq!(
        bound,
        (1 << 31) - 1,
        "the length bound in whole pages of 1,024 bytes"
    );
    let limit = |connection: &rusqlite::Connection| -> i64 {
        connection
            .query_row("PRAGMA max_page_count", [], |row| row.get(0))
            .expect("read the page limit")
    };
    let home = compartment(42);
    let dir = fresh("page-limit");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    let (first, second) = (b"first".as_slice(), b"second".as_slice());
    let large = vec![7_u8; 64 * 1024];
    let made = created(&dir, &root, Durability::Full);
    assert_eq!(made.put(home, first), Ok(ContentHash::of(first)));
    assert_eq!(pragma(&made, home, "max_page_count"), bound, "a lazy open");
    let path = made.path(home);
    drop(made);
    let store = open(&root);
    let raised = open_file(&path).expect("open the file");
    assert!(
        limit(&raised) > bound,
        "the engine's default limit passes the bound"
    );
    store.adopt(home, raised).expect("adopt a connection");
    assert_eq!(store.put(home, b"between"), Ok(ContentHash::of(b"between")));
    assert_eq!(
        pragma(&store, home, "max_page_count"),
        bound,
        "adopt lowers it"
    );
    drop(store);
    let store = open(&root);
    let lowered = open_file(&path).expect("open the file");
    let pages: i64 = lowered
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("count the file's pages");
    lowered
        .execute_batch(&format!("PRAGMA max_page_count = {}", pages + 2))
        .expect("lower the page limit");
    store.adopt(home, lowered).expect("adopt a connection");
    assert_eq!(
        pragma(&store, home, "max_page_count"),
        pages + 2,
        "adopt keeps it"
    );
    assert_eq!(store.put(home, second), Ok(ContentHash::of(second)));
    assert_eq!(
        pragma(&store, home, "max_page_count"),
        pages + 2,
        "a put keeps the adopted connection's lower limit"
    );
    let refused = store
        .put(home, &large)
        .expect_err("a put past the limit fails");
    assert_eq!(refused.kind(), PortErrorKind::Unavailable, "{refused}");
    assert!(
        refused
            .detail()
            .contains("write the payload failed: full error"),
        "{refused}"
    );
    let fault = store.fault().expect("a full file quarantines the handle");
    assert_eq!(fault.class, ErrorClass::Full, "{fault}");
    drop(store);
    let reader = open(&root);
    for bytes in [first, second] {
        assert_eq!(
            reader.get(home, &ContentHash::of(bytes)),
            Ok(Some(bytes.to_vec())),
            "an earlier payload"
        );
    }
    assert_eq!(reader.get(home, &ContentHash::of(&large)), Ok(None));
    assert_eq!(reader.put(home, &large), Ok(ContentHash::of(&large)));
    drop(reader);
    dir.finish();
}

/// `SMALL` scales down the production bound so the test can fill a compartment to its page cap.
const SMALL: crate::file::Bound = crate::file::Bound {
    longest: (256 << 10) - 512,
    most: 256,
};

/// `bounded` opens the store at `root` with the small bound.
fn bounded(root: &Path) -> FsBlobStore {
    let mut store = open(root);
    store.bound = SMALL;
    store
}

/// A payload of `len` bytes that the counter `n` makes distinct.
fn numbered(n: usize, len: usize) -> Vec<u8> {
    let mut payload = vec![0x5A_u8; len];
    payload[..8].copy_from_slice(&(n as u64).to_le_bytes());
    payload
}

/// `filled` adopts a connection on the compartment's file at `path` whose chunk size is `chunk`, under the
/// small bound, and puts payloads of 4,000 bytes until a put is refused at the page cap with the port's error
/// for a full store; it adds each acknowledged payload to `acknowledged`. The adopted connection then
/// checkpoints and the handle is dropped; `filled` finds the file's length equal to its page count times its
/// page size, since the store clears the chunk size, and at or under the bound.
fn filled(root: &Path, path: &Path, chunk: u64, acknowledged: &mut Vec<Vec<u8>>) {
    let home = acknowledged_home();
    let store = bounded(root);
    store
        .adopt(home, chunked(path, chunk))
        .expect("adopt the chunked connection");
    let refused = loop {
        assert!(acknowledged.len() < 1024, "a put meets the cap");
        let payload = numbered(acknowledged.len(), 4000);
        match store.put(home, &payload) {
            Ok(hash) => {
                assert_eq!(hash, ContentHash::of(&payload));
                acknowledged.push(payload);
            }
            Err(error) => break error,
        }
    };
    assert_eq!(refused.kind(), PortErrorKind::Unavailable, "{refused}");
    assert!(
        refused
            .detail()
            .contains("write the payload failed: full error"),
        "{refused}"
    );
    checkpoint(&store, home);
    let used = pragma(&store, home, "page_count") * pragma(&store, home, "page_size");
    drop(store);
    let len = fs::metadata(path).expect("read the file's length").len();
    assert_eq!(
        Some(len),
        u64::try_from(used).ok(),
        "the store's connection rounds the file to no chunk"
    );
    assert!(
        len <= SMALL.longest,
        "the file stays at or under the bound: {len}"
    );
}

/// `chunked` opens a connection on the compartment's file at `path` and sets its chunk size to `chunk` bytes.
fn chunked(path: &Path, chunk: u64) -> rusqlite::Connection {
    let connection = open_file(path).expect("open the file");
    let mut size = i32::try_from(chunk).expect("a chunk size is a C int");
    connection
        .file_control(
            Some(rusqlite::MAIN_DB),
            rusqlite::FileControl::ChunkSize(&mut size),
        )
        .expect("set the chunk size");
    connection
}

/// `checkpoint` copies the log of the handle's connection on `home` into the file and truncates the log.
fn checkpoint(store: &FsBlobStore, home: CompartmentId) {
    let busy: i64 = store.lock().open[&home]
        .connection
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .expect("checkpoint through the handle's connection");
    assert_eq!(busy, 0, "the checkpoint completes");
}

/// The compartment the cases of a chunked connection fill.
fn acknowledged_home() -> CompartmentId {
    compartment(43)
}

/// `reads_all` opens the compartment through a new handle's lazy open and through a second handle's `adopt`,
/// under the small bound, and each reads every acknowledged payload byte for byte.
fn reads_all(root: &Path, path: &Path, acknowledged: &[Vec<u8>]) {
    let home = acknowledged_home();
    let lazy = bounded(root);
    let adopting = bounded(root);
    adopting
        .adopt(home, open_file(path).expect("open the file"))
        .expect("adopt the filled file");
    for reader in [&lazy, &adopting] {
        for bytes in acknowledged {
            assert_eq!(
                reader.get(home, &ContentHash::of(bytes)),
                Ok(Some(bytes.clone())),
                "an acknowledged payload"
            );
        }
    }
}

/// An adopted connection with a chunk size of 64 KiB puts payloads until a put is refused at the page cap,
/// checkpoints, and is dropped; a new handle then opens the compartment lazily, and a second one adopts it,
/// and each reads every acknowledged payload byte for byte. The store clears the chunk size, so the file at
/// the cap is its pages alone and stays at or under the bound.
#[test]
fn a_file_filled_to_the_cap_through_a_chunked_connection_reopens() {
    let home = acknowledged_home();
    let dir = fresh("chunked-cap");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    let first = b"first".to_vec();
    let mut made = created(&dir, &root, Durability::Full);
    made.bound = SMALL;
    assert_eq!(made.put(home, &first), Ok(ContentHash::of(&first)));
    let path = made.path(home);
    drop(made);
    let mut acknowledged = vec![first];
    filled(&root, &path, 64 << 10, &mut acknowledged);
    reads_all(&root, &path, &acknowledged);
    dir.finish();
}

/// Connections whose chunk sizes differ fill the compartment in turn to the page cap, each on a new handle.
/// The store clears each connection's chunk size, so no checkpoint leaves a rounded tail for the next
/// connection to fill or to round up again, and the file stays at or under the bound.
#[test]
fn chunked_connections_in_turn_keep_the_file_under_the_bound() {
    let home = acknowledged_home();
    let dir = fresh("chunked-turns");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    let first = b"first".to_vec();
    let mut made = created(&dir, &root, Durability::Full);
    made.bound = SMALL;
    assert_eq!(made.put(home, &first), Ok(ContentHash::of(&first)));
    let path = made.path(home);
    drop(made);
    let mut acknowledged = vec![first];
    for chunk in [40 << 10, 64 << 10] {
        filled(&root, &path, chunk, &mut acknowledged);
    }
    reads_all(&root, &path, &acknowledged);
    dir.finish();
}

/// Two adopted connections in turn, the first with a chunk of 40 KiB and the second with a chunk of 64 KiB,
/// which does not divide 204,800 bytes, the first's chunk rounding of a file past 160 pages. The first puts
/// payloads of 4,000 bytes until the file passes 160 pages, then a small payload on a leaf page of its own,
/// and checkpoints. The second acknowledges a distinct small payload that allocates no page and checkpoints.
/// A connection that opens a file with an empty log takes the file's length as its size and commits it, so
/// a chunk left on the store's connections rounds the first's padding up again, to 262,144 bytes past the
/// bound. The store clears the chunk size on each connection it installs, so the file stays at or under the
/// bound, and a lazy open and an `adopt` each read every acknowledged payload.
#[test]
fn a_second_chunked_connection_that_takes_no_page_keeps_the_file_under_the_bound() {
    let home = acknowledged_home();
    let dir = fresh("chunked-no-page");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    let first = b"first".to_vec();
    let mut made = created(&dir, &root, Durability::Full);
    made.bound = SMALL;
    assert_eq!(made.put(home, &first), Ok(ContentHash::of(&first)));
    let path = made.path(home);
    drop(made);
    repaged(&path, 1024);
    let mut acknowledged = vec![first];
    let store = bounded(&root);
    store
        .adopt(home, chunked(&path, 40 << 10))
        .expect("adopt the first chunked connection");
    assert_eq!(
        pragma(&store, home, "page_size"),
        1024,
        "the case's file has 1,024-byte pages"
    );
    while pragma(&store, home, "page_count") <= 160 {
        let payload = numbered(acknowledged.len(), 4000);
        assert_eq!(store.put(home, &payload), Ok(ContentHash::of(&payload)));
        acknowledged.push(payload);
    }
    let small = numbered(acknowledged.len(), 16);
    assert_eq!(store.put(home, &small), Ok(ContentHash::of(&small)));
    acknowledged.push(small);
    checkpoint(&store, home);
    drop(store);
    let store = bounded(&root);
    store
        .adopt(home, chunked(&path, 64 << 10))
        .expect("adopt the second chunked connection");
    let pages = pragma(&store, home, "page_count");
    let small = numbered(acknowledged.len(), 16);
    assert_eq!(store.put(home, &small), Ok(ContentHash::of(&small)));
    acknowledged.push(small);
    assert_eq!(
        pragma(&store, home, "page_count"),
        pages,
        "the put allocates no page"
    );
    checkpoint(&store, home);
    drop(store);
    let len = fs::metadata(&path).expect("read the file's length").len();
    assert!(
        len <= SMALL.longest,
        "the file stays at or under the bound: {len}"
    );
    reads_all(&root, &path, &acknowledged);
    dir.finish();
}

/// The page cap follows the file's page size. A compartment's file of 4,096-byte pages, built through a plain
/// connection, reads its cap at 63 pages of the small bound through a lazy open and through `adopt`, after a
/// put that writes new bytes; a cap divided by 1,024 would read 255. The adopted connection then fills the
/// file until a put is refused at the cap, and the checkpointed file stays at or under the bound.
#[test]
fn the_page_cap_follows_the_files_page_size() {
    let home = compartment(45);
    let dir = fresh("page-size-cap");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    drop(created(&dir, &root, Durability::Full));
    let path = root.join(crate::hex(home) + ".db");
    let plain = plain_file(&path, home, 4096);
    plain.close().expect("close the plain connection");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set the file's mode");
    let header = fs::read(&path).expect("read the file");
    assert_eq!(
        header[16..18],
        [0x10, 0x00],
        "the header names 4,096-byte pages"
    );
    let mut acknowledged = Vec::new();
    for adopt in [false, true] {
        let store = bounded(&root);
        if adopt {
            store
                .adopt(home, open_file(&path).expect("open the file"))
                .expect("adopt the file");
        }
        let payload = numbered(acknowledged.len(), 16);
        assert_eq!(store.put(home, &payload), Ok(ContentHash::of(&payload)));
        acknowledged.push(payload);
        assert_eq!(pragma(&store, home, "page_size"), 4096);
        assert_eq!(pragma(&store, home, "max_page_count"), 63, "adopt: {adopt}");
        if adopt {
            let refused = loop {
                assert!(acknowledged.len() < 1024, "a put meets the cap");
                let payload = numbered(acknowledged.len(), 4000);
                match store.put(home, &payload) {
                    Ok(_) => acknowledged.push(payload),
                    Err(error) => break error,
                }
            };
            assert!(
                refused
                    .detail()
                    .contains("write the payload failed: full error"),
                "{refused}"
            );
            checkpoint(&store, home);
        }
    }
    let len = fs::metadata(&path).expect("read the file's length").len();
    assert!(
        len <= SMALL.longest,
        "the file stays at or under the bound: {len}"
    );
    let reader = bounded(&root);
    for bytes in &acknowledged {
        assert_eq!(
            reader.get(home, &ContentHash::of(bytes)),
            Ok(Some(bytes.clone())),
            "an acknowledged payload"
        );
    }
    drop(reader);
    dir.finish();
}

/// A put that would carry the file past the page cap gets the port's error for a full store, `Unavailable` of
/// class full, and leaves the compartment's file and its log byte for byte as they were. The full error
/// quarantines the handle, as the crate's error section states, so the handle refuses the next put; a new
/// handle takes the next smaller put, which fits under the cap, and the file stays at or under the bound.
#[test]
fn a_put_refused_at_the_cap_leaves_the_compartment_and_a_smaller_put_fits() {
    use crate::ErrorClass;
    use crate::file::sidecar;
    let home = compartment(44);
    let dir = fresh("refused-at-cap");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    let mut store = created(&dir, &root, Durability::Full);
    store.bound = SMALL;
    let room = |store: &FsBlobStore| {
        pragma(store, home, "max_page_count") - pragma(store, home, "page_count")
    };
    let mut acknowledged = Vec::new();
    loop {
        let payload = numbered(acknowledged.len(), 512);
        assert_eq!(store.put(home, &payload), Ok(ContentHash::of(&payload)));
        acknowledged.push(payload);
        if room(&store) <= 12 {
            break;
        }
        assert!(acknowledged.len() < 1024, "the puts reach the cap");
    }
    let path = store.path(home);
    let files = || {
        [path.clone(), sidecar(&path, "-wal")].map(|at| {
            let bytes = fs::read(at).expect("read the file or its log");
            (bytes.len(), ContentHash::of(&bytes))
        })
    };
    let (before, pages) = (files(), pragma(&store, home, "page_count"));
    let large = numbered(acknowledged.len(), 32 << 10);
    let refused = store
        .put(home, &large)
        .expect_err("a put past the cap fails");
    assert_eq!(refused.kind(), PortErrorKind::Unavailable, "{refused}");
    assert!(
        refused
            .detail()
            .contains("write the payload failed: full error"),
        "{refused}"
    );
    let fault = store.fault().expect("a full file quarantines the handle");
    assert_eq!(fault.class, ErrorClass::Full, "{fault}");
    assert_eq!(pragma(&store, home, "page_count"), pages, "no page added");
    assert_eq!(files(), before, "the file and its log stay as they were");
    let smaller = numbered(acknowledged.len(), 2 << 10);
    let quarantined = store
        .put(home, &smaller)
        .expect_err("the handle is quarantined");
    assert!(
        quarantined.detail().contains("quarantined"),
        "{quarantined}"
    );
    drop(store);
    let next = bounded(&root);
    assert_eq!(next.get(home, &ContentHash::of(&large)), Ok(None));
    for bytes in &acknowledged {
        assert_eq!(
            next.get(home, &ContentHash::of(bytes)),
            Ok(Some(bytes.clone())),
            "an acknowledged payload"
        );
    }
    assert_eq!(next.put(home, &smaller), Ok(ContentHash::of(&smaller)));
    let used = pragma(&next, home, "page_count") * pragma(&next, home, "page_size");
    let used = u64::try_from(used).expect("a page count is positive");
    assert!(
        used <= SMALL.longest,
        "the file stays at or under the bound: {used} bytes"
    );
    assert_eq!(
        next.get(home, &ContentHash::of(&smaller)),
        Ok(Some(smaller))
    );
    drop(next);
    dir.finish();
}

/// For each bound, the test checks the page cap and the longest file both limbs admit at page sizes of 512,
/// 1,024, 4,096 and 65,536 bytes: a whole number of pages, since the engine counts a partial last page as a
/// page, and a file one byte longer is refused. The byte limb binds from 1,024-byte pages on, and the page limb binds at
/// 512-byte pages: at 2^31 pages, one tebibyte, for the production bound. The cap is `most - 1` pages where
/// the page limb binds, the same cap the byte limb gives at 1,024-byte pages. Every cap falls below the
/// engine's last page number, 0xFFFFFFFF.
#[test]
fn both_limbs_of_the_bound_at_four_page_sizes() {
    use crate::file::BOUND;
    let cases = [
        (BOUND, 512, 2_147_483_647, 1_099_511_627_776),
        (BOUND, 1024, 2_147_483_647, 2_199_023_254_528),
        (BOUND, 4096, 536_870_911, 2_199_023_251_456),
        (BOUND, 65_536, 33_554_431, 2_199_023_190_016),
        (SMALL, 512, 255, 131_072),
        (SMALL, 1024, 255, 261_120),
        (SMALL, 4096, 63, 258_048),
        (SMALL, 65_536, 3, 196_608),
    ];
    assert_eq!((BOUND.longest, BOUND.most), ((1 << 41) - 512, 1 << 31));
    assert_eq!((SMALL.longest, SMALL.most), ((1 << 18) - 512, 1 << 8));
    for (bound, page, cap, longest) in cases {
        assert_eq!(bound.pages(page), cap, "{bound:?} at {page}");
        let admitted = |len| bound.length(len).and(bound.holds(len, page));
        assert_eq!(admitted(longest), Ok(()), "{bound:?} at {page}");
        assert_eq!(
            admitted(longest + 1),
            Err(OpenError::Length { found: longest + 1 }),
            "{bound:?} at {page}"
        );
    }
}

/// The compartment opens with 256 pages of 512 bytes each, the page limb of `SMALL`. Puts succeed until one
/// needs page 257. A plain connection builds the file with one row, and the case then extends the file to
/// 131,072 bytes, so the engine counts 256 pages, which both limbs pass, and at a read raises the
/// connection's own limit to that count, past the cap of 255 pages. The put that needs page 257 fails before
/// commit with a file-full error. A new handle reads every earlier payload.
#[test]
fn a_file_at_the_page_limb_refuses_the_next_allocating_put() {
    use crate::ErrorClass;
    const LIMB: i64 = 256;
    let home = compartment(46);
    let dir = fresh("page-limb");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    drop(created(&dir, &root, Durability::Full));
    let path = root.join(crate::hex(home) + ".db");
    let first = b"before the limb".to_vec();
    let plain = plain_file(&path, home, 512);
    plain
        .execute(
            "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
            rusqlite::params![&ContentHash::of(&first).as_bytes()[..], &first[..]],
        )
        .expect("store a payload");
    plain.close().expect("close the plain connection");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set the file's mode");
    let limb = u64::try_from(LIMB * 512).expect("a length is positive");
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_len(limb))
        .expect("extend the file to the page limb");
    let store = bounded(&root);
    let mut acknowledged = vec![first];
    let refused = loop {
        assert!(acknowledged.len() < 1024, "a put meets the limb");
        let payload = numbered(acknowledged.len(), 400);
        match store.put(home, &payload) {
            Ok(hash) => {
                assert_eq!(hash, ContentHash::of(&payload));
                acknowledged.push(payload);
            }
            Err(error) => break (payload, error),
        }
    };
    let (payload, refused) = refused;
    assert_eq!(refused.kind(), PortErrorKind::Unavailable, "{refused}");
    assert!(
        refused
            .detail()
            .contains("write the payload failed: full error"),
        "{refused}"
    );
    let fault = store.fault().expect("a full file quarantines the handle");
    assert_eq!(fault.class, ErrorClass::Full, "{fault}");
    let (count, limit) = (
        pragma(&store, home, "page_count"),
        pragma(&store, home, "max_page_count"),
    );
    assert!(
        count <= limit && limit <= LIMB,
        "the puts fill the file to the connection's limit at the page limb: {count} of {limit}"
    );
    drop(store);
    let reader = bounded(&root);
    for bytes in &acknowledged {
        assert_eq!(
            reader.get(home, &ContentHash::of(bytes)),
            Ok(Some(bytes.clone())),
            "an acknowledged payload"
        );
    }
    assert_eq!(reader.get(home, &ContentHash::of(&payload)), Ok(None));
    drop(reader);
    let len = fs::metadata(&path).expect("read the file's length").len();
    assert_eq!(len, limb, "the file stands at the page limb");
    dir.finish();
}

/// `plain_file` builds the compartment's file of `home` at `path` through a plain connection, with pages of
/// `page` bytes, the write-ahead log and the layout, and returns that connection open.
fn plain_file(path: &Path, home: CompartmentId, page: i64) -> rusqlite::Connection {
    use crate::file::{APPLICATION_ID, LAYOUT};
    let plain = rusqlite::Connection::open(path).expect("create the file");
    plain
        .execute_batch(&format!("PRAGMA page_size = {page}"))
        .expect("set the page size");
    let mode: String = plain
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .expect("switch to the write-ahead log");
    assert_eq!(mode, "wal");
    plain
        .execute_batch(&format!(
            "BEGIN IMMEDIATE; PRAGMA application_id = {APPLICATION_ID}; {LAYOUT}\
             INSERT INTO meta (id, compartment) VALUES (1, X'{}'); PRAGMA user_version = 1; COMMIT;",
            crate::hex(home)
        ))
        .expect("write the layout");
    plain
}

/// `repaged` rewrites the closed compartment's file at `path` in pages of `page` bytes through a plain
/// connection, with its rows, its header's numbers and its mode kept, for a case whose figures stand at that
/// page size.
fn repaged(path: &Path, page: i64) {
    let plain = rusqlite::Connection::open(path).expect("open the closed file");
    let mode: String = plain
        .query_one("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
        .expect("leave the write-ahead log");
    assert_eq!(mode, "delete", "the file leaves the write-ahead log");
    plain
        .execute_batch(&format!("PRAGMA page_size = {page}; VACUUM;"))
        .expect("rewrite the file's pages");
    let mode: String = plain
        .query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .expect("return to the write-ahead log");
    let found: i64 = plain
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .expect("read the page size back");
    assert_eq!(
        (found, mode.as_str()),
        (page, "wal"),
        "the file is rewritten at {page}-byte pages in the write-ahead log's mode"
    );
    let mode: String = plain
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("read the journal mode back");
    assert_eq!(
        (found, mode.as_str()),
        (page, "wal"),
        "the file is rewritten at {page}-byte pages in the write-ahead log's mode"
    );
    plain.close().expect("close the plain connection");
}

/// `owner_only_files` gives mode 0600 to the compartment's file at `path` and to each engine file beside it.
fn owner_only_files(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let at = crate::file::sidecar(path, suffix);
        if at.exists() {
            fs::set_permissions(&at, fs::Permissions::from_mode(0o600)).expect("set a file's mode");
        }
    }
}

/// `snapshot` reads the compartment's file at `path` and its log whole. An absent log reads as `None`; every
/// other error fails the case.
fn snapshot(path: &Path) -> [Option<Vec<u8>>; 2] {
    [path.to_path_buf(), crate::file::sidecar(path, "-wal")].map(|at| match fs::read(&at) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && at != path => None,
        Err(error) => panic!("read {at:?}: {error}"),
    })
}

/// `refused_at_admission` opens the compartment `home` under the small bound through a new handle's lazy
/// open, by a `get`, and then through a second handle's `adopt`. Each refuses the file with
/// `Length { found }`, the `get` as `Refused`, quarantines nothing, and leaves the compartment's file and its
/// log byte for byte as they were.
fn refused_at_admission(root: &Path, home: CompartmentId, found: u64) {
    let path = root.join(crate::hex(home) + ".db");
    let before = snapshot(&path);
    let lazy = bounded(root);
    let refused = lazy
        .get(home, &ContentHash::of(b"any payload"))
        .expect_err("the lazy open refuses the file");
    assert_eq!(refused.kind(), PortErrorKind::Refused, "{refused}");
    let reason = format!("Length {{ found: {found} }}");
    assert!(refused.detail().contains(&reason), "{refused}");
    assert_eq!(
        lazy.fault(),
        None,
        "a refused lazy open quarantines nothing"
    );
    drop(lazy);
    assert!(snapshot(&path) == before, "the lazy open leaves the files");
    let adopting = bounded(root);
    let connection = open_file(&path).expect("open the file");
    assert_eq!(
        adopting.adopt(home, connection),
        Err(OpenError::Length { found })
    );
    assert_eq!(
        adopting.fault(),
        None,
        "a refused adopt quarantines nothing"
    );
    drop(adopting);
    assert!(
        snapshot(&path) == before,
        "the refused adopt leaves the files"
    );
}

/// `padded` makes a store and builds the compartment's file of `home` in it through a plain connection, with
/// pages of `page` bytes, and then extends the file to `len` bytes.
fn padded(name: &str, home: CompartmentId, page: i64, len: u64) -> (Scratch, PathBuf) {
    let dir = fresh(name);
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    drop(created(&dir, &root, Durability::Full));
    let path = root.join(crate::hex(home) + ".db");
    plain_file(&path, home, page)
        .close()
        .expect("close the plain connection");
    owner_only_files(&path);
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_len(len))
        .expect("extend the file");
    (dir, root)
}

/// A compartment's file of 512-byte pages whose main file stands inside both limbs of the small bound, while
/// the log's last commit counts more pages than the page limb of 256, is refused with `Length` through the
/// lazy open and through `adopt`. Admission reads `max_page_count` back after the cap, and the engine raises
/// that limit to the page count of the log's last commit, so the answer names the committed image. The
/// image stands under the byte limb, so the page limb alone refuses it. Both refused closes keep the log's
/// frames and copy none into the main file.
#[test]
fn committed_growth_in_the_log_past_the_page_limb_is_refused() {
    use rusqlite::config::DbConfig;
    let home = compartment(47);
    let dir = fresh("log-past-the-limb");
    let root = dir.join("root");
    made_store(&dir, &root, &[home]);
    drop(created(&dir, &root, Durability::Full));
    let path = root.join(crate::hex(home) + ".db");
    let plain = plain_file(&path, home, 512);
    let busy: i64 = plain
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
        .expect("copy the layout into the main file");
    assert_eq!(busy, 0, "the checkpoint completes");
    plain
        .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .expect("keep the log at the close");
    let grown = numbered(0, 160_000);
    plain
        .execute(
            "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
            rusqlite::params![&ContentHash::of(&grown).as_bytes()[..], &grown[..]],
        )
        .expect("commit the growth into the log");
    let pages: i64 = plain
        .query_row("PRAGMA page_count", [], |row| row.get(0))
        .expect("read the committed page count");
    let pages = pages.unsigned_abs();
    plain.close().expect("close the plain connection");
    owner_only_files(&path);
    assert!(pages > SMALL.most, "the log's commit passes the page limb");
    assert!(
        pages * 512 <= SMALL.longest,
        "it stands under the byte limb"
    );
    let len = fs::metadata(&path).expect("read the file's length").len();
    assert_eq!(
        SMALL.length(len).and(SMALL.holds(len, 512)),
        Ok(()),
        "the main file of {len} bytes stands inside both limbs"
    );
    assert!(
        snapshot(&path)[1]
            .as_ref()
            .is_some_and(|log| !log.is_empty()),
        "the log holds the commit"
    );
    refused_at_admission(&root, home, pages * 512);
    dir.finish();
}

/// A file of 1,024-byte pages whose length, 261,632 bytes, is the byte limb of the small bound holds 255.5
/// pages. The engine counts its partial last page as a page, so it counts 256 pages, past the byte limb's
/// 255 whole pages, and admission refuses the file with `Length` through the lazy open and through `adopt`.
#[test]
fn a_partial_last_page_past_the_byte_limb_is_refused() {
    let home = compartment(48);
    let len = SMALL.longest;
    let (dir, root) = padded("partial-last-page", home, 1024, len);
    assert_eq!(len, 255 * 1024 + 512, "255.5 pages of 1,024 bytes");
    refused_at_admission(&root, home, len);
    dir.finish();
}

/// A file of 512-byte pages padded to 257 pages, one past the page limb of the small bound and far under its
/// byte limb, is refused with `Length` through the lazy open and through `adopt`.
#[test]
fn a_file_past_the_page_limb_is_refused_at_admission() {
    let home = compartment(49);
    let len = 257 * 512;
    let (dir, root) = padded("past-the-page-limb", home, 512, len);
    assert!(len <= SMALL.longest, "the byte limb admits the file");
    refused_at_admission(&root, home, len);
    dir.finish();
}

#[test]
fn the_name_of_a_compartments_file_is_taken_and_an_engine_files_name_beside_it_is_not() {
    let dir = fresh("the_name_of_a_compartments_file");
    let root = dir.join("root");
    made_store(&dir, &root, &[]);
    let store = created(&dir, &root, Durability::Full);
    for draw in [0, 9, u128::MAX] {
        let path = store.path(compartment(draw));
        let name = path.file_name().expect("a file name");
        assert!(crate::is_compartment_file(name), "{}", path.display());
        for suffix in ["-wal", "-shm", "-journal"] {
            let mut engine = name.to_os_string();
            engine.push(suffix);
            assert!(!crate::is_compartment_file(&engine), "{engine:?}");
        }
    }
    let digits = "0123456789abcdef".repeat(2);
    let refused = [
        format!("{}.db", &digits[1..]),
        format!("{digits}0.db"),
        format!("A{}.db", &digits[1..]),
        format!("g{}.db", &digits[1..]),
        ".new-1-0.db".to_owned(),
        ".db".to_owned(),
    ];
    for name in refused {
        assert!(!crate::is_compartment_file(name.as_ref()), "{name}");
    }
    drop(store);
    dir.finish();
}

/// The root's syncs of `create` and of a compartment's first put, reached through the private bodies with
/// recording or failing functions, or a socket in place of the kept handle.
mod directory_sync {
    use std::cell::RefCell;
    use std::fs::{self, File};
    use std::io::{Error, Result};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};

    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::ContentHash;

    use super::{compartment, created, fresh, made_store, open};
    use crate::root::{MARKER, OpenDir};
    use crate::{Durability, ErrorClass, FsBlobStore, OpenError};

    const PARENT_SYNC: &str = "sync the root's parent";
    const ROOT_SYNC: &str = "sync the root";
    const PRIVATE_MARKER: &str = ".new-LAYOUT";

    /// What `open` answers at `root` behind a failed `create`: `NoMarker` where the call stopped at the
    /// parent's sync, ahead of the marker, and a store where it stopped at the root's, behind the marker's link.
    fn reopened(root: &Path, failing: usize) {
        let answer = FsBlobStore::open(root).map(drop);
        let expected = if failing == 0 {
            Err(OpenError::NoMarker)
        } else {
            Ok(())
        };
        assert_eq!(answer, expected, "open takes what the failed create left");
    }

    fn socket() -> File {
        let (kept, _peer) = UnixStream::pair().expect("a socket pair");
        File::from(OwnedFd::from(kept))
    }

    /// A first put that the root's sync refuses: it returns `Unavailable` with `detail`, quarantines the
    /// handle at "sync the root" with `class` and `code`, and stores nothing, its hash absent through the same
    /// handle. The refused `put` leaves `total_changes()` at its baseline on the connection for `at`, with the
    /// connection outside a transaction.
    fn refused_first_put(
        store: &FsBlobStore,
        at: tod_core::records::CompartmentId,
        bytes: &[u8],
        detail: &str,
        (class, code): (ErrorClass, i32),
    ) {
        let before = changes(store, at).map_or(0, |(rows, _)| rows);
        let refused = store
            .put(at, bytes)
            .expect_err("the root's sync refuses the put");
        assert_eq!(
            (refused.kind(), refused.detail()),
            (PortErrorKind::Unavailable, detail)
        );
        let fault = store.fault().expect("the refusal quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            (ROOT_SYNC, class, code)
        );
        assert_eq!(
            changes(store, at),
            Some((before, true)),
            "the refused put left the connection's count of changed rows, which counts a write that was \
             rolled back, where it stood, and the connection outside a transaction"
        );
        assert_eq!(
            store.get(at, &ContentHash::of(bytes)),
            Ok(None),
            "the refused put stored nothing"
        );
    }

    /// `total_changes()` counts row changes over the lifetime of the connection for `at`, rolled-back ones
    /// included; the flag is true outside a transaction. `None` before the handle opens `at`.
    fn changes(store: &FsBlobStore, at: tod_core::records::CompartmentId) -> Option<(u64, bool)> {
        let state = store.lock();
        let connection = &state.open.get(&at)?.connection;
        Some((connection.total_changes(), connection.is_autocommit()))
    }

    /// A path that `create` opened, whether the directory it makes and an entry inside it stood then, and the
    /// descriptor the open returned.
    type Opened = (PathBuf, bool, bool, i32);

    /// A descriptor that `create` synced, whether the root, `LAYOUT` and `.new-LAYOUT` stood then, and a flag
    /// that is true when a recorded open has that descriptor number and a lock attempt on its path returns
    /// `WouldBlock`.
    type Synced = (i32, bool, bool, bool, bool);

    /// The lock belongs to the open file description and persists until its last descriptor closes.
    fn open_locked(path: &Path) -> Result<File> {
        let handle = File::open(path)?;
        handle.try_lock()?;
        Ok(handle)
    }

    fn locked(path: &Path) -> bool {
        let second = File::open(path).expect("open a second descriptor");
        matches!(second.try_lock(), Err(fs::TryLockError::WouldBlock))
    }

    /// Each path that `create` opened at `root`, with whether the root and the marker stood then and the
    /// descriptor the open returned, the marker standing under either name; each descriptor that `create`
    /// synced, with the marker's names that stood then; and the kept handle's descriptor.
    fn recorded_create(root: &Path) -> (Vec<Opened>, Vec<Synced>, (i32, bool)) {
        let (opened, synced) = (RefCell::new(Vec::<Opened>::new()), RefCell::new(Vec::new()));
        let open = |path: &Path| -> Result<File> {
            let handle = open_locked(path)?;
            let marker = [MARKER, PRIVATE_MARKER].map(|name| root.join(name).exists());
            let found = (root.exists(), marker.contains(&true));
            let entry = (path.to_path_buf(), found.0, found.1, handle.as_raw_fd());
            opened.borrow_mut().push(entry);
            Ok(handle)
        };
        let sync = |handle: &File| {
            let [public, private] = [MARKER, PRIVATE_MARKER].map(|name| root.join(name).exists());
            let fd = handle.as_raw_fd();
            let open = opened.borrow().iter().any(|o| o.3 == fd && locked(&o.0));
            synced
                .borrow_mut()
                .push((fd, root.is_dir(), public, private, open));
            handle.sync_all()
        };
        let store = FsBlobStore::make(root, Durability::Full, &open, &sync).expect("create");
        let kept = store.root_handle.as_ref().map_or(-1, AsRawFd::as_raw_fd);
        let kept = (kept, locked(root));
        drop(store);
        (opened.into_inner(), synced.into_inner(), kept)
    }

    /// SYNC-1 and SYNC-3: for an absent path, `create` opens the parent's handle while the root is absent and
    /// the root's handle while the marker is absent, syncs the descriptors those opens returned, and keeps the
    /// root's in the store it returns.
    mod create_syncs_the_handles_it_opened_before_the_entries {
        use std::os::unix::fs::symlink;

        use super::{fresh, made_store, recorded_create};

        #[test]
        fn under_a_parent_directory() {
            let dir = fresh("create-handles");
            let root = dir.join("root");
            made_store(&dir, &root, &[]);
            let (opened, synced, kept) = recorded_create(&root);
            dir.made_dir(&root);
            let fds = opened.iter().map(|entry| entry.3).collect::<Vec<_>>();
            assert_eq!(
                opened
                    .iter()
                    .map(|(path, root, marker, _)| (path.clone(), *root, *marker))
                    .collect::<Vec<_>>(),
                [
                    (dir.to_path_buf(), false, false),
                    (root.clone(), true, false)
                ],
                "the parent opens before the root is made, the root before the marker is published"
            );
            assert_eq!(
                synced,
                [
                    (fds[0], true, false, false, true),
                    (fds[1], true, true, false, true)
                ],
                "each sync takes its own open's descriptor, still open: the parent's once the root stands and \
                 before any marker name does, the root's once the marker is published under LAYOUT and its \
                 private name is gone"
            );
            assert_eq!(
                kept,
                (fds[1], true),
                "the store keeps the root's handle, still open"
            );
            dir.finish();
        }

        /// A control on the base: `create` passes under a parent that is a link to a directory, and opens the
        /// parent by the link's path.
        #[test]
        fn under_a_parent_that_links_to_a_directory() {
            let dir = fresh("create-linked-parent");
            let real = dir.owner_dir(dir.join("real"));
            made_store(&dir, &real.join("root"), &[]);
            let link = dir.made_file(dir.join("link"));
            symlink(&real, &link).expect("link to the directory");
            let (opened, _, _) = recorded_create(&link.join("root"));
            dir.made_dir(real.join("root"));
            assert!(
                opened.iter().any(|entry| entry.0 == link),
                "the link's path is among the paths opened: {opened:?}"
            );
            dir.finish();
        }
    }

    /// SYNC-1 and SYNC-3, a control on the base: the parent's sync and the root's, each failing from its call
    /// on, and a handle that cannot be opened, each answer `Failed` at that sync's step, and no further sync
    /// runs.
    #[test]
    fn a_failed_sync_stops_create() {
        let failed = |step, code| OpenError::Failed {
            step,
            class: ErrorClass::Io,
            code,
        };
        for (failing, step) in [PARENT_SYNC, ROOT_SYNC].into_iter().enumerate() {
            let dir = fresh("failed-create-sync");
            let root = dir.join("root");
            made_store(&dir, &root, &[]);
            let calls = RefCell::new(0);
            let sync = |handle: &File| {
                *calls.borrow_mut() += 1;
                if *calls.borrow() > failing {
                    return Err(Error::from_raw_os_error(5));
                }
                handle.sync_all()
            };
            let answer = FsBlobStore::make(
                &root,
                Durability::Full,
                &|path: &Path| File::open(path),
                &sync,
            );
            assert_eq!(
                (answer.map(drop), calls.into_inner()),
                (Err(failed(step, 5)), failing + 1),
                "create stops at the sync that failed and runs no further sync"
            );
            dir.made_dir(&root);
            reopened(&root, failing);
            dir.finish();
        }
        for (failing, step) in [PARENT_SYNC, ROOT_SYNC].into_iter().enumerate() {
            let dir = fresh("failed-create-open");
            let root = dir.join("root");
            made_store(&dir, &root, &[]);
            let calls = RefCell::new(0);
            let open = |path: &Path| {
                *calls.borrow_mut() += 1;
                if *calls.borrow() == failing + 1 {
                    return Err(Error::from_raw_os_error(13));
                }
                File::open(path)
            };
            let syncs = RefCell::new(0);
            let sync = |handle: &File| {
                *syncs.borrow_mut() += 1;
                handle.sync_all()
            };
            let answer = FsBlobStore::make(&root, Durability::Full, &open, &sync);
            assert_eq!(
                (answer.map(drop), root.is_dir(), syncs.into_inner()),
                (Err(failed(step, 13)), true, failing),
                "the open's class and code are answered at its sync's step, with the root standing, behind \
                 the parent's passed sync where the root's open failed"
            );
            dir.made_dir(&root);
            reopened(&root, failing);
            dir.finish();
        }
    }

    #[test]
    fn a_marker_name_made_behind_the_emptiness_check_answers_path_exists() {
        for name in [PRIVATE_MARKER, MARKER] {
            let dir = fresh("a-marker-name-behind-the-check");
            let root = dir.join("root");
            made_store(&dir, &root, &[]);
            let found = dir.made_file(root.join(name));
            let open = |path: &Path| {
                if path == root {
                    File::create_new(&found).expect("make the name behind the emptiness check");
                }
                File::open(path)
            };
            let answer = FsBlobStore::make(&root, Durability::Full, &open, &File::sync_all);
            dir.made_dir(&root);
            let names: Vec<_> = fs::read_dir(&root)
                .expect("list the root")
                .map(|entry| entry.expect("read an entry").file_name())
                .collect();
            assert_eq!(
                (answer.map(drop), names),
                (Err(OpenError::PathExists), vec![name.into()]),
                "{name}: create answers that the path exists and leaves the one name it found"
            );
            assert_eq!(
                fs::read(&found).expect("read the found file"),
                b"",
                "{name}: the found file holds no byte"
            );
            dir.finish();
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_private_marker_name_past_the_path_bound_answers_the_markers_step() {
        const PATH_BOUND: usize = 4095;
        let dir = fresh("a-private-marker-name-past-the-bound");
        let root = super::deep(&dir, PATH_BOUND - MARKER.len() - 3).join("r");
        assert!(
            root.join(MARKER).as_os_str().len() == PATH_BOUND
                && root.join(PRIVATE_MARKER).as_os_str().len() > PATH_BOUND,
            "under the root the marker's name fits the path bound and its private name passes it"
        );
        made_store(&dir, &root, &[]);
        let answer = FsBlobStore::make(
            &root,
            Durability::Full,
            &|path: &Path| File::open(path),
            &File::sync_all,
        );
        dir.made_dir(&root);
        let entries = fs::read_dir(&root).expect("list the root").count();
        assert_eq!(
            (answer.map(drop), entries),
            (
                Err(OpenError::Failed {
                    step: "create the marker",
                    class: ErrorClass::Io,
                    code: 36,
                }),
                0
            ),
            "create answers the system's error at the marker's step and leaves the root empty"
        );
        dir.finish();
    }

    /// SYNC-5: the first put into a compartment syncs the handle that `open` took. With a socket in its place,
    /// a second put into a synced compartment answers the hash, and a first put into another answers the
    /// system's error at "sync the root" and quarantines the handle.
    #[test]
    fn the_first_put_syncs_the_root_handle_that_open_took() {
        let (synced, other) = (compartment(41), compartment(42));
        let dir = fresh("first-put-root-handle");
        let root = dir.join("root");
        made_store(&dir, &root, &[synced, other]);
        drop(created(&dir, &root, Durability::Full));
        let mut store = open(&root);
        assert_eq!(store.put(synced, b"a"), Ok(ContentHash::of(b"a")));
        store.root_handle = Ok(socket());
        assert_eq!(store.put(synced, b"b"), Ok(ContentHash::of(b"b")));
        let detail = "sync the root failed: I/O error, code 22";
        refused_first_put(&store, other, b"a", detail, (ErrorClass::Io, 22));
        drop(store);
        dir.finish();
    }

    /// SYNC-5: a store whose root's handle did not open reads, holds no fault before its first put, and that
    /// put answers the open's fault at "sync the root".
    #[test]
    fn a_failed_open_of_the_root_is_answered_at_the_first_put() {
        let at = compartment(43);
        let dir = fresh("failed-root-open");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let creator = created(&dir, &root, Durability::Full);
        assert_eq!(creator.put(at, b"a"), Ok(ContentHash::of(b"a")));
        drop(creator);
        let denied: OpenDir<'_> = &|_: &Path| Err(Error::from_raw_os_error(13));
        let store = FsBlobStore::enter(&root, denied).expect("open records the failed open");
        assert_eq!(store.fault(), None, "no fault before the first put");
        assert_eq!(
            store.get(at, &ContentHash::of(b"a")),
            Ok(Some(b"a".to_vec()))
        );
        let detail = "sync the root failed: I/O error, code 13";
        refused_first_put(&store, at, b"b", detail, (ErrorClass::Io, 13));
        drop(store);
        dir.finish();
    }

    #[test]
    fn the_root_fault_names_a_failed_open_of_the_root_and_a_root_that_opened_has_none() {
        let at = compartment(152);
        let dir = fresh("root-fault");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        drop(created(&dir, &root, Durability::Full));
        assert_eq!(
            open(&root).root_fault(),
            None,
            "a root whose handle opened has no fault"
        );
        let denied: OpenDir<'_> = &|_: &Path| Err(Error::from_raw_os_error(13));
        let store = FsBlobStore::enter(&root, denied).expect("open records the failed open");
        let fault = store
            .root_fault()
            .expect("the failed open of the root is the root's fault");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            (ROOT_SYNC, ErrorClass::Io, 13),
            "the root's fault names the step, the class and the system's code"
        );
        assert_eq!(
            store.fault(),
            None,
            "no put ran, so the handle has no fault"
        );
        drop(store);
        dir.finish();
    }

    /// SYNC-5: the first put syncs the very handle that `open`'s function returned: a socket returned there
    /// answers the socket's error at "sync the root".
    #[test]
    fn the_first_put_syncs_the_handle_that_the_open_function_returned() {
        let at = compartment(46);
        let dir = fresh("returned-root-handle");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let creator = created(&dir, &root, Durability::Full);
        assert_eq!(creator.put(at, b"a"), Ok(ContentHash::of(b"a")));
        drop(creator);
        let store = FsBlobStore::enter(&root, &|_: &Path| Ok(socket())).expect("open");
        assert_eq!(store.fault(), None, "no fault before the first put");
        let detail = "sync the root failed: I/O error, code 22";
        refused_first_put(&store, at, b"b", detail, (ErrorClass::Io, 22));
        drop(store);
        dir.finish();
    }

    /// The compartment `moved` syncs on the handle, and the one it puts into later.
    fn pair() -> (
        tod_core::records::CompartmentId,
        tod_core::records::CompartmentId,
    ) {
        (compartment(44), compartment(45))
    }

    /// How `moved` opens `target` ahead of the move.
    enum Ahead {
        Nothing,
        Get,
        #[cfg(target_os = "linux")]
        Adopt,
    }

    fn moved(
        name: &str,
        durability: Durability,
        ahead: Ahead,
    ) -> (super::Scratch, PathBuf, FsBlobStore) {
        let (synced, target) = pair();
        let dir = fresh(name);
        let root = dir.join("root");
        made_store(&dir, &root, &[synced, target]);
        let creator = created(&dir, &root, durability);
        assert_eq!(creator.put(synced, b"a"), Ok(ContentHash::of(b"a")));
        assert_eq!(creator.put(target, b"t"), Ok(ContentHash::of(b"t")));
        drop(creator);
        let store = open(&root);
        assert_eq!(
            store.put(synced, b"a"),
            Ok(ContentHash::of(b"a")),
            "the root is synced"
        );
        match ahead {
            Ahead::Nothing => {}
            Ahead::Get => assert_eq!(
                store.get(target, &ContentHash::of(b"t")),
                Ok(Some(b"t".to_vec()))
            ),
            #[cfg(target_os = "linux")]
            Ahead::Adopt => {
                let connection = crate::file::open_file(&root.join(crate::hex(target) + ".db"))
                    .expect("open the target's connection");
                store.adopt(target, connection).expect("adopt the target");
            }
        }
        let away = dir.join("away");
        made_store(&dir, &away, &[synced, target]);
        fs::rename(&root, &away).expect("move the root away");
        dir.made_dir(&away);
        (dir, root, store)
    }

    /// SYNC-5: with another directory at the root's path, the first put into `target` answers `Unavailable`
    /// at "sync the root" with class other and code 0, a put into the synced compartment is refused too, and a
    /// blob put before still reads. For a compartment not yet open the refused put built its file at the path.
    fn replaced(durability: Durability, by_get: bool) {
        let (synced, target) = pair();
        let (dir, root, store) = moved(
            "replaced-root",
            durability,
            if by_get { Ahead::Get } else { Ahead::Nothing },
        );
        dir.owner_dir(&root);
        let detail = "sync the root failed: other error, code 0";
        refused_first_put(&store, target, b"n", detail, (ErrorClass::Other, 0));
        assert_eq!(
            store.put(synced, b"c").map_err(|error| error.kind()),
            Err(PortErrorKind::Unavailable)
        );
        assert_eq!(
            store.get(synced, &ContentHash::of(b"c")),
            Ok(None),
            "the second refused put stored nothing"
        );
        assert_eq!(
            store.get(synced, &ContentHash::of(b"a")),
            Ok(Some(b"a".to_vec()))
        );
        let built = root.join(crate::hex(target) + ".db");
        assert_eq!(
            built.exists(),
            !by_get,
            "a compartment not yet open was built at the path"
        );
        assert_eq!(
            store.get(target, &ContentHash::of(b"n")),
            Ok(None),
            "the refused put stored nothing"
        );
        drop(store);
        dir.finish();
    }

    mod a_put_under_a_replaced_root_is_refused {
        use super::{Durability, replaced};

        #[test]
        fn full_beside_a_compartment_a_get_opened() {
            replaced(Durability::Full, true);
        }

        #[test]
        fn full_for_a_compartment_not_yet_open() {
            replaced(Durability::Full, false);
        }

        #[test]
        fn nosync_beside_a_compartment_a_get_opened() {
            replaced(Durability::NoSync, true);
        }

        #[test]
        fn nosync_for_a_compartment_not_yet_open() {
            replaced(Durability::NoSync, false);
        }
    }

    /// SYNC-5, a control on the base: with no entry at the root's path, under `NoSync`, the first put into a
    /// compartment that a `get` opened answers the system's error at "sync the root", as before.
    #[test]
    fn a_put_under_a_root_moved_away_answers_the_systems_error() {
        let (dir, root, store) = moved("moved-root", Durability::NoSync, Ahead::Get);
        let detail = "sync the root failed: I/O error, code 2";
        refused_first_put(&store, compartment(45), b"n", detail, (ErrorClass::Io, 2));
        drop(store);
        assert!(!root.exists(), "no entry stands at the root's path");
        dir.finish();
    }

    /// SYNC-5: with a link at the root's path to the directory the handle holds, the first put into a
    /// compartment that a `get` opened answers `Unavailable` at "sync the root" with class other and code 0:
    /// the comparison reads the path's own entry, no link followed.
    #[test]
    fn a_put_under_a_link_to_the_moved_root_is_refused() {
        let (_, target) = pair();
        let (dir, root, store) = moved("linked-root", Durability::Full, Ahead::Get);
        std::os::unix::fs::symlink(dir.join("away"), &root).expect("link the root's path");
        dir.planted(&root);
        let detail = "sync the root failed: other error, code 0";
        refused_first_put(&store, target, b"n", detail, (ErrorClass::Other, 0));
        drop(store);
        dir.finish();
    }

    /// `posix_locks` returns `MODE START END`, sorted, for each POSIX lock that `/proc/self/fdinfo` lists
    /// under a descriptor of this process whose device and inode are those of `path`.
    #[cfg(target_os = "linux")]
    pub(super) fn posix_locks(path: &Path) -> Vec<String> {
        use std::os::unix::fs::MetadataExt;
        let file = fs::metadata(path).expect("read the file's metadata");
        let mut found = Vec::new();
        let mut matched = 0;
        for entry in fs::read_dir("/proc/self/fd").expect("list the process's descriptors") {
            let entry = entry.expect("a descriptor's entry");
            let open = match fs::metadata(entry.path()) {
                Ok(open) => open,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => panic!(
                    "read the file of descriptor {:?}: {error}",
                    entry.file_name()
                ),
            };
            if (open.dev(), open.ino()) != (file.dev(), file.ino()) {
                continue;
            }
            matched += 1;
            let info = fs::read_to_string(Path::new("/proc/self/fdinfo").join(entry.file_name()))
                .expect("read the descriptor's lock lines");
            for line in info.lines() {
                let fields: Vec<&str> = line.split_whitespace().collect();
                if let ["lock:", _, "POSIX", _, mode, _, _, start, end] = fields[..] {
                    found.push([mode, start, end].join(" "));
                }
            }
        }
        assert!(
            matched > 0,
            "no descriptor of this process holds {}",
            path.display()
        );
        found.sort();
        found
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_put_refused_under_a_replaced_root_returns_ahead_of_the_logs_sync() {
        let (_, target) = pair();
        let (dir, root, store) = moved("replaced-root-log", Durability::Full, Ahead::Adopt);
        dir.owner_dir(&root);
        let log = root.join(crate::hex(target) + ".db-wal");
        let planted = rusqlite::Connection::open(&log).expect("make a database at the log's name");
        planted
            .execute_batch("CREATE TABLE held (id INTEGER PRIMARY KEY); BEGIN IMMEDIATE")
            .expect("hold the engine's write lock on the planted file");
        let held = posix_locks(&log);
        assert!(
            !held.is_empty(),
            "the lock lines of this process's descriptors of the database planted at the log's name list the \
             engine's POSIX locks on it"
        );
        assert_eq!(
            held,
            ["READ 1073741826 1073742335", "WRITE 1073741825 1073741825"],
            "a write transaction that has begun holds the engine's shared range and its reserved byte"
        );
        let detail = "sync the root failed: other error, code 0";
        let mark = || {
            let state = store.lock();
            (state.open[&target].synced, state.open[&target].used)
        };
        assert_eq!(mark(), (false, false), "the judged put is the first use");
        refused_first_put(&store, target, b"n", detail, (ErrorClass::Other, 0));
        assert_eq!(mark(), (false, false), "the first use stays owed");
        assert_eq!(
            posix_locks(&log),
            held,
            "the refused put returned before the log's sync: that sync opens the log by its name and closes \
             it, and a descriptor of a file that closes releases the process's POSIX locks on the file"
        );
        drop(File::open(&log).expect("open the file at the log's name"));
        assert_eq!(
            posix_locks(&log),
            Vec::<String>::new(),
            "the listing is empty once the case has closed a descriptor of the planted file, so the listing \
             above shows each such close"
        );
        planted
            .execute_batch("ROLLBACK")
            .expect("end the planted file's transaction");
        drop(planted);
        drop(store);
        dir.finish();
    }

    /// `open` opens the root's handle before it reads the marker: a marker rewritten inside the open function
    /// is the one `open` reads.
    #[test]
    fn open_takes_the_root_handle_before_it_reads_the_marker() {
        let dir = fresh("root-open-before-marker");
        let root = dir.join("root");
        made_store(&dir, &root, &[]);
        drop(created(&dir, &root, Durability::Full));
        let private = dir.made_file(root.join("rewritten-LAYOUT"));
        let opens = RefCell::new(0);
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            let handle = File::open(path)?;
            let nosync = "tod-blob-fs\nlayout 1\nhash blake3\ndurability nosync\n";
            let mut marker = File::create_new(&private)?;
            std::io::Write::write_all(&mut marker, nosync.as_bytes())?;
            marker.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
            drop(marker);
            fs::rename(&private, root.join(MARKER))?;
            Ok(handle)
        };
        let store = FsBlobStore::enter(&root, &open).expect("open");
        assert_eq!(
            (store.durability(), opens.into_inner()),
            (Durability::NoSync, 1),
            "the marker read after the root's open names the rewritten mode"
        );
        drop(store);
        dir.finish();
    }

    /// `create` opens no handle on a parent that names no directory, and answers the making's own error.
    #[test]
    fn create_opens_no_parent_that_names_no_directory() {
        let dir = fresh("create-file-parent");
        let file = dir.made_file(dir.join("file"));
        File::create_new(&file).expect("put a regular file at the parent's name");
        let opens = RefCell::new(0);
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            File::open(path)
        };
        let answer =
            FsBlobStore::make(&file.join("root"), Durability::Full, &open, &File::sync_all)
                .map(drop);
        let failed = OpenError::Failed {
            step: "make the root",
            class: ErrorClass::Io,
            code: 20,
        };
        assert_eq!(
            (answer, opens.into_inner()),
            (Err(failed), 0),
            "the making answers and no handle opens"
        );
        dir.finish();
    }

    /// `open` opens the root's handle behind its checks of the root's kind and mode: a regular file at the
    /// root's path answers `NotDirectory` and a root with a group bit `ModeBits`, each with no open.
    #[test]
    fn open_takes_no_root_handle_ahead_of_its_checks() {
        let dir = fresh("root-checks-before-open");
        let file = dir.made_file(dir.join("file"));
        File::create_new(&file).expect("put a regular file at the root's path");
        let root = dir.owner_dir(dir.join("root"));
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o750))
            .expect("give the root a group bit");
        let opens = RefCell::new(0);
        let open = |path: &Path| {
            *opens.borrow_mut() += 1;
            File::open(path)
        };
        let answers = (
            FsBlobStore::enter(&file, &open).map(drop),
            FsBlobStore::enter(&root, &open).map(drop),
        );
        assert_eq!(
            (answers, opens.into_inner()),
            ((Err(OpenError::NotDirectory), Err(OpenError::ModeBits)), 0),
            "each check answers ahead of the root's open"
        );
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .expect("restore the root's mode");
        dir.finish();
    }
}

mod first_use {
    use std::fs::{self, File};
    use std::io::{ErrorKind, Read};
    use std::os::fd::OwnedFd;
    use std::os::unix::fs::{FileExt, PermissionsExt};
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;
    use std::time::{Duration, Instant};

    use rusqlite::config::DbConfig;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    use rusqlite::limits::Limit;
    use rusqlite::{Connection, OpenFlags};
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{CompartmentId, ContentHash};

    use super::scratch::Scratch;
    use super::{compartment, created, fresh, made_store, open, pragma};
    use crate::file::{open_file, sidecar};
    use crate::{Durability, ErrorClass, FsBlobStore, OpenError};

    const STORED: &[u8] = b"the payload in the file";
    const A: &[u8] = b"the peer's payload A";
    const B: &[u8] = b"the peer's payload B";
    const BUSY: &str = "empty the compartment's log failed: busy error, code 5";
    /// A case reads a file of at most `FILE` bytes whole, a cell of at most `CELL` bytes and fewer than `ROWS`
    /// rows. The fixture's file and its log hold under 16 KiB each, its longest cell is a hash of 32 bytes and
    /// an image holds at most 3 rows.
    const FILE: u64 = 1 << 20;
    const CELL: i32 = 1 << 16;
    const ROWS: usize = 16;

    struct Peer {
        dir: Scratch,
        root: PathBuf,
        at: CompartmentId,
        path: PathBuf,
        connection: Connection,
        cut: usize,
    }

    fn insert(connection: &Connection, bytes: &[u8]) {
        connection
            .execute(
                "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
                rusqlite::params![&ContentHash::of(bytes).as_bytes()[..], bytes],
            )
            .expect("commit a payload as the peer");
    }

    fn log_len(path: &Path) -> u64 {
        let found = fs::symlink_metadata(sidecar(path, "-wal")).expect("read the log's entry");
        assert!(found.is_file(), "the log is a regular file");
        found.len()
    }

    /// `bounded` reads the regular file at `path` whole, at most `FILE` bytes; an absent file reads as `None`.
    fn bounded(path: &Path) -> Option<Vec<u8>> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return None,
            Err(error) => panic!("open {path:?}: {error}"),
        };
        let found = file.metadata().expect("read the open file's entry");
        let len = found.len();
        assert!(
            found.is_file() && len <= FILE,
            "{path:?} holds {len} bytes: a case reads a regular file of at most {FILE} bytes"
        );
        let mut bytes = Vec::new();
        file.take(FILE)
            .read_to_end(&mut bytes)
            .unwrap_or_else(|error| panic!("read {path:?}: {error}"));
        Some(bytes)
    }

    /// `snapshot` reads the compartment's file at `path` and its log through `bounded`.
    fn snapshot(path: &Path) -> [Option<Vec<u8>>; 2] {
        let file = bounded(path);
        assert!(file.is_some(), "the compartment's file stands at {path:?}");
        [file, bounded(&sidecar(path, "-wal"))]
    }

    /// `capped` sets a reading connection's limit on the length of a cell to `CELL` bytes.
    fn capped(connection: &Connection) {
        connection
            .set_limit(Limit::SQLITE_LIMIT_LENGTH, CELL)
            .expect("set the reader's length limit");
    }

    /// The compartment file holds `STORED`; the WAL holds the peer's commits.
    fn peer(name: &str, draw: u128, durability: Durability) -> Peer {
        peer_between(name, draw, durability, |_| {})
    }

    /// `peer_between` calls `between` with the compartment file's path after the peer commits `A` and before
    /// it commits `B`.
    fn peer_between(
        name: &str,
        draw: u128,
        durability: Durability,
        between: impl FnOnce(&Path),
    ) -> Peer {
        let at = compartment(draw);
        let dir = fresh(name);
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let store = created(&dir, &root, durability);
        assert_eq!(store.put(at, STORED), Ok(ContentHash::of(STORED)));
        drop(store);
        let path = root.join(crate::hex(at) + ".db");
        let connection = open_file(&path).expect("open the peer's connection");
        insert(&connection, A);
        let cut = log_len(&path);
        between(&path);
        insert(&connection, B);
        assert!(log_len(&path) > cut, "B's frames stand behind the cut");
        let cut = usize::try_from(cut).expect("a log's length fits usize");
        Peer {
            dir,
            root,
            at,
            path,
            connection,
            cut,
        }
    }

    fn adopted(peer: &Peer, configure: impl FnOnce(&mut Connection)) -> FsBlobStore {
        let store = open(&peer.root);
        let mut connection = open_file(&peer.path).expect("open the handle's connection");
        configure(&mut connection);
        store
            .adopt(peer.at, connection)
            .expect("adopt the connection");
        store
    }

    fn no_wait(connection: &mut Connection) {
        connection
            .busy_timeout(Duration::ZERO)
            .expect("set no busy timeout for the handle");
    }

    #[derive(Default)]
    struct Counts {
        checkpoints: AtomicUsize,
        timeouts: AtomicUsize,
        actions: AtomicUsize,
    }

    impl Counts {
        fn read(&self) -> (usize, usize) {
            (
                self.checkpoints.load(Ordering::SeqCst),
                self.timeouts.load(Ordering::SeqCst),
            )
        }

        fn actions(&self) -> usize {
            self.actions.load(Ordering::SeqCst)
        }
    }

    fn counting(connection: &mut Connection, counts: &Arc<Counts>) {
        let counted = Arc::clone(counts);
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                counted.actions.fetch_add(1, Ordering::SeqCst);
                if let AuthAction::Pragma { pragma_name, .. } = context.action {
                    if pragma_name.eq_ignore_ascii_case("wal_checkpoint") {
                        counted.checkpoints.fetch_add(1, Ordering::SeqCst);
                    } else if pragma_name.eq_ignore_ascii_case("busy_timeout") {
                        counted.timeouts.fetch_add(1, Ordering::SeqCst);
                    }
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
    }

    /// `ran` counts each checkpoint statement once when it reaches its first VM instruction.
    #[derive(Default)]
    struct Stepped {
        due: AtomicBool,
        ran: AtomicUsize,
    }

    impl Stepped {
        fn compiled(&self, checkpoint: bool) {
            self.due.store(checkpoint, Ordering::SeqCst);
        }

        fn watch(self: &Arc<Self>, connection: &mut Connection) {
            let seen = Arc::clone(self);
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        if seen.due.swap(false, Ordering::SeqCst) {
                            seen.ran.fetch_add(1, Ordering::SeqCst);
                        }
                        false
                    }),
                )
                .expect("install the progress handler");
        }

        fn ran(&self) -> usize {
            self.ran.load(Ordering::SeqCst)
        }
    }

    fn image(peer: &Peer, name: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
        let [file, log] = snapshot(&peer.path);
        let home = peer.dir.owner_dir(peer.dir.join(name));
        let path = peer.dir.made_database(home.join("image.db"));
        let file = file.expect("the file stands");
        fs::write(&path, &file).expect("write the image's file");
        let mut log = log.unwrap_or_default();
        log.truncate(peer.cut);
        let wal = sidecar(&path, "-wal");
        fs::write(&wal, &log).expect("write the image's log");
        let connection = Connection::open(&path).expect("open the image");
        capped(&connection);
        connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the image's files as written");
        let check: String = connection
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .expect("check the image");
        assert_eq!(check, "ok", "the image is whole");
        let mut statement = connection
            .prepare(&format!(
                "SELECT hash, data FROM blob ORDER BY hash LIMIT {ROWS}"
            ))
            .expect("prepare the image's read");
        let rows: Vec<(Vec<u8>, Vec<u8>)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("read the image")
            .collect::<Result<_, _>>()
            .expect("read every row of the image");
        assert!(rows.len() < ROWS, "the image holds {ROWS} rows or more");
        drop(statement);
        drop(connection);
        assert!(
            bounded(&path).is_some_and(|kept| kept == file),
            "the image's file keeps its bytes"
        );
        assert!(
            bounded(&wal).is_some_and(|kept| kept == log),
            "the image's log keeps its bytes"
        );
        rows
    }

    fn pairs(payloads: &[&[u8]]) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = payloads
            .iter()
            .map(|bytes| (ContentHash::of(bytes).as_bytes().to_vec(), bytes.to_vec()))
            .collect();
        pairs.sort();
        pairs
    }

    fn settings(store: &FsBlobStore, at: CompartmentId) -> (i64, bool) {
        let close_checkpoint_off = store.lock().open[&at]
            .connection
            .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
            .expect("read the checkpoint on close");
        (
            pragma(store, at, "wal_autocheckpoint"),
            close_checkpoint_off,
        )
    }

    fn marks(store: &FsBlobStore, at: CompartmentId) -> (bool, bool) {
        let state = store.lock();
        (state.open[&at].synced, state.open[&at].used)
    }

    fn threshold(connection: &mut Connection) {
        connection
            .pragma_update(None, "wal_autocheckpoint", 77)
            .expect("set the automatic checkpoint's threshold");
    }

    pub(super) fn warm(store: &FsBlobStore, at: CompartmentId, hash: &ContentHash) -> Vec<u8> {
        store.lock().open[&at]
            .connection
            .query_row(
                "SELECT data FROM blob WHERE hash = ?1",
                [&hash.as_bytes()[..]],
                |row| row.get(0),
            )
            .expect("read the row through the handle's connection")
    }

    /// `summed` changes the payload while preserving the frame's running checksum.
    pub(super) fn summed(log: &[u8], at: usize, len: usize) -> Vec<u8> {
        let frame = u32::from_be_bytes([log[8], log[9], log[10], log[11]]) as usize + 24;
        let page = 32 + (at - 32) / frame * frame + 24;
        let first = page + (at - page).div_ceil(8) * 8;
        assert!(first + 12 <= at + len, "three words fit inside the bytes");
        let big = log[3] & 1 == 1;
        let mut bytes = log[at..at + len].to_vec();
        for (word, step) in [(0, 1), (4, u32::MAX), (8, u32::MAX)] {
            let range = first - at + word..first - at + word + 4;
            let read: [u8; 4] = bytes[range.clone()].try_into().expect("a word");
            let value = if big {
                u32::from_be_bytes(read)
            } else {
                u32::from_le_bytes(read)
            };
            let value = value.wrapping_add(step);
            bytes[range].copy_from_slice(&if big {
                value.to_be_bytes()
            } else {
                value.to_le_bytes()
            });
        }
        bytes
    }

    const REFUSED: &str = "compare the log with the engine's index failed: other error, code 0";
    const QUARANTINED: &str = "the handle is quarantined by its first fault: compare the log with the engine's index failed: other error, code 0";

    type Stop = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

    struct Watched {
        dir: Scratch,
        root: PathBuf,
        at: CompartmentId,
        path: PathBuf,
        cut: usize,
        store: FsBlobStore,
        index: std::cell::OnceCell<File>,
        record: Arc<Mutex<Vec<String>>>,
        stop: Stop,
    }

    fn watched(name: &str, draw: u128, configure: impl FnOnce(&mut Connection)) -> Watched {
        let Peer {
            dir,
            root,
            at,
            path,
            connection,
            cut,
        } = peer(name, draw, Durability::Full);
        connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("hold the peer's close checkpoint");
        drop(connection);
        assert!(log_len(&path) > 0, "the peer's frames stay in the log");
        let record = Arc::new(Mutex::new(Vec::new()));
        let stop: Stop = Arc::new(Mutex::new(None));
        let (seen, armed) = (Arc::clone(&record), Arc::clone(&stop));
        let store = open(&root);
        let mut connection = open_file(&path).expect("open the handle's connection");
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                let entry = match context.action {
                    AuthAction::Pragma {
                        pragma_name,
                        pragma_value,
                    } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") => {
                        Some(pragma_value.unwrap_or_default().to_owned())
                    }
                    AuthAction::Transaction { operation } => Some(format!("{operation:?}")),
                    _ => None,
                };
                let begin = TransactionOperation::Begin;
                if matches!(context.action, AuthAction::Transaction { operation } if operation == begin)
                    && let Some(stop) = armed.lock().expect("lock the stop").take()
                {
                    stop();
                }
                seen.lock().expect("lock the record").extend(entry);
                Authorization::Allow
            }))
            .expect("install the authorizer");
        configure(&mut connection);
        store.adopt(at, connection).expect("adopt the connection");
        Watched {
            dir,
            root,
            at,
            path,
            cut,
            store,
            index: Default::default(),
            record,
            stop,
        }
    }

    impl Watched {
        fn arm(&self, stop: impl FnOnce() + Send + 'static) {
            *self.stop.lock().expect("lock the stop") = Some(Box::new(stop));
        }

        fn taken(&self) -> Vec<String> {
            std::mem::take(&mut *self.record.lock().expect("lock the record"))
        }

        fn device_copy(&self) -> Vec<u8> {
            let mut log = fs::read(sidecar(&self.path, "-wal")).expect("read the log");
            log[self.cut..].fill(0);
            log
        }
    }

    fn overwrite(path: &Path, bytes: &[u8]) {
        File::options()
            .write(true)
            .open(sidecar(path, "-wal"))
            .and_then(|log| log.write_all_at(bytes, 0))
            .expect("write over the log");
    }

    fn refused(
        watched: Watched,
        error: &tod_core::port_error::PortError,
        file: &[u8],
        log: &[u8],
    ) -> (Scratch, PathBuf, CompartmentId) {
        let fault = crate::Fault {
            step: "compare the log with the engine's index",
            class: ErrorClass::Other,
            code: 0,
        };
        assert_eq!(
            (error.kind(), error.detail()),
            (PortErrorKind::Unavailable, REFUSED)
        );
        assert_eq!(watched.store.fault(), Some(fault));
        assert!(
            settings(&watched.store, watched.at).1,
            "the close checkpoint is held"
        );
        assert_eq!(
            watched.taken(),
            ["Begin", "Rollback"],
            "no checkpoint statement behind the stop"
        );
        let kept = [Some(file.to_vec()), Some(log.to_vec())];
        assert!(
            snapshot(&watched.path) == kept,
            "the refused call copies nothing"
        );
        let Watched {
            dir,
            root,
            at,
            path,
            store,
            ..
        } = watched;
        drop(store);
        assert!(snapshot(&path) == kept, "the handle's drop copies nothing");
        (dir, root, at)
    }

    #[test]
    fn a_first_repeat_rests_on_rows_that_the_image_holds_and_commits_nothing() {
        let peer = peer(
            "a_first_repeat_rests_on_rows_that_the_image_holds",
            70,
            Durability::Full,
        );
        let commits = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&commits);
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            connection
                .pragma_update(None, "wal_autocheckpoint", 77)
                .expect("set the automatic checkpoint's threshold");
            connection
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("turn off the checkpoint on close");
            connection
                .commit_hook(Some(move || {
                    counted.fetch_add(1, Ordering::SeqCst);
                    false
                }))
                .expect("install the commit hook");
        });
        assert_eq!(commits.load(Ordering::SeqCst), 0, "adopt commits nothing");
        assert_eq!(
            image(&peer, "before"),
            pairs(&[STORED, A]),
            "ahead of the step the image lacks B"
        );
        assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
        assert_eq!(
            commits.load(Ordering::SeqCst),
            0,
            "the first use commits nothing"
        );
        assert_eq!(
            image(&peer, "image"),
            pairs(&[STORED, A, B]),
            "the image holds every row"
        );
        assert_eq!(log_len(&peer.path), 0, "the log holds no byte");
        assert_eq!(pragma(&store, peer.at, "wal_autocheckpoint"), 77);
        let held = store.lock().open[&peer.at]
            .connection
            .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
            .expect("read the checkpoint on close");
        assert!(held, "the checkpoint on close stays off");
        insert(&peer.connection, b"the peer's payload C");
        let refilled = log_len(&peer.path);
        assert!(refilled > 0, "the peer's commit refills the log");
        peer.connection
            .execute_batch("BEGIN IMMEDIATE")
            .expect("the peer holds the write lock");
        assert_eq!(
            store.put(peer.at, B),
            Ok(ContentHash::of(B)),
            "a repeat behind the first use runs no step"
        );
        assert_eq!(log_len(&peer.path), refilled, "the log keeps its bytes");
        peer.connection
            .execute_batch("ROLLBACK")
            .expect("the peer releases the write lock");
        let fresh = b"a payload the file lacks";
        assert_eq!(store.put(peer.at, fresh), Ok(ContentHash::of(fresh)));
        assert_eq!(
            commits.load(Ordering::SeqCst),
            1,
            "the hook counts the commit of a new payload"
        );
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_busy_step_answers_unavailable_leaves_the_handle_usable_and_runs_again() {
        let legs = [
            ("writer", 71, "BEGIN IMMEDIATE", "ROLLBACK", (0, 0)),
            (
                "reader",
                72,
                "BEGIN; SELECT count(*) FROM blob;",
                "COMMIT",
                (1, 2),
            ),
        ];
        for (leg, draw, begin, end, (runs, reads)) in legs {
            let peer = peer(
                &format!("a_busy_step_beside_a_{leg}"),
                draw,
                Durability::Full,
            );
            let counts = Arc::new(Counts::default());
            let store = adopted(&peer, |connection| {
                no_wait(connection);
                threshold(connection);
                counting(connection, &counts);
            });
            peer.connection
                .execute_batch(begin)
                .expect("the peer begins its transaction");
            let (checkpoints, timeouts) = counts.read();
            let error = store
                .put(peer.at, B)
                .expect_err("the step meets the peer's lock");
            assert_eq!(
                counts.read(),
                (checkpoints + runs, timeouts + reads),
                "{leg}: a busy answer runs the pass where the write lock was free, which reads the timeout ahead of it and behind its restore"
            );
            assert_eq!(super::busy_timeout(&store, peer.at), 0);
            assert_eq!(
                counts.read(),
                (checkpoints + runs, timeouts + reads + 1),
                "{leg}: the authorizer counts a timeout read"
            );
            assert_eq!(error.kind(), PortErrorKind::Unavailable, "{leg}: {error}");
            assert_eq!(error.detail(), BUSY, "{leg}");
            assert_eq!(
                store.fault(),
                None,
                "{leg}: a busy step quarantines nothing"
            );
            assert_eq!(
                settings(&store, peer.at),
                (77, true),
                "{leg}: behind a busy step the close checkpoint stays held"
            );
            peer.connection
                .execute_batch(end)
                .expect("the peer ends its transaction");
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)), "{leg}");
            assert_eq!(log_len(&peer.path), 0, "{leg}: the log holds no byte");
            assert_eq!(
                settings(&store, peer.at),
                (77, false),
                "{leg}: a step that passed sets no setting"
            );
            drop((store, peer.connection));
            peer.dir.finish();
        }
    }

    #[test]
    fn a_busy_first_use_beside_a_log_that_a_peer_filled_adds_no_hold_and_the_close_copies_it() {
        let peer = peer(
            "a_busy_first_use_beside_a_log_that_a_peer_filled",
            155,
            Durability::Full,
        );
        assert_eq!(
            peer.connection
                .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .expect("run the peer's truncating checkpoint"),
            (0, 0, 0)
        );
        assert_eq!(log_len(&peer.path), 0, "the log is empty at the admission");
        let store = adopted(&peer, no_wait);
        assert!(
            !settings(&store, peer.at).1,
            "beside an empty log the admission puts the caller's close setting back at once"
        );
        let later: &[u8] = b"the peer's payload C";
        insert(&peer.connection, later);
        assert!(log_len(&peer.path) > 0, "the peer fills the log");
        peer.connection
            .execute_batch("BEGIN IMMEDIATE")
            .expect("the peer takes the write lock");
        let error = store
            .put(peer.at, B)
            .expect_err("the first use meets the peer's write lock");
        assert_eq!(
            (error.kind(), error.detail()),
            (PortErrorKind::Unavailable, BUSY)
        );
        assert_eq!(store.fault(), None, "a busy first use quarantines nothing");
        assert_eq!(
            marks(&store, peer.at),
            (false, false),
            "the first use stays owed"
        );
        assert!(
            !settings(&store, peer.at).1,
            "the busy answer adds no hold of the close checkpoint"
        );
        peer.connection
            .execute_batch("ROLLBACK")
            .expect("the peer releases the write lock");
        peer.connection
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("hold the peer's close checkpoint");
        drop(peer.connection);
        let before = snapshot(&peer.path);
        assert!(
            before[1].as_ref().is_some_and(|log| !log.is_empty()),
            "the log holds the peer's frames, and the handle's connection is the file's last"
        );
        drop(store);
        assert!(
            fs::symlink_metadata(sidecar(&peer.path, "-wal"))
                .is_err_and(|error| error.kind() == ErrorKind::NotFound),
            "behind the busy first use the handle's close runs the engine's checkpoint, which removes the log"
        );
        assert!(
            bounded(&peer.path) != before[0],
            "the close's checkpoint copies the peer's frames into the compartment's file"
        );
        let reader = open(&peer.root);
        for payload in [STORED, A, B, later] {
            assert_eq!(
                reader.get(peer.at, &ContentHash::of(payload)),
                Ok(Some(payload.to_vec())),
                "the file holds every payload that the log held"
            );
        }
        drop(reader);
        peer.dir.finish();
    }

    #[test]
    fn beside_an_empty_log_the_first_use_prepares_no_pragma_and_takes_no_lock() {
        let at = compartment(73);
        let (dir, root) = super::stored("beside_an_empty_log_the_first_use", at, STORED);
        let path = root.join(crate::hex(at) + ".db");
        assert!(
            !sidecar(&path, "-wal").exists(),
            "the last close left no log"
        );
        let store = open(&root);
        let mut connection = open_file(&path).expect("open the handle's connection");
        no_wait(&mut connection);
        let pragmas = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&pragmas);
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                if matches!(context.action, AuthAction::Pragma { .. }) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
        store.adopt(at, connection).expect("adopt the connection");
        assert_eq!(
            log_len(&path),
            0,
            "the handle's connection made a log of 0 bytes"
        );
        let writer = open_file(&path).expect("open a second writer");
        writer
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the write lock");
        pragmas.store(0, Ordering::SeqCst);
        assert_eq!(store.put(at, STORED), Ok(ContentHash::of(STORED)));
        assert_eq!(
            pragmas.load(Ordering::SeqCst),
            0,
            "the first use prepares no PRAGMA"
        );
        assert_eq!(super::busy_timeout(&store, at), 0);
        assert_eq!(
            pragmas.load(Ordering::SeqCst),
            1,
            "the authorizer counts a PRAGMA of the handle's connection"
        );
        writer
            .execute_batch("ROLLBACK")
            .expect("release the write lock");
        drop((store, writer));
        dir.finish();
    }

    #[test]
    fn under_nosync_the_step_does_not_run() {
        let peer = peer("under_nosync_the_step_does_not_run", 74, Durability::NoSync);
        let counts = Arc::new(Counts::default());
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            counting(connection, &counts);
        });
        let (checkpoints, timeouts) = counts.read();
        assert!(
            checkpoints > 0,
            "the authorizer counts the checkpoint statement that admission compiles"
        );
        let before = snapshot(&peer.path);
        assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
        assert_eq!(
            counts.read(),
            (checkpoints, timeouts),
            "the put compiles no checkpoint statement and no read of the timeout"
        );
        assert!(
            snapshot(&peer.path) == before,
            "the file and the log keep their bytes"
        );
        let linked = adopted(&peer, no_wait);
        let log = sidecar(&peer.path, "-wal");
        let aside = peer.dir.made_file(peer.dir.join("aside"));
        fs::rename(&log, &aside).expect("move the log's name aside");
        std::os::unix::fs::symlink("/dev/zero", &log)
            .expect("link the log's name to a device that reads a byte");
        let put = linked.put(peer.at, B);
        fs::remove_file(&log).expect("remove the link");
        fs::rename(&aside, &log).expect("restore the log's name");
        assert_eq!(
            put,
            Ok(ContentHash::of(B)),
            "beside a log that holds bytes a first use under NoSync syncs no log"
        );
        assert_eq!(linked.fault(), None);
        assert!(
            snapshot(&peer.path) == before,
            "the file and the log keep their bytes behind the second handle's first use"
        );
        drop((store, linked, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_failure_that_is_not_busy_quarantines_and_copies_no_frame() {
        let peer = peer(
            "a_failure_that_is_not_busy_quarantines",
            75,
            Durability::Full,
        );
        let armed = Arc::new(AtomicBool::new(false));
        let interrupt = Arc::clone(&armed);
        let store = adopted(&peer, |connection| {
            threshold(connection);
            connection
                .progress_handler(1, Some(move || interrupt.swap(false, Ordering::SeqCst)))
                .expect("install the progress handler");
        });
        let before = snapshot(&peer.path);
        assert_eq!(settings(&store, peer.at), (77, true));
        armed.store(true, Ordering::SeqCst);
        let error = store
            .put(peer.at, B)
            .expect_err("an interrupted step fails");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "empty the compartment's log", "{fault}");
        assert_eq!(
            settings(&store, peer.at),
            (77, true),
            "a quarantining step turns the checkpoint on close off and sets no other setting"
        );
        assert!(
            snapshot(&peer.path) == before,
            "the interrupted step copies no frame"
        );
        drop((store, peer.connection));
        peer.dir.finish();
    }

    fn checkpoint_statement(action: &AuthAction<'_>) -> bool {
        matches!(action, AuthAction::Pragma { pragma_name, .. } if pragma_name.eq_ignore_ascii_case("wal_checkpoint"))
    }

    fn truncating_statement(action: &AuthAction<'_>) -> bool {
        matches!(action, AuthAction::Pragma { pragma_name, pragma_value: Some(mode) } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") && mode.eq_ignore_ascii_case("TRUNCATE"))
    }

    #[test]
    fn beside_a_peers_running_checkpoint_the_step_is_busy_at_once_and_waits_it_out() {
        let peer = peer("beside_a_peers_running_checkpoint", 76, Durability::Full);
        let (release, released) = mpsc::channel::<()>();
        let (waits, waiting) = mpsc::channel::<()>();
        let (ends, ended) = mpsc::channel::<()>();
        let runs = Arc::new(AtomicUsize::new(0));
        let timeouts = Arc::new(AtomicUsize::new(0));
        let second_leg = Arc::new(AtomicBool::new(false));
        let (counted, read, sender) = (Arc::clone(&runs), Arc::clone(&timeouts), release.clone());
        let armed = Arc::clone(&second_leg);
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if checkpoint_statement(&context.action) {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }
                    let begin = TransactionOperation::Begin;
                    if matches!(context.action, AuthAction::Transaction { operation } if operation == begin)
                        && armed.swap(false, Ordering::SeqCst)
                    {
                        let _ = sender.send(());
                        let _ = ended.recv();
                    }
                    if matches!(context.action, AuthAction::Pragma { pragma_name, .. } if pragma_name.eq_ignore_ascii_case("busy_timeout"))
                    {
                        read.fetch_add(1, Ordering::SeqCst);
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
        });
        runs.store(0, Ordering::SeqCst);
        let Peer {
            dir,
            at,
            path,
            connection,
            ..
        } = peer;
        let reader_path = path.clone();
        let checkpointing = thread::spawn(move || {
            let mut connection = connection;
            let reader = open_file(&reader_path).expect("open the peer's reader");
            reader
                .execute_batch("BEGIN; SELECT count(*) FROM blob;")
                .expect("hold a reader's snapshot");
            insert(&connection, b"the peer's payload C");
            connection
                .busy_handler(Some(move |_| {
                    let _ = waits.send(());
                    let _ = released.recv();
                    false
                }))
                .expect("install the peer's busy handler");
            let busy: i64 = connection
                .query_row("PRAGMA wal_checkpoint(FULL)", [], |row| row.get(0))
                .expect("run the peer's checkpoint");
            reader
                .execute_batch("COMMIT")
                .expect("end the reader's snapshot");
            let _ = ends.send(());
            busy
        });
        waiting.recv().expect("the peer's checkpoint waits");
        let first = store.put(at, B);
        let (first_runs, first_reads, first_fault) = (
            runs.load(Ordering::SeqCst),
            timeouts.load(Ordering::SeqCst),
            store.fault(),
        );
        store.lock().open[&at]
            .connection
            .busy_timeout(Duration::from_millis(i32::MAX.unsigned_abs().into()))
            .expect("set the engine's largest busy timeout");
        second_leg.store(true, Ordering::SeqCst);
        let second = store.put(at, B);
        let unsignalled = second_leg.swap(false, Ordering::SeqCst);
        let _ = release.send(());
        let peer_busy = checkpointing.join().expect("the peer's thread ends");
        let error = first.expect_err("the first leg's BEGIN IMMEDIATE meets the peer's write lock");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        assert_eq!(error.detail(), BUSY);
        assert_eq!(first_fault, None, "a busy step quarantines nothing");
        assert_eq!(
            first_runs, 0,
            "the first leg compiles no checkpoint statement"
        );
        assert_eq!(
            first_reads, 0,
            "the step waits at BEGIN IMMEDIATE ahead of its checkpoint and reads no timeout"
        );
        assert_eq!(
            second,
            Ok(ContentHash::of(B)),
            "behind the peer's end the second leg's step empties the log"
        );
        assert!(
            runs.load(Ordering::SeqCst) > 0,
            "the second leg compiles the pass"
        );
        assert!(!unsignalled, "the second leg's BEGIN released the peer");
        assert_eq!(
            runs.load(Ordering::SeqCst),
            1,
            "the second leg's pass empties the log at its first run"
        );
        assert_eq!(
            timeouts.load(Ordering::SeqCst),
            2,
            "the second step reads the timeout ahead of its checkpoint's first run and behind its restore"
        );
        assert_eq!(store.fault(), None);
        assert_eq!(log_len(&path), 0, "the log holds no byte");
        assert_eq!(peer_busy, 1, "the peer's checkpoint ended at its reader");
        drop(store);
        dir.finish();
    }

    #[test]
    fn beside_a_peers_write_lock_the_first_use_waits_at_its_begin_and_goes_on() {
        let peer = peer(
            "beside_a_peers_write_lock_the_first_use_waits",
            140,
            Durability::Full,
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let called = Arc::clone(&calls);
        let writer = open_file(&peer.path).expect("open the writing peer");
        writer
            .execute_batch("BEGIN IMMEDIATE")
            .expect("the writing peer takes the write lock");
        let mut writer = Some(writer);
        let store = adopted(&peer, |connection| {
            connection
                .busy_handler(Some(move |_| {
                    called.fetch_add(1, Ordering::SeqCst);
                    writer
                        .take()
                        .is_some_and(|writer| writer.execute_batch("ROLLBACK").is_ok())
                }))
                .expect("install the caller's busy handler ahead of the admission");
        });
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "the admission beside the peer's write lock calls no busy handler"
        );
        assert_eq!(
            store.put(peer.at, B),
            Ok(ContentHash::of(B)),
            "behind the peer's release the first use goes on"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the first use's BEGIN IMMEDIATE meets the peer's write lock and waits under the busy handler that the caller installed ahead of the admission"
        );
        assert_eq!(store.fault(), None);
        assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn behind_the_checkpoint_the_first_repeat_reads_the_payload_from_the_file() {
        let peer = peer(
            "behind_the_checkpoint_the_first_repeat_reads",
            77,
            Durability::Full,
        );
        let store = adopted(&peer, no_wait);
        let hash = ContentHash::of(B);
        assert_eq!(
            warm(&store, peer.at, &hash),
            B,
            "a read through the handle's connection warms the cache"
        );
        let name = sidecar(&peer.path, "-wal");
        let log = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .expect("open the log");
        let len = log.metadata().expect("read the log's length").len();
        assert!(
            len <= FILE,
            "{name:?} holds {len} bytes: a case reads a log of at most {FILE} bytes"
        );
        let mut bytes = vec![0; usize::try_from(len).expect("a log's length fits usize")];
        log.read_exact_at(&mut bytes, 0).expect("read the log");
        let at = bytes
            .get(peer.cut..)
            .expect("the log reaches the cut")
            .windows(B.len())
            .position(|window| window == B)
            .expect("B's frame holds B")
            + peer.cut;
        let changed = summed(&bytes, at, B.len());
        log.write_all_at(&changed, u64::try_from(at).expect("an offset fits u64"))
            .expect("change B's bytes in its frame");
        let row = |connection: &Connection| -> Vec<u8> {
            connection
                .query_row(
                    "SELECT data FROM blob WHERE hash = ?1",
                    [&hash.as_bytes()[..]],
                    |row| row.get(0),
                )
                .expect("read B's row")
        };
        let fresh = open_file(&peer.path).expect("open a fresh connection");
        capped(&fresh);
        assert_eq!(
            row(&fresh),
            changed,
            "the changed frame stands under B's hash"
        );
        assert_eq!(store.put(peer.at, B), Ok(hash));
        assert!(log_len(&peer.path) > 0, "the put writes B again");
        assert_eq!(
            row(&fresh),
            B,
            "a fresh connection reads the acknowledged bytes"
        );
        drop((log, fresh, store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_checkpoint_statement_that_returns_no_row_quarantines() {
        let peer = peer(
            "a_checkpoint_statement_that_returns_no_row",
            78,
            Durability::Full,
        );
        let armed = Arc::new(AtomicBool::new(false));
        let ignoring = Arc::clone(&armed);
        let record = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&record);
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if !ignoring.load(Ordering::SeqCst) {
                        return Authorization::Allow;
                    }
                    let entry = match context.action {
                        AuthAction::Pragma {
                            pragma_name,
                            pragma_value,
                        } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") => {
                            Some(pragma_value.unwrap_or_default().to_owned())
                        }
                        AuthAction::Transaction { operation } => Some(format!("{operation:?}")),
                        _ => None,
                    };
                    seen.lock().expect("lock the record").extend(entry);
                    if checkpoint_statement(&context.action) {
                        Authorization::Ignore
                    } else {
                        Authorization::Allow
                    }
                }))
                .expect("install the authorizer");
        });
        let before = snapshot(&peer.path);
        armed.store(true, Ordering::SeqCst);
        let error = store
            .put(peer.at, B)
            .expect_err("a checkpoint with no row fails");
        armed.store(false, Ordering::SeqCst);
        assert_eq!(
            *record.lock().expect("lock the record"),
            ["Begin", "Rollback", "TRUNCATE"],
            "the pass returns no row behind the write under the write lock"
        );
        assert_eq!(
            marks(&store, peer.at),
            (false, false),
            "the mark of the first use stays unset"
        );
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            ("empty the compartment's log", ErrorClass::Other, 0),
            "{fault}"
        );
        assert!(
            snapshot(&peer.path) == before,
            "the ignored statement copies no frame"
        );
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_busy_engine_error_of_the_step_leaves_the_handle_usable() {
        let peer = peer("a_busy_engine_error_of_the_step", 79, Durability::Full);
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
        let store = open(&peer.root);
        let mut connection =
            Connection::open_with_flags(&peer.path, flags).expect("open the handle's connection");
        no_wait(&mut connection);
        store
            .adopt(peer.at, connection)
            .expect("adopt the connection");
        let sibling =
            Connection::open_with_flags(&peer.path, flags).expect("open a sibling on the cache");
        let mut statement = sibling
            .prepare("SELECT id FROM blob")
            .expect("prepare a read");
        let mut rows = statement.query([]).expect("start the read");
        assert!(rows.next().expect("step the read").is_some());
        let error = store
            .put(peer.at, B)
            .expect_err("the sibling's read locks the shared cache");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        assert_eq!(
            error.detail(),
            "empty the compartment's log failed: busy error, code 6"
        );
        assert_eq!(
            store.fault(),
            None,
            "a busy engine error quarantines nothing"
        );
        drop(rows);
        drop(statement);
        assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
        assert_eq!(log_len(&peer.path), 0, "the log holds no byte");
        drop((store, sibling, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_busy_step_beside_an_older_reader_copies_nothing() {
        let peer = peer("a_busy_step_beside_an_older_reader", 80, Durability::Full);
        let counts = Arc::new(Counts::default());
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            counting(connection, &counts);
        });
        let reader = open_file(&peer.path).expect("open the older reader");
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM blob;")
            .expect("hold a snapshot at B's end");
        let c: &[u8] = b"the peer's payload C";
        insert(&peer.connection, c);
        let marks = || -> (i64, i64) {
            peer.connection
                .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
                    Ok((row.get(1)?, row.get(2)?))
                })
                .expect("read the log's frame count and backfill mark")
        };
        let (frames, mark) = marks();
        assert_eq!(mark, 0, "no pass has advanced the backfill mark");
        let (checkpoints, timeouts) = counts.read();
        let error = store
            .put(peer.at, B)
            .expect_err("the step stops at the reader's mark");
        assert_eq!(error.detail(), BUSY);
        assert_eq!(store.fault(), None, "a busy step quarantines nothing");
        assert_eq!(
            counts.read(),
            (checkpoints + 1, timeouts + 2),
            "the step runs one checkpoint and reads the timeout ahead of it and behind its restore"
        );
        let (after, mark) = marks();
        assert_eq!(after, frames, "the log keeps its frames");
        assert_eq!(
            mark, 0,
            "the step beside the reader marks no frame of {frames}"
        );
        reader
            .execute_batch("COMMIT")
            .expect("end the reader's snapshot");
        assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
        assert_eq!(log_len(&peer.path), 0, "the log holds no byte");
        assert_eq!(
            store.get(peer.at, &ContentHash::of(c)),
            Ok(Some(c.to_vec()))
        );
        drop((store, reader, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn behind_a_busy_step_the_next_put_syncs_and_compares_the_root_again() {
        let legs: [(&str, u128, &str, ErrorClass, i32); 2] = [
            (
                "socket",
                81,
                "sync the root failed: I/O error, code 22",
                ErrorClass::Io,
                22,
            ),
            (
                "directory",
                82,
                "sync the root failed: other error, code 0",
                ErrorClass::Other,
                0,
            ),
        ];
        for (leg, draw, detail, class, code) in legs {
            let peer = peer(
                &format!("behind_a_busy_step_the_root_{leg}"),
                draw,
                Durability::Full,
            );
            let mut store = adopted(&peer, no_wait);
            peer.connection
                .execute_batch("BEGIN IMMEDIATE")
                .expect("the peer holds the write lock");
            let error = store
                .put(peer.at, B)
                .expect_err("the step meets the peer's lock");
            assert_eq!(error.detail(), BUSY, "{leg}");
            assert_eq!(
                store.fault(),
                None,
                "{leg}: a busy step quarantines nothing"
            );
            peer.connection
                .execute_batch("ROLLBACK")
                .expect("the peer releases the write lock");
            let kept = if leg == "socket" {
                let (kept, _other) = UnixStream::pair().expect("a socket pair");
                File::from(OwnedFd::from(kept))
            } else {
                File::open(peer.root.parent().expect("the root's parent"))
                    .expect("open another directory")
            };
            store.root_handle = Ok(kept);
            let error = store
                .put(peer.at, B)
                .expect_err("the next put runs the root's step again");
            assert_eq!(error.kind(), PortErrorKind::Unavailable, "{leg}: {error}");
            assert_eq!(error.detail(), detail, "{leg}");
            let fault = store
                .fault()
                .expect("the root's fault quarantines the handle");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("sync the root", class, code),
                "{leg}"
            );
            assert!(
                log_len(&peer.path) > 0,
                "{leg}: the root's step stands first"
            );
            drop((store, peer.connection));
            peer.dir.finish();
        }
    }

    #[test]
    fn the_last_close_behind_a_quarantining_step_copies_no_frame_and_keeps_the_log() {
        let peer = peer(
            "the_last_close_behind_a_quarantining_step",
            83,
            Durability::Full,
        );
        let armed = Arc::new(AtomicBool::new(false));
        let interrupt = Arc::clone(&armed);
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            connection
                .progress_handler(1, Some(move || interrupt.swap(false, Ordering::SeqCst)))
                .expect("install the progress handler");
        });
        let Peer {
            dir,
            at,
            path,
            connection,
            ..
        } = peer;
        drop(connection);
        let before = snapshot(&path);
        assert!(
            before[1].as_ref().is_some_and(|log| !log.is_empty()),
            "the log holds the peer's frames"
        );
        armed.store(true, Ordering::SeqCst);
        let error = store.put(at, B).expect_err("an interrupted step fails");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "empty the compartment's log", "{error}");
        drop(store);
        assert!(
            snapshot(&path) == before,
            "the last close copies no frame and keeps the log"
        );
        dir.finish();
    }

    #[test]
    fn admission_reports_an_interrupt_at_the_end_of_the_writable_log_check() {
        let peer = peer(
            "interrupt_at_the_end_of_the_writable_log_check",
            93,
            Durability::Full,
        );
        let store = open(&peer.root);
        let mut connection = open_file(&peer.path).expect("open the handle's connection");
        let counts = Arc::new(Counts::default());
        counting(&mut connection, &counts);
        let interrupt = connection.get_interrupt_handle();
        let armed = AtomicBool::new(true);
        connection
            .progress_handler(
                1,
                Some(move || {
                    if counts.read().0 != 0 && armed.swap(false, Ordering::SeqCst) {
                        interrupt.interrupt();
                    }
                    false
                }),
            )
            .expect("interrupt the writable log check");
        assert_eq!(
            store.adopt(peer.at, connection),
            Err(OpenError::Failed {
                step: "check that the connection writes",
                class: ErrorClass::Other,
                code: 9,
            })
        );
        assert_eq!(store.fault(), None);
        assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn admission_checks_the_log_access_held_by_the_engine() {
        macro_rules! arm {
            () => {
                "tests::first_use::admission_checks_the_log_access_held_by_the_engine: the refusal of a log that the engine holds read-only: the process writes a file of mode 0400"
            };
        }
        let waived = std::env::var("TOD_P1_WAIVED_ARMS")
            .is_ok_and(|keys| keys.split(',').any(|key| key.trim() == "readonly-log"));
        for mode in [0o400, 0o600] {
            let peer = peer(
                "admission_refuses_a_log_the_engine_holds_read_only",
                84,
                Durability::Full,
            );
            let log = sidecar(&peer.path, "-wal");
            fs::set_permissions(&log, fs::Permissions::from_mode(mode))
                .expect("set the log's mode");
            let expected = match File::options().read(true).write(true).open(&log) {
                Ok(_) if mode == 0o400 => {
                    assert!(
                        waived,
                        concat!(
                            "TOD_P1_WAIVED_ARMS does not list the key readonly-log: ",
                            arm!()
                        )
                    );
                    eprintln!(concat!("passed over: ", arm!()));
                    Ok(())
                }
                Ok(_) => Ok(()),
                Err(error) if mode == 0o400 && error.kind() == ErrorKind::PermissionDenied => {
                    Err(OpenError::Failed {
                        step: "check that the connection writes",
                        class: ErrorClass::Other,
                        code: 8,
                    })
                }
                Err(error) => panic!("open the log at mode {mode:o}: {error}"),
            };
            let connection = open_file(&peer.path).expect("open the handle's connection");
            let rows: i64 = connection
                .query_row("SELECT count(*) FROM blob", [], |row| row.get(0))
                .expect("read through the open log");
            assert_eq!(rows, 3, "the connection reads the peer's rows");
            fs::set_permissions(&log, fs::Permissions::from_mode(0o600))
                .expect("restore the log's mode");
            let store = open(&peer.root);
            assert_eq!(store.adopt(peer.at, connection), expected);
            assert_eq!(store.fault(), None, "a refused adopt quarantines nothing");
            assert_eq!(
                store.put(peer.at, B),
                Ok(ContentHash::of(B)),
                "the same handle puts after the mode is restored"
            );
            assert_eq!(log_len(&peer.path), 0, "the step empties the log");
            drop((store, peer.connection));
            peer.dir.finish();
        }
    }

    #[test]
    fn a_nonzero_busy_timeout_bounds_the_wait_at_a_peers_checkpoint() {
        const CEILING: usize = 64;
        const WAIT: Duration = Duration::from_millis(3);
        let mut peer = peer(
            "a_nonzero_busy_timeout_bounds_the_wait",
            85,
            Durability::Full,
        );
        let counts = Arc::new(Counts::default());
        let counted = Arc::clone(&counts);
        let steps = Arc::new(Stepped::default());
        let seen = Arc::clone(&steps);
        let store = adopted(&peer, |connection| {
            connection
                .busy_timeout(WAIT)
                .expect("set a busy timeout of 3 ms for the handle");
            steps.watch(connection);
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    seen.compiled(checkpoint_statement(&context.action));
                    if checkpoint_statement(&context.action)
                        && counted.checkpoints.fetch_add(1, Ordering::SeqCst) >= CEILING
                    {
                        return Authorization::Deny;
                    }
                    if matches!(context.action, AuthAction::Pragma { pragma_name, .. } if pragma_name.eq_ignore_ascii_case("busy_timeout"))
                    {
                        counted.timeouts.fetch_add(1, Ordering::SeqCst);
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
        });
        let store = Arc::new(store);
        let reader = open_file(&peer.path).expect("open the peer's reader");
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM blob;")
            .expect("hold a reader's snapshot");
        insert(&peer.connection, b"the peer's payload C");
        let (checkpoints, timeouts) = counts.read();
        let ran = steps.ran();
        let (answers, answered) = mpsc::channel();
        let (handle, at) = (Arc::clone(&store), peer.at);
        peer.connection
            .busy_handler(Some(move |_| {
                let began = Instant::now();
                let answer = handle.put(at, B);
                let _ = answers.send((answer, began.elapsed(), handle.fault()));
                false
            }))
            .expect("install the peer's busy handler");
        let busy: i64 = peer
            .connection
            .query_row("PRAGMA wal_checkpoint(FULL)", [], |row| row.get(0))
            .expect("run the peer's checkpoint");
        assert_eq!(busy, 1, "the peer's checkpoint ended at its reader");
        let (first, waited, fault) = answered
            .try_recv()
            .expect("the peer's checkpoint waited at its reader");
        let error = first.expect_err("the wait ends at the busy timeout");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        assert_eq!(error.detail(), BUSY);
        assert_eq!(fault, None, "a busy step quarantines nothing");
        assert!(
            waited >= WAIT,
            "the step answers busy once its busy timeout of {WAIT:?} has passed: {waited:?}"
        );
        let (runs, reads) = counts.read();
        let (runs, reads) = (runs - checkpoints, reads - timeouts);
        assert_eq!(
            runs, 0,
            "the step is busy at BEGIN IMMEDIATE and compiles no checkpoint statement"
        );
        assert_eq!(
            steps.ran() - ran,
            runs,
            "each checkpoint statement that the step compiled ran"
        );
        assert_eq!(
            reads, 0,
            "the step waits out its busy timeout at BEGIN IMMEDIATE and reads no timeout"
        );
        reader
            .execute_batch("COMMIT")
            .expect("end the reader's snapshot");
        assert_eq!(
            store.put(at, B),
            Ok(ContentHash::of(B)),
            "the step runs again"
        );
        assert_eq!(log_len(&peer.path), 0, "the log holds no byte");
        drop((store, reader, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn the_engine_compiles_a_checkpoint_statement_again_at_each_run_behind_its_reset() {
        let peer = peer(
            "the_engine_compiles_a_checkpoint_statement_again",
            124,
            Durability::Full,
        );
        let mut connection = open_file(&peer.path).expect("open a connection");
        let counts = Arc::new(Counts::default());
        counting(&mut connection, &counts);
        for mode in ["NOOP", "FULL", "TRUNCATE"] {
            let (compiled, _) = counts.read();
            let mut statement = connection
                .prepare(&format!("PRAGMA main.wal_checkpoint({mode})"))
                .expect("prepare the checkpoint statement");
            for run in 1..=3 {
                let busy: i64 = statement
                    .query_one([], |row| row.get(0))
                    .expect("run the checkpoint statement");
                assert_eq!(busy, 0, "{mode}: run {run} is whole");
                assert_eq!(
                    counts.read().0 - compiled,
                    run,
                    "{mode}: the authorizer counts run {run} of the one prepared statement"
                );
            }
        }
        drop((connection, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn the_step_syncs_the_log_through_the_descriptor_it_opened_ahead_of_the_checkpoint() {
        let peer = peer(
            "the_step_syncs_the_log_through_the_descriptor",
            86,
            Durability::Full,
        );
        let log = sidecar(&peer.path, "-wal");
        let aside = peer.dir.made_file(peer.dir.join("aside"));
        let armed = Arc::new(AtomicBool::new(false));
        let (moving, from, to) = (Arc::clone(&armed), log.clone(), aside.clone());
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if checkpoint_statement(&context.action) && moving.swap(false, Ordering::SeqCst)
                    {
                        let _ = fs::rename(&from, &to);
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
        });
        armed.store(true, Ordering::SeqCst);
        assert_eq!(
            store.put(peer.at, B),
            Ok(ContentHash::of(B)),
            "the step syncs the descriptor it opened while the log stood at its name"
        );
        assert!(
            !armed.load(Ordering::SeqCst),
            "the checkpoint statement compiled"
        );
        let moved = fs::symlink_metadata(&aside).expect("read the log at its new name");
        assert_eq!(moved.len(), 0, "the step emptied the log it opened");
        assert!(
            fs::symlink_metadata(&log).is_err(),
            "no later open made a log at the old name"
        );
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_first_gets_statement_runs_behind_the_block_and_a_refusal_runs_none() {
        for (leg, draw) in [("passed", 84), ("refused", 85)] {
            let peer = peer(
                &format!("a_first_gets_statement_{leg}"),
                draw,
                Durability::Full,
            );
            let record = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&record);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        let entry = match context.action {
                            AuthAction::Pragma {
                                pragma_name,
                                pragma_value,
                            } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") => {
                                Some(pragma_value.unwrap_or_default().to_owned())
                            }
                            AuthAction::Transaction { operation } => Some(format!("{operation:?}")),
                            AuthAction::Select => Some("Select".to_owned()),
                            _ => None,
                        };
                        seen.lock().expect("lock the record").extend(entry);
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            if leg == "refused" {
                let log = sidecar(&peer.path, "-wal");
                let cut = fs::metadata(&log).expect("read the log").len() - 512;
                File::options()
                    .write(true)
                    .open(&log)
                    .and_then(|file| file.set_len(cut))
                    .expect("cut the log inside its last admitted frame");
            }
            record.lock().expect("lock the record").clear();
            let answer = store.get(peer.at, &ContentHash::of(B));
            let record = std::mem::take(&mut *record.lock().expect("lock the record"));
            let select = record.iter().position(|entry| entry == "Select");
            if leg == "passed" {
                assert_eq!(
                    answer,
                    Ok(Some(B.to_vec())),
                    "the first get answers the payload"
                );
                let truncate = record.iter().position(|entry| entry == "TRUNCATE");
                assert!(
                    truncate.is_some() && select > truncate,
                    "the payload's statement runs behind the block's pass: {record:?}"
                );
            } else {
                let error = answer.expect_err("the comparison refuses the short log");
                assert_eq!(
                    (error.kind(), error.detail()),
                    (PortErrorKind::Unavailable, REFUSED)
                );
                assert_eq!(
                    select, None,
                    "the refused get prepares no payload statement: {record:?}"
                );
            }
            drop((store, peer.connection));
            peer.dir.finish();
        }
    }

    #[test]
    fn a_first_get_syncs_the_log_through_the_handles_sync_ahead_of_the_pass() {
        let peer = peer("a_first_get_syncs_the_log", 86, Durability::Full);
        let mut store = adopted(&peer, |connection| {
            no_wait(connection);
            threshold(connection);
        });
        store.sync = super::failed_sync;
        let log = sidecar(&peer.path, "-wal");
        let held = log_len(&peer.path);
        assert!(
            held > peer.cut as u64,
            "the log at its own name holds the peer's frames"
        );
        let before = snapshot(&peer.path);
        let entry = super::entry_at(&log);
        super::SYNCED.take();
        let error = store
            .get(peer.at, &ContentHash::of(B))
            .expect_err("a device refuses the sync");
        assert_eq!(
            super::SYNCED.take(),
            entry.into_iter().collect::<Vec<_>>(),
            "the first get's failing sync is of the entry at the log's name"
        );
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store
            .fault()
            .expect("a failed log sync quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            ("sync the compartment's log", ErrorClass::Io, 22),
            "{fault}"
        );
        assert_eq!(log_len(&peer.path), held, "the log keeps its bytes");
        assert!(
            snapshot(&peer.path) == before,
            "no checkpoint copies a frame ahead of the sync"
        );
        assert_eq!(
            settings(&store, peer.at),
            (77, true),
            "a quarantining sync holds the checkpoint on close"
        );
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_changed_stored_checksum_of_the_log_header_refuses_the_first_use() {
        thread_local! {
            static HEADS: std::cell::RefCell<Vec<Vec<u8>>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        fn heading(file: &File) -> std::io::Result<()> {
            let mut head = vec![0; 32];
            let read = file.read_at(&mut head, 0)?;
            head.truncate(read);
            HEADS.with_borrow_mut(|heads| heads.push(head));
            file.sync_all()
        }
        let peer = peer("a_changed_stored_checksum", 470, Durability::Full);
        let mut store = adopted(&peer, |_| {});
        store.sync = heading;
        let log = sidecar(&peer.path, "-wal");
        let admitted = fs::read(&log).expect("read the log")[..32].to_vec();
        let mut changed = admitted.clone();
        changed[24] ^= 1;
        changed[31] ^= 1;
        let past = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
        File::options()
            .write(true)
            .open(&log)
            .and_then(|file| {
                file.write_all_at(&changed, 0)?;
                file.set_modified(past)
            })
            .expect("change the stored checksum behind the admission and set the log's time");
        let error = store
            .get(peer.at, &ContentHash::of(B))
            .expect_err("the first use refuses");
        assert_eq!(
            (error.kind(), error.detail()),
            (PortErrorKind::Unavailable, REFUSED),
            "the first use answers the comparison's refusal"
        );
        let fault = crate::Fault {
            step: "compare the log with the engine's index",
            class: ErrorClass::Other,
            code: 0,
        };
        assert_eq!(
            store.fault(),
            Some(fault),
            "the refusal quarantines the handle"
        );
        assert_eq!(
            HEADS.take(),
            Vec::<Vec<u8>>::new(),
            "the refused first use syncs nothing"
        );
        let time = fs::metadata(&log).and_then(|found| found.modified());
        assert_eq!(
            (
                fs::read(&log).expect("read the log")[..32].to_vec(),
                time.ok()
            ),
            (changed, Some(past)),
            "the log's header holds the changed bytes, and the log's time has not moved"
        );
        drop(store);
        overwrite(&peer.path, &admitted);
        let later = open(&peer.root);
        for payload in [A, B] {
            assert_eq!(
                later.get(peer.at, &ContentHash::of(payload)),
                Ok(Some(payload.to_vec())),
                "a later handle beside the peer's connection reads the peer's payloads"
            );
        }
        drop((later, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_refused_comparison_leaves_a_changed_stored_checksum_of_the_log_header() {
        let watched = watched("a_refused_comparison_leaves_a_changed_stored", 472, |_| {});
        let mut copy = watched.device_copy();
        copy[24] ^= 1;
        copy[31] ^= 1;
        let file = snapshot(&watched.path)[0].clone().expect("the file stands");
        let (path, written) = (watched.path.clone(), copy.clone());
        watched.arm(move || overwrite(&path, &written));
        watched.taken();
        let error = watched
            .store
            .put(watched.at, b"the handle's payload C")
            .expect_err("the comparison refuses");
        let (dir, ..) = refused(watched, &error, &file, &copy);
        dir.finish();
    }

    #[test]
    fn a_log_header_that_fails_its_own_checksum_ahead_of_the_adoption_refuses_the_first_put() {
        for byte in [24, 31] {
            let name = format!("a_log_header_that_fails_its_own_checksum_{byte}");
            let watched = watched(&name, 474, move |connection| {
                let path = Path::new(connection.path().expect("the file's path"));
                let mut head = [0; 32];
                File::open(sidecar(path, "-wal"))
                    .and_then(|log| log.read_exact_at(&mut head, 0))
                    .expect("read the log header");
                head[byte] ^= 1;
                overwrite(path, &head);
            });
            let [file, log] = snapshot(&watched.path);
            watched.taken();
            let error = watched
                .store
                .put(watched.at, b"the handle's payload C")
                .expect_err("the comparison refuses");
            let (file, log) = (file.expect("the file stands"), log.expect("the log stands"));
            let (dir, ..) = refused(watched, &error, &file, &log);
            dir.finish();
        }
    }

    #[test]
    fn a_rollback_mode_file_beside_a_log_whose_header_fails_its_checksum_refuses_each_first_use() {
        let at = compartment(476);
        let dir = fresh("a_rollback_mode_file_beside_a_changed_log");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let store = created(&dir, &root, Durability::Full);
        assert_eq!(store.put(at, STORED), Ok(ContentHash::of(STORED)));
        drop(store);
        let path = root.join(crate::hex(at) + ".db");
        let plain = Connection::open(&path).expect("open the closed file");
        let mode: String = plain
            .query_one("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
            .expect("leave the write-ahead log");
        assert_eq!(mode, "delete", "the file leaves the write-ahead log");
        plain.close().expect("close the plain connection");
        let log = sidecar(&path, "-wal");
        fs::write(&log, [7; 4096]).expect("make a log of 4,096 bytes of 7");
        fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).expect("set 0600");
        let kept = snapshot(&path);
        assert_eq!(
            (
                kept[0].as_ref().map(|file| file[18..20].to_vec()),
                kept[1].as_deref()
            ),
            (Some(vec![1, 1]), Some(&[7; 4096][..])),
            "a rollback-mode header beside the made log"
        );
        let fault = crate::Fault {
            step: "compare the log with the engine's index",
            class: ErrorClass::Other,
            code: 0,
        };
        for handle in ["the first handle", "the second handle"] {
            let store = open(&root);
            let error = store
                .get(at, &ContentHash::of(STORED))
                .expect_err("the comparison refuses");
            assert_eq!(
                (error.kind(), error.detail(), store.fault()),
                (PortErrorKind::Unavailable, REFUSED, Some(fault)),
                "{handle}: the first use answers the comparison's refusal and quarantines the handle"
            );
            assert!(
                snapshot(&path) == kept,
                "{handle}: the refused first use keeps the file's and the log's bytes"
            );
            drop(store);
            assert!(
                snapshot(&path) == kept,
                "{handle}: the handle's drop keeps the file's and the log's bytes"
            );
        }
        dir.finish();
    }

    #[test]
    fn a_failed_sync_behind_the_checkpoint_quarantines_the_handle() {
        let peer = peer("a_failed_sync_behind_the_checkpoint", 87, Durability::Full);
        let mut store = adopted(&peer, |connection| {
            no_wait(connection);
            threshold(connection);
        });
        store.sync = super::failed_sync;
        let log = sidecar(&peer.path, "-wal");
        let held = log_len(&peer.path);
        assert!(
            held > peer.cut as u64,
            "the log at its own name holds the peer's frames"
        );
        let before = snapshot(&peer.path);
        let entry = super::entry_at(&log);
        super::SYNCED.take();
        let put = store.put(peer.at, B);
        assert_eq!(
            super::SYNCED.take(),
            entry.into_iter().collect::<Vec<_>>(),
            "the failing sync is of the entry at the log's name, read ahead of the put"
        );
        let left = log_len(&peer.path);
        let behind = [bounded(&peer.path), bounded(&log)];
        let error = put.expect_err("a device refuses the sync");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store
            .fault()
            .expect("a failed log sync quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            ("sync the compartment's log", ErrorClass::Io, 22),
            "{fault}"
        );
        assert_eq!(
            left, held,
            "the second write's sync fails ahead of the pass, and the log keeps its bytes"
        );
        assert!(
            behind == before,
            "behind the refused sync the compartment's file and the log hold the bytes they held ahead of the put: no checkpoint copies a frame ahead of the sync"
        );
        assert_eq!(
            settings(&store, peer.at),
            (77, true),
            "a quarantining sync turns the checkpoint on close off"
        );
        drop((store, peer.connection));
        peer.dir.finish();

        let peer = self::peer("a_refusal_beside_a_failing_sync", 89, Durability::Full);
        let mut store = adopted(&peer, |connection| {
            no_wait(connection);
            threshold(connection);
        });
        store.sync = super::failed_sync;
        let log = sidecar(&peer.path, "-wal");
        let cut = fs::metadata(&log).expect("read the log").len() - 512;
        File::options()
            .write(true)
            .open(&log)
            .and_then(|file| file.set_len(cut))
            .expect("cut the log inside its last admitted frame");
        let before = snapshot(&peer.path);
        super::SYNCED.take();
        let error = store
            .put(peer.at, B)
            .expect_err("the comparison refuses the short log");
        assert_eq!(
            super::SYNCED.take(),
            Vec::new(),
            "the refusal tries no sync"
        );
        assert_eq!(
            (error.kind(), error.detail()),
            (PortErrorKind::Unavailable, REFUSED)
        );
        let fault = store.fault().expect("the refusal quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            (
                "compare the log with the engine's index",
                ErrorClass::Other,
                0
            )
        );
        assert!(snapshot(&peer.path) == before, "the refusal copies nothing");
        assert_eq!(settings(&store, peer.at), (77, true));
        drop((store, peer.connection));
        peer.dir.finish();

        let peer = self::peer(
            "a_failed_sync_behind_a_peers_truncation",
            88,
            Durability::Full,
        );
        let mut store = adopted(&peer, |connection| {
            no_wait(connection);
            threshold(connection);
        });
        store.sync = super::failed_sync;
        let log = sidecar(&peer.path, "-wal");
        let old = fs::read(&log).expect("read the log");
        let truncated: (i64, i64, i64) = peer
            .connection
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("run the peer's truncating checkpoint");
        assert_eq!(
            truncated,
            (0, 0, 0),
            "the peer's truncation empties the log"
        );
        fs::write(&log, &old).expect("write the log's old bytes back");
        let error = store
            .put(peer.at, B)
            .expect_err("a device refuses the block's last sync");
        assert_eq!(
            (error.kind(), error.detail()),
            (
                PortErrorKind::Unavailable,
                "sync the compartment's log failed: I/O error, code 22"
            )
        );
        let fault = store
            .fault()
            .expect("a failed log sync quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            ("sync the compartment's log", ErrorClass::Io, 22)
        );
        assert_eq!(
            log_len(&peer.path),
            0,
            "with no frame admitted the pass runs ahead of the failed sync"
        );
        assert_eq!(settings(&store, peer.at), (77, true));
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_failed_final_sync_after_truncation_leaves_first_use_owed() {
        let peer = peer("failed_final_sync_after_truncation", 155, Durability::Full);
        let store = adopted(&peer, no_wait);
        assert!(log_len(&peer.path) > 0);
        let calls = AtomicUsize::new(0);
        let sync = |log: &File| match calls.fetch_add(1, Ordering::SeqCst) {
            1 => Err(std::io::Error::from_raw_os_error(22)),
            _ => log.sync_all(),
        };
        let answer = {
            let mut state = store.lock();
            let entry = state
                .open
                .get_mut(&peer.at)
                .expect("the adopted compartment");
            let used = store.first_use(peer.at, entry, &sync);
            let mark = (calls.load(Ordering::SeqCst), state.open[&peer.at].used);
            assert_eq!(
                mark,
                (2, false),
                "the block's last sync fails, and the mark stays unset"
            );
            crate::error::settle(&mut state, used)
        };
        assert_eq!(log_len(&peer.path), 0);
        let error = answer.expect_err("the final sync fails after the pass empties the log");
        assert_eq!(error.kind(), PortErrorKind::Unavailable);
        let fault = store
            .fault()
            .expect("the final sync quarantines the handle");
        assert_eq!(
            (fault.step, fault.class),
            ("sync the compartment's log", ErrorClass::Io)
        );
        assert!(settings(&store, peer.at).1);
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_failed_sync_beside_an_empty_log_sets_no_setting() {
        let at = compartment(88);
        let (dir, root) = super::stored("a_failed_sync_beside_an_empty_log", at, STORED);
        let path = root.join(crate::hex(at) + ".db");
        let mut store = open(&root);
        let mut connection = open_file(&path).expect("open the handle's connection");
        threshold(&mut connection);
        store.adopt(at, connection).expect("adopt the connection");
        store.sync = super::failed_sync;
        assert_eq!(log_len(&path), 0, "the log holds no byte");
        let put = store.put(at, STORED);
        put.expect_err("a device refuses the sync");
        let fault = store
            .fault()
            .expect("a failed log sync quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            ("sync the compartment's log", ErrorClass::Io, 22),
            "{fault}"
        );
        assert_eq!(
            settings(&store, at),
            (77, false),
            "beside an empty log a failed sync sets no setting"
        );
        drop(store);
        dir.finish();
    }

    /// Each leg's progress handler raises one interrupt inside the step that returns the statement's row, and
    /// the engine reports that interrupt at the statement's next step.
    #[test]
    fn an_engine_error_behind_a_statements_row_quarantines() {
        const INTERRUPTED: &str = "empty the compartment's log failed: other error, code 9";
        {
            let (leg, draw) = ("timeout", 90);
            let peer = peer(
                &format!("an_engine_error_behind_the_{leg}s_row"),
                draw,
                Durability::Full,
            );
            let counts = Arc::new(Counts::default());
            let armed = Arc::new(AtomicBool::new(false));
            let steps = Arc::new(AtomicUsize::new(0));
            let (seen, due) = (Arc::clone(&counts), Arc::clone(&armed));
            let stepped = Arc::clone(&steps);
            let store = adopted(&peer, |connection| {
                no_wait(connection);
                threshold(connection);
                counting(connection, &counts);
                let interrupt = connection.get_interrupt_handle();
                connection
                    .progress_handler(
                        1,
                        Some(move || {
                            stepped.fetch_add(1, Ordering::SeqCst);
                            if seen.read().1 > 0 && due.swap(false, Ordering::SeqCst) {
                                interrupt.interrupt();
                            }
                            false
                        }),
                    )
                    .expect("install the progress handler");
            });
            let beside = compartment(94);
            peer.dir.made_database(store.path(beside));
            assert_eq!(open(&peer.root).put(beside, B), Ok(ContentHash::of(B)));
            let beside_counts = Arc::new(Counts::default());
            let mut sound =
                open_file(&store.path(beside)).expect("open the other compartment's connection");
            counting(&mut sound, &beside_counts);
            store
                .adopt(beside, sound)
                .expect("adopt the other compartment's connection");
            let (checkpoints, timeouts) = counts.read();
            assert_eq!(timeouts, 0, "{leg}: admission reads no timeout");
            armed.store(true, Ordering::SeqCst);
            let answer = store.put(peer.at, B);
            assert!(
                !armed.load(Ordering::SeqCst),
                "{leg}: the handler raised the interrupt"
            );
            let error = answer.expect_err("the statement's last step reports the interrupt");
            assert_eq!(error.kind(), PortErrorKind::Unavailable, "{leg}: {error}");
            assert_eq!(error.detail(), INTERRUPTED, "{leg}");
            let fault = store.fault().expect("the handle is quarantined");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("empty the compartment's log", ErrorClass::Other, 9),
                "{leg}"
            );
            let ran = (checkpoints, 1);
            assert_eq!(
                counts.read(),
                ran,
                "{leg}: the read of the timeout ahead of the checkpoint statement fails, and no checkpoint statement runs"
            );
            assert!(
                log_len(&peer.path) > 0,
                "{leg}: the timeout's read copies nothing"
            );
            assert_eq!(
                marks(&store, peer.at),
                (false, false),
                "{leg}: the mark of the first use stays unset"
            );
            let refused = store
                .put(peer.at, B)
                .expect_err("the quarantined handle refuses a put");
            assert_eq!(
                (refused.kind(), refused.detail()),
                (
                    PortErrorKind::Unavailable,
                    &*format!("the handle is quarantined by its first fault: {INTERRUPTED}")
                ),
                "{leg}"
            );
            assert_eq!(
                counts.read(),
                ran,
                "{leg}: the refused put prepares no statement"
            );
            let refusal = format!("the handle is quarantined by its first fault: {INTERRUPTED}");
            let counted = || {
                (
                    counts.actions(),
                    steps.load(Ordering::SeqCst),
                    beside_counts.actions(),
                )
            };
            for (put, into, bytes) in [
                ("a second payload", peer.at, super::LATER),
                ("the named payload into another compartment", beside, B),
                ("the named payload a second time", peer.at, B),
            ] {
                let before = counted();
                let answer = store.put(into, bytes);
                assert_eq!(
                    (
                        answer
                            .as_ref()
                            .map_err(|error| (error.kind(), error.detail())),
                        counted(),
                        store.fault()
                    ),
                    (
                        Err((PortErrorKind::Unavailable, &*refusal)),
                        before,
                        Some(fault)
                    ),
                    "{leg}: the quarantined handle refuses {put}, keeps its fault, and compiles and steps no statement"
                );
            }
            let quiet = counted();
            assert_eq!(
                settings(&store, peer.at),
                (77, true),
                "{leg}: a quarantining step turns the checkpoint on close off"
            );
            assert_eq!(pragma(&store, beside, "busy_timeout"), 5000);
            let live = counted();
            assert!(
                live.0 > quiet.0 && live.1 > quiet.1 && live.2 > quiet.2,
                "{leg}: each count rises with a statement of its connection: {quiet:?}, then {live:?}"
            );
            drop((store, peer.connection));
            peer.dir.finish();
        }
    }

    #[test]
    fn an_interrupt_behind_the_checkpoint_statements_row_holds_the_step_back() {
        let peer = peer(
            "an_interrupt_behind_the_checkpoint_statements_row",
            89,
            Durability::Full,
        );
        let counts = Arc::new(Counts::default());
        let armed = Arc::new(AtomicBool::new(false));
        let (due, path) = (Arc::clone(&armed), peer.path.clone());
        let store = adopted(&peer, |connection| {
            no_wait(connection);
            threshold(connection);
            counting(connection, &counts);
            let interrupt = connection.get_interrupt_handle();
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        if log_len(&path) == 0 && due.swap(false, Ordering::SeqCst) {
                            interrupt.interrupt();
                        }
                        false
                    }),
                )
                .expect("install the progress handler");
        });
        let (checkpoints, timeouts) = counts.read();
        armed.store(true, Ordering::SeqCst);
        let error = store
            .put(peer.at, B)
            .expect_err("the statement's last step reports the interrupt");
        assert!(
            !armed.load(Ordering::SeqCst),
            "the handler raised the interrupt"
        );
        assert_eq!(
            (error.kind(), error.detail()),
            (PortErrorKind::Unavailable, BUSY)
        );
        assert_eq!(
            store.fault(),
            None,
            "an interrupt of the checkpoint statement holds the step back and quarantines nothing"
        );
        assert_eq!(
            counts.read(),
            (checkpoints + 1, timeouts + 2),
            "the step runs one checkpoint and reads the timeout ahead of it and behind its restore"
        );
        assert_eq!(
            log_len(&peer.path),
            0,
            "the checkpoint's row stands behind the truncation"
        );
        assert_eq!(
            marks(&store, peer.at),
            (false, false),
            "the mark of the first use stays unset"
        );
        assert_eq!(
            settings(&store, peer.at),
            (77, true),
            "behind a held-back step the close checkpoint stays held"
        );
        assert_eq!(
            store.put(peer.at, B),
            Ok(ContentHash::of(B)),
            "the handle stays usable"
        );
        assert_eq!(
            marks(&store, peer.at),
            (true, true),
            "the next put ends the first use"
        );
        assert_eq!(store.fault(), None);
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_rollback_that_the_engine_skips_is_run_again_by_the_write_path() {
        use rusqlite::hooks::TransactionOperation;

        let peer = peer("a_skipped_rollback_is_run_again", 90, Durability::NoSync);
        let armed = Arc::new(AtomicBool::new(false));
        let rollbacks = Arc::new(AtomicUsize::new(0));
        let (active, seen) = (Arc::clone(&armed), Arc::clone(&rollbacks));
        let store = adopted(&peer, |connection| {
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    let AuthAction::Transaction { operation } = context.action else {
                        return Authorization::Allow;
                    };
                    let skipped = active.load(Ordering::SeqCst)
                        && match operation {
                            TransactionOperation::Rollback => {
                                seen.fetch_add(1, Ordering::SeqCst) == 0
                            }
                            TransactionOperation::Unknown => true,
                            _ => false,
                        };
                    if skipped {
                        Authorization::Ignore
                    } else {
                        Authorization::Allow
                    }
                }))
                .expect("install the authorizer");
        });
        armed.store(true, Ordering::SeqCst);
        let error = store
            .put(peer.at, b"staged")
            .expect_err("a skipped commit fails");
        assert_eq!(error.kind(), PortErrorKind::OutcomeUnknown, "{error}");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "commit the payload", "{fault}");
        assert_eq!(
            rollbacks.load(Ordering::SeqCst),
            2,
            "the write path runs the skipped rollback again"
        );
        assert_eq!(
            store.adopt(
                peer.at,
                open_file(&peer.path).expect("open a second connection")
            ),
            Err(OpenError::AlreadyOpen),
            "the handle keeps the connection that the second rollback freed"
        );
        insert(&peer.connection, b"the peer writes behind the rollback");
        assert_eq!(store.get(peer.at, &ContentHash::of(b"staged")), Ok(None));
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[test]
    fn a_log_that_holds_bytes_at_0700_is_admitted() {
        let peer = peer("a_log_that_holds_bytes_at_0700", 91, Durability::Full);
        let log = sidecar(&peer.path, "-wal");
        fs::set_permissions(&log, fs::Permissions::from_mode(0o700)).expect("set the log to 0700");
        let store = open(&peer.root);
        assert_eq!(
            store.get(peer.at, &ContentHash::of(B)),
            Ok(Some(B.to_vec())),
            "a log that holds bytes under its owner's write bit opens"
        );
        drop((store, peer.connection));
        peer.dir.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_engine_file_name_past_the_path_bound_answers_the_metadata_step() {
        const PATH_BOUND: usize = 4095;
        const UNREAD: &str =
            "the compartment's file: read a compartment file's metadata failed: I/O error, code 36";
        let at = compartment(92);
        let dir = fresh("an_engine_file_name_past_the_path_bound");
        let name = crate::hex(at) + ".db";
        let fitted = PATH_BOUND - name.len() - 3;
        let scratch = dir.as_os_str().len();
        assert!(
            scratch + 2 <= fitted,
            "the scratch directory's path holds {scratch} bytes and leaves no room for a root of {fitted} bytes, \
             under which the compartment's file name fits the path bound of {PATH_BOUND} bytes"
        );
        let mut root = dir.to_path_buf();
        while root.as_os_str().len() < fitted {
            let room = fitted - root.as_os_str().len() - 1;
            let part = if room > 200 { 200.min(room - 2) } else { room };
            root.push("d".repeat(part));
            fs::create_dir(&root).expect("make a directory of the long root");
            dir.made_dir(&root);
        }
        let path = root.join(&name);
        assert_eq!(path.as_os_str().len(), PATH_BOUND - 2);
        dir.made_file(root.join(crate::root::MARKER));
        let store = created(&dir, &root, Durability::Full);
        let unread = |leg: &str| {
            let error = store
                .get(at, &ContentHash::of(A))
                .expect_err("an engine file's entry cannot be read");
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, UNREAD),
                "{leg}"
            );
        };
        unread("beside no file at the compartment's name");
        File::create_new(dir.made_file(&path)).expect("make a file at the compartment's name");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
            .expect("set the file to 0600");
        unread("beside a file at the compartment's name");
        drop(store);
        dir.finish();
    }

    mod compares {
        use super::*;

        const C: &[u8] = b"the handle's payload C";

        fn index_header(watched: &Watched) -> [u8; 100] {
            let index = watched.index.get_or_init(|| {
                File::open(sidecar(&watched.path, "-shm")).expect("open the index")
            });
            let mut header = [0; 100];
            index
                .read_exact_at(&mut header, 0)
                .expect("read the index header");
            header
        }

        #[test]
        fn a_zeroed_index_header_or_one_that_fails_its_own_checksum_is_refused() {
            let watched = watched(
                "a_zeroed_index_header_or_one_that_fails_its_checksum",
                468,
                |_| {},
            );
            let live = index_header(&watched);
            let word = |at: usize| {
                u32::from_ne_bytes([live[at], live[at + 1], live[at + 2], live[at + 3]])
            };
            assert!(
                live[12] == 1 && word(16) > 0,
                "the live header is initialized and admits frames"
            );
            let before = fs::read(sidecar(&watched.path, "-wal")).expect("read the log");
            let page = u32::from_be_bytes([before[8], before[9], before[10], before[11]]);
            let log = File::options()
                .read(true)
                .write(true)
                .open(sidecar(&watched.path, "-wal"))
                .expect("open the log");
            let mut summed = live;
            summed[40] ^= 1;
            summed[88] ^= 1;
            let mut counted = live;
            counted[16..20].fill(0);
            counted[64..68].fill(0);
            assert!(
                counted[..48] == counted[48..96]
                    && counted[12] == 1
                    && crate::write::checksum(cfg!(target_endian = "big"), (0, 0), &counted[..40])
                        != (word(40), word(44)),
                "the counted header's copies are equal, it is initialized, it admits 0 frames, and its stored \
                 checksum is not its own"
            );
            let calls = std::cell::Cell::new(0);
            let sync = |_: &File| {
                calls.set(calls.get() + 1);
                Ok(())
            };
            let failed = |error: std::io::Error| -> crate::error::Failure {
                panic!("the log's I/O fails: {error}")
            };
            for (leg, header) in [
                ("zeroed", [0; 100]),
                ("summed", summed),
                ("counted", counted),
            ] {
                let Err(failure) = crate::write::compare(&log, Some(header), page, &sync, failed)
                else {
                    panic!("{leg}: the header is refused");
                };
                assert_eq!(
                    failure
                        .fault
                        .map(|fault| (fault.step, fault.class, fault.code)),
                    Some((
                        "compare the log with the engine's index",
                        crate::ErrorClass::Other,
                        0
                    )),
                    "{leg}: the refusal quarantines at the comparison"
                );
                assert_eq!(calls.get(), 0, "{leg}: the refusal tries no sync");
            }
            assert!(
                fs::read(sidecar(&watched.path, "-wal")).expect("read the log") == before,
                "the refusals leave the log's bytes"
            );
            assert!(
                crate::write::compare(&log, Some(live), page, &sync, failed).is_ok(),
                "the control: the live header passes"
            );
            assert_eq!(calls.get(), 1, "the control syncs the log once");
            drop(log);
            let Watched { dir, store, .. } = watched;
            drop(store);
            dir.finish();
        }

        #[test]
        fn each_refusal_of_the_comparison_tries_no_sync_and_a_count_of_0_requires_nothing() {
            let watched = watched("each_refusal_of_the_comparison_tries_no_sync", 473, |_| {});
            let live = index_header(&watched);
            let word = |at: usize| {
                u32::from_ne_bytes([live[at], live[at + 1], live[at + 2], live[at + 3]])
            };
            let admitted = word(16);
            assert!(
                live[12] == 1 && admitted > 0 && word(96) == 0,
                "the live header is initialized, admits frames and counts none as copied"
            );
            let edited = |at: usize, bytes: &[u8]| {
                let mut header = live;
                header[at..at + bytes.len()].copy_from_slice(bytes);
                let own =
                    crate::write::checksum(cfg!(target_endian = "big"), (0, 0), &header[..40]);
                header[40..44].copy_from_slice(&own.0.to_ne_bytes());
                header[44..48].copy_from_slice(&own.1.to_ne_bytes());
                header.copy_within(..48, 48);
                header
            };
            let (mut copies, mut copied) = (live, live);
            copies[64] ^= 1;
            copied[96..].copy_from_slice(&(admitted + 1).to_ne_bytes());
            let mut counted = edited(16, &0_u32.to_ne_bytes());
            counted[96..].copy_from_slice(&7_u32.to_ne_bytes());
            let before = fs::read(sidecar(&watched.path, "-wal")).expect("read the log");
            let page = u32::from_be_bytes([before[8], before[9], before[10], before[11]]);
            let log = File::options()
                .read(true)
                .write(true)
                .open(sidecar(&watched.path, "-wal"))
                .expect("open the log");
            let past = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
            let time = || log.metadata().and_then(|found| found.modified()).ok();
            let calls = std::cell::Cell::new(0);
            let sync = |_: &File| {
                calls.set(calls.get() + 1);
                Ok(())
            };
            let failed = |error: std::io::Error| -> crate::error::Failure {
                panic!("the log's I/O fails: {error}")
            };
            for (leg, header, written) in [
                ("no index", None, false),
                ("copies", Some(copies), false),
                ("copied", Some(copied), false),
                (
                    "short",
                    Some(edited(16, &(admitted + 1).to_ne_bytes())),
                    false,
                ),
                ("first salt", Some(edited(32, &[live[32] ^ 1])), false),
                ("second salt", Some(edited(36, &[live[36] ^ 1])), false),
                ("sum", Some(edited(24, &[live[24] ^ 1])), true),
            ] {
                log.set_modified(past).expect("set the log's time");
                let Err(failure) = crate::write::compare(&log, header, page, &sync, failed) else {
                    panic!("{leg}: the comparison refuses");
                };
                assert_eq!(
                    failure
                        .fault
                        .map(|fault| (fault.step, fault.class, fault.code)),
                    Some((
                        "compare the log with the engine's index",
                        crate::ErrorClass::Other,
                        0
                    )),
                    "{leg}: the refusal quarantines at the comparison"
                );
                assert_eq!(calls.get(), 0, "{leg}: the refusal tries no sync");
                assert_eq!(
                    time() == Some(past),
                    !written,
                    "{leg}: only a refusal behind the header's salts has written the log back"
                );
                assert!(
                    fs::read(sidecar(&watched.path, "-wal")).expect("read the log") == before,
                    "{leg}: the refusal leaves the log's bytes"
                );
            }
            log.set_modified(past).expect("set the log's time");
            assert!(
                crate::write::compare(&log, Some(counted), page, &sync, failed).is_ok(),
                "a count of 0 beside a copied count of 7 passes"
            );
            assert_eq!(
                (calls.get(), time()),
                (0, Some(past)),
                "at a count of 0 the comparison syncs nothing and writes no byte of the log"
            );
            assert!(
                crate::write::compare(&log, Some(live), page, &sync, failed).is_ok(),
                "the control: the live header passes"
            );
            assert_eq!(calls.get(), 1, "the control syncs the log once");
            assert!(
                fs::read(sidecar(&watched.path, "-wal")).expect("read the log") == before,
                "the log keeps its bytes"
            );
            drop(log);
            let Watched { dir, store, .. } = watched;
            drop(store);
            dir.finish();
        }

        #[test]
        fn at_a_count_of_0_a_changed_log_header_is_refused_a_failed_read_fails_and_a_log_of_31_bytes_passes()
         {
            let watched = watched(
                "at_a_count_of_0_a_changed_log_header_is_refused",
                475,
                |_| {},
            );
            let mut counted = index_header(&watched);
            counted[16..20].fill(0);
            let own = crate::write::checksum(cfg!(target_endian = "big"), (0, 0), &counted[..40]);
            counted[40..44].copy_from_slice(&own.0.to_ne_bytes());
            counted[44..48].copy_from_slice(&own.1.to_ne_bytes());
            counted.copy_within(..48, 48);
            let live = fs::read(sidecar(&watched.path, "-wal")).expect("read the log");
            let (long, short) = (
                watched.dir.made_file(watched.dir.join("long-log")),
                watched.dir.made_file(watched.dir.join("short-log")),
            );
            fs::write(&long, &live[..64]).expect("write a log of 64 bytes");
            fs::write(&short, &live[..31]).expect("write a log of 31 bytes");
            let past = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
            let calls = std::cell::Cell::new(0);
            let sync = |_: &File| {
                calls.set(calls.get() + 1);
                Ok(())
            };
            let failed = |error: std::io::Error| {
                crate::Fault::io("the case's read", &error).quarantine(PortErrorKind::Unavailable)
            };
            let writes = File::options().write(true).open(&long);
            let writes = writes.expect("open the log of 64 bytes for writes alone");
            let short = File::options().read(true).write(true).open(&short);
            let short = short.expect("open the log of 31 bytes");
            for log in [&writes, &short] {
                log.set_modified(past).expect("set the log's time");
            }
            let time = |log: &File| log.metadata().and_then(|found| found.modified()).ok();
            let outcome = |log: &File| {
                let answer = crate::write::compare(log, Some(counted), 4_096, &sync, failed);
                answer.map_err(|failure| {
                    failure
                        .fault
                        .map(|fault| (fault.step, fault.class, fault.code))
                })
            };
            let unread = Err(Some(("the case's read", crate::ErrorClass::Io, 9)));
            assert_eq!(
                outcome(&writes),
                unread,
                "through a descriptor opened for writes alone, the failure of the system's error 9"
            );
            assert_eq!(outcome(&short), Ok(()), "a log of 31 bytes passes");
            let reads = File::open(&long).expect("open the log of 64 bytes for reads");
            assert_eq!(
                outcome(&reads),
                Ok(()),
                "a readable descriptor over the whole header passes"
            );
            assert_eq!(
                (calls.get(), time(&writes), fs::read(&long).ok()),
                (0, Some(past), Some(live[..64].to_vec())),
                "behind the failed read of 64 bytes and the whole header's pass: no sync, the log's time not moved \
                 and its bytes kept"
            );
            let turned = |at: usize| {
                let mut head = live[..64].to_vec();
                head[at] ^= 1;
                head
            };
            let mut zeroed = live[..64].to_vec();
            zeroed[24..32].fill(0);
            let changed = turned(24);
            let refusal = (
                "compare the log with the engine's index",
                crate::ErrorClass::Other,
                0,
            );
            for (leg, header) in [
                ("a stored checksum of zeros", &zeroed),
                (
                    "byte 0 changed, another magic than the engine's",
                    &turned(0),
                ),
                ("byte 16 changed, other salts than the index's", &turned(16)),
                ("byte 24 changed", &changed),
            ] {
                fs::write(&long, header).expect("change the log header");
                writes.set_modified(past).expect("set the log's time");
                assert_eq!(
                    (outcome(&reads), time(&writes), fs::read(&long).ok()),
                    (Err(Some(refusal)), Some(past), Some(header.clone())),
                    "a readable descriptor over a changed header, {leg}: the refusal, the log's time not moved and \
                     its bytes kept"
                );
            }
            for (length, answer) in [(32, unread), (31, Ok(()))] {
                writes.set_len(length).expect("cut the log");
                writes.set_modified(past).expect("set the log's time");
                assert_eq!(
                    (outcome(&writes), time(&writes), fs::read(&long).ok()),
                    (
                        answer,
                        Some(past),
                        Some(changed[..length as usize].to_vec())
                    ),
                    "a log of {length} bytes through a descriptor opened for writes alone: the failure of the \
                     system's error 9 where the step reads the header, else a pass; the log's time not moved and \
                     its bytes kept"
                );
            }
            assert_eq!(
                (calls.get(), time(&writes), time(&short)),
                (0, Some(past), Some(past)),
                "no sync, and the time of neither log has moved"
            );
            drop((writes, short, reads));
            let Watched { dir, store, .. } = watched;
            drop(store);
            dir.finish();
        }

        #[test]
        fn a_log_whose_magic_names_big_endian_checksums_is_summed_big_endian() {
            fn chained(
                word: fn([u8; 4]) -> u32,
                (mut first, mut second): (u32, u32),
                bytes: &[u8],
            ) -> (u32, u32) {
                for pair in bytes.as_chunks::<8>().0 {
                    let low = word([pair[0], pair[1], pair[2], pair[3]]);
                    let high = word([pair[4], pair[5], pair[6], pair[7]]);
                    first = first.wrapping_add(low).wrapping_add(second);
                    second = second.wrapping_add(high).wrapping_add(first);
                }
                (first, second)
            }
            let dir = fresh("a_log_whose_magic_names_big_endian_checksums");
            let path = dir.made_file(dir.join("log"));
            let mut bytes = vec![0; 32 + 24 + 512];
            let (head, frame) = bytes.split_at_mut(32);
            head[..4].copy_from_slice(&0x377f_0683_u32.to_be_bytes());
            head[4..8].copy_from_slice(&3_007_000_u32.to_be_bytes());
            head[8..12].copy_from_slice(&512_u32.to_be_bytes());
            head[16..24].copy_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
            let seed = chained(u32::from_be_bytes, (0, 0), &head[..24]);
            head[24..28].copy_from_slice(&seed.0.to_be_bytes());
            head[28..].copy_from_slice(&seed.1.to_be_bytes());
            frame[..4].copy_from_slice(&1_u32.to_be_bytes());
            frame[4..8].copy_from_slice(&1_u32.to_be_bytes());
            frame[8..16].copy_from_slice(&head[16..24]);
            for (at, byte) in frame[24..].iter_mut().enumerate() {
                *byte = u8::try_from(at % 251).expect("a byte");
            }
            let last = chained(u32::from_be_bytes, seed, &frame[..8]);
            let last = chained(u32::from_be_bytes, last, &frame[24..]);
            frame[16..20].copy_from_slice(&last.0.to_be_bytes());
            frame[20..24].copy_from_slice(&last.1.to_be_bytes());
            let other = chained(u32::from_le_bytes, seed, &bytes[32..40]);
            let other = chained(u32::from_le_bytes, other, &bytes[56..]);
            assert_ne!(last, other, "the fixture's sum differs by the word order");
            let mut index = [0_u8; 100];
            index[..4].copy_from_slice(&3_007_000_u32.to_ne_bytes());
            index[12] = 1;
            index[13] = 1;
            index[14..16].copy_from_slice(&512_u16.to_ne_bytes());
            index[16..20].copy_from_slice(&1_u32.to_ne_bytes());
            index[20..24].copy_from_slice(&1_u32.to_ne_bytes());
            index[24..28].copy_from_slice(&last.0.to_ne_bytes());
            index[28..32].copy_from_slice(&last.1.to_ne_bytes());
            index[32..40].copy_from_slice(&bytes[16..24]);
            let own = chained(u32::from_ne_bytes, (0, 0), &index[..40]);
            index[40..44].copy_from_slice(&own.0.to_ne_bytes());
            index[44..48].copy_from_slice(&own.1.to_ne_bytes());
            index.copy_within(..48, 48);
            fs::write(&path, &bytes).expect("write the log");
            let log = File::options()
                .read(true)
                .write(true)
                .open(&path)
                .expect("open the log");
            let calls = std::cell::Cell::new(0);
            let sync = |_: &File| {
                calls.set(calls.get() + 1);
                Ok(())
            };
            let failed = |error: std::io::Error| -> crate::error::Failure {
                panic!("the log's I/O fails: {error}")
            };
            let compared = crate::write::compare(&log, Some(index), 512, &sync, failed);
            assert!(
                compared.is_ok(),
                "a frame summed big-endian under the magic 0x377f0683 is the admitted one"
            );
            assert_eq!(
                calls.get(),
                1,
                "the comparison that holds syncs the log once"
            );
            assert!(
                fs::read(&path).expect("read the log") == bytes,
                "the log keeps its bytes"
            );
            let mut little = index;
            little[24..28].copy_from_slice(&other.0.to_ne_bytes());
            little[28..32].copy_from_slice(&other.1.to_ne_bytes());
            let own = chained(u32::from_ne_bytes, (0, 0), &little[..40]);
            little[40..44].copy_from_slice(&own.0.to_ne_bytes());
            little[44..48].copy_from_slice(&own.1.to_ne_bytes());
            little.copy_within(..48, 48);
            let Err(failure) = crate::write::compare(&log, Some(little), 512, &sync, failed) else {
                panic!("the frame's little-endian sum is refused under that magic");
            };
            assert_eq!(
                failure
                    .fault
                    .map(|fault| (fault.step, fault.class, fault.code)),
                Some((
                    "compare the log with the engine's index",
                    crate::ErrorClass::Other,
                    0
                ))
            );
            assert_eq!(calls.get(), 1, "the refusal tries no sync");
            drop(log);
            dir.finish();
        }

        #[test]
        fn an_index_with_a_second_name_is_refused() {
            let watched = watched("an_index_with_a_second_name_is_refused", 469, |_| {});
            let [file, log] =
                snapshot(&watched.path).map(|bytes| bytes.expect("the file and its log stand"));
            let alias = watched.dir.made_file(watched.dir.join("alias"));
            fs::hard_link(sidecar(&watched.path, "-shm"), &alias)
                .expect("give the index a second name");
            watched.taken();
            let error = watched
                .store
                .put(watched.at, C)
                .expect_err("the comparison refuses");
            let (dir, ..) = refused(watched, &error, &file, &log);
            dir.finish();
        }

        fn read(root: &Path, at: CompartmentId) -> [Option<Vec<u8>>; 4] {
            let later = open(root);
            let read = [STORED, A, B, C].map(|bytes| {
                later
                    .get(at, &ContentHash::of(bytes))
                    .expect("the later handle reads")
            });
            drop(later);
            read
        }

        #[test]
        fn a_drop_ahead_of_the_steps_read_refuses_a_first_put() {
            let watched = watched("a_drop_ahead_of_the_steps_read_at_a_put", 401, |_| {});
            let copy = watched.device_copy();
            let file = snapshot(&watched.path)[0].clone().expect("the file stands");
            let (path, written) = (watched.path.clone(), copy.clone());
            watched.arm(move || overwrite(&path, &written));
            watched.taken();
            let error = watched
                .store
                .put(watched.at, C)
                .expect_err("the comparison refuses");
            let get = watched.store.get(watched.at, &ContentHash::of(A));
            assert_eq!(
                get.map_err(|error| error.detail().to_owned()),
                Err(QUARANTINED.to_owned())
            );
            let (dir, root, at) = refused(watched, &error, &file, &copy);
            assert_eq!(
                read(&root, at),
                [Some(STORED.to_vec()), Some(A.to_vec()), None, None],
                "a later handle reads payloads 1 and 2"
            );
            dir.finish();
        }

        #[test]
        fn with_no_drop_the_same_stop_answers_ok() {
            let watched = watched("with_no_drop_the_same_stop_answers_ok", 402, |_| {});
            watched.arm(|| {});
            assert_eq!(watched.store.put(watched.at, B), Ok(ContentHash::of(B)));
            assert_eq!(log_len(&watched.path), 0, "the first use empties the log");
            let Watched {
                dir,
                root,
                at,
                store,
                ..
            } = watched;
            drop(store);
            assert_eq!(
                read(&root, at),
                [
                    Some(STORED.to_vec()),
                    Some(A.to_vec()),
                    Some(B.to_vec()),
                    None
                ],
                "a later handle reads every payload"
            );
            dir.finish();
        }

        mod compares_a {
            use super::*;

            use tod_core::port_error::PortError;

            fn frame(path: &Path) -> usize {
                let mut head = [0; 12];
                File::open(sidecar(path, "-wal"))
                    .and_then(|log| log.read_exact_at(&mut head, 0))
                    .expect("read the log's header");
                let page = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
                usize::try_from(page).expect("a page size fits usize") + 24
            }

            fn watching(peer: Peer) -> Watched {
                let Peer {
                    dir,
                    root,
                    at,
                    path,
                    connection,
                    cut,
                } = peer;
                connection
                    .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                    .expect("hold the peer's close checkpoint");
                drop(connection);
                assert!(log_len(&path) > 0, "the peer's frames stay in the log");
                let record = Arc::new(Mutex::new(Vec::new()));
                let stop: Stop = Arc::new(Mutex::new(None));
                let (seen, armed) = (Arc::clone(&record), Arc::clone(&stop));
                let store = open(&root);
                let mut connection = open_file(&path).expect("open the handle's connection");
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        let entry = match context.action {
                            AuthAction::Pragma {
                                pragma_name,
                                pragma_value,
                            } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") => {
                                Some(pragma_value.unwrap_or_default().to_owned())
                            }
                            AuthAction::Transaction { operation } => Some(format!("{operation:?}")),
                            _ => None,
                        };
                        let begin = TransactionOperation::Begin;
                        if matches!(context.action, AuthAction::Transaction { operation } if operation == begin)
                            && let Some(stop) = armed.lock().expect("lock the stop").take()
                        {
                            stop();
                        }
                        seen.lock().expect("lock the record").extend(entry);
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
                store.adopt(at, connection).expect("adopt the connection");
                Watched {
                    index: Default::default(),
                    dir,
                    root,
                    at,
                    path,
                    cut,
                    store,
                    record,
                    stop,
                }
            }

            /// The device's copy ends at `cut`, the WAL length after the third payload.
            fn long(name: &str, draw: u128) -> (Watched, Vec<Vec<u8>>) {
                let at = compartment(draw);
                let dir = fresh(name);
                let root = dir.join("root");
                made_store(&dir, &root, &[at]);
                let store = created(&dir, &root, Durability::Full);
                assert_eq!(store.put(at, STORED), Ok(ContentHash::of(STORED)));
                drop(store);
                let path = root.join(crate::hex(at) + ".db");
                let connection = open_file(&path).expect("open the peer's connection");
                connection
                    .pragma_update(None, "wal_autocheckpoint", 0)
                    .expect("turn the peer's automatic checkpoint off");
                let payloads: Vec<Vec<u8>> =
                    (0..4).map(|n| crate::tests::numbered(n, 1 << 20)).collect();
                let lens: Vec<u64> = payloads
                    .iter()
                    .map(|payload| {
                        insert(&connection, payload);
                        log_len(&path)
                    })
                    .collect();
                let cut = usize::try_from(lens[2]).expect("a log's length fits usize");
                let peer = Peer {
                    dir,
                    root,
                    at,
                    path,
                    connection,
                    cut,
                };
                (watching(peer), payloads)
            }

            fn files(path: &Path) -> [Vec<u8>; 2] {
                [
                    fs::read(path).expect("read the compartment's file"),
                    fs::read(sidecar(path, "-wal")).expect("read the log"),
                ]
            }

            fn admitted(watched: &Watched) -> usize {
                let index = index_header(watched);
                let count = u32::from_ne_bytes([index[16], index[17], index[18], index[19]]);
                usize::try_from(count).expect("a frame count fits usize")
            }

            fn later(
                root: &Path,
                at: CompartmentId,
                payloads: &[&[u8]],
            ) -> Vec<Option<ContentHash>> {
                let later = open(root);
                let read = payloads
                    .iter()
                    .map(|bytes| {
                        let read = later.get(at, &ContentHash::of(bytes));
                        read.expect("the later handle reads")
                            .map(|bytes| ContentHash::of(&bytes))
                    })
                    .collect();
                drop(later);
                read
            }

            fn held(payloads: &[&[u8]], kept: &[bool]) -> Vec<Option<ContentHash>> {
                payloads
                    .iter()
                    .zip(kept)
                    .map(|(bytes, &kept)| kept.then(|| ContentHash::of(bytes)))
                    .collect()
            }

            fn refused_long(
                watched: Watched,
                error: &PortError,
                kept: &[Vec<u8>; 2],
            ) -> (Scratch, PathBuf, CompartmentId) {
                let fault = crate::Fault {
                    step: "compare the log with the engine's index",
                    class: ErrorClass::Other,
                    code: 0,
                };
                assert_eq!(
                    (error.kind(), error.detail()),
                    (PortErrorKind::Unavailable, REFUSED)
                );
                assert_eq!(watched.store.fault(), Some(fault));
                assert!(
                    settings(&watched.store, watched.at).1,
                    "the close checkpoint is held"
                );
                assert_eq!(
                    watched.taken(),
                    ["Begin", "Rollback"],
                    "no checkpoint statement behind the stop"
                );
                assert!(
                    files(&watched.path) == *kept,
                    "the refused call copies nothing"
                );
                let Watched {
                    dir,
                    root,
                    at,
                    path,
                    store,
                    ..
                } = watched;
                drop(store);
                assert!(files(&path) == *kept, "the handle's drop copies nothing");
                (dir, root, at)
            }

            #[test]
            fn a_drop_behind_the_steps_second_piece_refuses_a_first_put() {
                let (watched, payloads) = long("a_drop_behind_the_steps_second_piece", 433);
                let len = log_len(&watched.path);
                let piece = (1 << 20) / frame(&watched.path) * frame(&watched.path);
                assert!(
                    len > 32 + 4 * piece as u64,
                    "the log spans more than four pieces: {len} bytes"
                );
                assert!(
                    watched.cut > 2 * piece,
                    "the copy equals the log through two pieces and more: {}",
                    watched.cut
                );
                let copy = watched.device_copy();
                let [file, log] = files(&watched.path);
                assert!(
                    copy[..watched.cut] == log[..watched.cut] && copy != log,
                    "the copy ends at the cut"
                );
                let (path, written) = (watched.path.clone(), copy.clone());
                watched.arm(move || overwrite(&path, &written));
                watched.taken();
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                let get = watched.store.get(watched.at, &ContentHash::of(A));
                assert_eq!(
                    get.map_err(|error| error.detail().to_owned()),
                    Err(QUARANTINED.to_owned())
                );
                let (dir, root, at) = refused_long(watched, &error, &[file, copy]);
                let [p0, p1, p2, p3] = [0, 1, 2, 3].map(|n| payloads[n].as_slice());
                let named = [STORED, p0, p1, p2, p3, C];
                assert_eq!(
                    later(&root, at, &named),
                    held(&named, &[true, true, true, true, false, false]),
                    "a later handle reads the file's payload and the first three of the peer"
                );
                dir.finish();
            }

            #[test]
            fn with_no_drop_the_long_log_answers_ok() {
                let (watched, payloads) = long("with_no_drop_the_long_log_answers_ok", 434);
                let kept = files(&watched.path);
                watched.arm(|| {});
                watched.taken();
                let last = payloads[3].as_slice();
                assert_eq!(
                    watched.store.put(watched.at, last),
                    Ok(ContentHash::of(last))
                );
                assert_eq!(
                    watched.taken(),
                    ["Begin", "Rollback"],
                    "the step and no pass"
                );
                assert!(files(&watched.path) == kept, "the first use leaves the log");
                let Watched {
                    dir,
                    root,
                    at,
                    store,
                    ..
                } = watched;
                drop(store);
                let [p0, p1, p2, p3] = [0, 1, 2, 3].map(|n| payloads[n].as_slice());
                let named = [STORED, p0, p1, p2, p3];
                assert_eq!(
                    later(&root, at, &named),
                    held(&named, &[true; 5]),
                    "a later handle reads every payload"
                );
                dir.finish();
            }

            #[test]
            fn a_drop_ahead_of_the_steps_read_refuses_a_first_get() {
                let watched = watched("a_drop_ahead_of_the_steps_read_at_a_get", 435, |_| {});
                let copy = watched.device_copy();
                let file = snapshot(&watched.path)[0].clone().expect("the file stands");
                let (path, written) = (watched.path.clone(), copy.clone());
                watched.arm(move || overwrite(&path, &written));
                watched.taken();
                let error = watched
                    .store
                    .get(watched.at, &ContentHash::of(A))
                    .expect_err("the comparison refuses");
                let get = watched.store.get(watched.at, &ContentHash::of(A));
                assert_eq!(
                    get.map_err(|error| error.detail().to_owned()),
                    Err(QUARANTINED.to_owned())
                );
                let (dir, root, at) = refused(watched, &error, &file, &copy);
                assert_eq!(
                    read(&root, at),
                    [Some(STORED.to_vec()), Some(A.to_vec()), None, None],
                    "a later handle reads payloads 1 and 2"
                );
                dir.finish();
            }

            #[test]
            fn with_no_drop_a_first_get_runs_the_step() {
                let watched = watched("with_no_drop_a_first_get_runs_the_step", 436, |_| {});
                watched.arm(|| {});
                watched.taken();
                assert_eq!(
                    watched.store.get(watched.at, &ContentHash::of(B)),
                    Ok(Some(B.to_vec()))
                );
                assert_eq!(
                    watched.taken(),
                    ["Begin", "Rollback", "TRUNCATE"],
                    "the first get runs the step"
                );
                assert_eq!(log_len(&watched.path), 0, "the first get empties the log");
                assert_eq!(watched.store.put(watched.at, C), Ok(ContentHash::of(C)));
                let Watched {
                    dir,
                    root,
                    at,
                    store,
                    ..
                } = watched;
                drop(store);
                assert_eq!(
                    read(&root, at),
                    [
                        Some(STORED.to_vec()),
                        Some(A.to_vec()),
                        Some(B.to_vec()),
                        Some(C.to_vec())
                    ],
                    "a later handle reads every payload"
                );
                dir.finish();
            }

            #[test]
            fn a_turned_back_transactions_frames_in_a_puts_place_are_refused() {
                let turned = crate::tests::numbered(7, 8 << 10);
                let mut saved = Vec::new();
                let peer = peer_between(
                    "a_turned_back_transactions_frames_in_a_puts_place",
                    437,
                    Durability::Full,
                    |path| {
                        let second = open_file(path).expect("open the second peer's connection");
                        second
                            .pragma_update(None, "cache_size", 1)
                            .expect("give the second peer a small page cache");
                        let before = log_len(path);
                        second
                            .execute_batch("BEGIN")
                            .expect("begin the second peer's transaction");
                        insert(&second, &turned);
                        assert!(
                            log_len(path) > before,
                            "the transaction spills frames ahead of its commit"
                        );
                        second
                            .execute_batch("ROLLBACK")
                            .expect("turn the transaction back");
                        saved = fs::read(sidecar(path, "-wal")).expect("read the log");
                        drop(second);
                    },
                );
                let watched = watching(peer);
                let (count, size) = (admitted(&watched), frame(&watched.path));
                let [file, log] = files(&watched.path);
                let end = 32 + count * size;
                assert!(
                    saved.len() >= end && log.len() >= end,
                    "the saved bytes span the admitted frames"
                );
                assert!(
                    (0..count)
                        .all(|at| saved[32 + at * size + 8..32 + at * size + 16] == saved[16..24]),
                    "the saved bytes hold a frame under the log header's salts at each admitted frame"
                );
                assert!(
                    saved[..end] != log[..end],
                    "the saved frames differ from the admitted ones"
                );
                let mut copy = saved.clone();
                copy.extend_from_slice(log.get(saved.len()..).unwrap_or_default());
                let (path, written) = (watched.path.clone(), saved.clone());
                watched.arm(move || overwrite(&path, &written));
                watched.taken();
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                let (dir, root, at) = refused(watched, &error, &file, &copy);
                let named = [STORED, A, B, C, turned.as_slice()];
                assert_eq!(
                    later(&root, at, &named),
                    held(&named, &[true, true, false, false, false]),
                    "a later handle reads payloads 1 and 2"
                );
                dir.finish();
            }

            #[test]
            fn a_log_cut_inside_its_last_admitted_frame_is_refused() {
                let watched = watched("a_log_cut_inside_its_last_admitted_frame", 438, |_| {});
                let [file, log] =
                    snapshot(&watched.path).map(|bytes| bytes.expect("the file and the log stand"));
                let (count, size) = (admitted(&watched), frame(&watched.path));
                let left = log.len() - 512;
                assert_eq!(
                    log.len(),
                    32 + count * size,
                    "the log holds its admitted frames"
                );
                assert_eq!(
                    (left - 32) / size,
                    count - 1,
                    "the cut falls inside the last admitted frame"
                );
                let path = watched.path.clone();
                watched.arm(move || {
                    File::options()
                        .write(true)
                        .open(sidecar(&path, "-wal"))
                        .and_then(|log| log.set_len(left as u64))
                        .expect("cut the log");
                });
                watched.taken();
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                let (dir, root, at) = refused(watched, &error, &file, &log[..left]);
                assert_eq!(
                    read(&root, at),
                    [Some(STORED.to_vec()), Some(A.to_vec()), None, None],
                    "a later handle reads payloads 1 and 2"
                );
                dir.finish();
            }
        }

        mod compares_b {
            use std::time::{SystemTime, UNIX_EPOCH};

            use super::*;

            const D: &[u8] = b"the peer's payload D";

            type Timed = Arc<Mutex<Vec<(String, Option<SystemTime>)>>>;

            fn past() -> SystemTime {
                UNIX_EPOCH + Duration::from_secs(1_000_000)
            }

            fn set_time(path: &Path, time: SystemTime) {
                File::options()
                    .write(true)
                    .open(sidecar(path, "-wal"))
                    .and_then(|log| log.set_modified(time))
                    .expect("set the log's modification time");
            }

            fn log_time(path: &Path) -> Option<SystemTime> {
                fs::symlink_metadata(sidecar(path, "-wal"))
                    .and_then(|found| found.modified())
                    .ok()
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn the_engines_locks_on_the_index_stand_through_the_first_use() {
                use crate::tests::directory_sync::posix_locks;
                let Peer {
                    dir,
                    root,
                    at,
                    path,
                    connection,
                    ..
                } = peer("the_engines_locks_on_the_index", 460, Durability::Full);
                connection
                    .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                    .expect("hold the peer's close checkpoint");
                drop(connection);
                let index = sidecar(&path, "-shm");
                let seen: Arc<Mutex<Option<Vec<String>>>> = Arc::default();
                let armed = Arc::new(AtomicBool::new(false));
                let (at_rollback, named) = (Arc::clone(&seen), index.clone());
                let watching = Arc::clone(&armed);
                let store = open(&root);
                let mut connection = open_file(&path).expect("open the handle's connection");
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        let rollback = TransactionOperation::Rollback;
                        if matches!(context.action, AuthAction::Transaction { operation } if operation == rollback)
                            && watching.swap(false, Ordering::SeqCst)
                        {
                            *at_rollback.lock().expect("lock the list") = Some(posix_locks(&named));
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
                store.adopt(at, connection).expect("adopt the connection");
                armed.store(true, Ordering::SeqCst);
                let ahead = posix_locks(&index);
                assert_eq!(
                    ahead,
                    ["READ 128 128"],
                    "the connection holds the engine's shared byte on the index"
                );
                assert_eq!(store.put(at, C), Ok(ContentHash::of(C)));
                let at_rollback = seen.lock().expect("lock the list").take();
                assert_eq!(
                    at_rollback.expect("the step compiles its ROLLBACK"),
                    ["READ 124 124", "READ 128 128", "WRITE 120 120"],
                    "at the step's ROLLBACK the connection holds the write lock, its read mark and the shared byte"
                );
                assert_eq!(
                    posix_locks(&index),
                    ahead,
                    "behind the first use the locks are those ahead of it"
                );
                drop(store);
                dir.finish();
            }

            #[test]
            fn a_first_get_beside_a_writer_answers_busy() {
                let peer = peer(
                    "a_first_get_beside_a_writer_answers_busy",
                    461,
                    Durability::Full,
                );
                let store = adopted(&peer, no_wait);
                let run = |sql: &str| {
                    peer.connection
                        .execute_batch(sql)
                        .expect("the peer runs its statement");
                };
                run("BEGIN IMMEDIATE");
                let before = snapshot(&peer.path);
                let error = store
                    .get(peer.at, &ContentHash::of(A))
                    .expect_err("the step meets the peer's write lock");
                assert_eq!(
                    (error.kind(), error.detail()),
                    (PortErrorKind::Unavailable, BUSY)
                );
                assert_eq!(store.fault(), None, "a busy first use quarantines nothing");
                assert!(
                    snapshot(&peer.path) == before,
                    "a busy first use writes neither file"
                );
                run("ROLLBACK");
                assert_eq!(
                    store.get(peer.at, &ContentHash::of(A)),
                    Ok(Some(A.to_vec()))
                );
                assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
                insert(&peer.connection, D);
                run("BEGIN IMMEDIATE");
                let before = snapshot(&peer.path);
                assert_eq!(
                    store.get(peer.at, &ContentHash::of(D)),
                    Ok(Some(D.to_vec())),
                    "behind a block that passed, a get beside the peer's write lock answers the payload"
                );
                assert!(snapshot(&peer.path) == before, "the log keeps its bytes");
                run("ROLLBACK");
                drop(peer.connection);
                drop(store);
                peer.dir.finish();
            }

            #[test]
            fn an_index_whose_name_is_gone_at_the_step_is_refused() {
                let watched = watched("an_index_whose_name_is_gone_at_the_step", 462, |_| {});
                let [file, log] =
                    snapshot(&watched.path).map(|bytes| bytes.expect("the file and its log stand"));
                let index = sidecar(&watched.path, "-shm");
                watched.arm(move || fs::remove_file(&index).expect("remove the index's name"));
                watched.taken();
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the step finds no index");
                let (dir, root, at) = refused(watched, &error, &file, &log);
                assert_eq!(
                    read(&root, at),
                    [
                        Some(STORED.to_vec()),
                        Some(A.to_vec()),
                        Some(B.to_vec()),
                        None
                    ],
                    "a later handle reads all three payloads"
                );
                dir.finish();
            }

            #[test]
            fn other_salts_are_refused_ahead_of_any_write() {
                let watched = watched("other_salts_are_refused_ahead_of_any_write", 463, |_| {});
                let [file, log] =
                    snapshot(&watched.path).map(|bytes| bytes.expect("the file and its log stand"));
                let zeros = vec![0; log.len()];
                let (path, written) = (watched.path.clone(), zeros.clone());
                watched.arm(move || {
                    overwrite(&path, &written);
                    set_time(&path, past());
                });
                watched.taken();
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                assert_eq!(
                    log_time(&watched.path),
                    Some(past()),
                    "the refusal writes no byte of the log"
                );
                let path = watched.path.clone();
                let (dir, ..) = refused(watched, &error, &file, &zeros);
                assert_eq!(
                    log_time(&path),
                    Some(past()),
                    "the handle's drop writes no byte of the log"
                );
                dir.finish();
            }

            #[test]
            fn a_first_get_under_a_replaced_root_runs_no_block() {
                let watched = watched(
                    "a_first_get_under_a_replaced_root_runs_no_block",
                    464,
                    |_| {},
                );
                let before = snapshot(&watched.path);
                let away = watched.dir.join("away");
                made_store(&watched.dir, &away, &[watched.at]);
                fs::rename(&watched.root, &away).expect("move the root away");
                watched.dir.made_dir(&away);
                watched.dir.owner_dir(&watched.root);
                let moved = away.join(crate::hex(watched.at) + ".db");
                watched.taken();
                assert_eq!(
                    watched.store.get(watched.at, &ContentHash::of(A)),
                    Ok(Some(A.to_vec())),
                    "the first get answers from its connection"
                );
                assert_eq!(
                    watched.taken(),
                    Vec::<String>::new(),
                    "the first get runs no block"
                );
                assert!(
                    snapshot(&moved) == before,
                    "the file and the log keep their bytes at the moved root"
                );
                let listed =
                    fs::read_dir(&watched.root).expect("list the directory at the root's path");
                assert_eq!(
                    listed.count(),
                    0,
                    "the directory at the root's path stays empty"
                );
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the root's sync refuses");
                assert_eq!(
                    (error.kind(), error.detail()),
                    (
                        PortErrorKind::Unavailable,
                        "sync the root failed: other error, code 0"
                    )
                );
                assert_eq!(
                    watched.store.get(watched.at, &ContentHash::of(A)),
                    Ok(Some(A.to_vec())),
                    "a get behind the refused put answers the payload"
                );
                let Watched { dir, store, .. } = watched;
                drop(store);
                dir.finish();
            }

            #[test]
            fn a_first_put_behind_a_get_that_ran_the_block_syncs_the_root_and_runs_no_block() {
                thread_local! {
                    static SYNCS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
                }
                fn counted(file: &File) -> std::io::Result<()> {
                    SYNCS.set(SYNCS.get() + 1);
                    file.sync_all()
                }
                let mut held = watched("a_first_put_behind_a_get_that_ran_the_block", 474, |_| {});
                held.store.sync = counted;
                held.taken();
                assert_eq!(
                    held.store.get(held.at, &ContentHash::of(A)),
                    Ok(Some(A.to_vec()))
                );
                assert_eq!(
                    (held.taken(), marks(&held.store, held.at), SYNCS.get()),
                    (
                        ["Begin", "Rollback", "TRUNCATE"]
                            .map(str::to_owned)
                            .to_vec(),
                        (false, true),
                        2
                    ),
                    "the first get ran the block, with its two syncs of the log and no sync of the root"
                );
                assert_eq!(held.store.put(held.at, C), Ok(ContentHash::of(C)));
                assert_eq!(
                    (marks(&held.store, held.at), SYNCS.get()),
                    ((true, true), 2),
                    "the first put behind that get ran no block"
                );
                let Watched { dir, store, .. } = held;
                drop(store);
                dir.finish();
            }

            #[test]
            fn a_copied_count_above_the_admitted_count_is_refused() {
                let watched = watched("a_copied_count_above_the_admitted_count", 465, |_| {});
                let [file, log] =
                    snapshot(&watched.path).map(|bytes| bytes.expect("the file and its log stand"));
                let index = File::options()
                    .read(true)
                    .write(true)
                    .open(sidecar(&watched.path, "-shm"))
                    .expect("open the index");
                let index = Arc::new(index);
                let held = Arc::clone(&index);
                watched.arm(move || {
                    let mut count = [0; 4];
                    held.read_exact_at(&mut count, 16)
                        .expect("read the admitted count");
                    let above = u32::from_ne_bytes(count) + 1;
                    held.write_all_at(&above.to_ne_bytes(), 96)
                        .expect("write the copied count");
                });
                watched.taken();
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                let (dir, root, at) = refused(watched, &error, &file, &log);
                assert_eq!(
                    read(&root, at),
                    [
                        Some(STORED.to_vec()),
                        Some(A.to_vec()),
                        Some(B.to_vec()),
                        None
                    ],
                    "a later handle reads all three payloads"
                );
                drop(index);
                dir.finish();
            }

            fn timed(connection: &mut Connection, path: &Path, record: &Timed) {
                let (log, seen) = (sidecar(path, "-wal"), Arc::clone(record));
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        let entry = match context.action {
                            AuthAction::Pragma {
                                pragma_name,
                                pragma_value,
                            } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") => {
                                Some(pragma_value.unwrap_or_default().to_owned())
                            }
                            AuthAction::Transaction { operation } => Some(format!("{operation:?}")),
                            _ => None,
                        };
                        if let Some(entry) = entry {
                            let time =
                                fs::symlink_metadata(&log).and_then(|found| found.modified());
                            seen.lock()
                                .expect("lock the record")
                                .push((entry, time.ok()));
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            }

            #[test]
            fn an_index_that_admits_no_frame_under_other_salts_beside_its_holder_passes() {
                let peer = peer(
                    "an_index_that_admits_no_frame_under_other_salts",
                    466,
                    Durability::Full,
                );
                let old = fs::read(sidecar(&peer.path, "-wal")).expect("read the log");
                let truncated: (i64, i64, i64) = peer
                    .connection
                    .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .expect("run the peer's truncating checkpoint");
                assert_eq!(
                    truncated,
                    (0, 0, 0),
                    "the peer's checkpoint empties the log"
                );
                overwrite(&peer.path, &old);
                let index = File::open(sidecar(&peer.path, "-shm")).expect("open the index");
                let mut header = [0; 100];
                index
                    .read_exact_at(&mut header, 0)
                    .expect("read the index header");
                let count = u32::from_ne_bytes([header[16], header[17], header[18], header[19]]);
                assert_eq!(count, 0, "the index admits no frame");
                assert_ne!(
                    header[32..40],
                    old[16..24],
                    "the index's salts are not the log header's"
                );
                let record = Timed::default();
                let store = adopted(&peer, |connection| timed(connection, &peer.path, &record));
                set_time(&peer.path, past());
                record.lock().expect("lock the record").clear();
                assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
                let taken = std::mem::take(&mut *record.lock().expect("lock the record"));
                assert_eq!(
                    taken,
                    ["Begin", "Rollback", "TRUNCATE"].map(|entry| (entry.to_owned(), Some(past()))),
                    "the log's modification time stands at the step's BEGIN, its ROLLBACK and its truncating statement"
                );
                assert_eq!(log_len(&peer.path), 0, "the pass empties the log");
                drop(peer.connection);
                drop(store);
                assert_eq!(
                    read(&peer.root, peer.at),
                    [
                        Some(STORED.to_vec()),
                        Some(A.to_vec()),
                        Some(B.to_vec()),
                        None
                    ],
                    "a later handle reads every payload"
                );
                drop(index);
                peer.dir.finish();
            }
        }

        mod compares_c {
            use std::cell::Cell;
            use std::os::unix::fs::MetadataExt;

            use tod_core::port_error::PortError;
            use tod_core::ports::blob_store::BoundedBlob;

            use super::*;
            #[cfg(target_os = "linux")]
            use crate::tests::directory_sync::posix_locks;

            type Listed = (usize, Option<(u64, u64)>);

            fn key(path: &Path) -> (u64, u64) {
                let found = fs::metadata(path).expect("read the file's metadata");
                (found.dev(), found.ino())
            }

            fn listed(file: (u64, u64)) -> Vec<Listed> {
                crate::file::indexes()
                    .iter()
                    .filter(|index| index.file == file)
                    .map(|index| {
                        let held = index.descriptor.as_ref().map(|held| {
                            let found = held.metadata().expect("read the held descriptor's file");
                            (found.dev(), found.ino())
                        });
                        (index.shares, held)
                    })
                    .collect()
            }

            #[cfg(target_os = "linux")]
            fn links(index: (u64, u64), named: &Path) -> usize {
                let deleted = format!("{} (deleted)", named.display());
                let mut count = 0;
                for entry in fs::read_dir("/proc/self/fd").expect("list the process's descriptors")
                {
                    let entry = entry.expect("a descriptor's entry");
                    match fs::read_link(entry.path()) {
                        Ok(text) if text == named || text.as_os_str() == deleted.as_str() => {}
                        Ok(_) => continue,
                        Err(error) if error.kind() == ErrorKind::NotFound => continue,
                        Err(error) => panic!("read the link of {:?}: {error}", entry.path()),
                    }
                    match fs::metadata(entry.path()) {
                        Ok(open) if (open.dev(), open.ino()) == index => count += 1,
                        Ok(_) => {}
                        Err(error) if error.kind() == ErrorKind::NotFound => {}
                        Err(error) => panic!("read the file of {:?}: {error}", entry.path()),
                    }
                }
                count
            }

            fn answered<T>(answer: Result<T, PortError>) -> Result<T, (PortErrorKind, String)> {
                answer.map_err(|error| (error.kind(), error.detail().to_owned()))
            }

            fn quarantine() -> (PortErrorKind, String) {
                (PortErrorKind::Unavailable, QUARANTINED.to_owned())
            }

            fn refusing(name: &str, draw: u128) -> (Watched, Vec<u8>, Vec<u8>) {
                let watched = watched(name, draw, |_| {});
                let copy = watched.device_copy();
                let file = snapshot(&watched.path)[0].clone().expect("the file stands");
                let (path, written) = (watched.path.clone(), copy.clone());
                watched.arm(move || overwrite(&path, &written));
                watched.taken();
                (watched, file, copy)
            }

            #[test]
            fn a_handles_drop_closes_the_shared_descriptor() {
                let watched = watched("a_handles_drop_closes_the_shared_descriptor", 416, |_| {});
                assert_eq!(watched.store.put(watched.at, B), Ok(ContentHash::of(B)));
                assert_eq!(log_len(&watched.path), 0, "the first put ran the step");
                let file = key(&watched.path);
                let index = key(&sidecar(&watched.path, "-shm"));
                #[cfg(target_os = "linux")]
                let named = fs::canonicalize(sidecar(&watched.path, "-shm"))
                    .expect("resolve the index's path");
                assert_eq!(
                    listed(file),
                    [(1, Some(index))],
                    "one entry with one share and a descriptor on the index"
                );
                #[cfg(target_os = "linux")]
                assert_eq!(
                    links(index, &named),
                    2,
                    "the engine's descriptor and the list's name the index"
                );
                let Watched { dir, store, .. } = watched;
                drop(store);
                assert_eq!(
                    listed(file),
                    Vec::<Listed>::new(),
                    "the drop removes the entry"
                );
                #[cfg(target_os = "linux")]
                assert_eq!(
                    links(index, &named),
                    0,
                    "no descriptor names the index behind the drop"
                );
                dir.finish();
            }

            struct Witness(Arc<Mutex<Option<Vec<Listed>>>>, (u64, u64));

            impl Drop for Witness {
                fn drop(&mut self) {
                    *self.0.lock().expect("lock the witness") = Some(listed(self.1));
                }
            }

            #[test]
            fn a_compartments_connection_closes_ahead_of_its_share() {
                let watched = watched(
                    "a_compartments_connection_closes_ahead_of_its_share",
                    425,
                    |_| {},
                );
                assert_eq!(watched.store.put(watched.at, B), Ok(ContentHash::of(B)));
                let file = key(&watched.path);
                let index = key(&sidecar(&watched.path, "-shm"));
                let seen = Arc::new(Mutex::new(None));
                let witness = Witness(Arc::clone(&seen), file);
                let flags = rusqlite::functions::FunctionFlags::SQLITE_UTF8;
                watched.store.lock().open[&watched.at]
                    .connection
                    .create_scalar_function("witness", 0, flags, move |_| {
                        std::hint::black_box(&witness);
                        Ok(0_i64)
                    })
                    .expect(
                        "register a function whose closure drops inside the connection's close",
                    );
                let Watched { dir, store, .. } = watched;
                drop(store);
                assert_eq!(
                    *seen.lock().expect("lock the witness"),
                    Some(vec![(1, Some(index))]),
                    "inside the connection's close the share and its descriptor still stand"
                );
                assert_eq!(
                    listed(file),
                    Vec::<Listed>::new(),
                    "behind the close the share has dropped"
                );
                dir.finish();
            }

            #[test]
            fn a_refused_adopt_closes_its_connection_ahead_of_its_share() {
                let at = compartment(429);
                let dir = fresh("a_refused_adopt_closes_its_connection_ahead_of_its_share");
                let root = dir.join("root");
                made_store(&dir, &root, &[at]);
                let first = created(&dir, &root, Durability::Full);
                assert_eq!(first.put(at, STORED), Ok(ContentHash::of(STORED)));
                let path = first.path(at);
                drop(first);
                let file = key(&path);
                let flags = rusqlite::functions::FunctionFlags::SQLITE_UTF8;
                for (leg, refusal, held) in [
                    ("open", OpenError::AlreadyOpen, 1),
                    ("transaction", OpenError::InTransaction, 0),
                ] {
                    let store = open(&root);
                    let connection = open_file(&path).expect("open the caller's connection");
                    if held == 1 {
                        let hash = ContentHash::of(STORED);
                        assert_eq!(store.get(at, &hash), Ok(Some(STORED.to_vec())));
                    } else {
                        connection
                            .execute_batch("BEGIN")
                            .expect("begin a transaction");
                    }
                    let entry = |shares: usize| -> Vec<Listed> {
                        if shares == 0 {
                            Vec::new()
                        } else {
                            vec![(shares, None)]
                        }
                    };
                    assert_eq!(
                        listed(file),
                        entry(held),
                        "{leg}: the handle's shares ahead of the adopt"
                    );
                    let seen = Arc::new(Mutex::new(None));
                    let witness = Witness(Arc::clone(&seen), file);
                    connection
                        .create_scalar_function("witness", 0, flags, move |_| {
                            std::hint::black_box(&witness);
                            Ok(0_i64)
                        })
                        .expect(
                            "register a function whose closure drops inside the connection's close",
                        );
                    assert_eq!(store.adopt(at, connection), Err(refusal), "{leg}");
                    assert_eq!(
                        *seen.lock().expect("lock the witness"),
                        Some(entry(held + 1)),
                        "{leg}: inside the refused connection's close the adopt's share still stands"
                    );
                    assert_eq!(
                        listed(file),
                        entry(held),
                        "{leg}: behind the refused adopt its share has dropped"
                    );
                    drop(store);
                    assert_eq!(
                        listed(file),
                        Vec::<Listed>::new(),
                        "{leg}: the handle's drop leaves no entry"
                    );
                }
                dir.finish();
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn a_compartment_opened_with_no_step_keeps_its_locks() {
                let at = compartment(417);
                let dir = fresh("a_compartment_opened_with_no_step_keeps_its_locks");
                let root = dir.join("root");
                made_store(&dir, &root, &[at]);
                let first = created(&dir, &root, Durability::Full);
                assert_eq!(first.put(at, STORED), Ok(ContentHash::of(STORED)));
                let path = first.path(at);
                let index = sidecar(&path, "-shm");
                let keys = (key(&path), key(&index));
                let named = fs::canonicalize(&index).expect("resolve the index's path");
                assert!(
                    listed(keys.0).iter().all(|(_, held)| held.is_none()),
                    "the first use beside an empty log opened no descriptor on the index"
                );
                assert!(
                    log_len(&path) > 0,
                    "the first put's frames stand in the log"
                );
                let second = open(&root);
                let hash = ContentHash::of(STORED);
                assert_eq!(second.get(at, &hash), Ok(Some(STORED.to_vec())));
                assert_eq!(
                    log_len(&path),
                    0,
                    "the second handle's first get ran the step"
                );
                let shared = ["READ 128 128"];
                assert_eq!(
                    posix_locks(&index),
                    shared,
                    "ahead of the second handle's drop"
                );
                drop(second);
                assert_eq!(
                    posix_locks(&index),
                    shared,
                    "behind the second handle's drop"
                );
                assert_eq!(
                    listed(keys.0),
                    [(1, Some(keys.1))],
                    "the first handle's share keeps the descriptor"
                );
                assert_eq!(first.put(at, A), Ok(ContentHash::of(A)));
                assert_eq!(first.get(at, &ContentHash::of(A)), Ok(Some(A.to_vec())));
                drop(first);
                assert_eq!(
                    listed(keys.0),
                    Vec::<Listed>::new(),
                    "the last drop removes the entry"
                );
                assert_eq!(
                    links(keys.1, &named),
                    0,
                    "no descriptor names the index behind the last drop"
                );
                dir.finish();
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn adopt_takes_its_share_ahead_of_its_wait_for_the_handles_lock() {
                let at = compartment(419);
                let dir = fresh("adopt_takes_its_share_ahead_of_its_wait");
                let root = dir.join("root");
                made_store(&dir, &root, &[at]);
                let first = created(&dir, &root, Durability::Full);
                assert_eq!(first.put(at, STORED), Ok(ContentHash::of(STORED)));
                let path = first.path(at);
                let index = sidecar(&path, "-shm");
                let second = open(&root);
                let hash = ContentHash::of(STORED);
                assert_eq!(second.get(at, &hash), Ok(Some(STORED.to_vec())));
                drop(first);
                let keys = (key(&path), key(&index));
                assert_eq!(
                    listed(keys.0),
                    [(1, Some(keys.1))],
                    "the second handle holds the file's only share and the descriptor"
                );
                let connection = open_file(&path).expect("open the caller's connection");
                let tables: i64 = connection
                    .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
                    .expect("read through the caller's connection");
                assert!(tables > 0, "the caller's read loads the schema");
                let shared = ["READ 128 128"];
                assert_eq!(
                    posix_locks(&index),
                    shared,
                    "the caller's read holds the shared byte"
                );
                let third = open(&root);
                let adopted = thread::scope(|scope| {
                    let guard = third.lock();
                    let (send, recv) = std::sync::mpsc::channel();
                    let handle = &third;
                    let adopter = scope.spawn(move || {
                        let task = fs::canonicalize("/proc/thread-self")
                            .expect("locate the adopting thread");
                        send.send(task).expect("send the adopting thread's path");
                        handle.adopt(at, connection)
                    });
                    let task = recv.recv().expect("receive the adopting thread's path");
                    while !parked(&task, &third.state).expect("observe the adopting thread's wait")
                    {
                        assert!(
                            !adopter.is_finished(),
                            "the adopting thread waits for the handle's lock"
                        );
                        thread::yield_now();
                    }
                    assert_eq!(
                        listed(keys.0),
                        [(2, Some(keys.1))],
                        "adopt holds its share while it waits for the handle's lock"
                    );
                    drop(second);
                    assert_eq!(
                        listed(keys.0),
                        [(1, Some(keys.1))],
                        "the adopting share keeps the descriptor behind the other handle's drop"
                    );
                    assert_eq!(
                        posix_locks(&index),
                        shared,
                        "the caller's connection keeps its shared byte on the index"
                    );
                    drop(guard);
                    adopter.join().expect("the adopting thread ends")
                });
                assert_eq!(adopted, Ok(()), "adopt admits the connection");
                assert_eq!(third.get(at, &hash), Ok(Some(STORED.to_vec())));
                drop(third);
                assert_eq!(
                    listed(keys.0),
                    Vec::<Listed>::new(),
                    "the last drop removes the entry"
                );
                dir.finish();
            }

            #[cfg(target_os = "linux")]
            fn parked<T>(task: &Path, lock: &Mutex<T>) -> std::io::Result<bool> {
                const FUTEX: [(&str, &str); 5] = [
                    ("aarch64", "98"),
                    ("riscv64", "98"),
                    ("x86_64", "202"),
                    ("x86", "240"),
                    ("arm", "240"),
                ];
                let start = std::ptr::from_ref(lock).addr() as u64;
                let span = start..start + std::mem::size_of_val(lock) as u64;
                let futex = FUTEX
                    .iter()
                    .find(|(arch, _)| *arch == std::env::consts::ARCH);
                let Some((_, number)) = futex else {
                    return Ok(fs::read_to_string(task.join("stat"))?
                        .rsplit_once(") ")
                        .is_some_and(|(_, rest)| rest.starts_with('S')));
                };
                let call = fs::read_to_string(task.join("syscall"))?;
                let mut words = call.split_whitespace();
                Ok(words.next() == Some(*number)
                    && words
                        .next()
                        .and_then(|word| {
                            u64::from_str_radix(word.trim_start_matches("0x"), 16).ok()
                        })
                        .is_some_and(|at| span.contains(&at)))
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn an_unobservable_adopter_returns_an_error() {
                let dir = fresh("an_unobservable_adopter_returns_an_error");
                assert_eq!(
                    parked(&dir, &Mutex::new(())).unwrap_err().kind(),
                    ErrorKind::NotFound
                );
                dir.finish();
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn a_stray_on_another_files_index_closes_once_no_share_stands() {
                const CHILD: &str = "TOD_TEST_STRAY_LAST_SHARE";
                if std::env::var_os(CHILD).is_none() {
                    let case = concat!(
                        "tests::first_use::compares::compares_c::",
                        "a_stray_on_another_files_index_closes_once_no_share_stands"
                    );
                    let output = std::process::Command::new(
                        std::env::current_exe().expect("the test binary"),
                    )
                    .args(["--exact", case])
                    .env(CHILD, "1")
                    .output()
                    .expect("run the case with its own index list");
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    assert!(
                        output.status.success() && stdout.contains("1 passed"),
                        "{stdout}\n{}",
                        String::from_utf8_lossy(&output.stderr)
                    );
                    return;
                }
                let (a, b) = (compartment(427), compartment(428));
                let dir = fresh("a_stray_on_another_files_index_closes");
                let root = dir.join("root");
                made_store(&dir, &root, &[a, b]);
                let first = created(&dir, &root, Durability::Full);
                assert_eq!(first.put(a, STORED), Ok(ContentHash::of(STORED)));
                let second = open(&root);
                assert_eq!(second.put(b, STORED), Ok(ContentHash::of(STORED)));
                let other = sidecar(&second.path(b), "-shm");
                let index = key(&other);
                let named = fs::canonicalize(&other).expect("resolve the index's path");
                let shared = ["READ 128 128"];
                assert_eq!(
                    posix_locks(&other),
                    shared,
                    "the second handle holds the shared byte"
                );
                assert_eq!(
                    links(index, &named),
                    1,
                    "the engine's descriptor alone names it"
                );
                let stray = File::open(&other).expect("open the other file's index");
                crate::file::strays(&mut crate::file::indexes()).push(stray);
                drop(first);
                assert_eq!(
                    (links(index, &named), posix_locks(&other)),
                    (2, shared.map(str::to_owned).to_vec()),
                    "the first file's last share leaves the stray open and the other file's lock in place"
                );
                drop(second);
                let newcomer = crate::file::Share::take(&fs::metadata(&root).unwrap());
                assert_eq!(
                    links(index, &named),
                    0,
                    "the drop that leaves the list with no entry closes the stray"
                );
                drop(newcomer);
                dir.finish();
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn a_descriptor_on_a_replaced_index_stays_open_until_the_files_last_share() {
                let at = compartment(430);
                let dir = fresh("a_descriptor_on_a_replaced_index_stays_open");
                let root = dir.join("root");
                made_store(&dir, &root, &[at]);
                let first = created(&dir, &root, Durability::Full);
                assert_eq!(first.put(at, STORED), Ok(ContentHash::of(STORED)));
                let path = first.path(at);
                let index = sidecar(&path, "-shm");
                let second = open(&root);
                let hash = ContentHash::of(STORED);
                assert_eq!(second.get(at, &hash), Ok(Some(STORED.to_vec())));
                let keys = (key(&path), key(&index));
                assert_eq!(
                    listed(keys.0),
                    [(2, Some(keys.1))],
                    "the second handle's step opened the index into the file's entry"
                );
                let alias = dir.made_file(dir.join("alias"));
                let reader = File::open(&index).expect("open the index");
                let mut header = [0; 136];
                reader
                    .read_exact_at(&mut header, 0)
                    .expect("read the index header");
                fs::rename(&index, &alias).expect("move the index's file to another name");
                {
                    use std::os::unix::fs::OpenOptionsExt as _;
                    File::options()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&index)
                        .and_then(|copy| copy.write_all_at(&header, 0))
                        .expect("leave another file with that header at the index's name");
                }
                let replaced = key(&index);
                assert_ne!(replaced, keys.1, "another file stands at the index's name");
                let named = fs::canonicalize(&alias).expect("resolve the moved index's path");
                let shared = ["READ 128 128"].map(str::to_owned).to_vec();
                assert_eq!(
                    (links(keys.1, &named), posix_locks(&alias)),
                    (3, shared.clone()),
                    "the engine's descriptor, the entry's and the case's name the moved index, under the \
                     shared byte"
                );
                assert_eq!(first.put(at, A), Ok(ContentHash::of(A)));
                assert!(log_len(&path) > 0, "the put's frames stand in the log");
                let third = open(&root);
                assert_eq!(third.get(at, &ContentHash::of(A)), Ok(Some(A.to_vec())));
                assert_eq!(
                    (log_len(&path), listed(keys.0)),
                    (0, vec![(3, Some(replaced))]),
                    "the third handle's step opened the file at the index's name into the entry"
                );
                assert_eq!(
                    (links(keys.1, &named), posix_locks(&alias)),
                    (3, shared),
                    "the replaced descriptor stays open, and the connections keep their shared byte"
                );
                drop((third, second, first));
                assert_eq!(
                    (listed(keys.0), links(keys.1, &named)),
                    (Vec::<Listed>::new(), 1),
                    "the last share's drop closes the replaced descriptor, and the case's own stands"
                );
                drop(reader);
                dir.finish();
            }

            #[cfg(target_os = "linux")]
            #[test]
            fn an_index_name_that_holds_a_link_is_refused_and_not_opened() {
                let watched = watched("an_index_name_that_holds_a_link", 431, |_| {});
                let [file, log] =
                    snapshot(&watched.path).map(|bytes| bytes.expect("the file and its log stand"));
                let index = sidecar(&watched.path, "-shm");
                let keys = (key(&watched.path), key(&index));
                let alias = watched.dir.made_file(watched.dir.join("alias"));
                fs::rename(&index, &alias).expect("move the index's file to another name");
                std::os::unix::fs::symlink(&alias, &index)
                    .expect("leave a link to it at the index's name");
                let named = fs::canonicalize(&alias).expect("resolve the moved index's path");
                assert_eq!(
                    links(keys.1, &named),
                    1,
                    "the engine's descriptor alone names the moved index"
                );
                watched.taken();
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                assert_eq!(
                    (listed(keys.0), links(keys.1, &named)),
                    (vec![(1, None)], 1),
                    "the step opened no descriptor through the link"
                );
                let (dir, ..) = refused(watched, &error, &file, &log);
                fs::remove_file(&index).expect("remove the link");
                fs::rename(&alias, &index).expect("give the index its name back");
                dir.finish();
            }

            #[test]
            fn a_refused_first_use_and_a_refused_adopt_leave_no_entry() {
                let (watched, file, copy) = refusing("a_refused_first_use_leaves_no_entry", 418);
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                let path = watched.path.clone();
                let keys = (key(&path), key(&sidecar(&path, "-shm")));
                #[cfg(target_os = "linux")]
                let named =
                    fs::canonicalize(sidecar(&path, "-shm")).expect("resolve the index's path");
                assert_eq!(
                    listed(keys.0),
                    [(1, Some(keys.1))],
                    "the quarantined handle keeps the entry with its descriptor"
                );
                let (dir, root, at) = refused(watched, &error, &file, &copy);
                assert_eq!(
                    listed(keys.0),
                    Vec::<Listed>::new(),
                    "the drop removes the entry"
                );
                #[cfg(target_os = "linux")]
                assert_eq!(
                    links(keys.1, &named),
                    0,
                    "no descriptor names the index behind the drop"
                );
                let connection = open_file(&path).expect("open a connection on the file");
                connection
                    .execute_batch("BEGIN")
                    .expect("begin a transaction");
                let store = open(&root);
                assert_eq!(store.adopt(at, connection), Err(OpenError::InTransaction));
                assert_eq!(
                    listed(keys.0),
                    Vec::<Listed>::new(),
                    "the refused adopt leaves no entry"
                );
                #[cfg(target_os = "linux")]
                assert_eq!(
                    links(keys.1, &named),
                    0,
                    "no descriptor names the index behind the refused adopt"
                );
                drop(store);
                dir.finish();
            }

            #[test]
            fn a_get_on_a_handle_that_the_block_quarantined_runs_nothing() {
                let (watched, file, copy) =
                    refusing("a_get_behind_a_refused_put_runs_nothing", 419);
                let cold = compartment(4193);
                watched.dir.made_database(watched.store.path(cold));
                let filler = open(&watched.root);
                assert_eq!(filler.put(cold, B), Ok(ContentHash::of(B)));
                drop(filler);
                let cold_file = key(&watched.store.path(cold));
                let error = watched
                    .store
                    .put(watched.at, C)
                    .expect_err("the comparison refuses");
                let counts = Arc::new(Counts::default());
                {
                    let mut state = watched.store.lock();
                    let entry = state
                        .open
                        .get_mut(&watched.at)
                        .expect("the adopted compartment");
                    counting(&mut entry.connection, &counts);
                }
                for bytes in [STORED, A, B] {
                    let get = watched.store.get(watched.at, &ContentHash::of(bytes));
                    assert_eq!(
                        answered(get),
                        Err(quarantine()),
                        "a get answers the quarantine"
                    );
                }
                assert_eq!(
                    counts.actions(),
                    0,
                    "no get reaches the connection's authorizer"
                );
                let unopened = watched.store.get(compartment(4190), &ContentHash::of(A));
                assert_eq!(
                    answered(unopened),
                    Err(quarantine()),
                    "a get of a compartment with no file answers the quarantine"
                );
                let unopened = watched.store.get(cold, &ContentHash::of(B));
                assert_eq!(
                    answered(unopened),
                    Err(quarantine()),
                    "a get of a compartment whose file the handle has not opened answers the quarantine"
                );
                assert_eq!(
                    (
                        watched.store.lock().open.contains_key(&cold),
                        listed(cold_file)
                    ),
                    (false, Vec::<Listed>::new()),
                    "that get opened no connection on the file and took no share"
                );
                pragma(&watched.store, watched.at, "page_size");
                assert_eq!(
                    counts.actions(),
                    1,
                    "the authorizer counts a statement of the connection"
                );
                let (dir, ..) = refused(watched, &error, &file, &copy);
                dir.finish();

                let (watched, file, copy) = refusing("a_first_get_within_on_a_refused_log", 4191);
                let (at, hash) = (watched.at, ContentHash::of(A));
                let error = watched
                    .store
                    .get_within(at, &hash, 1 << 20)
                    .expect_err("the comparison refuses the first get_within");
                let quarantined = [
                    answered(watched.store.get_within(at, &hash, 1 << 20)),
                    answered(watched.store.get(at, &hash).map(|_| BoundedBlob::Absent)),
                    answered(watched.store.get_within(at, &hash, 1 << 20)),
                ];
                assert_eq!(
                    quarantined,
                    [Err(quarantine()), Err(quarantine()), Err(quarantine())],
                    "three more calls answer the quarantine"
                );
                let (dir, ..) = refused(watched, &error, &file, &copy);
                dir.finish();

                let peer = peer(
                    "a_get_behind_a_probes_quarantine_answers",
                    4192,
                    Durability::Full,
                );
                let deny = Arc::new(AtomicBool::new(false));
                let armed = Arc::clone(&deny);
                let store = adopted(&peer, |connection| {
                    connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            if matches!(context.action, AuthAction::Select)
                                && armed.swap(false, Ordering::SeqCst)
                            {
                                Authorization::Deny
                            } else {
                                Authorization::Allow
                            }
                        }))
                        .expect("install the authorizer");
                });
                deny.store(true, Ordering::SeqCst);
                let probe = store.put(peer.at, C).expect_err("the probe is denied");
                assert_eq!(
                    (probe.kind(), probe.detail()),
                    (
                        PortErrorKind::Unavailable,
                        "probe for the payload failed: other error, code 23"
                    )
                );
                assert_eq!(
                    log_len(&peer.path),
                    0,
                    "the first use passed and emptied the log"
                );
                let fault = crate::Fault {
                    step: "probe for the payload",
                    class: ErrorClass::Other,
                    code: 23,
                };
                assert_eq!(store.fault(), Some(fault));
                let read =
                    [STORED, A, B, C].map(|bytes| store.get(peer.at, &ContentHash::of(bytes)));
                assert_eq!(
                    read,
                    [
                        Ok(Some(STORED.to_vec())),
                        Ok(Some(A.to_vec())),
                        Ok(Some(B.to_vec())),
                        Ok(None)
                    ],
                    "behind a first use that passed, a get answers the payloads"
                );
                drop((store, peer.connection));
                peer.dir.finish();
            }

            #[test]
            fn a_get_where_the_block_passed_answers_beside_a_compartment_the_block_quarantined() {
                let (passed, failed) = (compartment(426), compartment(427));
                let dir = fresh("a_get_where_the_block_passed_answers");
                let root = dir.join("root");
                made_store(&dir, &root, &[passed, failed]);
                let mut store = created(&dir, &root, Durability::Full);
                assert_eq!(store.put(passed, A), Ok(ContentHash::of(A)));
                store.sync = crate::tests::failed_sync;
                let error = store.put(failed, B).expect_err("the block's sync fails");
                let detail = "sync the compartment's log failed: I/O error, code 22";
                assert_eq!(
                    (error.kind(), error.detail()),
                    (PortErrorKind::Unavailable, detail)
                );
                assert_eq!(
                    store.get(passed, &ContentHash::of(A)),
                    Ok(Some(A.to_vec())),
                    "where the block passed, a get answers as landed"
                );
                assert_eq!(
                    answered(store.get(failed, &ContentHash::of(B))),
                    Err((
                        PortErrorKind::Unavailable,
                        format!("the handle is quarantined by its first fault: {detail}")
                    )),
                    "where the block failed, a get answers the quarantine"
                );
                drop(store);
                let mut store = open(&root);
                assert_eq!(
                    store.get(passed, &ContentHash::of(A)),
                    Ok(Some(A.to_vec())),
                    "a later handle's first get passes the block"
                );
                assert_eq!(
                    marks(&store, passed),
                    (false, true),
                    "the get ran the block and no sync of the root"
                );
                store.sync = crate::tests::failed_sync;
                let error = store.put(failed, B).expect_err("the block's sync fails");
                assert_eq!(
                    (error.kind(), error.detail()),
                    (PortErrorKind::Unavailable, detail)
                );
                assert_eq!(
                    store.get(passed, &ContentHash::of(A)),
                    Ok(Some(A.to_vec())),
                    "where the block passed at a get, a get answers as landed"
                );
                assert_eq!(
                    answered(store.get(failed, &ContentHash::of(B))),
                    Err((
                        PortErrorKind::Unavailable,
                        format!("the handle is quarantined by its first fault: {detail}")
                    )),
                    "where the block failed, a get answers the quarantine"
                );
                drop(store);
                dir.finish();
            }

            #[test]
            fn a_failed_sync_of_the_written_log_quarantines_ahead_of_the_pass() {
                let watched = watched("a_failed_sync_of_the_written_log", 420, |_| {});
                let before = snapshot(&watched.path);
                watched.taken();
                let calls = Cell::new(0);
                let sync = |_: &File| {
                    calls.set(calls.get() + 1);
                    Err(std::io::Error::from_raw_os_error(22))
                };
                let failure = {
                    let mut state = watched.store.lock();
                    let entry = state
                        .open
                        .get_mut(&watched.at)
                        .expect("the adopted compartment");
                    let used = watched.store.first_use(watched.at, entry, &sync);
                    used.expect_err("the sync of the written log fails")
                };
                assert_eq!(
                    (failure.error.kind(), failure.error.detail()),
                    (
                        PortErrorKind::Unavailable,
                        "sync the compartment's log failed: I/O error, code 22"
                    )
                );
                let fault = crate::Fault {
                    step: "sync the compartment's log",
                    class: ErrorClass::Io,
                    code: 22,
                };
                assert_eq!(failure.fault, Some(fault));
                assert_eq!(calls.get(), 1, "one sync was tried");
                assert_eq!(
                    watched.taken(),
                    ["Begin", "Rollback"],
                    "no checkpoint statement compiled"
                );
                assert!(
                    settings(&watched.store, watched.at).1,
                    "the close checkpoint is held"
                );
                assert!(
                    snapshot(&watched.path) == before,
                    "both files keep their bytes"
                );
                let Watched {
                    dir, path, store, ..
                } = watched;
                drop(store);
                assert!(
                    snapshot(&path) == before,
                    "both files keep their bytes behind the close"
                );
                dir.finish();
            }

            #[test]
            fn a_refusal_by_the_checksum_tries_no_sync() {
                let (watched, file, copy) =
                    refusing("a_refusal_by_the_checksum_tries_no_sync", 421);
                #[cfg(target_os = "linux")]
                let named = fs::canonicalize(sidecar(&watched.path, "-shm")).unwrap();
                #[cfg(target_os = "linux")]
                let inode = key(&named);
                let index = index_header(&watched);
                assert_eq!(
                    copy[16..24],
                    index[32..40],
                    "the device's copy holds the index's salts"
                );
                let calls = Cell::new(0);
                let sync = |_: &File| {
                    calls.set(calls.get() + 1);
                    Ok(())
                };
                let error = {
                    let mut state = watched.store.lock();
                    let entry = state
                        .open
                        .get_mut(&watched.at)
                        .expect("the adopted compartment");
                    let used = watched.store.first_use(watched.at, entry, &sync);
                    let answer = crate::write::finish(&mut state, watched.at, used);
                    answer.expect_err("the checksum refuses")
                };
                assert_eq!(calls.get(), 0, "the refusal tries no sync");
                let (dir, ..) = refused(watched, &error, &file, &copy);
                #[cfg(target_os = "linux")]
                assert_eq!(links(inode, &named), 0, "the fixture releases its index");
                dir.finish();
            }
        }
    }

    mod passes {
        use std::fs::{self, File, OpenOptions};
        use std::io::{ErrorKind, Read, Write};
        use std::os::unix::fs::{FileExt, OpenOptionsExt};
        use std::path::Path;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex, mpsc};
        use std::thread;
        use std::time::{Duration, Instant, SystemTime};

        use rusqlite::config::DbConfig;
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
        use rusqlite::{Connection, ErrorCode, OpenFlags};
        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::blob_store::BlobStore;
        use tod_core::records::{CompartmentId, ContentHash};

        use super::super::scratch::Scratch;
        use super::super::{
            busy_timeout, held_briefly, numbered, owner_only_files, plain_file, repaged, set_wait,
            stored,
        };
        use super::{
            A, B, BUSY, STORED, Stepped, adopted, bounded, capped, compartment, created, fresh,
            insert, log_len, made_store, marks, no_wait, open, peer, peer_between, pragma,
            settings, snapshot, summed, truncating_statement, warm,
        };
        use crate::file::{open_file, sidecar};
        use crate::{Durability, ErrorClass, FsBlobStore};

        const COPY_BUSY: &str = "copy the compartment's log failed: busy error, code 5";
        const LOG: u64 = 8 << 20;

        /// `reading` answers the NOOP checkpoint's row: busy, the log's frame count and the mark.
        fn reading(connection: &Connection) -> (i64, i64, i64) {
            connection
                .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .expect("read the log's frame count and mark")
        }

        fn saved(path: &Path) -> Vec<u8> {
            let file = File::open(path).unwrap_or_else(|error| panic!("open {path:?}: {error}"));
            let found = file.metadata().expect("read the open file's entry");
            assert!(
                found.is_file() && found.len() <= LOG,
                "{path:?} is a regular file of at most {LOG} bytes"
            );
            let mut bytes = Vec::new();
            file.take(LOG)
                .read_to_end(&mut bytes)
                .unwrap_or_else(|error| panic!("read {path:?}: {error}"));
            bytes
        }

        /// `copied` replays WAL frames `mark + 1` through `frames` in order onto a copy of `file`.
        fn copied(file: &[u8], log: &[u8], mark: i64, frames: i64) -> Vec<u8> {
            let word = |at: usize| -> usize {
                let bytes = log.get(at..at + 4).expect("the log holds the word");
                let word = u32::from_be_bytes(bytes.try_into().expect("four bytes"));
                usize::try_from(word).expect("a word fits usize")
            };
            let page = word(8);
            let limit = usize::try_from(LOG).expect("the bound fits usize");
            assert!(
                page.is_power_of_two() && (512..=65_536).contains(&page),
                "the log's header names a page of {page} bytes"
            );
            let (mark, frames) = (
                usize::try_from(mark).expect("a mark fits usize"),
                usize::try_from(frames).expect("a frame count fits usize"),
            );
            assert!(
                mark <= frames
                    && frames <= log.len().saturating_sub(32) / (24 + page)
                    && file.len() <= limit,
                "the log holds frames {mark} to {frames} whole, and the file fits {LOG} bytes"
            );
            let mut image = file.to_vec();
            let mut pages = image.len() / page;
            for frame in mark..frames {
                let at = 32 + frame * (24 + page);
                let number = word(at);
                assert!(
                    (1..=limit / page).contains(&number),
                    "frame {frame} names page {number}, inside the image's bound of {LOG} bytes"
                );
                let start = (number - 1) * page;
                if image.len() < start + page {
                    image.resize(start + page, 0);
                }
                image[start..start + page].copy_from_slice(&log[at + 24..at + 24 + page]);
                if word(at + 4) != 0 {
                    pages = word(at + 4);
                }
            }
            assert!(
                pages <= limit / page,
                "the image of {pages} pages stays inside {LOG} bytes"
            );
            image.resize(pages * page, 0);
            image
        }

        /// `image` models the store's on-disk state after power loss.
        fn image(
            dir: &Scratch,
            root: &Path,
            at: CompartmentId,
            name: &str,
            file: &[u8],
            log: Option<&[u8]>,
        ) -> FsBlobStore {
            let home = dir.join(name);
            made_store(dir, &home, &[at]);
            dir.owner_dir(&home);
            let marker = crate::root::MARKER;
            let kept = bounded(&root.join(marker)).expect("the root holds its marker");
            assert!(kept.len() <= 64, "the root's marker holds at most 64 bytes");
            let path = home.join(crate::hex(at) + ".db");
            let write = |path: &Path, bytes: &[u8]| {
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(path)
                    .and_then(|mut written| written.write_all(bytes))
                    .unwrap_or_else(|error| panic!("write the image's {path:?}: {error}"));
            };
            write(&home.join(marker), &kept);
            write(&path, file);
            if let Some(log) = log {
                write(&sidecar(&path, "-wal"), log);
            }
            open(&home)
        }

        fn absent(store: &FsBlobStore, at: CompartmentId, payloads: &[Vec<u8>]) -> Vec<usize> {
            (0..payloads.len())
                .filter(|&n| {
                    let bytes = &payloads[n];
                    store.get(at, &ContentHash::of(bytes)) != Ok(Some(bytes.clone()))
                })
                .collect()
        }

        /// `modes` groups `wal_checkpoint` preparations in the order `NOOP`, `FULL`, `TRUNCATE`, and all other
        /// forms. `timeouts` counts all `busy_timeout` preparations.
        #[derive(Default)]
        struct Compiled {
            modes: [AtomicUsize; 4],
            timeouts: AtomicUsize,
        }

        impl Compiled {
            fn taken(&self) -> ([usize; 4], usize) {
                (
                    [0, 1, 2, 3].map(|mode| self.modes[mode].swap(0, Ordering::SeqCst)),
                    self.timeouts.swap(0, Ordering::SeqCst),
                )
            }
        }

        fn compiled(store: &FsBlobStore, at: CompartmentId) -> Arc<Compiled> {
            let counts = Arc::new(Compiled::default());
            let counted = Arc::clone(&counts);
            let mut state = store.lock();
            let entry = state.open.get_mut(&at).expect("the compartment is open");
            entry
                .connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if let AuthAction::Pragma {
                        pragma_name,
                        pragma_value,
                    } = context.action
                    {
                        if pragma_name.eq_ignore_ascii_case("wal_checkpoint") {
                            let mode = ["NOOP", "FULL", "TRUNCATE"]
                                .iter()
                                .position(|mode| {
                                    pragma_value
                                        .is_some_and(|value| value.eq_ignore_ascii_case(mode))
                                })
                                .unwrap_or(3);
                            counted.modes[mode].fetch_add(1, Ordering::SeqCst);
                        } else if pragma_name.eq_ignore_ascii_case("busy_timeout") {
                            counted.timeouts.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
            counts
        }

        #[test]
        fn a_pass_that_a_reader_holds_back_marks_no_frame() {
            const LEN: usize = 260 << 10;
            assert!(
                rusqlite::version_number() >= 3_051_000,
                "the engine has the NOOP mode"
            );
            let at = compartment(95);
            let (dir, root) = stored("a_pass_that_a_reader_holds_back", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            assert!(
                !sidecar(&path, "-wal").exists(),
                "the last close left no log"
            );
            repaged(&path, 1024);
            assert!(
                !sidecar(&path, "-wal").exists(),
                "the rewrite's close left no log"
            );
            let file = saved(&path);
            let store = open(&root);
            let mut acknowledged = vec![STORED.to_vec()];
            let mut put = |n: usize| {
                let bytes = numbered(n, LEN);
                assert_eq!(
                    store.put(at, &bytes),
                    Ok(ContentHash::of(&bytes)),
                    "put {n}"
                );
                acknowledged.push(bytes);
            };
            (0..3).for_each(&mut put);
            assert_eq!(
                pragma(&store, at, "page_size"),
                1024,
                "the case's file has 1,024-byte pages"
            );
            assert_eq!(
                pragma(&store, at, "wal_autocheckpoint"),
                0,
                "the lazy open turns the automatic checkpoint off"
            );
            let reader = open_file(&path).expect("open the peer's reader");
            reader
                .execute_batch("BEGIN; SELECT count(*) FROM blob;")
                .expect("hold a reader's snapshot");
            let third = open_file(&path).expect("open a third connection");
            let (_, snapshot, _) = reading(&third);
            let counts = compiled(&store, at);
            let mut n = 3;
            let (busy, frames, mark) = loop {
                assert!(n < 8, "five puts of 260 KiB reach 1,000 frames");
                put(n);
                n += 1;
                let read = reading(&third);
                let ([_, full, ..], _) = counts.taken();
                assert_eq!(
                    full,
                    usize::from(read.1 >= 1_000),
                    "beside the reader the put that leaves {} frames compiles the full statement at 1,000 frames alone",
                    read.1
                );
                if read.1 >= 1_000 {
                    break read;
                }
            };
            assert!(
                !store.lock().open[&at].connection.is_interrupted(),
                "the pass that the reader holds back leaves no pending interrupt"
            );
            assert_eq!(
                (busy, mark),
                (0, 0),
                "the pass that the reader holds back marks no frame of {frames}"
            );
            assert!(
                saved(&path) == file,
                "the held-back pass writes no page of the file"
            );
            assert_eq!(
                store.lock().open[&at].wait,
                Some(Duration::from_millis(5_000)),
                "the pass keeps the handle's wait, where the busy timeout read 5000"
            );
            assert_eq!(
                busy_timeout(&store, at),
                0,
                "the busy timeout reads 0 behind the pass"
            );
            let held = held_briefly(&path);
            put(n);
            held.join().expect("the holder gives the lock back");
            let log = saved(&sidecar(&path, "-wal"));
            let (_, frames, mark) = reading(&third);
            reader
                .execute_batch("COMMIT")
                .expect("end the reader's snapshot");
            let last = numbered(n + 1, LEN);
            assert_eq!(store.put(at, &last), Ok(ContentHash::of(&last)));
            let (busy, after, whole) = reading(&third);
            assert_eq!(
                (busy, whole),
                (0, after),
                "behind the reader's end the pass runs again and is whole"
            );
            let replayed = image(
                &dir,
                &root,
                at,
                "image",
                &copied(&file, &log, mark, frames),
                None,
            );
            assert_eq!(
                absent(&replayed, at, &acknowledged),
                Vec::<usize>::new(),
                "the image answers every payload acknowledged ahead of the log's save"
            );
            let early = image(
                &dir,
                &root,
                at,
                "early",
                &copied(&file, &log, snapshot, frames),
                None,
            );
            assert_eq!(
                absent(&early, at, &acknowledged),
                vec![1, 2, 3],
                "an image whose mark stands at the reader's snapshot lacks the three payloads of the early pass"
            );
            drop((replayed, early, store, reader, third));
            dir.finish();
        }

        #[test]
        fn a_lazily_opened_compartment_waits_for_a_held_lock_and_answers_busy_at_its_wait() {
            const WAIT: Duration = Duration::from_millis(50);
            const BEGIN_BUSY: &str = "begin the write failed: busy error, code 5";
            let at = compartment(141);
            let (dir, root) = stored("a_lazily_opened_compartment_waits", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let store = open(&root);
            assert_eq!(
                store.get(at, &ContentHash::of(STORED)),
                Ok(Some(STORED.to_vec())),
                "a get opens the compartment"
            );
            assert_eq!(
                store.put(at, STORED),
                Ok(ContentHash::of(STORED)),
                "a repeat put of the stored payload"
            );
            assert_eq!(
                log_len(&path),
                0,
                "the lazy open stands beside a log with no bytes"
            );
            let first = numbered(0, 1_000);
            let held = held_briefly(&path);
            assert_eq!(
                store.put(at, &first),
                Ok(ContentHash::of(&first)),
                "the first put meets the lock"
            );
            held.join().expect("the holder gives the lock back");
            set_wait(
                store
                    .lock()
                    .open
                    .get_mut(&at)
                    .expect("the compartment is open"),
                WAIT,
            );
            let third = numbered(2, 1_000);
            assert_eq!(
                store.put(at, &third),
                Ok(ContentHash::of(&third)),
                "a second put into the log"
            );
            let two = log_len(&path);
            store.lock().bound = 1;
            let fourth = numbered(3, 1_000);
            assert_eq!(
                store.put(at, &fourth),
                Ok(ContentHash::of(&fourth)),
                "the put behind a whole pass at the bound"
            );
            store.lock().bound = crate::write::LOG_BOUND;
            assert!(
                log_len(&path) < two,
                "the whole pass emptied the log of two puts ahead of the third's frames"
            );
            let holder = open_file(&path).expect("open a further connection");
            holder
                .execute_batch("BEGIN IMMEDIATE")
                .expect("take the write lock");
            let (release, released) = mpsc::channel::<()>();
            let holding = thread::spawn(move || {
                let _ = released.recv_timeout(Duration::from_secs(5));
                holder
                    .execute_batch("ROLLBACK")
                    .expect("give the write lock back");
            });
            let second = numbered(1, 1_000);
            for (call, bound, detail) in [
                ("the put", None, BEGIN_BUSY),
                ("the same put again", None, BEGIN_BUSY),
                ("the put at the bound", Some(1), COPY_BUSY),
                (
                    "the put behind the pass at the bound",
                    Some(crate::write::LOG_BOUND),
                    BEGIN_BUSY,
                ),
            ] {
                if let Some(bound) = bound {
                    store.lock().bound = bound;
                }
                assert!(log_len(&path) >= 1, "the log holds bytes ahead of {call}");
                let began = Instant::now();
                let answer = store.put(at, &second);
                let waited = began.elapsed();
                let error = answer.expect_err(call);
                assert_eq!(
                    (error.kind(), error.detail()),
                    (PortErrorKind::Unavailable, detail),
                    "{call}"
                );
                assert_eq!(store.fault(), None, "{call} quarantines nothing");
                assert!(waited >= WAIT, "{call} waits {WAIT:?}: {waited:?}");
            }
            release
                .send(())
                .expect("tell the holder to give the lock back");
            holding.join().expect("the holder gives the lock back");
            assert_eq!(
                store.put(at, &second),
                Ok(ContentHash::of(&second)),
                "the same put passes"
            );
            drop(store);
            dir.finish();
        }

        #[test]
        fn behind_the_first_use_pass_an_adopted_connection_holds_its_callers_busy_timeout() {
            let peer = peer(
                "behind_the_first_use_pass_an_adopted_connection",
                142,
                Durability::Full,
            );
            let store = adopted(&peer, |connection| {
                connection
                    .busy_timeout(Duration::from_millis(1_234))
                    .expect("set the caller's busy timeout");
            });
            assert!(
                log_len(&peer.path) > 0,
                "the log holds the peer's frames ahead of the first use"
            );
            assert_eq!(
                store.put(peer.at, B),
                Ok(ContentHash::of(B)),
                "the first use runs its pass"
            );
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            assert_eq!(
                store.lock().open[&peer.at].wait,
                None,
                "the adopted compartment holds no wait"
            );
            assert_eq!(
                busy_timeout(&store, peer.at),
                1_234,
                "the adopted connection holds its caller's busy timeout behind the pass"
            );
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn behind_the_first_use_pass_a_lazily_opened_compartment_waits_for_a_held_lock() {
            let peer = peer(
                "behind_the_first_use_pass_a_lazily_opened_compartment",
                143,
                Durability::Full,
            );
            let store = open(&peer.root);
            assert!(
                log_len(&peer.path) > 0,
                "the log holds the peer's frames ahead of the first use"
            );
            assert_eq!(
                store.put(peer.at, B),
                Ok(ContentHash::of(B)),
                "the first use runs its pass"
            );
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            assert_eq!(
                store.lock().open[&peer.at].wait,
                Some(Duration::from_millis(5_000)),
                "the lazily opened compartment holds the handle's wait behind the pass"
            );
            assert_eq!(
                busy_timeout(&store, peer.at),
                0,
                "the busy timeout reads 0 behind the pass"
            );
            let next = numbered(0, 1_000);
            let held = held_briefly(&peer.path);
            assert_eq!(
                store.put(peer.at, &next),
                Ok(ContentHash::of(&next)),
                "the put behind the first use meets the lock"
            );
            held.join().expect("the holder gives the lock back");
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn a_failed_pass_is_the_answer_of_the_put_that_ran_it() {
            const DENIED: &str = "copy the compartment's log failed: other error, code 23";
            let at = compartment(96);
            let (dir, root) = stored("a_failed_pass_is_the_answer_of_its_put", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            repaged(&path, 1024);
            let store = open(&root);
            let large = numbered(0, 600 << 10);
            assert_eq!(store.put(at, &large), Ok(ContentHash::of(&large)));
            assert_eq!(
                pragma(&store, at, "page_size"),
                1024,
                "the case's file has 1,024-byte pages"
            );
            let third = open_file(&path).expect("open a third connection");
            let (_, frames, mark) = reading(&third);
            assert!(
                frames > 2 && mark == 0,
                "the put of 600 KiB runs no pass: {frames} frames, the mark at {mark}"
            );
            drop(third);
            let [unwritten, _] = snapshot(&path);
            {
                let mut state = store.lock();
                state.threshold = 2;
                let entry = state.open.get_mut(&at).expect("the compartment is open");
                entry
                    .connection
                    .authorizer(Some(|context: AuthContext<'_>| match context.action {
                        AuthAction::Pragma {
                            pragma_name,
                            pragma_value: Some(value),
                        } if pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                            && value.eq_ignore_ascii_case("FULL") =>
                        {
                            Authorization::Deny
                        }
                        _ => Authorization::Allow,
                    }))
                    .expect("install the authorizer");
            }
            let failed = numbered(1, 1_000);
            let error = store
                .put(at, &failed)
                .expect_err("the denied pass fails its put");
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::OutcomeUnknown, DENIED)
            );
            let [file_after, log_after] = snapshot(&path);
            assert!(
                file_after == unwritten,
                "the denied pass writes no page of the file"
            );
            assert!(
                log_after.is_some_and(|log| !log.is_empty()),
                "the failed pass keeps a log that holds the put"
            );
            let fault = store
                .fault()
                .expect("the failed pass quarantines the handle");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("copy the compartment's log", ErrorClass::Other, 23)
            );
            assert_eq!(
                store.lock().open[&at].wait,
                Some(Duration::from_millis(5_000)),
                "the failed pass keeps the handle's wait, where the busy timeout read 5000"
            );
            assert_eq!(
                busy_timeout(&store, at),
                0,
                "the busy timeout reads 0 behind the failed pass"
            );
            let held = held_briefly(&path);
            let waited = store.lock().open[&at]
                .connection
                .execute_batch("BEGIN IMMEDIATE; ROLLBACK");
            held.join().expect("the holder gives the lock back");
            assert_eq!(
                waited,
                Ok(()),
                "behind the failed pass the handle's wait of 5,000 ms outlasts the peer's hold, so the statement that takes the write lock waits and succeeds; it runs on the handle's connection because the quarantined handle refuses its next put"
            );
            let later = numbered(2, 1_000);
            let refused = store
                .put(at, &later)
                .expect_err("the quarantined handle refuses the next put");
            assert_eq!(
                (refused.kind(), refused.detail()),
                (
                    PortErrorKind::Unavailable,
                    &*format!("the handle is quarantined by its first fault: {DENIED}")
                )
            );
            assert_eq!(
                store.get(at, &ContentHash::of(&failed)),
                Ok(Some(failed.clone())),
                "the payload of the failed put stands"
            );
            let before = snapshot(&path);
            let [file, log] = before.clone();
            let file = file.expect("the file stands");
            let log = log.expect("the log stands");
            let image = image(&dir, &root, at, "image", &file, Some(&log));
            let payloads = [STORED.to_vec(), large, failed.clone()];
            assert_eq!(
                absent(&image, at, &payloads),
                Vec::<usize>::new(),
                "the image of the file beside the log answers every payload"
            );
            drop((image, store));
            assert!(
                snapshot(&path) == before,
                "the last close behind the failed pass keeps the file's and the log's bytes"
            );
            let next = open(&root);
            assert_eq!(
                next.put(at, &failed),
                Ok(ContentHash::of(&failed)),
                "a new handle's first put is a repeat"
            );
            assert_eq!(log_len(&path), 0, "the new handle's step empties the log");
            assert_eq!(
                next.get(at, &ContentHash::of(&failed)),
                Ok(Some(failed.clone()))
            );
            drop(next);
            dir.finish();
        }

        #[test]
        fn a_step_beside_a_reader_behind_the_logs_end_copies_nothing() {
            let mut second = None;
            let peer = peer_between(
                "a_step_beside_a_reader_behind_the_logs_end",
                97,
                Durability::Full,
                |path| {
                    let reader = open_file(path).expect("open the second peer");
                    reader
                        .execute_batch("BEGIN; SELECT count(*) FROM blob;")
                        .expect("hold a snapshot at A's end");
                    second = Some(reader);
                },
            );
            let reader = second.expect("the second peer holds a snapshot");
            let store = adopted(&peer, no_wait);
            let before = snapshot(&peer.path);
            let error = store
                .put(peer.at, B)
                .expect_err("the step meets the reader");
            assert!(
                !store.lock().open[&peer.at].connection.is_interrupted(),
                "the step that the reader holds back leaves no pending interrupt"
            );
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, BUSY)
            );
            assert_eq!(store.fault(), None, "a busy step quarantines nothing");
            assert_eq!(
                reading(&peer.connection).2,
                0,
                "the step beside the reader marks no frame"
            );
            assert!(
                snapshot(&peer.path) == before,
                "the step beside the reader copies no frame and the log keeps its bytes"
            );
            reader
                .execute_batch("COMMIT")
                .expect("end the reader's snapshot");
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
            assert_eq!(log_len(&peer.path), 0, "the step empties the log");
            assert_eq!(
                store.get(peer.at, &ContentHash::of(A)),
                Ok(Some(A.to_vec()))
            );
            drop((store, reader, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn at_the_bound_a_held_back_pass_refuses_the_put_with_nothing_written() {
            const BOUND: u64 = 16 << 10;
            let at = compartment(98);
            let (dir, root) = stored("at_the_bound_a_held_back_pass", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let store = open(&root);
            assert_eq!(
                store.get(at, &ContentHash::of(STORED)),
                Ok(Some(STORED.to_vec())),
                "a get opens the compartment"
            );
            {
                let mut state = store.lock();
                assert_eq!(
                    (state.threshold, state.bound),
                    (1_000, 1 << 28),
                    "a handle starts at a threshold of 1,000 frames and a bound of 256 MiB"
                );
                state.bound = BOUND;
                set_wait(
                    state.open.get_mut(&at).expect("the compartment is open"),
                    Duration::ZERO,
                );
            }
            let first = numbered(0, 1_500);
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            let mut acknowledged = vec![STORED.to_vec(), first];
            let reader = open_file(&path).expect("open the peer's reader");
            reader
                .execute_batch("BEGIN; SELECT count(*) FROM blob;")
                .expect("hold a snapshot behind the first put");
            let third = open_file(&path).expect("open a third connection");
            let mut refused = None;
            for n in 1..64 {
                let bytes = numbered(n, 1_500);
                let before = snapshot(&path);
                let length = log_len(&path);
                match store.put(at, &bytes) {
                    Ok(hash) => {
                        assert!(
                            length < BOUND,
                            "a put beside a log of {length} bytes passes the bound of {BOUND}"
                        );
                        assert_eq!(hash, ContentHash::of(&bytes));
                        acknowledged.push(bytes);
                    }
                    Err(error) => {
                        assert!(
                            length >= BOUND,
                            "a put beside a log of {length} bytes is refused under the bound of {BOUND}"
                        );
                        refused = Some((bytes, error, before));
                        break;
                    }
                }
            }
            let (bytes, error, before) = refused.expect("a put meets the bound");
            assert!(
                !store.lock().open[&at].connection.is_interrupted(),
                "the pass held back at the bound leaves no pending interrupt"
            );
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, COPY_BUSY)
            );
            assert!(log_len(&path) >= BOUND, "the log has reached the bound");
            assert_eq!(
                store.fault(),
                None,
                "a pass held back at the bound quarantines nothing"
            );
            assert!(
                !store.lock().open[&at]
                    .connection
                    .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                    .expect("read the checkpoint on close"),
                "a pass held back at the bound leaves the checkpoint on close as it stood"
            );
            assert!(
                snapshot(&path) == before,
                "the refused put leaves the file's and the log's bytes"
            );
            assert_eq!(reading(&third).2, 0, "the held-back pass marks no frame");
            assert_eq!(absent(&store, at, &acknowledged), Vec::<usize>::new());
            assert_eq!(
                store.get(at, &ContentHash::of(&bytes)),
                Ok(None),
                "no row holds the refused payload"
            );
            let length = log_len(&path);
            store.lock().bound = length;
            let equal = store
                .put(at, &bytes)
                .expect_err("a put beside a log as long as the bound is refused");
            assert_eq!(
                (equal.kind(), equal.detail()),
                (PortErrorKind::Unavailable, COPY_BUSY),
                "the bound holds at a log of {length} bytes"
            );
            store.lock().bound = BOUND;
            let kept = snapshot(&path);
            let repeat = acknowledged[1].clone();
            let counts = compiled(&store, at);
            assert_eq!(
                store.put(at, &repeat),
                Ok(ContentHash::of(&repeat)),
                "a repeat at the bound runs no pass"
            );
            assert_eq!(
                counts.taken(),
                ([0; 4], 0),
                "the repeat at the bound compiles no checkpoint statement and no read of the busy timeout"
            );
            assert!(
                snapshot(&path) == kept,
                "the repeat at the bound leaves the file's and the log's bytes"
            );
            reader
                .execute_batch("COMMIT")
                .expect("end the reader's snapshot");
            assert_eq!(store.put(at, &bytes), Ok(ContentHash::of(&bytes)));
            assert_eq!(
                counts.taken().0[2],
                1,
                "the authorizer counts the truncating statement of the put that writes"
            );
            assert!(
                log_len(&path) < BOUND,
                "the truncating pass leaves a log shorter than the bound"
            );
            drop((store, reader, third));
            dir.finish();
        }

        #[test]
        fn a_compartment_is_held_from_a_put_refused_at_the_bound_to_its_next_commit() {
            let [low, high] = [98, 99].map(compartment);
            let (dir, root) = stored("held_from_the_bound_to_a_commit", high, STORED);
            let store = open(&root);
            dir.made_database(store.path(low));
            let put = |at, n| {
                let answer = store.put(at, &numbered(n, 1_500));
                answer.map(drop).map_err(|error| error.kind())
            };
            let refusal = |store: &FsBlobStore, at, n| {
                let error = store.put(at, &numbered(n, 1_500)).expect_err("refused");
                assert_eq!(error.kind(), PortErrorKind::Unavailable);
                error.detail().to_owned()
            };
            let refused = Err(PortErrorKind::Unavailable);
            assert_eq!((put(low, 0), put(high, 0)), (Ok(()), Ok(())));
            for entry in store.lock().open.values_mut() {
                set_wait(entry, Duration::ZERO);
            }
            let peers = [low, high].map(|at| open_file(&store.path(at)).expect("open a peer"));
            let [low_peer, high_peer] = &peers;
            let say = |peer: &Connection, sql| peer.execute_batch(sql).expect("the peer's word");
            const READ: &str = "BEGIN; SELECT count(*) FROM blob;";

            say(high_peer, "BEGIN IMMEDIATE");
            let begin = "begin the write failed: busy error, code 5";
            assert_eq!(refusal(&store, high, 1), begin);
            assert_eq!(store.fault(), None, "a busy `BEGIN` leaves the handle");
            assert_eq!(store.pass_held(), [], "a busy `BEGIN` below the bound");
            say(high_peer, "ROLLBACK");
            say(high_peer, READ);
            store.lock().threshold = 2;
            let counts = compiled(&store, high);
            assert_eq!(put(high, 1), Ok(()));
            assert!(counts.taken().0[1] > 0, "the put ran its `FULL` pass");
            let (_, frames, mark) = reading(&open_file(&store.path(high)).expect("open a third"));
            assert!(mark < frames, "the reader holds back {mark} of {frames}");
            assert_eq!(store.pass_held(), [], "a held-back pass below the bound");
            let first_use = open(&root);
            let entry = first_use.opened(&mut first_use.lock(), high).map(|entry| {
                set_wait(entry.expect("the file stands"), Duration::ZERO);
            });
            assert_eq!(entry, Ok(()));
            let counts = compiled(&first_use, high);
            assert_eq!(refusal(&first_use, high, 2), BUSY, "a first use");
            assert!(counts.taken().0[2] > 0, "the first use ran its pass");
            assert_eq!(first_use.fault(), None, "a first use leaves the handle");
            assert_eq!(first_use.pass_held(), [], "a held-back first use");
            drop(first_use);

            let mut state = store.lock();
            (state.threshold, state.bound) = (crate::write::THRESHOLD, 1);
            drop(state);
            assert_eq!(refusal(&store, high, 2), COPY_BUSY);
            assert_eq!([store.pass_held(), store.pass_held()], [[high]; 2]);
            assert_eq!(put(high, 0), Ok(()), "a stored payload");
            assert_eq!(store.pass_held(), [high], "nothing was written");
            assert_eq!(put(low, 2), Ok(()), "the other compartment's commit");
            assert_eq!(store.pass_held(), [high]);
            say(low_peer, READ);
            assert_eq!(refusal(&store, low, 3), COPY_BUSY);
            assert_eq!(store.pass_held(), [low, high], "in ascending order");
            say(high_peer, "COMMIT");
            store.lock().bound = crate::write::LOG_BOUND;
            assert_eq!(put(high, 2), Ok(()), "a commit below the bound");
            assert_eq!(store.pass_held(), [low], "the commit ends its own alone");
            store.lock().bound = 1;

            say(low_peer, "COMMIT");
            let denied = |context: AuthContext<'_>| match context.action {
                AuthAction::Insert { .. } => Authorization::Deny,
                AuthAction::Transaction {
                    operation: TransactionOperation::Rollback,
                } => Authorization::Deny,
                _ => Authorization::Allow,
            };
            let mut state = store.lock();
            let entry = state.open.get_mut(&low).expect("the compartment is open");
            let hooked = entry.connection.authorizer(Some(denied));
            hooked.expect("install the authorizer");
            drop(state);
            assert_eq!(put(low, 3), refused);
            let kept = store.lock().open.contains_key(&low);
            assert!(!kept && store.fault().is_some(), "a retired connection");
            assert_eq!(store.pass_held(), [low], "no put committed");
            assert_eq!(
                [put(low, 3), put(high, 3)],
                [refused; 2],
                "a quarantined handle"
            );
            assert_eq!(store.pass_held(), [low]);
            drop((store, peers));
            dir.finish();
        }

        #[test]
        fn a_held_compartment_stays_held_through_each_call_that_commits_nothing_there() {
            type Hook = Box<dyn FnMut(AuthContext<'_>) -> Authorization + Send>;
            let at = compartment(98);
            let (dir, root) = stored("held_through_calls_that_commit_nothing", at, STORED);
            let store = open(&root);
            let first = numbered(0, 1_500);
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            let [reader, writer, late] =
                [(); 3].map(|()| open_file(&store.path(at)).expect("open a peer"));
            let say = |peer: &Connection, sql| peer.execute_batch(sql).expect("the peer's word");
            let payloads = [1, 2].map(|n| numbered(n, 1_500));
            let both = payloads.each_ref().map(Vec::as_slice);
            let batch = || {
                let answer = store.put_batch(at, &both);
                answer.map(drop).map_err(|error| error.kind())
            };
            let refused = Err(PortErrorKind::Unavailable);
            let guard = |hook: Option<Hook>| {
                let mut state = store.lock();
                let entry = state.open.get_mut(&at).expect("the compartment is open");
                set_wait(entry, Duration::ZERO);
                let hooked = entry.connection.authorizer(hook);
                hooked.expect("install the authorizer");
            };

            store.lock().bound = 1;
            guard(Some(Box::new(move |context: AuthContext<'_>| {
                if let AuthAction::Transaction {
                    operation: TransactionOperation::Begin,
                } = context.action
                {
                    let taken = late.execute_batch("BEGIN IMMEDIATE");
                    taken.expect("the peer takes the write lock behind the pass");
                }
                Authorization::Allow
            })));
            assert_eq!(batch(), refused);
            assert_eq!(store.pass_held(), [], "a busy `BEGIN` behind a whole pass");
            guard(None);
            let logged = store.put(at, &numbered(3, 1_500));
            logged.expect("a put into the log that the pass left empty");

            say(&reader, "BEGIN; SELECT count(*) FROM blob;");
            store.lock().bound = 1;
            assert_eq!(batch(), refused);
            assert_eq!(store.pass_held(), [at], "a refused batch");
            let asked = Arc::new(AtomicBool::new(false));
            let heard = Arc::clone(&asked);
            guard(Some(Box::new(move |_: AuthContext<'_>| {
                heard.store(true, Ordering::SeqCst);
                Authorization::Allow
            })));
            assert_eq!(store.pass_held(), [at]);
            assert!(!asked.load(Ordering::SeqCst), "no statement of the engine");
            guard(None);
            say(&reader, "COMMIT");
            assert_eq!(store.pass_held(), [at], "the reader's end");
            let read = store.get(at, &ContentHash::of(STORED));
            assert_eq!(read, Ok(Some(STORED.to_vec())));
            assert_eq!(store.pass_held(), [at], "a read of a payload");
            store.lock().bound = crate::write::LOG_BOUND;
            say(&writer, "BEGIN IMMEDIATE");
            assert_eq!(batch(), refused);
            assert_eq!(store.pass_held(), [at], "a busy `BEGIN`");
            say(&writer, "ROLLBACK");
            assert_eq!(batch(), Ok(()));
            assert_eq!(store.pass_held(), [], "a batch's commit");
            drop((store, reader, writer));
            dir.finish();
        }

        #[test]
        fn a_failed_commit_keeps_a_compartment_held_and_a_failed_copy_behind_a_commit_does_not() {
            for commits in [false, true] {
                let at = compartment(99);
                let name = format!("held_beside_a_failure_behind_a_commit_{commits}");
                let (dir, root) = stored(&name, at, STORED);
                let store = open(&root);
                let [first, second] = [0, 1].map(|n| numbered(n, 1_500));
                assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
                let peer = open_file(&store.path(at)).expect("open a peer");
                let say = |sql| peer.execute_batch(sql).expect("the peer's word");
                let mut state = store.lock();
                state.bound = 1;
                let entry = state.open.get_mut(&at).expect("the compartment is open");
                set_wait(entry, Duration::ZERO);
                drop(state);
                say("BEGIN; SELECT count(*) FROM blob;");
                assert!(store.put(at, &second).is_err());
                assert_eq!(store.pass_held(), [at]);
                say("COMMIT");

                let mut state = store.lock();
                (state.threshold, state.bound) = (2, crate::write::LOG_BOUND);
                let entry = state.open.get_mut(&at).expect("the compartment is open");
                let hooked = entry
                    .connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        let denied = match context.action {
                            AuthAction::Pragma { pragma_name, .. } => {
                                commits && pragma_name == "wal_checkpoint"
                            }
                            AuthAction::Transaction { operation } => {
                                !commits && operation == TransactionOperation::Unknown
                            }
                            _ => false,
                        };
                        if denied {
                            Authorization::Deny
                        } else {
                            Authorization::Allow
                        }
                    }));
                hooked.expect("install the authorizer");
                drop(state);
                let error = store.put(at, &second).expect_err("the denied statement");
                assert_eq!(error.kind(), PortErrorKind::OutcomeUnknown, "{error}");
                let rows = peer.query_row("SELECT count(*) FROM blob", [], |row| row.get(0));
                assert_eq!(rows, Ok(if commits { 3 } else { 2 }), "{commits}");
                let held: &[_] = if commits { &[] } else { &[at] };
                assert_eq!(store.pass_held(), held, "{commits}");
                drop((store, peer));
                dir.finish();
            }
        }

        #[test]
        fn a_probe_that_a_shared_cache_locks_holds_no_compartment() {
            const LOCKED: &str = "probe for the payload failed: busy error, code 262";
            let at = compartment(100);
            let (dir, root) = stored("a_probe_that_a_shared_cache_locks", at, STORED);
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
            let store = open(&root);
            let [mut own, sibling] = [(); 2].map(|()| {
                Connection::open_with_flags(store.path(at), flags).expect("open on the cache")
            });
            no_wait(&mut own);
            store.adopt(at, own).expect("adopt the connection");
            let [first, second] = [0, 1].map(|n| numbered(n, 1_500));
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            store.lock().bound = 1;
            let begun = sibling.execute_batch("BEGIN IMMEDIATE; DELETE FROM blob WHERE 0;");
            begun.expect("the sibling writes on the shared cache");
            let locked = store.put(at, &second).expect_err("the sibling's write");
            assert_eq!(
                (locked.kind(), locked.detail()),
                (PortErrorKind::Unavailable, LOCKED)
            );
            assert_eq!((store.fault(), store.pass_held()), (None, Vec::new()));
            drop((store, sibling));
            dir.finish();
        }

        #[test]
        fn a_locked_reading_behind_a_commit_leaves_the_handle_usable() {
            let at = compartment(99);
            let (dir, root) = stored("a_locked_reading_behind_a_commit", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
            let store = open(&root);
            let mut connection =
                Connection::open_with_flags(&path, flags).expect("open the handle's connection");
            no_wait(&mut connection);
            store.adopt(at, connection).expect("adopt the connection");
            store.lock().threshold = 2;
            let sibling =
                Connection::open_with_flags(&path, flags).expect("open a sibling on the cache");
            sibling
                .execute_batch("BEGIN; SELECT count(*) FROM meta;")
                .expect("the sibling reads on the shared cache");
            let locked = store.lock().open[&at]
                .connection
                .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
                    row.get::<_, i64>(0)
                })
                .expect_err("the sibling's transaction locks the reading");
            assert_eq!(
                locked.sqlite_error_code(),
                Some(ErrorCode::DatabaseLocked),
                "the reading answers code 6 beside the sibling: {locked}"
            );
            let first = numbered(0, 2_000);
            assert_eq!(
                store.put(at, &first),
                Ok(ContentHash::of(&first)),
                "a reading that the shared cache locks answers the put's commit"
            );
            assert_eq!(store.fault(), None, "a locked reading quarantines nothing");
            sibling
                .execute_batch("COMMIT")
                .expect("the sibling ends its read");
            let second = numbered(1, 2_000);
            assert_eq!(store.put(at, &second), Ok(ContentHash::of(&second)));
            let third = open_file(&path).expect("open a third connection");
            let (busy, frames, mark) = reading(&third);
            assert_eq!(
                (busy, mark),
                (0, frames),
                "behind the sibling's end the pass is whole"
            );
            drop((store, sibling, third));
            dir.finish();
        }

        #[test]
        fn a_late_interrupt_behind_the_steps_truncation_releases_the_cached_pages() {
            let peer = peer(
                "a_late_interrupt_behind_the_steps_truncation",
                104,
                Durability::Full,
            );
            let armed = Arc::new(AtomicBool::new(false));
            let (due, path) = (Arc::clone(&armed), peer.path.clone());
            let store = adopted(&peer, |connection| {
                no_wait(connection);
                let interrupt = connection.get_interrupt_handle();
                connection
                    .progress_handler(
                        1,
                        Some(move || {
                            if log_len(&path) == 0 && due.swap(false, Ordering::SeqCst) {
                                interrupt.interrupt();
                            }
                            false
                        }),
                    )
                    .expect("install the progress handler");
            });
            let hash = ContentHash::of(B);
            assert_eq!(
                warm(&store, peer.at, &hash),
                B,
                "a read through the handle's connection warms the cache"
            );
            let name = sidecar(&peer.path, "-wal");
            let bytes = saved(&name);
            let at = bytes
                .get(peer.cut..)
                .expect("the log reaches the cut")
                .windows(B.len())
                .position(|window| window == B)
                .expect("B's frame holds B")
                + peer.cut;
            let changed = summed(&bytes, at, B.len());
            let log = OpenOptions::new()
                .write(true)
                .open(&name)
                .expect("open the log");
            log.write_all_at(&changed, u64::try_from(at).expect("an offset fits u64"))
                .expect("change B's bytes in its frame");
            let row = |connection: &Connection| -> Vec<u8> {
                connection
                    .query_row(
                        "SELECT data FROM blob WHERE hash = ?1",
                        [&hash.as_bytes()[..]],
                        |row| row.get(0),
                    )
                    .expect("read B's row")
            };
            let fresh = open_file(&peer.path).expect("open a fresh connection");
            capped(&fresh);
            assert_eq!(
                row(&fresh),
                changed,
                "the changed frame stands under B's hash"
            );
            armed.store(true, Ordering::SeqCst);
            let error = store
                .put(peer.at, B)
                .expect_err("the statement's last step reports the interrupt");
            assert!(
                !armed.load(Ordering::SeqCst),
                "the handler raised the interrupt"
            );
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, BUSY)
            );
            assert_eq!(store.fault(), None, "a held-back step quarantines nothing");
            assert_eq!(
                log_len(&peer.path),
                0,
                "the step's truncation ran ahead of the interrupt"
            );
            assert_eq!(store.put(peer.at, B), Ok(hash));
            assert!(
                log_len(&peer.path) > 0,
                "behind the held-back step the put writes B again"
            );
            assert_eq!(
                row(&fresh),
                B,
                "a fresh connection reads the acknowledged bytes"
            );
            drop((log, fresh, store, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn a_step_beside_a_writer_copies_nothing() {
            let peer = peer("a_step_beside_a_writer", 103, Durability::Full);
            let third = open_file(&peer.path).expect("open a third connection");
            let (_, frames, mark) = reading(&third);
            assert!(
                frames > 0 && mark == 0,
                "the peer's log holds {frames} frames above the mark {mark}"
            );
            let store = adopted(&peer, no_wait);
            peer.connection
                .execute_batch("BEGIN IMMEDIATE")
                .expect("the peer takes the write lock");
            let before = snapshot(&peer.path);
            let error = store
                .put(peer.at, B)
                .expect_err("the step meets the writer");
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, BUSY)
            );
            assert_eq!(store.fault(), None, "a busy step quarantines nothing");
            assert_eq!(
                reading(&third),
                (0, frames, 0),
                "the step beside the writer marks no frame"
            );
            assert!(
                snapshot(&peer.path) == before,
                "the step beside the writer copies no frame and the log keeps its bytes"
            );
            peer.connection
                .execute_batch("ROLLBACK")
                .expect("the peer ends its write");
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
            assert_eq!(log_len(&peer.path), 0, "the step empties the log");
            drop((store, third, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn at_the_bound_a_locked_pass_refuses_the_put_and_a_failed_restore_quarantines() {
            const LOCKED: &str = "copy the compartment's log failed: busy error, code 6";
            const INTERRUPTED: &str = "copy the compartment's log failed: other error, code 9";
            let at = compartment(100);
            let (dir, root) = stored("at_the_bound_a_locked_pass", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
            let store = open(&root);
            let mut connection =
                Connection::open_with_flags(&path, flags).expect("open the handle's connection");
            no_wait(&mut connection);
            let timeouts = Arc::new(AtomicUsize::new(0));
            let checkpoints = Arc::new(AtomicUsize::new(0));
            let seen = Arc::new(AtomicUsize::new(usize::MAX));
            let target = Arc::new(AtomicUsize::new(usize::MAX));
            let due = Arc::new(AtomicBool::new(false));
            let fired = Arc::new(AtomicBool::new(false));
            let (counted, aim, raised) =
                (Arc::clone(&timeouts), Arc::clone(&target), Arc::clone(&due));
            let (statements, aimed) = (Arc::clone(&checkpoints), Arc::clone(&seen));
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if matches!(context.action, AuthAction::Pragma { pragma_name, .. } if pragma_name.eq_ignore_ascii_case("wal_checkpoint"))
                    {
                        statements.fetch_add(1, Ordering::SeqCst);
                    }
                    if matches!(context.action, AuthAction::Pragma { pragma_name, .. } if pragma_name.eq_ignore_ascii_case("busy_timeout"))
                        && counted.fetch_add(1, Ordering::SeqCst) + 1 == aim.load(Ordering::SeqCst)
                    {
                        aimed.store(statements.load(Ordering::SeqCst), Ordering::SeqCst);
                        raised.store(true, Ordering::SeqCst);
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
            let (interrupt, pending) = (connection.get_interrupt_handle(), Arc::clone(&due));
            let delivered = Arc::clone(&fired);
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        if pending.swap(false, Ordering::SeqCst) {
                            interrupt.interrupt();
                            delivered.store(true, Ordering::SeqCst);
                        }
                        false
                    }),
                )
                .expect("install the progress handler");
            store.adopt(at, connection).expect("adopt the connection");
            let first = numbered(0, 2_000);
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            store.lock().bound = 1;
            let sibling =
                Connection::open_with_flags(&path, flags).expect("open a sibling on the cache");
            sibling
                .execute_batch("BEGIN; SELECT count(*) FROM meta;")
                .expect("the sibling reads on the shared cache");
            let second = numbered(1, 2_000);
            let before = snapshot(&path);
            let locked = store
                .put(at, &second)
                .expect_err("the sibling's transaction locks the pass at the bound");
            assert_eq!(
                (locked.kind(), locked.detail()),
                (PortErrorKind::Unavailable, LOCKED)
            );
            assert_eq!(store.pass_held(), [at], "a locked pass at the bound");
            assert_eq!(
                store.fault(),
                None,
                "a locked pass at the bound quarantines nothing"
            );
            assert!(
                snapshot(&path) == before,
                "the locked pass at the bound writes nothing"
            );
            assert!(
                !store.lock().open[&at]
                    .connection
                    .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                    .expect("read the checkpoint on close"),
                "a locked pass at the bound leaves the checkpoint on close as it stood"
            );
            sibling
                .execute_batch("COMMIT")
                .expect("the sibling ends its read");
            assert_eq!(
                store.put(at, &second),
                Ok(ContentHash::of(&second)),
                "behind the sibling's end the same put passes the bound"
            );
            assert_eq!(store.pass_held(), []);
            assert_eq!(
                store.get(at, &ContentHash::of(&second)),
                Ok(Some(second.clone()))
            );
            sibling
                .execute_batch("BEGIN; SELECT count(*) FROM meta;")
                .expect("the sibling reads on the shared cache again");
            let third = numbered(2, 2_000);
            let ahead = checkpoints.load(Ordering::SeqCst);
            target.store(timeouts.load(Ordering::SeqCst) + 2, Ordering::SeqCst);
            let error = store
                .put(at, &third)
                .expect_err("the failed restore fails the put");
            assert!(
                !due.load(Ordering::SeqCst) && fired.load(Ordering::SeqCst),
                "the restore's read of the busy timeout met the interrupt"
            );
            assert_eq!(
                seen.load(Ordering::SeqCst),
                ahead + 1,
                "the interrupted read of the busy timeout follows the pass's checkpoint statement"
            );
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, INTERRUPTED),
                "a failed restore behind a locked pass answers as the restore's error"
            );
            assert_eq!(store.pass_held(), [], "a pass whose error quarantines");
            let fault = store
                .fault()
                .expect("the failed restore quarantines the handle");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("copy the compartment's log", ErrorClass::Other, 9)
            );
            assert!(
                store.lock().open[&at]
                    .connection
                    .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                    .expect("read the checkpoint on close"),
                "the connection of the failed pass closes with no checkpoint"
            );
            assert_eq!(
                store.get(at, &ContentHash::of(&third)),
                Ok(None),
                "no row holds the refused payload"
            );
            sibling
                .execute_batch("COMMIT")
                .expect("the sibling ends its read");
            drop((store, sibling));
            dir.finish();
        }

        #[test]
        fn a_denied_reading_or_pass_at_the_bound_quarantines_at_the_copy_step() {
            const DENIED: &str = "copy the compartment's log failed: other error, code 23";
            for (leg, draw, mode) in [
                ("reading", 101, "NOOP"),
                ("bound", 102, "TRUNCATE"),
                ("restore", 113, "TRUNCATE"),
            ] {
                let at = compartment(draw);
                let (dir, root) = stored(&format!("a_denied_{leg}_quarantines"), at, STORED);
                let path = root.join(crate::hex(at) + ".db");
                let store = open(&root);
                let first = numbered(0, 1_000);
                assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)), "{leg}");
                let due = Arc::new(AtomicBool::new(false));
                let fired = Arc::new(AtomicBool::new(false));
                {
                    let mut state = store.lock();
                    if leg == "reading" {
                        state.threshold = 2;
                    } else {
                        state.bound = 1;
                    }
                    let entry = state.open.get_mut(&at).expect("the compartment is open");
                    let raised = Arc::clone(&due);
                    entry
                        .connection
                        .authorizer(Some(move |context: AuthContext<'_>| match context.action {
                            AuthAction::Pragma {
                                pragma_name,
                                pragma_value: Some(value),
                            } if pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                                && value.eq_ignore_ascii_case(mode) =>
                            {
                                raised.store(leg == "restore", Ordering::SeqCst);
                                Authorization::Deny
                            }
                            _ => Authorization::Allow,
                        }))
                        .expect("install the authorizer");
                    let interrupt = entry.connection.get_interrupt_handle();
                    let (pending, delivered) = (Arc::clone(&due), Arc::clone(&fired));
                    entry
                        .connection
                        .progress_handler(
                            1,
                            Some(move || {
                                if pending.swap(false, Ordering::SeqCst) {
                                    interrupt.interrupt();
                                    delivered.store(true, Ordering::SeqCst);
                                }
                                false
                            }),
                        )
                        .expect("install the progress handler");
                }
                let before = snapshot(&path);
                let denied = numbered(1, 1_000);
                let error = store
                    .put(at, &denied)
                    .expect_err("the denied statement fails its put");
                let kept = snapshot(&path);
                assert_eq!(
                    fired.load(Ordering::SeqCst),
                    leg == "restore",
                    "{leg}: the read of the busy timeout behind a denied pass meets the interrupt"
                );
                if leg != "reading" {
                    assert!(
                        kept == before,
                        "the denied pass at the bound writes nothing"
                    );
                } else {
                    assert!(
                        kept[0] == before[0]
                            && kept[1].as_ref().map(Vec::len) > before[1].as_ref().map(Vec::len),
                        "the denied reading copies no page into the file, and the log holds the put"
                    );
                }
                let (kind, stored) = if leg == "reading" {
                    (PortErrorKind::OutcomeUnknown, Some(denied.clone()))
                } else {
                    (PortErrorKind::Unavailable, None)
                };
                assert_eq!((error.kind(), error.detail()), (kind, DENIED), "{leg}");
                let fault = store.fault().expect("the failed statement quarantines");
                assert_eq!(
                    (fault.step, fault.class, fault.code),
                    ("copy the compartment's log", ErrorClass::Other, 23),
                    "{leg}"
                );
                assert_eq!(
                    store.get(at, &ContentHash::of(&denied)),
                    Ok(stored),
                    "{leg}: the payload stands behind a commit and is absent at the bound"
                );
                drop(store);
                assert!(
                    snapshot(&path) == kept,
                    "{leg}: the last close behind the failed statement keeps the file's and the log's bytes"
                );
                dir.finish();
            }
        }

        #[test]
        fn a_denied_read_of_the_busy_timeout_behind_a_whole_or_held_back_pass_quarantines() {
            const DENIED: &str = "copy the compartment's log failed: other error, code 23";
            for (leg, draw, kind) in [
                ("whole", 117, PortErrorKind::OutcomeUnknown),
                ("held", 118, PortErrorKind::Unavailable),
            ] {
                let at = compartment(draw);
                let (dir, root) = stored(&format!("a_denied_read_behind_a_{leg}_pass"), at, STORED);
                let path = root.join(crate::hex(at) + ".db");
                let store = open(&root);
                let first = numbered(0, 1_000);
                assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)), "{leg}");
                let reader = open_file(&path).expect("open the peer's reader");
                if leg == "held" {
                    reader
                        .execute_batch("BEGIN; SELECT count(*) FROM blob;")
                        .expect("hold a reader's snapshot");
                    let second = numbered(1, 1_000);
                    assert_eq!(store.put(at, &second), Ok(ContentHash::of(&second)));
                }
                let reads = Arc::new(AtomicUsize::new(0));
                {
                    let counted = Arc::clone(&reads);
                    let mut state = store.lock();
                    if leg == "held" {
                        state.bound = 1;
                    } else {
                        state.threshold = 2;
                    }
                    let entry = state.open.get_mut(&at).expect("the compartment is open");
                    if leg == "held" {
                        set_wait(entry, Duration::ZERO);
                    }
                    entry
                        .connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            if let AuthAction::Pragma { pragma_name, .. } = context.action
                                && pragma_name.eq_ignore_ascii_case("busy_timeout")
                                && counted.fetch_add(1, Ordering::SeqCst) == 1
                            {
                                return Authorization::Deny;
                            }
                            Authorization::Allow
                        }))
                        .expect("install the authorizer");
                }
                let last = numbered(2, 1_000);
                let error = store
                    .put(at, &last)
                    .expect_err("the denied read of the busy timeout fails its put");
                assert_eq!((error.kind(), error.detail()), (kind, DENIED), "{leg}");
                let fault = store.fault().expect("the denied read quarantines");
                assert_eq!(
                    (fault.step, fault.class, fault.code),
                    ("copy the compartment's log", ErrorClass::Other, 23),
                    "{leg}"
                );
                assert_eq!(
                    reads.load(Ordering::SeqCst),
                    2,
                    "{leg}: the pass reads the busy timeout ahead of its statement and behind the restore"
                );
                let third = open_file(&path).expect("open a third connection");
                let (busy, frames, mark) = reading(&third);
                let (copied, stored) = if leg == "held" {
                    (0, None)
                } else {
                    (frames, Some(last.clone()))
                };
                assert!(
                    busy == 0 && frames >= 2 && mark == copied,
                    "{leg}: the pass ahead of the denied read left the mark at {mark} of {frames} frames"
                );
                assert_eq!(
                    store.get(at, &ContentHash::of(&last)),
                    Ok(stored),
                    "{leg}: the payload stands behind a commit and is absent at the bound"
                );
                drop((store, third, reader));
                dir.finish();
            }
        }

        #[test]
        fn a_pass_that_reads_a_short_log_fails_its_put_with_the_io_error() {
            const SHORT: &str = "copy the compartment's log failed: I/O error, code 522";
            let at = compartment(105);
            let (dir, root) = stored("a_pass_that_reads_a_short_log", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let store = open(&root);
            let first = numbered(0, 1_000);
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            let cut = Arc::new(AtomicBool::new(false));
            {
                let (log, done) = (sidecar(&path, "-wal"), Arc::clone(&cut));
                let mut state = store.lock();
                state.threshold = 2;
                let entry = state.open.get_mut(&at).expect("the compartment is open");
                entry
                    .connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if let AuthAction::Pragma {
                            pragma_name,
                            pragma_value: Some(value),
                        } = context.action
                            && pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                            && value.eq_ignore_ascii_case("FULL")
                        {
                            let shortened = OpenOptions::new()
                                .write(true)
                                .open(&log)
                                .and_then(|file| file.set_len(32));
                            done.store(shortened.is_ok(), Ordering::SeqCst);
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            }
            let [unwritten, _] = snapshot(&path);
            let second = numbered(1, 1_000);
            let error = store
                .put(at, &second)
                .expect_err("the pass that reads a short log fails its put");
            assert!(
                cut.load(Ordering::SeqCst),
                "the full statement's compile cut the log to its header"
            );
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::OutcomeUnknown, SHORT)
            );
            let fault = store
                .fault()
                .expect("the failed pass quarantines the handle");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("copy the compartment's log", ErrorClass::Io, 522)
            );
            let kept = snapshot(&path);
            assert!(
                kept[0] == unwritten && kept[1].as_ref().map(Vec::len) == Some(32),
                "the failed pass writes no page of the file and leaves the log's header"
            );
            assert!(
                store.lock().open[&at]
                    .connection
                    .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE)
                    .expect("read the checkpoint on close"),
                "the connection of the failed pass closes with no checkpoint"
            );
            let later = numbered(2, 1_000);
            let refused = store
                .put(at, &later)
                .expect_err("the quarantined handle refuses the next put");
            assert_eq!(
                (refused.kind(), refused.detail()),
                (
                    PortErrorKind::Unavailable,
                    &*format!("the handle is quarantined by its first fault: {SHORT}")
                )
            );
            drop(store);
            assert!(
                snapshot(&path) == kept,
                "the last close behind the failed pass keeps the file's and the log's bytes"
            );
            dir.finish();
        }

        #[test]
        fn at_the_bound_a_pass_beside_a_reader_waits_the_busy_timeout_out() {
            const WAIT: Duration = Duration::from_millis(25);
            let at = compartment(106);
            let (dir, root) = stored("at_the_bound_a_pass_waits", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let store = open(&root);
            let first = numbered(0, 1_500);
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            let reader = open_file(&path).expect("open the peer's reader");
            reader
                .execute_batch("BEGIN; SELECT count(*) FROM blob;")
                .expect("hold a snapshot behind the first put");
            let second = numbered(1, 1_500);
            assert_eq!(store.put(at, &second), Ok(ContentHash::of(&second)));
            {
                let mut state = store.lock();
                state.bound = 1;
                set_wait(
                    state.open.get_mut(&at).expect("the compartment is open"),
                    WAIT,
                );
            }
            let third = numbered(2, 1_500);
            let before = snapshot(&path);
            let began = Instant::now();
            let error = store
                .put(at, &third)
                .expect_err("the reader holds the pass at the bound back");
            let waited = began.elapsed();
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, COPY_BUSY)
            );
            assert!(
                waited >= WAIT,
                "the pass at the bound waits the busy timeout of {WAIT:?} out: {waited:?}"
            );
            assert_eq!(
                store.fault(),
                None,
                "a pass that waited quarantines nothing"
            );
            assert!(
                snapshot(&path) == before,
                "the pass that waited leaves the file's and the log's bytes"
            );
            assert_eq!(
                store.lock().open[&at].wait,
                Some(WAIT),
                "the pass keeps the handle's wait, where the busy timeout read 25"
            );
            assert_eq!(
                busy_timeout(&store, at),
                0,
                "the busy timeout reads 0 behind the pass"
            );
            let held = held_briefly(&path);
            let start = Instant::now();
            let answer = store.lock().open[&at]
                .connection
                .execute_batch("BEGIN IMMEDIATE; ROLLBACK");
            let spent = start.elapsed();
            held.join().expect("the holder gives the lock back");
            assert_eq!(
                answer.map_err(|error| error.sqlite_error_code()),
                Err(Some(ErrorCode::DatabaseBusy)),
                "behind the pass the handle's wait of {WAIT:?} ends inside the peer's hold, so the statement that takes the write lock answers busy"
            );
            assert!(
                spent >= WAIT,
                "behind the pass the statement that takes the write lock waits at least the handle's wait of {WAIT:?} before it answers busy: {spent:?}; it runs on the handle's connection because a put at the bound runs its own pass, under the pass's own handler, ahead of the write"
            );
            reader
                .execute_batch("COMMIT")
                .expect("end the reader's snapshot");
            assert_eq!(store.put(at, &third), Ok(ContentHash::of(&third)));
            drop((store, reader));
            dir.finish();
        }

        #[test]
        fn at_the_bound_a_pass_beside_a_reader_at_the_logs_end_copies_every_frame_and_refuses() {
            let at = compartment(119);
            let (dir, root) = stored("at_the_bound_beside_a_reader_at_the_end", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let store = open(&root);
            let first = numbered(0, 1_500);
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            let reader = open_file(&path).expect("open the peer's reader");
            reader
                .execute_batch("BEGIN; SELECT count(*) FROM blob;")
                .expect("hold a snapshot at the log's end");
            {
                let mut state = store.lock();
                state.bound = 1;
                set_wait(
                    state.open.get_mut(&at).expect("the compartment is open"),
                    Duration::ZERO,
                );
            }
            let length = log_len(&path);
            let second = numbered(1, 1_500);
            let error = store
                .put(at, &second)
                .expect_err("the reader at the log's end holds the log's restart back");
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, COPY_BUSY)
            );
            assert_eq!(
                store.fault(),
                None,
                "a pass held back at the log's restart quarantines nothing"
            );
            let third = open_file(&path).expect("open a third connection");
            let (busy, frames, mark) = reading(&third);
            assert!(
                busy == 0 && frames >= 2 && mark == frames,
                "the pass beside a reader at the log's end copies every frame: {mark} of {frames}"
            );
            assert_eq!(
                log_len(&path),
                length,
                "the refused put leaves the log's length"
            );
            assert_eq!(
                store.get(at, &ContentHash::of(&second)),
                Ok(None),
                "the refused put writes no payload"
            );
            reader
                .execute_batch("COMMIT")
                .expect("end the reader's snapshot");
            assert_eq!(store.put(at, &second), Ok(ContentHash::of(&second)));
            drop((store, reader, third));
            dir.finish();
        }

        #[test]
        fn the_reading_starts_where_the_log_and_the_payload_reach_the_gate() {
            for (draw, len, whole) in [(107, 2 * 536 - 1, false), (108, 2 * 536, true)] {
                let at = compartment(draw);
                let (dir, root) = stored(&format!("the_reading_starts_at_{len}"), at, STORED);
                let path = root.join(crate::hex(at) + ".db");
                let store = open(&root);
                assert_eq!(
                    store.get(at, &ContentHash::of(STORED)),
                    Ok(Some(STORED.to_vec())),
                    "a get opens the compartment"
                );
                store.lock().threshold = 2;
                let counts = compiled(&store, at);
                assert_eq!(
                    log_len(&path),
                    0,
                    "{len}: the put starts beside an empty log"
                );
                let bytes = numbered(0, len);
                assert_eq!(store.put(at, &bytes), Ok(ContentHash::of(&bytes)), "{len}");
                assert_eq!(
                    counts.taken().0,
                    if whole { [1, 1, 0, 0] } else { [0; 4] },
                    "a put of {len} bytes compiles one reading and one full statement at the gate of 1,072 bytes, and no checkpoint statement under it"
                );
                let third = open_file(&path).expect("open a third connection");
                let (busy, frames, mark) = reading(&third);
                assert!(
                    busy == 0 && frames >= 2,
                    "{len}: the put leaves the threshold's 2 frames in the log: {frames}"
                );
                assert_eq!(
                    mark,
                    if whole { frames } else { 0 },
                    "a put of {len} bytes beside an empty log and a threshold of 2 frames"
                );
                drop((store, third));
                dir.finish();
            }
        }

        #[test]
        fn beside_a_log_that_holds_frames_the_reading_starts_where_the_sum_reaches_the_gate() {
            for (draw, short) in [(120, 1), (121, 0)] {
                let at = compartment(draw);
                let (dir, root) = stored(
                    &format!("the_reading_starts_beside_frames_{short}"),
                    at,
                    STORED,
                );
                let path = root.join(crate::hex(at) + ".db");
                let store = open(&root);
                let first = numbered(0, 1_000);
                assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
                let length = log_len(&path);
                let threshold = length / 536 + 2;
                let gate = threshold * 536;
                let len = gate - length - short;
                assert!(
                    0 < length && length < gate && 0 < len && len < gate,
                    "the log's {length} bytes and the payload's {len} each stand under the gate of {gate} bytes"
                );
                store.lock().threshold = threshold;
                let counts = compiled(&store, at);
                let bytes = numbered(
                    1,
                    usize::try_from(len).expect("a payload's length fits usize"),
                );
                assert_eq!(store.put(at, &bytes), Ok(ContentHash::of(&bytes)));
                assert_eq!(
                    counts.taken().0[0],
                    usize::from(short == 0),
                    "a log of {length} bytes and a payload of {len} compile one reading at their sum of {gate} bytes, and none under it"
                );
                drop(store);
                dir.finish();
            }
        }

        #[test]
        fn under_nosync_the_lazy_open_runs_no_automatic_checkpoint_and_the_passes_run() {
            let at = compartment(123);
            let dir = fresh("under_nosync_the_lazy_open");
            let root = dir.join("root");
            made_store(&dir, &root, &[at]);
            let made = created(&dir, &root, Durability::NoSync);
            assert_eq!(made.put(at, STORED), Ok(ContentHash::of(STORED)));
            drop(made);
            let path = root.join(crate::hex(at) + ".db");
            repaged(&path, 1024);
            let store = open(&root);
            let put = |n: usize| {
                let bytes = numbered(n, 260 << 10);
                assert_eq!(
                    store.put(at, &bytes),
                    Ok(ContentHash::of(&bytes)),
                    "put {n}"
                );
            };
            put(0);
            assert_eq!(
                (store.durability(), pragma(&store, at, "synchronous")),
                (Durability::NoSync, 1),
                "the lazy open's connection runs at the level of NoSync"
            );
            assert_eq!(
                pragma(&store, at, "wal_autocheckpoint"),
                0,
                "under NoSync the lazy open turns the automatic checkpoint off"
            );
            let counts = compiled(&store, at);
            let third = open_file(&path).expect("open a third connection");
            let mut n = 1;
            loop {
                assert!(n < 8, "five puts of 260 KiB reach 1,000 frames");
                put(n);
                n += 1;
                let (busy, frames, mark) = reading(&third);
                let ([_, full, ..], _) = counts.taken();
                if frames >= 1_000 {
                    assert_eq!(
                        (full, busy, mark),
                        (1, 0, frames),
                        "under NoSync the put that leaves {frames} frames runs one full pass, and it is whole"
                    );
                    break;
                }
                assert_eq!(
                    (full, mark),
                    (0, 0),
                    "under NoSync a log of {frames} frames stands uncopied"
                );
            }
            let length = log_len(&path);
            store.lock().bound = length;
            put(n);
            assert_eq!(
                counts.taken().0[2],
                1,
                "under NoSync the put beside a log at the bound runs one truncating pass"
            );
            assert!(
                log_len(&path) < length,
                "under NoSync the truncating pass leaves a log shorter than the bound of {length} bytes"
            );
            drop((store, third));
            dir.finish();
        }

        const LARGE: usize = 260 << 10;
        const MARGIN: i64 = 600;

        fn admits(
            store: &FsBlobStore,
            at: CompartmentId,
            durability: Durability,
            page: i64,
            automatic: i64,
            count: u64,
        ) {
            let payload = numbered(0, 3_000);
            let hash = ContentHash::of(&payload);
            assert_eq!(store.put(at, &payload), Ok(hash), "{page}");
            assert_eq!(store.get(at, &hash), Ok(Some(payload.clone())), "{page}");
            let level = match durability {
                Durability::Full => 2,
                Durability::NoSync => 1,
            };
            assert_eq!(store.durability(), durability, "{page}");
            assert_eq!(
                [
                    pragma(store, at, "page_size"),
                    pragma(store, at, "synchronous"),
                    pragma(store, at, "wal_autocheckpoint"),
                ],
                [page, level, automatic],
                "the file keeps its pages, and the connection its level and threshold"
            );
            let state = store.lock();
            assert_eq!(
                state.open[&at].pass_at(state.threshold),
                count,
                "a pass at 1,024,000 bytes of {page}-byte pages"
            );
        }

        fn crosses(store: &FsBlobStore, at: CompartmentId, page: i64, count: u64) {
            let durability = store.durability();
            let counts = compiled(store, at);
            let third = open_file(&store.path(at)).expect("open a third connection");
            let count = i64::try_from(count).expect("a count fits i64");
            let mut log = reading(&third).1;
            for n in 1.. {
                assert!(n < 1_000, "puts reach {count} frames of {page} bytes");
                let small = count - log <= MARGIN;
                let bytes = numbered(n, if small { 100 } else { LARGE });
                assert_eq!(store.put(at, &bytes), Ok(ContentHash::of(&bytes)), "{page}");
                let (busy, frames, mark) = reading(&third);
                let ([_, full, ..], _) = counts.taken();
                if frames >= count {
                    assert!(
                        small,
                        "the put that first reaches {count} frames of {page} bytes is one of 100 bytes"
                    );
                    assert_eq!(
                        (full, busy, mark),
                        (1, 0, frames),
                        "{durability:?}: the put that leaves {frames} frames of {page} bytes runs one full pass, and it is whole"
                    );
                    return;
                }
                assert_eq!(
                    (full, mark),
                    (0, 0),
                    "{durability:?}: a log of {frames} frames of {page} bytes stands uncopied"
                );
                log = frames;
            }
        }

        #[test]
        fn a_file_keeps_its_page_size_and_counts_its_threshold_in_its_pages() {
            // On a new handle, the first admission counts the 1,024,000-byte threshold in the file's own pages.
            for (draw, page, count) in [(124, 512, 2_000), (125, 1024, 1_000), (126, 4096, 250)] {
                let at = compartment(draw);
                let dir = fresh(&format!("a_file_keeps_its_page_size_{draw}"));
                let root = dir.join("root");
                made_store(&dir, &root, &[at]);
                drop(created(&dir, &root, Durability::Full));
                let path = root.join(crate::hex(at) + ".db");
                if page != 512 {
                    plain_file(&path, at, page)
                        .close()
                        .expect("close the plain connection");
                    owner_only_files(&path);
                }
                let store = open(&root);
                admits(&store, at, Durability::Full, page, 0, count);
                crosses(&store, at, page, count);
                drop(store);
                dir.finish();
            }
            let full = [
                (compartment(124), 512, 2_000, None),
                (compartment(125), 1024, 1_000, None),
                (compartment(126), 4096, 250, None),
                (compartment(128), 4096, 250, Some(1_000)),
            ];
            let dir = fresh("a_file_keeps_its_page_size");
            let root = dir.join("root");
            made_store(&dir, &root, &full.map(|(at, ..)| at));
            drop(created(&dir, &root, Durability::Full));
            for (at, page, ..) in full {
                if page != 512 {
                    let path = root.join(crate::hex(at) + ".db");
                    plain_file(&path, at, page)
                        .close()
                        .expect("close the plain connection");
                    owner_only_files(&path);
                }
            }
            let store = open(&root);
            for (at, page, count, caller) in full {
                if caller.is_some() {
                    let connection =
                        open_file(&store.path(at)).expect("open the caller's connection");
                    store
                        .adopt(at, connection)
                        .expect("adopt the caller's connection");
                }
                admits(
                    &store,
                    at,
                    Durability::Full,
                    page,
                    caller.unwrap_or(0),
                    count,
                );
            }
            for (at, page, count, _) in full {
                crosses(&store, at, page, count);
            }
            drop(store);
            let (built, ..) = full[0];
            let store = open(&root);
            let caller = open_file(&store.path(built)).expect("open the caller's connection");
            let untouched: i64 = caller
                .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get(0))
                .expect("read the caller's threshold");
            store
                .adopt(built, caller)
                .expect("adopt the caller's connection");
            assert_eq!(
                [
                    untouched,
                    pragma(&store, built, "wal_autocheckpoint"),
                    pragma(&store, built, "page_size"),
                ],
                [1_000, 1_000, 512],
                "adopt keeps the caller's default threshold on a file the store built"
            );
            {
                let state = store.lock();
                assert_eq!(state.open[&built].pass_at(state.threshold), 2_000);
            }
            drop(store);
            dir.finish();
            let at = compartment(127);
            let dir = fresh("a_file_keeps_its_page_size_under_nosync");
            let root = dir.join("root");
            made_store(&dir, &root, &[at]);
            drop(created(&dir, &root, Durability::NoSync));
            let store = open(&root);
            admits(&store, at, Durability::NoSync, 512, 0, 2_000);
            crosses(&store, at, 512, 2_000);
            let path = store.path(at);
            let length = log_len(&path);
            store.lock().bound = length;
            let counts = compiled(&store, at);
            let bytes = numbered(1_000, 100);
            assert_eq!(store.put(at, &bytes), Ok(ContentHash::of(&bytes)));
            assert_eq!(
                counts.taken().0[2],
                1,
                "under NoSync the put beside a log at the bound runs one truncating pass"
            );
            assert!(
                log_len(&path) < length,
                "under NoSync the truncating pass leaves a log shorter than the bound of {length} bytes"
            );
            drop(store);
            dir.finish();
        }

        #[test]
        fn the_count_is_1_024_000_bytes_of_the_files_pages_rounded_down() {
            use crate::write::{SMALLEST_FRAME, THRESHOLD, pass_at};
            for (page, count) in [
                (512, 2_000),
                (1_024, 1_000),
                (2_048, 500),
                (4_096, 250),
                (8_192, 125),
                (16_384, 62),
                (32_768, 31),
                (65_536, 15),
            ] {
                assert_eq!(pass_at(THRESHOLD, page), count, "{page}");
                let entry = crate::Compartment {
                    slices: None,
                    named: None,
                    durability: Durability::Full,
                    path: std::path::PathBuf::new(),
                    connection: Connection::open_in_memory().expect("open a connection"),
                    synced: false,
                    used: false,
                    catching_up: false,
                    page,
                    close: None,
                    wait: None,
                    share: None,
                };
                assert_eq!(entry.pass_at(crate::write::THRESHOLD), count, "{page}");
                assert!(
                    32 + count * (page + 24) > THRESHOLD * SMALLEST_FRAME,
                    "a log of {count} frames of {page} bytes is longer than the byte gate"
                );
                assert!(
                    32 + count * (page + 24) > crate::write::THRESHOLD * 536,
                    "a log of {count} frames of {page} bytes is longer than the byte gate"
                );
            }
        }

        #[test]
        fn a_pass_runs_at_a_reading_of_exactly_the_thresholds_frames() {
            let (large, small) = (numbered(0, 4_000), numbered(1, 1_000));
            let mut counted = None;
            for (leg, draw) in [("measure", 109), ("at", 110), ("under", 111)] {
                let at = compartment(draw);
                let (dir, root) = stored(&format!("a_pass_runs_{leg}_the_threshold"), at, STORED);
                let path = root.join(crate::hex(at) + ".db");
                repaged(&path, 1024);
                let store = open(&root);
                assert_eq!(store.put(at, &large), Ok(ContentHash::of(&large)), "{leg}");
                if let Some(frames) = counted {
                    let threshold = if leg == "at" { frames } else { frames + 1 };
                    assert!(
                        log_len(&path) + 1_000 >= threshold * 536,
                        "{leg}: the second put reaches the reading's gate of 536 bytes a frame"
                    );
                    store.lock().threshold = threshold;
                }
                assert_eq!(store.put(at, &small), Ok(ContentHash::of(&small)), "{leg}");
                let third = open_file(&path).expect("open a third connection");
                let (busy, frames, mark) = reading(&third);
                let frames = u64::try_from(frames).expect("a frame count fits u64");
                let same = *counted.get_or_insert(frames);
                assert_eq!(
                    (busy, frames),
                    (0, same),
                    "{leg}: the same two puts leave the same frames in each log"
                );
                let whole = if leg == "at" { frames } else { 0 };
                assert_eq!(
                    u64::try_from(mark).expect("a mark fits u64"),
                    whole,
                    "{leg}: a reading of {frames} frames beside the handle's threshold"
                );
                drop((store, third));
                dir.finish();
            }
        }

        #[test]
        fn a_reading_whose_mark_stands_at_the_frame_count_runs_no_pass() {
            for (leg, draw, owed) in [("copied", 115, 0), ("owed", 116, 1)] {
                let at = compartment(draw);
                let (dir, root) = stored(&format!("a_reading_whose_frames_are_{leg}"), at, STORED);
                let path = root.join(crate::hex(at) + ".db");
                let store = open(&root);
                let first = numbered(0, 1_000);
                assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)), "{leg}");
                let peer = open_file(&path).expect("open the peer's connection");
                let passes = Arc::new(AtomicUsize::new(0));
                let (rows, row) = mpsc::channel::<rusqlite::Result<(i64, i64, i64)>>();
                {
                    let counted = Arc::clone(&passes);
                    let mut state = store.lock();
                    state.threshold = 2;
                    let entry = state.open.get_mut(&at).expect("the compartment is open");
                    entry
                        .connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            if let AuthAction::Pragma {
                                pragma_name,
                                pragma_value: Some(value),
                            } = context.action
                                && pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                            {
                                if value.eq_ignore_ascii_case("FULL") {
                                    counted.fetch_add(1, Ordering::SeqCst);
                                } else if leg == "copied" && value.eq_ignore_ascii_case("NOOP") {
                                    let copy = peer.query_row(
                                        "PRAGMA main.wal_checkpoint(FULL)",
                                        [],
                                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                                    );
                                    let _ = rows.send(copy);
                                }
                            }
                            Authorization::Allow
                        }))
                        .expect("install the authorizer");
                }
                let second = numbered(1, 1_000);
                assert_eq!(
                    store.put(at, &second),
                    Ok(ContentHash::of(&second)),
                    "{leg}"
                );
                let third = open_file(&path).expect("open a third connection");
                let (busy, frames, mark) = reading(&third);
                assert!(
                    busy == 0 && frames >= 2 && mark == frames,
                    "{leg}: the mark stands at the end of a log of the threshold's 2 frames: {frames}, {mark}"
                );
                if leg == "copied" {
                    assert_eq!(
                        row.try_recv(),
                        Ok(Ok((0, frames, frames))),
                        "the peer's checkpoint copies every frame ahead of the handle's reading"
                    );
                }
                assert!(
                    row.try_recv().is_err(),
                    "{leg}: the peer's checkpoint runs at the handle's one reading alone"
                );
                assert_eq!(
                    passes.load(Ordering::SeqCst),
                    owed,
                    "{leg}: the handle runs a pass for more frames than the mark alone"
                );
                assert_eq!(store.fault(), None, "{leg}");
                drop((store, third));
                dir.finish();
            }
        }

        #[test]
        fn behind_a_commit_a_pass_beside_a_peers_checkpoint_runs_its_statement_once() {
            let at = compartment(112);
            let (dir, root) = stored("behind_a_commit_beside_a_peers_checkpoint", at, STORED);
            let path = root.join(crate::hex(at) + ".db");
            let store = open(&root);
            let first = numbered(0, 1_000);
            assert_eq!(store.put(at, &first), Ok(ContentHash::of(&first)));
            let (start, started) = mpsc::channel::<()>();
            let (waits, waiting) = mpsc::channel::<()>();
            let (release, released) = mpsc::channel::<()>();
            let runs = Arc::new(AtomicUsize::new(0));
            let armed = Arc::new(AtomicBool::new(false));
            let steps = Arc::new(Stepped::default());
            {
                let (counted, due) = (Arc::clone(&runs), Arc::clone(&armed));
                let seen = Arc::clone(&steps);
                let mut state = store.lock();
                state.threshold = 2;
                let entry = state.open.get_mut(&at).expect("the compartment is open");
                steps.watch(&mut entry.connection);
                entry
                    .connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        let full = match context.action {
                            AuthAction::Insert { .. } if due.swap(false, Ordering::SeqCst) => {
                                let _ = start.send(());
                                let _ = waiting.recv();
                                false
                            }
                            AuthAction::Pragma {
                                pragma_name,
                                pragma_value: Some(value),
                            } if pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                                && value.eq_ignore_ascii_case("FULL") =>
                            {
                                counted.fetch_add(1, Ordering::SeqCst);
                                true
                            }
                            _ => false,
                        };
                        seen.compiled(full);
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            }
            let mut peer = open_file(&path).expect("open the peer's connection");
            let checkpointing = thread::spawn(move || {
                started.recv().ok()?;
                peer.busy_handler(Some(move |_| {
                    let _ = waits.send(());
                    let _ = released.recv();
                    false
                }))
                .ok()?;
                peer.query_row("PRAGMA wal_checkpoint(FULL)", [], |row| {
                    row.get::<_, i64>(0)
                })
                .ok()
            });
            armed.store(true, Ordering::SeqCst);
            let second = numbered(1, 1_000);
            let answer = store.put(at, &second);
            let (ran, fault) = (runs.load(Ordering::SeqCst), store.fault());
            let stepped = steps.ran();
            let _ = release.send(());
            let peer_busy = checkpointing.join().expect("the peer's thread ends");
            assert_eq!(
                peer_busy,
                Some(1),
                "the peer's checkpoint held its lock at the handle's write and ended busy"
            );
            assert_eq!(
                answer,
                Ok(ContentHash::of(&second)),
                "a pass held back at a peer's checkpoint answers the put's commit"
            );
            assert_eq!(
                ran, 1,
                "a pass that is not patient runs its statement once beside a peer's checkpoint"
            );
            assert_eq!(
                stepped, 1,
                "the full statement that the pass compiled beside a peer's checkpoint ran"
            );
            assert_eq!(
                fault, None,
                "a pass held back at a peer's checkpoint quarantines nothing"
            );
            assert_eq!(
                store.lock().open[&at].wait,
                Some(Duration::from_millis(5_000)),
                "the pass keeps the handle's wait, where the busy timeout read 5000"
            );
            assert_eq!(
                busy_timeout(&store, at),
                0,
                "the busy timeout reads 0 behind the pass"
            );
            let held = held_briefly(&path);
            let waited = numbered(3, 1_000);
            assert_eq!(
                store.put(at, &waited),
                Ok(ContentHash::of(&waited)),
                "behind the pass the handle's wait of 5,000 ms outlasts the peer's hold, so the put waits for the write lock and succeeds"
            );
            held.join().expect("the holder gives the lock back");
            let last = numbered(2, 1_000);
            assert_eq!(store.put(at, &last), Ok(ContentHash::of(&last)));
            let third = open_file(&path).expect("open a third connection");
            let (busy, frames, mark) = reading(&third);
            assert_eq!(
                (busy, mark),
                (0, frames),
                "behind the peer's checkpoint the next put's pass is whole"
            );
            drop((store, third));
            dir.finish();
        }

        #[test]
        fn a_step_that_a_shared_cache_locks_releases_the_cached_pages() {
            const LOCKED: &str = "empty the compartment's log failed: busy error, code 6";
            let peer = peer("a_step_that_a_shared_cache_locks", 114, Durability::Full);
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
            let store = open(&peer.root);
            let mut connection = Connection::open_with_flags(&peer.path, flags)
                .expect("open the handle's connection");
            no_wait(&mut connection);
            store
                .adopt(peer.at, connection)
                .expect("adopt the connection");
            let hash = ContentHash::of(B);
            assert_eq!(
                warm(&store, peer.at, &hash),
                B,
                "a read through the handle's connection warms the cache"
            );
            let name = sidecar(&peer.path, "-wal");
            let bytes = saved(&name);
            let at = bytes
                .get(peer.cut..)
                .expect("the log reaches the cut")
                .windows(B.len())
                .position(|window| window == B)
                .expect("B's frame holds B")
                + peer.cut;
            let log = OpenOptions::new()
                .write(true)
                .open(&name)
                .expect("open the log");
            let changed = summed(&bytes, at, B.len());
            log.write_all_at(&changed, u64::try_from(at).expect("an offset fits u64"))
                .expect("change B's bytes in its frame");
            assert_eq!(
                warm(&store, peer.at, &hash),
                B,
                "the cache answers B beside the changed frame"
            );
            let sibling = Connection::open_with_flags(&peer.path, flags)
                .expect("open a sibling on the cache");
            sibling
                .execute_batch("BEGIN; SELECT count(*) FROM meta;")
                .expect("the sibling reads on the shared cache");
            let error = store
                .put(peer.at, B)
                .expect_err("the sibling's transaction locks the step");
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, LOCKED)
            );
            assert_eq!(store.fault(), None, "a locked step quarantines nothing");
            assert_eq!(
                warm(&store, peer.at, &hash),
                changed,
                "a locked step releases the cached pages"
            );
            sibling
                .execute_batch("COMMIT")
                .expect("the sibling ends its read");
            drop((log, store, sibling, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn a_pass_that_a_shared_cache_locks_behind_the_second_write_releases_the_cached_pages() {
            const LOCKED: &str = "empty the compartment's log failed: busy error, code 6";
            let peer = peer("a_pass_that_a_shared_cache_locks", 151, Durability::Full);
            let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
            let store = open(&peer.root);
            let mut connection = Connection::open_with_flags(&peer.path, flags)
                .expect("open the handle's connection");
            no_wait(&mut connection);
            let sibling = Connection::open_with_flags(&peer.path, flags)
                .expect("open a sibling on the cache");
            let sibling = Arc::new(Mutex::new(sibling));
            let armed = Arc::new(AtomicBool::new(false));
            let (reader, due) = (Arc::clone(&sibling), Arc::clone(&armed));
            connection
                .rollback_hook(Some(move || {
                    if due.swap(false, Ordering::SeqCst) {
                        let reader = reader.lock().expect("take the sibling");
                        drop(reader.execute_batch("BEGIN; SELECT count(*) FROM meta;"));
                    }
                }))
                .expect("install the rollback hook");
            store
                .adopt(peer.at, connection)
                .expect("adopt the connection");
            let hash = ContentHash::of(B);
            assert_eq!(
                warm(&store, peer.at, &hash),
                B,
                "a read through the handle's connection warms the cache"
            );
            let name = sidecar(&peer.path, "-wal");
            let bytes = saved(&name);
            let at = bytes
                .get(peer.cut..)
                .expect("the log reaches the cut")
                .windows(B.len())
                .position(|window| window == B)
                .expect("B's frame holds B")
                + peer.cut;
            let log = OpenOptions::new()
                .write(true)
                .open(&name)
                .expect("open the log");
            let payload = summed(&bytes, at, B.len());
            log.write_all_at(&payload, u64::try_from(at).expect("an offset fits u64"))
                .expect("change B's bytes in its frame");
            let changed = saved(&name);
            assert_eq!(
                warm(&store, peer.at, &hash),
                B,
                "the cache answers B beside the changed frame"
            );
            armed.store(true, Ordering::SeqCst);
            let error = store
                .put(peer.at, B)
                .expect_err("the sibling's transaction locks the pass");
            assert!(
                !armed.load(Ordering::SeqCst),
                "the second write's ROLLBACK ran the hook"
            );
            assert!(
                !sibling.lock().expect("take the sibling").is_autocommit(),
                "the sibling reads inside its transaction from the second write's ROLLBACK on"
            );
            assert_eq!(
                (error.kind(), error.detail()),
                (PortErrorKind::Unavailable, LOCKED),
                "the pass answers the shared cache's lock as busy"
            );
            assert_eq!(store.fault(), None, "a locked pass quarantines nothing");
            assert_eq!(saved(&name), changed, "the locked pass copies no frame");
            assert_eq!(
                warm(&store, peer.at, &hash),
                payload,
                "a locked pass releases the cached pages"
            );
            sibling
                .lock()
                .expect("take the sibling")
                .execute_batch("COMMIT")
                .expect("the sibling ends its read");
            drop((log, store, sibling, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn the_first_use_writes_the_log_again_ahead_of_its_pass() {
            let peer = peer("the_first_use_writes_the_log_again", 130, Durability::Full);
            let log = sidecar(&peer.path, "-wal");
            let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            File::open(&log)
                .and_then(|file| file.set_modified(past))
                .expect("set the log's modification time to a fixed instant");
            let record = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&record);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        let moved = || match fs::metadata(&log).and_then(|found| found.modified()) {
                            Ok(at) => (at != past).to_string(),
                            Err(error) => format!("unread: {error}"),
                        };
                        let entry = match context.action {
                            AuthAction::Pragma {
                                pragma_name,
                                pragma_value,
                            } if pragma_name.eq_ignore_ascii_case("wal_checkpoint") => {
                                Some(format!("{} {}", pragma_value.unwrap_or_default(), moved()))
                            }
                            AuthAction::Transaction { operation } => {
                                Some(format!("{operation:?} {}", moved()))
                            }
                            _ => None,
                        };
                        seen.lock().expect("lock the record").extend(entry);
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            record.lock().expect("lock the record").clear();
            assert_eq!(
                store.put(peer.at, B),
                Ok(ContentHash::of(B)),
                "a repeat of the peer's second payload"
            );
            assert_eq!(
                *record.lock().expect("lock the record"),
                ["Begin false", "Rollback true", "TRUNCATE true"],
                "the first use writes the log under the write lock, and then runs its pass"
            );
            assert_eq!(log_len(&peer.path), 0, "the log holds no byte");
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn a_handle_admitted_beside_a_log_closes_with_no_checkpoint_until_its_first_use_is_done() {
            let peer = peer(
                "a_handle_admitted_beside_a_log_closes",
                131,
                Durability::Full,
            );
            peer.connection
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the peer's close checkpoint");
            drop(peer.connection);
            let before = snapshot(&peer.path);
            assert!(
                before[1].as_ref().is_some_and(|log| !log.is_empty()),
                "the log holds bytes and no connection is on the file"
            );
            let idle = open(&peer.root);
            let connection = open_file(&peer.path).expect("open the idle handle's connection");
            idle.adopt(peer.at, connection)
                .expect("adopt the connection");
            drop(idle);
            assert!(
                snapshot(&peer.path) == before,
                "a handle that adopts and makes no call closes with the file's and the log's bytes as they were"
            );
            let writer = open(&peer.root);
            assert_eq!(writer.put(peer.at, B), Ok(ContentHash::of(B)));
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            drop(writer);
            assert!(
                fs::symlink_metadata(sidecar(&peer.path, "-wal"))
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound),
                "behind its first use the handle's close runs the engine's checkpoint, which removes the log"
            );
            peer.dir.finish();
        }

        #[test]
        fn a_lazily_opened_handle_whose_first_use_stays_owed_closes_with_no_checkpoint() {
            let peer = peer(
                "a_lazily_opened_handle_whose_first_use_stays_owed",
                1320,
                Durability::Full,
            );
            peer.connection
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the peer's close checkpoint");
            drop(peer.connection);
            let before = snapshot(&peer.path);
            assert!(
                before[1].as_ref().is_some_and(|log| !log.is_empty()),
                "the log holds bytes and no connection is on the file"
            );
            let denied: crate::root::OpenDir<'_> =
                &|_: &Path| Err(std::io::Error::from_raw_os_error(13));
            let lazy = FsBlobStore::enter(&peer.root, denied).expect("open with no kept root");
            assert_eq!(
                lazy.get(peer.at, &ContentHash::of(A)),
                Ok(Some(A.to_vec())),
                "a handle that kept no root handle opens the file at its first get and runs no block"
            );
            assert_eq!(
                (marks(&lazy, peer.at), settings(&lazy, peer.at).1),
                ((false, false), true),
                "the first use stays owed, and the lazy open holds its close checkpoint"
            );
            assert!(
                snapshot(&peer.path) == before,
                "the get copies nothing and leaves the log's bytes"
            );
            drop(lazy);
            assert!(
                snapshot(&peer.path) == before,
                "the lazily opened handle's close copies nothing"
            );
            peer.dir.finish();
        }

        #[test]
        fn a_first_use_beside_a_log_that_a_peer_emptied_gives_the_close_setting_back() {
            let peer = peer(
                "a_first_use_beside_a_log_that_a_peer_emptied",
                149,
                Durability::Full,
            );
            let store = open(&peer.root);
            let connection = open_file(&peer.path).expect("open the handle's connection");
            store
                .adopt(peer.at, connection)
                .expect("adopt the connection");
            assert_eq!(warm(&store, peer.at, &ContentHash::of(A)), A);
            assert!(
                settings(&store, peer.at).1,
                "admitted beside a log that holds bytes, the connection holds its close checkpoint"
            );
            assert_eq!(
                peer.connection
                    .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .expect("run the peer's truncating checkpoint"),
                (0, 0, 0)
            );
            assert_eq!(
                log_len(&peer.path),
                0,
                "the peer emptied the log ahead of the first use"
            );
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
            assert!(
                !settings(&store, peer.at).1,
                "behind its first use the connection takes its close setting"
            );
            drop(peer.connection);
            drop(store);
            assert!(
                fs::symlink_metadata(sidecar(&peer.path, "-wal"))
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound),
                "behind its first use the handle's close runs the engine's checkpoint, which removes the log"
            );
            peer.dir.finish();
        }

        #[test]
        fn a_peers_truncation_ahead_of_the_write_lock_leaves_the_first_use_whole() {
            let peer = peer(
                "a_peers_truncation_ahead_of_the_write_lock",
                132,
                Durability::Full,
            );
            let truncating = open_file(&peer.path).expect("open the truncating peer");
            let armed = Arc::new(AtomicBool::new(false));
            let answered = Arc::new(Mutex::new(None));
            let (due, seen) = (Arc::clone(&armed), Arc::clone(&answered));
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if matches!(context.action, AuthAction::Transaction { .. })
                            && due.swap(false, Ordering::SeqCst)
                        {
                            let truncated: (i64, i64, i64) = truncating
                                .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                                })
                                .expect("run the peer's truncating checkpoint");
                            *seen.lock().expect("lock the answer") = Some(truncated);
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            armed.store(true, Ordering::SeqCst);
            assert_eq!(
                store.put(peer.at, B),
                Ok(ContentHash::of(B)),
                "behind the reading the first use meets a log that a peer emptied"
            );
            assert_eq!(
                *answered.lock().expect("lock the answer"),
                Some((0, 0, 0)),
                "at the first use's BEGIN the peer's checkpoint copied every frame and truncated the log"
            );
            assert_eq!(store.fault(), None, "the first use quarantines nothing");
            assert_eq!(log_len(&peer.path), 0, "the log holds no byte");
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn beside_a_log_past_one_piece_the_first_use_writes_every_byte_back() {
            use super::super::{PEER, peer_path};
            if let Some(root) = peer_path() {
                let store = open(&root);
                let result = store.put(compartment(133), B);
                assert_eq!(
                    store.fault().map(|f| (f.step, f.class, f.code)),
                    Some(("sync the compartment's log", ErrorClass::Io, 27)),
                    "the limited put fails with EFBIG, errno 27 on Linux, at the log's sync"
                );
                assert_eq!(
                    result.expect_err("the limited put fails").kind(),
                    PortErrorKind::Unavailable
                );
                return;
            }
            let peer = peer("beside_a_log_past_one_piece", 133, Durability::Full);
            peer.connection
                .pragma_update(None, "wal_autocheckpoint", 0)
                .expect("turn the peer's automatic checkpoint off");
            let large: Vec<Vec<u8>> = (0..3).map(|n| numbered(n, 400 << 10)).collect();
            for payload in &large {
                insert(&peer.connection, payload);
            }
            let log = log_len(&peer.path);
            assert!(log > 1 << 20, "the log runs past one piece of 1 MiB");
            written();
            let marks = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&marks);
            let calls = Arc::new(Mutex::new(Vec::new()));
            let called = Arc::clone(&calls);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if matches!(context.action, AuthAction::Transaction { .. }) {
                            seen.lock().expect("lock the marks").push(written());
                            called
                                .lock()
                                .expect("lock the calls")
                                .push(io_count("syscw: "));
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            marks.lock().expect("lock the marks").clear();
            calls.lock().expect("lock the calls").clear();
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
            let end = written();
            let marks = marks.lock().expect("lock the marks").clone();
            assert_eq!(
                marks
                    .get(1)
                    .zip(marks.first())
                    .map(|(end, start)| end - start),
                Some(log),
                "between BEGIN and ROLLBACK the thread writes as many bytes as the log holds: {marks:?}"
            );
            let checkpoint_bytes = end - marks[1];
            let calls = calls.lock().expect("lock the calls").clone();
            let pieces = calls
                .get(1)
                .zip(calls.first())
                .map(|(end, start)| end - start);
            assert!(
                pieces.is_some_and(|count| count >= log.div_ceil(1 << 20)),
                "between BEGIN and ROLLBACK the thread makes {pieces:?} write calls for {log} bytes"
            );
            assert_eq!(store.fault(), None);
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            drop((store, peer.connection));
            let reader = open(&peer.root);
            for payload in [A.to_vec(), B.to_vec()].into_iter().chain(large) {
                assert_eq!(
                    reader.get(peer.at, &ContentHash::of(&payload)),
                    Ok(Some(payload.clone())),
                    "the file holds every payload of the log"
                );
            }
            drop(reader);
            peer.dir.finish();

            let lazy = super::peer("beside_a_log_past_one_piece_lazily", 133, Durability::Full);
            lazy.connection
                .pragma_update(None, "wal_autocheckpoint", 0)
                .expect("turn the peer's automatic checkpoint off");
            let large: Vec<Vec<u8>> = (0..3).map(|n| numbered(n, 400 << 10)).collect();
            for payload in &large {
                insert(&lazy.connection, payload);
            }
            let log = log_len(&lazy.path);
            assert!(
                log > 1 << 20,
                "the log runs past one piece of 1 MiB ahead of the lazy open's first use"
            );
            let store = open(&lazy.root);
            let start = written();
            assert_eq!(store.put(lazy.at, B), Ok(ContentHash::of(B)));
            let wrote = written() - start;
            assert_eq!(store.fault(), None);
            assert_eq!(
                log_len(&lazy.path),
                0,
                "the first use of the lazy open empties the log"
            );
            assert_eq!(
                wrote,
                log + checkpoint_bytes,
                "the lazy put rewrites the whole log and checkpoints the same pages as the adopted put"
            );
            drop((store, lazy.connection));
            let reader = open(&lazy.root);
            for payload in [A.to_vec(), B.to_vec()].into_iter().chain(large) {
                assert_eq!(
                    reader.get(lazy.at, &ContentHash::of(&payload)),
                    Ok(Some(payload.clone())),
                    "the file holds every payload of the log behind the lazy open"
                );
            }
            drop(reader);
            let writer = open_file(&lazy.path).expect("open the peer for the limited put");
            writer
                .pragma_update(None, "wal_autocheckpoint", 0)
                .expect("turn the writer's automatic checkpoint off");
            insert(&writer, &numbered(3, 2400 << 10));
            let limited = log_len(&lazy.path);
            assert!(
                limited > 2 << 20,
                "the log holds {limited} bytes and must pass 2 MiB, the limit of `ulimit -f 2048` where sh \
                 counts 1,024-byte blocks (1 MiB where it counts 512-byte blocks)"
            );
            let mut tagged = std::ffi::OsString::from(PEER);
            tagged.push(&lazy.root);
            // Ignoring SIGXFSZ lets the child observe EFBIG when it writes at the file size limit.
            let child = std::process::Command::new("sh")
                .args(["-c", "trap '' XFSZ && ulimit -f 2048 && exec \"$0\" \"$@\""])
                .arg(std::env::current_exe().expect("the test binary"))
                .args([
                    "--exact",
                    "tests::first_use::passes::beside_a_log_past_one_piece_the_first_use_writes_every_byte_back",
                ])
                .arg(tagged)
                .output()
                .expect("run the lazy put under a file-size limit");
            let out = String::from_utf8_lossy(&child.stdout);
            assert!(
                child.status.success() && out.contains("1 passed"),
                "{out}\n{}",
                String::from_utf8_lossy(&child.stderr)
            );
            drop(writer);
            lazy.dir.finish();
        }

        #[test]
        fn beside_a_log_past_one_piece_a_refused_pass_leaves_every_byte_of_the_log() {
            let peer = peer(
                "beside_a_log_past_one_piece_a_refused_pass",
                153,
                Durability::Full,
            );
            peer.connection
                .pragma_update(None, "wal_autocheckpoint", 0)
                .expect("turn the peer's automatic checkpoint off");
            for n in 0..3 {
                insert(&peer.connection, &numbered(n, 400 << 10));
            }
            let log = sidecar(&peer.path, "-wal");
            let fired = Arc::new(AtomicBool::new(false));
            let seen = Arc::clone(&fired);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if truncating_statement(&context.action) {
                            seen.store(true, Ordering::SeqCst);
                            return Authorization::Deny;
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            let (file, held) = (bounded(&peer.path), saved(&log));
            assert!(
                held.len() > 1 << 20,
                "the log runs past one piece of 1 MiB: {} bytes",
                held.len()
            );
            let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            File::open(&log)
                .and_then(|file| file.set_modified(past))
                .expect("set the log's modification time to a fixed instant");
            let error = store
                .put(peer.at, B)
                .expect_err("a denied checkpoint statement fails the step");
            assert!(
                fired.load(Ordering::SeqCst),
                "the first use reaches its truncating statement"
            );
            assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
            let fault = store.fault().expect("the handle is quarantined");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("empty the compartment's log", ErrorClass::Other, 23),
                "{fault}"
            );
            assert_ne!(
                fs::metadata(&log)
                    .and_then(|found| found.modified())
                    .expect("read the log's modification time"),
                past,
                "ahead of the refused pass the first use wrote the log"
            );
            let left = saved(&log);
            let changed = held.iter().zip(&left).position(|(held, left)| held != left);
            assert_eq!(
                (left.len(), changed),
                (held.len(), None),
                "behind the second write the log holds its length and every byte, in each piece: (the length, the offset of the first changed byte)"
            );
            assert!(
                bounded(&peer.path) == file,
                "the refused pass copies no frame into the compartment's file"
            );
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn beside_a_log_just_past_two_pieces_the_second_write_takes_four_write_calls() {
            const PIECE: u64 = 1 << 20;
            const FRAME: u64 = 1_024 + 24;
            let peer = peer("beside_a_log_just_past_two_pieces", 154, Durability::Full);
            peer.connection
                .pragma_update(None, "wal_autocheckpoint", 0)
                .expect("turn the peer's automatic checkpoint off");
            let mut large = 0;
            while log_len(&peer.path) + 128 * FRAME <= 2 * PIECE {
                insert(&peer.connection, &numbered(large, 100 << 10));
                large += 1;
            }
            while log_len(&peer.path) <= 2 * PIECE {
                peer.connection
                    .pragma_update(None, "user_version", 1)
                    .expect("commit the layout number again, which adds one frame of page 1");
            }
            let log = log_len(&peer.path);
            assert!(
                log > 2 * PIECE && log - 2 * PIECE <= FRAME,
                "the log runs past two pieces of 1 MiB by at most one frame of {FRAME} bytes: {log} bytes"
            );
            written();
            let marks = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&marks);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if matches!(context.action, AuthAction::Transaction { .. }) {
                            seen.lock()
                                .expect("lock the marks")
                                .push((written(), io_count("syscw: ")));
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            marks.lock().expect("lock the marks").clear();
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
            let marks = marks.lock().expect("lock the marks").clone();
            assert_eq!(
                marks
                    .get(1)
                    .zip(marks.first())
                    .map(|(end, start)| (end.0 - start.0, end.1 - start.1)),
                Some((log, 4)),
                "between BEGIN and ROLLBACK the thread writes {log} bytes in four calls, the header and then whole frames in three pieces: {marks:?}"
            );
            assert_eq!(store.fault(), None);
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn beside_a_log_just_past_two_pieces_the_second_write_reads_each_piece_once() {
            const PIECE: u64 = 1 << 20;
            const FRAME: u64 = 1_024 + 24;
            fn read_calls() -> u64 {
                let mut text = [0; 1_024];
                let read = File::open("/proc/thread-self/io")
                    .and_then(|mut io| io.read(&mut text))
                    .expect("read the thread's counts of I/O in one call");
                std::str::from_utf8(&text[..read])
                    .ok()
                    .and_then(|io| io.lines().find_map(|line| line.strip_prefix("syscr: ")))
                    .and_then(|count| count.parse().ok())
                    .expect("the thread's count of read calls")
            }
            let peer = peer(
                "beside_a_log_just_past_two_pieces_read_once",
                1550,
                Durability::Full,
            );
            peer.connection
                .pragma_update(None, "wal_autocheckpoint", 0)
                .expect("turn the peer's automatic checkpoint off");
            let mut large = 0;
            while log_len(&peer.path) + 128 * FRAME <= 2 * PIECE {
                insert(&peer.connection, &numbered(large, 100 << 10));
                large += 1;
            }
            while log_len(&peer.path) <= 2 * PIECE {
                peer.connection
                    .pragma_update(None, "user_version", 1)
                    .expect("commit the layout number again, which adds one frame of page 1");
            }
            let log = log_len(&peer.path);
            assert!(
                log > 2 * PIECE && log - 2 * PIECE <= FRAME,
                "the log runs past two pieces of 1 MiB by at most one frame of {FRAME} bytes: {log} bytes"
            );
            let marks = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&marks);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if matches!(context.action, AuthAction::Transaction { .. }) {
                            seen.lock().expect("lock the marks").push(read_calls());
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            marks.lock().expect("lock the marks").clear();
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
            let marks = marks.lock().expect("lock the marks").clone();
            assert_eq!(
                marks
                    .get(1)
                    .zip(marks.first())
                    .map(|(end, start)| end - start),
                Some(6),
                "between BEGIN and ROLLBACK the thread makes six read calls: the first mark's own, the index \
                 header, the log's header and three pieces, each read once: {marks:?}"
            );
            assert_eq!(store.fault(), None);
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn under_nosync_a_handle_admitted_beside_a_log_closes_with_the_engines_checkpoint() {
            let peer = peer(
                "under_nosync_a_handle_admitted_beside_a_log",
                134,
                Durability::NoSync,
            );
            peer.connection
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("hold the peer's close checkpoint");
            drop(peer.connection);
            assert!(
                log_len(&peer.path) > 0,
                "the log holds bytes and no connection is on the file"
            );
            let reader = open(&peer.root);
            assert_eq!(
                reader.get(peer.at, &ContentHash::of(A)),
                Ok(Some(A.to_vec()))
            );
            drop(reader);
            assert!(
                fs::symlink_metadata(sidecar(&peer.path, "-wal"))
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound),
                "under NoSync the reader's close runs the engine's checkpoint, which removes the log"
            );
            peer.dir.finish();
        }

        #[test]
        fn a_begin_that_an_authorizer_ignores_quarantines_the_first_use_with_no_write() {
            let peer = peer("a_begin_that_an_authorizer_ignores", 135, Durability::Full);
            let armed = Arc::new(AtomicBool::new(false));
            let ignored = Arc::new(Mutex::new(Vec::new()));
            let (due, seen) = (Arc::clone(&armed), Arc::clone(&ignored));
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if let AuthAction::Transaction { operation } = context.action
                            && due.load(Ordering::SeqCst)
                        {
                            seen.lock()
                                .expect("lock the record")
                                .push(format!("{operation:?}"));
                            return Authorization::Ignore;
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            let before = snapshot(&peer.path);
            let log = sidecar(&peer.path, "-wal");
            let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
            File::open(&log)
                .and_then(|file| file.set_modified(past))
                .expect("set the log's modification time to a fixed instant");
            armed.store(true, Ordering::SeqCst);
            let error = store
                .put(peer.at, B)
                .expect_err("an ignored BEGIN takes no write lock");
            assert_eq!(
                *ignored.lock().expect("lock the record"),
                ["Begin"],
                "the first use runs its BEGIN, the authorizer is asked for it and ignores it, and the first use compiles no other transaction statement"
            );
            assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
            let fault = store.fault().expect("the handle is quarantined");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("empty the compartment's log", ErrorClass::Other, 0),
                "{fault}"
            );
            assert_eq!(
                fs::metadata(&log)
                    .and_then(|found| found.modified())
                    .expect("read the log's modification time"),
                past,
                "the first use writes no byte of the log"
            );
            assert!(
                snapshot(&peer.path) == before,
                "the first use copies no frame"
            );
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn the_pass_waits_at_a_peers_checkpoint_lock_within_the_busy_timeout() {
            const CEILING: usize = 64;
            let legs = [
                ("zero", 136, 0, false),
                ("short", 137, 3, false),
                ("long", 138, i32::MAX.unsigned_abs().into(), true),
            ];
            for (leg, draw, wait, released) in legs {
                let peer = peer(
                    &format!("the_pass_waits_at_a_peers_checkpoint_lock_{leg}"),
                    draw,
                    Durability::Full,
                );
                let (start, started) = mpsc::channel::<()>();
                let (waits, waiting) = mpsc::channel::<()>();
                let (release, releases) = mpsc::channel::<()>();
                let (ends, ended) = mpsc::channel::<()>();
                let path = peer.path.clone();
                let helper = thread::spawn(move || {
                    let writer = open_file(&path).expect("open the writing peer");
                    let mut checkpointer = open_file(&path).expect("open the checkpointing peer");
                    started.recv().expect("the pass compiles its statement");
                    writer
                        .execute_batch("BEGIN IMMEDIATE")
                        .expect("the writing peer takes the write lock");
                    let mut writer = Some(writer);
                    checkpointer
                        .busy_handler(Some(move |_| {
                            let Some(writer) = writer.take() else {
                                return false;
                            };
                            let _ = waits.send(());
                            let _ = releases.recv();
                            writer
                                .execute_batch("ROLLBACK")
                                .expect("the writing peer ends");
                            true
                        }))
                        .expect("install the checkpointing peer's busy handler");
                    let busy: i64 = checkpointer
                        .query_row("PRAGMA wal_checkpoint(FULL)", [], |row| row.get(0))
                        .expect("run the peer's full checkpoint");
                    let _ = ends.send(());
                    busy
                });
                let runs = Arc::new(AtomicUsize::new(0));
                let (counted, freed) = (Arc::clone(&runs), release.clone());
                let store = adopted(&peer, |connection| {
                    connection
                        .busy_timeout(Duration::from_millis(wait))
                        .expect("set the handle's busy timeout");
                    connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            if !truncating_statement(&context.action) {
                                return Authorization::Allow;
                            }
                            let run = counted.fetch_add(1, Ordering::SeqCst);
                            if run == 0 {
                                let _ = start.send(());
                                let _ = waiting.recv();
                            } else if run == 1 && released {
                                let _ = freed.send(());
                                let _ = ended.recv();
                            } else if run >= CEILING {
                                return Authorization::Deny;
                            }
                            Authorization::Allow
                        }))
                        .expect("install the authorizer");
                });
                let answer = store.put(peer.at, B);
                assert!(
                    runs.load(Ordering::SeqCst) > 0,
                    "{leg}: the first use compiles its truncating statement: {answer:?}"
                );
                let _ = release.send(());
                assert_eq!(
                    helper.join().expect("the peers' thread ends"),
                    0,
                    "{leg}: the peer's full checkpoint ends whole behind its release"
                );
                let runs = runs.load(Ordering::SeqCst);
                assert_eq!(store.fault(), None, "{leg}: the wait quarantines nothing");
                if released {
                    assert_eq!(
                        answer,
                        Ok(ContentHash::of(B)),
                        "{leg}: the pass waits the lock out"
                    );
                    assert_eq!(
                        runs, 2,
                        "{leg}: the pass ran its statement again behind the release"
                    );
                } else {
                    let error = answer.expect_err("the pass meets the peer's checkpoint lock");
                    assert_eq!(error.detail(), BUSY, "{leg}");
                    assert!(
                        (1..CEILING).contains(&runs),
                        "{leg}: the busy timeout ends the wait after {runs} runs"
                    );
                    if wait == 0 {
                        assert_eq!(runs, 1, "{leg}: a zero timeout runs the statement once");
                    } else {
                        assert!(
                            runs <= 3,
                            "{leg}: behind each busy run the pass pauses 1 ms or until its timeout of 3 ms has passed, so it starts at most 3 runs: {runs}"
                        );
                    }
                    assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)), "{leg}");
                }
                assert_eq!(log_len(&peer.path), 0, "{leg}: the log holds no byte");
                drop((store, peer.connection));
                peer.dir.finish();
            }
        }

        #[test]
        fn a_denied_checkpoint_statement_at_the_first_use_quarantines_and_copies_no_frame() {
            let legs = [
                ("denied", 139, Authorization::Deny, 23),
                ("ignored", 143, Authorization::Ignore, 0),
            ];
            for (leg, draw, refusal, code) in legs {
                let peer = peer(
                    &format!("a_{leg}_checkpoint_statement_at_the_first_use"),
                    draw,
                    Durability::Full,
                );
                let fired = Arc::new(AtomicBool::new(false));
                let seen = Arc::clone(&fired);
                let store = adopted(&peer, |connection| {
                    connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            if truncating_statement(&context.action) {
                                seen.store(true, Ordering::SeqCst);
                                return refusal;
                            }
                            Authorization::Allow
                        }))
                        .expect("install the authorizer");
                });
                let before = snapshot(&peer.path);
                let error = store
                    .put(peer.at, B)
                    .expect_err("a refused checkpoint statement fails the step");
                assert!(
                    fired.load(Ordering::SeqCst),
                    "{leg}: the first use reaches its truncating statement"
                );
                assert_eq!(error.kind(), PortErrorKind::Unavailable, "{leg}: {error}");
                let fault = store.fault().expect("the handle is quarantined");
                assert_eq!(
                    (fault.step, fault.class, fault.code),
                    ("empty the compartment's log", ErrorClass::Other, code),
                    "{leg}: {fault}"
                );
                assert_eq!(
                    marks(&store, peer.at),
                    (false, false),
                    "{leg}: the mark of the first use stays unset"
                );
                assert!(
                    snapshot(&peer.path) == before,
                    "{leg}: the step copies no frame, and the log keeps its bytes"
                );
                drop((store, peer.connection));
                peer.dir.finish();
            }
        }

        #[test]
        fn beside_an_empty_log_at_admission_a_failed_first_use_holds_the_close_checkpoint() {
            for (leg, draw) in [
                ("begin", 141),
                ("pass", 144),
                ("sync", 145),
                ("compare", 146),
            ] {
                let peer = peer(
                    &format!("beside_an_empty_log_at_admission_{leg}"),
                    draw,
                    Durability::Full,
                );
                assert_eq!(
                    peer.connection
                        .query_row("PRAGMA main.wal_checkpoint(TRUNCATE)", [], |row| {
                            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                        })
                        .expect("run the peer's truncating checkpoint"),
                    (0, 0, 0)
                );
                assert_eq!(
                    log_len(&peer.path),
                    0,
                    "{leg}: the log is empty at the admission"
                );
                let armed = Arc::new(AtomicBool::new(false));
                let fired = Arc::new(AtomicBool::new(false));
                let (due, seen) = (Arc::clone(&armed), Arc::clone(&fired));
                let mut store = adopted(&peer, |connection| {
                    connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            let refused = match leg {
                                "begin" => matches!(context.action, AuthAction::Transaction { .. }),
                                "pass" => truncating_statement(&context.action),
                                _ => false,
                            };
                            if refused && due.load(Ordering::SeqCst) {
                                seen.store(true, Ordering::SeqCst);
                                return Authorization::Deny;
                            }
                            Authorization::Allow
                        }))
                        .expect("install the authorizer");
                });
                assert!(
                    !settings(&store, peer.at).1,
                    "{leg}: beside an empty log the admission puts the caller's close setting back at once"
                );
                insert(&peer.connection, b"the peer's payload C");
                assert!(log_len(&peer.path) > 0, "{leg}: the peer fills the log");
                drop(peer.connection);
                if leg == "compare" {
                    let log = sidecar(&peer.path, "-wal");
                    let mut bytes = fs::read(&log).expect("read the log");
                    let end = bytes.len();
                    bytes[end - 64..].fill(0);
                    fs::write(&log, &bytes)
                        .expect("write a log whose last page differs from the admitted one");
                }
                let before = snapshot(&peer.path);
                armed.store(true, Ordering::SeqCst);
                if leg == "sync" {
                    store.sync = super::super::failed_sync;
                }
                let put = store.put(peer.at, B);
                let error = put.expect_err("the failed first use fails the put");
                assert_eq!(error.kind(), PortErrorKind::Unavailable, "{leg}: {error}");
                let fault = store.fault().expect("the handle is quarantined");
                let expected = if leg == "sync" {
                    ("sync the compartment's log", ErrorClass::Io, 22)
                } else if leg == "compare" {
                    (
                        "compare the log with the engine's index",
                        ErrorClass::Other,
                        0,
                    )
                } else {
                    ("empty the compartment's log", ErrorClass::Other, 23)
                };
                assert_eq!(
                    (fault.step, fault.class, fault.code),
                    expected,
                    "{leg}: {fault}"
                );
                assert_eq!(
                    fired.load(Ordering::SeqCst),
                    !matches!(leg, "sync" | "compare"),
                    "{leg}: the authorizer refuses the statement its leg names"
                );
                assert!(
                    settings(&store, peer.at).1,
                    "{leg}: the quarantining failure turns the close checkpoint off"
                );
                drop(store);
                assert!(
                    snapshot(&peer.path) == before,
                    "{leg}: the handle's close as the file's last connection copies no frame and keeps the log"
                );
                peer.dir.finish();
            }
        }

        #[test]
        fn an_ignored_rollback_of_the_second_write_holds_the_pass_back_as_busy() {
            use rusqlite::hooks::TransactionOperation;
            let peer = peer(
                "an_ignored_rollback_of_the_second_write",
                146,
                Durability::Full,
            );
            let armed = Arc::new(AtomicBool::new(false));
            let due = Arc::clone(&armed);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if matches!(
                            context.action,
                            AuthAction::Transaction {
                                operation: TransactionOperation::Rollback
                            }
                        ) && due.swap(false, Ordering::SeqCst)
                        {
                            return Authorization::Ignore;
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            armed.store(true, Ordering::SeqCst);
            let error = store
                .put(peer.at, B)
                .expect_err("the pass meets the handle's own transaction");
            assert!(
                !armed.load(Ordering::SeqCst),
                "the authorizer ignored the second write's ROLLBACK"
            );
            assert_eq!(
                (error.kind(), error.detail()),
                (
                    PortErrorKind::Unavailable,
                    "empty the compartment's log failed: busy error, code 6"
                ),
                "the pass inside the transaction answers the engine's lock as busy"
            );
            assert_eq!(store.fault(), None, "the busy answer quarantines nothing");
            {
                let state = store.lock();
                let entry = &state.open[&peer.at];
                assert_eq!(
                    (entry.synced, entry.used),
                    (false, false),
                    "the first use stays owed"
                );
                assert!(
                    entry.connection.is_autocommit(),
                    "the cleanup behind the failed put ends the transaction"
                );
            }
            assert!(log_len(&peer.path) > 0, "the pass copies nothing");
            assert_eq!(
                store.put(peer.at, B),
                Ok(ContentHash::of(B)),
                "the next put runs the first use again"
            );
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            drop((store, peer.connection));
            peer.dir.finish();
        }

        #[test]
        fn a_first_gets_step_whose_rollback_is_ignored_or_denied_ends_its_transaction() {
            use rusqlite::hooks::TransactionOperation;
            for (leg, draw, answer) in [
                ("ignored", 148, Authorization::Ignore),
                ("denied", 149, Authorization::Deny),
            ] {
                let peer = peer(
                    &format!("a_first_gets_step_whose_rollback_is_{leg}"),
                    draw,
                    Durability::Full,
                );
                let armed = Arc::new(AtomicBool::new(false));
                let due = Arc::clone(&armed);
                let calls = Arc::new(AtomicUsize::new(0));
                let counted = Arc::clone(&calls);
                let store = adopted(&peer, |connection| {
                    connection
                        .authorizer(Some(move |context: AuthContext<'_>| {
                            counted.fetch_add(1, Ordering::SeqCst);
                            if matches!(
                                context.action,
                                AuthAction::Transaction {
                                    operation: TransactionOperation::Rollback
                                }
                            ) && due.swap(false, Ordering::SeqCst)
                            {
                                return answer;
                            }
                            Authorization::Allow
                        }))
                        .expect("install the authorizer");
                });
                armed.store(true, Ordering::SeqCst);
                let error = store
                    .get(peer.at, &ContentHash::of(B))
                    .expect_err("the first get's step fails");
                assert!(
                    !armed.load(Ordering::SeqCst),
                    "{leg}: the authorizer answered the step's ROLLBACK"
                );
                {
                    let state = store.lock();
                    let entry = &state.open[&peer.at];
                    assert!(!entry.used, "{leg}: the first use stays owed");
                    assert!(
                        entry.connection.is_autocommit(),
                        "{leg}: the cleanup behind the failed get ends the transaction"
                    );
                }
                assert!(log_len(&peer.path) > 0, "{leg}: the pass copies nothing");
                if leg == "ignored" {
                    assert_eq!(
                        (error.kind(), error.detail()),
                        (
                            PortErrorKind::Unavailable,
                            "empty the compartment's log failed: busy error, code 6"
                        ),
                        "the pass inside the transaction answers the engine's lock as busy"
                    );
                    assert_eq!(store.fault(), None, "the busy answer quarantines nothing");
                    assert_eq!(
                        store.get(peer.at, &ContentHash::of(B)),
                        Ok(Some(B.to_vec())),
                        "the next get runs the first use again and answers the payload"
                    );
                    assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
                } else {
                    assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
                    let fault = store.fault().expect("the handle is quarantined");
                    assert_eq!(
                        (fault.step, fault.class, fault.code),
                        ("empty the compartment's log", ErrorClass::Other, 23),
                        "{fault}"
                    );
                    let ahead = calls.load(Ordering::SeqCst);
                    let next = store.get(peer.at, &ContentHash::of(B));
                    assert_eq!(
                        calls.load(Ordering::SeqCst),
                        ahead,
                        "the get behind the quarantine reaches no statement of the connection"
                    );
                    let next = next.expect_err("the next get answers the quarantine");
                    assert_eq!(
                        (next.kind(), next.detail()),
                        (
                            PortErrorKind::Unavailable,
                            "the handle is quarantined by its first fault: empty the compartment's log failed: other error, code 23"
                        )
                    );
                    assert_eq!(store.fault(), Some(fault), "the fault stays the first one");
                }
                drop((store, peer.connection));
                peer.dir.finish();
            }
        }

        #[test]
        fn a_denied_rollback_of_the_second_write_quarantines_and_copies_no_frame() {
            use rusqlite::hooks::TransactionOperation;
            let peer = peer(
                "a_denied_rollback_of_the_second_write",
                147,
                Durability::Full,
            );
            let armed = Arc::new(AtomicBool::new(false));
            let due = Arc::clone(&armed);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if matches!(
                            context.action,
                            AuthAction::Transaction {
                                operation: TransactionOperation::Rollback
                            }
                        ) && due.swap(false, Ordering::SeqCst)
                        {
                            return Authorization::Deny;
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            drop(peer.connection);
            let before = snapshot(&peer.path);
            armed.store(true, Ordering::SeqCst);
            let error = store
                .put(peer.at, B)
                .expect_err("a denied ROLLBACK fails the second write");
            assert!(
                !armed.load(Ordering::SeqCst),
                "the authorizer denied the second write's ROLLBACK"
            );
            assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
            let fault = store.fault().expect("the handle is quarantined");
            assert_eq!(
                (fault.step, fault.class, fault.code),
                ("empty the compartment's log", ErrorClass::Other, 23),
                "{fault}"
            );
            {
                let state = store.lock();
                let entry = &state.open[&peer.at];
                assert_eq!(
                    (entry.synced, entry.used),
                    (false, false),
                    "the mark of the first use stays unset"
                );
                assert!(
                    entry.connection.is_autocommit(),
                    "the cleanup behind the failed put ends the transaction"
                );
            }
            drop(store);
            assert!(
                snapshot(&peer.path) == before,
                "the pass copies no frame, and the handle's close as the file's last connection keeps the log"
            );
            peer.dir.finish();
        }

        #[test]
        fn a_reading_gives_the_engines_32_bit_frame_count() {
            for (row, count) in [
                ((0, 0, 0), Some(0)),
                ((0, 7, 3), Some(7)),
                ((0, i64::from(i32::MAX), 0), Some(2_147_483_647)),
                ((0, i64::from(i32::MIN), 0), Some(2_147_483_648)),
                ((0, i64::from(i32::MIN) + 1, 0), Some(2_147_483_649)),
                ((0, -2, 0), Some(4_294_967_294)),
                ((0, -1, -1), None),
                ((1, -1, -1), None),
                ((1, 5, 5), None),
            ] {
                assert_eq!(crate::write::counted(row), count, "{row:?}");
            }
        }

        #[test]
        fn a_pass_is_due_by_the_engines_32_bit_counts() {
            let high = i64::from(i32::MIN);
            for (frames, mark, threshold, due) in [
                (high, 3, 1_000, true),
                (high, i64::from(i32::MAX), 1_000, true),
                (-1, -1, 5, false),
                (7, 7, 5, false),
                (7, 3, 8, false),
                (7, 3, 5, true),
                (7, 3, 7, true),
                (7, high, 5, false),
            ] {
                assert_eq!(
                    crate::write::due(frames, mark, threshold),
                    due,
                    "frames {frames}, mark {mark}, threshold {threshold}"
                );
            }
        }

        #[cfg(target_os = "linux")]
        fn io_count(field: &str) -> u64 {
            let io = fs::read_to_string("/proc/thread-self/io")
                .expect("read the thread's counts of I/O");
            io.lines()
                .find_map(|line| line.strip_prefix(field))
                .and_then(|count| count.parse::<u64>().ok())
                .unwrap_or_else(|| panic!("the thread's count at {field:?}"))
        }

        #[cfg(target_os = "linux")]
        fn written() -> u64 {
            io_count("wchar: ")
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn beside_a_log_longer_than_its_frames_the_first_use_writes_the_counted_bytes_alone() {
            let peer = peer("beside_a_log_longer_than_its_frames", 142, Durability::Full);
            peer.connection
                .pragma_update(None, "wal_autocheckpoint", 0)
                .expect("turn the peer's automatic checkpoint off");
            let large = numbered(0, 64 << 10);
            insert(&peer.connection, &large);
            let full: (i64, i64, i64) = peer
                .connection
                .query_row("PRAGMA main.wal_checkpoint(FULL)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .expect("run the peer's full checkpoint");
            assert!(
                full.0 == 0 && full.1 == full.2,
                "the peer's full checkpoint copies every frame: {full:?}"
            );
            let later: &[u8] = b"the peer's payload C";
            insert(&peer.connection, later);
            let (_, frames, mark) = reading(&peer.connection);
            assert_eq!(mark, 0, "the peer's commit starts the log again");
            let page: u32 = peer
                .connection
                .query_row("PRAGMA main.page_size", [], |row| row.get(0))
                .expect("read the page size");
            let counted =
                32 + u64::try_from(frames).expect("a frame count") * (u64::from(page) + 24);
            let len = log_len(&peer.path);
            assert!(
                len > counted,
                "the log's file holds {len} bytes, past the {counted} bytes of its {frames} frames"
            );
            written();
            let marks = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&marks);
            let store = adopted(&peer, |connection| {
                connection
                    .authorizer(Some(move |context: AuthContext<'_>| {
                        if matches!(context.action, AuthAction::Transaction { .. }) {
                            seen.lock().expect("lock the marks").push(written());
                        }
                        Authorization::Allow
                    }))
                    .expect("install the authorizer");
            });
            marks.lock().expect("lock the marks").clear();
            assert_eq!(store.put(peer.at, B), Ok(ContentHash::of(B)));
            let marks = marks.lock().expect("lock the marks").clone();
            assert_eq!(
                marks
                    .get(1)
                    .zip(marks.first())
                    .map(|(end, start)| end - start),
                Some(counted),
                "between BEGIN and ROLLBACK the thread writes the header and the counted frames: {marks:?}"
            );
            assert_eq!(store.fault(), None);
            assert_eq!(log_len(&peer.path), 0, "the first use empties the log");
            drop((store, peer.connection));
            let reader = open(&peer.root);
            for payload in [STORED, A, B, later, &large] {
                assert_eq!(
                    reader.get(peer.at, &ContentHash::of(payload)),
                    Ok(Some(payload.to_vec())),
                    "the file holds every payload"
                );
            }
            drop(reader);
            peer.dir.finish();
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn beside_a_file_of_larger_pages_the_first_use_writes_each_counted_frame_whole() {
            let at = compartment(150);
            let dir = fresh("beside_a_file_of_larger_pages");
            let root = dir.join("root");
            made_store(&dir, &root, &[at]);
            drop(created(&dir, &root, Durability::Full));
            let path = root.join(crate::hex(at) + ".db");
            let peer = super::super::plain_file(&path, at, 4096);
            insert(&peer, A);
            super::super::owner_only_files(&path);
            let (_, frames, mark) = reading(&peer);
            assert_eq!(mark, 0, "no frame of the log is copied");
            let counted = 32 + u64::try_from(frames).expect("a frame count") * (4096 + 24);
            assert_eq!(
                log_len(&path),
                counted,
                "the log holds {frames} frames of a 24-byte header and a 4,096-byte page each"
            );
            written();
            let marks = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&marks);
            let mut connection = open_file(&path).expect("open the handle's connection");
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if matches!(context.action, AuthAction::Transaction { .. }) {
                        seen.lock().expect("lock the marks").push(written());
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
            let store = open(&root);
            store.adopt(at, connection).expect("adopt the connection");
            marks.lock().expect("lock the marks").clear();
            assert_eq!(store.put(at, A), Ok(ContentHash::of(A)));
            let marks = marks.lock().expect("lock the marks").clone();
            assert_eq!(
                marks
                    .get(1)
                    .zip(marks.first())
                    .map(|(end, start)| end - start),
                Some(counted),
                "between BEGIN and ROLLBACK the thread writes the header and each counted frame whole: {marks:?}"
            );
            assert_eq!(store.fault(), None);
            assert_eq!(log_len(&path), 0, "the first use empties the log");
            drop((store, peer));
            dir.finish();
        }

        #[test]
        #[should_panic(expected = "inside the image's bound")]
        fn the_replay_refuses_a_frame_past_the_images_bound() {
            let mut log = vec![0; 32 + 24 + 1_024];
            log[8..12].copy_from_slice(&1_024_u32.to_be_bytes());
            log[32..36].copy_from_slice(&u32::MAX.to_be_bytes());
            copied(&[], &log, 0, 1);
        }

        #[test]
        #[should_panic(expected = "whole")]
        fn the_replay_refuses_an_inverted_range() {
            let mut log = vec![0; 32 + 24 + 1_024];
            log[8..12].copy_from_slice(&1_024_u32.to_be_bytes());
            copied(&[], &log, 2, 1);
        }

        #[test]
        #[should_panic(expected = "whole")]
        fn the_replay_refuses_a_frame_the_log_does_not_hold() {
            let mut log = vec![0; 32];
            log[8..12].copy_from_slice(&1_024_u32.to_be_bytes());
            copied(&[], &log, 0, 1);
        }
    }
}

/// The batch tests verify that new rows commit together and cover failures during probe binding, row writing, and
/// commit.
mod batch {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};

    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{CompartmentId, ContentHash};

    use super::{
        Scratch, compartment, created, fresh, made_store, numbered, open, stored, synchronous,
    };
    use crate::file::open_file;
    use crate::{Durability, FsBlobStore};

    #[test]
    fn a_skipped_rollback_is_retried_after_a_commit_error_or_a_refused_write() {
        use rusqlite::hooks::TransactionOperation;
        use std::sync::atomic::AtomicBool;

        for kind in [PortErrorKind::OutcomeUnknown, PortErrorKind::Refused] {
            let at = compartment(12);
            let name = format!("a_skipped_rollback_after_{kind:?}");
            let (dir, root) = stored(&name, at, b"warm");
            let store = open(&root);
            let mut connection = open_file(&store.path(at)).expect("open the file");
            connection
                .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1000)
                .expect("lower the row length limit");
            let armed = Arc::new(AtomicBool::new(false));
            let rollbacks = Arc::new(AtomicUsize::new(0));
            let (active, seen) = (Arc::clone(&armed), Arc::clone(&rollbacks));
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    let AuthAction::Transaction { operation } = context.action else {
                        return Authorization::Allow;
                    };
                    if active.load(Ordering::SeqCst)
                        && match operation {
                            TransactionOperation::Rollback => {
                                seen.fetch_add(1, Ordering::SeqCst) == 0
                            }
                            // rusqlite reports COMMIT as Unknown.
                            TransactionOperation::Unknown => kind == PortErrorKind::OutcomeUnknown,
                            _ => false,
                        }
                    {
                        Authorization::Ignore
                    } else {
                        Authorization::Allow
                    }
                }))
                .expect("install the authorizer");
            store.adopt(at, connection).expect("adopt the connection");
            armed.store(true, Ordering::SeqCst);
            let (before, _) = changes(&store, at);
            let staged: &[&[u8]] = if kind == PortErrorKind::OutcomeUnknown {
                let error = store
                    .put(at, b"staged")
                    .expect_err("a skipped commit fails");
                assert_eq!(error.kind(), kind, "{error}");
                let fault = store.fault().expect("the handle is quarantined");
                assert_eq!(fault.step, "commit the payload", "{fault}");
                &[b"staged"]
            } else {
                let error = store
                    .put_batch(at, &[b"first", b"second", &[9; 990]])
                    .expect_err("the third row exceeds the length limit");
                assert_eq!(error.kind(), kind, "{error}");
                assert_eq!(
                    error.detail(),
                    "write the payload failed: other error, code 18"
                );
                assert_eq!(store.fault(), None);
                &[b"first", b"second"]
            };
            assert_eq!(rollbacks.load(Ordering::SeqCst), 2, "{kind:?}");
            assert_eq!(
                store.adopt(at, open_file(&store.path(at)).expect("open the file")),
                Err(crate::OpenError::AlreadyOpen)
            );
            let (after, outside) = changes(&store, at);
            assert_eq!(after - before, staged.len() as u64);
            assert!(
                outside,
                "{kind:?}: the second rollback ends the transaction"
            );
            let peer = open(&root);
            assert_eq!(peer.put(at, b"peer"), Ok(ContentHash::of(b"peer")));
            assert_eq!(
                store.get(at, &ContentHash::of(b"peer")),
                Ok(Some(b"peer".to_vec()))
            );
            for bytes in staged {
                assert_eq!(store.get(at, &ContentHash::of(bytes)), Ok(None));
                assert_eq!(peer.get(at, &ContentHash::of(bytes)), Ok(None));
            }
            drop((store, peer));
            none_stored(&root, at, staged, &name);
            dir.finish();
        }
    }

    /// `stored` in either durability mode.
    fn holding(
        name: &str,
        durability: Durability,
        at: CompartmentId,
        bytes: &[u8],
    ) -> (Scratch, PathBuf) {
        let dir = fresh(name);
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let store = created(&dir, &root, durability);
        assert_eq!(store.put(at, bytes), Ok(ContentHash::of(bytes)));
        drop(store);
        (dir, root)
    }

    /// `commits` counts commit-hook calls, including attempts that `refuse` vetoes. `pragmas` lists each PRAGMA
    /// statement the connection prepared, by its name and, where the statement gives one, its value.
    struct Hooks {
        commits: Arc<AtomicUsize>,
        pragmas: Arc<Mutex<Vec<String>>>,
    }

    impl Hooks {
        /// Takes the PRAGMA statements prepared since the last call.
        fn prepared(&self) -> Vec<String> {
            std::mem::take(&mut *self.pragmas.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    /// `hooked` gives `store` a connection for `at` with a zero busy timeout. The hook counts each commit attempt
    /// and forces a rollback when `refuse` is true. The authorizer records PRAGMAs at preparation time.
    fn hooked(store: &FsBlobStore, at: CompartmentId, refuse: bool) -> Hooks {
        let mut connection = open_file(&store.path(at)).expect("open the file");
        connection
            .busy_timeout(std::time::Duration::ZERO)
            .expect("set no busy timeout");
        let commits = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&commits);
        connection
            .commit_hook(Some(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                refuse
            }))
            .expect("install the commit hook");
        let pragmas = Arc::new(Mutex::new(Vec::new()));
        let listed = Arc::clone(&pragmas);
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                if let AuthAction::Pragma {
                    pragma_name,
                    pragma_value,
                } = context.action
                {
                    let statement = match pragma_value {
                        Some(value) => format!("{pragma_name}={value}"),
                        None => pragma_name.to_owned(),
                    };
                    listed
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(statement);
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
        store
            .adopt(at, connection)
            .expect("adopt the hooked connection");
        Hooks { commits, pragmas }
    }

    fn hashes(batch: &[&[u8]]) -> Vec<ContentHash> {
        batch.iter().map(|bytes| ContentHash::of(bytes)).collect()
    }

    fn changes(store: &FsBlobStore, at: CompartmentId) -> (u64, bool) {
        let state = store.lock();
        let connection = &state.open[&at].connection;
        (connection.total_changes(), connection.is_autocommit())
    }

    /// The rows of `at`'s file, read through a connection of the case's own.
    fn rows(root: &Path, at: CompartmentId) -> i64 {
        open_file(&root.join(crate::hex(at) + ".db"))
            .expect("open the file")
            .query_row("SELECT count(*) FROM blob NOT INDEXED", [], |row| {
                row.get(0)
            })
            .expect("count the rows")
    }

    /// `none_stored` reads each of `batch` through a new handle and finds none of them.
    fn none_stored(root: &Path, at: CompartmentId, batch: &[&[u8]], what: &str) {
        let store = open(root);
        for bytes in batch {
            assert_eq!(
                store.get(at, &ContentHash::of(bytes)),
                Ok(None),
                "{what}: a new handle reads none of the batch's payloads"
            );
        }
    }

    #[test]
    fn a_batch_of_new_rows_is_one_commit_in_both_modes() {
        for (durability, level) in [(Durability::Full, 2), (Durability::NoSync, 1)] {
            let at = compartment(60);
            let name = format!("a_batch_of_new_rows_is_one_commit_{durability:?}");
            let (dir, root) = holding(&name, durability, at, b"stored");
            let store = open(&root);
            let refuse = false;
            let hooks = hooked(&store, at, refuse);
            let commits = &hooks.commits;
            assert!(
                !hooks.prepared().is_empty(),
                "{durability:?}: the authorizer lists the PRAGMA statements of the adoption"
            );
            let new: Vec<Vec<u8>> = (0..30).map(|n| numbered(n, 100 + n)).collect();
            // The batch reads new[0..5], new[4], new[5..10], the stored payload, new[10..30], new[0].
            let mut batch: Vec<&[u8]> = new.iter().map(Vec::as_slice).collect();
            batch.insert(10, b"stored");
            batch.insert(5, &new[4]);
            batch.push(&new[0]);
            assert_eq!(
                store.put_batch(at, &batch),
                Ok(hashes(&batch)),
                "{durability:?}"
            );
            assert_eq!(
                hooks.prepared(),
                Vec::<String>::new(),
                "{durability:?}: the batch prepares no PRAGMA statement, so none sets a sync level"
            );
            assert_eq!(
                commits.load(Ordering::SeqCst),
                1,
                "{durability:?}: the batch's new rows are one commit"
            );
            assert_eq!(
                rows(&root, at),
                31,
                "{durability:?}: one row a distinct payload"
            );
            assert_eq!(
                synchronous(&store, at),
                level,
                "{durability:?}: the sync level reads back as the mode's"
            );
            assert_eq!(
                hooks.prepared(),
                ["synchronous"],
                "{durability:?}: the authorizer lists the read of the sync level"
            );
            let writer = open_file(&store.path(at)).expect("open a second writer");
            writer
                .execute_batch("BEGIN IMMEDIATE")
                .expect("hold the write lock");
            assert_eq!(
                store.put_batch(at, &batch),
                Ok(hashes(&batch)),
                "{durability:?}: a batch of stored payloads takes no write lock"
            );
            writer
                .execute_batch("ROLLBACK")
                .expect("release the write lock");
            drop(writer);
            for bytes in &batch {
                assert_eq!(
                    store.get(at, &ContentHash::of(bytes)),
                    Ok(Some(bytes.to_vec()))
                );
                assert_eq!(store.put(at, bytes), Ok(ContentHash::of(bytes)));
            }
            assert_eq!(
                commits.load(Ordering::SeqCst),
                1,
                "{durability:?}: a second batch and the puts of its payloads commit nothing"
            );
            assert_eq!(
                hooks.prepared(),
                Vec::<String>::new(),
                "{durability:?}: a second batch and the puts of its payloads prepare no PRAGMA statement"
            );
            drop(store);
            dir.finish();
        }
    }

    #[test]
    fn a_batch_refused_at_the_probes_bind_or_the_rows_write_stores_none_of_it() {
        for (step, over, staged) in [
            ("probe for the payload", 2000, 0),
            ("write the payload", 990, 2),
        ] {
            let at = compartment(61);
            let name = format!("a_batch_refused_at_{}", step.replace(' ', "_"));
            let (dir, root) = stored(&name, at, b"small");
            let store = open(&root);
            let connection = open_file(&store.path(at)).expect("open the file");
            connection
                .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1000)
                .expect("lower the length limit");
            store.adopt(at, connection).expect("adopt the connection");
            let (first, second, last, large) = (
                numbered(1, 100),
                numbered(2, 200),
                numbered(3, 300),
                vec![9; over],
            );
            let batch: [&[u8]; 4] = [&first, &second, &large, &last];
            let (before, _) = changes(&store, at);
            let error = store
                .put_batch(at, &batch)
                .expect_err("the batch is refused");
            let (after, outside) = changes(&store, at);
            assert_eq!(
                after - before,
                staged,
                "{step}: the rows the batch wrote ahead of the refusal"
            );
            assert!(outside, "{step}: the refusal ends the batch's transaction");
            assert_eq!(error.kind(), PortErrorKind::Refused, "{step}: {error}");
            assert_eq!(
                error.detail(),
                format!("{step} failed: other error, code 18")
            );
            assert_eq!(store.fault(), None, "{step}: a refusal quarantines nothing");
            none_stored(&root, at, &batch, step);
            let fitting: [&[u8]; 3] = [&first, &second, &last];
            assert_eq!(
                store.put_batch(at, &fitting),
                Ok(hashes(&fitting)),
                "{step}"
            );
            for bytes in fitting {
                assert_eq!(
                    store.get(at, &ContentHash::of(bytes)),
                    Ok(Some(bytes.to_vec())),
                    "{step}: each payload of the fitting batch reads back"
                );
            }
            drop(store);
            dir.finish();
        }
    }

    #[test]
    fn a_refused_commit_of_a_batch_is_an_unknown_outcome_that_quarantines() {
        let at = compartment(62);
        let (dir, root) = stored("a_refused_commit_of_a_batch", at, b"stored");
        let store = open(&root);
        let refuse = true;
        let Hooks { commits, .. } = hooked(&store, at, refuse);
        let (first, second) = (numbered(1, 64), numbered(2, 64));
        let batch: [&[u8]; 2] = [&first, &second];
        let error = store
            .put_batch(at, &batch)
            .expect_err("the commit is refused");
        assert_eq!(error.kind(), PortErrorKind::OutcomeUnknown, "{error}");
        assert_eq!(
            commits.load(Ordering::SeqCst),
            1,
            "the batch reached one commit"
        );
        let fault = store
            .fault()
            .expect("a refused commit quarantines the handle");
        assert_eq!(fault.step, "commit the payload", "{fault}");
        none_stored(&root, at, &batch, "a refused commit");
        assert_eq!(
            open(&root).get(at, &ContentHash::of(b"stored")),
            Ok(Some(b"stored".to_vec())),
            "the refused batch preserves the previously committed blob"
        );
        assert_eq!(
            store.put_batch(at, &[]),
            Ok(Vec::new()),
            "an empty batch answers on a quarantined handle"
        );
        let error = store
            .put_batch(at, &[b"stored"])
            .expect_err("the handle is quarantined");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        drop(store);
        dir.finish();
    }

    #[test]
    fn a_batch_of_stored_payloads_answers_behind_the_first_use_sync_of_the_log() {
        let batches: [&[&[u8]]; 2] = [&[b"w"], &[b"w", b"x"]];
        for batch in batches {
            let stored_payloads = batch.len();
            let at = compartment(63);
            let name = format!("a_batch_of_{stored_payloads}_behind_the_log_sync");
            let (dir, root) = stored(&name, at, b"w");
            assert_eq!(open(&root).put(at, b"x"), Ok(ContentHash::of(b"x")));
            let mut store = open(&root);
            let connection =
                open_file(&root.join(crate::hex(at) + ".db")).expect("open the connection");
            store.adopt(at, connection).expect("adopt the connection");
            store.sync = super::failed_sync;
            let answer = store.put_batch(at, batch);
            let error = answer.expect_err("a device refuses the sync");
            assert_eq!(
                error.kind(),
                PortErrorKind::Unavailable,
                "a batch of {stored_payloads} stored: {error}"
            );
            let fault = store
                .fault()
                .expect("a failed log sync quarantines the handle");
            assert_eq!(
                fault.step, "sync the compartment's log",
                "a batch of {stored_payloads} stored: {fault}"
            );
            assert_eq!(
                fault.code, 22,
                "a batch of {stored_payloads} stored: {fault}"
            );
            drop(store);
            dir.finish();
        }
    }

    fn names(root: &Path) -> Vec<std::ffi::OsString> {
        let mut names: Vec<_> = fs::read_dir(root)
            .expect("list the root")
            .map(|entry| entry.expect("read an entry of the root").file_name())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn an_empty_batch_on_a_sound_handle_opens_and_builds_nothing() {
        let at = compartment(67);
        let dir = fresh("an_empty_batch_with_no_file");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let store = created(&dir, &root, Durability::Full);
        let before = names(&root);
        assert_eq!(store.put_batch(at, &[]), Ok(Vec::new()));
        assert_eq!(
            names(&root),
            before,
            "an empty batch builds no file for a compartment that has none"
        );
        assert!(
            store.lock().open.is_empty(),
            "an empty batch opens no compartment"
        );
        assert_eq!(store.fault(), None);
        let new: [&[u8]; 2] = [b"first", b"second"];
        assert_eq!(
            store.put_batch(at, &new),
            Ok(hashes(&new)),
            "a batch of two new payloads builds the compartment's file"
        );
        assert!(
            names(&root).contains(
                &store
                    .path(at)
                    .file_name()
                    .expect("the file's name")
                    .to_owned()
            )
        );
        drop(store);
        let reopened = open(&root);
        for bytes in new {
            assert_eq!(
                reopened.get(at, &ContentHash::of(bytes)),
                Ok(Some(bytes.to_vec())),
                "each payload of the batch that built the file reads back through a new handle"
            );
        }
        drop(reopened);
        dir.finish();

        let (dir, root) = stored("an_empty_batch_beside_a_file", at, b"stored");
        let store = open(&root);
        let before = names(&root);
        assert_eq!(store.put_batch(at, &[]), Ok(Vec::new()));
        assert_eq!(
            names(&root),
            before,
            "an empty batch leaves the root's names as they stand"
        );
        assert!(
            store.lock().open.is_empty(),
            "an empty batch opens no compartment whose file stands"
        );
        assert_eq!(
            store.put_batch(at, &[b"stored"]),
            Ok(vec![ContentHash::of(b"stored")]),
            "a batch of a payload opens the compartment"
        );
        assert!(store.lock().open.contains_key(&at));
        drop(store);
        dir.finish();
    }

    fn batch_misindex(path: &Path, named: &[u8], key: &ContentHash, bytes: &[u8]) -> i64 {
        const INDEX: &str = "sqlite_autoindex_blob_1";
        let strict = crate::file::LAYOUT
            .lines()
            .next()
            .and_then(|line| line.strip_suffix(';'))
            .expect("the blob table's text");
        let unindexed = strict.replace(" UNIQUE", "");
        let connection = rusqlite::Connection::open(path).expect("open the file for the fixture");
        let page: i64 = connection
            .query_row(
                "SELECT rootpage FROM sqlite_schema WHERE name = ?1",
                [INDEX],
                |row| row.get(0),
            )
            .expect("read the index's root page");
        let id: i64 = connection
            .query_row(
                "SELECT id FROM blob WHERE hash = ?1",
                [&ContentHash::of(named).as_bytes()[..]],
                |row| row.get(0),
            )
            .expect("find the named row");
        connection
            .execute_batch("PRAGMA writable_schema = ON")
            .expect("allow schema edits");
        connection
            .execute("DELETE FROM sqlite_schema WHERE name = ?1", [INDEX])
            .expect("hide the hash index");
        connection
            .execute(
                "UPDATE sqlite_schema SET sql = ?1 WHERE name = 'blob'",
                [&unindexed],
            )
            .expect("drop the table's unique constraint");
        drop(connection);
        let connection = rusqlite::Connection::open(path).expect("open the unindexed file");
        connection
            .execute(
                "UPDATE blob SET hash = ?1, data = ?2 WHERE id = ?3",
                rusqlite::params![&key.as_bytes()[..], bytes, id],
            )
            .expect("change the row behind the index");
        connection
            .execute_batch("PRAGMA writable_schema = ON")
            .expect("allow schema edits");
        connection
            .execute(
                "INSERT INTO sqlite_schema (type, name, tbl_name, rootpage, sql) VALUES ('index', ?1, 'blob', ?2, NULL)",
                rusqlite::params![INDEX, page],
            )
            .expect("restore the hash index");
        connection
            .execute(
                "UPDATE sqlite_schema SET sql = ?1 WHERE name = 'blob'",
                [strict],
            )
            .expect("restore the table's text");
        id
    }

    #[test]
    fn a_batch_over_a_hash_index_that_names_another_row_fails_and_keeps_that_row() {
        let (named, other, large) = (
            b"named payload".as_slice(),
            b"other payload".as_slice(),
            vec![7; 2000],
        );
        type Read = Result<Option<Vec<u8>>, PortErrorKind>;
        let refused: Read = Err(PortErrorKind::Refused);
        let legs: [(&str, &[u8], Option<i32>, Read); 3] = [
            ("another payload's row", other, None, refused.clone()),
            ("another key", named, None, Ok(Some(named.to_vec()))),
            (
                "another payload's row past the length limit",
                &large,
                Some(1000),
                refused,
            ),
        ];
        for (leg, bytes, limit, read) in legs {
            let key = if bytes == named {
                ContentHash::of(other)
            } else {
                ContentHash::of(bytes)
            };
            for (place, written) in [(0usize, 0u64), (1, 1), (2, 2)] {
                let at = compartment(64);
                let what = format!("{leg}, the named payload at place {place} of the batch");
                let name = format!(
                    "a_batch_over_a_misindexed_row_{}_{place}",
                    leg.replace([' ', '\''], "_")
                );
                let (dir, root) = stored(&name, at, named);
                let path = open(&root).path(at);
                let id = batch_misindex(&path, named, &key, bytes);
                let store = open(&root);
                let (first, second) = (numbered(1, 64), numbered(2, 64));
                match limit {
                    Some(limit) => {
                        let connection = open_file(&path).expect("open the file");
                        connection
                            .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, limit)
                            .expect("lower the length limit");
                        store.adopt(at, connection).expect("adopt the connection");
                    }
                    None => assert_eq!(store.get(at, &ContentHash::of(&first)), Ok(None)),
                }
                let (before, _) = changes(&store, at);
                let mut batch: Vec<&[u8]> = vec![&first, &second];
                batch.insert(place, named);
                let error = store
                    .put_batch(at, &batch)
                    .expect_err("the index names another row");
                assert_eq!(error.kind(), PortErrorKind::Unavailable, "{what}: {error}");
                let fault = store
                    .fault()
                    .expect("the failed check quarantines the handle");
                assert_eq!(fault.step, "check the written payload", "{what}: {fault}");
                let (after, outside) = changes(&store, at);
                assert_eq!(
                    after - before,
                    written,
                    "{what}: the batch writes the new rows ahead of the named payload and leaves the row the index \
                     names unwritten"
                );
                assert!(outside, "{what}: the failed batch ends its transaction");
                drop(store);
                let row: (Vec<u8>, Vec<u8>) = open_file(&path)
                    .expect("open the file")
                    .query_row("SELECT hash, data FROM blob WHERE id = ?1", [id], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    })
                    .expect("read the row by its id");
                assert_eq!(
                    row,
                    (key.as_bytes().to_vec(), bytes.to_vec()),
                    "{what}: the row the index names keeps its hash and its bytes"
                );
                assert_eq!(rows(&root, at), 1, "{what}: the batch stores no row");
                none_stored(&root, at, &[&first, &second], &what);
                assert_eq!(
                    open(&root)
                        .get(at, &ContentHash::of(named))
                        .map_err(|error| error.kind()),
                    read,
                    "{what}: a get of the named payload reads the row the index names and checks its bytes"
                );
                dir.finish();
            }
        }
    }

    #[test]
    fn a_log_hook_error_behind_a_batchs_commit_is_an_unknown_outcome_with_the_batch_committed() {
        let at = compartment(65);
        let (dir, root) = stored("a_log_hook_error_behind_a_batchs_commit", at, b"stored");
        let store = open(&root);
        let mut connection = open_file(&store.path(at)).expect("open the file");
        let hooked = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&hooked);
        connection
            .wal_hook(Some(move |_: &mut rusqlite::hooks::Wal, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_IOERR),
                    None,
                ))
            }))
            .expect("install the log hook");
        store
            .adopt(at, connection)
            .expect("adopt the hooked connection");
        let (first, second) = (numbered(1, 64), numbered(2, 64));
        let batch: [&[u8]; 3] = [&first, b"stored", &second];
        let error = store
            .put_batch(at, &batch)
            .expect_err("the log hook's error reaches the commit");
        assert_eq!(error.kind(), PortErrorKind::OutcomeUnknown, "{error}");
        assert_eq!(
            hooked.load(Ordering::SeqCst),
            1,
            "the commit ran the log hook once"
        );
        let fault = store
            .fault()
            .expect("the commit's error quarantines the handle");
        assert_eq!(fault.step, "commit the payload", "{fault}");
        let peer = open(&root);
        for bytes in batch {
            assert_eq!(
                peer.get(at, &ContentHash::of(bytes)),
                Ok(Some(bytes.to_vec())),
                "another handle reads the committed batch while its writer stays open"
            );
        }
        let error = store
            .put_batch(at, &[b"stored"])
            .expect_err("the handle stays quarantined");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        drop(peer);
        drop(store);
        dir.finish();
    }

    #[test]
    fn a_batch_runs_within_the_sql_text_length_of_the_base_statements() {
        const BASE_UPSERT: i32 = 137;
        const ADMISSION: i32 = 85;
        for limit in [BASE_UPSERT, ADMISSION] {
            let at = compartment(66);
            let name = format!("a_batch_within_sql_text_length_{limit}");
            let (dir, root) = stored(&name, at, b"stored");
            let store = open(&root);
            let connection = open_file(&store.path(at)).expect("open the file");
            let objects: i64 = connection
                .query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))
                .expect("load the schema");
            assert!(objects > 0);
            connection
                .set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_SQL_LENGTH, limit)
                .expect("lower the text length limit");
            store.adopt(at, connection).expect("adopt the connection");
            assert_eq!(
                store.put_batch(at, &[b"stored"]),
                Ok(vec![ContentHash::of(b"stored")]),
                "{limit}: a batch of a stored payload"
            );
            if limit == BASE_UPSERT {
                let (first, second) = (numbered(1, 64), numbered(2, 64));
                assert_eq!(
                    store.put(at, &first),
                    Ok(ContentHash::of(&first)),
                    "{limit}: a new put"
                );
                let batch: [&[u8]; 2] = [&second, b"stored"];
                assert_eq!(
                    store.put_batch(at, &batch),
                    Ok(hashes(&batch)),
                    "{limit}: a new batch"
                );
                let peer = open(&root);
                for bytes in [first.as_slice(), &second] {
                    assert_eq!(
                        peer.get(at, &ContentHash::of(bytes)),
                        Ok(Some(bytes.to_vec()))
                    );
                }
            }
            assert_eq!(store.fault(), None, "{limit}");
            drop(store);
            dir.finish();
        }
    }

    fn log_reading(path: &Path) -> (i64, i64, i64) {
        open_file(path)
            .expect("open a reading connection")
            .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .expect("read the log's frame count and mark")
    }

    fn whole(path: &Path) -> Vec<u8> {
        const MOST: u64 = 1 << 20;
        let found = fs::symlink_metadata(path).expect("read the entry");
        assert!(
            found.is_file() && found.len() <= MOST,
            "{path:?} is a regular file of at most {MOST} bytes"
        );
        fs::read(path).expect("read the file")
    }

    #[test]
    fn a_batchs_commit_runs_one_pass_and_a_failed_pass_is_the_batchs_answer() {
        use std::os::unix::fs::FileExt;
        use std::sync::atomic::AtomicBool;

        use crate::ErrorClass;

        const DENIED: &str = "copy the compartment's log failed: other error, code 23";
        const GATE: usize = 2 * 536;
        let at = compartment(68);
        let (dir, root) = stored("a_batchs_commit_runs_one_pass", at, b"stored");
        let store = open(&root);
        let path = store.path(at);
        let log = crate::file::sidecar(&path, "-wal");
        assert_eq!(
            store.put_batch(at, &[b"stored"]),
            Ok(vec![ContentHash::of(b"stored")]),
            "a batch of the stored payload makes the handle's first use"
        );
        let statements: [Arc<AtomicUsize>; 3] = Default::default();
        let denying = Arc::new(AtomicBool::new(false));
        let lengths: Arc<Mutex<Vec<u64>>> = Arc::default();
        {
            let (counts, denied) = (statements.clone(), Arc::clone(&denying));
            let (read, name) = (Arc::clone(&lengths), log.clone());
            let mut state = store.lock();
            state.threshold = 2;
            let entry = state.open.get_mut(&at).expect("the compartment is open");
            entry
                .connection
                .update_hook(Some(
                    move |_: rusqlite::hooks::Action, _: &str, table: &str, _: i64| {
                        if table == "blob" {
                            let length = fs::symlink_metadata(&name).map_or(0, |found| found.len());
                            read.lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .push(length);
                        }
                    },
                ))
                .expect("install the update hook");
            entry
                .connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    let AuthAction::Pragma {
                        pragma_name,
                        pragma_value: Some(mode),
                    } = context.action
                    else {
                        return Authorization::Allow;
                    };
                    if !pragma_name.eq_ignore_ascii_case("wal_checkpoint") {
                        return Authorization::Allow;
                    }
                    let modes = ["NOOP", "FULL", "TRUNCATE"];
                    if let Some(place) = modes
                        .iter()
                        .position(|name| mode.eq_ignore_ascii_case(name))
                    {
                        counts[place].fetch_add(1, Ordering::SeqCst);
                    }
                    if mode.eq_ignore_ascii_case("FULL") && denied.load(Ordering::SeqCst) {
                        return Authorization::Deny;
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
        }
        let ran = || {
            statements
                .each_ref()
                .map(|count| count.load(Ordering::SeqCst))
        };
        let written =
            || std::mem::take(&mut *lengths.lock().unwrap_or_else(PoisonError::into_inner));
        let new: Vec<Vec<u8>> = (0..9).map(|n| numbered(n, 400)).collect();
        assert!(
            new.iter().all(|bytes| bytes.len() < GATE)
                && new[..3].iter().map(Vec::len).sum::<usize>() >= GATE,
            "each new payload stays under the byte gate of {GATE} and the first batch's three reach it"
        );
        assert_eq!(
            fs::symlink_metadata(&log).map_or(0, |found| found.len()),
            0,
            "the log holds no byte ahead of the first batch that writes"
        );

        let first: [&[u8]; 4] = [&new[0], b"stored", &new[1], &new[2]];
        assert_eq!(store.put_batch(at, &first), Ok(hashes(&first)));
        assert_eq!(
            written(),
            [0, 0, 0],
            "beside the empty log the update hook reads a length of 0 as the connection writes each of the batch's three \
             rows"
        );
        assert_eq!(
            ran(),
            [1, 1, 0],
            "the batch's commit reads the log once and runs one full pass"
        );
        let (busy, frames, mark) = log_reading(&path);
        assert!(
            busy == 0 && frames >= 2 && mark == frames,
            "the pass behind the batch's commit copies every frame: {frames} frames, the mark at {mark}"
        );

        store.lock().bound = 1;
        let held = fs::symlink_metadata(&log).map_or(0, |found| found.len());
        assert!(
            held > 0,
            "the log holds the first batch's frames ahead of the batch at the bound"
        );
        let second: [&[u8]; 3] = [&new[3], &new[4], &new[5]];
        assert_eq!(store.put_batch(at, &second), Ok(hashes(&second)));
        store.lock().bound = crate::write::LOG_BOUND;
        assert_eq!(
            written(),
            [0, 0, 0],
            "at the bound the truncating pass ran ahead of the batch's first write: the log of {held} bytes holds \
             no byte as the connection writes each of the batch's three rows"
        );
        assert_eq!(
            ran(),
            [2, 2, 1],
            "at the bound the batch runs one truncating pass ahead of its write and one full pass behind its commit"
        );
        let (busy, frames, mark) = log_reading(&path);
        assert!(
            busy == 0 && frames >= 2 && mark == frames,
            "the pass behind the second batch's commit copies every frame: {frames} frames, the mark at {mark}"
        );

        let unwritten = whole(&path);
        let held = fs::symlink_metadata(&log).map_or(0, |found| found.len());
        denying.store(true, Ordering::SeqCst);
        let third: [&[u8]; 4] = [&new[6], &new[7], b"stored", &new[8]];
        let error = store
            .put_batch(at, &third)
            .expect_err("the denied pass fails its batch");
        assert!(
            held > 0 && written() == [held; 3],
            "under the bound a batch runs no truncating pass ahead of its write: the log keeps its {held} bytes as \
             the connection writes each of the batch's three rows"
        );
        assert_eq!(
            (error.kind(), error.detail()),
            (PortErrorKind::OutcomeUnknown, DENIED)
        );
        assert_eq!(
            ran(),
            [3, 3, 1],
            "the failed batch read the log once and ran the denied pass once"
        );
        let fault = store
            .fault()
            .expect("the failed pass quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            ("copy the compartment's log", ErrorClass::Other, 23)
        );
        let (busy, frames, mark) = log_reading(&path);
        assert!(
            busy == 0 && frames >= 2 && mark == 0,
            "the denied pass copies no frame of the failed batch's commit: {frames} frames, the mark at {mark}"
        );
        assert!(
            whole(&path) == unwritten,
            "the denied pass writes no page of the file"
        );
        for bytes in third {
            assert_eq!(
                store.get(at, &ContentHash::of(bytes)),
                Ok(Some(bytes.to_vec())),
                "each payload of the failed batch stands behind its commit"
            );
        }
        assert_eq!(rows(&root, at), 10, "the three batches stored nine rows");
        let refused = store
            .put_batch(at, &[b"later"])
            .expect_err("the quarantined handle refuses the next batch");
        assert_eq!(
            (refused.kind(), refused.detail()),
            (
                PortErrorKind::Unavailable,
                &*format!("the handle is quarantined by its first fault: {DENIED}")
            )
        );
        let kept = [whole(&path), whole(&log)];
        assert!(
            !kept[1].is_empty(),
            "the log holds the failed batch's frames"
        );
        drop(store);
        assert!(
            [whole(&path), whole(&log)] == kept,
            "the close behind the failed pass keeps the file's and the log's bytes"
        );

        let next = open(&root);
        assert_eq!(
            next.put_batch(at, &third),
            Ok(hashes(&third)),
            "a new handle's first batch of the failed batch's payloads is a repeat"
        );
        assert_eq!(
            whole(&log).len(),
            0,
            "the new handle's first use empties the log ahead of the batch's probes"
        );
        assert_eq!(rows(&root, at), 10, "the repeated batch stores no row");
        for bytes in &new {
            assert_eq!(
                next.get(at, &ContentHash::of(bytes)),
                Ok(Some(bytes.clone())),
                "every payload of the three batches reads back"
            );
        }

        let later = [numbered(9, 24), numbered(10, 24)];
        let fourth: [&[u8]; 3] = [&later[0], b"stored", &later[1]];
        assert_eq!(
            next.put_batch(at, &fourth),
            Ok(hashes(&fourth)),
            "a fourth batch commits two rows into the log, which the open handle keeps in place"
        );
        let retry = open(&root);
        let adopted = open_file(&path).expect("open the third handle's connection");
        retry.adopt(at, adopted).expect("adopt the connection");
        assert_eq!(
            super::first_use::warm(&retry, at, &ContentHash::of(&later[0])),
            later[0],
            "a read through the third handle's connection caches the page of the fourth batch's first row"
        );
        let place = whole(&log)
            .windows(later[0].len())
            .position(|window| window == later[0])
            .expect("a frame of the log holds the fourth batch's first payload");
        let changed = super::first_use::summed(&whole(&log), place, later[0].len());
        fs::OpenOptions::new()
            .write(true)
            .open(&log)
            .expect("open the log")
            .write_all_at(&changed, u64::try_from(place).expect("an offset fits u64"))
            .expect("change the payload's bytes in its frame");
        let fresh = open_file(&path).expect("open a fresh connection");
        let row = |connection: &rusqlite::Connection| -> Vec<u8> {
            connection
                .query_row(
                    "SELECT data FROM blob WHERE hash = ?1",
                    [&ContentHash::of(&later[0]).as_bytes()[..]],
                    |row| row.get(0),
                )
                .expect("read the row of the fourth batch's first payload")
        };
        assert_eq!(
            row(&fresh),
            changed,
            "the changed frame stands under the payload's hash"
        );
        assert_eq!(
            retry.put_batch(at, &fourth),
            Ok(hashes(&fourth)),
            "the fourth batch again, as the third handle's first use"
        );
        assert_eq!(
            row(&fresh),
            later[0],
            "the first use empties the log ahead of the batch's probes: the probe reads the changed row from the \
             file, and the batch writes the acknowledged bytes again"
        );
        assert!(
            !whole(&log).is_empty(),
            "the retried batch writes the changed row into the emptied log"
        );
        assert_eq!(rows(&root, at), 12, "the retried batch stores no row");
        for bytes in fourth {
            assert_eq!(
                retry.get(at, &ContentHash::of(bytes)),
                Ok(Some(bytes.to_vec())),
                "each payload of the fourth batch reads back through the handle that retried it"
            );
        }
        drop((retry, fresh));
        drop(next);
        dir.finish();
    }

    fn literal(hash: &ContentHash) -> String {
        let digits: String = hash
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("x'{digits}'")
    }

    /// The peer creates the trigger after `store.get` passes the schema check.
    #[test]
    fn a_batch_whose_last_write_removes_or_rewrites_an_earlier_row_fails_and_stores_none_of_it() {
        let payloads = [numbered(1, 64), numbered(2, 64), numbered(3, 64)];
        let batch: Vec<&[u8]> = payloads.iter().map(Vec::as_slice).collect();
        let last = literal(&ContentHash::of(batch[2]));
        let legs = [
            ("removes", "DELETE FROM blob"),
            ("rewrites", "UPDATE blob SET data = x'00'"),
        ];
        for (verb, change) in legs {
            for place in [0, 1] {
                let at = compartment(69);
                let what =
                    format!("a trigger {verb} the row at place {place} as the last row is written");
                let name = format!("a_batch_whose_last_write_{verb}_the_row_at_place_{place}");
                let (dir, root) = stored(&name, at, b"stored");
                let store = open(&root);
                assert_eq!(store.get(at, &ContentHash::of(batch[0])), Ok(None));
                let peer = open_file(&store.path(at)).expect("open the file");
                let earlier = literal(&ContentHash::of(batch[place]));
                peer.execute_batch(&format!(
                    "CREATE TRIGGER later AFTER INSERT ON blob WHEN NEW.hash = {last} \
                     BEGIN {change} WHERE hash = {earlier}; END;"
                ))
                .expect("create the trigger");
                let (before, _) = changes(&store, at);
                let answer = store.put_batch(at, &batch);
                let held: Vec<(Vec<u8>, Vec<u8>)> = peer
                    .prepare("SELECT hash, data FROM blob NOT INDEXED ORDER BY id")
                    .and_then(|mut statement| {
                        statement
                            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                            .collect()
                    })
                    .expect("read the rows through the peer");
                let error = match answer {
                    Err(error) => error,
                    Ok(answered) => panic!(
                        "{what}: the batch answers {} hashes and the file holds {} rows",
                        answered.len(),
                        held.len()
                    ),
                };
                assert_eq!(error.kind(), PortErrorKind::Unavailable, "{what}: {error}");
                let fault = store
                    .fault()
                    .expect("the failed check quarantines the handle");
                assert_eq!(fault.step, "check the written payload", "{what}: {fault}");
                let (after, outside) = changes(&store, at);
                assert_eq!(
                    after - before,
                    4,
                    "{what}: the check fails behind the three rows' writes and the trigger's change"
                );
                assert!(outside, "{what}: the failed batch ends its transaction");
                assert_eq!(
                    held,
                    [(
                        ContentHash::of(b"stored").as_bytes().to_vec(),
                        b"stored".to_vec()
                    )],
                    "{what}: the peer reads the stored row and no row of the batch"
                );
                drop((store, peer));
                dir.finish();
            }
        }
    }

    fn listed(connection: &rusqlite::Connection) -> Vec<(Vec<u8>, Vec<u8>)> {
        connection
            .prepare("SELECT hash, data FROM blob NOT INDEXED ORDER BY id")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .expect("read the file's rows")
    }

    /// The peer creates the trigger after `store.get` passes the schema check.
    #[test]
    fn a_batch_whose_write_removes_or_rewrites_a_row_its_first_probe_found_stored_fails_and_stores_none_of_it()
     {
        let new = numbered(1, 64);
        let kept = (
            ContentHash::of(b"stored").as_bytes().to_vec(),
            b"stored".to_vec(),
        );
        let legs = [
            ("removes", "DELETE FROM blob"),
            ("rewrites", "UPDATE blob SET data = x'00'"),
        ];
        let orders: [(&str, [&[u8]; 2]); 2] = [
            ("behind", [&new, b"stored"]),
            ("ahead of", [b"stored", &new]),
        ];
        for (verb, change) in legs {
            for (side, batch) in orders {
                let at = compartment(72);
                let what = format!(
                    "a trigger {verb} the stored row, {side} the new row in the batch, as the new row is written"
                );
                let name = format!(
                    "a_batch_whose_write_{verb}_the_stored_row_{}_its_new_row",
                    side.replace(' ', "_")
                );
                let (dir, root) = stored(&name, at, b"stored");
                let store = open(&root);
                assert_eq!(store.get(at, &ContentHash::of(&new)), Ok(None));
                let peer = open_file(&store.path(at)).expect("open the file");
                peer.execute_batch(&format!(
                    "CREATE TRIGGER later AFTER INSERT ON blob WHEN NEW.hash = {} \
                     BEGIN {change} WHERE hash = {}; END;",
                    literal(&ContentHash::of(&new)),
                    literal(&ContentHash::of(b"stored"))
                ))
                .expect("create the trigger");
                let (before, _) = changes(&store, at);
                let answer = store.put_batch(at, &batch);
                let held = listed(&peer);
                let error = match answer {
                    Err(error) => error,
                    Ok(answered) => panic!(
                        "{what}: the batch answers {} hashes and the file holds {} rows, the stored payload in {} \
                         of them",
                        answered.len(),
                        held.len(),
                        held.iter().filter(|row| **row == kept).count()
                    ),
                };
                assert_eq!(error.kind(), PortErrorKind::Unavailable, "{what}: {error}");
                let fault = store
                    .fault()
                    .expect("the failed check quarantines the handle");
                assert_eq!(fault.step, "check the written payload", "{what}: {fault}");
                let (after, outside) = changes(&store, at);
                assert_eq!(
                    after - before,
                    2,
                    "{what}: the check fails behind the new row's write and the trigger's change"
                );
                assert!(outside, "{what}: the failed batch ends its transaction");
                assert_eq!(
                    held,
                    std::slice::from_ref(&kept),
                    "{what}: the peer reads the stored row as it stood and no row of the batch"
                );
                drop((store, peer));
                dir.finish();
            }
        }
    }

    #[test]
    fn a_batch_fails_where_a_peer_removes_a_stored_row_between_its_first_probes_and_its_write_lock()
    {
        use rusqlite::hooks::TransactionOperation;
        use std::sync::atomic::AtomicBool;

        let at = compartment(74);
        let name = "a_peer_removes_a_stored_row_ahead_of_a_batchs_write_lock";
        let (dir, root) = stored(name, at, b"stored");
        let store = open(&root);
        let path = store.path(at);
        let new = numbered(1, 64);
        let hash = ContentHash::of(b"stored");
        let peer = open_file(&path).expect("open the file for the peer");
        let armed = Arc::new(AtomicBool::new(false));
        let begins = Arc::clone(&armed);
        let removed = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&removed);
        let mut connection = open_file(&path).expect("open the file");
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                let begin = TransactionOperation::Begin;
                if matches!(context.action, AuthAction::Transaction { operation } if operation == begin)
                    && begins.swap(false, Ordering::SeqCst)
                {
                    let rows = peer
                        .execute("DELETE FROM blob WHERE hash = ?1", [&hash.as_bytes()[..]])
                        .expect("the peer removes the stored row behind the batch's first probes");
                    counted.fetch_add(rows, Ordering::SeqCst);
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
        store.adopt(at, connection).expect("adopt the connection");
        let (before, _) = changes(&store, at);
        armed.store(true, Ordering::SeqCst);
        let answer = store.put_batch(at, &[&new, b"stored"]);
        assert_eq!(
            (armed.load(Ordering::SeqCst), removed.load(Ordering::SeqCst)),
            (false, 1),
            "the peer removed the stored row as the batch prepared its BEGIN"
        );
        let held = listed(&open_file(&path).expect("open the file for the read"));
        let error = match answer {
            Err(error) => error,
            Ok(answered) => panic!(
                "the batch answers {} hashes and the file holds {} rows, the stored payload in {} of them",
                answered.len(),
                held.len(),
                held.iter()
                    .filter(|(_, data)| data.as_slice() == b"stored")
                    .count()
            ),
        };
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store
            .fault()
            .expect("the failed check quarantines the handle");
        assert_eq!(fault.step, "check the written payload", "{fault}");
        let (after, outside) = changes(&store, at);
        assert_eq!(
            after - before,
            1,
            "the check fails behind the new row's write"
        );
        assert!(outside, "the failed batch ends its transaction");
        assert_eq!(
            held,
            Vec::new(),
            "the peer's delete stands and the failed batch stores no row"
        );
        drop(store);
        dir.finish();
    }
}

mod admission {
    use std::cell::{Cell, RefCell};
    use std::ffi::OsStr;
    use std::fs::{self, File, OpenOptions, Permissions};
    use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    use rusqlite::config::DbConfig;
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{CompartmentId, ContentHash};

    use super::scratch::{Scratch, listing};
    use super::{SCRATCH_BASE, compartment, created, fresh, made_store, open, stored};
    use crate::build::private;
    use crate::file::{log_entry, open_file, sidecar};
    use crate::{Durability, ErrorClass, FsBlobStore, OpenError};

    const PAYLOAD: &[u8] = b"the payload of the admitted file";
    const LATER: &[u8] = b"a payload put behind the admission";
    const LINKED_FILE: &str = "refuse a linked compartment's file";
    const WRITES: &str = "check that the files write";
    const BOUND: u64 = 32 + (4_096 * (u16::MAX as u64 - 8) + 4_062) * 536;

    fn long_log(log: &Path, len: u64) -> File {
        owner_file(log, b"");
        let sparse = OpenOptions::new().write(true).open(log);
        let sparse = sparse.expect("open the log");
        sparse.set_len(len).expect("set the log's length");
        assert_eq!(
            sparse.metadata().unwrap().blocks(),
            0,
            "the log is all holes"
        );
        sparse
    }

    fn log_length() -> PortError {
        answer(OpenError::Failed {
            step: "check the log's length",
            class: ErrorClass::Other,
            code: 0,
        })
    }

    fn answer(error: OpenError) -> PortError {
        let kind = match error {
            OpenError::Failed { .. } => PortErrorKind::Unavailable,
            _ => PortErrorKind::Refused,
        };
        PortError::new(kind, &format!("the compartment's file: {error}"))
    }

    fn linked() -> PortError {
        answer(OpenError::Unsupported { check: LINKED_FILE })
    }

    fn fixture(name: &str, draw: u128) -> (Scratch, PathBuf, CompartmentId, PathBuf) {
        let at = compartment(draw);
        let (dir, root) = stored(name, at, PAYLOAD);
        let file = root.join(crate::hex(at) + ".db");
        (dir, root, at, file)
    }

    fn reads(store: &FsBlobStore, at: CompartmentId, bytes: &[u8]) {
        assert_eq!(
            store.get(at, &ContentHash::of(bytes)),
            Ok(Some(bytes.to_vec())),
            "the handle reads the stored payload"
        );
    }

    fn links(path: &Path) -> u64 {
        fs::symlink_metadata(path)
            .expect("read the file's metadata")
            .nlink()
    }

    fn gone(path: &Path) -> bool {
        fs::symlink_metadata(path).is_err_and(|error| error.kind() == ErrorKind::NotFound)
    }

    fn owner_file(path: &Path, bytes: &[u8]) {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .expect("create an owner-only file");
        file.write_all(bytes).expect("write the file's bytes");
        file.set_permissions(Permissions::from_mode(0o600))
            .expect("set 0600");
    }

    fn linked_to(dir: &Scratch, file: &Path, name: PathBuf) -> PathBuf {
        let name = dir.made_file(name);
        fs::hard_link(file, &name).expect("link a second name to the file");
        name
    }

    #[derive(Clone, Copy)]
    enum Plant {
        Outside,
        Linked(&'static str),
        Pointing(&'static str),
        MaskedLog,
    }

    #[test]
    fn a_second_name_of_a_compartments_file_is_refused_and_every_name_stays() {
        let rows: [&[Plant]; 7] = [
            &[Plant::Outside],
            &[Plant::Linked("alias.db")],
            &[Plant::Linked(".new-x.db")],
            &[Plant::Linked(".new-1-2.db-wal")],
            &[Plant::Linked(".new-1-2.db"), Plant::Linked("alias.db")],
            &[Plant::Pointing(".new-3-4.db"), Plant::Linked("alias.db")],
            &[Plant::Linked("alias.db"), Plant::MaskedLog],
        ];
        for (row, plants) in rows.into_iter().enumerate() {
            let (dir, root, at, file) = fixture(&format!("a_second_name_is_refused_{row}"), 300);
            let outside = dir.owner_dir(dir.join("outside"));
            let planted: Vec<PathBuf> = plants
                .iter()
                .map(|plant| match *plant {
                    Plant::Outside => linked_to(&dir, &file, outside.join("copy.db")),
                    Plant::Linked(name) => linked_to(&dir, &file, root.join(name)),
                    Plant::Pointing(name) => {
                        let name = dir.made_file(root.join(name));
                        std::os::unix::fs::symlink(&file, &name).expect("link the private form");
                        name
                    }
                    Plant::MaskedLog => {
                        let log = sidecar(&file, "-wal");
                        owner_file(&log, b"");
                        mode(&log, 0o400);
                        log
                    }
                })
                .collect();
            let before = (listing(&root), listing(&outside));
            let store = open(&root);
            assert_eq!(
                store.get(at, &ContentHash::of(PAYLOAD)),
                Err(linked()),
                "row {row}: get"
            );
            assert_eq!(store.put(at, LATER), Err(linked()), "row {row}: put");
            assert_eq!(store.fault(), None, "row {row}: the refusal sets no fault");
            assert!(
                (listing(&root), listing(&outside)) == before,
                "row {row}: every name and byte stays as found"
            );
            for name in &planted {
                fs::remove_file(name).expect("remove a planted name");
            }
            reads(&store, at, PAYLOAD);
            drop(store);
            dir.finish();
        }
    }

    thread_local! {
        static REMOVALS: Cell<usize> = const { Cell::new(0) };
        static FAIL_AT: Cell<Option<usize>> = const { Cell::new(None) };
        static REMOVED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    fn counted_removal(path: &Path) -> std::io::Result<()> {
        let removal = REMOVALS.replace(REMOVALS.get() + 1);
        if FAIL_AT.get() == Some(removal) {
            return Err(std::io::Error::from_raw_os_error(5));
        }
        fs::remove_file(path)
    }

    fn peer_removal(path: &Path) -> std::io::Result<()> {
        REMOVED.with_borrow_mut(|removed| removed.push(path.to_path_buf()));
        fs::remove_file(path)?;
        fs::remove_file(path)
    }

    #[test]
    fn a_builders_leftover_names_are_swept_at_the_first_open() {
        let rows: [(&[&str], bool, bool); 5] = [
            (&[".new-5-0.db"], false, false),
            (&[".new-5-0.db"], true, false),
            (&[".new-5-0.db", ".new-6-1.db"], false, false),
            (&[".new-5-0.db", ".new-6-1.db"], true, false),
            (&[".new-5-0.db"], false, true),
        ];
        for (row, (names, by_put, peer)) in rows.into_iter().enumerate() {
            let (dir, root, at, file) = fixture(&format!("leftovers_are_swept_{row}"), 301);
            let leftovers: Vec<PathBuf> = names
                .iter()
                .map(|name| linked_to(&dir, &file, root.join(name)))
                .collect();
            let other = dir.made_database(root.join(".new-7-0.db"));
            owner_file(&other, b"a private file of no published name");
            owner_file(&sidecar(&other, "-wal"), b"its log");
            let kept = [
                fs::read(&other).expect("read the private file"),
                fs::read(sidecar(&other, "-wal")).expect("read its log"),
            ];
            assert_eq!(links(&file), 1 + names.len() as u64, "row {row}");
            let mut store = open(&root);
            if peer {
                store.remove = peer_removal;
            }
            if by_put {
                assert_eq!(
                    store.put(at, LATER),
                    Ok(ContentHash::of(LATER)),
                    "row {row}"
                );
                reads(&store, at, LATER);
            } else {
                reads(&store, at, PAYLOAD);
            }
            assert!(leftovers.iter().all(|name| gone(name)), "row {row}: swept");
            assert_eq!(links(&file), 1, "row {row}: the file keeps one name");
            assert_eq!(store.fault(), None, "row {row}");
            if peer {
                assert_eq!(REMOVED.take(), leftovers, "row {row}: the peer's removal");
            }
            reads(&store, at, PAYLOAD);
            assert_eq!(
                [
                    fs::read(&other).expect("read the private file"),
                    fs::read(sidecar(&other, "-wal")).expect("read its log"),
                ],
                kept,
                "row {row}: a private file of no published name and its log keep their bytes"
            );
            drop(store);
            dir.finish();
        }
    }

    #[test]
    fn a_refusal_that_changes_nothing_answers_ahead_of_the_sweep() {
        let rows = [
            ("mode bits", answer(OpenError::ModeBits)),
            (
                "journal",
                answer(OpenError::Unsupported {
                    check: "refuse a rollback journal",
                }),
            ),
            (
                "log without its write bit",
                answer(OpenError::Unsupported { check: WRITES }),
            ),
            ("log past the bound", log_length()),
            (
                "linked engine file",
                answer(OpenError::Unsupported {
                    check: "refuse a linked engine file",
                }),
            ),
        ];
        for (row, expected) in rows {
            let (dir, root, at, file) = fixture(&format!("ahead_of_the_sweep_{row}"), 311);
            let leftover = linked_to(&dir, &file, root.join(".new-5-0.db"));
            let (log, journal) = (sidecar(&file, "-wal"), sidecar(&file, "-journal"));
            let outside = dir.owner_dir(dir.join("outside"));
            let second = outside.join("log");
            match row {
                "mode bits" => mode(&file, 0o640),
                "journal" => owner_file(&journal, b"a rollback journal"),
                "log without its write bit" => {
                    framed(&file);
                    mode(&log, 0o400);
                }
                "log past the bound" => drop(long_log(&log, BOUND + 536)),
                "linked engine file" => {
                    owner_file(&log, b"");
                    linked_to(&dir, &log, second.clone());
                }
                other => panic!("no plant for the row {other}"),
            }
            let before = (listing(&root), listing(&outside));
            let store = open(&root);
            assert_eq!(
                store.get(at, &ContentHash::of(PAYLOAD)),
                Err(expected),
                "{row}"
            );
            assert_eq!(store.fault(), None, "{row}");
            assert!(
                (listing(&root), listing(&outside)) == before,
                "{row}: the leftover and every byte stay"
            );
            match row {
                "mode bits" => mode(&file, 0o600),
                "journal" => fs::remove_file(&journal).expect("remove the journal"),
                "log without its write bit" => mode(&log, 0o600),
                "log past the bound" => fs::remove_file(&log).expect("remove the long log"),
                "linked engine file" => {
                    fs::remove_file(&second).expect("remove the log's second name")
                }
                other => panic!("no clean-up for the row {other}"),
            }
            reads(&store, at, PAYLOAD);
            assert!(
                gone(&leftover),
                "{row}: the sweep runs once the refusal ends"
            );
            assert_eq!(links(&file), 1, "{row}");
            drop(store);
            dir.finish();
        }
    }

    #[test]
    fn a_sweep_stopped_at_a_removal_is_finished_by_the_next_handle() {
        for failed in [0, 1] {
            let (dir, root, at, file) = fixture(&format!("a_sweep_stopped_at_{failed}"), 302);
            let leftovers =
                [".new-5-0.db", ".new-6-1.db"].map(|name| linked_to(&dir, &file, root.join(name)));
            let mut store = open(&root);
            store.remove = counted_removal;
            REMOVALS.set(0);
            FAIL_AT.set(Some(failed));
            let answered = store.get(at, &ContentHash::of(PAYLOAD));
            FAIL_AT.set(None);
            assert_eq!(
                answered,
                Err(answer(OpenError::Failed {
                    step: "remove a builder's private name",
                    class: ErrorClass::Io,
                    code: 5,
                })),
                "removal {failed} fails"
            );
            assert_eq!(
                REMOVALS.get(),
                failed + 1,
                "no removal behind the failed one"
            );
            assert_eq!(store.fault(), None, "a failed removal sets no fault");
            let left = leftovers.iter().filter(|name| !gone(name)).count();
            assert_eq!(
                left,
                2 - failed,
                "removal {failed}: the names behind it stay"
            );
            assert_eq!(links(&file), 1 + left as u64);
            drop(store);
            let next = open(&root);
            reads(&next, at, PAYLOAD);
            assert!(
                leftovers.iter().all(|name| gone(name)),
                "the next handle sweeps"
            );
            assert_eq!(links(&file), 1, "the file keeps one name");
            drop(next);
            dir.finish();
        }
    }

    #[test]
    fn a_builder_passes_where_its_private_name_is_gone_behind_the_link() {
        let at = compartment(303);
        let dir = fresh("a_builder_passes_where_its_private_name_is_gone");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let mut store = created(&dir, &root, Durability::Full);
        store.remove = peer_removal;
        assert_eq!(store.put(at, PAYLOAD), Ok(ContentHash::of(PAYLOAD)));
        assert_eq!(store.fault(), None);
        reads(&store, at, PAYLOAD);
        let removed = REMOVED.take();
        assert_eq!(removed.len(), 1, "the builder removes one name");
        let name = removed[0].file_name().expect("a removed name");
        assert!(
            private(name),
            "the removed name {name:?} has the private form"
        );
        let pid = format!(".new-{}-", std::process::id());
        assert!(
            name.to_str().is_some_and(|name| name.starts_with(&pid)),
            "{name:?} names this process"
        );
        let names: Vec<_> = fs::read_dir(&root)
            .expect("list the root")
            .map(|entry| entry.expect("read an entry").file_name())
            .collect();
        assert!(
            names.iter().all(|name| !private(name)),
            "the root holds no private name: {names:?}"
        );
        assert_eq!(
            removed[0].parent(),
            Some(root.as_path()),
            "the builder removes a name of the root"
        );
        drop(store);
        dir.finish();
    }

    const KILLED: &str = "TOD_BLOB_FS_KILLED_BUILDER_ROOT";
    const LINKED: &str = "tod-blob-fs-builder linked";
    const KILLED_CASE: &str = "tests::admission::a_builder_killed_behind_its_link_leaves_a_name_that_the_next_open_sweeps";

    fn report_and_wait(path: &Path) -> std::io::Result<()> {
        let mut out = std::io::stdout();
        writeln!(out, "{LINKED} {}", path.display()).expect("report the link");
        out.flush().expect("flush the report");
        let _ = std::io::stdin().read(&mut [0]);
        std::process::exit(1);
    }

    fn killed_root() -> Option<PathBuf> {
        let named = std::env::var_os(KILLED)?;
        let base = fs::canonicalize(SCRATCH_BASE).expect("resolve the scratch base");
        let resolved = fs::canonicalize(&named).expect("resolve the child's root");
        assert!(
            resolved.starts_with(&base) && resolved != base,
            "the child's root {resolved:?} lies beneath the scratch base {base:?}"
        );
        Some(PathBuf::from(named))
    }

    #[test]
    fn a_builder_killed_behind_its_link_leaves_a_name_that_the_next_open_sweeps() {
        let at = compartment(304);
        if let Some(root) = killed_root() {
            let mut store = open(&root);
            store.remove = report_and_wait;
            let answered = store.put(at, PAYLOAD);
            panic!("the child's put returned behind its removal seam: {answered:?}");
        }
        let dir = fresh("a_builder_killed_behind_its_link");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        drop(created(&dir, &root, Durability::Full));
        let mut child = Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", KILLED_CASE, "--nocapture", "--test-threads=1"])
            .env(KILLED, &root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the child");
        let pid = child.id();
        let private = dir.made_database(root.join(format!(".new-{pid}-0.db")));
        let stdout = child.stdout.take().expect("the child's output");
        let reported = BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .find_map(|line| line.find(LINKED).map(|at| line[at..].to_owned()));
        child.kill().expect("kill the child");
        let status = child.wait().expect("wait for the child");
        assert_eq!(
            reported,
            Some(format!("{LINKED} {}", private.display())),
            "the child reports its removal"
        );
        assert_eq!(status.signal(), Some(9), "signal 9 ends the child");
        let file = root.join(crate::hex(at) + ".db");
        let (published, held) = (
            fs::symlink_metadata(&file).expect("read the published file"),
            fs::symlink_metadata(&private).expect("read the private name"),
        );
        assert_eq!(published.nlink(), 2, "the published file counts two names");
        assert_eq!(
            (published.dev(), published.ino()),
            (held.dev(), held.ino()),
            "the private name shares the published file's inode"
        );
        let next = open(&root);
        assert_eq!(next.get(at, &ContentHash::of(PAYLOAD)), Ok(None));
        assert!(gone(&private), "the next handle sweeps the private name");
        assert_eq!(links(&file), 1, "the file keeps one name");
        assert_eq!(next.put(at, PAYLOAD), Ok(ContentHash::of(PAYLOAD)));
        reads(&next, at, PAYLOAD);
        drop(next);
        dir.finish();
    }

    #[test]
    fn a_private_name_removed_behind_the_metadata_read_passes() {
        let (dir, root, at, file) = fixture("a_private_name_removed_behind_the_read", 305);
        let leftover = linked_to(&dir, &file, root.join(".new-8-0.db"));
        let store = open(&root);
        let read = fs::symlink_metadata(&file).expect("read the file's metadata");
        assert_eq!(read.nlink(), 2);
        fs::remove_file(&leftover).expect("the builder removes its private name");
        assert_eq!(store.leftovers(&file, &read), Ok(Vec::new()));
        let leftover = linked_to(&dir, &file, leftover);
        let read = fs::symlink_metadata(&file).expect("read the file's metadata");
        fs::remove_file(&leftover).expect("the builder removes its private name");
        let alias = linked_to(&dir, &file, root.join("alias.db"));
        let before = listing(&root);
        assert_eq!(
            store.leftovers(&file, &read),
            Err(OpenError::Unsupported { check: LINKED_FILE }),
            "a second name linked behind the read is refused"
        );
        assert!(listing(&root) == before, "the refusal removes nothing");
        fs::remove_file(&alias).expect("remove the second name");
        let leftover = linked_to(&dir, &file, leftover);
        let read = fs::symlink_metadata(&file).expect("read the file's metadata");
        fs::remove_file(&leftover).expect("the builder removes its private name");
        let copy = dir.made_file(root.join("copy.db"));
        fs::copy(&file, &copy).expect("copy the compartment's file");
        fs::rename(&copy, &file).expect("put the copy at the compartment's name");
        let again = fs::symlink_metadata(&file).expect("read the copy's metadata");
        assert_eq!(again.nlink(), 1, "the copy counts one name");
        assert_ne!(again.ino(), read.ino(), "the copy is another inode");
        let before = listing(&root);
        assert_eq!(
            store.leftovers(&file, &read),
            Err(OpenError::Unsupported { check: LINKED_FILE }),
            "a file replaced behind the read is refused by its identity"
        );
        assert!(listing(&root) == before, "the refusal removes nothing");
        reads(&store, at, PAYLOAD);
        drop(store);
        dir.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_private_name_past_the_path_bound_answers_the_metadata_step_and_stays() {
        const PATH_BOUND: usize = 4095;
        let (dir, root, at, file) = fixture("a_private_name_past_the_path_bound", 312);
        let name = format!(".new-1-{}.db", "0".repeat(60));
        assert!(private(OsStr::new(&name)), "{name} has the private form");
        let leftover = linked_to(&dir, &file, root.join(&name));
        let journal = crate::hex(at).len() + ".db-journal".len();
        let far = super::deep(&dir, PATH_BOUND - journal - 1 - "/root".len()).join("root");
        assert!(
            far.as_os_str().len() + 1 + journal == PATH_BOUND
                && far.as_os_str().len() + 1 + name.len() > PATH_BOUND,
            "under the far root the file's longest engine name fits the path bound and the private name passes it"
        );
        fs::rename(&root, &far).expect("move the root under the deep directory");
        let store = open(&far);
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Err(answer(OpenError::Failed {
                step: "read a compartment file's metadata",
                class: ErrorClass::Io,
                code: 36,
            })),
            "the open answers the failed metadata read of the private name at its step"
        );
        drop(store);
        fs::rename(&far, &root).expect("move the root back");
        assert_eq!(links(&file), 2, "the private name stays");
        let next = open(&root);
        reads(&next, at, PAYLOAD);
        assert!(
            gone(&leftover),
            "at the short root the next handle sweeps the private name"
        );
        drop(next);
        dir.finish();
    }

    #[test]
    fn a_private_name_has_the_builders_form() {
        use std::os::unix::ffi::OsStrExt;
        for name in [".new-1-0.db", ".new-12345-67.db"] {
            assert!(private(OsStr::new(name)), "{name} has the form");
        }
        let unformed: [&[u8]; 14] = [
            b".new-x-0.db",
            b".new-1-y.db",
            b".new-\xd9\xa1-0.db",
            b".new-1-0.db-wal",
            b".new-1-0.db.old",
            b".new--0.db",
            b".new-1-.db",
            b".new-1.db",
            b".new-+1-0.db",
            b".new-1--2.db",
            b".old-1-0.db",
            b"new-1-0.db",
            b"x.new-1-0.db",
            b".new-1-0\xff.db",
        ];
        for name in unformed {
            let name = OsStr::from_bytes(name);
            assert!(!private(name), "{name:?} lacks the form");
        }
    }

    /// `framed` disables the peer's close checkpoint so the WAL beside `file` retains the committed frames for `LATER`.
    fn framed(file: &Path) {
        let peer = open_file(file).expect("open the peer's connection");
        peer.execute(
            "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
            rusqlite::params![&ContentHash::of(LATER).as_bytes()[..], LATER],
        )
        .expect("commit a payload as the peer");
        peer.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("hold the peer's close checkpoint");
        drop(peer);
        let log = fs::symlink_metadata(sidecar(file, "-wal")).expect("read the log");
        assert!(log.len() > 0, "the log holds the peer's frames");
    }

    fn mode(path: &Path, bits: u32) {
        fs::set_permissions(path, Permissions::from_mode(bits)).expect("set a mode");
    }

    #[test]
    fn a_log_that_holds_frames_without_its_read_bit_is_refused() {
        let (dir, root, at, file) = fixture("a_log_without_its_read_bit", 306);
        framed(&file);
        let log = sidecar(&file, "-wal");
        let frames = fs::read(&log).expect("read the log's frames");
        mode(&log, 0o200);
        let before = listing(&root);
        let store = open(&root);
        let refused = answer(OpenError::Unsupported { check: WRITES });
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Err(refused.clone())
        );
        assert_eq!(store.put(at, b"refused"), Err(refused));
        assert_eq!(store.fault(), None);
        assert!(
            listing(&root) == before,
            "the log and the file stay as found"
        );
        mode(&log, 0o600);
        assert_eq!(
            fs::read(&log).expect("read the log"),
            frames,
            "the log keeps its frames"
        );
        let index = sidecar(&file, "-shm");
        let held = fs::symlink_metadata(&index).expect("read the index").len();
        assert!(held > 0, "the index holds bytes");
        let index_bytes = fs::read(&index).expect("read the index before the refusal");
        mode(&index, 0o200);
        let opens = File::open(&index).is_ok();
        if opens {
            macro_rules! arm {
                () => {
                    "tests::admission::a_log_that_holds_frames_without_its_read_bit_is_refused: an index without its read bit at the engine's open: the process reads a file without its read bit"
                };
            }
            let waived = std::env::var("TOD_P1_WAIVED_ARMS")
                .is_ok_and(|keys| keys.split(',').any(|key| key.trim() == "denied-open"));
            assert!(
                waived,
                concat!(
                    "TOD_P1_WAIVED_ARMS does not list the key denied-open: ",
                    arm!()
                )
            );
            eprintln!(concat!("passed over: ", arm!()));
        } else {
            let unreadable = listing(&root);
            assert_eq!(
                store.get(at, &ContentHash::of(PAYLOAD)),
                Err(answer(OpenError::Failed {
                    step: "set the synchronous level",
                    class: ErrorClass::Other,
                    code: 14,
                })),
                "an index without its read bit reaches the engine, whose open fails"
            );
            assert_eq!(store.fault(), None);
            assert!(listing(&root) == unreadable, "the files stay as found");
        }
        mode(&index, 0o600);
        assert_eq!(fs::read(&index).unwrap(), index_bytes);
        if opens {
            mode(&index, 0o200);
            let unreadable = listing(&root);
            assert_eq!(
                store.get(at, &ContentHash::of(PAYLOAD)),
                Ok(Some(PAYLOAD.to_vec())),
                "an index without its read bit reaches the engine, which opens it for this process"
            );
            assert_eq!(store.fault(), None);
            assert!(listing(&root) == unreadable, "the files stay as found");
            mode(&index, 0o600);
        }
        reads(&store, at, LATER);
        reads(&store, at, PAYLOAD);
        drop(store);
        dir.finish();
    }

    #[test]
    fn the_admission_checks_run_before_the_engine_opens_the_file() {
        macro_rules! arm {
            () => {
                "tests::admission::the_admission_checks_run_before_the_engine_opens_the_file: the checks ahead of the engine's failed open: the process reads a file without its read bit"
            };
        }
        let probe = fresh("the_admission_checks_run_before_the_open_probe");
        let denied = probe.made_file(probe.join("denied"));
        owner_file(&denied, b"probe");
        mode(&denied, 0o200);
        let reads_unreadable = File::open(&denied).is_ok();
        probe.finish();
        let failed_open = answer(OpenError::Failed {
            step: "open a compartment's file",
            class: ErrorClass::Other,
            code: 14,
        });
        let rows: [(&str, PortError); 4] = [
            ("alone", failed_open.clone()),
            ("second name", linked()),
            ("log", answer(OpenError::Unsupported { check: WRITES })),
            ("leftover", failed_open),
        ];
        for (row, expected) in rows {
            let (dir, root, at, file) =
                fixture(&format!("the_checks_run_before_the_open_{row}"), 307);
            if reads_unreadable {
                let waived = std::env::var("TOD_P1_WAIVED_ARMS")
                    .is_ok_and(|keys| keys.split(',').any(|key| key.trim() == "denied-open"));
                assert!(
                    waived,
                    concat!(
                        "TOD_P1_WAIVED_ARMS does not list the key denied-open: ",
                        arm!()
                    )
                );
                eprintln!(concat!("passed over: ", arm!()));
                reads(&open(&root), at, PAYLOAD);
                dir.finish();
                return;
            }
            let log = sidecar(&file, "-wal");
            let mut frames = None;
            let planted = match row {
                "second name" => Some(linked_to(&dir, &file, root.join("alias.db"))),
                "leftover" => Some(linked_to(&dir, &file, root.join(".new-9-0.db"))),
                "log" => {
                    framed(&file);
                    frames = Some(fs::read(&log).unwrap());
                    mode(&log, 0o200);
                    None
                }
                _ => None,
            };
            let main_bytes = fs::read(&file).unwrap();
            mode(&file, 0o200);
            let before = listing(&root);
            let store = open(&root);
            assert_eq!(
                store.get(at, &ContentHash::of(PAYLOAD)),
                Err(expected),
                "{row}"
            );
            assert_eq!(store.fault(), None, "{row}");
            if row == "leftover" {
                assert!(planted.as_deref().is_some_and(gone), "the sweep stands");
                assert_eq!(links(&file), 1);
            } else {
                assert!(
                    listing(&root) == before,
                    "{row}: every name and byte as found"
                );
                if let Some(name) = &planted {
                    fs::remove_file(name).expect("remove the second name");
                }
            }
            mode(&file, 0o600);
            assert_eq!(fs::read(&file).unwrap(), main_bytes);
            if let Some(frames) = frames {
                mode(&log, 0o600);
                assert_eq!(fs::read(&log).unwrap(), frames);
                reads(&store, at, LATER);
            }
            reads(&store, at, PAYLOAD);
            drop(store);
            dir.finish();
        }
    }

    const LINKED_ENGINE: &str = "refuse a linked engine file";
    const ENTRIES: [&str; 5] = [
        "pipe",
        "directory",
        "file link",
        "device link",
        "second name",
    ];

    /// For `"second name"`, `plant` keeps `log` in place and adds a hard link. For other rows, `plant` moves any
    /// existing `log` to `aside` before creating the test entry.
    fn plant(
        dir: &Scratch,
        log: &Path,
        aside: &Path,
        row: &str,
    ) -> (OpenError, Option<File>, Option<PathBuf>) {
        if row == "second name" {
            let second = linked_to(dir, log, dir.join("second"));
            return (
                OpenError::Unsupported {
                    check: LINKED_ENGINE,
                },
                None,
                Some(second),
            );
        }
        if fs::symlink_metadata(log).is_ok() {
            fs::rename(log, aside).expect("move the log aside");
        }
        let mut held = None;
        match row {
            "pipe" => {
                let made = Command::new("mkfifo").arg(log).status();
                assert!(made.expect("mkfifo runs").success(), "a named pipe");
                let pipe = OpenOptions::new().read(true).write(true).open(log);
                held = Some(pipe.expect("hold the named pipe open"));
            }
            "directory" => fs::create_dir(log).expect("make a directory"),
            "file link" => {
                std::os::unix::fs::symlink(dir.join("target"), log).expect("link to a file");
            }
            _ => std::os::unix::fs::symlink("/dev/null", log).expect("link to a device"),
        }
        (OpenError::NotRegularFile, held, None)
    }

    fn unplant(log: &Path, aside: &Path, row: &str, second: Option<PathBuf>) {
        match (row, second) {
            (_, Some(second)) => fs::remove_file(second).expect("remove the second name"),
            ("directory", _) => fs::remove_dir(log).expect("remove the directory"),
            _ => fs::remove_file(log).expect("remove the planted entry"),
        }
        if fs::symlink_metadata(aside).is_ok() {
            fs::rename(aside, log).expect("restore the log");
        }
    }

    #[test]
    fn an_entry_at_the_logs_name_that_is_no_sound_log_is_refused_at_the_first_put() {
        let (dir, root, at, file) = fixture("an_entry_at_the_logs_name_is_refused", 308);
        let log = sidecar(&file, "-wal");
        let aside = dir.made_file(dir.join("aside"));
        let target = dir.made_file(dir.join("target"));
        owner_file(&target, b"a regular file beside the root");
        for row in ENTRIES {
            let store = open(&root);
            let connection = open_file(&file).expect("open the connection");
            store.adopt(at, connection).expect("adopt the connection");
            let (refusal, held, second) = plant(&dir, &log, &aside, row);
            let before = (listing(&root), listing(&dir));
            assert_eq!(store.put(at, LATER), Err(answer(refusal.clone())), "{row}");
            assert_eq!(
                store.put(at, LATER),
                Err(answer(refusal.clone())),
                "{row}: the next put judges the entry again"
            );
            assert_eq!(store.fault(), None, "{row}: the refusal sets no fault");
            assert!(
                (listing(&root), listing(&dir)) == before,
                "{row}: every name and byte as found"
            );
            let payload = super::first_use::warm(&store, at, &ContentHash::of(PAYLOAD));
            assert_eq!(
                payload, PAYLOAD,
                "{row}: the connection reads the stored payload"
            );
            assert_eq!(
                store.get(at, &ContentHash::of(PAYLOAD)),
                Err(answer(refusal)),
                "{row}: a get runs the owed block and meets the entry"
            );
            drop(held);
            unplant(&log, &aside, row, second);
            assert_eq!(store.put(at, LATER), Ok(ContentHash::of(LATER)), "{row}");
            reads(&store, at, LATER);
            if row == "second name" {
                let behind: &[u8] = b"a payload put behind the first use";
                let second = linked_to(&dir, &log, dir.join("second"));
                assert_eq!(
                    store.put(at, behind),
                    Ok(ContentHash::of(behind)),
                    "a put behind the first use judges no entry at the log's name"
                );
                fs::remove_file(second).expect("remove the second name");
                reads(&store, at, behind);
            }
            drop(store);
        }
        dir.finish();
    }

    #[test]
    fn the_logs_entry_is_judged_before_its_open_and_compared_behind_it() {
        let (dir, root, at, file) = fixture("the_logs_entry_is_judged_before_its_open", 309);
        let log = dir.made_file(sidecar(&file, "-wal"));
        let aside = dir.made_file(dir.join("aside"));
        let target = dir.made_file(dir.join("target"));
        owner_file(&target, b"a regular file beside the root");
        let calls = Cell::new(0);
        let opener = |path: &Path| {
            calls.set(calls.get() + 1);
            File::options().read(true).write(true).open(path)
        };
        owner_file(&log, b"");
        for row in ENTRIES {
            calls.set(0);
            let (refusal, held, second) = plant(&dir, &log, &aside, row);
            let before = (listing(&root), listing(&dir));
            assert_eq!(log_entry(&log, opener).err(), Some(refusal), "{row}");
            assert_eq!(calls.get(), 0, "{row}: the refusal opens nothing");
            assert!(
                (listing(&root), listing(&dir)) == before,
                "{row}: every name and byte as found"
            );
            drop(held);
            unplant(&log, &aside, row, second);
        }
        let replacement = dir.made_file(dir.join("replacement"));
        owner_file(&replacement, b"");
        let replaced = log_entry(&log, |path| {
            fs::rename(&replacement, path).expect("replace the entry inside the open");
            opener(path)
        });
        assert_eq!(
            replaced.err(),
            Some(OpenError::NotRegularFile),
            "a replaced entry"
        );
        let directory = log_entry(&log, |path| {
            fs::rename(path, &aside)?;
            fs::create_dir(path)?;
            opener(path)
        });
        fs::remove_dir(&log).expect("remove the replacement directory");
        fs::rename(&aside, &log).expect("restore the regular log");
        assert_eq!(directory.err(), Some(OpenError::NotRegularFile));
        fs::remove_file(&log).expect("remove the log");
        let made = log_entry(&log, |path| {
            owner_file(path, b"");
            opener(path)
        });
        assert_eq!(
            made.err(),
            Some(OpenError::NotRegularFile),
            "an entry made inside the open"
        );
        calls.set(0);
        let sound = log_entry(&log, opener).map(|opened| opened.map(|log| log.metadata()));
        let inode = fs::symlink_metadata(&log).expect("read the log").ino();
        assert!(
            matches!(sound, Ok(Ok(Ok(ref opened))) if opened.ino() == inode),
            "a sound log opens: {sound:?}"
        );
        assert_eq!(calls.get(), 1);
        fs::remove_file(&log).expect("remove the log");
        let absent = log_entry(&log, opener);
        assert!(
            matches!(absent, Ok(Err(ref error)) if error.raw_os_error() == Some(2)),
            "an absent log answers the open's error: {absent:?}"
        );
        let store = open(&root);
        let connection = open_file(&file).expect("open the connection");
        store.adopt(at, connection).expect("adopt the connection");
        fs::rename(&log, &aside).expect("move the log aside");
        let answered = store
            .put(at, LATER)
            .expect_err("the log is absent at the first use");
        assert_eq!(answered.kind(), PortErrorKind::Unavailable, "{answered}");
        let fault = store.fault().expect("an absent log quarantines the handle");
        assert_eq!(
            (fault.step, fault.class, fault.code),
            ("sync the compartment's log", ErrorClass::Io, 2),
            "{fault}"
        );
        fs::rename(&aside, &log).expect("restore the log");
        let payload = super::first_use::warm(&store, at, &ContentHash::of(PAYLOAD));
        assert_eq!(payload, PAYLOAD, "the connection reads the stored payload");
        let read = store
            .get(at, &ContentHash::of(PAYLOAD))
            .map_err(|error| error.detail().to_owned());
        assert_eq!(
            read,
            Err(format!(
                "the handle is quarantined by its first fault: {fault}"
            )),
            "a get of the compartment whose block failed answers the quarantine"
        );
        drop(store);
        dir.finish();
    }

    #[test]
    fn a_log_past_the_frame_bound_is_refused_ahead_of_the_engine() {
        let (dir, root, at, file) = fixture("a_log_past_the_frame_bound", 310);
        let log = sidecar(&file, "-wal");
        let sparse = long_log(&log, BOUND + 536);
        let before = listing(&root);
        use std::os::unix::fs::FileExt;
        sparse.write_all_at(&[1], BOUND).unwrap();
        sparse.sync_data().unwrap();
        assert!(
            listing(&root) != before,
            "a write into a hole is observable"
        );
        sparse.set_len(0).unwrap();
        sparse.set_len(BOUND + 536).unwrap();
        assert!(listing(&root) == before);
        let store = open(&root);
        let refused = log_length();
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Err(refused.clone())
        );
        assert_eq!(store.put(at, LATER), Err(refused.clone()));
        assert_eq!(store.fault(), None);
        assert!(
            listing(&root) == before,
            "the file and the log stay as found"
        );
        let main_bytes = fs::read(&file).unwrap();
        mode(&file, 0o200);
        let unreadable = listing(&root);
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Err(refused.clone()),
            "the log's length answers ahead of the engine's failed open of a file at 0200"
        );
        assert!(listing(&root) == unreadable, "the files stay as found");
        mode(&file, 0o640);
        assert_eq!(fs::read(&file).unwrap(), main_bytes);
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Err(answer(OpenError::ModeBits)),
            "a group bit answers ahead of the log's length"
        );
        mode(&file, 0o600);
        let journal = sidecar(&file, "-journal");
        owner_file(&journal, b"a rollback journal");
        let journaled = listing(&root);
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Err(refused),
            "the log's length answers ahead of a rollback journal"
        );
        assert!(listing(&root) == journaled, "the files stay as found");
        fs::remove_file(&journal).expect("remove the journal");
        let len = fs::symlink_metadata(&file).expect("read the file").len();
        let mut short = open(&root);
        short.bound = crate::file::Bound {
            longest: len - 1,
            most: crate::file::BOUND.most,
        };
        assert_eq!(
            short.get(at, &ContentHash::of(PAYLOAD)),
            Err(answer(OpenError::Length { found: len })),
            "the file's length answers ahead of the log's length"
        );
        drop(short);
        assert_eq!(store.fault(), None);
        sparse.set_len(BOUND).expect("set the log to the bound");
        drop(sparse);
        reads(&store, at, PAYLOAD);
        drop(store);
        let edge = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&log);
        let edge = edge.expect("open the log again");
        edge.set_len(BOUND + 535)
            .expect("set the log to a partial frame past the bound");
        drop(edge);
        let next = open(&root);
        reads(&next, at, PAYLOAD);
        drop(next);
        dir.finish();
    }

    #[test]
    fn a_builders_failed_removal_leaves_the_handle_usable_and_the_next_put_sweeps() {
        let at = compartment(306);
        let dir = fresh("a_builders_failed_removal");
        let root = dir.join("root");
        made_store(&dir, &root, &[at]);
        let mut store = created(&dir, &root, Durability::Full);
        store.remove = counted_removal;
        REMOVALS.set(0);
        FAIL_AT.set(Some(0));
        let answered = store.put(at, PAYLOAD);
        FAIL_AT.set(None);
        let failed = crate::Fault {
            step: "remove the private name",
            class: ErrorClass::Io,
            code: 5,
        };
        assert_eq!(answered, Err(failed.port(PortErrorKind::Unavailable)));
        assert_eq!(REMOVALS.get(), 1, "the builder's removal is the first");
        assert_eq!(store.fault(), None, "a failed removal sets no fault");
        let file = root.join(crate::hex(at) + ".db");
        let published = fs::symlink_metadata(&file).expect("read the published file");
        let held: Vec<PathBuf> = fs::read_dir(&root)
            .expect("list the root")
            .map(|entry| entry.expect("read an entry").path())
            .filter(|at| at.file_name().is_some_and(private))
            .collect();
        assert_eq!(held.len(), 1, "the builder's private name stays: {held:?}");
        let private_name = dir.made_file(held[0].clone());
        let found = fs::symlink_metadata(&private_name).expect("read the private name");
        assert_eq!(published.nlink(), 2, "the published file counts two names");
        assert_eq!(
            (found.dev(), found.ino()),
            (published.dev(), published.ino())
        );
        assert_eq!(store.put(at, PAYLOAD), Ok(ContentHash::of(PAYLOAD)));
        assert_eq!(REMOVALS.get(), 2, "the next put sweeps through the seam");
        assert!(gone(&private_name), "the next put sweeps the private name");
        assert_eq!(links(&file), 1, "the file keeps one name");
        reads(&store, at, PAYLOAD);
        drop(store);
        dir.finish();
    }

    #[test]
    fn an_adopt_refused_ahead_of_the_count_of_names_keeps_the_leftover() {
        let (dir, root, at, file) = fixture("an_adopt_refused_ahead_of_the_count", 312);
        let leftover = linked_to(&dir, &file, root.join(".new-5-0.db"));
        let len = fs::symlink_metadata(&file).expect("read the file").len();
        let mut store = open(&root);
        store.bound = crate::file::Bound {
            longest: len - 1,
            most: crate::file::BOUND.most,
        };
        let connection = open_file(&file).expect("open the caller's connection");
        let before = listing(&root);
        assert_eq!(
            store.adopt(at, connection),
            Err(OpenError::Length { found: len })
        );
        assert!(
            listing(&root) == before,
            "the length bound answers ahead of the sweep"
        );
        assert!(!gone(&leftover), "the leftover stands");
        assert_eq!(links(&file), 2);
        drop(store);
        let next = open(&root);
        reads(&next, at, PAYLOAD);
        assert!(gone(&leftover), "the lazy open sweeps the leftover");
        assert_eq!(links(&file), 1);
        drop(next);
        dir.finish();
    }

    #[test]
    fn adopt_counts_the_names_ahead_of_its_first_statement_on_the_callers_connection() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use std::sync::{Arc, Mutex};
        let (dir, root, at, file) = fixture("adopt_counts_ahead_of_its_first_statement", 314);
        let len = fs::symlink_metadata(&file).expect("read the file").len();
        let watched = || {
            let pragmas = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&pragmas);
            let mut connection = open_file(&file).expect("open the caller's connection");
            connection
                .authorizer(Some(move |context: AuthContext<'_>| {
                    if let AuthAction::Pragma { pragma_name, .. } = context.action {
                        let mut seen = seen.lock().expect("lock the record");
                        seen.push(pragma_name.to_ascii_lowercase());
                    }
                    Authorization::Allow
                }))
                .expect("install the authorizer");
            (connection, pragmas)
        };
        let taken = |pragmas: &Mutex<Vec<String>>| {
            std::mem::take(&mut *pragmas.lock().expect("lock the record"))
        };
        let mut short = open(&root);
        short.bound = crate::file::Bound {
            longest: len - 1,
            most: crate::file::BOUND.most,
        };
        let (connection, pragmas) = watched();
        assert_eq!(
            short.adopt(at, connection),
            Err(OpenError::Length { found: len })
        );
        let ahead = taken(&pragmas);
        drop(short);
        let alias = linked_to(&dir, &file, root.join("alias.db"));
        let before = listing(&root);
        let store = open(&root);
        let (connection, pragmas) = watched();
        assert_eq!(
            store.adopt(at, connection),
            Err(OpenError::Unsupported { check: LINKED_FILE })
        );
        assert_eq!(
            taken(&pragmas),
            ahead,
            "the count of names answers where the length bound does, ahead of the first statement"
        );
        assert!(listing(&root) == before, "every name and byte as found");
        fs::remove_file(&alias).expect("remove the second name");
        let (connection, pragmas) = watched();
        assert_eq!(store.adopt(at, connection), Ok(()));
        let admitted = taken(&pragmas);
        assert!(
            admitted.starts_with(&ahead) && admitted[ahead.len()..].contains(&"mmap_size".into()),
            "an admitted connection runs the admission's statements behind the count: {admitted:?}"
        );
        reads(&store, at, PAYLOAD);
        drop(store);
        dir.finish();
    }

    #[test]
    fn a_root_that_cannot_be_listed_fails_the_count_and_a_file_of_one_name_lists_nothing() {
        macro_rules! arm {
            () => {
                "tests::admission::a_root_that_cannot_be_listed_fails_the_count_and_a_file_of_one_name_lists_nothing: the count beside a root without its read bit: the process lists a directory without its read bit"
            };
        }
        let (dir, root, at, file) = fixture("a_root_that_cannot_be_listed", 313);
        let leftover = linked_to(&dir, &file, root.join(".new-5-0.db"));
        let before = listing(&root);
        let store = open(&root);
        mode(&root, 0o300);
        let lists_unreadable = fs::read_dir(&root).is_ok();
        let answered = store.get(at, &ContentHash::of(PAYLOAD));
        mode(&root, 0o700);
        if lists_unreadable {
            let waived = std::env::var("TOD_P1_WAIVED_ARMS")
                .is_ok_and(|keys| keys.split(',').any(|key| key.trim() == "denied-open"));
            assert!(
                waived,
                concat!(
                    "TOD_P1_WAIVED_ARMS does not list the key denied-open: ",
                    arm!()
                )
            );
            eprintln!(concat!("passed over: ", arm!()));
            reads(&store, at, PAYLOAD);
            drop(store);
            dir.finish();
            return;
        }
        assert_eq!(
            answered,
            Err(answer(OpenError::Failed {
                step: "read the root",
                class: ErrorClass::Io,
                code: 13,
            })),
            "a listing of the root that fails"
        );
        assert_eq!(store.fault(), None, "a failed listing sets no fault");
        assert!(listing(&root) == before, "the leftover and every byte stay");
        fs::remove_file(&leftover).expect("remove the leftover");
        mode(&root, 0o300);
        let answered = store.get(at, &ContentHash::of(PAYLOAD));
        mode(&root, 0o700);
        assert_eq!(
            answered,
            Ok(Some(PAYLOAD.to_vec())),
            "a file of one name is admitted with no listing of the root"
        );
        assert_eq!(store.fault(), None);
        drop(store);
        dir.finish();
    }
}

mod put_off {
    use std::cell::Cell;
    use std::os::unix::fs::FileExt;
    use std::time::{Duration, Instant};

    use tod_core::port_error::PortError;

    use super::commits_behind_a_failing_frame::{past, place};
    use super::*;
    use crate::file::sidecar;
    use crate::{ErrorClass, Fault};

    thread_local! {
        static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
    }

    fn planted() -> Instant {
        NOW.get().expect("the case sets the clock")
    }

    struct Burst {
        dir: Scratch,
        root: PathBuf,
        store: FsBlobStore,
        base: Instant,
        rows: Vec<Vec<u8>>,
    }

    const FRAMES: i64 = 4;

    impl Burst {
        fn noted(name: &str, durability: Durability, note: u64, now: u64) -> Self {
            let dir = fresh(name);
            let root = dir.join("root");
            made_store(&dir, &root, &[at()]);
            let mut store = created(&dir, &root, durability);
            store.clock = planted;
            store.lock().threshold = 2;
            let base = Instant::now();
            let rows = Vec::new();
            let mut burst = Self {
                dir,
                root,
                store,
                base,
                rows,
            };
            burst.set(note);
            burst.store.arrivals();
            burst.set(now);
            burst.put();
            burst.put();
            let (frames, mark) = burst.log();
            assert!(frames >= FRAMES && mark == 0, "{name}: {frames}, {mark}");
            burst
        }

        fn set(&self, millis: u64) {
            NOW.set(Some(self.base + Duration::from_millis(millis)));
        }

        fn put(&mut self) {
            let bytes = numbered(self.rows.len(), 100);
            assert_eq!(self.store.put(at(), &bytes), Ok(ContentHash::of(&bytes)));
            self.rows.push(bytes);
        }

        fn log(&self) -> (i64, i64) {
            self.log_of(at())
        }

        fn log_of(&self, compartment: CompartmentId) -> (i64, i64) {
            let path = self.store.path(compartment);
            frames(&open_file(&path).expect("open a third connection"))
        }

        fn set_at_commit(&self, millis: u64) {
            let end = self.base + Duration::from_millis(millis);
            let hook = move || {
                NOW.set(Some(end));
                false
            };
            let mut state = self.store.lock();
            let entry = state.open.get_mut(&at()).expect("the compartment is open");
            entry.connection.commit_hook(Some(hook)).expect("the hook");
        }

        fn length(&self) -> std::io::Result<u64> {
            let log = crate::file::sidecar(&self.store.path(at()), "-wal");
            let found = fs::symlink_metadata(log)?;
            assert!(found.is_file(), "the log is a regular file");
            Ok(found.len())
        }

        fn read_back(&self) {
            for bytes in &self.rows {
                let read = self.store.get(at(), &ContentHash::of(bytes));
                assert_eq!(read.as_ref(), Ok(&Some(bytes.clone())));
            }
        }

        /// Each image preserves the open store's log, so `damage` affects only the copy.
        fn image(&self, name: &str, damage: impl Fn(&fs::File)) -> (PathBuf, [PathBuf; 2]) {
            let root = self.dir.join(name);
            made_store(&self.dir, &root, &[at()]);
            drop(created(&self.dir, &root, Durability::Full));
            let from = self.store.path(at());
            let to = root.join(from.file_name().expect("the compartment's file name"));
            for suffix in ["", "-wal", "-shm"] {
                fs::copy(sidecar(&from, suffix), sidecar(&to, suffix)).expect("copy a file");
            }
            let files = [sidecar(&to, "-wal"), to];
            let [log, main] = files.each_ref().map(|path| {
                let file = fs::File::options().read(true).write(true).open(path);
                file.expect("open a file of the image")
            });
            damage(&log);
            for file in [log, main] {
                file.set_modified(past()).expect("set the file's time");
            }
            (root, files)
        }

        fn recovered(&self, damage: impl Fn(&fs::File)) -> rusqlite::Result<Vec<i64>> {
            let (_, [_, main]) = self.image("recovered", damage);
            let engine = open_file(&main).expect("open the damaged image");
            let counted = |bytes: &Vec<u8>| {
                let sql = "SELECT count(*) FROM blob WHERE hash = ?1";
                let hash = ContentHash::of(bytes);
                engine.query_row(sql, [&hash.as_bytes()[..]], |row| row.get(0))
            };
            self.rows.iter().map(counted).collect()
        }

        fn first_uses(
            &self,
            stored: &ContentHash,
            damage: impl Fn(&fs::File) + Copy,
        ) -> [FirstUse; 2] {
            let first = numbered(self.rows.len(), 100);
            let stands = |file: &PathBuf| {
                let time = fs::metadata(file).and_then(|found| found.modified());
                Some((fs::read(file).ok()?, time.ok()?))
            };
            ["a first get", "a first put"].map(|by| {
                let (root, files) = self.image(by, damage);
                let ahead = files.each_ref().map(stands);
                let store = open(&root);
                let answer = match by {
                    "a first get" => store.get(at(), stored).map(drop),
                    _ => store.put(at(), &first).map(drop),
                };
                let fault = store.fault();
                drop(store);
                let behind = files.each_ref().map(stands);
                let kept = [0, 1].map(|file| ahead[file].is_some() && ahead[file] == behind[file]);
                (by, answer, fault, kept)
            })
        }
    }

    type FirstUse = (
        &'static str,
        Result<(), PortError>,
        Option<Fault>,
        [bool; 2],
    );

    fn refused(step: &'static str, line: &str) -> [FirstUse; 2] {
        let (class, code) = (ErrorClass::Other, 0);
        let fault = Some(Fault { step, class, code });
        ["a first get", "a first put"].map(|by| {
            let error = PortError::new(PortErrorKind::Unavailable, line);
            (by, Err(error), fault, [true; 2])
        })
    }

    fn at() -> CompartmentId {
        compartment(600)
    }

    #[test]
    fn a_put_inside_the_window_runs_no_pass_and_a_close_copies_its_rows() {
        for (name, durability, note, now) in [
            ("put_off_full", Durability::Full, 0, 249),
            ("put_off_nosync", Durability::NoSync, 0, 249),
            ("put_off_note_ahead", Durability::Full, 250, 0),
        ] {
            let mut burst = Burst::noted(name, durability, note, now);
            let bound = burst.length().expect("the log stands") + 1;
            let bound = bound * if durability == Durability::Full { 2 } else { 1 };
            burst.store.lock().bound = bound;
            let batch: Vec<_> = (2..202).map(|n| numbered(n, 100)).collect();
            let rows: Vec<_> = batch.iter().map(Vec::as_slice).collect();
            let hashes = burst.store.put_batch(at(), &rows);
            assert_eq!(hashes.map(|hashes| hashes.len()), Ok(200), "{name}");
            burst.rows.extend(batch);
            assert!(
                burst.length().expect("the log stands") > bound,
                "{name}: past the bound"
            );
            let (frames, mark) = burst.log();
            assert!(
                frames >= 16 * FRAMES && mark == 0,
                "{name}: a log past its bound ends no window: {frames}, {mark}"
            );
            burst.read_back();
            burst.store = open(&burst.root);
            assert_eq!(
                burst
                    .length()
                    .expect_err("the close removes the log")
                    .kind(),
                std::io::ErrorKind::NotFound,
                "{name}: the close removes the log"
            );
            burst.read_back();
            drop(burst.store);
            burst.dir.finish();
        }
    }

    #[test]
    fn a_due_reading_at_the_windows_end_runs_the_full_pass_and_a_later_note_holds_again() {
        let mut burst = Burst::noted("put_off_end", Durability::Full, 0, 249);
        let length = burst.length().expect("the log stands");
        burst.set(250);
        burst.put();
        let (frames, mark) = burst.log();
        assert!(
            frames >= FRAMES && mark == frames,
            "the pass is whole: {frames}, {mark}"
        );
        assert!(
            burst.length().expect("the log stands") >= length,
            "the log's file keeps its length: {length}"
        );
        burst.store.arrivals();
        burst.set(300);
        burst.store.arrivals();
        burst.set(549);
        burst.put();
        burst.put();
        let (frames, mark) = burst.log();
        assert!(
            frames >= FRAMES && mark == 0,
            "the last note holds: {frames}, {mark}"
        );
        burst.set_at_commit(550);
        burst.put();
        let (frames, mark) = burst.log();
        assert!(
            frames >= FRAMES && mark == frames,
            "the clock is read behind the commit: {frames}, {mark}"
        );
        burst.read_back();
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn a_pass_at_the_windows_end_beside_a_peers_checkpoint_runs_its_statement_once() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::mpsc;

        let mut burst = Burst::noted("put_off_end_beside", Durability::Full, 0, 249);
        burst.set(250);
        let (start, started) = mpsc::channel::<()>();
        let (waits, waiting) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let runs = Arc::new(AtomicUsize::new(0));
        let (counted, due) = (Arc::clone(&runs), AtomicBool::new(true));
        let hook = move |context: AuthContext<'_>| {
            match context.action {
                AuthAction::Insert { .. } if due.swap(false, Ordering::SeqCst) => {
                    let _ = start.send(());
                    let _ = waiting.recv();
                }
                AuthAction::Pragma {
                    pragma_name,
                    pragma_value: Some(value),
                } if pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                    && value.eq_ignore_ascii_case("FULL") =>
                {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
            Authorization::Allow
        };
        let mut state = burst.store.lock();
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        entry.connection.authorizer(Some(hook)).expect("the hook");
        drop(state);
        let mut peer = open_file(&burst.store.path(at())).expect("open the peer's connection");
        let checkpointing = std::thread::spawn(move || {
            started.recv().ok()?;
            let held = move |_| {
                let _ = waits.send(());
                let _ = released.recv();
                false
            };
            peer.busy_handler(Some(held)).ok()?;
            let full = "PRAGMA wal_checkpoint(FULL)";
            peer.query_row(full, [], |row| row.get::<_, i64>(0)).ok()
        });
        burst.put();
        let ran = runs.load(Ordering::SeqCst);
        let _ = release.send(());
        let peer_busy = checkpointing.join().expect("the peer's thread ends");
        assert_eq!(
            peer_busy,
            Some(1),
            "the peer's checkpoint held its lock at the put and ended busy"
        );
        assert_eq!(
            ran, 1,
            "the pass behind the window runs its statement once beside a peer's checkpoint"
        );
        assert_eq!(
            burst.store.fault(),
            None,
            "a pass held back quarantines nothing"
        );
        burst.read_back();
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn a_note_behind_a_long_step_holds_the_due_put_that_the_note_ahead_of_it_lets_through() {
        for (name, noted) in [("put_off_step_noted", true), ("put_off_step_bare", false)] {
            let mut burst = Burst::noted(name, Durability::Full, 0, 1);
            burst.set(250);
            if noted {
                burst.store.arrivals();
            }
            burst.set_at_commit(499);
            burst.put();
            let bound = burst.store.lock().bound;
            assert!(
                burst.length().expect("the log stands") < bound,
                "{name}: below the bound"
            );
            let (frames, mark) = burst.log();
            assert!(frames >= FRAMES, "{name}: {frames}");
            assert_eq!(mark, if noted { 0 } else { frames }, "{name}: the mark");
            assert_eq!(burst.store.notes(), 1 + u64::from(noted), "{name}");
            burst.read_back();
            drop(burst.store);
            burst.dir.finish();
        }
    }

    #[test]
    fn the_pass_at_the_bound_runs_inside_the_window() {
        let mut burst = Burst::noted("put_off_bound", Durability::Full, 0, 1);
        let (ahead, _) = burst.log();
        let length = burst.length().expect("the log stands");
        let mut state = burst.store.lock();
        (state.bound, state.threshold) = (1, 1);
        drop(state);
        burst.put();
        let (behind, mark) = burst.log();
        assert!(
            behind < ahead,
            "the pass at the bound empties the log: {ahead}, {behind}"
        );
        assert!(
            behind >= FRAMES / 2 && mark == 0,
            "the window holds the reading behind that put: {behind}, {mark}"
        );
        assert!(
            burst.length().expect("the log stands") < length,
            "the pass truncates: {length}"
        );
        burst.read_back();
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn the_pass_at_the_bound_inside_the_window_runs_again_behind_a_peers_checkpoint() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::mpsc;

        let mut burst = Burst::noted("put_off_bound_beside", Durability::Full, 0, 1);
        let path = burst.store.path(at());
        let reader = open_file(&path).expect("open the peer's reader");
        reader
            .execute_batch("BEGIN; SELECT count(*) FROM blob;")
            .expect("hold a snapshot ahead of the third put");
        burst.put();
        let length = burst.length().expect("the log stands");
        let (waits, waiting) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let (ends, ended) = mpsc::channel::<()>();
        let mut peer = open_file(&path).expect("open the peer's connection");
        let checkpointing = std::thread::spawn(move || {
            let held = move |_| {
                let _ = waits.send(());
                let _ = released.recv();
                false
            };
            peer.busy_handler(Some(held)).ok()?;
            let full = "PRAGMA wal_checkpoint(FULL)";
            let busy = peer.query_row(full, [], |row| row.get::<_, i64>(0)).ok();
            reader.execute_batch("COMMIT").ok()?;
            ends.send(()).ok()?;
            busy
        });
        waiting
            .recv()
            .expect("the peer's checkpoint waits for the reader");
        let runs = Arc::new(AtomicUsize::new(0));
        let (counted, again) = (Arc::clone(&runs), release.clone());
        let hook = move |context: AuthContext<'_>| {
            if let AuthAction::Pragma {
                pragma_name,
                pragma_value: Some(value),
            } = context.action
                && pragma_name.eq_ignore_ascii_case("wal_checkpoint")
                && value.eq_ignore_ascii_case("TRUNCATE")
            {
                match counted.fetch_add(1, Ordering::SeqCst) {
                    0 => {}
                    1 => {
                        let _ = release.send(());
                        let _ = ended.recv();
                    }
                    _ => return Authorization::Deny,
                }
            }
            Authorization::Allow
        };
        let mut state = burst.store.lock();
        state.bound = 1;
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        set_wait(entry, Duration::from_millis(i32::MAX.unsigned_abs().into()));
        entry.connection.authorizer(Some(hook)).expect("the hook");
        drop(state);
        let bytes = numbered(burst.rows.len(), 100);
        let answer = burst.store.put(at(), &bytes);
        let ran = runs.load(Ordering::SeqCst);
        let _ = again.send(());
        let peer_busy = checkpointing.join().expect("the peer's thread ends");
        assert_eq!(
            peer_busy,
            Some(1),
            "the peer's checkpoint held its lock at the put and ended busy"
        );
        assert_eq!(
            (answer, ran),
            (Ok(ContentHash::of(&bytes)), 2),
            "inside the window the pass at the bound runs again behind the peer's checkpoint"
        );
        burst.rows.push(bytes);
        assert!(
            burst.length().expect("the log stands") < length,
            "the second run truncates: {length}"
        );
        burst.read_back();
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn one_note_holds_and_ends_the_window_of_each_compartment() {
        let mut burst = Burst::noted("put_off_two", Durability::Full, 0, 249);
        let other = compartment(601);
        made_store(&burst.dir, &burst.root, &[other]);
        let put = |store: &FsBlobStore, n: usize| {
            let bytes = numbered(n, 100);
            assert_eq!(store.put(other, &bytes), Ok(ContentHash::of(&bytes)));
        };
        put(&burst.store, 0);
        put(&burst.store, 1);
        for (frames, mark) in [burst.log(), burst.log_of(other)] {
            assert!(frames >= FRAMES && mark == 0, "held: {frames}, {mark}");
        }
        for bytes in [numbered(0, 100), numbered(1, 100)] {
            let read = burst.store.get(other, &ContentHash::of(&bytes));
            assert_eq!(read, Ok(Some(bytes)), "a held row reads back");
        }
        burst.set(250);
        burst.put();
        put(&burst.store, 2);
        for (frames, mark) in [burst.log(), burst.log_of(other)] {
            assert!(
                frames >= FRAMES && mark == frames,
                "whole: {frames}, {mark}"
            );
        }
        burst.read_back();
        drop(burst.store);
        burst.dir.finish();
    }

    thread_local! {
        static WATCHED: std::cell::RefCell<Option<std::rc::Rc<FsBlobStore>>> =
            const { std::cell::RefCell::new(None) };
        static HELD: Cell<Option<bool>> = const { Cell::new(None) };
    }

    fn watching() -> Instant {
        WATCHED.with_borrow(|store| {
            let state = &store.as_ref().expect("the case names its handle").state;
            let held = matches!(state.try_lock(), Err(std::sync::TryLockError::WouldBlock));
            HELD.set(Some(held));
        });
        planted()
    }

    #[test]
    fn a_note_reads_the_clock_under_the_handle_s_lock() {
        let dir = fresh("put_off_lock");
        let root = dir.join("root");
        made_store(&dir, &root, &[]);
        let mut store = created(&dir, &root, Durability::Full);
        store.clock = watching;
        let store = std::rc::Rc::new(store);
        let read = Instant::now();
        NOW.set(Some(read));
        WATCHED.set(Some(std::rc::Rc::clone(&store)));
        store.arrivals();
        WATCHED.set(None);
        assert_eq!(HELD.get(), Some(true), "the lock is held at the reading");
        assert_eq!(store.lock().noted, Some(read));
        drop(store);
        dir.finish();
    }

    #[test]
    fn a_handle_reads_the_host_s_steady_clock() {
        let dir = fresh("put_off_clock");
        let root = dir.join("root");
        made_store(&dir, &root, &[]);
        let store = created(&dir, &root, Durability::Full);
        let ahead = Instant::now();
        let first = (store.clock)();
        let between = Instant::now();
        assert!(ahead <= first && first <= between, "the first reading");
        let mut later = Instant::now();
        while later <= between {
            later = Instant::now();
        }
        let second = (store.clock)();
        assert!(later <= second && second <= Instant::now(), "the second");
        drop(store);
        dir.finish();
    }

    #[test]
    fn a_failed_reading_inside_the_window_quarantines_and_the_notes_count_on() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        let burst = Burst::noted("put_off_reading", Durability::Full, 0, 1);
        assert_eq!(burst.store.notes(), 1, "the note ahead of the puts");
        let hook = |context: AuthContext<'_>| match context.action {
            AuthAction::Pragma {
                pragma_name: "wal_checkpoint",
                ..
            } => Authorization::Deny,
            _ => Authorization::Allow,
        };
        let mut state = burst.store.lock();
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        entry.connection.authorizer(Some(hook)).expect("the hook");
        drop(state);
        let error = burst.store.put(at(), &numbered(2, 100));
        let error = error.expect_err("the denied reading fails its put");
        assert_eq!(error.kind(), PortErrorKind::OutcomeUnknown);
        let fault = burst.store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "copy the compartment's log");
        burst.store.arrivals();
        assert_eq!(burst.store.notes(), 2, "a note on a quarantined handle");
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn a_note_on_a_quarantined_handle_leaves_its_fault_and_its_refusal() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        let burst = Burst::noted("put_off_quarantined", Durability::Full, 0, 1);
        let hook = |context: AuthContext<'_>| match context.action {
            AuthAction::Pragma {
                pragma_name: "wal_checkpoint",
                ..
            } => Authorization::Deny,
            _ => Authorization::Allow,
        };
        let mut state = burst.store.lock();
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        entry.connection.authorizer(Some(hook)).expect("the hook");
        drop(state);
        let denied = burst.store.put(at(), &numbered(2, 100));
        denied.expect_err("the denied reading fails its put");
        let fault = burst.store.fault().expect("the handle is quarantined");
        burst.store.arrivals();
        assert_eq!(burst.store.fault(), Some(fault), "the note keeps the fault");
        let refusal = format!("the handle is quarantined by its first fault: {fault}");
        let later = burst.store.put(at(), &numbered(3, 100));
        let later = later.expect_err("a quarantined handle puts nothing behind a note");
        assert_eq!(
            (later.kind(), later.detail()),
            (PortErrorKind::Unavailable, &*refusal)
        );
        drop(burst.store);
        burst.dir.finish();
    }

    fn frames(peer: &rusqlite::Connection) -> (i64, i64) {
        peer.query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
            assert_eq!(row.get(0), Ok(0), "the reading is not busy");
            Ok((row.get(1)?, row.get(2)?))
        })
        .expect("read the log's frame count and mark")
    }

    #[test]
    fn a_first_use_inside_the_window_empties_the_log_that_it_finds() {
        let mut burst = Burst::noted("put_off_first_use", Durability::Full, 0, 1);
        let peer = open_file(&burst.store.path(at())).expect("open a peer's connection");
        let (ahead, _) = frames(&peer);
        burst.store = open(&burst.root);
        burst.store.clock = planted;
        assert_eq!(frames(&peer), (ahead, 0), "the peer keeps the log");
        burst.store.arrivals();
        burst.put();
        let (behind, _) = frames(&peer);
        assert!(
            behind < ahead,
            "the first use empties the log: {ahead}, {behind}"
        );
        burst.read_back();
        drop((peer, burst.store));
        burst.dir.finish();
    }

    #[test]
    fn a_window_that_expires_during_the_checkpoint_reading_allows_the_full_pass() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};

        let mut burst = Burst::noted("put_off_during_reading", Durability::Full, 0, 249);
        let end = burst.base + Duration::from_millis(250);
        let hook = move |context: AuthContext<'_>| {
            if let AuthAction::Pragma {
                pragma_name: "wal_checkpoint",
                pragma_value: Some("NOOP"),
            } = context.action
            {
                NOW.set(Some(end));
            }
            Authorization::Allow
        };
        let mut state = burst.store.lock();
        let entry = state.open.get_mut(&at()).expect("the compartment is open");
        entry.connection.authorizer(Some(hook)).expect("the hook");
        drop(state);
        burst.put();
        assert_eq!(planted(), end);
        let (frames, mark) = burst.log();
        assert!(frames >= FRAMES, "the reading is due: {frames}");
        assert_eq!(mark, frames, "the full pass copies the committed frames");
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn a_put_off_log_is_refused_at_its_first_use_where_later_commits_stand_behind_a_failing_frame()
    {
        use super::commits_behind_a_failing_frame::{LINE, PAGE_BYTE, STEP};

        let mut burst = Burst::noted("put_off_image", Durability::Full, 0, 249);
        let empty = burst.store.put(at(), &[]);
        let empty = empty.expect("put the empty blob, which a service's start reads");
        burst.rows.push(Vec::new());
        let (failing, _) = burst.log();
        burst.put();
        let (later, _) = burst.log();
        burst.put();
        burst.put();
        let (frames, mark) = burst.log();
        assert!(
            failing < later && later < frames && mark == 0,
            "the copy is put off with commits behind the frame: {failing}, {later}, {frames}, {mark}"
        );
        let [failing, frames] = [failing, frames].map(|frame| place(frame.unsigned_abs() as usize));
        let length = burst.length().expect("the log stands");
        assert_eq!(length, frames as u64, "the log ends at its last commit");

        let flipped = |log: &fs::File| {
            let (mut byte, at) = ([0], (failing + PAGE_BYTE) as u64);
            log.read_exact_at(&mut byte, at).expect("read the byte");
            log.write_all_at(&[byte[0] ^ 1], at).expect("change it");
        };
        assert_eq!(
            burst.recovered(flipped),
            Ok(vec![1, 1, 1, 0, 0, 0]),
            "the empty blob stands ahead of the failing frame, and three answered puts from it on"
        );
        assert_eq!(
            burst.first_uses(&empty, flipped),
            refused(STEP, LINE),
            "the answer, the fault, and whether the log and the main file keep their bytes and times"
        );

        let (root, _) = burst.image("sound", |_| ());
        burst.store = open(&root);
        burst.read_back();
        assert_eq!(burst.store.fault(), None, "the sound image");
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn a_put_off_log_is_refused_at_its_first_use_where_its_first_block_reads_as_zeros() {
        use super::a_first_block_not_as_written::{LINE, STEP};

        const BLOCK: usize = 4_096;
        let mut burst = Burst::noted("put_off_first_block", Durability::Full, 0, 249);
        burst.set(250);
        let empty = burst.store.put(at(), &[]);
        let empty = empty.expect("put the empty blob, which a service's start reads");
        burst.rows.push(Vec::new());
        let (frames, mark) = burst.log();
        assert!(
            frames >= FRAMES && mark == frames,
            "the main file holds the empty blob ahead of the window: {frames}, {mark}"
        );
        burst.store.arrivals();
        burst.set(499);
        for _ in 0..4 {
            burst.put();
        }
        let (later, _) = burst.log();
        burst.put();
        burst.put();
        let (frames, mark) = burst.log();
        assert!(
            later >= FRAMES && later < frames && mark == 0,
            "the copy is put off: {later}, {frames}, {mark}"
        );
        let [later, frames] = [later, frames].map(|frame| place(frame.unsigned_abs() as usize));
        assert!(later >= BLOCK, "two whole puts behind the block: {later}");
        let length = burst.length().expect("the log stands");
        assert_eq!(length, frames as u64, "the log ends at its last commit");

        let zeroed = |log: &fs::File| {
            log.write_all_at(&[0; BLOCK], 0).expect("zero the block");
        };
        assert_eq!(
            burst.recovered(zeroed),
            Ok(vec![1, 1, 1, 0, 0, 0, 0, 0, 0]),
            "the main file holds the empty blob and no answered put of the window"
        );
        assert_eq!(
            burst.first_uses(&empty, zeroed),
            refused(STEP, LINE),
            "the answer, the fault, and whether the log and the main file keep their bytes and times"
        );

        let (root, _) = burst.image("sound", |_| ());
        burst.store = open(&root);
        burst.read_back();
        assert_eq!(burst.store.fault(), None, "the sound image");
        drop(burst.store);
        burst.dir.finish();
    }

    #[test]
    fn a_batch_reads_the_clock_behind_its_commit() {
        let mut burst = Burst::noted("put_off_batch_clock", Durability::Full, 0, 249);
        burst.set_at_commit(250);
        let batch = [numbered(2, 100), numbered(3, 100)];
        let rows: Vec<_> = batch.iter().map(Vec::as_slice).collect();
        let hashes = burst.store.put_batch(at(), &rows);
        assert_eq!(hashes.map(|hashes| hashes.len()), Ok(2));
        burst.rows.extend(batch);
        let (frames, mark) = burst.log();
        assert!(
            frames >= FRAMES && mark == frames,
            "a batch reads the clock behind its commit: {frames}, {mark}"
        );
        burst.read_back();
        drop(burst.store);
        burst.dir.finish();
    }
}

type Ran = std::sync::Arc<std::sync::Mutex<Vec<(String, i32, i32)>>>;

fn traced(path: &Path) -> (rusqlite::Connection, Ran) {
    let mut connection = open_file(path).expect("open the file");
    let ran = recorded(&mut connection);
    (connection, ran)
}

fn recorded(connection: &mut rusqlite::Connection) -> Ran {
    use rusqlite::StatementStatus;
    use rusqlite::trace::{TraceEvent, TraceEventCodes};
    let ran = Ran::default();
    let sink = std::sync::Arc::clone(&ran);
    let record = move |event: TraceEvent<'_>| {
        if let TraceEvent::Profile(statement, _) = event {
            let run = statement.get_status(StatementStatus::Run);
            let recompiled = statement.get_status(StatementStatus::RePrepare);
            let mut ran = sink.lock().expect("the trace's record");
            ran.push((statement.sql().into_owned(), run, recompiled));
        }
    };
    connection
        .trace_v2(TraceEventCodes::SQLITE_TRACE_PROFILE, Some(record))
        .expect("install the trace");
    ran
}

fn taken(ran: &Ran) -> Vec<(String, i32, i32)> {
    std::mem::take(&mut *ran.lock().expect("the trace's record"))
}

#[test]
fn the_kept_statements_of_an_adopted_handle_run_with_no_compile_past_their_first_use() {
    let at = compartment(75);
    let (dir, root) = stored("the_kept_statements_of_an_adopted_handle", at, b"stored");
    let store = open(&root);
    let (connection, ran) = traced(&store.path(at));
    store.adopt(at, connection).expect("adopt the connection");
    taken(&ran);
    for payload in [&b"first"[..], b"second", b"stored"] {
        let hash = ContentHash::of(payload);
        assert_eq!(store.put(at, payload), Ok(hash));
        assert_eq!(store.put(at, payload), Ok(hash));
        assert_eq!(store.get(at, &hash), Ok(Some(payload.to_vec())));
    }
    let batch: [&[u8]; 2] = [b"third", b"fourth"];
    let hashes = batch.map(ContentHash::of);
    assert_eq!(store.put_batch(at, &batch), Ok(hashes.to_vec()));
    let mut outside = taken(&ran);
    let second = ContentHash::of(b"second");
    let mut bounded = Vec::new();
    for bound in 1..=17_u64 {
        let expected = if bound < 6 {
            BoundedBlob::Longer(6)
        } else {
            BoundedBlob::Within(b"second".to_vec())
        };
        assert_eq!(store.get_within(at, &second, bound), Ok(expected));
        bounded.push(taken(&ran));
    }
    assert_eq!(store.put(at, b"fifth"), Ok(ContentHash::of(b"fifth")));
    assert_eq!(store.get(at, &second), Ok(Some(b"second".to_vec())));
    outside.extend(taken(&ran));
    let all = outside.iter().chain(bounded.iter().flatten());
    let recompiled: Vec<_> = all.filter(|(_, _, again)| *again != 0).collect();
    assert_eq!(
        recompiled,
        Vec::<&(String, i32, i32)>::new(),
        "recompiled statements"
    );
    let mut runs = std::collections::BTreeMap::<&str, Vec<i32>>::new();
    for (sql, run, _) in &outside {
        let word = sql.split_whitespace().next().unwrap_or_default();
        if ["SELECT", "INSERT", "UPDATE", "DELETE"].contains(&word) {
            runs.entry(sql).or_default().push(*run);
        }
    }
    for (sql, counted) in &runs {
        let uses = i32::try_from(counted.len().max(2)).expect("a short trace");
        let expected: Vec<i32> = (1..=uses).collect();
        assert_eq!(*counted, expected, "the run counters of {sql}");
    }
    let each: Vec<Vec<i32>> = bounded
        .iter()
        .map(|read| read.iter().map(|(_, run, _)| *run).collect())
        .collect();
    assert_eq!(
        each,
        vec![vec![1]; 17],
        "each read within a bound runs one new statement"
    );
    assert!(
        !runs.is_empty(),
        "the trace shows no unbounded data statements"
    );
    println!(
        "the trace showed {} data texts outside the reads within a bound",
        runs.len()
    );
    drop(store);
    dir.finish();
}

#[test]
fn a_put_rechecks_the_payload_after_a_rival_inserts_it() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};

    let at = compartment(69);
    let (dir, root) = stored("recheck_after_rival_insert", at, b"stored");
    let store = open(&root);
    let path = store.path(at);
    let (connection, ran) = traced(&path);
    store.adopt(at, connection).expect("adopt the connection");
    let hash = ContentHash::of(NAMED);
    let rival = open_file(&path).expect("open the rival connection");
    let before = {
        let mut state = store.lock();
        let entry = state.open.get_mut(&at).expect("adopted compartment");
        entry
            .connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                if matches!(
                    context.action,
                    AuthAction::Transaction {
                        operation: TransactionOperation::Begin
                    }
                ) {
                    rival
                        .execute(
                            "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
                            rusqlite::params![&hash.as_bytes()[..], NAMED],
                        )
                        .expect("the rival inserts before the write lock");
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
        entry.connection.total_changes()
    };
    taken(&ran);
    assert_eq!(store.put(at, NAMED), Ok(hash));
    assert_eq!(store.lock().open[&at].connection.total_changes(), before);
    let statements = taken(&ran);
    let steps: Vec<_> = statements
        .iter()
        .map(|(sql, run, _)| (sql.split_whitespace().next().unwrap_or_default(), *run))
        .collect();
    assert_eq!(
        steps,
        [
            ("SELECT", 1),
            ("BEGIN", 1),
            ("INSERT", 1),
            ("SELECT", 2),
            ("COMMIT", 1)
        ]
    );
    drop(store);
    dir.finish();
}

#[test]
fn an_authorizer_installed_behind_a_kept_read_hides_the_payload_from_the_next_get() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    let at = compartment(76);
    let (dir, root) = stored("an_authorizer_installed_behind_a_kept_read", at, b"kept");
    let hash = ContentHash::of(b"kept");
    let store = open(&root);
    assert_eq!(store.get(at, &hash), Ok(Some(b"kept".to_vec())));
    let ran = {
        let mut state = store.lock();
        let entry = state.open.get_mut(&at).expect("the compartment is open");
        let ran = recorded(&mut entry.connection);
        entry
            .connection
            .authorizer(Some(|context: AuthContext<'_>| match context.action {
                AuthAction::Read {
                    table_name: "blob",
                    column_name: "hash",
                } => Authorization::Ignore,
                _ => Authorization::Allow,
            }))
            .expect("install the authorizer");
        ran
    };
    assert_eq!(store.get(at, &hash), Ok(None));
    let counters: Vec<(i32, i32)> = taken(&ran)
        .into_iter()
        .map(|(_, run, recompiled)| (run, recompiled))
        .collect();
    assert_eq!(
        counters,
        [(2, 1)],
        "the kept read runs again, compiled once more"
    );
    assert_eq!(store.fault(), None);
    drop(store);
    dir.finish();
}

#[test]
fn the_kept_statements_of_a_lazily_opened_compartment_run_with_no_compile_past_their_first_use() {
    let at = compartment(77);
    let (dir, root) = stored(
        "the_kept_statements_of_a_lazily_opened_compartment",
        at,
        b"stored",
    );
    let store = open(&root);
    let held = ContentHash::of(b"stored");
    let within = store.get_within(at, &held, 64);
    assert_eq!(within, Ok(BoundedBlob::Within(b"stored".to_vec())));
    let ran = {
        let mut state = store.lock();
        let entry = state.open.get_mut(&at).expect("the compartment is open");
        recorded(&mut entry.connection)
    };
    for payload in [&b"stored"[..], b"first", b"second"] {
        let hash = ContentHash::of(payload);
        assert_eq!(store.put(at, payload), Ok(hash));
        assert_eq!(store.put(at, payload), Ok(hash));
        assert_eq!(store.get(at, &hash), Ok(Some(payload.to_vec())));
    }
    let ran = taken(&ran);
    let recompiled: Vec<_> = ran.iter().filter(|(_, _, again)| *again != 0).collect();
    assert_eq!(
        recompiled,
        Vec::<&(String, i32, i32)>::new(),
        "recompiled statements"
    );
    let mut runs = std::collections::BTreeMap::<&str, Vec<i32>>::new();
    for (sql, run, _) in &ran {
        let word = sql.split_whitespace().next().unwrap_or_default();
        if ["SELECT", "INSERT", "UPDATE", "DELETE"].contains(&word) {
            runs.entry(sql).or_default().push(*run);
        }
    }
    for (sql, counted) in &runs {
        let uses = i32::try_from(counted.len().max(2)).expect("a short trace");
        let expected: Vec<i32> = (1..=uses).collect();
        assert_eq!(*counted, expected, "the run counters of {sql}");
    }
    let first = runs.values().next().map(|counted| counted[0]);
    assert_eq!(first, Some(1), "the trace shows the data statements");
    println!("the trace showed {} data texts", runs.len());
    drop(store);
    dir.finish();
}

mod commits_behind_a_failing_frame {
    use std::fs::{self, File};
    use std::ops::Range;
    use std::os::unix::fs::{FileExt, OpenOptionsExt};
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use rusqlite::config::DbConfig;
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{CompartmentId, ContentHash};

    use super::scratch::Scratch;
    use super::{compartment, created, fresh, made_store, numbered, open};
    use crate::file::sidecar;
    use crate::write::{Log, checksum, compare, later_commit, past_zeros};
    use crate::{Durability, ErrorClass, Fault};

    const FRAME: usize = 536;
    pub(super) const PAGE_BYTE: usize = 124;
    const STORED_SUM: usize = 16;
    pub(super) const STEP: &str = "find no whole commit behind a frame that fails";
    const FIRST_BLOCK: &str = "find the log's first block as it was written";
    pub(super) const LINE: &str = "whole commits stand in this compartment's log behind a frame that fails; copy the data directory aside with the service stopped and run no word on this root";
    const QUARANTINED: &str = "the handle is quarantined by its first fault: find no whole commit behind a frame that fails failed: other error, code 0";

    pub(super) fn place(frame: usize) -> usize {
        32 + frame * FRAME
    }

    pub(super) fn past() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_000_000)
    }

    /// A kill's image of one compartment: `logs` holds the log ahead of the first put and behind each one, and `ends`
    /// the frame count at the same moments.
    struct Kill {
        dir: Scratch,
        root: PathBuf,
        at: CompartmentId,
        files: [PathBuf; 3],
        main: Vec<u8>,
        index: Vec<u8>,
        logs: Vec<Vec<u8>>,
        ends: Vec<usize>,
        puts: Vec<Vec<Vec<u8>>>,
        earlier: Vec<Vec<u8>>,
    }

    impl Kill {
        fn of(durability: Durability, anew: bool, lengths: &[&[usize]]) -> Self {
            let at = compartment(588);
            let dir = fresh("commits_behind_a_failing_frame");
            let root = dir.join("root");
            made_store(&dir, &root, &[at]);
            let store = created(&dir, &root, durability);
            let main = root.join(crate::hex(at) + ".db");
            let files = [&main, &sidecar(&main, "-wal"), &sidecar(&main, "-shm")].map(Clone::clone);
            let mut drawn = 0;
            let mut put = |threshold: u64, lengths: &[usize]| {
                store.lock().threshold = threshold;
                let payloads = lengths.iter().map(|length| {
                    drawn += 1;
                    numbered(drawn, *length)
                });
                let payloads: Vec<Vec<u8>> = payloads.collect();
                let batch: Vec<&[u8]> = payloads.iter().map(Vec::as_slice).collect();
                let stored = match batch[..] {
                    [one] => store.put(at, one).map(drop),
                    _ => store.put_batch(at, &batch).map(drop),
                };
                assert_eq!(stored, Ok(()), "a put of the case");
                payloads
            };
            let earlier = 0..if anew { 60 } else { 0 };
            let earlier =
                earlier.flat_map(|before| put(if before == 59 { 1 } else { u64::MAX }, &[700]));
            let earlier = earlier.collect();
            let read = |file: &PathBuf| fs::read(file).unwrap_or_default();
            let (mut logs, mut ends, mut puts) = (vec![read(&files[1])], vec![0], Vec::new());
            for lengths in lengths {
                puts.push(put(u64::MAX, lengths));
                let sql = "PRAGMA main.wal_checkpoint(NOOP)";
                let frames = store.lock().open[&at]
                    .connection
                    .query_row(sql, [], |row| row.get::<_, u32>(1));
                ends.push(frames.expect("the log's frame count") as usize);
                logs.push(read(&files[1]));
            }
            let (main, index) = (read(&files[0]), read(&files[2]));
            drop(store);
            let (log, end) = (&logs[puts.len()], place(ends[puts.len()]));
            assert_eq!(log.len() > end, anew, "an earlier filling behind the end");
            assert!(ends[1] < 26, "the first put opens the filling");
            Self {
                dir,
                root,
                at,
                files,
                main,
                index,
                logs,
                ends,
                puts,
                earlier,
            }
        }

        fn log(&self) -> &[u8] {
            &self.logs[self.puts.len()]
        }

        fn span(&self, put: usize) -> Range<usize> {
            self.ends[put]..self.ends[put + 1]
        }

        fn changed(&self, byte: usize) -> Vec<u8> {
            let mut log = self.log().to_vec();
            log[byte] ^= 1;
            log
        }

        fn lay(&self, log: &[u8]) {
            let bytes = [self.main.as_slice(), log, &self.index];
            for (path, bytes) in self.files.iter().zip(bytes) {
                let mut file = File::options();
                let file = file.write(true).create(true).truncate(true).mode(0o600);
                let file = file.open(path).expect("open a file of the image");
                file.write_all_at(bytes, 0).expect("write the image");
                file.set_modified(past()).expect("set the file's time");
            }
        }

        #[track_caller]
        fn refuses(&self, log: &[u8], what: &str) {
            let unavailable = |detail| Err(PortError::new(PortErrorKind::Unavailable, detail));
            let hash = ContentHash::of(&self.puts[0][0]);
            for by_put in [false, true] {
                self.lay(log);
                let store = open(&self.root);
                let used = || match by_put {
                    true => store.put(self.at, b"a first put").map(drop),
                    false => store.get(self.at, &hash).map(drop),
                };
                assert_eq!(used(), unavailable(LINE), "by a put {by_put}: {what}");
                let (step, class, code) = (STEP, ErrorClass::Other, 0);
                let fault = Fault { step, class, code };
                assert_eq!(store.fault(), Some(fault), "{what}");
                let later = store.put(self.at, b"a later put").map(drop);
                assert_eq!(later, unavailable(QUARANTINED), "the next put: {what}");
                assert_eq!(used(), unavailable(QUARANTINED), "the next call: {what}");
                let held = store.lock().open[&self.at]
                    .connection
                    .db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE);
                assert_eq!(held, Ok(true), "the close checkpoint is held: {what}");
                drop(store);
                let [main, laid] = [0, 1].map(|at| fs::read(&self.files[at]).expect("a file"));
                assert!(main == self.main, "the compartment's file: {what}");
                assert!(laid == log, "the log's bytes: {what}");
                let time = fs::metadata(&self.files[1]).and_then(|log| log.modified());
                assert_eq!(time.ok(), Some(past()), "the log's time: {what}");
            }
        }

        #[track_caller]
        fn opens(&self, log: &[u8], kept: usize, what: &str) {
            self.lay(log);
            let store = open(&self.root);
            for payload in &self.earlier {
                let read = store.get(self.at, &ContentHash::of(payload));
                assert!(read == Ok(Some(payload.clone())), "an earlier put: {what}");
            }
            for (before, payloads) in self.puts.iter().enumerate() {
                for payload in payloads {
                    let read = store.get(self.at, &ContentHash::of(payload));
                    let held = (before < kept).then(|| payload.clone());
                    assert!(read == Ok(held), "put {before} of {kept}: {what}");
                }
            }
            assert_eq!(store.fault(), None, "{what}");
        }

        /// The image `ahead` puts back, with the frames that `written` names by its bits and every other frame as it
        /// stood. The second value counts the puts that stand whole with each frame ahead of them.
        fn torn(&self, ahead: usize, written: u32) -> (Vec<u8>, usize) {
            let first = self.puts.len() - ahead;
            let start = self.ends[first];
            let stands = |frame: usize| written >> (frame - start) & 1 == 1;
            let mut log = self.logs[first].clone();
            for frame in (start..self.ends[self.puts.len()]).filter(|frame| stands(*frame)) {
                let bytes = place(frame)..place(frame + 1);
                log.resize(log.len().max(bytes.end), 0);
                log[bytes.clone()].copy_from_slice(&self.log()[bytes]);
            }
            let whole = (first..self.puts.len()).take_while(|put| self.span(*put).all(stands));
            (log, first + whole.count())
        }
    }

    #[test]
    fn a_page_byte_at_the_middle_frame_of_60_puts_is_refused() {
        for anew in [false, true] {
            let kill = Kill::of(Durability::Full, anew, &[&[40][..]; 60]);
            let middle = kill.changed(place(kill.ends[60] / 2) + PAGE_BYTE);
            kill.refuses(&middle, &format!("anew: {anew}"));
            kill.opens(kill.log(), 60, "the log as the kill left it");
            kill.dir.finish();
        }
    }

    #[test]
    fn one_later_put_behind_the_failing_frame_is_refused() {
        for anew in [false, true] {
            let kill = Kill::of(Durability::Full, anew, &[&[700, 700], &[1_500], &[700]]);
            let (first, ahead, last) = (kill.span(0), kill.span(1), kill.span(2));
            let counts = [&first, &ahead, &last].map(ExactSizeIterator::len);
            assert!(counts.iter().all(|frames| *frames > 2), "{counts:?} frames");
            for (frame, byte) in [
                (first.start, PAGE_BYTE),
                (first.end - 1, PAGE_BYTE),
                (ahead.start, PAGE_BYTE),
                (ahead.end - 1, PAGE_BYTE),
                (ahead.end - 1, STORED_SUM),
            ] {
                let what = format!("byte {byte} of frame {frame} of {counts:?}; anew: {anew}");
                kill.refuses(&kill.changed(place(frame) + byte), &what);
            }
            kill.dir.finish();
        }
    }

    #[test]
    fn a_put_in_flight_opens_with_every_blob_ahead_of_it() {
        for anew in [false, true] {
            let kill = Kill::of(Durability::Full, anew, &[&[40], &[700, 40], &[40], &[40]]);
            let flight = kill.span(3);
            assert!((4..=6).contains(&flight.len()), "{flight:?} in flight");
            for written in 0..1 << flight.len() {
                let (log, whole) = kill.torn(1, written);
                kill.opens(&log, whole, &format!("frames {written:b}; anew: {anew}"));
            }
            let cut = &kill.log()[..place(flight.end - 1) + 300];
            kill.opens(cut, 3, "a log cut inside its last frame");
            let torn = kill.changed(place(flight.start) + PAGE_BYTE);
            kill.opens(&torn, 3, "a page byte in the last put's first frame");
            kill.dir.finish();
        }
    }

    #[test]
    fn a_lost_block_across_a_frames_edge_is_refused() {
        for anew in [false, true] {
            let kill = Kill::of(Durability::Full, anew, &[&[40][..]; 60]);
            let block = |frame| (place(frame) / 512 + 1) * 512;
            let middle = (kill.ends[60] / 2..).find(|frame| block(*frame) >= place(*frame) + 48);
            let frame = middle.expect("a block that holds the next frame's header");
            let (block, edge) = (block(frame)..block(frame) + 512, place(frame + 1));
            let mut log = kill.log().to_vec();
            for lost in [block.start..edge, edge..block.end] {
                assert!(log[lost].iter().any(|byte| *byte != 0), "both frames fail");
            }
            log[block.clone()].fill(0);
            kill.refuses(&log, &format!("the block at {}; anew: {anew}", block.start));
            kill.dir.finish();
        }
    }

    #[test]
    fn a_store_without_a_sync_opens_each_subset_of_its_last_two_puts() {
        for anew in [false, true] {
            let puts: [&[usize]; 5] = [&[40], &[700, 40], &[40], &[40], &[40]];
            let kill = Kill::of(Durability::NoSync, anew, &puts);
            let frames = kill.ends[5] - kill.ends[3];
            assert!((5..=8).contains(&frames), "{frames} frames of two puts");
            for written in 0..1 << frames {
                let (log, whole) = kill.torn(2, written);
                kill.opens(&log, whole, &format!("frames {written:b}; anew: {anew}"));
            }
            kill.dir.finish();
        }
    }

    const SALTS: [u8; 8] = [1, 2, 3, 4, 5, 6, 7, 8];
    const COMPARE: &str = "compare the log with the engine's index";

    fn stored(sum: (u32, u32)) -> [u8; 8] {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&sum.0.to_be_bytes());
        bytes[4..].copy_from_slice(&sum.1.to_be_bytes());
        bytes
    }

    /// A made log and the running checksum ahead of its first frame and behind each one. An uppercase letter gives the
    /// frame a mark. `f` is sound. Behind its sum `p` changes a page byte, `c` and `d` a word of the stored checksum, and
    /// `s` and `u` a salt, and `o` both. `n` holds page number 0, and `r` starts from another checksum than the frame ahead.
    fn made(big: bool, letters: &str) -> (Vec<u8>, Vec<(u32, u32)>) {
        let mut log = [0; 32];
        log[..4].copy_from_slice(&(0x377f_0682 | u32::from(big)).to_be_bytes());
        log[4..8].copy_from_slice(&3_007_000_u32.to_be_bytes());
        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
        log[16..24].copy_from_slice(&SALTS);
        let mut sum = checksum(big, (0, 0), &log[..24]);
        log[24..].copy_from_slice(&stored(sum));
        let (mut log, mut sums) = (log.to_vec(), vec![sum]);
        for letter in letters.chars() {
            let mut frame = [9; FRAME];
            frame[..8].fill(0);
            let kind = letter.to_ascii_lowercase();
            frame[1] = u8::from(kind != 'n');
            frame[4] = u8::from(letter.is_ascii_uppercase());
            frame[8..16].copy_from_slice(&SALTS);
            if kind == 'r' {
                sum.0 ^= 1;
            }
            sum = checksum(big, checksum(big, sum, &frame[..8]), &frame[24..]);
            frame[16..24].copy_from_slice(&stored(sum));
            let changed: &[usize] = match kind {
                'p' => &[PAGE_BYTE],
                'c' => &[16],
                'd' => &[20],
                's' => &[8],
                'u' => &[12],
                'o' => &[8, 12],
                _ => &[],
            };
            for byte in changed {
                frame[*byte] ^= 1;
            }
            log.extend(frame);
            sums.push(sum);
        }
        (log, sums)
    }

    fn index(count: u32, salts: [u8; 8], sum: (u32, u32)) -> [u8; 100] {
        let mut index = [0; 100];
        index[..4].copy_from_slice(&3_007_000_u32.to_ne_bytes());
        index[12] = 1;
        index[14..16].copy_from_slice(&512_u16.to_ne_bytes());
        index[16..20].copy_from_slice(&count.to_ne_bytes());
        index[24..28].copy_from_slice(&sum.0.to_ne_bytes());
        index[28..32].copy_from_slice(&sum.1.to_ne_bytes());
        index[32..40].copy_from_slice(&salts);
        let own = checksum(cfg!(target_endian = "big"), (0, 0), &index[..40]);
        index[40..44].copy_from_slice(&own.0.to_ne_bytes());
        index[44..48].copy_from_slice(&own.1.to_ne_bytes());
        index.copy_within(..48, 48);
        index
    }

    fn laid(path: &PathBuf, bytes: &[u8]) -> File {
        fs::write(path, bytes).expect("write the made log");
        let file = File::options().read(true).write(true).open(path);
        let file = file.expect("open the made log");
        file.set_modified(past()).expect("set the log's time");
        file
    }

    #[test]
    fn the_walk_judges_each_failing_frame_by_its_own_mark() {
        let dir = fresh("a_made_tail_of_a_log");
        let path = dir.made_file(dir.join("log"));
        let judged = |bytes: &[u8], index: [u8; 100]| {
            let (file, syncs) = (laid(&path, bytes), std::cell::Cell::new(0));
            let sync = |_: &File| {
                syncs.set(syncs.get() + 1);
                Ok(())
            };
            let failed = |error: std::io::Error| -> crate::error::Failure {
                panic!("the log's I/O fails: {error}")
            };
            let answer = compare(&file, Some(index), 512, &sync, failed);
            let step = answer.err().and_then(|failure| failure.fault);
            let time = file.metadata().and_then(|log| log.modified()).ok();
            assert!(
                step.is_none() || (time, syncs.get()) == (Some(past()), 0),
                "a refusal writes and syncs nothing"
            );
            assert!(fs::read(&path).is_ok_and(|log| log == bytes), "the bytes");
            step.map(|fault| fault.step)
        };
        for (tail, refused) in [
            ("", false),
            ("fFfF", false),
            ("pfF", false),
            ("pfFfF", true),
            ("PfF", true),
            ("fP", false),
            ("cfF", false),
            ("cfFF", true),
            ("CF", true),
            ("DF", true),
            ("cCF", true),
            ("ccCF", false),
            ("pCF", true),
            ("cPF", true),
            ("ppFF", true),
            ("PpF", false),
            ("sF", false),
            ("SF", true),
            ("UF", true),
            ("oF", false),
            ("OF", true),
            ("nF", false),
            ("NF", true),
            ("PNfF", true),
            ("rfFrfF", false),
            ("RrFR", false),
        ] {
            for (big, ahead) in [(false, ""), (true, ""), (false, "fF"), (true, "fF")] {
                let what = format!("{tail:?} behind {ahead:?}; big-endian: {big}");
                let (bytes, sums) = made(big, &[ahead, tail].concat());
                let count = u32::try_from(ahead.len()).expect("a count");
                let sum = if count == 0 {
                    (0, 0)
                } else {
                    sums[ahead.len()]
                };
                let expected = refused.then_some(STEP);
                assert_eq!(judged(&bytes, index(count, SALTS, sum)), expected, "{what}");
                let unlike = (count > 0).then_some(COMPARE);
                let other = index(count, [8; 8], sum);
                assert_eq!(judged(&bytes, other), unlike, "other salts; {what}");
                let mut torn = bytes.clone();
                torn[24] ^= 1;
                let answer = judged(&torn, index(count, SALTS, sum));
                assert_eq!(answer, Some(COMPARE), "a torn header; {what}");
                let short = judged(&bytes[..31], index(count, SALTS, sum));
                assert_eq!(short, unlike, "a log of 31 bytes; {what}");
                if count == 0 || refused {
                    let mut other = bytes;
                    other[1] ^= 1;
                    let header = checksum(big, (0, 0), &other[..24]);
                    other[24..32].copy_from_slice(&stored(header));
                    let answer = judged(&other, index(count, SALTS, sum));
                    let ignored = (!tail.is_empty()).then_some(FIRST_BLOCK);
                    let step = if count == 0 { ignored } else { expected };
                    assert_eq!(answer, step, "another magic; {what}");
                }
            }
        }
        dir.finish();
    }

    #[test]
    fn a_count_of_0_walks_where_both_of_the_headers_salts_are_the_indexs() {
        let dir = fresh("a_made_tail_under_one_other_salt");
        let path = dir.made_file(dir.join("log"));
        let (bytes, _) = made(false, "pfFfF");
        let step = |salts: [u8; 8]| {
            let file = laid(&path, &bytes);
            let failed = |error: std::io::Error| -> crate::error::Failure {
                panic!("the log's I/O fails: {error}")
            };
            let index = Some(index(0, salts, (0, 0)));
            let answer = compare(&file, index, 512, &|_: &File| Ok(()), failed);
            let step = answer.err().and_then(|failure| failure.fault);
            assert!(fs::read(&path).is_ok_and(|log| log == bytes), "the bytes");
            step.map(|fault| fault.step)
        };
        assert_eq!(step(SALTS), Some(STEP), "both salts are the index's");
        for byte in [0, 3, 4, 7] {
            let mut salts = SALTS;
            salts[byte] ^= 1;
            assert_eq!(step(salts), None, "byte {byte} of the index's salts");
        }
        dir.finish();
    }

    struct Unread {
        log: File,
        from: u64,
    }

    impl std::borrow::Borrow<File> for Unread {
        fn borrow(&self) -> &File {
            &self.log
        }
    }

    impl FileExt for Unread {
        fn read_at(&self, bytes: &mut [u8], at: u64) -> std::io::Result<usize> {
            if at + bytes.len() as u64 > self.from {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            self.log.read_at(bytes, at)
        }

        fn write_at(&self, bytes: &[u8], at: u64) -> std::io::Result<usize> {
            self.log.write_at(bytes, at)
        }
    }

    impl Log for Unread {}

    #[test]
    fn a_failed_read_behind_the_count_fails_the_step_ahead_of_its_first_write() {
        const SYNC: &str = "sync the compartment's log";
        let dir = fresh("a_failed_read_behind_the_count");
        let path = dir.made_file(dir.join("log"));
        for tail in ["fF", "pfFfF"] {
            let (bytes, sums) = made(false, &["fF", tail].concat());
            for (count, sum) in [(0, (0, 0)), (2, sums[2])] {
                let from = 32 + u64::from(count) * FRAME as u64;
                let log = laid(&path, &bytes);
                let log = Unread { log, from };
                let syncs = std::cell::Cell::new(0);
                let sync = |_: &File| {
                    syncs.set(syncs.get() + 1);
                    Ok(())
                };
                let failed = |error: std::io::Error| {
                    Fault::io(SYNC, &error).quarantine(PortErrorKind::Unavailable)
                };
                let answer = compare(&log, Some(index(count, SALTS, sum)), 512, &sync, failed);
                let what = format!("{tail:?} behind a count of {count}");
                let answer = answer.map_err(|failure| (failure.error.kind(), failure.fault));
                let (step, class, code) = (SYNC, ErrorClass::Io, 5);
                let fault = Some(Fault { step, class, code });
                assert_eq!(answer, Err((PortErrorKind::Unavailable, fault)), "{what}");
                let time = log.log.metadata().and_then(|log| log.modified()).ok();
                assert_eq!((time, syncs.get()), (Some(past()), 0), "{what}");
                assert!(fs::read(&path).is_ok_and(|log| log == bytes), "{what}");
            }
        }
        dir.finish();
    }

    #[test]
    fn the_walk_reads_each_whole_frame_past_its_first_piece_and_answers_a_failed_read() {
        let dir = fresh("a_made_tail_of_two_pieces");
        let path = dir.made_file(dir.join("log"));
        let (mut bytes, sums) = made(false, &format!("P{}F", "f".repeat(2_000)));
        assert!(
            place(2_001) > 1 << 20,
            "the last frame stands in a second piece"
        );
        let end = bytes.len() as u64;
        bytes.extend([9; 100]);
        let (file, head) = (
            laid(&path, &bytes),
            bytes[..32].try_into().expect("32 bytes"),
        );
        let walk = |end| later_commit(&file, 32..end, FRAME, &head, sums[0]);
        assert!(
            matches!(walk(end + 100), Ok(true)),
            "a partial frame behind it"
        );
        assert!(matches!(walk(end), Ok(true)), "whole frames alone");
        assert!(
            matches!(walk(end - 1), Ok(false)),
            "the mark's frame cut by a byte"
        );
        let failed = walk(end + 2 * FRAME as u64).map_err(|error| error.kind());
        assert_eq!(
            failed,
            Err(std::io::ErrorKind::UnexpectedEof),
            "a short file"
        );
        let (mut holed, _) = made(false, "P");
        holed.resize(place(2_001), 0);
        holed.extend(&made(false, "rFF").0[32..]);
        let end = holed.len() as u64;
        let file = laid(&path, &holed);
        let walked = later_commit(&file, 32..end, FRAME, &head, sums[0]);
        assert!(
            matches!(walked, Ok(true)),
            "a later mark behind a hole longer than a piece"
        );
        dir.finish();
    }

    struct Counted {
        log: File,
        asks: bool,
        reads: std::cell::RefCell<Vec<(u64, usize)>>,
    }

    impl FileExt for Counted {
        fn read_at(&self, bytes: &mut [u8], at: u64) -> std::io::Result<usize> {
            self.reads.borrow_mut().push((at, bytes.len()));
            self.log.read_exact_at(bytes, at).map(|()| bytes.len())
        }

        fn write_at(&self, bytes: &[u8], at: u64) -> std::io::Result<usize> {
            self.log.write_at(bytes, at)
        }
    }

    #[test]
    fn the_walk_reads_the_most_whole_frames_within_1_mib_and_then_the_rest() {
        let dir = fresh("a_made_tail_read_in_pieces");
        let path = dir.made_file(dir.join("log"));
        let (bytes, sums) = made(false, &"f".repeat(2_002));
        let head = bytes[..32].try_into().expect("32 bytes");
        let piece = (1 << 20) / FRAME * FRAME;
        let rest = bytes.len() - 32 - piece;
        assert!(rest > 0 && rest < piece, "a second piece of {rest} bytes");
        let log = Counted {
            log: laid(&path, &bytes),
            asks: false,
            reads: std::cell::RefCell::default(),
        };
        let walked = later_commit(&log, 32..bytes.len() as u64, FRAME, &head, sums[0]);
        assert!(matches!(walked, Ok(false)), "sound frames alone");
        let reads = log.reads.into_inner();
        assert_eq!(reads, [(32, piece), (32 + piece as u64, rest)], "the reads");
        dir.finish();
    }

    impl Log for Counted {
        fn next_data(&self, from: u64) -> rustix::io::Result<u64> {
            let last = self.reads.borrow().last().copied();
            let (at, length) = last.expect("a piece read ahead of the seek");
            let mut piece = vec![1; length];
            self.log.read_exact_at(&mut piece, at).expect("the piece");
            let zeros = piece.iter().all(|byte| *byte == 0);
            assert!(zeros, "a seek behind the piece at {at}, which holds data");
            let asked = self.asks.then(|| self.log.next_data(from));
            asked.unwrap_or(Err(rustix::io::Errno::INVAL))
        }
    }

    const BEHIND: u64 = 70 << 20;
    const HAS_DATA_SEEK: bool = cfg!(any(
        target_vendor = "apple",
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "illumos",
        target_os = "solaris"
    ));

    type Writes<'a> = &'a [(u64, &'a [u8])];

    fn over_a_hole<T: std::fmt::Debug + PartialEq>(
        path: &PathBuf,
        each: usize,
        walk: impl Fn(&Counted, Range<u64>) -> std::io::Result<T>,
    ) -> impl Fn(u64, Writes<'_>, T, &[u64]) {
        move |end, writes, answer, read| {
            let start = BEHIND - 66 * each as u64;
            let file = laid(path, &[7; 32]);
            file.set_len(end + (1 << 20)).expect("set the length");
            for (at, bytes) in [&[(start, &[0; 9_000][..])], writes].concat() {
                file.write_all_at(bytes, at).expect("write the log");
            }
            let every = (start..end).step_by(each);
            let every = every.map(|at| (at, each.min((end - at) as usize)));
            let every: Vec<_> = every.collect();
            let read: Vec<_> = read.iter().map(|n| every[*n as usize]).collect();
            let read = if HAS_DATA_SEEK { read } else { every.clone() };
            for (asks, expected) in [(true, read), (false, every)] {
                let log = file.try_clone().expect("the log");
                let reads = std::cell::RefCell::default();
                let log = Counted { log, asks, reads };
                let walked = walk(&log, start..end).expect("read the log");
                assert_eq!(walked, answer, "to {end}; asks: {asks}");
                assert_eq!(log.reads.into_inner(), expected, "to {end}; asks: {asks}");
            }
        }
    }

    #[test]
    fn each_walk_passes_a_hole_and_answers_as_the_walk_that_reads_every_piece() {
        const DATA: u64 = BEHIND + 800 * FRAME as u64;
        const LAST: u64 = DATA + (4 << 20);
        const EDGE: u64 = BEHIND + (6 << 16);
        let dir = fresh("a_passed_hole");
        let path = dir.made_file(dir.join("log"));
        let passes = over_a_hole(&path, 1 << 20, past_zeros);
        let parts: Writes = &[(DATA, &[0; 1 << 20]), (LAST, &[8])];
        passes(DATA + 9, &[(DATA, &[8])], DATA, &[0, 66]);
        passes(DATA, &[], DATA, &[0]);
        passes(DATA, &[(DATA + (1 << 17), &[8])], DATA, &[0]);
        passes(LAST + 1, parts, LAST, &[0, 66, 67, 70]);
        passes(EDGE, &[(EDGE, &[8])], EDGE, &[0]);
        let (made, _) = made(false, "RFFrFF");
        let head = made.first_chunk().expect("the log's header");
        let span = (1 << 20) / FRAME * FRAME;
        let passes = over_a_hole(&path, span, |log, behind| {
            later_commit(log, behind, FRAME, head, (0, 0))
        });
        let commits = &made[place(3)..];
        let end = DATA + commits.len() as u64;
        passes(end, &[(DATA, commits)], true, &[0, 66]);
        passes(DATA, &[], false, &[0]);
        let ahead = BEHIND - (65 * span + FRAME) as u64;
        let failing = (ahead, &made[place(0)..place(1)]);
        let chained = (BEHIND, &made[place(1)..place(2)]);
        passes(DATA, &[failing, chained], false, &[0, 1, 66]);
        dir.finish();
    }

    #[test]
    fn behind_a_piece_of_fewer_than_three_frames_later_commit_reads_the_next_piece() {
        let dir = fresh("a_hole_under_wide_frames");
        let path = dir.made_file(dir.join("log"));
        let (made, _) = made(false, "");
        let head = made.first_chunk().expect("the log's header");
        for (frame, read) in [(65_560, vec![0, 66]), (400_024, (0..67).collect())] {
            let over = |sum, frame: &[u8]| {
                checksum(false, checksum(false, sum, &frame[..8]), &frame[24..])
            };
            let marked = |sum| {
                let mut each = vec![7; frame];
                each[..8].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]);
                each[8..16].copy_from_slice(&SALTS);
                let sum = over(sum, &each);
                each[16..24].copy_from_slice(&stored(sum));
                each
            };
            let blank = vec![0; frame];
            let mut both = marked(over(over((1, 2), &blank), &blank));
            both.extend(marked(over((0, 0), &both)));
            let passes = over_a_hole(&path, (1 << 20) / frame * frame, |log, behind| {
                later_commit(log, behind, frame, head, (1, 2))
            });
            let end = BEHIND + both.len() as u64;
            passes(end, &[(BEHIND, &both)], true, &read);
        }
        dir.finish();
    }

    #[test]
    fn a_tail_shorter_than_a_frame_is_neither_read_nor_followed_by_a_seek() {
        let dir = fresh("a_tail_shorter_than_a_frame");
        let path = dir.made_file(dir.join("log"));
        let (made, sums) = made(false, "F");
        let log = Counted {
            log: laid(&path, &made),
            asks: true,
            reads: std::cell::RefCell::default(),
        };
        let head = made.first_chunk().expect("the log's header");
        let walked = later_commit(&log, 32..made.len() as u64 - 1, FRAME, head, sums[0]);
        assert!(matches!(walked, Ok(false)), "a frame one byte short");
        assert_eq!(log.reads.into_inner(), [], "the reads");
        dir.finish();
    }

    #[test]
    fn over_a_log_cut_inside_a_hole_a_walk_ends_where_the_seek_finds_no_data() {
        const END: u64 = 32 + (10 << 20);
        let dir = fresh("a_log_cut_inside_a_hole");
        let path = dir.made_file(dir.join("log"));
        let (mut bytes, _) = made(false, "");
        let head = *bytes.first_chunk().expect("the log's header");
        bytes.resize(9_000, 0);
        let file = laid(&path, &bytes);
        file.set_len(3 << 20).expect("cut the log");
        let asked = file.next_data(32 + (1 << 20));
        let errno = if HAS_DATA_SEEK {
            rustix::io::Errno::NXIO
        } else {
            rustix::io::Errno::NOSYS
        };
        assert_eq!(asked, Err(errno));
        let short = std::io::ErrorKind::UnexpectedEof;
        for asks in [true, false] {
            let (first, later) = if asks && HAS_DATA_SEEK {
                (Ok(END), Ok(false))
            } else {
                (Err(short), Err(short))
            };
            let log = || Counted {
                log: file.try_clone().expect("the log"),
                asks,
                reads: std::cell::RefCell::default(),
            };
            let walked = past_zeros(&log(), 32..END).map_err(|error| error.kind());
            assert_eq!(walked, first, "the first-block test; asks: {asks}");
            let walked = later_commit(&log(), 32..END, FRAME, &head, (0, 0));
            let walked = walked.map_err(|error| error.kind());
            assert_eq!(walked, later, "the walk for a later commit; asks: {asks}");
        }
        dir.finish();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn compare_reads_a_few_pieces_of_a_log_that_holds_a_hole_of_128() {
        let dir = fresh("a_hole_under_compare");
        let path = dir.made_file(dir.join("log"));
        let file = laid(&path, &made(false, "").0);
        file.set_len(32 + (128 << 20)).expect("set the length");
        let failed = |error: std::io::Error| -> crate::error::Failure {
            panic!("the log's I/O fails: {error}")
        };
        let index = Some(index(0, SALTS, (0, 0)));
        let read = || {
            let io = fs::read_to_string("/proc/thread-self/io").expect("the thread's I/O");
            let count = io.lines().find_map(|line| line.strip_prefix("rchar: "));
            count.and_then(|count| count.parse::<u64>().ok())
        };
        let before = read().expect("the bytes read ahead of the call");
        let answer = compare(&file, index, 512, &|_: &File| Ok(()), failed);
        let read = read().expect("the bytes read behind the call") - before;
        assert!(answer.is_ok(), "a log of zeros behind its header");
        assert!(read < 8 << 20, "bytes: {read}");
        dir.finish();
    }

    struct Told<'a> {
        bytes: Writes<'a>,
        zeros: u64,
        data: rustix::io::Result<u64>,
        reads: std::cell::RefCell<Vec<u64>>,
    }

    impl FileExt for Told<'_> {
        fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
            self.reads.borrow_mut().push(at);
            assert!(self.reads.borrow().len() < 9, "the walk ends");
            into.fill(0);
            for (from, bytes) in self.bytes.iter().filter(|held| held.0 >= at) {
                let skip = (from - at) as usize;
                if let Some(held) = into.get_mut(skip..skip + bytes.len()) {
                    held.copy_from_slice(bytes);
                }
            }
            Ok(into.len())
        }

        fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
            unreachable!("the walk writes nothing")
        }
    }

    impl Log for Told<'_> {
        fn next_data(&self, from: u64) -> rustix::io::Result<u64> {
            if from <= self.zeros {
                return Ok(self.zeros);
            }
            self.data
        }
    }

    #[test]
    fn each_walk_judges_an_answer_at_its_ranges_end_below_the_asked_offset_or_failed() {
        let (made, _) = made(false, "RFF");
        let head = made.first_chunk().expect("the log's header");
        type Finds<'a> = &'a dyn Fn(&Told<'_>, u64) -> bool;
        let rows: [(u64, &[u8], Finds); 2] = [
            (1 << 20, &[8], &|log, end| {
                past_zeros(log, 32..end).expect("read the log") == end - 1
            }),
            (1_956 * FRAME as u64, &made[32..], &|log, end| {
                later_commit(log, 32..end, FRAME, head, (0, 0)).expect("read the log")
            }),
        ];
        for (each, bytes, finds) in rows {
            let ends = |pieces: u64| 32 + pieces * each + 100 * FRAME as u64;
            let judged =
                |end: u64, zeros, data: rustix::io::Result<u64>, found: bool, read: &[u64]| {
                    let bytes = &[(end - bytes.len() as u64, bytes)];
                    let reads = std::cell::RefCell::default();
                    let log = Told {
                        bytes,
                        zeros,
                        data,
                        reads,
                    };
                    assert_eq!(finds(&log, end), found, "{data:?}, pieces of {each}");
                    let read: Vec<_> = read.iter().map(|n| 32 + n * each).collect();
                    assert_eq!(log.reads.into_inner(), read, "{data:?}, pieces of {each}");
                };
            let (zeros, end) = (32 + 2 * each, ends(4));
            judged(end, zeros, Ok(end - 1), true, &[0, 2, 4]);
            let end = ends(2);
            judged(end, 0, Ok(end - 1), true, &[0, 2]);
            judged(end, 0, Ok(end), false, &[0]);
            judged(end, 0, Ok(end + 1), false, &[0]);
            judged(end, 0, Ok(0), true, &[0, 1, 2]);
            for code in [1, 5, 9, 22, 29, 38, 75, 95, 117] {
                let failed = rustix::io::Errno::from_raw_os_error(code);
                judged(end, 0, Err(failed), true, &[0, 1, 2]);
            }
        }
    }

    #[test]
    fn behind_a_hole_later_commit_holds_no_sum_and_no_mark_of_a_frame_ahead_of_it() {
        let (made, sums) = made(false, "RFF");
        let head = made.first_chunk().expect("the log's header");
        let frame = |n: usize| &made[place(n)..place(n + 1)];
        let over = |sum, n| {
            let sum = checksum(false, sum, &frame(n)[..8]);
            checksum(false, sum, &frame(n)[24..])
        };
        let summed = |sum, n| {
            let mut each = frame(n).to_vec();
            each[16..24].copy_from_slice(&stored(over(sum, n)));
            each
        };
        let (each, size) = (1_956 * FRAME as u64, FRAME as u64);
        let (ahead, behind) = ((32 + each - size, frame(0)), 32 + 3 * each);
        let (of_zeros, later) = (summed((0, 0), 1), summed(over((0, 0), 1), 2));
        let computed = summed(over((0, 0), 0), 1);
        let on_zeros = summed(checksum(false, sums[1], &[0; FRAME - 16]), 1);
        let rows: [(Writes, bool); 4] = [
            (&[ahead, (behind, &of_zeros)], false),
            (&[ahead, (behind, frame(1)), (behind + size, &later)], true),
            (&[ahead, (behind, &computed), (behind + size, &later)], true),
            (&[ahead, (behind, &on_zeros), (behind + size, &later)], true),
        ];
        for (bytes, stands) in rows {
            let every = Err(rustix::io::Errno::INVAL);
            for (data, read) in [(Ok(behind), &[0, 1, 3][..]), (every, &[0, 1, 2, 3])] {
                let reads = std::cell::RefCell::default();
                let log = Told {
                    bytes,
                    zeros: 0,
                    data,
                    reads,
                };
                let walked = later_commit(&log, 32..behind + 2 * size, FRAME, head, (0, 0));
                let walked = walked.expect("read the log");
                assert_eq!(walked, stands, "{} frames, {data:?}", bytes.len());
                let read: Vec<_> = read.iter().map(|n| 32 + n * each).collect();
                assert_eq!(log.reads.into_inner(), read, "the reads, {data:?}");
            }
        }
    }

    fn failing_ahead(kill: &Kill) -> (Vec<u8>, usize) {
        let (ahead, last) = (kill.span(1), kill.span(2));
        assert!(last.len() > 2, "{last:?} frames of the last put");
        let failing = ahead.end - 1;
        (kill.changed(place(failing) + PAGE_BYTE), failing)
    }

    fn continued(log: &[u8], sum: (u32, u32), frame: usize) -> (u32, u32) {
        let (big, frame) = (log[3] & 1 == 1, &log[place(frame)..place(frame + 1)]);
        checksum(big, checksum(big, sum, &frame[..8]), &frame[24..])
    }

    fn stored_at(log: &[u8], frame: usize) -> (u32, u32) {
        let word = |at: usize| u32::from_be_bytes(log[at..at + 4].try_into().expect("a word"));
        (word(place(frame) + 16), word(place(frame) + 20))
    }

    #[test]
    fn a_mark_in_a_frame_that_the_logs_end_cuts_is_no_later_commit() {
        for anew in [false, true] {
            let kill = Kill::of(Durability::Full, anew, &[&[700, 700], &[1_500], &[700]]);
            let (mut log, _) = failing_ahead(&kill);
            let (last, end) = (kill.span(2).end - 1, place(kill.span(2).end));
            log[end - 100..end].fill(0);
            let sum = continued(&log, stored_at(&log, last - 1), last);
            log[place(last) + 16..place(last) + 24].copy_from_slice(&stored(sum));
            kill.refuses(&log, &format!("the last frame whole; anew: {anew}"));
            let cut = &log[..end - 100];
            kill.opens(cut, 1, &format!("the last frame cut; anew: {anew}"));
            kill.dir.finish();
        }
    }

    #[test]
    fn a_frame_that_continues_a_sum_held_ahead_of_a_chained_frame_starts_anew() {
        for anew in [false, true] {
            let kill = Kill::of(Durability::Full, anew, &[&[700, 700], &[1_500], &[700]]);
            let (mut log, failing) = failing_ahead(&kill);
            kill.refuses(&log, &format!("the last put as written; anew: {anew}"));
            let last = kill.span(2);
            let mut sum = stored_at(&log, failing - 1);
            for frame in [failing, last.start] {
                sum = continued(&log, sum, frame);
            }
            for frame in last.start + 1..last.end {
                sum = continued(&log, sum, frame);
                log[place(frame) + 16..place(frame) + 24].copy_from_slice(&stored(sum));
            }
            kill.opens(
                &log,
                1,
                &format!("the computed sum continued; anew: {anew}"),
            );
            kill.dir.finish();
        }
    }
}

mod a_first_block_not_as_written {
    use std::cell::RefCell;
    use std::fs::{self, File};
    use std::ops::Range;
    use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{CompartmentId, ContentHash};

    use super::scratch::Scratch;
    use super::{SYNCED, compartment, created, entry_at, fresh, made_store, numbered, open};
    use crate::file::sidecar;
    use crate::write::{Log, checksum, compare, not_as_written};
    use crate::{Durability, ErrorClass, Fault};

    const FRAME: usize = 536;
    pub(super) const STEP: &str = "find the log's first block as it was written";
    const COMPARE: &str = "compare the log with the engine's index";
    pub(super) const LINE: &str = "the first block of this compartment's log does not stand as it was written; copy the data directory aside with the service stopped and run no word on this root";

    type Image = [Vec<u8>; 2];

    struct Filling {
        first: Image,
        last: Image,
        stored: Vec<Vec<u8>>,
    }

    struct Fillings {
        dir: Scratch,
        root: PathBuf,
        at: CompartmentId,
        files: [PathBuf; 2],
        each: Vec<Filling>,
    }

    fn past() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_000_000)
    }

    fn noted(file: &File) -> std::io::Result<()> {
        let held = file.metadata()?;
        SYNCED.with_borrow_mut(|synced| synced.push((held.dev(), held.ino())));
        file.sync_all()
    }

    fn place(frame: usize) -> usize {
        32 + frame * FRAME
    }

    fn live(log: &[u8]) -> usize {
        let frames = log[32..].as_chunks::<FRAME>().0.iter();
        frames
            .take_while(|frame| frame[8..16] == log[16..24])
            .count()
    }

    fn marks(log: &[u8]) -> usize {
        let frames = log[32..].as_chunks::<FRAME>().0.iter();
        frames.filter(|frame| frame[4..8] != [0; 4]).count()
    }

    mod salts {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/sqlite/fillings.rs"
        ));
    }

    impl Fillings {
        fn of(first: usize) -> Self {
            let at = compartment(598);
            let dir = fresh("a_first_block_not_as_written");
            let root = dir.join("root");
            made_store(&dir, &root, &[at]);
            let store = created(&dir, &root, Durability::Full);
            let main = root.join(crate::hex(at) + ".db");
            let files = [sidecar(&main, ""), sidecar(&main, "-wal")];
            let image = || files.each_ref().map(|path| fs::read(path).expect("a file"));
            let mut stored = Vec::new();
            let mut put = |threshold: u64, lengths: &[usize]| {
                store.lock().threshold = threshold;
                let ahead = stored.len();
                stored.extend((ahead..).zip(lengths).map(|(n, len)| numbered(n, *len)));
                let batch: Vec<&[u8]> = stored[ahead..].iter().map(Vec::as_slice).collect();
                let written = match batch[..] {
                    [one] => store.put(at, one).map(drop),
                    _ => store.put_batch(at, &batch).map(drop),
                };
                assert_eq!(written, Ok(()), "a put of the case");
                stored.clone()
            };
            put(1, &[700]);
            salts::before_three_fillings(&store.lock().open[&at].connection, &files[1]);
            let mut each: Vec<Filling> = Vec::new();
            for (filling, more) in [6, 4, 2].into_iter().enumerate() {
                put(u64::MAX, &[first]);
                let first = image();
                if let Some(earlier) = each.last() {
                    let salt =
                        |log: &[u8]| u32::from_be_bytes(*log[16..].first_chunk().expect("a salt"));
                    let next = salt(&earlier.last[1]).wrapping_add(1);
                    assert_eq!(salt(&first[1]), next, "the log started anew");
                }
                for _ in 1..more {
                    put(u64::MAX, &[40, 700]);
                }
                let stored = put(if filling < 2 { 1 } else { u64::MAX }, &[40]);
                let last = image();
                each.push(Filling {
                    first,
                    last,
                    stored,
                });
            }
            drop(store);
            Self {
                dir,
                root,
                at,
                files,
                each,
            }
        }

        fn lay(&self, main: &[u8], log: &[u8]) {
            for (path, bytes) in self.files.iter().zip([main, log]) {
                let mut file = File::options();
                let file = file.write(true).create(true).truncate(true).mode(0o600);
                let file = file.open(path).expect("open a file of the image");
                file.write_all_at(bytes, 0).expect("write the image");
                file.set_modified(past()).expect("set the file's time");
            }
        }

        #[track_caller]
        fn refuses(&self, log: &[u8], what: &str) {
            self.answers(log, STEP, LINE, what);
        }

        #[track_caller]
        fn answers(&self, log: &[u8], step: &'static str, line: &str, what: &str) {
            let unavailable =
                |detail: &str| Err(PortError::new(PortErrorKind::Unavailable, detail));
            let quarantined = format!(
                "the handle is quarantined by its first fault: {step} failed: other error, code 0"
            );
            let (main, hash) = (&self.each[2].last[0], ContentHash::of(&numbered(0, 700)));
            for by_put in [false, true] {
                self.lay(main, log);
                let mut store = open(&self.root);
                store.sync = noted;
                SYNCED.take();
                let used = || match by_put {
                    true => store.put(self.at, b"a first put").map(drop),
                    false => store.get(self.at, &hash).map(drop),
                };
                assert_eq!(used(), unavailable(line), "by a put {by_put}: {what}");
                let (class, code) = (ErrorClass::Other, 0);
                let fault = Fault { step, class, code };
                assert_eq!(store.fault(), Some(fault), "{what}");
                let later = store.put(self.at, b"a later put").map(drop);
                assert_eq!(later, unavailable(&quarantined), "the next put: {what}");
                assert_eq!(used(), unavailable(&quarantined), "the next call: {what}");
                let log_entry = entry_at(&self.files[1]).expect("the log stands");
                assert!(
                    !SYNCED.take().contains(&log_entry),
                    "no sync of the log: {what}"
                );
                drop(store);
                self.keeps(log, what);
            }
        }

        #[track_caller]
        fn keeps(&self, log: &[u8], what: &str) {
            let kept = self.files.each_ref().map(|path| fs::read(path).ok());
            let main = &self.each[2].last[0];
            assert!(kept[0].as_ref() == Some(main), "the file's bytes: {what}");
            assert!(kept[1].as_deref() == Some(log), "the log's bytes: {what}");
            let time = fs::metadata(&self.files[1]).and_then(|log| log.modified());
            assert_eq!(time.ok(), Some(past()), "the log's time: {what}");
        }

        #[track_caller]
        fn damages(&self, log: &[u8], what: &str) {
            self.lay(&self.each[2].last[0], log);
            let store = open(&self.root);
            let detail = "the compartment's file: Damaged { code: 11 }";
            let refused = Err(PortError::new(PortErrorKind::Refused, detail));
            let hash = ContentHash::of(&numbered(0, 700));
            assert_eq!(store.get(self.at, &hash).map(drop), refused, "{what}");
            assert_eq!(store.fault(), None, "{what}");
            drop(store);
            self.keeps(log, what);
        }
    }

    #[test]
    fn a_header_of_zeros_ahead_of_numbered_frames_is_refused() {
        let fillings = Fillings::of(40);
        for lost in [32, 4_096] {
            let mut log = fillings.each[2].last[1].clone();
            log[..lost].fill(0);
            fillings.refuses(&log, &format!("{lost} zero bytes"));
        }
        fillings.dir.finish();
    }

    #[test]
    fn the_header_of_an_earlier_filling_is_refused() {
        let fillings = Fillings::of(4_000);
        let present = &fillings.each[2].last[1];
        let (cut, left) = (place(live(present)), present.len());
        assert!(cut < left, "an earlier filling behind the live end");
        for (age, length) in [(1, cut), (1, left), (2, cut)] {
            let block = &fillings.each[2 - age].last[1][..4_096];
            assert_eq!(marks(block), 0, "no commit ends inside the block");
            let mut log = present[..length].to_vec();
            log[..4_096].copy_from_slice(block);
            let what = format!("{age} old, {length} of {left} bytes");
            fillings.refuses(&log, &what);
            log[24] ^= 1;
            let line = format!("{COMPARE} failed: other error, code 0");
            fillings.answers(&log, COMPARE, &line, &format!("a torn header, {what}"));
        }
        fillings.dir.finish();
    }

    #[test]
    fn earlier_frames_admitted_under_their_header_are_refused_with_no_write_ahead() {
        for (first, damaged) in [(700, false), (40, true)] {
            let fillings = Fillings::of(first);
            let present = &fillings.each[2].last[1];
            for age in [1, 2] {
                let earlier = &fillings.each[2 - age];
                let first = place(live(&earlier.first[1]));
                let earlier = &earlier.last[1];
                assert!(first <= 4_096, "a first commit of {first} bytes");
                for own in [first, 4_096] {
                    assert!(marks(&earlier[..own]) > 0, "a commit inside {own} bytes");
                    let mut log = present[..place(live(present))].to_vec();
                    assert!(own < log.len(), "frames of the present filling behind");
                    log[..own].copy_from_slice(&earlier[..own]);
                    let what = format!("{age} old, {own} bytes");
                    if damaged {
                        fillings.damages(&log, &what);
                    } else {
                        fillings.refuses(&log, &what);
                        let index = fs::read(sidecar(&fillings.files[0], "-shm"));
                        let index = index.expect("the refused store's index");
                        assert_ne!(index[16..20], [0; 4], "frames admitted: {what}");
                    }
                }
            }
            fillings.dir.finish();
        }
    }

    #[test]
    fn a_newer_frame_is_refused_behind_the_copied_count_and_the_salts() {
        let host = cfg!(target_endian = "big");
        let dir = fresh("a_first_block_not_as_written_order");
        let path = dir.made_file(dir.join("log"));
        let mut log = vec![7; place(2)];
        for (at, word) in [(0, 0x377f_0682_u32), (8, 512), (place(1) + 8, 0x0707_0708)] {
            log[at..at + 4].copy_from_slice(&word.to_be_bytes());
        }
        let sum = checksum(false, (0, 0), &log[..24]);
        log[24..28].copy_from_slice(&sum.0.to_be_bytes());
        log[28..32].copy_from_slice(&sum.1.to_be_bytes());
        fs::write(&path, &log).expect("write the made log");
        let file = File::options().read(true).write(true).open(&path);
        let file = file.expect("open the made log");
        file.set_modified(past()).expect("set the log's time");
        let sync = |_: &File| panic!("a sync of the log");
        let failed = |error: std::io::Error| panic!("the log's I/O fails: {error}");
        for (count, copied, salt, step) in [
            (1_u32, 1_u32, 7, STEP),
            (1, 2, 7, COMPARE),
            (1, 1, 9, COMPARE),
            (0, 1, 9, STEP),
        ] {
            let mut index = [0; 100];
            index[12] = 1;
            index[16..20].copy_from_slice(&count.to_ne_bytes());
            index[32..40].fill(salt);
            let own = checksum(host, (0, 0), &index[..40]);
            index[40..44].copy_from_slice(&own.0.to_ne_bytes());
            index[44..48].copy_from_slice(&own.1.to_ne_bytes());
            index.copy_within(..48, 48);
            index[96..].copy_from_slice(&copied.to_ne_bytes());
            let answer = compare(&file, Some(index), 512, &sync, failed);
            let found = answer.err().and_then(|failure| failure.fault);
            let what = format!("a count of {count}, {copied} copied, salts of {salt}");
            assert_eq!(found.map(|fault| fault.step), Some(step), "{what}");
            assert!(fs::read(&path).is_ok_and(|kept| kept == log), "{what}");
            let time = file.metadata().and_then(|log| log.modified());
            assert_eq!(time.ok(), Some(past()), "the log's time: {what}");
        }
        drop(file);
        dir.finish();
    }

    #[test]
    fn a_log_of_31_bytes_passes_at_a_count_of_0_and_is_refused_above_it() {
        let host = cfg!(target_endian = "big");
        let dir = fresh("a_first_block_not_as_written_short");
        let path = dir.made_file(dir.join("log"));
        let log = vec![7; 31];
        fs::write(&path, &log).expect("write the made log");
        let file = File::options().read(true).write(true).open(&path);
        let file = file.expect("open the made log");
        file.set_modified(past()).expect("set the log's time");
        let sync = |_: &File| panic!("a sync of the log");
        let failed = |error: std::io::Error| panic!("the log's I/O fails: {error}");
        for (count, answer) in [
            (0_u32, Ok(())),
            (1, Err(Some(COMPARE))),
            (2, Err(Some(COMPARE))),
        ] {
            let mut index = [0; 100];
            index[12] = 1;
            index[16..20].copy_from_slice(&count.to_ne_bytes());
            index[32..40].fill(7);
            let own = checksum(host, (0, 0), &index[..40]);
            index[40..44].copy_from_slice(&own.0.to_ne_bytes());
            index[44..48].copy_from_slice(&own.1.to_ne_bytes());
            index.copy_within(..48, 48);
            let compared = compare(&file, Some(index), 512, &sync, failed);
            let found = compared.map_err(|failure| failure.fault.map(|fault| fault.step));
            let what = format!("a count of {count}");
            assert_eq!(found, answer, "{what}");
            assert!(fs::read(&path).is_ok_and(|kept| kept == log), "{what}");
            let time = file.metadata().and_then(|log| log.modified());
            assert_eq!(time.ok(), Some(past()), "the log's time: {what}");
        }
        drop(file);
        dir.finish();
    }

    #[test]
    fn no_tail_of_a_log_that_starts_anew_is_refused() {
        let fillings = Fillings::of(700);
        for start in [1, 2] {
            let (ahead, anew) = (&fillings.each[start - 1], &fillings.each[start].first[1]);
            let count = live(anew);
            assert!(count > 2, "{count} frames in the first commit");
            let first = &fillings.each[start].stored[ahead.stored.len()];
            let opens = |log: &[u8], what: &str| {
                fillings.lay(&ahead.last[0], log);
                let store = open(&fillings.root);
                for payload in &ahead.stored {
                    let read = store.get(fillings.at, &ContentHash::of(payload));
                    let held = read
                        .as_ref()
                        .is_ok_and(|read| read.as_ref() == Some(payload));
                    assert!(held, "a payload ahead: {what}; start {start}: {read:?}");
                }
                let whole = log.get(..place(count)) == Some(&anew[..place(count)]);
                let read = store.get(fillings.at, &ContentHash::of(first));
                let stored = Ok(whole.then(|| first.clone()));
                assert!(read == stored, "the first put: {what}; start {start}");
                assert_eq!(store.fault(), None, "{what}; start {start}");
            };
            let over = |writes: &[Range<usize>]| {
                let mut log = ahead.last[1].clone();
                for bytes in writes {
                    log[bytes.clone()].copy_from_slice(&anew[bytes.clone()]);
                }
                log
            };
            let frames = (0..count).flat_map(|frame| {
                let page = place(frame) + 24;
                [place(frame)..page, page..place(frame + 1)]
            });
            let writes: Vec<_> = std::iter::once(0..32).chain(frames).collect();
            for written in 0..=writes.len() {
                opens(&over(&writes[..written]), &format!("{written} writes"));
            }
            for frame in 0..count {
                let alone = over(&[0..32, place(frame)..place(frame + 1)]);
                opens(&alone, &format!("frame {frame} alone"));
                let others = over(&[0..place(frame), place(frame + 1)..place(count)]);
                opens(&others, &format!("all but frame {frame}"));
            }
            for length in [0, 1, 31, 32, place(1) - 1] {
                opens(&anew[..length], &format!("{length} bytes"));
            }
        }
        fillings.dir.finish();
    }

    struct Firsts {
        log: Vec<u8>,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl FileExt for Firsts {
        fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
            self.reads.borrow_mut().push((at, into.len()));
            let at = usize::try_from(at).expect("an offset");
            let bytes = self.log.get(at..at + into.len());
            let bytes = bytes.ok_or_else(|| std::io::Error::from_raw_os_error(5))?;
            into.copy_from_slice(bytes);
            Ok(into.len())
        }

        fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
            unreachable!("the test writes nothing")
        }
    }

    impl Log for Firsts {}

    #[test]
    fn the_test_refuses_a_numbered_frame_1_to_65_536_fillings_above_its_header() {
        const MAGIC: u32 = 0x377f_0682;
        let made = |[magic, page, salt]: [u32; 3], frames: &[[u32; 2]]| {
            let mut log = vec![0; place(frames.len()) + FRAME - 1];
            for (at, word) in [(0, magic), (8, page), (16, salt)] {
                log[at..at + 4].copy_from_slice(&word.to_be_bytes());
            }
            for (frame, [number, first]) in frames.iter().enumerate() {
                let at = place(frame);
                log[at..at + 4].copy_from_slice(&number.to_be_bytes());
                log[at + 8..at + 12].copy_from_slice(&first.to_be_bytes());
            }
            log[place(frames.len())..][..12].fill(1);
            log
        };
        let judged = |log: Vec<u8>, count: usize, length: usize| {
            let header = *log.first_chunk().expect("a header");
            let behind = place(count) as u64..length as u64;
            let log = Firsts {
                log,
                reads: RefCell::default(),
            };
            let answer = not_as_written(&log, behind, FRAME, &header);
            let reads = log.reads.into_inner();
            let each =
                |(read, found): (usize, &(u64, usize))| *found == (place(count + read) as u64, 12);
            assert!(reads.iter().enumerate().all(each), "{reads:?}");
            (answer.map_err(|error| error.raw_os_error()), reads.len())
        };
        let judge = |header: [u32; 3], count: usize, frames: &[[u32; 2]]| {
            let log = made(header, frames);
            let length = log.len();
            judged(log, count, length)
        };
        for (salt, first, refused) in [
            (7, 8, true),
            (7, 7 + 65_536, true),
            (7, 7 + 65_537, false),
            (7, 7, false),
            (7, 6, false),
            (u32::MAX, 1, true),
            (0xffff_fff0, 0, false),
        ] {
            let header = [MAGIC, 512, salt];
            let what = format!("{first} behind {salt}");
            assert_eq!(judge(header, 0, &[[1, first]]), (Ok(refused), 1), "{what}");
            let behind = judge(header, 1, &[[1, 8], [1, salt], [256, first], [1, salt]]);
            let reads = if refused { 2 } else { 3 };
            assert_eq!(behind, (Ok(refused), reads), "a count of 1: {what}");
            let unnumbered = judge(header, 0, &[[0, first], [0, first]]);
            assert_eq!(unnumbered, (Ok(false), 2), "no page number: {what}");
        }
        for (magic, page, taken) in [
            (MAGIC, 512, true),
            (MAGIC + 1, 65_536, true),
            (MAGIC - 1, 512, false),
            (MAGIC + 2, 512, false),
            (0, 512, false),
            (MAGIC, 0, false),
            (MAGIC, 256, false),
            (MAGIC, 4_095, false),
            (MAGIC, 131_072, false),
        ] {
            let header = [magic, page, 7];
            let what = format!("the first word {magic:#x}, the page size {page}");
            assert_eq!(judge(header, 0, &[[1, 7]]), (Ok(!taken), 1), "{what}");
            assert_eq!(judge(header, 0, &[[0, 7]]), (Ok(false), 1), "zeros: {what}");
            let above = judge(header, 1, &[[1, 7], [1, 7]]);
            assert_eq!(above, (Ok(false), 1), "a count of 1: {what}");
        }
        let log = made([MAGIC, 512, 7], &[[1, 7]]);
        let failed = judged(log, 0, place(3));
        assert_eq!(
            failed,
            (Err(Some(5)), 3),
            "a refused read of the third frame"
        );
    }

    #[test]
    fn a_run_of_zero_frames_is_read_in_pieces_up_to_the_next_frame_that_holds_a_byte() {
        const PIECE: usize = 1 << 20;
        let judged = |frame: usize, length: usize, bytes: &[usize]| {
            let mut log = vec![0; 32 + length];
            log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
            log[8..12].copy_from_slice(&512_u32.to_be_bytes());
            log[19] = 7;
            for at in bytes {
                log[32 + at] = 8;
            }
            let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
            let log = Firsts {
                log,
                reads: RefCell::default(),
            };
            let answer =
                not_as_written(&log, 32..end, frame, &header).map_err(|error| error.kind());
            (answer, log.reads.into_inner())
        };
        let heads = |frame: usize, frames: Range<usize>| -> Vec<_> {
            frames.map(|n| ((32 + n * frame) as u64, 12)).collect()
        };
        let piece = |at: usize, length: usize| vec![((32 + at) as u64, length)];
        let newer = |at: usize| vec![at + 3, at + 11];
        let (edge, over) = (1_279 * 1_025, 256 * 1_025 + PIECE);
        assert!(
            edge < over && over <= edge + 3,
            "a page number across two pieces"
        );
        let rows = [
            (
                536,
                300 * 536,
                newer(255 * 536),
                true,
                vec![heads(536, 0..256)],
            ),
            (
                536,
                300 * 536,
                newer(256 * 536),
                true,
                vec![
                    heads(536, 0..256),
                    piece(256 * 536, 44 * 536),
                    heads(536, 256..257),
                ],
            ),
            (
                1_025,
                1_300 * 1_025,
                newer(edge),
                true,
                vec![
                    heads(1_025, 0..256),
                    piece(256 * 1_025, PIECE),
                    piece(over, 1_300 * 1_025 - over),
                    heads(1_025, 1_279..1_280),
                ],
            ),
            (
                536,
                600 * 536,
                [vec![256 * 536 + 500], newer(590 * 536)].concat(),
                true,
                vec![
                    heads(536, 0..256),
                    piece(256 * 536, 344 * 536),
                    heads(536, 256..512),
                    piece(512 * 536, 88 * 536),
                    heads(536, 590..591),
                ],
            ),
            (
                536,
                300 * 536 + 100,
                vec![300 * 536 + 50],
                false,
                vec![heads(536, 0..256), piece(256 * 536, 44 * 536)],
            ),
            (
                536,
                300 * 536,
                vec![],
                false,
                vec![heads(536, 0..256), piece(256 * 536, 44 * 536)],
            ),
            (
                536,
                300 * 536,
                (0..300).map(|n| n * 536 + 11).collect(),
                false,
                vec![heads(536, 0..300)],
            ),
            (
                536,
                500 * 536,
                [vec![200 * 536 + 11], newer(401 * 536)].concat(),
                true,
                vec![heads(536, 0..402)],
            ),
        ];
        for (frame, length, bytes, refused, reads) in rows {
            let (answer, found) = judged(frame, length, &bytes);
            assert_eq!(answer, Ok(refused), "{} bytes of {length}", bytes.len());
            assert!(
                found == reads.concat(),
                "the reads: {} bytes of {length}",
                bytes.len()
            );
        }
        let log = Firsts {
            log: vec![0; 32 + 300 * 536],
            reads: RefCell::default(),
        };
        let end = log.log.len() as u64;
        assert!(!not_as_written(&log, 32..end + 1, 536, &[0; 32]).expect("whole frames read"));
        let past = end + 536;
        let short =
            not_as_written(&log, 32..past, 536, &[0; 32]).map_err(|error| error.raw_os_error());
        assert_eq!(short, Err(Some(5)), "a refused read of a piece");
    }

    #[test]
    fn a_page_number_that_ends_a_piece_is_judged_with_its_salt_in_the_next_piece() {
        const PIECE: usize = 1 << 20;
        let (edge, over) = (1_279 * 1_025, 256 * 1_025 + PIECE);
        assert_eq!(edge + 1, over, "the frame's first byte ends a piece");
        let mut log = vec![0; 32 + 1_300 * 1_025];
        log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
        log[19] = 7;
        log[32 + edge] = 8;
        log[32 + edge + 11] = 8;
        let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
        let log = Firsts {
            log,
            reads: RefCell::default(),
        };
        let answer = not_as_written(&log, 32..end, 1_025, &header).map_err(|error| error.kind());
        assert_eq!(
            answer,
            Ok(true),
            "a newer frame whose first byte ends a piece"
        );
        let reads = log.reads.into_inner();
        let behind = [((32 + 256 * 1_025) as u64, PIECE), ((32 + edge) as u64, 12)];
        assert_eq!(reads[256..], behind, "one piece, then the frame's 12 bytes");
    }

    #[test]
    fn a_frame_that_holds_a_byte_starts_the_count_of_zero_frames_anew() {
        let mut log = vec![0; 32 + 400 * 536];
        log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
        log[19] = 7;
        log[32 + 100 * 536 + 11] = 7;
        let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
        let log = Firsts {
            log,
            reads: RefCell::default(),
        };
        let answer = not_as_written(&log, 32..end, 536, &header).map_err(|error| error.kind());
        assert_eq!(answer, Ok(false), "a salt and no page number");
        let heads = (0..357).map(|n| ((32 + n * 536) as u64, 12));
        let piece = ((32 + 357 * 536) as u64, 43 * 536);
        let reads: Vec<_> = heads.chain([piece]).collect();
        assert!(
            log.reads.into_inner() == reads,
            "256 zero frames behind the frame that holds a byte"
        );
    }

    struct Unread {
        log: File,
        refused: fn(usize) -> bool,
    }

    impl std::borrow::Borrow<File> for Unread {
        fn borrow(&self) -> &File {
            &self.log
        }
    }

    impl FileExt for Unread {
        fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
            match (self.refused)(into.len()) {
                true => Err(std::io::Error::from_raw_os_error(5)),
                false => self.log.read_at(into, at),
            }
        }

        fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
            panic!("a write of the log")
        }
    }

    impl Log for Unread {}

    #[track_caller]
    fn fails_at_the_logs_sync(refused: fn(usize) -> bool) {
        const LOG_SYNC: &str = "sync the compartment's log";
        let dir = fresh("a_first_block_not_as_written_unread");
        let path = dir.made_file(dir.join("log"));
        let mut log = vec![7; place(2)];
        log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
        let sum = checksum(false, (0, 0), &log[..24]);
        log[24..28].copy_from_slice(&sum.0.to_be_bytes());
        log[28..32].copy_from_slice(&sum.1.to_be_bytes());
        fs::write(&path, &log).expect("write the made log");
        let log = File::open(&path).expect("open the made log");
        let log = Unread { log, refused };
        let sync = |_: &File| panic!("a sync of the log");
        let failed = |error: std::io::Error| {
            Fault::io(LOG_SYNC, &error).quarantine(PortErrorKind::Unavailable)
        };
        for count in [0_u32, 1] {
            let mut index = [0; 100];
            index[12] = 1;
            index[16..20].copy_from_slice(&count.to_ne_bytes());
            index[32..40].fill(7);
            let own = checksum(cfg!(target_endian = "big"), (0, 0), &index[..40]);
            index[40..44].copy_from_slice(&own.0.to_ne_bytes());
            index[44..48].copy_from_slice(&own.1.to_ne_bytes());
            index.copy_within(..48, 48);
            let answer = compare(&log, Some(index), 512, &sync, failed);
            let answer = answer.map_err(|failure| (failure.error.kind(), failure.fault));
            let (step, class, code) = (LOG_SYNC, ErrorClass::Io, 5);
            let fault = Some(Fault { step, class, code });
            let expected = Err((PortErrorKind::Unavailable, fault));
            assert_eq!(answer, expected, "a count of {count}");
        }
        dir.finish();
    }

    #[test]
    fn a_failed_read_of_a_frames_12_bytes_alone_answers_at_the_logs_sync_step() {
        fails_at_the_logs_sync(|length| length == 12);
    }

    #[test]
    fn a_failed_read_of_whole_frames_alone_answers_at_the_logs_sync_step() {
        fails_at_the_logs_sync(|length| length >= FRAME);
    }

    #[test]
    fn a_read_that_hands_back_a_part_of_the_12_bytes_is_read_on() {
        struct Parts(Vec<u8>);

        impl FileExt for Parts {
            fn read_at(&self, into: &mut [u8], at: u64) -> std::io::Result<usize> {
                let at = usize::try_from(at).expect("an offset");
                let part = into.len().min(5);
                into[..part].copy_from_slice(&self.0[at..at + part]);
                Ok(part)
            }

            fn write_at(&self, _: &[u8], _: u64) -> std::io::Result<usize> {
                unreachable!("the test writes nothing")
            }
        }

        impl Log for Parts {}

        let mut log = vec![0; 32 + 2 * 536];
        log[..4].copy_from_slice(&0x377f_0682_u32.to_be_bytes());
        log[8..12].copy_from_slice(&512_u32.to_be_bytes());
        log[19] = 7;
        log[32 + 536 + 3] = 1;
        log[32 + 536 + 11] = 8;
        let (header, end) = (*log.first_chunk().expect("a header"), log.len() as u64);
        let answer = not_as_written(&Parts(log), 32..end, 536, &header);
        let answer = answer.map_err(|error| error.kind());
        assert_eq!(answer, Ok(true), "a newer frame behind reads of 5 bytes");
        let asked = Parts(Vec::new()).next_data(0);
        assert_eq!(asked, Err(rustix::io::Errno::NOSYS), "the trait's default");
    }
}
