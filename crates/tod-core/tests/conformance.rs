#[path = "support/retrieval_set.rs"]
#[allow(dead_code, reason = "each test binary uses a part of the loader")]
mod retrieval_set;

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

        #[test]
        fn ticking() {
            let clock = InMemoryClock::ticking(Timestamp::from_millis(1_000));
            assert_eq!(
                [clock.now(), clock.now(), clock.now()],
                [1_000, 1_001, 1_002].map(Timestamp::from_millis),
                "a ticking clock reads its start, then one millisecond more at each reading"
            );
            clock.set(Timestamp::from_millis(1_002));
            let after_set = clock.now();
            clock.advance(5);
            assert_eq!(
                [after_set, clock.now()],
                [1_003, 1_009].map(Timestamp::from_millis),
                "a set to a returned reading repeats no millisecond, and an advance moves the next reading"
            );
            conformance(&clock);
            clock.set(Timestamp::from_millis(u64::MAX - 1));
            assert_eq!(
                [clock.now(), clock.now(), clock.now()],
                [u64::MAX - 1, u64::MAX, u64::MAX].map(Timestamp::from_millis),
                "a ticking clock saturates at the largest time"
            );
            conformance(&clock);
        }
    }

    mod compute {
        use tod_core::port_error::PortErrorKind;
        use tod_core::ports::compute::{
            Compute, InMemoryCompute, Instance, LiveInstance, conformance,
        };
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

            let instance = compute.provision(a, until).expect("provision answers");
            let live = LiveInstance { instance, until };
            assert_eq!(compute.held(a), Ok(vec![live]), "held lists the instance");
            assert_eq!(compute.held(b), Ok(vec![]), "held lists only the owner's");
            assert_eq!(
                compute.live(),
                vec![(a, live)],
                "live lists it with its owner"
            );
            compute.reap(Timestamp::from_millis(59_999));
            assert_eq!(
                compute.held(a),
                Ok(vec![live]),
                "reap before until ends nothing"
            );
            assert_eq!(
                compute.live(),
                vec![(a, live)],
                "reap before until ends nothing"
            );
            compute.reap(until);
            assert_eq!(
                compute.held(a),
                Ok(vec![]),
                "reap at until ends the instance"
            );
            assert_eq!(compute.live(), vec![], "reap at until ends the instance");
            assert_eq!(
                compute.release(instance),
                Ok(()),
                "releasing an ended instance answers Ok"
            );

            let inside = Timestamp::from_millis(60_500);
            let instance = compute.provision(a, inside).expect("provision answers");
            let live = LiveInstance {
                instance,
                until: inside,
            };
            compute.reap(Timestamp::from_millis(60_499));
            assert_eq!(
                compute.held(a),
                Ok(vec![live]),
                "reap one millisecond before a limit inside a second ends nothing"
            );
            compute.reap(inside);
            assert_eq!(
                compute.held(a),
                Ok(vec![]),
                "reap at a limit inside a second ends the instance"
            );

            let [late, early, other] =
                [(a, 90_000), (a, 40_000), (b, 50_000)].map(|(owner, until)| {
                    let until = Timestamp::from_millis(until);
                    let instance = compute.provision(owner, until).expect("provision answers");
                    LiveInstance { instance, until }
                });
            assert_eq!(
                compute.held(a),
                Ok(vec![late, early]),
                "held lists each instance with its own limit, in handle order"
            );
            assert_eq!(
                compute.live(),
                vec![(a, late), (a, early), (b, other)],
                "live lists every instance with its owner and limit, in handle order"
            );
            compute.reap(Timestamp::from_millis(39_999));
            assert_eq!(
                compute.held(a),
                Ok(vec![late, early]),
                "reap reads the time it is given, after a reap at a later time too"
            );
            assert_eq!(
                format!("{compute:?}"),
                "InMemoryCompute { .. }",
                "Debug formats no field"
            );
            compute.reap(Timestamp::from_millis(60_001));
            assert_eq!(
                compute.held(a),
                Ok(vec![late]),
                "reap past an instance's until ends it and leaves one whose until is later"
            );
            assert_eq!(compute.live(), vec![(a, late)], "only the later one lives");
            assert_eq!(compute.release(late.instance), Ok(()), "release answers");
            let mark = other.instance;

            compute.answer_unknown_once();
            compute.answer_unknown_once();
            assert_eq!(compute.held(a), Ok(vec![]), "the owner holds nothing");
            assert_eq!(
                compute.release(Instance::new(u64::MAX)),
                Ok(()),
                "release answers"
            );
            compute.reap(Timestamp::from_millis(0));
            assert_eq!(compute.live(), vec![], "no instance is live");
            assert_eq!(
                compute.provision(a, until).map_err(|error| error.kind()),
                Err(PortErrorKind::OutcomeUnknown),
                "the arm waits for the next provision behind a held read, a release, a reap and a live read"
            );
            let lost = compute.held(a).expect("held answers");
            assert_eq!(
                lost.len(),
                1,
                "the instance of the unknown provision stands"
            );
            assert_eq!(lost[0].until, until, "it carries the requested limit");
            assert!(
                lost[0].instance > mark,
                "it takes a handle above every handle issued before it"
            );
            let next = compute
                .provision(a, until)
                .expect("the next provision answers, after two calls of the control too");
            assert!(
                next > lost[0].instance,
                "the next provision takes another handle"
            );
            for instance in [lost[0].instance, next] {
                assert_eq!(compute.release(instance), Ok(()), "release answers");
            }
            assert_eq!(compute.live(), vec![], "every instance is released");
        }
    }

    mod connector {
        use tod_core::ports::connector::{
            Connector, Cover, Fault, Freshness, InMemoryConnector, Read, Revision, Stage, Window,
            conformance,
        };
        use tod_core::records::{ConnectorName, Locator, Timestamp};
        use tod_core::retention::Content;

        const fn at(millis: u64) -> Timestamp {
            Timestamp::from_millis(millis)
        }

        fn scripted() -> InMemoryConnector {
            InMemoryConnector::new(ConnectorName::new("scripted").expect("a label"))
        }

        fn stage(connector: &InMemoryConnector) -> impl Fn(Stage) + '_ {
            move |stage| match stage {
                Stage::Point {
                    resource,
                    at,
                    bytes,
                } => connector.hold(resource, at, bytes),
                Stage::Clock(at) => connector.set_clock(at),
                Stage::Fault(fault) => connector.fail(fault),
            }
        }

        fn locator(text: &str) -> Locator {
            Locator::new(text).expect("a short locator")
        }

        fn read(resource: &str, window: Option<(u64, u64)>) -> Read {
            let window = window.map(|(from, to)| Window::new(at(from), at(to)).expect("from < to"));
            let resource = locator(resource);
            Read { resource, window }
        }

        #[test]
        fn in_memory() {
            for run in [1, u64::MAX] {
                let connector = InMemoryConnector::new(ConnectorName::new("canary1z").unwrap());
                let previous = std::cell::Cell::new(at(0));
                let apply = stage(&connector);
                conformance(
                    &connector,
                    &|event| {
                        if let Stage::Clock(time) = &event {
                            assert!(previous.replace(*time) < *time, "staged clock must advance");
                        }
                        apply(event);
                    },
                    run,
                );
            }
            let faults = [Fault::Denied, Fault::Down, Fault::InPart, Fault::Lag];
            for fault in [None].into_iter().chain(faults.map(Some)) {
                let connector = scripted();
                connector.set_clock(at(1_000));
                connector.hold(locator("r"), at(400), b"a".to_vec());
                connector.hold(locator("s"), at(300), b"b".to_vec());
                if let Some(fault) = fault {
                    connector.fail(fault);
                }
                let (windowed, plain) = (read("r", Some((10, 500))), read("s", None));
                let first = connector.read(&windowed);
                connector.set_clock(at(2_000));
                let second = connector.read(&plain);
                let third = connector.read(&plain);
                let stated =
                    [&first, &second].map(|answer| (answer.reference(), answer.observed()));
                let message = format!(
                    "each answer states the reference asked and the time set, under {fault:?}"
                );
                assert_eq!(
                    stated,
                    [(&locator("r"), at(1_000)), (&locator("s"), at(2_000))],
                    "{message}"
                );
                let message = format!("a read with no window states none, under {fault:?}");
                assert_eq!(second.window(), None, "{message}");
                let message = format!("an equal read returns an equal answer, under {fault:?}");
                assert_eq!(second, third, "{message}");
                let message = format!("the log holds every read in call order, under {fault:?}");
                assert_eq!(
                    connector.reads(),
                    [windowed, plain.clone(), plain],
                    "{message}"
                );
            }
            let connector = scripted();
            let revision = |name: &str| {
                let answer = connector.read(&read(name, None));
                answer
                    .revision()
                    .map(|revision| revision.as_str().to_owned())
            };
            let message = "a resource never held states the count 0";
            assert_eq!(revision("q").as_deref(), Some("scripted@0"), "{message}");
            connector.hold(locator("r"), at(10), b"a".to_vec());
            let once = revision("r");
            let message = "the revision holds the count of holds";
            assert_eq!(once.as_deref(), Some("scripted@1"), "{message}");
            assert_eq!(revision("r"), once, "a read moves no revision");
            connector.hold(locator("s"), at(10), b"b".to_vec());
            let message = "a hold for another resource moves no revision";
            assert_eq!(revision("r"), once, "{message}");
            connector.hold(locator("r"), at(5), b"c".to_vec());
            let message = "one more hold states another revision";
            assert_eq!(revision("r").as_deref(), Some("scripted@2"), "{message}");
            let windowed = connector.read(&read("r", Some((6, 11))));
            let stated = (
                windowed.revision().map(Revision::as_str),
                windowed.content(),
            );
            let message = "a read of a window states the count of every hold";
            assert_eq!(
                stated,
                (Some("scripted@2"), Some(&Content::new(b"a".to_vec()))),
                "{message}"
            );
            let connector = scripted();
            for (time, text) in [(20, "a"), (30, "d"), (20, "b"), (25, "c")] {
                connector.hold(locator("r"), at(time), text.as_bytes().to_vec());
            }
            connector.fail(Fault::InPart);
            let readings = |window| {
                let answer = connector.read(&read("r", window));
                (answer.cover(), answer.window(), answer.content().cloned())
            };
            let part = Cover::Part(Freshness::Unstated);
            let held = |text: &[u8]| Some(Content::new(text.to_vec()));
            let half = (part, Window::new(at(10), at(26)), held(b"abc"));
            let message = "in part, a read states the first half of its window, rounded up";
            assert_eq!(readings(Some((10, 41))), half, "{message}");
            let even = (part, Window::new(at(10), at(25)), held(b"ab"));
            let message = "in part, an even span states its exact half, open at its end";
            assert_eq!(readings(Some((10, 40))), even, "{message}");
            let message = "in part, a window of one millisecond is stated whole";
            assert_eq!(
                readings(Some((20, 21))).1,
                Window::new(at(20), at(21)),
                "{message}"
            );
            let message = "in part, a read with no window holds every point and states none";
            assert_eq!(readings(None), (part, None, held(b"abcd")), "{message}");
            let revision = connector.read(&read("r", None)).revision().cloned();
            let message = "in part, the revision holds the count of holds";
            assert_eq!(
                revision.as_ref().map(Revision::as_str),
                Some("scripted@4"),
                "{message}"
            );
            let connector = scripted();
            connector.fail(Fault::Lag);
            let never = connector.read(&read("q", None));
            let stated = (
                never.observed(),
                never.revision().map(Revision::as_str),
                never.content(),
            );
            let message =
                "the clock reads 0 until set, and a lag over a resource never held is empty";
            assert_eq!(
                stated,
                (at(0), Some("scripted@0"), held(b"").as_ref()),
                "{message}"
            );
            for (time, text) in [(10, "a"), (30, "b"), (20, "c")] {
                connector.hold(locator("r"), at(time), text.as_bytes().to_vec());
            }
            let behind = connector.read(&read("r", None));
            let stated = (behind.revision().map(Revision::as_str), behind.content());
            let message = "a lag states the revision and the content before the last hold";
            assert_eq!(
                stated,
                (Some("scripted@2"), held(b"ab").as_ref()),
                "{message}"
            );
            let (one, other) = (scripted(), scripted());
            assert!(other.reads().is_empty(), "a new connector's log is empty");
            other.hold(locator("r"), at(10), b"a".to_vec());
            let before = other.read(&read("r", None));
            let (windowed, plain) = (read("r", Some((5, 6))), read("r", None));
            let _ = one.read(&windowed);
            one.hold(locator("r"), at(20), b"z".to_vec());
            one.set_clock(at(9_000));
            one.fail(Fault::Denied);
            let _ = one.read(&plain);
            let message = "a control call keeps the connector's own log";
            assert_eq!(one.reads(), [windowed, plain.clone()], "{message}");
            let message = "a control call on one connector changes no answer of another";
            assert_eq!(other.read(&plain), before, "{message}");
            let message = "a control call on one connector changes no log of another";
            assert_eq!(other.reads(), [plain.clone(), plain], "{message}");
        }

        #[test]
        fn suite_stages_its_last_clock_at_the_largest_time_under_the_largest_run() {
            let connector = scripted();
            conformance(&connector, &stage(&connector), u64::MAX);
            let last = connector.read(&read("r", None));
            assert_eq!(
                last.observed(),
                at(u64::MAX),
                "the suite keeps room for its two clocks under the largest run"
            );
        }
    }

    mod destination {
        use std::sync::Mutex;

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::destination::{
            Destination, InMemoryDestination, conformance, conformance_shared,
        };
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
            // The third pass runs both suites again over the tracker's held writes, each under a run of its own.
            for (to, run, shared_run) in [(&tracker, 1, 3), (&mail, 2, 4), (&tracker, 5, 6)] {
                let observe = |id: OperationId| -> Vec<Vec<u8>> {
                    let writes = destination.writes(to);
                    let held = writes.iter().filter(|write| write.operation_id() == id);
                    held.map(|write| write.payload().to_vec()).collect()
                };
                conformance(&destination, to, payloads, &observe, run);
                // In-memory workers share one destination value, so its two handles are that value twice.
                conformance_shared(
                    &destination,
                    &destination,
                    to,
                    payloads,
                    &observe,
                    shared_run,
                );
            }

            // `alone` isolates the sends and writes that the checks below expect from `conformance`.
            let alone = InMemoryDestination::new();
            for (to, run) in [(&tracker, 1), (&mail, 2)] {
                let observe = |id: OperationId| -> Vec<Vec<u8>> {
                    let writes = alone.writes(to);
                    let held = writes.iter().filter(|write| write.operation_id() == id);
                    held.map(|write| write.payload().to_vec()).collect()
                };
                conformance(&alone, to, payloads, &observe, run);
            }

            let at = Timestamp::from_millis(9);
            let scope = ScopeId::mint(at, 9).expect("a time inside the id range");
            let compartment = CompartmentId::of(scope);
            let kind = EffectKind::new("comment").expect("a valid label");
            let operation = |n: u128, to: &DestinationId, payload: &[u8]| {
                let serves =
                    Serves::Finding(SubjectId::mint(at, n).expect("a time inside the id range"));
                let task = TaskId::mint(at, n).expect("a time inside the id range");
                let id = OperationId::derive(compartment, task, serves, &kind, to);
                let hash = ContentHash::of(payload);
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

            for (to, [early, late]) in [(&tracker, [1, 2]), (&mail, [3, 4])] {
                let sends = alone.sends(to);
                let first = *sends.first().expect("the suite sends to each destination");
                let second = *sends.last().expect("the suite sends to each destination");
                assert_eq!(
                    sends,
                    [first, first, second],
                    "sends at {to:?} holds the suite's first id twice and its second once, in call order"
                );
                assert_ne!(first, second, "the suite sends two operation ids to {to:?}");
                assert_eq!(
                    held(&alone, to),
                    [
                        (first, payloads[0].to_vec(), receipt(early)),
                        (second, payloads[0].to_vec(), receipt(late)),
                    ],
                    "writes at {to:?} holds one write for each id the suite sent, with the first payload and a receipt counted across destinations"
                );
            }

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

            let mut misfiled = lost.clone();
            misfiled.destination = mail.clone();
            let stops = |call: &dyn Fn()| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).is_err()
            };
            assert!(
                stops(&|| drop(fresh.lookup(&misfiled))),
                "lookup stops at a record whose destination differs from its held write's"
            );
            assert!(
                stops(&|| drop(fresh.deliver(&misfiled, b"lost"))),
                "deliver stops at a record whose destination differs from its held write's"
            );
            fresh.drop_next_request();
            assert!(
                stops(&|| drop(fresh.deliver(&misfiled, b"lost"))),
                "deliver stops at a misfiled record with a drop armed"
            );
            assert_eq!(
                held(&fresh, &tracker),
                tracker_writes,
                "a misfiled record leaves the held write at its own destination"
            );
            assert_eq!(
                held(&fresh, &mail),
                [(both.id, b"both".to_vec(), receipt(3))],
                "a misfiled record writes nothing at the other destination"
            );
            assert_eq!(
                fresh.sends(&mail),
                vec![both.id, both.id, lost.id, lost.id],
                "sends lists each misfiled deliver call under the destination it names"
            );
            assert_eq!(
                fresh.deliver(&reworded(&lost, b"later"), b"later"),
                Ok(receipt(1)),
                "the misfiled call consumed the drop, and a retry at the held write's own destination returns its receipt"
            );
        }

        #[test]
        #[should_panic(expected = "the other handle finds the write")]
        fn shared_suite_refuses_two_separate_stores() {
            let (first, second) = (InMemoryDestination::new(), InMemoryDestination::new());
            let tracker = DestinationId::new("tracker").expect("a valid destination");
            let observe = |id: OperationId| -> Vec<Vec<u8>> {
                let writes = first.writes(&tracker);
                let held = writes.iter().filter(|write| write.operation_id() == id);
                held.map(|write| write.payload().to_vec()).collect()
            };
            conformance_shared(&first, &second, &tracker, [b"one", b"two"], &observe, 5);
        }

        /// `OwnSight::lookup` consults the shared store only for ids passed to this handle's `deliver`.
        struct OwnSight<'a> {
            store: &'a InMemoryDestination,
            delivered: Mutex<Vec<OperationId>>,
        }

        impl Destination for OwnSight<'_> {
            fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
                let mut delivered = self.delivered.lock().expect("no holder panicked");
                delivered.push(operation.id);
                self.store.deliver(operation, payload)
            }

            fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
                let delivered = self.delivered.lock().expect("no holder panicked");
                if !delivered.contains(&operation.id) {
                    return Ok(None);
                }
                self.store.lookup(operation)
            }
        }

        #[test]
        #[should_panic(expected = "the first handle finds the other's write")]
        fn shared_suite_refuses_a_first_handle_that_sees_only_its_own_writes() {
            let store = InMemoryDestination::new();
            let first = OwnSight {
                store: &store,
                delivered: Mutex::new(Vec::new()),
            };
            let tracker = DestinationId::new("tracker").expect("a valid destination");
            let observe = |id: OperationId| -> Vec<Vec<u8>> {
                let writes = store.writes(&tracker);
                let held = writes.iter().filter(|write| write.operation_id() == id);
                held.map(|write| write.payload().to_vec()).collect()
            };
            conformance_shared(&first, &store, &tracker, [b"one", b"two"], &observe, 9);
        }

        /// Race faults act on ids a worker thread wrote first.
        #[derive(Clone, Copy, PartialEq)]
        enum Fault {
            None,
            /// The first `lookup` call behind the destination's first delivery answers `None` when it asks for
            /// the delivered id. Every other `lookup` answers from the held writes.
            LookupFindsNone,
            /// A `deliver` under a held id stores a second write and returns the first write's receipt.
            SecondWrite,
            /// A `deliver` under a held id from a thread other than the id's writer replaces the held payload
            /// and returns the held receipt.
            OverwriteOnRetry,
            /// A `deliver` from another thread under a worker's write stores a second write and returns the
            /// held receipt.
            SecondWriteInRace,
            /// A `deliver` from another thread under a worker's write returns a receipt of its own.
            OwnReceiptInRace,
            /// A worker's `deliver` under the building thread's write returns another receipt.
            OtherReceiptOnRetry,
            /// `lookup` answers `None` for a worker's write.
            LookupMissesRaced,
        }

        struct ControlWrite {
            id: OperationId,
            payload: Vec<u8>,
            receipt: Receipt,
            writer: std::thread::ThreadId,
        }

        /// `Faulty` uses `fault` to select the `Destination` behavior under test.
        struct Faulty {
            fault: Fault,
            maker: std::thread::ThreadId,
            writes: Mutex<Vec<ControlWrite>>,
            /// The id of the destination's first delivery until the next `lookup` call takes it.
            missing: Mutex<Option<OperationId>>,
        }

        impl Faulty {
            fn judged(fault: Fault) {
                let destination = Self {
                    fault,
                    maker: std::thread::current().id(),
                    writes: Mutex::new(Vec::new()),
                    missing: Mutex::new(None),
                };
                let tracker = DestinationId::new("tracker").expect("a valid destination");
                let observe = |id: OperationId| -> Vec<Vec<u8>> {
                    let writes = destination.writes.lock().expect("no holder panicked");
                    let held = writes.iter().filter(|write| write.id == id);
                    held.map(|write| write.payload.clone()).collect()
                };
                let payloads: [&[u8]; 2] = [b"one", b"two"];
                let shared = |run| {
                    conformance_shared(
                        &destination,
                        &destination,
                        &tracker,
                        payloads,
                        &observe,
                        run,
                    );
                };
                match fault {
                    Fault::None => {
                        conformance(&destination, &tracker, payloads, &observe, 7);
                        shared(8);
                    }
                    Fault::LookupFindsNone | Fault::SecondWrite => {
                        conformance(&destination, &tracker, payloads, &observe, 7);
                    }
                    _ => shared(7),
                }
            }
        }

        impl Destination for Faulty {
            fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
                let mut writes = self.writes.lock().expect("no holder panicked");
                let caller = std::thread::current().id();
                let text = format!("receipt-{}", writes.len() + 1);
                let fresh = Receipt::new(&text).expect("a valid receipt");
                let write = |receipt: &Receipt| ControlWrite {
                    id: operation.id,
                    payload: payload.to_vec(),
                    receipt: receipt.clone(),
                    writer: caller,
                };
                let Some(at) = writes.iter().position(|write| write.id == operation.id) else {
                    if self.fault == Fault::LookupFindsNone && writes.is_empty() {
                        *self.missing.lock().expect("no holder panicked") = Some(operation.id);
                    }
                    writes.push(write(&fresh));
                    return Ok(fresh);
                };
                let (writer, held) = (writes[at].writer, writes[at].receipt.clone());
                let raced = writer != self.maker && caller != writer;
                let retried = writer == self.maker && caller != self.maker;
                match self.fault {
                    Fault::OverwriteOnRetry if caller != writer => {
                        writes[at].payload = payload.to_vec();
                    }
                    Fault::SecondWrite => writes.push(write(&held)),
                    Fault::SecondWriteInRace if raced => writes.push(write(&held)),
                    Fault::OwnReceiptInRace if raced => return Ok(fresh),
                    Fault::OtherReceiptOnRetry if retried => {
                        return Ok(Receipt::new("retry").expect("a valid receipt"));
                    }
                    _ => {}
                }
                Ok(held)
            }

            fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
                let missing = self.missing.lock().expect("no holder panicked").take();
                if missing == Some(operation.id) {
                    return Ok(None);
                }
                let writes = self.writes.lock().expect("no holder panicked");
                let held = writes.iter().find(|write| write.id == operation.id);
                let missed = |write: &&ControlWrite| {
                    self.fault == Fault::LookupMissesRaced && write.writer != self.maker
                };
                Ok(held
                    .filter(|write| !missed(write))
                    .map(|write| write.receipt.clone()))
            }
        }

        #[test]
        fn suite_passes_the_control_destination_with_no_fault() {
            Faulty::judged(Fault::None);
        }

        #[test]
        #[should_panic(expected = "lookup finds the write")]
        fn suite_refuses_a_lookup_that_finds_no_write() {
            Faulty::judged(Fault::LookupFindsNone);
        }

        #[test]
        #[should_panic(expected = "a second delivery keeps the first write")]
        fn suite_refuses_a_second_write_under_one_id() {
            Faulty::judged(Fault::SecondWrite);
        }

        #[test]
        #[should_panic(expected = "concurrent retries keep the original payload")]
        fn shared_suite_refuses_overwrite_on_concurrent_retry() {
            Faulty::judged(Fault::OverwriteOnRetry);
        }

        #[test]
        #[should_panic(expected = "concurrent retries return the original receipt")]
        fn shared_suite_refuses_another_receipt_on_retry() {
            Faulty::judged(Fault::OtherReceiptOnRetry);
        }

        #[test]
        #[should_panic(expected = "of round 1 get one receipt")]
        fn shared_suite_refuses_two_receipts_in_a_race() {
            Faulty::judged(Fault::OwnReceiptInRace);
        }

        #[test]
        #[should_panic(expected = "of round 1 hold one write of one payload")]
        fn shared_suite_refuses_a_second_write_in_a_race() {
            Faulty::judged(Fault::SecondWriteInRace);
        }

        #[test]
        #[should_panic(expected = "each handle finds the one write of round 1")]
        fn shared_suite_refuses_a_lookup_that_misses_a_raced_write() {
            Faulty::judged(Fault::LookupMissesRaced);
        }

        #[test]
        #[should_panic(expected = "8 overlapping deliveries under id")]
        fn shared_suite_counts_the_deliveries_of_a_refused_race() {
            Faulty::judged(Fault::OwnReceiptInRace);
        }

        #[test]
        fn shared_suite_draws_its_first_finding_from_its_run() {
            let store = InMemoryDestination::new();
            let tracker = DestinationId::new("tracker").expect("a valid destination");
            let observe = |id: OperationId| -> Vec<Vec<u8>> {
                let writes = store.writes(&tracker);
                let held = writes.iter().filter(|write| write.operation_id() == id);
                held.map(|write| write.payload().to_vec()).collect()
            };
            conformance_shared(&store, &store, &tracker, [b"one", b"two"], &observe, 8);
            let (at, mint) = (Timestamp::from_millis(0), "time 0 lies inside the id range");
            let compartment = CompartmentId::of(ScopeId::mint(at, 0x8_0000).expect(mint));
            let task = TaskId::mint(at, 0x8_0001).expect(mint);
            let kind = EffectKind::new("conformance-shared").expect("a valid label");
            let finding = Serves::Finding(SubjectId::mint(at, 0x8_0003).expect(mint));
            let first = OperationId::derive(compartment, task, finding, &kind, &tracker);
            assert_eq!(
                store.sends(&tracker)[0],
                first,
                "the first finding takes the draw 3 behind the scope's and the two tasks'"
            );
        }

        /// One `deliver` or `lookup` call as a `Recording` handle received it. For `lookup`, `payload` is empty.
        struct Call {
            verb: &'static str,
            side: usize,
            id: OperationId,
            task: TaskId,
            hash: ContentHash,
            payload: Vec<u8>,
        }

        /// `Recording` logs each `deliver` and `lookup` before forwarding the call to `store`.
        struct Recording<'a> {
            side: usize,
            store: &'a InMemoryDestination,
            calls: &'a Mutex<Vec<Call>>,
        }

        impl Recording<'_> {
            fn note(&self, verb: &'static str, operation: &Operation, payload: &[u8]) {
                self.calls.lock().expect("no holder panicked").push(Call {
                    verb,
                    side: self.side,
                    id: operation.id,
                    task: operation.task,
                    hash: operation.payload_hash,
                    payload: payload.to_vec(),
                });
            }
        }

        impl Destination for Recording<'_> {
            fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
                self.note("deliver", operation, payload);
                self.store.deliver(operation, payload)
            }

            fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
                self.note("lookup", operation, &[]);
                self.store.lookup(operation)
            }
        }

        #[test]
        fn shared_suite_delivers_the_calls_its_rules_name() {
            let store = InMemoryDestination::new();
            let calls = Mutex::new(Vec::new());
            let handle = |side| Recording {
                side,
                store: &store,
                calls: &calls,
            };
            let tracker = DestinationId::new("tracker").expect("a valid destination");
            let payloads: [&[u8]; 2] = [b"one", b"two"];
            let observe = |id: OperationId| -> Vec<Vec<u8>> {
                let writes = store.writes(&tracker);
                let held = writes.iter().filter(|write| write.operation_id() == id);
                held.map(|write| write.payload().to_vec()).collect()
            };
            conformance_shared(&handle(0), &handle(1), &tracker, payloads, &observe, 8);

            let calls = calls.into_inner().expect("no holder panicked");
            let step = |call: &Call| (call.verb, call.side, call.id);
            let (prefix, rounds) = calls.split_at(7);
            let (first, reverse) = (prefix[1].id, prefix[5].id);
            assert_eq!(
                prefix.iter().map(step).collect::<Vec<_>>(),
                [
                    ("lookup", 1, first),
                    ("deliver", 0, first),
                    ("lookup", 1, first),
                    ("deliver", 1, first),
                    ("lookup", 0, reverse),
                    ("deliver", 1, reverse),
                    ("lookup", 0, reverse)
                ],
                "in sequence, each lookup of an id comes once before its first delivery and once after it"
            );
            assert_eq!(
                rounds.len(),
                33 * 10,
                "33 rounds of eight deliveries and two lookups"
            );
            for round in rounds.chunks(10) {
                let id = round[0].id;
                assert!(
                    round[..8].iter().all(|call| call.verb == "deliver"),
                    "a round starts with its eight deliveries"
                );
                assert_eq!(
                    round[8..].iter().map(step).collect::<Vec<_>>(),
                    [("lookup", 0, id), ("lookup", 1, id)],
                    "each handle looks the round's id up after the race"
                );
            }
            let delivered: Vec<&Call> =
                calls.iter().filter(|call| call.verb == "deliver").collect();
            let (sequential, concurrent) = delivered.split_at(3);
            let (retries, raced) = concurrent.split_at(8);
            let sent = |call: &&Call| (call.side, call.id, call.payload.clone());
            assert_eq!(
                sequential.iter().map(sent).collect::<Vec<_>>(),
                [
                    (0, first, b"one".to_vec()),
                    (1, first, b"two".to_vec()),
                    (1, reverse, b"one".to_vec())
                ],
                "in sequence, each handle delivers once under one id with a payload of its own, then the other handle alone writes a second id"
            );
            assert_ne!(
                first, reverse,
                "the second sequential id is an id of its own"
            );
            let tasks = [sequential[0].task, sequential[1].task];
            assert_ne!(tasks[0], tasks[1], "the two handles deliver for two tasks");
            for side in [0, 1] {
                assert_eq!(
                    retries.iter().filter(|call| call.side == side).count(),
                    4,
                    "each handle retries the held write four times"
                );
            }
            assert!(
                retries
                    .iter()
                    .all(|call| call.id == first && call.payload == b"two"),
                "both handles retry the known write with different bytes from the original"
            );
            for call in &delivered {
                assert_eq!(
                    call.task, tasks[call.side],
                    "each handle delivers records of one task"
                );
                assert_eq!(
                    call.hash,
                    ContentHash::of(&call.payload),
                    "each record names the payload it is delivered with"
                );
            }

            assert_eq!(raced.len(), 32 * 8, "32 ids take eight deliveries each");
            let mut ids = vec![first, reverse];
            let mut earlier: Option<[Vec<u8>; 2]> = None;
            for round in raced.chunks(8) {
                let id = round[0].id;
                assert!(
                    round.iter().all(|call| call.id == id),
                    "the eight deliveries of a round share one id"
                );
                assert!(!ids.contains(&id), "each round has an id of its own");
                ids.push(id);
                let sent = [0, 1].map(|side| {
                    let mut own = round.iter().filter(|call| call.side == side);
                    let payload = &own.next().expect("a handle delivers in each round").payload;
                    assert!(
                        own.clone().all(|call| call.payload == *payload),
                        "a handle's deliveries of one round carry one payload"
                    );
                    assert_eq!(own.count(), 3, "a handle delivers four times in a round");
                    payload.clone()
                });
                assert!(
                    sent.iter()
                        .all(|payload| payloads.contains(&payload.as_slice())),
                    "the deliveries carry the caller's payloads"
                );
                assert_ne!(
                    sent[0], sent[1],
                    "the two handles deliver different payloads under one id"
                );
                if let Some(earlier) = earlier {
                    assert_eq!(
                        [&earlier[1], &earlier[0]],
                        [&sent[0], &sent[1]],
                        "the handles' payloads swap from one id to the next"
                    );
                }
                earlier = Some(sent);
            }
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
                intake
                    .read(&untouched, position(7), 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Refused),
                "a source with no push refuses a read after a position it never reached"
            );
            for n in 1..=8 {
                intake.push(&untouched, arrival(n));
            }
            assert_eq!(
                fields(intake.read(&untouched, Position::START, 8)),
                Ok(((1..=8).map(arrival).collect(), position(8))),
                "a refused read hides none of the later pushes"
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
            assert_eq!(
                intake
                    .read(&source, position(5), 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Refused),
                "a populated source refuses a read after a position past its last delivery"
            );
            assert_eq!(
                fields(intake.read(&source, position(4), 4)),
                Ok((Vec::new(), position(4))),
                "a read after the last delivery is empty and keeps the position"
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
            intake.fail_next_reads(&other, 1);
            assert_eq!(
                intake
                    .read(&other, position(5), 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Unavailable),
                "an armed read fails before its position is checked"
            );
            assert_eq!(
                intake
                    .read(&other, position(5), 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Refused),
                "the armed failure took its one count"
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
            for after in [Position::START, position(2)] {
                assert_eq!(
                    fields(intake.read(&ahead, after, 4)),
                    Ok((Vec::new(), position(2))),
                    "a read at or below an ack past the last delivery is empty at the ack"
                );
            }
            assert_eq!(
                intake
                    .read(&ahead, position(3), 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Refused),
                "a read after both the last delivery and the ack is refused"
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

            let three = SourceId::new("three").expect("a valid source");
            for n in 1..=3 {
                intake.push(&three, arrival(n));
            }
            let page = intake
                .read(&three, Position::START, 2)
                .expect("read answers");
            assert_eq!(
                (page.arrivals().to_vec(), page.position()),
                (vec![arrival(1), arrival(2)], position(2)),
                "a bounded read ends at its last arrival"
            );
            assert_eq!(
                fields(intake.read(&three, page.position(), 2)),
                Ok((vec![arrival(3)], position(3))),
                "a read resumed at a bounded read's position returns the rest"
            );
            assert_eq!(
                intake
                    .read(&three, position(5), 4)
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Refused),
                "a populated source refuses a read past its last delivery"
            );
            for n in 4..=6 {
                intake.push(&three, arrival(n));
            }
            assert_eq!(
                fields(intake.read(&three, Position::START, 8)),
                Ok(((1..=6).map(arrival).collect(), position(6))),
                "a refused read on a populated source hides none of the later pushes"
            );

            let start = position(2);
            assert_eq!(
                Batch::new(start, Vec::new())
                    .map(|batch| (batch.arrivals().to_vec(), batch.position())),
                Some((Vec::new(), start)),
                "an empty batch keeps its start"
            );
            assert_eq!(
                Batch::new(
                    start,
                    vec![(position(4), arrival(1)), (position(9), arrival(2))]
                )
                .map(|batch| (batch.arrivals().to_vec(), batch.position())),
                Some((vec![arrival(1), arrival(2)], position(9))),
                "a batch with rising positions ends at its last arrival, gaps allowed"
            );
            for entries in [
                vec![(start, arrival(1))],
                vec![(Position::START, arrival(1))],
                vec![(position(3), arrival(1)), (position(3), arrival(2))],
                vec![(position(5), arrival(1)), (position(4), arrival(2))],
            ] {
                assert_eq!(
                    Batch::new(start, entries),
                    None,
                    "a batch refuses a position at or below its start or below the one before"
                );
            }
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
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        use tod_core::ports::model_access::{Forwarded, ProviderRequest, conformance_forward};
        use tod_core::ports::model_access::{
            InMemoryModelAccess, ModelAccess, ModelError, ModelFault, ModelRequest, Sent,
            conformance, conformance_calls, conformance_offsets,
        };
        use tod_core::records::{CorrelationId, InstructionVersion, ModelVersion, Timestamp};

        #[test]
        fn in_memory_answers_offsets_out_of_shape_within_the_quote() {
            let model = ModelVersion::new("model-1").unwrap();
            let instructions = InstructionVersion::new("instructions-1").unwrap();
            let request = ModelRequest {
                prompt: b"first\0\xff request",
                breakpoints: &[5, 10],
                model: &model,
                instructions: &instructions,
                max_output: 8,
            };
            let adapter = InMemoryModelAccess::default();
            conformance_offsets(&adapter, &request, 1);
            let logged: Vec<Vec<u64>> = adapter
                .calls()
                .into_iter()
                .map(|sent| sent.breakpoints)
                .collect();
            let shapes = [
                vec![],
                vec![1, 16],
                vec![15, 0],
                vec![16, 0],
                vec![15, 15],
                vec![0, 15],
            ];
            assert_eq!(logged, shapes, "the suite sent each shape");

            // A second run over the same adapter is answered, since its ids differ from the first run's.
            conformance_offsets(&adapter, &request, 2);
            let ids: Vec<CorrelationId> = adapter
                .calls()
                .into_iter()
                .map(|sent| sent.correlation)
                .collect();
            let suite_id = |run: u128, draw: u128| {
                CorrelationId::mint(Timestamp::from_millis(0), (run << 16) | draw).unwrap()
            };
            let draws = [0x8100, 0x8101, 0x8102, 0x8103, 0x8104, 0x8105];
            let minted: Vec<CorrelationId> = [1, 2]
                .into_iter()
                .flat_map(|run| draws.map(|draw| suite_id(run, draw)))
                .collect();
            assert_eq!(
                ids, minted,
                "each run's ids hold the run above 16 bits of draw"
            );
        }

        #[test]
        fn in_memory() {
            // Each adapter value keeps its own acceptance history, so `fresh` can reuse run 1.
            let model = InMemoryModelAccess::default();
            conformance(&model, [b"first\0\xff request", b"second request"], 1);
            conformance(&model, [b"first\0\xff request", b"second request"], 2);
            let fresh = InMemoryModelAccess::default();
            conformance(&fresh, [b"first\0\xff request", b"second request"], 1);

            let models = ["model-1", "model-2"].map(|text| ModelVersion::new(text).unwrap());
            let instructions = InstructionVersion::new("instructions-1").unwrap();
            let first = ModelRequest {
                prompt: b"first\0\xff request",
                breakpoints: &[5, 10],
                model: &models[0],
                instructions: &instructions,
                max_output: 8,
            };
            let second = ModelRequest {
                prompt: b"second request",
                breakpoints: &[6, 13],
                model: &models[1],
                instructions: &instructions,
                max_output: 64,
            };
            conformance_calls(&model, [&first, &second], 3);
            conformance_calls(&model, [&first, &second], 4);

            let sent = |correlation, request: &ModelRequest<'_>| Sent {
                correlation,
                prompt: request.prompt.to_vec(),
                breakpoints: request.breakpoints.to_vec(),
                model: request.model.clone(),
                instructions: request.instructions.clone(),
                max_output: request.max_output,
            };
            let suite_id = |run: u128, draw| {
                CorrelationId::mint(Timestamp::from_millis(0), (run << 16) | draw).unwrap()
            };
            let expected: Vec<Sent> = [3, 4]
                .into_iter()
                .flat_map(|run| {
                    [
                        sent(suite_id(run, 0x8001), &second),
                        sent(suite_id(run, 0x8000), &first),
                        sent(suite_id(run, 0x8002), &first),
                    ]
                })
                .collect();
            assert_eq!(
                model.calls(),
                expected,
                "the log holds each sent call in order, and no spent call"
            );

            let mut draw = 0;
            let mut fresh_id = || {
                draw += 1;
                CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap()
            };
            let spent = suite_id(3, 0x8000);
            let quote = model.quote(first.model, first.prompt.len() as u64, first.max_output);
            // The fresh stand-in supplies the expected answer for `first` when `model` repeats the call after
            // scripted faults and spent calls.
            let unused = InMemoryModelAccess::default()
                .call(fresh_id(), &first)
                .expect("a fresh call answers");
            for fault in ModelFault::ALL {
                let scripted = ModelError::new(fault, &format!("scripted {}", fault.as_str()));
                let superseded = if fault == ModelFault::Server {
                    ModelFault::Unknown
                } else {
                    ModelFault::Server
                };
                model.fail_next(ModelError::new(superseded, "superseded"));
                model.fail_next(scripted.clone());
                assert_eq!(
                    model.quote(first.model, first.prompt.len() as u64, first.max_output),
                    quote
                );
                let logged = model.calls().len();
                let refused = model.call(spent, &second).unwrap_err();
                assert_eq!(refused.fault(), ModelFault::Invalid);
                assert_ne!(
                    refused, scripted,
                    "a spent call leaves the scripted fault armed"
                );
                assert_eq!(model.calls().len(), logged);
                let correlation = fresh_id();
                assert_eq!(
                    model.call(correlation, &first),
                    Err(scripted.clone()),
                    "quoting and rejecting a spent id leave the scripted fault armed"
                );
                let log = model.calls();
                assert_eq!(log.len(), logged + 1);
                assert_eq!(log.last(), Some(&sent(correlation, &first)));
                for request in [&first, &second] {
                    let repeat = model.call(correlation, request).unwrap_err();
                    assert_eq!(repeat.fault(), ModelFault::Invalid);
                    assert_ne!(repeat, scripted);
                }
                assert_eq!(model.calls().len(), logged + 1);
                assert_eq!(
                    model.call(fresh_id(), &first),
                    Ok(unused.clone()),
                    "the answer reads no earlier call, scripted fault or spent call"
                );
            }

            for seed in [0, 1, 63, u64::MAX] {
                let one = InMemoryModelAccess::new(seed)
                    .call(fresh_id(), &second)
                    .expect("a fresh call answers");
                let two = InMemoryModelAccess::new(seed)
                    .call(fresh_id(), &second)
                    .expect("a fresh call answers");
                assert_eq!(one, two, "seed {seed}: the answer reads no correlation id");
            }
            assert_eq!(
                InMemoryModelAccess::default()
                    .call(fresh_id(), &first)
                    .expect("a fresh call answers"),
                InMemoryModelAccess::new(0)
                    .call(fresh_id(), &first)
                    .expect("a fresh call answers")
            );
            let mut output = |seed| {
                InMemoryModelAccess::new(seed)
                    .call(fresh_id(), &second)
                    .unwrap()
                    .output
            };
            assert_ne!(output(0), output(1));

            let forward = InMemoryModelAccess::new(7);
            let backward = InMemoryModelAccess::new(7);
            let mut answer = |stand_in: &InMemoryModelAccess, request| {
                stand_in
                    .call(fresh_id(), request)
                    .expect("a fresh call answers")
            };
            let forward_first = answer(&forward, &first);
            let forward_second = answer(&forward, &second);
            let backward_second = answer(&backward, &second);
            let backward_first = answer(&backward, &first);
            assert_eq!(
                forward_first, backward_first,
                "the answer reads no call order"
            );
            assert_eq!(
                forward_second, backward_second,
                "the answer reads no call order"
            );

            // The adapter releases its lock before it runs the hook, so the hook's `calls` returns.
            let hooked = Arc::new(InMemoryModelAccess::default());
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (weak, observed) = (Arc::downgrade(&hooked), seen.clone());
            let (asked, len, limit) = (
                first.model.clone(),
                first.prompt.len() as u64,
                first.max_output,
            );
            hooked.on_call(Box::new(move || {
                let adapter = weak.upgrade().unwrap();
                let last = adapter.calls().last().map(|entry| entry.correlation);
                let quote = adapter.quote(&asked, len, limit);
                observed.lock().unwrap().push((last, quote));
            }));
            let in_flight = fresh_id();
            assert!(hooked.call(in_flight, &first).is_ok());
            let quote = hooked.quote(first.model, first.prompt.len() as u64, first.max_output);
            assert_eq!(*seen.lock().unwrap(), [(Some(in_flight), quote)]);
            assert!(hooked.call(in_flight, &first).is_err());
            assert_eq!(seen.lock().unwrap().len(), 1, "a spent call runs no hook");
            let again = fresh_id();
            assert!(hooked.call(again, &first).is_ok());
            let faulted = fresh_id();
            let scripted = ModelError::new(ModelFault::Server, "scripted for the hook");
            hooked.fail_next(scripted.clone());
            assert_eq!(hooked.call(faulted, &first), Err(scripted));
            assert_eq!(
                *seen.lock().unwrap(),
                [in_flight, again, faulted].map(|id| (Some(id), quote)),
                "the hook runs in each sent call, a faulted one among them"
            );
            let later = Arc::new(AtomicUsize::new(0));
            let counted_later = later.clone();
            hooked.on_call(Box::new(move || {
                counted_later.fetch_add(1, Ordering::SeqCst);
            }));
            assert!(hooked.call(fresh_id(), &second).is_ok());
            assert_eq!(
                (seen.lock().unwrap().len(), later.load(Ordering::SeqCst)),
                (3, 1),
                "a later hook replaces the first"
            );
        }

        #[test]
        fn in_memory_forwards_within_the_quote() {
            let model = ModelVersion::new("model-1").unwrap();
            let instructions = InstructionVersion::new("instructions-1").unwrap();
            let first = ProviderRequest {
                body: b"\xfffirst\0 body",
                model: &model,
                max_output: 8,
            };
            let second = ProviderRequest {
                body: b"\xfesecond body",
                model: &model,
                max_output: 64,
            };
            let call = ModelRequest {
                prompt: b"a prompt",
                breakpoints: &[],
                model: &model,
                instructions: &instructions,
                max_output: 8,
            };
            let adapter = InMemoryModelAccess::default();
            for run in [1, 2] {
                conformance_forward(&adapter, [&first, &second], &call, run);
            }
            let id = |run: u128, draw: u128| {
                CorrelationId::mint(Timestamp::from_millis(0), (run << 16) | draw).unwrap()
            };
            let sent = |correlation, request: &ProviderRequest<'_>| Forwarded {
                correlation,
                body: request.body.to_vec(),
                model: request.model.clone(),
                max_output: request.max_output,
            };
            let forwards = [1, 2].map(|run| {
                [
                    sent(id(run, 0x8201), &second),
                    sent(id(run, 0x8200), &first),
                    sent(id(run, 0x8203), &first),
                ]
            });
            assert_eq!(
                adapter.forwards(),
                forwards.concat(),
                "each run forwards three times, under ids of its own"
            );
            let calls = adapter.calls().into_iter().map(|sent| sent.correlation);
            assert_eq!(
                calls.collect::<Vec<_>>(),
                [1, 2].map(|run| id(run, 0x8202)),
                "each run calls once"
            );
        }
    }

    mod record_store {
        use tod_core::ports::record_store::{
            CommitError, DueIndex, Expect, Guard, InMemoryRecordStore, IndexEntry, PageLimit,
            PendingSummary, Record, RecordKind, RecordStore, TRANSACTION_BOUND, Transaction,
            Versioned, conformance, conformance_indexed, conformance_max_version,
        };
        use tod_core::records::{
            Alias, CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey,
            Event, EventId, EventKind, EventStatus, FencingToken, Key, SchemaVersion, ScopeId,
            SourceId, Subject, SubjectId, SubjectKind, TaskId, Timestamp, Trigger, Wait, WaitState,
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
                RecordKind::Spend,
                RecordKind::Connection,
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
            let at = |after: u64| Timestamp::from_millis(1_800_000_000_123 + after);
            let start = at(0);
            store.set(start);
            conformance(&store, &store.worker(), 1);
            conformance(&store, &store.worker(), 1 | 1 << 63);
            conformance(&store, &store.worker(), 2);
            for run in [3, 4] {
                let (other, stopped) = (store.worker(), store.worker());
                stopped.kill_after(0);
                let rule = "a handle armed before its first commit refuses it";
                assert_eq!(
                    stopped.commit(Transaction::new()),
                    Err(CommitError::Unavailable),
                    "{rule}"
                );
                assert!(stopped.killed(), "{rule}");
                conformance_indexed(&store, &other, &stopped, run);
            }
            let plant = |key: &Key, version| {
                let rule = "the fixture route finds the row the suite stored";
                assert!(store.set_version(key, version), "{rule}");
            };
            conformance_max_version(&store, &plant, 5);
            assert_eq!(
                store.now(),
                Ok(start),
                "commits and reads leave the clock alone"
            );

            let peer = store.worker();
            store.advance(5);
            let advanced = at(5);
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
            let later = at(105);
            peer.set(later);
            assert_eq!(store.now(), Ok(later), "every handle reads one clock");
            peer.advance(5);
            let rule = "advance on any handle moves the one clock";
            assert_eq!(store.now(), Ok(at(110)), "{rule}");
            store.advance(1 << 32);
            let far = at(110 + (1 << 32));
            assert_eq!(peer.now(), Ok(far), "advance moves the clock past 32 bits");
            store.advance(0);
            store.set(far);
            let rule = "advance by 0 and set to the current reading change nothing";
            assert_eq!(store.now(), Ok(far), "{rule}");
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
                let (first, second) = (subject(2), subject(1));
                let missing = TaskId::mint(later, 3).expect("a time inside the id range");
                let transaction = put(&first)
                    .check(second.key(), Expect::Absent)
                    .fence(missing, FencingToken::INITIAL)
                    .check(second.key(), Expect::Version(4))
                    .put(second.clone(), Expect::Version(4));
                let guards = [
                    Guard::Check(second.key(), Expect::Absent),
                    Guard::Fence(missing, FencingToken::INITIAL),
                    Guard::Check(second.key(), Expect::Version(4)),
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
                assert_eq!(transaction.len(), 5, "guards and puts count together");
                assert!(
                    !transaction.is_empty(),
                    "a transaction with puts is not empty"
                );
                assert!(Transaction::new().is_empty(), "a new transaction is empty");
                let guards = [
                    Transaction::new().check(second.key(), Expect::Absent),
                    Transaction::new().fence(missing, FencingToken::INITIAL),
                ];
                for transaction in guards {
                    let rule = "a transaction of one guard is not empty";
                    assert_eq!(
                        (transaction.len(), transaction.is_empty()),
                        (1, false),
                        "{rule}"
                    );
                }
                assert!(!transaction.is_valid(), "a check on a put key is invalid");
                let row = Versioned::new(first.clone(), 3);
                assert_eq!(row.version(), 3, "a row reads its version");
                let unstored = Versioned::new(first.clone(), 0);
                assert_eq!(unstored.version(), 0, "a row takes any version, 0 included");
                assert_eq!(row.into_record(), first, "a row gives back its record");
                let shown = [
                    (CommitError::Invalid, "invalid transaction".to_owned()),
                    (
                        CommitError::Unavailable,
                        "record store unavailable".to_owned(),
                    ),
                    (
                        CommitError::Conflict(first.key()),
                        format!("conflict on {:?}", first.key()),
                    ),
                    (
                        CommitError::Fenced(missing),
                        format!("fenced on {missing:?}"),
                    ),
                ];
                for (failure, text) in shown {
                    let rule = "a commit error displays its kind and what it names";
                    assert_eq!(failure.to_string(), text, "{rule}");
                }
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
                let shown = [
                    (text, "InMemoryRecordStore { handle: 0, .. }"),
                    (
                        format!("{worker:?}"),
                        "InMemoryRecordStore { handle: 1, .. }",
                    ),
                ];
                for (text, expected) in shown {
                    assert_eq!(text, expected, "a handle's Debug names its type and handle");
                }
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
                assert_eq!(
                    observer.get(&refused.key()),
                    Ok(None),
                    "the refused commit applied nothing"
                );
                for row in &rows {
                    let key = row.record().key();
                    let rule = "earlier commits stay";
                    assert_eq!(observer.get(&key), Ok(Some(row.clone())), "{rule}");
                    let rule = "a killed handle reads the landed rows";
                    assert_eq!(worker.get(&key), Ok(Some(row.clone())), "{rule}");
                }
                let rule = "a killed handle scans the landed rows";
                assert_eq!(worker.scan(RecordKind::Subject), Ok(snapshot), "{rule}");
                let rule = "a killed handle reads the clock";
                assert_eq!(worker.now(), origin, "{rule}");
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
                worker.advance(7);
                worker.set(Timestamp::from_millis(moved.as_millis() + 9));
                let rule = "the clock controls work through a killed handle";
                let reading = Timestamp::from_millis(moved.as_millis() + 9);
                assert_eq!(observer.now(), Ok(reading), "{rule}");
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
                let heir = worker.worker();
                let rule = "a handle made from a killed handle starts unarmed at zero commits";
                assert_eq!((heir.commits(), heir.killed()), (0, false), "{rule}");
                for draw in 16..19 {
                    assert_eq!(heir.commit(put(&subject(draw))), Ok(()), "{rule}");
                }
                assert_eq!((heir.commits(), heir.killed()), (3, false), "{rule}");
                heir.kill_after(3);
                let rule = "a handle made from a worker handle takes a kill of its own";
                let refused = heir.commit(put(&subject(19)));
                assert_eq!(refused, Err(CommitError::Unavailable), "{rule}");
                assert_eq!((heir.commits(), heir.killed()), (3, true), "{rule}");
            }

            {
                let observer = InMemoryRecordStore::new();
                let held = subject(30);
                let rule = "the observer stores a row";
                assert_eq!(observer.commit(put(&held)), Ok(()), "{rule}");
                let never = subject(31);
                let missing = TaskId::mint(later, 3).expect("a time inside the id range");
                let later_schema = SchemaVersion::INITIAL
                    .successor()
                    .expect("a later schema version");
                let failing = || {
                    [
                        (put(&held), CommitError::Conflict(held.key())),
                        (
                            Transaction::new().check(held.key(), Expect::Absent),
                            CommitError::Conflict(held.key()),
                        ),
                        (
                            Transaction::new().fence(missing, FencingToken::INITIAL),
                            CommitError::Fenced(missing),
                        ),
                        (
                            put(&never).put(never.clone(), Expect::Absent),
                            CommitError::Invalid,
                        ),
                        (
                            put(&Record::Subject(Subject {
                                schema_version: later_schema,
                                ..plain(41)
                            })),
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
                let rule = "the refused commit applied nothing";
                assert_eq!(observer.get(&never.key()), Ok(None), "{rule}");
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
                let reads = (
                    late.get(&held.key()).map(|row| row.is_some()),
                    late.scan(RecordKind::Subject).map(|rows| rows.is_empty()),
                    late.now().is_ok(),
                );
                let rule = "reads past the limit answer and kill nothing";
                assert_eq!(reads, (Ok(true), Ok(false), true), "{rule}");
                assert!(!late.killed(), "{rule}");
                let heir = late.worker();
                let rule = "a handle made from an armed handle is unarmed";
                assert_eq!(heir.commit(put(&subject(40))), Ok(()), "{rule}");
                assert_eq!((heir.commits(), heir.killed()), (1, false), "{rule}");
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
                let rule = "the refused commit applied nothing";
                assert_eq!(observer.get(&subject(35).key()), Ok(None), "{rule}");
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

            {
                let first = InMemoryRecordStore::new();
                let peer = first.worker();
                first.kill_after(1);
                let rule = "a kill on a store's first handle fires on that handle";
                assert_eq!(first.commit(put(&subject(50))), Ok(()), "{rule}");
                let refused = first.commit(put(&subject(51)));
                assert_eq!(refused, Err(CommitError::Unavailable), "{rule}");
                assert_eq!((first.commits(), first.killed()), (1, true), "{rule}");
                let rule = "a kill on a store's first handle leaves its workers alone";
                for draw in [52, 53] {
                    assert_eq!(peer.commit(put(&subject(draw))), Ok(()), "{rule}");
                }
                assert_eq!((peer.commits(), peer.killed()), (2, false), "{rule}");
                peer.kill_after(7);
                let rule = "a limit of seven lets seven commits land";
                for draw in 54..59 {
                    assert_eq!(peer.commit(put(&subject(draw))), Ok(()), "{rule}");
                }
                let refused = peer.commit(put(&subject(59)));
                assert_eq!(refused, Err(CommitError::Unavailable), "{rule}");
                assert_eq!((peer.commits(), peer.killed()), (7, true), "{rule}");
                let rows = first.scan(RecordKind::Subject).expect("scan answers");
                assert_eq!(rows.len(), 8, "the refused commits changed no row");
                for limit in [1 << 32, u64::MAX] {
                    let patient = first.worker();
                    patient.kill_after(limit);
                    let rule = "a limit past 32 bits lets commits land";
                    assert_eq!(patient.commit(Transaction::new()), Ok(()), "{rule}");
                    assert_eq!((patient.commits(), patient.killed()), (1, false), "{rule}");
                }
                let (writer, mut row) = (first.worker(), plain(60));
                let update = |row: &Subject, expect| {
                    Transaction::new().put(Record::Subject(row.clone()), expect)
                };
                let rule = "a version rises by one at each put, past one byte";
                assert_eq!(
                    writer.commit(update(&row, Expect::Absent)),
                    Ok(()),
                    "{rule}"
                );
                for version in 1..=300 {
                    row.aliases = vec![Alias::new(&version.to_string()).expect("a valid alias")];
                    let landed = writer.commit(update(&row, Expect::Version(version)));
                    assert_eq!(landed, Ok(()), "{rule}");
                }
                let stored = Versioned::new(Record::Subject(row.clone()), 301);
                assert_eq!(
                    first.get(&stored.record().key()),
                    Ok(Some(stored)),
                    "{rule}"
                );
            }

            {
                let observer = InMemoryRecordStore::new();
                let (task, correlation) = (
                    TaskId::mint(later, 70).expect("a time inside the id range"),
                    CorrelationId::mint(later, 71).expect("a time inside the id range"),
                );
                let source = SourceId::new("killed-reads").expect("a valid source");
                let key = DeliveryKey::new("first").expect("a valid key");
                let delivery = DeliveryId::new(source.clone(), key);
                let id = EventId::mint(later, 72).expect("a time inside the id range");
                let kind = EventKind::new("conformance").expect("a valid label");
                let payload = ContentHash::of(b"killed");
                let mut event = Event::new(
                    id,
                    delivery.clone(),
                    kind,
                    payload,
                    scope,
                    CompartmentId::of(scope),
                    later,
                );
                event.correlation_id = Some(correlation);
                let wait_id = CorrelationId::mint(later, 73).expect("a time inside the id range");
                let (trigger, cancel) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let wait = Wait::new(
                    wait_id,
                    task,
                    trigger,
                    later,
                    cancel,
                    scope,
                    CompartmentId::of(scope),
                    later,
                );
                let (pending, open) = (Record::Event(event.clone()), Record::Wait(wait.clone()));
                let batch = put(&pending).put(open.clone(), Expect::Absent);
                assert_eq!(observer.commit(batch), Ok(()), "the reads' records land");
                let worker = observer.worker();
                worker.kill_after(0);
                assert_eq!(
                    worker.commit(put(&subject(74))),
                    Err(CommitError::Unavailable),
                    "the kill refuses"
                );
                assert!(worker.killed(), "the kill refused a commit");
                let limit = PageLimit::MAX;
                let reads = |handle: &InMemoryRecordStore| {
                    (
                        handle.event_by_delivery(&delivery),
                        handle.pending_event_summary(&source),
                        handle.pending_events_by_correlation(correlation, None, limit),
                        handle.open_waits_of_task(task, None, limit),
                        handle.records_with(&IndexEntry::WaitTask(task), None, limit),
                        handle.records_due(DueIndex::OpenWaitDeadline, later, None, limit),
                    )
                };
                let one = PendingSummary::new(1, Some(later)).expect("a valid summary");
                let expected = (
                    Ok(Some(Versioned::new(pending.clone(), 1))),
                    Ok(one),
                    Ok(vec![Versioned::new(pending, 1)]),
                    Ok(vec![Versioned::new(open.clone(), 1)]),
                    Ok(vec![Versioned::new(open.clone(), 1)]),
                    Ok(vec![Versioned::new(open, 1)]),
                );
                assert_eq!(
                    reads(&worker),
                    expected,
                    "a killed handle still answers the six indexed reads"
                );
                let mut handled = event;
                handled.status = EventStatus::Handled;
                let mut settled = wait;
                settled.state = WaitState::Cancelled;
                let handled = Record::Event(handled);
                let settled = Record::Wait(settled);
                let settle = Transaction::new()
                    .put(handled.clone(), Expect::Version(1))
                    .put(settled.clone(), Expect::Version(1));
                assert_eq!(
                    observer.commit(settle),
                    Ok(()),
                    "another handle settles both"
                );
                let none = PendingSummary::new(0, None).expect("a valid summary");
                let expected = (
                    Ok(Some(Versioned::new(handled, 2))),
                    Ok(none),
                    Ok(Vec::new()),
                    Ok(Vec::new()),
                    Ok(vec![Versioned::new(settled, 2)]),
                    Ok(Vec::new()),
                );
                let rule =
                    "a killed handle answers the six indexed reads after another handle's commit";
                assert_eq!(reads(&worker), expected, "{rule}");
            }
        }
    }

    mod retrieval {
        use std::collections::{BTreeMap, BTreeSet};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex, PoisonError, Weak};

        use tod_core::identity::{Identity, WorkspaceId};
        use tod_core::ports::record_store::PageLimit;
        use tod_core::ports::retrieval::fixture::{Expect, Set, Stage, Step};
        use tod_core::ports::retrieval::{
            BindAnswer, BindRequest, Binding, Call, Candidate, Content, Cover, Entry, Fault,
            FindAnswer, FindRequest, Found, Freshness, Hit, InMemoryRetrieval, Logged, MemoryKey,
            Operation, Provenance, Query, ReadAnswer, ReadRequest, Refusal, Reply, Retrieval,
            Revision, SourceName, conformance,
        };
        use tod_core::records::{
            Authority, Budget, ClaimId, CompartmentId, CorrelationId, Cost, Key, Scope, ScopeId,
            Statement, Timestamp,
        };

        use crate::retrieval_set::{Bindings, FILES, Scripted, directory, layout, load, only};

        #[test]
        fn in_memory() {
            let set = load();
            let factory = Scripted::new();
            assert!(
                factory.provider.requests().is_empty(),
                "SP-4 row 1: a new adapter's log is empty"
            );
            let played = conformance(&factory, &set);
            assert_eq!(
                played.not_played,
                Vec::<String>::new(),
                "SP-7 row 1: every row is played"
            );
            let calls = set.steps().filter(|step| step.is_call()).count();
            assert!(
                played.accepted.len() > 1,
                "RC-3 row 4: the play takes bindings"
            );
            assert_eq!(
                played.calls.len(),
                calls,
                "SP-7 row 1: the suite plays every call step"
            );
            let log = factory.provider.requests();
            assert_eq!(
                log.len(),
                calls,
                "SP-4 rows 1 and 2: the log holds each call, refused ones among them"
            );
            for accepted in &played.accepted {
                assert!(
                    accepted.ends > accepted.accepted_at,
                    "RC-3 row 4: a binding ends after the reading that took it"
                );
            }
            assert!(
                played
                    .accepted
                    .windows(2)
                    .all(|pair| pair[0].ends <= pair[1].ends),
                "RC-3 row 4"
            );
            the_log_holds_requests_alone(&set, &log);
            the_set_keeps_its_form(&set);
            every_word_is_used(&set);
            a_key_reads_equal_in_two_workspaces();
            the_match_rule_and_the_hook();
        }

        #[test]
        fn suite_draws_each_call_id_from_its_case_and_the_calls_ordinal() {
            let mut set = only(FILES[1], Some("read-content"));
            let cases = &mut set.files[0].1.cases;
            cases.extend_from_within(..);
            let factory = Scripted::new();
            let _ = conformance(&factory, &set);
            let sent: Vec<CorrelationId> = (factory.provider.requests().iter())
                .map(|request| match request {
                    Logged::Bind(bind) => bind.call.id,
                    Logged::Find(find) => find.call.id,
                    Logged::Read(read) => read.call.id,
                })
                .collect();
            let drawn = [0x1_0000_0001, 0x1_0000_0002, 0x2_0000_0001, 0x2_0000_0002]
                .map(|draw| CorrelationId::mint(Timestamp::from_millis(0), draw).expect("an id"));
            assert_eq!(sent, drawn, "a Bind and a Read in each of two cases");
        }

        type Reads = Arc<Mutex<Vec<(WorkspaceId, ReadRequest, ReadAnswer)>>>;

        struct Watched {
            provider: Arc<InMemoryRetrieval>,
            bindings: Bindings,
            reads: Reads,
        }

        impl Retrieval for Watched {
            fn bind(&self, request: &BindRequest) -> Reply<BindAnswer> {
                self.bindings.bind(&*self.provider, request)
            }

            fn find(&self, request: &FindRequest) -> Reply<FindAnswer> {
                self.provider.find(request)
            }

            fn read(&self, request: &ReadRequest) -> Reply<ReadAnswer> {
                let reply = self.provider.read(request);
                if let Some(binding) = self.bindings.get(&request.binding)
                    && let Ok(answer) =
                        reply
                            .clone()
                            .accept(&request.call, request.call.deadline, &binding)
                {
                    let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
                    reads.push((binding.identity().workspace(), request.clone(), answer));
                }
                reply
            }
        }

        fn a_key_reads_equal_in_two_workspaces() {
            let case = "a-revision-ignores-a-hidden-write";
            let set = only(FILES[2], Some(case));
            let reads = Reads::default();
            let watched = Arc::clone(&reads);
            let factory = Scripted::wrapped(|provider, _| {
                Arc::new(Watched {
                    provider,
                    bindings: Bindings::default(),
                    reads: watched,
                })
            });
            let played = conformance(&factory, &set);
            assert_eq!(played.not_played, Vec::<String>::new(), "{case}");
            let reads = reads.lock().unwrap_or_else(PoisonError::into_inner);
            let mut paired: BTreeMap<&Revision, (BTreeSet<WorkspaceId>, Vec<&ReadAnswer>)> =
                BTreeMap::new();
            for (workspace, read, answer) in reads.iter() {
                let (workspaces, answers) = paired.entry(&read.expected).or_default();
                workspaces.insert(*workspace);
                answers.push(answer);
            }
            let equal = paired.values().all(|(workspaces, answers)| {
                workspaces.len() == 2 && answers.windows(2).all(|pair| pair[0] == pair[1])
            });
            assert!(
                reads.len() == 5 && paired.len() == 2 && equal,
                "RC-8 row 2: the scripted provider counts revisions for each key, so in {case} a \
                 key with equal histories in two workspaces reads equal there, also after a \
                 hidden write beside it in one of them: {paired:?}"
            );
        }

        fn the_log_holds_requests_alone(set: &Set, log: &[Logged]) {
            let queried: BTreeSet<&str> = log
                .iter()
                .filter_map(|request| match request {
                    Logged::Find(find) => Some(find.query.as_str()),
                    Logged::Bind(_) | Logged::Read(_) => None,
                })
                .collect();
            let tokens = set.tokens();
            for request in log {
                let text = format!("{request:?}");
                assert!(!text.contains("/srv/project"), "RC-16 row 3: {text}");
                let held = tokens.iter().find(|token| {
                    !queried.contains(token.as_str()) && text.contains(token.as_str())
                });
                assert_eq!(held, None, "SP-4 row 5: {text}");
            }
        }

        fn the_set_keeps_its_form(set: &Set) {
            let mut files = FILES.map(str::to_owned).to_vec();
            files.sort();
            assert_eq!(
                layout(&directory()),
                files,
                "SP-11 row 1: the directory holds the six files"
            );
            assert_eq!(
                (set.records.format, set.records.contract),
                (1, 1),
                "SP-11 row 2"
            );
            for (name, file) in &set.files {
                assert_eq!((file.format, file.contract), (1, 1), "SP-11 row 2: {name}");
            }
            the_layout_refuses_strays(&files);
            let mut missing = Vec::new();
            for (name, file) in &set.files {
                for case in &file.cases {
                    let mut plain: Vec<&Step> = Vec::new();
                    let mut faulted = false;
                    for (at, step) in case.steps.iter().enumerate() {
                        let fault = matches!(
                            step.stage,
                            Some(
                                Stage::SourceDown(_)
                                    | Stage::SourcePart(_)
                                    | Stage::LagStated(_)
                                    | Stage::HoldReply
                            )
                        );
                        let call = case.steps.get(at + 1).is_some_and(|next| next.is_call());
                        let clear = case
                            .steps
                            .get(at + 2)
                            .is_some_and(|last| last.stage == Some(Stage::Clear));
                        assert!(
                            !fault || (call && clear),
                            "one call and then clear follow a fault: {name} {} {}",
                            case.id,
                            step.id
                        );
                        if fault {
                            let next = &case.steps[at + 1];
                            if !plain.iter().any(|prior| {
                                prior.bind == next.bind
                                    && prior.find == next.find
                                    && prior.read == next.read
                                    && prior.under == next.under
                                    && prior.deadline == next.deadline
                            }) {
                                missing.push(format!("{name} {} {}", case.id, step.id));
                            }
                            faulted = true;
                        } else if step.stage == Some(Stage::Clear) {
                            faulted = false;
                        } else if step.stage.is_some() {
                            plain.clear();
                        } else if !faulted {
                            plain.push(step);
                        }
                    }
                }
            }
            assert!(
                missing.is_empty(),
                "faults without a prior matching plain call in the same state: {missing:?}"
            );
            let texts: Vec<&str> = set.texts().collect();
            let tokens = set.tokens();
            for token in &tokens {
                let shape =
                    token.len() == 8 && token.bytes().filter(u8::is_ascii_digit).count() == 1;
                assert!(
                    shape
                        && token
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                    "SP-11 row 4: {token}"
                );
                for text in texts.iter().filter(|text| text.contains(token.as_str())) {
                    assert!(
                        text.ends_with(token.as_str()),
                        "SP-11 row 4: {text} holds {token}"
                    );
                }
            }
            for step in set.steps() {
                if let Some(find) = &step.find {
                    let query = find.query.as_str();
                    let held = texts.iter().any(|text| text.contains(query));
                    assert!(
                        tokens.contains(query) || !held,
                        "SP-11 row 4: the query {query}"
                    );
                }
            }
            for (name, text) in crate::retrieval_set::texts() {
                let digits = text
                    .as_bytes()
                    .windows(12)
                    .any(|run| run.iter().all(u8::is_ascii_digit));
                assert!(!digits, "SP-11 row 6: {name} holds twelve digits in a row");
                for (at, _) in text.match_indices("path=") {
                    assert!(text[at + 5..].starts_with("/srv/"), "SP-11 row 6: {name}");
                }
                assert!(!text.contains('@'), "SP-11 row 6: {name} holds an address");
            }
        }

        fn the_layout_refuses_strays(files: &[String]) {
            let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("retrieval-layout-{}", std::process::id()));
            let _fresh = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("cases/more")).expect("the copy's folders make");
            for name in files.iter().map(String::as_str).chain(["README.md"]) {
                std::fs::write(root.join(name), "{}").expect("the copy's file writes");
            }
            assert_eq!(
                layout(&root),
                files,
                "SP-11 row 1: the copy holds the six files"
            );
            let nested = root.join("cases/more/outcomes.json");
            std::fs::write(&nested, "{}").expect("the nested file writes");
            assert_ne!(layout(&root), files, "SP-11 row 1: a nested file counts");
            std::fs::remove_file(&nested).expect("the nested file goes");
            #[cfg(unix)]
            {
                let linked = root.join(FILES[0]);
                std::fs::remove_file(&linked).expect("the records file goes");
                std::os::unix::fs::symlink(root.join(FILES[1]), &linked).expect("the link makes");
                assert_ne!(
                    layout(&root),
                    files,
                    "SP-11 row 1: a link is no file of the set"
                );
                let read = std::panic::catch_unwind(|| crate::retrieval_set::texts_in(&root));
                let refused = read.expect_err("SP-11 row 1: the loader refuses a linked file");
                let message = refused
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_default();
                assert!(
                    message.contains("SP-11 row 1: the directory holds the six files"),
                    "SP-11 row 1: the loader judges the layout before it reads: {message}"
                );
            }
            std::fs::remove_dir_all(&root).expect("the copy goes");
        }

        fn every_word_is_used(set: &Set) {
            let mut words = BTreeSet::new();
            for step in set.steps() {
                let call = [
                    (step.bind.is_some(), "bind"),
                    (step.find.is_some(), "find"),
                    (step.read.is_some(), "read"),
                ];
                let call = call
                    .iter()
                    .find(|(held, _)| *held)
                    .map_or("stage", |(_, call)| *call);
                if let Some(stage) = &step.stage {
                    words.insert(stage_word(stage).to_owned());
                }
                match &step.expect {
                    Some(Expect::Found(found)) => {
                        words.extend(
                            found
                                .covers
                                .values()
                                .map(|cover| format!("cover {cover:?}")),
                        );
                        if !found.behind.is_empty() {
                            words.insert("cover behind".to_owned());
                        }
                        if !found.holds.is_empty() {
                            words.insert("found holds".to_owned());
                        }
                    }
                    Some(Expect::Content(content)) if content.behind => {
                        words.insert("content behind".to_owned());
                    }
                    Some(_) | None => {}
                }
                if let Some(expect) = &step.expect {
                    words.insert(format!("{call} {}", expect_word(expect)));
                }
            }
            let stages = "record delete hide take_source available restart source_down source_part lag_stated hold_reply clear";
            let binds = "bound refused_version refused_scope unavailable rejected same_as";
            let finds = "found unavailable ended rejected same_as dropped";
            let reads = "content changed missing denied unavailable ended rejected same_as dropped";
            let covers = "cover Whole,cover Part,cover Denied,cover Unavailable,cover behind,content behind,found holds";
            let expected = stages
                .split(' ')
                .map(str::to_owned)
                .chain(covers.split(',').map(str::to_owned));
            let calls = [("bind", binds), ("find", finds), ("read", reads)];
            let expected = expected.chain(calls.iter().flat_map(|(call, words)| {
                words.split(' ').map(move |word| format!("{call} {word}"))
            }));
            for word in expected {
                assert!(words.contains(&word), "SP-12: no step uses {word}");
            }
        }

        fn stage_word(stage: &Stage) -> &'static str {
            match stage {
                Stage::Record(_) => "record",
                Stage::Delete(_) => "delete",
                Stage::Hide(_) => "hide",
                Stage::TakeSource(_) => "take_source",
                Stage::Available(_) => "available",
                Stage::Restart => "restart",
                Stage::SourceDown(_) => "source_down",
                Stage::SourcePart(_) => "source_part",
                Stage::LagStated(_) => "lag_stated",
                Stage::HoldReply => "hold_reply",
                Stage::Clear => "clear",
            }
        }

        fn expect_word(expect: &Expect) -> &'static str {
            match expect {
                Expect::Bound(_) => "bound",
                Expect::RefusedVersion(_) => "refused_version",
                Expect::RefusedScope => "refused_scope",
                Expect::Found(_) => "found",
                Expect::Content(_) => "content",
                Expect::Changed(_) => "changed",
                Expect::Missing => "missing",
                Expect::Denied => "denied",
                Expect::Unavailable => "unavailable",
                Expect::Ended => "ended",
                Expect::Rejected => "rejected",
                Expect::SameAs(_) => "same_as",
                Expect::Dropped(_) => "dropped",
            }
        }

        fn the_match_rule_and_the_hook() {
            let id = ScopeId::mint(Timestamp::from_millis(1), 7).expect("an id");
            let budget = Budget::capped_at(Cost::from_billionths(0));
            let root = Scope::new(
                id,
                Authority::empty(),
                budget,
                CompartmentId::of(id),
                Timestamp::from_millis(1),
            );
            let who = Identity::of_chain([&root]).expect("a root scope");
            let name = |text: &str| SourceName::new(text).expect("a name");
            let key = |text: &str| MemoryKey::new(text).expect("a key");
            let provider = Arc::new(InMemoryRetrieval::default());
            let record = |source: &str, at: &str, text: &str| {
                provider.record(Entry {
                    workspace: who.workspace(),
                    source: name(source),
                    key: key(at),
                    content: Content::new(text.as_bytes().to_vec()),
                    readers: BTreeSet::from([who.principal()]),
                    provenance: Provenance::new("made by the case").expect("a provenance"),
                })
            };
            for (source, at, text) in [
                ("notes", "b-one", "qq once"),
                ("notes", "a-three", "qq qq qq"),
                ("notes", "c-none", "zz"),
                ("notes", "d-one", "qq again"),
                ("decisions", "a-one", "qq here"),
            ] {
                assert_eq!(
                    record(source, at, text).as_str(),
                    "r1",
                    "SP-5: a count for each key"
                );
            }
            let mut draws = 0;
            let mut call = || {
                draws += 1;
                let id = CorrelationId::mint(Timestamp::from_millis(0), draws).expect("an id");
                Call {
                    id,
                    deadline: Timestamp::from_millis(100),
                }
            };
            let asked = BindRequest {
                call: call(),
                identity: who,
                sources: [name("notes"), name("decisions")].into(),
                operations: [Operation::Find, Operation::Read].into(),
                session: None,
                versions: [1].into(),
            };
            let now = Timestamp::from_millis(100);
            let binding: Binding = match provider.bind(&asked).accept(&asked.call, now) {
                Ok(BindAnswer::Bound(binding)) => {
                    asked.take(binding).expect("a binding within its request")
                }
                Ok(BindAnswer::Refused(refusal)) => panic!("{refusal:?}"),
                Err(dropped) => panic!("{dropped:?}"),
            };
            let claim =
                |draw| Key::Claim(ClaimId::mint(Timestamp::from_millis(1), draw).expect("an id"));
            let (claim, lesser) = if claim(9) > claim(3) {
                (claim(9), claim(3))
            } else {
                (claim(3), claim(9))
            };
            let candidate = |key: &Key, version| Candidate {
                key: key.clone(),
                version,
                text: Statement::new("qq record").expect("a text"),
            };
            let mut sent = vec![Logged::Bind(asked.clone())];
            let mut find = |sources: &[&str], candidates: Vec<Candidate>| {
                let request = FindRequest {
                    call: call(),
                    binding: binding.id().clone(),
                    query: Query::new("qq").expect("a query"),
                    sources: sources.iter().map(|source| name(source)).collect(),
                    candidates,
                    limit: PageLimit::new(8).expect("a limit"),
                };
                sent.push(Logged::Find(request.clone()));
                match provider.find(&request).accept(&request.call, now, &binding) {
                    Ok(FindAnswer::Found(found)) => found.hits,
                    other => panic!("{other:?}"),
                }
            };
            let memory = |source: &str, at: &str| {
                Hit::Memory(
                    name(source),
                    key(at),
                    Revision::new("r1").expect("a revision"),
                )
            };
            let one = [
                memory("notes", "a-three"),
                memory("notes", "b-one"),
                memory("notes", "d-one"),
            ];
            assert_eq!(
                find(&["notes"], Vec::new()),
                one,
                "SP-5 row 1: more occurrences first, then key bytes"
            );
            let two = vec![
                memory("notes", "a-three"),
                Hit::Record(claim.clone(), 4),
                Hit::Record(lesser.clone(), 2),
                memory("notes", "b-one"),
                memory("notes", "d-one"),
                memory("decisions", "a-one"),
            ];
            assert_eq!(
                find(
                    &["notes", "decisions"],
                    vec![candidate(&claim, 4), candidate(&lesser, 2)]
                ),
                two,
                "SP-5 row 2: candidates as sent, then sources as asked"
            );
            let third = Key::Claim(ClaimId::mint(Timestamp::from_millis(1), 5).expect("an id"));
            let sent_three = vec![
                candidate(&claim, 4),
                candidate(&lesser, 2),
                candidate(&third, 1),
            ];
            assert_eq!(
                find(&["notes", "decisions"], sent_three),
                [&two[..3], &[Hit::Record(third, 1)], &two[3..]].concat(),
                "SP-5 row 2: every candidate stands ahead of the sources at equal counts"
            );
            let three = vec![
                memory("notes", "a-three"),
                memory("decisions", "a-one"),
                memory("notes", "b-one"),
                memory("notes", "d-one"),
            ];
            assert_eq!(
                find(&["decisions", "notes"], Vec::new()),
                three,
                "SP-5 row 3: the request's order turns the tie"
            );
            assert_eq!(
                provider.requests(),
                sent,
                "SP-4 row 1: the log holds each request in call order"
            );
            let mut limited = |fault: Option<Fault>| {
                if let Some(fault) = fault {
                    provider.fault(who.workspace(), name("notes"), fault);
                }
                let request = FindRequest {
                    call: call(),
                    binding: binding.id().clone(),
                    query: Query::new("qq").expect("a query"),
                    sources: vec![name("notes"), name("decisions")],
                    candidates: Vec::new(),
                    limit: PageLimit::new(2).expect("a limit"),
                };
                let answer = provider.find(&request).accept(&request.call, now, &binding);
                provider.clear_faults();
                match answer {
                    Ok(FindAnswer::Found(found)) => (found.hits, found.more),
                    other => panic!("{other:?}"),
                }
            };
            let (plain, part) = (limited(None), limited(Some(Fault::Part)));
            assert_eq!(
                (plain, part),
                (
                    (
                        vec![memory("notes", "a-three"), memory("notes", "b-one")],
                        true
                    ),
                    (vec![memory("notes", "a-three")], true)
                ),
                "RC-14 row 2: at a binding limit a part's hits are hits of the plain Find"
            );
            let mut bounded = |count: u128| {
                let candidates = (0..count).map(|n| Candidate {
                    key: Key::Claim(
                        ClaimId::mint(Timestamp::from_millis(1), 100 + n).expect("an id"),
                    ),
                    version: 1,
                    text: Statement::new("qq bulk").expect("a text"),
                });
                let request = FindRequest {
                    call: call(),
                    binding: binding.id().clone(),
                    query: Query::new("qq").expect("a query"),
                    sources: Vec::new(),
                    candidates: candidates.collect(),
                    limit: PageLimit::new(1).expect("a limit"),
                };
                provider.find(&request).accept(&request.call, now, &binding)
            };
            assert!(
                matches!(bounded(64), Ok(FindAnswer::Found(_)))
                    && bounded(65) == Ok(FindAnswer::Rejected),
                "RC-7 row 3: a Find takes at most 64 candidates"
            );

            let runs = Arc::new(AtomicUsize::new(0));
            let before = provider.requests().len();
            let (watched, counted) = (Arc::downgrade(&provider), Arc::clone(&runs));
            provider.on_call(Box::new(move || {
                let provider = Weak::upgrade(&watched).expect("the provider stands");
                let run = counted.fetch_add(1, Ordering::SeqCst) + 1;
                assert_eq!(
                    provider.requests().len(),
                    before + run,
                    "SP-4 row 3: the call in flight is logged"
                );
                provider.delete(
                    who.workspace(),
                    SourceName::new("notes").expect("a name"),
                    MemoryKey::new("b-one").expect("a key"),
                );
            }));
            let read = ReadRequest {
                call: call(),
                binding: binding.id().clone(),
                source: name("notes"),
                key: key("b-one"),
                expected: Revision::new("r1").expect("a revision"),
            };
            let answer = provider.read(&read).accept(&read.call, now, &binding);
            assert_eq!(
                answer,
                Ok(ReadAnswer::Missing),
                "SP-4 row 3: the answer reads the state the hook left"
            );
            assert_eq!(
                runs.load(Ordering::SeqCst),
                1,
                "SP-4 row 3: the hook runs once in each call"
            );
            let later = Arc::new(AtomicUsize::new(0));
            let counted = Arc::clone(&later);
            provider.on_call(Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            }));
            let _ = provider.read(&ReadRequest {
                call: call(),
                ..read
            });
            assert_eq!(
                (runs.load(Ordering::SeqCst), later.load(Ordering::SeqCst)),
                (1, 1),
                "SP-4 row 4"
            );
            let mixed = BindRequest {
                call: call(),
                sources: [name("notes"), SourceName::tod()].into(),
                ..asked.clone()
            };
            let granted = match provider.bind(&mixed).accept(&mixed.call, now) {
                Ok(BindAnswer::Bound(offer)) => {
                    mixed.take(offer).map(|bound| bound.sources().clone())
                }
                other => panic!("{other:?}"),
            };
            assert_eq!(
                granted,
                Some(BTreeSet::from([name("notes")])),
                "the scripted provider grants a Bind that asks for tod its memory sources alone"
            );
            let mut lagged = || {
                let request = FindRequest {
                    call: call(),
                    binding: binding.id().clone(),
                    query: Query::new("qq").expect("a query"),
                    sources: vec![name("notes")],
                    candidates: Vec::new(),
                    limit: PageLimit::new(8).expect("a limit"),
                };
                match provider.find(&request).accept(&request.call, now, &binding) {
                    Ok(FindAnswer::Found(found)) => found,
                    other => panic!("{other:?}"),
                }
            };
            let behind = |found: &Found| {
                let cover = found.covers.get(&name("notes"));
                matches!(cover, Some(Cover::Whole(Freshness::Behind(_))))
            };
            provider.fault(who.workspace(), name("notes"), Fault::Lag);
            let (first, second) = (lagged(), lagged());
            provider.clear_faults();
            let plain = lagged();
            assert!(
                behind(&first) && behind(&second) && !behind(&plain),
                "the scripted provider lays a fault on every call until clear_faults"
            );
            provider.fault(who.workspace(), name("notes"), Fault::Lag);
            provider.hide(who, name("notes"), key("d-one"));
            let hidden = lagged();
            record("notes", "d-one", "qq written again");
            assert_eq!(
                lagged(),
                hidden,
                "the scripted provider moves neither the lagged answer nor its view for a write of \
                 a key after its hide"
            );
            provider.clear_faults();
            let view = |found: &Found| found.covers.get(&name("notes")).cloned();
            provider.fault(who.workspace(), name("notes"), Fault::Lag);
            let earlier = view(&lagged());
            record("notes", "e-new", "qq new");
            assert_ne!(
                view(&lagged()),
                earlier,
                "the scripted provider names another view after a write that its principal sees"
            );
            provider.fault(who.workspace(), name("notes"), Fault::Part);
            let part = ReadRequest {
                call: call(),
                binding: binding.id().clone(),
                source: name("notes"),
                key: key("a-three"),
                expected: Revision::new("r1").expect("a revision"),
            };
            let served = provider.read(&part).accept(&part.call, now, &binding);
            assert!(
                matches!(served, Ok(ReadAnswer::Content(_))),
                "the scripted provider serves a Read of a source in part: {served:?}"
            );
            let far = ScopeId::mint(Timestamp::from_millis(1), 8).expect("an id");
            let far = Scope::new(
                far,
                Authority::empty(),
                Budget::capped_at(Cost::from_billionths(0)),
                CompartmentId::of(far),
                Timestamp::from_millis(1),
            );
            let far = Identity::of_chain([&far]).expect("a root scope");
            provider.record(Entry {
                workspace: far.workspace(),
                source: name("notes"),
                key: key("a-far"),
                content: Content::new(b"qq far".to_vec()),
                readers: BTreeSet::from([far.principal()]),
                provenance: Provenance::new("made by the case").expect("a provenance"),
            });
            provider.fault(who.workspace(), name("notes"), Fault::Down);
            provider.restart();
            let mut bound = |identity: Identity| {
                let request = BindRequest {
                    call: call(),
                    identity,
                    ..asked.clone()
                };
                match provider.bind(&request).accept(&request.call, now) {
                    Ok(BindAnswer::Bound(offer)) => {
                        request.take(offer).expect("a binding within its request")
                    }
                    other => panic!("{other:?}"),
                }
            };
            let (near, far) = (bound(who), bound(far));
            let mut cover = |binding: &Binding| {
                let request = FindRequest {
                    call: call(),
                    binding: binding.id().clone(),
                    query: Query::new("qq").expect("a query"),
                    sources: vec![name("notes")],
                    candidates: Vec::new(),
                    limit: PageLimit::new(8).expect("a limit"),
                };
                match provider.find(&request).accept(&request.call, now, binding) {
                    Ok(FindAnswer::Found(found)) => view(&found),
                    other => panic!("{other:?}"),
                }
            };
            let covers = (cover(&near), cover(&far));
            provider.clear_faults();
            assert_eq!(
                covers,
                (
                    Some(Cover::Unavailable),
                    Some(Cover::Whole(Freshness::Unstated))
                ),
                "the scripted provider keeps a fault over restart and lays it on the named \
                 workspace's source alone"
            );
            let turned = Arc::downgrade(&provider);
            provider.on_call(Box::new(move || {
                let provider = Weak::upgrade(&turned).expect("the provider stands");
                provider.set_available(false);
            }));
            let out = BindRequest {
                call: call(),
                ..asked.clone()
            };
            let refused = provider.bind(&out).accept(&out.call, now);
            provider.set_available(true);
            let asked = FindRequest {
                call: call(),
                binding: near.id().clone(),
                query: Query::new("qq").expect("a query"),
                sources: vec![name("notes")],
                candidates: Vec::new(),
                limit: PageLimit::new(8).expect("a limit"),
            };
            let out = provider.find(&asked).accept(&asked.call, now, &near);
            provider.set_available(true);
            assert_eq!(
                (refused, out),
                (
                    Ok(BindAnswer::Refused(Refusal::Unavailable)),
                    Ok(FindAnswer::Unavailable)
                ),
                "SP-4 row 3: a Bind's and a Find's answer read the state the hook left"
            );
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

            // The router must return `New` for `other` after routing `unbound` and again after routing `other`'s
            // bound copy.
            let other_scope = ScopeId::mint(at, 2).expect(mint);
            let mut other = Event::new(
                EventId::mint(at, 2).expect(mint),
                DeliveryId::new(
                    SourceId::new("conformance-other").expect("a valid source"),
                    DeliveryKey::new("router-2").expect("a valid key"),
                ),
                unbound.kind.clone(),
                ContentHash::of(b"other router event"),
                other_scope,
                CompartmentId::of(other_scope),
                unbound.created_at,
            );
            other.subjects.push(SubjectId::mint(at, 2).expect(mint));
            let other_task = TaskId::mint(at, 2).expect(mint);
            let other_correlation = CorrelationId::mint(at, 2).expect(mint);
            conformance(&router, &other, other_task, other_correlation);
            conformance(&router, &other, other_task, other_correlation);
        }
    }

    mod runner {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::{Arc, Mutex, PoisonError};

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::runner::{
            FailedCall, InMemoryRunner, PeerMove, RunEnd, RunEvent, RunPoll, Runner, ScriptedPeer,
            Submitted, SuiteScript, conformance, conformance_polls,
        };
        use tod_core::records::{ContentHash, CorrelationId, TaskId, Timestamp};
        use tod_core::run::{RunReply, RunRequest};

        /// `SuiteScript::Echo`'s peer.
        struct Echo {
            asks: u32,
            replies: u32,
            first: Option<CorrelationId>,
        }

        impl ScriptedPeer for Echo {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                let Some(reply) = reply else {
                    return PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
                };
                self.replies += 1;
                let RunReply::Correlation(id) = reply else {
                    return PeerMove::Hang;
                };
                let first = *self.first.get_or_insert(*id);
                if self.replies == self.asks && *id == first {
                    return PeerMove::Exit;
                }
                let digest = ContentHash::of(&id.to_bytes());
                PeerMove::Ask(RunRequest::ModelCall(digest.as_bytes().to_vec()))
            }
        }

        /// `SuiteScript::AskThenHang`'s peer.
        struct AskThenHang;

        impl ScriptedPeer for AskThenHang {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                if reply.is_none() {
                    PeerMove::Ask(RunRequest::ModelCall(Vec::new()))
                } else {
                    PeerMove::Hang
                }
            }
        }

        #[test]
        fn in_memory() {
            let runner = InMemoryRunner::default();
            let tasks = [1, 2].map(task);
            let swapped = [tasks[1], tasks[0]];
            conformance(&runner, tasks, 1);
            conformance(&runner, swapped, 2);
            let fresh = InMemoryRunner::default();
            conformance(&fresh, tasks, 1);
            assert_eq!(
                runner.runs().len(),
                10,
                "each call of the submit suite accepts five runs"
            );
            assert_eq!(
                fresh.runs().len(),
                5,
                "the second value accepts its own five runs"
            );

            let made = Arc::new(AtomicU32::new(0));
            let arm_counted = |script| count_into(&runner, script, &made);
            for (run, tasks) in [(3, tasks), (4, swapped)] {
                conformance_polls(&runner, &arm_counted, &|| {}, 1, tasks, run);
            }
            assert_eq!(
                made.load(Ordering::SeqCst),
                10,
                "each fresh submit of the poll suite makes one peer, and a refused or repeated one makes none"
            );

            submit_dropped_accepts_nothing();
            submit_applied_accepts_the_run_once();
            a_failed_answer_leaves_the_request_outstanding();
            an_armed_answer_waits_for_the_outstanding_request();
            each_armed_failure_has_its_own_slot();
            a_stopped_run_refuses_every_answer();
            an_exit_logs_one_end_and_runs_keep_their_order();
            a_panicking_factory_or_peer_leaves_its_run_idle();
            a_call_for_another_task_is_refused_in_each_state_of_a_run();
            a_dropped_submission_binds_its_id_to_no_task();

            fn peer(script: SuiteScript) -> Box<dyn ScriptedPeer> {
                match script {
                    SuiteScript::Echo { asks } => Box::new(Echo {
                        asks,
                        replies: 0,
                        first: None,
                    }),
                    SuiteScript::AskThenHang => Box::new(AskThenHang),
                }
            }

            fn task(draw: u128) -> TaskId {
                TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
            }

            #[derive(Default)]
            struct Host(InMemoryRunner);

            impl std::ops::Deref for Host {
                type Target = InMemoryRunner;

                fn deref(&self) -> &InMemoryRunner {
                    &self.0
                }
            }

            impl Host {
                fn poll(&self, run: CorrelationId) -> Result<RunPoll, PortError> {
                    self.0.poll(run, task(1))
                }

                fn answer(
                    &self,
                    run: CorrelationId,
                    seq: u64,
                    reply: RunReply,
                ) -> Result<(), PortError> {
                    self.0.answer(run, task(1), seq, reply)
                }

                fn stop(&self, run: CorrelationId) -> Result<(), PortError> {
                    self.0.stop(run, task(1))
                }
            }

            /// The 9 ms timestamp distinguishes these run ids from suite ids minted at 0 ms.
            fn run_id(draw: u128) -> CorrelationId {
                CorrelationId::mint(Timestamp::from_millis(9), draw)
                    .expect("a time inside the id range")
            }

            fn first_request() -> RunPoll {
                RunPoll::Asked {
                    seq: 1,
                    request: RunRequest::ModelCall(Vec::new()),
                }
            }

            /// The cases read the returned count to check that a repeated submission keeps one peer for its id.
            fn counting(runner: &InMemoryRunner, script: SuiteScript) -> Arc<AtomicU32> {
                let made = Arc::new(AtomicU32::new(0));
                count_into(runner, script, &made);
                made
            }

            fn count_into(runner: &InMemoryRunner, script: SuiteScript, made: &Arc<AtomicU32>) {
                let counter = Arc::clone(made);
                runner.on_submit(Box::new(move |_| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    peer(script)
                }));
            }

            fn submit_dropped_accepts_nothing() {
                let kinds = [
                    PortErrorKind::Unavailable,
                    PortErrorKind::Refused,
                    PortErrorKind::OutcomeUnknown,
                ];
                for (draw, kind) in (1..).zip(kinds) {
                    let runner = Host::default();
                    let made = counting(&runner, SuiteScript::AskThenHang);
                    let run = run_id(draw);
                    runner.fail_next(FailedCall::SubmitDropped, kind);
                    assert_eq!(
                        runner.submit(run, task(1)).map_err(|error| error.kind()),
                        Err(kind),
                        "the dropped submission returns the armed kind"
                    );
                    assert_eq!(made.load(Ordering::SeqCst), 0, "no peer was made");
                    assert_eq!(
                        runner.runs(),
                        Vec::new(),
                        "a dropped submission accepts nothing"
                    );
                    assert_eq!(
                        runner.poll(run).map_err(|error| error.kind()),
                        Err(PortErrorKind::Refused),
                        "the id holds no run"
                    );
                    assert_eq!(
                        runner.submit(run, task(1)),
                        Ok(Submitted::New),
                        "the id stayed free"
                    );
                    assert_eq!(made.load(Ordering::SeqCst), 1, "the retry made one peer");
                    assert_eq!(runner.poll(run), Ok(first_request()), "the peer asks");
                    runner.fail_next(FailedCall::SubmitDropped, kind);
                    assert_eq!(
                        runner.submit(run, task(1)).map_err(|error| error.kind()),
                        Err(kind),
                        "a submission under an accepted id uses up the armed drop"
                    );
                    assert_eq!(
                        runner.poll(run),
                        Ok(first_request()),
                        "the drop left the accepted run's request outstanding, equal"
                    );
                    assert_eq!(
                        runner.answer(run, 1, RunReply::Correlation(run)),
                        Ok(()),
                        "the answer to the request is accepted behind the drop"
                    );
                    assert_eq!(
                        runner.poll(run),
                        Ok(RunPoll::Idle),
                        "the run lives behind its answer"
                    );
                    assert_eq!(
                        runner.submit(run, task(1)),
                        Ok(Submitted::Duplicate),
                        "the drop left the accepted run as it was"
                    );
                    assert_eq!(made.load(Ordering::SeqCst), 1, "one peer for the id");
                }
            }

            fn submit_applied_accepts_the_run_once() {
                let runner = Host::default();
                let made = counting(&runner, SuiteScript::Echo { asks: 1 });
                let run = run_id(4);
                runner.fail_next(FailedCall::SubmitApplied, PortErrorKind::OutcomeUnknown);
                assert_eq!(
                    runner.submit(run, task(1)).map_err(|error| error.kind()),
                    Err(PortErrorKind::OutcomeUnknown),
                    "the applied submission loses its answer"
                );
                assert_eq!(
                    made.load(Ordering::SeqCst),
                    1,
                    "the applied submission made its peer"
                );
                assert_eq!(
                    runner.runs(),
                    vec![run],
                    "the applied submission accepted the run"
                );
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::Duplicate),
                    "the repeat"
                );
                assert_eq!(runner.poll(run), Ok(first_request()), "the run's peer asks");
                assert_eq!(
                    made.load(Ordering::SeqCst),
                    1,
                    "one peer was made for the id"
                );
                runner.fail_next(FailedCall::SubmitApplied, PortErrorKind::OutcomeUnknown);
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::Duplicate),
                    "a Duplicate applies nothing and leaves the failure armed"
                );
                assert_eq!(
                    runner.submit(run, task(2)).map_err(|error| error.kind()),
                    Err(PortErrorKind::Refused),
                    "a refused submit for another task applies nothing and leaves the failure armed"
                );
                let (higher, lower) = (run_id(8), run_id(7));
                assert_eq!(
                    runner.submit(higher, task(1)).map_err(|error| error.kind()),
                    Err(PortErrorKind::OutcomeUnknown),
                    "the next new run uses up the armed failure"
                );
                assert_eq!(
                    runner.submit(lower, task(1)),
                    Ok(Submitted::New),
                    "the failure fired once"
                );
                assert_eq!(
                    runner.runs(),
                    vec![run, higher, lower],
                    "the accepted ids stand in the order of their acceptance"
                );
                assert_eq!(made.load(Ordering::SeqCst), 3, "one peer for each run");
                assert_eq!(runner.poll(lower), Ok(first_request()), "the peer asks");
                assert_eq!(
                    runner.answer(lower, 1, RunReply::Correlation(lower)),
                    Ok(()),
                    "answer 1"
                );
                assert_eq!(runner.stop(higher), Ok(()), "stop on a live run is Ok");
                for (ended, cause) in [(lower, RunEnd::Exited), (higher, RunEnd::Stopped)] {
                    let end = RunPoll::Ended(cause);
                    assert_eq!(runner.poll(ended), Ok(end.clone()), "the run ended");
                    let log = runner.log(ended);
                    assert_eq!(
                        runner.submit(ended, task(2)).map_err(|error| error.kind()),
                        Err(PortErrorKind::Refused),
                        "a submit for another task of a run that ended as {cause:?} is Refused"
                    );
                    assert_eq!(
                        runner.log(ended),
                        log,
                        "the refused submit leaves the log of a run that ended as {cause:?} as it was"
                    );
                    assert_eq!(
                        runner.0.stop(ended, task(2)).map_err(|error| error.kind()),
                        Err(PortErrorKind::Refused),
                        "a stop for another task of a run that ended as {cause:?} is Refused"
                    );
                    assert_eq!(
                        runner.log(ended),
                        log,
                        "the refused stop leaves the log of a run that ended as {cause:?} as it was"
                    );
                    assert_eq!(
                        runner.submit(ended, task(1)),
                        Ok(Submitted::Duplicate),
                        "a repeated submit of an ended run is Duplicate"
                    );
                    assert_eq!(
                        made.load(Ordering::SeqCst),
                        3,
                        "a repeated submit of a run that ended as {cause:?} makes no peer"
                    );
                    assert_eq!(runner.poll(ended), Ok(end), "the first cause stays");
                }
                let other_kind = std::panic::catch_unwind(|| {
                    InMemoryRunner::default()
                        .fail_next(FailedCall::SubmitApplied, PortErrorKind::Refused);
                })
                .expect_err("an applied submission fails with OutcomeUnknown alone");
                assert_eq!(
                    other_kind.downcast_ref::<&str>(),
                    Some(&"an applied submission fails with OutcomeUnknown alone"),
                    "the control names its rule"
                );
            }

            /// Asks `asks` requests in turn and records each reply it receives in `received`, outside the
            /// runner; request 1 carries no bytes and request n the byte n.
            struct Recorder {
                asks: usize,
                received: Arc<Mutex<Vec<RunReply>>>,
            }

            impl ScriptedPeer for Recorder {
                fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                    let mut received = self.received.lock().unwrap_or_else(PoisonError::into_inner);
                    received.extend(reply.cloned());
                    let next = received.len() + 1;
                    if next > self.asks {
                        return PeerMove::Hang;
                    }
                    PeerMove::Ask(recorded_request(next))
                }
            }

            fn recorded_request(seq: usize) -> RunRequest {
                let byte = u8::try_from(seq).expect("a short script");
                RunRequest::ModelCall(if seq == 1 { Vec::new() } else { vec![byte] })
            }

            /// A runner whose every run plays a `Recorder` of `asks` requests, and the replies it received.
            fn recording(asks: usize) -> (Host, Arc<Mutex<Vec<RunReply>>>) {
                let runner = Host::default();
                let received = Arc::new(Mutex::new(Vec::new()));
                let shared = Arc::clone(&received);
                runner.on_submit(Box::new(move |_| {
                    Box::new(Recorder {
                        asks,
                        received: Arc::clone(&shared),
                    })
                }));
                (runner, received)
            }

            fn received(replies: &Mutex<Vec<RunReply>>) -> Vec<RunReply> {
                replies
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            }

            fn a_failed_answer_leaves_the_request_outstanding() {
                let (runner, replies) = recording(1);
                let run = run_id(5);
                let (lost, reply) = (
                    RunReply::Correlation(run_id(10)),
                    RunReply::Correlation(run_id(6)),
                );
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::New),
                    "a fresh id is new"
                );
                assert_eq!(runner.poll(run), Ok(first_request()), "the peer asks");
                runner.fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
                assert_eq!(
                    runner.answer(run, 1, lost).map_err(|error| error.kind()),
                    Err(PortErrorKind::Unavailable),
                    "the failed answer returns the armed kind"
                );
                assert_eq!(received(&replies), Vec::new(), "the peer received nothing");
                assert_eq!(
                    runner.log(run),
                    vec![RunEvent::Asked(1)],
                    "no reply was delivered"
                );
                assert_eq!(
                    runner.poll(run),
                    Ok(first_request()),
                    "request 1 stays outstanding"
                );
                assert_eq!(
                    runner.answer(run, 1, reply.clone()),
                    Ok(()),
                    "the next answer delivers"
                );
                assert_eq!(
                    received(&replies),
                    vec![reply.clone()],
                    "the peer received the retry's reply alone"
                );
                assert_eq!(
                    runner.log(run),
                    vec![RunEvent::Asked(1), RunEvent::Answered(1, reply)],
                    "one hand-over and one delivery"
                );
            }

            fn an_armed_answer_waits_for_the_outstanding_request() {
                let (runner, replies) = recording(2);
                let run = run_id(11);
                let (first, second) = (
                    RunReply::Correlation(run_id(12)),
                    RunReply::Correlation(run_id(13)),
                );
                let other = RunReply::Correlation(run_id(14));
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::New),
                    "a fresh id"
                );
                assert_eq!(runner.poll(run), Ok(first_request()), "the peer asks");
                assert_eq!(runner.answer(run, 1, first.clone()), Ok(()), "answer 1");
                let asked = RunPoll::Asked {
                    seq: 2,
                    request: recorded_request(2),
                };
                assert_eq!(
                    runner.poll(run),
                    Ok(asked.clone()),
                    "the peer asks request 2"
                );
                runner.fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
                assert_eq!(
                    runner
                        .0
                        .answer(run, task(2), 2, other.clone())
                        .map_err(|error| error.kind()),
                    Err(PortErrorKind::Refused),
                    "an answer for another task than the run's leaves the failure armed"
                );
                assert_eq!(
                    runner.answer(run, 1, other.clone()),
                    Ok(()),
                    "a repeat of an answered number leaves the failure armed"
                );
                assert_eq!(
                    runner
                        .answer(run, 3, other.clone())
                        .map_err(|error| error.kind()),
                    Err(PortErrorKind::Refused),
                    "a number no poll handed over leaves the failure armed"
                );
                assert_eq!(
                    runner.answer(run, 2, other).map_err(|error| error.kind()),
                    Err(PortErrorKind::Unavailable),
                    "the answer to the outstanding request uses up the failure"
                );
                assert_eq!(runner.poll(run), Ok(asked), "request 2 stays outstanding");
                assert_eq!(
                    runner.answer(run, 2, second.clone()),
                    Ok(()),
                    "the retry delivers"
                );
                assert_eq!(
                    received(&replies),
                    vec![first.clone(), second.clone()],
                    "the peer received one reply for each request"
                );
                assert_eq!(
                    runner.log(run),
                    vec![
                        RunEvent::Asked(1),
                        RunEvent::Answered(1, first),
                        RunEvent::Asked(2),
                        RunEvent::Answered(2, second),
                    ],
                    "two hand-overs and two deliveries"
                );
            }

            fn each_armed_failure_has_its_own_slot() {
                let (runner, replies) = recording(1);
                let (run, next) = (run_id(21), run_id(23));
                let reply = RunReply::Correlation(run_id(22));
                fn kind<T>(
                    result: Result<T, tod_core::port_error::PortError>,
                ) -> Result<T, PortErrorKind> {
                    result.map_err(|error| error.kind())
                }
                runner.fail_next(FailedCall::Answer, PortErrorKind::Unavailable);
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::New),
                    "an armed Answer leaves a submission alone"
                );
                assert_eq!(runner.poll(run), Ok(first_request()), "the peer asks");
                runner.fail_next(FailedCall::SubmitDropped, PortErrorKind::Refused);
                runner.fail_next(FailedCall::SubmitApplied, PortErrorKind::OutcomeUnknown);
                assert_eq!(
                    kind(runner.answer(run, 1, reply.clone())),
                    Err(PortErrorKind::Unavailable),
                    "the armed Answer stands beside both armed submit failures"
                );
                assert_eq!(
                    runner.answer(run, 1, reply.clone()),
                    Ok(()),
                    "the armed submit failures leave an answer alone"
                );
                assert_eq!(received(&replies), vec![reply], "one delivery");
                assert_eq!(
                    kind(runner.submit(next, task(1))),
                    Err(PortErrorKind::Refused),
                    "the armed drop fails the next submission"
                );
                assert_eq!(runner.runs(), vec![run], "the drop accepted nothing");
                assert_eq!(
                    kind(runner.submit(next, task(1))),
                    Err(PortErrorKind::OutcomeUnknown),
                    "the armed applied failure stood through the drop"
                );
                assert_eq!(
                    runner.runs(),
                    vec![run, next],
                    "the applied submission accepted its run"
                );
            }

            fn a_stopped_run_refuses_every_answer() {
                let (runner, replies) = recording(2);
                let run = run_id(24);
                let (first, late) = (
                    RunReply::Correlation(run_id(25)),
                    RunReply::Correlation(run_id(26)),
                );
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::New),
                    "a fresh id"
                );
                assert_eq!(runner.poll(run), Ok(first_request()), "the peer asks");
                assert_eq!(runner.answer(run, 1, first.clone()), Ok(()), "answer 1");
                let second = RunPoll::Asked {
                    seq: 2,
                    request: recorded_request(2),
                };
                assert_eq!(runner.poll(run), Ok(second), "the peer asks request 2");
                assert_eq!(runner.stop(run), Ok(()), "stop with request 2 outstanding");
                for seq in [1, 2, 3] {
                    assert_eq!(
                        runner
                            .answer(run, seq, late.clone())
                            .map_err(|error| error.kind()),
                        Err(PortErrorKind::Refused),
                        "a stopped run refuses number {seq}: 1 was answered, 2 was dropped and 3 was never asked"
                    );
                }
                assert_eq!(
                    received(&replies),
                    vec![first.clone()],
                    "the peer received the one reply accepted before the stop"
                );
                assert_eq!(
                    runner.log(run),
                    vec![
                        RunEvent::Asked(1),
                        RunEvent::Answered(1, first),
                        RunEvent::Asked(2),
                        RunEvent::Stopped,
                        RunEvent::Ended(RunEnd::Stopped),
                    ],
                    "two hand-overs, one delivery, one stop and one end"
                );
            }

            fn an_exit_logs_one_end_and_runs_keep_their_order() {
                let runner = Host::default();
                runner.on_submit(Box::new(|_| peer(SuiteScript::Echo { asks: 1 })));
                let (run, lower) = (run_id(16), run_id(15));
                let reply = RunReply::Correlation(run_id(17));
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::New),
                    "a fresh id"
                );
                assert_eq!(runner.poll(run), Ok(first_request()), "the peer asks");
                assert_eq!(runner.answer(run, 1, reply.clone()), Ok(()), "answer 1");
                let exited = RunPoll::Ended(RunEnd::Exited);
                assert_eq!(runner.poll(run), Ok(exited.clone()), "the peer exited");
                let mut log = vec![
                    RunEvent::Asked(1),
                    RunEvent::Answered(1, reply),
                    RunEvent::Ended(RunEnd::Exited),
                ];
                assert_eq!(runner.log(run), log, "one end after the last reply");
                assert_eq!(runner.stop(run), Ok(()), "stop on an ended run is Ok");
                log.push(RunEvent::Stopped);
                assert_eq!(
                    runner.log(run),
                    log,
                    "the stop logs Stopped and no second end"
                );
                assert_eq!(runner.poll(run), Ok(exited), "the first cause stays");
                assert_eq!(
                    runner.submit(lower, task(2)),
                    Ok(Submitted::New),
                    "a lower id"
                );
                assert_eq!(
                    runner.runs(),
                    vec![run, lower],
                    "the accepted ids stand in the order of their acceptance"
                );
                assert_eq!(
                    runner.log(lower),
                    Vec::new(),
                    "a run that no poll reached has an empty log"
                );
                assert_eq!(runner.log(run), log, "each id reads its own run's log");
            }

            /// Asks request 1 and panics on its reply.
            struct PanicsOnReply;

            impl ScriptedPeer for PanicsOnReply {
                fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                    assert!(reply.is_none(), "the peer panics on its reply");
                    PeerMove::Ask(RunRequest::ModelCall(Vec::new()))
                }
            }

            /// The message of the panic that `call` raises.
            fn panic_of(call: impl FnOnce()) -> String {
                let payload = catch_unwind(AssertUnwindSafe(call)).expect_err("the call panics");
                payload
                    .downcast_ref::<&str>()
                    .map(|text| (*text).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .expect("a panic with a message")
            }

            fn a_panicking_factory_or_peer_leaves_its_run_idle() {
                let stopped = RunPoll::Ended(RunEnd::Stopped);
                let runner = Host::default();
                runner.on_submit(Box::new(|_| panic!("the factory panics")));
                let run = run_id(18);
                let message = panic_of(|| {
                    let _ = runner.submit(run, task(1));
                });
                assert_eq!(message, "the factory panics", "the factory's own panic");
                assert_eq!(runner.runs(), vec![run], "the id stands accepted");
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::Duplicate),
                    "no restart"
                );
                assert_eq!(runner.poll(run), Ok(RunPoll::Idle), "the run polls Idle");
                assert_eq!(runner.stop(run), Ok(()), "stop ends the run");
                assert_eq!(runner.poll(run), Ok(stopped.clone()), "the run stopped");
                assert_eq!(
                    runner.log(run),
                    vec![RunEvent::Stopped, RunEvent::Ended(RunEnd::Stopped)],
                    "one stop and one end"
                );

                let runner = Host::default();
                runner.on_submit(Box::new(|_| Box::new(PanicsOnReply)));
                let run = run_id(19);
                let reply = RunReply::Correlation(run_id(20));
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::New),
                    "a fresh id"
                );
                assert_eq!(runner.poll(run), Ok(first_request()), "the peer asks");
                let message = panic_of(|| {
                    let _ = runner.answer(run, 1, reply.clone());
                });
                assert_eq!(
                    message, "the peer panics on its reply",
                    "the peer's own panic"
                );
                assert_eq!(runner.poll(run), Ok(RunPoll::Idle), "the run polls Idle");
                assert_eq!(
                    runner.answer(run, 1, reply.clone()),
                    Ok(()),
                    "the answer stands accepted"
                );
                assert_eq!(
                    runner
                        .answer(run, 2, reply.clone())
                        .map_err(|error| error.kind()),
                    Err(PortErrorKind::Refused),
                    "no request 2 was asked"
                );
                assert_eq!(runner.stop(run), Ok(()), "stop ends the run");
                assert_eq!(runner.poll(run), Ok(stopped), "the run stopped");
                assert_eq!(
                    runner.log(run),
                    vec![
                        RunEvent::Asked(1),
                        RunEvent::Answered(1, reply),
                        RunEvent::Stopped,
                        RunEvent::Ended(RunEnd::Stopped),
                    ],
                    "one delivery, one stop and one end"
                );
            }

            fn a_call_for_another_task_is_refused_in_each_state_of_a_run() {
                type Call<'a> = (&'a str, &'a dyn Fn() -> Result<(), PortError>);
                let (runner, replies) = recording(3);
                let run = run_id(27);
                let (reply, late) = (
                    RunReply::Correlation(run_id(28)),
                    RunReply::Correlation(run_id(29)),
                );
                let twin =
                    TaskId::mint(Timestamp::from_millis(6), 1).expect("a time inside the id range");
                let refused_for_another = |state: &str| {
                    for another in [task(2), twin] {
                        let calls: [Call; 4] = [
                            ("poll", &|| runner.0.poll(run, another).map(drop)),
                            ("answer", &|| runner.0.answer(run, another, 1, late.clone())),
                            ("stop", &|| runner.0.stop(run, another)),
                            ("submit", &|| runner.submit(run, another).map(drop)),
                        ];
                        let log = runner.log(run);
                        for (call, make) in calls {
                            assert_eq!(
                                make().map_err(|error| error.kind()),
                                Err(PortErrorKind::Refused),
                                "a {call} for another task of a run that {state} is Refused"
                            );
                            assert_eq!(
                                runner.log(run),
                                log,
                                "the refused {call} leaves the log of a run that {state} as it was"
                            );
                        }
                    }
                };
                assert_eq!(
                    runner.submit(run, task(1)),
                    Ok(Submitted::New),
                    "a fresh id"
                );
                refused_for_another("asks ahead of its first hand-over");
                assert_eq!(
                    runner
                        .answer(run, 1, late.clone())
                        .map_err(|error| error.kind()),
                    Err(PortErrorKind::Refused),
                    "no poll for the run's task handed request 1 over"
                );
                for seq in 1..=3_u8 {
                    let asked = RunPoll::Asked {
                        seq: u64::from(seq),
                        request: recorded_request(usize::from(seq)),
                    };
                    assert_eq!(
                        runner.poll(run),
                        Ok(asked),
                        "the hand-over of request {seq}"
                    );
                    assert_eq!(
                        runner.answer(run, u64::from(seq), reply.clone()),
                        Ok(()),
                        "answer {seq}"
                    );
                }
                let idle = "lives with no request";
                assert_eq!(runner.poll(run), Ok(RunPoll::Idle), "the run {idle}");
                refused_for_another(idle);
                assert_eq!(runner.poll(run), Ok(RunPoll::Idle), "the run lives on");
                assert_eq!(runner.stop(run), Ok(()), "stop on the live run is Ok");
                let stopped = RunPoll::Ended(RunEnd::Stopped);
                assert_eq!(runner.poll(run), Ok(stopped.clone()), "the run stopped");
                refused_for_another("ended as Stopped");
                assert_eq!(runner.poll(run), Ok(stopped), "the first cause stays");
                assert_eq!(
                    received(&replies),
                    vec![reply.clone(); 3],
                    "the peer received the three replies of the run's task"
                );
                let mut log = Vec::new();
                for seq in 1..=3 {
                    log.push(RunEvent::Asked(seq));
                    log.push(RunEvent::Answered(seq, reply.clone()));
                }
                log.extend([RunEvent::Stopped, RunEvent::Ended(RunEnd::Stopped)]);
                assert_eq!(
                    runner.log(run),
                    log,
                    "a hand-over and a delivery for each request, one stop and one end"
                );
            }

            fn a_dropped_submission_binds_its_id_to_no_task() {
                let runner = Host::default();
                let made = counting(&runner, SuiteScript::AskThenHang);
                let run = run_id(30);
                runner.fail_next(FailedCall::SubmitDropped, PortErrorKind::OutcomeUnknown);
                assert_eq!(
                    runner.submit(run, task(1)).map_err(|error| error.kind()),
                    Err(PortErrorKind::OutcomeUnknown),
                    "the dropped submission returns the armed kind"
                );
                assert_eq!(
                    runner.submit(run, task(2)),
                    Ok(Submitted::New),
                    "the dropped submission accepted nothing, so the id is new to another task"
                );
                assert_eq!(made.load(Ordering::SeqCst), 1, "one peer for the id");
                assert_eq!(
                    runner.submit(run, task(1)).map_err(|error| error.kind()),
                    Err(PortErrorKind::Refused),
                    "the run belongs to the task of its accepted submit"
                );
                assert_eq!(
                    runner.0.poll(run, task(2)),
                    Ok(first_request()),
                    "the run's task polls its request"
                );
            }
        }
    }

    mod sandbox {
        use std::sync::Arc;

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::compute::{Compute, InMemoryCompute, Instance};
        use tod_core::ports::intake::Arrival;
        use tod_core::ports::sandbox::{
            InMemorySandbox, JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox,
            Submission, Submitted, conformance, conformance_recovery,
        };
        use tod_core::records::{CorrelationId, DeliveryKey, EventKind, TaskId, Timestamp};

        const COMMANDS: [&[u8]; 2] = [b"\x01first\0\xff request", b"\x01second request"];

        /// The 7 ms timestamp distinguishes these job ids from suite ids minted at 0 ms.
        fn job(draw: u128) -> CorrelationId {
            CorrelationId::mint(Timestamp::from_millis(7), draw)
                .expect("a time inside the id range")
        }

        fn ended_job() -> InMemorySandbox {
            let compute = Arc::new(InMemoryCompute::default());
            let sandbox = InMemorySandbox::new(Arc::clone(&compute));
            let owner =
                TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range");
            let instance = compute
                .provision(owner, Timestamp::from_millis(60_000))
                .expect("provision answers");
            let submitted = sandbox.submit(instance, job(1), b"\x01ended");
            assert_eq!(submitted, Ok(Submitted::New), "submit answers");
            assert_eq!(
                sandbox.submitted(),
                [Submission {
                    instance: Instance::new(1),
                    correlation: job(1),
                    answer: Ok(Submitted::New),
                }],
                "submitted holds the one call of a fresh sandbox"
            );
            assert_eq!(compute.release(instance), Ok(()), "release answers");
            sandbox
        }

        #[test]
        fn in_memory() {
            #[track_caller]
            fn read(
                sandbox: &InMemorySandbox,
                job: CorrelationId,
                from: u64,
                max: usize,
            ) -> JobLog {
                sandbox.log(job, from, max).expect("the log reads")
            }
            fn logged(bytes: &[u8], next: u64) -> JobLog {
                JobLog {
                    bytes: bytes.to_vec(),
                    next,
                }
            }
            fn kind_of<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
                answer.map_err(|error| error.kind())
            }

            let compute = Arc::new(InMemoryCompute::default());
            let sandbox = InMemorySandbox::new(Arc::clone(&compute));
            let owner =
                TaskId::mint(Timestamp::from_millis(5), 1).expect("a time inside the id range");
            let until = Timestamp::from_millis(60_000);
            let provision = |until| compute.provision(owner, until).expect("provision answers");
            let probe = |handle| sandbox.probe(handle);

            assert_eq!(
                ResourceKind::ALL,
                [
                    ResourceKind::Job,
                    ResourceKind::Workspace,
                    ResourceKind::Cache
                ],
                "ALL holds each kind once, in declaration order"
            );
            let mut order = [Presence::Live, Presence::Unknown, Presence::Gone];
            order.sort();
            assert_eq!(
                order,
                [Presence::Unknown, Presence::Gone, Presence::Live],
                "presence orders unknown before gone before live"
            );
            let first = Instance::new(1);
            let unissued = [
                ResourceHandle::Workspace(first),
                ResourceHandle::Cache(first),
            ];
            assert_eq!(
                unissued.map(probe),
                [Presence::Gone; 2],
                "the workspace and the cache of an instance not yet issued are gone"
            );
            let instance = provision(until);
            assert_eq!(instance, first, "handles are numbered from 1");
            assert_eq!(
                unissued.map(probe),
                [Presence::Live; 2],
                "the workspace and the cache of a live instance with no job are live, after a gone answer too"
            );
            let logged_job = job(1);
            let handles = [
                ResourceHandle::Job(logged_job),
                ResourceHandle::Workspace(instance),
                ResourceHandle::Cache(instance),
            ];
            assert_eq!(
                handles.map(ResourceHandle::kind),
                [
                    ResourceKind::Job,
                    ResourceKind::Workspace,
                    ResourceKind::Cache
                ],
                "each handle names its kind"
            );
            let never = Instance::new(u64::MAX);
            let never_handles = [
                ResourceHandle::Workspace(never),
                ResourceHandle::Cache(never),
            ];
            assert_eq!(
                never_handles.map(probe),
                [Presence::Gone; 2],
                "never issued"
            );
            let zero = Instance::new(0);
            assert_eq!(
                [ResourceHandle::Workspace(zero), ResourceHandle::Cache(zero)].map(probe),
                [Presence::Gone; 2],
                "the handle 0 is never issued"
            );
            assert_eq!(
                sandbox
                    .submit(zero, job(60), b"\x01zero")
                    .map_err(|error| error.kind()),
                Err(PortErrorKind::Refused),
                "a submit on the handle 0 is refused"
            );

            conformance(&sandbox, instance, COMMANDS, 1);
            conformance(&sandbox, instance, COMMANDS, 2);
            let fresh = InMemorySandbox::new(Arc::clone(&compute));
            conformance(&fresh, instance, COMMANDS, 1);

            let reach = |reached| {
                if reached {
                    sandbox.restore();
                } else {
                    sandbox.sever();
                }
            };
            let release = |ended| assert_eq!(compute.release(ended), Ok(()), "release answers");
            conformance_recovery(&sandbox, provision(until), &release, &reach, 3);
            let short = Timestamp::from_millis(30_000);
            let reap = |_: Instance| compute.reap(short);
            let reaped = provision(short);
            conformance_recovery(&sandbox, reaped, &reap, &reach, 4);
            assert_eq!(sandbox.recovery(ResourceKind::Workspace), Recovery::Rebuild);
            assert_eq!(sandbox.recovery(ResourceKind::Cache), Recovery::Recompute);

            let other = provision(until);
            assert_ne!(other, reaped, "a reaped handle is never issued again");
            assert_eq!(
                [
                    ResourceHandle::Workspace(reaped),
                    ResourceHandle::Cache(reaped)
                ]
                .map(probe),
                [Presence::Gone; 2],
                "the resources of a reaped instance stay gone after a later provision"
            );
            assert_eq!(compute.release(reaped), Ok(()), "a late release answers Ok");
            assert_eq!(
                probe(ResourceHandle::Workspace(other)),
                Presence::Live,
                "a late release of a reaped handle ends no other instance"
            );

            let submit = |id, command: &[u8]| kind_of(sandbox.submit(instance, id, command));
            let calls_before = sandbox.submitted().len();
            let mut calls = Vec::new();
            let mut check = |on: Instance,
                             id: CorrelationId,
                             command: &[u8],
                             expected: Result<Submitted, PortErrorKind>,
                             rule: &str| {
                assert_eq!(kind_of(sandbox.submit(on, id, command)), expected, "{rule}");
                calls.push(Submission {
                    instance: on,
                    correlation: id,
                    answer: expected,
                });
            };
            let accepted = Ok(Submitted::New);
            let repeated = Ok(Submitted::Duplicate);
            let refused = Err(PortErrorKind::Refused);
            let unavailable = Err(PortErrorKind::Unavailable);
            let unknown = Err(PortErrorKind::OutcomeUnknown);

            check(
                instance,
                logged_job,
                b"\x01log",
                accepted,
                "a version 1 command is accepted",
            );
            sandbox.append(logged_job, b"ab");
            assert_eq!(read(&sandbox, logged_job, 0, 1), logged(b"a", 1));
            sandbox.append(logged_job, b"cd");
            assert_eq!(read(&sandbox, logged_job, 1, 16), logged(b"bcd", 4));
            assert_eq!(
                read(&sandbox, logged_job, 1, usize::MAX),
                logged(b"bcd", 4),
                "a max whose sum with the offset passes usize::MAX reads the rest"
            );
            assert_eq!(read(&sandbox, logged_job, 0, 16), logged(b"abcd", 4));
            sandbox.append(logged_job, b"");
            assert_eq!(
                read(&sandbox, logged_job, 0, 16),
                logged(b"abcd", 4),
                "an append of no bytes leaves the log"
            );
            assert_eq!(
                read(&sandbox, logged_job, 1, 2),
                logged(b"bc", 3),
                "max counts bytes from the offset"
            );
            assert_eq!(read(&sandbox, logged_job, 2, 1), logged(b"c", 3));
            assert_eq!(
                read(&sandbox, logged_job, 4, 16),
                logged(b"", 4),
                "at the end"
            );
            assert_eq!(read(&sandbox, logged_job, 2, 0), logged(b"", 2), "max 0");
            assert_eq!(
                read(&sandbox, logged_job, 4, 0),
                logged(b"", 4),
                "max 0 at the end"
            );
            assert_eq!(
                kind_of(sandbox.log(logged_job, 5, 1)),
                Err(PortErrorKind::Refused),
                "a read past the end is refused"
            );
            assert_eq!(
                kind_of(sandbox.log(logged_job, 5, 0)),
                Err(PortErrorKind::Refused),
                "a read past the end is refused before a max of 0 returns nothing"
            );
            for from in [1 << 32, (1 << 32) + 1, u64::MAX] {
                assert_eq!(
                    kind_of(sandbox.log(logged_job, from, 1)),
                    Err(PortErrorKind::Refused),
                    "a read past the end is refused at every width of the offset"
                );
            }

            for command in [&b""[..], &[0], &[2]] {
                let rule = "a repeat answers Duplicate before its command is judged";
                check(instance, logged_job, command, repeated, rule);
            }
            let rule = "the key is the correlation id alone, across instances";
            check(other, logged_job, b"\x01log elsewhere", repeated, rule);
            assert_eq!(
                read(&sandbox, logged_job, 0, 16),
                logged(b"abcd", 4),
                "a repeat changes no job"
            );

            let free = job(2);
            for (on, command) in [
                (instance, &b""[..]),
                (instance, &[2, 1][..]),
                (never, &b"\x01never"[..]),
            ] {
                let rule = "an empty command, a byte 0 of another version and a never-issued instance are refused";
                check(on, free, command, refused, rule);
            }
            assert_eq!(
                probe(ResourceHandle::Job(free)),
                Presence::Gone,
                "a refused submit accepts nothing"
            );
            check(instance, free, b"\x01free", accepted, "the id stays free");
            sandbox.append(free, b"0123456789");
            sandbox.append(free, b"abcdefgh");
            assert_eq!(
                read(&sandbox, free, 0, 64),
                logged(b"0123456789abcdefgh", 18),
                "a later append follows the earlier one whole"
            );
            sandbox.append(free, b"\xff\0");
            assert_eq!(
                read(&sandbox, free, 16, 64),
                logged(b"gh\xff\0", 20),
                "a log keeps the bytes of an append as they are, a NUL and a byte that is no text among them"
            );
            assert_eq!(
                read(&sandbox, free, 9, 3),
                logged(b"9ab", 12),
                "a read crosses two appends"
            );

            let ending = provision(until);
            let stranded = job(40);
            check(
                ending,
                stranded,
                b"\x01ending",
                accepted,
                "a submit on a second instance",
            );
            assert_eq!(compute.release(ending), Ok(()), "release answers");
            assert_eq!(
                probe(ResourceHandle::Job(stranded)),
                Presence::Gone,
                "the job of a released instance is gone"
            );
            let rule = "a repeat on a live instance answers Duplicate";
            check(instance, stranded, b"", repeated, rule);
            assert_eq!(
                probe(ResourceHandle::Job(stranded)),
                Presence::Gone,
                "a repeat moves no job to its instance"
            );
            let late = job(41);
            let rule = "a submit on a released instance is refused";
            check(ending, late, b"\x01late", refused, rule);
            check(
                instance,
                late,
                b"\x01late",
                accepted,
                "the refusal left the id free",
            );
            assert_eq!(probe(ResourceHandle::Job(late)), Presence::Live);
            assert_eq!(compute.release(other), Ok(()), "release answers");
            assert_eq!(
                probe(ResourceHandle::Job(logged_job)),
                Presence::Live,
                "ending the instance a repeat named leaves the job on its own instance"
            );
            let rule = "a late repeat on a released instance answers Duplicate";
            check(other, logged_job, b"", repeated, rule);
            assert_eq!(read(&sandbox, logged_job, 0, 16), logged(b"abcd", 4));

            sandbox.sever();
            for (id, from) in [(stranded, 0), (job(3), 0), (logged_job, 99)] {
                assert_eq!(
                    kind_of(sandbox.log(id, from, 1)),
                    Err(PortErrorKind::Unavailable),
                    "a severed log read is unavailable before it is refused"
                );
            }
            let severed = job(42);
            for (on, id, command) in [
                (ending, severed, &b"\x01ended"[..]),
                (instance, severed, &b""[..]),
                (instance, logged_job, &b"\x01log"[..]),
            ] {
                let rule =
                    "a severed submit is unavailable before it is refused or answered Duplicate";
                check(on, id, command, unavailable, rule);
            }
            sandbox.restore();
            assert_eq!(
                probe(ResourceHandle::Job(severed)),
                Presence::Gone,
                "a severed submit accepts nothing"
            );

            for (draw, kind) in (10..).zip([
                PortErrorKind::Unavailable,
                PortErrorKind::Refused,
                PortErrorKind::OutcomeUnknown,
            ]) {
                let id = job(draw);
                sandbox.fail_next_submit(kind);
                sandbox.append(logged_job, b"");
                assert_eq!(
                    read(&sandbox, logged_job, 0, 16),
                    logged(b"abcd", 4),
                    "an append and a log read leave the armed fault for the next submit"
                );
                assert_eq!(
                    probe(ResourceHandle::Job(logged_job)),
                    Presence::Live,
                    "a probe leaves the armed fault for the next submit"
                );
                check(
                    instance,
                    id,
                    b"\x01failed",
                    Err(kind),
                    "the armed fault fires",
                );
                assert_eq!(
                    probe(ResourceHandle::Job(id)),
                    Presence::Gone,
                    "a failed submit accepts nothing"
                );
                check(instance, id, b"\x01failed", accepted, "the id stays free");
            }

            let spare = provision(until);
            let lost = job(20);
            sandbox.lose_next_submit_response();
            assert_eq!(
                read(&sandbox, logged_job, 0, 16),
                logged(b"abcd", 4),
                "a log read leaves the armed lost response for the next submit"
            );
            assert_eq!(
                probe(ResourceHandle::Job(logged_job)),
                Presence::Live,
                "a probe leaves the armed lost response for the next submit"
            );
            let rule = "the lost response answers OutcomeUnknown";
            check(spare, lost, b"\x01lost", unknown, rule);
            assert_eq!(
                probe(ResourceHandle::Job(lost)),
                Presence::Live,
                "the submit whose response was lost accepted its job"
            );
            assert_eq!(
                read(&sandbox, lost, 0, 16),
                logged(b"", 0),
                "the job accepted behind a lost response starts with an empty log"
            );
            check(
                spare,
                lost,
                b"\x01lost",
                repeated,
                "a retry answers Duplicate",
            );
            assert_eq!(compute.release(spare), Ok(()), "release answers");
            assert_eq!(
                [ResourceHandle::Job(lost), ResourceHandle::Job(logged_job)].map(probe),
                [Presence::Gone, Presence::Live],
                "the lost call's job runs on the instance it named"
            );
            for (draw, on, command) in [(25, instance, &b""[..]), (26, ending, &b"\x01ended"[..])] {
                let id = job(draw);
                sandbox.lose_next_submit_response();
                check(on, id, command, unknown, "a lost response hides a refusal");
                assert_eq!(
                    probe(ResourceHandle::Job(id)),
                    Presence::Gone,
                    "the refused call whose response was lost accepted nothing"
                );
                check(instance, id, b"\x01retry", accepted, "the id stays free");
            }
            sandbox.lose_next_submit_response();
            check(
                instance,
                logged_job,
                b"\x01log",
                unknown,
                "a lost response hides a Duplicate",
            );
            assert_eq!(
                read(&sandbox, logged_job, 0, 16),
                logged(b"abcd", 4),
                "the repeat whose response was lost changes no job"
            );
            check(
                instance,
                logged_job,
                b"\x01log",
                repeated,
                "the next call is unarmed",
            );

            sandbox.fail_next_submit(PortErrorKind::Unavailable);
            let rule = "a reached armed failure fires before Duplicate";
            check(instance, logged_job, b"\x01log", unavailable, rule);
            assert_eq!(
                read(&sandbox, logged_job, 0, 16),
                logged(b"abcd", 4),
                "the failed repeat changes no job"
            );
            check(
                instance,
                logged_job,
                b"\x01log",
                repeated,
                "the next call is unarmed",
            );
            for (draw, on, command) in [(27, instance, &b""[..]), (28, ending, &b"\x01ended"[..])] {
                let id = job(draw);
                sandbox.fail_next_submit(PortErrorKind::Unavailable);
                let rule = "a reached armed failure fires before a refusal";
                check(on, id, command, unavailable, rule);
                assert_eq!(
                    probe(ResourceHandle::Job(id)),
                    Presence::Gone,
                    "it accepts nothing"
                );
                check(
                    instance,
                    id,
                    b"\x01retry",
                    accepted,
                    "the next call is unarmed",
                );
            }

            let replaced_by_loss = job(34);
            sandbox.fail_next_submit(PortErrorKind::Refused);
            sandbox.lose_next_submit_response();
            check(
                instance,
                replaced_by_loss,
                b"\x01armed",
                unknown,
                "the later arm replaces the earlier",
            );
            assert_eq!(probe(ResourceHandle::Job(replaced_by_loss)), Presence::Live);
            check(
                instance,
                replaced_by_loss,
                b"\x01armed",
                repeated,
                "one arm stands at a time",
            );
            let replaced_by_failure = job(35);
            sandbox.lose_next_submit_response();
            sandbox.fail_next_submit(PortErrorKind::Refused);
            check(
                instance,
                replaced_by_failure,
                b"\x01armed",
                refused,
                "the later arm replaces the earlier",
            );
            assert_eq!(
                probe(ResourceHandle::Job(replaced_by_failure)),
                Presence::Gone
            );
            check(
                instance,
                replaced_by_failure,
                b"\x01armed",
                accepted,
                "one arm stands at a time",
            );

            sandbox.fail_next_submit(PortErrorKind::Refused);
            sandbox.sever();
            sandbox.restore();
            let kept = job(22);
            let rule = "a sever and a restore with no submit between them leave the armed fault";
            check(instance, kept, b"\x01armed", refused, rule);
            assert_eq!(probe(ResourceHandle::Job(kept)), Presence::Gone);
            sandbox.lose_next_submit_response();
            sandbox.sever();
            sandbox.restore();
            let kept_lost = job(24);
            let rule =
                "a sever and a restore with no submit between them leave the armed lost response";
            check(instance, kept_lost, b"\x01armed", unknown, rule);
            assert_eq!(probe(ResourceHandle::Job(kept_lost)), Presence::Live);
            for (draw, lose) in [(21, false), (23, true)] {
                let id = job(draw);
                if lose {
                    sandbox.lose_next_submit_response();
                } else {
                    sandbox.fail_next_submit(PortErrorKind::Refused);
                }
                sandbox.sever();
                let rule = "a severed call answers Unavailable and consumes the armed fault";
                check(instance, id, b"\x01severed", unavailable, rule);
                sandbox.restore();
                assert_eq!(
                    probe(ResourceHandle::Job(id)),
                    Presence::Gone,
                    "the severed call accepted nothing"
                );
                check(
                    instance,
                    id,
                    b"\x01severed",
                    accepted,
                    "the fault was consumed",
                );
            }
            assert_eq!(
                sandbox.submitted()[calls_before..],
                calls[..],
                "submitted holds each call with its instance, id and answer"
            );

            let submitted = sandbox.submitted();
            let live = compute.live();
            sandbox.sever();
            assert_eq!(handles.map(probe), [Presence::Unknown; 3], "severed");
            assert_eq!(
                sandbox.submitted(),
                submitted,
                "submitted lists every call while the authority is severed"
            );
            assert_eq!(
                never_handles.map(probe),
                [Presence::Unknown; 2],
                "a never-issued workspace and cache read unknown while severed"
            );
            assert_eq!(
                kind_of(sandbox.log(logged_job, 0, 16)),
                Err(PortErrorKind::Unavailable),
                "severed"
            );
            sandbox.sever();
            assert_eq!(
                handles.map(probe),
                [Presence::Unknown; 3],
                "a second sever leaves the authority out of reach"
            );
            sandbox.append(free, b"!");
            sandbox.restore();
            sandbox.restore();
            assert_eq!(
                handles.map(probe),
                [Presence::Live; 3],
                "a second restore leaves the authority reached"
            );
            assert_eq!(
                read(&sandbox, free, 19, 4),
                logged(b"\0!", 21),
                "append extends the log while the authority is severed"
            );
            assert_eq!(
                never_handles.map(probe),
                [Presence::Gone; 2],
                "once reached they read gone again"
            );
            assert_eq!(
                sandbox.submitted(),
                submitted,
                "a severed authority changes no job"
            );
            assert_eq!(
                compute.live(),
                live,
                "a severed authority changes no instance"
            );
            assert_eq!(read(&sandbox, logged_job, 0, 16), logged(b"abcd", 4));

            let finished: [(CorrelationId, &[u8], &[u8], &str); 2] = [
                (
                    job(30),
                    b"\x01one",
                    b"result one",
                    "0000000000070000000000000000001e",
                ),
                (
                    job((0xabcd << 64) | 30),
                    b"\x01two",
                    b"result\0\xff two",
                    "000000000007abcd000000000000001e",
                ),
            ];
            let versioned = job(50);
            for version in (0..=u8::MAX).filter(|&version| version != 1) {
                assert_eq!(
                    submit(versioned, &[version, 1]),
                    Err(PortErrorKind::Refused),
                    "a command whose byte 0 is {version} is refused"
                );
            }
            assert_eq!(
                probe(ResourceHandle::Job(versioned)),
                Presence::Gone,
                "a refused version accepts nothing"
            );
            for (id, command, _, _) in finished {
                assert_eq!(submit(id, command), Ok(Submitted::New));
                sandbox.append(id, command);
            }
            for (id, command, result, key) in finished {
                let expected = Arrival::new(
                    DeliveryKey::new(key).expect("a valid key"),
                    EventKind::new("tool-result").expect("a valid label"),
                    vec![],
                    result.to_vec(),
                )
                .with_correlation_id(id);
                assert_eq!(sandbox.finish(id, result), expected, "the result's arrival");
                assert_eq!(
                    probe(ResourceHandle::Job(id)),
                    Presence::Live,
                    "the first finish leaves the job live"
                );
                assert_eq!(
                    read(&sandbox, id, 0, 64),
                    logged(command, 4),
                    "the first finish leaves the log"
                );
                sandbox.sever();
                let severed = sandbox.finish(id, result);
                sandbox.restore();
                assert_eq!(
                    severed, expected,
                    "finish returns the arrival while the authority is severed"
                );
                assert_eq!(probe(ResourceHandle::Job(id)), Presence::Live);
                assert_eq!(
                    read(&sandbox, id, 0, 64),
                    logged(command, 4),
                    "finish leaves the log, and each job of one instance keeps its own log"
                );
            }
            assert_eq!(
                read(&sandbox, logged_job, 0, 64),
                logged(b"abcd", 4),
                "another job's appends leave this job's log"
            );
            for draw in 1_000..1_300 {
                assert_eq!(submit(job(draw), b"\x01more"), Ok(Submitted::New));
            }
            assert_eq!(
                submit(logged_job, b"\x01log"),
                Ok(Submitted::Duplicate),
                "an accepted id answers Duplicate behind 300 later jobs"
            );
            assert_eq!(probe(ResourceHandle::Job(logged_job)), Presence::Live);
            assert_eq!(read(&sandbox, logged_job, 0, 64), logged(b"abcd", 4));
            assert_eq!(
                ResourceKind::ALL.map(|kind| sandbox.recovery(kind)),
                [Recovery::Reattach, Recovery::Rebuild, Recovery::Recompute],
                "each kind declares its recovery behind every job of the case"
            );
            assert_eq!(
                format!("{sandbox:?}"),
                "InMemorySandbox { .. }",
                "Debug formats no field"
            );
        }

        #[test]
        #[should_panic(expected = "the sandbox does not hold job")]
        fn append_to_a_job_never_submitted_panics() {
            InMemorySandbox::new(Arc::new(InMemoryCompute::default())).append(job(1), b"a");
        }

        #[test]
        #[should_panic(expected = "the sandbox does not hold job")]
        fn append_to_a_job_of_an_ended_instance_panics() {
            ended_job().append(job(1), b"a");
        }

        #[test]
        #[should_panic(expected = "the sandbox does not hold job")]
        fn finish_of_a_job_never_submitted_panics() {
            let _arrival =
                InMemorySandbox::new(Arc::new(InMemoryCompute::default())).finish(job(1), b"r");
        }

        #[test]
        #[should_panic(expected = "the sandbox does not hold job")]
        fn finish_of_a_job_of_an_ended_instance_panics() {
            let _arrival = ended_job().finish(job(1), b"r");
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

        #[test]
        fn suite_indexes_each_text_under_ids_drawn_from_its_run() {
            let search = InMemorySearch::default();
            conformance(&search, 3);
            let (at, mint) = (Timestamp::from_millis(0), "time 0 lies inside the id range");
            let [home, other] = [0x3_0001, 0x3_0002]
                .map(|draw| CompartmentId::of(ScopeId::mint(at, draw).expect(mint)));
            for (compartment, text, draw) in [
                (home, "emerald", 0x3_0003),
                (home, "birch", 0x3_0004),
                (home, "amber", 0x3_0005),
                (other, "dahlia", 0x3_0003),
                (other, "amber", 0x3_0006),
            ] {
                let key = Key::Subject(SubjectId::mint(at, draw).expect(mint));
                let found = search.query(compartment, text, 8);
                assert_eq!(found, Ok(vec![key]), "{text} under the draw {draw:#x}");
            }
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

        #[test]
        fn suite_leaves_each_task_held_by_a_worker_drawn_from_its_run() {
            let engine = InMemoryTaskEngine::default();
            let (at, mint) = (Timestamp::from_millis(0), "time 0 lies inside the id range");
            let tasks = [1, 2].map(|n| TaskId::mint(at, n).expect(mint));
            conformance(&engine, tasks, 3);
            let outsider = WorkerId::mint(at, 0x3_0009).expect(mint);
            for (task, draw) in tasks.into_iter().zip([0x3_0001, 0x3_0002]) {
                assert_eq!(engine.claim(task, outsider), Ok(None), "the task is held");
                let holder = WorkerId::mint(at, draw).expect(mint);
                assert_eq!(
                    engine.claim(task, holder),
                    Ok(FencingToken::new(1)),
                    "the holder's claim returns token 1"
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
