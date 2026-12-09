mod conformance {
    mod blob_store {
        use tod_core::ports::blob_store::{InMemoryBlobStore, conformance};

        #[test]
        fn in_memory() {
            let store = InMemoryBlobStore::new();
            conformance(&store, 1);
            conformance(&store, 2);
        }
    }

    mod clock {
        use tod_core::ports::clock::{Clock, InMemoryClock, conformance};
        use tod_core::records::Timestamp;

        #[test]
        fn in_memory() {
            let clock = InMemoryClock::new(Timestamp::from_millis(1_000));
            assert_eq!(
                clock.now(),
                Timestamp::from_millis(1_000),
                "a new clock reads its start"
            );
            conformance(&clock);
            assert_eq!(
                clock.now(),
                Timestamp::from_millis(1_000),
                "readings alone leave the clock"
            );
            clock.advance(5);
            assert_eq!(
                clock.now(),
                Timestamp::from_millis(1_005),
                "advance moves the clock"
            );
            clock.set(Timestamp::from_millis(1_004));
            assert_eq!(
                clock.now(),
                Timestamp::from_millis(1_005),
                "set to an earlier time changes nothing"
            );
            clock.set(Timestamp::from_millis(2_000));
            assert_eq!(
                clock.now(),
                Timestamp::from_millis(2_000),
                "set moves the clock"
            );
            conformance(&clock);
            clock.set(Timestamp::from_millis(u64::MAX - 1));
            clock.advance(5);
            assert_eq!(
                clock.now(),
                Timestamp::from_millis(u64::MAX),
                "advance saturates at the largest time"
            );
            conformance(&clock);
        }
    }

    mod entropy {
        use tod_core::ports::entropy::{Entropy, InMemoryEntropy, conformance};

        #[test]
        fn in_memory() {
            for seed in [0, 1, 63, u64::MAX] {
                conformance(&InMemoryEntropy::new(seed), &InMemoryEntropy::new(seed));
            }
            let zero = InMemoryEntropy::new(0);
            assert_eq!(
                [zero.next_u128(), zero.next_u128()],
                [
                    0xe220_a839_7b1d_cdaf_6e78_9e6a_a1b9_65f4,
                    0x06c4_5d18_8009_454f_f88b_b8a8_724c_81ec,
                ],
                "seed 0 gives the published SplitMix64 outputs, two to a draw"
            );
            let draws = |seed| {
                let entropy = InMemoryEntropy::new(seed);
                [entropy.next_u128(), entropy.next_u128()]
            };
            assert_ne!(draws(1), draws(2), "two seeds give two sequences");
        }
    }

    mod record_store {
        use tod_core::ports::record_store::{
            CommitError, Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction,
            conformance,
        };
        use tod_core::records::{
            CompartmentId, FencingToken, ScopeId, Subject, SubjectId, SubjectKind, TaskId,
            Timestamp,
        };

        #[test]
        fn in_memory() {
            let store = InMemoryRecordStore::new();
            for kind in RecordKind::ALL {
                assert_eq!(store.scan(kind), Ok(Vec::new()), "a new store scans empty");
            }
            store.set(Timestamp::from_millis(1_000));
            conformance(&store, &store.worker(), 1);
            conformance(&store, &store.worker(), 2);

            let before = store.now().expect("now answers");
            store.advance(5);
            let advanced = Timestamp::from_millis(before.as_millis() + 5);
            assert_eq!(store.now(), Ok(advanced), "advance moves the clock forward");
            store.set(before);
            assert_eq!(
                store.now(),
                Ok(advanced),
                "set to an earlier time changes nothing"
            );
            let later = Timestamp::from_millis(advanced.as_millis() + 100);
            store.set(later);
            assert_eq!(
                store.worker().now(),
                Ok(later),
                "every handle reads one clock"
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

            let observer = InMemoryRecordStore::new();
            let worker = observer.worker();
            worker.kill_after(2);
            let landed = [subject(10), subject(11)];
            for record in &landed {
                assert_eq!(
                    worker.commit(put(record)),
                    Ok(()),
                    "a commit before the kill lands"
                );
            }
            assert_eq!(
                (worker.commits(), worker.killed()),
                (2, false),
                "two applied, none refused"
            );
            let refused = subject(12);
            assert_eq!(
                worker.commit(put(&refused)),
                Err(CommitError::Unavailable),
                "the third is refused"
            );
            assert!(worker.killed(), "the kill refused a commit");
            assert_eq!(
                observer.get(&refused.key()),
                Ok(None),
                "the refused commit applied nothing"
            );
            for record in &landed {
                assert!(
                    observer.get(&record.key()).expect("get answers").is_some(),
                    "earlier commits stay"
                );
                assert!(
                    worker.get(&record.key()).expect("get answers").is_some(),
                    "a killed handle reads"
                );
            }
            assert_eq!(
                worker.scan(RecordKind::Subject).map(|rows| rows.len()),
                Ok(2),
                "a killed handle scans"
            );
            assert_eq!(
                worker.now(),
                observer.now(),
                "a killed handle reads the clock"
            );
            let after = subject(13);
            assert_eq!(
                observer.commit(put(&after)),
                Ok(()),
                "a second handle still commits"
            );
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
            worker.kill_after(10);
            let refusals = [
                put(&subject(14)),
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

            let first = observer.worker();
            first.kill_after(0);
            let never = subject(15);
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
            assert_eq!(
                observer.get(&never.key()),
                Ok(None),
                "the refused commit applied nothing"
            );
            let counted = observer.worker();
            counted.kill_after(1);
            let missing = TaskId::mint(later, 16);
            let failing = [
                (put(&after), CommitError::Conflict(after.key())),
                (
                    Transaction::new().fence(missing, FencingToken::INITIAL),
                    CommitError::Fenced(missing),
                ),
                (
                    put(&never).put(never.clone(), Expect::Absent),
                    CommitError::Invalid,
                ),
            ];
            for (transaction, failure) in failing {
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
            assert_eq!(
                counted.commit(put(&never)),
                Ok(()),
                "the first applied commit lands"
            );
            assert_eq!(counted.commits(), 1, "an applied commit counts");
            assert_eq!(
                counted.commit(put(&subject(17))),
                Err(CommitError::Unavailable),
                "the second is refused"
            );
            assert!(counted.killed(), "the kill refused a commit");
        }
    }
}
