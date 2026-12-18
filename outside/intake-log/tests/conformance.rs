use intake_log::reopening::Reopening;
use intake_log::scratch::Scratch;
use intake_log::turns::Turns;
use intake_log::{Durability, IntakeLog};
use tod_core::ports::intake::{Arrival, conformance};
use tod_core::records::SourceId;

fn push_through(log: &IntakeLog) -> impl Fn(&SourceId, Arrival) + '_ {
    |source, arrival| {
        log.push(source, arrival).expect("push answers");
    }
}

#[test]
fn one_handle() {
    let scratch = Scratch::new("one-handle");
    let log = IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log");
    conformance(&log, &push_through(&log), 1);
    conformance(&log, &push_through(&log), 2);
}

#[test]
fn one_handle_synced() {
    let scratch = Scratch::new("one-handle-synced");
    let log = IntakeLog::create(&scratch.log(), 0, Durability::Synced).expect("a new log");
    conformance(&log, &push_through(&log), 1);
    conformance(&log, &push_through(&log), 2);
}

#[test]
fn positions_from_a_base() {
    let scratch = Scratch::new("base");
    let base = 1_800_000_000_123 << 20;
    let log = IntakeLog::create(&scratch.log(), base, Durability::Unsynced).expect("a new log");
    conformance(&log, &push_through(&log), 1);
    conformance(&log, &push_through(&log), 2);
}

#[test]
fn a_producer_handle_and_a_reader_handle() {
    let scratch = Scratch::new("two-handles");
    let producer = IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log");
    let reader = producer.handle().expect("a further handle");
    conformance(&reader, &push_through(&producer), 1);
    conformance(&reader, &push_through(&producer), 2);
}

#[test]
fn a_new_open_for_each_call() {
    let scratch = Scratch::new("reopening");
    drop(IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log"));
    let intake = Reopening::new(&scratch.log(), Durability::Unsynced);
    let push = |source: &SourceId, arrival: Arrival| {
        intake.push(source, arrival).expect("push answers");
    };
    conformance(&intake, &push, 1);
    conformance(&intake, &push, 2);
}

#[test]
fn two_readers_in_turn_and_a_producer() {
    let scratch = Scratch::new("turns");
    let producer = IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log");
    let handle = || producer.handle().expect("a further handle");
    let readers = Turns::new(vec![handle(), handle()]);
    conformance(&readers, &push_through(&producer), 1);
    conformance(&readers, &push_through(&producer), 2);
}
