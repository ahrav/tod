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
            CompartmentId, ContentHash, DestinationId, EffectKind, Operation, OperationId,
            OperationState, Receipt, ScopeId, Serves, SubjectId, TaskId, Timestamp,
        };

        #[test]
        fn in_memory() {
            let destination = InMemoryDestination::new();
            let tracker = DestinationId::new("tracker").expect("a valid destination");
            let mail = DestinationId::new("mail").expect("a valid destination");
            let payloads: [&[u8]; 2] = [b"first\0\xff wording\r\n", b"second wording"];
            for (to, run) in [(&tracker, 1), (&mail, 2)] {
                let observe = |id: OperationId| -> Vec<Vec<u8>> {
                    let writes = destination.writes(to);
                    let held = writes.iter().filter(|write| write.operation_id() == id);
                    held.map(|write| write.payload().to_vec()).collect()
                };
                conformance(&destination, to, payloads, &observe, run);
            }

            let at = Timestamp::from_millis(9);
            let scope = ScopeId::mint(at, 9);
            let compartment = CompartmentId::of(scope);
            let kind = EffectKind::new("comment").expect("a valid label");
            let operation = |n: u128, to: &DestinationId, payload: &[u8]| {
                let serves = Serves::Finding(SubjectId::mint(at, n));
                let id = OperationId::derive(compartment, serves, &kind, to);
                let hash = ContentHash::of(payload);
                let task = TaskId::mint(at, n);
                let mut operation =
                    Operation::new(id, task, hash, to.clone(), scope, compartment, at);
                operation.state = OperationState::Dispatched;
                operation
            };
            let reworded = |operation: &Operation, payload: &[u8]| {
                let mut operation = operation.clone();
                operation.payload_hash = ContentHash::of(payload);
                operation
            };
            let receipt = |n: u8| Receipt::new(&format!("receipt-{n}")).expect("a valid receipt");
            let held = |destination: &InMemoryDestination, to: &DestinationId| {
                let writes = destination.writes(to);
                let held = writes.iter().map(|write| {
                    let payload = write.payload().to_vec();
                    (write.operation_id(), payload, write.receipt().clone())
                });
                held.collect::<Vec<_>>()
            };
            let fresh = InMemoryDestination::new();
            let (lost, dropped, both) = (
                operation(1, &tracker, b"lost"),
                operation(2, &tracker, b"resent"),
                operation(3, &mail, b"both"),
            );
            let lost_write = (lost.id, b"lost".to_vec(), receipt(1));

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
            assert_eq!(
                held(&fresh, &tracker),
                std::slice::from_ref(&lost_write),
                "a lost response still holds the write"
            );
            assert_eq!(
                fresh.lookup(&lost),
                Ok(Some(receipt(1))),
                "lookup finds the write a lost response kept"
            );
            assert_eq!(
                fresh.deliver(&lost, b"lost"),
                Ok(receipt(1)),
                "the shot was consumed, and the held write answers"
            );
            assert_eq!(
                fresh.deliver(&reworded(&lost, b"other"), b"other"),
                Ok(receipt(1)),
                "a redelivery with other bytes returns the first receipt"
            );
            assert_eq!(
                held(&fresh, &tracker),
                std::slice::from_ref(&lost_write),
                "a redelivery keeps the first payload"
            );

            fresh.drop_next_request();
            assert_eq!(
                fresh.lookup(&lost),
                Ok(Some(receipt(1))),
                "lookup ignores an armed drop"
            );
            let dropped_error = fresh
                .deliver(&dropped, b"resent")
                .expect_err("the request is dropped");
            assert_eq!(
                dropped_error, lost_error,
                "a dropped request returns the same error"
            );
            assert_eq!(
                held(&fresh, &tracker),
                std::slice::from_ref(&lost_write),
                "a dropped request keeps nothing"
            );
            assert_eq!(
                fresh.lookup(&dropped),
                Ok(None),
                "lookup finds nothing a dropped request sent"
            );
            assert_eq!(
                fresh.deliver(&dropped, b"resent"),
                Ok(receipt(2)),
                "the shot was consumed, and the resend writes"
            );
            let tracker_writes = vec![lost_write, (dropped.id, b"resent".to_vec(), receipt(2))];

            for arm in [
                InMemoryDestination::lose_next_response,
                InMemoryDestination::drop_next_request,
            ] {
                arm(&fresh);
                let attempt = reworded(&lost, b"overwrite");
                assert_eq!(
                    fresh
                        .deliver(&attempt, b"overwrite")
                        .map_err(|error| error.kind()),
                    Err(PortErrorKind::OutcomeUnknown),
                    "a shot fails a delivery to an id that holds a write"
                );
                assert_eq!(
                    held(&fresh, &tracker),
                    tracker_writes,
                    "a shot on a held id keeps its write"
                );
                assert_eq!(
                    fresh.lookup(&lost),
                    Ok(Some(receipt(1))),
                    "a shot on a held id keeps its receipt"
                );
            }

            fresh.lose_next_response();
            fresh.drop_next_request();
            assert_eq!(
                fresh.deliver(&both, b"both").map_err(|error| error.kind()),
                Err(PortErrorKind::OutcomeUnknown),
                "one call consumes both shots"
            );
            assert!(
                fresh.writes(&mail).is_empty(),
                "a dropped request wins over a lost response"
            );
            assert_eq!(
                fresh.lookup(&both),
                Ok(None),
                "lookup finds nothing a dropped request sent"
            );
            assert_eq!(
                fresh.deliver(&both, b"both"),
                Ok(receipt(3)),
                "no shot is left"
            );

            assert_eq!(
                fresh.sends(&tracker),
                vec![
                    lost.id, lost.id, lost.id, dropped.id, dropped.id, lost.id, lost.id
                ],
                "sends lists every deliver call to a destination, lost and dropped ones included"
            );
            assert_eq!(
                fresh.sends(&mail),
                vec![both.id, both.id],
                "sends keeps destinations apart"
            );
            assert_eq!(
                held(&fresh, &tracker),
                tracker_writes,
                "writes holds the first write for each id, with its payload and receipt"
            );
            assert_eq!(
                held(&fresh, &mail),
                [(both.id, b"both".to_vec(), receipt(3))],
                "writes keeps destinations apart, and receipts count the writes held"
            );
        }
    }

    mod entropy {
        use tod_core::ports::entropy::{Entropy, InMemoryEntropy, conformance};

        #[test]
        fn in_memory() {
            let draws = |seed: u64| {
                let entropy = InMemoryEntropy::new(seed);
                (0..64).map(|_| entropy.next_u128()).collect::<Vec<_>>()
            };
            for seed in [0, 1, 63, u64::MAX] {
                conformance(&InMemoryEntropy::new(seed));
                assert_eq!(draws(seed), draws(seed), "one seed gives one sequence");
                let mut distinct = draws(seed);
                distinct.sort_unstable();
                distinct.dedup();
                assert_eq!(distinct.len(), 64, "the draws of one sequence differ");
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
            assert_ne!(draws(1), draws(2), "two seeds give two sequences");
            for bit in [32, 48, 63] {
                assert_ne!(
                    draws(0),
                    draws(1 << bit),
                    "a seed's high bits change its sequence"
                );
            }
        }
    }

    mod intake {
        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::intake::{
            Arrival, Batch, COMMIT_BOUND, InMemoryIntake, Intake, conformance,
        };
        use tod_core::records::{
            CorrelationId, DeliveryKey, EventKind, Position, SourceId, SubjectId, TaskId, Timestamp,
        };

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
            let kind = EventKind::new("case").expect("a valid label");
            let arrival = |n: u8| Arrival::new(key(n), kind.clone(), Vec::new(), vec![n]);
            let fields = |batch: Result<Batch, PortError>| {
                batch.map(|batch| (batch.arrivals().to_vec(), batch.position()))
            };
            let untouched = SourceId::new("untouched").expect("a valid source");
            assert_eq!(
                fields(intake.read(&untouched, position(7), 4)),
                Ok((Vec::new(), position(7))),
                "a source with no push reads empty at the read's own position"
            );
            assert_eq!(
                fields(intake.read(&source, Position::START, 4)),
                Ok((Vec::new(), Position::START)),
                "a source with no push reads as an empty log at the start"
            );
            assert_eq!(intake.acked(&source), Position::START, "no ack yet");
            assert_eq!(
                intake.delivered_through(&source, position(3)),
                Vec::new(),
                "a source with no push has delivered nothing"
            );

            let at = Timestamp::from_millis(3);
            let subjects = vec![SubjectId::mint(at, 1), SubjectId::mint(at, 2)];
            let (correlation, task) = (CorrelationId::mint(at, 3), TaskId::mint(at, 4));
            let full = Arrival::new(key(1), kind.clone(), subjects.clone(), b"full".to_vec())
                .with_correlation_id(correlation)
                .with_task(task);
            let plain = arrival(2);
            for read in [&full, &plain] {
                assert_eq!(read.kind(), &kind, "an arrival keeps its kind");
            }
            assert_eq!(
                (full.key(), full.subjects(), full.payload()),
                (&key(1), &subjects[..], &b"full"[..]),
                "an arrival keeps its key, subjects and payload"
            );
            assert_eq!(
                (full.correlation_id(), full.task()),
                (Some(correlation), Some(task)),
                "an arrival keeps the correlation id and task the source knows"
            );
            assert_eq!(
                (plain.subjects(), plain.correlation_id(), plain.task()),
                (&[][..], None, None),
                "an arrival without them carries none"
            );

            assert_eq!(
                intake.push(&source, full.clone()),
                position(1),
                "the first push takes 1"
            );
            for n in 2..=4 {
                assert_eq!(
                    intake.push(&source, arrival(n)),
                    position(u64::from(n)),
                    "push numbers the deliveries from 1"
                );
            }
            assert_eq!(
                fields(intake.read(&source, Position::START, 1)),
                Ok((vec![full], position(1))),
                "a read returns the arrival as pushed"
            );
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
            let past = intake.read(&source, position(3), 4).expect("read answers");
            intake.fail_next_reads(&source, 2);
            for after in [position(3), position(4)] {
                let failed = intake.read(&source, after, 4);
                assert_eq!(
                    failed.map_err(|error| error.kind()),
                    Err(PortErrorKind::Unavailable),
                    "an armed read fails"
                );
            }
            assert_eq!(
                intake.acked(&source),
                position(2),
                "a failed read keeps the ack"
            );
            assert_eq!(
                intake.read(&source, Position::START, 4),
                Ok(before.clone()),
                "a failed read changes nothing"
            );
            assert_eq!(
                intake.read(&source, position(3), 4),
                Ok(past),
                "a failed read past the ack changes nothing"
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
                    .read(&source, Position::START, 4)
                    .map(|batch| batch.position()),
                Ok(position(4)),
                "the failure stays on its source"
            );
            assert_eq!(
                intake
                    .read(&other, Position::START, 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Unavailable),
                "a source with no push fails an armed read"
            );
            assert_eq!(
                fields(intake.read(&other, Position::START, 4)),
                Ok((Vec::new(), Position::START)),
                "the failure was one shot and changed nothing"
            );

            intake.fail_next_reads(&source, 3);
            intake.fail_next_reads(&source, 1);
            assert_eq!(
                intake
                    .read(&source, Position::START, 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Unavailable),
                "a re-armed source fails its next read"
            );
            assert_eq!(
                intake.read(&source, Position::START, 4),
                Ok(before.clone()),
                "a second call replaces the count the first armed"
            );
            intake.fail_next_reads(&source, 2);
            intake.fail_next_reads(&source, 0);
            assert_eq!(
                intake.read(&source, Position::START, 4),
                Ok(before),
                "a count of 0 disarms the source"
            );

            let ahead = SourceId::new("ahead").expect("a valid source");
            intake.ack(&ahead, position(2)).expect("ack answers");
            assert_eq!(
                intake.acked(&ahead),
                position(2),
                "an ack past the last delivery is recorded as given"
            );
            for n in 1..=3 {
                intake.push(&ahead, arrival(n));
            }
            assert_eq!(
                fields(intake.read(&ahead, Position::START, 4)),
                Ok((vec![arrival(3)], position(3))),
                "an ack past the last delivery covers the later pushes it reaches"
            );
            assert_eq!(
                intake.delivered_through(&ahead, position(3)),
                (1..=3).map(key).collect::<Vec<_>>(),
                "the covered pushes still stand in the log"
            );
            intake.ack(&source, position(6)).expect("ack answers");
            intake.push(&source, arrival(5));
            intake.push(&source, arrival(6));
            intake.push(&source, arrival(7));
            assert_eq!(
                fields(intake.read(&source, Position::START, 4)),
                Ok((vec![arrival(7)], position(7))),
                "an ack past the tail of a populated source covers the pushes it reaches"
            );

            let repeats = SourceId::new("repeats").expect("a valid source");
            for (n, expected) in [(5, 1), (3, 2), (5, 3), (1, 4)] {
                assert_eq!(
                    intake.push(&repeats, arrival(n)),
                    position(expected),
                    "a pending key pushed again takes the next position"
                );
            }
            assert_eq!(
                intake.delivered_through(&repeats, position(3)),
                vec![key(5), key(3), key(5)],
                "the keys through a position, in push order, a repeat included"
            );
            assert_eq!(
                fields(intake.read(&repeats, Position::START, 3)),
                Ok((vec![arrival(5), arrival(3), arrival(5)], position(3))),
                "one read returns both pending deliveries of one key, in push order"
            );
            assert_eq!(
                fields(intake.read(&repeats, position(1), 2)),
                Ok((vec![arrival(3), arrival(5)], position(3))),
                "a read after the first delivery of a key returns the second"
            );
            intake.ack(&repeats, position(4)).expect("ack answers");
            assert_eq!(
                intake.push(&repeats, arrival(3)),
                position(5),
                "an acknowledged key pushed again is a new delivery"
            );
            assert_eq!(
                fields(intake.read(&repeats, Position::START, 4)),
                Ok((vec![arrival(3)], position(5))),
                "the new delivery of an acknowledged key is read"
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
