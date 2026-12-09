mod conformance {
    mod record_store {
        use tod_core::ports::record_store::{
            CommitError, Expect, Guard, InMemoryRecordStore, Record, RecordKind, RecordStore,
            TRANSACTION_BOUND, Transaction, Versioned, conformance,
        };
        use tod_core::records::{
            Alias, CompartmentId, FencingToken, ScopeId, Subject, SubjectId, SubjectKind, TaskId,
            Timestamp,
        };

        #[test]
        fn in_memory() {
            assert_eq!(TRANSACTION_BOUND, 64, "the bound is 64 guards and puts");
            let kinds = [
                RecordKind::Scope,
                RecordKind::Event,
                RecordKind::Task,
                RecordKind::Wait,
                RecordKind::Operation,
                RecordKind::TraceEntry,
                RecordKind::Subject,
                RecordKind::Link,
                RecordKind::Claim,
                RecordKind::SourceCursor,
                RecordKind::Note,
            ];
            assert_eq!(RecordKind::ALL, kinds, "ALL lists every kind in key order");
            assert!(
                RecordKind::ALL.windows(2).all(|pair| pair[0] < pair[1]),
                "ALL rises strictly"
            );
            let next = [
                (Expect::Absent, Some(1)),
                (Expect::Version(1), Some(2)),
                (Expect::Version(u64::MAX - 1), Some(u64::MAX)),
                (Expect::Version(u64::MAX), None),
            ];
            for (expect, version) in next {
                assert_eq!(expect.next(), version, "{expect:?} stores the next version");
            }

            let store = InMemoryRecordStore::new();
            for kind in RecordKind::ALL {
                assert_eq!(store.scan(kind), Ok(Vec::new()), "a new store scans empty");
            }
            let start = Timestamp::from_millis(1_000);
            store.set(start);
            conformance(&store, &store.worker(), 1);
            conformance(&store, &store.worker(), 1 | 1 << 63);
            assert_eq!(
                store.now(),
                Ok(start),
                "commits and reads leave the clock alone"
            );

            let peer = store.worker();
            store.advance(5);
            let advanced = Timestamp::from_millis(1_005);
            assert_eq!(
                peer.now(),
                Ok(advanced),
                "advance moves the clock of every handle"
            );
            peer.set(start);
            assert_eq!(
                store.now(),
                Ok(advanced),
                "set to an earlier time changes nothing"
            );
            let later = Timestamp::from_millis(1_105);
            peer.set(later);
            assert_eq!(store.now(), Ok(later), "every handle reads one clock");
            let edge = InMemoryRecordStore::new();
            edge.set(Timestamp::from_millis(u64::MAX - 1));
            edge.advance(5);
            assert_eq!(
                edge.now(),
                Ok(Timestamp::from_millis(u64::MAX)),
                "advance saturates at the largest timestamp"
            );

            let scope = ScopeId::mint(later, 1);
            let kind = SubjectKind::new("finding").expect("a valid label");
            let subject = |draw: u128| {
                let id = SubjectId::mint(later, draw);
                let subject =
                    Subject::new(id, kind.clone(), scope, CompartmentId::of(scope), later);
                Record::Subject(subject)
            };
            let put = |record: &Record| Transaction::new().put(record.clone(), Expect::Absent);

            let (first, second) = (subject(1), subject(2));
            let missing = TaskId::mint(later, 3);
            let transaction = put(&first)
                .check(second.key(), Expect::Absent)
                .fence(missing, FencingToken::INITIAL)
                .put(second.clone(), Expect::Version(4));
            let guards = [
                Guard::Check(second.key(), Expect::Absent),
                Guard::Fence(missing, FencingToken::INITIAL),
            ];
            assert_eq!(transaction.guards(), guards, "guards keep their order");
            let puts = transaction.puts();
            let read: Vec<_> = puts
                .iter()
                .map(|put| (put.record(), put.expect()))
                .collect();
            let written = [(&first, Expect::Absent), (&second, Expect::Version(4))];
            assert_eq!(read, written, "puts keep their order and expectations");
            assert_eq!(puts[1].key(), second.key(), "a put's key is its record's");
            assert_eq!(transaction.len(), 4, "guards and puts count together");
            assert!(
                !transaction.is_empty(),
                "a transaction with puts is not empty"
            );
            assert!(Transaction::new().is_empty(), "a new transaction is empty");
            assert!(!transaction.is_valid(), "a check on a put key is invalid");
            let row = Versioned::new(first.clone(), 3);
            assert_eq!(row.version(), 3, "a row reads its version");
            assert_eq!(row.into_record(), first, "a row gives back its record");

            {
                let observer = InMemoryRecordStore::new();
                let worker = observer.worker();
                worker.kill_after(2);
                let landed = [subject(10), subject(11), subject(12)];
                let rule = "a commit before the kill lands";
                assert_eq!(worker.commit(put(&landed[0])), Ok(()), "{rule}");
                let batch = put(&landed[1]).put(landed[2].clone(), Expect::Absent);
                assert_eq!(worker.commit(batch), Ok(()), "{rule}");
                assert_eq!(
                    (worker.commits(), worker.killed()),
                    (2, false),
                    "two applied commits, one of two puts, count two"
                );
                let rows: Vec<Versioned> = landed
                    .iter()
                    .map(|record| Versioned::new(record.clone(), 1))
                    .collect();
                let snapshot = observer.scan(RecordKind::Subject).expect("scan answers");
                assert_eq!(snapshot, rows, "the observer reads every landed row");
                let mut renamed = match &landed[0] {
                    Record::Subject(subject) => subject.clone(),
                    _ => unreachable!("a subject"),
                };
                renamed
                    .aliases
                    .push(Alias::new("renamed").expect("a valid alias"));
                let refused = subject(13);
                let third = put(&refused).put(Record::Subject(renamed), Expect::Version(1));
                assert_eq!(
                    worker.commit(third),
                    Err(CommitError::Unavailable),
                    "the third is refused"
                );
                assert!(worker.killed(), "the kill refused a commit");
                assert_eq!(
                    observer.scan(RecordKind::Subject),
                    Ok(snapshot.clone()),
                    "the refused commit changed no row"
                );
                for row in &rows {
                    let key = row.record().key();
                    let rule = "a killed handle reads the landed rows";
                    assert_eq!(worker.get(&key), Ok(Some(row.clone())), "{rule}");
                }
                let rule = "a killed handle scans the landed rows";
                assert_eq!(worker.scan(RecordKind::Subject), Ok(snapshot), "{rule}");
                let after = subject(14);
                let rule = "a second handle still commits";
                assert_eq!(observer.commit(put(&after)), Ok(()), "{rule}");
                assert_eq!(
                    worker.get(&after.key()),
                    Ok(Some(Versioned::new(after.clone(), 1))),
                    "a killed handle reads a later commit of another handle"
                );
                let moved = Timestamp::from_millis(later.as_millis() + 50);
                observer.set(moved);
                let rule = "a killed handle reads the clock another handle moved";
                assert_eq!(worker.now(), Ok(moved), "{rule}");
                for draw in 20..23 {
                    assert_eq!(
                        observer.commit(put(&subject(draw))),
                        Ok(()),
                        "a second handle commits past the killed handle's limit"
                    );
                }
                assert_eq!(
                    (observer.commits(), observer.killed()),
                    (4, false),
                    "the kill stays on its handle"
                );
                let snapshot = observer.scan(RecordKind::Subject).expect("scan answers");
                worker.kill_after(10);
                let refusals = [
                    put(&subject(15)),
                    put(&after),
                    put(&refused).put(refused.clone(), Expect::Absent),
                ];
                for transaction in refusals {
                    assert_eq!(
                        worker.commit(transaction),
                        Err(CommitError::Unavailable),
                        "a killed handle refuses every commit for good, a re-armed kill included"
                    );
                }
                assert_eq!(worker.commits(), 2, "a refused commit is not counted");
                assert_eq!(
                    observer.scan(RecordKind::Subject),
                    Ok(snapshot),
                    "the refused commits changed no row"
                );
            }

            {
                let observer = InMemoryRecordStore::new();
                let held = subject(30);
                let rule = "the observer stores a row";
                assert_eq!(observer.commit(put(&held)), Ok(()), "{rule}");
                let never = subject(31);
                let failing = || {
                    [
                        (put(&held), CommitError::Conflict(held.key())),
                        (
                            Transaction::new().fence(missing, FencingToken::INITIAL),
                            CommitError::Fenced(missing),
                        ),
                        (
                            put(&never).put(never.clone(), Expect::Absent),
                            CommitError::Invalid,
                        ),
                    ]
                };
                let first = observer.worker();
                first.kill_after(0);
                assert!(!first.killed(), "arming alone kills nothing");
                assert_eq!(
                    first.commit(put(&never)),
                    Err(CommitError::Unavailable),
                    "the first is refused"
                );
                assert_eq!(
                    (first.commits(), first.killed()),
                    (0, true),
                    "nothing applied, the kill refused"
                );
                let rule = "the refused commit applied nothing";
                assert_eq!(observer.get(&never.key()), Ok(None), "{rule}");
                for (transaction, _) in failing() {
                    let doomed = observer.worker();
                    doomed.kill_after(0);
                    assert_eq!(
                        doomed.commit(transaction),
                        Err(CommitError::Unavailable),
                        "the kill is judged before the transaction"
                    );
                    assert_eq!(
                        (doomed.commits(), doomed.killed()),
                        (0, true),
                        "the kill refused a commit that would have failed"
                    );
                }
                let counted = observer.worker();
                counted.kill_after(1);
                for (transaction, failure) in failing() {
                    assert_eq!(
                        counted.commit(transaction),
                        Err(failure),
                        "the commit fails"
                    );
                    assert_eq!(
                        (counted.commits(), counted.killed()),
                        (0, false),
                        "a failed commit is not counted"
                    );
                }
                let rule = "the first applied commit lands";
                assert_eq!(counted.commit(put(&never)), Ok(()), "{rule}");
                assert_eq!(counted.commits(), 1, "an applied commit counts");
                let snapshot = observer.scan(RecordKind::Subject).expect("scan answers");
                assert_eq!(
                    counted.commit(put(&subject(32))),
                    Err(CommitError::Unavailable),
                    "the second is refused"
                );
                assert!(counted.killed(), "the kill refused a commit");
                assert_eq!(
                    observer.scan(RecordKind::Subject),
                    Ok(snapshot),
                    "the refused commit changed no row"
                );
                let late = observer.worker();
                for draw in [33, 34] {
                    let rule = "a commit before the kill lands";
                    assert_eq!(late.commit(put(&subject(draw))), Ok(()), "{rule}");
                }
                late.kill_after(1);
                assert!(!late.killed(), "arming alone kills nothing");
                let refused = subject(35);
                assert_eq!(
                    late.commit(put(&refused)),
                    Err(CommitError::Unavailable),
                    "a limit below the applied count refuses the next commit"
                );
                assert_eq!(
                    (late.commits(), late.killed()),
                    (2, true),
                    "the earlier commits count toward the limit"
                );
                let rule = "the refused commit applied nothing";
                assert_eq!(observer.get(&refused.key()), Ok(None), "{rule}");
            }
        }
    }
}
