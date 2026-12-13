//! The `p2` tests exercise the producer-to-kernel hand-over through the spool, the SQLite record store and the
//! local blob store. Run one case with
//! `TOD_SEED=<seed> cargo test -p tod --test acceptance_p2 -- acceptance::p2::<case> --exact`, where `TOD_SEED` is
//! a decimal u64 that defaults to 0. The filter `acceptance::p2::` selects the two hand-over cases.
#![cfg(all(unix, feature = "store-sqlite", feature = "blob-fs"))]

#[path = "../../tod-intake-spool/tests/support/kill.rs"]
mod kill;
#[path = "../../tod-intake-spool/tests/support/scratch.rs"]
mod scratch;

#[path = "p2/burst.rs"]
mod burst;
#[path = "p2/cuts.rs"]
mod cuts;
#[path = "p2/seam.rs"]
mod seam;
#[path = "p2/shared.rs"]
mod shared;

mod acceptance {
    mod p2 {
        #[test]
        fn burst_with_the_kernel_stopped_loses_nothing() {
            crate::burst::run("acceptance::p2::burst_with_the_kernel_stopped_loses_nothing");
        }

        #[test]
        fn kill_at_each_cut_of_the_hand_over() {
            crate::cuts::run("acceptance::p2::kill_at_each_cut_of_the_hand_over");
        }
    }
}

mod bounds {
    use std::sync::Arc;

    use tod::stores;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::ports::intake::Arrival;
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
    use tod_core::records::{
        CancelRule, CompartmentId, ContentHash, DeliveryId, Event, EventId, Key, Serves, SourceId,
        Task, TaskId, Timestamp, Trigger, Wait,
    };
    use tod_intake_spool::IntakeSpool;
    use tod_kernel::Kernel;
    use tod_store_sqlite::SqliteStore;

    use crate::kill::{self, Draws};
    use crate::seam::{self, Seam};
    use crate::shared::{Case, HOUR, entropy, register, source, spool_time, worker};

    fn stored(records: &SqliteStore, id: EventId) -> (Event, u64) {
        let row = records.get(&Key::Event(id)).expect("a read of the event");
        let row = row.expect("the event is stored");
        let version = row.version();
        let Record::Event(event) = row.into_record() else {
            panic!("an event under an event key");
        };
        (event, version)
    }

    fn wait(
        records: &SqliteStore,
        arrival: &Arrival,
        compartment: CompartmentId,
        draw: u128,
    ) -> TaskId {
        let now = records.now().expect("the store's time");
        let id = TaskId::mint(now, draw).expect("a task id");
        let scope = compartment.scope();
        let task = Task::new(id, Serves::Goal, scope, compartment, now);
        let correlation = arrival
            .correlation_id()
            .expect("the arrival's correlation id");
        let deadline = Timestamp::from_millis(now.as_millis() + HOUR);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let wait = Wait::new(
            correlation,
            id,
            trigger,
            deadline,
            rule,
            scope,
            compartment,
            now,
        );
        let fixture = Transaction::new()
            .put(Record::Task(task), Expect::Absent)
            .put(Record::Wait(wait), Expect::Absent);
        records.commit(fixture).expect("the fixture commit");
        id
    }

    #[test]
    fn the_largest_arrival_append_takes_is_taken_in_and_bound() {
        let seed = kill::seed();
        let mut draws = Draws::new(seed);
        let arrival = crate::burst::largest(&mut draws);
        let now = Timestamp::from_millis(spool_time(&mut draws));
        let (scope, task) = (u128::from(draws.next()), u128::from(draws.next()));
        let case = Case::new("bounds");
        let spool = Arc::new(IntakeSpool::create(&case.spool, now).expect("the spool is made"));
        let ci = source(&"s".repeat(SourceId::MAX_LEN));
        spool
            .append(&ci, &arrival)
            .expect("append takes the arrival");
        let made = stores::create(&case.root).expect("both stores are made");
        let records = Arc::new(made.records);
        let blobs = Arc::new(made.blobs);
        let compartment = register(&records, &ci, scope);
        let waiting = wait(&records, &arrival, compartment, task);
        let seam = Seam::child(None);
        let ports = seam::ports(
            &seam,
            records.clone(),
            blobs.clone(),
            spool,
            entropy(seed, 0),
        );
        let kernel = Kernel::new(ports, worker(seed));
        let outcome = kernel.intake(&ci, 1).expect("intake takes the arrival in");
        let [event] = outcome.stored[..] else {
            panic!("one stored event: {outcome:?}");
        };
        let (taken_in, version) = stored(&records, event);
        let delivery = DeliveryId::new(ci.clone(), arrival.key().clone());
        let fields = (
            &taken_in.delivery_id,
            &taken_in.kind,
            &taken_in.subjects[..],
            taken_in.correlation_id,
            taken_in.task,
        );
        let expected = (
            &delivery,
            arrival.kind(),
            arrival.subjects(),
            arrival.correlation_id(),
            None,
        );
        assert_eq!(fields, expected, "intake keeps the arrival's fields");
        let reference = (taken_in.payload_hash, taken_in.compartment);
        let hash = ContentHash::of(arrival.payload());
        assert_eq!(reference, (hash, compartment), "the payload's reference");
        let task = kernel.bind(event).expect("the binding commits");
        assert_eq!(task, Some(waiting), "the binding names the waiting task");
        let (bound, moved) = stored(&records, event);
        assert!(moved > version, "the binding writes the event");
        let mut expected = taken_in;
        expected.task = task;
        assert_eq!(
            bound, expected,
            "the binding changes the event's task alone"
        );
        let payload = blobs
            .get(bound.compartment, &bound.payload_hash)
            .expect("a read of the payload");
        assert_eq!(
            payload.as_deref(),
            Some(arrival.payload()),
            "the payload reads back"
        );
        drop((kernel, seam, records, blobs));
        case.remove(&[compartment]);
    }
}

mod teardown {
    use std::fs::{self, Permissions};
    use std::os::unix::fs::PermissionsExt;
    use std::panic::{self, AssertUnwindSafe};
    use std::path::Path;

    use tod::stores;
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::Timestamp;
    use tod_intake_spool::IntakeSpool;

    use crate::kill::{self, Draws};
    use crate::scratch::{ENGINE_SUFFIXES, Scratch};
    use crate::shared::{Case, SCRATCH_ROOT, register, source, spool_time};

    fn stands(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    #[test]
    fn a_case_beneath_a_directory_a_group_can_write_removes_nothing() {
        let mut draws = Draws::new(kill::seed());
        let mut outer = Scratch::new(Path::new(SCRATCH_ROOT), "teardown");
        let shared = outer.path().to_path_buf();
        fs::set_permissions(&shared, Permissions::from_mode(0o770)).expect("set 0770");
        let case = Case::under(&shared, "case");
        let now = Timestamp::from_millis(spool_time(&mut draws));
        drop(IntakeSpool::create(&case.spool, now).expect("the spool is made"));
        let made = stores::create(&case.root).expect("both stores are made");
        let compartment = register(&made.records, &source("s"), u128::from(draws.next()));
        let stored = made.blobs.put(compartment, b"payload");
        stored.expect("the blob store takes the payload");
        drop(made);
        let dir = case.dir().to_path_buf();
        let names = case.names(&[compartment]);
        let engine = |file: &Path| {
            ENGINE_SUFFIXES
                .iter()
                .any(|end| file.as_os_str().to_string_lossy().ends_with(end))
        };
        let own: Vec<_> = names.files.iter().filter(|file| !engine(file)).collect();
        assert_eq!(
            own.len(),
            4,
            "the spool's, the record store's, the layout and one blob file"
        );
        assert!(own.iter().all(|file| stands(file)), "the four files stand");
        let standing: Vec<_> = names.files.iter().filter(|file| stands(file)).collect();
        let ended = panic::catch_unwind(AssertUnwindSafe(move || case.remove(&[compartment])));
        let fault = ended.expect_err("the teardown fails");
        let text = fault.downcast_ref::<String>().expect("a formatted panic");
        let expected = format!(
            "the teardown removes nothing: {} lets a group or other user write, mode 770",
            shared.display()
        );
        assert_eq!(text, &expected, "the teardown names the directory");
        for path in standing.iter().copied().chain(&names.dirs) {
            assert!(stands(path), "{} stays in place", path.display());
        }
        fs::set_permissions(&shared, Permissions::from_mode(0o700)).expect("set 0700");
        outer.dir(dir);
        names.record(&mut outer);
        outer.remove();
    }
}
