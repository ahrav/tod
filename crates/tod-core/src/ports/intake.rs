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
    /// position, in push order, and consumes nothing. The caller passes as `after` either [`Position::START`] or a
    /// position that a read of the same `source` returned.
    ///
    /// # Errors
    ///
    /// [`PortErrorKind::Refused`] means `after` lies past every position the source has reached, and the read
    /// changed nothing.
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError>;

    /// `ack` advances the acknowledged position of `source` to `through` when `through` exceeds it. Later reads
    /// of `source` return only deliveries beyond its acknowledged position.
    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError>;

    fn last(&self, source: &SourceId) -> Result<Position, PortError>;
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
    /// `new` builds a read's batch from the read's effective start and its arrivals, each with its position, in
    /// push order. The batch's position is the last arrival's, or `start` for no arrival. It returns `None` unless
    /// every position exceeds `start` and the one before it.
    #[must_use]
    pub fn new(start: Position, entries: Vec<(Position, Arrival)>) -> Option<Self> {
        let mut position = start;
        let mut arrivals = Vec::with_capacity(entries.len());
        for (at, arrival) in entries {
            if at <= position {
                return None;
            }
            position = at;
            arrivals.push(arrival);
        }
        Some(Self { arrivals, position })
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

/// A source with no push and no ack reads from the start as an empty log at [`Position::START`], and `acked`
/// returns the start for it. The
/// first push of a source takes position 1. `read` refuses an `after` past both the source's last delivery and its
/// acknowledged position.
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
    let nth = u64::try_from(nth).expect("a log length fits in u64");
    Position::new(nth).expect("a delivery's ordinal is at least 1")
}

fn count_through(position: Position) -> usize {
    usize::try_from(position.get()).unwrap_or(usize::MAX)
}

impl Intake for InMemoryIntake {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        let mut sources = self.lock();
        let empty = Log::default();
        let log = match sources.get_mut(source) {
            Some(log) if log.failing_reads > 0 => {
                log.failing_reads -= 1;
                let detail = "the source's read failed";
                return Err(PortError::new(PortErrorKind::Unavailable, detail));
            }
            Some(log) => log,
            None => &empty,
        };
        if after > log.acked && count_through(after) > log.arrivals.len() {
            let detail = "the read starts past every position the source has reached";
            return Err(PortError::new(PortErrorKind::Refused, detail));
        }
        let start = after.max(log.acked);
        let skip = count_through(start);
        let entries = log.arrivals.iter().enumerate().skip(skip).take(max);
        let entries = entries.map(|(index, arrival)| (position_of(index + 1), arrival.clone()));
        let batch = Batch::new(start, entries.collect());
        Ok(batch.expect("a log's positions rise from the read's start"))
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        let mut sources = self.lock();
        let log = sources.entry(source.clone()).or_default();
        log.acked = log.acked.max(through);
        Ok(())
    }

    fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        let sources = self.lock();
        let log = sources.get(source).filter(|log| !log.arrivals.is_empty());
        Ok(log.map_or(Position::START, |log| position_of(log.arrivals.len())))
    }
}

/// `conformance` pushes arrivals through `push` into two sources it names from `run`, so a caller over a shared
/// adapter passes a fresh `run` for each call. `conformance` panics on the first failed assertion about `read`, `ack` or
/// `last`. [`Intake`] states the rules of `read` and `ack`;
/// `docs/decisions/480-a-due-wait-is-timed-out-only-behind-every-delivery-that-stoo.md` states those of `last`.
/// Before it calls `intake` or `push`, `conformance` compares the IDs of the first five arrivals it built with their
/// expected draws from `run`. A mismatch makes `conformance` panic.
pub fn conformance(intake: &dyn Intake, push: &dyn Fn(&SourceId, Arrival), run: u64) {
    let name = |suffix: &str| {
        SourceId::new(&format!("conformance-{run:x}{suffix}")).expect("a valid source")
    };
    let (source, peer) = (name(""), name("-peer"));
    let newest = |source: &SourceId| intake.last(source).expect("last answers");
    let read = |source: &SourceId, after: Position, max: usize| {
        let batch = intake.read(source, after, max).expect("read answers");
        assert!(
            batch.arrivals().len() <= max,
            "a read returns at most max deliveries"
        );
        assert!(
            batch.position() <= newest(source),
            "no read returns a position above the source's last"
        );
        batch
    };
    let drain = |after: Position, max: usize| {
        let (mut taken, mut at) = (Vec::new(), after);
        for _ in 0..8 {
            let batch = read(&source, at, max);
            if batch.arrivals().is_empty() {
                return (taken, batch.position());
            }
            taken.extend_from_slice(batch.arrivals());
            at = batch.position();
        }
        panic!("repeated reads drain a source of five deliveries");
    };
    let [a1, a2, a3, a4, a5, sixth] = suite_arrivals(run);
    let arrivals = [a1, a2, a3, a4, a5];
    let carried = |arrival: &Arrival| -> Vec<u128> {
        let subjects = arrival.subjects().iter().map(|id| id.to_bytes());
        let correlation = arrival.correlation_id().map(|id| id.to_bytes());
        let task = arrival.task().map(|id| id.to_bytes());
        let ids = subjects.chain(correlation).chain(task);
        ids.map(u128::from_be_bytes).collect()
    };
    let drawn = |draws: &[u128]| -> Vec<u128> {
        let ids = draws.iter().map(|n| u128::from(run) * 65_536 + n);
        ids.collect()
    };
    assert_eq!(
        arrivals.each_ref().map(carried),
        [&[][..], &[], &[1, 2, 3, 4], &[5, 6, 7], &[]].map(drawn),
        "of the suite's own first five arrivals the third and the fourth carry ids, in the order subjects, correlation, \
         task, each a draw of its own from `run`"
    );
    let n = arrivals.len();
    let empty = |source: &SourceId| {
        assert_eq!(
            newest(source),
            read(source, Position::START, 1).position(),
            "the last of a source with no delivery is where a read from the start stands"
        );
    };
    empty(&source);
    empty(&peer);
    for arrival in &arrivals {
        push(&source, arrival.clone());
    }
    empty(&peer);
    let lone = Arrival::new(
        arrivals[0].key().clone(),
        arrivals[0].kind().clone(),
        Vec::new(),
        format!("conformance peer payload {run:x}").into_bytes(),
    );
    push(&peer, lone.clone());
    let pushed = [newest(&source), newest(&peer)];

    let mut at = Position::START;
    let positions: [Position; 5] = std::array::from_fn(|nth| {
        let batch = read(&source, at, 1);
        assert_eq!(
            batch.arrivals(),
            [arrivals[nth].clone()],
            "a read of one returns the next delivery in push order"
        );
        assert!(
            batch.position() > at,
            "positions rise in push order, after the start"
        );
        at = batch.position();
        at
    });
    let [p1, p2, p3, p4, last] = positions;
    assert_eq!(
        drain(Position::START, n + 1),
        (arrivals.to_vec(), last),
        "reads return every delivery in push order and reach the last"
    );
    assert_eq!(
        read(&source, Position::START, n + 1),
        read(&source, Position::START, n + 1),
        "a read consumes nothing"
    );
    for max in 1..=n {
        let batch = read(&source, Position::START, max);
        let taken = batch.arrivals().len();
        assert!(taken > 0, "a read returns a delivery while one is pending");
        assert_eq!(
            (batch.arrivals(), batch.position()),
            (&arrivals[..taken], positions[taken - 1]),
            "a bounded read returns the earliest deliveries and reaches the last it returns"
        );
    }
    let next = read(&source, p2, 1);
    assert_eq!(
        (next.arrivals(), next.position()),
        (&arrivals[2..3], p3),
        "a read after a position returns the next delivery and reaches it"
    );
    assert_eq!(
        drain(p2, n),
        (arrivals[2..].to_vec(), last),
        "reads return the deliveries after a position, in order"
    );
    for (after, max) in [(last, n), (p2, 0)] {
        let empty = read(&source, after, max);
        assert!(
            empty.arrivals().is_empty(),
            "a read past the deliveries is empty"
        );
        assert_eq!(empty.position(), after, "an empty read keeps the position");
    }
    let peer_batch = read(&peer, Position::START, 2);
    assert_eq!(
        peer_batch.arrivals(),
        std::slice::from_ref(&lone),
        "each source holds its own deliveries"
    );
    assert_eq!(
        [pushed, [newest(&source), newest(&peer)]],
        [[last, peer_batch.position()]; 2],
        "the last of a source is its newest delivery's position"
    );

    intake.ack(&source, p3).expect("ack answers");
    assert_eq!(
        newest(&source),
        last,
        "an acknowledgement leaves the source's last"
    );
    assert_eq!(
        drain(Position::START, n),
        (arrivals[3..].to_vec(), last),
        "an acknowledged delivery is not returned again"
    );
    let below = read(&source, Position::START, 1);
    assert_eq!(
        (below.arrivals(), below.position()),
        (&arrivals[3..4], p4),
        "a read below the acknowledgement starts after it"
    );
    let held = read(&source, p1, 0);
    assert!(held.arrivals().is_empty(), "a read of none is empty");
    assert_eq!(
        held.position(),
        p3,
        "an empty read below the acknowledgement reaches the acknowledged position"
    );
    intake.ack(&source, p3).expect("ack answers");
    intake.ack(&source, p1).expect("ack answers");
    assert_eq!(
        drain(p2, n),
        (arrivals[3..].to_vec(), last),
        "a repeated or earlier ack keeps the acknowledged position"
    );
    let beyond = read(&source, p4, 1);
    assert_eq!(
        (beyond.arrivals(), beyond.position()),
        (&arrivals[4..], last),
        "a read starts after the greater of its position and the acknowledgement"
    );
    assert_eq!(
        read(&peer, Position::START, 2),
        peer_batch,
        "an acknowledgement of one source leaves another"
    );

    push(&source, sixth.clone());
    let risen = newest(&source);
    let later = read(&source, last, n);
    assert_eq!(
        later.arrivals(),
        [sixth],
        "a later push is read after the earlier ones"
    );
    assert!(
        later.position() > last,
        "a later push takes a later position"
    );
    intake.ack(&source, later.position()).expect("ack answers");
    assert_eq!(
        [risen, newest(&source)],
        [later.position(); 2],
        "the last of a source is a later push's position, acknowledged or not"
    );
    assert_eq!(
        newest(&peer),
        peer_batch.position(),
        "a push or an acknowledgement at one source leaves another's last"
    );
    let drained = read(&source, Position::START, n);
    assert!(
        drained.arrivals().is_empty(),
        "an acknowledged source reads empty"
    );
    assert_eq!(
        drained.position(),
        later.position(),
        "an empty read after the acknowledgement reaches the acknowledged position"
    );
}

fn suite_arrivals(run: u64) -> [Arrival; 6] {
    let at = Timestamp::from_millis(0);
    let draw = |n: u16| (u128::from(run) << 16) | u128::from(n);
    let kind = EventKind::new("conformance").expect("a valid label");
    [3, 1, 5, 2, 4, 6].map(|n: u16| {
        let key = DeliveryKey::new(&format!("conformance-{run:x}-{n}")).expect("a valid key");
        let mut payload = format!("conformance payload {run:x} {n}").into_bytes();
        if n == 5 {
            payload.extend_from_slice(b"\0\xff\xfe\r\n");
            let subjects = vec![
                SubjectId::mint(at, draw(1)).expect("time 0 lies inside the id range"),
                SubjectId::mint(at, draw(2)).expect("time 0 lies inside the id range"),
            ];
            Arrival::new(key, kind.clone(), subjects, payload)
                .with_correlation_id(
                    CorrelationId::mint(at, draw(3)).expect("time 0 lies inside the id range"),
                )
                .with_task(TaskId::mint(at, draw(4)).expect("time 0 lies inside the id range"))
        } else if n == 2 {
            let subject = SubjectId::mint(at, draw(5)).expect("time 0 lies inside the id range");
            Arrival::new(key, kind.clone(), vec![subject], Vec::new())
                .with_correlation_id(
                    CorrelationId::mint(at, draw(6)).expect("time 0 lies inside the id range"),
                )
                .with_task(TaskId::mint(at, draw(7)).expect("time 0 lies inside the id range"))
        } else {
            Arrival::new(key, kind.clone(), Vec::new(), payload)
        }
    })
}
