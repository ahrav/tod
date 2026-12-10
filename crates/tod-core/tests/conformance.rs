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

    mod compute {
        use tod_core::ports::compute::{Compute, InMemoryCompute, Instance, conformance};
        use tod_core::records::{TaskId, Timestamp};

        #[test]
        fn in_memory() {
            let compute = InMemoryCompute::default();
            let until = Timestamp::from_millis(60_000);
            let [a, b, c, d] = [1, 2, 3, 4].map(|n| {
                TaskId::mint(Timestamp::from_millis(5), n).expect("a time inside the id range")
            });
            assert_eq!(
                compute.release(Instance::new(u64::MAX)),
                Ok(()),
                "release answers Ok for a handle never provisioned"
            );
            let first = compute.provision(a, until).expect("provision answers");
            assert_eq!(first, Instance::new(1), "handles are numbered from 1");
            assert_eq!(compute.release(first), Ok(()), "release answers");
            let next = compute.provision(a, until).expect("provision answers");
            assert_eq!(next, Instance::new(2), "a released handle is not reused");
            assert_eq!(compute.release(next), Ok(()), "release answers");
            conformance(&compute, [a, b], until);
            conformance(&compute, [c, d], until);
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
            let scope = ScopeId::mint(at, 9).expect("a time inside the id range");
            let compartment = CompartmentId::of(scope);
            let kind = EffectKind::new("comment").expect("a valid label");
            let operation = |n: u128, to: &DestinationId, payload: &[u8]| {
                let serves =
                    Serves::Finding(SubjectId::mint(at, n).expect("a time inside the id range"));
                let id = OperationId::derive(compartment, serves, &kind, to);
                let hash = ContentHash::of(payload);
                let task = TaskId::mint(at, n).expect("a time inside the id range");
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
                let (entropy, again) = (InMemoryEntropy::new(seed), InMemoryEntropy::new(seed));
                conformance(&entropy, Some(&again));
                conformance(&InMemoryEntropy::new(seed), None);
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

    mod failure_bundles {
        use tod_core::ports::failure_bundles::{
            BundleKey, FailureBundle, InMemoryFailureBundles, conformance,
        };
        use tod_core::records::Locator;

        #[test]
        fn in_memory() {
            let bundles = InMemoryFailureBundles::default();
            let artifacts = ["artifacts/run-7/trace", "artifacts/run-7/log"]
                .map(|path| Locator::new(path).expect("a valid locator"));
            let bundle = |key: &str, seed: u64| {
                let (build, invariant) = ("build-7".to_owned(), "i2".to_owned());
                FailureBundle::new(
                    BundleKey::new(key),
                    build,
                    seed,
                    invariant,
                    artifacts.to_vec(),
                )
            };
            bundles.prepare(bundle("bundle-1", 1));
            bundles.prepare(bundle("bundle-2", 5));
            bundles.prepare(bundle("bundle-1", 63));
            let unknown = BundleKey::new("bundle-3");
            conformance(&bundles, &bundle("bundle-1", 63), &unknown);
            conformance(&bundles, &bundle("bundle-2", 5), &unknown);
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
            let subjects = vec![
                SubjectId::mint(at, 1).expect("a time inside the id range"),
                SubjectId::mint(at, 2).expect("a time inside the id range"),
            ];
            let (correlation, task) = (
                CorrelationId::mint(at, 3).expect("a time inside the id range"),
                TaskId::mint(at, 4).expect("a time inside the id range"),
            );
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

    mod memory {
        use tod_core::ports::memory::{InMemoryMemory, Memory, conformance};
        use tod_core::records::{
            Claim, ClaimId, CompartmentId, RunId, ScopeId, Statement, SubjectId, Timestamp,
        };

        #[test]
        fn in_memory() {
            let memory = InMemoryMemory::default();
            conformance(&memory, 1);
            conformance(&memory, 2);
            let at = Timestamp::from_millis(5);
            let mint = "a time inside the id range";
            let scope = ScopeId::mint(at, 1).expect(mint);
            let subject = SubjectId::mint(at, 1).expect(mint);
            let claims = [9, 3, 5].map(|n| {
                Claim::new(
                    ClaimId::mint(at, n).expect(mint),
                    subject,
                    Statement::new("an ordered claim").expect("a valid statement"),
                    RunId::mint(at, 1).expect(mint),
                    false,
                    scope,
                    CompartmentId::of(scope),
                    at,
                )
            });
            for claim in &claims {
                assert_eq!(memory.remember(claim), Ok(()), "remember answers");
            }
            let [nine, three, five] = claims;
            assert_eq!(
                memory.recall(CompartmentId::of(scope), subject),
                Ok(vec![three, five, nine]),
                "claims are recalled in id order"
            );
        }
    }

    mod model_access {
        use tod_core::ports::model_access::{InMemoryModelAccess, conformance};

        #[test]
        fn in_memory() {
            let model = InMemoryModelAccess::default();
            conformance(&model, [b"first\0\xff request", b"second request"], 1);
            conformance(&model, [b"first\0\xff request", b"second request"], 2);
        }
    }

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

            let scope = ScopeId::mint(later, 1).expect("a time inside the id range");
            let kind = SubjectKind::new("finding").expect("a valid label");
            let plain = |draw: u128| {
                let id = SubjectId::mint(later, draw).expect("a time inside the id range");
                Subject::new(id, kind.clone(), scope, CompartmentId::of(scope), later)
            };
            let subject = |draw: u128| Record::Subject(plain(draw));
            let put = |record: &Record| Transaction::new().put(record.clone(), Expect::Absent);

            {
                let (first, second) = (subject(1), subject(2));
                let missing = TaskId::mint(later, 3).expect("a time inside the id range");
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
                assert_eq!(
                    CommitError::Invalid.to_string(),
                    "invalid transaction",
                    "a commit error displays its kind"
                );
            }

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
                let origin = Ok(Timestamp::from_millis(0));
                let rule = "commits of records created later leave the store clock alone";
                assert_eq!(observer.now(), origin, "{rule}");
                let text = format!("{observer:?}");
                assert!(
                    !text.contains("finding"),
                    "a handle's Debug shows no record"
                );
                let rows: Vec<Versioned> = landed
                    .iter()
                    .map(|record| Versioned::new(record.clone(), 1))
                    .collect();
                let snapshot = observer.scan(RecordKind::Subject).expect("scan answers");
                assert_eq!(snapshot, rows, "the observer reads every landed row");
                let mut renamed = plain(10);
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
                let mut after_rows = rows.clone();
                after_rows.push(Versioned::new(after.clone(), 1));
                after_rows.sort_by_key(|row| row.record().key());
                let rule = "a killed handle scans a later commit of another handle";
                assert_eq!(worker.scan(RecordKind::Subject), Ok(after_rows), "{rule}");
                assert_eq!(observer.now(), origin, "{rule}");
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
                    assert_eq!(
                        observer.scan(RecordKind::Subject),
                        Ok(snapshot.clone()),
                        "a refused commit changes no row"
                    );
                }
                assert_eq!(worker.commits(), 2, "a refused commit is not counted");
            }

            {
                let observer = InMemoryRecordStore::new();
                let held = subject(30);
                let rule = "the observer stores a row";
                assert_eq!(observer.commit(put(&held)), Ok(()), "{rule}");
                let never = subject(31);
                let missing = TaskId::mint(later, 3).expect("a time inside the id range");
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
                let rows = || observer.scan(RecordKind::Subject).expect("scan answers");
                let first = observer.worker();
                first.kill_after(0);
                assert!(!first.killed(), "arming alone kills nothing");
                let before = rows();
                assert_eq!(
                    first.commit(put(&never)),
                    Err(CommitError::Unavailable),
                    "the first is refused"
                );
                assert_eq!(rows(), before, "the refused commit changed no row");
                assert_eq!(
                    (first.commits(), first.killed()),
                    (0, true),
                    "nothing applied, the kill refused"
                );
                for (transaction, _) in failing() {
                    let doomed = observer.worker();
                    doomed.kill_after(0);
                    let before = rows();
                    assert_eq!(
                        doomed.commit(transaction),
                        Err(CommitError::Unavailable),
                        "the kill is judged before the transaction"
                    );
                    assert_eq!(rows(), before, "the refused commit changed no row");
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
                let before = rows();
                assert_eq!(
                    counted.commit(put(&subject(32))),
                    Err(CommitError::Unavailable),
                    "the second is refused"
                );
                assert!(counted.killed(), "the kill refused a commit");
                assert_eq!(rows(), before, "the refused commit changed no row");
                let late = observer.worker();
                for draw in [33, 34] {
                    let rule = "a commit before the kill lands";
                    assert_eq!(late.commit(put(&subject(draw))), Ok(()), "{rule}");
                }
                late.kill_after(1);
                assert!(!late.killed(), "arming alone kills nothing");
                let before = rows();
                assert_eq!(
                    late.commit(put(&subject(35))),
                    Err(CommitError::Unavailable),
                    "a limit below the applied count refuses the next commit"
                );
                assert_eq!(rows(), before, "the refused commit changed no row");
                assert_eq!(
                    (late.commits(), late.killed()),
                    (2, true),
                    "the earlier commits count toward the limit"
                );
                let quiet = observer.worker();
                quiet.kill_after(2);
                let rule = "an empty commit counts";
                assert_eq!(quiet.commit(Transaction::new()), Ok(()), "{rule}");
                assert_eq!(quiet.commits(), 1, "{rule}");
                let guard = Transaction::new().check(held.key(), Expect::Version(1));
                let rule = "a guard-only commit counts";
                assert_eq!(quiet.commit(guard), Ok(()), "{rule}");
                assert_eq!(quiet.commits(), 2, "{rule}");
                let before = rows();
                assert_eq!(
                    quiet.commit(put(&subject(36))),
                    Err(CommitError::Unavailable),
                    "commits without puts spend the limit"
                );
                assert_eq!(rows(), before, "the refused commit changed no row");
                let rearmed = observer.worker();
                rearmed.kill_after(0);
                rearmed.kill_after(1);
                let rule = "a limit replaced before the kill fires holds";
                assert_eq!(rearmed.commit(put(&subject(37))), Ok(()), "{rule}");
                rearmed.kill_after(2);
                assert!(
                    !rearmed.killed(),
                    "a reached limit replaced before a refusal kills nothing"
                );
                assert_eq!(rearmed.commit(put(&subject(38))), Ok(()), "{rule}");
                assert_eq!(
                    rearmed.commit(put(&subject(39))),
                    Err(CommitError::Unavailable),
                    "the replaced limit counts every applied commit of the handle"
                );
                assert_eq!((rearmed.commits(), rearmed.killed()), (2, true), "{rule}");
            }
        }
    }

    mod router {
        use tod_core::ports::router::{InMemoryRouter, conformance};
        use tod_core::records::{
            CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId,
            EventKind, ScopeId, SourceId, SubjectId, TaskId, Timestamp,
        };

        #[test]
        fn in_memory() {
            let router = InMemoryRouter;
            let at = Timestamp::from_millis(5);
            let mint = "a time inside the id range";
            let scope = ScopeId::mint(at, 1).expect(mint);
            let delivery = DeliveryId::new(
                SourceId::new("conformance").expect("a valid source"),
                DeliveryKey::new("router-1").expect("a valid key"),
            );
            let mut unbound = Event::new(
                EventId::mint(at, 1).expect(mint),
                delivery,
                EventKind::new("conformance").expect("a valid label"),
                ContentHash::of(b"router event"),
                scope,
                CompartmentId::of(scope),
                at,
            );
            unbound.subjects.push(SubjectId::mint(at, 1).expect(mint));
            let task = TaskId::mint(at, 1).expect(mint);
            let correlation = CorrelationId::mint(at, 1).expect(mint);
            conformance(&router, &unbound, task, correlation);
        }
    }

    mod runner {
        use tod_core::ports::runner::{InMemoryRunner, conformance};
        use tod_core::records::{TaskId, Timestamp};

        #[test]
        fn in_memory() {
            let runner = InMemoryRunner::default();
            let tasks = [1, 2].map(|n| {
                TaskId::mint(Timestamp::from_millis(5), n).expect("a time inside the id range")
            });
            conformance(&runner, tasks, 1);
            conformance(&runner, tasks, 2);
        }
    }

    mod sandbox {
        use tod_core::ports::sandbox::{InMemorySandbox, conformance};

        #[test]
        fn in_memory() {
            let sandbox = InMemorySandbox::default();
            conformance(&sandbox, [b"first\0\xff request", b"second request"], 1);
            conformance(&sandbox, [b"first\0\xff request", b"second request"], 2);
        }
    }

    mod search {
        use tod_core::ports::search::{InMemorySearch, Search, conformance};
        use tod_core::records::{CompartmentId, Key, ScopeId, SubjectId, Timestamp};

        #[test]
        fn in_memory() {
            let search = InMemorySearch::default();
            conformance(&search, 1);
            conformance(&search, 2);
            let at = Timestamp::from_millis(5);
            let mint = "a time inside the id range";
            let compartment = CompartmentId::of(ScopeId::mint(at, 1).expect(mint));
            let [nine, three, five] =
                [9, 3, 5].map(|n| Key::Subject(SubjectId::mint(at, n).expect(mint)));
            for key in [&nine, &three, &five] {
                let indexed = search.index(compartment, key.clone(), "an ordered text");
                assert_eq!(indexed, Ok(()), "index answers");
            }
            assert_eq!(
                search.query(compartment, "ordered", 8),
                Ok(vec![three, five, nine]),
                "a query gives keys in key order"
            );
        }
    }

    mod secrets {
        use tod_core::ports::secrets::{InMemorySecrets, Secret, conformance};
        use tod_core::records::{ScopeId, Timestamp};

        #[test]
        fn in_memory() {
            let secrets = InMemorySecrets::default();
            let at = Timestamp::from_millis(5);
            let [scope, other, third] =
                [1, 2, 3].map(|n| ScopeId::mint(at, n).expect("a time inside the id range"));
            let secret = Secret::new(b"s3cret\0".to_vec());
            let peer = Secret::new(b"s3cret\0 of a third scope".to_vec());
            let backup = Secret::new(b"backup bytes".to_vec());
            secrets.set(scope, "token", Secret::new(b"first".to_vec()));
            secrets.set(scope, "backup", backup.clone());
            secrets.set(scope, "token", secret.clone());
            secrets.set(third, "token", peer.clone());
            secrets.set(other, "other-token", Secret::new(b"other".to_vec()));
            conformance(&secrets, scope, ["token", "other-token"], &secret, other);
            conformance(&secrets, third, ["token", "other-token"], &peer, other);
            conformance(&secrets, scope, ["backup", "other-token"], &backup, other);
            assert_eq!(
                format!("{secret:?}"),
                "Secret(..)",
                "Debug shows no byte of a secret"
            );
        }
    }

    mod task_engine {
        use tod_core::ports::task_engine::{InMemoryTaskEngine, TaskEngine, conformance};
        use tod_core::records::{FencingToken, TaskId, Timestamp, WorkerId};

        #[test]
        fn in_memory() {
            let engine = InMemoryTaskEngine::default();
            let at = Timestamp::from_millis(5);
            let mint = "a time inside the id range";
            let [a, b, c, d, third] = [1, 2, 3, 4, 5].map(|n| TaskId::mint(at, n).expect(mint));
            conformance(&engine, [a, b], 1);
            conformance(&engine, [c, d], 2);
            let worker = WorkerId::mint(at, 1).expect(mint);
            for _ in 0..2 {
                assert_eq!(
                    engine.claim(third, worker),
                    Ok(Some(FencingToken::new(1).expect("a valid token"))),
                    "the holder's claims return token 1"
                );
            }
        }
    }

    mod tracker {
        use tod_core::ports::tracker::{InMemoryTracker, Item, ItemKey, conformance};

        #[test]
        fn in_memory() {
            let tracker = InMemoryTracker::default();
            let item = |key: &str, state: &str| {
                let labels = vec!["triaged".to_owned(), "bug".to_owned()];
                let comments = vec!["please retest".to_owned(), "fixed in review".to_owned()];
                Item::new(ItemKey::new(key), state.to_owned(), labels, comments)
            };
            tracker.prepare(item("item-1", "open"));
            tracker.prepare(item("item-2", "open"));
            tracker.prepare(item("item-1", "closed"));
            let unknown = ItemKey::new("item-3");
            conformance(&tracker, &item("item-1", "closed"), &unknown);
            conformance(&tracker, &item("item-2", "open"), &unknown);
        }
    }

    mod version_control {
        use tod_core::ports::version_control::{
            Change, ChangeKey, InMemoryVersionControl, conformance,
        };
        use tod_core::records::CommitId;

        #[test]
        fn in_memory() {
            let version_control = InMemoryVersionControl::default();
            let change = |key: &str, commit: &str| {
                let commit = CommitId::new(commit).expect("a valid commit");
                let reviews = vec!["request changes".to_owned(), "approve".to_owned()];
                Change::new(ChangeKey::new(key), "kernel".to_owned(), commit, reviews)
            };
            version_control.prepare(change("change-1", "c0ffee"));
            version_control.prepare(change("change-2", "facade"));
            version_control.prepare(change("change-1", "decade"));
            let unknown = ChangeKey::new("change-3");
            conformance(&version_control, &change("change-1", "decade"), &unknown);
            conformance(&version_control, &change("change-2", "facade"), &unknown);
        }
    }

    mod work_queue {
        use tod_core::ports::work_queue::{InMemoryWorkQueue, WorkQueue, conformance};
        use tod_core::records::{TaskId, Timestamp};

        #[test]
        fn in_memory() {
            let queue = InMemoryWorkQueue::default();
            assert_eq!(queue.next(), Ok(None), "a new queue holds no task");
            let tasks = [9, 3, 5].map(|n| {
                TaskId::mint(Timestamp::from_millis(n), 0).expect("a time inside the id range")
            });
            for task in tasks.iter().chain(&tasks[..1]) {
                queue.push(*task);
            }
            conformance(&queue, &tasks);
            queue.push(tasks[0]);
            conformance(&queue, &tasks[..1]);
            for task in tasks.iter().chain(&tasks[..1]) {
                queue.push(*task);
            }
            let drawn: Vec<_> = (0..4).map(|_| queue.next()).collect();
            let [nine, three, five] = tasks.map(|task| Ok(Some(task)));
            assert_eq!(
                drawn,
                vec![three, five, nine, Ok(None)],
                "tasks come out in id order, each once"
            );
        }
    }
}
