#![forbid(unsafe_code)]

mod attempts;
mod budget;
mod child;
mod ended;
mod form;

use std::collections::BTreeSet;
use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::json;
use tod_core::port_error::PortError;
use tod_core::ports::clock::Clock;
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, ProviderRequest, Submitted,
    Usage,
};
use tod_core::records::{CorrelationId, Cost, ModelVersion};

pub use attempts::{Attempts, LIVE_ATTEMPTS, REAP_MS};
use budget::Budget;
pub use child::{ChildClient, fits_model, fits_region};
pub use ended::MAX_ANSWER_LEN;
use ended::{Object, Part};

/// The user turn's text where a prompt holds no data byte.
const EMPTY_TURN: &str = "(no data)";

/// `quote` allows `TOKENS_A_BYTE` input tokens for each byte. A public reading counts 13 tokens for a text of 10 bytes.
/// By that page the service brings a text into another form ahead of its count, which can be up to three times as long.
/// No bound of the provider covers every body, so the service can count more.
const TOKENS_A_BYTE: u64 = 3;

/// `ModelCli` calls `attempt` at most once for each `call` or `forward` and turns the returned `Exchange` into a
/// `ModelAnswer` or a `ModelError`.
pub trait Client: Send + Sync {
    /// An implementation must send `body` unchanged, at most once, and must return `Ending::NotStarted` or
    /// `Ending::Held` only where it sent nothing.
    /// An implementation may return `Ending::Exited(252)` or `Ending::Exited(253)` only when it can show that its
    /// client sent nothing and that the provider charged zero for the request.
    ///
    /// `ModelCli` waits for `attempt` to return, so an implementation must return within a deadline of its own and
    /// must report `Ending::Killed` if the implementation terminates the client at that deadline and receives no exit
    /// status.
    fn attempt(&self, region: &str, model: &ModelVersion, body: &[u8]) -> Exchange;
}

/// The result of one `Client::attempt`. `ModelCli` passes `output` to `ended::answer` for `Ending::Exited(0)`. It
/// passes `ending` and `&error` to `ended::fault` when `ending` differs from `Ending::Exited(0)` or `ended::answer`
/// returns `None`.
#[derive(Clone)]
pub struct Exchange {
    /// `ModelCli::exchange` passes `output` to `ended::answer` only when `ending` is `Ending::Exited(0)`.
    pub ending: Ending,
    /// A client that stops reading early must keep at least `MAX_ANSWER_LEN + 1` bytes, so `ended::answer`
    /// refuses the cut output.
    pub output: Vec<u8>,
    /// Identifying a zero-charge service refusal from stderr requires a complete read within the client's read bound.
    /// Truncated or failed reads must yield `None`.
    pub error: Option<Vec<u8>>,
}

/// How the client ended in one `Client::attempt`. `ended::fault` maps an `Ending` and its error text to a `ModelFault`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// The client's exit status. `exchange` passes `output` to `ended::answer` for 0. `fault` maps 252 to
    /// `ModelFault::Invalid`, 253 to `ModelFault::Unauthorized`, 254 to the class that `service_fault` selects from
    /// `error`, and every other status to `ModelFault::Unknown`.
    Exited(i32),
    /// The client started and its exit status is unknown.
    Killed,
    /// The implementation sent nothing. `fault` maps `Ending::NotStarted` to `ModelFault::Invalid`, for which
    /// `ModelFault::charge` returns zero.
    NotStarted,
    Held,
}

/// Prices are in billionths of a dollar a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    /// At least every rate the service bills for an input token, cache writes among them.
    pub price_in: NonZeroU64,
    /// At least every rate the service bills for an output token.
    pub price_out: NonZeroU64,
    /// The most input tokens the service counts beyond a body's bytes.
    pub framing: u64,
    /// `Budget::admit` picks the first entry of `regions` with the smallest `held(region)`. An empty `regions` makes
    /// `Budget::admit` return `unsent("no region is given")`.
    pub regions: Vec<String>,
    /// Each region admits up to `budget` units per `window_ms`. A call's units are the bytes of its prompt (`call`) or
    /// its body (`forward`), plus `framing` and its output limit.
    pub budget: u64,
    /// A call's units count against its region's `budget` until the clock passed to `ModelCli::new` reads at least
    /// `window_ms` milliseconds past admission.
    pub window_ms: NonZeroU64,
}

pub struct ModelCli {
    values: Values,
    client: Box<dyn Client>,
    budget: Budget,
    excess: Mutex<Option<String>>,
    spent: Mutex<BTreeSet<CorrelationId>>,
    submitted: Mutex<BTreeSet<CorrelationId>>,
}

fn unsent(detail: &str) -> ModelError {
    ModelError::new(ModelFault::Invalid, detail)
}

fn insert(ids: &Mutex<BTreeSet<CorrelationId>>, id: CorrelationId) -> bool {
    ids.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id)
}

impl ModelCli {
    #[must_use]
    pub fn new(values: Values, client: Box<dyn Client>, clock: Arc<dyn Clock>) -> Self {
        Self {
            values,
            client,
            budget: Budget::new(clock),
            excess: Mutex::default(),
            spent: Mutex::default(),
            submitted: Mutex::default(),
        }
    }

    fn mark(&self) -> MutexGuard<'_, Option<String>> {
        self.excess.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The figures of the first answer whose counts priced above its quote since the last `clear_excess`. While they
    /// stand, `forward` and `call` return `ModelFault::Invalid` and send nothing.
    #[must_use]
    pub fn excess(&self) -> Option<String> {
        self.mark().clone()
    }

    pub fn clear_excess(&self) -> bool {
        self.mark().take().is_some()
    }

    fn price(&self, input: u64, output: u64) -> Cost {
        let input = self.values.price_in.get().saturating_mul(input);
        let output = self.values.price_out.get().saturating_mul(output);
        Cost::from_billionths(input.saturating_add(output))
    }

    fn spend(&self, id: CorrelationId) -> Result<(), ModelError> {
        let fresh = insert(&self.spent, id).then_some(());
        fresh.ok_or_else(|| unsent("the correlation id is spent"))
    }

    fn admit(&self, model: &ModelVersion, len: u64, max_output: u32) -> Result<&str, ModelError> {
        if self.excess().is_some() {
            return Err(unsent("an earlier answer was billed above its quote"));
        }
        if !child::fits_model(model.as_str()) {
            return Err(unsent("the model reference is outside its form"));
        }
        let units = self.units(len, max_output)?;
        self.budget.admit(&self.values, units)
    }

    fn units(&self, len: u64, max_output: u32) -> Result<u64, ModelError> {
        let mut regions = self.values.regions.iter();
        if !regions.all(|region| child::fits_region(region)) {
            return Err(unsent("a given region is outside its form"));
        }
        len.checked_add(self.values.framing)
            .and_then(|input| input.checked_add(u64::from(max_output)))
            .ok_or_else(|| unsent("the call is above a region's whole budget"))
    }

    /// `room` answers as the budget would answer a `forward` of `body_len` bytes at the same clock reading, and
    /// records no call.
    ///
    /// # Errors
    ///
    /// `ModelFault::Overloaded` where each region lacks the units now, and `ModelFault::Invalid` where the units
    /// exceed `Values::budget`, or `Values::regions` is empty or holds a name that `child::fits_region` refuses.
    pub fn room(&self, body_len: u64, max_output: u32) -> Result<(), ModelError> {
        let units = self.units(body_len, max_output)?;
        self.budget.room(&self.values, units)
    }

    fn exchange<C: DeserializeOwned>(
        &self,
        model: &ModelVersion,
        body: &[u8],
        (region, quote): (&str, Cost),
    ) -> Result<(ModelAnswer, Vec<C>), ModelError> {
        let exchange = self.client.attempt(region, model, body);
        let cost = |usage: Usage| {
            let price = self.price(usage.input, usage.output);
            if price > quote {
                let (input, len) = (usage.input, body.len());
                let (price, quote) = (price.billionths(), quote.billionths());
                self.mark().get_or_insert_with(|| format!("an answer of {input} input tokens to a body of {len} bytes priced at {price} billionths, above its quote of {quote}"));
            }
            price.min(quote)
        };
        match exchange.ending {
            Ending::Exited(0) => ended::answer(exchange.output, model, cost),
            _ => None,
        }
        .ok_or_else(|| {
            ended::fault(
                exchange.ending,
                exchange.error.as_deref().unwrap_or_default(),
            )
        })
    }
}

type Outcome = Result<ModelAnswer, ModelError>;
/// `call` and `forward` run `.1` behind the attempt of `.0` and hand its outcome on once `.1` has returned.
pub struct Followed(pub Arc<ModelCli>, pub Arc<dyn Fn() + Send + Sync>);

impl ModelAccess for Followed {
    fn submit(&self, id: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.0.submit(id, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        self.0.quote(model, prompt_len, max_output)
    }

    fn call(&self, id: CorrelationId, request: &ModelRequest<'_>) -> Outcome {
        let outcome = self.0.call(id, request);
        (self.1)();
        outcome
    }

    fn forward(&self, id: CorrelationId, request: &ProviderRequest<'_>) -> Outcome {
        let outcome = self.0.forward(id, request);
        (self.1)();
        outcome
    }
}

fn prompt_body(prompt: &[u8], breakpoints: &[u64], max_output: u32) -> Option<Vec<u8>> {
    let within = |last: &u64| *last <= prompt.len() as u64;
    let in_shape = breakpoints.is_sorted() && breakpoints.last().is_some_and(within);
    let cut = if in_shape { breakpoints[0] as usize } else { 0 };
    let (system, data) = prompt.split_at(cut);
    let system = std::str::from_utf8(system).ok()?;
    let data = std::str::from_utf8(data).ok()?;
    let turn = if data.is_empty() { EMPTY_TURN } else { data };
    let mut body = json!({
        "anthropic_version": form::VERSION,
        "max_tokens": max_output,
        "messages": [{"role": "user", "content": turn}],
    });
    if !system.is_empty() {
        body["system"] = system.into();
    }
    Some(body.to_string().into_bytes())
}

impl ModelAccess for ModelCli {
    fn submit(&self, correlation: CorrelationId, _request: &[u8]) -> Result<Submitted, PortError> {
        Ok(if insert(&self.submitted, correlation) {
            Submitted::New
        } else {
            Submitted::Duplicate
        })
    }

    fn quote(&self, _model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        let input = prompt_len.saturating_mul(TOKENS_A_BYTE);
        let input = input.saturating_add(self.values.framing);
        self.price(input, u64::from(max_output))
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let ModelRequest {
            prompt,
            breakpoints,
            model,
            instructions: _,
            max_output,
        } = *request;
        self.spend(correlation)?;
        let body = prompt_body(prompt, breakpoints, max_output)
            .ok_or_else(|| unsent("a part of the prompt is no UTF-8 text"))?;
        let quote = self.quote(model, prompt.len() as u64, max_output);
        let quote = (self.admit(model, prompt.len() as u64, max_output)?, quote);
        let (mut answer, parts) = self.exchange::<Object<Part>>(model, &body, quote)?;
        answer.output = ended::joined(&answer.output, &parts)
            .ok_or_else(|| ended::fault(Ending::Exited(0), &[]))?;
        Ok(answer)
    }

    fn forward(
        &self,
        correlation: CorrelationId,
        request: &ProviderRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let ProviderRequest {
            body,
            model,
            max_output,
        } = *request;
        self.spend(correlation)?;
        if !form::fits(body, max_output) {
            return Err(unsent("the body is outside the form"));
        }
        let quote = self.quote(model, body.len() as u64, max_output);
        let quote = (self.admit(model, body.len() as u64, max_output)?, quote);
        let (answer, _) = self.exchange::<IgnoredAny>(model, body, quote)?;
        Ok(answer)
    }
}
