//! `ModelAccess::submit` sends a request to a model under the correlation id of the wait that its answer
//! settles; `Submitted` states its repeat rule. `quote` prices a request from its sizes, and `call` makes one
//! provider attempt and returns the answer or a fault of seven classes.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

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
    /// Rising byte offsets at which a cached prefix ends.
    pub breakpoints: &'a [u64],
    pub model: &'a ModelVersion,
    pub instructions: &'a InstructionVersion,
    /// Output limit in the adapter's unit.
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
    /// `Overloaded` covers provider capacity refusals and cases where the adapter can establish that the
    /// request remained local.
    Overloaded,
    /// The request is too long for the model.
    TooLong,
    /// The provider failed while it handled the request.
    Server,
    /// The adapter lacks a valid answer, and the request may have reached the provider.
    Unknown,
    /// The provider rejects the request permanently. A call under a spent correlation id also yields `Invalid`.
    Invalid,
    /// Authentication, permission or billing refused the caller.
    Unauthorized,
}

/// `BackOff`, `Compact` and `Retry` permit a new `call` with a fresh correlation id and reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// Equal arguments give equal quotes.
    #[must_use = "a quote is the bound of the cost a caller reserves"]
    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost;

    /// The first `call` under a correlation id makes one provider attempt and blocks until the provider
    /// returns an answer or a fault; every later `call` under that id returns `Invalid` locally. An answer
    /// costs at most its request's quote.
    ///
    /// `correlation` pairs one reservation with one attempt, and `call` delivers the outcome through its
    /// return value alone. An adapter reports a failed request under a class that charges zero only where it
    /// can show that the provider billed nothing for it, and under `Server` or `Unknown` otherwise.
    ///
    /// The prompt's bytes before its first breakpoint are the host's instruction text, and the adapter treats
    /// every later byte as data. A fault's detail is for the adapter's operator.
    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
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

/// The seed, the prompt, the model and the output limit determine the answer. The prompt's length and the
/// output limit determine the quote, which bounds the answer's cost.
pub struct InMemoryModelAccess {
    seed: u64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    accepted: BTreeSet<CorrelationId>,
    spent: BTreeSet<CorrelationId>,
    calls: Vec<Sent>,
    scripted: Option<ModelError>,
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

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, request: &ModelRequest<'_>) -> ModelAnswer {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&[Self::ENCODING_VERSION]);
        let mut field = |bytes: &[u8]| {
            hasher.update(&(bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        field(&self.seed.to_le_bytes());
        field(request.model.as_str().as_bytes());
        field(request.prompt);
        let digest = hasher.finalize();
        let output =
            digest.as_bytes()[..request.max_output.min(Self::DIGEST_LEN) as usize].to_vec();
        let usage = Usage {
            input: request.prompt.len() as u64,
            cached: 0,
            output: output.len() as u64,
        };
        ModelAnswer {
            output,
            model: request.model.clone(),
            usage,
            cost: Self::price(usage.input, usage.output),
            stop: if request.max_output < Self::DIGEST_LEN {
                StopReason::OutputLimit
            } else {
                StopReason::End
            },
        }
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
        let (scripted, hook) = {
            let mut state = self.lock();
            if !state.spent.insert(correlation) {
                return Err(ModelError::new(
                    ModelFault::Invalid,
                    "the correlation id is spent",
                ));
            }
            // Each field is named, so a field added to `ModelRequest` fails the build here.
            let ModelRequest {
                prompt,
                breakpoints,
                model,
                instructions,
                max_output,
            } = *request;
            state.calls.push(Sent {
                correlation,
                prompt: prompt.to_vec(),
                breakpoints: breakpoints.to_vec(),
                model: model.clone(),
                instructions: instructions.clone(),
                max_output,
            });
            (state.scripted.take(), state.hook.clone())
        };
        if let Some(hook) = hook {
            hook();
        }
        scripted.map_or_else(|| Ok(self.answer(request)), Err)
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

/// Callers supply two distinct `requests` that `model` can answer. The suite calls under the two correlation
/// ids it mints from `run` with the draws `0x8000` and `0x8001`, so a caller over a shared adapter passes a
/// fresh `run` for each call.
///
/// # Panics
///
/// `conformance_calls` panics if `requests` are equal or if a rule fails, and it stops at the first failure.
pub fn conformance_calls(model: &dyn ModelAccess, requests: [&ModelRequest<'_>; 2], run: u64) {
    assert_ne!(
        requests[0], requests[1],
        "the caller passes two distinct requests"
    );
    let ids = [0x8000, 0x8001].map(|draw| {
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
    let fresh = |at: usize| {
        let answer = model
            .call(ids[at], requests[at])
            .expect("rule 2: a call under a fresh correlation id answers");
        assert!(
            answer.cost <= quotes[at],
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
    // Spending the higher correlation id leaves the lower id fresh.
    fresh(1);
    spent(ids[1], requests[0]);
    fresh(0);
    spent(ids[0], requests[0]);
    spent(ids[1], requests[1]);
    spent(ids[0], requests[1]);
    for (request, first) in requests.into_iter().zip(quotes) {
        assert_eq!(
            quote(request),
            first,
            "rule 1: a quote after the calls equals the quote before them"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{
        InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRecovery,
        ModelRequest, Sent, StopReason, Submitted, Usage, conformance_calls,
    };
    use crate::port_error::{PortError, PortErrorKind};
    use crate::records::{CorrelationId, Cost, InstructionVersion, ModelVersion, Timestamp};
    use std::collections::BTreeSet;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Mutex;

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
        let [submitted, called] =
            [1, 2].map(|draw| CorrelationId::mint(Timestamp::from_millis(1), draw).unwrap());
        let stand_in = InMemoryModelAccess::default();
        assert_eq!(stand_in.submit(submitted, b"request"), Ok(Submitted::New));
        assert!(stand_in.call(submitted, &request).is_ok());
        assert!(stand_in.call(called, &request).is_ok());
        assert_eq!(stand_in.submit(called, b"request"), Ok(Submitted::New));
        assert_eq!(
            stand_in.submit(submitted, b"request"),
            Ok(Submitted::Duplicate)
        );
        let logged = stand_in.calls().len();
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
        assert_eq!(
            stand_in.call(one, &irregular),
            InMemoryModelAccess::default().call(one, &regular)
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
        RequestKeyed,
        ForgetsAfterInvalid,
        QuoteGrows,
    }

    struct Flawed {
        flaw: Flaw,
        seen: Mutex<(BTreeSet<CorrelationId>, BTreeSet<Vec<u8>>, u64)>,
    }

    impl ModelAccess for Flawed {
        fn submit(&self, _: CorrelationId, _: &[u8]) -> Result<Submitted, PortError> {
            Ok(Submitted::New)
        }

        fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
            let quote = InMemoryModelAccess::default().quote(model, prompt_len, max_output);
            let grown = if self.flaw == Flaw::QuoteGrows {
                self.seen.lock().unwrap().2
            } else {
                0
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
                Flaw::Sound | Flaw::QuoteGrows => ids.contains(&correlation),
                Flaw::HighestIdSpent => ids.last().is_some_and(|top| correlation <= *top),
                Flaw::RequestKeyed => prompts.contains(request.prompt),
                Flaw::ForgetsAfterInvalid => ids.remove(&correlation),
            };
            if spent {
                return Err(ModelError::new(ModelFault::Invalid, "spent"));
            }
            ids.insert(correlation);
            prompts.insert(request.prompt.to_vec());
            *sent += 1;
            InMemoryModelAccess::default().call(correlation, request)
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
        };
        conformance_calls(&flawed(Flaw::Sound), [&first, &second], 1);
        for (flaw, rule) in [
            (Flaw::HighestIdSpent, "rule 2"),
            (Flaw::RequestKeyed, "rule 3"),
            (Flaw::ForgetsAfterInvalid, "rule 3"),
            (Flaw::QuoteGrows, "rule 1"),
        ] {
            let adapter = flawed(flaw);
            let failure = catch_unwind(AssertUnwindSafe(|| {
                conformance_calls(&adapter, [&first, &second], 1);
            }))
            .expect_err("the suite fails a flawed adapter");
            let message = failure.downcast_ref::<String>().unwrap();
            assert!(message.contains(rule), "{flaw:?}: {message}");
        }
    }
}
