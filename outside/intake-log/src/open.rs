//! Cases in the form of the port's `conformance` on three points that the port's documents leave open. Each
//! holds the side this adapter took, which is the side the in-memory adapter's paragraph of decision 6 states.

use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId};

type Push<'a> = &'a dyn Fn(&SourceId, Arrival);

fn name(run: u64, suffix: &str) -> SourceId {
    SourceId::new(&format!("open-{run:x}-{suffix}")).expect("a valid source")
}

fn arrival(run: u64, key: usize, payload: &str) -> Arrival {
    Arrival::new(
        DeliveryKey::new(&format!("open-{run:x}-{key}")).expect("a valid key"),
        EventKind::new("open").expect("a valid label"),
        Vec::new(),
        payload.as_bytes().to_vec(),
    )
}

fn read(
    intake: &dyn Intake,
    source: &SourceId,
    after: Position,
    max: usize,
) -> (Vec<Arrival>, Position) {
    let batch = intake.read(source, after, max).expect("read answers");
    (batch.arrivals().to_vec(), batch.position())
}

/// The deliveries after `after`, by reads of four until one is empty, and the position the last read reached.
fn drain(intake: &dyn Intake, source: &SourceId, after: Position) -> (Vec<Arrival>, Position) {
    let (mut taken, mut at) = (Vec::new(), after);
    for _ in 0..8 {
        let (arrivals, position) = read(intake, source, at, 4);
        if arrivals.is_empty() {
            return (taken, position);
        }
        taken.extend(arrivals);
        at = position;
    }
    panic!("repeated reads drain a source of four deliveries");
}

/// A source with no push and no acknowledgement reads from the start as an empty log at the start.
pub fn a_source_with_no_push_reads_empty_at_the_start(intake: &dyn Intake, _: Push<'_>, run: u64) {
    let source = name(run, "untouched");
    for max in [4, 0] {
        assert_eq!(
            read(intake, &source, Position::START, max),
            (Vec::new(), Position::START),
            "a source with no push reads as an empty log at the start"
        );
    }
}

/// A push under a key that the source holds is a delivery of its own, while the first is unacknowledged and
/// after its acknowledgement.
pub fn a_repeated_key_is_a_delivery_of_its_own(intake: &dyn Intake, push: Push<'_>, run: u64) {
    let source = name(run, "repeats");
    let arrivals = [
        arrival(run, 1, "first"),
        arrival(run, 2, "other"),
        arrival(run, 1, "second under the first key"),
    ];
    for arrival in &arrivals {
        push(&source, arrival.clone());
    }
    let (all, last) = drain(intake, &source, Position::START);
    assert_eq!(
        all, arrivals,
        "a pending key pushed again is a second delivery"
    );
    intake.ack(&source, last).expect("ack answers");
    let again = arrival(run, 1, "third under the first key");
    push(&source, again.clone());
    let (later, position) = drain(intake, &source, last);
    assert_eq!(
        later,
        [again],
        "an acknowledged key pushed again is a new delivery"
    );
    assert!(position > last, "a later push takes a later position");
}

/// An `ack` through a position past the source's last delivery is kept as given: a read at or below it is
/// empty at it, a read past it is refused, and a push that takes a position up to it is never read.
pub fn an_ack_past_the_last_delivery_is_kept_as_given(
    intake: &dyn Intake,
    push: Push<'_>,
    run: u64,
) {
    let source = name(run, "ahead");
    let first = arrival(run, 1, "first");
    push(&source, first.clone());
    let (_, last) = read(intake, &source, Position::START, 4);
    let ahead = Position::new(last.get() + 2).expect("a position above the last");
    let beyond = Position::new(last.get() + 3).expect("a position above the last");
    intake.ack(&source, ahead).expect("ack answers");
    for after in [Position::START, last, ahead] {
        assert_eq!(
            read(intake, &source, after, 4),
            (Vec::new(), ahead),
            "a read at or below an ack past the last delivery is empty at the ack"
        );
    }
    assert_eq!(
        intake
            .read(&source, beyond, 4)
            .map_err(|error| error.kind()),
        Err(PortErrorKind::Refused),
        "a read after both the last delivery and the ack is refused"
    );
    for n in 2..=4 {
        push(&source, arrival(run, n, "later"));
    }
    let (read_after, _) = drain(intake, &source, Position::START);
    assert!(
        read_after.len() < 3,
        "an ack past the last delivery covers the later pushes it reaches"
    );
}

/// The three cases in turn.
pub fn open_points(intake: &dyn Intake, push: Push<'_>, run: u64) {
    a_source_with_no_push_reads_empty_at_the_start(intake, push, run);
    a_repeated_key_is_a_delivery_of_its_own(intake, push, run);
    an_ack_past_the_last_delivery_is_kept_as_given(intake, push, run);
}
