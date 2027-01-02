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
        CancelRule, CompartmentId, ContentHash, DeliveryId, Event, EventId, EventStatus, Key,
        Serves, SourceId, Task, TaskId, Timestamp, Trigger, Wait,
    };
    use tod_intake_spool::IntakeSpool;
    use tod_kernel::Kernel;
    use tod_store_sqlite::{Sole, Store};

    use crate::kill::{self, Draws};
    use crate::seam::{self, Seam};
    use crate::shared::{Case, HOUR, entropy, register, source, spool_time, worker};

    fn stored(records: &Store<Sole>, id: EventId) -> (Event, u64) {
        let row = records.get(&Key::Event(id)).expect("a read of the event");
        let row = row.expect("the event is stored");
        let version = row.version();
        let Record::Event(event) = row.into_record() else {
            panic!("an event under an event key");
        };
        (event, version)
    }

    fn wait(
        records: &Store<Sole>,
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
        let compartment = register(&*records, &ci, scope);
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
        assert_eq!(taken_in.scope, compartment.scope(), "the registered scope");
        assert_eq!(
            taken_in.status,
            EventStatus::Pending,
            "the event starts pending"
        );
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
    use std::fs::{self, File, Permissions};
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;
    use std::panic;
    use std::path::{Path, PathBuf};

    use tod::stores::{self, BLOBS};
    use tod_core::ports::blob_store::BlobStore;
    use tod_core::records::Timestamp;
    use tod_intake_spool::IntakeSpool;

    use crate::kill::{self, Draws};
    use crate::scratch::ENGINE_SUFFIXES;
    use crate::shared::{Case, Names, SCRATCH_ROOT, register, scratch_under, source, spool_time};

    fn stands(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    fn while_group_writable<T>(
        path: &Path,
        action: impl FnOnce() -> T + panic::UnwindSafe,
    ) -> std::thread::Result<T> {
        let dir = File::open(path).expect("open the private directory");
        let original = dir
            .metadata()
            .expect("the directory's metadata")
            .permissions();
        dir.set_permissions(Permissions::from_mode(0o770))
            .expect("set 0770");
        let result = panic::catch_unwind(action);
        dir.set_permissions(original)
            .expect("restore the private mode");
        result
    }

    #[test]
    fn setup_refuses_a_group_writable_ancestor_before_creating_the_case() {
        let mut outer = scratch_under(Path::new(SCRATCH_ROOT), "setup");
        let parent = scratch_under(outer.path(), "parent");
        let path = outer.dir(parent.path());
        let result = while_group_writable(outer.path(), || Case::under(&path, "case"));
        if let Ok(case) = &result {
            outer.dir(case.dir());
        }
        let empty = fs::read_dir(&path)
            .expect("read the fixture parent")
            .next()
            .is_none();
        let expected = format!(
            "the setup creates nothing: {} lets a group or other user write, mode 770",
            outer.path().display()
        );
        outer.remove();
        let fault = result.err().expect("setup refuses the writable ancestor");
        assert_eq!(fault.downcast_ref::<String>(), Some(&expected));
        assert!(empty, "setup must leave the parent empty");
    }

    #[test]
    fn a_case_beneath_a_directory_a_group_can_write_removes_nothing() {
        refused(|shared, _| shared.to_path_buf());
    }

    #[test]
    fn a_store_directory_a_group_can_write_inside_the_case_removes_nothing() {
        refused(|_, case| case.root.join(BLOBS));
    }

    fn contents(names: &Names) -> Vec<Option<Vec<u8>>> {
        let read = |file: &PathBuf| match fs::read(file) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => panic!("read {}: {error}", file.display()),
        };
        names.files.iter().map(read).collect()
    }

    /// `writable` selects the directory to set to mode `0o770` while the teardown runs.
    fn refused(writable: impl FnOnce(&Path, &Case) -> PathBuf) {
        let mut draws = Draws::new(kill::seed());
        let mut outer = scratch_under(Path::new(SCRATCH_ROOT), "teardown");
        let shared = outer.path().to_path_buf();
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
            5,
            "the spool's lock and file, the record store's, the layout and one blob file"
        );
        assert!(own.iter().all(|file| stands(file)), "the five files stand");
        let standing: Vec<_> = names.files.iter().filter(|file| stands(file)).collect();
        let before = contents(&names);
        let writable = writable(&shared, &case);
        let ended = while_group_writable(&writable, move || case.remove(&[compartment]));
        let fault = ended.expect_err("the teardown fails");
        let text = fault.downcast_ref::<String>().expect("a formatted panic");
        let expected = format!(
            "the teardown removes nothing: {} lets a group or other user write, mode 770",
            writable.display()
        );
        assert_eq!(text, &expected, "the teardown names the directory");
        for path in standing.iter().copied().chain(&names.dirs) {
            assert!(stands(path), "{} stays in place", path.display());
        }
        for ((file, after), before) in names.files.iter().zip(contents(&names)).zip(before) {
            let lengths = (after.as_ref().map(Vec::len), before.as_ref().map(Vec::len));
            let kept = after == before;
            assert!(kept, "{} keeps its bytes: {lengths:?}", file.display());
        }
        outer.dir(dir);
        names.record(&mut outer);
        outer.remove();
    }
}
