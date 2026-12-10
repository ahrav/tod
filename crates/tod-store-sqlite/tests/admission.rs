use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::backup::{Backup, StepResult};
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use rusqlite::{Connection, TransactionState};
use tod_store_sqlite::{FILE_NAME, OpenError, SqliteStore, system_clock};

fn with_store(name: impl AsRef<OsStr>, test: impl FnOnce(&Path, Connection)) {
    let mut dir = std::ffi::OsString::from(format!("admission-{}-", std::process::id()));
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
                let committed = fs::metadata(&log).unwrap().len();
                assert!(committed > 0);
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
                if query_only {
                    // `query_only` is refused after `synchronous=FULL` reads back, so the close folds
                    // the committed frames into the file at `FULL`.
                    assert!(!log.exists(), "the refused connection checkpoints at FULL");
                } else {
                    assert_eq!(
                        fs::metadata(log)
                            .expect("the refused connection preserves the committed WAL")
                            .len(),
                        committed
                    );
                }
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

/// The target of an unfinished backup whose handle is leaked holds a write transaction with autocommit on
/// and no busy statement, so the read of the transaction state is the one check that refuses it.
#[test]
fn the_target_of_a_leaked_backup_is_refused_and_attempts_no_write() {
    with_store("backup", |dir, source| {
        let mut target = Connection::open(dir.join("copy.db")).expect("open the backup's target");
        let backup = Backup::new(&source, &mut target).expect("start a backup");
        let step = backup.step(1).expect("copy one page");
        assert_eq!(step, StepResult::More, "the backup stays unfinished");
        std::mem::forget(backup);
        assert!(
            target.is_autocommit()
                && !target.is_busy()
                && target.transaction_state(None::<&str>) == Ok(TransactionState::Write),
            "the leaked backup holds a write transaction that autocommit and busy do not show"
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        target
            .authorizer(Some(move |context: AuthContext<'_>| {
                sink.lock()
                    .expect("lock the record")
                    .push(format!("{:?}", context.action));
                Authorization::Allow
            }))
            .expect("install the authorizer");
        assert_eq!(
            SqliteStore::from_connection(target, Arc::new(system_clock))
                .expect_err("the target of a backup"),
            OpenError::InTransaction
        );
        assert_eq!(
            *seen.lock().expect("lock the record"),
            ["Transaction { operation: Rollback }"],
            "the refusal rolls the backup's transaction back and attempts no write"
        );
        drop(source);
    });
}
