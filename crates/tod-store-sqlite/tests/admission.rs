mod scratch;

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::config::DbConfig;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, TransactionState};
use tod_store_sqlite::{FILE_NAME, OpenError, SqliteStore, system_clock};

fn with_store(name: impl AsRef<OsStr>, test: impl FnOnce(&Path, Connection)) {
    // The time in nanoseconds keeps a directory that a failed earlier run left from meeting this one's name.
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a time after the epoch")
        .as_nanos();
    let mut dir = std::ffi::OsString::from(format!("admission-{}-{since}-", std::process::id()));
    dir.push(name);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(dir);
    drop(SqliteStore::create(&dir, Arc::new(system_clock)).expect("create and close a store"));
    let db = Connection::open(dir.join(FILE_NAME)).expect("open the caller's connection");
    test(&dir, db);
    fs::remove_dir_all(dir).expect("remove the fixture");
}

#[test]
fn exclusive_main_locking_is_refused() {
    with_store("exclusive", |dir, db| {
        let peer = Connection::open(dir.join(FILE_NAME)).unwrap();
        peer.execute_batch("SELECT clock_mark FROM meta").unwrap();
        db.busy_timeout(std::time::Duration::ZERO).unwrap();
        db.execute_batch("PRAGMA main.locking_mode = EXCLUSIVE")
            .unwrap();
        assert!(matches!(
            SqliteStore::from_connection(db, Arc::new(system_clock)),
            Err(OpenError::Failed {
                step: "check the main locking mode",
                ..
            })
        ));
    });
}

#[test]
fn idle_connection_with_rollback_journal_is_refused_before_schema_access() {
    for name in [OsStr::new("journal"), OsStr::from_bytes(b"journal-\xff")] {
        with_store(name, |dir, mut db| {
            let journal = dir.join(format!("{FILE_NAME}-journal"));
            fs::write(&journal, []).unwrap();
            if name.to_str().is_none() {
                // A UTF-16 connection would hand the name to SQL as text that lost its bytes.
                fs::write(&journal, [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7]).unwrap();
                db.execute_batch("PRAGMA encoding = 'UTF-16'").unwrap();
            }
            fs::set_permissions(&journal, fs::Permissions::from_mode(0o600)).unwrap();
            let held = fs::read(&journal).unwrap();
            let store = fs::read(dir.join(FILE_NAME)).unwrap();
            db.authorizer(Some(|action: AuthContext<'_>| match action.action {
                AuthAction::Pragma {
                    pragma_name: "synchronous",
                    ..
                }
                | AuthAction::Read { .. } => Authorization::Deny,
                _ => Authorization::Allow,
            }))
            .unwrap();
            // `from_connection` reads a file name that is no UTF-8 as no name; `open` keeps the path's bytes.
            let step = if name.to_str().is_some() {
                "refuse a rollback journal beside the store file"
            } else {
                "read the store file's name"
            };
            assert!(matches!(
                SqliteStore::from_connection(db, Arc::new(system_clock)),
                Err(OpenError::Failed { step: found, .. }) if found == step
            ));
            assert!(matches!(
                SqliteStore::open(dir, Arc::new(system_clock)),
                Err(OpenError::Failed {
                    step: "refuse a rollback journal beside the store file",
                    ..
                })
            ));
            assert_eq!(fs::read(journal).unwrap(), held);
            assert_eq!(fs::read(dir.join(FILE_NAME)).unwrap(), store);
        });
    }
}

#[test]
fn early_refusals_keep_committed_wal_for_a_full_connection() {
    for query_only in [true, false] {
        with_store(
            if query_only { "query-only" } else { "setting" },
            |dir, mut db| {
                db.execute_batch("PRAGMA synchronous = OFF; SELECT clock_mark FROM meta;")
                    .unwrap();
                let writer = Connection::open(dir.join(FILE_NAME)).unwrap();
                writer
                    .execute_batch("PRAGMA synchronous = FULL; UPDATE meta SET clock_mark = 7")
                    .unwrap();
                drop(writer);
                let log = dir.join(format!("{FILE_NAME}-wal"));
                let committed = fs::read(&log).unwrap();
                assert!(!committed.is_empty());
                let step = if query_only {
                    db.execute_batch("PRAGMA query_only = ON").unwrap();
                    "check that the connection writes"
                } else {
                    db.authorizer(Some(|action: AuthContext<'_>| match action.action {
                        AuthAction::Pragma {
                            pragma_name: "synchronous",
                            pragma_value: Some(_),
                            ..
                        } => Authorization::Deny,
                        _ => Authorization::Allow,
                    }))
                    .unwrap();
                    "set synchronous to FULL"
                };
                assert!(
                    matches!(SqliteStore::from_connection(db, Arc::new(system_clock)), Err(OpenError::Failed {step: found, ..}) if found == step)
                );
                // `query_only` is refused after `synchronous=FULL` reads back, and the vetoed setting before
                // it; beside a log that holds bytes, both refused connections close without the checkpoint.
                assert_eq!(
                    fs::read(log).expect("the refused connection preserves the committed WAL"),
                    committed
                );
                let reader = Connection::open(dir.join(FILE_NAME)).unwrap();
                reader.execute_batch("PRAGMA synchronous = FULL").unwrap();
                assert_eq!(
                    reader
                        .query_row("SELECT clock_mark FROM meta", [], |row| row
                            .get::<_, i64>(0))
                        .unwrap(),
                    7
                );
            },
        );
    }
}

/// The store's main file and log, byte for byte.
fn store_files(dir: &Path) -> [Vec<u8>; 2] {
    ["", "-wal"].map(|suffix| {
        fs::read(dir.join(format!("{FILE_NAME}{suffix}"))).expect("read a store file")
    })
}

/// A store, its log and a leaked backup into its connection, kept alive across the call under test. The
/// refused connection is the last one on the store when it closes, so its close would checkpoint the log where
/// `from_connection` left the close checkpoint on.
struct LeakedBackup {
    /// The backup's source, in memory, which the leaked backup pins.
    source: Connection,
    /// The main file and the log before the backup starts.
    before: [Vec<u8>; 2],
}

impl LeakedBackup {
    /// Gives the store a committed log and starts an unfinished backup into `target`, the store's own connection
    /// with its schema unread, then leaks the backup's handle as a caller that forgets it does. SQLite requires
    /// that a backup's destination connection go to no other call, from any thread, until
    /// `sqlite3_backup_finish`, and says that such a call may malfunction or deadlock on a mutex. These tests
    /// break that requirement to observe what the compiled-in engine and `from_connection` do.
    fn start(dir: &Path, target: &mut Connection) -> Self {
        let writer = Connection::open(dir.join(FILE_NAME)).expect("open a writer");
        writer
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .expect("keep the log at the writer's close");
        let page: i64 = writer
            .query_row("SELECT page_size FROM pragma_page_size, meta", [], |row| {
                row.get(0)
            })
            .expect("read the page size and the store");
        writer
            .execute_batch("UPDATE meta SET clock_mark = 7")
            .expect("commit to the log");
        drop(writer);
        // `target` has read nothing, so it holds no lock that a read of the main file would drop.
        let before = store_files(dir);
        assert!(!before[1].is_empty(), "the store has a committed log");
        // A destination in write-ahead-log mode takes pages of its own size alone; two pages of filler keep
        // the backup unfinished after its first page, which differs from the store's first page.
        let source = Connection::open_in_memory().expect("open the backup's source");
        source
            .execute_batch(&format!(
                "PRAGMA page_size = {page}; CREATE TABLE filler (body BLOB);
                 INSERT INTO filler VALUES (zeroblob({}));",
                2 * page
            ))
            .expect("fill the source");
        let backup = Backup::new(&source, target).expect("start a backup");
        let step = backup.step(1).expect("copy one page");
        assert_eq!(step, StepResult::More, "the backup stays unfinished");
        std::mem::forget(backup);
        assert!(
            target.is_autocommit()
                && !target.is_busy()
                && target.transaction_state(None::<&str>) == Ok(TransactionState::Write),
            "the leaked backup holds a write transaction that autocommit and busy do not show"
        );
        Self { source, before }
    }

    /// Compares the store's files with their state before the backup, after the refused connection closed and
    /// while no connection is open on the store, then ends the fixture. The leaked backup
    /// pins its source, whose close the engine answers with BUSY, and still points at the closed target, so
    /// nothing writes through the source and its handle stays open until the process exits.
    fn finish(self, dir: &Path) {
        for (name, (after, before)) in ["main file", "log"]
            .into_iter()
            .zip(store_files(dir).iter().zip(&self.before))
        {
            assert!(
                after == before,
                "the refused store keeps its {name} byte for byte: {} bytes before, {} after",
                before.len(),
                after.len()
            );
        }
        std::mem::forget(self.source);
    }
}

/// Installs an authorizer that answers `transactions` to each transaction action, allows every other action
/// and records each action's text.
fn record_actions(
    connection: &mut Connection,
    transactions: Authorization,
) -> Arc<Mutex<Vec<String>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    connection
        .authorizer(Some(move |context: AuthContext<'_>| {
            let text = format!("{:?}", context.action);
            sink.lock().expect("lock the record").push(text);
            match context.action {
                AuthAction::Transaction { .. } => transactions,
                _ => Authorization::Allow,
            }
        }))
        .expect("install the authorizer");
    seen
}

/// A rollback that the caller's authorizer denies or ignores leaves the backup's write transaction open, and a
/// statement that loads the schema would commit the backup's pages under autocommit.
#[test]
fn from_connection_keeps_the_store_whose_backup_rollback_is_vetoed() {
    for answer in [Authorization::Deny, Authorization::Ignore] {
        with_store(format!("vetoed-{answer:?}"), |dir, mut target| {
            let fixture = LeakedBackup::start(dir, &mut target);
            let seen = record_actions(&mut target, answer);
            assert_eq!(
                SqliteStore::from_connection(target, Arc::new(system_clock))
                    .expect_err("the target of a backup"),
                OpenError::InTransaction,
                "{answer:?}"
            );
            fixture.finish(dir);
            assert_eq!(
                *seen.lock().expect("lock the record"),
                ["Transaction { operation: Rollback }"],
                "{answer:?}: admission prepares ROLLBACK and no other statement"
            );
        });
    }
}

/// The target of an unfinished backup whose handle is leaked holds a write transaction with autocommit on and no
/// busy statement, so the read of the transaction state is the one check that refuses it: the same store opens
/// through `from_connection` on an idle connection, and its main file is a whole store that the preflight admits.
#[test]
fn from_connection_refuses_the_target_of_a_leaked_backup_and_attempts_no_write() {
    with_store("backup", |dir, mut target| {
        let fixture = LeakedBackup::start(dir, &mut target);
        let seen = record_actions(&mut target, Authorization::Allow);
        assert_eq!(
            SqliteStore::from_connection(target, Arc::new(system_clock))
                .expect_err("the target of a backup"),
            OpenError::InTransaction
        );
        // The authorizer runs as each statement is prepared. `admit` prepares the checks after ROLLBACK only
        // where the connection reads as idle again, and the locking-mode read follows the preflight.
        assert_eq!(
            *seen.lock().expect("lock the record"),
            [
                "Transaction { operation: Rollback }",
                "Pragma { pragma_name: \"locking_mode\", pragma_value: None }",
                "Pragma { pragma_name: \"writable_schema\", pragma_value: Some(\"RESET\") }",
                "Pragma { pragma_name: \"synchronous\", pragma_value: Some(\"2\") }",
                "Pragma { pragma_name: \"synchronous\", pragma_value: None }",
            ],
            "admission prepares ROLLBACK, then, past the preflight, the checks up to the readback of \
             `synchronous`, and no write"
        );
        fixture.finish(dir);
        let idle = Connection::open(dir.join(FILE_NAME)).expect("open an idle connection");
        drop(
            SqliteStore::from_connection(idle, Arc::new(system_clock))
                .expect("the same store opens"),
        );
    });
}

/// A connection with an attached database in write-ahead-log mode at `synchronous=OFF`, beside a main file with commentlint: allow(JUDGE)
/// no log, is refused at the attachment check; the attached database's log, which holds a peer's commit made at commentlint: allow(JUDGE)
/// FULL, keeps its bytes, since the refused connection closes without the checkpoint. commentlint: allow(JUDGE)
#[test]
fn an_attachment_refusal_keeps_the_attached_log_beside_an_empty_main_log() {
    let mut case = scratch::Scratch::new(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        "admission-attached-log",
    );
    let dir = case.store("store");
    drop(SqliteStore::create(&dir, Arc::new(system_clock)).expect("create and close a store"));
    let db = Connection::open(dir.join(FILE_NAME)).expect("open the caller's connection");
    // The attached database stands at the store file's name in a second recorded store directory, so teardown
    // unlinks it, its log and its index by name.
    let side_dir = case.store("side");
    fs::create_dir(&side_dir).expect("make the attached database's directory");
    let side = side_dir.join(FILE_NAME);
    let peer = Connection::open(&side).unwrap();
    peer.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; CREATE TABLE t (x); INSERT INTO t VALUES (1);",
    )
    .unwrap();
    peer.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
        .unwrap();
    drop(peer);
    let log = side_dir.join(format!("{FILE_NAME}-wal"));
    let committed = fs::read(&log).expect("the peer's commit stands in the attached log");
    assert!(!committed.is_empty());
    assert!(
        !dir.join(format!("{FILE_NAME}-wal")).exists(),
        "the main file has no log"
    );
    db.execute("ATTACH DATABASE ?1 AS side", [side.to_str().unwrap()])
        .unwrap();
    db.execute_batch("PRAGMA side.synchronous = OFF; SELECT count(*) FROM side.t;")
        .unwrap();
    assert!(matches!(
        SqliteStore::from_connection(db, Arc::new(system_clock)),
        Err(OpenError::Failed {
            step: "check for attached databases",
            ..
        })
    ));
    assert_eq!(
        fs::read(&log).expect("the refused connection keeps the attached log"),
        committed
    );
    case.remove();
}
