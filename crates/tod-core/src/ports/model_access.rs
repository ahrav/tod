//! `ModelAccess::submit` sends a request to a model under the correlation id of the wait that its answer
//! settles; `Submitted` states its repeat rule. `quote` prices a request from its sizes, and `call` makes one
//! provider attempt and returns the answer or a fault of seven classes.
//! `forward` makes one provider attempt with a request body.
//!
//! `Ports::model_access` holds the `ModelAccess` adapter. `Kernel::model_call` uses `quote` and `call`;
//! `Kernel::provider_call` uses `quote` and `forward`.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub use super::runner::Submitted;

use super::runner::submits_once;
use crate::port_error::{PortError, PortErrorKind};
use crate::records::{CorrelationId, Cost, InstructionVersion, ModelVersion, Timestamp};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelRequest<'a> {
    pub prompt: &'a [u8],
    /// End offsets of cached prefixes, in order: the prefix an offset ends is the prompt's bytes before it, so
    /// the first offset is the instruction text's length and an offset equal to the prompt's length ends the
    /// whole prompt. `ModelAccess::call` states the rule for offsets out of that shape.
    pub breakpoints: &'a [u64],
    pub model: &'a ModelVersion,
    pub instructions: &'a InstructionVersion,
    /// Output limit in the adapter's unit.
    pub max_output: u32,
}

/// `ProviderPolicy` supplies the request's `model` and `max_output`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderRequest<'a> {
    pub body: &'a [u8],
    pub model: &'a ModelVersion,
    pub max_output: u32,
}

/// Counts in the adapter's unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
}

/// An answer represents a refusal with `stop` set to `Refused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    End,
    OutputLimit,
    Refused,
}

/// `model` is the model that served, which can differ from the model asked; `cost` is what the answer
/// charges, at most the request's quote.
#[must_use = "an answer carries the cost the caller settles"]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelAnswer {
    pub output: Vec<u8>,
    pub model: ModelVersion,
    pub usage: Usage,
    pub cost: Cost,
    pub stop: StopReason,
}

/// The adapter classifies a failed call by what it knows about the attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFault {
    /// A rate limit declined the request.
    Throttled,
    /// The request was not accepted for a cause that passes: a provider's capacity refusal, or a transient
    /// hold that kept the request local. The adapter reports it only where it can show that the provider
    /// accepted none of the request.
    Overloaded,
    /// The request is too long for the model.
    TooLong,
    /// The provider failed while it handled the request.
    Server,
    /// The adapter lacks a valid answer, and the request may have reached the provider.
    Unknown,
    /// The provider or the adapter rejects the request permanently, a permanent local rejection among them. A
    /// `call` or `forward` under a spent correlation id also yields `Invalid`.
    Invalid,
    /// Authentication, permission or billing refused the caller.
    Unauthorized,
}

/// `BackOff`, `Compact` and `Retry` permit a new `call` or `forward` with a fresh correlation id and
/// reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ModelRecovery {
    BackOff,
    Compact,
    Retry,
    Stop,
}

impl ModelFault {
    pub const ALL: [Self; 7] = [
        Self::Throttled,
        Self::Overloaded,
        Self::TooLong,
        Self::Server,
        Self::Unknown,
        Self::Invalid,
        Self::Unauthorized,
    ];

    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    #[must_use]
    pub const fn recovery(self) -> ModelRecovery {
        match self {
            Self::Throttled | Self::Overloaded => ModelRecovery::BackOff,
            Self::TooLong => ModelRecovery::Compact,
            Self::Server | Self::Unknown => ModelRecovery::Retry,
            Self::Invalid | Self::Unauthorized => ModelRecovery::Stop,
        }
    }

    /// What a failed call charges against the `hold` reserved for it.
    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    #[must_use]
    pub const fn charge(self, hold: Cost) -> Cost {
        match self {
            Self::Server | Self::Unknown => hold,
            Self::Throttled
            | Self::Overloaded
            | Self::TooLong
            | Self::Invalid
            | Self::Unauthorized => Cost::from_billionths(0),
        }
    }

    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Throttled => "throttled",
            Self::Overloaded => "overloaded",
            Self::TooLong => "too-long",
            Self::Server => "server",
            Self::Unknown => "unknown",
            Self::Invalid => "invalid",
            Self::Unauthorized => "unauthorized",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelError {
    fault: ModelFault,
    detail: String,
}

impl ModelError {
    #[must_use]
    pub fn new(fault: ModelFault, detail: &str) -> Self {
        let detail = PortError::new(PortErrorKind::Refused, detail)
            .detail()
            .to_owned();
        Self { fault, detail }
    }

    #[must_use]
    pub const fn fault(&self) -> ModelFault {
        self.fault
    }

    #[must_use]
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

pub trait ModelAccess: Send + Sync {
    /// `submit` sends `request` to the model under `correlation` and returns without waiting for the answer;
    /// see `Submitted` for the repeat rule and how the answer arrives. `submit` tracks correlation ids
    /// independently of `call`.
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError>;

    /// `quote` returns the greatest cost of a request of `model` with a prompt of `prompt_len` bytes and an
    /// output limit of `max_output`. A caller can obtain the bound before it holds or sends a prompt byte.
    /// A quote reads no state of the adapter and changes none: it sends nothing, and equal arguments give equal
    /// quotes whatever calls came before.
    #[must_use = "a quote is the bound of the cost a caller reserves"]
    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost;

    /// `billed` returns the price of an answer's counts. Where it is above the request's quote, the answer's `cost` is
    /// that quote, and the kernel pauses the scope of the task. An adapter that answers `None` gives up that pause: a bill
    /// above its quote is then seen by nobody.
    fn billed(&self, _usage: Usage) -> Option<Cost> {
        None
    }

    /// 1. The first `call` under a correlation id makes one synchronous attempt. It returns an answer or a
    ///    fault classified by the adapter, including `Unknown` if the request may have reached the provider and
    ///    no valid reply arrived. An answer costs at most its request's quote. An adapter reports a failed
    ///    request under a class that charges zero only where it can show that the provider billed nothing for
    ///    it, and under `Server` or `Unknown` otherwise.
    /// 2. The prompt's bytes before its first breakpoint are the host's instruction text, and the adapter
    ///    treats every later byte as data. A breakpoint is an end offset: the prefix it ends is
    ///    `prompt[..offset]`. With no breakpoint, or with an offset below the one before it or past
    ///    `prompt.len()`, no byte has the instruction role, and the adapter serves the whole prompt as data.
    /// 3. `correlation` pairs one reservation with one attempt. Each adapter value tracks spent ids in one set
    ///    that `call` and `forward` share, and `submit` tracks ids of its own. Every later
    ///    `call` under a spent id on that value, overlapping the first or after it, sends nothing and returns
    ///    `Invalid` at once, waiting for no other call.
    /// 4. `call` delivers the outcome through its return value alone. A fault's detail is for the adapter's
    ///    operator.
    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError>;

    /// 1. The first `forward` under a correlation id makes one synchronous attempt. It returns an answer or a
    ///    fault in one of the seven `ModelFault` classes, under the classification and charging rules of `call`.
    ///    An answer costs at most `quote(model, body.len(), max_output)`.
    /// 2. An adapter must send the body's bytes unchanged. It must answer `Invalid`, with nothing sent, to a body
    ///    that names another model than `model`, to a body whose output limit is above `max_output` or absent,
    ///    and to a body that asks for a stream.
    ///    `docs/decisions/241-forward-sends-a-provider-request-body-once-as-received.md`.
    /// 3. `call` and `forward` spend correlation ids in one set, so one reservation pairs with one attempt of
    ///    either. A `forward` or a `call` under a spent id, overlapping the first or after it, sends nothing
    ///    and answers `Invalid` at once. `submit` keeps ids of its own.
    /// 4. An adapter must report the outcome through the return value alone. `ModelAnswer::output` contains the
    ///    provider's answer body as the adapter received it.
    fn forward(
        &self,
        correlation: CorrelationId,
        request: &ProviderRequest<'_>,
    ) -> Result<ModelAnswer, ModelError>;
}

/// A call that `InMemoryModelAccess` sent, with its request's fields at send time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub correlation: CorrelationId,
    pub prompt: Vec<u8>,
    pub breakpoints: Vec<u64>,
    pub model: ModelVersion,
    pub instructions: InstructionVersion,
    pub max_output: u32,
}

/// A `forward` that `InMemoryModelAccess` sent, with its request's fields at send time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Forwarded {
    pub correlation: CorrelationId,
    pub body: Vec<u8>,
    pub model: ModelVersion,
    pub max_output: u32,
}

/// How `InMemoryModelAccess::shape_next` changes the next answer the stand-in gives. A field left `None` keeps
/// the seeded answer's value, and the cost stays the seeded answer's, so it stays within the quote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnswerShape {
    /// The stop reason in place of the seeded one; `Refused` makes the answer a refused one.
    pub stop: Option<StopReason>,
    /// The model that serves in place of the model asked.
    pub served_by: Option<ModelVersion>,
    /// The cached count in place of the seeded one, held to at most the input count.
    pub cached: Option<u64>,
}

/// The seed, the prompt, the model and the output limit determine the answer. The prompt's length and the
/// output limit determine the quote, which bounds the answer's cost. Its `submit` models acceptance and the
/// repeat rule alone and publishes no completion.
///
/// The controls act in one order. A call under a spent id is not sent: it adds no log entry, takes no control
/// and runs no hook. A sent call, under the adapter's lock, spends its id, logs itself and takes the scripted
/// fault; where no fault was pending it takes the pending shape, and a pending fault leaves the shape armed for
/// the next answer. It then releases the lock and runs the hook, so a hook can call `calls`, `quote`,
/// `fail_next`, `shape_next` and `call`, and what the hook arms waits for the next sent call. A fresh `call`
/// from inside the hook is sent as any other call is: it logs itself after the outer call and runs the hook
/// again, so a hook that makes one ends its own nesting.
///
/// `forward` and `call` share a spent-id set and consume controls in the same order. `forwards` returns the
/// log of sent forwards. `forward` uses `body` as the prompt.
/// For each field a pending `AnswerShape` supplies, `stop` sets `answer.stop`, `served_by` sets `answer.model`,
/// and `cached` sets `answer.usage.cached` to `min(cached, answer.usage.input)`.
pub struct InMemoryModelAccess {
    seed: u64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    accepted: BTreeSet<CorrelationId>,
    spent: BTreeSet<CorrelationId>,
    calls: Vec<Sent>,
    forwards: Vec<Forwarded>,
    scripted: Option<ModelError>,
    shape: Option<AnswerShape>,
    hook: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// `State` can hold a hook that lacks `Debug`, so `InMemoryModelAccess` formats itself as a non-exhaustive
/// struct.
impl fmt::Debug for InMemoryModelAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InMemoryModelAccess")
            .finish_non_exhaustive()
    }
}

impl Default for InMemoryModelAccess {
    fn default() -> Self {
        Self::new(0)
    }
}

impl InMemoryModelAccess {
    /// Billionths of a dollar per prompt byte.
    pub const PRICE_IN: u64 = 1_000;
    /// Billionths of a dollar per output byte.
    pub const PRICE_OUT: u64 = 4_000;
    /// The longest output, in bytes: one BLAKE3 digest.
    const DIGEST_LEN: u32 = 32;
    /// The version byte that opens the digest's framed input.
    const ENCODING_VERSION: u8 = 1;

    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            state: Mutex::default(),
        }
    }

    /// A second `fail_next` replaces the pending error.
    pub fn fail_next(&self, error: ModelError) {
        self.lock().scripted = Some(error);
    }

    /// The next answer of a sent `call` or `forward` takes `shape`; a second `shape_next` replaces the pending
    /// shape.
    pub fn shape_next(&self, shape: AnswerShape) {
        self.lock().shape = Some(shape);
    }

    /// A later `on_call` replaces the hook.
    pub fn on_call(&self, hook: Box<dyn Fn() + Send + Sync>) {
        // Bound to a name, the replaced hook drops after the guard, so its captures can lock the adapter.
        let _replaced = self.lock().hook.replace(Arc::from(hook));
    }

    /// `calls` returns an owned snapshot of the call log.
    #[must_use]
    pub fn calls(&self) -> Vec<Sent> {
        self.lock().calls.clone()
    }

    /// `forwards` returns an owned snapshot of the log of sent forwards.
    #[must_use]
    pub fn forwards(&self) -> Vec<Forwarded> {
        self.lock().forwards.clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, model: &ModelVersion, prompt: &[u8], max_output: u32) -> ModelAnswer {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&[Self::ENCODING_VERSION]);
        let mut field = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        field(&self.seed.to_le_bytes());
        field(model.as_str().as_bytes());
        field(prompt);
        let digest = hasher.finalize();
        let output = digest.as_bytes()[..max_output.min(Self::DIGEST_LEN) as usize].to_vec();
        let usage = Usage {
            input: prompt.len() as u64,
            cached: 0,
            output: output.len() as u64,
        };
        ModelAnswer {
            output,
            model: model.clone(),
            usage,
            cost: Self::price(usage.input, usage.output),
            stop: if max_output < Self::DIGEST_LEN {
                StopReason::OutputLimit
            } else {
                StopReason::End
            },
        }
    }

    /// `call` and `forward` send through `attempt`, so an id in `State::spent` is spent for both.
    fn attempt(
        &self,
        correlation: CorrelationId,
        model: &ModelVersion,
        prompt: &[u8],
        max_output: u32,
        log: impl FnOnce(&mut State),
    ) -> Result<ModelAnswer, ModelError> {
        let (scripted, shape, hook) = {
            let mut state = self.lock();
            if !state.spent.insert(correlation) {
                return Err(ModelError::new(
                    ModelFault::Invalid,
                    "the correlation id is spent",
                ));
            }
            log(&mut state);
            let scripted = state.scripted.take();
            let shape = if scripted.is_none() {
                state.shape.take()
            } else {
                None
            };
            (scripted, shape, state.hook.clone())
        };
        if let Some(hook) = hook {
            hook();
        }
        if let Some(error) = scripted {
            return Err(error);
        }
        let mut answer = self.answer(model, prompt, max_output);
        if let Some(shape) = shape {
            answer.stop = shape.stop.unwrap_or(answer.stop);
            answer.model = shape.served_by.unwrap_or(answer.model);
            if let Some(cached) = shape.cached {
                answer.usage.cached = cached.min(answer.usage.input);
            }
        }
        Ok(answer)
    }

    const fn price(input: u64, output: u64) -> Cost {
        Cost::from_billionths(
            Self::PRICE_IN
                .saturating_mul(input)
                .saturating_add(Self::PRICE_OUT.saturating_mul(output)),
        )
    }
}

impl ModelAccess for InMemoryModelAccess {
    fn submit(&self, correlation: CorrelationId, _request: &[u8]) -> Result<Submitted, PortError> {
        Ok(if self.lock().accepted.insert(correlation) {
            Submitted::New
        } else {
            Submitted::Duplicate
        })
    }

    fn quote(&self, _model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        Self::price(prompt_len, u64::from(max_output))
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        // Each field is named, so a field added to `ModelRequest` fails the build here.
        let ModelRequest {
            prompt,
            breakpoints,
            model,
            instructions,
            max_output,
        } = *request;
        self.attempt(correlation, model, prompt, max_output, |state| {
            state.calls.push(Sent {
                correlation,
                prompt: prompt.to_vec(),
                breakpoints: breakpoints.to_vec(),
                model: model.clone(),
                instructions: instructions.clone(),
                max_output,
            });
        })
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
        self.attempt(correlation, model, body, max_output, |state| {
            state.forwards.push(Forwarded {
                correlation,
                body: body.to_vec(),
                model: model.clone(),
                max_output,
            });
        })
    }
}

/// The suite panics at the first broken rule. `requests` are two distinct requests a model accepts. It submits
/// only under correlation ids it mints from `run`, so a caller over a shared adapter passes a fresh `run` for
/// each call.
pub fn conformance(model: &dyn ModelAccess, requests: [&[u8]; 2], run: u64) {
    submits_once(
        &|correlation, request| model.submit(correlation, request),
        requests,
        run,
    );
}

/// Callers supply two distinct `requests` that `model` can answer, and `model` accepts `requests[0].prompt` as a
/// payload of `submit`. The suite derives three correlation ids from `run` using draws `0x8000`, `0x8001` and
/// `0x8002`, so a caller over a shared adapter passes a fresh `run` to each invocation of the suite. It also
/// submits that payload under each of the three ids. Suite diagnostics use these rule numbers: 1, equal quotes;
/// 2, a fresh id answered within its quote; 3, a spent id answered `Invalid`; 4, separate histories of `submit`
/// and `call`.
///
/// # Panics
///
/// `conformance_calls` panics if `requests` are equal or if a rule fails, and it stops at the first failure.
pub fn conformance_calls(model: &dyn ModelAccess, requests: [&ModelRequest<'_>; 2], run: u64) {
    assert_ne!(
        requests[0], requests[1],
        "the caller passes two distinct requests"
    );
    let ids = [0x8000, 0x8001, 0x8002].map(|draw| {
        CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
            .expect("time 0 lies inside the id range")
    });
    let quote = |request: &ModelRequest<'_>| {
        model.quote(
            request.model,
            request.prompt.len() as u64,
            request.max_output,
        )
    };
    let quotes = requests.map(|request| {
        let first = quote(request);
        assert_eq!(
            quote(request),
            first,
            "rule 1: two quotes of one model, prompt length and output limit are equal"
        );
        first
    });
    let fresh = |at: usize, request: &ModelRequest<'_>, quote: Cost| {
        let answer = model
            .call(ids[at], request)
            .expect("rule 2: a call under a fresh correlation id answers");
        assert!(
            answer.cost <= quote,
            "rule 2: an answer costs at most its request's quote"
        );
    };
    let spent = |correlation, request| {
        assert_eq!(
            model
                .call(correlation, request)
                .err()
                .map(|error| error.fault()),
            Some(ModelFault::Invalid),
            "rule 3: a call under a spent correlation id answers Invalid, with the same request or another"
        );
    };
    let submitted = |correlation| {
        assert_eq!(
            model.submit(correlation, requests[0].prompt),
            Ok(Submitted::New),
            "rule 4: submit and call keep separate histories of their ids"
        );
    };
    // The suite checks that `ids[0]` stays fresh after `model` spends `ids[1]`, that `submit` takes both spent
    // ids as new, and that `ids[2]` stays fresh for `call` after `model` spends both lower ids and `submit`
    // takes it.
    fresh(1, requests[1], quotes[1]);
    spent(ids[1], requests[0]);
    fresh(0, requests[0], quotes[0]);
    spent(ids[0], requests[0]);
    for id in [ids[1], ids[0], ids[2]] {
        submitted(id);
    }
    fresh(2, requests[0], quotes[0]);
    spent(ids[1], requests[1]);
    spent(ids[0], requests[1]);
    spent(ids[2], requests[1]);
    spent(ids[2], requests[0]);
    for (request, first) in requests.into_iter().zip(quotes) {
        assert_eq!(
            quote(request),
            first,
            "rule 1: a quote after the calls equals the quote before them"
        );
    }
}

/// For an answerable `request`, the suite checks that `call` answers within the quote for four breakpoint shapes
/// when the prompt is empty and six otherwise. The suite derives ids from `run` using draws starting at
/// `0x8100`, so a caller over a shared adapter passes a fresh `run` to each invocation.
///
/// # Panics
///
/// `conformance_offsets` panics at the first such request the adapter refuses or answers above its quote.
pub fn conformance_offsets(model: &dyn ModelAccess, request: &ModelRequest<'_>, run: u64) {
    let len = request.prompt.len() as u64;
    let first = len.min(1);
    let (rising_past, falling, mixed) = ([first, len + 1], [len, 0], [len + 1, 0]);
    let (equal, whole) = ([len, len], [0, len]);
    let mut shapes: Vec<&[u64]> = vec![&[], &rising_past];
    if len > 0 {
        shapes.push(&falling);
    }
    shapes.extend([&mixed[..], &equal[..]]);
    if len > 0 {
        shapes.push(&whole);
    }
    let quote = model.quote(request.model, len, request.max_output);
    for (draw, breakpoints) in (0x8100..).zip(shapes) {
        let correlation =
            CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
                .expect("time 0 lies inside the id range");
        let shaped = ModelRequest {
            breakpoints,
            ..*request
        };
        let answer = model.call(correlation, &shaped).unwrap_or_else(|error| {
            panic!("a request with offsets {breakpoints:?} is answered, not refused: {error:?}")
        });
        assert!(
            answer.cost <= quote,
            "a request with offsets {breakpoints:?} costs at most its quote"
        );
    }
}

/// The suite checks quote bounds and correlation ID reuse.
pub fn conformance_forward(
    model: &dyn ModelAccess,
    requests: [&ProviderRequest<'_>; 2],
    call: &ModelRequest<'_>,
    run: u64,
) {
    assert_ne!(
        requests[0].body, requests[1].body,
        "the caller passes two distinct bodies"
    );
    let [first, second, called, submitted] = [0x8200, 0x8201, 0x8202, 0x8203].map(|draw| {
        CorrelationId::mint(Timestamp::from_millis(0), (u128::from(run) << 16) | draw)
            .expect("time 0 lies inside the id range")
    });
    let quote = |request: &ProviderRequest<'_>| {
        model.quote(request.model, request.body.len() as u64, request.max_output)
    };
    let quotes = requests.map(|request| {
        let first = quote(request);
        assert_eq!(
            quote(request),
            first,
            "rule 1: two quotes of one model, body length and output limit are equal"
        );
        first
    });
    let fresh = |id, at: usize, rule: &str| {
        let answer = model.forward(id, requests[at]).unwrap_or_else(|error| {
            panic!("{rule}: a forward under a fresh correlation id answers: {error:?}")
        });
        assert!(
            answer.cost <= quotes[at],
            "rule 2: an answer costs at most its body's quote"
        );
    };
    let invalid = |refused: Result<ModelAnswer, ModelError>, rule: &str| {
        assert_eq!(
            refused.err().map(|error| error.fault()),
            Some(ModelFault::Invalid),
            "{rule}: a spent correlation id answers Invalid"
        );
    };
    fresh(second, 1, "rule 2");
    fresh(first, 0, "rule 2");
    for at in [0, 1] {
        invalid(model.forward(first, requests[at]), "rule 3");
        invalid(model.forward(second, requests[at]), "rule 3");
    }
    invalid(model.call(first, call), "rule 4, a call behind a forward");
    assert!(
        model.call(called, call).is_ok(),
        "rule 4: a call under a fresh correlation id answers"
    );
    invalid(
        model.forward(called, requests[0]),
        "rule 4, a forward behind a call",
    );
    for id in [first, called, submitted] {
        assert_eq!(
            model.submit(id, requests[0].body),
            Ok(Submitted::New),
            "rule 5: submit keeps correlation ids of its own"
        );
    }
    fresh(submitted, 0, "rule 5");
    invalid(
        model.forward(submitted, requests[1]),
        "rule 5, a second forward under a submitted id",
    );
    for id in [first, called] {
        invalid(
            model.forward(id, requests[0]),
            "rule 5, a forward behind a submit",
        );
    }
    for (request, first) in requests.into_iter().zip(quotes) {
        assert_eq!(
            quote(request),
            first,
            "rule 1: a quote after the sends equals the quote before them"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AnswerShape, InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault,
        ModelRecovery, ModelRequest, Sent, StopReason, Submitted, Usage, conformance,
        conformance_calls, conformance_offsets,
    };
    use super::{Forwarded, ProviderRequest, conformance_forward};
    use crate::port_error::{PortError, PortErrorKind};
    use crate::records::{CorrelationId, Cost, InstructionVersion, ModelVersion, Timestamp};
    use std::collections::BTreeSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex, Weak};

    const HOLD: Cost = Cost::from_billionths(7);
    const ZERO: Cost = Cost::from_billionths(0);

    #[test]
    fn each_class_has_one_name_recovery_and_charge() {
        use ModelFault as F;
        use ModelRecovery as R;
        let table = [
            (F::Throttled, "throttled", R::BackOff, ZERO),
            (F::Overloaded, "overloaded", R::BackOff, ZERO),
            (F::TooLong, "too-long", R::Compact, ZERO),
            (F::Server, "server", R::Retry, HOLD),
            (F::Unknown, "unknown", R::Retry, HOLD),
            (F::Invalid, "invalid", R::Stop, ZERO),
            (F::Unauthorized, "unauthorized", R::Stop, ZERO),
        ];
        assert_eq!(ModelFault::ALL, table.map(|(fault, ..)| fault));
        for (at, (fault, name, recovery, charge)) in table.into_iter().enumerate() {
            assert_eq!(
                (fault.as_str(), fault.recovery(), fault.charge(HOLD)),
                (name, recovery, charge),
                "{fault:?}"
            );
            for hold in [ZERO, Cost::from_billionths(u64::MAX)] {
                let whole = if charge == HOLD { hold } else { ZERO };
                assert_eq!(fault.charge(hold), whole, "{fault:?} under {hold:?}");
            }
            for other in &ModelFault::ALL[at + 1..] {
                assert_ne!(fault, *other, "ALL holds seven distinct classes");
                assert_ne!(fault.as_str(), other.as_str());
            }
        }
    }

    #[test]
    fn the_error_keeps_its_class_and_its_detail() {
        for fault in ModelFault::ALL {
            let error = ModelError::new(fault, " provider said no ");
            assert_eq!(
                (error.fault(), error.detail()),
                (fault, " provider said no ")
            );
        }
        let full = "a".repeat(PortError::MAX_DETAIL_LEN);
        assert_eq!(ModelError::new(ModelFault::Server, &full).detail(), full);
        let long = format!("{}b", "a".repeat(PortError::MAX_DETAIL_LEN));
        assert_eq!(long.len(), 1_025);
        let kept = ModelError::new(ModelFault::Server, &long);
        assert_eq!(
            kept.detail(),
            PortError::new(PortErrorKind::OutcomeUnknown, &long).detail()
        );
        assert_eq!(kept.detail().len(), PortError::MAX_DETAIL_LEN);
        // A two-byte character spans the cut at byte 1,021, so the kept prefix ends before it.
        let straddle = format!("{}\u{e9}bbb", "a".repeat(1_020));
        assert_eq!(straddle.len(), 1_025);
        let kept = ModelError::new(ModelFault::Unknown, &straddle);
        assert_eq!(
            kept.detail(),
            PortError::new(PortErrorKind::OutcomeUnknown, &straddle).detail()
        );
        assert_eq!(kept.detail(), format!("{}\u{2026}", "a".repeat(1_020)));
    }

    #[test]
    fn the_price_reads_lengths_alone_and_bounds_the_answer() {
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let models = ["model-1", "model-2"].map(|text| ModelVersion::new(text).unwrap());
        let correlation = CorrelationId::mint(Timestamp::from_millis(1), 1).unwrap();
        for len in [0_u64, 1, 1_000] {
            let prompt = vec![0x5a; usize::try_from(len).unwrap()];
            for limit in [0_u32, 8, 31, 32, 33, u32::MAX] {
                let quote = InMemoryModelAccess::PRICE_IN * len
                    + InMemoryModelAccess::PRICE_OUT * u64::from(limit);
                for (model, seed) in models
                    .iter()
                    .flat_map(|model| [0, 1, u64::MAX].map(|seed| (model, seed)))
                {
                    let stand_in = InMemoryModelAccess::new(seed);
                    assert_eq!(
                        stand_in.quote(model, len, limit),
                        Cost::from_billionths(quote)
                    );
                    let request = ModelRequest {
                        prompt: &prompt,
                        breakpoints: &[],
                        model,
                        instructions: &instructions,
                        max_output: limit,
                    };
                    let answer = stand_in.call(correlation, &request).unwrap();
                    let output = u64::from(limit.min(32));
                    assert_eq!(answer.output.len() as u64, output);
                    assert_eq!(
                        answer.usage,
                        Usage {
                            input: len,
                            cached: 0,
                            output
                        }
                    );
                    assert_eq!(
                        answer.cost,
                        Cost::from_billionths(
                            InMemoryModelAccess::PRICE_IN * len
                                + InMemoryModelAccess::PRICE_OUT * output
                        )
                    );
                    let stop = if limit < 32 {
                        StopReason::OutputLimit
                    } else {
                        StopReason::End
                    };
                    assert_eq!((answer.stop, &answer.model), (stop, model));
                    assert!(answer.cost <= stand_in.quote(model, len, limit));
                }
            }
        }
        let stand_in = InMemoryModelAccess::new(5);
        assert_eq!(
            [(1, 0), (0, 1)].map(|(len, limit)| stand_in.quote(&models[0], len, limit)),
            [1_000, 4_000].map(Cost::from_billionths),
            "the working rates are 1,000 and 4,000 billionths a byte"
        );
        for (len, limit) in [
            (u64::MAX, 0),
            (u64::MAX / 1_000, u32::MAX),
            (u64::MAX, u32::MAX),
        ] {
            assert_eq!(
                stand_in.quote(&models[0], len, limit),
                Cost::from_billionths(u64::MAX),
                "({len}, {limit}) saturates"
            );
        }
    }

    #[test]
    fn the_output_is_the_framed_digest() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let seed = 0x8000_0000_0000_0009_u64;
        let prompt = b"a\0\xff prompt";
        let mut framed = vec![1];
        for field in [&seed.to_le_bytes()[..], b"model-1", prompt] {
            framed.extend_from_slice(&(field.len() as u64).to_le_bytes());
            framed.extend_from_slice(field);
        }
        let digest = blake3::hash(&framed);
        for (draw, limit, len) in [(1, 8, 8), (2, 32, 32), (3, 64, 32)] {
            let request = ModelRequest {
                prompt,
                breakpoints: &[2],
                model: &model,
                instructions: &instructions,
                max_output: limit,
            };
            let correlation = CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap();
            let answer = InMemoryModelAccess::new(seed)
                .call(correlation, &request)
                .unwrap();
            assert_eq!(answer.output, digest.as_bytes()[..len], "limit {limit}");
        }
    }

    #[test]
    fn submit_and_call_keep_separate_histories() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let request = ModelRequest {
            prompt: b"request",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: 8,
        };
        let [submitted, called, faulted] =
            [1, 2, 3].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let stand_in = InMemoryModelAccess::default();
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        stand_in.on_call(Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        let scripted = ModelError::new(ModelFault::Overloaded, "armed before a submit");
        stand_in.fail_next(scripted.clone());
        assert_eq!(stand_in.submit(submitted, b"request"), Ok(Submitted::New));
        assert_eq!(
            (stand_in.calls(), runs.load(Ordering::SeqCst)),
            (Vec::new(), 0),
            "a submit adds no log entry and runs no hook"
        );
        assert_eq!(
            stand_in.call(faulted, &request),
            Err(scripted),
            "a submit leaves the scripted fault armed"
        );
        assert!(stand_in.call(submitted, &request).is_ok());
        assert!(stand_in.call(called, &request).is_ok());
        assert_eq!(stand_in.submit(called, b"request"), Ok(Submitted::New));
        assert_eq!(
            stand_in.submit(submitted, b"request"),
            Ok(Submitted::Duplicate)
        );
        let logged = stand_in.calls().len();
        assert_eq!(
            (logged, runs.load(Ordering::SeqCst)),
            (3, 3),
            "the three sent calls are the log's entries and the hook's runs"
        );
        assert_eq!(
            stand_in
                .call(called, &request)
                .err()
                .map(|error| error.fault()),
            Some(ModelFault::Invalid)
        );
        assert_eq!(stand_in.calls().len(), logged);
    }

    #[test]
    fn a_hook_finds_its_call_spent_and_arms_the_next_call() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let request = ModelRequest {
            prompt: b"request",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: 8,
        };
        let [one, two] =
            [1, 2].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let stand_in = Arc::new(InMemoryModelAccess::default());
        let scripted = ModelError::new(ModelFault::Throttled, "armed by the hook");
        let repeats = Arc::new(Mutex::new(Vec::new()));
        let (weak, armed, seen) = (Arc::downgrade(&stand_in), scripted.clone(), repeats.clone());
        // The flag ends a nested run at its start, so a repeat that the adapter sends fails the assertion on
        // `repeats`.
        let nested = AtomicBool::new(false);
        stand_in.on_call(Box::new(move || {
            if nested.swap(true, Ordering::SeqCst) {
                return;
            }
            let adapter = weak.upgrade().unwrap();
            let sent = adapter.calls().pop().unwrap();
            let in_flight = ModelRequest {
                prompt: &sent.prompt,
                breakpoints: &sent.breakpoints,
                model: &sent.model,
                instructions: &sent.instructions,
                max_output: sent.max_output,
            };
            let repeat = adapter.call(sent.correlation, &in_flight);
            seen.lock()
                .unwrap()
                .push(repeat.err().map(|error| error.fault()));
            adapter.fail_next(armed.clone());
            nested.store(false, Ordering::SeqCst);
        }));
        assert!(
            stand_in.call(one, &request).is_ok(),
            "a fault armed by the hook waits for the next sent call"
        );
        assert_eq!(stand_in.call(two, &request), Err(scripted));
        assert_eq!(
            *repeats.lock().unwrap(),
            [Some(ModelFault::Invalid); 2],
            "the id of the call in flight is spent when the hook runs"
        );
        assert_eq!(stand_in.calls().len(), 2);
    }

    #[test]
    fn a_shape_changes_the_next_answer_and_waits_behind_a_fault() {
        let model = ModelVersion::new("model-1").unwrap();
        let served = ModelVersion::new("model-2").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let request = ModelRequest {
            prompt: b"request",
            breakpoints: &[3, 7],
            model: &model,
            instructions: &instructions,
            max_output: 64,
        };
        let [one, two, three] =
            [1, 2, 3].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let stand_in = InMemoryModelAccess::new(9);
        let seeded = InMemoryModelAccess::new(9).call(one, &request).unwrap();
        let shape = AnswerShape {
            stop: Some(StopReason::Refused),
            served_by: Some(served.clone()),
            cached: Some(u64::MAX),
        };
        stand_in.shape_next(shape);
        let fault = ModelError::new(ModelFault::Server, "armed beside a shape");
        stand_in.fail_next(fault.clone());
        assert_eq!(
            stand_in.call(one, &request),
            Err(fault),
            "a fault comes first"
        );
        let shaped = stand_in.call(two, &request).unwrap();
        let usage = Usage {
            cached: 7,
            ..seeded.usage
        };
        let want = ModelAnswer {
            model: served,
            usage,
            stop: StopReason::Refused,
            ..seeded.clone()
        };
        assert_eq!(shaped, want, "the shape waited behind the fault");
        assert_eq!(
            stand_in.call(three, &request),
            Ok(seeded),
            "a shape is taken once"
        );
    }

    #[test]
    fn a_shaped_cached_count_within_the_input_stands_as_scripted() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let request = ModelRequest {
            prompt: b"request",
            breakpoints: &[3, 7],
            model: &model,
            instructions: &instructions,
            max_output: 64,
        };
        let seeded_id = CorrelationId::mint(Timestamp::from_millis(1), 1).unwrap();
        let seeded = InMemoryModelAccess::new(9)
            .call(seeded_id, &request)
            .unwrap();
        assert_eq!(
            (seeded.usage.input, seeded.usage.cached),
            (7, 0),
            "the seeded answer counts 7 input bytes and no cached one"
        );
        let stand_in = InMemoryModelAccess::new(9);
        for (draw, scripted, counted) in [
            (2, 0, 0),
            (3, 1, 1),
            (4, 3, 3),
            (5, 6, 6),
            (6, 7, 7),
            (7, 8, 7),
        ] {
            let correlation = CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap();
            stand_in.shape_next(AnswerShape {
                cached: Some(scripted),
                ..AnswerShape::default()
            });
            let shaped = stand_in.call(correlation, &request).unwrap();
            let usage = Usage {
                cached: counted,
                ..seeded.usage
            };
            let want = ModelAnswer {
                usage,
                ..seeded.clone()
            };
            assert_eq!(
                shaped, want,
                "a scripted cached count of {scripted} over 7 input bytes counts {counted}"
            );
        }
    }

    #[test]
    fn a_fresh_call_from_the_hook_is_sent_and_runs_the_hook_again() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let request = ModelRequest {
            prompt: b"request",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: 8,
        };
        let [outer, inner] =
            [1, 2].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let stand_in = Arc::new(InMemoryModelAccess::default());
        let (weak, runs) = (Arc::downgrade(&stand_in), Arc::new(AtomicUsize::new(0)));
        let counted = runs.clone();
        stand_in.on_call(Box::new(move || {
            if counted.fetch_add(1, Ordering::SeqCst) > 0 {
                return;
            }
            let adapter = weak.upgrade().unwrap();
            let request = ModelRequest {
                prompt: b"nested",
                breakpoints: &[],
                model: &ModelVersion::new("model-1").unwrap(),
                instructions: &InstructionVersion::new("instructions-1").unwrap(),
                max_output: 8,
            };
            assert!(
                adapter.call(inner, &request).is_ok(),
                "the nested call answers"
            );
        }));
        assert!(stand_in.call(outer, &request).is_ok());
        let logged: Vec<CorrelationId> = stand_in
            .calls()
            .iter()
            .map(|sent| sent.correlation)
            .collect();
        assert_eq!(
            logged,
            [outer, inner],
            "the outer call logs before the nested one"
        );
        assert_eq!(
            runs.load(Ordering::SeqCst),
            2,
            "the nested call runs the hook again"
        );
    }

    struct ReadsOnDrop(Weak<InMemoryModelAccess>, Arc<AtomicUsize>);

    impl Drop for ReadsOnDrop {
        fn drop(&mut self) {
            if let Some(adapter) = self.0.upgrade() {
                self.1
                    .fetch_add(1 + adapter.calls().len(), Ordering::SeqCst);
            }
        }
    }

    #[test]
    fn a_replaced_hook_drops_with_the_lock_released() {
        let stand_in = Arc::new(InMemoryModelAccess::default());
        let dropped = Arc::new(AtomicUsize::new(0));
        let reads = ReadsOnDrop(Arc::downgrade(&stand_in), dropped.clone());
        stand_in.on_call(Box::new(move || {
            let _ = &reads;
        }));
        stand_in.on_call(Box::new(|| {}));
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn debug_names_the_type_alone() {
        let stand_in = InMemoryModelAccess::new(0x5eed);
        stand_in.on_call(Box::new(|| {}));
        assert_eq!(format!("{stand_in:?}"), "InMemoryModelAccess { .. }");
    }

    #[test]
    fn the_stand_in_answers_and_logs_any_offsets() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let irregular = ModelRequest {
            prompt: b"a prompt",
            breakpoints: &[6, 2, 2, 99, 8],
            model: &model,
            instructions: &instructions,
            max_output: 16,
        };
        let regular = ModelRequest {
            breakpoints: &[2, 6],
            ..irregular
        };
        let empty = ModelRequest {
            prompt: b"",
            breakpoints: &[],
            max_output: 0,
            ..irregular
        };
        let [one, two] =
            [1, 2].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let stand_in = InMemoryModelAccess::default();
        let answer = stand_in
            .call(one, &irregular)
            .expect("the stand-in answers irregular offsets");
        assert_eq!(
            answer,
            InMemoryModelAccess::default()
                .call(one, &regular)
                .expect("the stand-in answers rising offsets")
        );
        assert_eq!(
            stand_in.call(two, &empty).map(|answer| answer.output),
            Ok(Vec::new())
        );
        let sent = |correlation, prompt: &[u8], breakpoints: &[u64], max_output| Sent {
            correlation,
            prompt: prompt.to_vec(),
            breakpoints: breakpoints.to_vec(),
            model: model.clone(),
            instructions: instructions.clone(),
            max_output,
        };
        assert_eq!(
            stand_in.calls(),
            [
                sent(one, b"a prompt", &[6, 2, 2, 99, 8], 16),
                sent(two, b"", &[], 0)
            ]
        );
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Flaw {
        Sound,
        HighestIdSpent,
        LowestIdSpent,
        RequestKeyed,
        ForgetsAfterInvalid,
        QuoteGrows,
        QuoteAlternates,
        SpentAnswersUnknown,
        FirstCostAboveQuote,
        /// An answer to a request with these breakpoints costs one billionth more than the stand-in's.
        CostAboveQuoteAt(&'static [u64]),
        SharedHistory,
        SubmitSpends,
        RefusesUnmarked,
        RefusesIrregular,
        RefusesFalling,
        RefusesPast,
        RefusesRepeated,
        RefusesEmptyPrefix,
        ForwardApart,
        ForwardIgnoresCalls,
        ForwardSpendsWithBody,
        SubmitFrees,
        SubmittedStaysFresh,
    }

    struct Flawed {
        flaw: Flaw,
        seen: Mutex<(BTreeSet<CorrelationId>, BTreeSet<Vec<u8>>, u64)>,
        quotes: AtomicU64,
    }

    impl ModelAccess for Flawed {
        fn submit(&self, correlation: CorrelationId, _: &[u8]) -> Result<Submitted, PortError> {
            if self.flaw == Flaw::SharedHistory && !self.seen.lock().unwrap().0.insert(correlation)
            {
                return Ok(Submitted::Duplicate);
            }
            if self.flaw == Flaw::SubmitSpends {
                self.seen.lock().unwrap().0.insert(correlation);
            }
            if self.flaw == Flaw::SubmitFrees {
                self.seen.lock().unwrap().0.remove(&correlation);
            }
            if self.flaw == Flaw::SubmittedStaysFresh {
                let (ids, others, _) = &mut *self.seen.lock().unwrap();
                if !ids.contains(&correlation) {
                    others.insert(correlation.to_bytes().to_vec());
                }
            }
            Ok(Submitted::New)
        }

        fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
            let quote = InMemoryModelAccess::default().quote(model, prompt_len, max_output);
            let quotes = self.quotes.fetch_add(1, Ordering::SeqCst);
            let grown = match self.flaw {
                Flaw::QuoteGrows => self.seen.lock().unwrap().2,
                Flaw::QuoteAlternates => quotes & 1,
                _ => 0,
            };
            Cost::from_billionths(quote.billionths() + grown)
        }

        fn call(
            &self,
            correlation: CorrelationId,
            request: &ModelRequest<'_>,
        ) -> Result<ModelAnswer, ModelError> {
            let mut seen = self.seen.lock().unwrap();
            let (ids, prompts, sent) = &mut *seen;
            let spent = match self.flaw {
                Flaw::Sound
                | Flaw::QuoteGrows
                | Flaw::QuoteAlternates
                | Flaw::SpentAnswersUnknown
                | Flaw::FirstCostAboveQuote
                | Flaw::CostAboveQuoteAt(_)
                | Flaw::SharedHistory
                | Flaw::SubmitSpends
                | Flaw::RefusesUnmarked
                | Flaw::RefusesIrregular
                | Flaw::RefusesFalling
                | Flaw::RefusesPast
                | Flaw::RefusesRepeated
                | Flaw::ForwardApart
                | Flaw::ForwardIgnoresCalls
                | Flaw::ForwardSpendsWithBody
                | Flaw::SubmitFrees
                | Flaw::SubmittedStaysFresh
                | Flaw::RefusesEmptyPrefix => ids.contains(&correlation),
                Flaw::HighestIdSpent => ids.last().is_some_and(|top| correlation <= *top),
                Flaw::LowestIdSpent => ids.first().is_some_and(|low| correlation >= *low),
                Flaw::RequestKeyed => prompts.contains(request.prompt),
                Flaw::ForgetsAfterInvalid => ids.remove(&correlation),
            };
            if spent {
                let class = if self.flaw == Flaw::SpentAnswersUnknown {
                    ModelFault::Unknown
                } else {
                    ModelFault::Invalid
                };
                return Err(ModelError::new(class, "spent"));
            }
            let len = request.prompt.len() as u64;
            let inside = request.breakpoints.iter().all(|&offset| offset <= len);
            let sorted = request.breakpoints.is_sorted();
            let marked = sorted && inside;
            let refused = match self.flaw {
                Flaw::RefusesUnmarked => request.breakpoints.is_empty(),
                Flaw::RefusesIrregular => !marked,
                Flaw::RefusesFalling => !sorted && inside,
                Flaw::RefusesPast => {
                    let first = request.breakpoints.first();
                    sorted && !inside && first.is_some_and(|&first| 0 < first && first <= len)
                }
                Flaw::RefusesRepeated => {
                    let twice = |pair: &[u64]| pair[0] == pair[1];
                    marked && request.breakpoints.windows(2).any(twice)
                }
                Flaw::RefusesEmptyPrefix => {
                    let (first, last) = (request.breakpoints.first(), request.breakpoints.last());
                    marked && first == Some(&0) && last.is_some_and(|&last| last > 0)
                }
                _ => false,
            };
            if refused {
                return Err(ModelError::new(
                    ModelFault::Invalid,
                    "the offsets are refused",
                ));
            }
            ids.insert(correlation);
            prompts.insert(request.prompt.to_vec());
            *sent += 1;
            let mut answer = InMemoryModelAccess::default().call(correlation, request)?;
            let above = match self.flaw {
                Flaw::FirstCostAboveQuote => request.prompt == b"first",
                Flaw::CostAboveQuoteAt(shape) => request.breakpoints == shape,
                _ => false,
            };
            if above {
                answer.cost = Cost::from_billionths(answer.cost.billionths() + 1);
            }
            Ok(answer)
        }

        fn forward(
            &self,
            correlation: CorrelationId,
            request: &ProviderRequest<'_>,
        ) -> Result<ModelAnswer, ModelError> {
            let mut seen = self.seen.lock().unwrap();
            let (ids, others, _) = &mut *seen;
            let mut own = correlation.to_bytes().to_vec();
            let fresh = match self.flaw {
                Flaw::ForwardApart => others.insert(own),
                Flaw::ForwardIgnoresCalls => {
                    ids.insert(correlation);
                    others.insert(own)
                }
                Flaw::ForwardSpendsWithBody => {
                    ids.insert(correlation);
                    own.extend_from_slice(request.body);
                    others.insert(own)
                }
                Flaw::HighestIdSpent => {
                    ids.last().is_none_or(|top| correlation > *top) && ids.insert(correlation)
                }
                Flaw::ForgetsAfterInvalid => !ids.remove(&correlation) && ids.insert(correlation),
                Flaw::SubmittedStaysFresh => others.contains(&own) || ids.insert(correlation),
                _ => ids.insert(correlation),
            };
            if !fresh {
                let class = if self.flaw == Flaw::SpentAnswersUnknown {
                    ModelFault::Unknown
                } else {
                    ModelFault::Invalid
                };
                return Err(ModelError::new(class, "spent"));
            }
            let mut answer = InMemoryModelAccess::default().forward(correlation, request)?;
            if self.flaw == Flaw::FirstCostAboveQuote {
                answer.cost = Cost::from_billionths(answer.cost.billionths() + 1);
            }
            Ok(answer)
        }
    }

    #[test]
    fn the_call_suite_fails_each_flawed_adapter() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let first = ModelRequest {
            prompt: b"first",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: 8,
        };
        let second = ModelRequest {
            prompt: b"second",
            ..first
        };
        let flawed = |flaw| Flawed {
            flaw,
            seen: Mutex::default(),
            quotes: AtomicU64::new(0),
        };
        let failure = |flaw, requests: [&ModelRequest<'_>; 2]| {
            let adapter = flawed(flaw);
            let payload = catch_unwind(AssertUnwindSafe(|| {
                conformance_calls(&adapter, requests, 1);
            }))
            .expect_err("the suite fails a flawed adapter");
            match payload.downcast::<String>() {
                Ok(message) => *message,
                Err(payload) => (*payload.downcast::<&str>().unwrap()).to_owned(),
            }
        };
        conformance_calls(&flawed(Flaw::Sound), [&first, &second], 1);
        conformance_calls(&flawed(Flaw::Sound), [&second, &first], 1);
        // With the eight-byte limit the stand-in's cost equals the quote, so one billionth more exceeds it.
        for (flaw, rule) in [
            (Flaw::HighestIdSpent, "rule 2"),
            (Flaw::LowestIdSpent, "rule 2"),
            (Flaw::RequestKeyed, "rule 3"),
            (Flaw::ForgetsAfterInvalid, "rule 3"),
            (Flaw::QuoteGrows, "rule 1"),
            (Flaw::QuoteAlternates, "rule 1"),
            (Flaw::SpentAnswersUnknown, "rule 3"),
            (Flaw::FirstCostAboveQuote, "rule 2"),
            (Flaw::SharedHistory, "rule 4"),
            (Flaw::SubmitSpends, "rule 2"),
        ] {
            for requests in [[&first, &second], [&second, &first]] {
                let message = failure(flaw, requests);
                assert!(message.contains(rule), "{flaw:?}: {message}");
            }
        }
        let message = failure(Flaw::Sound, [&first, &first]);
        assert!(message.contains("two distinct requests"), "{message}");
    }

    #[test]
    fn the_offsets_suite_fails_an_adapter_that_refuses_offsets_out_of_shape() {
        let model = ModelVersion::new("model-1").unwrap();
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let request = ModelRequest {
            prompt: b"first",
            breakpoints: &[2, 5],
            model: &model,
            instructions: &instructions,
            max_output: 8,
        };
        let flawed = |flaw| Flawed {
            flaw,
            seen: Mutex::default(),
            quotes: AtomicU64::new(0),
        };
        conformance_offsets(&flawed(Flaw::Sound), &request, 1);
        conformance_offsets(&InMemoryModelAccess::default(), &request, 1);
        for (flaw, shape) in [
            (Flaw::RefusesUnmarked, "[]"),
            (Flaw::RefusesIrregular, "[1, 6]"),
            (Flaw::RefusesFalling, "[5, 0]"),
            (Flaw::RefusesPast, "[1, 6]"),
            (Flaw::RefusesRepeated, "[5, 5]"),
            (Flaw::RefusesEmptyPrefix, "[0, 5]"),
        ] {
            let adapter = flawed(flaw);
            let payload = catch_unwind(AssertUnwindSafe(|| {
                conformance_offsets(&adapter, &request, 1);
            }))
            .expect_err("the suite fails an adapter that refuses offsets out of shape");
            let message = payload.downcast::<String>().unwrap();
            assert!(message.contains(shape), "{flaw:?}: {message}");
        }
        // With the eight-byte limit the stand-in's cost equals the quote, so one billionth more exceeds it.
        let adapter = flawed(Flaw::FirstCostAboveQuote);
        let payload = catch_unwind(AssertUnwindSafe(|| {
            conformance_offsets(&adapter, &request, 1);
        }))
        .expect_err(
            "the suite fails an answer of offsets out of shape that costs more than its quote",
        );
        let message = payload.downcast::<String>().unwrap();
        assert!(message.contains("costs at most its quote"), "{message}");
        let empty = ModelRequest {
            prompt: b"",
            ..request
        };
        let shapes: [(&ModelRequest<'_>, &'static [u64]); 10] = [
            (&request, &[]),
            (&request, &[1, 6]),
            (&request, &[5, 0]),
            (&request, &[6, 0]),
            (&request, &[5, 5]),
            (&request, &[0, 5]),
            (&empty, &[]),
            (&empty, &[0, 1]),
            (&empty, &[1, 0]),
            (&empty, &[0, 0]),
        ];
        for (asked, shape) in shapes {
            let adapter = flawed(Flaw::CostAboveQuoteAt(shape));
            let payload = catch_unwind(AssertUnwindSafe(|| {
                conformance_offsets(&adapter, asked, 1);
            }))
            .expect_err("the suite fails an answer above its quote at one shape alone");
            let message = payload.downcast::<String>().unwrap();
            let want = format!("offsets {shape:?} costs at most its quote");
            assert!(message.contains(&want), "{shape:?}: {message}");
        }
        // The suite sends its own shapes in place of the request's offsets, `[2, 5]` here.
        conformance_offsets(&flawed(Flaw::CostAboveQuoteAt(&[2, 5])), &request, 1);
        let stand_in = InMemoryModelAccess::default();
        conformance_offsets(&stand_in, &empty, 1);
        let logged: Vec<Vec<u64>> = stand_in
            .calls()
            .into_iter()
            .map(|sent| sent.breakpoints)
            .collect();
        assert_eq!(
            logged,
            [vec![], vec![0, 1], vec![1, 0], vec![0, 0]],
            "an empty prompt takes four shapes, the rising one from 0"
        );
        conformance_offsets(&flawed(Flaw::RefusesPast), &empty, 1);
        conformance_offsets(&flawed(Flaw::RefusesEmptyPrefix), &empty, 1);
        conformance_offsets(&flawed(Flaw::Sound), &empty, 1);
        let adapter = flawed(Flaw::RefusesRepeated);
        let payload = catch_unwind(AssertUnwindSafe(|| {
            conformance_offsets(&adapter, &empty, 1);
        }))
        .expect_err("the suite fails an adapter that refuses equal offsets of an empty prompt");
        let message = payload.downcast::<String>().unwrap();
        assert!(message.contains("offsets [0, 0] is answered"), "{message}");
        let adapter = flawed(Flaw::RefusesRepeated);
        let draws: [(u128, &[u64]); 6] = [
            (1, &[]),
            (2, &[1, 6]),
            (3, &[5, 0]),
            (4, &[6, 0]),
            (5, &[2, 5]),
            (6, &[2, 2, 5]),
        ];
        for (draw, breakpoints) in draws {
            let id = CorrelationId::mint(Timestamp::from_millis(0), draw).unwrap();
            let shaped = ModelRequest {
                breakpoints,
                ..request
            };
            let refused = adapter.call(id, &shaped).is_err();
            assert_eq!(refused, draw == 6, "{breakpoints:?}");
        }
        let adapter = flawed(Flaw::RefusesEmptyPrefix);
        let draws: [(u128, &[u64]); 7] = [
            (1, &[]),
            (2, &[1, 6]),
            (3, &[5, 0]),
            (4, &[6, 0]),
            (5, &[5, 5]),
            (6, &[0, 0]),
            (7, &[0, 5]),
        ];
        for (draw, breakpoints) in draws {
            let id = CorrelationId::mint(Timestamp::from_millis(0), draw).unwrap();
            let shaped = ModelRequest {
                breakpoints,
                ..request
            };
            let refused = adapter.call(id, &shaped).is_err();
            assert_eq!(refused, draw == 7, "{breakpoints:?}");
        }
    }

    #[test]
    fn the_submit_suite_fails_an_adapter_that_answers_new_to_a_repeat() {
        let adapter = Flawed {
            flaw: Flaw::Sound,
            seen: Mutex::default(),
            quotes: AtomicU64::new(0),
        };
        let failure = catch_unwind(AssertUnwindSafe(|| {
            conformance(&adapter, [b"first", b"second"], 1);
        }))
        .expect_err("the suite fails a repeat answered New");
        let message = failure.downcast_ref::<String>().unwrap();
        assert!(message.contains("Duplicate"), "{message}");
    }

    fn no_text() -> Vec<u8> {
        // The leading `0xff` makes the byte sequence invalid UTF-8.
        (0..100_u8).map(|at| 0xff - at).collect()
    }

    #[test]
    fn a_forward_answers_within_its_quote_and_is_logged_as_handed() {
        let (body, model) = (no_text(), ModelVersion::new("model-1").unwrap());
        let [one, two, three] =
            [1, 2, 3].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let request = ProviderRequest {
            body: &body,
            model: &model,
            max_output: 64,
        };
        let short = ProviderRequest {
            max_output: 8,
            ..request
        };
        let stand_in = InMemoryModelAccess::new(0);
        let quoted = [64, 8].map(|limit| stand_in.quote(&model, 100, limit).billionths());
        assert_eq!(quoted, [356_000, 132_000]);
        let answer = stand_in.forward(one, &request).unwrap();
        assert_eq!(
            (answer.output.len(), answer.stop, answer.cost.billionths()),
            (32, StopReason::End, 228_000)
        );
        let cut = stand_in.forward(two, &short).unwrap();
        assert_eq!(
            (cut.output.len(), cut.stop, cut.cost.billionths()),
            (8, StopReason::OutputLimit, 132_000),
            "an answer cut at the output limit costs its quote"
        );
        let scripted = ModelError::new(ModelFault::Overloaded, "a placed fault");
        stand_in.fail_next(scripted.clone());
        assert_eq!(stand_in.forward(three, &request), Err(scripted));
        let sent = |correlation, max_output| Forwarded {
            correlation,
            body: body.clone(),
            model: model.clone(),
            max_output,
        };
        assert_eq!(
            stand_in.forwards(),
            [sent(one, 64), sent(two, 8), sent(three, 64)],
            "the log holds the body, the model and the limit of each sent forward"
        );
        assert!(stand_in.calls().is_empty(), "a forward is no call");
    }

    #[test]
    fn a_hook_finds_its_forward_logged() {
        let (body, model) = (no_text(), ModelVersion::new("model-1").unwrap());
        let [answered, faulted] =
            [1, 2].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let request = ProviderRequest {
            body: &body,
            model: &model,
            max_output: 64,
        };
        let stand_in = Arc::new(InMemoryModelAccess::default());
        let logs = Arc::new(Mutex::new(Vec::new()));
        let (weak, seen) = (Arc::downgrade(&stand_in), logs.clone());
        stand_in.on_call(Box::new(move || {
            let log = weak.upgrade().unwrap().forwards();
            seen.lock().unwrap().push(log);
        }));
        assert!(stand_in.forward(answered, &request).is_ok());
        let scripted = ModelError::new(ModelFault::Server, "a placed fault");
        stand_in.fail_next(scripted.clone());
        assert_eq!(stand_in.forward(faulted, &request), Err(scripted));
        let sent = [answered, faulted].map(|correlation| Forwarded {
            correlation,
            body: body.clone(),
            model: model.clone(),
            max_output: 64,
        });
        assert_eq!(
            *logs.lock().unwrap(),
            [sent[..1].to_vec(), sent.to_vec()],
            "the hook of each sent forward finds it as the log's last entry"
        );
    }

    #[test]
    fn call_and_forward_spend_ids_in_one_set_and_submit_in_another() {
        let (body, model) = (no_text(), ModelVersion::new("model-1").unwrap());
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let request = ProviderRequest {
            body: &body,
            model: &model,
            max_output: 64,
        };
        let other = ProviderRequest {
            body: &body[..99],
            ..request
        };
        let call = ModelRequest {
            prompt: b"request",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: 64,
        };
        let [forwarded, called, submitted] =
            [1, 2, 3].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let stand_in = InMemoryModelAccess::default();
        let sent = || (stand_in.forwards().len(), stand_in.calls().len());
        let class = |refused: Result<ModelAnswer, ModelError>| refused.unwrap_err().fault();
        assert!(stand_in.forward(forwarded, &request).is_ok());
        for repeat in [&request, &other] {
            let refused = stand_in.forward(forwarded, repeat);
            assert_eq!(class(refused), ModelFault::Invalid);
            assert_eq!(sent(), (1, 0), "a repeated forward is not sent");
        }
        assert_eq!(class(stand_in.call(forwarded, &call)), ModelFault::Invalid);
        assert_eq!(sent(), (1, 0), "a call behind a forward is not sent");
        assert!(stand_in.call(called, &call).is_ok());
        assert_eq!(
            class(stand_in.forward(called, &request)),
            ModelFault::Invalid
        );
        assert_eq!(sent(), (1, 1), "a forward behind a call is not sent");
        for spent in [forwarded, called] {
            assert_eq!(stand_in.submit(spent, &body), Ok(Submitted::New));
        }
        assert_eq!(
            stand_in.submit(forwarded, &body),
            Ok(Submitted::Duplicate),
            "submit keeps a history of its own"
        );
        assert_eq!(stand_in.submit(submitted, &body), Ok(Submitted::New));
        assert!(stand_in.forward(submitted, &request).is_ok());
        assert_eq!(sent(), (2, 1), "a submitted id is fresh for a forward");
        assert_eq!(
            class(stand_in.forward(submitted, &other)),
            ModelFault::Invalid
        );
        assert_eq!(sent(), (2, 1), "its second forward is not sent");
    }

    #[test]
    fn the_forward_suite_fails_each_flawed_adapter() {
        let (body, model) = (no_text(), ModelVersion::new("model-1").unwrap());
        let instructions = InstructionVersion::new("instructions-1").unwrap();
        let first = ProviderRequest {
            body: &body,
            model: &model,
            max_output: 8,
        };
        let second = ProviderRequest {
            body: &body[..99],
            ..first
        };
        let call = ModelRequest {
            prompt: b"request",
            breakpoints: &[],
            model: &model,
            instructions: &instructions,
            max_output: 8,
        };
        let suite = |flaw, requests| {
            let adapter = Flawed {
                flaw,
                seen: Mutex::default(),
                quotes: AtomicU64::new(0),
            };
            catch_unwind(AssertUnwindSafe(|| {
                conformance_forward(&adapter, requests, &call, 1);
            }))
            .map_err(|payload| match payload.downcast::<String>() {
                Ok(message) => *message,
                Err(payload) => (*payload.downcast::<&str>().unwrap()).to_owned(),
            })
        };
        assert_eq!(suite(Flaw::Sound, [&first, &second]), Ok(()));
        for (flaw, rule) in [
            (Flaw::QuoteAlternates, "rule 1: two quotes"),
            (Flaw::QuoteGrows, "rule 1: a quote after the sends"),
            (Flaw::FirstCostAboveQuote, "rule 2: an answer costs"),
            (
                Flaw::HighestIdSpent,
                "rule 2: a forward under a fresh correlation id",
            ),
            (Flaw::ForgetsAfterInvalid, "rule 3: a spent correlation id"),
            (Flaw::SpentAnswersUnknown, "rule 3: a spent correlation id"),
            (
                Flaw::ForwardSpendsWithBody,
                "rule 3: a spent correlation id",
            ),
            (Flaw::ForwardApart, "rule 4, a call behind a forward"),
            (
                Flaw::LowestIdSpent,
                "rule 4: a call under a fresh correlation id",
            ),
            (Flaw::ForwardIgnoresCalls, "rule 4, a forward behind a call"),
            (Flaw::SharedHistory, "rule 5: submit keeps correlation ids"),
            (
                Flaw::SubmitSpends,
                "rule 5: a forward under a fresh correlation id",
            ),
            (Flaw::SubmitFrees, "rule 5, a forward behind a submit"),
            (
                Flaw::SubmittedStaysFresh,
                "rule 5, a second forward under a submitted id",
            ),
        ] {
            let message = suite(flaw, [&first, &second]).unwrap_err();
            assert!(message.contains(rule), "{flaw:?}: {message}");
        }
        let message = suite(Flaw::Sound, [&first, &first]).unwrap_err();
        assert!(message.contains("two distinct bodies"), "{message}");
    }
}
