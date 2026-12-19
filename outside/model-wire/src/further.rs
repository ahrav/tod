use std::time::{Duration, Instant};

use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, StopReason, Submitted,
};
use tod_core::records::{CorrelationId, Cost, InstructionVersion, ModelVersion, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Plain,
    RateLimited,
    Capacity,
    TooLong,
    ServerFailed,
    NoReply,
    Rejected,
    Denied,
    Refuses,
    Fills,
    ServedBy(&'static str),
    Late(u64),
    OddStop,
    Overrun,
    Closed,
}

pub type Roles = Vec<(Vec<u8>, Vec<u8>)>;

pub struct Harness<'a> {
    pub model: &'a dyn ModelAccess,
    pub arm: &'a (dyn Fn(Event) + Sync),
    pub sends: &'a (dyn Fn() -> usize + Sync),
    pub billed: &'a (dyn Fn() -> u64 + Sync),
    pub roles: Option<&'a (dyn Fn() -> Roles + Sync)>,
    pub unit: u64,
    pub cheap: &'a ModelVersion,
    pub stand_in: &'static str,
    pub dear: &'a ModelVersion,
    pub rules: &'a InstructionVersion,
    pub run: u64,
}

pub type Verdict = Result<(), String>;
type Outcome = Result<ModelAnswer, ModelError>;

macro_rules! ensure {
    ($held:expr, $($text:tt)+) => {
        if !$held {
            return Err(format!($($text)+));
        }
    };
}

pub const PROMPT: &[u8] = b"Answer in one line.\nWhich task holds the lease, and since when?";
pub const CUT: u64 = 20;

impl Harness<'_> {
    fn id(&self, case: u128, n: u128) -> CorrelationId {
        self.id_at(0, case, n)
    }

    fn id_at(&self, millis: u64, case: u128, n: u128) -> CorrelationId {
        let draw = (u128::from(self.run) << 40) | (case << 32) | n;
        CorrelationId::mint(Timestamp::from_millis(millis), draw)
            .expect("a time inside the id range")
    }

    fn request<'r>(&'r self, prompt: &'r [u8], cuts: &'r [u64], limit: u32) -> ModelRequest<'r> {
        ModelRequest {
            prompt,
            breakpoints: cuts,
            model: self.cheap,
            instructions: self.rules,
            max_output: limit,
        }
    }

    fn quote(&self, request: &ModelRequest<'_>) -> Cost {
        let len = request.prompt.len() as u64;
        self.model.quote(request.model, len, request.max_output)
    }

    fn after(&self, event: Event, id: CorrelationId, request: &ModelRequest<'_>) -> Outcome {
        (self.arm)(event);
        self.model.call(id, request)
    }
}

fn class(outcome: &Outcome) -> Option<ModelFault> {
    outcome.as_ref().err().map(ModelError::fault)
}

pub fn a_classes(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 16);
    let rows = [
        (Event::RateLimited, ModelFault::Throttled),
        (Event::Capacity, ModelFault::Overloaded),
        (Event::TooLong, ModelFault::TooLong),
        (Event::ServerFailed, ModelFault::Server),
        (Event::NoReply, ModelFault::Unknown),
        (Event::Rejected, ModelFault::Invalid),
        (Event::Denied, ModelFault::Unauthorized),
    ];
    for (n, (event, want)) in (0..).zip(rows) {
        let got = class(&h.after(event, h.id(1, n), &request));
        ensure!(
            got == Some(want),
            "A: {event:?} is {want:?}, and the call gave {got:?}"
        );
    }
    Ok(())
}

pub fn b_one_attempt(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 16);
    let events = [
        Event::ServerFailed,
        Event::RateLimited,
        Event::NoReply,
        Event::Plain,
    ];
    for (n, event) in (0..).zip(events) {
        let (id, before) = (h.id(2, n), (h.sends)());
        let first = h.after(event, id, &request);
        let sent = (h.sends)() - before;
        ensure!(
            sent == 1,
            "B: a first call behind {event:?} sent {sent} requests"
        );
        let again = class(&h.after(Event::Plain, id, &request));
        let sent = (h.sends)() - before;
        let rule = "B: a later call under the id of a call";
        ensure!(
            again == Some(ModelFault::Invalid),
            "{rule} behind {event:?} gave {again:?}"
        );
        ensure!(sent == 1, "{rule} behind {event:?} sent a request");
        drop(first);
    }
    Ok(())
}

pub fn c_stops(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 2);
    let quote = h.quote(&request);
    let rows = [
        (Event::Refuses, StopReason::Refused),
        (Event::Fills, StopReason::OutputLimit),
    ];
    for (n, (event, want)) in (0..).zip(rows) {
        match h.after(event, h.id(3, n), &request) {
            Ok(answer) => {
                let stop = answer.stop;
                ensure!(
                    stop == want,
                    "C: {event:?} stops as {want:?}, and it gave {stop:?}"
                );
                ensure!(answer.cost <= quote, "C: {event:?} costs at most its quote");
            }
            Err(error) => return Err(format!("C: {event:?} is an answer, and it gave {error:?}")),
        }
    }
    Ok(())
}

pub fn d_served_model(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 16);
    let quote = h.quote(&request);
    match h.after(Event::ServedBy(h.stand_in), h.id(4, 0), &request) {
        Ok(answer) => {
            let served = answer.model.as_str();
            let rule = "D: an answer of another model";
            ensure!(
                served == h.stand_in,
                "{rule} names {}, and it named {served}",
                h.stand_in
            );
            ensure!(
                answer.cost <= quote,
                "{rule} costs {:?} above {quote:?}",
                answer.cost
            );
            Ok(())
        }
        Err(error) => Err(format!("D: another model's answer gave {error:?}")),
    }
}

pub fn e_cost_is_the_bill(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 16);
    let events = [Event::Plain, Event::Refuses, Event::Plain, Event::Fills];
    for (n, event) in (0..).zip(events) {
        let before = (h.billed)();
        let answer = h.after(event, h.id(5, n), &request);
        let billed = (h.billed)() - before;
        let cost = answer.as_ref().map(|answer| answer.cost.billionths()).ok();
        let rule = "E: an answer's cost is the provider's bill";
        ensure!(
            cost == Some(billed),
            "{rule}: {event:?} billed {billed} and cost {cost:?}"
        );
    }
    Ok(())
}

pub fn f_charges(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 4);
    let events = [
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
        Event::ServedBy(h.stand_in),
        Event::OddStop,
        Event::Overrun,
    ];
    for (n, event) in (0..).zip(events.into_iter().cycle().take(26)) {
        let model = if n < 13 { h.cheap } else { h.dear };
        let request = ModelRequest { model, ..request };
        let hold = h.quote(&request);
        let before = (h.billed)();
        let charge = match h.after(event, h.id(6, n), &request) {
            Ok(answer) => answer.cost,
            Err(error) => error.fault().charge(hold),
        };
        let billed = (h.billed)() - before;
        let rule =
            format!("F: behind {event:?} the provider billed {billed}, the hold is {hold:?}");
        ensure!(
            charge <= hold,
            "{rule} and the call charges {charge:?} above it"
        );
        let owed = billed.min(hold.billionths());
        ensure!(
            owed <= charge.billionths(),
            "{rule} and the call charges {charge:?}"
        );
    }
    Ok(())
}

pub fn g_roles(h: &Harness<'_>) -> Verdict {
    let Some(roles) = h.roles else {
        return Err("G: the adapter shows no roles".to_owned());
    };
    let len = PROMPT.len() as u64;
    let (rules, data) = PROMPT.split_at(CUT as usize);
    let shapes: [(&[u64], &[u8]); 8] = [
        (&[CUT, len], rules),
        (&[CUT, 30, len], rules),
        (&[0, len], b""),
        (&[], b""),
        (&[len, 0], b""),
        (&[CUT, len + 1], b""),
        (&[len + 1, 0], b""),
        (&[CUT, 30, 25, len], b""),
    ];
    for (n, (cuts, want)) in (0..).zip(shapes) {
        let request = h.request(PROMPT, cuts, 16);
        let _ = h.after(Event::Plain, h.id(7, n), &request);
        let Some((instructions, rest)) = roles().pop() else {
            return Err(format!("G: offsets {cuts:?} reached no provider"));
        };
        let whole = [instructions.as_slice(), rest.as_slice()].concat();
        let rule = format!("G: under offsets {cuts:?}");
        let got = String::from_utf8_lossy(&instructions);
        ensure!(
            instructions == want,
            "{rule} the instruction role went to {got:?}"
        );
        ensure!(whole == PROMPT, "{rule} the provider received other bytes");
        ensure!(want.is_empty() || rest == data, "{rule} the data differs");
    }
    Ok(())
}

pub fn h_quote_is_pure(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 16);
    let (first, before) = (h.quote(&request), (h.sends)());
    for _ in 0..50 {
        ensure!(
            h.quote(&request) == first,
            "H: two quotes of equal arguments differ"
        );
    }
    let sent = (h.sends)() - before;
    ensure!(sent == 0, "H: 50 quotes sent {sent} requests");
    let events = [
        Event::RateLimited,
        Event::ServerFailed,
        Event::Refuses,
        Event::ServedBy(h.stand_in),
        Event::Plain,
    ];
    for (n, event) in (0..).zip(events) {
        let _ = h.after(event, h.id(8, n), &request);
        let quote = h.quote(&request);
        ensure!(
            quote == first,
            "H: behind {event:?} the quote is {quote:?}, before {first:?}"
        );
    }
    Ok(())
}

pub fn i_sizes(h: &Harness<'_>) -> Verdict {
    let long = vec![b'q'; 6 << 20];
    let lens = [0, 1, 2, 3, 4, 5, 7, 9, 4095, 4096, 4097, long.len()];
    let mut n = 0;
    for model in [h.cheap, h.dear] {
        for len in lens {
            for limit in [1, 3, 64] {
                for event in [Event::Fills, Event::Plain] {
                    let prompt = &long[..len];
                    let cuts = [(len as u64).min(2), len as u64];
                    let request = ModelRequest {
                        model,
                        ..h.request(prompt, &cuts, limit)
                    };
                    let quote = h.quote(&request);
                    n += 1;
                    let rule = format!("I: {len} bytes, a limit of {limit}, {event:?}");
                    match h.after(event, h.id(9, n), &request) {
                        Ok(answer) => {
                            let cost = answer.cost;
                            ensure!(cost <= quote, "{rule}: the cost {cost:?} passes {quote:?}");
                        }
                        Err(error) => return Err(format!("{rule}: {error:?}")),
                    }
                }
            }
        }
    }
    Ok(())
}

pub fn j_overlap(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 16);
    let (id, before) = (h.id(10, 0), (h.sends)());
    (h.arm)(Event::Plain);
    let outcomes: Vec<Outcome> = std::thread::scope(|scope| {
        let calls: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| h.model.call(id, &request)))
            .collect();
        let joined = calls.into_iter().map(|call| call.join());
        joined
            .map(|outcome| outcome.expect("a call returns"))
            .collect()
    });
    let sent = (h.sends)() - before;
    let answered = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
    let spent = outcomes
        .iter()
        .filter(|outcome| class(outcome) == Some(ModelFault::Invalid));
    let spent = spent.count();
    let rule = "J: of eight overlapping calls under one fresh id";
    ensure!(sent == 1, "{rule} {sent} were sent");
    ensure!(
        (answered, spent) == (1, 7),
        "{rule} {answered} answered and {spent} gave Invalid"
    );

    let (slow, before) = (h.id(10, 1), (h.sends)());
    (h.arm)(Event::Late(400));
    let waited = std::thread::scope(|scope| {
        let first = scope.spawn(|| h.model.call(slow, &request));
        std::thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        let later = class(&h.model.call(slow, &request));
        let waited = start.elapsed();
        let _ = first.join();
        (later, waited)
    });
    (h.arm)(Event::Plain);
    let sent = (h.sends)() - before;
    let rule = "J: a call under a spent id whose first call is under way";
    ensure!(
        waited.0 == Some(ModelFault::Invalid),
        "{rule} gave {:?}",
        waited.0
    );
    ensure!(
        waited.1 < Duration::from_millis(150),
        "{rule} took {:?}",
        waited.1
    );
    ensure!(sent == 1, "{rule} sent a request");
    Ok(())
}

pub fn k_many_ids(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = h.request(PROMPT, &cuts, 16);
    (h.arm)(Event::Plain);
    for n in 0..300 {
        let first = h.model.call(h.id(11, n), &request);
        ensure!(first.is_ok(), "K: fresh id {n} of 300 gave {first:?}");
    }
    for n in 0..300 {
        let again = class(&h.model.call(h.id(11, n), &request));
        ensure!(
            again == Some(ModelFault::Invalid),
            "K: spent id {n} of 300 gave {again:?}"
        );
    }
    let later = h.model.call(h.id_at(1, 11, 0), &request);
    let rule = "K: an id that differs from a spent one in the time part alone";
    ensure!(later.is_ok(), "{rule} gave {later:?}");
    for n in 0..300 {
        let first = h.model.submit(h.id(12, n), PROMPT);
        ensure!(
            first == Ok(Submitted::New),
            "K: submitted id {n} of 300 gave {first:?}"
        );
    }
    for n in 0..300 {
        let again = h.model.submit(h.id(12, n), PROMPT);
        let rule = "K: a repeat of submitted id";
        ensure!(
            again == Ok(Submitted::Duplicate),
            "{rule} {n} of 300 gave {again:?}"
        );
    }
    Ok(())
}

pub fn l_counts(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    for (n, limit) in (0..).zip([64, 16, 5, 2]) {
        let request = h.request(PROMPT, &cuts, limit);
        let event = if n == 0 { Event::Fills } else { Event::Plain };
        let answer = h.after(event, h.id(13, n), &request);
        let answer = answer.map_err(|error| format!("L: a limit of {limit} gave {error:?}"))?;
        let usage = answer.usage;
        let units = |bytes: usize| (bytes as u64).div_ceil(h.unit);
        let rule = format!("L: under a limit of {limit} the counts {usage:?}");
        let bytes = answer.output.len();
        ensure!(
            usage.output == units(bytes),
            "{rule} differ from an output of {bytes} bytes"
        );
        ensure!(
            usage.input == units(PROMPT.len()),
            "{rule} differ from the prompt's length"
        );
        ensure!(
            usage.cached <= usage.input,
            "{rule} hold more cached than input"
        );
        ensure!(usage.output <= u64::from(limit), "{rule} pass the limit");
    }
    Ok(())
}

pub fn m_unpriced(h: &Harness<'_>) -> Verdict {
    let unpriced = ModelVersion::new("a-model-no-table-holds").expect("a model name");
    let cuts = [CUT, PROMPT.len() as u64];
    let request = ModelRequest {
        model: &unpriced,
        ..h.request(PROMPT, &cuts, 16)
    };
    let (quote, before) = (h.quote(&request), (h.sends)());
    ensure!(
        quote == Cost::from_billionths(0),
        "M: a model with no price quotes {quote:?}"
    );
    let id = h.id(14, 0);
    let first = class(&h.after(Event::Plain, id, &request));
    let again = class(&h.after(Event::Plain, id, &h.request(PROMPT, &cuts, 16)));
    let sent = (h.sends)() - before;
    let invalid = Some(ModelFault::Invalid);
    ensure!(
        first == invalid,
        "M: a call for a model with no price gave {first:?}"
    );
    ensure!(
        again == invalid,
        "M: a later call under that id gave {again:?}"
    );
    ensure!(sent == 0, "M: the two calls sent {sent} requests");
    Ok(())
}

fn side(h: &Harness<'_>, case: u128, event: Event, want: ModelFault) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = ModelRequest {
        model: h.dear,
        ..h.request(PROMPT, &cuts, 4)
    };
    let got = h.after(event, h.id(case, 0), &request);
    let got = got.map(|answer| (answer.stop, answer.cost));
    let got = got.map_err(|error| error.fault());
    ensure!(
        got == Err(want),
        "{event:?} is {want:?}, and the call gave {got:?}"
    );
    Ok(())
}

pub fn n_over_bill(h: &Harness<'_>) -> Verdict {
    side(h, 15, Event::Overrun, ModelFault::Server)
}

pub fn p_odd_stop(h: &Harness<'_>) -> Verdict {
    side(h, 16, Event::OddStop, ModelFault::Unknown)
}

pub fn q_closed_line(h: &Harness<'_>) -> Verdict {
    side(h, 17, Event::Closed, ModelFault::Overloaded)
}

pub type Case = fn(&Harness<'_>) -> Verdict;

pub const CASES: [(&str, Case); 12] = [
    ("A classes", a_classes),
    ("B one attempt", b_one_attempt),
    ("C stops", c_stops),
    ("D another model", d_served_model),
    ("E the bill", e_cost_is_the_bill),
    ("F charges", f_charges),
    ("G roles", g_roles),
    ("H a pure quote", h_quote_is_pure),
    ("I sizes", i_sizes),
    ("J overlap", j_overlap),
    ("K many ids", k_many_ids),
    ("L counts", l_counts),
];

pub const SIDES: [(&str, Case); 4] = [
    ("M no price", m_unpriced),
    ("N a bill above the quote", n_over_bill),
    ("P an odd stop word", p_odd_stop),
    ("Q a closed line", q_closed_line),
];

#[cfg(billed_cost)]
pub fn r_bill_whole(h: &Harness<'_>) -> Verdict {
    let cuts = [CUT, PROMPT.len() as u64];
    let request = ModelRequest {
        model: h.dear,
        ..h.request(PROMPT, &cuts, 4)
    };
    let quote = h.quote(&request).billionths();
    let before = (h.billed)();
    let got = h.after(Event::Overrun, h.id(18, 0), &request);
    let billed = (h.billed)() - before;
    let rule = format!("R: the provider billed {billed} under a quote of {quote}");
    ensure!(
        billed > quote,
        "{rule}, so the reply plays no bill above it"
    );
    let reported = match &got {
        Ok(answer) => Some(answer.cost.billionths()),
        Err(error) => error.cost().map(Cost::billionths),
    };
    ensure!(
        reported == Some(billed),
        "{rule} and the call reports {reported:?}"
    );
    Ok(())
}

#[cfg(billed_cost)]
pub const RULED: [(&str, Case); 1] = [("R a bill reported whole", r_bill_whole)];
