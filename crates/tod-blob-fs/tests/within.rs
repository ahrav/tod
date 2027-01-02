//! The adopted connection's `SQLITE_LIMIT_LENGTH` makes an oversized payload load observable as SQLite error 18.

#[path = "support/scratch.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the helper")]
mod scratch;

mod within {
    use std::fs;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use rusqlite::functions::FunctionFlags;
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use rusqlite::limits::Limit;
    use rusqlite::{Connection, OpenFlags};
    use tod_blob_fs::{Durability, ErrorClass, FsBlobStore};
    use tod_core::port_error::PortErrorKind;
    use tod_core::ports::blob_store::{BlobStore, BoundedBlob};
    use tod_core::records::{CompartmentId, ContentHash, ScopeId, Timestamp};

    use crate::scratch::Scratch;

    const OVER_THE_LIMIT: (PortErrorKind, &str) = (
        PortErrorKind::Refused,
        "read the payload failed: other error, code 18",
    );

    fn compartment(draw: u128) -> CompartmentId {
        CompartmentId::of(
            ScopeId::mint(Timestamp::from_millis(11), draw)
                .expect("time 11 lies inside the id range"),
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

    fn open(root: &Path) -> FsBlobStore {
        FsBlobStore::open(root).expect("open the store")
    }

    fn engine_open(path: &Path) -> Connection {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .expect("open a compartment's file")
    }

    fn stored(name: &str, at: CompartmentId, payloads: &[Vec<u8>]) -> (Scratch, PathBuf) {
        let dir = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name, None);
        let root = dir.made_dir(dir.join("root"));
        dir.made_file(root.join("LAYOUT"));
        dir.made_database(file_of(&root, at));
        let store = FsBlobStore::create(&root, Durability::Full).expect("create a store");
        dir.made_dir(&root);
        for bytes in payloads {
            assert_eq!(store.put(at, bytes), Ok(ContentHash::of(bytes)));
        }
        (dir, root)
    }

    /// `repaged` rewrites the closed compartment's file at `path` in pages of `page` bytes through a plain
    /// connection, with its rows, its header's numbers and its mode kept, for a case whose figures stand at
    /// that page size.
    fn repaged(path: &Path, page: usize) {
        let plain = Connection::open(path).expect("open the closed file");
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
            (i64::try_from(page).expect("a page size fits i64"), "wal"),
            "the file is rewritten at {page}-byte pages in the write-ahead log's mode"
        );
        let mode: String = plain
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .expect("read the journal mode back");
        assert_eq!(
            (found, mode.as_str()),
            (i64::try_from(page).expect("a page size fits i64"), "wal"),
            "the file is rewritten at {page}-byte pages in the write-ahead log's mode"
        );
        plain.close().expect("close the plain connection");
    }

    fn limited(root: &Path, at: CompartmentId, limit: i32) -> FsBlobStore {
        let store = open(root);
        let connection = engine_open(&file_of(root, at));
        connection
            .set_limit(Limit::SQLITE_LIMIT_LENGTH, limit)
            .expect("lower the length limit");
        store.adopt(at, connection).expect("adopt the connection");
        store
    }

    fn answer(
        store: &FsBlobStore,
        at: CompartmentId,
        hash: &ContentHash,
        bound: u64,
    ) -> Result<BoundedBlob, (PortErrorKind, String)> {
        store
            .get_within(at, hash, bound)
            .map_err(|error| (error.kind(), error.detail().to_owned()))
    }

    #[test]
    fn a_read_within_less_than_the_payload_loads_no_payload_in_the_engine() {
        for (page, len, limit) in [(1024, 500, 400), (512, 400, 300)] {
            let at = compartment(1);
            let payload = vec![0x3c_u8; 2000];
            let hash = ContentHash::of(&payload);
            let (dir, root) = stored(
                &format!("a_read_within_less_loads_no_payload_{page}"),
                at,
                &[payload],
            );
            if page != 512 {
                repaged(&file_of(&root, at), page);
            }
            let mut header = [0_u8; 18];
            fs::File::open(file_of(&root, at))
                .and_then(|mut file| file.read_exact(&mut header))
                .expect("read the compartment file's header");
            assert_eq!(
                page_size(&header),
                page,
                "the payload of 2,000 bytes continues on overflow pages"
            );
            let store = limited(&root, at, 1000);
            let refused = (OVER_THE_LIMIT.0, OVER_THE_LIMIT.1.to_owned());
            assert_eq!(
                store
                    .get(at, &hash)
                    .map_err(|error| (error.kind(), error.detail().to_owned())),
                Err(refused.clone()),
                "get loads the payload, which passes the engine's limit"
            );
            for bound in [1999, 1000, 0] {
                assert_eq!(
                    answer(&store, at, &hash, bound),
                    Ok(BoundedBlob::Longer(2000)),
                    "a read within {bound} loads no payload"
                );
            }
            for bound in [2000, u64::MAX] {
                assert_eq!(
                    answer(&store, at, &hash, bound),
                    Err(refused.clone()),
                    "a read within {bound} loads the payload, as get does"
                );
            }
            assert_eq!(store.fault(), None, "no read quarantines the handle");
            drop(store);

            let on_its_page = compartment(2);
            let short = vec![0x3d_u8; len];
            let short_hash = ContentHash::of(&short);
            let (page_dir, page_root) = stored(
                &format!("a_payload_on_its_rows_page_{page}"),
                on_its_page,
                &[short],
            );
            if page != 512 {
                repaged(&file_of(&page_root, on_its_page), page);
            }
            let store = limited(&page_root, on_its_page, limit);
            let below = u64::try_from(len - 1).expect("a length fits u64");
            assert_eq!(
                answer(&store, on_its_page, &short_hash, below),
                Err(refused.clone()),
                "the engine copies a payload on its row's page to take its length"
            );
            assert_eq!(store.fault(), None);
            drop(store);
            dir.finish();
            page_dir.finish();
        }
    }

    #[test]
    fn a_read_within_a_bound_runs_the_same_steps_in_a_compartment_ten_times_as_full() {
        let target = vec![0x7e_u8; 2000];
        let hash = ContentHash::of(&target);
        let missing = ContentHash::of(b"never put");
        let mut counted = Vec::new();
        for (draw, beside) in [(3, 20_u32), (4, 200)] {
            let at = compartment(draw);
            let mut payloads: Vec<Vec<u8>> = (0..beside)
                .map(|index| format!("payload {index} beside the read").into_bytes())
                .collect();
            payloads.push(target.clone());
            let (dir, root) = stored(&format!("the_same_steps_beside_{beside}"), at, &payloads);
            let store = open(&root);
            let mut connection = engine_open(&file_of(&root, at));
            let steps = Arc::new(AtomicU64::new(0));
            let counter = Arc::clone(&steps);
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        counter.fetch_add(1, Ordering::SeqCst);
                        false
                    }),
                )
                .expect("install the step counter");
            store.adopt(at, connection).expect("adopt the connection");
            assert_eq!(answer(&store, at, &missing, 0), Ok(BoundedBlob::Absent));
            let read = |key: &ContentHash, bound: u64, expected: BoundedBlob| {
                let before = steps.load(Ordering::SeqCst);
                assert_eq!(
                    answer(&store, at, key, bound),
                    Ok(expected),
                    "beside {beside} payloads"
                );
                steps.load(Ordering::SeqCst) - before
            };
            counted.push([
                read(&hash, 2000, BoundedBlob::Within(target.clone())),
                read(&hash, 1999, BoundedBlob::Longer(2000)),
                read(&missing, 2000, BoundedBlob::Absent),
            ]);
            drop(store);
            dir.finish();
        }
        assert!(
            counted[0].iter().all(|&steps| steps > 0),
            "the handler counts each read's steps: {counted:?}"
        );
        assert_eq!(
            counted[0], counted[1],
            "a Within, a Longer and an Absent read take the same steps beside 20 and beside 200 payloads"
        );
    }

    #[test]
    fn a_read_within_a_bound_prepares_one_select() {
        let at = compartment(6);
        let payload = vec![0x5b_u8; 2000];
        let hash = ContentHash::of(&payload);
        let (dir, root) = stored(
            "a_read_within_one_select",
            at,
            std::slice::from_ref(&payload),
        );
        let store = open(&root);
        let mut connection = engine_open(&file_of(&root, at));
        let selects = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&selects);
        connection
            .authorizer(Some(move |context: AuthContext<'_>| {
                if matches!(context.action, AuthAction::Select) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                Authorization::Allow
            }))
            .expect("install the authorizer");
        store.adopt(at, connection).expect("adopt the connection");
        let missing = ContentHash::of(b"never put");
        for (key, bound, expected) in [
            (&hash, 2000, BoundedBlob::Within(payload.clone())),
            (&hash, 1999, BoundedBlob::Longer(2000)),
            (&missing, 2000, BoundedBlob::Absent),
        ] {
            selects.store(0, Ordering::SeqCst);
            assert_eq!(answer(&store, at, key, bound), Ok(expected));
            assert_eq!(
                selects.load(Ordering::SeqCst),
                1,
                "a read within {bound} prepares one SELECT"
            );
        }
        drop(store);
        dir.finish();
    }

    #[test]
    fn a_read_within_a_bound_judges_the_cell_it_is_handed_under_the_connections_own_length() {
        let at = compartment(7);
        let payload = vec![0x4f_u8; 2000];
        let hash = ContentHash::of(&payload);
        let (dir, root) = stored(
            "a_read_within_under_an_own_length",
            at,
            std::slice::from_ref(&payload),
        );
        for reported in [0_i64, 2001] {
            let store = open(&root);
            let connection = engine_open(&file_of(&root, at));
            connection
                .create_scalar_function("length", 1, FunctionFlags::SQLITE_UTF8, move |_| {
                    Ok(reported)
                })
                .expect("register the connection's length");
            store.adopt(at, connection).expect("adopt the connection");
            for bound in [1999, 1000, 0] {
                assert_eq!(
                    answer(&store, at, &hash, bound),
                    Ok(BoundedBlob::Longer(2000)),
                    "a read within {bound} answers the length of the cell it is handed"
                );
            }
            assert_eq!(
                answer(&store, at, &hash, 2000),
                Ok(BoundedBlob::Within(payload.clone())),
                "a read within 2000 answers the payload"
            );
            assert_eq!(store.fault(), None, "no read quarantines the handle");
            drop(store);
        }
        let connection = engine_open(&file_of(&root, at));
        connection
            .create_scalar_function("OCTET_LENGTH", 1, FunctionFlags::SQLITE_UTF8, |_| {
                Ok(2001_i64)
            })
            .expect("register the connection's byte count");
        assert!(matches!(
            open(&root).adopt(at, connection),
            Err(tod_blob_fs::OpenError::Unsupported {
                check: "check the payload byte count"
            })
        ));
        dir.finish();
    }

    #[test]
    fn a_read_within_a_bound_answers_as_get_does_on_a_connection_of_one_bound_variable() {
        let at = compartment(8);
        let payload = vec![0x6a_u8; 2000];
        let hash = ContentHash::of(&payload);
        let missing = ContentHash::of(b"never put");
        let (dir, root) = stored(
            "a_read_within_one_bound_variable",
            at,
            std::slice::from_ref(&payload),
        );
        let store = open(&root);
        let connection = engine_open(&file_of(&root, at));
        connection
            .set_limit(Limit::SQLITE_LIMIT_VARIABLE_NUMBER, 1)
            .expect("lower the limit of bound variables");
        store.adopt(at, connection).expect("adopt the connection");
        assert_eq!(
            store.get(at, &hash),
            Ok(Some(payload.clone())),
            "get answers the stored payload"
        );
        assert_eq!(store.get(at, &missing), Ok(None), "get answers none");
        for (key, bound, expected) in [
            (&hash, 2000, BoundedBlob::Within(payload.clone())),
            (&hash, u64::MAX, BoundedBlob::Within(payload.clone())),
            (&hash, 1999, BoundedBlob::Longer(2000)),
            (&hash, 0, BoundedBlob::Longer(2000)),
            (&missing, 2000, BoundedBlob::Absent),
        ] {
            assert_eq!(
                answer(&store, at, key, bound),
                Ok(expected),
                "a read within {bound} answers on one bound variable"
            );
        }
        assert_eq!(store.fault(), None, "no read quarantines the handle");
        drop(store);
        dir.finish();
    }

    fn page_size(file: &[u8]) -> usize {
        match u16::from_be_bytes([file[16], file[17]]) {
            1 => 65_536,
            size => usize::from(size),
        }
    }

    #[test]
    fn a_damaged_payload_read_within_its_length_quarantines_the_handle() {
        let at = compartment(5);
        let large: Vec<u8> = (0_u32..2048)
            .flat_map(|index| *ContentHash::of(&index.to_le_bytes()).as_bytes())
            .collect();
        assert_eq!(large.len(), 64 * 1024);
        let hash = ContentHash::of(&large);
        let (dir, root) = stored(
            "a_damaged_payload_read_within",
            at,
            std::slice::from_ref(&large),
        );
        let mut handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(file_of(&root, at))
            .expect("open the closed compartment file");
        let mut file = Vec::new();
        handle
            .read_to_end(&mut file)
            .expect("read the closed compartment file");
        let mut offset = large.len() / 2;
        let found = loop {
            let window = &large[offset..offset + 64];
            if let Some(found) = file.windows(64).position(|bytes| bytes == window) {
                break found;
            }
            offset += 64;
        };
        let page = found - found % page_size(&file);
        handle
            .seek(SeekFrom::Start(page as u64))
            .and_then(|_| handle.write_all(&[0xff; 4]))
            .expect("write the damaged overflow pointer");
        drop(handle);

        let store = open(&root);
        let error = store
            .get_within(at, &hash, large.len() as u64)
            .expect_err("a damaged overflow page fails the read");
        assert_eq!(error.kind(), PortErrorKind::Unavailable, "{error}");
        let fault = store
            .fault()
            .expect("the damaged read quarantines the handle");
        assert_eq!(
            (fault.step, fault.class),
            ("read the payload", ErrorClass::Corrupt),
            "{fault}"
        );
        let later = store
            .put(at, b"later")
            .expect_err("a quarantined handle puts nothing");
        assert_eq!(later.kind(), PortErrorKind::Unavailable, "{later}");
        drop(store);
        dir.finish();
    }
}
