mod recovery {
    use std::cell::Cell;

    use tod::recovery::drain_after_stop;
    use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::{EventStatus, TaskState, Timestamp};

    #[test]
    fn successor_drains_the_backlog() {
        let family = InMemoryPorts::new(0);
        let calls = Cell::new(0);
        let drained = drain_after_stop(
            &|| {
                calls.set(calls.get() + 1);
                family.worker().ports()
            },
            &|millis| family.record_store().advance(millis),
            &|source, arrival| {
                family.intake().push(source, arrival);
            },
        );
        let drained = drained.expect("the driver's checks hold");
        assert_eq!(drained.items, 384);
        assert_eq!(drained.claims, 384);
        assert_eq!(drained.contexts, 384);
        assert_eq!(drained.steps, 384);
        assert_eq!(drained.polls, 6, "six pages of 64");
        assert_eq!(calls.get(), 2, "the driver takes two workers' ports");
        assert!(
            tod::drained_line(&drained).is_some(),
            "a drain that passes the checks gives a line"
        );
    }

    fn run_with(family: &InMemoryPorts, advance: &dyn Fn(u64)) -> String {
        let drained = drain_after_stop(&|| family.worker().ports(), advance, &|source, arrival| {
            family.intake().push(source, arrival);
        });
        drained.expect_err("the driver refuses the run")
    }

    #[test]
    fn a_clock_move_short_of_the_leases_is_refused() {
        let family = InMemoryPorts::new(0);
        let error = run_with(&family, &|millis| {
            family.record_store().advance(millis - 1);
        });
        assert!(error.contains("one millisecond past the leases"), "{error}");
    }

    #[test]
    fn a_clock_move_past_the_leases_is_refused() {
        let family = InMemoryPorts::new(0);
        let error = run_with(&family, &|millis| {
            family.record_store().advance(millis + 1);
        });
        assert!(error.contains("one millisecond past the leases"), "{error}");
    }

    /// During the driver's clock move, `changed` commits `pick`'s edits to the first record of `kind` for which
    /// `pick` returns `true`, then advances the store clock.
    fn changed(kind: RecordKind, pick: fn(&mut Record) -> bool) -> String {
        let family = InMemoryPorts::new(0);
        run_with(&family, &|millis| {
            let store = family.record_store();
            let rows = store.scan(kind).expect("scan the records");
            let row = rows.into_iter().find_map(|row| {
                let mut record = row.record().clone();
                pick(&mut record).then_some((record, row.version()))
            });
            let (record, version) = row.expect("a record to change");
            let put = Transaction::new().put(record, Expect::Version(version));
            store.commit(put).expect("commit the change");
            store.advance(millis);
        })
    }

    #[test]
    fn a_moved_wait_deadline_fails_the_wait_check() {
        let error = changed(RecordKind::Wait, |record| match record {
            Record::Wait(wait) => {
                wait.deadline = Timestamp::from_millis(wait.deadline.as_millis() + 1);
                true
            }
            _ => false,
        });
        assert!(error.contains("holds the wait"), "{error}");
    }

    #[test]
    fn an_unbound_event_fails_the_binding_check() {
        let error = changed(RecordKind::Event, |record| match record {
            Record::Event(event) if event.status == EventStatus::Handled => {
                event.task = None;
                true
            }
            _ => false,
        });
        assert!(
            error.contains("is bound to None after the drain"),
            "{error}"
        );
    }

    #[test]
    fn a_released_parked_lease_fails_the_holder_check() {
        let error = changed(RecordKind::Task, |record| match record {
            Record::Task(task) if task.state == TaskState::Waiting => {
                (task.lease_holder, task.lease_expires_at) = (None, None);
                true
            }
            _ => false,
        });
        assert!(
            error.contains("stands at") && error.contains("after the drain"),
            "{error}"
        );
    }

    #[test]
    fn a_successor_over_another_store_drains_nothing() {
        let (family, other) = (InMemoryPorts::new(0), InMemoryPorts::new(1));
        let calls = Cell::new(0);
        let drained = drain_after_stop(
            &|| {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    family.worker().ports()
                } else {
                    other.worker().ports()
                }
            },
            &|millis| family.record_store().advance(millis),
            &|source, arrival| {
                family.intake().push(source, arrival);
            },
        );
        let error = drained.expect_err("the driver refuses the run");
        assert!(error.contains("drained 0 items of 384"), "{error}");
    }

    #[test]
    fn an_event_put_back_to_pending_fails_the_check_after_the_drain() {
        let family = InMemoryPorts::new(0);
        let error = run_with(&family, &|millis| {
            let store = family.record_store();
            let events = store.scan(RecordKind::Event).expect("scan the events");
            let handled = events.into_iter().find_map(|row| match row.record() {
                Record::Event(event) if event.status == EventStatus::Handled => {
                    Some((event.clone(), row.version()))
                }
                _ => None,
            });
            let (mut event, version) = handled.expect("the first worker handled an event");
            event.status = EventStatus::Pending;
            let put = Transaction::new().put(Record::Event(event), Expect::Version(version));
            store.commit(put).expect("put the event back to pending");
            store.advance(millis);
        });
        assert!(error.contains("after the drain"), "{error}");
    }

    #[test]
    fn a_clock_near_its_end_gives_an_error() {
        let family = InMemoryPorts::new(0);
        family.record_store().advance(u64::MAX - 86_400_000);
        let error = run_with(&family, &|millis| family.record_store().advance(millis));
        assert!(error.contains("deadline"), "{error}");
    }

    #[cfg(feature = "store-sqlite")]
    mod on_disk {
        use std::fs;
        use std::path::PathBuf;
        use std::time::{SystemTime, UNIX_EPOCH};

        use tod::recovery::on_disk;

        #[test]
        fn a_run_on_disk_gives_its_line_and_leaves_no_directory() {
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            let since = since.map_or(0, |since| since.as_nanos());
            let name = format!("recovery-fresh-{}-{since}", std::process::id());
            let case = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
            fs::create_dir(&case).expect("make the case's directory");
            let line = on_disk(&case).expect("the run on disk passes its checks");
            let start = r#"tod-measure {"measure": "recovery_throughput", "value": "#;
            assert!(line.starts_with(start), "{line}");
            fs::remove_dir(&case).expect("the run left its case's directory empty");
        }
    }
}
