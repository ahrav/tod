mod scratch;

mod conformance {
    mod record_store {
        use std::path::Path;
        use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier, mpsc};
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

        use crate::scratch::Scratch;

        /// The writer's wait for the scanner, the same for every run.
        const DEADLINE: Duration = Duration::from_secs(20);
        /// The extended code of a commit that the engine's commit hook refused.
        const COMMIT_HOOK: i32 = 531;

        /// A new case directory that holds the store directory `store`. commentlint: allow(JUDGE)
        fn fresh(name: &str) -> Scratch {
            let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), name);
            case.store("store");
            case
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
            let stopped = quarantined(dir, fixed(1));
            conformance_indexed(&store, &behind, &stopped, runs[1]);
        }

        /// Both suites run on a fresh store and again after all handles close and new handles reopen the same
        /// file.
        #[test]
        fn sqlite() {
            let case = fresh("conformance-sqlite");
            let dir = case.path().join("store");
            let clock = stepped(1_700_000_000_000);
            drop(SqliteStore::create(&dir, Arc::clone(&clock)).expect("create the store"));
            suites(&dir, &clock, [1, 2]);
            suites(&dir, &clock, [3, 4]);
            case.remove();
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
            let case = fresh("conformance-two-handles");
            let dir = case.path().join("store");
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
            // A racer that panics leaves its peer at the barrier, so the parent joins whichever racer ends first
            // and a panic fails the case at once.
            let mut racers = racers.map(Some);
            let mut joined = [None, None];
            let end = Instant::now() + DEADLINE * 4;
            while joined.iter().any(Option::is_none) {
                for (slot, racer) in joined.iter_mut().zip(racers.iter_mut()) {
                    if racer.as_ref().is_some_and(thread::JoinHandle::is_finished) {
                        let racer = racer.take().expect("a racer still running");
                        let outcome = racer
                            .join()
                            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
                        *slot = Some(outcome);
                    }
                }
                assert!(Instant::now() < end, "the racers end in time");
                thread::sleep(Duration::from_millis(1));
            }
            let outcomes = joined.map(|outcome| outcome.expect("a joined racer"));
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
            overlap(&dir, &handles[1], &clock);
            paused_scan(&dir, &handles[0], &clock);
            drop(handles);
            case.remove();
        }

        /// Each batch's keys interleave with every other batch's in key order, so a scan that read two committed
        /// states would hold part of a batch. The writer waits after each batch until two more scans have
        /// finished, and its commit hook holds one batch inside `COMMIT` while the reader scans.
        fn overlap(dir: &Path, reader: &SqliteStore, clock: &HostClock) {
            const BATCHES: u128 = 24;
            const HELD: u128 = 12;
            let first = 1 << 20;
            let record = move |batch: u128, n: u128| subject(first + n * BATCHES + batch);
            let keys: Vec<Key> = (0..BATCHES)
                .flat_map(|batch| (0..BATCH).map(move |n| record(batch, n).key()))
                .collect();
            let (entered, inside) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let armed = Arc::new(AtomicBool::new(false));
            let hook = Arc::clone(&armed);
            let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store");
            connection
                .commit_hook(Some(move || {
                    if hook.swap(false, Ordering::SeqCst) {
                        let _ = entered.send(());
                        let _ = released.recv_timeout(DEADLINE);
                    }
                    false
                }))
                .expect("install the commit hook");
            let writer =
                SqliteStore::from_connection(connection, Arc::clone(clock)).expect("a writer");
            let scans = Arc::new(AtomicUsize::new(0));
            let scanned = Arc::clone(&scans);
            let commits = thread::spawn(move || {
                for batch in 0..BATCHES {
                    armed.store(batch == HELD, Ordering::SeqCst);
                    let transaction = (0..BATCH).fold(Transaction::new(), |transaction, n| {
                        transaction.put(record(batch, n), Expect::Absent)
                    });
                    writer.commit(transaction).expect("a batch lands");
                    let (after, end) = (scanned.load(Ordering::SeqCst), Instant::now() + DEADLINE);
                    while scanned.load(Ordering::SeqCst) < after + 2 {
                        assert!(Instant::now() < end, "the scanner keeps scanning");
                        thread::yield_now();
                    }
                }
            });
            let ours = |rows: Vec<tod_core::ports::record_store::Versioned>| {
                rows.iter()
                    .filter(|row| keys.contains(&row.record().key()))
                    .count()
            };
            let (mut partial, mut held) = (0, false);
            let end = Instant::now() + DEADLINE * 4;
            while !commits.is_finished() {
                assert!(Instant::now() < end, "the writer ends in time");
                if inside.try_recv().is_ok() {
                    let count = ours(reader.scan(RecordKind::Subject).expect("a scan"));
                    let before = usize::try_from(HELD * BATCH).expect("a small count");
                    assert_eq!(
                        count, before,
                        "a scan inside the held commit reads the batches before it"
                    );
                    release.send(()).expect("release the held commit");
                    held = true;
                }
                let count = ours(reader.scan(RecordKind::Subject).expect("a scan"));
                assert_eq!(
                    count % BATCH as usize,
                    0,
                    "a scan holds whole batches: {count}"
                );
                partial += usize::from(count > 0 && count < keys.len());
                scans.fetch_add(1, Ordering::SeqCst);
            }
            commits.join().expect("the writer ends");
            assert!(held, "one scan ran inside a held commit");
            assert!(partial > 0, "some scan read a part of the batches");
            let count = ours(reader.scan(RecordKind::Subject).expect("a scan"));
            assert_eq!(count, keys.len(), "every batch landed");
        }

        /// A scan paused halfway through its rows, while a peer commits a batch that revises the first and last
        /// subject and inserts two subjects between the race's and the overlap's, returns exactly the rows that
        /// stood before that commit; a scan after it returns the state after it.
        fn paused_scan(dir: &Path, writer: &SqliteStore, clock: &HostClock) {
            let (pause_at, steps) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
            let (entered, inside) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let (at, counted) = (Arc::clone(&pause_at), Arc::clone(&steps));
            let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store");
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        let pause = at.load(Ordering::SeqCst);
                        if pause != 0 && counted.fetch_add(1, Ordering::SeqCst) + 1 == pause {
                            let _ = entered.send(());
                            let _ = released.recv_timeout(DEADLINE);
                        }
                        false
                    }),
                )
                .expect("install the progress handler");
            let reader = Arc::new(
                SqliteStore::from_connection(connection, Arc::clone(clock)).expect("a reader"),
            );
            pause_at.store(u64::MAX, Ordering::SeqCst);
            let before = reader.scan(RecordKind::Subject).expect("a scan");
            let total = steps.swap(0, Ordering::SeqCst);
            pause_at.store(total / 2, Ordering::SeqCst);
            let scanning = Arc::clone(&reader);
            let scan =
                thread::spawn(move || scanning.scan(RecordKind::Subject).expect("a paused scan"));
            inside
                .recv_timeout(DEADLINE)
                .expect("the scan pauses halfway");
            let revise = |row: &tod_core::ports::record_store::Versioned| {
                let Record::Subject(mut subject) = row.record().clone() else {
                    panic!("a subject row");
                };
                let alias = tod_core::records::Alias::new("revised").expect("a valid alias");
                subject.aliases.push(alias);
                (Record::Subject(subject), row.version())
            };
            let edges = [revise(&before[0]), revise(&before[before.len() - 1])];
            let inserted = [subject(1_000), subject(1_001)];
            let batch = edges
                .iter()
                .fold(Transaction::new(), |batch, (record, version)| {
                    batch.put(record.clone(), Expect::Version(*version))
                })
                .put(inserted[0].clone(), Expect::Absent)
                .put(inserted[1].clone(), Expect::Absent);
            writer
                .commit(batch)
                .expect("the peer commits while the scan is paused");
            release.send(()).expect("release the scan");
            let paused = scan.join().expect("the paused scan ends");
            pause_at.store(0, Ordering::SeqCst);
            assert_eq!(
                paused, before,
                "the paused scan reads the state before the commit"
            );
            let mut after = before;
            after[0] =
                tod_core::ports::record_store::Versioned::new(edges[0].0.clone(), edges[0].1 + 1);
            let last = after.len() - 1;
            after[last] =
                tod_core::ports::record_store::Versioned::new(edges[1].0.clone(), edges[1].1 + 1);
            after.extend(
                inserted
                    .iter()
                    .map(|record| tod_core::ports::record_store::Versioned::new(record.clone(), 1)),
            );
            after.sort_by_key(|row| row.record().key());
            assert_eq!(
                reader.scan(RecordKind::Subject).expect("a scan"),
                after,
                "a later scan reads the commit"
            );
        }
    }
}
