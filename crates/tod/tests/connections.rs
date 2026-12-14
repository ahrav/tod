//! These tests exercise the first deployment's connection writer with in-memory stores and, when both store
//! features are enabled, on-disk stores.

mod connections {
    use tod::connections::{Error, INTAKE, TRACKER, store_admitted};
    use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
    use tod_core::ports::record_store::{
        CommitError, InMemoryRecordStore, Record, RecordKind, RecordStore,
    };
    use tod_core::records::{
        CompartmentId, Connection, ConnectionId, ConnectionState, ConnectorName, ConnectorVersion,
        ContentHash, Key, SchemaVersion, ScopeId, Timestamp,
    };

    const INTAKE_ID: &str = "intake";
    const TRACKER_ID: &str = "tracker";
    const INTAKE_CONNECTOR: &str = "intake-spool";
    const TRACKER_CONNECTOR: &str = "tracker";
    const VERSION: &str = "1";
    const INTAKE_MANIFEST: &str = "[connectors.intake-spool]\nversion = \"1\"\ntransport = \"spool\"\n\n[connectors.intake-spool.events.failure-bundle]\ndedupe = \"delivery-key\"\n";
    const TRACKER_MANIFEST: &str = "[connectors.tracker]\nversion = \"1\"\ntransport = \"native\"\n\n[connectors.tracker.tools.item]\neffect = \"read\"\n";

    const MOVED_TO: u64 = 1_800_000_000_123;

    const ROWS: [(&str, &str, &str); 2] = [
        (INTAKE_ID, INTAKE_CONNECTOR, INTAKE_MANIFEST),
        (TRACKER_ID, TRACKER_CONNECTOR, TRACKER_MANIFEST),
    ];

    fn scope() -> ScopeId {
        ScopeId::mint(Timestamp::from_millis(1_800_000_000_000), 7).expect("an id time in range")
    }

    fn key(id: &str) -> Key {
        Key::Connection(ConnectionId::new(id).expect("a label"))
    }

    fn write(records: &dyn RecordStore, blobs: &dyn BlobStore) -> Result<usize, Error> {
        store_admitted(records, blobs, scope(), &[INTAKE, TRACKER])
    }

    fn expected(id: &str, connector: &str, manifest: &str, at: Timestamp) -> Connection {
        let scope = scope();
        Connection {
            id: ConnectionId::new(id).expect("a label"),
            connector: ConnectorName::new(connector).expect("a label"),
            connector_version: ConnectorVersion::new(VERSION).expect("a label"),
            manifest: ContentHash::of(manifest.as_bytes()),
            definition: None,
            credentials: Vec::new(),
            state: ConnectionState::Admitted,
            scope,
            compartment: CompartmentId::of(scope),
            created_at: at,
            schema_version: SchemaVersion::INITIAL,
        }
    }

    fn put_by_hand(blobs: &dyn BlobStore, count: usize) {
        for (_, _, manifest) in &ROWS[..count] {
            let put = blobs.put(CompartmentId::of(scope()), manifest.as_bytes());
            assert_eq!(put, Ok(ContentHash::of(manifest.as_bytes())));
        }
    }

    fn stored(records: &dyn RecordStore, id: &str) -> Connection {
        let row = records.get(&key(id)).expect("the get answers");
        let Some(row) = row else {
            panic!("{id} is stored")
        };
        assert_eq!(row.version(), 1, "{id} stands at store version 1");
        let Record::Connection(connection) = row.into_record() else {
            unreachable!("a connection key holds a connection")
        };
        connection
    }

    fn manifests_read_back(records: &dyn RecordStore, blobs: &dyn BlobStore) {
        for (id, _, manifest) in ROWS {
            let connection = stored(records, id);
            let read = blobs.get(connection.compartment, &connection.manifest);
            let bytes = read.expect("the blob get answers");
            assert_eq!(
                bytes.as_deref(),
                Some(manifest.as_bytes()),
                "{id}'s manifest"
            );
        }
    }

    #[test]
    fn the_two_manifests_hold_their_stated_lengths() {
        assert_eq!(INTAKE_MANIFEST.len(), 133);
        assert_eq!(TRACKER_MANIFEST.len(), 105);
    }

    #[test]
    fn in_memory_the_first_call_commits_both_once_and_a_repeat_commits_nothing() {
        for by_hand in 0..=2 {
            let records = InMemoryRecordStore::new();
            records.advance(MOVED_TO);
            let writer = records.worker();
            let blobs = InMemoryBlobStore::new();
            put_by_hand(&blobs, by_hand);
            let case = format!("{by_hand} manifests put by hand");
            assert_eq!(write(&writer, &blobs), Ok(2), "{case}: the first call");
            assert_eq!(writer.commits(), 1, "{case}: one commit");
            let at = Timestamp::from_millis(MOVED_TO);
            for (id, connector, manifest) in ROWS {
                let want = expected(id, connector, manifest, at);
                assert_eq!(stored(&records, id), want, "{case}: {id}");
            }
            manifests_read_back(&records, &blobs);
            assert_eq!(write(&writer, &blobs), Ok(0), "{case}: the second call");
            assert_eq!(writer.commits(), 1, "{case}: the repeat commits nothing");
            for (id, connector, manifest) in ROWS {
                let want = expected(id, connector, manifest, at);
                assert_eq!(stored(&records, id), want, "{case}: {id} after the repeat");
            }
        }
    }

    #[test]
    fn in_memory_a_killed_commit_leaves_both_manifests_and_no_connection() {
        let records = InMemoryRecordStore::new();
        records.advance(MOVED_TO);
        let blobs = InMemoryBlobStore::new();
        let killed = records.worker();
        killed.kill_after(0);
        assert_eq!(
            write(&killed, &blobs),
            Err(Error::Commit(CommitError::Unavailable))
        );
        assert!(killed.killed(), "the kill refused the writer's commit");
        for (id, _, manifest) in ROWS {
            let read = blobs.get(
                CompartmentId::of(scope()),
                &ContentHash::of(manifest.as_bytes()),
            );
            let bytes = read.expect("the blob get answers");
            assert_eq!(
                bytes.as_deref(),
                Some(manifest.as_bytes()),
                "{id}'s manifest"
            );
        }
        let rows = records
            .scan(RecordKind::Connection)
            .expect("the scan answers");
        assert_eq!(rows, Vec::new(), "no connection is stored");
        let second = records.worker();
        assert_eq!(write(&second, &blobs), Ok(2), "a second handle completes");
        assert_eq!(second.commits(), 1, "in one commit");
        let at = Timestamp::from_millis(MOVED_TO);
        for (id, connector, manifest) in ROWS {
            assert_eq!(
                stored(&records, id),
                expected(id, connector, manifest, at),
                "{id}"
            );
        }
        manifests_read_back(&records, &blobs);
        assert_eq!(write(&second, &blobs), Ok(0), "the repeat commits nothing");
        assert_eq!(second.commits(), 1, "the repeat's count");
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    mod on_disk {
        use std::fs;
        use std::path::{Path, PathBuf};

        use tod::stores::{self, BLOBS, RECORDS, Scratch};
        use tod_core::ports::record_store::RecordStore;
        use tod_core::records::{CompartmentId, Connection, Timestamp};

        use super::{ROWS, expected, key, manifests_read_back, put_by_hand, scope, stored, write};

        fn names(dir: &Path) -> Vec<String> {
            let entries = fs::read_dir(dir).expect("the directory reads");
            let mut names: Vec<String> = entries
                .map(|entry| entry.expect("an entry").file_name())
                .map(|name| name.into_string().expect("a text name"))
                .collect();
            names.sort_unstable();
            names
        }

        fn compartment_file(root: &Path) -> PathBuf {
            let bytes = CompartmentId::of(scope()).scope().to_bytes();
            let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            root.join(BLOBS).join(hex + ".db")
        }

        fn held(root: &Path) -> (Vec<String>, Vec<String>, Vec<Vec<u8>>) {
            let files = [
                root.join(RECORDS).join(tod_store_sqlite::FILE_NAME),
                root.join(BLOBS).join("LAYOUT"),
                compartment_file(root),
            ];
            let bytes = files
                .iter()
                .map(|file| fs::read(file).expect("a store file reads"))
                .collect();
            (names(&root.join(RECORDS)), names(&root.join(BLOBS)), bytes)
        }

        fn same_but_the_time(records: &dyn RecordStore, case: &str) {
            for (id, connector, manifest) in ROWS {
                let row = stored(records, id);
                let want = Connection {
                    created_at: row.created_at,
                    ..expected(id, connector, manifest, Timestamp::from_millis(0))
                };
                assert_eq!(row, want, "{case}: {id}");
            }
        }

        #[test]
        fn on_disk_the_first_call_commits_both_and_a_repeat_keeps_every_byte() {
            let case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "connections")
                .expect("a new scratch directory");
            for by_hand in 0..=2 {
                let what = format!("{by_hand} manifests put by hand");
                let root = case.path().join(format!("root-{by_hand}"));
                let made = stores::create(&root).expect("both stores are made");
                for (id, _, _) in ROWS {
                    let row = made.records.get(&key(id)).expect("the get answers");
                    assert_eq!(row, None, "{what}: a created store holds no {id}");
                }
                put_by_hand(&made.blobs, by_hand);
                assert_eq!(
                    write(&made.records, &made.blobs),
                    Ok(2),
                    "{what}: first call"
                );
                same_but_the_time(&made.records, &what);
                manifests_read_back(&made.records, &made.blobs);
                drop(made);
                let before = held(&root);
                let opened = stores::open(&root).expect("both stores open again");
                assert_eq!(
                    write(&opened.records, &opened.blobs),
                    Ok(0),
                    "{what}: repeat"
                );
                drop(opened);
                assert!(
                    held(&root) == before,
                    "{what}: the repeat keeps every name and byte"
                );
                let opened = stores::open(&root).expect("both stores open after the repeat");
                same_but_the_time(&opened.records, &what);
                manifests_read_back(&opened.records, &opened.blobs);
                drop(opened);
                case.remove_stores(&root, &[CompartmentId::of(scope())])
                    .expect("the stores are removed by name");
            }
            let dir = case.path().to_path_buf();
            case.remove(&[], std::slice::from_ref(&dir))
                .expect("the case's directory is removed");
        }
    }
}
