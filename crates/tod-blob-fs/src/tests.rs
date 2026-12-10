use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::blob_store::BlobStore;
use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

use crate::file::open_file;
use crate::{Durability, FsBlobStore, OpenError};

fn fresh(name: &str) -> PathBuf {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/tmp/")).join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("remove the test's directory before use");
    }
    fs::create_dir_all(&dir).expect("make the test's directory");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("set 0700");
    dir
}

fn compartment(draw: u128) -> CompartmentId {
    CompartmentId::of(
        ScopeId::mint(Timestamp::from_millis(7), draw).expect("time 7 lies inside the id range"),
    )
}

fn synchronous(store: &FsBlobStore, compartment: CompartmentId) -> i64 {
    store.lock().open[&compartment]
        .connection
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .expect("read the handle's synchronous setting")
}

#[test]
fn adopt_sets_the_synchronous_level_of_the_marker() {
    for (durability, level) in [(Durability::Full, 2), (Durability::NoSync, 1)] {
        let dir = fresh(&format!(
            "adopt_sets_the_synchronous_level_of_the_marker_{level}"
        ));
        let root = dir.join("root");
        let (adopted, lazy) = (compartment(1), compartment(2));
        {
            let store = FsBlobStore::create(&root, durability).expect("create a store");
            for at in [adopted, lazy] {
                assert_eq!(store.put(at, b"x"), Ok(ContentHash::of(b"x")));
            }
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
        fs::remove_dir_all(&dir).expect("remove the test's directory");
    }
}

#[test]
fn adopt_refuses_a_compartment_the_handle_holds_open() {
    let dir = fresh("adopt_refuses_a_compartment_the_handle_holds_open");
    let root = dir.join("root");
    let (lazy, adopted) = (compartment(3), compartment(4));
    {
        let store = FsBlobStore::create(&root, Durability::Full).expect("create a store");
        for at in [lazy, adopted] {
            assert_eq!(store.put(at, b"y"), Ok(ContentHash::of(b"y")));
        }
    }
    let store = FsBlobStore::open(&root).expect("open the store");
    assert_eq!(
        store.get(lazy, &ContentHash::of(b"y")),
        Ok(Some(b"y".to_vec()))
    );
    let again = open_file(&store.path(lazy)).expect("open the file");
    assert_eq!(store.adopt(lazy, again), Err(OpenError::AlreadyOpen));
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
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

#[test]
fn adopt_refuses_a_connection_it_cannot_own() {
    let dir = fresh("adopt_refuses_a_connection_it_cannot_own");
    let root = dir.join("root");
    let at = compartment(5);
    assert_eq!(
        FsBlobStore::create(&root, Durability::Full)
            .expect("create a store")
            .put(at, b"z"),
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
    assert_eq!(
        store.get(at, &ContentHash::of(b"z")),
        Ok(Some(b"z".to_vec()))
    );
    drop(store);
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

#[test]
fn a_payload_over_the_length_limit_is_refused() {
    let dir = fresh("a_payload_over_the_length_limit_is_refused");
    let root = dir.join("root");
    let at = compartment(6);
    drop(FsBlobStore::create(&root, Durability::Full).expect("create a store"));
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
    assert_eq!(store.put(at, b"after"), Ok(ContentHash::of(b"after")));
    drop(store);
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

fn stored(name: &str, at: CompartmentId, bytes: &[u8]) -> (PathBuf, PathBuf) {
    let dir = fresh(name);
    let root = dir.join("root");
    let store = FsBlobStore::create(&root, Durability::Full).expect("create a store");
    assert_eq!(store.put(at, bytes), Ok(ContentHash::of(bytes)));
    (dir, root)
}

fn open(root: &std::path::Path) -> FsBlobStore {
    FsBlobStore::open(root).expect("open the store")
}

#[test]
fn adopt_refuses_the_same_compartment_under_another_root() {
    let at = compartment(7);
    let (dir, first) = stored("adopt_refuses_another_root", at, b"a");
    let second = dir.join("second");
    assert_eq!(
        FsBlobStore::create(&second, Durability::Full)
            .expect("create a second store")
            .put(at, b"b"),
        Ok(ContentHash::of(b"b"))
    );
    let store = open(&first);
    let foreign = open_file(&open(&second).path(at)).expect("open the second root's file");
    assert_eq!(store.adopt(at, foreign), Err(OpenError::OtherFile));
    let alias = first.join(".new-alias.db");
    fs::hard_link(store.path(at), &alias).expect("link a second name to the file");
    let aliased = open_file(&alias).expect("open the alias");
    assert_eq!(store.adopt(at, aliased), Err(OpenError::OtherFile));
    fs::remove_file(&alias).expect("remove the alias");
    let memory = rusqlite::Connection::open_in_memory().expect("open a memory database");
    assert!(matches!(
        store.adopt(at, memory),
        Err(OpenError::OtherFile | OpenError::Unsupported { .. })
    ));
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
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

fn ignoring(
    connection: &mut rusqlite::Connection,
    armed: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    rollback: bool,
) {
    use rusqlite::hooks::{AuthAction, Authorization, TransactionOperation};
    let armed = std::sync::Arc::clone(armed);
    connection
        .authorizer(Some(move |context: rusqlite::hooks::AuthContext<'_>| {
            let ignored = match context.action {
                AuthAction::Transaction { operation } => {
                    operation == TransactionOperation::Unknown
                        || (rollback && operation == TransactionOperation::Rollback)
                }
                _ => false,
            };
            if ignored && armed.load(std::sync::atomic::Ordering::SeqCst) {
                Authorization::Ignore
            } else {
                Authorization::Allow
            }
        }))
        .expect("install the authorizer");
}

#[test]
fn a_commit_the_engine_skips_is_no_success() {
    for rollback in [false, true] {
        let at = compartment(8);
        let (dir, root) = stored(&format!("a_skipped_commit_{rollback}"), at, b"warm");
        let store = open(&root);
        let mut connection = open_file(&store.path(at)).expect("open the file");
        let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        ignoring(&mut connection, &armed, rollback);
        store.adopt(at, connection).expect("adopt the connection");
        armed.store(true, std::sync::atomic::Ordering::SeqCst);
        let error = store
            .put(at, b"staged")
            .expect_err("a skipped commit fails");
        assert_eq!(error.kind(), PortErrorKind::OutcomeUnknown, "{error}");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "commit the payload", "{fault}");
        assert_eq!(store.get(at, &ContentHash::of(b"staged")), Ok(None));
        let other = open(&root);
        assert_eq!(other.put(at, b"peer"), Ok(ContentHash::of(b"peer")));
        assert_eq!(other.get(at, &ContentHash::of(b"staged")), Ok(None));
        assert_eq!(
            store.get(at, &ContentHash::of(b"peer")),
            Ok(Some(b"peer".to_vec()))
        );
        drop((store, other));
        assert_eq!(open(&root).get(at, &ContentHash::of(b"staged")), Ok(None));
        fs::remove_dir_all(&dir).expect("remove the test's directory");
    }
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
    assert_ne!(store.get(at, &hash), Ok(Some(b"uncommitted".to_vec())));
    assert_ne!(store.put(at, b"uncommitted"), Ok(hash));
    peer.execute_batch("ROLLBACK").expect("roll back the peer");
    drop((store, peer));
    assert_eq!(open(&root).get(at, &hash), Ok(None));
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

#[test]
fn a_refused_connection_closes_at_the_markers_level() {
    use rusqlite::hooks::{AuthAction, Authorization};
    use std::sync::{Arc, Mutex};
    let at = compartment(10);
    let (dir, root) = stored("a_refused_connection_closes_at_the_markers_level", at, b"w");
    let store = open(&root);
    for setup in [
        "PRAGMA synchronous = OFF; BEGIN IMMEDIATE;",
        "PRAGMA synchronous = OFF; CREATE TEMP TABLE t (x);",
    ] {
        let mut connection = open_file(&store.path(at)).expect("open the file");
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
        assert!(store.adopt(at, connection).is_err(), "{setup}");
        let pragmas = pragmas.lock().expect("the log's lock");
        assert!(
            pragmas.iter().any(|pragma| pragma == "synchronous=2"),
            "{setup}: {pragmas:?}"
        );
    }
    drop(store);
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

#[test]
fn adopt_refuses_attached_databases_and_exclusive_locking() {
    let at = compartment(11);
    let (dir, root) = stored("adopt_refuses_attached_databases", at, b"w");
    let store = open(&root);
    drop(rusqlite::Connection::open(dir.join("other.db")).expect("make a second file"));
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
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

#[test]
fn the_first_put_syncs_the_compartments_log() {
    let at = compartment(12);
    let (dir, root) = stored("the_first_put_syncs_the_compartments_log", at, b"w");
    let store = open(&root);
    assert_eq!(
        store.get(at, &ContentHash::of(b"w")),
        Ok(Some(b"w".to_vec()))
    );
    let log = crate::file::sidecar(&store.path(at), "-wal");
    fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).expect("set 0000 on the log");
    let error = store.put(at, b"w").expect_err("the log cannot be synced");
    fs::set_permissions(&log, fs::Permissions::from_mode(0o600)).expect("set 0600 on the log");
    assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
    let fault = store
        .fault()
        .expect("a failed log sync quarantines the handle");
    assert_eq!(fault.step, "sync the compartment's log", "{fault}");
    assert_eq!(
        store.get(at, &ContentHash::of(b"w")),
        Ok(Some(b"w".to_vec()))
    );
    drop(store);
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

fn busy_timeout(store: &FsBlobStore, at: CompartmentId) -> i64 {
    store.lock().open[&at]
        .connection
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .expect("read the busy timeout")
}

#[test]
fn a_busy_begin_leaves_the_handle_usable_and_a_repeat_takes_no_lock() {
    let (at, lazy) = (compartment(13), compartment(14));
    let (dir, root) = stored("a_busy_begin_leaves_the_handle_usable", at, b"stored");
    assert_eq!(open(&root).put(lazy, b"l"), Ok(ContentHash::of(b"l")));
    let store = open(&root);
    assert_eq!(
        store.get(lazy, &ContentHash::of(b"l")),
        Ok(Some(b"l".to_vec()))
    );
    assert_eq!(
        busy_timeout(&store, lazy),
        5000,
        "the lazy open's busy timeout"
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
    let error = store
        .put(at, b"fresh")
        .expect_err("a new payload meets the lock");
    assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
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
    fs::remove_dir_all(&dir).expect("remove the test's directory");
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
    fs::remove_dir_all(&dir).expect("remove the test's directory");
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
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

fn rewrite_schema(path: &std::path::Path, sql: &str) {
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
    for (name, cell) in [("null", "NULL"), ("text", "'text'"), ("integer", "7")] {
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
        fs::remove_dir_all(&dir).expect("remove the test's directory");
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
    drop(store);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set 0600");
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}

#[test]
fn a_relative_root_reaches_the_engine_as_a_path() {
    let name = "file:tod-blob-fs-relative%79";
    let relative = PathBuf::from(name);
    if relative.exists() {
        fs::remove_dir_all(&relative).expect("remove the last run's root");
    }
    let at = compartment(19);
    let store = FsBlobStore::create(&relative, Durability::Full).expect("create a relative root");
    assert_eq!(store.put(at, b"rel"), Ok(ContentHash::of(b"rel")));
    drop(store);
    let absolute = std::path::absolute(&relative).expect("resolve the root");
    assert!(
        absolute.join(crate::hex(at) + ".db").is_file(),
        "the file stands under the root"
    );
    let store = FsBlobStore::open(&relative).expect("open the relative root");
    assert_eq!(
        store.get(at, &ContentHash::of(b"rel")),
        Ok(Some(b"rel".to_vec()))
    );
    drop(store);
    fs::remove_dir_all(&relative).expect("remove the relative root");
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
    let mode: String = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .expect("read the journal mode");
    assert_eq!(mode, "wal");
    let mut statement = connection
        .prepare("SELECT name, sql FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .expect("prepare the schema read");
    let tables: Vec<(String, String)> = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("read the tables")
        .collect::<Result<_, _>>()
        .expect("read every table");
    assert_eq!(
        tables,
        [
            ("blob".to_owned(), "CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32), data BLOB NOT NULL) STRICT".to_owned()),
            ("meta".to_owned(), "CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), compartment BLOB NOT NULL CHECK (length(compartment) = 16)) STRICT".to_owned()),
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
    fs::remove_dir_all(&dir).expect("remove the test's directory");
}
