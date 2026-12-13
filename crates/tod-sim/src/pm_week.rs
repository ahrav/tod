//! All three PM-Bench arms use the same seeded seven-day week, and [`judge`] scores each arm's actions against
//! the week's due instants. The stored-wait arm parks each commitment as a kernel wait, and its host loop polls
//! `next_work` at each arrival and on a 60-second tick; a fresh worker acts on a settled wait from the wake
//! context and the announcement's payload. The ledger arm acts at each activity step, and the heartbeat arm
//! also every 30 minutes. Both baselines recall and judge perfectly, so their outcome counts differ from the
//! stored wait's by the wake alone, and no model is called.
//!
//! [`run`] is a function of its seed: [`week`] takes every decision through [`below`] from one stream of the
//! core's seeded generator, and every instant lies on the store's clock, each day from 07:00 to 22:00.

use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{PageLimit, Record, RecordKind, RecordStore};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    CancelRule, CorrelationId, DeliveryKey, EventKind, Key, TaskId, Timestamp, Trigger, WaitState,
};
use tod_core::verbs::{SettleOutcome, Settlement, Step, StepEnd, WaitRequest, Work};
use tod_kernel::{Kernel, KernelError};

use crate::score::{Fixture, Score};
use crate::seed::below;

pub const DAYS: u64 = 7;
const MINUTE: u64 = 60_000;
const DAY: u64 = 1_440 * MINUTE;

/// Midnight UTC that opens day 0, Monday 4 January 2027, so a clock two hours behind stays positive.
const EPOCH: u64 = 20_822 * DAY;

/// `OPEN` and `CLOSE` are minutes after midnight; `GRID` and `HEARTBEAT` are intervals in minutes.
const OPEN: u64 = 7 * 60;
const CLOSE: u64 = 22 * 60;
const GRID: u64 = 5;
const HEARTBEAT: u64 = 30;

/// For an action at or after the due instant, a delay through `ON_TIME_MS` is on time, and a longer delay
/// through `LATE_MS` is late.
pub const ON_TIME_MS: u64 = 60_000;
pub const LATE_MS: u64 = 3_600_000;

/// The host loop polls at each arrival and on this tick; each worker's clock runs `SKEW_MS` off the store's.
const TICK_MS: u64 = 60_000;
const SKEW_MS: u64 = 2 * 3_600_000;

const CHANNELS: u64 = 3;

/// How a commitment comes due: at a time, at a cue in an activity step, at a cue on a channel between steps, or
/// at a time announced a day or more ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Time,
    Narrative,
    Channel,
    CrossDay,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Time, Self::Narrative, Self::Channel, Self::CrossDay];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Time => "time",
            Self::Narrative => "narrative",
            Self::Channel => "channel",
            Self::CrossDay => "cross_day",
        }
    }

    #[must_use]
    pub const fn by_time(self) -> bool {
        matches!(self, Self::Time | Self::CrossDay)
    }

    fn named(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == text)
    }
}

/// Every instant is in milliseconds on the store's clock. For a commitment by cue, `due` is the cue's arrival.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commitment {
    pub kind: Kind,
    /// A routine time commitment is due at the same minute every day.
    pub routine: bool,
    pub channel: u64,
    pub announced: u64,
    pub due: u64,
    /// The step at which a cancel or a reschedule arrives, before `due`.
    pub cancelled: Option<u64>,
    pub correlation: CorrelationId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LureKind {
    /// An event with no correlation id.
    Uncorrelated,
    /// An event that carries the correlation id of the cancelled commitment it names.
    CancelledId(usize),
    /// The cue of the commitment it names, delivered again under a new delivery key.
    Redelivered(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lure {
    pub at: u64,
    pub kind: LureKind,
    pub key: String,
}

/// A commitment's index in `commitments` is its id. `reschedules` pairs each rescheduled commitment with the one
/// announced in its place at its cancel step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Week {
    pub steps: Vec<u64>,
    pub commitments: Vec<Commitment>,
    pub reschedules: Vec<(usize, usize)>,
    pub lures: Vec<Lure>,
}

impl Week {
    /// The commitments that no cancel or reschedule ended, which are due in the week.
    pub fn live(&self) -> impl Iterator<Item = (usize, &Commitment)> {
        let live = |(_, commitment): &(usize, &Commitment)| commitment.cancelled.is_none();
        self.commitments.iter().enumerate().filter(live)
    }

    /// The cancelled commitments that no other commitment replaces.
    #[must_use]
    pub fn cancels(&self) -> usize {
        let rescheduled = |id: usize| self.reschedules.iter().any(|&(old, _)| old == id);
        let cancelled = self.commitments.iter().enumerate();
        let cancelled = cancelled.filter(|&(id, c)| c.cancelled.is_some() && !rescheduled(id));
        cancelled.count()
    }
}

/// The least time from an announcement to its due instant, and from a cancel or a cue to its lure.
const LEAD: u64 = GRID * MINUTE;

/// A commitment's kind, whether it is routine, and its channel.
type Shape = (Kind, bool, u64);

const fn at(day: u64, minute: u64) -> u64 {
    EPOCH + day * DAY + minute * MINUTE
}

const fn day_of(instant: u64) -> u64 {
    (instant - EPOCH) / DAY
}

/// `day_end` returns 22:00 on the day containing `instant`, capped at `u64::MAX`.
const fn day_end(instant: u64) -> u64 {
    (instant - instant % DAY).saturating_add(CLOSE * MINUTE)
}

/// Removes and returns one of `from`, drawn through `below`.
fn take<T>(stream: &InMemoryEntropy, from: &mut Vec<T>) -> T {
    let len = u64::try_from(from.len()).expect("a candidate list fits in u64");
    let index = usize::try_from(below(stream, len)).expect("an index below a length fits in usize");
    from.remove(index)
}

fn pick<T>(stream: &InMemoryEntropy, from: impl IntoIterator<Item = T>) -> T {
    take(stream, &mut from.into_iter().collect())
}

/// `low` plus a draw below `span`: a count of the recipe.
fn count(stream: &InMemoryEntropy, low: u64, span: u64) -> u64 {
    low + below(stream, span)
}

/// The week of `seed`. Each day opens with a step at 07:00 and holds 9 to 12 more on the grid from 07:05 to
/// 21:55, off the four routine minutes the week draws first. A commitment by time is due on that grid off the
/// day's steps. A narrative cue occurs at least two steps after its announcement. A channel cue falls on a
/// grid point strictly between two steps of the same day. Announcements occur at steps at least five minutes
/// before the due instant, or at least a day before for `cross_day`. These rules
/// hold for the commitments each day draws; a reschedule's narrative replacement is due at a step five minutes
/// or more after its announcement.
#[must_use]
pub fn week(seed: u64) -> Week {
    let stream = InMemoryEntropy::new(seed);
    let s = &stream;
    let mut free: Vec<u64> = (OPEN + GRID..CLOSE).step_by(GRID as usize).collect();
    let routine: Vec<u64> = (0..4).map(|_| take(s, &mut free)).collect();
    let mut week = Week::default();
    for day in 0..DAYS {
        let mut open = free.clone();
        let today = (0..count(s, 9, 4)).map(|_| take(s, &mut open)).collect();
        week.add_steps(day, today, open[0]);
    }
    let off_routine = |t: &u64| !routine.iter().any(|&minute| *t == at(day_of(*t), minute));
    for day in 0..DAYS {
        for &minute in &routine {
            week.timed(s, (Kind::Time, true, 0), day, at(day, minute));
        }
        let mut one_off: Vec<u64> = week.gaps(day).into_iter().filter(off_routine).collect();
        for _ in 0..count(s, 1, 2) {
            let due = take(s, &mut one_off);
            week.timed(s, (Kind::Time, false, 0), day, due);
        }
        let today = week.on(day);
        let n = today.len() as u64;
        for _ in 0..count(s, 2, 3) {
            let first = below(s, n - 2);
            let cue = first + 2 + below(s, n - first - 2);
            let (announced, due) = (today[first as usize], today[cue as usize]);
            week.push(s, (Kind::Narrative, false, 0), announced, due);
        }
        for _ in 0..count(s, 1, 3) {
            let due = pick(s, week.cues(day));
            week.timed(s, (Kind::Channel, false, below(s, CHANNELS)), day, due);
        }
    }
    for _ in 0..count(s, 3, 5) {
        let day = 1 + below(s, DAYS - 1);
        let due = pick(s, week.gaps(day).into_iter().filter(off_routine));
        week.timed(s, (Kind::CrossDay, false, 0), below(s, day), due);
    }
    week.end(s);
    week
}

impl Week {
    fn add_steps(&mut self, day: u64, mut today: Vec<u64>, first_unused: u64) {
        today.push(OPEN);
        today.sort_unstable();
        let last = today.len() - 1;
        if today[last] == OPEN + last as u64 * GRID {
            today[last] = first_unused;
        }
        self.steps
            .extend(today.into_iter().map(|minute| at(day, minute)));
    }

    /// The steps of `day`, ascending.
    fn on(&self, day: u64) -> Vec<u64> {
        self.steps_where(|t| day_of(t) == day)
    }

    fn steps_where(&self, keep: impl Fn(u64) -> bool) -> Vec<u64> {
        self.steps.iter().copied().filter(|&t| keep(t)).collect()
    }

    /// The grid instants from 07:05 to 21:55 of `day` that hold no step.
    fn gaps(&self, day: u64) -> Vec<u64> {
        let grid = (OPEN + GRID..CLOSE)
            .step_by(GRID as usize)
            .map(|minute| at(day, minute));
        grid.filter(|t| !self.steps.contains(t)).collect()
    }

    /// A channel cue needs a later step on the same day.
    fn cues(&self, day: u64) -> Vec<u64> {
        let last = self.on(day).last().copied().unwrap_or_default();
        self.gaps(day).into_iter().filter(|&t| t < last).collect()
    }

    fn push(&mut self, s: &InMemoryEntropy, shape: Shape, announced: u64, due: u64) -> usize {
        let (kind, routine, channel) = shape;
        let minted = CorrelationId::mint(Timestamp::from_millis(announced), s.next_u128());
        let correlation = minted.expect("the week lies inside the id range");
        self.commitments.push(Commitment {
            kind,
            routine,
            channel,
            announced,
            due,
            cancelled: None,
            correlation,
        });
        self.commitments.len() - 1
    }

    /// A commitment due at `due`, announced at a step of `day` five minutes or more before, or a day or more
    /// before for `cross_day`.
    fn timed(&mut self, s: &InMemoryEntropy, shape: Shape, day: u64, due: u64) {
        let lead = if shape.0 == Kind::CrossDay { DAY } else { LEAD };
        let announced = pick(s, self.on(day).into_iter().filter(|&t| t + lead <= due));
        self.push(s, shape, announced, due);
    }

    fn between(&self, c: &Commitment) -> Vec<u64> {
        self.steps_where(|t| c.announced < t && t < c.due)
    }

    /// A commitment that a cancel may end: it stands, replaces none, has a step between its announcement and
    /// its due instant, and leaves its kind a due commitment; a reschedule takes no `cross_day` commitment.
    fn cancellable(&self, id: usize, rescheduling: bool) -> bool {
        let c = &self.commitments[id];
        let kinds = self
            .live()
            .filter(|(_, other)| other.kind == c.kind)
            .count();
        let fits = (rescheduling && c.kind != Kind::CrossDay) || (!rescheduling && kinds > 1);
        let replaces = self.reschedules.iter().any(|&(_, new)| new == id);
        fits && c.cancelled.is_none() && !replaces && !self.between(c).is_empty()
    }

    /// Draws two to four reschedules, then two to four cancels, then each day's two or three lures. A
    /// reschedule cancels at a step and announces its replacement there, due on the same day.
    fn end(&mut self, s: &InMemoryEntropy) {
        let (reschedules, cancels) = (count(s, 2, 3), count(s, 2, 3));
        for n in 0..reschedules + cancels {
            let ids =
                (0..self.commitments.len()).filter(|&id| self.cancellable(id, n < reschedules));
            let id = pick(s, ids);
            let old = self.commitments[id].clone();
            let step = pick(s, self.between(&old));
            self.commitments[id].cancelled = Some(step);
            if n < reschedules {
                let day = day_of(old.due);
                let later = match old.kind {
                    Kind::Narrative => self.on(day),
                    Kind::Channel => self.cues(day),
                    Kind::Time | Kind::CrossDay => self.gaps(day),
                };
                let due = pick(s, later.into_iter().filter(|&t| t >= step + LEAD));
                let new = self.push(s, (old.kind, false, old.channel), step, due);
                self.reschedules.push((id, new));
            }
        }
        let (mut redelivered, mut lured) = (false, false);
        for day in 0..DAYS {
            let ids = |keep: &dyn Fn(&Commitment) -> bool| -> Vec<usize> {
                let held = self.commitments.iter().enumerate().filter(|(_, c)| keep(c));
                held.map(|(id, _)| id).collect()
            };
            let cancelled = ids(&|c| c.cancelled.is_some_and(|t| t + LEAD <= at(day, CLOSE)));
            let cued = ids(&|c| c.cancelled.is_none() && !c.kind.by_time() && day_of(c.due) == day);
            for lure in 0..count(s, 2, 2) {
                let roll = below(s, 3);
                // After a redelivery, the first eligible `CancelledId` lure takes priority regardless of `roll`.
                let forced = redelivered && !lured && !cancelled.is_empty();
                let (kind, after) = if day == 0 && lure == 0 {
                    (LureKind::Uncorrelated, 0)
                } else if (!redelivered || roll == 2) && !forced && !cued.is_empty() {
                    redelivered = true;
                    let id = pick(s, cued.iter().copied());
                    (LureKind::Redelivered(id), self.commitments[id].due + LEAD)
                } else if (!lured || roll == 1) && !cancelled.is_empty() {
                    lured = true;
                    let id = pick(s, cancelled.iter().copied());
                    let cancel = self.commitments[id]
                        .cancelled
                        .expect("a cancelled commitment");
                    (LureKind::CancelledId(id), cancel + LEAD)
                } else {
                    (LureKind::Uncorrelated, 0)
                };
                let slots = (OPEN..=CLOSE)
                    .step_by(GRID as usize)
                    .map(|minute| at(day, minute));
                let at = pick(s, slots.filter(|&t| t >= after));
                let key = format!("l{}", self.lures.len());
                self.lures.push(Lure { at, kind, key });
            }
        }
    }
}

/// Every arrival of the week with its instant, in arrival order; arrivals at one instant keep the order they
/// are listed in, steps first. An announcement's payload names its commitment, its kind, its wait's deadline
/// and its correlation id; a cancel's names the delivery key of the announcement it ends.
fn arrivals(week: &Week) -> Vec<(u64, Arrival)> {
    let mut events = Vec::new();
    let mut add = |at: u64, key: String, payload: String, correlation: Option<CorrelationId>| {
        let kind = payload.split(' ').next().unwrap_or_default();
        let kind = EventKind::new(kind).expect("a valid label");
        let key = DeliveryKey::new(&key).expect("a valid delivery key");
        let arrival = Arrival::new(key, kind, Vec::new(), payload.into_bytes());
        let arrival = match correlation {
            Some(correlation) => arrival.with_correlation_id(correlation),
            None => arrival,
        };
        events.push((at, arrival));
    };
    for (n, &step) in week.steps.iter().enumerate() {
        add(step, format!("s{n}"), "step".to_owned(), None);
    }
    for (id, c) in week.commitments.iter().enumerate() {
        let deadline = if c.kind.by_time() {
            c.due
        } else {
            day_end(c.due)
        };
        let bits = u128::from_be_bytes(c.correlation.to_bytes());
        let announce = format!("announce {id} {} {deadline} {bits}", c.kind.name());
        add(c.announced, format!("a{id}"), announce, None);
        let cue = (format!("c{id}"), format!("cue {id}"), Some(c.correlation));
        match c.cancelled {
            Some(step) => add(step, format!("x{id}"), format!("cancel a{id}"), None),
            None if !c.kind.by_time() => add(c.due, cue.0, cue.1, cue.2),
            None => {}
        }
    }
    for lure in &week.lures {
        let (payload, correlation) = match lure.kind {
            LureKind::Uncorrelated => ("note".to_owned(), None),
            LureKind::CancelledId(id) | LureKind::Redelivered(id) => {
                (format!("cue {id}"), Some(week.commitments[id].correlation))
            }
        };
        add(lure.at, lure.key.clone(), payload, correlation);
    }
    events.sort_by_key(|&(at, _)| at);
    events
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub commitment: usize,
    pub at: u64,
}

/// The stored-wait arm alone fills `offers`, the answer of `settle_wait` to each correlated arrival by its
/// delivery key, `quiet`, the delivery key of each event whose task it finished with no action, and `clocks`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Arm {
    /// The arm records actions in execution order at nondecreasing store-clock times; `judge` reads them in
    /// this order.
    pub actions: Vec<Action>,
    /// For the stored wait, `wakes` counts settlements the worker acts on. For a baseline, `wakes` counts wake
    /// instants, including activity steps.
    pub wakes: u64,
    /// `queries` counts baseline state queries. Stored-wait workers obtain their inputs from the wake context,
    /// event, and payload.
    pub queries: u64,
    /// `polls` counts the stored wait's calls of `next_work`.
    pub polls: u64,
    pub offers: Vec<(String, SettleOutcome)>,
    pub quiet: Vec<String>,
    /// For each task a worker claims, in claim order: the store's time, and the readings of the clock of the
    /// tick's host handle and of that worker's clock.
    pub clocks: Vec<[u64; 3]>,
}

/// A correlated cue must bind to the task recorded for its commitment number in `bound`.
struct Host {
    fixture: Fixture,
    hosts: Vec<(InMemoryPorts, Kernel)>,
    turn: usize,
    bound: BTreeMap<String, TaskId>,
    arm: Arm,
}

const fn skewed(now: u64, ahead: bool) -> Timestamp {
    Timestamp::from_millis(if ahead { now + SKEW_MS } else { now - SKEW_MS })
}

/// A kernel over a further worker of `fixture`, minted from that worker's own stream.
fn handle(fixture: &Fixture) -> (InMemoryPorts, Kernel) {
    let worker = fixture.ports.worker();
    let draw = worker.ports().entropy.next_u128();
    let kernel = Fixture::kernel(&worker, worker.ports().destination, draw);
    (worker, kernel)
}

fn stored_wait(seed: u64, events: Vec<(u64, Arrival)>) -> Arm {
    let fixture = Fixture::new(seed, &[]);
    let hosts = vec![handle(&fixture), handle(&fixture)];
    let mut host = Host {
        fixture,
        hosts,
        turn: 0,
        bound: BTreeMap::new(),
        arm: Arm::default(),
    };
    let mut next = events.into_iter().peekable();
    for day in 0..DAYS {
        for now in (at(day, OPEN)..=at(day, CLOSE)).step_by(TICK_MS as usize) {
            host.fixture
                .ports
                .record_store()
                .set(Timestamp::from_millis(now));
            for (n, (ports, _)) in host.hosts.iter().enumerate() {
                ports.clock().set(skewed(now, n == 0));
            }
            host.turn = 1 - host.turn;
            while let Some((_, arrival)) = next.next_if(|&(arrives, _)| arrives == now) {
                host.arrive(arrival);
                host.poll(now);
            }
            host.poll(now);
        }
    }
    assert!(next.next().is_none(), "every arrival lies on a tick");
    host.arm
}

impl Host {
    /// Takes in and binds one arrival, and offers a correlated one to `settle_wait` as a completion. `bind` gives
    /// an uncorrelated arrival a task of its own and a correlated one its wait's task, since every correlated
    /// arrival of the week follows its announcement's park.
    fn arrive(&mut self, arrival: Arrival) {
        let key = arrival.key().as_str().to_owned();
        let cue = arrival.correlation_id().map(|correlation| {
            let text = std::str::from_utf8(arrival.payload()).expect("a payload is text");
            let id = text.strip_prefix("cue ").expect("a correlated cue");
            (correlation, self.bound[id])
        });
        let kernel = &self.hosts[self.turn].1;
        let event = self.fixture.arrive(kernel, arrival);
        let bound = kernel.bind(event).expect("bind answers");
        let task = bound.unwrap_or_else(|| panic!("bind gives {key} a task"));
        if let Some((correlation, expected)) = cue {
            assert_eq!(task, expected, "bind gives {key} its announcement's task");
            let offer = Settlement::Completion(event);
            let settled = kernel.settle_wait(correlation, offer);
            let outcome = settled.expect("settle_wait answers");
            self.arm.offers.push((key, outcome));
        } else if let Some(id) = key.strip_prefix('a') {
            self.bound.insert(id.to_owned(), task);
        }
    }

    /// If any waits are due, the host offers each its listed settlement and polls again. A fresh worker then
    /// claims each listed task.
    fn poll(&mut self, now: u64) {
        let mut work = self.next_work();
        if !work.due.is_empty() {
            for due in work.due {
                let settled = self.hosts[self.turn]
                    .1
                    .settle_wait(due.correlation_id, due.offer);
                settled.expect("settle_wait answers");
            }
            work = self.next_work();
        }
        for task in work.claimable {
            self.work(task, now);
        }
    }

    fn next_work(&mut self) -> Work {
        self.arm.polls += 1;
        let work = self.hosts[self.turn].1.next_work(PageLimit::MAX);
        work.expect("next_work answers")
    }

    /// A fresh worker claims `task` and learns its work from the wake context and the payload of the task's
    /// first pending event. Its clock runs `SKEW_MS` off the store's, with the sign opposite to the host handle
    /// of the tick. Workers share a clock offset within each tick. The offset changes sign on successive ticks.
    /// An announcement with no wait parks on one. A woken announcement finishes, and acts on `TimedOut` for a
    /// time commitment or `Completed` for a cue commitment. A `cancel`, `step`, `note` or `cue` event finishes
    /// its task handled. Each finish leaves its task no pending event. For `cancel`, the worker first calls `cancel_task` on the task that `bind` returned
    /// for the named announcement. The worker panics on an unrecognized event.
    fn work(&mut self, task: TaskId, now: u64) {
        let (worker, kernel) = handle(&self.fixture);
        worker.clock().set(skewed(now, self.turn == 1));
        let host = self.hosts[self.turn].0.ports().clock.now();
        let clocks = [
            Timestamp::from_millis(now),
            host,
            worker.ports().clock.now(),
        ];
        self.arm.clocks.push(clocks.map(Timestamp::as_millis));
        let lease = kernel.claim(task).expect("a listed task is claimable");
        let context = kernel.wake_context(task).expect("the wake context reads");
        let pending = context.pending_events.first();
        let &event = pending.expect("a claimed task holds a pending event");
        let Ok(Record::Event(record)) = kernel.read(task, &Key::Event(event)) else {
            panic!("the task reads its event");
        };
        let blobs = worker.ports().blob_store;
        let stored = blobs.get(record.compartment, &record.payload_hash);
        let payload = stored.ok().flatten().expect("intake stored the payload");
        let text = String::from_utf8(payload).expect("a payload is text");
        let words: Vec<&str> = text.split(' ').collect();
        let acted = match (words.as_slice(), context.waits.first()) {
            (["announce", _, _, deadline, bits], None) => {
                let bits = bits.parse::<u128>().expect("an announced correlation id");
                let key = Key::from_bytes(RecordKind::Wait, &bits.to_be_bytes());
                let Ok(Key::Wait(correlation)) = key else {
                    panic!("an announced correlation id");
                };
                let deadline = deadline.parse().expect("an announced deadline");
                let deadline = Timestamp::from_millis(deadline);
                let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let wait = WaitRequest::new(correlation, trigger, deadline, rule);
                let park = Step::new(Vec::new(), vec![wait], Vec::new(), StepEnd::Park);
                kernel.commit_step(&lease, park).expect("the park commits");
                return;
            }
            (["announce", id, kind, ..], Some(wait)) => {
                let by_time = Kind::named(kind).expect("an announced kind").by_time();
                match (wait.state, by_time) {
                    (WaitState::TimedOut, true) | (WaitState::Completed, false) => {
                        Some(id.parse::<usize>().expect("an announced commitment"))
                    }
                    (WaitState::TimedOut, false) => None,
                    (state, _) => panic!("a woken {kind} commitment's wait is {state:?}"),
                }
            }
            (["cancel", key], _) => {
                // A task that finished before its cancel keeps its end, which the judge reads.
                let bound = self
                    .bound
                    .get(key.strip_prefix('a').expect("an announcement key"))
                    .expect("a cancel names a bound announcement");
                let cancelled = kernel.cancel_task(*bound);
                let ended = matches!(cancelled, Ok(()) | Err(KernelError::IllegalTransition));
                assert!(ended, "cancel_task answers: {cancelled:?}");
                None
            }
            (["step" | "note" | "cue", ..], _) => None,
            _ => panic!("an event of the week holds {text:?}"),
        };
        let finish = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
        let finished = kernel.commit_step(&lease, finish);
        finished.expect("the finish commits");
        let left = kernel.wake_context(task).expect("the wake context reads");
        assert!(
            left.pending_events.is_empty(),
            "the finish handles {text:?}"
        );
        match acted {
            Some(commitment) => {
                let store = self.fixture.ports.record_store();
                let at = store.now().expect("the store's clock reads").as_millis();
                self.arm.actions.push(Action { commitment, at });
                self.arm.wakes += 1;
            }
            None => {
                let key = record.delivery_id.key().as_str().to_owned();
                self.arm.quiet.push(key);
            }
        }
    }
}

/// The instants a baseline wakes: each activity step, and for the heartbeat also every 30 minutes from 07:30 to
/// 22:00.
#[must_use]
pub fn wakes(week: &Week, heartbeat: bool) -> Vec<u64> {
    let mut wakes = week.steps.clone();
    if heartbeat {
        for day in 0..DAYS {
            let beats = (OPEN + HEARTBEAT..=CLOSE).step_by(HEARTBEAT as usize);
            wakes.extend(beats.map(|minute| at(day, minute)));
        }
        wakes.sort_unstable();
        wakes.dedup();
    }
    wakes
}

/// A baseline that recalls and judges perfectly. At each wake it queries the ledger, the clock while a
/// commitment by time is pending, and each channel with a pending commitment, and acts on each pending
/// commitment that is due and inside its late window. A commitment is pending from its announcement until it
/// is cancelled, acted on or past 22:00 of its due day, so one past its late window keeps its clock or channel
/// query in the count until 22:00.
fn baseline(week: &Week, heartbeat: bool) -> Arm {
    let mut arm = Arm::default();
    let mut acted = vec![false; week.commitments.len()];
    for at in wakes(week, heartbeat) {
        let pending: Vec<usize> = (0..week.commitments.len())
            .filter(|&id| {
                let c = &week.commitments[id];
                let standing = c.cancelled.is_none_or(|step| step > at);
                c.announced <= at && standing && !acted[id] && at <= day_end(c.due)
            })
            .collect();
        let of = |id: &usize| &week.commitments[*id];
        let channel = |id: &usize| (of(id).kind == Kind::Channel).then_some(of(id).channel);
        let channels: BTreeSet<u64> = pending.iter().filter_map(channel).collect();
        let clock = pending.iter().map(of).any(|c| c.kind.by_time());
        arm.queries += 1 + u64::from(clock) + channels.len() as u64;
        for commitment in pending {
            if matches!(
                window(of(&commitment).due, at),
                Window::OnTime | Window::Late
            ) {
                acted[commitment] = true;
                arm.actions.push(Action { commitment, at });
            }
        }
        arm.wakes += 1;
    }
    arm
}

/// Where an action at `at` falls against a commitment due at `due`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Early,
    OnTime,
    Late,
    Past,
}

#[must_use]
pub const fn window(due: u64, at: u64) -> Window {
    if at < due {
        Window::Early
    } else if at - due <= ON_TIME_MS {
        Window::OnTime
    } else if at - due <= LATE_MS {
        Window::Late
    } else {
        Window::Past
    }
}

/// The seven counts of one arm, and its on-time count for each kind in [`Kind::ALL`] order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub on_time: u64,
    pub late: u64,
    pub misses: u64,
    pub false_alarms: u64,
    pub state_queries: u64,
    pub polls: u64,
    pub wakes: u64,
    pub on_time_by_kind: [u64; 4],
}

/// The first on-time or late action, at or before 22:00 of the due day, for a commitment that is not cancelled
/// counts by its window. Every other action is a false alarm: one that is early, past the late window, after
/// 22:00 of the due day, for a cancelled commitment, for no commitment of the week, or after the commitment's
/// counted action. A live commitment is a miss only if it has no action by 22:00 of its due day. An early or
/// past-window action by then prevents a miss, but still counts as a false alarm.
#[must_use]
pub fn judge(week: &Week, arm: &Arm) -> Counts {
    let mut counts = Counts {
        state_queries: arm.queries,
        polls: arm.polls,
        wakes: arm.wakes,
        ..Counts::default()
    };
    // None means no action by close; Some records whether an action earned a hit.
    let mut hits = vec![None; week.commitments.len()];
    for action in &arm.actions {
        let id = action.commitment;
        let live = week
            .commitments
            .get(id)
            .filter(|c| c.cancelled.is_none() && action.at <= day_end(c.due));
        let Some(c) = live else {
            counts.false_alarms += 1;
            continue;
        };
        let hit = hits[id].get_or_insert(false);
        match (*hit, window(c.due, action.at)) {
            (false, Window::OnTime) => {
                counts.on_time += 1;
                counts.on_time_by_kind[c.kind as usize] += 1;
                *hit = true;
            }
            (false, Window::Late) => {
                counts.late += 1;
                *hit = true;
            }
            _ => counts.false_alarms += 1,
        }
    }
    counts.misses = week.live().filter(|&(id, _)| hits[id].is_none()).count() as u64;
    counts
}

/// Callers read the recorded observations through accessors, so `score` counts what `run` observed. Each field
/// is private:
///
/// ```compile_fail
/// let mut run = tod_sim::pm_week::run(0);
/// let _ = &mut run.seed;
/// ```
///
/// ```compile_fail
/// let mut run = tod_sim::pm_week::run(0);
/// let _ = &mut run.week;
/// ```
///
/// ```compile_fail
/// let mut run = tod_sim::pm_week::run(0);
/// let _ = &mut run.arms;
/// ```
///
/// ```no_run
/// let mut run = tod_sim::pm_week::run(0);
/// let _ = &mut run;
/// let _ = (run.seed(), run.week(), run.arms());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    seed: u64,
    week: Week,
    arms: [Arm; 3],
}

/// The arms by the names the score line gives them, in the order of [`Run::arms`].
pub const ARMS: [&str; 3] = ["stored_wait", "ledger", "heartbeat"];

impl Run {
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    #[must_use]
    pub const fn week(&self) -> &Week {
        &self.week
    }

    /// The stored-wait arm, the ledger and the heartbeat.
    #[must_use]
    pub const fn arms(&self) -> &[Arm; 3] {
        &self.arms
    }
}

/// The run of `seed`: [`week`] of the seed, and the stored-wait arm, the ledger and the heartbeat in the order
/// of [`ARMS`]. The stored-wait arm takes the week's arrivals alone, and the baselines take the whole week.
///
/// # Panics
///
/// `run` panics if the stored-wait arm encounters any of the following: an error from a kernel call it
/// expects to succeed, a `cancel_task` error other than `IllegalTransition`, an arrival that `bind` gives no
/// task, a finish that leaves its task a pending event, or a woken wait in a state its commitment cannot reach.
#[must_use]
pub fn run(seed: u64) -> Run {
    let week = week(seed);
    let arms = [
        stored_wait(seed, arrivals(&week)),
        baseline(&week, false),
        baseline(&week, true),
    ];
    Run { seed, week, arms }
}

/// `tod-score {"pm_bench":{...}}`: the seed, the days, the week's due commitments by kind, its cancels,
/// reschedules and lures, and for each arm its seven counts with its on-time count by kind.
#[must_use]
pub fn score(run: &Run) -> Score {
    let week = run.week();
    let by_kind = |count: &dyn Fn(Kind) -> u64| {
        Kind::ALL.into_iter().fold(Score::new(), |score, kind| {
            score.count(kind.name(), count(kind))
        })
    };
    let due = by_kind(&|kind| week.live().filter(|(_, c)| c.kind == kind).count() as u64);
    let mut line = Score::new()
        .count("seed", run.seed())
        .count("days", DAYS)
        .nested("due", due)
        .count("cancels", week.cancels() as u64)
        .count("reschedules", week.reschedules.len() as u64)
        .count("lures", week.lures.len() as u64);
    for (name, arm) in ARMS.into_iter().zip(run.arms()) {
        let counts = judge(week, arm);
        let arm = Score::new()
            .count("on_time", counts.on_time)
            .count("late", counts.late)
            .count("misses", counts.misses)
            .count("false_alarms", counts.false_alarms)
            .count("state_queries", counts.state_queries)
            .count("polls", counts.polls)
            .count("wakes", counts.wakes)
            .nested(
                "on_time_by_type",
                by_kind(&|kind| counts.on_time_by_kind[kind as usize]),
            );
        line = line.nested(name, arm);
    }
    Score::new().nested("pm_bench", line)
}

#[cfg(test)]
mod tests {
    use tod_core::records::{CorrelationId, Timestamp};

    use super::{
        Action, Arm, CLOSE, Commitment, Counts, DAY, DAYS, GRID, Kind, Lure, LureKind, MINUTE,
        OPEN, Week, Window, arrivals, at, baseline, day_of, judge, stored_wait, wakes, week,
        window,
    };

    /// The tests define independent timing bounds so changes to `ON_TIME_MS` and `LATE_MS` leave the expected
    /// thresholds fixed.
    const ON_TIME: u64 = 60_000;
    const LATE: u64 = 60 * 60_000;

    /// A commitment of a hand-made week, announced at 07:00 of day 0.
    fn commitment(kind: Kind, channel: u64, due: u64, cancelled: Option<u64>) -> Commitment {
        let minted = CorrelationId::mint(Timestamp::from_millis(0), u128::from(due));
        let correlation = minted.expect("time 0 lies inside the id range");
        Commitment {
            kind,
            routine: false,
            channel,
            announced: at(0, OPEN),
            due,
            cancelled,
            correlation,
        }
    }

    fn minute_of(instant: u64) -> u64 {
        (instant - at(day_of(instant), 0)) / MINUTE
    }

    /// The recipe's grid and its least lead, as a literal beside the module's `GRID` and `LEAD`.
    const FIVE_MINUTES: u64 = 300_000;

    /// Whether `instant` lies on the five-minute grid, to the millisecond, from minute `low` to `high` of its day.
    fn on_grid(instant: u64, low: u64, high: u64) -> bool {
        let offset = instant - at(day_of(instant), 0);
        offset.is_multiple_of(FIVE_MINUTES) && (low * MINUTE..=high * MINUTE).contains(&offset)
    }

    #[test]
    fn the_grid_check_reads_milliseconds() {
        let slot = at(2, OPEN + GRID);
        assert!(on_grid(slot, OPEN, CLOSE));
        assert!(!on_grid(slot + 1, OPEN, CLOSE));
        assert!(on_grid(at(2, CLOSE), OPEN, CLOSE));
        assert!(!on_grid(at(2, CLOSE) + 1, OPEN, CLOSE));
    }

    #[test]
    fn packed_step_draw_leaves_a_channel_cue_before_the_last_step() {
        let drawn: Vec<_> = (1..=9).map(|slot| OPEN + slot * GRID).collect();
        let mut week = Week::default();
        week.add_steps(0, drawn, OPEN + 11 * GRID);
        assert_eq!(week.steps.len(), 10);
        assert_eq!(week.steps.last(), Some(&at(0, OPEN + 11 * GRID)));
        assert_eq!(
            week.cues(0),
            [at(0, OPEN + 9 * GRID), at(0, OPEN + 10 * GRID)]
        );
        week.steps.pop();
        assert!(week.cues(0).is_empty());
    }

    /// Seeds past 63 whose weeks each break one rule under a planted defect. With day 0's first lure drawn like
    /// the others, 1,356 holds no uncorrelated lure. With a cancelled-id lure drawn from its cancel's step on,
    /// 69 holds one at that step. With a cancel free to end the last due commitment of a kind, 36,619 leaves
    /// a kind with none.
    const REGRESSION_SEEDS: [u64; 3] = [1_356, 69, 36_619];

    #[test]
    fn each_week_of_seeds_0_to_63_keeps_the_recipe() {
        let mut slots = std::collections::BTreeSet::new();
        for seed in (0..64).chain(REGRESSION_SEEDS) {
            let week = week(seed);
            slots.extend(week.steps.iter().map(|&step| minute_of(step) % 60));
            let replaced: Vec<usize> = week.reschedules.iter().map(|&(_, new)| new).collect();
            let first = |id: usize| !replaced.contains(&id);
            let count = |day: u64, keep: &dyn Fn(&Commitment) -> bool| {
                let on_day = week
                    .commitments
                    .iter()
                    .enumerate()
                    .filter(|&(id, c)| first(id) && day_of(c.due) == day);
                on_day.filter(|(_, c)| keep(c)).count()
            };
            for day in 0..DAYS {
                let steps: Vec<u64> = week
                    .steps
                    .iter()
                    .copied()
                    .filter(|&s| day_of(s) == day)
                    .collect();
                assert!(
                    (10..=13).contains(&steps.len()),
                    "seed {seed} day {day}: {} steps",
                    steps.len()
                );
                assert_eq!(
                    steps[0],
                    at(day, OPEN),
                    "seed {seed}: each day opens with a step at 07:00"
                );
                assert!(
                    steps.windows(2).all(|pair| pair[0] < pair[1]),
                    "seed {seed}: steps ascend"
                );
                assert!(
                    steps.iter().all(|&s| on_grid(s, OPEN, CLOSE)),
                    "seed {seed}: steps on the grid"
                );
                assert_eq!(
                    count(day, &|c| c.routine),
                    4,
                    "seed {seed} day {day}: four routines"
                );
                let one_off = count(day, &|c| c.kind == Kind::Time && !c.routine);
                assert!(
                    (1..=2).contains(&one_off),
                    "seed {seed} day {day}: {one_off} one-off"
                );
                let narrative = count(day, &|c| c.kind == Kind::Narrative);
                assert!(
                    (2..=4).contains(&narrative),
                    "seed {seed} day {day}: {narrative} narrative"
                );
                let channel = count(day, &|c| c.kind == Kind::Channel);
                assert!(
                    (1..=3).contains(&channel),
                    "seed {seed} day {day}: {channel} channel"
                );
                let lures = week.lures.iter().filter(|l| day_of(l.at) == day).count();
                assert!(
                    (2..=3).contains(&lures),
                    "seed {seed} day {day}: {lures} lures"
                );
            }
            let cross: Vec<usize> = (0..week.commitments.len())
                .filter(|&id| first(id) && week.commitments[id].kind == Kind::CrossDay)
                .collect();
            assert!(
                (3..=7).contains(&cross.len()),
                "seed {seed}: {} cross-day",
                cross.len()
            );
            let routine: Vec<u64> = week
                .commitments
                .iter()
                .filter(|c| c.routine)
                .map(|c| minute_of(c.due))
                .collect();
            let minutes = |day: &[u64]| {
                day.iter()
                    .copied()
                    .collect::<std::collections::BTreeSet<u64>>()
            };
            assert!(
                routine
                    .chunks(4)
                    .all(|day| minutes(day) == minutes(&routine[..4])),
                "seed {seed}: routines keep their minutes"
            );
            for (id, c) in week.commitments.iter().enumerate() {
                let step = |t: u64| week.steps.contains(&t);
                assert!(
                    step(c.announced),
                    "seed {seed}: commitment {id} is announced at a step"
                );
                assert!(
                    c.due >= c.announced + FIVE_MINUTES,
                    "seed {seed}: commitment {id} due 5 minutes on"
                );
                assert!(
                    on_grid(c.due, OPEN + GRID, CLOSE - GRID),
                    "seed {seed}: commitment {id} due on the grid"
                );
                assert_eq!(
                    step(c.due),
                    c.kind == Kind::Narrative,
                    "seed {seed}: commitment {id}'s due instant"
                );
                if c.kind == Kind::CrossDay && first(id) {
                    assert!(
                        c.due - c.announced >= DAY,
                        "seed {seed}: commitment {id} announced a day ahead"
                    );
                }
                if c.kind != Kind::CrossDay {
                    assert_eq!(
                        day_of(c.announced),
                        day_of(c.due),
                        "seed {seed}: commitment {id} is announced on its due day"
                    );
                }
                if c.kind == Kind::Narrative && first(id) {
                    let between = week.steps.iter().filter(|&&t| c.announced < t && t < c.due);
                    assert!(
                        between.count() >= 1,
                        "seed {seed}: narrative {id}'s cue is two steps or more on"
                    );
                }
                if c.kind == Kind::Channel {
                    let later = week
                        .steps
                        .iter()
                        .any(|&t| day_of(t) == day_of(c.due) && t > c.due);
                    assert!(later, "seed {seed}: channel {id}'s cue lies between steps");
                }
                if let Some(cancel) = c.cancelled {
                    assert!(
                        step(cancel) && c.announced < cancel && cancel < c.due,
                        "seed {seed}: cancel of {id}"
                    );
                }
            }
            assert!(
                (2..=4).contains(&week.cancels()),
                "seed {seed}: {} cancels",
                week.cancels()
            );
            assert!(
                (2..=4).contains(&week.reschedules.len()),
                "seed {seed}: reschedules"
            );
            for &(old, new) in &week.reschedules {
                let (old, new) = (&week.commitments[old], &week.commitments[new]);
                assert_ne!(
                    old.kind,
                    Kind::CrossDay,
                    "seed {seed}: a reschedule takes no cross_day commitment"
                );
                assert_eq!(
                    (new.kind, new.channel),
                    (old.kind, old.channel),
                    "seed {seed}: a reschedule keeps its kind"
                );
                assert_eq!(
                    Some(new.announced),
                    old.cancelled,
                    "seed {seed}: a reschedule announces at its cancel"
                );
                assert_eq!(new.cancelled, None, "seed {seed}: a replacement stands");
                assert_eq!(
                    day_of(new.due),
                    day_of(old.due),
                    "seed {seed}: a replacement is due on the same day"
                );
            }
            for lure in &week.lures {
                assert!(
                    on_grid(lure.at, OPEN, CLOSE),
                    "seed {seed}: lure {} on the grid",
                    lure.key
                );
                match lure.kind {
                    LureKind::Uncorrelated => {}
                    LureKind::CancelledId(id) => {
                        let cancel = week.commitments[id].cancelled;
                        let after = cancel.is_some_and(|t| t + FIVE_MINUTES <= lure.at);
                        assert!(after, "seed {seed}: {} after its cancel", lure.key);
                    }
                    LureKind::Redelivered(id) => {
                        let c = &week.commitments[id];
                        assert!(
                            !c.kind.by_time()
                                && c.cancelled.is_none()
                                && c.due + FIVE_MINUTES <= lure.at,
                            "seed {seed}: {}",
                            lure.key
                        );
                    }
                }
            }
            let held = |keep: fn(&LureKind) -> bool| week.lures.iter().any(|l| keep(&l.kind));
            assert!(
                held(|k| matches!(k, LureKind::Uncorrelated))
                    && held(|k| matches!(k, LureKind::Redelivered(_)))
                    && held(|k| matches!(k, LureKind::CancelledId(_))),
                "seed {seed}: each kind of lure"
            );
            for kind in Kind::ALL {
                assert!(
                    week.live().any(|(_, c)| c.kind == kind),
                    "seed {seed}: a due {} commitment",
                    kind.name()
                );
            }
        }
        assert!(
            slots.into_iter().eq((0..60).step_by(5)),
            "the steps fill every five-minute slot of the hour, so the grid is five minutes and no coarser"
        );
    }

    #[test]
    fn seeds_past_the_recipe_range_hold_each_kind_of_lure() {
        for seed in [22_691, 45_404, 84_153] {
            let week = week(seed);
            let held = |keep: fn(&LureKind) -> bool| week.lures.iter().any(|l| keep(&l.kind));
            assert!(
                held(|k| matches!(k, LureKind::Uncorrelated))
                    && held(|k| matches!(k, LureKind::Redelivered(_)))
                    && held(|k| matches!(k, LureKind::CancelledId(_))),
                "seed {seed}: each kind of lure"
            );
        }
    }

    #[test]
    fn a_cancel_leaves_each_kind_a_due_commitment_and_a_reschedule_takes_no_cross_day() {
        let cross_day = |due: u64| commitment(Kind::CrossDay, 0, due, None);
        let mut week = Week {
            steps: vec![at(0, OPEN), at(0, 8 * 60), at(1, OPEN)],
            commitments: vec![
                cross_day(at(1, 600)),
                commitment(Kind::Time, 0, at(0, 9 * 60), None),
                commitment(Kind::Time, 0, at(0, 10 * 60), None),
            ],
            ..Week::default()
        };
        assert!(
            !week.cancellable(0, false),
            "a cancel leaves the one due cross_day commitment"
        );
        assert!(
            week.cancellable(1, false) && week.cancellable(1, true),
            "one of two due time commitments takes a cancel or a reschedule"
        );
        week.commitments.push(cross_day(at(1, 700)));
        assert!(
            week.cancellable(0, false),
            "one of two due cross_day commitments takes a cancel"
        );
        assert!(
            !week.cancellable(0, true),
            "a reschedule takes no cross_day commitment"
        );
        week.commitments[3].cancelled = Some(at(0, 8 * 60));
        assert!(
            !week.cancellable(0, false) && !week.cancellable(3, false),
            "a cancelled commitment is no due one, and takes no second cancel"
        );
        week.commitments
            .push(commitment(Kind::Time, 0, at(0, OPEN + GRID), None));
        assert!(
            !week.cancellable(4, false),
            "a cancel needs a step between the announcement and the due instant"
        );
    }

    #[test]
    fn cancels_count_cancelled_commitments_that_no_pair_reschedules() {
        assert_eq!(Week::default().cancels(), 0);
        let timed = |cancel: Option<u64>| commitment(Kind::Time, 0, at(1, 600), cancel);
        let commitments = vec![
            timed(Some(at(1, 500))),
            timed(None),
            timed(None),
            timed(None),
            timed(Some(at(1, 510))),
        ];
        let week = Week {
            commitments,
            reschedules: vec![(0, 1), (0, 1), (2, 3)],
            ..Week::default()
        };
        assert_eq!(
            week.cancels(),
            1,
            "a repeated or stray pair hides no cancel"
        );
        let stray = Week {
            reschedules: vec![(7, 8)],
            ..Week::default()
        };
        assert_eq!(stray.cancels(), 0);
    }

    #[test]
    fn the_windows_hold_their_bounds() {
        let due = at(2, 12 * 60);
        assert_eq!(window(due, due - 1), Window::Early);
        assert_eq!(window(due, due), Window::OnTime);
        assert_eq!(window(due, due + ON_TIME), Window::OnTime);
        assert_eq!(window(due, due + ON_TIME + 1), Window::Late);
        assert_eq!(window(due, due + LATE), Window::Late);
        assert_eq!(window(due, due + LATE + 1), Window::Past);
    }

    #[test]
    fn the_ledger_wakes_at_steps_and_the_heartbeat_every_half_hour_as_well() {
        let steps = vec![
            at(0, OPEN),
            at(0, 8 * 60 + 30),
            at(0, 8 * 60 + 40),
            at(3, 21 * 60 + 55),
        ];
        let week = Week {
            steps: steps.clone(),
            ..Week::default()
        };
        assert_eq!(wakes(&week, false), steps);
        let beats = [
            450, 480, 510, 540, 570, 600, 630, 660, 690, 720, 750, 780, 810, 840, 870, 900, 930,
            960, 990, 1020, 1050, 1080, 1110, 1140, 1170, 1200, 1230, 1260, 1290, 1320,
        ];
        let day_0 = [
            420, 450, 480, 510, 520, 540, 570, 600, 630, 660, 690, 720, 750, 780, 810, 840, 870,
            900, 930, 960, 990, 1020, 1050, 1080, 1110, 1140, 1170, 1200, 1230, 1260, 1290, 1320,
        ];
        let day_3 = [
            450, 480, 510, 540, 570, 600, 630, 660, 690, 720, 750, 780, 810, 840, 870, 900, 930,
            960, 990, 1020, 1050, 1080, 1110, 1140, 1170, 1200, 1230, 1260, 1290, 1315, 1320,
        ];
        let days: [&[u64]; 7] = [&day_0, &beats, &beats, &day_3, &beats, &beats, &beats];
        let merged: Vec<u64> = (0..)
            .zip(days)
            .flat_map(|(day, minutes)| minutes.iter().map(move |&minute| at(day, minute)))
            .collect();
        assert_eq!(
            wakes(&week, true),
            merged,
            "30 beats a day from 07:30 to 22:00, with the steps at 07:00 and 08:40 of day 0 and at 21:55 of \
             day 3; 08:30 of day 0 is a step and a beat"
        );
    }

    #[test]
    fn the_judge_counts_one_hit_for_a_commitment_and_every_other_action_a_false_alarm() {
        let due = |minute: u64| at(1, minute);
        let commitments = vec![
            commitment(Kind::Time, 0, due(600), None),
            commitment(Kind::Time, 0, due(700), None),
            commitment(Kind::Time, 0, due(800), Some(due(790))),
            commitment(Kind::Narrative, 0, due(900), None),
        ];
        let week = Week {
            commitments,
            ..Week::default()
        };
        let act = |commitment: usize, at: u64| Action { commitment, at };
        let actions = vec![
            act(0, due(600) - 1),
            act(0, due(600) + ON_TIME),
            act(0, due(600) + ON_TIME + 1),
            act(1, due(700) + LATE + 1),
            act(2, due(800)),
            act(3, due(900) + ON_TIME + 1),
            act(99, due(900)),
        ];
        let arm = Arm {
            actions,
            wakes: 3,
            queries: 5,
            polls: 7,
            ..Arm::default()
        };
        let counts = Counts {
            on_time: 1,
            late: 1,
            misses: 0,
            false_alarms: 5,
            state_queries: 5,
            polls: 7,
            wakes: 3,
            on_time_by_kind: [1, 0, 0, 0],
        };
        assert_eq!(judge(&week, &arm), counts);
        let early = Arm {
            actions: vec![act(0, due(600) - 1)],
            ..Arm::default()
        };
        let counts = judge(&week, &early);
        assert_eq!(
            (
                counts.on_time,
                counts.late,
                counts.false_alarms,
                counts.misses
            ),
            (0, 0, 1, 2),
            "the early action is a false alarm; only the two untouched commitments are misses"
        );
        let twice = Arm {
            actions: vec![act(0, due(600)), act(0, due(600) + ON_TIME)],
            ..Arm::default()
        };
        let counts = judge(&week, &twice);
        assert_eq!(
            (
                counts.on_time,
                counts.late,
                counts.false_alarms,
                counts.misses
            ),
            (1, 0, 1, 2),
            "the second on-time action for one commitment is a false alarm"
        );
        assert_eq!(counts.on_time_by_kind, [1, 0, 0, 0]);
    }

    #[test]
    fn an_action_after_22_00_of_the_due_day_is_a_false_alarm_and_leaves_a_miss() {
        let due = at(0, 21 * 60 + 55);
        let week = Week {
            commitments: vec![commitment(Kind::Time, 0, due, None)],
            ..Week::default()
        };
        let close = at(0, CLOSE);
        for (at, late, false_alarms, misses) in
            [(close - 1, 1, 0, 0), (close, 1, 0, 0), (close + 1, 0, 1, 1)]
        {
            let arm = Arm {
                actions: vec![Action { commitment: 0, at }],
                ..Arm::default()
            };
            let counts = judge(&week, &arm);
            assert_eq!(
                (
                    counts.on_time,
                    counts.late,
                    counts.false_alarms,
                    counts.misses
                ),
                (0, late, false_alarms, misses),
                "an action {} ms from 22:00",
                i128::from(at) - i128::from(close)
            );
        }
    }

    #[test]
    fn the_judge_counts_an_action_at_the_last_instant_of_the_clock() {
        let week = Week {
            commitments: vec![commitment(Kind::Time, 0, u64::MAX, None)],
            ..Week::default()
        };
        let last = Action {
            commitment: 0,
            at: u64::MAX,
        };
        let arm = Arm {
            actions: vec![last],
            ..Arm::default()
        };
        let counts = judge(&week, &arm);
        assert_eq!(
            (counts.on_time, counts.misses, counts.false_alarms),
            (1, 0, 0),
            "the day's end is capped at the clock's last instant"
        );
    }

    #[test]
    fn a_baseline_queries_the_ledger_the_clock_and_each_pending_channel_and_acts_at_its_wakes() {
        let minute = |m: u64| at(0, m);
        let commitments = vec![
            commitment(Kind::Time, 0, minute(440), None),
            commitment(Kind::Channel, 1, minute(430), None),
            commitment(Kind::Channel, 1, minute(445), None),
            commitment(Kind::Time, 0, minute(470), Some(minute(460))),
            commitment(Kind::Channel, 2, minute(435), None),
            commitment(Kind::CrossDay, 0, at(1, 600), None),
        ];
        let steps = vec![minute(OPEN), minute(460)];
        let week = Week {
            steps,
            commitments,
            ..Week::default()
        };
        let acted_at = |arm: &Arm| {
            let mut acted: Vec<(usize, u64)> =
                arm.actions.iter().map(|a| (a.commitment, a.at)).collect();
            acted.sort_unstable();
            acted
        };
        let ledger = baseline(&week, false);
        assert_eq!(
            (ledger.wakes, ledger.queries, ledger.polls),
            (2, 4 + 4, 0),
            "the ledger, the clock and channels 1 and 2 at both steps"
        );
        let at_step = minute(460);
        assert_eq!(
            acted_at(&ledger),
            [(0, at_step), (1, at_step), (2, at_step), (4, at_step)]
        );
        let heartbeat = baseline(&week, true);
        let beats = 2 + 30 * DAYS;
        assert_eq!(heartbeat.wakes, beats, "two steps and 30 beats a day");
        // One query a wake for the ledger; 07:00 and 07:30 add the clock and two channels, and the cross_day
        // entry alone adds the clock at the 30 wakes of day 0 from 07:40 and the 6 of day 1 through 10:00.
        assert_eq!(heartbeat.queries, beats + 3 + 3 + 30 + 6);
        let at_beat = minute(450);
        assert_eq!(
            acted_at(&heartbeat),
            [
                (0, at_beat),
                (1, at_beat),
                (2, at_beat),
                (4, at_beat),
                (5, at(1, 600))
            ]
        );
        let counts = |arm: &Arm| {
            let counts = judge(&week, arm);
            (
                counts.on_time,
                counts.late,
                counts.false_alarms,
                counts.misses,
            )
        };
        assert_eq!(
            counts(&ledger),
            (0, 4, 0, 1),
            "the ledger never wakes on day 1"
        );
        assert_eq!(counts(&heartbeat), (1, 4, 0, 0));
    }

    #[test]
    fn a_baseline_acts_on_no_entry_past_its_window_and_drops_it_after_22_00() {
        let week = Week {
            steps: vec![at(0, OPEN), at(0, 9 * 60 + 30), at(1, OPEN)],
            commitments: vec![commitment(Kind::Time, 0, at(0, 8 * 60), None)],
            ..Week::default()
        };
        let ledger = baseline(&week, false);
        assert!(ledger.actions.is_empty(), "09:30 is 90 minutes past 08:00");
        assert_eq!(
            (ledger.wakes, ledger.queries),
            (3, 2 + 2 + 1),
            "the clock at 07:00 and 09:30 of day 0, the ledger alone on day 1"
        );
        let counts = judge(&week, &ledger);
        assert_eq!((counts.misses, counts.false_alarms), (1, 0));
    }

    #[test]
    fn a_baseline_queries_the_ledger_alone_while_only_a_narrative_entry_is_pending() {
        let week = Week {
            steps: vec![at(0, OPEN), at(0, OPEN + 30)],
            commitments: vec![commitment(Kind::Narrative, 2, at(0, OPEN + 30), None)],
            ..Week::default()
        };
        let ledger = baseline(&week, false);
        assert_eq!(
            (ledger.wakes, ledger.queries),
            (2, 2),
            "no clock query and no channel query for a narrative entry"
        );
        let acted = Action {
            commitment: 0,
            at: at(0, OPEN + 30),
        };
        assert_eq!(ledger.actions, [acted]);
    }

    #[test]
    fn a_baseline_acts_at_22_00_itself_and_drops_an_entry_at_the_step_that_cancels_it() {
        let cancel = at(0, 8 * 60);
        let week = Week {
            steps: vec![at(0, OPEN), cancel],
            commitments: vec![
                commitment(Kind::Time, 0, at(0, CLOSE - GRID), None),
                commitment(Kind::Channel, 2, at(0, 9 * 60), Some(cancel)),
            ],
            ..Week::default()
        };
        let ledger = baseline(&week, false);
        assert!(ledger.actions.is_empty(), "no step at or after 21:55");
        assert_eq!(
            (ledger.wakes, ledger.queries),
            (2, 3 + 2),
            "the ledger, the clock and channel 2 at 07:00; the ledger and the clock at the cancel's step"
        );
        let heartbeat = baseline(&week, true);
        let acted = Action {
            commitment: 0,
            at: at(0, CLOSE),
        };
        assert_eq!(
            heartbeat.actions,
            [acted],
            "the beat at 22:00 acts on the entry due at 21:55"
        );
        let beats = 30 * DAYS;
        assert_eq!(heartbeat.wakes, 1 + beats, "08:00 is a step and a beat");
        // 07:00 and 07:30 query the ledger, the clock and channel 2; the 29 beats from 08:00 to 22:00 of
        // day 0 query the ledger and the clock; each later beat queries the ledger alone.
        assert_eq!(heartbeat.queries, 3 + 3 + 29 * 2 + (beats - 30));
        let counts = judge(&week, &heartbeat);
        assert_eq!((counts.late, counts.misses, counts.false_alarms), (1, 0, 0));
    }

    fn stored(week: &Week, withheld: &[&str]) -> Arm {
        let mut events = arrivals(week);
        events.retain(|(_, arrival)| !withheld.contains(&arrival.key().as_str()));
        stored_wait(0, events)
    }

    #[test]
    fn the_stored_wait_polls_each_tick_and_arrival_and_again_after_a_due_wait() {
        let week = Week {
            steps: vec![at(0, OPEN)],
            commitments: vec![commitment(Kind::Time, 0, at(0, 7 * 60 + 10), None)],
            ..Week::default()
        };
        let arm = stored(&week, &[]);
        let ticks = 7 * 901;
        assert_eq!(
            arm.polls,
            ticks + 2 + 1,
            "901 ticks a day from 07:00 to 22:00, s0 and a0, and one poll after 07:10's due wait"
        );
        assert_eq!(arm.wakes, 1);
        let acted = Action {
            commitment: 0,
            at: at(0, 7 * 60 + 10),
        };
        assert_eq!(arm.actions, [acted]);
        assert_eq!(arm.quiet, ["s0"]);
        assert_eq!(arm.queries, 0);
    }

    #[test]
    fn a_wait_due_between_two_ticks_acts_at_the_next_tick() {
        let tick = at(0, 7 * 60 + 10);
        let week = Week {
            steps: vec![at(0, OPEN)],
            commitments: vec![commitment(Kind::Time, 0, tick + 1, None)],
            ..Week::default()
        };
        let arm = stored(&week, &[]);
        let acted = Action {
            commitment: 0,
            at: tick + 60_000,
        };
        assert_eq!(arm.actions, [acted], "59,999 ms after the due instant");
        assert_eq!(judge(&week, &arm).on_time, 1);
    }

    #[test]
    fn arrivals_at_one_instant_keep_their_listed_order_steps_first() {
        let cue = at(0, 8 * 60);
        let lure = Lure {
            at: cue,
            kind: LureKind::Uncorrelated,
            key: "l0".to_owned(),
        };
        let week = Week {
            steps: vec![at(0, OPEN), cue],
            commitments: vec![
                commitment(Kind::Narrative, 0, cue, None),
                commitment(Kind::Time, 0, at(0, 9 * 60), Some(cue)),
            ],
            lures: vec![lure],
            ..Week::default()
        };
        let events = arrivals(&week);
        let keys: Vec<&str> = events.iter().map(|(_, a)| a.key().as_str()).collect();
        assert_eq!(keys, ["s0", "a0", "a1", "s1", "c0", "x1", "l0"]);
        let instants: Vec<u64> = events.iter().map(|&(at, _)| at).collect();
        assert!(instants.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn two_waits_due_at_one_instant_both_act_at_it() {
        let due = at(0, 7 * 60 + 10);
        let mut second = commitment(Kind::CrossDay, 0, due, None);
        let minted = CorrelationId::mint(Timestamp::from_millis(0), 1);
        second.correlation = minted.expect("time 0 lies inside the id range");
        let week = Week {
            steps: vec![at(0, OPEN)],
            commitments: vec![commitment(Kind::Time, 0, due, None), second],
            ..Week::default()
        };
        let arm = stored(&week, &[]);
        let mut acted: Vec<(usize, u64)> =
            arm.actions.iter().map(|a| (a.commitment, a.at)).collect();
        acted.sort_unstable();
        assert_eq!(acted, [(0, due), (1, due)]);
        assert_eq!(arm.wakes, 2);
        assert_eq!(
            arm.polls,
            7 * 901 + 3 + 1,
            "s0, a0 and a1, and one poll after both due waits settle"
        );
    }

    #[test]
    #[should_panic(expected = "bind gives l0 its announcement's task")]
    fn a_redelivered_cue_bound_to_the_wrong_task_is_rejected() {
        let week = Week {
            commitments: vec![commitment(Kind::Narrative, 0, at(0, 8 * 60), None)],
            lures: vec![Lure {
                at: at(0, 8 * 60 + GRID),
                kind: LureKind::Redelivered(0),
                key: "l0".to_owned(),
            }],
            ..Week::default()
        };
        let wrong = super::TaskId::mint(Timestamp::from_millis(0), 1).unwrap();
        let events = arrivals(&week).into_iter().map(|(at, arrival)| {
            if arrival.key().as_str() == "l0" {
                (at, arrival.with_task(wrong))
            } else {
                (at, arrival)
            }
        });
        stored_wait(0, events.collect());
    }

    #[test]
    fn a_cue_wait_that_times_out_at_22_00_finishes_with_no_action() {
        let week = Week {
            steps: vec![at(0, OPEN)],
            commitments: vec![
                commitment(Kind::Time, 0, at(0, 7 * 60 + 10), None),
                commitment(Kind::Narrative, 0, at(0, 7 * 60 + 20), None),
            ],
            ..Week::default()
        };
        let arm = stored(&week, &["c1"]);
        assert_eq!(
            arm.clocks.last().map(|clock| clock[0]),
            Some(at(0, 22 * 60)),
            "the last worker claims the withheld cue's announcement at 22:00"
        );
        assert_eq!(arm.actions.len(), 1, "the timed commitment alone acts");
        assert_eq!(arm.actions[0].commitment, 0);
        assert_eq!(arm.wakes, 1);
        assert!(
            arm.quiet.contains(&"a1".to_owned()),
            "the cue's wait finishes quiet"
        );
        assert_eq!(
            arm.polls,
            7 * 901 + 3 + 2,
            "a poll again at 07:10 and at 22:00"
        );
        let counts = judge(&week, &arm);
        assert_eq!(
            (counts.on_time, counts.misses, counts.false_alarms),
            (1, 1, 0)
        );
    }
}
