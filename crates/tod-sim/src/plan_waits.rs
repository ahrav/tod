//! The wait rows of the task plan: their correlation ids, deadlines and the completions around registration.

use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{
    CancelRule, CorrelationId, DeliveryId, EventKind, Key, Timestamp, Trigger,
};
use tod_core::verbs::WaitRequest;

use crate::ports::Verb;
use crate::scenarios::{Push, View};
use crate::seed::below;

/// `WaitRow::request` measures these durations from its `now` argument: within one lease term, past it, and
/// past two.
pub const DEADLINES_MS: [u64; 4] = [5_000, 20_000, 45_000, 90_000];

/// When a row's completion arrives: `Early`, a `reorder` form drawn only where the run enables `reorder`, at
/// once, so it is stored before the wait registers; `Racing` while
/// a verb in flight registers its wait, or once the wait is stored; `Late` once the wait is stored; `Never`, so
/// the wait times out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrives {
    Early,
    Racing,
    Late,
    Never,
}

const CLASSES: [Arrives; 4] = [
    Arrives::Early,
    Arrives::Racing,
    Arrives::Late,
    Arrives::Never,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitRow {
    pub correlation: CorrelationId,
    pub after_ms: u64,
    pub arrives: Arrives,
}

pub(crate) fn pick<T: Copy>(params: &InMemoryEntropy, from: &[T]) -> T {
    let at = below(params, u64::try_from(from.len()).expect("a short list"));
    from[usize::try_from(at).expect("a draw below a short list fits")]
}

impl WaitRow {
    /// Draws the row with its id minted at `at`; `Early` stands among the classes only with `reorder`.
    ///
    /// # Panics
    ///
    /// Where `at` lies outside the time range of an id.
    #[must_use]
    pub fn draw(params: &InMemoryEntropy, at: Timestamp, reorder: bool) -> Self {
        let correlation = CorrelationId::mint(at, params.next_u128());
        let classes = if reorder { &CLASSES[..] } else { &CLASSES[1..] };
        Self {
            correlation: correlation
                .expect("the store's start lies inside the time range of an id"),
            after_ms: pick(params, &DEADLINES_MS),
            arrives: pick(params, classes),
        }
    }

    #[must_use]
    pub fn request(&self, now: Timestamp) -> WaitRequest {
        let deadline = Timestamp::from_millis(now.as_millis().saturating_add(self.after_ms));
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        WaitRequest::new(self.correlation, trigger, deadline, rule)
    }

    /// The completion's arrival on fixture source 0 under the key of `delivery`.
    #[must_use]
    pub fn completion(&self, delivery: &DeliveryId) -> Option<Push> {
        let correlation = self.correlation;
        let stored = move |view: &View<'_>| {
            let wait = view
                .world
                .host()
                .record_store()
                .get(&Key::Wait(correlation));
            wait.expect("the in-memory store answers every read")
                .is_some()
        };
        let registering = move |view: &View<'_>| {
            view.in_flight.iter().any(|mark| match &mark.verb {
                Verb::RegisterWait(id) => *id == correlation,
                Verb::CommitStep { waits, .. } => waits.contains(&correlation),
                _ => false,
            })
        };
        let ready: Box<dyn Fn(&View<'_>) -> bool + Send> = match self.arrives {
            Arrives::Early => Box::new(|_| true),
            Arrives::Racing => Box::new(move |view| registering(view) || stored(view)),
            Arrives::Late => Box::new(stored),
            Arrives::Never => return None,
        };
        let key = delivery.key().clone();
        let content = move |_: &View<'_>| {
            let kind = EventKind::new("completion").expect("a valid label");
            let arrival = Arrival::new(key.clone(), kind, Vec::new(), b"done".to_vec());
            arrival.with_correlation_id(correlation)
        };
        Some(Push {
            source: 0,
            ready,
            content: Box::new(content),
        })
    }
}
