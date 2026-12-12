//! All three PM-Bench arms use the same seeded seven-day week, and [`judge`] scores each arm's actions against
//! the week's due instants. The stored-wait arm parks each commitment as a kernel wait, and its host loop polls
//! `next_work` at each arrival and on a 60-second tick; a fresh worker acts on a settled wait from the wake
//! context and the announcement's payload. The ledger arm acts at each activity step, and the heartbeat arm
//! also every 30 minutes. Both baselines recall and judge perfectly, so their counts differ from the stored
//! wait's by the wake alone, and no model is called.
//!
//! [`run`] is a function of its seed: [`week`] takes every decision through [`below`] from one stream of the
//! core's seeded generator, and every instant lies on the store's clock, each day from 07:00 to 22:00.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{PageLimit, Record, RecordStore};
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
        let cancelled = self.commitments.iter().filter(|c| c.cancelled.is_some());
        cancelled.count() - self.reschedules.len()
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

/// 22:00 of the day `instant` falls on.
const fn day_end(instant: u64) -> u64 {
    at(day_of(instant), CLOSE)
}

/// Removes and returns one of `from`, drawn through `below`.
fn take(stream: &InMemoryEntropy, from: &mut Vec<u64>) -> u64 {
    let len = u64::try_from(from.len()).expect("a candidate list fits in u64");
    let index = usize::try_from(below(stream, len)).expect("an index below a length fits in usize");
    from.remove(index)
}

fn pick(stream: &InMemoryEntropy, from: impl IntoIterator<Item = u64>) -> u64 {
    take(stream, &mut from.into_iter().collect())
}

/// `low` plus a draw below `span`: a count of the recipe.
fn count(stream: &InMemoryEntropy, low: u64, span: u64) -> u64 {
    low + below(stream, span)
}

/// The week of `seed`. Each day opens with a step at 07:00 and holds 9 to 12 more on the grid from 07:05 to
/// 21:55, off the four routine minutes the week draws first. A commitment by time is due on that grid off the
/// day's steps; a narrative cue is a step two steps or more after its announcement, and a channel cue a grid
/// instant off the steps. Each announcement is a step five minutes or more before its due instant, and a day
/// or more before it for `cross_day`.
#[must_use]
pub fn week(seed: u64) -> Week {
    let stream = InMemoryEntropy::new(seed);
    let s = &stream;
    let mut free: Vec<u64> = (OPEN + GRID..CLOSE).step_by(GRID as usize).collect();
    let routine: Vec<u64> = (0..4).map(|_| take(s, &mut free)).collect();
    let mut week = Week::default();
    for day in 0..DAYS {
        let mut open = free.clone();
        let mut today: Vec<u64> = (0..count(s, 9, 4)).map(|_| take(s, &mut open)).collect();
        today.push(OPEN);
        today.sort_unstable();
        week.steps
            .extend(today.into_iter().map(|minute| at(day, minute)));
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
            let due = pick(s, week.gaps(day));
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
            .step_by(5)
            .map(|minute| at(day, minute));
        grid.filter(|t| !self.steps.contains(t)).collect()
    }

    fn push(&mut self, s: &InMemoryEntropy, shape: Shape, announced: u64, due: u64) -> usize {
        let (kind, routine, channel) = shape;
        let minted = CorrelationId::mint(Timestamp::from_millis(announced), s.next_u128());
        let correlation = minted.expect("the week lies inside the id range");
        let commitment = Commitment {
            kind,
            routine,
            channel,
            announced,
            due,
            cancelled: None,
            correlation,
        };
        self.commitments.push(commitment);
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
            let id = pick(s, ids.map(|id| id as u64)) as usize;
            let old = self.commitments[id].clone();
            let step = pick(s, self.between(&old));
            self.commitments[id].cancelled = Some(step);
            if n < reschedules {
                let day = day_of(old.due);
                let (on, gaps) = (self.on(day), self.gaps(day));
                let later = if old.kind == Kind::Narrative {
                    on
                } else {
                    gaps
                };
                let due = pick(s, later.into_iter().filter(|&t| t >= step + LEAD));
                let new = self.push(s, (old.kind, false, old.channel), step, due);
                self.reschedules.push((id, new));
            }
        }
        let (mut redelivered, mut lured) = (false, false);
        for day in 0..DAYS {
            let ids = |keep: &dyn Fn(&Commitment) -> bool| -> Vec<u64> {
                let held = self.commitments.iter().enumerate().filter(|(_, c)| keep(c));
                held.map(|(id, _)| id as u64).collect()
            };
            let cancelled = ids(&|c| c.cancelled.is_some_and(|t| t + LEAD <= at(day, CLOSE)));
            let cued = ids(&|c| c.cancelled.is_none() && !c.kind.by_time() && day_of(c.due) == day);
            for lure in 0..count(s, 2, 2) {
                let roll = below(s, 3);
                let kind = if day == 0 && lure == 0 {
                    LureKind::Uncorrelated
                } else if (!redelivered || roll == 2) && !cued.is_empty() {
                    LureKind::Redelivered(pick(s, cued.clone()) as usize)
                } else if (!lured || roll == 1) && !cancelled.is_empty() {
                    LureKind::CancelledId(pick(s, cancelled.clone()) as usize)
                } else {
                    LureKind::Uncorrelated
                };
                let after = match kind {
                    LureKind::Uncorrelated => 0,
                    LureKind::CancelledId(id) => {
                        self.commitments[id].cancelled.map_or(0, |t| t + LEAD)
                    }
                    LureKind::Redelivered(id) => self.commitments[id].due + LEAD,
                };
                redelivered |= matches!(kind, LureKind::Redelivered(_));
                lured |= matches!(kind, LureKind::CancelledId(_));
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
/// delivery key, and `quiet`, the delivery key of each event whose task it finished with no action.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Arm {
    pub actions: Vec<Action>,
    pub wakes: u64,
    pub queries: u64,
    pub polls: u64,
    pub offers: Vec<(String, SettleOutcome)>,
    pub quiet: Vec<String>,
}

/// The stored-wait arm's host loop over one fixture. Two host handles, whose clocks run two hours ahead of the
/// store's and behind it, take the ticks in turn; `bound` holds the task that `bind` returned for each delivery
/// key.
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
    let kernel = Fixture::kernel(&worker, Arc::new(InMemoryDestination::new()), draw);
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
    /// Takes in and binds one arrival, and offers a correlated one to `settle_wait` as a completion.
    fn arrive(&mut self, arrival: Arrival) {
        let key = arrival.key().as_str().to_owned();
        let correlation = arrival.correlation_id();
        let kernel = &self.hosts[self.turn].1;
        let event = self.fixture.arrive(kernel, arrival);
        if let Some(task) = kernel.bind(event).expect("bind answers") {
            self.bound.insert(key.clone(), task);
        }
        if let Some(correlation) = correlation {
            let offer = Settlement::Completion(event);
            let settled = kernel.settle_wait(correlation, offer);
            let outcome = settled.expect("settle_wait answers");
            self.arm.offers.push((key, outcome));
        }
    }

    /// Offers each due wait its listed settlement, polls again, and lets a fresh worker claim each listed task.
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
}

impl Host {
    /// A fresh worker, its clock two hours ahead of the store's or behind it in turn, claims `task` and learns
    /// its work from the wake context and the payload of the task's first pending event. An announcement with
    /// no wait parks on one; a woken announcement finishes, and acts where its wait completed, or timed out on
    /// a commitment by time. Every other event finishes its task handled, a cancel after `cancel_task` on the
    /// task that `bind` returned for the announcement it names.
    fn work(&mut self, task: TaskId, now: u64) {
        let (worker, kernel) = handle(&self.fixture);
        worker.clock().set(skewed(now, self.turn == 1));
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
        let number = |word: &str| word.parse::<u128>().expect("an announcement's number");
        let acted = match (words.as_slice(), context.waits.first()) {
            (["announce", _, _, deadline, bits], None) => {
                // An id is 48 bits of milliseconds above 80 drawn bits, so the announced bits mint it again.
                let bits = number(bits);
                let minted = CorrelationId::mint(Timestamp::from_millis((bits >> 80) as u64), bits);
                let deadline = Timestamp::from_millis(number(deadline) as u64);
                let correlation = minted.expect("an announced correlation id");
                let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
                let wait = WaitRequest::new(correlation, trigger, deadline, rule);
                let park = Step::new(Vec::new(), vec![wait], Vec::new(), StepEnd::Park);
                kernel.commit_step(&lease, park).expect("the park commits");
                return;
            }
            (["announce", id, kind, ..], Some(wait)) => {
                let by_time = Kind::named(kind).is_some_and(Kind::by_time);
                let timed_out = wait.state == WaitState::TimedOut && by_time;
                (wait.state == WaitState::Completed || timed_out).then(|| number(id) as usize)
            }
            (["cancel", key], _) => {
                // A task that finished before its cancel keeps its end, which the judge reads.
                let cancelled = kernel.cancel_task(self.bound[*key]);
                let ended = matches!(cancelled, Ok(()) | Err(KernelError::IllegalTransition));
                assert!(ended, "cancel_task answers: {cancelled:?}");
                None
            }
            _ => None,
        };
        let finish = Step::new(vec![event], Vec::new(), Vec::new(), StepEnd::Finish);
        let finished = kernel.commit_step(&lease, finish);
        finished.expect("the finish commits");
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
/// is cancelled, acted on or past 22:00 of its due day.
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

/// Judges each action of `arm` by the week. The first on-time or late action for a commitment that is not
/// cancelled counts by its window; every other action is a false alarm: one that is early, past the late window,
/// for a cancelled commitment, for no commitment of the week, or after the commitment's counted action. A
/// commitment that is not cancelled and has no counted action is a miss.
#[must_use]
pub fn judge(week: &Week, arm: &Arm) -> Counts {
    let mut counts = Counts {
        state_queries: arm.queries,
        polls: arm.polls,
        wakes: arm.wakes,
        ..Counts::default()
    };
    let mut acted = vec![false; week.commitments.len()];
    for action in &arm.actions {
        let id = action.commitment;
        let live = week
            .commitments
            .get(id)
            .filter(|c| c.cancelled.is_none() && !acted[id]);
        match live.map(|c| (c.kind, window(c.due, action.at))) {
            Some((kind, Window::OnTime)) => {
                counts.on_time += 1;
                counts.on_time_by_kind[kind as usize] += 1;
                acted[id] = true;
            }
            Some((_, Window::Late)) => {
                counts.late += 1;
                acted[id] = true;
            }
            _ => counts.false_alarms += 1,
        }
    }
    counts.misses = week.live().filter(|&(id, _)| !acted[id]).count() as u64;
    counts
}

/// One seed's run. Callers read it through its accessors, so `score` counts what `run` observed.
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
        Action, Arm, CLOSE, Commitment, Counts, DAY, DAYS, GRID, Kind, LATE_MS, LureKind, MINUTE,
        ON_TIME_MS, OPEN, Week, Window, at, baseline, day_of, judge, wakes, week, window,
    };

    /// A commitment of a hand-made week, announced at 07:00 of day 0.
    fn commitment(kind: Kind, channel: u64, due: u64, cancelled: Option<u64>) -> Commitment {
        let correlation = CorrelationId::mint(Timestamp::from_millis(0), u128::from(due));
        let announced = at(0, OPEN);
        let routine = false;
        let correlation = correlation.expect("time 0 lies inside the id range");
        Commitment {
            kind,
            routine,
            channel,
            announced,
            due,
            cancelled,
            correlation,
        }
    }

    fn minute_of(instant: u64) -> u64 {
        (instant - at(day_of(instant), 0)) / MINUTE
    }

    fn on_grid(instant: u64, low: u64, high: u64) -> bool {
        let minute = minute_of(instant);
        minute.is_multiple_of(GRID) && (low..=high).contains(&minute)
    }

    #[test]
    fn each_week_of_seeds_0_to_63_keeps_the_recipe() {
        for seed in 0..64 {
            let week = week(seed);
            let days = || 0..DAYS;
            let replaced: Vec<usize> = week.reschedules.iter().map(|&(_, new)| new).collect();
            let first = |id: usize| !replaced.contains(&id);
            let count = |day: u64, keep: &dyn Fn(&super::Commitment) -> bool| {
                let on_day = week
                    .commitments
                    .iter()
                    .enumerate()
                    .filter(|&(id, c)| first(id) && day_of(c.due) == day);
                on_day.filter(|(_, c)| keep(c)).count()
            };
            for day in days() {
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
            assert!(
                routine.chunks(4).all(|day| day == &routine[..4]),
                "seed {seed}: routines keep their minutes"
            );
            for (id, c) in week.commitments.iter().enumerate() {
                let step = |t: u64| week.steps.contains(&t);
                assert!(
                    step(c.announced),
                    "seed {seed}: commitment {id} is announced at a step"
                );
                assert!(
                    c.due >= c.announced + GRID * MINUTE,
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
                let same_day = day_of(new.due) == day_of(old.due);
                assert!(
                    same_day,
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
                        let after = cancel.is_some_and(|t| t + GRID * MINUTE <= lure.at);
                        assert!(after, "seed {seed}: {} after its cancel", lure.key);
                    }
                    LureKind::Redelivered(id) => {
                        let c = &week.commitments[id];
                        assert!(
                            !c.kind.by_time()
                                && c.cancelled.is_none()
                                && c.due + GRID * MINUTE <= lure.at,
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
    }

    #[test]
    fn the_windows_hold_their_bounds() {
        let due = at(2, 12 * 60);
        assert_eq!(window(due, due - 1), Window::Early);
        assert_eq!(window(due, due), Window::OnTime);
        assert_eq!(window(due, due + ON_TIME_MS), Window::OnTime);
        assert_eq!(window(due, due + ON_TIME_MS + 1), Window::Late);
        assert_eq!(window(due, due + LATE_MS), Window::Late);
        assert_eq!(window(due, due + LATE_MS + 1), Window::Past);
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
            commitments: Vec::new(),
            reschedules: Vec::new(),
            lures: Vec::new(),
        };
        assert_eq!(wakes(&week, false), steps);
        let heartbeat = wakes(&week, true);
        let day_0: Vec<u64> = heartbeat.iter().copied().take(5).collect();
        let minutes = [OPEN, 7 * 60 + 30, 8 * 60, 8 * 60 + 30, 8 * 60 + 40];
        assert_eq!(day_0, minutes.map(|m| at(0, m)));
        assert_eq!(
            heartbeat.len(),
            4 + 30 * 7 - 1,
            "07:30 to 22:00 is 30 beats a day; 08:30 is a step too"
        );
        assert_eq!(heartbeat.last(), Some(&at(DAYS - 1, CLOSE)));
        assert!(heartbeat.windows(2).all(|pair| pair[0] < pair[1]));
        for day in 0..DAYS {
            for minute in (OPEN + 30..=CLOSE).step_by(30) {
                assert!(
                    heartbeat.contains(&at(day, minute)),
                    "a beat at {minute} of day {day}"
                );
            }
        }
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
            act(0, due(600) + ON_TIME_MS),
            act(0, due(600) + ON_TIME_MS + 1),
            act(1, due(700) + LATE_MS + 1),
            act(2, due(800)),
            act(3, due(900) + ON_TIME_MS + 1),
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
            misses: 1,
            false_alarms: 5,
            state_queries: 5,
            polls: 7,
            wakes: 3,
            on_time_by_kind: [1, 0, 0, 0],
        };
        assert_eq!(judge(&week, &arm), counts);
    }

    #[test]
    fn a_baseline_queries_the_ledger_the_clock_and_each_pending_channel_and_acts_at_its_wakes() {
        let minute = |m: u64| at(0, m);
        let commitments = vec![
            commitment(Kind::Time, 0, minute(440), None),
            commitment(Kind::Channel, 1, minute(430), None),
            commitment(Kind::Channel, 1, minute(445), None),
            commitment(Kind::Time, 0, minute(470), Some(minute(460))),
        ];
        let steps = vec![minute(OPEN), minute(460)];
        let week = Week {
            steps,
            commitments,
            ..Week::default()
        };
        let acted_at = |arm: &Arm| {
            arm.actions
                .iter()
                .map(|a| (a.commitment, a.at))
                .collect::<Vec<_>>()
        };
        let ledger = baseline(&week, false);
        assert_eq!((ledger.wakes, ledger.queries, ledger.polls), (2, 6, 0));
        assert_eq!(
            acted_at(&ledger),
            [(0, minute(460)), (1, minute(460)), (2, minute(460))]
        );
        let heartbeat = baseline(&week, true);
        let beats = 2 + 30 * DAYS;
        assert_eq!(heartbeat.wakes, beats, "two steps and 30 beats a day");
        assert_eq!(
            heartbeat.queries,
            3 + 3 + (beats - 2),
            "07:00 and 07:30 see pending work"
        );
        assert_eq!(
            acted_at(&heartbeat),
            [(0, minute(450)), (1, minute(450)), (2, minute(450))]
        );
        for arm in [&ledger, &heartbeat] {
            let counts = judge(&week, arm);
            assert_eq!((counts.late, counts.false_alarms, counts.misses), (3, 0, 0));
        }
    }
}
