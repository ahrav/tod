//! Cases in the form of the port's `conformance`: each takes the intake, the caller's `push` and a `run` that
//! names its sources, and panics at the first answer that departs from a sentence of the port's documents.

use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::{Arrival, COMMIT_BOUND, Intake};
use tod_core::records::{
    CorrelationId, DeliveryKey, EventKind, Position, SourceId, SubjectId, TaskId, Timestamp,
};

type Push<'a> = &'a dyn Fn(&SourceId, Arrival);

fn name(run: u64, suffix: &str) -> SourceId {
    SourceId::new(&format!("further-{run:x}-{suffix}")).expect("a valid source")
}

fn kind(text: &str) -> EventKind {
    EventKind::new(text).expect("a valid label")
}

fn key(run: u64, n: usize) -> DeliveryKey {
    DeliveryKey::new(&format!("further-{run:x}-{n}")).expect("a valid key")
}

fn draw(run: u64, n: u16) -> u128 {
    (u128::from(run) << 16) | u128::from(n)
}

fn subject(run: u64, n: u16) -> SubjectId {
    SubjectId::mint(Timestamp::from_millis(0), draw(run, n))
        .expect("time 0 lies inside the id range")
}

fn plain(run: u64, n: usize) -> Arrival {
    let payload = format!("further payload {run:x} {n}").into_bytes();
    Arrival::new(key(run, n), kind("further"), Vec::new(), payload)
}

fn read(
    intake: &dyn Intake,
    source: &SourceId,
    after: Position,
    max: usize,
) -> (Vec<Arrival>, Position) {
    let batch = intake.read(source, after, max).expect("read answers");
    assert!(
        batch.arrivals().len() <= max,
        "a read returns at most max deliveries"
    );
    (batch.arrivals().to_vec(), batch.position())
}

/// The deliveries after `after`, by reads of `max` until one is empty, and the position the last read reached.
fn drain(
    intake: &dyn Intake,
    source: &SourceId,
    after: Position,
    max: usize,
    most: usize,
) -> (Vec<Arrival>, Position) {
    let (mut taken, mut at) = (Vec::new(), after);
    for _ in 0..=most {
        let (arrivals, position) = read(intake, source, at, max);
        if arrivals.is_empty() {
            return (taken, position);
        }
        taken.extend(arrivals);
        at = position;
    }
    panic!("repeated reads drain a source of {most} deliveries");
}

/// The position of each of the source's `count` deliveries, by reads of one from the start.
fn positions(intake: &dyn Intake, source: &SourceId, pushed: &[Arrival]) -> Vec<Position> {
    let mut at = Position::START;
    pushed
        .iter()
        .map(|arrival| {
            let (arrivals, position) = read(intake, source, at, 1);
            assert_eq!(
                arrivals,
                std::slice::from_ref(arrival),
                "a read of one returns the next delivery in push order"
            );
            assert!(
                position > at,
                "positions rise in push order, after the start"
            );
            at = position;
            at
        })
        .collect()
}

/// A source of 70 deliveries, more than two commits hold, reads in push order through chunks of the commit
/// bound and through every other bound, a bound past 32 bits among them.
pub fn a_long_source_reads_in_order(intake: &dyn Intake, push: Push<'_>, run: u64) {
    const LONG: usize = 2 * COMMIT_BOUND + 10;
    let source = name(run, "long");
    let arrivals: Vec<Arrival> = (0..LONG).map(|n| plain(run, n)).collect();
    for arrival in &arrivals {
        push(&source, arrival.clone());
    }
    let (mut at, mut taken) = (Position::START, 0);
    while taken < LONG {
        let (chunk, position) = read(intake, &source, at, COMMIT_BOUND);
        assert!(
            !chunk.is_empty(),
            "a read returns a delivery while one is pending"
        );
        assert_eq!(
            chunk,
            arrivals[taken..(taken + chunk.len()).min(LONG)],
            "a read of a commit's bound returns the next deliveries in push order"
        );
        assert!(position > at, "positions rise in push order");
        (at, taken) = (position, taken + chunk.len());
    }
    let last = at;
    let wide = usize::try_from(1_u64 << 32).unwrap_or(usize::MAX);
    for max in [
        7,
        8,
        9,
        16,
        COMMIT_BOUND + 1,
        64,
        LONG,
        LONG + 1,
        wide,
        usize::MAX,
    ] {
        let (first, _) = read(intake, &source, Position::START, max);
        assert!(
            !first.is_empty(),
            "a read of any bound above zero returns a delivery while one is pending"
        );
        assert_eq!(
            first,
            arrivals[..first.len().min(LONG)],
            "a bounded read returns the earliest deliveries in push order"
        );
        assert_eq!(
            drain(intake, &source, Position::START, max, LONG),
            (arrivals.clone(), last),
            "reads of any bound return every delivery in push order and reach the last"
        );
    }
}

/// Arrivals whose fields stand outside the ones the suite pushes read back as pushed: an empty payload, payloads
/// of 256, 257 and 65,537 bytes, subjects out of rising order and repeated, 300 subjects, a correlation id
/// alone, a task alone, three kinds in one source, and keys of 256 bytes that share their first 255.
pub fn arrivals_read_back_as_pushed(intake: &dyn Intake, push: Push<'_>, run: u64) {
    let source = name(run, "whole");
    let at = Timestamp::from_millis(0);
    let bytes = |len: usize| (0..len).map(|n| (n % 251) as u8).collect::<Vec<u8>>();
    let with = |n: usize, kind_text: &str, subjects: Vec<SubjectId>, payload: Vec<u8>| {
        Arrival::new(key(run, n), kind(kind_text), subjects, payload)
    };
    let correlation =
        CorrelationId::mint(at, draw(run, 900)).expect("time 0 lies inside the id range");
    let task = TaskId::mint(at, draw(run, 901)).expect("time 0 lies inside the id range");
    let long_key = |end: char| {
        let mut text = format!("further-{run:x}-");
        text.push_str(&"k".repeat(255 - text.len()));
        text.push(end);
        DeliveryKey::new(&text).expect("a key of 256 bytes")
    };
    let arrivals = vec![
        with(0, "further", Vec::new(), Vec::new()),
        with(1, "further", Vec::new(), (0..=255).collect()),
        with(2, "further.second", Vec::new(), bytes(257)),
        with(
            3,
            &"k".repeat(EventKind::MAX_LEN),
            Vec::new(),
            bytes(65_537),
        ),
        with(
            4,
            "further",
            vec![subject(run, 3), subject(run, 1), subject(run, 2)],
            b"out of order".to_vec(),
        ),
        with(
            5,
            "further",
            vec![subject(run, 1), subject(run, 1)],
            b"repeated".to_vec(),
        ),
        with(
            6,
            "further",
            (0..300).map(|n| subject(run, 1000 + n)).collect(),
            b"many".to_vec(),
        ),
        with(7, "further", Vec::new(), b"correlation alone".to_vec())
            .with_correlation_id(correlation),
        with(8, "further", Vec::new(), b"task alone".to_vec()).with_task(task),
        with(9, "further", vec![subject(run, 9)], b"both".to_vec())
            .with_correlation_id(correlation)
            .with_task(task),
        Arrival::new(
            long_key('a'),
            kind("further"),
            Vec::new(),
            b"long key a".to_vec(),
        ),
        Arrival::new(
            long_key('b'),
            kind("further"),
            Vec::new(),
            b"long key b".to_vec(),
        ),
    ];
    for arrival in &arrivals {
        push(&source, arrival.clone());
    }
    let positions = positions(intake, &source, &arrivals);
    assert_eq!(
        drain(
            intake,
            &source,
            Position::START,
            arrivals.len(),
            arrivals.len()
        ),
        (arrivals.clone(), positions[arrivals.len() - 1]),
        "reads return every arrival as pushed"
    );
}

/// Sources whose names differ in the case of a letter, or in the last of 256 bytes, hold their own deliveries
/// and their own acknowledgement.
pub fn sources_are_told_by_their_whole_names(intake: &dyn Intake, push: Push<'_>, run: u64) {
    let long = |end: char| {
        let mut text = format!("further-{run:x}-");
        text.push_str(&"n".repeat(255 - text.len()));
        text.push(end);
        SourceId::new(&text).expect("a source of 256 bytes")
    };
    let named = |text: String| SourceId::new(&text).expect("a valid source");
    let sources = [
        named(format!("further-{run:x}-case")),
        named(format!("further-{run:x}-Case")),
        named(format!("FURTHER-{run:x}-case")),
        long('a'),
        long('b'),
    ];
    let arrivals: Vec<Arrival> = (0..sources.len())
        .map(|n| {
            Arrival::new(
                key(run, 0),
                kind("further"),
                Vec::new(),
                format!("of source {n}").into_bytes(),
            )
        })
        .collect();
    for (source, arrival) in sources.iter().zip(&arrivals) {
        push(source, arrival.clone());
    }
    let mut reached = Vec::new();
    for (source, arrival) in sources.iter().zip(&arrivals) {
        let (own, position) = read(intake, source, Position::START, sources.len() + 1);
        assert_eq!(
            own,
            std::slice::from_ref(arrival),
            "each source holds its own deliveries"
        );
        reached.push(position);
    }
    for acked in [0, 3] {
        intake
            .ack(&sources[acked], reached[acked])
            .expect("ack answers");
    }
    for (n, (source, arrival)) in sources.iter().zip(&arrivals).enumerate() {
        let (own, _) = read(intake, source, Position::START, sources.len() + 1);
        let expected = if n == 0 || n == 3 {
            Vec::new()
        } else {
            vec![arrival.clone()]
        };
        assert_eq!(
            own, expected,
            "an acknowledgement of one source leaves another"
        );
    }
}

/// A push into a source whose every delivery is acknowledged takes a position above the acknowledged one.
pub fn a_drained_source_numbers_on(intake: &dyn Intake, push: Push<'_>, run: u64) {
    let source = name(run, "drained");
    let arrivals = [plain(run, 0), plain(run, 1)];
    for arrival in &arrivals {
        push(&source, arrival.clone());
    }
    let last = positions(intake, &source, &arrivals)[1];
    intake.ack(&source, last).expect("ack answers");
    assert_eq!(
        read(intake, &source, Position::START, 2),
        (Vec::new(), last),
        "an acknowledged source reads empty at the acknowledged position"
    );
    let third = plain(run, 2);
    push(&source, third.clone());
    let (after_last, position) = read(intake, &source, last, 2);
    assert_eq!(
        after_last,
        std::slice::from_ref(&third),
        "a push into a drained source is read after the acknowledged position"
    );
    assert!(
        position > last,
        "a push into a drained source takes a later position"
    );
    assert_eq!(
        read(intake, &source, Position::START, 2),
        (vec![third], position),
        "a read from the start of a drained source returns the later push"
    );
}

/// What the reads of a source of three deliveries answer: from the start, after the second delivery, and an
/// empty read from the start, whose position shows the acknowledged position.
fn view(intake: &dyn Intake, source: &SourceId, second: Position) -> [(Vec<Arrival>, Position); 3] {
    [
        read(intake, source, Position::START, 4),
        read(intake, source, second, 4),
        read(intake, source, Position::START, 0),
    ]
}

fn three(intake: &dyn Intake, push: Push<'_>, source: &SourceId, run: u64) -> Vec<Position> {
    let arrivals = [plain(run, 0), plain(run, 1), plain(run, 2)];
    for arrival in &arrivals {
        push(source, arrival.clone());
    }
    let positions = positions(intake, source, &arrivals);
    intake.ack(source, positions[0]).expect("ack answers");
    positions
}

/// A read after a position past the source's last delivery answers `Refused` and changes nothing.
pub fn a_read_past_the_end_is_refused_and_changes_nothing(
    intake: &dyn Intake,
    push: Push<'_>,
    run: u64,
) {
    let source = name(run, "past");
    let positions = three(intake, push, &source, run);
    let before = view(intake, &source, positions[1]);
    let past = Position::new(positions[2].get() + 1).expect("a position above the last");
    for max in [4, 0] {
        assert_eq!(
            intake
                .read(&source, past, max)
                .map_err(|error| error.kind()),
            Err(PortErrorKind::Refused),
            "a read after a position past every position the source has reached is refused"
        );
    }
    assert_eq!(
        view(intake, &source, positions[1]),
        before,
        "a refused read changes nothing"
    );
}

/// A read that fails changes nothing. `fail` makes the next read of its source fail.
pub fn a_failed_read_changes_nothing(
    intake: &dyn Intake,
    push: Push<'_>,
    fail: &dyn Fn(&SourceId),
    run: u64,
) {
    let source = name(run, "failed");
    let positions = three(intake, push, &source, run);
    let before = view(intake, &source, positions[1]);
    for after in [positions[1], Position::START, positions[2]] {
        fail(&source);
        assert!(
            intake.read(&source, after, 4).is_err(),
            "a read set to fail answers an error"
        );
        assert_eq!(
            view(intake, &source, positions[1]),
            before,
            "a failed read changes nothing"
        );
    }
}

/// An `ack` through the start position keeps the acknowledged position.
pub fn an_ack_at_the_start_keeps_the_acknowledgement(
    intake: &dyn Intake,
    push: Push<'_>,
    run: u64,
) {
    let source = name(run, "start");
    let positions = three(intake, push, &source, run);
    let before = view(intake, &source, positions[1]);
    intake.ack(&source, Position::START).expect("ack answers");
    assert_eq!(
        view(intake, &source, positions[1]),
        before,
        "an ack through the start keeps the acknowledged position"
    );
}

/// The six cases that take the suite's own arguments, in turn.
pub fn further(intake: &dyn Intake, push: Push<'_>, run: u64) {
    a_long_source_reads_in_order(intake, push, run);
    arrivals_read_back_as_pushed(intake, push, run);
    sources_are_told_by_their_whole_names(intake, push, run);
    a_drained_source_numbers_on(intake, push, run);
    a_read_past_the_end_is_refused_and_changes_nothing(intake, push, run);
    an_ack_at_the_start_keeps_the_acknowledgement(intake, push, run);
}

/// An arrival with a payload of `payload` bytes and `subjects` subjects, for the cases of an adapter's own
/// push.
#[must_use]
pub fn sized(payload: usize, subjects: usize) -> Arrival {
    Arrival::new(
        DeliveryKey::new("door").expect("a valid key"),
        kind("door"),
        vec![subject(0, 7); subjects],
        vec![0x5a; payload],
    )
}
