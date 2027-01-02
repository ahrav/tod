#[path = "support/kill.rs"]
mod kill;
#[path = "support/scratch.rs"]
mod scratch;

/// The plan, the model and the comparison the cases share.
mod shared {
    use std::collections::BTreeMap;
    use std::path::Path;

    use rusqlite::{Connection, OpenFlags};
    use tod_core::ports::intake::{Arrival, Intake};
    use tod_core::records::{
        CorrelationId, DeliveryKey, EventKind, Position, SourceId, SubjectId, TaskId, Timestamp,
    };
    use tod_intake_spool::IntakeSpool;

    use crate::kill::Draws;
    use crate::scratch::Scratch;

    pub const BASE_SHIFT: u32 = 20;

    /// A case's new directory under `CARGO_TARGET_TMPDIR`.
    pub fn case(name: &str) -> Scratch {
        Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name)
    }

    /// A creation time in milliseconds, between 2023 and 2026.
    pub fn now(draws: &mut Draws) -> u64 {
        draws.within(1_690_000_000_000, 1_790_000_000_000)
    }

    pub fn base(now: u64) -> u64 {
        now << BASE_SHIFT
    }

    pub fn at(value: u64) -> Position {
        Position::new(value).expect("a position above 0")
    }

    pub fn source(name: &str) -> SourceId {
        SourceId::new(name).expect("a valid source")
    }

    pub fn id(draws: &mut Draws) -> u128 {
        u128::from(draws.next()) << 64 | u128::from(draws.next())
    }

    pub fn bytes(draws: &mut Draws, len: usize) -> Vec<u8> {
        (0..len).map(|_| draws.next().to_le_bytes()[0]).collect()
    }

    /// An arrival under the key `key`, with 0 to 3 subjects, 0 to 64 payload bytes and, by draw, a correlation
    /// id and a task.
    pub fn arrival(draws: &mut Draws, key: &str) -> Arrival {
        let stamp = Timestamp::from_millis(draws.within(0, 1 << 47));
        let subjects = (0..draws.count(0, 3))
            .map(|_| SubjectId::mint(stamp, id(draws)).expect("a valid subject"))
            .collect();
        let len = draws.count(0, 64);
        let payload = bytes(draws, len);
        let kind = EventKind::new("failure-bundle").expect("a valid kind");
        let key = DeliveryKey::new(key).expect("a valid key");
        let mut arrival = Arrival::new(key, kind, subjects, payload);
        if draws.next().is_multiple_of(2) {
            arrival =
                arrival.with_correlation_id(CorrelationId::mint(stamp, id(draws)).expect("an id"));
        }
        if draws.next().is_multiple_of(2) {
            arrival = arrival.with_task(TaskId::mint(stamp, id(draws)).expect("an id"));
        }
        arrival
    }

    /// The case's own account of one source: its acknowledged position and every delivery above it.
    #[derive(Debug, Clone)]
    pub struct Book {
        pub acked: u64,
        pub deliveries: Vec<(u64, Arrival)>,
    }

    impl Book {
        pub fn new(base: u64) -> Self {
            Self {
                acked: base,
                deliveries: Vec::new(),
            }
        }

        pub fn last(&self) -> u64 {
            self.deliveries.last().map_or(self.acked, |(at, _)| *at)
        }

        /// Takes in an append and returns the position the spool gives it.
        pub fn append(&mut self, arrival: Arrival) -> u64 {
            let at = self.last() + 1;
            self.deliveries.push((at, arrival));
            at
        }

        pub fn ack(&mut self, through: u64) {
            self.acked = self.acked.max(through);
            self.deliveries.retain(|(at, _)| *at > through);
        }
    }

    pub type Model = BTreeMap<SourceId, Book>;

    /// A connection of the test's own on a spool's file.
    pub fn connection(dir: &Path) -> Connection {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let connection =
            Connection::open_with_flags(dir.join("spool.db"), flags).expect("open the spool file");
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .expect("set the busy timeout");
        connection
    }

    pub fn rows(dir: &Path, source: &SourceId) -> i64 {
        connection(dir)
            .query_row(
                "SELECT count(*) FROM delivery WHERE source = ?1",
                [source.as_str().as_bytes()],
                |row| row.get(0),
            )
            .expect("count the delivery rows")
    }

    /// `compare` requires that the spool equals the model for each source: by `acked`, by `last`, by a full
    /// read and by the count of its delivery rows, the last through a connection of the test's own.
    pub fn compare(spool: &IntakeSpool, dir: &Path, model: &Model, site: &str) {
        for (source, book) in model {
            assert_eq!(spool.acked(source), Ok(at(book.acked)), "acked at {site}");
            assert_eq!(spool.last(source), Ok(at(book.last())), "last at {site}");
            let batch = spool
                .read(source, Position::START, usize::MAX)
                .expect("a full read answers");
            let expected: Vec<Arrival> = book.deliveries.iter().map(|(_, a)| a.clone()).collect();
            assert_eq!(batch.arrivals(), expected, "a full read at {site}");
            assert_eq!(
                batch.position(),
                at(book.last()),
                "a full read's position at {site}"
            );
            let mut after = book.acked;
            for (position, arrival) in &book.deliveries {
                let one = spool
                    .read(source, at(after), 1)
                    .expect("a read of one answers");
                assert_eq!(
                    (one.arrivals(), one.position()),
                    (std::slice::from_ref(arrival), at(*position)),
                    "each delivery stands at its position at {site}"
                );
                after = *position;
            }
            let count = i64::try_from(book.deliveries.len()).expect("a count fits i64");
            assert_eq!(rows(dir, source), count, "the delivery rows at {site}");
        }
    }
}

mod acceptance {
    mod p2 {
        use std::ffi::{OsStr, OsString};
        use std::fs;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        use std::path::{Path, PathBuf};

        use rusqlite::config::DbConfig;
        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::intake::{Arrival, Intake};
        use tod_core::records::{Position, SubjectId, Timestamp};
        use tod_intake_spool::{FILE_NAME, IntakeSpool, OpenError};

        use crate::kill::{self, Child, Draws, Tally};
        use crate::scratch::Scratch;
        use crate::shared::{self, Book, Model, at, base, compare, source};

        fn snapshot(dir: &Path) -> (u32, Vec<(OsString, u32, Vec<u8>)>) {
            let mode = fs::metadata(dir)
                .expect("read the directory")
                .permissions()
                .mode();
            let mut entries: Vec<_> = fs::read_dir(dir)
                .expect("list the directory")
                .map(|entry| {
                    let entry = entry.expect("read an entry");
                    let mode = entry
                        .metadata()
                        .expect("read an entry's mode")
                        .permissions()
                        .mode();
                    let name = entry.file_name();
                    let bytes = fs::read(entry.path()).expect("read an entry's bytes");
                    (name, mode, bytes)
                })
                .collect();
            entries.sort();
            (mode, entries)
        }

        fn set_number(dir: &Path, pragma: &str, value: i64) {
            shared::connection(dir)
                .execute_batch(&format!("PRAGMA {pragma} = {value}"))
                .expect("set the header field");
        }

        /// A spool made by `create` and closed.
        fn made(case: &mut Scratch, name: &str, now: u64) -> PathBuf {
            let dir = case.spool(name);
            drop(IntakeSpool::create(&dir, Timestamp::from_millis(now)).expect("create"));
            dir
        }

        /// An owner-only directory with the spool's names recorded in it.
        fn owner_dir(case: &mut Scratch, name: &str) -> PathBuf {
            let dir = case.spool(name);
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .expect("make a directory");
            dir
        }

        fn owner_file(case: &mut Scratch, dir: &Path, bytes: &[u8]) {
            let path = case.file(dir.join(FILE_NAME));
            fs::write(&path, bytes).expect("write the file");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("set 0600");
        }

        /// A refused call must preserve the base row and every source and delivery row.
        fn tables(dir: &Path) -> Vec<(&'static str, Vec<Vec<rusqlite::types::Value>>)> {
            let connection = shared::connection(dir);
            [
                ("base", "SELECT * FROM base ORDER BY id"),
                ("source", "SELECT * FROM source ORDER BY name"),
                (
                    "delivery",
                    "SELECT * FROM delivery ORDER BY source, position",
                ),
            ]
            .into_iter()
            .map(|(table, sql)| {
                let mut statement = connection.prepare(sql).expect("prepare a table's read");
                let width = statement.column_count();
                let rows = statement
                    .query_map([], |row| (0..width).map(|at| row.get(at)).collect())
                    .expect("read a table")
                    .collect::<Result<Vec<_>, _>>()
                    .expect("read a table's rows");
                (table, rows)
            })
            .collect()
        }

        fn log_len(dir: &Path) -> u64 {
            fs::metadata(dir.join(format!("{FILE_NAME}-wal"))).map_or(0, |found| found.len())
        }

        #[test]
        fn spool_refuses_what_is_not_its_own() {
            let mut draws = Draws::new(kill::seed());
            let now = shared::now(&mut draws);
            let foreign = i64::from(u32::try_from(draws.within(1, 0x546F_6448)).expect("fits"));
            let hot = 0x546F_6452;
            let bits = [0o040, 0o020, 0o010, 0o004, 0o002, 0o001];
            let noise = shared::bytes(&mut draws, 4096);
            let arrival = shared::arrival(&mut draws, "control");
            let mut case = shared::case("spool-refuses");
            let foreign_dir = made(&mut case, "foreign", now);
            set_number(&foreign_dir, "application_id", foreign);
            let hot_dir = made(&mut case, "hot-log", now);
            let writer = shared::connection(&hot_dir);
            writer
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("keep the log at close");
            writer
                .execute_batch(&format!("PRAGMA application_id = {hot}"))
                .expect("write a frame to the log");
            drop(writer);
            assert!(log_len(&hot_dir) > 0, "the fixture's log holds frames");
            let newer_dir = made(&mut case, "newer", now);
            set_number(&newer_dir, "user_version", 2);
            let older_dir = made(&mut case, "older", now);
            set_number(&older_dir, "user_version", 0);
            let baseless = made(&mut case, "baseless", now);
            shared::connection(&baseless)
                .execute_batch("DELETE FROM base")
                .expect("delete the base row");
            let mut moded = Vec::new();
            for bit in bits {
                let dir_mode = made(&mut case, &format!("dir-mode-{bit:o}"), now);
                fs::set_permissions(&dir_mode, fs::Permissions::from_mode(0o700 | bit))
                    .expect("loosen the directory");
                let file_mode = made(&mut case, &format!("file-mode-{bit:o}"), now);
                fs::set_permissions(
                    file_mode.join(FILE_NAME),
                    fs::Permissions::from_mode(0o600 | bit),
                )
                .expect("loosen the file");
                moded.extend([dir_mode, file_mode]);
            }
            let negative = made(&mut case, "negative-id", now);
            set_number(&negative, "application_id", -1);
            let base_one = made(&mut case, "base-one", now);
            shared::connection(&base_one)
                .execute_batch("UPDATE base SET position = 1")
                .expect("write a base create cannot write");
            let base_odd = made(&mut case, "base-odd", now);
            shared::connection(&base_odd)
                .execute_batch("UPDATE base SET position = position + 1")
                .expect("write a base with a low bit set");
            let both = made(&mut case, "foreign-both", now);
            set_number(&both, "application_id", foreign);
            set_number(&both, "user_version", 2);
            let empty_log = made(&mut case, "empty-log", now);
            set_number(&empty_log, "application_id", foreign);
            let reader = shared::connection(&empty_log);
            reader
                .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
                .expect("keep the log at close");
            reader
                .query_row("SELECT count(*) FROM base", [], |row| row.get::<_, i64>(0))
                .expect("read");
            drop(reader);
            assert!(
                log_len(&empty_log) == 0 && empty_log.join("spool.db-shm").exists(),
                "the fixture holds an empty log and its index"
            );
            let wal_beside_empty = owner_dir(&mut case, "wal-beside-empty");
            owner_file(&mut case, &wal_beside_empty, &[]);
            fs::write(wal_beside_empty.join("spool.db-wal"), &noise).expect("write a log");
            let one = owner_dir(&mut case, "one-byte");
            owner_file(&mut case, &one, &[1]);
            fs::write(one.join("spool.db-wal"), b"fixture").expect("write fixture bytes");
            let journal = owner_dir(&mut case, "hot-journal");
            let rollback = owner_dir(&mut case, "rollback-writer");
            let writer = rusqlite::Connection::open(rollback.join(FILE_NAME)).expect("create");
            writer
                .execute_batch("CREATE TABLE t (v BLOB); INSERT INTO t VALUES (zeroblob(9000));")
                .expect("write a rollback-mode file");
            writer
                .execute_batch("BEGIN IMMEDIATE; UPDATE t SET v = zeroblob(9001);")
                .expect("open a write that journals its pages");
            for suffix in ["", "-journal"] {
                let name = format!("{FILE_NAME}{suffix}");
                fs::copy(rollback.join(&name), journal.join(&name)).expect("copy");
                fs::set_permissions(journal.join(&name), fs::Permissions::from_mode(0o600))
                    .expect("set 0600");
            }
            drop(writer);
            let file_link = owner_dir(&mut case, "file-link");
            let unnamed: OsString = OsStr::from_bytes(b"foreign-\xff").to_owned();
            let odd = case.dir(case.path().join(&unnamed));
            case.file(odd.join("spool.lock"));
            case.database(odd.join(FILE_NAME));
            drop(IntakeSpool::create(&odd, Timestamp::from_millis(now)).expect("create"));
            set_number(&odd, "application_id", foreign);
            let empty = owner_dir(&mut case, "empty");
            let zero = owner_dir(&mut case, "zero-bytes");
            owner_file(&mut case, &zero, &[]);
            let random = owner_dir(&mut case, "no-database");
            owner_file(&mut case, &random, &noise);
            let absent = case.path().join("absent");
            let control = made(&mut case, "control", now);
            let link = case.file(case.path().join("link"));
            std::os::unix::fs::symlink(&control, &link).expect("link to the control spool");
            std::os::unix::fs::symlink(control.join(FILE_NAME), file_link.join(FILE_NAME))
                .expect("link to the control spool's file");
            let general = OpenError::Failed { step: "", code: 0 };
            let mut cases = vec![
                (&foreign_dir, OpenError::ApplicationId { found: foreign }),
                (&hot_dir, OpenError::ApplicationId { found: hot }),
                (&negative, OpenError::ApplicationId { found: -1 }),
                (&empty_log, OpenError::ApplicationId { found: foreign }),
                (&odd, OpenError::ApplicationId { found: foreign }),
                (&newer_dir, OpenError::Layout { found: 2, known: 1 }),
                (&older_dir, OpenError::Layout { found: 0, known: 1 }),
                (&baseless, general.clone()),
                (&base_one, general.clone()),
                (&base_odd, general.clone()),
                (&both, OpenError::ApplicationId { found: foreign }),
                (&journal, general.clone()),
                (&empty, OpenError::NoSpoolFile),
                (&file_link, OpenError::NoSpoolFile),
                (&zero, OpenError::ApplicationId { found: 0 }),
                (&wal_beside_empty, OpenError::ApplicationId { found: 0 }),
                (&one, OpenError::ApplicationId { found: 0 }),
                (&random, general),
            ];
            cases.extend(moded.iter().map(|dir| (dir, OpenError::ModeBits)));
            let hidden = case
                .path()
                .file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            for (dir, expected) in cases {
                let before = snapshot(dir);
                let refused = IntakeSpool::open(dir).expect_err("open refuses the file");
                match expected {
                    OpenError::Failed { .. } => assert!(
                        matches!(refused, OpenError::Failed { .. }),
                        "open refuses by the general reason: {refused:?}"
                    ),
                    expected => assert_eq!(refused, expected, "open refuses by its reason"),
                }
                for text in [refused.to_string(), format!("{refused:?}")] {
                    assert!(
                        !text.contains(&hidden) && !text.contains('/'),
                        "no path in {text}"
                    );
                }
                assert_eq!(
                    snapshot(dir),
                    before,
                    "the refusal leaves the directory as it was"
                );
            }
            let mut through_link = link.clone().into_os_string();
            through_link.push("/");
            for path in [
                link.as_os_str(),
                through_link.as_os_str(),
                absent.as_os_str(),
            ] {
                let refused = IntakeSpool::open(Path::new(path)).expect_err("refused");
                assert_eq!(
                    refused,
                    OpenError::NoSpoolFile,
                    "no spool directory stands there"
                );
            }
            assert!(
                fs::symlink_metadata(&absent).is_err(),
                "open creates nothing"
            );
            let spool = IntakeSpool::open(&control).expect("the spool opens");
            let name = source("control");
            let position = spool.append(&name, &arrival).expect("append");
            assert_eq!(
                position,
                at(base(now) + 1),
                "the control takes its first position"
            );
            let batch = spool.read(&name, Position::START, 2).expect("read");
            assert_eq!(batch.arrivals(), [arrival], "the control reads back");
            drop(spool);
            case.remove();
        }

        /// The plan of a kill case: the creation time, the arrivals and one drawn index.
        struct Plan {
            now: u64,
            arrivals: Vec<Arrival>,
            drawn: usize,
        }

        fn plan(low: usize, high: usize) -> Plan {
            let mut draws = Draws::new(kill::seed());
            let now = shared::now(&mut draws);
            let count = draws.count(low, high);
            let arrivals = (0..count)
                .map(|k| shared::arrival(&mut draws, &format!("bundle-{k}")))
                .collect();
            let drawn = draws.count(0, count - 1);
            Plan {
                now,
                arrivals,
                drawn,
            }
        }

        /// A child's role names its call: `append <index>`, `produce <index>` or `ack <through>`. The child opens the spool, makes
        /// the call, reports the call's answer and blocks there, at the call's return.
        fn child(role: &str, plan: &Plan) -> ! {
            let spool = IntakeSpool::open(&kill::dir()).expect("the child opens the spool");
            let name = source("producer");
            match role.split_once(' ') {
                Some((verb @ ("append" | "produce"), index)) => {
                    let arrival = &plan.arrivals[index.parse::<usize>().expect("an index")];
                    let mut answer = None;
                    if verb == "produce" {
                        // A producer reports before its append, and appends again while the parent's lock
                        // outlasts the busy timeout: a busy start writes nothing.
                        kill::report("ready");
                        let end = std::time::Instant::now() + kill::DEADLINE;
                        while std::time::Instant::now() < end {
                            match spool.append(&name, arrival) {
                                Err(error) if error.kind() == PortErrorKind::Unavailable => {}
                                other => {
                                    answer = Some(other);
                                    break;
                                }
                            }
                        }
                    }
                    let answer = answer.unwrap_or_else(|| spool.append(&name, arrival));
                    let position = answer.expect("append");
                    kill::report(&format!("returned {}", position.get()));
                }
                Some(("ack", through)) => {
                    spool
                        .ack(&name, at(through.parse().expect("a position")))
                        .expect("ack");
                    kill::report("returned");
                }
                _ => panic!("an unknown role {role}"),
            }
            kill::block()
        }

        #[test]
        fn append_is_durable_before_it_returns() {
            const TEST: &str = "acceptance::p2::append_is_durable_before_it_returns";
            let plan = plan(4, 8);
            if let Some(role) = kill::role() {
                child(&role, &plan);
            }
            let mut case = shared::case("append-durable");
            let dir = case.spool("spool");
            drop(IntakeSpool::create(&dir, Timestamp::from_millis(plan.now)).expect("create"));
            let name = source("producer");
            let mut model = Model::new();
            model.insert(name.clone(), Book::new(base(plan.now)));
            // The keeper defers the last-connection checkpoint, so the children append to a log with several
            // commits. The keeper closes while the last child holds its connection, and the reopen after the
            // last kill rebuilds the index from that log.
            let mut keeper = Some(IntakeSpool::open(&dir).expect("open the keeper"));
            keeper
                .as_ref()
                .expect("the keeper")
                .read(&name, Position::START, 1)
                .expect("the keeper reads");
            let mut appends: Vec<usize> = (0..plan.arrivals.len()).collect();
            appends.push(plan.drawn);
            let mut tally = Tally {
                planned: appends.len(),
                ..Tally::default()
            };
            for (k, index) in appends.into_iter().enumerate() {
                let child = Child::spawn(TEST, &format!("append {index}"), kill::seed(), &dir);
                let line = child.line("the append's return");
                tally.reached += 1;
                if tally.reached == tally.planned {
                    drop(keeper.take());
                }
                child.kill("the append's return");
                tally.killed += 1;
                let book = model.get_mut(&name).expect("the source's book");
                let expected = book.append(plan.arrivals[index].clone());
                assert_eq!(
                    expected,
                    base(plan.now) + 1 + k as u64,
                    "the k-th append takes B + k"
                );
                assert_eq!(
                    line,
                    format!("returned {expected}"),
                    "the child reported its position"
                );
                let spool = IntakeSpool::open(&dir).expect("reopen after the kill");
                compare(&spool, &dir, &model, "the append's return");
                tally.checked += 1;
            }
            let spool = IntakeSpool::open(&dir).expect("open");
            let first = base(plan.now) + 1 + plan.drawn as u64;
            let retry = base(plan.now) + 1 + plan.arrivals.len() as u64;
            let at_first = spool.read(&name, at(first - 1), 1).expect("read the first");
            let at_retry = spool.read(&name, at(retry - 1), 1).expect("read the retry");
            assert_eq!(
                (
                    at_first.arrivals(),
                    at_first.position(),
                    at_retry.position()
                ),
                (at_retry.arrivals(), at(first), at(retry)),
                "the retry is a second delivery of the same arrival at a later position"
            );
            drop(spool);
            tally.close();
            case.remove();
        }

        #[test]
        fn an_open_behind_a_killed_append_leaves_its_commit_in_the_image() {
            const TEST: &str =
                "acceptance::p2::an_open_behind_a_killed_append_leaves_its_commit_in_the_image";
            let plan = plan(1, 4);
            if let Some(role) = kill::role() {
                child(&role, &plan);
            }
            let mut case = shared::case("killed-append-image");
            let dir = made(&mut case, "spool", plan.now);
            let entry = dir.join(format!("{FILE_NAME}-wal"));
            let length = || match fs::symlink_metadata(&entry) {
                Ok(found) => found.len(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
                Err(error) => panic!("read the log's length: {error}"),
            };
            let saved = length();
            assert_eq!(saved, 0, "a clean close removes the log");
            assert!(
                fs::symlink_metadata(&entry)
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
                "no entry stands at the log's name ahead of the child"
            );
            let mut tally = Tally {
                planned: 1,
                ..Tally::default()
            };
            let role = format!("append {}", plan.drawn);
            let child = Child::spawn(TEST, &role, kill::seed(), &dir);
            let line = child.line("the append's return");
            tally.reached += 1;
            child.kill("the append's return");
            tally.killed += 1;
            let position = base(plan.now) + 1;
            assert_eq!(
                line,
                format!("returned {position}"),
                "the child reported its position"
            );
            assert!(
                length() > saved,
                "the killed child's commit stands in the log"
            );
            let spool = IntakeSpool::open(&dir).expect("open behind the kill");
            let image = case.image(&dir, saved, "image");
            let imaged = IntakeSpool::open(&image).expect("the image opens");
            let name = source("producer");
            let batch = imaged
                .read(&name, Position::START, 2)
                .expect("read the image");
            assert_eq!(
                (imaged.last(&name), batch.arrivals()),
                (
                    Ok(at(position)),
                    std::slice::from_ref(&plan.arrivals[plan.drawn])
                ),
                "the image holds the killed child's delivery"
            );
            drop(imaged);
            let log = fs::symlink_metadata(dir.join(format!("{FILE_NAME}-wal")));
            assert_eq!(
                log.expect("the log stands").len(),
                0,
                "the open emptied the log"
            );
            tally.checked += 1;
            drop(spool);
            tally.close();
            case.remove();
        }

        /// `through` values: 2 to 4 of the deliveries' offsets, rising, each above the one before.
        fn throughs(draws: &mut Draws, deliveries: usize) -> Vec<u64> {
            let count = draws.count(2, 4.min(deliveries));
            let mut offsets: Vec<u64> = (1..=deliveries as u64).collect();
            while offsets.len() > count {
                offsets.remove(draws.count(0, offsets.len() - 1));
            }
            offsets
        }

        #[test]
        fn ack_is_old_or_new_and_releases_nothing_early() {
            const TEST: &str = "acceptance::p2::ack_is_old_or_new_and_releases_nothing_early";
            let plan = plan(4, 8);
            if let Some(role) = kill::role() {
                child(&role, &plan);
            }
            let mut draws = Draws::new(kill::seed() ^ 0x5eed_ac4e);
            let offsets = throughs(&mut draws, plan.arrivals.len());
            let later: Vec<Arrival> = (0..offsets.len())
                .map(|k| shared::arrival(&mut draws, &format!("later-{k}")))
                .collect();
            let mut case = shared::case("ack-old-or-new");
            let dir = case.spool("spool");
            let spool =
                IntakeSpool::create(&dir, Timestamp::from_millis(plan.now)).expect("create");
            let name = source("producer");
            let mut book = Book::new(base(plan.now));
            for arrival in &plan.arrivals {
                let position = spool.append(&name, arrival).expect("append");
                assert_eq!(
                    position,
                    at(book.append(arrival.clone())),
                    "the append's position"
                );
            }
            drop(spool);
            let mut tally = Tally {
                planned: offsets.len(),
                ..Tally::default()
            };
            for (offset, arrival) in offsets.into_iter().zip(later) {
                let through = base(plan.now) + offset;
                assert!(
                    through > book.acked && through <= book.last(),
                    "each ack moves forward"
                );
                let child = Child::spawn(TEST, &format!("ack {through}"), kill::seed(), &dir);
                assert_eq!(
                    child.line("the ack's return"),
                    "returned",
                    "the child acknowledged"
                );
                tally.reached += 1;
                child.kill("the ack's return");
                tally.killed += 1;
                book.ack(through);
                let spool = IntakeSpool::open(&dir).expect("reopen after the kill");
                assert_eq!(spool.acked(&name), Ok(at(through)), "acked equals through");
                let below: i64 = shared::connection(&dir)
                    .query_row(
                        "SELECT count(*) FROM delivery WHERE source = ?1 AND position <= ?2",
                        rusqlite::params![
                            name.as_str().as_bytes(),
                            i64::try_from(through).expect("fits")
                        ],
                        |row| row.get(0),
                    )
                    .expect("count the rows at or below");
                assert_eq!(below, 0, "no row stands at or below the acknowledgement");
                let model = Model::from([(name.clone(), book.clone())]);
                compare(&spool, &dir, &model, "the ack's return");
                let position = spool
                    .append(&name, &arrival)
                    .expect("a producer's append returns");
                assert_eq!(
                    position,
                    at(book.append(arrival)),
                    "the append takes the next position"
                );
                compare(
                    &spool,
                    &dir,
                    &Model::from([(name.clone(), book.clone())]),
                    "the append",
                );
                tally.checked += 1;
            }
            tally.close();
            case.remove();
        }

        #[test]
        fn a_repeated_key_is_a_second_delivery() {
            let mut draws = Draws::new(kill::seed());
            let now = shared::now(&mut draws);
            let first = shared::arrival(&mut draws, "repeated");
            let other_bytes = shared::arrival(&mut draws, "repeated");
            let stamp = Timestamp::from_millis(draws.within(0, 1 << 47));
            let mut subjects: Vec<SubjectId> = (0..draws.count(2, 5))
                .map(|_| SubjectId::mint(stamp, shared::id(&mut draws)).expect("a subject"))
                .collect();
            subjects.sort_unstable_by(|a, b| b.cmp(a));
            let repeats = vec![subjects[1], subjects[1], subjects[0], subjects[1]];
            let repeated_subjects = Arrival::new(
                first.key().clone(),
                first.kind().clone(),
                repeats,
                Vec::new(),
            );
            let descending = Arrival::new(
                first.key().clone(),
                first.kind().clone(),
                subjects,
                shared::bytes(&mut draws, 8),
            );
            let mut case = shared::case("repeated-key");
            let dir = case.spool("spool");
            let spool = IntakeSpool::create(&dir, Timestamp::from_millis(now)).expect("create");
            let name = source("producer");
            let mut book = Book::new(base(now));
            let append = |arrival: &Arrival, book: &mut Book| {
                let position = spool.append(&name, arrival).expect("append");
                assert_eq!(
                    position,
                    at(book.append(arrival.clone())),
                    "a position of its own"
                );
                position
            };
            let p1 = append(&first, &mut book);
            let p2 = append(&other_bytes, &mut book);
            let one = spool.read(&name, Position::START, 8).expect("read");
            assert_eq!(
                one.arrivals(),
                [first.clone(), other_bytes.clone()],
                "a repeat inside one read"
            );
            let p3 = append(&first, &mut book);
            assert!(p1 < p2 && p2 < p3, "each repeat takes a later position");
            let across = spool.read(&name, p2, 8).expect("read");
            assert_eq!(
                across.arrivals(),
                std::slice::from_ref(&first),
                "the same bytes again, across reads"
            );
            spool.ack(&name, p3).expect("ack");
            book.ack(p3.get());
            append(&first, &mut book);
            append(&descending, &mut book);
            append(&repeated_subjects, &mut book);
            let after = spool.read(&name, Position::START, 8).expect("read");
            assert_eq!(
                after.arrivals(),
                [first, descending, repeated_subjects],
                "a repeat after an acknowledgement; subjects in their order, repeats kept"
            );
            compare(
                &spool,
                &dir,
                &Model::from([(name.clone(), book)]),
                "the repeats",
            );
            drop(spool);
            case.remove();
        }

        #[test]
        fn positions_rise_across_prune_and_reopen() {
            let mut draws = Draws::new(kill::seed());
            let now = shared::now(&mut draws);
            let count = draws.count(2, 6);
            let arrivals: Vec<Arrival> = (0..count + 4)
                .map(|k| shared::arrival(&mut draws, &format!("bundle-{k}")))
                .collect();
            let mut case = shared::case("positions-rise");
            let dir = case.spool("spool");
            let spool = IntakeSpool::create(&dir, Timestamp::from_millis(now)).expect("create");
            let (name, idle) = (source("producer"), source("idle"));
            for (k, arrival) in arrivals[..count].iter().enumerate() {
                let position = spool.append(&name, arrival).expect("append");
                assert_eq!(
                    position,
                    at(base(now) + 1 + k as u64),
                    "the k-th append takes B + k"
                );
            }
            let last = spool.last(&name).expect("last");
            spool.ack(&name, last).expect("ack everything");
            drop(spool);
            let spool = IntakeSpool::open(&dir).expect("reopen");
            assert_eq!(
                spool.acked(&name),
                Ok(last),
                "the reopened ack stands at last"
            );
            assert_eq!(
                shared::rows(&dir, &name),
                0,
                "the ack removed every delivery row of the source"
            );
            let empty = spool
                .read(&name, last, 8)
                .expect("read after the last position");
            assert!(empty.arrivals().is_empty(), "the pruned source reads empty");
            assert_eq!(empty.position(), last, "an empty read keeps its position");
            let next = spool.append(&name, &arrivals[count]).expect("append");
            assert_eq!(
                next,
                at(last.get() + 1),
                "the next append takes a later position"
            );
            let fresh = spool
                .read(&idle, Position::START, 8)
                .expect("read a source with no append");
            assert!(
                fresh.arrivals().is_empty(),
                "a source with no append reads empty"
            );
            assert_eq!(
                fresh.position(),
                at(base(now)),
                "a source with no append reads at B"
            );
            assert_eq!(
                (spool.acked(&idle), spool.last(&idle)),
                (Ok(at(base(now))), Ok(at(base(now))))
            );
            drop(spool);

            let (first_dir, second_dir) = (case.spool("first"), case.spool("second"));
            let first =
                IntakeSpool::create(&first_dir, Timestamp::from_millis(now)).expect("create");
            first.append(&name, &arrivals[count + 1]).expect("append");
            let cursor = first.append(&name, &arrivals[count + 2]).expect("append");
            drop(first);
            let second =
                IntakeSpool::create(&second_dir, Timestamp::from_millis(now + 1)).expect("create");
            let later = &arrivals[count + 1..];
            for arrival in later {
                second.append(&name, arrival).expect("append");
            }
            let batch = second
                .read(&name, cursor, 8)
                .expect("read after the earlier cursor");
            assert_eq!(
                batch.arrivals(),
                later,
                "a later spool's deliveries all read after the cursor"
            );
            drop(second);
            case.remove();
        }

        #[test]
        fn producers_in_several_processes_lose_nothing() {
            const TEST: &str = "acceptance::p2::producers_in_several_processes_lose_nothing";
            let plan = plan(2, 4);
            if let Some(role) = kill::role() {
                child(&role, &plan);
            }
            let mut case = shared::case("several-producers");
            let dir = case.spool("spool");
            let keeper =
                IntakeSpool::create(&dir, Timestamp::from_millis(plan.now)).expect("create");
            let lock = shared::connection(&dir);
            lock.execute_batch("BEGIN IMMEDIATE")
                .expect("hold the write lock");
            let children: Vec<Child> = (0..plan.arrivals.len())
                .map(|index| Child::spawn(TEST, &format!("produce {index}"), kill::seed(), &dir))
                .collect();
            for child in &children {
                assert_eq!(
                    child.line("the append's start"),
                    "ready",
                    "each producer is about to append"
                );
            }
            lock.execute_batch("COMMIT")
                .expect("release the write lock");
            let mut taken: Vec<(u64, Arrival)> = children
                .iter()
                .enumerate()
                .map(|(index, child)| {
                    let line = child.line("the append's return");
                    let position = line.strip_prefix("returned ").expect("a position");
                    (
                        position.parse().expect("a number"),
                        plan.arrivals[index].clone(),
                    )
                })
                .collect();
            for child in children {
                child.finish("the producer's end");
            }
            taken.sort_by_key(|(position, _)| *position);
            let positions: Vec<u64> = taken.iter().map(|(position, _)| *position).collect();
            let first = base(plan.now) + 1;
            let expected: Vec<u64> = (first..first + plan.arrivals.len() as u64).collect();
            assert_eq!(
                positions, expected,
                "the positions are B + 1 to B + n, each once"
            );
            let name = source("producer");
            let mut book = Book::new(base(plan.now));
            book.deliveries = taken;
            drop((lock, keeper));
            let spool = IntakeSpool::open(&dir).expect("open");
            compare(
                &spool,
                &dir,
                &Model::from([(name, book)]),
                "the producers' end",
            );
            drop(spool);
            case.remove();
        }

        type Call<'a> = dyn Fn() -> Result<(), PortError> + 'a;

        #[test]
        fn refusals_change_nothing() {
            const SUBJECTS: usize = 65_280;
            let mut draws = Draws::new(kill::seed());
            let now = shared::now(&mut draws);
            let arrivals: Vec<Arrival> = (0..draws.count(1, 4))
                .map(|k| shared::arrival(&mut draws, &format!("bundle-{k}")))
                .collect();
            let template = shared::arrival(&mut draws, "bounds");
            let stamp = Timestamp::from_millis(draws.within(0, 1 << 47));
            let subjects: Vec<SubjectId> = (0..=SUBJECTS)
                .map(|_| SubjectId::mint(stamp, shared::id(&mut draws)).expect("a subject"))
                .collect();
            let payload = shared::bytes(&mut draws, tod_core::records::MAX_BODY_LEN + 1);
            let shaped = |subjects: &[SubjectId], payload: &[u8]| {
                Arrival::new(
                    template.key().clone(),
                    template.kind().clone(),
                    subjects.to_vec(),
                    payload.to_vec(),
                )
            };
            let mut case = shared::case("refusals");
            let dir = case.spool("spool");
            let spool = IntakeSpool::create(&dir, Timestamp::from_millis(now)).expect("create");
            let name = source("producer");
            let mut book = Book::new(base(now));
            for arrival in &arrivals {
                assert_eq!(
                    spool.append(&name, arrival),
                    Ok(at(book.append(arrival.clone())))
                );
            }
            let held = shaped(&[], &payload[..payload.len() - 1]);
            assert_eq!(
                spool.append(&name, &held),
                Ok(at(book.append(held.clone()))),
                "1 MiB is taken"
            );
            let many = shaped(&subjects[..SUBJECTS], &[]);
            assert_eq!(
                spool.append(&name, &many),
                Ok(at(book.append(many.clone()))),
                "65,280 subjects"
            );
            spool.ack(&name, at(book.acked + 1)).expect("ack the first");
            book.ack(book.acked + 1);
            let idle = source("idle");
            let model = Model::from([
                (name.clone(), book.clone()),
                (idle.clone(), Book::new(base(now))),
            ]);
            compare(&spool, &dir, &model, "the accepted bounds");
            let stored = tables(&dir);
            let past = at(book.last() + 1);
            let idle_past = at(base(now) + 1);
            let refusals: [(&str, &Call<'_>); 11] = [
                (
                    "a payload of 1,048,577 bytes from a source with no append",
                    &|| spool.append(&idle, &shaped(&[], &payload)).map(drop),
                ),
                ("a read after B of a source with no append", &|| {
                    spool.read(&idle, idle_past, 1).map(drop)
                }),
                ("an ack past B of a source with no append", &|| {
                    spool.ack(&idle, idle_past)
                }),
                ("a payload of 1,048,577 bytes", &|| {
                    spool.append(&name, &shaped(&[], &payload)).map(drop)
                }),
                ("65,281 subjects", &|| {
                    spool.append(&name, &shaped(&subjects, &[])).map(drop)
                }),
                ("a read after last", &|| {
                    spool.read(&name, past, 1).map(drop)
                }),
                ("an ack through past last", &|| spool.ack(&name, past)),
                ("a read after 2^63", &|| {
                    spool.read(&name, at(1 << 63), 1).map(drop)
                }),
                ("a read after u64::MAX", &|| {
                    spool.read(&name, at(u64::MAX), 1).map(drop)
                }),
                ("an ack through 2^63", &|| spool.ack(&name, at(1 << 63))),
                ("an ack through u64::MAX", &|| {
                    spool.ack(&name, at(u64::MAX))
                }),
            ];
            // A copy of the kernel's REFUSAL text, which crates/tod-kernel/tests/acceptance_p2.rs pins.
            let reserved = "the arrival is too large to store or to bind";
            for (what, call) in refusals {
                let error = call().expect_err("the call is refused");
                let kind = error.kind();
                assert_eq!(kind, PortErrorKind::Refused, "{what} is refused");
                assert_ne!(error.detail(), reserved, "{what} carries its own detail");
                let idle_rows: i64 = shared::connection(&dir)
                    .query_row(
                        "SELECT count(*) FROM source WHERE name = ?1",
                        [idle.as_str().as_bytes()],
                        |row| row.get(0),
                    )
                    .expect("count the idle source's rows");
                assert_eq!(idle_rows, 0, "{what} writes no source row");
                for ((table, before), (_, after)) in stored.iter().zip(tables(&dir)) {
                    assert_eq!(after.len(), before.len(), "{what}: the {table} row count");
                    assert!(
                        after == *before,
                        "{what} leaves every {table} row as it was"
                    );
                }
                compare(&spool, &dir, &model, what);
            }
            drop(spool);
            case.remove();
        }
    }
}
