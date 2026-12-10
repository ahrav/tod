mod conformance {
    mod record_store {
        use tod_core::ports::record_store::{
            CommitError, Expect, Guard, InMemoryRecordStore, PageLimit, PendingSummary, Record,
            RecordKind, RecordStore, TRANSACTION_BOUND, Transaction, Versioned, conformance,
            conformance_indexed,
        };
        use tod_core::records::{
            Alias, CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey,
            Event, EventId, EventKind, EventStatus, FencingToken, SchemaVersion, ScopeId, SourceId,
            Subject, SubjectId, SubjectKind, TaskId, Timestamp, Trigger, Wait, WaitState,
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
                    )
                };
                let one = PendingSummary::new(1, Some(later)).expect("a valid summary");
                let expected = (
                    Ok(Some(Versioned::new(pending.clone(), 1))),
                    Ok(one),
                    Ok(vec![Versioned::new(pending, 1)]),
                    Ok(vec![Versioned::new(open, 1)]),
                );
                assert_eq!(
                    reads(&worker),
                    expected,
                    "a killed handle still answers the four reads"
                );
                let mut handled = event;
                handled.status = EventStatus::Handled;
                let mut settled = wait;
                settled.state = WaitState::Cancelled;
                let handled = Record::Event(handled);
                let settle = Transaction::new()
                    .put(handled.clone(), Expect::Version(1))
                    .put(Record::Wait(settled), Expect::Version(1));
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
                );
                let rule = "a killed handle answers the four reads after another handle's commit";
                assert_eq!(reads(&worker), expected, "{rule}");
            }
        }
    }
}
