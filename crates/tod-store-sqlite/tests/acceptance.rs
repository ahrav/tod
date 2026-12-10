mod acceptance {
    mod p1 {
        mod store_refuses_malformed_quarantines_writer {
            use std::fs::{self, DirBuilder, OpenOptions, Permissions};
            use std::io::Write;
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
            use std::path::{Path, PathBuf};
            use std::sync::Arc;

            use rusqlite::Connection;
            use tod_store_sqlite::{FILE_NAME, HostClock, OpenError, SqliteStore, system_clock};

            const TOD_APPLICATION_ID: i64 = 0x546F_6452;
            const NOT_A_DATABASE: i32 = 26;
            const CORRUPT: i32 = 11;
            const FIRST_CORRUPT_CUT: usize = 24;

            fn seed() -> u64 {
                match std::env::var("TOD_SEED") {
                    Err(std::env::VarError::NotPresent) => 0,
                    Ok(text) => text.parse().expect("TOD_SEED must be a decimal u64"),
                    Err(error) => panic!("TOD_SEED is unreadable: {error}"),
                }
            }

            /// SplitMix64.
            struct Draws(u64);

            impl Draws {
                fn next(&mut self) -> u64 {
                    self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    let mut z = self.0;
                    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                    z ^ (z >> 31)
                }

                fn within(&mut self, low: u64, high: u64) -> u64 {
                    low + self.next() % (high - low + 1)
                }

                fn size(&mut self, low: usize, high: usize) -> usize {
                    let value = self.within(low as u64, high as u64);
                    usize::try_from(value).expect("a fixture length fits usize")
                }
            }

            struct Schedule {
                one_byte: u8,
                zeros_len: usize,
                random: Vec<u8>,
                cut_draw: u64,
                foreign_id: i64,
                newer_by: i64,
            }

            impl Schedule {
                fn draw(seed: u64) -> Self {
                    let mut draws = Draws(seed);
                    let one_byte = draws.next().to_le_bytes()[0];
                    let zeros_len = draws.size(2, 8192);
                    let random_len = draws.size(2, 8192);
                    let random = (0..random_len)
                        .map(|_| draws.next().to_le_bytes()[0])
                        .collect();
                    let cut_draw = draws.next();
                    let foreign_id = loop {
                        let id = i64::from(draws.next() as u32 as i32);
                        if id != 0 && id != TOD_APPLICATION_ID {
                            break id;
                        }
                    };
                    let newer_by = i64::try_from(draws.within(1, 1000)).expect("at most 1,000");
                    Self {
                        one_byte,
                        zeros_len,
                        random,
                        cut_draw,
                        foreign_id,
                        newer_by,
                    }
                }
            }

            fn clock() -> HostClock {
                Arc::new(system_clock)
            }

            fn owner_dir(dir: &Path) {
                DirBuilder::new()
                    .mode(0o700)
                    .create(dir)
                    .expect("make an owner-only directory");
                fs::set_permissions(dir, Permissions::from_mode(0o700)).expect("set 0700");
            }

            fn owner_file(path: &Path, bytes: &[u8]) {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(path)
                    .expect("create an owner-only file");
                file.write_all(bytes).expect("write the fixture's bytes");
                file.set_permissions(Permissions::from_mode(0o600))
                    .expect("set 0600");
            }

            fn store_of(dir: &Path, bytes: &[u8]) {
                owner_dir(dir);
                owner_file(&dir.join(FILE_NAME), bytes);
            }

            fn edited_copy(base: &[u8], dir: &Path, sql: &str) {
                store_of(dir, base);
                let connection = Connection::open(dir.join(FILE_NAME)).expect("open the copy");
                connection.execute_batch(sql).expect("edit the copy");
            }

            type Snapshot = Vec<(PathBuf, u32, Option<Vec<u8>>)>;

            fn snapshot(root: &Path) -> Snapshot {
                let mut entries = Vec::new();
                let mut pending = vec![root.to_path_buf()];
                while let Some(dir) = pending.pop() {
                    for entry in fs::read_dir(&dir).expect("read a fixture directory") {
                        let path = entry.expect("read a directory entry").path();
                        let relative = path.strip_prefix(root).expect("under root").to_path_buf();
                        let found = fs::symlink_metadata(&path).expect("stat");
                        let (kind, mode) = (found.file_type(), found.permissions().mode() & 0o7777);
                        if kind.is_dir() {
                            pending.push(path);
                            entries.push((relative, mode, None));
                        } else {
                            assert!(
                                kind.is_file(),
                                "{relative:?} is a directory or a regular file"
                            );
                            entries.push((
                                relative,
                                mode,
                                Some(fs::read(&path).expect("read a file")),
                            ));
                        }
                    }
                }
                entries.sort();
                entries
            }

            struct Fixture {
                name: &'static str,
                open: OpenError,
                killed_create: bool,
            }

            fn fixture(name: &'static str, open: OpenError) -> Fixture {
                Fixture {
                    name,
                    open,
                    killed_create: false,
                }
            }

            fn absent_id() -> OpenError {
                OpenError::ApplicationId { found: 0 }
            }

            fn build(case: &Path, schedule: &Schedule, base: &[u8]) -> Vec<Fixture> {
                let at = |name: &str| case.join(name).join("store");
                let page = match u16::from_be_bytes([base[16], base[17]]) {
                    1 => 65_536,
                    size => usize::from(size),
                };
                let short_cut =
                    2 + usize::try_from(schedule.cut_draw % 22).expect("a cut fits usize");
                let long_cut = FIRST_CORRUPT_CUT
                    + usize::try_from(schedule.cut_draw % (page - FIRST_CORRUPT_CUT) as u64)
                        .expect("a cut fits usize");
                let mut fixtures = Vec::new();

                owner_dir(&case.join("missing"));
                fixtures.push(fixture("missing", OpenError::NotRegularFile));

                owner_dir(&case.join("directory"));
                owner_dir(&at("directory"));
                owner_dir(&at("directory").join(FILE_NAME));
                fixtures.push(fixture("directory", OpenError::NotRegularFile));

                for (name, bytes, reason) in [
                    ("empty", Vec::new(), absent_id()),
                    ("one_byte", vec![schedule.one_byte], absent_id()),
                    (
                        "zeros",
                        vec![0; schedule.zeros_len],
                        OpenError::Damaged {
                            code: NOT_A_DATABASE,
                        },
                    ),
                    (
                        "random",
                        schedule.random.clone(),
                        OpenError::Damaged {
                            code: NOT_A_DATABASE,
                        },
                    ),
                    (
                        "short_cut",
                        base[..short_cut].to_vec(),
                        OpenError::Damaged {
                            code: NOT_A_DATABASE,
                        },
                    ),
                    (
                        "long_cut",
                        base[..long_cut].to_vec(),
                        OpenError::Damaged { code: CORRUPT },
                    ),
                ] {
                    owner_dir(&case.join(name));
                    store_of(&at(name), &bytes);
                    fixtures.push(fixture(name, reason));
                }

                let other = case.join("other_application");
                owner_dir(&other);
                owner_dir(&at("other_application"));
                Connection::open(at("other_application").join(FILE_NAME))
                    .and_then(|connection| {
                        connection.execute_batch(
                            "CREATE TABLE note (id INTEGER PRIMARY KEY, text TEXT NOT NULL);
                             INSERT INTO note (text) VALUES ('kept');",
                        )?;
                        connection.close().map_err(|(_, error)| error)
                    })
                    .expect("make another application's database");
                fs::set_permissions(
                    at("other_application").join(FILE_NAME),
                    Permissions::from_mode(0o600),
                )
                .expect("set 0600");
                fixtures.push(fixture("other_application", absent_id()));

                for (name, sql, reason) in [
                    (
                        "foreign_id",
                        format!("PRAGMA application_id = {}", schedule.foreign_id),
                        OpenError::ApplicationId {
                            found: schedule.foreign_id,
                        },
                    ),
                    (
                        "no_layout",
                        "PRAGMA user_version = 0".to_owned(),
                        OpenError::NoLayout,
                    ),
                    (
                        "newer_layout",
                        format!("PRAGMA user_version = {}", 1 + schedule.newer_by),
                        OpenError::NewerLayout {
                            found: 1 + schedule.newer_by,
                            known: 1,
                        },
                    ),
                    (
                        "delete_journal",
                        "PRAGMA journal_mode = DELETE".to_owned(),
                        OpenError::JournalMode,
                    ),
                    (
                        "dropped_record",
                        "DROP TABLE record".to_owned(),
                        OpenError::Schema,
                    ),
                    (
                        "dropped_meta",
                        "DROP TABLE meta".to_owned(),
                        OpenError::Schema,
                    ),
                    (
                        "changed_index",
                        "DROP INDEX record_delivery;
                         CREATE INDEX record_delivery ON record (delivery);"
                            .to_owned(),
                        OpenError::Schema,
                    ),
                    ("analyzed", "ANALYZE".to_owned(), OpenError::Schema),
                    (
                        "meta_deleted",
                        "DELETE FROM meta".to_owned(),
                        OpenError::Meta,
                    ),
                    (
                        "meta_layout_2",
                        "UPDATE meta SET layout = 2".to_owned(),
                        OpenError::Meta,
                    ),
                ] {
                    owner_dir(&case.join(name));
                    edited_copy(base, &at(name), &sql);
                    fixtures.push(fixture(name, reason));
                }

                for (name, target, mode) in [
                    ("group_dir", at("group_dir"), 0o750),
                    ("group_file", at("group_file").join(FILE_NAME), 0o640),
                ] {
                    owner_dir(&case.join(name));
                    store_of(&at(name), base);
                    fs::set_permissions(target, Permissions::from_mode(mode))
                        .expect("add a group bit");
                    fixtures.push(fixture(name, OpenError::ModeBits));
                }

                owner_dir(&case.join("killed_empty_dir"));
                owner_dir(&at("killed_empty_dir"));
                owner_dir(&case.join("killed_empty_file"));
                store_of(&at("killed_empty_file"), &[]);
                owner_dir(&case.join("killed_no_table"));
                store_of(&at("killed_no_table"), &[]);
                Connection::open_with_flags(
                    at("killed_no_table").join(FILE_NAME),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
                )
                .and_then(|connection| {
                    connection.execute_batch("PRAGMA synchronous = FULL")?;
                    let mode = connection.query_one("PRAGMA journal_mode = WAL", [], |row| {
                        row.get::<_, String>(0)
                    })?;
                    assert_eq!(mode, "wal");
                    let objects: i64 = connection.query_one(
                        "SELECT count(*) FROM main.sqlite_schema",
                        [],
                        |row| row.get(0),
                    )?;
                    assert_eq!(objects, 0);
                    connection.close().map_err(|(_, error)| error)
                })
                .expect("leave a database with no table");
                let db =
                    fs::read(at("killed_no_table").join(FILE_NAME)).expect("read the WAL database");
                assert!(db.starts_with(b"SQLite format 3\0"));
                assert_eq!(db.get(18..20), Some(&[2, 2][..]), "WAL format on disk");
                for (name, open) in [
                    ("killed_empty_dir", OpenError::NotRegularFile),
                    ("killed_empty_file", absent_id()),
                    ("killed_no_table", absent_id()),
                ] {
                    fixtures.push(Fixture {
                        name,
                        open,
                        killed_create: true,
                    });
                }
                fixtures
            }

            fn lengths(entries: &Snapshot) -> Vec<(&Path, String, Option<usize>)> {
                entries
                    .iter()
                    .map(|(path, mode, bytes)| {
                        (
                            path.as_path(),
                            format!("{mode:o}"),
                            bytes.as_ref().map(Vec::len),
                        )
                    })
                    .collect()
            }

            fn assert_no_path(refusal: &OpenError, case: &Path, name: &str) {
                let case = case.to_str().expect("the case's path is UTF-8");
                for text in [refusal.to_string(), format!("{refusal:?}")] {
                    assert!(
                        !text.contains(case) && !text.contains(name),
                        "the refusal text names the case's directory: {text}"
                    );
                }
            }

            #[test]
            fn refuses_malformed() {
                let seed = seed();
                let schedule = Schedule::draw(seed);
                let name = format!("refuses-malformed-qz7wk-{seed}");
                let case = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(&name);
                if case.exists() {
                    fs::remove_dir_all(&case).expect("remove an earlier run's directory");
                }
                fs::create_dir_all(&case).expect("make the case's directory");
                fs::set_permissions(&case, Permissions::from_mode(0o700)).expect("set 0700");

                let base_dir = case.join("base");
                drop(SqliteStore::create(&base_dir, clock()).expect("create the base store"));
                let names: Vec<_> = fs::read_dir(&base_dir)
                    .expect("read the base store's directory")
                    .map(|entry| entry.expect("read an entry").file_name())
                    .collect();
                assert_eq!(names, [FILE_NAME], "the closed base store is one file");
                let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");

                for fixture in build(&case, &schedule, &base) {
                    let root = case.join(fixture.name);
                    let store = root.join("store");
                    let before = snapshot(&root);
                    let assert_unchanged = |operation: &str| {
                        let after = snapshot(&root);
                        assert!(
                            after == before,
                            "{operation} changed fixture {}: {:?} became {:?}",
                            fixture.name,
                            lengths(&before),
                            lengths(&after)
                        );
                    };
                    let refusal = SqliteStore::open(&store, clock()).expect_err(fixture.name);
                    assert_eq!(refusal, fixture.open, "open of fixture {}", fixture.name);
                    assert_no_path(&refusal, &case, &name);
                    assert_unchanged("open");
                    if fixture.killed_create {
                        let refusal = SqliteStore::create(&store, clock()).expect_err(fixture.name);
                        assert_eq!(
                            refusal,
                            OpenError::PathExists,
                            "create over fixture {}",
                            fixture.name
                        );
                        assert_no_path(&refusal, &case, &name);
                        assert_unchanged("create");
                    }
                }

                let control = case.join("control");
                owner_dir(&control);
                store_of(&control.join("store"), &base);
                let store = SqliteStore::open(&control.join("store"), clock())
                    .expect("a copy of the closed base store opens");
                store.now().expect("the control store answers its clock");
                drop(store);
                SqliteStore::open(&base_dir, clock()).expect("the closed base store opens");
                fs::remove_dir_all(&case).expect("remove the case's directory");
            }
        }
    }
}
