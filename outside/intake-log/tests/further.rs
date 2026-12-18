use intake_log::further::{a_failed_read_changes_nothing, further};
use intake_log::open::open_points;
use intake_log::reopening::Reopening;
use intake_log::scratch::Scratch;
use intake_log::turns::Turns;
use intake_log::{Durability, IntakeLog, MAX_PAYLOAD, MAX_SUBJECTS};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::{Arrival, InMemoryIntake, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, SubjectId, Timestamp};

const UNSYNCED: Durability = Durability::Unsynced;

fn push_through(log: &IntakeLog) -> impl Fn(&SourceId, Arrival) + '_ {
    |source, arrival| {
        log.push(source, arrival).expect("push answers");
    }
}

#[test]
fn in_memory() {
    let intake = InMemoryIntake::new();
    let push = |source: &SourceId, arrival: Arrival| {
        intake.push(source, arrival);
    };
    let fail = |source: &SourceId| intake.fail_next_reads(source, 1);
    for run in [1, 2] {
        further(&intake, &push, run);
        open_points(&intake, &push, run);
        a_failed_read_changes_nothing(&intake, &push, &fail, run);
    }
}

#[test]
fn one_handle() {
    let scratch = Scratch::new("f-one");
    let base = 1_800_000_000_123 << 20;
    let log = IntakeLog::create(&scratch.log(), base, UNSYNCED).expect("a new log");
    let fail = |source: &SourceId| log.fail_next_reads(source, 1);
    for run in [1, 2] {
        further(&log, &push_through(&log), run);
        open_points(&log, &push_through(&log), run);
        a_failed_read_changes_nothing(&log, &push_through(&log), &fail, run);
    }
}

#[test]
fn two_readers_in_turn_and_a_producer() {
    let scratch = Scratch::new("f-turns");
    let producer = IntakeLog::create(&scratch.log(), 0, UNSYNCED).expect("a new log");
    let handle = || producer.handle().expect("a further handle");
    let readers = Turns::new(vec![handle(), handle()]);
    for run in [1, 2] {
        further(&readers, &push_through(&producer), run);
        open_points(&readers, &push_through(&producer), run);
    }
}

#[test]
fn a_new_open_for_each_call() {
    let scratch = Scratch::new("f-reopen");
    drop(IntakeLog::create(&scratch.log(), 0, UNSYNCED).expect("a new log"));
    let intake = Reopening::new(&scratch.log(), UNSYNCED);
    let push = |source: &SourceId, arrival: Arrival| {
        intake.push(source, arrival).expect("push answers");
    };
    further(&intake, &push, 1);
    open_points(&intake, &push, 1);
}

fn sized(payload: usize, subjects: usize) -> Arrival {
    let subject = SubjectId::mint(Timestamp::from_millis(0), 7).expect("time 0");
    Arrival::new(
        DeliveryKey::new("door").expect("a valid key"),
        EventKind::new("door").expect("a valid label"),
        vec![subject; subjects],
        vec![0x5a; payload],
    )
}

/// The adapter's own door: a payload a byte past a stored body and a subject past an event's room are refused
/// and leave the source as it was, and the bounds themselves are taken.
#[test]
fn a_push_past_the_bounds_is_refused() {
    let scratch = Scratch::new("f-door");
    let log = IntakeLog::create(&scratch.log(), 0, UNSYNCED).expect("a new log");
    let source = SourceId::new("door").expect("a valid source");
    for arrival in [sized(MAX_PAYLOAD + 1, 0), sized(1, MAX_SUBJECTS + 1)] {
        assert_eq!(
            log.push(&source, arrival).map_err(|error| error.kind()),
            Err(PortErrorKind::Refused),
            "a push past a bound is refused"
        );
    }
    let read = log.read(&source, Position::START, 4).expect("read answers");
    assert!(read.arrivals().is_empty(), "a refused push stores nothing");
    let taken = [sized(MAX_PAYLOAD, 0), sized(1, MAX_SUBJECTS)];
    for arrival in &taken {
        log.push(&source, arrival.clone())
            .expect("a push at a bound");
    }
    let read = log.read(&source, Position::START, 4).expect("read answers");
    assert_eq!(read.arrivals(), taken, "a push at a bound reads back whole");
}

/// The in-memory adapter of this commit has no such door: it takes the payload a byte past the bound.
#[test]
fn the_in_memory_adapter_takes_a_payload_past_the_bound() {
    let intake = InMemoryIntake::new();
    let source = SourceId::new("door").expect("a valid source");
    let arrival = sized(MAX_PAYLOAD + 1, 0);
    intake.push(&source, arrival.clone());
    let read = intake
        .read(&source, Position::START, 4)
        .expect("read answers");
    assert_eq!(read.arrivals(), [arrival]);
}
