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

    /// `ack` advances the acknowledged position of `source` to `through` when `through` exceeds it. Later reads
    /// of `source` return only deliveries beyond its acknowledged position.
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

/// A read's arrivals in push order. `position` is the last arrival's position, or the position the read started
/// after when it returned none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    arrivals: Vec<Arrival>,
    position: Position,
}

impl Batch {
    #[must_use]
    pub const fn new(arrivals: Vec<Arrival>, position: Position) -> Self {
        Self { arrivals, position }
    }

    #[must_use]
    pub fn arrivals(&self) -> &[Arrival] {
        &self.arrivals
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
            return Ok(Batch::new(Vec::new(), after));
        };
        if log.failing_reads > 0 {
            log.failing_reads -= 1;
            let detail = "the source's read failed";
            return Err(PortError::new(PortErrorKind::Unavailable, detail));
        }
        let start = after.max(log.acked);
        let skip = count_through(start);
        let arrivals: Vec<Arrival> = log.arrivals.iter().skip(skip).take(max).cloned().collect();
        let reached = if arrivals.is_empty() {
            start
        } else {
            position_of(skip + arrivals.len())
        };
        Ok(Batch::new(arrivals, reached))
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
    assert_eq!(
        all.arrivals(),
        &arrivals[..],
        "a read returns every delivery in push order"
    );
    assert_eq!(
        read(Position::START, arrivals.len() + 1),
        all,
        "a read consumes nothing"
    );
    let reached: Vec<Position> = (1..=arrivals.len())
        .map(|max| read(Position::START, max))
        .map(|batch| {
            assert_eq!(
                batch.arrivals(),
                &arrivals[..batch.arrivals().len()],
                "a read returns at most max deliveries, the earliest first"
            );
            batch.position()
        })
        .collect();
    let [p1, p2, p3, p4, last] = reached[..] else {
        panic!("a read returns at most max deliveries");
    };
    assert!(
        Position::START < p1 && p1 < p2 && p2 < p3 && p3 < p4 && p4 < last,
        "positions rise in push order, after the start"
    );
    assert_eq!(all.position(), last, "a read reaches its last delivery");
    assert_eq!(
        read(p2, arrivals.len()).arrivals(),
        &arrivals[2..],
        "a read returns the deliveries after a position, in order"
    );

    for (after, max) in [(last, arrivals.len()), (p2, 0)] {
        assert_eq!(
            read(after, max),
            Batch::new(Vec::new(), after),
            "an empty read keeps the position"
        );
    }

    intake.ack(&source, p3).expect("ack answers");
    assert_eq!(
        read(Position::START, arrivals.len()).arrivals(),
        &arrivals[3..],
        "an acknowledged delivery is not returned again"
    );
    intake.ack(&source, p3).expect("ack answers");
    intake.ack(&source, p1).expect("ack answers");
    assert_eq!(
        read(p2, arrivals.len()).arrivals(),
        &arrivals[3..],
        "a repeated or earlier ack keeps the acknowledged position"
    );
    assert_eq!(
        read(p4, arrivals.len()).arrivals(),
        &arrivals[4..],
        "a read starts after the greater of its position and the acknowledgement"
    );

    push(&source, arrivals[1].clone());
    let repeat = read(last, arrivals.len());
    assert_eq!(
        repeat.arrivals(),
        [arrivals[1].clone()],
        "a second push of one key is a second delivery"
    );
    assert!(
        repeat.position() > last,
        "a later push takes a later position"
    );
    intake.ack(&source, repeat.position()).expect("ack answers");
    assert_eq!(
        read(Position::START, arrivals.len()),
        Batch::new(Vec::new(), repeat.position()),
        "an empty read after the acknowledgement reaches the acknowledged position"
    );
}

fn suite_arrivals(run: u64) -> [Arrival; 5] {
    let at = Timestamp::from_millis(0);
    let draw = |n: u16| (u128::from(run) << 16) | u128::from(n);
    let kind = EventKind::new("conformance").expect("a valid label");
    [1, 2, 3, 4, 5].map(|n: u16| {
        let key = DeliveryKey::new(&format!("conformance-{run:x}-{n}")).expect("a valid key");
        let payload = format!("conformance payload {run:x} {n}").into_bytes();
        if n == 3 {
            let subjects = vec![SubjectId::mint(at, draw(1)), SubjectId::mint(at, draw(2))];
            Arrival::new(key, kind.clone(), subjects, payload)
                .with_correlation_id(CorrelationId::mint(at, draw(3)))
                .with_task(TaskId::mint(at, draw(4)))
        } else {
            Arrival::new(key, kind.clone(), Vec::new(), payload)
        }
    })
}
