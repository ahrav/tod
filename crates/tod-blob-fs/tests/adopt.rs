//! These tests install engine hooks on a connection before passing it to `adopt`.

#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

mod adopt {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, Weak};

    use rusqlite::hooks::{AuthAction, AuthContext, Authorization, TransactionOperation};
    use rusqlite::{Connection, OpenFlags, params};
    use tod_blob_fs::{Durability, FsBlobStore, OpenError};
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

    use crate::scratch::Scratch;

    fn fresh(name: &str) -> Scratch {
        Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name, None)
    }

    fn compartment(draw: u128) -> CompartmentId {
        CompartmentId::of(
            ScopeId::mint(Timestamp::from_millis(9), draw)
                .expect("time 9 lies inside the id range"),
        )
    }

    fn file_of(root: &Path, at: CompartmentId) -> PathBuf {
        let hex: String = at
            .scope()
            .to_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        root.join(hex + ".db")
    }

    fn engine_open(path: &Path) -> Connection {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .expect("open a compartment's file")
    }

    fn open(root: &Path) -> FsBlobStore {
        FsBlobStore::open(root).expect("open the store")
    }

    /// `witness` gives a marker for a hook of the connection to own, and a weak reference to it. The hook holds
    /// the marker's only strong reference, so the weak reference reads none once the engine dropped the hook,
    /// which it does when the connection closes.
    fn witness() -> (Arc<()>, Weak<()>) {
        let marker = Arc::new(());
        let weak = Arc::downgrade(&marker);
        (marker, weak)
    }

    /// `closed` asserts that the connection whose hook owns the marker behind `weak` closed.
    fn closed(weak: &Weak<()>, what: &str) {
        assert!(
            weak.upgrade().is_none(),
            "{what}: the refusal dropped the caller's connection, and its close dropped the hook"
        );
    }

    fn stored(name: &str, at: CompartmentId, bytes: &[u8]) -> (Scratch, PathBuf) {
        let dir = fresh(name);
        let root = dir.made_dir(dir.join("root"));
        dir.made_file(root.join("LAYOUT"));
        dir.made_database(file_of(&root, at));
        let store = FsBlobStore::create(&root, Durability::Full).expect("create a store");
        dir.made_dir(&root);
        assert_eq!(store.put(at, bytes), Ok(ContentHash::of(bytes)));
        drop(store);
        (dir, root)
    }

    fn ignoring(
        connection: &mut Connection,
        armed: &Arc<AtomicBool>,
        ignored: fn(&AuthAction<'_>) -> bool,
    ) {
        let armed = Arc::clone(armed);
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                if armed.load(Ordering::SeqCst) && ignored(&context.action) {
                    Authorization::Ignore
                } else {
                    Authorization::Allow
                }
            }))
            .expect("install the authorizer");
    }

    fn transaction(action: &AuthAction<'_>, operation: TransactionOperation) -> bool {
        matches!(action, AuthAction::Transaction { operation: found } if *found == operation)
    }

    fn commit(action: &AuthAction<'_>) -> bool {
        transaction(action, TransactionOperation::Unknown)
    }

    fn commit_and_rollback(action: &AuthAction<'_>) -> bool {
        commit(action) || transaction(action, TransactionOperation::Rollback)
    }

    fn rollback(action: &AuthAction<'_>) -> bool {
        transaction(action, TransactionOperation::Rollback)
    }

    fn begin(action: &AuthAction<'_>) -> bool {
        transaction(action, TransactionOperation::Begin)
    }

    fn armed_connection(
        path: &Path,
        ignored: fn(&AuthAction<'_>) -> bool,
    ) -> (Connection, Arc<AtomicBool>) {
        let mut connection = engine_open(path);
        let armed = Arc::new(AtomicBool::new(false));
        ignoring(&mut connection, &armed, ignored);
        (connection, armed)
    }

    #[test]
    fn a_commit_the_engine_skips_is_no_success() {
        for (ignored, stuck, adopts_again) in [
            (commit as fn(&AuthAction<'_>) -> bool, false, false),
            (commit_and_rollback, true, false),
            (commit, false, true),
            (commit_and_rollback, true, true),
        ] {
            let at = compartment(1);
            let (dir, root) = stored("a_commit_the_engine_skips", at, b"warm");
            let store = open(&root);
            let (connection, armed) = armed_connection(&file_of(&root, at), ignored);
            store.adopt(at, connection).expect("adopt the connection");
            armed.store(true, Ordering::SeqCst);
            let error = store
                .put(at, b"staged")
                .expect_err("a skipped commit fails");
            assert_eq!(error.kind(), PortErrorKind::OutcomeUnknown, "{error}");
            let fault = store.fault().expect("the handle is quarantined");
            assert_eq!(fault.step, "commit the payload", "{fault}");
            if adopts_again {
                let again = store.adopt(at, engine_open(&file_of(&root, at)));
                if stuck {
                    assert_eq!(
                        again,
                        Ok(()),
                        "a connection left inside its transaction was closed"
                    );
                } else {
                    assert_eq!(
                        again,
                        Err(OpenError::AlreadyOpen),
                        "a connection the rollback freed stays installed"
                    );
                }
            }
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
            dir.finish();
        }
    }

    fn pragma_assignment(action: &AuthAction<'_>) -> bool {
        matches!(
            action,
            AuthAction::Pragma {
                pragma_name: "synchronous",
                pragma_value: Some(_)
            }
        )
    }

    fn rollback_or_pragma(action: &AuthAction<'_>) -> bool {
        rollback(action) || pragma_assignment(action)
    }

    #[test]
    fn a_refused_connection_keeps_its_committed_log() {
        for (setup, expected) in [
            ("BEGIN IMMEDIATE;", OpenError::InTransaction),
            (
                "SELECT 1;",
                OpenError::Unsupported {
                    check: "set the synchronous level",
                },
            ),
        ] {
            let at = compartment(2);
            let (dir, root) = stored("a_refused_connection_keeps_its_log", at, b"warm");
            let store = open(&root);
            let path = file_of(&root, at);
            let (connection, armed) = armed_connection(&path, rollback_or_pragma);
            let hash = ContentHash::of(b"logged");
            connection
                .execute_batch("PRAGMA wal_autocheckpoint = 0; PRAGMA synchronous = OFF;")
                .expect("keep frames in the log");
            connection
                .execute(
                    "INSERT INTO blob (hash, data) VALUES (?1, ?2)",
                    params![&hash.as_bytes()[..], &b"logged"[..]],
                )
                .expect("commit a row into the log");
            connection
                .execute_batch(setup)
                .expect("prepare the refusal");
            armed.store(true, Ordering::SeqCst);
            assert_eq!(store.adopt(at, connection), Err(expected), "{setup}");
            let mut log = path.clone().into_os_string();
            log.push("-wal");
            let len = fs::metadata(&log).map_or(0, |found| found.len());
            assert!(
                len > 0,
                "{setup}: the refused connection left its log, {len} bytes"
            );
            drop(store);
            assert_eq!(
                open(&root).get(at, &hash),
                Ok(Some(b"logged".to_vec())),
                "{setup}"
            );
            dir.finish();
        }
    }

    fn insert_into_blob(action: &AuthAction<'_>) -> bool {
        matches!(action, AuthAction::Insert { table_name: "blob" })
    }

    fn update_of_data(action: &AuthAction<'_>) -> bool {
        matches!(
            action,
            AuthAction::Update {
                table_name: "blob",
                column_name: "data"
            }
        )
    }

    #[test]
    fn an_upsert_the_engine_skips_is_no_success() {
        let at = compartment(3);
        let (dir, root) = stored("an_upsert_the_engine_skips", at, b"warm");
        let store = open(&root);
        let (connection, armed) = armed_connection(&file_of(&root, at), insert_into_blob);
        store.adopt(at, connection).expect("adopt the connection");
        armed.store(true, Ordering::SeqCst);
        let error = store
            .put(at, b"skipped")
            .expect_err("a skipped insert fails");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "check the written payload", "{fault}");
        assert_eq!(
            error.detail(),
            "check the written payload failed: other error, code 0"
        );
        assert_eq!(
            store.adopt(at, engine_open(&file_of(&root, at))),
            Err(OpenError::AlreadyOpen),
            "a connection the rollback freed stays installed"
        );
        drop(store);
        assert_eq!(open(&root).get(at, &ContentHash::of(b"skipped")), Ok(None));
        let hash = ContentHash::of(b"warm");
        engine_open(&file_of(&root, at))
            .execute(
                "UPDATE blob SET data = X'00' WHERE hash = ?1",
                [&hash.as_bytes()[..]],
            )
            .expect("damage the row");
        let store = open(&root);
        let (connection, armed) = armed_connection(&file_of(&root, at), update_of_data);
        store.adopt(at, connection).expect("adopt the connection");
        armed.store(true, Ordering::SeqCst);
        let error = store.put(at, b"warm").expect_err("a skipped repair fails");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        drop(store);
        assert_eq!(
            open(&root).get(at, &hash).map_err(|error| error.kind()),
            Err(PortErrorKind::Refused),
            "the damaged row stays"
        );
        dir.finish();
    }

    #[test]
    fn a_transaction_the_engine_skips_is_refused() {
        let at = compartment(4);
        let (dir, root) = stored("a_transaction_the_engine_skips", at, b"warm");
        let store = open(&root);
        for (ignored, check) in [
            (begin as fn(&AuthAction<'_>) -> bool, "begin the checks"),
            (rollback, "end the checks"),
        ] {
            let (connection, armed) = armed_connection(&file_of(&root, at), ignored);
            armed.store(true, Ordering::SeqCst);
            assert_eq!(
                store.adopt(at, connection),
                Err(OpenError::Unsupported { check }),
                "{check}"
            );
        }
        let (connection, armed) = armed_connection(&file_of(&root, at), begin);
        store.adopt(at, connection).expect("adopt the connection");
        armed.store(true, Ordering::SeqCst);
        let error = store.put(at, b"fresh").expect_err("a skipped BEGIN fails");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "begin the write", "{fault}");
        drop(store);
        assert_eq!(open(&root).get(at, &ContentHash::of(b"fresh")), Ok(None));
        dir.finish();
    }

    #[test]
    fn an_interrupted_probe_quarantines_the_handle() {
        let (at, other) = (compartment(5), compartment(6));
        let (dir, root) = stored("an_interrupted_probe", at, b"warm");
        dir.made_database(file_of(&root, other));
        assert_eq!(open(&root).put(other, b"o"), Ok(ContentHash::of(b"o")));
        let store = open(&root);
        let mut connection = engine_open(&file_of(&root, at));
        let armed = Arc::new(AtomicBool::new(false));
        let interrupt = Arc::clone(&armed);
        connection
            .progress_handler(1, Some(move || interrupt.swap(false, Ordering::SeqCst)))
            .expect("install the progress handler");
        store.adopt(at, connection).expect("adopt the connection");
        assert_eq!(
            store.get(other, &ContentHash::of(b"o")),
            Ok(Some(b"o".to_vec()))
        );
        armed.store(true, Ordering::SeqCst);
        let error = store
            .put(at, b"fresh")
            .expect_err("an interrupted probe fails");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store.fault().expect("the handle is quarantined");
        assert_eq!(fault.step, "probe for the payload", "{fault}");
        let later = store
            .put(other, b"later")
            .expect_err("a quarantined handle puts nothing");
        assert_eq!(later.kind(), PortErrorKind::Unavailable, "{later}");
        assert!(later.detail().contains("quarantined"), "{later}");
        drop(store);
        assert_eq!(open(&root).get(at, &ContentHash::of(b"fresh")), Ok(None));
        dir.finish();
    }

    #[test]
    fn an_installed_connection_keeps_its_checkpoint_on_close() {
        use rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
        for kept in [false, true] {
            let at = compartment(7);
            let (dir, root) = stored("an_installed_connection_keeps_its_checkpoint", at, b"warm");
            let path = file_of(&root, at);
            let mut log = path.clone().into_os_string();
            log.push("-wal");
            let store = open(&root);
            let connection = engine_open(&path);
            connection
                .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, kept)
                .expect("set the caller's checkpoint on close");
            store.adopt(at, connection).expect("adopt the connection");
            assert_eq!(store.put(at, b"logged"), Ok(ContentHash::of(b"logged")));
            let open_len = fs::metadata(&log).map_or(0, |found| found.len());
            assert!(open_len > 0, "the put left frames in the log");
            drop(store);
            let closed_len = fs::metadata(&log).map_or(0, |found| found.len());
            if kept {
                assert_eq!(
                    closed_len, open_len,
                    "a caller that turned the checkpoint on close off keeps its log"
                );
            } else {
                assert_eq!(
                    closed_len, 0,
                    "the last close checkpoints the log as the caller's setting has it"
                );
            }
            assert_eq!(
                open(&root).get(at, &ContentHash::of(b"logged")),
                Ok(Some(b"logged".to_vec()))
            );
            dir.finish();
        }
    }

    fn read_of_the_hash(action: &AuthAction<'_>) -> bool {
        matches!(
            action,
            AuthAction::Read {
                table_name: "blob",
                column_name: "hash"
            }
        )
    }

    /// An authorizer that ignores reads of `blob.hash` turns the key into NULL, so `get` answers none for a
    /// stored payload, as `adopt` documents; a second handle still reads the bytes. The engine refuses the
    /// upsert, whose conflict target names `blob.hash`, so the put fails at "write the payload" inside its
    /// transaction and quarantines the handle.
    #[test]
    fn an_authorizer_that_ignores_reads_of_the_hash_hides_the_payload() {
        let at = compartment(8);
        let (dir, root) = stored("an_authorizer_that_ignores_reads_of_the_hash", at, b"kept");
        let hash = ContentHash::of(b"kept");
        let store = open(&root);
        let (connection, armed) = armed_connection(&file_of(&root, at), read_of_the_hash);
        store.adopt(at, connection).expect("adopt the connection");
        assert_eq!(store.get(at, &hash), Ok(Some(b"kept".to_vec())));
        armed.store(true, Ordering::SeqCst);
        assert_eq!(
            store.get(at, &hash),
            Ok(None),
            "the ignored read hides the row"
        );
        assert_eq!(store.fault(), None);
        assert_eq!(open(&root).get(at, &hash), Ok(Some(b"kept".to_vec())));
        armed.store(false, Ordering::SeqCst);
        assert_eq!(store.get(at, &hash), Ok(Some(b"kept".to_vec())));
        assert_eq!(store.get(at, &ContentHash::of(b"absent")), Ok(None));
        armed.store(true, Ordering::SeqCst);
        let error = store
            .put(at, b"kept")
            .expect_err("the ignored read fails the put inside its transaction");
        let fault = store
            .fault()
            .expect("the failed put quarantines the handle");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        assert_eq!(fault.step, "write the payload", "{fault}");
        drop(store);
        assert_eq!(open(&root).get(at, &hash), Ok(Some(b"kept".to_vec())));
        dir.finish();
    }

    fn cap_assignment(action: &AuthAction<'_>) -> bool {
        matches!(
            action,
            AuthAction::Pragma {
                pragma_name: "max_page_count",
                pragma_value: Some(_)
            }
        )
    }

    /// An authorizer that ignores the assignment of `max_page_count` makes the statement answer no row, so
    /// `adopt` refuses the connection at the page cap's step as `Unsupported` and installs it for no put; the
    /// handle stays usable and its lazy open reads the stored payload.
    #[test]
    fn a_page_cap_the_engine_skips_is_refused() {
        let at = compartment(9);
        let (dir, root) = stored("a_page_cap_the_engine_skips", at, b"warm");
        let store = open(&root);
        let (connection, armed) = armed_connection(&file_of(&root, at), cap_assignment);
        armed.store(true, Ordering::SeqCst);
        assert_eq!(
            store.adopt(at, connection),
            Err(OpenError::Unsupported {
                check: "bound the file's pages"
            })
        );
        assert_eq!(store.fault(), None, "a refused adopt quarantines nothing");
        assert_eq!(
            store.get(at, &ContentHash::of(b"warm")),
            Ok(Some(b"warm".to_vec()))
        );
        drop(store);
        dir.finish();
    }

    /// A refused `adopt` of a connection with a chunk size of 64 KiB, and of one with a memory map of 1 MiB,
    /// leaves the compartment's file at the length it had while a peer's frames wait in the log. No log or
    /// index stands beside the file when `adopt` takes the connection, so the refusal at `query_only` gives
    /// the close checkpoint back. A progress handler on the connection lets a peer handle commit a put of
    /// 20,000 bytes once the connection's first read made the log, and the peer drops while the connection
    /// holds its lock, so the refused close is the file's last and finds the peer's frames. That close's
    /// checkpoint sends its size hint before its first interrupt check: a chunk rounds the file up to
    /// 65,536 bytes and a memory map extends it to the peer's committed size. The progress handler owns the
    /// only strong reference to a marker, so the marker's release right after `adopt` returns shows the
    /// refused connection closed, and the handler keeps the log's bytes as the peer's commit left them, which
    /// the case compares whole with the log after the close.
    #[test]
    fn a_refused_adopt_beside_a_peers_frames_keeps_the_files_length() {
        for setting in ["the chunk size", "the memory map"] {
            let at = compartment(10);
            let (dir, root) = stored("a_refused_adopt_keeps_the_files_length", at, b"warm");
            let path = file_of(&root, at);
            let mut log = path.clone().into_os_string();
            log.push("-wal");
            let log = PathBuf::from(log);
            let mut connection = engine_open(&path);
            if setting == "the chunk size" {
                connection
                    .file_control(
                        Some(rusqlite::MAIN_DB),
                        rusqlite::FileControl::ChunkSize(&mut (64 << 10)),
                    )
                    .expect("set the chunk size");
            } else {
                let mapped: i64 = connection
                    .query_row("PRAGMA mmap_size = 1048576", [], |row| row.get(0))
                    .expect("set the memory map");
                assert_eq!(mapped, 1 << 20, "the engine maps the file");
            }
            connection
                .execute_batch("PRAGMA query_only = 1")
                .expect("make the connection read only");
            let before = fs::read(&path).expect("read the file");
            assert!(
                !log.exists(),
                "{setting}: no log stands before adopt's first read"
            );
            let peer = Arc::new(AtomicBool::new(false));
            let frames = Arc::new(Mutex::new(None));
            let (fired, at_root, at_log) = (Arc::clone(&peer), root.clone(), log.clone());
            let kept = Arc::clone(&frames);
            let (marker, weak) = witness();
            let payload = vec![0x5A_u8; 20_000];
            let put = payload.clone();
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        let _owned = &marker;
                        if !fired.load(Ordering::SeqCst) && at_log.exists() {
                            fired.store(true, Ordering::SeqCst);
                            let peer = open(&at_root);
                            assert_eq!(peer.put(at, &put), Ok(ContentHash::of(&put)));
                            drop(peer);
                            let log = fs::read(&at_log).expect("read the log the peer left");
                            *kept.lock().expect("an unpoisoned lock") = Some(log);
                        }
                        false
                    }),
                )
                .expect("install the progress handler");
            let store = open(&root);
            assert_eq!(
                store.adopt(at, connection),
                Err(OpenError::Unsupported {
                    check: "check that the connection writes"
                }),
                "{setting}"
            );
            closed(&weak, setting);
            assert!(peer.load(Ordering::SeqCst), "{setting}: the peer committed");
            let after = fs::read(&path).expect("read the file");
            assert_eq!(
                after.len(),
                before.len(),
                "{setting}: the refused close keeps the file's length"
            );
            assert!(after == before, "{setting}: the file's bytes stay");
            let frames = frames.lock().expect("an unpoisoned lock").take();
            assert!(
                frames.as_ref().is_some_and(|log| !log.is_empty()),
                "{setting}: the peer's commit left frames in the log"
            );
            assert!(
                frames == Some(fs::read(&log).expect("read the log")),
                "{setting}: the log keeps the peer's frames byte for byte"
            );
            assert_eq!(
                store.get(at, &ContentHash::of(&payload)),
                Ok(Some(payload.clone())),
                "{setting}"
            );
            assert_eq!(
                store.get(at, &ContentHash::of(b"warm")),
                Ok(Some(b"warm".to_vec())),
                "{setting}"
            );
            drop(store);
            dir.finish();
        }
    }

    /// A refused `adopt` of a connection with an attached database leaves the attached file's length, bytes
    /// and log as they were. The attached file runs in write-ahead mode, the connection sets its chunk size
    /// to 64 KiB and holds its shared lock, and a peer commits 20,000 bytes into its log and closes. The
    /// connection's lock keeps the peer's close from checkpointing, so the connection's close is the attached
    /// file's last and finds the peer's frames past the file's length. The compartment's file runs in
    /// rollback mode, so committed write-ahead frames reside only in the attached file's log. `adopt` refuses
    /// the attachment directly after the transaction check and keeps the close checkpoint held; a close
    /// checkpoint would round the attached file up to 65,536 bytes through its chunk size. A progress handler
    /// owns the only strong reference to a marker, and the marker's release right after `adopt` returns shows
    /// the refused connection closed before the case reads the files. Two more connections pin the check's
    /// place, each shown closed the same way: one on a foreign file with a database attached is refused for
    /// the attachment ahead of the file check, and one with a database attached inside a transaction is
    /// refused by the transaction check ahead of it.
    #[test]
    fn a_refused_attachment_keeps_the_attached_files_length_and_log() {
        let at = compartment(11);
        let (dir, root) = stored("a_refused_attachment_keeps_the_attached_file", at, b"warm");
        let path = file_of(&root, at);
        let mode: String = engine_open(&path)
            .query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))
            .expect("switch the compartment's file to rollback mode");
        assert_eq!(mode, "delete");
        let other = dir.made_database(dir.join("other.db"));
        let mut other_log = other.clone().into_os_string();
        other_log.push("-wal");
        let other_log = PathBuf::from(other_log);
        let made = Connection::open(&other).expect("make the attached file");
        let mode: String = made
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .expect("switch the attached file to the write-ahead log");
        assert_eq!(mode, "wal");
        made.execute_batch("CREATE TABLE item (data BLOB NOT NULL)")
            .expect("make the attached table");
        made.close().expect("close the attached file");
        let mut connection = engine_open(&path);
        connection
            .execute(
                "ATTACH DATABASE ?1 AS other",
                [other.to_str().expect("a UTF-8 path")],
            )
            .expect("attach the file");
        connection
            .file_control(
                Some("other"),
                rusqlite::FileControl::ChunkSize(&mut (64 << 10)),
            )
            .expect("set the attached file's chunk size");
        let rows: i64 = connection
            .query_row("SELECT count(*) FROM other.item", [], |row| row.get(0))
            .expect("read the attached file");
        assert_eq!(rows, 0);
        let peer = Connection::open(&other).expect("open the peer");
        peer.execute(
            "INSERT INTO item (data) VALUES (?1)",
            [vec![0x5A_u8; 20_000]],
        )
        .expect("commit the peer's growth");
        peer.close().expect("close the peer");
        let file = || fs::read(&other).expect("read the attached file");
        let log = || fs::read(&other_log).expect("read the attached file's log");
        let (before, frames) = (file(), log());
        assert!(
            before.len() < 20_000,
            "the peer's frames grow the file past its length: {}",
            before.len()
        );
        let (marker, weak) = witness();
        connection
            .progress_handler(1, Some(move || Arc::strong_count(&marker) == 0))
            .expect("install the progress handler");
        let store = open(&root);
        assert_eq!(
            store.adopt(at, connection),
            Err(OpenError::Unsupported {
                check: "check for attached databases"
            })
        );
        closed(&weak, "the refused attachment");
        let after = file();
        assert_eq!(
            after.len(),
            before.len(),
            "the attached file keeps its length"
        );
        assert!(after == before, "the attached file's bytes stay");
        assert!(
            log() == frames,
            "the attached file's log keeps the peer's frames"
        );
        let foreign = dir.made_database(dir.join("foreign.db"));
        Connection::open(&foreign)
            .and_then(|made| made.execute_batch("CREATE TABLE item (data BLOB)"))
            .expect("make the foreign file");
        for (what, main, begin, refused) in [
            (
                "a foreign file",
                &foreign,
                false,
                OpenError::Unsupported {
                    check: "check for attached databases",
                },
            ),
            ("a transaction", &path, true, OpenError::InTransaction),
        ] {
            let mut connection = engine_open(main);
            connection
                .execute_batch("ATTACH DATABASE ':memory:' AS extra")
                .expect("attach a database");
            if begin {
                connection
                    .execute_batch("BEGIN")
                    .expect("begin a transaction");
            }
            let (marker, weak) = witness();
            connection
                .progress_handler(1, Some(move || Arc::strong_count(&marker) == 0))
                .expect("install the progress handler");
            assert_eq!(store.adopt(at, connection), Err(refused), "{what}");
            closed(&weak, what);
        }
        drop(store);
        dir.finish();
    }

    const PAYLOAD: &[u8] = b"the adopted payload";

    fn counted(file: &Path, statements: &Arc<AtomicUsize>) -> Connection {
        let mut caller = engine_open(file);
        let seen = Arc::clone(statements);
        caller
            .authorizer(Some(move |_: AuthContext<'_>| {
                seen.fetch_add(1, Ordering::SeqCst);
                Authorization::Allow
            }))
            .expect("install the authorizer");
        caller
    }

    #[test]
    fn adopt_refuses_a_second_name_and_sweeps_a_builders_private_name() {
        use std::os::unix::fs::MetadataExt;
        const LINKED: &str = "refuse a linked compartment's file";
        let rows = [
            ("alias.db", false),
            ("alias.db", true),
            (".new-x.db", false),
        ];
        for (draw, (name, far)) in (300..).zip(rows) {
            let at = compartment(draw);
            let (dir, root) = stored(&format!("adopt_refuses_a_second_name_{draw}"), at, PAYLOAD);
            let file = file_of(&root, at);
            let outside = dir.owner_dir(dir.join("outside"));
            let second = dir.made_file(if far {
                outside.join(name)
            } else {
                root.join(name)
            });
            fs::hard_link(&file, &second).expect("link a second name");
            let store = open(&root);
            let before = (
                crate::scratch::listing(&root),
                crate::scratch::listing(&outside),
            );
            let statements = Arc::new(AtomicUsize::new(0));
            assert_eq!(
                store.adopt(at, counted(&file, &statements)),
                Err(OpenError::Unsupported { check: LINKED }),
                "{name}, outside the root: {far}"
            );
            assert_eq!(
                statements.load(Ordering::SeqCst),
                0,
                "{name}, outside the root: {far}: the refusal comes ahead of the admission's first statement"
            );
            assert!(
                (
                    crate::scratch::listing(&root),
                    crate::scratch::listing(&outside)
                ) == before,
                "{name}, outside the root: {far}: both listings as found"
            );
            fs::remove_file(&second).expect("remove the second name");
            store
                .adopt(at, counted(&file, &statements))
                .expect("the file of one name is adopted");
            assert!(
                statements.load(Ordering::SeqCst) > 0,
                "the authorizer sees the admission's statements"
            );
            assert_eq!(
                store.get(at, &ContentHash::of(PAYLOAD)),
                Ok(Some(PAYLOAD.to_vec()))
            );
            drop(store);
            dir.finish();
        }
        let at = compartment(310);
        let (dir, root) = stored("adopt_sweeps_a_builders_private_name", at, PAYLOAD);
        let file = file_of(&root, at);
        let leftover = dir.made_file(root.join(".new-12-34.db"));
        fs::hard_link(&file, &leftover).expect("link a builder's leftover");
        let store = open(&root);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let name = leftover.clone();
        let mut caller = engine_open(&file);
        caller
            .authorizer(Some(move |_: AuthContext<'_>| {
                let gone = matches!(
                    fs::symlink_metadata(&name),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound
                );
                record.lock().expect("lock the record").push(gone);
                Authorization::Allow
            }))
            .expect("install the authorizer");
        store.adopt(at, caller).expect("adopt beside a leftover");
        let calls = seen.lock().expect("lock the record").clone();
        assert_eq!(
            calls.first(),
            Some(&true),
            "the leftover is gone at the admission's first statement: {calls:?}"
        );
        assert!(
            fs::symlink_metadata(&leftover).is_err(),
            "the leftover is gone"
        );
        assert_eq!(
            fs::symlink_metadata(&file).expect("read the file").nlink(),
            1
        );
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Ok(Some(PAYLOAD.to_vec()))
        );
        drop(store);
        dir.finish();
    }

    #[test]
    fn adopt_refuses_a_link_at_the_compartments_name() {
        let at = compartment(311);
        let (dir, root) = stored("adopt_refuses_a_link_at_the_compartments_name", at, PAYLOAD);
        let file = file_of(&root, at);
        let statements = Arc::new(AtomicUsize::new(0));
        let caller = counted(&file, &statements);
        let moved = dir.made_file(dir.join("moved.db"));
        fs::rename(&file, &moved).expect("move the file aside");
        std::os::unix::fs::symlink(&moved, &file).expect("link the compartment's name to it");
        let store = open(&root);
        let listings = || {
            (
                crate::scratch::listing(&root),
                crate::scratch::listing(&dir),
            )
        };
        let before = listings();
        assert_eq!(
            store.adopt(at, caller),
            Err(OpenError::NotRegularFile),
            "a link at the compartment's name"
        );
        assert_eq!(
            statements.load(Ordering::SeqCst),
            0,
            "the refusal comes ahead of the admission's first statement"
        );
        assert!(
            listings() == before,
            "the root and the moved file's directory as found"
        );
        fs::remove_file(&file).expect("remove the link");
        fs::rename(&moved, &file).expect("put the file back");
        store
            .adopt(at, engine_open(&file))
            .expect("the file at its name is adopted");
        assert_eq!(
            store.get(at, &ContentHash::of(PAYLOAD)),
            Ok(Some(PAYLOAD.to_vec()))
        );
        drop(store);
        dir.finish();
    }
}
