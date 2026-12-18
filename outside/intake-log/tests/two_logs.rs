//! What a reader that keeps its position meets when a second log takes the place of the first behind one
//! source name.

use intake_log::scratch::Scratch;
use intake_log::{Durability, IntakeLog};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId};

fn arrival(n: u8) -> Arrival {
    Arrival::new(
        DeliveryKey::new(&format!("key-{n}")).expect("a valid key"),
        EventKind::new("case").expect("a valid label"),
        Vec::new(),
        vec![n],
    )
}

/// The first log takes five deliveries, and its reader reads and acknowledges through the fifth. The position
/// the reader keeps is the fifth's.
fn first_log(scratch: &Scratch, source: &SourceId) -> Position {
    let log = IntakeLog::create(&scratch.path().join("first.log"), 0, Durability::Unsynced)
        .expect("a new log");
    for n in 1..=5 {
        log.push(source, arrival(n)).expect("push answers");
    }
    let batch = log.read(source, Position::START, 8).expect("read answers");
    log.ack(source, batch.position()).expect("ack answers");
    batch.position()
}

/// A second log numbered from the first log's start refuses the reader until it holds as many deliveries as the
/// first did, and then the reader's position hides each of them.
#[test]
fn a_second_log_from_the_same_start_hides_its_first_deliveries() {
    let scratch = Scratch::new("two-logs-same");
    let source = SourceId::new("feed").expect("a valid source");
    let kept = first_log(&scratch, &source);
    let second = IntakeLog::create(&scratch.path().join("second.log"), 0, Durability::Unsynced)
        .expect("a new log");
    for n in 11..=13 {
        second.push(&source, arrival(n)).expect("push answers");
    }
    assert_eq!(
        second.read(&source, kept, 8).map_err(|error| error.kind()),
        Err(PortErrorKind::Refused),
        "three deliveries stand in the second log and the kept position lies past them"
    );
    for n in 14..=16 {
        second.push(&source, arrival(n)).expect("push answers");
    }
    let batch = second.read(&source, kept, 8).expect("read answers");
    assert_eq!(
        batch.arrivals(),
        [arrival(16)],
        "of six deliveries the reader gets the sixth alone"
    );
    second.ack(&source, batch.position()).expect("ack answers");
    let rest = second
        .read(&source, Position::START, 8)
        .expect("read answers");
    assert!(
        rest.arrivals().is_empty(),
        "the five deliveries below the kept position are acknowledged unread"
    );
}

/// A second log whose base is the first log's last position gives the reader every delivery.
#[test]
fn a_second_log_from_the_first_logs_end_is_read_whole() {
    let scratch = Scratch::new("two-logs-above");
    let source = SourceId::new("feed").expect("a valid source");
    let kept = first_log(&scratch, &source);
    let path = scratch.path().join("second.log");
    let second = IntakeLog::create(&path, kept.get(), Durability::Unsynced).expect("a new log");
    let pushed: Vec<Arrival> = (11..=13).map(arrival).collect();
    for arrival in &pushed {
        second.push(&source, arrival.clone()).expect("push answers");
    }
    let batch = second.read(&source, kept, 8).expect("read answers");
    assert_eq!(batch.arrivals(), pushed, "the reader gets every delivery");
}
