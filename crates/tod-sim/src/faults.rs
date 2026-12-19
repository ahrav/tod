//! The fault plan of a run as a pure value: the cohort, the fault rate, the clock instants and the aimed episodes.
//!
//! The engine applies the clock move, runs the nested step, then uses the grant. A nested failure ends this
//! sequence before the wrapper receives the selected grant. Between steps, `FaultPlan::between_steps` supplies
//! refills and clock moves. Each fill takes its clock offset from `FaultPlan::fill_offset`. The plan reads its
//! inputs from `CallContext` and records its decisions as `Choice` values for the trace.

use std::collections::BTreeSet;

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::{FencingToken, TaskId, Timestamp};
use tod_core::verbs::{LEASE_TERM_MS, Lease};

use crate::ports::{Call, Grant, Method, Outcome, SlotId, Verb};
use crate::report::Word;
use crate::seed::{below, cohort, episode_digit, index};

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
/// holder's calls after the firing call while the holder's frame stands, up to the next step of the loop.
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
    Dispatch,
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

impl Profile {
    /// The words a run at `seed` enables: all five under `all_words`, else the cohort's.
    #[must_use]
    pub fn words(&self, seed: u64) -> &'static [Word] {
        if self.all_words {
            &ALL_WORDS
        } else {
            COHORTS[usize::from(cohort(seed))]
        }
    }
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
    /// The fenced verb in flight whose defining write the call makes for the lease's task, as
    /// `engine::witness::defines` reads the call against the store ahead of it.
    pub defines: Option<FencedVerb>,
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

/// # Panics
///
/// Where `index` does not fit in `u16`.
pub(crate) fn slot_id(index: usize) -> SlotId {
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
    /// Episode 2's holder while its frame stands on the stack, up to the next `between_steps`; `at_call` answers
    /// its calls plainly.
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
        let words = profile.words(seed);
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
    /// step reports, `Word::Reorder` for an ordered nested step, `Order::Step` or `Order::Claim`, that changed
    /// one, and `Word::Duplicate` for an applied `intake` commit whose consumed deliveries repeat a key.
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
        let answer = self.choose(ctx);
        self.use_grant(ctx.slot, ctx.call.method, answer.grant);
        answer
    }

    pub(crate) fn choose(&mut self, ctx: &CallContext<'_>) -> Answer {
        let live = self.slots.get(usize::from(ctx.slot.0)) == Some(&Life::Live);
        assert!(
            live && ctx.stack.last() == Some(&ctx.slot),
            "a live slot of the plan calls from the top of its stack"
        );
        if self.stopped {
            return Answer::PLAIN;
        }
        for window in [&mut self.quiet, &mut self.shielded] {
            if window.is_some_and(|frame| !ctx.stack.contains(&frame)) {
                *window = None;
            }
        }
        let aimed = self.aimed(ctx);
        let clock_draw = below(&self.clock, self.bound(CLOCK_FORMS));
        let order_draw = below(&self.fault, self.bound(self.count()));
        let grant_draw = below(&self.fault, self.bound(width(GRANT_FORMS.len())));
        let slot = Some(ctx.slot);
        let calm = [self.quiet, self.shielded].contains(&slot);
        if aimed.is_some() || calm {
            let status = if aimed.is_some() { EPISODE } else { QUIET };
            let draws = [clock_draw, order_draw, grant_draw].map(|draw| packed(status, draw));
            let answer = aimed.unwrap_or(Answer::PLAIN);
            self.record_call(slot, draws, answer.clock);
            return answer;
        }
        let (clock, clock_value) = self.drawn_clock(ctx, clock_draw);
        let (order, order_value) = self.drawn_order(ctx, order_draw);
        let (grant, grant_value) = self.drawn_grant(ctx, grant_draw);
        self.record_call(slot, [clock_value, order_value, grant_value], clock);
        if grant == Grant::Crash {
            let steps = below(&self.fault, REFILL_STEPS).saturating_add(1);
            self.kill(ctx.slot, Some(steps));
        }
        Answer {
            clock,
            order,
            grant,
        }
    }

    pub(crate) fn use_grant(&mut self, slot: SlotId, method: Method, grant: Grant) {
        match grant {
            Grant::FailBefore => self.land(Word::Delay),
            Grant::ApplyAndFail if method == Method::Commit => {
                self.pending[usize::from(slot.0)] = true
            }
            Grant::ApplyAndFail => self.land(Word::Duplicate),
            Grant::Crash => self.land(Word::Crash),
            Grant::Proceed | Grant::Refuse => {}
        }
    }

    /// The outcome the slot's call reached at its adapter, which the engine passes on from `Engine::after`. A
    /// commit under an apply-and-fail grant changed an event where it applied; one the store refused changed
    /// nothing. The slot's first outcome after such a grant is read as that commit's.
    ///
    /// # Panics
    ///
    /// Where the slot is outside the plan.
    pub fn outcome(&mut self, slot: SlotId, outcome: &Outcome) {
        let waiting = std::mem::take(&mut self.pending[usize::from(slot.0)]);
        if waiting && *outcome == Outcome::Done {
            self.land(Word::Duplicate);
        }
    }

    /// The refills and clock moves due before the loop's next step, given which slots have nothing enabled
    /// (index `n` for slot `n`; a missing entry, and the entry of a slot this call refills, read as not idle).
    /// The engine calls it once between two steps of the loop, and each call counts one step of every drawn
    /// refill delay: a delay of `n` refills the slot at the `n`-th call. Timed refills come first, in slot order.
    /// Episode 3 then refills its slot and moves the store clock one millisecond past the stored expiry, once
    /// every other live slot idles.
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
            let fresh = |at| acts.contains(&Between::Refill(slot_id(at)));
            let mut others = (0..self.slots.len()).filter(|&at| at != usize::from(slot.0));
            let idles = |at| idle.get(at) == Some(&true) && !fresh(at);
            if others.all(|at| self.slots[at] != Life::Live || idles(at)) {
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
    ///
    /// # Panics
    ///
    /// Where the slot is outside the plan or dead.
    pub fn fill_offset(&mut self, slot: SlotId) -> i64 {
        let live = self.slots.get(usize::from(slot.0)) == Some(&Life::Live);
        assert!(live, "a live slot of the plan is filled");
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

    /// Ends the fault phase: no later answer holds a fault, and every crashed slot is refilled, in slot order. The
    /// engine applies the refills at the top frame, between two steps of the loop.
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
                const LAST_CLAIM_MS: u64 = u64::MAX - LEASE_TERM_MS - 1;
                if ctx.defines != Some(verb)
                    || !self.may_nest(ctx, other)
                    || holder.lease.token.get() >= u64::MAX - 1
                    || holder.stored_expiry.as_millis() >= LAST_CLAIM_MS
                    || ctx.now.as_millis() > LAST_CLAIM_MS
                {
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
                let expiry = holder.stored_expiry;
                let usable = ctx.now < expiry && expiry.as_millis() < u64::MAX;
                if claiming || !usable || !self.may_aim_crash() {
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
                answer.grant = Grant::ApplyAndFail;
            }
        }
        self.fired = true;
        self.record(KIND_FIRED, Some(ctx.slot), u64::from(episode.number()));
        Some(answer)
    }

    /// The clock move and its choice's value: one millisecond before, onto or past the earliest listed time after
    /// the reading; a listed time at or behind the reading is skipped. A target at or behind the reading, or at or
    /// past the stored expiry that episode 3 holds, changes nothing.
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
        let target = target.filter(|at| held.is_none_or(|expiry| *at < expiry));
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

    /// `kill` counts the crash and marks the slot dead before any nested step runs. `use_grant` lands the crash's
    /// word.
    fn kill(&mut self, slot: SlotId, refill_in: Option<u64>) {
        self.crashes = self.crashes.saturating_add(1);
        self.slots[usize::from(slot.0)] = Life::Dead(refill_in);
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

    /// Records a call's three draws in order, then the full target of its clock move, which lands `delay`.
    fn record_call(&mut self, slot: Option<SlotId>, draws: [u64; 3], clock: Option<Timestamp>) {
        for (kind, value) in [KIND_CLOCK, KIND_ORDER, KIND_GRANT].into_iter().zip(draws) {
            self.record(kind, slot, value);
        }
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
pub(crate) mod tests {
    use std::collections::BTreeSet;

    use tod_core::ports::record_store::{Expect, Record, Versioned};
    use tod_core::records::{
        CancelRule, CompartmentId, ContentHash, CorrelationId, DestinationId, EffectKind, EventId,
        FencingToken, Operation, OperationId, OperationState, ScopeId, Serves, SourceId, Task,
        TaskId, Timestamp, Trigger, Wait, WaitState,
    };
    use tod_core::verbs::{LEASE_TERM_MS, Lease, Settlement};

    use super::{
        ANSWERED, Answer, Between, COHORTS, CallContext, Choice, EPISODE, Episode, FaultPlan,
        FencedVerb, Holder, KIND_CLOCK, KIND_FIRED, KIND_GRANT, KIND_MOVE, KIND_ORDER, KIND_REFILL,
        KIND_STEP_CLOCK, MAX_CLOCK_OFFSET_MS, MAX_CRASHES, Order, Profile, QUIET, SKEW_FAR_MS,
        SKEW_NEAR_MS, UNCHANGED, index, packed,
    };
    use crate::engine::witness::defines as defines_of;
    use crate::ports::{Call, Grant, Keys, Method, OperationPut, Outcome, SlotId, Verb, WaitPut};
    use crate::report::Word;
    use crate::seed::Streams;
    use crate::seed::below;
    use tod_core::ports::entropy::Entropy;
    use tod_core::records::Key;

    const NOW: u64 = 100_000;
    const EXPIRY: u64 = 130_000;
    /// `STORED` exceeds `EXPIRY`, so a clock move from the stored expiry differs from one from the lease's.
    const STORED: u64 = 140_000;

    const METHODS: [Method; 16] = [
        Method::Now,
        Method::Get,
        Method::Scan,
        Method::EventByDelivery,
        Method::PendingSummary,
        Method::PendingByCorrelation,
        Method::OpenWaitsOfTask,
        Method::RecordsWith,
        Method::RecordsDue,
        Method::Commit,
        Method::BlobPut,
        Method::BlobGet,
        Method::Read,
        Method::Ack,
        Method::Deliver,
        Method::Lookup,
    ];

    /// The exhaustive match makes `listed` fail to compile when `Method` gains a variant.
    fn listed(method: Method) -> bool {
        match method {
            Method::Now
            | Method::Get
            | Method::Scan
            | Method::EventByDelivery
            | Method::PendingSummary
            | Method::PendingByCorrelation
            | Method::OpenWaitsOfTask
            | Method::RecordsWith
            | Method::RecordsDue
            | Method::Commit
            | Method::BlobPut
            | Method::BlobGet
            | Method::Read
            | Method::Ack
            | Method::Deliver
            | Method::Lookup => METHODS.contains(&method),
        }
    }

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
            then: tod_core::verbs::StepEnd::Continue,
            handled: Vec::new(),
            waits: Vec::new(),
            destinations: Vec::new(),
        }
    }

    fn intake() -> Verb {
        Verb::Intake(SourceId::new("ci").expect("a valid source id"))
    }

    /// The exhaustive match makes `ordinal` fail to compile when `Verb` gains a variant.
    fn ordinal(verb: &Verb) -> usize {
        match verb {
            Verb::Intake(_) => 0,
            Verb::IntakeHealth(_) => 1,
            Verb::Bind(_) => 2,
            Verb::Claim(_) => 3,
            Verb::CommitStep { .. } => 4,
            Verb::RegisterWait(_) => 5,
            Verb::RequestEffect(_) => 6,
            Verb::Dispatch(_) => 7,
            Verb::SettleWait(..) => 8,
            Verb::RecordReceipt(_) => 9,
            Verb::Reconcile(_) => 10,
            Verb::CancelTask(_) => 11,
        }
    }

    /// One value of each verb, at the index `ordinal` gives it. The fault plan's tests compare these values with
    /// their own builders, and the slot's fencing table test in `slot::tests` takes them as its verbs.
    pub(crate) fn verbs() -> [Verb; 12] {
        let source = SourceId::new("ci").expect("a valid source id");
        let event = EventId::mint(at(1), 7).expect("a time inside the id range");
        let wait = CorrelationId::mint(at(1), 9).expect("a time inside the id range");
        let all = [
            intake(),
            Verb::IntakeHealth(source),
            Verb::Bind(event),
            Verb::Claim(task()),
            commit_step(),
            register(),
            request(),
            dispatch(),
            Verb::SettleWait(wait, Settlement::Timeout),
            Verb::RecordReceipt(operation()),
            Verb::Reconcile(operation()),
            Verb::CancelTask(task()),
        ];
        assert!(all.iter().map(ordinal).eq(0..12), "one value of each verb");
        all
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
        /// Under `dispatch`, the store holds the marked operation as `Intended` for `task()` at version 1.
        from_intended: bool,
        /// The store holds no wait.
        wait_absent: bool,
        stack: Vec<SlotId>,
        now: Timestamp,
        instants: Vec<Timestamp>,
        stored_expiry: Timestamp,
    }

    fn tracker() -> DestinationId {
        DestinationId::new("tracker").expect("a valid destination id")
    }

    /// A put of `operation()` under `expect` that proposes `state` for `task` at `to`.
    fn proposed(
        task: TaskId,
        state: OperationState,
        to: DestinationId,
        expect: Expect,
    ) -> OperationPut {
        let scope = ScopeId::mint(at(1), 1).expect("a time inside the id range");
        OperationPut {
            id: operation(),
            task,
            compartment: CompartmentId::of(scope),
            state,
            receipt: false,
            destination: to,
            expect,
        }
    }

    /// A put that creates the wait `id` as `Open` for `task()`.
    fn created(id: CorrelationId) -> WaitPut {
        let scope = ScopeId::mint(at(1), 1).expect("a time inside the id range");
        WaitPut {
            id,
            task: task(),
            compartment: CompartmentId::of(scope),
            state: WaitState::Open,
            expect: Expect::Absent,
        }
    }

    impl Site {
        /// A commit under `register_wait` creates the marked wait as `Open` for `task()` while the store holds
        /// none. A commit under `request_effect` creates `operation()` of `task()` as `Intended` at the marked
        /// destination. A commit under `dispatch` proposes `Dispatched` for the marked operation of `task()` at
        /// version 1. Every other call names no key.
        fn new(slot: u16, method: Method, verb: Option<Verb>) -> Self {
            let mut call = Call::plain(method);
            let mut wait_absent = false;
            match &verb {
                Some(Verb::RegisterWait(wait)) if method == Method::Commit => {
                    call.keys = Keys::Puts(vec![Key::Wait(*wait)]);
                    call.waits = vec![created(*wait)];
                    wait_absent = true;
                }
                Some(Verb::RequestEffect(to)) if method == Method::Commit => {
                    call.keys = Keys::Puts(vec![Key::Operation(operation())]);
                    let intent =
                        proposed(task(), OperationState::Intended, to.clone(), Expect::Absent);
                    call.operations = vec![intent];
                }
                Some(Verb::Dispatch(id)) if method == Method::Commit => {
                    call.keys = Keys::Puts(vec![Key::Operation(*id)]);
                    let state = OperationState::Dispatched;
                    let sent = proposed(task(), state, tracker(), Expect::Version(1));
                    call.operations = vec![OperationPut { id: *id, ..sent }];
                }
                _ => {}
            }
            Self {
                slot: SlotId(slot),
                call,
                verb,
                lease: None,
                stored_token: None,
                cancelled: false,
                first_holder: false,
                cancel_planned: false,
                from_intended: false,
                wait_absent,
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

        /// The store as the site's flags state it, for `engine::witness::defines`.
        fn stored(&self, key: &Key) -> Option<Versioned> {
            let scope = ScopeId::mint(at(1), 1).expect("a time inside the id range");
            let compartment = CompartmentId::of(scope);
            let record = match (key, &self.verb) {
                (Key::Task(id), _) if *id == task() => {
                    Record::Task(Task::new(*id, Serves::Goal, scope, compartment, at(1)))
                }
                (Key::Operation(id), Some(Verb::Dispatch(_))) if self.from_intended => {
                    let payload = ContentHash::of(b"payload");
                    let (task, to) = (task(), tracker());
                    let held = Operation::new(*id, task, payload, to, scope, compartment, at(1));
                    Record::Operation(held)
                }
                (Key::Wait(id), _) if !self.wait_absent => Record::Wait(Wait::new(
                    *id,
                    task(),
                    Trigger::CompletionEvent,
                    at(EXPIRY),
                    CancelRule::WithTask,
                    scope,
                    compartment,
                    at(1),
                )),
                _ => return None,
            };
            Some(Versioned::new(record, 1))
        }

        fn ctx(&self) -> CallContext<'_> {
            let defines = self.verb.as_ref().zip(self.lease.as_ref());
            let defines = defines.and_then(|(verb, lease)| {
                defines_of(verb, lease, &self.call, &|key| self.stored(key), false)
            });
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
                defines,
                stack: &self.stack,
                now: self.now,
                instants: &self.instants,
            }
        }
    }

    fn fired(choices: &[Choice]) -> bool {
        choices.iter().any(|choice| choice.kind == KIND_FIRED)
    }

    /// The last site's answer with the choices of that call, or `None` where no episode fired there. Panics
    /// where an episode fires at an earlier site.
    fn firing_last(plan: &mut FaultPlan, sites: &[Site]) -> Option<(Answer, Vec<Choice>)> {
        let (last, before) = sites.split_last().expect("one site at least");
        for site in before {
            let _ = plan.at_call(&site.ctx());
            assert!(!fired(&plan.take_choices()), "an episode fired early");
        }
        let answer = plan.at_call(&last.ctx());
        let choices = plan.take_choices();
        fired(&choices).then_some((answer, choices))
    }

    /// Asks at each site in turn and says whether an episode fired at the last one alone.
    fn fires_last(plan: &mut FaultPlan, sites: &[Site]) -> Option<Answer> {
        firing_last(plan, sites).map(|(answer, _)| answer)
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
        let recorded: [&[Word]; 8] = [
            &[],
            &[Word::Crash, Word::Reorder],
            &[Word::Duplicate, Word::Delay],
            &[Word::Reorder, Word::Delay, Word::Skew],
            &[Word::Crash, Word::Duplicate, Word::Skew],
            &[Word::Crash, Word::Delay, Word::Skew],
            &[Word::Duplicate, Word::Reorder, Word::Skew],
            &[
                Word::Crash,
                Word::Duplicate,
                Word::Reorder,
                Word::Delay,
                Word::Skew,
            ],
        ];
        assert_eq!(COHORTS, recorded, "the sets that docs/decisions/ records");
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
            let every = Profile {
                all_words: true,
                ..EPISODES
            };
            let baseline = plan(seed(0, digit, 1), 2, &every);
            assert_eq!(baseline.episode(), None, "digit {digit}: all words");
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
        let fenced = [register(), request(), dispatch()];
        match digit {
            1 | 6 => {
                let cancelled = digit == 1;
                let mut wrong_task = Site::new(0, Method::Deliver, Some(dispatch()));
                wrong_task.cancel_planned = cancelled;
                let mut calls = vec![wrong_task];
                for other in verbs() {
                    if other != dispatch() {
                        let mut other_verb = Site::new(0, Method::Deliver, Some(other));
                        other_verb.cancel_planned = !cancelled;
                        calls.push(other_verb);
                    }
                }
                for method in METHODS {
                    if method != Method::Deliver {
                        let mut other_method = Site::new(0, method, Some(dispatch()));
                        other_method.cancel_planned = !cancelled;
                        calls.push(other_method);
                    }
                }
                let mut trigger = Site::new(0, Method::Deliver, Some(dispatch()));
                trigger.cancel_planned = !cancelled;
                calls.push(trigger);
                calls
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
                let mut decoys: Vec<Site> = verbs()
                    .iter()
                    .filter(|other| **other != verb)
                    .map(|other| site(Method::Commit, other))
                    .collect();
                for method in METHODS {
                    if method != Method::Commit {
                        decoys.push(site(method, &verb));
                    }
                }
                decoys.push(site(Method::Commit, &verb).leased(2));
                let mut cancelled = site(Method::Commit, &verb);
                cancelled.cancelled = true;
                let mut stacked = site(Method::Commit, &verb);
                stacked.stack = vec![SlotId(1), SlotId(0)];
                let mut rowless = site(Method::Commit, &verb);
                rowless.stored_token = None;
                decoys.extend([cancelled, stacked, rowless]);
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
                let mut cancelled = site(Method::Get, commit_step(), true);
                cancelled.cancelled = true;
                let mut rowless = site(Method::Get, commit_step(), true);
                rowless.stored_token = None;
                vec![
                    site(Method::Commit, Verb::Claim(task()), true),
                    site(Method::Commit, commit_step(), false),
                    site(Method::Commit, commit_step(), true).leased(2),
                    cancelled,
                    rowless,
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
                    let mut calls = sites(digit);
                    let trigger = calls.pop().expect("a trigger");
                    let place = format!("digit {digit}, cohort {cohort}, lap {lap}");
                    assert_eq!(fires_last(&mut built, &calls), None, "{place}: a decoy");
                    let mut landed = built.landed().clone();
                    let drawable: BTreeSet<Word> = [Word::Duplicate, Word::Delay]
                        .into_iter()
                        .filter(|word| built.enabled().contains(word))
                        .collect();
                    assert!(landed.is_subset(&drawable), "{place}: {landed:?}");
                    let firing = firing_last(&mut built, &[trigger]);
                    if cohort == 0 {
                        assert_eq!(firing, None, "{place}");
                        assert!(!built.fired(), "{place}");
                        continue;
                    }
                    let number = match digit {
                        1 => 1,
                        2..=4 => 2,
                        5 => 3,
                        _ => 4,
                    };
                    let record = |kind, value| Choice {
                        kind,
                        slot: Some(SlotId(0)),
                        value,
                    };
                    let (answer, records) = firing.unwrap_or_else(|| panic!("{place}"));
                    assert_eq!(answer, expected(digit), "{place}");
                    let draws = draw_choices(&records);
                    assert_eq!(draws.len(), 3, "{place}");
                    assert!(draws.iter().all(|choice| status(choice) == EPISODE));
                    let mut written = vec![record(KIND_FIRED, number)];
                    written.extend(draws);
                    match digit {
                        1 => written.insert(0, record(super::KIND_REFILL_DELAY, 4)),
                        2..=4 => written.push(record(KIND_MOVE, STORED + 1)),
                        _ => {}
                    }
                    assert_eq!(records, written, "{place}: the firing call's records");
                    let aimed = Episode::of_digit(digit);
                    assert_eq!(built.episode(), aimed, "{place}: after the firing");
                    assert!(built.fired(), "{place}");
                    let word = match digit {
                        1 | 5 => Word::Crash,
                        2..=4 => Word::Delay,
                        _ => Word::Duplicate,
                    };
                    landed.insert(word);
                    assert_eq!(*built.landed(), landed, "{place}: {word:?} alone lands");
                    if (2..=4).contains(&digit) {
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

    /// Whether some of `calls` calls at `site` draws a fault, a status other than `QUIET`.
    fn draws_a_fault(built: &mut FaultPlan, site: &Site, calls: usize) -> bool {
        (0..calls).any(|_| {
            let _ = built.at_call(&site.ctx());
            let choices = draw_choices(&built.take_choices());
            choices.iter().any(|choice| status(choice) != QUIET)
        })
    }

    /// The calls of slot `slot` at `stack` are answered plainly with three quiet draws.
    fn quiet_calls(built: &mut FaultPlan, slot: u16, stack: &[u16], verb: &Verb) {
        for method in [Method::Get, Method::Now, Method::Commit] {
            let mut site = Site::new(slot, method, Some(verb.clone())).leased(2);
            site.stack = stack.iter().copied().map(SlotId).collect();
            site.instants = vec![at(EXPIRY + 10)];
            assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN, "slot {slot}");
            let choices = draw_choices(&built.take_choices());
            assert_eq!(choices.len(), 3, "slot {slot}: the call still draws");
            assert!(choices.iter().all(|choice| status(choice) == QUIET));
        }
    }

    #[test]
    fn episode_2_waits_for_a_live_other_slot_and_its_claim_takes_no_drawn_fault() {
        let profile = Profile {
            all_words: true,
            ..EPISODES
        };
        for (digit, verb) in [(2, register()), (4, dispatch())] {
            for lap in 0..8 {
                let place = format!("digit {digit}, lap {lap}");
                let mut built = plan(seed(7, digit, lap), 2, &profile);
                let trigger = |stack: Vec<SlotId>| {
                    let mut site = Site::new(0, Method::Commit, Some(verb.clone())).leased(1);
                    site.from_intended = true;
                    site.instants = vec![at(EXPIRY)];
                    site.stack = stack;
                    site
                };
                let stacked = trigger(vec![SlotId(1), SlotId(0)]);
                assert_eq!(fires_last(&mut built, &[stacked]), None, "{place}");
                let mut late = trigger(vec![SlotId(0)]);
                late.now = at(EXPIRY + 5);
                let delayed = built.landed().contains(&Word::Delay);
                let answer = fires_last(&mut built, &[late]).expect("the episode fires");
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
                assert_eq!(delay, delayed, "{place}: a move that did not land");
                quiet_calls(&mut built, 1, &[0, 1], &Verb::Claim(task()));
                built.land(Word::Reorder);
                assert!(built.landed().contains(&Word::Reorder));
                quiet_calls(&mut built, 0, &[0], &verb);
                let mut nested = Site::new(1, Method::Commit, Some(intake()));
                nested.stack = vec![SlotId(0), SlotId(1)];
                let back = draws_a_fault(&mut built, &nested, 2000);
                assert!(back, "{place}: the claim's window ends at the outer frame");
                let _ = built.between_steps(at(EXPIRY + 10), &[false, false]);
                for caller in [0, 1] {
                    let site = Site::new(caller, Method::Commit, Some(intake()));
                    let drawn = draws_a_fault(&mut built, &site, 2000);
                    assert!(drawn, "{place}: slot {caller} draws faults again");
                }
            }
        }
    }

    #[test]
    fn the_calls_inside_episode_2_s_windows_crash_no_slot_and_land_no_word() {
        let profile = Profile {
            episodes: &[2],
            drawn_crashes: true,
            all_words: true,
        };
        for lap in 0..4 {
            let mut built = plan(seed(7, 3, lap), 2, &profile);
            let trigger = Site::new(0, Method::Commit, Some(request())).leased(1);
            assert!(fires_last(&mut built, &[trigger]).is_some(), "lap {lap}");
            let landed = built.landed().clone();
            let mut claim = Site::new(1, Method::Commit, Some(Verb::Claim(task())));
            claim.stack = vec![SlotId(0), SlotId(1)];
            claim.instants = vec![at(EXPIRY + 10)];
            let mut retry = Site::new(0, Method::Commit, Some(request())).leased(2);
            retry.instants = vec![at(EXPIRY + 10)];
            for site in [&claim, &retry] {
                for _ in 0..1500 {
                    assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN, "lap {lap}");
                    built.outcome(site.slot, &Outcome::Done);
                }
            }
            assert_eq!(built.crashes(), 0, "lap {lap}");
            assert!(!built.is_dead(SlotId(0)) && !built.is_dead(SlotId(1)));
            assert_eq!(*built.landed(), landed, "lap {lap}");
        }
    }

    #[test]
    fn the_next_step_of_the_loop_ends_episode_2_s_windows() {
        let profile = Profile {
            all_words: true,
            ..EPISODES
        };
        for lap in 0..8 {
            let mut built = plan(seed(7, 3, lap), 2, &profile);
            let trigger = Site::new(0, Method::Commit, Some(request())).leased(1);
            assert!(fires_last(&mut built, &[trigger]).is_some(), "lap {lap}");
            quiet_calls(&mut built, 1, &[0, 1], &Verb::Claim(task()));
            let _ = built.between_steps(at(STORED), &[false, false]);
            let claimer = Site::new(1, Method::Commit, Some(intake()));
            assert!(
                draws_a_fault(&mut built, &claimer, 2000),
                "lap {lap}: the claimer"
            );
        }
    }

    #[test]
    fn the_holder_s_shield_ends_when_its_frame_leaves_the_stack() {
        let profile = Profile {
            all_words: true,
            ..EPISODES
        };
        for lap in 0..8 {
            let mut built = plan(seed(7, 2, lap), 3, &profile);
            let mut trigger = Site::new(1, Method::Commit, Some(register())).leased(1);
            trigger.stack = vec![SlotId(2), SlotId(1)];
            let answer = fires_last(&mut built, &[trigger]).expect("the episode fires");
            assert_eq!(answer.order, Some(Order::Claim(SlotId(0), task())));
            quiet_calls(&mut built, 0, &[2, 1, 0], &Verb::Claim(task()));
            quiet_calls(&mut built, 1, &[2, 1], &register());
            let _ = built.at_call(&Site::new(2, Method::Get, Some(intake())).ctx());
            let _ = built.take_choices();
            let mut again = Site::new(1, Method::Commit, Some(intake()));
            again.stack = vec![SlotId(2), SlotId(1)];
            assert!(
                draws_a_fault(&mut built, &again, 2000),
                "lap {lap}: a new frame"
            );
        }
    }

    #[test]
    fn episode_2_waits_for_a_writing_commit_and_a_successor_lease() {
        let max = u64::MAX;
        let last_claim = max - LEASE_TERM_MS - 1;
        let wait = CorrelationId::mint(at(1), 9).expect("a valid correlation id");
        for (digit, verb, puts) in [
            (2, Verb::RegisterWait(wait), vec![Key::Wait(wait)]),
            (
                3,
                request(),
                vec![Key::Task(task()), Key::Operation(operation())],
            ),
            (4, dispatch(), vec![Key::Operation(operation())]),
        ] {
            let site = |now, expiry, held| {
                let mut site = Site::new(0, Method::Commit, Some(verb.clone()));
                site.call.keys = Keys::Puts(puts.clone());
                site.lease = Some(Lease::new(task(), token(held), at(expiry)));
                site.stored_expiry = at(expiry);
                site.stored_token = Some(token(held));
                site.now = at(now);
                site.from_intended = digit == 4;
                site
            };
            for cohort in 1..8 {
                let mut built = plan(seed(cohort, digit, 0), 2, &EPISODES);
                let mut empty = site(NOW, EXPIRY, 1);
                empty.call.keys = Keys::Puts(Vec::new());
                (empty.call.waits, empty.call.operations) = (Vec::new(), Vec::new());
                for decoy in [
                    empty,
                    site(NOW, EXPIRY, max),
                    site(NOW, EXPIRY, max - 1),
                    site(NOW, max, 1),
                    site(NOW, max - 1, 1),
                    site(NOW, last_claim, 1),
                    site(last_claim + 1, EXPIRY, 1),
                ] {
                    assert_eq!(fires_last(&mut built, &[decoy]), None, "digit {digit}");
                }
                let answer = fires_last(&mut built, &[site(NOW, last_claim - 1, max - 2)])
                    .expect("the last usable takeover fires");
                assert_eq!(answer.order, Some(Order::Claim(SlotId(1), task())));
                assert_eq!(answer.clock, Some(at(last_claim)));
            }
        }
    }

    #[test]
    fn episode_2_passes_a_commit_that_puts_another_record_than_the_one_its_verb_names() {
        let put = |task, state, to| proposed(task, state, to, Expect::Absent);
        let mail = DestinationId::new("mail").expect("a valid destination id");
        let other_wait = CorrelationId::mint(at(1), 10).expect("a time inside the id range");
        let cursor = Key::SourceCursor(SourceId::new("ci").expect("a valid source id"));
        let intent = Key::Operation(operation());
        let other_task = TaskId::mint(at(1), 3).expect("a time inside the id range");
        assert_ne!(other_task, task());
        for cohort in 1..8 {
            let mut built = plan(seed(cohort, 2, 0), 2, &EPISODES);
            for (puts, waits) in [
                (vec![cursor.clone()], Vec::new()),
                (vec![Key::Task(task())], Vec::new()),
                (
                    vec![Key::Wait(other_wait), intent.clone()],
                    vec![created(other_wait)],
                ),
            ] {
                let mut decoy = Site::new(0, Method::Commit, Some(register())).leased(1);
                decoy.call.keys = Keys::Puts(puts);
                decoy.call.waits = waits;
                assert_eq!(fires_last(&mut built, &[decoy]), None, "cohort {cohort}");
            }
            let mut rewrite = Site::new(0, Method::Commit, Some(register())).leased(1);
            rewrite.wait_absent = false;
            assert_eq!(
                fires_last(&mut built, &[rewrite]),
                None,
                "cohort {cohort}: a put of the marked wait over a stored one"
            );
            let marked = Site::new(0, Method::Commit, Some(register())).leased(1);
            let answer = fires_last(&mut built, &[marked]).expect("the marked wait's put fires");
            assert_eq!(answer.order, Some(Order::Claim(SlotId(1), task())));

            let mut built = plan(seed(cohort, 3, 0), 2, &EPISODES);
            let site = |puts: Vec<Key>, operations| {
                let mut site = Site::new(0, Method::Commit, Some(request())).leased(1);
                site.call.keys = Keys::Puts(puts);
                site.call.operations = operations;
                site
            };
            let both = || vec![Key::Task(task()), intent.clone()];
            for decoy in [
                site(vec![cursor.clone()], Vec::new()),
                site(vec![Key::Task(task())], Vec::new()),
                site(
                    both(),
                    vec![put(task(), OperationState::Intended, mail.clone())],
                ),
                site(
                    both(),
                    vec![put(task(), OperationState::Dispatched, tracker())],
                ),
                site(
                    both(),
                    vec![put(other_task, OperationState::Intended, tracker())],
                ),
            ] {
                assert_eq!(fires_last(&mut built, &[decoy]), None, "cohort {cohort}");
            }
            let marked = site(
                both(),
                vec![
                    put(task(), OperationState::Dispatched, mail.clone()),
                    put(other_task, OperationState::Intended, tracker()),
                    put(task(), OperationState::Intended, tracker()),
                ],
            );
            let answer = fires_last(&mut built, &[marked]).expect("the intent's put fires");
            assert_eq!(answer.order, Some(Order::Claim(SlotId(1), task())));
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
            if delay {
                let before = (Some(at(STORED - 1)), packed(ANSWERED, 0));
                assert_eq!(built.drawn_clock(&survivor.ctx(), 0), before);
                let onto = (None, packed(UNCHANGED, 1));
                assert_eq!(
                    built.drawn_clock(&survivor.ctx(), 1),
                    onto,
                    "onto the expiry"
                );
                let past = (None, packed(UNCHANGED, 2));
                assert_eq!(
                    built.drawn_clock(&survivor.ctx(), 2),
                    past,
                    "past the expiry"
                );
            }
            for _ in 0..12 {
                let acts = built.between_steps(at(NOW), &[true, false, false]);
                assert!(acts.is_empty());
            }
            let acts = built.between_steps(at(NOW), &[true, true, false]);
            let expected = [Between::Refill(SlotId(2)), Between::Clock(at(STORED + 1))];
            assert_eq!(acts, expected, "cohort {cohort}");
            assert!(!built.is_dead(SlotId(2)));
            assert_eq!(built.crashes(), 1);
            let records: Vec<Choice> = built
                .take_choices()
                .into_iter()
                .filter(|choice| [KIND_REFILL, KIND_STEP_CLOCK].contains(&choice.kind))
                .collect();
            let slot = Some(SlotId(2));
            let refill = Choice {
                kind: KIND_REFILL,
                slot,
                value: 0,
            };
            let step_clock = Choice {
                kind: KIND_STEP_CLOCK,
                slot,
                value: STORED + 1,
            };
            assert_eq!(records, [refill, step_clock], "cohort {cohort}");
            let words = [Word::Crash, Word::Delay];
            assert!(words.iter().all(|word| built.landed().contains(word)));
            assert!(built.between_steps(at(NOW), &[true; 3]).is_empty());
            let (target, _) = built.drawn_clock(&survivor.ctx(), 1);
            let after = delay.then(|| at(STORED));
            assert_eq!(target, after, "the refill ends the hold");
        }
    }

    /// A plan of three slots whose episode 3 holds slot 0 with the stored expiry `STORED`.
    fn held() -> FaultPlan {
        let mut built = plan(seed(5, 5, 0), 3, &EPISODES);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(STORED);
        assert!(
            fires_last(&mut built, &[holder]).is_some(),
            "the episode fires"
        );
        let _ = built.take_choices();
        built
    }

    #[test]
    fn episode_3_fires_strictly_before_the_stored_expiry() {
        for now in [STORED, STORED + 1] {
            let mut built = plan(seed(5, 5, 0), 3, &EPISODES);
            let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
            holder.first_holder = true;
            holder.stored_expiry = at(now.min(STORED));
            holder.now = at(now);
            assert_eq!(fires_last(&mut built, &[holder]), None, "now {now}");
            assert_eq!(built.crashes(), 0);
            assert!(!built.fired());
        }
        let mut built = plan(seed(5, 5, 0), 3, &EPISODES);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(u64::MAX);
        holder.now = at(u64::MAX - 1);
        assert_eq!(
            fires_last(&mut built, &[holder]),
            None,
            "no instant past the expiry"
        );
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(STORED);
        holder.now = at(STORED - 1);
        assert!(
            fires_last(&mut built, &[holder]).is_some(),
            "the lease is live"
        );
        let acts = built.between_steps(at(STORED + 1), &[false, true, true]);
        assert_eq!(
            acts,
            [Between::Refill(SlotId(0))],
            "no clock move behind the reading"
        );
        let kinds: Vec<u16> = built.take_choices().iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [KIND_REFILL]);
        let mut built = held();
        let acts = built.between_steps(at(STORED), &[false, true, true]);
        let onto = [Between::Refill(SlotId(0)), Between::Clock(at(STORED + 1))];
        assert_eq!(acts, onto, "the reading stands at the expiry");
        let mut built = plan(seed(1, 5, 0), 2, &EPISODES);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(STORED);
        assert!(fires_last(&mut built, &[holder]).is_some(), "cohort 1");
        let acts = built.between_steps(at(STORED + 1), &[false, true]);
        assert_eq!(acts, [Between::Refill(SlotId(0))]);
        let crash: BTreeSet<Word> = [Word::Crash].into_iter().collect();
        assert_eq!(*built.landed(), crash, "no move lands no delay");
    }

    #[test]
    fn episode_3_reads_the_idle_flags_of_the_slots_live_before_the_call() {
        let mut built = held();
        built.kill(SlotId(2), Some(1));
        let acts = built.between_steps(at(NOW), &[false, true, true]);
        assert_eq!(
            acts,
            [Between::Refill(SlotId(2))],
            "a refilled slot is not yet idle"
        );
        let acts = built.between_steps(at(NOW), &[false, true, false]);
        assert!(acts.is_empty(), "the new occupant is busy");
        let acts = built.between_steps(at(NOW), &[false, true, true]);
        let expected = [Between::Refill(SlotId(0)), Between::Clock(at(STORED + 1))];
        assert_eq!(acts, expected);
        let mut built = held();
        assert!(
            built.between_steps(at(NOW), &[false, true]).is_empty(),
            "a missing entry"
        );
        let mut built = held();
        built.kill(SlotId(2), Some(5));
        let acts = built.between_steps(at(NOW), &[false, true, false]);
        assert_eq!(acts, expected, "a slot that stays dead blocks nothing");
    }

    #[test]
    fn a_survivor_s_drawn_clock_moves_stop_short_of_the_held_expiry() {
        let mut built = plan(seed(2, 5, 1), 2, &EPISODES);
        let mut holder = Site::new(1, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        holder.stored_expiry = at(STORED);
        assert!(
            fires_last(&mut built, &[holder]).is_some(),
            "the episode fires"
        );
        let _ = built.take_choices();
        assert!(!built.landed().contains(&Word::Delay));
        let mut survivor = Site::new(0, Method::Lookup, Some(intake()));
        survivor.now = at(STORED - 1);
        survivor.instants = vec![at(STORED)];
        let mut seen = BTreeSet::new();
        for _ in 0..20_000 {
            let answer = built.at_call(&survivor.ctx());
            let choices = built.take_choices();
            assert_eq!(answer.clock, None);
            assert!(choices.iter().all(|c| c.kind != KIND_MOVE));
            let clock = choices
                .iter()
                .find(|c| c.kind == KIND_CLOCK)
                .expect("a clock draw");
            let draw = clock.value & 0xffff_ffff_ffff;
            if draw < 3 {
                assert_eq!(clock.value, packed(UNCHANGED, draw), "draw {draw}");
                seen.insert(draw);
            }
        }
        assert_eq!(seen, [0, 1, 2].into_iter().collect(), "every form is drawn");
        assert!(
            !built.landed().contains(&Word::Delay),
            "no move before the refill"
        );
        let acts = built.between_steps(at(STORED - 1), &[true, false]);
        assert_eq!(
            acts,
            [Between::Refill(SlotId(1)), Between::Clock(at(STORED + 1))]
        );
        assert!(built.landed().contains(&Word::Delay));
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
                let left = draw_choices(&aimed.take_choices());
                let right = draw_choices(&plain.take_choices());
                statuses.extend(left.iter().map(status));
                let low = |choices: &[Choice]| -> Vec<(u16, u64)> {
                    choices
                        .iter()
                        .map(|c| (c.kind, c.value & 0xffff_ffff_ffff))
                        .collect()
                };
                assert_eq!(left.len(), 3, "digit {digit}: three draws");
                assert_eq!(low(&left), low(&right), "digit {digit}");
            }
            assert!(statuses.contains(&EPISODE), "digit {digit}");
            assert_eq!(aimed.fill_offset(SlotId(1)), plain.fill_offset(SlotId(1)));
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
            let crashing = Some(Episode::CrashBeforeDeliver) == built.episode()
                || Some(Episode::HolderCrash) == built.episode();
            let reserved = !built.fired() && crashing;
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
            episodes: &[1, 2, 3, 4],
            drawn_crashes: true,
            all_words: true,
        };
        let mut most = [0; 8];
        for slots in 1..=3 {
            for digit in [0, 1, 2, 5, 6] {
                for lap in 0..12 {
                    let mut built = plan(seed(1 + (lap % 7) as u8, digit, lap), slots, &profile);
                    assert_eq!(built.episode().is_some(), digit != 0, "digit {digit}");
                    let waiting = matches!(digit, 1 | 5);
                    for _ in 0..60 {
                        let answers = drive(&mut built, slots, 50, &METHODS);
                        if waiting && slots > 1 {
                            assert!(built.crashes() < MAX_CRASHES, "the episode's crash is kept");
                        }
                        let granted = answers
                            .iter()
                            .filter(|(_, a)| a.grant == Grant::Crash)
                            .count();
                        assert!(slots > 1 || granted == 0, "the last live slot crashed");
                    }
                    let reached = &mut most[usize::from(digit)];
                    *reached = built.crashes().max(*reached);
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
        for digit in [0_u8, 2, 6] {
            let reached = most[usize::from(digit)];
            assert_eq!(reached, MAX_CRASHES, "digit {digit}: the budget is reached");
        }
        for digit in [1_u8, 5] {
            let reached = most[usize::from(digit)];
            assert_eq!(reached, MAX_CRASHES - 1, "digit {digit}: one crash is kept");
        }
    }

    #[test]
    fn each_episode_fires_from_any_slot_and_inside_a_nested_step() {
        for digit in 1..=6 {
            for (caller, stack) in [(1, vec![1]), (2, vec![2]), (1, vec![2, 1])] {
                let place = format!("digit {digit}, slot {caller}, stack {stack:?}");
                let mut built = plan(seed(5, digit, 0), 3, &EPISODES);
                let _ = built.take_choices();
                let mut trigger = sites(digit).pop().expect("a trigger");
                trigger.slot = SlotId(caller);
                trigger.stack = stack.into_iter().map(SlotId).collect();
                let firing = firing_last(&mut built, &[trigger]);
                let (answer, records) = firing.unwrap_or_else(|| panic!("{place}"));
                let slots: BTreeSet<Option<SlotId>> = records.iter().map(|c| c.slot).collect();
                assert_eq!(
                    slots,
                    [Some(SlotId(caller))].into_iter().collect(),
                    "{place}"
                );
                let mut expected = expected(digit);
                if expected.order.is_some() {
                    expected.order = Some(Order::Claim(SlotId(0), task()));
                }
                assert_eq!(answer, expected, "{place}");
                let crashed = matches!(digit, 1 | 5);
                for slot in 0..3 {
                    let dead = built.is_dead(SlotId(slot));
                    assert_eq!(dead, crashed && slot == caller, "{place}: slot {slot}");
                }
                if digit == 5 {
                    let acts = built.between_steps(at(NOW), &[true; 3]);
                    let refill = Between::Refill(SlotId(caller));
                    assert_eq!(acts, [refill, Between::Clock(at(STORED + 1))], "{place}");
                }
            }
        }
        for verb in verbs() {
            let claim = matches!(verb, Verb::Claim(_));
            let mut built = plan(seed(5, 5, 0), 2, &EPISODES);
            let mut holder = Site::new(0, Method::Get, Some(verb.clone())).leased(1);
            holder.first_holder = true;
            let fired = fires_last(&mut built, &[holder]).is_some();
            assert_eq!(fired, !claim, "episode 3 inside {verb:?}");
        }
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
        let ordinals = METHODS.iter().map(|method| *method as usize);
        assert!(ordinals.eq(0..16), "the list holds each method once");
        for method in METHODS {
            assert!(listed(method), "{method:?}");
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
                .chain([Grant::Crash])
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
                assert!(!built.fired(), "digit {digit}");
                let mut built = plan(seed(5, digit, lap), 2, &EPISODES);
                built.kill(SlotId(1), Some(2));
                let trigger = || {
                    let mut site = sites(digit).pop().expect("a trigger");
                    site.first_holder = true;
                    site
                };
                let last = fires_last(&mut built, &[trigger()]);
                assert_eq!(last, None, "digit {digit}: the last live slot");
                assert!(built.between_steps(at(NOW), &[false, false]).is_empty());
                let acts = built.between_steps(at(NOW), &[false, false]);
                assert_eq!(acts, [Between::Refill(SlotId(1))]);
                let answer = fires_last(&mut built, &[trigger()]);
                let grant = answer.map(|answer| answer.grant);
                assert_eq!(
                    grant,
                    Some(Grant::Crash),
                    "digit {digit}: a later occurrence"
                );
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
            for _ in 0..8 {
                let _ = built.between_steps(at(NOW), &[false, false]);
            }
            assert!(!built.is_dead(SlotId(1)), "lap {lap}: 8 steps end a delay");
            let answer = fires_last(&mut built, &[trigger()]).expect("the episode fires");
            assert_eq!(answer.order, Some(Order::Claim(SlotId(1), task())));
        }
    }

    #[test]
    fn an_order_names_either_other_live_slot() {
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
        for (now, moved) in [(STORED - 1, true), (STORED, true), (STORED + 1, false)] {
            let mut built = plan(seed(5, 3, 1), 2, &EPISODES);
            let mut trigger = Site::new(1, Method::Commit, Some(request())).leased(1);
            trigger.stored_expiry = at(STORED);
            trigger.now = at(now);
            let answer = fires_last(&mut built, &[trigger]).expect("the episode fires");
            assert_eq!(answer.clock, moved.then(|| at(STORED + 1)), "now {now}");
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
            let enabled: BTreeSet<Word> = COHORTS[usize::from(cohort)].iter().copied().collect();
            let mut seen = BTreeSet::new();
            let (mut moves, mut fail_befores) = (0, 0);
            let drawable: BTreeSet<Word> = enabled
                .iter()
                .copied()
                .filter(|w| *w != Word::Skew)
                .collect();
            for lap in 0..4 {
                let mut built = plan(seed(cohort, 0, lap), 4, &profile);
                let mut lap_seen = BTreeSet::new();
                for call in 0..6000 {
                    let live: Vec<u16> = (0..4).filter(|s| !built.is_dead(SlotId(*s))).collect();
                    let method = METHODS[call % METHODS.len()];
                    let mut site = Site::new(live[call % live.len()], method, Some(intake()));
                    site.instants = vec![at(NOW + 50)];
                    let answer = built.at_call(&site.ctx());
                    moves += usize::from(answer.clock.is_some());
                    fail_befores += usize::from(answer.grant == Grant::FailBefore);
                    lap_seen.extend(answer.clock.map(|_| Word::Delay));
                    lap_seen.extend(answer.order.map(|_| Word::Reorder));
                    lap_seen.extend(word_of(answer.grant));
                    if call % 5 == 4 {
                        let _ = built.between_steps(at(NOW), &[false; 4]);
                    }
                }
                let place = format!("cohort {cohort}, lap {lap}");
                assert!(lap_seen.is_subset(&enabled), "{place}: {lap_seen:?}");
                assert!(built.landed().is_subset(&enabled), "{place}");
                assert_eq!(lap_seen, drawable, "{place}: every enabled word is drawn");
                seen.extend(lap_seen);
            }
            let delay = enabled.contains(&Word::Delay);
            assert_eq!(moves > 0, delay, "cohort {cohort}: clock moves");
            assert_eq!(
                fail_befores > 0,
                delay,
                "cohort {cohort}: fail-before grants"
            );
            assert_eq!(
                seen, drawable,
                "cohort {cohort}: every enabled word is drawn"
            );
        }
    }

    /// The literal rate denominators of decision 5, in the order the rate draw indexes them.
    const RATES: [u64; 3] = [64, 16, 4];
    /// The literal fill offsets in milliseconds, in the order the offset draw indexes them.
    const FILLS: [i64; 5] = [0, -10_000, 10_000, -45_000, 45_000];

    /// The kind and the low 48 bits of each choice.
    fn low(choices: &[Choice]) -> Vec<(u16, u64)> {
        choices
            .iter()
            .map(|c| (c.kind, c.value & 0xffff_ffff_ffff))
            .collect()
    }

    /// The three draws of the next call, predicted on the twin streams.
    fn predicted(twin: &Streams, rate: u64, slots: u64) -> Vec<(u16, u64)> {
        vec![
            (KIND_CLOCK, below(&twin.clock, 3 * rate)),
            (KIND_ORDER, below(&twin.fault, slots * rate)),
            (KIND_GRANT, below(&twin.fault, 3 * rate)),
        ]
    }

    #[test]
    fn the_draws_of_a_call_follow_their_streams_and_bounds() {
        let all = Profile {
            all_words: true,
            ..NONE
        };
        let crashing = Profile {
            drawn_crashes: true,
            ..NONE
        };
        let mut rates = BTreeSet::new();
        let mut crashed = 0;
        for (cohort, profile) in [
            (0, NONE),
            (0, all),
            (2, EPISODES),
            (3, EPISODES),
            (1, crashing),
        ] {
            for lap in 0..12 {
                let digit = u8::try_from(lap % 8).unwrap();
                let seed = seed(cohort, digit, lap);
                let twin = Streams::new("sim::i6::faults", seed, 4);
                let mut built = plan(seed, 4, &profile);
                let rate = RATES[index(below(&twin.fault, 3))];
                rates.insert(rate);
                let aimed = cohort != 0 && profile.episodes.len() == 4 && (1..=6).contains(&digit);
                let head: Vec<(u16, Option<SlotId>, u64)> = built
                    .take_choices()
                    .iter()
                    .map(|c| (c.kind, c.slot, c.value))
                    .collect();
                let selected = if aimed { u64::from(digit) } else { 0 };
                let expected = [
                    (super::KIND_COHORT, None, u64::from(cohort)),
                    (super::KIND_RATE, None, rate),
                    (super::KIND_EPISODE, None, selected),
                ];
                assert_eq!(head, expected, "seed {seed}");
                let skew = profile.all_words || COHORTS[usize::from(cohort)].contains(&Word::Skew);
                let drawn = FILLS[index(below(&twin.clock, 5))];
                let offset = built.fill_offset(SlotId(1));
                assert_eq!(offset, if skew { drawn } else { 0 }, "seed {seed}");
                let recorded = Choice {
                    kind: super::KIND_OFFSET,
                    slot: Some(SlotId(1)),
                    value: offset.cast_unsigned(),
                };
                assert_eq!(built.take_choices(), [recorded], "seed {seed}");
                for call in 0..200 {
                    let live: Vec<u16> = (0..4).filter(|s| !built.is_dead(SlotId(*s))).collect();
                    let site = Site::new(live[call % live.len()], Method::Get, Some(intake()));
                    let answer = built.at_call(&site.ctx());
                    let mut expected = predicted(&twin, rate, 4);
                    if answer.grant == Grant::Crash {
                        expected.push((super::KIND_REFILL_DELAY, 1 + below(&twin.fault, 8)));
                        crashed += 1;
                    }
                    let found = low(&built.take_choices());
                    assert_eq!(found, expected, "seed {seed}, call {call}");
                    if call % 5 == 4 {
                        let _ = built.between_steps(at(NOW), &[false; 4]);
                        let _ = built.take_choices();
                    }
                }
            }
        }
        assert_eq!(rates.len(), 3, "every rate is drawn");
        assert!(crashed > 0, "a drawn crash draws its refill delay");
    }

    #[test]
    fn the_trace_kinds_and_statuses_are_the_recorded_values() {
        let kinds = [
            (super::KIND_COHORT, 0x0100),
            (super::KIND_RATE, 0x0101),
            (super::KIND_EPISODE, 0x0102),
            (KIND_CLOCK, 0x0110),
            (KIND_ORDER, 0x0111),
            (KIND_GRANT, 0x0112),
            (KIND_FIRED, 0x0113),
            (KIND_MOVE, 0x0114),
            (super::KIND_OFFSET, 0x0120),
            (super::KIND_REFILL_DELAY, 0x0121),
            (KIND_REFILL, 0x0122),
            (KIND_STEP_CLOCK, 0x0123),
            (super::KIND_STOP, 0x0124),
        ];
        for (kind, recorded) in kinds {
            assert_eq!(kind, recorded, "kind {recorded:#06x}");
        }
        assert_eq!([QUIET, ANSWERED, UNCHANGED, EPISODE], [0, 1, 2, 3]);
        assert_eq!(packed(3, (1 << 48) | 5), (3 << 48) | 5);
    }

    #[test]
    fn a_drawn_answer_and_its_records_follow_the_three_draws() {
        let profile = Profile {
            all_words: true,
            ..NONE
        };
        let (mut clocks, mut orders, mut grants) = (0, 0, BTreeSet::new());
        for lap in 0..6 {
            let seed = seed(0, 0, lap);
            let twin = Streams::new("sim::i6::faults", seed, 3);
            let mut built = plan(seed, 3, &profile);
            let rate = RATES[index(below(&twin.fault, 3))];
            let _ = built.take_choices();
            for call in 0..1500 {
                let caller = u16::try_from(call % 3).unwrap();
                let mut site = Site::new(caller, Method::Commit, Some(intake()));
                site.instants = vec![at(NOW + 40)];
                let answer = built.at_call(&site.ctx());
                let [clock, order, grant] =
                    predicted(&twin, rate, 3).try_into().expect("three draws");
                let moved = (clock.1 < 3).then(|| at(NOW + 39 + clock.1));
                let lands = order.1 < 3 && order.1 != u64::from(caller);
                let step = lands.then(|| Order::Step(SlotId(u16::try_from(order.1).unwrap())));
                let granted = match grant.1 {
                    0 => Grant::FailBefore,
                    1 => Grant::ApplyAndFail,
                    _ => Grant::Proceed,
                };
                let expected = Answer {
                    clock: moved,
                    order: step,
                    grant: granted,
                };
                assert_eq!(answer, expected, "seed {seed}, call {call}");
                let statuses = [
                    u64::from(clock.1 < 3),
                    if lands { 1 } else { u64::from(order.1 < 3) * 2 },
                    [1, 1, 2].get(index(grant.1)).copied().unwrap_or(0),
                ];
                let slot = Some(SlotId(caller));
                let mut records: Vec<Choice> = [clock, order, grant]
                    .into_iter()
                    .zip(statuses)
                    .map(|((kind, draw), status)| Choice {
                        kind,
                        slot,
                        value: (status << 48) | draw,
                    })
                    .collect();
                records.extend(moved.map(|target| Choice {
                    kind: KIND_MOVE,
                    slot,
                    value: target.as_millis(),
                }));
                assert_eq!(built.take_choices(), records, "seed {seed}, call {call}");
                built.outcome(SlotId(caller), &Outcome::Done);
                clocks += usize::from(moved.is_some());
                orders += usize::from(step.is_some());
                grants.insert(granted);
            }
        }
        assert!(clocks > 0 && orders > 0, "{clocks} moves, {orders} orders");
        assert_eq!(grants.len(), 3, "each grant form is drawn");
    }

    #[test]
    fn timed_refills_of_one_step_come_in_slot_order() {
        let mut built = plan(seed(1, 0, 0), 3, &NONE);
        built.kill(SlotId(2), Some(2));
        built.kill(SlotId(0), Some(2));
        assert!(built.between_steps(at(NOW), &[false; 3]).is_empty());
        let acts = built.between_steps(at(NOW), &[false; 3]);
        assert_eq!(
            acts,
            [Between::Refill(SlotId(0)), Between::Refill(SlotId(2))]
        );
    }

    #[test]
    fn a_plan_stopped_ahead_of_its_episode_answers_its_trigger_plainly() {
        for digit in 1..=6 {
            let mut built = plan(seed(5, digit, 0), 2, &EPISODES);
            let control = plan(seed(5, digit, 0), 2, &EPISODES);
            assert!(built.stop().is_empty());
            let _ = built.take_choices();
            for site in sites(digit) {
                assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN, "digit {digit}");
            }
            assert!(!built.fired(), "digit {digit}");
            assert_eq!(built.crashes(), 0);
            assert!(built.landed().is_empty(), "digit {digit}");
            assert!(built.take_choices().is_empty(), "digit {digit}");
            assert_eq!(built.fault.next_u128(), control.fault.next_u128());
            assert_eq!(built.clock.next_u128(), control.clock.next_u128());
        }
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn an_outcome_of_a_slot_outside_the_plan_panics() {
        let mut built = plan(seed(1, 0, 0), 2, &NONE);
        built.outcome(SlotId(2), &Outcome::Done);
    }

    #[test]
    #[should_panic(expected = "a fault plan takes one slot at least")]
    fn a_plan_of_no_slot_panics() {
        let _ = plan(seed(1, 0, 0), 0, &NONE);
    }

    #[test]
    #[should_panic(expected = "a profile lists episodes 1 to 4 alone")]
    fn a_profile_that_lists_episode_5_panics() {
        let profile = Profile {
            episodes: &[1, 5],
            ..NONE
        };
        let _ = plan(seed(1, 0, 0), 2, &profile);
    }

    #[test]
    fn episode_2_s_calls_draw_on_their_streams_as_every_call_does() {
        for lap in 0..8 {
            let seed = seed(7, 2, lap);
            let twin = Streams::new("sim::i6::faults", seed, 2);
            let mut built = plan(seed, 2, &EPISODES);
            let rate = RATES[index(below(&twin.fault, 3))];
            let _ = built.take_choices();
            let mut trigger = Site::new(0, Method::Commit, Some(register())).leased(1);
            trigger.stored_expiry = at(STORED);
            let _ = built.at_call(&trigger.ctx());
            let mut expected = vec![(KIND_FIRED, 2)];
            expected.extend(predicted(&twin, rate, 2));
            expected.push((KIND_MOVE, STORED + 1));
            assert_eq!(
                low(&built.take_choices()),
                expected,
                "lap {lap}: the firing call"
            );
            let mut claim = Site::new(1, Method::Get, Some(Verb::Claim(task())));
            claim.stack = vec![SlotId(0), SlotId(1)];
            let retry = Site::new(0, Method::Commit, Some(register())).leased(2);
            for site in [&claim, &claim, &retry] {
                assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN);
                let choices = built.take_choices();
                assert!(choices.iter().all(|c| status(c) == QUIET));
                assert_eq!(low(&choices), predicted(&twin, rate, 2), "lap {lap}");
            }
            let _ = built.between_steps(at(STORED), &[false, false]);
            let _ = built.at_call(&Site::new(1, Method::Get, Some(intake())).ctx());
            let found = low(&draw_choices(&built.take_choices()));
            assert_eq!(
                found,
                predicted(&twin, rate, 2),
                "lap {lap}: after the window"
            );
        }
    }

    #[test]
    fn a_refill_comes_at_its_drawn_step_and_episode_1_at_its_fourth() {
        let profile = Profile {
            drawn_crashes: true,
            ..NONE
        };
        let mut delays = BTreeSet::new();
        let mut refilled = 0;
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
                assert!((1..=super::REFILL_STEPS).contains(&delay), "delay {delay}");
                delays.insert(delay);
                for step in 1..delay {
                    let acts = built.between_steps(at(NOW), &[false, false]);
                    assert!(acts.is_empty(), "step {step}");
                    assert!(built.is_dead(site.slot));
                }
                let acts = built.between_steps(at(NOW), &[false, false]);
                assert_eq!(acts, [Between::Refill(site.slot)], "lap {lap}");
                assert!(!built.is_dead(site.slot));
                refilled += 1;
            }
        }
        assert!(delays.iter().any(|d| *d > 1), "{delays:?}");
        assert!(refilled > 10, "{refilled} refills");
        let mut built = plan(seed(5, 1, 0), 2, &EPISODES);
        let trigger = sites(1).pop().expect("a trigger");
        assert!(fires_last(&mut built, &[trigger]).is_some());
        for _ in 0..3 {
            assert!(built.between_steps(at(NOW), &[false, false]).is_empty());
            assert!(built.is_dead(SlotId(0)));
        }
        let acts = built.between_steps(at(NOW), &[false, false]);
        assert_eq!(acts, [Between::Refill(SlotId(0))]);
    }

    /// A plan of three slots that episode 3 holds at slot 2 and a drawn crash at slot 0, then stopped.
    fn stopped(lap: u64) -> (FaultPlan, Vec<SlotId>) {
        let profile = Profile {
            episodes: &[3],
            drawn_crashes: true,
            all_words: true,
        };
        let mut built = plan(seed(7, 5, lap), 3, &profile);
        let mut holder = Site::new(2, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        assert!(fires_last(&mut built, &[holder]).is_some(), "lap {lap}");
        assert!(
            crash_by_draw(&mut built, 0),
            "lap {lap}: a drawn crash of slot 0"
        );
        let _ = built.take_choices();
        let refills = built.stop();
        (built, refills)
    }

    #[test]
    fn stop_refills_every_dead_slot_and_later_answers_are_plain() {
        for lap in 0..6 {
            let (mut built, refills) = stopped(lap);
            let (control, _) = stopped(lap);
            assert_eq!(refills, [SlotId(0), SlotId(2)]);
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
                let slot = u16::try_from(call % 3).unwrap();
                let mut site = Site::new(slot, METHODS[call % METHODS.len()], Some(dispatch()));
                site.instants = vec![at(NOW + 5)];
                assert_eq!(built.at_call(&site.ctx()), Answer::PLAIN);
            }
            assert!(built.between_steps(at(STORED), &[true; 3]).is_empty());
            assert_eq!(built.fill_offset(SlotId(1)), 0);
            assert!(
                built.take_choices().is_empty(),
                "lap {lap}: a choice after stop"
            );
            assert_eq!(
                built.fault.next_u128(),
                control.fault.next_u128(),
                "lap {lap}"
            );
            assert_eq!(
                built.clock.next_u128(),
                control.clock.next_u128(),
                "lap {lap}"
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
    fn a_commit_that_failed_before_its_effect_waits_for_no_outcome() {
        let refused = || Outcome::Refused(tod_core::ports::record_store::CommitError::Unavailable);
        let mut failed = 0;
        for lap in 0..8 {
            let mut built = plan(seed(2, 0, lap), 2, &NONE);
            for _ in 0..4000 {
                let site = Site::new(0, Method::Commit, Some(intake()));
                match built.at_call(&site.ctx()).grant {
                    Grant::ApplyAndFail => built.outcome(SlotId(0), &refused()),
                    Grant::FailBefore => {
                        built.outcome(SlotId(0), &Outcome::Done);
                        failed += 1;
                    }
                    _ => {}
                }
                let duplicate = built.landed().contains(&Word::Duplicate);
                assert!(!duplicate, "lap {lap}: no commit applied under a fault");
            }
        }
        assert!(failed > 0, "a fail-before grant on a commit");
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
    fn a_duplicate_waits_for_its_own_commit_while_a_nested_one_is_refused() {
        let mut met = false;
        for lap in 0..400 {
            let mut built = plan(seed(6, 0, lap), 2, &NONE);
            let outer = Site::new(0, Method::Commit, Some(intake()));
            let found = (0..4000).any(|_| {
                let answer = built.at_call(&outer.ctx());
                let ordered = answer.order == Some(Order::Step(SlotId(1)));
                if answer.grant == Grant::ApplyAndFail && !ordered {
                    built.outcome(SlotId(0), &Outcome::Done);
                    built.landed.clear();
                }
                answer.grant == Grant::ApplyAndFail && ordered
            });
            if !found {
                continue;
            }
            let mut nested = Site::new(1, Method::Commit, Some(intake()));
            nested.stack = vec![SlotId(0), SlotId(1)];
            let inner =
                (0..4000).any(|_| built.at_call(&nested.ctx()).grant == Grant::ApplyAndFail);
            assert!(inner, "lap {lap}: a nested apply-and-fail commit");
            let refused = tod_core::ports::record_store::CommitError::Unavailable;
            built.outcome(SlotId(1), &Outcome::Refused(refused));
            assert!(
                !built.landed().contains(&Word::Duplicate),
                "the nested commit was refused"
            );
            built.outcome(SlotId(0), &Outcome::Done);
            assert!(
                built.landed().contains(&Word::Duplicate),
                "the outer commit applied"
            );
            met = true;
            break;
        }
        assert!(met, "two apply-and-fail commits wait at once");
    }

    #[test]
    #[should_panic(expected = "a live slot of the plan calls from the top of its stack")]
    fn a_call_from_a_slot_outside_the_plan_panics_after_stop() {
        let mut built = plan(seed(1, 0, 0), 2, &NONE);
        let _ = built.stop();
        let _ = built.at_call(&Site::new(2, Method::Get, Some(intake())).ctx());
    }

    #[test]
    #[should_panic(expected = "a live slot of the plan is filled")]
    fn a_fill_of_a_dead_slot_panics() {
        let mut built = plan(seed(5, 5, 0), 2, &EPISODES);
        let mut holder = Site::new(0, Method::Get, Some(commit_step())).leased(1);
        holder.first_holder = true;
        assert!(fires_last(&mut built, &[holder]).is_some());
        let _ = built.fill_offset(SlotId(0));
    }

    #[test]
    #[should_panic(expected = "a live slot of the plan is filled")]
    fn a_fill_of_a_slot_outside_the_plan_panics() {
        let mut built = plan(seed(3, 0, 0), 2, &NONE);
        let _ = built.fill_offset(SlotId(2));
    }

    #[test]
    fn a_refilled_slot_is_filled_again() {
        let mut built = plan(seed(3, 1, 0), 2, &EPISODES);
        let trigger = sites(1).pop().expect("a trigger");
        assert!(fires_last(&mut built, &[trigger]).is_some());
        for _ in 0..4 {
            let _ = built.between_steps(at(NOW), &[false, false]);
        }
        assert!(
            !built.is_dead(SlotId(0)),
            "the fourth step refills the slot"
        );
        let _ = built.take_choices();
        let offset = built.fill_offset(SlotId(0));
        assert_eq!(built.take_choices()[0].value, offset.cast_unsigned());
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
                let ordered = answer.order == Some(Order::Step(SlotId(1)));
                let spare = built.crashes() < MAX_CRASHES;
                if answer.grant != Grant::Crash || !ordered || !spare {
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
