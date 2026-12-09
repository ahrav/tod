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

    mod destination {
        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::destination::{Destination, InMemoryDestination, conformance};
        use tod_core::records::{
            CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId, Receipt,
            ScopeId, Serves, SubjectId, TaskId, Timestamp,
        };

        #[test]
        fn in_memory() {
            let destination = InMemoryDestination::new();
            let tracker = DestinationId::new("tracker").expect("a valid destination");
            let mail = DestinationId::new("mail").expect("a valid destination");
            conformance(&destination, &tracker, 1);
            conformance(&destination, &mail, 2);
            assert_eq!(
                destination.sends(&tracker).len(),
                3,
                "sends lists every deliver call, a repeat included"
            );
            assert_eq!(
                destination.writes(&tracker).len(),
                2,
                "writes holds one write for each id"
            );
            let suite_first = &destination.writes(&tracker)[0];
            assert_eq!(
                suite_first.payload(),
                b"first wording",
                "the first write for an id is kept"
            );

            let at = Timestamp::from_millis(9);
            let scope = ScopeId::mint(at, 9);
            let compartment = CompartmentId::of(scope);
            let kind = EffectKind::new("comment").expect("a valid label");
            let operation = |n: u128, to: &DestinationId| {
                let serves = Serves::Finding(SubjectId::mint(at, n));
                let id = OperationId::derive(compartment, serves, &kind, to);
                let hash = ContentHash::of(b"case");
                let task = TaskId::mint(at, n);
                Operation::new(id, task, hash, to.clone(), scope, compartment, at)
            };
            let fresh = InMemoryDestination::new();
            let (lost, dropped, both) = (
                operation(1, &tracker),
                operation(2, &tracker),
                operation(3, &mail),
            );

            fresh.lose_next_response();
            assert_eq!(
                fresh.lookup(&lost),
                Ok(None),
                "lookup ignores an armed shot"
            );
            let lost_error = fresh
                .deliver(&lost, b"lost")
                .expect_err("the response is lost");
            assert_eq!(
                lost_error.kind(),
                PortErrorKind::OutcomeUnknown,
                "a lost response is an unknown outcome"
            );
            let receipt = Receipt::new("receipt-1").expect("a valid receipt");
            assert_eq!(
                fresh.lookup(&lost),
                Ok(Some(receipt.clone())),
                "a lost response still holds the write"
            );
            assert_eq!(
                fresh.deliver(&lost, b"again"),
                Ok(receipt.clone()),
                "the shot was consumed, and the held write answers"
            );

            fresh.drop_next_request();
            let dropped_error = fresh
                .deliver(&dropped, b"dropped")
                .expect_err("the request is dropped");
            assert_eq!(
                dropped_error, lost_error,
                "a dropped request returns the same error"
            );
            assert_eq!(
                fresh.lookup(&dropped),
                Ok(None),
                "a dropped request keeps nothing"
            );
            let receipt_2 = Receipt::new("receipt-2").expect("a valid receipt");
            assert_eq!(
                fresh.deliver(&dropped, b"resent"),
                Ok(receipt_2.clone()),
                "the shot was consumed, and the resend writes"
            );

            fresh.lose_next_response();
            fresh.drop_next_request();
            assert_eq!(
                fresh.deliver(&both, b"both").map_err(|error| error.kind()),
                Err(PortErrorKind::OutcomeUnknown),
                "one call consumes both shots"
            );
            assert_eq!(
                fresh.lookup(&both),
                Ok(None),
                "a dropped request wins over a lost response"
            );
            let receipt_3 = Receipt::new("receipt-3").expect("a valid receipt");
            assert_eq!(
                fresh.deliver(&both, b"both"),
                Ok(receipt_3.clone()),
                "no shot is left"
            );

            assert_eq!(
                fresh.sends(&tracker),
                vec![lost.id, lost.id, dropped.id, dropped.id],
                "sends lists every deliver call to a destination, lost and dropped ones included"
            );
            assert_eq!(
                fresh.sends(&mail),
                vec![both.id, both.id],
                "sends keeps destinations apart"
            );
            let writes: Vec<_> = fresh
                .writes(&tracker)
                .iter()
                .map(|write| {
                    (
                        write.operation(),
                        write.payload().to_vec(),
                        write.receipt().clone(),
                    )
                })
                .collect();
            assert_eq!(
                writes,
                vec![
                    (lost.id, b"lost".to_vec(), receipt),
                    (dropped.id, b"resent".to_vec(), receipt_2),
                ],
                "writes holds the first write for each id, with its payload and receipt"
            );
            assert_eq!(
                fresh.writes(&mail).len(),
                1,
                "writes keeps destinations apart"
            );
            assert_eq!(
                fresh.writes(&mail)[0].receipt(),
                &receipt_3,
                "receipts count the writes held"
            );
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

    mod intake {
        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::intake::{Arrival, COMMIT_BOUND, InMemoryIntake, Intake, conformance};
        use tod_core::records::{DeliveryKey, EventKind, Position, SourceId};

        #[test]
        fn in_memory() {
            let intake = InMemoryIntake::new();
            let push = |source: &SourceId, arrival: Arrival| {
                intake.push(source, arrival);
            };
            conformance(&intake, &push, 1);
            conformance(&intake, &push, 2);
            assert_eq!(COMMIT_BOUND, 30, "the intake commit bound is 30 events");

            let source = SourceId::new("case").expect("a valid source");
            let position = |n: u64| Position::new(n).expect("a valid position");
            let key = |n: u8| DeliveryKey::new(&format!("key-{n}")).expect("a valid key");
            let arrival = |n: u8| {
                let kind = EventKind::new("case").expect("a valid label");
                Arrival::new(key(n), kind, Vec::new(), vec![n])
            };
            let empty = intake
                .read(&source, Position::START, 4)
                .expect("read answers");
            assert_eq!(
                (empty.deliveries(), empty.position()),
                (&[][..], Position::START),
                "a source with no push reads as an empty log at the start"
            );
            assert_eq!(intake.acked(&source), Position::START, "no ack yet");
            assert_eq!(
                intake.delivered_through(&source, position(3)),
                Vec::new(),
                "a source with no push has delivered nothing"
            );

            for n in 1..=4 {
                assert_eq!(
                    intake.push(&source, arrival(n)),
                    position(u64::from(n)),
                    "push numbers the deliveries from 1"
                );
            }
            assert_eq!(
                intake.delivered_through(&source, position(2)),
                vec![key(1), key(2)],
                "the keys at or before a position, in push order"
            );
            assert_eq!(
                intake.delivered_through(&source, Position::START),
                Vec::new(),
                "nothing stands at or before the start"
            );
            assert_eq!(
                intake.delivered_through(&source, position(9)).len(),
                4,
                "every key stands before a later position"
            );
            intake.ack(&source, position(2)).expect("ack answers");
            intake.ack(&source, position(1)).expect("ack answers");
            assert_eq!(
                intake.acked(&source),
                position(2),
                "acked gives the highest acknowledged position"
            );

            let before = intake
                .read(&source, Position::START, 4)
                .expect("read answers");
            intake.fail_next_reads(&source, 2);
            for _ in 0..2 {
                let failed = intake.read(&source, Position::START, 4);
                assert_eq!(
                    failed.map_err(|error| error.kind()),
                    Err(PortErrorKind::Unavailable),
                    "an armed read fails"
                );
            }
            assert_eq!(
                intake.read(&source, Position::START, 4),
                Ok(before),
                "a failed read changes nothing"
            );
            assert_eq!(
                intake.acked(&source),
                position(2),
                "a failed read keeps the ack"
            );
            assert_eq!(
                intake.delivered_through(&source, position(4)),
                (1..=4).map(key).collect::<Vec<_>>(),
                "a failed read keeps the log"
            );

            let other = SourceId::new("other").expect("a valid source");
            intake.fail_next_reads(&other, 1);
            assert_eq!(
                intake
                    .read(&other, Position::START, 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Unavailable),
                "a source with no push fails an armed read"
            );
            let read = intake
                .read(&other, Position::START, 4)
                .expect("read answers");
            assert_eq!(
                (read.deliveries(), read.position()),
                (&[][..], Position::START),
                "the failure was one shot and changed nothing"
            );
            assert_eq!(
                intake
                    .read(&source, Position::START, 4)
                    .map(|batch| batch.position()),
                Ok(position(4)),
                "the failure stays on its source"
            );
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
