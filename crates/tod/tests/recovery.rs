mod recovery {
    use std::cell::Cell;

    use tod::recovery::{ITEMS, drain_after_stop};
    use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
    use tod_core::ports::wiring::InMemoryPorts;
    use tod_core::records::EventStatus;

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
        assert_eq!(ITEMS, 384);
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

        fn name(case: &str) -> PathBuf {
            let since = SystemTime::now().duration_since(UNIX_EPOCH);
            let since = since.map_or(0, |since| since.as_nanos());
            let name = format!("recovery-{case}-{}-{since}", std::process::id());
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
        }

        #[test]
        fn a_standing_name_is_left_as_it_stands() {
            let run = name("standing");
            let store = run.join("store");
            fs::create_dir_all(&store).expect("make the standing store directory");
            fs::write(store.join("store.db"), b"sentinel").expect("write the sentinel");

            let error = on_disk(&run).expect_err("a standing name is refused");
            assert!(error.contains("make the run directory"), "{error}");
            let kept = fs::read(store.join("store.db")).expect("read the sentinel");
            assert_eq!(kept, b"sentinel");

            fs::remove_file(store.join("store.db")).expect("remove the sentinel");
            fs::remove_dir(&store).expect("remove the store directory");
            fs::remove_dir(&run).expect("remove the run directory");
        }

        #[test]
        fn a_run_on_disk_gives_its_line_and_leaves_no_directory() {
            let run = name("fresh");
            let line = on_disk(&run).expect("the run on disk passes its checks");
            let start = r#"tod-measure {"measure": "recovery_throughput", "value": "#;
            assert!(line.starts_with(start), "{line}");
            assert!(fs::symlink_metadata(&run).is_err(), "the run left {run:?}");
        }
    }
}
