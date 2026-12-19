use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tod_core::port_error::PortError;
use tod_core::ports::model_access::{
    ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, StopReason, Submitted, Usage,
};
use tod_core::records::{CorrelationId, Cost, ModelVersion};

use crate::wire::{
    Job, Line, Prices, STOP_END, STOP_LIMIT, STOP_REFUSAL, WireReply, WireRequest, tokens,
};
use crate::{billed, encode, fault_of, greatest_bill, in_shape};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sentence {
    Submit,
    Quote,
    Attempt,
    Role,
    Spent,
    Guess,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flaw {
    SubmitRepeatAnswersNew,
    SubmitKeyedByRequest,
    SubmitIdsByDrawAlone,
    SubmitForgetsPast64,
    SubmitSharesTheSpentIds,
    CallSpendsSubmittedIds,
    QuoteGrowsWithCalls,
    QuoteRisesBehindAThrottle,
    QuoteSendsARequest,
    QuoteLeavesOutTheOutput,
    QuoteAtTheCachedPrice,
    QuoteByTheAskedModelAlone,
    QuoteRoundsTokensDown,
    QuoteIn32Bits,
    RetriesAServerFault,
    NoReplyIsOverloaded,
    ServerFaultIsThrottled,
    OddReplyIsInvalid,
    PassesABillAboveTheQuote,
    CostIsZero,
    CostIsTheQuote,
    RefusalIsAFault,
    OutputLimitReadsAsEnd,
    NamesTheAskedModel,
    CutsTheOutputAt16,
    ThrottleIsServer,
    TooLongIsInvalid,
    UsageCountsBytes,
    RefusesNoBreakpoint,
    RefusesOutOfShape,
    RefusesEqualOffsets,
    RoleUpToTheLastBreakpoint,
    OutOfShapeKeepsTheFirstCut,
    NoBreakpointIsAllInstructions,
    SpentKeyedByRequest,
    SpentFromTheLowest,
    ForgetsAfterOneInvalid,
    SpentIdSendsAgain,
    SpentWaitsForTheFirst,
    OverlappingFirstCallsBothSend,
    AFaultFreesItsId,
    KeepsTheLast8SpentIds,
    SpentIdsByDrawAlone,
    OneHistoryForEveryValue,
    UnpricedModelQuotesTheMost,
    RejectedCallKeepsItsIdFresh,
    OverBillIsAnAnswerCutToTheQuote,
    OddStopReadsAsEnd,
    ClosedLineIsInvalid,
}

use Flaw as F;
use Sentence as S;

pub const FLAWS: [(Flaw, Sentence); 49] = [
    (F::SubmitRepeatAnswersNew, S::Submit),
    (F::SubmitKeyedByRequest, S::Submit),
    (F::SubmitIdsByDrawAlone, S::Submit),
    (F::SubmitForgetsPast64, S::Submit),
    (F::SubmitSharesTheSpentIds, S::Submit),
    (F::CallSpendsSubmittedIds, S::Submit),
    (F::QuoteGrowsWithCalls, S::Quote),
    (F::QuoteRisesBehindAThrottle, S::Quote),
    (F::QuoteSendsARequest, S::Quote),
    (F::QuoteLeavesOutTheOutput, S::Quote),
    (F::QuoteAtTheCachedPrice, S::Quote),
    (F::QuoteByTheAskedModelAlone, S::Quote),
    (F::QuoteRoundsTokensDown, S::Quote),
    (F::QuoteIn32Bits, S::Quote),
    (F::RetriesAServerFault, S::Attempt),
    (F::NoReplyIsOverloaded, S::Attempt),
    (F::ServerFaultIsThrottled, S::Attempt),
    (F::OddReplyIsInvalid, S::Attempt),
    (F::PassesABillAboveTheQuote, S::Attempt),
    (F::CostIsZero, S::Attempt),
    (F::CostIsTheQuote, S::Attempt),
    (F::RefusalIsAFault, S::Attempt),
    (F::OutputLimitReadsAsEnd, S::Attempt),
    (F::NamesTheAskedModel, S::Attempt),
    (F::CutsTheOutputAt16, S::Attempt),
    (F::ThrottleIsServer, S::Attempt),
    (F::TooLongIsInvalid, S::Attempt),
    (F::UsageCountsBytes, S::Attempt),
    (F::RefusesNoBreakpoint, S::Role),
    (F::RefusesOutOfShape, S::Role),
    (F::RefusesEqualOffsets, S::Role),
    (F::RoleUpToTheLastBreakpoint, S::Role),
    (F::OutOfShapeKeepsTheFirstCut, S::Role),
    (F::NoBreakpointIsAllInstructions, S::Role),
    (F::SpentKeyedByRequest, S::Spent),
    (F::SpentFromTheLowest, S::Spent),
    (F::ForgetsAfterOneInvalid, S::Spent),
    (F::SpentIdSendsAgain, S::Spent),
    (F::SpentWaitsForTheFirst, S::Spent),
    (F::OverlappingFirstCallsBothSend, S::Spent),
    (F::AFaultFreesItsId, S::Spent),
    (F::KeepsTheLast8SpentIds, S::Spent),
    (F::SpentIdsByDrawAlone, S::Spent),
    (F::OneHistoryForEveryValue, S::Spent),
    (F::UnpricedModelQuotesTheMost, S::Guess),
    (F::RejectedCallKeepsItsIdFresh, S::Guess),
    (F::OverBillIsAnAnswerCutToTheQuote, S::Guess),
    (F::OddStopReadsAsEnd, S::Guess),
    (F::ClosedLineIsInvalid, S::Guess),
];

static EVERY: Mutex<Vec<CorrelationId>> = Mutex::new(Vec::new());

#[derive(Default)]
struct Seen {
    submitted: Vec<(CorrelationId, Vec<u8>)>,
    spent: Vec<(CorrelationId, Vec<u8>)>,
}

pub struct BrokenModel {
    flaw: Flaw,
    line: Line,
    prices: Prices,
    bound: Duration,
    seen: Mutex<Seen>,
    calls: AtomicU64,
    throttled: AtomicBool,
    attempt: Mutex<()>,
}

fn draw(id: CorrelationId) -> u128 {
    u128::from_be_bytes(id.to_bytes()) & ((1 << 80) - 1)
}

fn fault(class: ModelFault, detail: &str) -> ModelError {
    ModelError::new(class, detail)
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl BrokenModel {
    #[must_use]
    pub fn new(flaw: Flaw, line: Line, prices: Prices, bound: Duration) -> Self {
        Self {
            flaw,
            line,
            prices,
            bound,
            seen: Mutex::default(),
            calls: AtomicU64::new(0),
            throttled: AtomicBool::new(false),
            attempt: Mutex::new(()),
        }
    }

    fn record(&self, seen: &mut Seen, correlation: CorrelationId, prompt: &[u8]) {
        seen.spent.push((correlation, prompt.to_vec()));
        if self.flaw == F::KeepsTheLast8SpentIds && seen.spent.len() > 8 {
            seen.spent.remove(0);
        }
        if self.flaw == F::OneHistoryForEveryValue {
            locked(&EVERY).push(correlation);
        }
    }

    fn forget(&self, correlation: CorrelationId) {
        let mut seen = locked(&self.seen);
        seen.spent.retain(|(id, _)| *id != correlation);
    }

    fn known(&self, seen: &Seen, correlation: CorrelationId, prompt: &[u8]) -> bool {
        let mut spent = seen.spent.iter();
        match self.flaw {
            F::SpentFromTheLowest => spent.any(|(id, _)| correlation >= *id),
            F::SpentKeyedByRequest => spent.any(|(id, sent)| *id == correlation && sent == prompt),
            F::SpentIdsByDrawAlone => spent.any(|(id, _)| draw(*id) == draw(correlation)),
            F::OneHistoryForEveryValue => locked(&EVERY).contains(&correlation),
            F::CallSpendsSubmittedIds => {
                let mut submitted = seen.submitted.iter();
                spent.any(|(id, _)| *id == correlation)
                    || submitted.any(|(id, _)| *id == correlation)
            }
            _ => spent.any(|(id, _)| *id == correlation),
        }
    }

    fn wire(&self, request: &ModelRequest<'_>) -> WireRequest {
        let (prompt, offsets) = (request.prompt, request.breakpoints);
        let len = prompt.len();
        let shaped = in_shape(len as u64, offsets);
        let mut sent = encode(request);
        let cut = match self.flaw {
            F::RoleUpToTheLastBreakpoint if shaped => offsets.last().copied(),
            F::OutOfShapeKeepsTheFirstCut if !shaped => offsets.first().copied(),
            F::NoBreakpointIsAllInstructions if offsets.is_empty() => Some(len as u64),
            _ => None,
        };
        if let Some(cut) = cut {
            let cut = usize::try_from(cut).unwrap_or(len).min(len);
            sent.system = prompt[..cut].to_vec();
            sent.data = prompt[cut..].to_vec();
        }
        sent
    }

    fn attempt_once(
        &self,
        request: &ModelRequest<'_>,
        quote: u64,
    ) -> Result<ModelAnswer, ModelError> {
        let (reply, replies) = mpsc::channel();
        let job = Job {
            request: self.wire(request),
            reply,
        };
        if self.line.send(job).is_err() {
            let class = if self.flaw == F::ClosedLineIsInvalid {
                ModelFault::Invalid
            } else {
                ModelFault::Overloaded
            };
            return Err(fault(class, "the provider's line is closed"));
        }
        match replies.recv_timeout(self.bound) {
            Ok(reply) => self.answer_of(request, quote, reply),
            Err(_) if self.flaw == F::NoReplyIsOverloaded => {
                Err(fault(ModelFault::Overloaded, "no reply"))
            }
            Err(_) => Err(fault(ModelFault::Unknown, "no reply")),
        }
    }

    fn class_of(&self, status: u16) -> ModelFault {
        match (self.flaw, status) {
            (F::ServerFaultIsThrottled, 500) => ModelFault::Throttled,
            (F::ThrottleIsServer, 429) => ModelFault::Server,
            (F::TooLongIsInvalid, 413) => ModelFault::Invalid,
            _ => fault_of(status),
        }
    }

    fn stop_of(&self, word: &str) -> Result<StopReason, ModelError> {
        let flaw = self.flaw;
        match word {
            STOP_END => Ok(StopReason::End),
            STOP_LIMIT if flaw == F::OutputLimitReadsAsEnd => Ok(StopReason::End),
            STOP_LIMIT => Ok(StopReason::OutputLimit),
            STOP_REFUSAL if flaw == F::RefusalIsAFault => {
                Err(fault(ModelFault::Invalid, "the model refused"))
            }
            STOP_REFUSAL => Ok(StopReason::Refused),
            _ if flaw == F::OddReplyIsInvalid => Err(fault(ModelFault::Invalid, "a stop word")),
            _ if flaw == F::OddStopReadsAsEnd => Ok(StopReason::End),
            _ => Err(fault(ModelFault::Unknown, "a stop word")),
        }
    }

    fn answer_of(
        &self,
        request: &ModelRequest<'_>,
        quote: u64,
        reply: WireReply,
    ) -> Result<ModelAnswer, ModelError> {
        let flaw = self.flaw;
        if reply.status != 200 {
            return Err(fault(self.class_of(reply.status), "a status"));
        }
        let stop = self.stop_of(&reply.stop)?;
        let model = if flaw == F::NamesTheAskedModel {
            request.model.clone()
        } else {
            ModelVersion::new(&reply.model)
                .map_err(|_| fault(ModelFault::Unknown, "the reply names no model"))?
        };
        let mut usage = Usage {
            input: reply.input_tokens,
            cached: reply.cached_tokens,
            output: reply.output_tokens,
        };
        let counted = usage.output == tokens(reply.output.len() as u64)
            && usage.output <= u64::from(request.max_output)
            && usage.input == tokens(request.prompt.len() as u64)
            && usage.cached <= usage.input;
        let bill = self
            .prices
            .bill(&reply.model, usage.input, usage.cached, usage.output);
        let mut cost = match bill {
            Some(bill) if counted && bill <= quote => bill,
            Some(bill) if flaw == F::PassesABillAboveTheQuote => bill,
            _ if flaw == F::OverBillIsAnAnswerCutToTheQuote => quote,
            _ => {
                let error = fault(ModelFault::Server, "the reply passes its bounds");
                return Err(billed(error, bill));
            }
        };
        if flaw == F::CostIsZero {
            cost = 0;
        }
        if flaw == F::CostIsTheQuote {
            cost = quote;
        }
        let mut output = reply.output;
        if flaw == F::CutsTheOutputAt16 {
            output.truncate(16);
        }
        if flaw == F::UsageCountsBytes {
            usage = Usage {
                input: request.prompt.len() as u64,
                cached: usage.cached * 4,
                output: output.len() as u64,
            };
        }
        Ok(ModelAnswer {
            output,
            model,
            usage,
            cost: Cost::from_billionths(cost),
            stop,
        })
    }

    fn refuses(&self, request: &ModelRequest<'_>) -> bool {
        let offsets = request.breakpoints;
        let shaped = in_shape(request.prompt.len() as u64, offsets);
        match self.flaw {
            F::RefusesNoBreakpoint => offsets.is_empty(),
            F::RefusesOutOfShape => !offsets.is_empty() && !shaped,
            F::RefusesEqualOffsets => offsets.windows(2).any(|pair| pair[0] == pair[1]),
            _ => false,
        }
    }

    fn published(&self, model: &str, prompt_len: u64, max_output: u32) -> u64 {
        let flaw = self.flaw;
        let Some(price) = self.prices.of(model) else {
            let most = flaw == F::UnpricedModelQuotesTheMost;
            return if most { u64::MAX } else { 0 };
        };
        let whole = greatest_bill(&self.prices, model, prompt_len, max_output).unwrap_or(0);
        let input = tokens(prompt_len);
        let limit = u128::from(max_output);
        let sum = match flaw {
            F::QuoteLeavesOutTheOutput => u128::from(whole) - limit * u128::from(price.output),
            F::QuoteAtTheCachedPrice => {
                u128::from(input) * u128::from(price.cached) + limit * u128::from(price.output)
            }
            F::QuoteByTheAskedModelAlone => {
                u128::from(input) * u128::from(price.input) + limit * u128::from(price.output)
            }
            F::QuoteRoundsTokensDown => {
                u128::from(whole) - u128::from(input - prompt_len / 4) * u128::from(price.input)
            }
            F::QuoteIn32Bits => u128::from(whole & u64::from(u32::MAX)),
            F::QuoteGrowsWithCalls => {
                u128::from(whole) + u128::from(self.calls.load(Ordering::SeqCst))
            }
            F::QuoteRisesBehindAThrottle if self.throttled.load(Ordering::SeqCst) => {
                u128::from(whole) * 2
            }
            _ => u128::from(whole),
        };
        u64::try_from(sum).unwrap_or(u64::MAX)
    }
}

impl ModelAccess for BrokenModel {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        let flaw = self.flaw;
        let mut seen = locked(&self.seen);
        let held = seen.submitted.iter().any(|(id, bytes)| {
            let same = if flaw == F::SubmitIdsByDrawAlone {
                draw(*id) == draw(correlation)
            } else {
                *id == correlation
            };
            same && (flaw != F::SubmitKeyedByRequest || bytes == request)
        });
        let shared = flaw == F::SubmitSharesTheSpentIds
            && seen.spent.iter().any(|(id, _)| *id == correlation);
        if held || shared {
            let repeat = flaw == F::SubmitRepeatAnswersNew;
            return Ok(if repeat {
                Submitted::New
            } else {
                Submitted::Duplicate
            });
        }
        seen.submitted.push((correlation, request.to_vec()));
        if flaw == F::SubmitForgetsPast64 && seen.submitted.len() > 64 {
            seen.submitted.remove(0);
        }
        Ok(Submitted::New)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        if self.flaw == F::QuoteSendsARequest {
            let (reply, replies) = mpsc::channel();
            let request = WireRequest {
                model: model.as_str().to_owned(),
                system: Vec::new(),
                data: Vec::new(),
                marks: Vec::new(),
                max_tokens: 0,
            };
            if self.line.send(Job { request, reply }).is_ok() {
                let _ = replies.recv_timeout(self.bound);
            }
        }
        Cost::from_billionths(self.published(model.as_str(), prompt_len, max_output))
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let flaw = self.flaw;
        let _held = (flaw == F::SpentWaitsForTheFirst).then(|| locked(&self.attempt));
        self.calls.fetch_add(1, Ordering::SeqCst);
        let racing = flaw == F::OverlappingFirstCallsBothSend;
        let spent = {
            let mut seen = locked(&self.seen);
            let known = self.known(&seen, correlation, request.prompt);
            if known && flaw == F::ForgetsAfterOneInvalid {
                seen.spent.retain(|(id, _)| *id != correlation);
            }
            if !known && !racing {
                self.record(&mut seen, correlation, request.prompt);
            }
            known
        };
        if spent {
            if flaw == F::SpentIdSendsAgain {
                let _ = self.attempt_once(request, u64::MAX);
            }
            return Err(fault(ModelFault::Invalid, "the correlation id is spent"));
        }
        if racing {
            std::thread::sleep(Duration::from_millis(2));
            self.record(&mut locked(&self.seen), correlation, request.prompt);
        }
        let (asked, len) = (request.model.as_str(), request.prompt.len() as u64);
        let Some(quote) = greatest_bill(&self.prices, asked, len, request.max_output) else {
            if flaw == F::RejectedCallKeepsItsIdFresh {
                self.forget(correlation);
            }
            return Err(fault(
                ModelFault::Invalid,
                "the price table lacks the model",
            ));
        };
        if self.refuses(request) {
            return Err(fault(ModelFault::Invalid, "the offsets"));
        }
        let mut outcome = self.attempt_once(request, quote);
        let failed = |outcome: &Result<ModelAnswer, ModelError>, class| {
            outcome.as_ref().err().map(ModelError::fault) == Some(class)
        };
        if flaw == F::RetriesAServerFault && failed(&outcome, ModelFault::Server) {
            outcome = self.attempt_once(request, quote);
        }
        if failed(&outcome, ModelFault::Throttled) {
            self.throttled.store(true, Ordering::SeqCst);
        }
        if outcome.is_err() && flaw == F::AFaultFreesItsId {
            self.forget(correlation);
        }
        outcome
    }
}
