use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::port_error::{PortError, PortErrorKind};
use crate::records::{
    CorrelationId, DeliveryKey, EventKind, Position, SourceId, SubjectId, TaskId, Timestamp,
};

/// `COMMIT_BOUND` limits the number of events in one intake commit.
pub const COMMIT_BOUND: usize = 30;

/// A pull port over each source's sequence of deliveries, numbered in push order.
pub trait Intake: Send + Sync {
    /// `read` returns up to `max` deliveries of `source` after the greater of `after` and the acknowledged
    /// position, in push order, and consumes nothing.
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError>;

    /// `ack` raises the acknowledged position of `source` to `through`. It is idempotent, and a position at or
    /// before the acknowledged one keeps the acknowledgement.
    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError>;
}

/// `Arrival` represents the event data supplied by the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrival {
    key: DeliveryKey,
    kind: EventKind,
    subjects: Vec<SubjectId>,
    payload: Vec<u8>,
    correlation_id: Option<CorrelationId>,
    task: Option<TaskId>,
}

impl Arrival {
    /// The source supplies `key`; `correlation_id` and `task` default to `None`.
    #[must_use]
    pub const fn new(
        key: DeliveryKey,
        kind: EventKind,
        subjects: Vec<SubjectId>,
        payload: Vec<u8>,
    ) -> Self {
        Self {
            key,
            kind,
            subjects,
            payload,
            correlation_id: None,
            task: None,
        }
    }

    #[must_use]
    pub const fn with_correlation_id(mut self, correlation_id: CorrelationId) -> Self {
        self.correlation_id = Some(correlation_id);
        self
    }

    #[must_use]
    pub const fn with_task(mut self, task: TaskId) -> Self {
        self.task = Some(task);
        self
    }

    #[must_use]
    pub const fn key(&self) -> &DeliveryKey {
        &self.key
    }

    #[must_use]
    pub const fn kind(&self) -> &EventKind {
        &self.kind
    }

    #[must_use]
    pub fn subjects(&self) -> &[SubjectId] {
        &self.subjects
    }

    #[must_use]
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    #[must_use]
    pub const fn correlation_id(&self) -> Option<CorrelationId> {
        self.correlation_id
    }

    #[must_use]
    pub const fn task(&self) -> Option<TaskId> {
        self.task
    }
}

/// An arrival at its position in the source's sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    position: Position,
    arrival: Arrival,
}

impl Delivery {
    #[must_use]
    pub const fn position(&self) -> Position {
        self.position
    }

    #[must_use]
    pub const fn arrival(&self) -> &Arrival {
        &self.arrival
    }
}

/// A read's deliveries in push order. `position` is the last delivery's position, or the position the read
/// started after when it returned none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    deliveries: Vec<Delivery>,
    position: Position,
}

impl Batch {
    #[must_use]
    pub fn deliveries(&self) -> &[Delivery] {
        &self.deliveries
    }

    #[must_use]
    pub const fn position(&self) -> Position {
        self.position
    }
}

#[derive(Debug)]
struct Log {
    arrivals: Vec<Arrival>,
    acked: Position,
    failing_reads: u64,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            arrivals: Vec::new(),
            acked: Position::START,
            failing_reads: 0,
        }
    }
}

/// For an absent `source`, `read` returns an empty batch at `after` and `acked` returns
/// [`Position::START`]. The first push of a source takes position 1.
#[derive(Debug, Default)]
pub struct InMemoryIntake {
    sources: Mutex<BTreeMap<SourceId, Log>>,
}

impl InMemoryIntake {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Each `push` creates a distinct delivery, even when the delivery key repeats.
    pub fn push(&self, source: &SourceId, arrival: Arrival) -> Position {
        let mut sources = self.lock();
        let log = sources.entry(source.clone()).or_default();
        log.arrivals.push(arrival);
        position_of(log.arrivals.len())
    }

    /// The next `reads` reads of `source` return a [`PortErrorKind::Unavailable`] error. Each failed read
    /// preserves the deliveries and the acknowledged position.
    pub fn fail_next_reads(&self, source: &SourceId, reads: u64) {
        self.lock().entry(source.clone()).or_default().failing_reads = reads;
    }

    /// `acked` returns the highest acknowledged position of `source`, [`Position::START`] before any.
    #[must_use]
    pub fn acked(&self, source: &SourceId) -> Position {
        self.lock()
            .get(source)
            .map_or(Position::START, |log| log.acked)
    }

    /// `delivered_through` lists the delivery keys of `source` at or before `position`, in push order.
    #[must_use]
    pub fn delivered_through(&self, source: &SourceId, position: Position) -> Vec<DeliveryKey> {
        let sources = self.lock();
        let arrivals = sources.get(source).map_or(&[][..], |log| &log.arrivals);
        arrivals
            .iter()
            .take(count_through(position))
            .map(|arrival| arrival.key.clone())
            .collect()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<SourceId, Log>> {
        self.sources.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn position_of(nth: usize) -> Position {
    let nth = u64::try_from(nth).unwrap_or(u64::MAX);
    Position::new(nth).unwrap_or(Position::START)
}

fn count_through(position: Position) -> usize {
    usize::try_from(position.get()).unwrap_or(usize::MAX)
}

impl Intake for InMemoryIntake {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        let mut sources = self.lock();
        let Some(log) = sources.get_mut(source) else {
            let batch = Batch {
                deliveries: Vec::new(),
                position: after,
            };
            return Ok(batch);
        };
        if log.failing_reads > 0 {
            log.failing_reads -= 1;
            let detail = "the source's read failed";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        }
        let start = after.max(log.acked);
        let deliveries: Vec<Delivery> = log
            .arrivals
            .iter()
            .enumerate()
            .skip(count_through(start))
            .take(max)
            .map(|(index, arrival)| Delivery {
                position: position_of(index + 1),
                arrival: arrival.clone(),
            })
            .collect();
        let position = deliveries.last().map_or(start, Delivery::position);
        Ok(Batch {
            deliveries,
            position,
        })
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        let mut sources = self.lock();
        let log = sources.entry(source.clone()).or_default();
        log.acked = log.acked.max(through);
        Ok(())
    }
}

/// `conformance` pushes arrivals through `push` into a source it names from `run`, so a caller over a shared
/// adapter passes a fresh `run` for each call. It panics at the first read or acknowledgement that departs from
/// the rules of [`Intake`].
pub fn conformance(intake: &dyn Intake, push: &dyn Fn(&SourceId, Arrival), run: u64) {
    let source = SourceId::new(&format!("conformance-{run:x}")).expect("a valid source");
    let read =
        |after: Position, max: usize| intake.read(&source, after, max).expect("read answers");
    let arrivals = suite_arrivals(run);
    for arrival in &arrivals {
        push(&source, arrival.clone());
    }

    let all = read(Position::START, arrivals.len() + 1);
    let read_back: Vec<&Arrival> = all.deliveries().iter().map(Delivery::arrival).collect();
    assert_eq!(
        read_back,
        arrivals.iter().collect::<Vec<_>>(),
        "a read returns every delivery in push order"
    );
    let positions: Vec<Position> = all.deliveries().iter().map(Delivery::position).collect();
    assert!(
        positions.first() > Some(&Position::START),
        "a delivery's position follows the start"
    );
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "positions rise in push order"
    );
    assert_eq!(
        Some(all.position()),
        positions.last().copied(),
        "a read reaches its last delivery"
    );
    assert_eq!(
        read(Position::START, arrivals.len() + 1),
        all,
        "a read consumes nothing"
    );
    assert_eq!(
        read(positions[1], arrivals.len()).deliveries(),
        &all.deliveries()[2..],
        "a read returns the deliveries after a position, in order"
    );
    let first_two = read(Position::START, 2);
    assert_eq!(
        (first_two.deliveries(), first_two.position()),
        (&all.deliveries()[..2], positions[1]),
        "a read returns at most max deliveries"
    );

    let last = positions[positions.len() - 1];
    for (after, max) in [(last, arrivals.len()), (positions[1], 0)] {
        let empty = read(after, max);
        assert_eq!(
            (empty.deliveries(), empty.position()),
            (&[][..], after),
            "an empty read keeps the position"
        );
    }

    intake.ack(&source, positions[2]).expect("ack answers");
    let after_ack = &all.deliveries()[3..];
    assert_eq!(
        read(Position::START, arrivals.len()).deliveries(),
        after_ack,
        "an acknowledged delivery is not returned again"
    );
    intake.ack(&source, positions[2]).expect("ack answers");
    intake.ack(&source, positions[0]).expect("ack answers");
    assert_eq!(
        read(positions[1], arrivals.len()).deliveries(),
        after_ack,
        "a repeated or earlier ack keeps the acknowledged position"
    );
    assert_eq!(
        read(positions[3], arrivals.len()).deliveries(),
        &all.deliveries()[4..],
        "a read starts after the greater of its position and the acknowledgement"
    );

    push(&source, arrivals[1].clone());
    let repeat = read(last, arrivals.len());
    let repeated: Vec<&Arrival> = repeat.deliveries().iter().map(Delivery::arrival).collect();
    assert_eq!(
        repeated,
        [&arrivals[1]],
        "a second push of one key is a second delivery"
    );
    assert!(
        repeat.position() > last,
        "a later push takes a later position"
    );
    intake.ack(&source, repeat.position()).expect("ack answers");
    let drained = read(Position::START, arrivals.len());
    assert_eq!(
        (drained.deliveries(), drained.position()),
        (&[][..], repeat.position()),
        "an empty read after the acknowledgement reaches the acknowledged position"
    );
}

fn suite_arrivals(run: u64) -> Vec<Arrival> {
    let at = Timestamp::from_millis(0);
    let draw = |n: u128| (u128::from(run) << 16) | n;
    let kind = EventKind::new("conformance").expect("a valid label");
    let arrival = |n: u8| {
        let key = DeliveryKey::new(&format!("conformance-{run:x}-{n}")).expect("a valid key");
        let payload = format!("conformance payload {run:x} {n}").into_bytes();
        Arrival::new(key, kind.clone(), Vec::new(), payload)
    };
    let mut arrivals: Vec<Arrival> = (1..=5).map(arrival).collect();
    let subjects = vec![SubjectId::mint(at, draw(1)), SubjectId::mint(at, draw(2))];
    arrivals[2] = Arrival::new(arrivals[2].key.clone(), kind, subjects, Vec::new())
        .with_correlation_id(CorrelationId::mint(at, draw(3)))
        .with_task(TaskId::mint(at, draw(4)));
    arrivals
}
