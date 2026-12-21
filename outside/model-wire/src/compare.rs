use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::mpsc;

use tod_core::ports::model_access::{
    AnswerShape, InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault,
    ModelRequest, StopReason,
};
use tod_core::records::{CorrelationId, Cost, ModelVersion, Timestamp};

use crate::further::Event;
use crate::rig;
use crate::wire::{
    Job, Line, Provider, STOP_END, STOP_LIMIT, STOP_REFUSAL, WireReply, WireRequest, tokens,
};

pub const REFERENCE_SEED: u64 = 11;

pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub const fn new(seed: u64, number: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ number.wrapping_mul(0xbf58_476d_1ce4_e5b9))
    }

    pub const fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    pub const fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[usize::try_from(self.below(items.len() as u64)).unwrap_or(0)]
    }
}

pub enum Behind {
    Scripted(Provider),
    Bridge(Arc<InMemoryModelAccess>),
}

pub struct Compared {
    pub model: Arc<dyn ModelAccess>,
    pub behind: Behind,
}

pub fn arm_stand_in(stand_in: &InMemoryModelAccess, event: Event) {
    let fail = |class| stand_in.fail_next(ModelError::new(class, "scripted"));
    let shape = |stop, served_by| {
        stand_in.shape_next(AnswerShape {
            stop,
            served_by,
            cached: None,
        });
    };
    match event {
        Event::RateLimited => fail(ModelFault::Throttled),
        Event::Capacity => fail(ModelFault::Overloaded),
        Event::TooLong => fail(ModelFault::TooLong),
        Event::ServerFailed => fail(ModelFault::Server),
        Event::NoReply => fail(ModelFault::Unknown),
        Event::Rejected => fail(ModelFault::Invalid),
        Event::Denied => fail(ModelFault::Unauthorized),
        Event::Refuses => shape(Some(StopReason::Refused), None),
        Event::Fills => shape(Some(StopReason::OutputLimit), None),
        Event::ServedBy(model) => shape(None, Some(rig::model(model))),
        Event::Plain | Event::Late(_) | Event::OddStop | Event::Overrun | Event::Closed => {}
    }
}

const fn status_of(class: ModelFault) -> Option<u16> {
    match class {
        ModelFault::Throttled => Some(429),
        ModelFault::Overloaded => Some(529),
        ModelFault::TooLong => Some(413),
        ModelFault::Server => Some(500),
        ModelFault::Invalid => Some(400),
        ModelFault::Unauthorized => Some(401),
        ModelFault::Unknown => None,
    }
}

fn bridged(inner: &InMemoryModelAccess, serial: u128, sent: &WireRequest) -> Option<WireReply> {
    let prompt = [sent.system.as_slice(), sent.data.as_slice()].concat();
    let model = ModelVersion::new(&sent.model).ok()?;
    let rules = rig::rules();
    let request = ModelRequest {
        prompt: &prompt,
        breakpoints: &sent.marks,
        model: &model,
        instructions: &rules,
        max_output: sent.max_tokens,
    };
    let id = CorrelationId::mint(Timestamp::from_millis(7), serial)?;
    match inner.call(id, &request) {
        Ok(answer) => Some(WireReply {
            status: 200,
            model: answer.model.as_str().to_owned(),
            stop: match answer.stop {
                StopReason::End => STOP_END,
                StopReason::OutputLimit => STOP_LIMIT,
                StopReason::Refused => STOP_REFUSAL,
            }
            .to_owned(),
            input_tokens: tokens(prompt.len() as u64),
            cached_tokens: 0,
            output_tokens: tokens(answer.output.len() as u64),
            output: answer.output,
        }),
        Err(error) => status_of(error.fault()).map(WireReply::status),
    }
}

#[must_use]
pub fn bridge() -> (Arc<InMemoryModelAccess>, Line) {
    let inner = Arc::new(InMemoryModelAccess::new(REFERENCE_SEED));
    let (line, jobs) = mpsc::channel::<Job>();
    let served = Arc::clone(&inner);
    std::thread::spawn(move || {
        for (serial, job) in (1..).zip(jobs) {
            if let Some(reply) = bridged(&served, serial, &job.request) {
                let _ = job.reply.send(reply);
            }
        }
    });
    (inner, line)
}

#[derive(Default)]
pub struct Totals {
    pub sequences: u64,
    pub differing_sequences: u64,
    pub answers: u64,
    pub differing: u64,
    pub declared: u64,
    pub kinds: BTreeMap<String, u64>,
}

const LONG: &[u8] = &[b'w'; 200];
const PROMPTS: [&[u8]; 5] = [b"", b"hello", rig::FIRST, rig::SECOND, LONG];
const MODELS: [&str; 4] = ["small", "large", "medium", "nameless"];
const LIMITS: [u32; 3] = [1, 6, 64];
const EVENTS: [Event; 18] = [
    Event::Plain,
    Event::Plain,
    Event::Plain,
    Event::Plain,
    Event::Plain,
    Event::Plain,
    Event::Plain,
    Event::Plain,
    Event::RateLimited,
    Event::Capacity,
    Event::TooLong,
    Event::ServerFailed,
    Event::NoReply,
    Event::Rejected,
    Event::Denied,
    Event::Refuses,
    Event::Fills,
    Event::ServedBy("medium"),
];

fn offsets(shape: u64, len: u64) -> Vec<u64> {
    let cut = len.min(20);
    match shape {
        0 => vec![cut, len],
        1 => Vec::new(),
        2 => vec![len, 0],
        3 => vec![len.min(1), len + 1],
        4 => vec![len, len],
        5 => vec![0, len],
        _ => vec![cut, cut + (len - cut) / 2, len],
    }
}

fn read(
    event: Event,
    outcome: &Result<ModelAnswer, ModelError>,
    quote: Cost,
    whole: Option<u64>,
) -> String {
    let answer = match outcome {
        Ok(answer) => answer,
        Err(error) => return format!("fault {:?}", error.fault()),
    };
    let within = answer.cost <= quote;
    let usage = answer.usage;
    if let Some(unit) = whole {
        let (input, output) = (usage.input.div_ceil(unit), usage.output.div_ceil(unit));
        let (bytes, model, stop) = (&answer.output, answer.model.as_str(), answer.stop);
        return format!("answer {bytes:?} {model} {stop:?} {input} {output} within={within}");
    }
    let detail = match event {
        Event::Refuses | Event::Fills => format!("{:?}", answer.stop),
        Event::ServedBy(_) => answer.model.as_str().to_owned(),
        _ => String::new(),
    };
    let counts = usage.cached <= usage.input;
    format!("answer {detail} within={within} counts={counts}")
}

struct Walk<'a> {
    subject: &'a Compared,
    reference: InMemoryModelAccess,
    rng: Rng,
    base: u128,
    fresh: u128,
    called: Vec<CorrelationId>,
    quotes: HashMap<(u64, u64, u32), (Cost, Cost)>,
}

impl Walk<'_> {
    fn mint(&self, millis: u64, n: u128) -> CorrelationId {
        CorrelationId::mint(Timestamp::from_millis(millis), self.base | n)
            .expect("a time inside the id range")
    }

    fn id(&mut self, known_in: u64) -> CorrelationId {
        if self.rng.below(known_in) == 0 {
            let ids = [self.mint(0, 1), self.mint(0, 2), self.mint(1, 1)];
            self.rng.pick(&ids)
        } else {
            self.fresh += 1;
            self.mint(0, self.fresh)
        }
    }

    fn submit(&mut self) -> (String, String, bool) {
        let id = self.id(2);
        let payload = self.rng.pick(&[b"a".as_slice(), b"bb"]);
        let ours = self.subject.model.submit(id, payload);
        let theirs = self.reference.submit(id, payload);
        let text = |answer: Result<_, tod_core::port_error::PortError>| {
            format!("submit {:?}", answer.map_err(|error| error.kind()))
        };
        (text(ours), text(theirs), false)
    }

    fn quote(&mut self) -> (String, String, bool) {
        let m = self.rng.pick(&[0, 0, 0, 1, 1, 1, 2, 3]);
        let len = self.rng.pick(&[0, 1, 5, 41, 200, 4097]);
        let limit = self.rng.pick(&LIMITS);
        let model = rig::model(MODELS[m as usize]);
        let ours = self.subject.model.quote(&model, len, limit);
        let theirs = self.reference.quote(&model, len, limit);
        let first = *self.quotes.entry((m, len, limit)).or_insert((ours, theirs));
        let text = |same| format!("quote equal to the first: {same}");
        (text(first.0 == ours), text(first.1 == theirs), false)
    }

    fn call(&mut self, bridge: bool) -> (String, String, bool) {
        let id = self.id(3);
        let prompt = self.rng.pick(&PROMPTS);
        let cuts = offsets(self.rng.below(7), prompt.len() as u64);
        let m = self.rng.pick(&[0, 0, 0, 0, 1, 1, 1, 3]);
        let limit = self.rng.pick(&LIMITS);
        let (model, rules) = (rig::model(MODELS[m]), rig::rules());
        let fresh = !self.called.contains(&id);
        let event = self.rng.pick(&EVENTS);
        let event = if fresh && m != 3 { event } else { Event::Plain };
        if fresh {
            self.called.push(id);
        }
        let request = ModelRequest {
            prompt,
            breakpoints: &cuts,
            model: &model,
            instructions: &rules,
            max_output: limit,
        };
        let len = prompt.len() as u64;
        let subject = &self.subject.model;
        let quotes = (
            subject.quote(&model, len, limit),
            self.reference.quote(&model, len, limit),
        );
        arm_stand_in(&self.reference, event);
        match &self.subject.behind {
            Behind::Scripted(provider) => rig::arm(provider, event),
            Behind::Bridge(inner) => arm_stand_in(inner, event),
        }
        let ours = read(
            event,
            &subject.call(id, &request),
            quotes.0,
            bridge.then_some(1),
        );
        let theirs = self.reference.call(id, &request);
        let theirs = read(event, &theirs, quotes.1, bridge.then_some(4));
        (ours, theirs, m == 3)
    }
}

pub fn run(seed: u64, sequences: u64, bridge: bool, make: &dyn Fn() -> Compared) -> Totals {
    let mut totals = Totals::default();
    for number in 0..sequences {
        let subject = make();
        let mut walk = Walk {
            subject: &subject,
            reference: InMemoryModelAccess::new(REFERENCE_SEED),
            rng: Rng::new(seed, number),
            base: (u128::from(seed & 0xff_ffff) << 56) | (u128::from(number) << 24),
            fresh: 16,
            called: Vec::new(),
            quotes: HashMap::new(),
        };
        let mut differs = false;
        for _ in 0..12 + walk.rng.below(29) {
            let (ours, theirs, declared) = match walk.rng.below(10) {
                0 | 1 => walk.submit(),
                2 | 3 => walk.quote(),
                _ => walk.call(bridge),
            };
            totals.answers += 1;
            if declared {
                totals.declared += 1;
            } else if ours != theirs {
                totals.differing += 1;
                differs = true;
                let kind = format!("in-memory: {theirs} | subject: {ours}");
                *totals.kinds.entry(kind).or_default() += 1;
            }
        }
        totals.sequences += 1;
        totals.differing_sequences += u64::from(differs);
    }
    totals
}
