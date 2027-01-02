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
            CommitError, Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
            conformance, conformance_indexed, conformance_max_version,
        };
        use tod_core::records::{
            Alias, CompartmentId, FencingToken, Key, ScopeId, Serves, Subject, SubjectId,
            SubjectKind, Task, TaskId, Timestamp, WorkerId,
        };
        use tod_store_sqlite::{ErrorClass, FILE_NAME, Fault, HostClock, Phase, SqliteStore};

        use crate::scratch::Scratch;

        /// The writer's wait for the scanner, the same for every run.
        const DEADLINE: Duration = Duration::from_secs(20);
        /// The extended code of a commit that the engine's commit hook refused.
        const COMMIT_HOOK: i32 = 531;

        /// A new case directory that holds the store directory `store`.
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

        fn plant(dir: &Path, key: &Key, version: u64) {
            let connection = Connection::open(dir.join(FILE_NAME)).expect("open the store");
            let version = i64::try_from(version).expect("the signed column holds the version");
            let row = rusqlite::params![version, key.kind().code(), key.to_bytes()];
            let changed = connection
                .execute(
                    "UPDATE record SET version = ?1 WHERE kind = ?2 AND key = ?3",
                    row,
                )
                .expect("set the version");
            assert_eq!(
                changed, 1,
                "the fixture route finds the row the suite stored"
            );
        }

        fn suites(dir: &Path, clock: &HostClock, runs: [u64; 3]) {
            let store = SqliteStore::open(dir, Arc::clone(clock)).expect("open the store");
            let other = SqliteStore::open(dir, Arc::clone(clock)).expect("a second handle");
            conformance(&store, &other, runs[0]);
            drop(other);
            let behind = SqliteStore::open(dir, fixed(1)).expect("a handle with a clock behind");
            let stopped = quarantined(dir, fixed(1));
            conformance_indexed(&store, &behind, &stopped, runs[1]);
            conformance_max_version(&store, &|key, version| plant(dir, key, version), runs[2]);
        }

        #[test]
        fn sqlite() {
            let case = fresh("conformance-sqlite");
            let dir = case.path().join("store");
            let clock = stepped(1_700_000_000_000);
            drop(SqliteStore::create(&dir, Arc::clone(&clock)).expect("create the store"));
            suites(&dir, &clock, [1, 2, 5]);
            suites(&dir, &clock, [3, 4, 6]);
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

        /// What one racer's commit of a round returned, with the handle's fault after it.
        type Outcome = (Result<(), CommitError>, Option<Fault>);

        /// Two handles on two threads commit `ROUNDS` rounds. Both commits of a round start from one barrier,
        /// and each racer builds its transaction from its side and the round.
        fn race(
            handles: &[Arc<SqliteStore>; 2],
            transaction: fn(u128, u128) -> Transaction,
        ) -> [Vec<Outcome>; 2] {
            let barrier = Arc::new(Barrier::new(2));
            let racers = [0, 1].map(|side: u128| {
                let store = Arc::clone(&handles[side as usize]);
                let barrier = Arc::clone(&barrier);
                thread::spawn(move || {
                    let mut outcomes = Vec::new();
                    for round in 0..ROUNDS {
                        let transaction = transaction(side, round);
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
            joined.map(|outcome| outcome.expect("a joined racer"))
        }

        /// A racer's start was busy: `Unavailable` with no fault.
        fn busy(outcome: &Outcome) -> bool {
            outcome.0 == Err(CommitError::Unavailable) && outcome.1.is_none()
        }

        /// Two handles on two threads. In each of 64 rounds both commits start from one barrier and each checks,
        /// under `Absent`, the key the other puts, so exactly one applies. Two more races of 64 rounds follow, on
        /// one key and on one task's lease. Then one handle commits batches of 32 subjects while the other scans,
        /// and every scan holds whole batches.
        #[test]
        fn two_handles_at_once() {
            let case = fresh("conformance-two-handles");
            let dir = case.path().join("store");
            let clock = stepped(1_700_000_000_000);
            drop(SqliteStore::create(&dir, Arc::clone(&clock)).expect("create the store"));
            let handles = [0, 1]
                .map(|_| Arc::new(SqliteStore::open(&dir, Arc::clone(&clock)).expect("a handle")));
            let outcomes = race(&handles, |side, round| {
                let mine = subject(round * 2 + side);
                let theirs = subject(round * 2 + 1 - side);
                Transaction::new()
                    .check(theirs.key(), Expect::Absent)
                    .put(mine, Expect::Absent)
            });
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
            one_key(&handles);
            one_lease(&handles);
            overlap(&dir, &handles[1], &clock);
            paused_scan(&dir, &handles[0], &clock);
            drop(handles);
            case.remove();
        }

        /// The subject both racers put in the rounds `pair * 2` and `pair * 2 + 1`, with the alias of `side`.
        fn contested(pair: u128, side: u128) -> Record {
            let Record::Subject(mut subject) = subject((1 << 30) + pair) else {
                unreachable!("a subject");
            };
            let alias = Alias::new(&format!("side {side}")).expect("a valid alias");
            subject.aliases.push(alias);
            Record::Subject(subject)
        }

        /// Both commits of a round put one key under one expectation: an even round puts a new key under
        /// `Absent`, and the odd round after it puts that key under `Version(1)`. In each round exactly one
        /// applies; the other returns `Conflict` of the key, or `Unavailable` with `fault()` none where its
        /// start was busy. The key then holds the record of the odd round's winner at version 2.
        fn one_key(handles: &[Arc<SqliteStore>; 2]) {
            let outcomes = race(handles, |side, round| {
                let expect = match round % 2 {
                    0 => Expect::Absent,
                    _ => Expect::Version(1),
                };
                Transaction::new().put(contested(round / 2, side), expect)
            });
            for round in 0..ROUNDS {
                let key = contested(round / 2, 0).key();
                let results = [&outcomes[0][round as usize], &outcomes[1][round as usize]];
                let applied = results.iter().filter(|(result, _)| result.is_ok()).count();
                assert_eq!(
                    applied, 1,
                    "exactly one put of round {round} on one key applies: {results:?}"
                );
                for outcome in results {
                    let conflict = outcome.0 == Err(CommitError::Conflict(key.clone()));
                    let rule = format!("round {round} on one key: {outcome:?}");
                    assert!(outcome.0.is_ok() || conflict || busy(outcome), "{rule}");
                }
                if round % 2 == 1 {
                    let winner = u128::from(results[1].0.is_ok());
                    assert_eq!(
                        handles[0].get(&key),
                        Ok(Some(Versioned::new(contested(round / 2, winner), 2))),
                        "the key of round {round} holds its winner's record at version 2"
                    );
                }
            }
        }

        /// The task both racers claim, as `side` stores it in `round`: the token that round grants, with the
        /// worker of `side` as its holder.
        fn claimed(round: u128, side: u128) -> Task {
            let at = Timestamp::from_millis(1_700_000_000_000);
            let scope = ScopeId::mint(at, 1).expect("an id time inside the id range");
            let id = TaskId::mint(at, 1 << 31).expect("an id time inside the id range");
            let mut task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
            let granted = u64::try_from(round).expect("a small round");
            task.fencing_token = FencingToken::new(granted).expect("a token");
            if round > 0 {
                let holder = WorkerId::mint(at, side).expect("an id time inside the id range");
                task.lease_holder = Some(holder);
                task.lease_expires_at = Some(Timestamp::from_millis(1_700_000_060_000));
            }
            task
        }

        /// Both commits of a round claim one task's lease: each is fenced under the token the task holds and
        /// puts the task with the next token and its own worker, under the task's version. In each round
        /// exactly one applies; the other returns `Fenced` of the task, since its fence is judged under the
        /// write lock, after the winner's commit, or `Unavailable` with `fault()` none where its start was busy.
        /// The task then holds the last round's token and its winner's worker.
        fn one_lease(handles: &[Arc<SqliteStore>; 2]) {
            let task = claimed(0, 0);
            handles[0]
                .commit(Transaction::new().put(Record::Task(task.clone()), Expect::Absent))
                .expect("the task lands");
            let outcomes = race(handles, |side, round| {
                let held = claimed(round, 0);
                let version = u64::try_from(round).expect("a small round") + 1;
                Transaction::new().fence(held.id, held.fencing_token).put(
                    Record::Task(claimed(round + 1, side)),
                    Expect::Version(version),
                )
            });
            for round in 0..ROUNDS {
                let results = [&outcomes[0][round as usize], &outcomes[1][round as usize]];
                let applied = results.iter().filter(|(result, _)| result.is_ok()).count();
                assert_eq!(
                    applied, 1,
                    "exactly one claim of round {round} applies: {results:?}"
                );
                for outcome in results {
                    let fenced = outcome.0 == Err(CommitError::Fenced(task.id));
                    let rule = format!("round {round} of the lease: {outcome:?}");
                    assert!(outcome.0.is_ok() || fenced || busy(outcome), "{rule}");
                }
            }
            let last = usize::try_from(ROUNDS).expect("a small count") - 1;
            let winner = u128::from(outcomes[1][last].0.is_ok());
            let version = u64::try_from(ROUNDS).expect("a small count") + 1;
            assert_eq!(
                handles[1].get(&Key::Task(task.id)),
                Ok(Some(Versioned::new(
                    Record::Task(claimed(ROUNDS, winner)),
                    version
                ))),
                "the task holds the last round's token and its winner's worker"
            );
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
            let released_commit = Arc::new(AtomicBool::new(false));
            let hook_released = Arc::clone(&released_commit);
            let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store");
            connection
                .commit_hook(Some(move || {
                    if hook.swap(false, Ordering::SeqCst) {
                        let _ = entered.send(());
                        let release = released.recv_timeout(DEADLINE);
                        hook_released.store(release.is_ok(), Ordering::SeqCst);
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
            assert!(
                released_commit.load(Ordering::SeqCst),
                "the held commit waited for its release, not for its timeout"
            );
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
            let released_scan = Arc::new(AtomicBool::new(false));
            let handler_released = Arc::clone(&released_scan);
            let mut connection = Connection::open(dir.join(FILE_NAME)).expect("open the store");
            connection
                .progress_handler(
                    1,
                    Some(move || {
                        let pause = at.load(Ordering::SeqCst);
                        if pause != 0 && counted.fetch_add(1, Ordering::SeqCst) + 1 == pause {
                            let _ = entered.send(());
                            let release = released.recv_timeout(DEADLINE);
                            handler_released.store(release.is_ok(), Ordering::SeqCst);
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
            assert!(
                released_scan.load(Ordering::SeqCst),
                "the paused scan waited for its release, not for its timeout"
            );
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
