//! The fault plan of a run as a pure value: the cohort, the fault rate, the clock instants and the aimed episodes.
//!
//! At each port call of a live slot the engine passes a `CallContext` to `FaultPlan::at_call` and applies the
//! `Answer` in its fixed order: the clock move, the nested step, the grant. At the top frame, between two steps
//! of the loop, it applies `FaultPlan::between_steps`, and at each fill the slot's clock takes
//! `FaultPlan::fill_offset`. The plan reads no store: each value it reads stands in its context, and each of its
//! decisions stands in a `Choice` that the engine writes to the trace.

use std::collections::BTreeSet;

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::{FencingToken, TaskId, Timestamp};
use tod_core::verbs::Lease;

use crate::ports::{Call, Grant, Method, Outcome, SlotId, Verb};
use crate::report::Word;
use crate::seed::{below, cohort, episode_digit};

/// At most this many crashes land in a run, an episode's crash among them.
pub const MAX_CRASHES: u32 = 3;
/// At most this many role steps stand on the stack; an order for a nested step at this depth changes nothing.
pub const MAX_DEPTH: usize = 3;
/// The run's fault rate is one chance in one of these denominators, drawn once at the plan's build.
pub const RATE_DENOMINATORS: [u64; 3] = [64, 16, 4];
/// A skewed slot clock stands this many milliseconds ahead of or behind the store's, less than the lease term.
pub const SKEW_NEAR_MS: i64 = 10_000;
/// A skewed slot clock stands this many milliseconds ahead of or behind the store's, more than the lease term.
pub const SKEW_FAR_MS: i64 = 45_000;
/// The largest distance of a slot's clock from the store's. The engine starts the store clock above it, so a
/// slot clock behind the store's reads a valid time.
pub const MAX_CLOCK_OFFSET_MS: u64 = SKEW_FAR_MS.unsigned_abs();
/// A drawn crash's slot is refilled after 1 to this many steps of the loop.
pub const REFILL_STEPS: u64 = 8;
/// The slot that episode 1 crashed is refilled after this many steps of the loop.
pub const EPISODE_REFILL_STEPS: u64 = 4;

// The trace kinds of the plan's choices, inside the range `0x0100` to `0x01ff`.
pub const KIND_COHORT: u16 = 0x0100;
pub const KIND_RATE: u16 = 0x0101;
pub const KIND_EPISODE: u16 = 0x0102;
pub const KIND_CLOCK: u16 = 0x0110;
pub const KIND_ORDER: u16 = 0x0111;
pub const KIND_GRANT: u16 = 0x0112;
pub const KIND_FIRED: u16 = 0x0113;
pub const KIND_MOVE: u16 = 0x0114;
pub const KIND_OFFSET: u16 = 0x0120;
pub const KIND_REFILL_DELAY: u16 = 0x0121;
pub const KIND_REFILL: u16 = 0x0122;
pub const KIND_STEP_CLOCK: u16 = 0x0123;
pub const KIND_STOP: u16 = 0x0124;

/// The status of a port call's draw, in bits 48 to 63 of its choice's value; bits 0 to 47 hold the draw.
/// `QUIET`: no fault drawn, its word is not enabled, or the call is one of episode 2's claim or one of the
/// holder's calls after the firing call up to the next step of the loop.
pub const QUIET: u64 = 0;
/// The drawn fault is part of the answer.
pub const ANSWERED: u64 = 1;
/// The drawn fault cannot land here and is a decision that changed nothing.
pub const UNCHANGED: u64 = 2;
/// An episode took the call's answer.
pub const EPISODE: u64 = 3;

const ALL_WORDS: [Word; 5] = [
    Word::Crash,
    Word::Duplicate,
    Word::Reorder,
    Word::Delay,
    Word::Skew,
];

/// The enabled words of each cohort, `seed % 8`. Cohort 0 is the baseline with none.
pub const COHORTS: [&[Word]; 8] = [
    &[],
    &[Word::Crash, Word::Reorder],
    &[Word::Duplicate, Word::Delay],
    &[Word::Reorder, Word::Delay, Word::Skew],
    &[Word::Crash, Word::Duplicate, Word::Skew],
    &[Word::Crash, Word::Delay, Word::Skew],
    &[Word::Duplicate, Word::Reorder, Word::Skew],
    &ALL_WORDS,
];

/// The clock draw's forms: one millisecond before, onto and past a listed time.
const CLOCK_FORMS: u64 = 3;

/// The grant draw's forms in order, each with its word.
const GRANT_FORMS: [(Grant, Word); 3] = [
    (Grant::FailBefore, Word::Delay),
    (Grant::ApplyAndFail, Word::Duplicate),
    (Grant::Crash, Word::Crash),
];

/// The fill offset draw's forms in order, in milliseconds.
const OFFSETS: [i64; 5] = [0, -SKEW_NEAR_MS, SKEW_NEAR_MS, -SKEW_FAR_MS, SKEW_FAR_MS];

/// The fenced verb at whose commit episode 2 fires: episode digits 2, 3 and 4 in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FencedVerb {
    RegisterWait,
    RequestEffect,
    /// The commit that moves the operation from `Intended`.
    Dispatch,
}

impl FencedVerb {
    const fn holds(self, verb: Option<&Verb>) -> bool {
        matches!(
            (self, verb),
            (Self::RegisterWait, Some(Verb::RegisterWait(_)))
                | (Self::RequestEffect, Some(Verb::RequestEffect(_)))
                | (Self::Dispatch, Some(Verb::Dispatch(_)))
        )
    }
}

/// The four aimed episodes. Each fires once, at the first occurrence of its trigger, in every cohort but 0, and
/// reads no stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Episode {
    /// Episode 1: a crash before `deliver` inside `dispatch`, on a task the workload plan does not cancel.
    CrashBeforeDeliver,
    /// Episode 2: at the commit of a fenced verb whose fence still holds, the store clock goes one millisecond
    /// past the holder's stored expiry and the other slot claims the task before the commit proceeds.
    StaleHolder(FencedVerb),
    /// Episode 3: a crash of a task's first holder after its claim applied; once the other slots idle, a refill
    /// and the store clock one millisecond past the stored expiry.
    HolderCrash,
    /// Episode 4: a lost answer on the first `deliver` inside `dispatch` of a task the workload plan cancels.
    LostAnswer,
}

impl Episode {
    /// Digit 1 the first episode; 2 to 4 the second, at `register_wait`, `request_effect` and the mark of
    /// `dispatch`; 5 the third; 6 the fourth; 0 and 7 none.
    #[must_use]
    pub const fn of_digit(digit: u8) -> Option<Self> {
        match digit {
            1 => Some(Self::CrashBeforeDeliver),
            2 => Some(Self::StaleHolder(FencedVerb::RegisterWait)),
            3 => Some(Self::StaleHolder(FencedVerb::RequestEffect)),
            4 => Some(Self::StaleHolder(FencedVerb::Dispatch)),
            5 => Some(Self::HolderCrash),
            6 => Some(Self::LostAnswer),
            _ => None,
        }
    }

    /// The episode's number, 1 to 4, as a profile lists it.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::CrashBeforeDeliver => 1,
            Self::StaleHolder(_) => 2,
            Self::HolderCrash => 3,
            Self::LostAnswer => 4,
        }
    }

    const fn crashes(self) -> bool {
        matches!(self, Self::CrashBeforeDeliver | Self::HolderCrash)
    }
}

/// What a case asks of its fault plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// The numbers, 1 to 4, of the episodes the case runs.
    pub episodes: &'static [u8],
    /// Whether a grant draw may crash a slot. An episode's crash stands outside this switch.
    pub drawn_crashes: bool,
    /// Enables all five words whatever the cohort; cohort 0 still runs no episode.
    pub all_words: bool,
}

/// The lease of the verb in flight, with the stored values of its task as the engine read them before the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holder<'a> {
    pub lease: &'a Lease,
    /// The stored fencing token of the lease's task, or `None` where no task row stands.
    pub stored_token: Option<FencingToken>,
    /// The stored expiry of the lease's task.
    pub stored_expiry: Timestamp,
    /// The stored task is `Cancelled`.
    pub cancelled: bool,
    /// No worker held the task before this lease's claim.
    pub first_holder: bool,
}

impl Holder<'_> {
    /// The store still holds the lease's token for its task, and the task is not cancelled.
    #[must_use]
    pub const fn fence_holds(&self) -> bool {
        self.lease.token.passes(self.stored_token) && !self.cancelled
    }
}

/// What the plan reads at one port call of a live slot, as plain values the engine supplies.
#[derive(Debug, Clone, Copy)]
pub struct CallContext<'a> {
    pub slot: SlotId,
    pub call: &'a Call,
    /// The verb in flight of the calling slot.
    pub verb: Option<&'a Verb>,
    pub holder: Option<Holder<'a>>,
    /// The workload plan cancels the task of the verb in flight.
    pub cancel_planned: bool,
    /// The call is a commit of `dispatch` that moves its operation from `Intended`.
    pub from_intended: bool,
    /// The slots with a frame on the stack, outermost first; the calling slot's is the last.
    pub stack: &'a [SlotId],
    /// The store clock's reading.
    pub now: Timestamp,
    /// Every stored lease expiry, wait deadline and staleness bound.
    pub instants: &'a [Timestamp],
}

/// A nested step that the engine runs inside the call, before the call proceeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// The slot's next role step.
    Step(SlotId),
    /// Episode 2: the slot's `claim` of the task, with no drawn fault and no nesting. The engine runs it as a frame
    /// of that slot on the stack, so each of the claim's calls passes a stack that ends with the claimer.
    Claim(SlotId, TaskId),
}

/// The plan's answer at one port call, which the engine applies in field order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    /// Moves the store clock to this time, which is later than the reading.
    pub clock: Option<Timestamp>,
    pub order: Option<Order>,
    /// A grant that `Method::allows` admits for the call's method.
    pub grant: Grant,
}

impl Answer {
    pub const PLAIN: Self = Self {
        clock: None,
        order: None,
        grant: Grant::Proceed,
    };
}

/// An act at the top frame, between two steps of the loop, which the engine applies in list order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Between {
    /// Fills the crashed slot again.
    Refill(SlotId),
    /// Moves the store clock to this time, which is later than the reading.
    Clock(Timestamp),
}

/// One decision of the plan, for the trace: the slot it belongs to, or `None` for a decision of the whole run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub kind: u16,
    pub slot: Option<SlotId>,
    pub value: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Live,
    /// The steps of the loop left until the refill; `None` while episode 3 holds the slot.
    Dead(Option<u64>),
}

const fn packed(status: u64, payload: u64) -> u64 {
    (status << 48) | (payload & 0xffff_ffff_ffff)
}

fn index(value: u64) -> usize {
    usize::try_from(value).expect("a draw below a small bound fits in usize")
}

fn slot_id(index: usize) -> SlotId {
    SlotId(u16::try_from(index).expect("a plan holds at most u16::MAX slots"))
}

fn width(len: usize) -> u64 {
    u64::try_from(len).expect("a length fits in u64")
}

/// The fault plan of one run. The engine keeps it behind its lock and asks it at every port call of a live slot,
/// between the loop's steps and at every fill.
#[derive(Debug)]
pub struct FaultPlan {
    episode: Option<Episode>,
    fired: bool,
    enabled: BTreeSet<Word>,
    landed: BTreeSet<Word>,
    rate: u64,
    drawn_crashes: bool,
    crashes: u32,
    slots: Vec<Life>,
    /// Per slot: a commit under an apply-and-fail grant waits for its outcome.
    pending: Vec<bool>,
    /// Episode 2's claimer while its claim stands on the stack.
    quiet: Option<SlotId>,
    /// Episode 2's holder from its firing call to the next `between_steps`; `at_call` answers it plainly.
    shielded: Option<SlotId>,
    /// Episode 3's crashed holder with the stored expiry of its task.
    held: Option<(SlotId, Timestamp)>,
    stopped: bool,
    fault: InMemoryEntropy,
    clock: InMemoryEntropy,
    choices: Vec<Choice>,
}

impl FaultPlan {
    /// Reads the cohort and the episode digit from the raw seed and draws the rate from `fault`. The episode is
    /// the digit's where the cohort is not 0 and the profile lists it.
    ///
    /// # Panics
    ///
    /// Where `slots` is 0 or the profile lists an episode outside 1 to 4.
    #[must_use]
    pub fn new(
        seed: u64,
        slots: u16,
        profile: &Profile,
        fault: InMemoryEntropy,
        clock: InMemoryEntropy,
    ) -> Self {
        assert!(slots > 0, "a fault plan takes one slot at least");
        let listed = profile.episodes.iter().all(|n| (1..=4).contains(n));
        assert!(listed, "a profile lists episodes 1 to 4 alone");
        let cohort = cohort(seed);
        let words = if profile.all_words {
            &ALL_WORDS[..]
        } else {
            COHORTS[usize::from(cohort)]
        };
        let episode = Episode::of_digit(episode_digit(seed))
            .filter(|episode| cohort != 0 && profile.episodes.contains(&episode.number()));
        let rate = RATE_DENOMINATORS[index(below(&fault, width(RATE_DENOMINATORS.len())))];
        let mut plan = Self {
            episode,
            fired: false,
            enabled: words.iter().copied().collect(),
            landed: BTreeSet::new(),
            rate,
            drawn_crashes: profile.drawn_crashes,
            crashes: 0,
            slots: vec![Life::Live; usize::from(slots)],
            pending: vec![false; usize::from(slots)],
            quiet: None,
            shielded: None,
            held: None,
            stopped: false,
            fault,
            clock,
            choices: Vec::new(),
        };
        let selected = episode.map_or(0, |_| episode_digit(seed));
        plan.record(KIND_COHORT, None, u64::from(cohort));
        plan.record(KIND_RATE, None, rate);
        plan.record(KIND_EPISODE, None, u64::from(selected));
        plan
    }

    /// The episode this run aims at, if any.
    #[must_use]
    pub const fn episode(&self) -> Option<Episode> {
        self.episode
    }

    #[must_use]
    pub const fn fired(&self) -> bool {
        self.fired
    }

    /// The enabled words, in the fault table's order.
    #[must_use]
    pub const fn enabled(&self) -> &BTreeSet<Word> {
        &self.enabled
    }

    /// The words whose fault changed an event, in the fault table's order.
    #[must_use]
    pub const fn landed(&self) -> &BTreeSet<Word> {
        &self.landed
    }

    /// Records a word whose fault, or whose role action, changed an event: the engine passes each word a role
    /// step reports, and `Word::Reorder` for an ordered nested step, `Order::Step` or `Order::Claim`, that
    /// changed one.
    pub fn land(&mut self, word: Word) {
        self.landed.insert(word);
    }

    /// The crashes granted so far, an episode's among them.
    #[must_use]
    pub const fn crashes(&self) -> u32 {
        self.crashes
    }

    /// Whether the plan crashed the slot and has not yet refilled it.
    #[must_use]
    pub fn is_dead(&self, slot: SlotId) -> bool {
        matches!(self.slots.get(usize::from(slot.0)), Some(Life::Dead(_)))
    }

    /// The choices since the last call, oldest first.
    pub fn take_choices(&mut self) -> Vec<Choice> {
        std::mem::take(&mut self.choices)
    }

    /// The answer at one port call of a live slot. Every call makes three draws, each also where it cannot land
    /// and all before any applies: the clock move on `clock`, then the order for a nested step and the grant on
    /// `fault`. An episode whose trigger the call meets takes the answer in their place. A drawn crash then draws
    /// its refill delay on `fault`. A clock move in the answer adds a `KIND_MOVE` choice with its target. After
    /// `stop`, every answer is plain and draws nothing.
    ///
    /// # Panics
    ///
    /// Where the calling slot is outside the plan or dead, or the stack does not end with it.
    pub fn at_call(&mut self, ctx: &CallContext<'_>) -> Answer {
        let live = self.slots.get(usize::from(ctx.slot.0)) == Some(&Life::Live);
        assert!(
            live && ctx.stack.last() == Some(&ctx.slot),
            "a live slot of the plan calls from the top of its stack"
        );
        if self.stopped {
            return Answer::PLAIN;
        }
        if self
            .quiet
            .is_some_and(|claimer| !ctx.stack.contains(&claimer))
        {
            self.quiet = None;
        }
        let aimed = self.aimed(ctx);
        let clock_draw = below(&self.clock, self.bound(CLOCK_FORMS));
        let order_draw = below(&self.fault, self.bound(self.count()));
        let grant_draw = below(&self.fault, self.bound(width(GRANT_FORMS.len())));
        let slot = Some(ctx.slot);
        let calm = [self.quiet, self.shielded].contains(&slot);
        if aimed.is_some() || calm {
            let status = if aimed.is_some() { EPISODE } else { QUIET };
            self.record(KIND_CLOCK, slot, packed(status, clock_draw));
            self.record(KIND_ORDER, slot, packed(status, order_draw));
            self.record(KIND_GRANT, slot, packed(status, grant_draw));
            let answer = aimed.unwrap_or(Answer::PLAIN);
            self.moved(slot, answer.clock);
            return answer;
        }
        let (clock, clock_value) = self.drawn_clock(ctx, clock_draw);
        let (order, order_value) = self.drawn_order(ctx, order_draw);
        let (grant, grant_value) = self.drawn_grant(ctx, grant_draw);
        self.record(KIND_CLOCK, slot, clock_value);
        self.record(KIND_ORDER, slot, order_value);
        self.record(KIND_GRANT, slot, grant_value);
        self.moved(slot, clock);
        match grant {
            Grant::Crash => {
                let steps = below(&self.fault, REFILL_STEPS).saturating_add(1);
                self.kill(ctx.slot, Some(steps));
            }
            Grant::FailBefore => self.land(Word::Delay),
            Grant::ApplyAndFail if ctx.call.method == Method::Commit => {
                self.pending[usize::from(ctx.slot.0)] = true;
            }
            Grant::ApplyAndFail => self.land(Word::Duplicate),
            Grant::Proceed => {}
        }
        Answer {
            clock,
            order,
            grant,
        }
    }

    /// The outcome the slot's call reached at its adapter. A commit under an apply-and-fail grant changed an
    /// event where it applied; one the store refused changed nothing.
    pub fn outcome(&mut self, slot: SlotId, outcome: &Outcome) {
        let waiting = self
            .pending
            .get_mut(usize::from(slot.0))
            .map(std::mem::take);
        if waiting == Some(true) && *outcome == Outcome::Done {
            self.land(Word::Duplicate);
        }
    }

    /// The refills and clock moves due before the loop's next step, given which slots have nothing enabled
    /// (index `n` for slot `n`; a missing entry reads as not idle, and a slot this call refills reads the entry
    /// the engine passed). The engine calls it once between two steps of the loop, and each call counts one step
    /// of every drawn refill delay: a delay of `n` refills the slot at the `n`-th call. Timed refills come first,
    /// in slot order. Episode 3 then refills its slot and moves the store clock one millisecond past the stored
    /// expiry, once every other live slot idles.
    pub fn between_steps(&mut self, now: Timestamp, idle: &[bool]) -> Vec<Between> {
        let mut acts = Vec::new();
        self.quiet = None;
        self.shielded = None;
        if self.stopped {
            return acts;
        }
        for at in 0..self.slots.len() {
            match self.slots[at] {
                Life::Dead(Some(0 | 1)) => acts.push(Between::Refill(self.refill(at))),
                Life::Dead(Some(steps)) => {
                    self.slots[at] = Life::Dead(Some(steps.saturating_sub(1)))
                }
                _ => {}
            }
        }
        if let Some((slot, expiry)) = self.held {
            let mut others = (0..self.slots.len()).filter(|&at| at != usize::from(slot.0));
            if others.all(|at| self.slots[at] != Life::Live || idle.get(at) == Some(&true)) {
                self.held = None;
                acts.push(Between::Refill(self.refill(usize::from(slot.0))));
                if let Some(past) = later(expiry, 1, now) {
                    self.record(KIND_STEP_CLOCK, Some(slot), past.as_millis());
                    self.land(Word::Delay);
                    acts.push(Between::Clock(past));
                }
            }
        }
        acts
    }

    /// The clock offset in milliseconds of a slot at its fill, one draw on `clock`; with `skew` enabled a draw
    /// among 0, `SKEW_NEAR_MS` and `SKEW_FAR_MS` behind or ahead. The slot's clock reads the store clock plus the
    /// offset, so a negative offset stands behind it. After `stop` it is 0 and draws nothing.
    pub fn fill_offset(&mut self, slot: SlotId) -> i64 {
        if self.stopped {
            return 0;
        }
        let draw = below(&self.clock, width(OFFSETS.len()));
        let offset = if self.enabled.contains(&Word::Skew) {
            OFFSETS[index(draw)]
        } else {
            0
        };
        self.record(KIND_OFFSET, Some(slot), offset.cast_unsigned());
        if offset != 0 {
            self.land(Word::Skew);
        }
        offset
    }

    /// Ends the fault phase: no later answer holds a fault, and every crashed slot is refilled, in slot order.
    pub fn stop(&mut self) -> Vec<SlotId> {
        self.stopped = true;
        self.quiet = None;
        self.shielded = None;
        self.held = None;
        self.record(KIND_STOP, None, 0);
        let mut refills = Vec::new();
        for at in 0..self.slots.len() {
            if self.slots[at] != Life::Live {
                refills.push(self.refill(at));
            }
        }
        refills
    }

    /// The episode's answer where this call is the first occurrence of its trigger.
    fn aimed(&mut self, ctx: &CallContext<'_>) -> Option<Answer> {
        let episode = self.episode.filter(|_| !self.fired)?;
        let method = ctx.call.method;
        let dispatch = matches!(ctx.verb, Some(Verb::Dispatch(_)));
        let mut answer = Answer::PLAIN;
        match episode {
            Episode::CrashBeforeDeliver => {
                let met = method == Method::Deliver && dispatch && !ctx.cancel_planned;
                if !met || !self.may_aim_crash() {
                    return None;
                }
                self.kill(ctx.slot, Some(EPISODE_REFILL_STEPS));
                answer.grant = Grant::Crash;
            }
            Episode::StaleHolder(verb) => {
                let holder = ctx.holder.filter(Holder::fence_holds)?;
                let other = self.other(ctx.slot)?;
                let met = method == Method::Commit
                    && verb.holds(ctx.verb)
                    && (verb != FencedVerb::Dispatch || ctx.from_intended);
                if !met || !self.may_nest(ctx, other) {
                    return None;
                }
                self.quiet = Some(other);
                self.shielded = Some(ctx.slot);
                answer.clock = later(holder.stored_expiry, 1, ctx.now);
                answer.order = Some(Order::Claim(other, holder.lease.task));
            }
            Episode::HolderCrash => {
                let holder = ctx.holder.filter(|h| h.first_holder && h.fence_holds())?;
                let claiming = matches!(ctx.verb, Some(Verb::Claim(_)));
                let expired = later(holder.stored_expiry, 1, ctx.now).is_none();
                if claiming || expired || !self.may_aim_crash() {
                    return None;
                }
                self.kill(ctx.slot, None);
                self.held = Some((ctx.slot, holder.stored_expiry));
                answer.grant = Grant::Crash;
            }
            Episode::LostAnswer => {
                if method != Method::Deliver || !dispatch || !ctx.cancel_planned {
                    return None;
                }
                self.land(Word::Duplicate);
                answer.grant = Grant::ApplyAndFail;
            }
        }
        self.fired = true;
        self.record(KIND_FIRED, Some(ctx.slot), u64::from(episode.number()));
        Some(answer)
    }

    /// The clock move and its choice's value: one millisecond before, onto or past the earliest listed time after
    /// the reading; a listed time at or behind the reading is skipped. A target at or behind the reading, or past
    /// the stored expiry that episode 3 holds, changes nothing.
    fn drawn_clock(&self, ctx: &CallContext<'_>, draw: u64) -> (Option<Timestamp>, u64) {
        if draw >= CLOCK_FORMS || !self.enabled.contains(&Word::Delay) {
            return (None, packed(QUIET, draw));
        }
        let nearest = ctx.instants.iter().filter(|at| **at > ctx.now).min();
        let target = nearest.and_then(|at| {
            let millis = at.as_millis().checked_sub(1)?.checked_add(draw)?;
            later(Timestamp::from_millis(millis), 0, ctx.now)
        });
        let held = self.held.map(|(_, expiry)| expiry);
        let target = target.filter(|at| held.is_none_or(|expiry| *at <= expiry));
        let status = if target.is_some() {
            ANSWERED
        } else {
            UNCHANGED
        };
        (target, packed(status, draw))
    }

    /// Another slot's next role step. An order that `may_nest` refuses changes nothing.
    fn drawn_order(&self, ctx: &CallContext<'_>, draw: u64) -> (Option<Order>, u64) {
        if draw >= self.count() || !self.enabled.contains(&Word::Reorder) {
            return (None, packed(QUIET, draw));
        }
        let target = slot_id(index(draw));
        if self.may_nest(ctx, target) {
            (Some(Order::Step(target)), packed(ANSWERED, draw))
        } else {
            (None, packed(UNCHANGED, draw))
        }
    }

    /// A fault grant of an enabled word that `Method::allows` admits; a drawn crash also needs `may_draw_crash`.
    fn drawn_grant(&self, ctx: &CallContext<'_>, draw: u64) -> (Grant, u64) {
        let quiet = (Grant::Proceed, packed(QUIET, draw));
        let Some(&(grant, word)) = GRANT_FORMS.get(index(draw)) else {
            return quiet;
        };
        if !self.enabled.contains(&word) {
            return quiet;
        }
        let crash_ok = grant != Grant::Crash || self.may_draw_crash();
        if ctx.call.method.allows(grant) && crash_ok {
            (grant, packed(ANSWERED, draw))
        } else {
            (Grant::Proceed, packed(UNCHANGED, draw))
        }
    }

    /// A drawn crash keeps one crash of the budget and a second live slot for an episode whose crash is still to
    /// come, and leaves one slot alive.
    fn may_draw_crash(&self) -> bool {
        let reserved = !self.fired && self.episode.is_some_and(Episode::crashes);
        self.drawn_crashes
            && self.crashes.saturating_add(u32::from(reserved)) < MAX_CRASHES
            && self.live() > 1 + usize::from(reserved)
    }

    fn may_aim_crash(&self) -> bool {
        self.crashes < MAX_CRASHES && self.live() > 1
    }

    /// A nested frame of `target` fits: fewer than `MAX_DEPTH` frames stand, and `target` is live and off the
    /// stack, so it is not the caller.
    fn may_nest(&self, ctx: &CallContext<'_>, target: SlotId) -> bool {
        ctx.stack.len() < MAX_DEPTH && !ctx.stack.contains(&target) && !self.is_dead(target)
    }

    /// Marks the slot dead before any nested step of the call runs, so the next crash counts it.
    fn kill(&mut self, slot: SlotId, refill_in: Option<u64>) {
        self.crashes = self.crashes.saturating_add(1);
        self.slots[usize::from(slot.0)] = Life::Dead(refill_in);
        self.land(Word::Crash);
        if let Some(steps) = refill_in {
            self.record(KIND_REFILL_DELAY, Some(slot), steps);
        }
    }

    /// Marks the slot live and records its refill.
    fn refill(&mut self, at: usize) -> SlotId {
        let slot = slot_id(at);
        self.slots[at] = Life::Live;
        self.record(KIND_REFILL, Some(slot), 0);
        slot
    }

    /// Records the full target of an answer's clock move and lands `delay`.
    fn moved(&mut self, slot: Option<SlotId>, clock: Option<Timestamp>) {
        if let Some(target) = clock {
            self.record(KIND_MOVE, slot, target.as_millis());
            self.land(Word::Delay);
        }
    }

    /// A draw's bound: `forms` times the rate's denominator.
    fn bound(&self, forms: u64) -> u64 {
        self.rate
            .checked_mul(forms)
            .expect("a draw's bound fits in u64")
    }

    fn count(&self) -> u64 {
        width(self.slots.len())
    }

    fn live(&self) -> usize {
        self.slots
            .iter()
            .filter(|life| **life == Life::Live)
            .count()
    }

    /// Episode 2's other slot: the lowest slot number that is not the caller's.
    fn other(&self, slot: SlotId) -> Option<SlotId> {
        (0..self.slots.len())
            .map(slot_id)
            .find(|other| *other != slot)
    }

    fn record(&mut self, kind: u16, slot: Option<SlotId>, value: u64) {
        self.choices.push(Choice { kind, slot, value });
    }
}

/// `base` plus `add` milliseconds, where that is later than `now`.
fn later(base: Timestamp, add: u64, now: Timestamp) -> Option<Timestamp> {
    let millis = base.as_millis().checked_add(add)?;
    (millis > now.as_millis()).then(|| Timestamp::from_millis(millis))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use tod_core::records::{
        CompartmentId, CorrelationId, DestinationId, EffectKind, FencingToken, OperationId,
        ScopeId, Serves, SourceId, TaskId, Timestamp,
    };
    use tod_core::verbs::{LEASE_TERM_MS, Lease};

    use super::{
        ANSWERED, Answer, Between, COHORTS, CallContext, Choice, EPISODE, Episode, FaultPlan,
        FencedVerb, Holder, KIND_CLOCK, KIND_FIRED, KIND_GRANT, KIND_MOVE, KIND_ORDER, KIND_REFILL,
        KIND_STEP_CLOCK, MAX_CLOCK_OFFSET_MS, MAX_CRASHES, Order, Profile, QUIET, SKEW_FAR_MS,
        SKEW_NEAR_MS, UNCHANGED, index, packed,
    };
    use crate::ports::{Call, Grant, Keys, Method, Outcome, SlotId, Verb};
    use crate::report::Word;
    use crate::seed::Streams;
    use crate::seed::below;

    const NOW: u64 = 100_000;
    const EXPIRY: u64 = 130_000;
    /// `STORED` exceeds `EXPIRY`, so a clock move from the stored expiry differs from one from the lease's.
    const STORED: u64 = 140_000;

    const METHODS: [Method; 14] = [
        Method::Now,
        Method::Get,
        Method::Scan,
        Method::EventByDelivery,
        Method::PendingSummary,
        Method::PendingByCorrelation,
        Method::OpenWaitsOfTask,
        Method::Commit,
        Method::BlobPut,
        Method::BlobGet,
        Method::Read,
        Method::Ack,
        Method::Deliver,
        Method::Lookup,
    ];

    const EPISODES: Profile = Profile {
        episodes: &[1, 2, 3, 4],
        drawn_crashes: false,
        all_words: false,
    };

    const NONE: Profile = Profile {
        episodes: &[],
        drawn_crashes: false,
        all_words: false,
    };

    fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    fn seed(cohort: u8, digit: u8, lap: u64) -> u64 {
        u64::from(cohort) + 8 * u64::from(digit) + 64 * lap
    }

    fn plan(seed: u64, slots: u16, profile: &Profile) -> FaultPlan {
        let streams = Streams::new("sim::i6::faults", seed, slots);
        FaultPlan::new(seed, slots, profile, streams.fault, streams.clock)
    }

    fn task() -> TaskId {
        TaskId::mint(at(1), 2).expect("a time inside the id range")
    }

    fn operation() -> OperationId {
        let scope = ScopeId::mint(at(1), 1).expect("a time inside the id range");
        let kind = EffectKind::new("comment").expect("a valid effect kind");
        let to = DestinationId::new("tracker").expect("a valid destination id");
        OperationId::derive(CompartmentId::of(scope), task(), Serves::Goal, &kind, &to)
    }

    fn dispatch() -> Verb {
        Verb::Dispatch(operation())
    }

    fn register() -> Verb {
        Verb::RegisterWait(CorrelationId::mint(at(1), 9).expect("a time inside the id range"))
    }

    fn request() -> Verb {
        Verb::RequestEffect(DestinationId::new("tracker").expect("a valid destination id"))
    }

    fn commit_step() -> Verb {
        Verb::CommitStep {
            handled: Vec::new(),
            waits: Vec::new(),
            destinations: Vec::new(),
        }
    }

    fn intake() -> Verb {
        Verb::Intake(SourceId::new("ci").expect("a valid source id"))
    }

    fn token(value: u64) -> FencingToken {
        FencingToken::new(value).expect("every u64 is a token")
    }

    /// The values of one port call, from which a test borrows a `CallContext`.
    struct Site {
        slot: SlotId,
        call: Call,
        verb: Option<Verb>,
        lease: Option<Lease>,
        stored_token: Option<FencingToken>,
        cancelled: bool,
        first_holder: bool,
        cancel_planned: bool,
        from_intended: bool,
        stack: Vec<SlotId>,
        now: Timestamp,
        instants: Vec<Timestamp>,
        stored_expiry: Timestamp,
    }

    impl Site {
        fn new(slot: u16, method: Method, verb: Option<Verb>) -> Self {
            Self {
                slot: SlotId(slot),
                call: Call {
                    method,
                    keys: Keys::None,
                },
                verb,
                lease: None,
                stored_token: None,
                cancelled: false,
                first_holder: false,
                cancel_planned: false,
                from_intended: false,
                stack: vec![SlotId(slot)],
                now: at(NOW),
                instants: Vec::new(),
                stored_expiry: at(EXPIRY),
            }
        }

        /// The verb in flight holds a lease of token 1 that expires at `EXPIRY`; the store holds `stored`.
        fn leased(mut self, stored: u64) -> Self {
            self.lease = Some(Lease::new(task(), token(1), at(EXPIRY)));
            self.stored_token = Some(token(stored));
            self
        }

        fn ctx(&self) -> CallContext<'_> {
            let holder = self.lease.as_ref().map(|lease| Holder {
                lease,
                stored_token: self.stored_token,
                stored_expiry: self.stored_expiry,
                cancelled: self.cancelled,
                first_holder: self.first_holder,
            });
            CallContext {
                slot: self.slot,
                call: &self.call,
                verb: self.verb.as_ref(),
                holder,
                cancel_planned: self.cancel_planned,
                from_intended: self.from_intended,
                stack: &self.stack,
                now: self.now,
                instants: &self.instants,
            }
        }
    }

    fn fired(choices: &[Choice]) -> bool {
        choices.iter().any(|choice| choice.kind == KIND_FIRED)
    }

    /// Asks at each site in turn and says whether an episode fired at the last one alone.
    fn fires_last(plan: &mut FaultPlan, sites: &[Site]) -> Option<Answer> {
        let (last, before) = sites.split_last().expect("one site at least");
        for site in before {
            let _ = plan.at_call(&site.ctx());
            assert!(!fired(&plan.take_choices()), "an episode fired early");
        }
        let answer = plan.at_call(&last.ctx());
        fired(&plan.take_choices()).then_some(answer)
    }

    fn status(choice: &Choice) -> u64 {
        choice.value >> 48
    }

    fn draw_choices(choices: &[Choice]) -> Vec<Choice> {
        let kinds = [KIND_CLOCK, KIND_ORDER, KIND_GRANT];
        choices
            .iter()
            .copied()
            .filter(|choice| kinds.contains(&choice.kind))
            .collect()
    }

    #[test]
    fn each_word_stands_in_three_cohorts_and_one_cohort_holds_delay_and_skew() {
        assert!(COHORTS[0].is_empty(), "cohort 0 is the baseline");
        let words = [
            Word::Crash,
            Word::Duplicate,
            Word::Reorder,
            Word::Delay,
            Word::Skew,
        ];
        for word in words {
            let count = COHORTS.iter().filter(|set| set.contains(&word)).count();
            assert!(count >= 3, "{word:?} stands in {count} cohorts");
        }
        let both = COHORTS
            .iter()
            .filter(|set| set.contains(&Word::Delay) && set.contains(&Word::Skew))
            .count();
        assert!(both >= 1);
        for (cohort, set) in COHORTS.iter().enumerate().skip(1) {
            assert!(!set.is_empty(), "cohort {cohort} enables a word");
            let sorted: Vec<Word> = set
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            assert_eq!(
                *set,
                &sorted[..],
                "cohort {cohort} lists its words in the table's order"
            );
            let built = plan(seed(u8::try_from(cohort).unwrap(), 0, 3), 2, &NONE);
            assert_eq!(built.enabled().iter().copied().collect::<Vec<_>>(), sorted);
        }
        let every = Profile {
            all_words: true,
            ..NONE
        };
        assert_eq!(plan(seed(0, 0, 0), 2, &every).enabled().len(), 5);
    }

    #[test]
    fn the_digit_maps_to_episodes_as_decision_5_writes_it() {
        let table = [
            (0, None),
            (1, Some(Episode::CrashBeforeDeliver)),
            (2, Some(Episode::StaleHolder(FencedVerb::RegisterWait))),
            (3, Some(Episode::StaleHolder(FencedVerb::RequestEffect))),
            (4, Some(Episode::StaleHolder(FencedVerb::Dispatch))),
            (5, Some(Episode::HolderCrash)),
            (6, Some(Episode::LostAnswer)),
            (7, None),
        ];
        for (digit, episode) in table {
            assert_eq!(Episode::of_digit(digit), episode, "digit {digit}");
            for cohort in 0..8 {
                let built = plan(seed(cohort, digit, 1), 2, &EPISODES);
                let expected = episode.filter(|_| cohort != 0);
                assert_eq!(built.episode(), expected, "cohort {cohort}, digit {digit}");
            }
        }
        let only_two = Profile {
            episodes: &[2],
            ..EPISODES
        };
        assert_eq!(plan(seed(3, 1, 0), 2, &only_two).episode(), None);
        assert_eq!(
            plan(seed(3, 3, 0), 2, &only_two).episode(),
            Some(Episode::StaleHolder(FencedVerb::RequestEffect))
        );
        assert_eq!(Episode::LostAnswer.number(), 4);
    }

    #[test]
    fn cohort_0_grants_proceed_for_1000_calls_and_orders_nothing() {
        for lap in 0..4 {
            for digit in 0..8 {
                let mut built = plan(seed(0, digit, lap), 3, &EPISODES);
                assert_eq!(built.fill_offset(SlotId(1)), 0);
                for call in 0..1000 {
                    let method = METHODS[call % METHODS.len()];
                    let verb = if call % 2 == 0 {
                        dispatch()
                    } else {
                        register()
                    };
                    let mut site =
                        Site::new(u16::try_from(call % 3).unwrap(), method, Some(verb)).leased(1);
                    site.instants = vec![at(NOW + 5), at(EXPIRY)];
                    site.cancel_planned = call % 4 < 2;
                    site.from_intended = true;
                    assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN, "call {call}");
                }
                assert!(built.between_steps(at(NOW), &[true; 3]).is_empty());
                assert!(built.landed().is_empty());
                assert!(!built.fired());
            }
        }
    }

    /// The decoys of each episode digit, which meet its method under another verb or miss one of its conditions,
    /// then its trigger.
    fn sites(digit: u8) -> Vec<Site> {
        let reconcile = || Some(Verb::Reconcile(operation()));
        let fenced = [register(), request(), dispatch()];
        match digit {
            1 | 6 => {
                let cancelled = digit == 1;
                let mut other_verb = Site::new(0, Method::Deliver, reconcile());
                other_verb.cancel_planned = !cancelled;
                let mut wrong_task = Site::new(0, Method::Deliver, Some(dispatch()));
                wrong_task.cancel_planned = cancelled;
                let mut commit = Site::new(0, Method::Commit, Some(dispatch()));
                commit.cancel_planned = !cancelled;
                let mut trigger = Site::new(0, Method::Deliver, Some(dispatch()));
                trigger.cancel_planned = !cancelled;
                vec![other_verb, wrong_task, commit, trigger]
            }
            2..=4 => {
                let verb = fenced[usize::from(digit - 2)].clone();
                let site = |method, verb: &Verb| {
                    let mut site = Site::new(0, method, Some(verb.clone())).leased(1);
                    site.from_intended = true;
                    site.instants = vec![at(EXPIRY)];
                    site.stored_expiry = at(STORED);
                    site
                };
                let mut decoys: Vec<Site> = fenced
                    .iter()
                    .filter(|other| **other != verb)
                    .map(|other| site(Method::Commit, other))
                    .collect();
                decoys.push(site(Method::Commit, &commit_step()));
                decoys.push(site(Method::Get, &verb));
                decoys.push(site(Method::Commit, &verb).leased(2));
                let mut cancelled = site(Method::Commit, &verb);
                cancelled.cancelled = true;
                let mut stacked = site(Method::Commit, &verb);
                stacked.stack = vec![SlotId(1), SlotId(0)];
                decoys.extend([cancelled, stacked]);
                if digit == 4 {
                    let mut unmarked = site(Method::Commit, &verb);
                    unmarked.from_intended = false;
                    decoys.push(unmarked);
                }
                decoys.push(site(Method::Commit, &verb));
                decoys
            }
            5 => {
                let site = |method, verb: Verb, first| {
                    let mut site = Site::new(0, method, Some(verb)).leased(1);
                    site.first_holder = first;
                    site.stored_expiry = at(STORED);
                    site
                };
                vec![
                    site(Method::Commit, Verb::Claim(task()), true),
                    site(Method::Commit, commit_step(), false),
                    site(Method::Commit, commit_step(), true).leased(2),
                    site(Method::Get, commit_step(), true),
                ]
            }
            _ => Vec::new(),
        }
    }

    fn expected(digit: u8) -> Answer {
        let grant = match digit {
            1 | 5 => Grant::Crash,
            6 => Grant::ApplyAndFail,
            _ => Grant::Proceed,
        };
        let stale = (2..=4).contains(&digit);
        Answer {
            clock: stale.then(|| at(STORED + 1)),
            order: stale.then(|| Order::Claim(SlotId(1), task())),
            grant,
        }
    }

    #[test]
    fn each_episode_fires_once_at_its_trigger_in_cohorts_1_to_7_and_never_in_cohort_0() {
        for digit in 1..=6 {
            for cohort in 0..8 {
                for lap in 0..3 {
                    let mut built = plan(seed(cohort, digit, lap), 3, &EPISODES);
                    let answer = fires_last(&mut built, &sites(digit));
                    let place = format!("digit {digit}, cohort {cohort}, lap {lap}");
                    if cohort == 0 {
                        assert_eq!(answer, None, "{place}");
                        assert!(!built.fired(), "{place}");
                        continue;
                    }
                    assert_eq!(answer, Some(expected(digit)), "{place}");
                    assert!(built.fired(), "{place}");
                    let words: &[Word] = match digit {
                        1 | 5 => &[Word::Crash],
                        2..=4 => &[Word::Delay],
                        _ => &[Word::Duplicate],
                    };
                    for word in words {
                        assert!(built.landed().contains(word), "{place}: {word:?}");
                    }
                    let reorder = COHORTS[usize::from(cohort)].contains(&Word::Reorder);
                    if (2..=4).contains(&digit) && !reorder {
                        assert!(!built.landed().contains(&Word::Reorder), "{place}");
                    }
                    let mut again = sites(digit).pop().expect("a trigger");
                    let live = if matches!(digit, 1 | 5) { 2 } else { 0 };
                    again.slot = SlotId(live);
                    again.stack = vec![SlotId(live)];
                    let _ = built.between_steps(at(NOW), &[false; 3]);
                    let _ = built.at_call(&again.ctx());
                    assert!(!fired(&built.take_choices()), "{place}: a second firing");
                }
            }
        }
    }

    #[test]
    fn episode_2_waits_for_a_live_other_slot_and_its_claim_takes_no_drawn_fault() {
        let profile = Profile {
            all_words: true,
            ..EPISODES
        };
        for lap in 0..8 {
            let mut built = plan(seed(7, 2, lap), 2, &profile);
            let mut trigger = Site::new(0, Method::Commit, Some(register())).leased(1);
            trigger.instants = vec![at(EXPIRY)];
            trigger.stack = vec![SlotId(1), SlotId(0)];
            assert_eq!(fires_last(&mut built, &[trigger]), None, "lap {lap}");
            let mut trigger = Site::new(0, Method::Commit, Some(register())).leased(1);
            trigger.now = at(EXPIRY + 5);
            let delayed = built.landed().contains(&Word::Delay);
            let answer = fires_last(&mut built, &[trigger]).expect("the episode fires");
            assert_eq!(
                answer.clock, None,
                "the clock already stands past the expiry"
            );
            assert_eq!(answer.order, Some(Order::Claim(SlotId(1), task())));
            assert!(
                !built.landed().contains(&Word::Reorder),
                "the engine lands reorder once the claim changed an event"
            );
            let delay = built.landed().contains(&Word::Delay);
            assert_eq!(delay, delayed, "lap {lap}: a move that did not land");
            for method in [Method::Get, Method::Commit, Method::Now] {
                let mut claim = Site::new(1, method, Some(Verb::Claim(task())));
                claim.stack = vec![SlotId(0), SlotId(1)];
                claim.instants = vec![at(EXPIRY + 10)];
                assert_eq!(built.at_call(&claim.ctx()), Answer::PLAIN);
                let choices = draw_choices(&built.take_choices());
                assert_eq!(choices.len(), 3, "the claim's call still draws");
                assert!(choices.iter().all(|choice| status(choice) == QUIET));
            }
            built.land(Word::Reorder);
            assert!(built.landed().contains(&Word::Reorder));
            for method in [Method::Get, Method::Now, Method::Commit] {
                let mut retry = Site::new(0, method, Some(register())).leased(2);
                retry.instants = vec![at(EXPIRY + 10)];
                assert_eq!(
                    built.at_call(&retry.ctx()),
                    Answer::PLAIN,
                    "the holder's retry"
                );
                let choices = draw_choices(&built.take_choices());
                assert_eq!(choices.len(), 3, "the holder's retry still draws");
                assert!(choices.iter().all(|choice| status(choice) == QUIET));
            }
            let back = (0..2000).any(|_| {
                let mut nested = Site::new(1, Method::Commit, Some(intake()));
                nested.stack = vec![SlotId(0), SlotId(1)];
                let _ = built.at_call(&nested.ctx());
                let choices = draw_choices(&built.take_choices());
                choices.iter().any(|choice| status(choice) != QUIET)
            });
            assert!(
                back,
                "lap {lap}: the claim's window ends at the outer frame"
            );
            let _ = built.between_steps(at(EXPIRY + 10), &[false, false]);
            for caller in [0, 1] {
                let drawn = (0..2000).any(|_| {
                    let site = Site::new(caller, Method::Commit, Some(intake()));
                    let _ = built.at_call(&site.ctx());
                    let choices = draw_choices(&built.take_choices());
                    choices.iter().any(|choice| status(choice) != QUIET)
                });
                assert!(drawn, "lap {lap}: slot {caller} draws faults again");
            }
        }
    }

    #[test]
    fn episode_3_orders_its_crash_the_refill_and_the_clock_move_in_that_order() {
        for cohort in 1..8 {
            let mut built = plan(seed(cohort, 5, 2), 3, &EPISODES);
            let mut holder = Site::new(2, Method::Get, Some(commit_step())).leased(1);
            holder.first_holder = true;
            holder.stored_expiry = at(STORED);
            let answer = fires_last(&mut built, &[holder]).expect("the episode fires");
            assert_eq!(answer.grant, Grant::Crash);
            assert!(built.is_dead(SlotId(2)));
            let mut survivor = Site::new(0, Method::Get, Some(intake()));
            survivor.instants = vec![at(STORED)];
            let delay = built.enabled().contains(&Word::Delay);
            let held = [Some(STORED - 1), Some(STORED), None];
            for (draw, expected) in (0..3).zip(held).filter(|_| delay) {
                let (target, value) = built.drawn_clock(&survivor.ctx(), draw);
                assert_eq!(target.map(Timestamp::as_millis), expected, "draw {draw}");
                let blocked = if expected.is_none() {
                    UNCHANGED
                } else {
                    ANSWERED
                };
                assert_eq!(value >> 48, blocked, "cohort {cohort}, draw {draw}");
            }
            for _ in 0..12 {
                assert!(
                    built
                        .between_steps(at(NOW), &[true, false, false])
                        .is_empty()
                );
            }
            let acts = built.between_steps(at(NOW), &[true, true, false]);
            let expected = [Between::Refill(SlotId(2)), Between::Clock(at(STORED + 1))];
            assert_eq!(acts, expected, "cohort {cohort}");
            assert!(!built.is_dead(SlotId(2)));
            assert_eq!(built.crashes(), 1);
            let kinds: Vec<u16> = built
                .take_choices()
                .iter()
                .map(|choice| choice.kind)
                .filter(|kind| [KIND_REFILL, KIND_STEP_CLOCK].contains(kind))
                .collect();
            assert_eq!(kinds, [KIND_REFILL, KIND_STEP_CLOCK]);
            let words = [Word::Crash, Word::Delay];
            assert!(words.iter().all(|word| built.landed().contains(word)));
            assert!(built.between_steps(at(NOW), &[true; 3]).is_empty());
            let (target, _) = built.drawn_clock(&survivor.ctx(), 2);
            let after = delay.then(|| at(STORED + 1));
            assert_eq!(target, after, "the refill ends the hold");
        }
    }

    #[test]
    fn episode_3_waits_on_an_expired_lease_and_moves_no_clock_behind_the_reading() {
        let mut built = plan(seed(5, 5, 0), 3, &EPISODES);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(STORED);
        holder.now = at(STORED + 1);
        assert_eq!(fires_last(&mut built, &[holder]), None, "an expired lease");
        assert_eq!(built.crashes(), 0);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(STORED);
        holder.now = at(STORED);
        assert!(
            fires_last(&mut built, &[holder]).is_some(),
            "the lease is live"
        );
        built.kill(SlotId(2), Some(1));
        let _ = built.take_choices();
        let acts = built.between_steps(at(STORED + 1), &[false, true, true]);
        assert_eq!(
            acts,
            [Between::Refill(SlotId(2)), Between::Refill(SlotId(0))]
        );
        let kinds: Vec<u16> = built.take_choices().iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [KIND_REFILL, KIND_REFILL],
            "no clock move at the expiry"
        );
        let mut built = plan(seed(5, 5, 0), 3, &EPISODES);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(STORED);
        assert!(fires_last(&mut built, &[holder]).is_some());
        built.kill(SlotId(2), Some(1));
        let acts = built.between_steps(at(NOW), &[false, true, true]);
        let expected = [
            Between::Refill(SlotId(2)),
            Between::Refill(SlotId(0)),
            Between::Clock(at(STORED + 1)),
        ];
        assert_eq!(acts, expected, "timed refills come first, in slot order");
    }

    #[test]
    fn an_episode_reads_no_stream() {
        for digit in 1..=6 {
            let mut aimed = plan(seed(5, digit, 1), 2, &EPISODES);
            let mut plain = plan(seed(5, digit, 1), 2, &NONE);
            let mut calls = sites(digit);
            calls.extend(sites(digit).into_iter().map(|mut site| {
                site.slot = SlotId(1);
                site.stack = vec![SlotId(1)];
                site
            }));
            for site in &mut calls {
                site.instants.clear();
            }
            let mut statuses = BTreeSet::new();
            for site in &calls {
                let _ = aimed.at_call(&site.ctx());
                let _ = plain.at_call(&site.ctx());
                let pairs = draw_choices(&aimed.take_choices())
                    .into_iter()
                    .zip(draw_choices(&plain.take_choices()));
                for (left, right) in pairs {
                    statuses.insert(status(&left));
                    let low = |choice: Choice| choice.value & 0xffff_ffff_ffff;
                    let same = left.kind == right.kind && low(left) == low(right);
                    assert!(same, "digit {digit}: {left:?} beside {right:?}");
                }
            }
            assert!(statuses.contains(&EPISODE), "digit {digit}");
            assert_eq!(aimed.fill_offset(SlotId(0)), plain.fill_offset(SlotId(0)));
        }
    }

    /// Asks at `calls` port calls of live slots in turn, with a step of the loop after every fifth, and returns
    /// each answer with its method.
    fn drive(
        built: &mut FaultPlan,
        slots: u16,
        calls: usize,
        methods: &[Method],
    ) -> Vec<(Method, Answer)> {
        let mut answers = Vec::new();
        for call in 0..calls {
            let live: Vec<u16> = (0..slots).filter(|s| !built.is_dead(SlotId(*s))).collect();
            assert!(!live.is_empty(), "one slot always lives");
            let method = methods[call % methods.len()];
            let site = Site::new(live[call % live.len()], method, Some(intake()));
            answers.push((method, built.at_call(&site.ctx())));
            assert!(built.crashes() <= MAX_CRASHES, "a fourth crash");
            let reserved = !built.fired() && built.episode().is_some_and(Episode::crashes);
            if reserved && slots > 1 {
                let live = (0..slots).filter(|s| !built.is_dead(SlotId(*s))).count();
                assert!(live >= 2, "call {call}: the episode's second live slot");
            }
            if call % 5 == 4 {
                let _ = built.between_steps(at(NOW), &vec![false; usize::from(slots)]);
            }
        }
        answers
    }

    #[test]
    fn drawn_crashes_keep_what_an_episode_needs_and_never_a_fourth_or_the_last_live_slot() {
        let profile = Profile {
            episodes: &[1, 3],
            drawn_crashes: true,
            all_words: true,
        };
        let mut most = 0;
        for slots in 1..=3 {
            for digit in [0, 1, 5] {
                for lap in 0..12 {
                    let mut built = plan(seed(1 + (lap % 7) as u8, digit, lap), slots, &profile);
                    let waiting = built.episode().is_some();
                    for _ in 0..60 {
                        let answers = drive(&mut built, slots, 50, &METHODS);
                        let live = (0..slots).filter(|s| !built.is_dead(SlotId(*s))).count();
                        if waiting && slots > 1 {
                            assert!(built.crashes() < MAX_CRASHES, "the episode's crash is kept");
                            assert!(live >= 2, "the episode keeps a second live slot");
                        }
                        let granted = answers
                            .iter()
                            .filter(|(_, a)| a.grant == Grant::Crash)
                            .count();
                        assert!(slots > 1 || granted == 0, "the last live slot crashed");
                    }
                    most = most.max(built.crashes());
                    if waiting && slots > 1 {
                        let live = (0..slots).find(|s| !built.is_dead(SlotId(*s))).unwrap();
                        let mut site = if digit == 1 {
                            Site::new(live, Method::Deliver, Some(dispatch()))
                        } else {
                            Site::new(live, Method::Get, Some(commit_step())).leased(1)
                        };
                        site.first_holder = true;
                        site.stack = vec![SlotId(live)];
                        let answer = fires_last(&mut built, &[site]);
                        assert_eq!(answer.map(|a| a.grant), Some(Grant::Crash));
                        assert!(built.crashes() <= MAX_CRASHES);
                    }
                }
            }
        }
        assert_eq!(most, MAX_CRASHES, "the budget is reached");
    }

    #[test]
    fn a_profile_with_no_drawn_crash_grants_none() {
        let profile = Profile {
            all_words: true,
            ..NONE
        };
        for lap in 0..8 {
            let mut built = plan(seed(7, 0, lap), 3, &profile);
            let answers = drive(&mut built, 3, 2000, &METHODS);
            assert!(
                answers
                    .iter()
                    .all(|(_, answer)| answer.grant != Grant::Crash)
            );
            assert_eq!(built.crashes(), 0);
        }
    }

    #[test]
    fn a_drawn_crash_is_refilled_within_its_drawn_steps() {
        let profile = Profile {
            drawn_crashes: true,
            ..NONE
        };
        let mut refilled = 0;
        for lap in 0..40 {
            let mut built = plan(seed(1, 0, lap), 2, &profile);
            for call in 0..2000 {
                let site = Site::new(
                    u16::try_from(call % 2).unwrap(),
                    Method::Get,
                    Some(intake()),
                );
                if built.is_dead(site.slot) || built.at_call(&site.ctx()).grant != Grant::Crash {
                    continue;
                }
                let steps = (1..=super::REFILL_STEPS)
                    .find(|_| !built.between_steps(at(NOW), &[false, false]).is_empty());
                assert!(
                    steps.is_some(),
                    "lap {lap}: no refill within the drawn steps"
                );
                assert!(!built.is_dead(site.slot));
                refilled += 1;
            }
        }
        assert!(refilled > 10, "{refilled} refills");
    }

    #[test]
    fn a_clock_move_lands_before_onto_or_past_a_listed_time_and_never_behind_the_clock() {
        let profile = Profile {
            all_words: true,
            ..NONE
        };
        let mut targets = BTreeSet::new();
        for lap in 0..24 {
            let mut built = plan(seed(3, 0, lap), 2, &profile);
            for call in 0..600 {
                let mut site = Site::new(0, Method::Get, Some(intake()));
                site.instants = match call % 3 {
                    0 => vec![at(NOW + 900), at(NOW - 3), at(NOW + 40)],
                    1 => vec![at(NOW)],
                    _ => vec![at(NOW - 1)],
                };
                let Some(target) = built.at_call(&site.ctx()).clock else {
                    continue;
                };
                assert!(target > site.now, "a move behind or onto the reading");
                let allowed: &[u64] = match call % 3 {
                    0 => &[NOW + 39, NOW + 40, NOW + 41],
                    _ => &[],
                };
                assert!(
                    allowed.contains(&target.as_millis()),
                    "call {call}: {target:?}"
                );
                targets.insert(target.as_millis());
                assert!(built.landed().contains(&Word::Delay));
            }
        }
        let all = [NOW + 39, NOW + 40, NOW + 41];
        assert_eq!(targets, all.into_iter().collect(), "every form lands");
    }

    #[test]
    fn no_grant_leaves_the_table_over_10000_drawn_calls_of_every_method() {
        let profile = Profile {
            episodes: &[],
            drawn_crashes: true,
            all_words: true,
        };
        for method in METHODS {
            let mut built = plan(seed(7, 0, u64::from(method as u8)), 3, &profile);
            let mut grants = BTreeSet::new();
            for (_, answer) in drive(&mut built, 3, 10_000, &[method]) {
                assert!(
                    method.allows(answer.grant),
                    "{:?} on {method:?}",
                    answer.grant
                );
                grants.insert(answer.grant);
            }
            let faults: BTreeSet<Grant> = [Grant::FailBefore, Grant::ApplyAndFail]
                .into_iter()
                .filter(|grant| method.allows(*grant))
                .collect();
            assert!(faults.is_subset(&grants), "{method:?} drew {grants:?}");
        }
    }

    #[test]
    fn a_word_whose_fault_changed_nothing_is_absent_from_the_landed_list() {
        let profile = Profile {
            all_words: true,
            ..NONE
        };
        let mut built = plan(seed(7, 0, 5), 2, &profile);
        let mut statuses = BTreeSet::new();
        for _ in 0..3000 {
            let mut site = Site::new(0, Method::Lookup, Some(intake()));
            site.stack = vec![SlotId(1), SlotId(0)];
            site.instants = vec![at(NOW - 1)];
            assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN);
            statuses.extend(
                draw_choices(&built.take_choices())
                    .iter()
                    .map(|c| (c.kind, status(c))),
            );
        }
        for kind in [KIND_CLOCK, KIND_ORDER, KIND_GRANT] {
            assert!(statuses.contains(&(kind, UNCHANGED)), "kind {kind:#x}");
        }
        assert!(built.landed().is_empty(), "{:?}", built.landed());
        let (mut refused, mut applied) = (false, false);
        for _ in 0..20_000 {
            let site = Site::new(1, Method::Commit, Some(intake()));
            if built.at_call(&site.ctx()).grant != Grant::ApplyAndFail {
                continue;
            }
            if refused {
                built.outcome(SlotId(1), &Outcome::Done);
                applied = true;
                break;
            }
            built.outcome(
                SlotId(1),
                &Outcome::Refused(tod_core::ports::record_store::CommitError::Unavailable),
            );
            refused = true;
            assert!(
                !built.landed().contains(&Word::Duplicate),
                "a refused commit changed nothing"
            );
        }
        assert!(applied, "an apply-and-fail grant was drawn twice");
        assert!(built.landed().contains(&Word::Duplicate));
    }

    #[test]
    fn a_fill_offset_skews_a_slot_clock_by_less_and_by_more_than_the_lease_term() {
        let term = i64::try_from(LEASE_TERM_MS).unwrap();
        assert!(SKEW_NEAR_MS < term && term < SKEW_FAR_MS);
        assert_eq!(MAX_CLOCK_OFFSET_MS, SKEW_FAR_MS.unsigned_abs());
        let mut offsets = BTreeSet::new();
        for lap in 0..16 {
            let mut skewed = plan(seed(3, 0, lap), 2, &NONE);
            let mut aligned = plan(seed(2, 0, lap), 2, &NONE);
            let fills = if lap % 2 == 0 { 1 } else { 8 };
            let mut lap_offsets = BTreeSet::new();
            for fill in 0..fills {
                lap_offsets.insert(skewed.fill_offset(SlotId(fill % 2)));
                assert_eq!(aligned.fill_offset(SlotId(fill % 2)), 0);
            }
            let moved = lap_offsets.iter().any(|offset| *offset != 0);
            assert_eq!(skewed.landed().contains(&Word::Skew), moved, "lap {lap}");
            offsets.extend(lap_offsets);
            assert!(aligned.landed().is_empty());
            assert!(skewed.stop().is_empty());
            assert_eq!(skewed.fill_offset(SlotId(0)), 0);
        }
        let forms = [-SKEW_FAR_MS, -SKEW_NEAR_MS, 0, SKEW_NEAR_MS, SKEW_FAR_MS];
        assert_eq!(offsets, forms.into_iter().collect());
    }

    /// Crashes slot `victim` with drawn grants at calls of its own, and says whether one landed.
    fn crash_by_draw(built: &mut FaultPlan, victim: u16) -> bool {
        (0..20_000).any(|_| {
            let site = Site::new(victim, Method::Lookup, Some(intake()));
            built.at_call(&site.ctx()).grant == Grant::Crash
        })
    }

    #[test]
    fn an_episode_crash_spares_the_last_live_slot_and_the_budget_is_three() {
        assert_eq!(MAX_CRASHES, 3);
        for digit in [1, 5] {
            for lap in 0..4 {
                let mut built = plan(seed(5, digit, lap), 1, &EPISODES);
                let mut trigger = sites(digit).pop().expect("a trigger");
                trigger.first_holder = true;
                assert_eq!(fires_last(&mut built, &[trigger]), None, "digit {digit}");
                assert_eq!(built.crashes(), 0);
            }
        }
    }

    #[test]
    fn episode_2_waits_while_the_other_slot_is_dead() {
        let profile = Profile {
            episodes: &[2],
            drawn_crashes: true,
            all_words: true,
        };
        for lap in 0..6 {
            let mut built = plan(seed(7, 2, lap), 2, &profile);
            assert!(
                crash_by_draw(&mut built, 1),
                "lap {lap}: a drawn crash of slot 1"
            );
            let trigger = || Site::new(0, Method::Commit, Some(register())).leased(1);
            assert_eq!(fires_last(&mut built, &[trigger()]), None, "lap {lap}");
            while built.is_dead(SlotId(1)) {
                let _ = built.between_steps(at(NOW), &[false, false]);
            }
            let answer = fires_last(&mut built, &[trigger()]).expect("the episode fires");
            assert_eq!(answer.order, Some(Order::Claim(SlotId(1), task())));
        }
    }

    #[test]
    fn an_order_names_a_live_slot_off_the_stack_and_changes_nothing_elsewhere() {
        let profile = Profile {
            episodes: &[],
            drawn_crashes: false,
            all_words: true,
        };
        let mut ordered = BTreeSet::new();
        for lap in 0..8 {
            let mut built = plan(seed(7, 0, lap), 3, &profile);
            for _ in 0..2000 {
                let site = Site::new(0, Method::Lookup, Some(intake()));
                if let Some(order) = built.at_call(&site.ctx()).order {
                    assert!(matches!(order, Order::Step(SlotId(1 | 2))), "{order:?}");
                    if let Order::Step(slot) = order {
                        ordered.insert(slot);
                    }
                }
                let mut deep = Site::new(0, Method::Lookup, Some(intake()));
                deep.stack = vec![SlotId(1), SlotId(2), SlotId(0)];
                assert_eq!(
                    built.at_call(&deep.ctx()).order,
                    None,
                    "an order at the depth bound"
                );
            }
        }
        assert_eq!(ordered, [SlotId(1), SlotId(2)].into_iter().collect());
    }

    #[test]
    fn an_order_and_episode_2_refuse_the_depth_bound_and_a_dead_slot_alone() {
        let profile = Profile {
            all_words: true,
            ..NONE
        };
        let mut built = plan(seed(7, 0, 0), 4, &profile);
        let mut deep = Site::new(3, Method::Get, Some(intake()));
        deep.stack = vec![SlotId(1), SlotId(2), SlotId(3)];
        assert_eq!(
            built.drawn_order(&deep.ctx(), 0),
            (None, packed(UNCHANGED, 0))
        );
        deep.stack = vec![SlotId(2), SlotId(3)];
        let ordered = (Some(Order::Step(SlotId(0))), packed(ANSWERED, 0));
        assert_eq!(built.drawn_order(&deep.ctx(), 0), ordered);
        built.kill(SlotId(0), Some(5));
        assert!(built.is_dead(SlotId(0)) && !built.is_dead(SlotId(3)));
        assert_eq!(
            built.drawn_order(&deep.ctx(), 0),
            (None, packed(UNCHANGED, 0))
        );
        let only_two = Profile {
            episodes: &[2],
            ..EPISODES
        };
        let mut built = plan(seed(5, 2, 0), 4, &only_two);
        let mut trigger = Site::new(1, Method::Commit, Some(register())).leased(1);
        trigger.stack = vec![SlotId(2), SlotId(3), SlotId(1)];
        assert_eq!(
            fires_last(&mut built, &[trigger]),
            None,
            "at the depth bound"
        );
        let mut trigger = Site::new(1, Method::Commit, Some(register())).leased(1);
        trigger.stack = vec![SlotId(3), SlotId(1)];
        let answer = fires_last(&mut built, &[trigger]).expect("below the depth bound");
        assert_eq!(answer.order, Some(Order::Claim(SlotId(0), task())));
    }

    #[test]
    fn episode_2_from_slot_1_orders_the_claim_of_slot_0() {
        for cohort in 1..8 {
            let mut built = plan(seed(cohort, 3, 1), 2, &EPISODES);
            let mut trigger = Site::new(1, Method::Commit, Some(request())).leased(1);
            trigger.stored_expiry = at(STORED);
            let answer = fires_last(&mut built, &[trigger]).expect("the episode fires");
            assert_eq!(answer.order, Some(Order::Claim(SlotId(0), task())));
            assert_eq!(answer.clock, Some(at(STORED + 1)));
            assert_eq!(answer.grant, Grant::Proceed);
        }
    }

    #[test]
    #[should_panic(expected = "a live slot of the plan calls from the top of its stack")]
    fn a_call_from_a_dead_slot_panics() {
        let mut built = plan(seed(5, 5, 0), 2, &EPISODES);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        assert!(fires_last(&mut built, &[holder]).is_some());
        let _ = built.at_call(&Site::new(0, Method::Get, Some(intake())).ctx());
    }

    #[test]
    #[should_panic(expected = "a live slot of the plan calls from the top of its stack")]
    fn a_call_whose_stack_does_not_end_with_its_slot_panics() {
        let mut built = plan(seed(1, 0, 0), 2, &NONE);
        let mut claim = Site::new(1, Method::Get, Some(Verb::Claim(task())));
        claim.stack = vec![SlotId(0)];
        let _ = built.at_call(&claim.ctx());
    }

    #[test]
    fn a_clock_move_is_strictly_later_than_the_reading_and_fits_up_to_u64_max() {
        let profile = Profile {
            all_words: true,
            ..NONE
        };
        let built = plan(seed(7, 0, 0), 2, &profile);
        let mut site = Site::new(0, Method::Get, Some(intake()));
        site.instants = vec![at(NOW + 1)];
        let cases = [(0, None), (1, Some(NOW + 1)), (2, Some(NOW + 2))];
        for (draw, expected) in cases {
            let (target, value) = built.drawn_clock(&site.ctx(), draw);
            assert_eq!(target.map(Timestamp::as_millis), expected, "draw {draw}");
            let status = if expected.is_some() {
                ANSWERED
            } else {
                UNCHANGED
            };
            assert_eq!(value, packed(status, draw), "draw {draw}");
        }
        site.now = at(u64::MAX - 2);
        site.instants = vec![at(u64::MAX)];
        assert_eq!(built.drawn_clock(&site.ctx(), 1).0, Some(at(u64::MAX)));
        assert_eq!(
            built.drawn_clock(&site.ctx(), 2),
            (None, packed(UNCHANGED, 2))
        );
        site.instants = vec![at(u64::MAX - 1)];
        assert_eq!(built.drawn_clock(&site.ctx(), 2).0, Some(at(u64::MAX)));
        let mut built = plan(seed(5, 2, 0), 2, &EPISODES);
        let mut trigger = Site::new(0, Method::Commit, Some(register())).leased(1);
        trigger.stored_expiry = at(STORED);
        trigger.now = at(STORED + 1);
        let answer = fires_last(&mut built, &[trigger]).expect("the episode fires");
        assert_eq!(
            answer.clock, None,
            "the reading already stands past the expiry"
        );
        assert_eq!(answer.order, Some(Order::Claim(SlotId(1), task())));
    }

    #[test]
    fn a_clock_move_records_its_full_target() {
        let profile = Profile {
            all_words: true,
            ..NONE
        };
        let high = 1 << 48;
        for base in [0, high] {
            let mut built = plan(seed(7, 0, 1), 2, &profile);
            let mut site = Site::new(0, Method::Get, Some(intake()));
            site.now = at(base + NOW);
            site.instants = vec![at(base + NOW + 40)];
            let moved = (0..5000).find_map(|_| {
                let target = built.at_call(&site.ctx()).clock?;
                Some((target, built.take_choices()))
            });
            let (target, choices) = moved.expect("a clock move");
            let kinds: Vec<u16> = choices.iter().map(|c| c.kind).collect();
            assert_eq!(
                kinds[kinds.len() - 4..],
                [KIND_CLOCK, KIND_ORDER, KIND_GRANT, KIND_MOVE]
            );
            let recorded = choices.last().expect("a choice");
            assert_eq!(recorded.value, target.as_millis(), "base {base}");
            assert!(target.as_millis() >= base);
        }
        let mut values = Vec::new();
        for stored in [STORED, STORED + 7] {
            let mut built = plan(seed(5, 2, 0), 2, &EPISODES);
            let _ = built.take_choices();
            let mut trigger = Site::new(0, Method::Commit, Some(register())).leased(1);
            trigger.stored_expiry = at(stored);
            let _ = built.at_call(&trigger.ctx());
            let choices = built.take_choices();
            let recorded = choices
                .iter()
                .find(|c| c.kind == KIND_MOVE)
                .expect("a move");
            assert_eq!(recorded.value, stored + 1);
            values.push(choices);
        }
        assert_ne!(values[0], values[1], "the stored expiry reaches the trace");
    }

    #[test]
    fn a_partial_cohort_keeps_its_disabled_words_off() {
        let profile = Profile {
            drawn_crashes: true,
            ..NONE
        };
        let word_of = |grant| match grant {
            Grant::FailBefore => Some(Word::Delay),
            Grant::ApplyAndFail => Some(Word::Duplicate),
            Grant::Crash => Some(Word::Crash),
            _ => None,
        };
        for cohort in 1..8 {
            for lap in 0..4 {
                let mut built = plan(seed(cohort, 0, lap), 4, &profile);
                let enabled: BTreeSet<Word> =
                    COHORTS[usize::from(cohort)].iter().copied().collect();
                let mut seen = BTreeSet::new();
                for call in 0..6000 {
                    let live: Vec<u16> = (0..4).filter(|s| !built.is_dead(SlotId(*s))).collect();
                    let method = METHODS[call % METHODS.len()];
                    let mut site = Site::new(live[call % live.len()], method, Some(intake()));
                    site.instants = vec![at(NOW + 50)];
                    let answer = built.at_call(&site.ctx());
                    seen.extend(answer.clock.map(|_| Word::Delay));
                    seen.extend(answer.order.map(|_| Word::Reorder));
                    seen.extend(word_of(answer.grant));
                    if call % 5 == 4 {
                        let _ = built.between_steps(at(NOW), &[false; 4]);
                    }
                }
                let place = format!("cohort {cohort}, lap {lap}");
                assert!(seen.is_subset(&enabled), "{place}: {seen:?}");
                assert!(built.landed().is_subset(&enabled), "{place}");
                let drawable: BTreeSet<Word> = enabled
                    .iter()
                    .copied()
                    .filter(|w| *w != Word::Skew)
                    .collect();
                assert_eq!(seen, drawable, "{place}: every enabled word is drawn");
            }
        }
    }

    #[test]
    fn the_draws_of_a_call_follow_their_streams_and_bounds() {
        let mut rates = BTreeSet::new();
        for (cohort, profile) in [
            (0, NONE),
            (
                0,
                Profile {
                    all_words: true,
                    ..NONE
                },
            ),
            (2, NONE),
        ] {
            for lap in 0..12 {
                let seed = seed(cohort, 0, lap);
                let twin = Streams::new("sim::i6::faults", seed, 4);
                let mut built = plan_of(seed, 4, &profile);
                let rate = super::RATE_DENOMINATORS[index(below(&twin.fault, 3))];
                rates.insert(rate);
                let head: Vec<(u16, u64)> = built
                    .take_choices()
                    .iter()
                    .map(|c| (c.kind, c.value))
                    .collect();
                assert_eq!(head[1], (super::KIND_RATE, rate));
                for call in 0..200 {
                    let site = Site::new(
                        u16::try_from(call % 4).unwrap(),
                        Method::Get,
                        Some(intake()),
                    );
                    let _ = built.at_call(&site.ctx());
                    let expected = [
                        (KIND_CLOCK, below(&twin.clock, 3 * rate)),
                        (KIND_ORDER, below(&twin.fault, 4 * rate)),
                        (KIND_GRANT, below(&twin.fault, 3 * rate)),
                    ];
                    let found: Vec<(u16, u64)> = built
                        .take_choices()
                        .iter()
                        .map(|c| (c.kind, c.value & 0xffff_ffff_ffff))
                        .collect();
                    assert_eq!(found, expected, "seed {seed}, call {call}");
                }
            }
        }
        assert_eq!(rates.len(), 3, "every rate is drawn");
    }

    fn plan_of(seed: u64, slots: u16, profile: &Profile) -> FaultPlan {
        let streams = Streams::new("sim::i6::faults", seed, slots);
        FaultPlan::new(seed, slots, profile, streams.fault, streams.clock)
    }

    #[test]
    fn a_refill_comes_at_its_drawn_step_and_episode_1_at_its_fourth() {
        let profile = Profile {
            drawn_crashes: true,
            ..NONE
        };
        let mut delays = BTreeSet::new();
        for lap in 0..40 {
            let mut built = plan(seed(1, 0, lap), 2, &profile);
            for call in 0..2000 {
                let site = Site::new(
                    u16::try_from(call % 2).unwrap(),
                    Method::Get,
                    Some(intake()),
                );
                if built.is_dead(site.slot) {
                    continue;
                }
                let _ = built.take_choices();
                if built.at_call(&site.ctx()).grant != Grant::Crash {
                    continue;
                }
                let choices = built.take_choices();
                let delay = choices
                    .iter()
                    .find(|c| c.kind == super::KIND_REFILL_DELAY && c.slot == Some(site.slot))
                    .expect("a refill delay")
                    .value;
                delays.insert(delay);
                for step in 1..delay {
                    assert!(
                        built.between_steps(at(NOW), &[false, false]).is_empty(),
                        "step {step}"
                    );
                    assert!(built.is_dead(site.slot));
                }
                let acts = built.between_steps(at(NOW), &[false, false]);
                assert_eq!(acts, [Between::Refill(site.slot)], "lap {lap}");
                assert!(!built.is_dead(site.slot));
            }
        }
        assert!(delays.iter().any(|d| *d > 1), "{delays:?}");
        let mut built = plan(seed(5, 1, 0), 2, &EPISODES);
        let trigger = sites(1).pop().expect("a trigger");
        assert!(fires_last(&mut built, &[trigger]).is_some());
        for _ in 0..3 {
            assert!(built.between_steps(at(NOW), &[false, false]).is_empty());
            assert!(built.is_dead(SlotId(0)));
        }
        assert_eq!(
            built.between_steps(at(NOW), &[false, false]),
            [Between::Refill(SlotId(0))]
        );
    }

    #[test]
    fn stop_refills_every_dead_slot_and_later_answers_are_plain() {
        let profile = Profile {
            episodes: &[3],
            drawn_crashes: true,
            all_words: true,
        };
        for lap in 0..6 {
            let mut built = plan(seed(7, 5, lap), 3, &profile);
            let mut holder = Site::new(2, Method::Get, Some(commit_step())).leased(1);
            holder.first_holder = true;
            assert!(fires_last(&mut built, &[holder]).is_some(), "lap {lap}");
            assert!(
                crash_by_draw(&mut built, 0),
                "lap {lap}: a drawn crash of slot 0"
            );
            let _ = built.take_choices();
            assert_eq!(built.stop(), [SlotId(0), SlotId(2)]);
            assert!((0..3).all(|s| !built.is_dead(SlotId(s))));
            let kinds: Vec<(u16, Option<SlotId>)> = built
                .take_choices()
                .iter()
                .map(|c| (c.kind, c.slot))
                .collect();
            let expected = [
                (super::KIND_STOP, None),
                (KIND_REFILL, Some(SlotId(0))),
                (KIND_REFILL, Some(SlotId(2))),
            ];
            assert_eq!(kinds, expected);
            for call in 0..300 {
                let mut site = Site::new(
                    u16::try_from(call % 3).unwrap(),
                    METHODS[call % METHODS.len()],
                    Some(dispatch()),
                );
                site.instants = vec![at(NOW + 5)];
                assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN);
            }
            assert!(built.between_steps(at(STORED), &[true; 3]).is_empty());
            assert_eq!(built.fill_offset(SlotId(1)), 0);
            assert!(
                built.take_choices().is_empty(),
                "lap {lap}: a choice after stop"
            );
        }
    }

    #[test]
    fn a_duplicate_lands_on_its_own_slot_s_applied_commit_alone() {
        let mut built = plan(seed(2, 0, 3), 2, &NONE);
        built.outcome(SlotId(1), &Outcome::Done);
        assert!(!built.landed().contains(&Word::Duplicate), "no grant waits");
        let granted = (0..20_000).any(|_| {
            let site = Site::new(1, Method::Commit, Some(intake()));
            built.at_call(&site.ctx()).grant == Grant::ApplyAndFail
        });
        assert!(granted);
        built.outcome(SlotId(0), &Outcome::Done);
        assert!(
            !built.landed().contains(&Word::Duplicate),
            "another slot's outcome"
        );
        built.outcome(SlotId(1), &Outcome::Done);
        assert!(built.landed().contains(&Word::Duplicate));
        let mut built = plan(seed(2, 0, 4), 2, &NONE);
        let granted = (0..20_000).any(|_| {
            let site = Site::new(1, Method::Commit, Some(intake()));
            built.at_call(&site.ctx()).grant == Grant::ApplyAndFail
        });
        assert!(granted);
        let refused = tod_core::ports::record_store::CommitError::Unavailable;
        built.outcome(SlotId(1), &Outcome::Refused(refused));
        built.outcome(SlotId(1), &Outcome::Done);
        assert!(
            !built.landed().contains(&Word::Duplicate),
            "a refused commit"
        );
    }

    #[test]
    fn a_drawn_fail_before_lands_delay_and_apply_and_fail_on_deliver_lands_duplicate() {
        for lap in 0..4 {
            let mut built = plan(seed(2, 0, lap), 2, &NONE);
            let (mut delay, mut duplicate) = (false, false);
            for _ in 0..20_000 {
                let grant = built
                    .at_call(&Site::new(0, Method::Deliver, Some(intake())).ctx())
                    .grant;
                assert_eq!(
                    built.landed().contains(&Word::Delay),
                    delay || grant == Grant::FailBefore
                );
                delay |= grant == Grant::FailBefore;
                let lost = grant == Grant::ApplyAndFail;
                assert_eq!(built.landed().contains(&Word::Duplicate), duplicate || lost);
                duplicate |= lost;
            }
            assert!(delay && duplicate, "lap {lap}");
        }
    }

    #[test]
    fn a_nested_call_of_an_ordered_slot_never_crashes_the_last_live_slot() {
        let profile = Profile {
            drawn_crashes: true,
            all_words: true,
            ..NONE
        };
        let mut met = false;
        for lap in 0..400 {
            let mut built = plan(seed(7, 0, lap), 2, &profile);
            for _ in 0..2000 {
                if built.is_dead(SlotId(0)) {
                    let _ = built.between_steps(at(NOW), &[false, false]);
                    continue;
                }
                let answer = built.at_call(&Site::new(0, Method::Lookup, Some(intake())).ctx());
                if answer.grant != Grant::Crash || answer.order != Some(Order::Step(SlotId(1))) {
                    continue;
                }
                assert!(built.is_dead(SlotId(0)), "the crash marks its slot first");
                let mut refused = false;
                for _ in 0..2000 {
                    let mut nested = Site::new(1, Method::Lookup, Some(intake()));
                    nested.stack = vec![SlotId(0), SlotId(1)];
                    assert_ne!(built.at_call(&nested.ctx()).grant, Grant::Crash);
                    let grant = built
                        .take_choices()
                        .into_iter()
                        .rev()
                        .find(|c| c.kind == KIND_GRANT);
                    refused |= grant.is_some_and(|c| c.value == packed(UNCHANGED, 2));
                }
                assert!(refused, "the crash candidate is drawn and refused");
                met = true;
                break;
            }
            if met {
                break;
            }
        }
        assert!(met, "an outer crash with an order");
    }

    #[test]
    fn the_types_the_engine_owns_are_send() {
        fn send<T: Send>() {}
        send::<FaultPlan>();
        send::<Streams>();
        send::<Profile>();
        send::<Answer>();
        send::<Between>();
        send::<Choice>();
        send::<Episode>();
    }
}
