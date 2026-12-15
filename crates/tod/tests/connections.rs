//! These tests exercise the first deployment's connection writer with in-memory stores and, when both store
//! features are enabled, on-disk stores.

mod connections {
    use std::sync::{Mutex, PoisonError};

    use tod::connections::{Admitted, Error, INTAKE, TRACKER, store_admitted};
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::blob_store::{BlobStore, InMemoryBlobStore};
    use tod_core::ports::record_store::{
        CommitError, Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction,
        Versioned,
    };
    use tod_core::records::{
        CompartmentId, Connection, ConnectionId, ConnectionState, ConnectorName, ConnectorVersion,
        ContentHash, Key, SchemaVersion, ScopeId, TextError, Timestamp,
    };

    const VERSION: &str = "1";
    const INTAKE_MANIFEST: &str = "[connectors.intake-spool]\nversion = \"1\"\ntransport = \"spool\"\n\n[connectors.intake-spool.events.failure-bundle]\ndedupe = \"delivery-key\"\n";
    const TRACKER_MANIFEST: &str = "[connectors.tracker]\nversion = \"1\"\ntransport = \"native\"\n\n[connectors.tracker.tools.item]\neffect = \"read\"\n";

    const MOVED_TO: u64 = 1_800_000_000_123;

    const ROWS: [(&str, &str, &str); 2] = [
        ("intake", "intake-spool", INTAKE_MANIFEST),
        ("tracker", "tracker", TRACKER_MANIFEST),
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

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Call {
        Put(CompartmentId, Vec<u8>),
        Get(CompartmentId, ContentHash),
    }

    /// `Logged` lets tests detect repeated `put` calls that leave the stored blobs unchanged.
    #[derive(Debug, Default)]
    struct Logged {
        inner: InMemoryBlobStore,
        calls: Mutex<Vec<Call>>,
    }

    impl Logged {
        fn log(&self, call: Call) {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            calls.push(call);
        }

        fn take(&self) -> Vec<Call> {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *calls)
        }
    }

    impl BlobStore for Logged {
        fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
            self.log(Call::Put(compartment, bytes.to_vec()));
            self.inner.put(compartment, bytes)
        }

        fn get(
            &self,
            compartment: CompartmentId,
            hash: &ContentHash,
        ) -> Result<Option<Vec<u8>>, PortError> {
            self.log(Call::Get(compartment, *hash));
            self.inner.get(compartment, hash)
        }
    }

    fn puts_of(manifests: &[&str]) -> Vec<Call> {
        let compartment = CompartmentId::of(scope());
        let put = |manifest: &&str| Call::Put(compartment, manifest.as_bytes().to_vec());
        manifests.iter().map(put).collect()
    }

    fn admitted(
        records: &dyn RecordStore,
        blobs: &dyn BlobStore,
        at: Option<Timestamp>,
        case: &str,
    ) {
        for kind in RecordKind::ALL {
            if kind != RecordKind::Connection {
                let rows = records.scan(kind).expect("the scan answers");
                assert_eq!(rows, Vec::new(), "{case}: no {kind:?} is stored");
            }
        }
        let rows = records
            .scan(RecordKind::Connection)
            .expect("the scan answers");
        assert_eq!(rows.len(), ROWS.len(), "{case}: the two connections alone");
        let mut time = at;
        for (row, (id, connector, manifest)) in rows.into_iter().zip(ROWS) {
            assert_eq!(row.version(), 1, "{case}: {id} stands at store version 1");
            let Record::Connection(connection) = row.into_record() else {
                unreachable!("a connection scan holds connections")
            };
            let at = *time.get_or_insert(connection.created_at);
            let want = expected(id, connector, manifest, at);
            assert_eq!(connection, want, "{case}: {id}");
            let read = blobs.get(connection.compartment, &connection.manifest);
            let bytes = read.expect("the blob get answers");
            assert_eq!(
                bytes.as_deref(),
                Some(manifest.as_bytes()),
                "{case}: {id}'s manifest"
            );
        }
    }

    fn repeat_attempts_no_commit(handle: &InMemoryRecordStore, blobs: &Logged, case: &str) {
        let applied = handle.commits();
        handle.kill_after(applied);
        assert_eq!(blobs.take(), Vec::new(), "{case}: the log starts empty");
        assert_eq!(write(handle, blobs), Ok(0), "{case}: the repeat");
        assert_eq!(
            blobs.take(),
            Vec::new(),
            "{case}: the repeat calls the blob store for nothing"
        );
        assert_eq!(
            handle.commits(),
            applied,
            "{case}: the repeat applies no commit"
        );
        assert!(!handle.killed(), "{case}: the repeat attempts no commit");
        let control = handle.commit(Transaction::new());
        assert_eq!(
            control,
            Err(CommitError::Unavailable),
            "{case}: the armed kill"
        );
        assert!(
            handle.killed(),
            "{case}: the armed kill fires at the next commit"
        );
        put_by_hand(blobs, 1);
        assert_eq!(
            blobs.take(),
            puts_of(&[INTAKE_MANIFEST]),
            "{case}: the log records a put"
        );
    }

    #[test]
    fn the_two_manifests_hold_their_stated_lengths() {
        assert_eq!(INTAKE_MANIFEST.len(), 133);
        assert_eq!(TRACKER_MANIFEST.len(), 105);
    }

    #[test]
    fn the_error_derives_debug_clone_and_eq() {
        fn derives<T: core::fmt::Debug + Clone + Eq>() {}
        derives::<Error>();
    }

    #[test]
    fn the_error_names_its_step_and_its_source_is_the_cause() {
        use std::error::Error as _;
        let read = PortError::new(PortErrorKind::Unavailable, "a key read");
        let blob = PortError::new(PortErrorKind::OutcomeUnknown, "a manifest put");
        let cases = [
            (
                Error::Label(TextError::BadLabelByte),
                "a listed connection text is no label",
            ),
            (
                Error::Read(read.clone()),
                "the record store's read of a key or of its clock returned an error",
            ),
            (
                Error::Blob(blob.clone()),
                "the blob store's put of a manifest returned an error",
            ),
            (
                Error::Commit(CommitError::Unavailable),
                "the record store's commit of the connections returned an error",
            ),
        ];
        for (error, text) in cases {
            assert_eq!(error.to_string(), text, "{error:?}");
            let source = error.source().expect("each variant has a source");
            assert!(
                !text.contains(&source.to_string()),
                "{error:?} prints its cause once"
            );
            match &error {
                Error::Label(cause) => assert_eq!(source.downcast_ref(), Some(cause)),
                Error::Read(cause) | Error::Blob(cause) => {
                    assert_eq!(source.downcast_ref(), Some(cause));
                }
                Error::Commit(cause) => assert_eq!(source.downcast_ref(), Some(cause)),
            }
        }
    }

    #[test]
    fn in_memory_the_first_call_commits_both_once_and_a_repeat_commits_nothing() {
        for by_hand in 0..=2 {
            let records = InMemoryRecordStore::new();
            records.advance(MOVED_TO);
            let writer = records.worker();
            let blobs = Logged::default();
            put_by_hand(&blobs.inner, by_hand);
            let case = format!("{by_hand} manifests put by hand");
            assert_eq!(write(&writer, &blobs), Ok(2), "{case}: the first call");
            assert_eq!(
                blobs.take(),
                puts_of(&[INTAKE_MANIFEST, TRACKER_MANIFEST]),
                "{case}: the first call puts each manifest once, in list order, and reads none"
            );
            assert_eq!(writer.commits(), 1, "{case}: one commit");
            admitted(
                &records,
                &blobs.inner,
                Some(Timestamp::from_millis(MOVED_TO)),
                &case,
            );
            repeat_attempts_no_commit(&writer, &blobs, &case);
        }
    }

    #[test]
    fn in_memory_a_killed_commit_leaves_both_manifests_and_no_connection() {
        let records = InMemoryRecordStore::new();
        records.advance(MOVED_TO);
        let blobs = Logged::default();
        let killed = records.worker();
        killed.kill_after(0);
        assert_eq!(
            write(&killed, &blobs),
            Err(Error::Commit(CommitError::Unavailable))
        );
        assert!(killed.killed(), "the kill refused the writer's commit");
        let both = puts_of(&[INTAKE_MANIFEST, TRACKER_MANIFEST]);
        assert_eq!(
            blobs.take(),
            both,
            "the killed call puts both manifests in list order"
        );
        for (id, _, manifest) in ROWS {
            let read = blobs.inner.get(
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
        assert_eq!(
            blobs.take(),
            both,
            "the completing call puts both manifests again"
        );
        let at = Some(Timestamp::from_millis(MOVED_TO));
        admitted(&records, &blobs.inner, at, "a completed kill");
        repeat_attempts_no_commit(&second, &blobs, "a completed kill");
    }

    #[test]
    fn in_memory_a_call_admits_the_absent_key_and_leaves_a_stored_row_as_it_stands() {
        let records = InMemoryRecordStore::new();
        let revoked = Connection {
            state: ConnectionState::Revoked,
            ..expected(
                "tracker",
                "tracker",
                TRACKER_MANIFEST,
                Timestamp::from_millis(0),
            )
        };
        let peer = records.worker();
        let put = Transaction::new().put(Record::Connection(revoked.clone()), Expect::Absent);
        assert_eq!(peer.commit(put), Ok(()), "a second handle stores tracker");
        records.advance(MOVED_TO);
        let writer = records.worker();
        let blobs = Logged::default();
        let case = "tracker stored as Revoked";
        assert_eq!(write(&writer, &blobs), Ok(1), "{case}: the one record");
        assert_eq!(writer.commits(), 1, "{case}: one commit");
        assert_eq!(
            blobs.take(),
            puts_of(&[INTAKE_MANIFEST]),
            "{case}: the absent key's manifest alone is put"
        );
        let at = Timestamp::from_millis(MOVED_TO);
        let intake = expected("intake", "intake-spool", INTAKE_MANIFEST, at);
        let want = [intake, revoked].map(|row| Versioned::new(Record::Connection(row), 1));
        let rows = records.scan(RecordKind::Connection);
        assert_eq!(
            rows.expect("the scan answers"),
            want,
            "{case}: intake is Admitted and tracker stands as stored"
        );
        for kind in RecordKind::ALL {
            if kind != RecordKind::Connection {
                let rows = records.scan(kind).expect("the scan answers");
                assert_eq!(rows, Vec::new(), "{case}: no {kind:?} is stored");
            }
        }
        let compartment = CompartmentId::of(scope());
        for (manifest, held) in [(INTAKE_MANIFEST, true), (TRACKER_MANIFEST, false)] {
            let hash = ContentHash::of(manifest.as_bytes());
            let read = blobs.inner.get(compartment, &hash);
            let want = held.then(|| manifest.as_bytes().to_vec());
            assert_eq!(read, Ok(want), "{case}: the manifest of {manifest:?}");
        }
        repeat_attempts_no_commit(&writer, &blobs, case);
    }

    #[test]
    fn in_memory_a_listed_text_that_is_no_label_fails_ahead_of_every_write() {
        let over = "a".repeat(65);
        let rows = [
            (
                "id",
                Admitted {
                    id: "Tracker",
                    ..TRACKER
                },
                TextError::BadLabelByte,
            ),
            (
                "connector",
                Admitted {
                    connector: "",
                    ..TRACKER
                },
                TextError::Empty,
            ),
            (
                "version",
                Admitted {
                    version: &over,
                    ..TRACKER
                },
                TextError::TooLong,
            ),
        ];
        for (field, value, refusal) in rows {
            let answer = |records: &dyn RecordStore, blobs: &dyn BlobStore| {
                store_admitted(records, blobs, scope(), &[INTAKE, value])
            };
            writes_nothing(answer, Err(Error::Label(refusal)), field);
        }
    }

    #[test]
    fn in_memory_an_empty_list_answers_0_and_writes_nothing() {
        let answer = |records: &dyn RecordStore, blobs: &dyn BlobStore| {
            store_admitted(records, blobs, scope(), &[])
        };
        writes_nothing(answer, Ok(0), "an empty list");
    }

    fn writes_nothing(
        call: impl FnOnce(&dyn RecordStore, &dyn BlobStore) -> Result<usize, Error>,
        want: Result<usize, Error>,
        case: &str,
    ) {
        let records = InMemoryRecordStore::new();
        let writer = records.worker();
        writer.kill_after(0);
        let blobs = Logged::default();
        assert_eq!(call(&writer, &blobs), want, "{case}: the answer");
        assert_eq!(blobs.take(), Vec::new(), "{case}: no blob store call");
        assert_eq!(writer.commits(), 0, "{case}: a commit count of 0");
        assert!(!writer.killed(), "{case}: no commit is attempted");
        for kind in RecordKind::ALL {
            let rows = records.scan(kind).expect("the scan answers");
            assert_eq!(rows, Vec::new(), "{case}: no {kind:?} is stored");
        }
        let control = writer.commit(Transaction::new());
        assert_eq!(
            control,
            Err(CommitError::Unavailable),
            "{case}: the armed kill"
        );
        put_by_hand(&blobs, 1);
        assert_eq!(
            blobs.take(),
            puts_of(&[INTAKE_MANIFEST]),
            "{case}: the log records a put"
        );
    }

    #[cfg(all(feature = "store-sqlite", feature = "blob-fs"))]
    mod on_disk {
        use std::fs;
        use std::path::{Path, PathBuf};

        use tod::stores::{self, BLOBS, RECORDS, Scratch};
        use tod_core::ports::record_store::RecordStore;
        use tod_core::records::CompartmentId;

        use super::{ROWS, admitted, key, put_by_hand, scope, write};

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
            let compartment = compartment_file(root);
            let files = [
                root.join(RECORDS).join(tod_store_sqlite::FILE_NAME),
                root.join(BLOBS).join("LAYOUT"),
                compartment.clone(),
            ];
            let (records, blobs) = (names(&root.join(RECORDS)), names(&root.join(BLOBS)));
            assert_eq!(
                records,
                [tod_store_sqlite::FILE_NAME],
                "the record store's one file"
            );
            let file_name = compartment.file_name().expect("a file name").to_str();
            let mut want = vec!["LAYOUT", file_name.expect("a text name")];
            want.sort_unstable();
            assert_eq!(
                blobs, want,
                "the blob store's layout and compartment files alone"
            );
            for file in &files {
                let kind = fs::symlink_metadata(file)
                    .expect("a store file")
                    .file_type();
                assert!(kind.is_file(), "{} is a regular file", file.display());
            }
            let bytes = files
                .iter()
                .map(|file| fs::read(file).expect("a store file reads"))
                .collect();
            (records, blobs, bytes)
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
                admitted(&made.records, &made.blobs, None, &what);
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
                admitted(&opened.records, &opened.blobs, None, &what);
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
