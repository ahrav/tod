use std::sync::Arc;
use std::time::Duration;

use tod_core::ports::model_access::{
    ModelAccess, ModelRequest, conformance, conformance_calls, conformance_offsets,
};
use tod_core::records::{InstructionVersion, ModelVersion};

use crate::WireModel;
use crate::further::{Case, Event, Harness, Verdict};
use crate::wire::{Outcome, Prices, Provider, TOKEN_BYTES};

pub struct Subject {
    pub model: Arc<dyn ModelAccess>,
    pub provider: Provider,
}

pub type Make<'a> = dyn Fn() -> Subject + Sync + 'a;

pub const BOUND: Duration = Duration::from_millis(1_000);
pub const FIRST: &[u8] = b"Answer in one line.\nWhat holds the queue?";
pub const SECOND: &[u8] = b"Answer in one word.\nIs the store open? yes or no";
pub const CUT: u64 = 20;

#[must_use]
pub fn sound() -> Subject {
    let prices = Prices::default();
    let (provider, line) = Provider::start(prices.clone());
    Subject {
        model: Arc::new(WireModel::new(line, prices, BOUND)),
        provider,
    }
}

#[must_use]
pub fn model(name: &str) -> ModelVersion {
    ModelVersion::new(name).expect("a model name of 1 to 256 bytes")
}

#[must_use]
pub fn rules() -> InstructionVersion {
    InstructionVersion::new("rules-1").expect("a version of 1 to 256 bytes")
}

pub fn arm(provider: &Provider, event: Event) {
    provider.clear();
    if event == Event::Closed {
        return provider.close();
    }
    if let Some(outcome) = outcome(event) {
        provider.next(outcome);
    }
}

#[must_use]
pub const fn outcome(event: Event) -> Option<Outcome> {
    Some(match event {
        Event::Plain | Event::Closed => return None,
        Event::RateLimited => Outcome::Status(429),
        Event::Capacity => Outcome::Status(529),
        Event::TooLong => Outcome::Status(413),
        Event::ServerFailed => Outcome::Status(500),
        Event::Rejected => Outcome::Status(400),
        Event::Denied => Outcome::Status(401),
        Event::NoReply => Outcome::HangUp,
        Event::Refuses => Outcome::Refuse,
        Event::Fills => Outcome::Fill,
        Event::ServedBy(model) => Outcome::ServedBy(model),
        Event::Late(millis) => Outcome::Late(millis),
        Event::OddStop => Outcome::OddStop,
        Event::Overrun => Outcome::Overrun,
    })
}

pub fn judge(subject: &Subject, case: Case, run: u64) -> Verdict {
    let provider = &subject.provider;
    let (cheap, dear, rules) = (model("small"), model("large"), rules());
    let roles = || {
        let requests = provider.requests().into_iter();
        requests.map(|sent| (sent.system, sent.data)).collect()
    };
    let harness = Harness {
        model: &*subject.model,
        arm: &|event| arm(provider, event),
        sends: &|| provider.requests().len(),
        billed: &|| provider.billed().iter().sum(),
        roles: Some(&roles),
        unit: TOKEN_BYTES,
        cheap: &cheap,
        stand_in: "medium",
        dear: &dear,
        rules: &rules,
        run,
    };
    case(&harness)
}

pub fn suites(make: &Make<'_>) {
    let (small, large, rules) = (model("small"), model("large"), rules());
    let first_cuts = [CUT, FIRST.len() as u64];
    let second_cuts = [CUT, SECOND.len() as u64];
    let first = ModelRequest {
        prompt: FIRST,
        breakpoints: &first_cuts,
        model: &small,
        instructions: &rules,
        max_output: 64,
    };
    let second = ModelRequest {
        prompt: SECOND,
        breakpoints: &second_cuts,
        model: &large,
        instructions: &rules,
        max_output: 6,
    };
    let empty = ModelRequest {
        prompt: b"",
        breakpoints: &[],
        ..first
    };

    let one = make();
    conformance(&*one.model, [FIRST, SECOND], 1);
    conformance_calls(&*one.model, [&first, &second], 2);
    conformance_offsets(&*one.model, &first, 3);
    conformance_offsets(&*one.model, &empty, 4);
    conformance(&*one.model, [SECOND, FIRST], 5);
    conformance_calls(&*one.model, [&second, &first], 6);
    conformance_offsets(&*one.model, &second, 7);

    let other = make();
    conformance(&*other.model, [FIRST, SECOND], 1);
    conformance_calls(&*other.model, [&first, &second], 2);
    conformance_offsets(&*other.model, &first, 3);
    conformance_calls(&*one.model, [&first, &second], 8);

    let shared = make();
    std::thread::scope(|scope| {
        for thread in 0..4_u64 {
            let model = &shared.model;
            scope.spawn(move || {
                conformance(&**model, [FIRST, SECOND], 10 + thread);
                conformance_calls(&**model, [&first, &second], 20 + thread);
                conformance_offsets(&**model, &second, 30 + thread);
            });
        }
    });
}

#[cfg(feature = "mutants")]
#[must_use]
pub fn broken(flaw: crate::broken::Flaw) -> Subject {
    let prices = Prices::default();
    let (provider, line) = Provider::start(prices.clone());
    let model = crate::broken::BrokenModel::new(flaw, line, prices, BOUND);
    Subject {
        model: Arc::new(model),
        provider,
    }
}
