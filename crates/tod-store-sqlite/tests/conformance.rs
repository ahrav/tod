mod conformance {
    mod record_store {
        use std::path::{Path, PathBuf};
        use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier};
        use std::thread;
        use std::time::{Duration, Instant};

        use rusqlite::Connection;
        use tod_core::ports::record_store::{
            CommitError, Expect, Record, RecordKind, RecordStore, Transaction, conformance,
            conformance_indexed,
        };
        use tod_core::records::{
            CompartmentId, Key, ScopeId, Subject, SubjectId, SubjectKind, Timestamp,
        };
        use tod_store_sqlite::{ErrorClass, FILE_NAME, HostClock, Phase, SqliteStore};

        /// The writer's wait for the scanner, the same for every run.
        const DEADLINE: Duration = Duration::from_secs(20);
        /// The extended code of a commit that the engine's commit hook refused.
        const COMMIT_HOOK: i32 = 531;

        fn fresh(name: &str) -> PathBuf {
            let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
            let _ = std::fs::remove_dir_all(&dir);
            dir
        }

        /// Both `conformance` handles share a clock that advances one millisecond per read.
        fn stepped(start: u64) -> HostClock {
            let next = Arc::new(AtomicU64::new(start));
            Arc::new(move || Timestamp::from_millis(next.fetch_add(1, Ordering::Relaxed)))
        }

        fn fixed(millis: u64) -> HostClock {
            Arc::new(move || Timestamp::from_millis(millis))
        }

        /// A handle over `dir` whose commit hook refuses one commit, which quarantines the handle.
        fn quarantined(dir: &Path, clock: HostClock) -> SqliteStore {
            let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store");
            let armed = Arc::new(AtomicBool::new(false));
            let hook = Arc::clone(&armed);
            connection
                .commit_hook(Some(move || hook.swap(false, Ordering::SeqCst)))
                .expect("install the commit hook");
            let store = SqliteStore::from_connection(connection, clock).expect("a handle");
            assert_eq!(store.fault(), None, "a fresh handle holds no fault");
            armed.store(true, Ordering::SeqCst);
            let refused = store.commit(Transaction::new());
            assert_eq!(refused, Err(CommitError::Unavailable), "the refused commit");
            let fault = store
                .fault()
                .expect("the refused commit quarantines the handle");
            assert_eq!(
                (fault.phase(), fault.class(), fault.code()),
                (Phase::Commit, ErrorClass::Other, COMMIT_HOOK)
            );
            store
        }

        fn suites(dir: &Path, clock: &HostClock, runs: [u64; 2]) {
            let store = SqliteStore::open(dir, Arc::clone(clock)).expect("open the store");
            let other = SqliteStore::open(dir, Arc::clone(clock)).expect("a second handle");
            conformance(&store, &other, runs[0]);
            drop(other);
            let behind = SqliteStore::open(dir, fixed(1)).expect("a handle with a clock behind");
            let stopped = quarantined(dir, Arc::clone(clock));
            conformance_indexed(&store, &behind, &stopped, runs[1]);
        }

        /// Both suites run on a fresh store and again after all handles close and new handles reopen the same
        /// file.
        #[test]
        fn sqlite() {
            let dir = fresh("conformance-sqlite");
            let clock = stepped(1_700_000_000_000);
            drop(SqliteStore::create(&dir, Arc::clone(&clock)).expect("create the store"));
            suites(&dir, &clock, [1, 2]);
            suites(&dir, &clock, [3, 4]);
            std::fs::remove_dir_all(&dir).expect("remove the store");
        }

        fn subject(draw: u128) -> Record {
            let at = Timestamp::from_millis(1_700_000_000_000);
            let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
            let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
            let kind = SubjectKind::new("finding").expect("a valid label");
            Record::Subject(Subject::new(id, kind, scope, CompartmentId::of(scope), at))
        }

        const ROUNDS: u128 = 64;
        const BATCH: u128 = 32;

        /// Two handles on two threads. In each of 64 rounds both commits start from one barrier and each checks,
        /// under `Absent`, the key the other puts, so exactly one applies. Then one handle commits batches of 32
        /// subjects while the other scans, and every scan holds whole batches.
        #[test]
        fn two_handles_at_once() {
            let dir = fresh("conformance-two-handles");
            let clock = stepped(1_700_000_000_000);
            drop(SqliteStore::create(&dir, Arc::clone(&clock)).expect("create the store"));
            let handles = [0, 1]
                .map(|_| Arc::new(SqliteStore::open(&dir, Arc::clone(&clock)).expect("a handle")));
            let barrier = Arc::new(Barrier::new(2));
            let racers = [0, 1].map(|side: u128| {
                let store = Arc::clone(&handles[side as usize]);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    let mut outcomes = Vec::new();
                    for round in 0..ROUNDS {
                        let mine = subject(round * 2 + side);
                        let theirs = subject(round * 2 + 1 - side);
                        let transaction = Transaction::new()
                            .check(theirs.key(), Expect::Absent)
                            .put(mine, Expect::Absent);
                        barrier.wait();
                        outcomes.push((store.commit(transaction), store.fault()));
                        barrier.wait();
                    }
                    outcomes
                })
            });
            let outcomes = racers.map(|racer| racer.join().expect("a racer ends"));
            for round in 0..ROUNDS {
                let keys = [0, 1].map(|side| subject(round * 2 + side).key());
                let held = keys
                    .clone()
                    .map(|key| handles[0].get(&key).expect("a read").is_some());
                let results = [&outcomes[0][round as usize], &outcomes[1][round as usize]];
                let applied = results.iter().filter(|(result, _)| result.is_ok()).count();
                assert_eq!(applied, 1, "exactly one commit of round {round} applies");
                let rows = held.iter().filter(|held| **held).count();
                assert_eq!(rows, 1, "exactly one key of round {round} is present");
                for (side, (result, fault)) in results.into_iter().enumerate() {
                    let checked = &keys[1 - side];
                    let conflict =
                        matches!(result, Err(CommitError::Conflict(key)) if key == checked);
                    let busy = *result == Err(CommitError::Unavailable) && fault.is_none();
                    let rule = format!("round {round}: {result:?}, {fault:?}");
                    assert!(result.is_ok() || conflict || busy, "{rule}");
                    assert_eq!(
                        result.is_ok(),
                        held[side],
                        "{rule}: the result names the row"
                    );
                }
            }
            overlap(&handles);
            drop(handles);
            std::fs::remove_dir_all(&dir).expect("remove the store");
        }

        /// The writer waits after each batch until two more scans have finished, so scans run while batches
        /// commit and between them, and some scan reads a part of the batches.
        fn overlap(handles: &[Arc<SqliteStore>; 2]) {
            const BATCHES: u128 = 24;
            let first = 1 << 20;
            let keys: Vec<Key> = (0..BATCHES * BATCH)
                .map(|n| subject(first + n).key())
                .collect();
            let writer = Arc::clone(&handles[0]);
            let (done, scans) = (
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicUsize::new(0)),
            );
            let (finished, scanned) = (Arc::clone(&done), Arc::clone(&scans));
            let commits = thread::spawn(move || {
                for batch in 0..BATCHES {
                    let records = (0..BATCH).map(|n| subject(first + batch * BATCH + n));
                    let transaction = records.fold(Transaction::new(), |transaction, record| {
                        transaction.put(record, Expect::Absent)
                    });
                    writer.commit(transaction).expect("a batch lands");
                    let (after, end) = (scanned.load(Ordering::SeqCst), Instant::now() + DEADLINE);
                    while scanned.load(Ordering::SeqCst) < after + 2 {
                        assert!(Instant::now() < end, "the scanner keeps scanning");
                        thread::yield_now();
                    }
                }
                finished.store(true, Ordering::SeqCst);
            });
            let ours = |rows: Vec<tod_core::ports::record_store::Versioned>| {
                rows.iter()
                    .filter(|row| keys.contains(&row.record().key()))
                    .count()
            };
            let mut partial = 0;
            while !done.load(Ordering::SeqCst) {
                let count = ours(handles[1].scan(RecordKind::Subject).expect("a scan"));
                assert_eq!(
                    count % BATCH as usize,
                    0,
                    "a scan holds whole batches: {count}"
                );
                partial += usize::from(count > 0 && count < keys.len());
                scans.fetch_add(1, Ordering::SeqCst);
            }
            commits.join().expect("the writer ends");
            assert!(partial > 0, "some scan read a part of the batches");
            let count = ours(handles[1].scan(RecordKind::Subject).expect("a scan"));
            assert_eq!(count, keys.len(), "every batch landed");
        }
    }
}
