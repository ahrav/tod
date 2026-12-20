use std::collections::HashSet;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tod_core::port_error::PortError;
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, StopReason, Submitted, Usage,
};
use tod_core::records::{CorrelationId, Cost, ModelVersion};

#[cfg(feature = "mutants")]
pub mod broken;
pub mod compare;
pub mod further;
pub mod rig;
pub mod wire;

use wire::{
    Job, Line, MAX_MARKS, Prices, STOP_END, STOP_LIMIT, STOP_REFUSAL, WireReply, WireRequest,
    tokens,
};

#[derive(Default)]
struct Seen {
    submitted: HashSet<CorrelationId>,
    spent: HashSet<CorrelationId>,
}

pub struct WireModel {
    line: Line,
    prices: Prices,
    bound: Duration,
    seen: Mutex<Seen>,
}

impl WireModel {
    #[must_use]
    pub fn new(line: Line, prices: Prices, bound: Duration) -> Self {
        Self {
            line,
            prices,
            bound,
            seen: Mutex::default(),
        }
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[must_use]
pub fn in_shape(prompt_len: u64, breakpoints: &[u64]) -> bool {
    let rising = breakpoints.windows(2).all(|pair| pair[0] <= pair[1]);
    let inside = breakpoints.iter().all(|&offset| offset <= prompt_len);
    !breakpoints.is_empty() && rising && inside
}

#[must_use]
pub fn encode(request: &ModelRequest<'_>) -> WireRequest {
    let prompt = request.prompt;
    let offsets = request.breakpoints;
    let (cut, marks) = if in_shape(prompt.len() as u64, offsets) {
        let cut = usize::try_from(offsets[0]).unwrap_or(prompt.len());
        let marks = if offsets.len() > MAX_MARKS {
            let tail = &offsets[offsets.len() - (MAX_MARKS - 1)..];
            [&offsets[..1], tail].concat()
        } else {
            offsets.to_vec()
        };
        (cut, marks)
    } else {
        (0, Vec::new())
    };
    WireRequest {
        model: request.model.as_str().to_owned(),
        system: prompt[..cut].to_vec(),
        data: prompt[cut..].to_vec(),
        marks,
        max_tokens: request.max_output,
    }
}

#[must_use]
pub fn greatest_bill(
    prices: &Prices,
    model: &str,
    prompt_len: u64,
    max_output: u32,
) -> Option<u64> {
    let mut price = prices.of(model)?;
    let (mut input, mut output) = (price.input, price.output);
    for _ in 0..prices.0.len() {
        let Some(next) = price.falls_to.and_then(|model| prices.of(model)) else {
            break;
        };
        input = input.max(next.input);
        output = output.max(next.output);
        price = next;
    }
    let sum = u128::from(tokens(prompt_len)) * u128::from(input)
        + u128::from(max_output) * u128::from(output);
    Some(u64::try_from(sum).unwrap_or(u64::MAX))
}

#[must_use]
pub const fn fault_of(status: u16) -> ModelFault {
    match status {
        429 => ModelFault::Throttled,
        529 => ModelFault::Overloaded,
        413 => ModelFault::TooLong,
        500 => ModelFault::Server,
        400 | 404 => ModelFault::Invalid,
        401..=403 => ModelFault::Unauthorized,
        _ => ModelFault::Unknown,
    }
}

fn fault(class: ModelFault, detail: &str) -> ModelError {
    ModelError::new(class, detail)
}

#[cfg(billed_cost)]
pub(crate) fn billed(error: ModelError, bill: Option<u64>) -> ModelError {
    match bill {
        Some(bill) => error.with_cost(Cost::from_billionths(bill)),
        None => error,
    }
}

#[cfg(not(billed_cost))]
pub(crate) fn billed(error: ModelError, _bill: Option<u64>) -> ModelError {
    error
}

fn answer_of(
    prices: &Prices,
    request: &ModelRequest<'_>,
    quote: u64,
    reply: WireReply,
) -> Result<ModelAnswer, ModelError> {
    if reply.status != 200 {
        let detail = format!("the provider answered status {}", reply.status);
        return Err(fault(fault_of(reply.status), &detail));
    }
    let stop = match reply.stop.as_str() {
        STOP_END => StopReason::End,
        STOP_LIMIT => StopReason::OutputLimit,
        STOP_REFUSAL => StopReason::Refused,
        _ => {
            return Err(fault(
                ModelFault::Unknown,
                "the reply's stop word is unknown",
            ));
        }
    };
    let Ok(model) = ModelVersion::new(&reply.model) else {
        return Err(fault(ModelFault::Unknown, "the reply names no model"));
    };
    let usage = Usage {
        input: reply.input_tokens,
        cached: reply.cached_tokens,
        output: reply.output_tokens,
    };
    let counted = usage.output == tokens(reply.output.len() as u64)
        && usage.output <= u64::from(request.max_output)
        && usage.input == tokens(request.prompt.len() as u64)
        && usage.cached <= usage.input;
    let bill = prices.bill(&reply.model, usage.input, usage.cached, usage.output);
    match bill {
        Some(bill) if counted && bill <= quote => Ok(ModelAnswer {
            output: reply.output,
            model,
            usage,
            cost: Cost::from_billionths(bill),
            stop,
        }),
        _ => {
            let error = fault(
                ModelFault::Server,
                "the reply's counts or its bill pass the request's bounds",
            );
            Err(billed(error, bill))
        }
    }
}

impl ModelAccess for WireModel {
    fn submit(&self, correlation: CorrelationId, _request: &[u8]) -> Result<Submitted, PortError> {
        if self.seen().submitted.insert(correlation) {
            Ok(Submitted::New)
        } else {
            Ok(Submitted::Duplicate)
        }
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        let bill = greatest_bill(&self.prices, model.as_str(), prompt_len, max_output);
        Cost::from_billionths(bill.unwrap_or(0))
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        if !self.seen().spent.insert(correlation) {
            return Err(fault(ModelFault::Invalid, "the correlation id is spent"));
        }
        let (asked, len) = (request.model.as_str(), request.prompt.len() as u64);
        let Some(quote) = greatest_bill(&self.prices, asked, len, request.max_output) else {
            return Err(fault(
                ModelFault::Invalid,
                "the price table lacks the model",
            ));
        };
        let (reply, replies) = mpsc::channel();
        let job = Job {
            request: encode(request),
            reply,
        };
        if self.line.send(job).is_err() {
            return Err(fault(
                ModelFault::Overloaded,
                "the provider's line is closed",
            ));
        }
        match replies.recv_timeout(self.bound) {
            Ok(reply) => answer_of(&self.prices, request, quote, reply),
            Err(RecvTimeoutError::Timeout) => {
                Err(fault(ModelFault::Unknown, "no reply inside the bound"))
            }
            Err(RecvTimeoutError::Disconnected) => Err(fault(
                ModelFault::Unknown,
                "the provider closed the reply's channel",
            )),
        }
    }
}
