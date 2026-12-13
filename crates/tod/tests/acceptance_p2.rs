//! The `p2` tests exercise the producer-to-kernel hand-over through the spool, the SQLite record store and the
//! local blob store. Run one case with `cargo test -p tod --test acceptance_p2 -- acceptance::p2::<case> --exact`.
#![cfg(all(feature = "store-sqlite", feature = "blob-fs"))]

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
        CancelRule, CompartmentId, Key, Serves, Task, TaskId, Timestamp, Trigger, Wait,
    };
    use tod_intake_spool::IntakeSpool;
    use tod_kernel::Kernel;
    use tod_store_sqlite::SqliteStore;

    use crate::kill::{self, Draws};
    use crate::seam::{self, Seam};
    use crate::shared::{Case, HOUR, entropy, register, source, worker};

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
        let arrival = crate::burst::largest(&mut draws, false);
        let case = Case::new("bounds");
        let now = Timestamp::from_millis(draws.within(1_690_000_000_000, 1_790_000_000_000));
        let spool = Arc::new(IntakeSpool::create(&case.spool, now).expect("the spool is made"));
        let ci = source(&"s".repeat(256));
        spool
            .append(&ci, &arrival)
            .expect("append takes the arrival");
        let made = stores::create(&case.root).expect("both stores are made");
        let records = Arc::new(made.records);
        let blobs = Arc::new(made.blobs);
        let compartment = register(&records, &ci, u128::from(draws.next()));
        let waiting = wait(&records, &arrival, compartment, u128::from(draws.next()));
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
        let task = kernel.bind(event).expect("the binding commits");
        let row = records
            .get(&Key::Event(event))
            .expect("a read of the event");
        let Some(Record::Event(stored)) = row.map(|row| row.into_record()) else {
            panic!("the event is stored");
        };
        assert_eq!(task, Some(waiting), "the binding names the waiting task");
        assert_eq!(stored.task, task, "the event is bound to its task");
        let hash = stored.payload_hash;
        let payload = blobs
            .get(compartment, &hash)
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
