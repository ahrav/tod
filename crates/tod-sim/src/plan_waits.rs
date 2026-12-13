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

/// When a row's completion arrives: `Early` at once, so it is stored before the wait registers; `Racing` while
/// a verb in flight registers its wait, or once the wait is stored; `Late` once the wait is stored; `Never`, so
/// the wait times out. A completion taken in before its wait is stored is a `reorder` form of the fault table,
/// so `Early` and `Racing` stand only where the run enables `reorder`: a `Racing` release inside a registration
/// that then fails leaves the completion stored with no wait.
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

/// The classes without `reorder`: `Racing`'s place takes `Late`, so the draw keeps its bound of three.
const IN_ORDER: [Arrives; 3] = [Arrives::Late, Arrives::Late, Arrives::Never];

/// A wait row of the plan: the correlation id of its wait, its deadline as a duration, and the arrival class of
/// its completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitRow {
    pub correlation: CorrelationId,
    /// The deadline's distance from the `now` that `request` takes: the store's time at which the run step
    /// builds the request.
    pub after_ms: u64,
    pub arrives: Arrives,
}

fn pick<T: Copy>(params: &InMemoryEntropy, from: &[T]) -> T {
    let at = below(params, u64::try_from(from.len()).expect("a short list"));
    from[usize::try_from(at).expect("a draw below a short list fits")]
}

impl WaitRow {
    /// Draws the row with its id minted at `at`. Without `reorder` the class draw leaves `Early` out and takes
    /// `Late` in `Racing`'s place, so no completion arrives before its wait.
    ///
    /// # Panics
    ///
    /// Where `at` lies outside the time range of an id.
    #[must_use]
    pub fn draw(params: &InMemoryEntropy, at: Timestamp, reorder: bool) -> Self {
        let correlation = CorrelationId::mint(at, params.next_u128());
        let classes = if reorder { &CLASSES[..] } else { &IN_ORDER[..] };
        Self {
            correlation: correlation
                .expect("the store's start lies inside the time range of an id"),
            after_ms: pick(params, &DEADLINES_MS),
            arrives: pick(params, classes),
        }
    }

    /// The registration of the row's wait, with the deadline `after_ms` past `now`, saturating at the largest
    /// timestamp. The run step passes the store's time as `now`, which a skewed slot clock does not change. A
    /// registration made again whose deadline would equal the stored wait's takes the next millisecond instead,
    /// or the one before at the largest timestamp.
    #[must_use]
    pub fn request(&self, now: Timestamp) -> WaitRequest {
        let deadline = Timestamp::from_millis(now.as_millis().saturating_add(self.after_ms));
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        WaitRequest::new(self.correlation, trigger, deadline, rule)
    }

    /// The completion's arrival on fixture source 0 under the key of `delivery`; `None` for `Arrives::Never`.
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
