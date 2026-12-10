use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;

use rusqlite::Connection;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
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
            db.authorizer(Some(|action: AuthContext<'_>| match action.action {
                AuthAction::Pragma {
                    pragma_name: "synchronous",
                    ..
                }
                | AuthAction::Read { .. } => Authorization::Deny,
                _ => Authorization::Allow,
            }))
            .unwrap();
            assert!(matches!(
                SqliteStore::from_connection(db, Arc::new(system_clock)),
                Err(OpenError::Failed {
                    step: "refuse a rollback journal beside the store file",
                    ..
                })
            ));
            assert_eq!(fs::read(journal).unwrap(), b"");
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
                assert_eq!(
                    fs::metadata(log)
                        .expect("the refused connection preserves the committed WAL")
                        .len(),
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
