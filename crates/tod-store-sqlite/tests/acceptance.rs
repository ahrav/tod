#[path = "acceptance/engine_mutex.rs"]
mod engine_mutex;
#[path = "acceptance/harness.rs"]
mod harness;
mod level_1;
#[path = "acceptance/other_owner.rs"]
mod other_owner;
#[path = "acceptance/quarantine.rs"]
mod quarantine;
#[path = "acceptance/raise.rs"]
mod raise;
#[path = "acceptance/recovered.rs"]
mod recovered;
#[path = "acceptance/restart.rs"]
mod restart;
mod scratch;
#[path = "acceptance/steps.rs"]
mod steps;

mod acceptance {
    mod p1 {
        mod store_refuses_malformed_quarantines_writer {
            use std::fs::{self, Permissions};
            use std::os::unix::fs::PermissionsExt;
            use std::path::{Path, PathBuf};
            use std::sync::Arc;

            use rusqlite::Connection;
            use tod_store_sqlite::{FILE_NAME, HostClock, OpenError, SqliteStore, system_clock};

            use crate::harness::{Draws, owner_dir, owner_file, seed};
            use crate::scratch::Scratch;

            const TOD_APPLICATION_ID: i64 = 0x546F_6452;
            const NOT_A_DATABASE: i32 = 26;
            const CORRUPT: i32 = 11;
            const FIRST_CORRUPT_CUT: usize = 24;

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
                        format!("PRAGMA user_version = {}", 2 + schedule.newer_by),
                        OpenError::NewerLayout {
                            found: 2 + schedule.newer_by,
                            known: 2,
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
                        "meta_layout_3",
                        "UPDATE meta SET layout = 3".to_owned(),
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
                let mut scratch = Scratch::new(
                    Path::new(env!("CARGO_TARGET_TMPDIR")),
                    &format!("refuses-malformed-qz7wk-{seed}"),
                );
                let case = scratch.path().to_path_buf();
                let name = case
                    .file_name()
                    .expect("a case directory name")
                    .to_string_lossy()
                    .into_owned();

                let base_dir = scratch.store("base");
                drop(SqliteStore::create(&base_dir, clock()).expect("create the base store"));
                let names: Vec<_> = fs::read_dir(&base_dir)
                    .expect("read the base store's directory")
                    .map(|entry| entry.expect("read an entry").file_name())
                    .collect();
                assert_eq!(names, [FILE_NAME], "the closed base store is one file");
                let base = fs::read(base_dir.join(FILE_NAME)).expect("read the base store");

                let fixtures = build(&case, &schedule, &base);
                for fixture in &fixtures {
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
                // `build` and the control made each fixture directory and its `store` beneath it, with the store
                // file, a directory at the file's name in the fixture `directory`.
                let names = fixtures.iter().map(|fixture| fixture.name);
                for fixture in names.chain(["control"]) {
                    let root = scratch.made_dir(Scratch::CASE, fixture);
                    if fixture == "directory" {
                        let store = scratch.made_dir(root, "store");
                        scratch.made_dir(store, FILE_NAME);
                    } else {
                        scratch.store_in(root, "store");
                    }
                }
                scratch.remove();
            }

            #[test]
            fn quarantines_failed_writer() {
                crate::quarantine::case();
            }

            #[test]
            fn restart_cost_bounded() {
                crate::restart::case();
            }
        }

        mod step_commits_with_resume_state {
            #[test]
            fn kills_at_three_sites() {
                crate::steps::case();
            }
        }

        mod raise_at_open_is_whole_after_a_kill {
            #[test]
            fn kills_at_three_sites() {
                crate::raise::case();
            }
        }

        mod open_rests_on_a_killed_writer_s_log {
            #[test]
            fn kills_the_writer() {
                crate::recovered::case();
            }
        }

        mod open_admits_a_standing_file_by_its_owner {
            #[test]
            fn refuses_another_owner() {
                crate::other_owner::case();
            }
        }
    }

    mod children {
        use std::ffi::OsString;
        use std::fs;
        use std::os::unix::fs::symlink;
        use std::path::{Path, PathBuf};

        use tod_store_sqlite::{FILE_NAME, SqliteStore};

        use crate::harness::{Child, REFUSED, REFUSED_BY_CHECK, fixed, owner_dir, seed};
        use crate::scratch::Scratch;
        use crate::steps::files;

        #[test]
        fn refuse_a_case_directory_outside_the_scratch_root() {
            let seed = seed();
            let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
            let beside = root.parent().expect("the scratch root has a parent");
            let outside = Scratch::new(beside, &format!("outside-the-scratch-root-{seed}"));
            let case = Scratch::new(root, &format!("refuses-outside-{seed}"));
            let link = case.path().join("link");
            symlink(outside.path(), &link).expect("link to the directory beside the root");
            let children = [
                (crate::steps::TEST, "step 1 1", "site-1"),
                (crate::quarantine::TEST, "commit hook 0", "hook"),
                (crate::raise::TEST, "raise 1", "site-1"),
            ];
            let dirs = [
                (outside.path(), "a directory beside the root"),
                (link.as_path(), "a link beneath the root to that directory"),
                (root, "the root itself"),
            ];
            for (dir, name) in dirs {
                for (test, role, store) in children {
                    let site = format!("the child `{role}` under {name}");
                    Child::spawn(test, role, seed, dir).refused(&site, REFUSED);
                    assert!(
                        fs::symlink_metadata(root.join(store)).is_err(),
                        "{site} makes no store in the root"
                    );
                }
            }
            let entries = fs::read_dir(outside.path())
                .expect("read the directory beside the root")
                .count();
            assert_eq!(entries, 0, "no child writes beside the root");
            fs::remove_file(&link).expect("remove the link");
            case.remove();
            outside.remove();
        }

        /// A closed store that `SqliteStore::create` makes in `outside`, a directory beside the case directory, and
        /// its files' names and bytes.
        fn outside_store(outside: &mut Scratch) -> (PathBuf, Vec<(OsString, Vec<u8>)>) {
            let store = outside.store("store");
            drop(SqliteStore::create(&store, fixed(1)).expect("create the outside store"));
            let before = files(&store);
            (store, before)
        }

        /// The step child is started with an ordinary case directory under the root whose pass entry `site-1` is a
        /// link to a closed store outside the case directory. The child reports the refusal, ends with the test
        /// harness's failure status, and the outside store keeps its files and their bytes.
        #[test]
        fn refuse_a_link_at_the_pass_entry() {
            let seed = seed();
            let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
            let mut outside = Scratch::new(root, &format!("pass-entry-target-{seed}"));
            let (store, before) = outside_store(&mut outside);
            let case = Scratch::new(root, &format!("pass-entry-link-{seed}"));
            let link = case.path().join("site-1");
            symlink(&store, &link).expect("link the pass entry to a store outside");
            let site = "the step child under a link at site-1";
            Child::spawn(crate::steps::TEST, "step 1 1", seed, case.path()).refused(site, REFUSED);
            assert_eq!(
                files(&store),
                before,
                "{site} leaves the outside store's files and bytes"
            );
            fs::remove_file(&link).expect("remove the link");
            case.remove();
            outside.remove();
        }

        /// The step child is started with an ordinary case directory under the root whose pass directory `site-1`
        /// is a real directory holding `store.db` as a link to the file of a closed store outside the case
        /// directory. The pre-open check `plain_store_files` refuses the link ahead of the engine's no-follow open,
        /// and the child reports `REFUSED_BY_CHECK` and exits with the test harness's failure status. The outside
        /// store keeps its files and their bytes, and `site-1` holds the link alone.
        #[test]
        fn refuse_a_link_at_the_store_file() {
            let seed = seed();
            let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
            let mut outside = Scratch::new(root, &format!("store-file-target-{seed}"));
            let (store, before) = outside_store(&mut outside);
            let mut case = Scratch::new(root, &format!("store-file-link-{seed}"));
            let pass = case.made_dir(Scratch::CASE, "site-1");
            let pass = case.dir_path(pass);
            owner_dir(&pass);
            let link = pass.join(FILE_NAME);
            symlink(store.join(FILE_NAME), &link).expect("link the store file to a store outside");
            let site = "the step child under a link at site-1/store.db";
            Child::spawn(crate::steps::TEST, "step 1 1", seed, case.path())
                .refused(site, REFUSED_BY_CHECK);
            assert_eq!(
                files(&store),
                before,
                "{site} leaves the outside store's files and bytes"
            );
            let entries = fs::read_dir(&pass).expect("read site-1").count();
            assert_eq!(entries, 1, "{site} writes no file beside the link");
            fs::remove_file(&link).expect("remove the link");
            case.remove();
            outside.remove();
        }

        /// The step child is started with an ordinary case directory under the root whose pass directory `site-1`
        /// is a real directory holding `store.db` as a hard link to the file of a closed store outside the case
        /// directory. The child reports the refusal, ends with the test harness's failure status, the outside store
        /// keeps its files and their bytes, and `site-1` holds the link alone.
        #[test]
        fn refuse_a_hard_link_at_the_store_file() {
            let seed = seed();
            let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
            let mut outside = Scratch::new(root, &format!("store-file-hard-target-{seed}"));
            let (store, before) = outside_store(&mut outside);
            let mut case = Scratch::new(root, &format!("store-file-hard-link-{seed}"));
            let pass = case.made_dir(Scratch::CASE, "site-1");
            let pass = case.dir_path(pass);
            owner_dir(&pass);
            let link = pass.join(FILE_NAME);
            fs::hard_link(store.join(FILE_NAME), &link)
                .expect("hard-link the store file to a store outside");
            let site = "the step child under a hard link at site-1/store.db";
            Child::spawn(crate::steps::TEST, "step 1 1", seed, case.path())
                .refused(site, REFUSED_BY_CHECK);
            fs::remove_file(&link).expect("remove the hard link");
            assert_eq!(
                files(&store),
                before,
                "{site} leaves the outside store's files and bytes"
            );
            let entries = fs::read_dir(&pass).expect("read site-1").count();
            assert_eq!(entries, 0, "{site} writes no file beside the link");
            case.remove();
            outside.remove();
        }

        /// The commit child is started with the role `commit hook 0` and an ordinary case directory under the root
        /// whose store directory `hook` is a real directory holding `store.db` as a hard link to the file of a closed
        /// store outside the case directory. The child reports the refusal, ends with the test harness's failure
        /// status, the outside store keeps its files and their bytes, and `hook` holds the link alone.
        #[test]
        fn refuse_a_hard_link_at_the_commit_child_store_file() {
            let seed = seed();
            let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
            let mut outside = Scratch::new(root, &format!("commit-hard-target-{seed}"));
            let (store, before) = outside_store(&mut outside);
            let mut case = Scratch::new(root, &format!("commit-hard-link-{seed}"));
            let hook = case.made_dir(Scratch::CASE, "hook");
            let hook = case.dir_path(hook);
            owner_dir(&hook);
            let link = hook.join(FILE_NAME);
            fs::hard_link(store.join(FILE_NAME), &link)
                .expect("hard-link the store file to a store outside");
            let entries = fs::read_dir(&hook).expect("read hook").count();
            let site = "the commit child under a hard link at hook/store.db";
            Child::spawn(crate::quarantine::TEST, "commit hook 0", seed, case.path())
                .refused(site, REFUSED_BY_CHECK);
            let after = fs::read_dir(&hook).expect("read hook").count();
            fs::remove_file(&link).expect("remove the hard link");
            assert_eq!(
                files(&store),
                before,
                "{site} leaves the outside store's files and bytes"
            );
            assert_eq!(
                (entries, after),
                (1, 1),
                "{site} writes no file beside the link"
            );
            case.remove();
            outside.remove();
        }

        /// The step child is started with an ordinary case directory under the root whose pass directory `site-1`
        /// is a real directory holding `store.db` as a symbolic link to a missing name in a directory outside the
        /// case directory. The pre-open check `plain_store_files` refuses the link ahead of the engine's no-follow
        /// open, and the child reports `REFUSED_BY_CHECK` and exits with the test harness's failure status. The
        /// missing name stays absent, the outside directory stays empty, and `site-1` holds the link alone.
        #[test]
        fn refuse_a_dangling_link_at_the_store_file() {
            let seed = seed();
            let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
            let outside = Scratch::new(root, &format!("store-file-dangling-target-{seed}"));
            let target = outside.path().join(FILE_NAME);
            assert!(
                fs::symlink_metadata(&target).is_err(),
                "the link's target is absent before the child runs"
            );
            let mut case = Scratch::new(root, &format!("store-file-dangling-link-{seed}"));
            let pass = case.made_dir(Scratch::CASE, "site-1");
            let pass = case.dir_path(pass);
            owner_dir(&pass);
            let link = pass.join(FILE_NAME);
            symlink(&target, &link).expect("link the store file to a missing name");
            let site = "the step child under a dangling link at site-1/store.db";
            Child::spawn(crate::steps::TEST, "step 1 1", seed, case.path())
                .refused(site, REFUSED_BY_CHECK);
            assert!(
                fs::symlink_metadata(&target).is_err(),
                "{site} creates no file at the link's target"
            );
            let outside_entries = fs::read_dir(outside.path())
                .expect("read the outside directory")
                .count();
            assert_eq!(outside_entries, 0, "{site} writes nothing outside the case");
            let entries = fs::read_dir(&pass).expect("read site-1").count();
            assert_eq!(entries, 1, "{site} writes no file beside the link");
            fs::remove_file(&link).expect("remove the link");
            case.remove();
            outside.remove();
        }

        /// The step child is started with an ordinary case directory under the root whose pass directory `site-1`
        /// is a real directory holding `store.db` as a symbolic link to itself, which the engine cannot resolve.
        /// The child reports the refusal, ends with the test harness's failure status, and `site-1` holds the link
        /// alone.
        #[test]
        fn refuse_a_store_file_that_links_to_itself() {
            let seed = seed();
            let root = Path::new(env!("CARGO_TARGET_TMPDIR"));
            let mut case = Scratch::new(root, &format!("store-file-self-link-{seed}"));
            let pass = case.made_dir(Scratch::CASE, "site-1");
            let pass = case.dir_path(pass);
            owner_dir(&pass);
            let link = pass.join(FILE_NAME);
            symlink(FILE_NAME, &link).expect("link the store file to itself");
            let site = "the step child under a self-link at site-1/store.db";
            Child::spawn(crate::steps::TEST, "step 1 1", seed, case.path())
                .refused(site, REFUSED_BY_CHECK);
            let entries = fs::read_dir(&pass).expect("read site-1").count();
            assert_eq!(entries, 1, "{site} writes no file beside the link");
            fs::remove_file(&link).expect("remove the link");
            case.remove();
        }

        /// The step child's site wait is given one second while its child repeats an accepted reading line and
        /// reports no site. The wait ends by its timeout within twenty seconds, and its message names the site and
        /// the last line heard.
        #[test]
        fn end_a_site_wait_that_hears_no_site() {
            crate::steps::repeats();
        }
    }
}
