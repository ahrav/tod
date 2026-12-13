//! The `burst` scenario: two pump slots and one probe slot on two sources.

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{DeliveryId, DeliveryKey, EventKind};

use crate::engine;
use crate::faults::Profile;
use crate::plan::{BurstPlan, Hold, Planned, Shape, burst};
use crate::ports::Verb;
use crate::report::{Case, Oracle, Report, Word};
use crate::roles::Role;
use crate::roles::intake::{Probe, Pump, cursor};
use crate::scenarios::{Push, Scenario, View};
use crate::seed::{Stream, stream};

/// Case I1: 20 to 50 arrivals on both sources with the pumps running, repeats inside a read and across reads,
/// batch sizes on both sides of the intake commit bound, crashes between a commit and its `ack`, and failed
/// reads and acknowledgements.
pub const I1: &str = "sim::i1::intake_never_runs_ahead_of_stored_events";
/// Case I5: the pumps rest while the burst is pushed, then they pump; probes with the store clock at a
/// source's staleness bound and one millisecond past it; failed source reads; the second source receives no
/// arrival and stays unread in half the seeds.
pub const I5: &str = "sim::i5::burst_and_health_while_the_service_is_stopped";
/// The digest case of package 10: case I1's workload with all five words enabled whatever the cohort.
pub const DIGEST: &str =
    "acceptance::p10::two_runs_of_one_seed_give_one_line_and_the_next_another_digest";

const I1_PROFILE: Profile = Profile {
    episodes: &[],
    drawn_crashes: true,
    all_words: false,
};
const I5_PROFILE: Profile = Profile {
    episodes: &[],
    drawn_crashes: false,
    all_words: false,
};
const DIGEST_PROFILE: Profile = Profile {
    all_words: true,
    ..I1_PROFILE
};

/// The cases of the `burst` scenario: `I1`, `I5` and `DIGEST`.
#[must_use]
pub fn cases() -> Vec<Case> {
    vec![
        Case {
            name: I1,
            invariant: 1,
            run: |seed, oracle| play(I1, Shape::Interleaved, I1_PROFILE, seed, oracle),
        },
        Case {
            name: I5,
            invariant: 5,
            run: |seed, oracle| play(I5, Shape::Stopped, I5_PROFILE, seed, oracle),
        },
        Case {
            name: DIGEST,
            invariant: 1,
            run: |seed, oracle| play(DIGEST, Shape::Interleaved, DIGEST_PROFILE, seed, oracle),
        },
    ]
}

fn play(case: &'static str, shape: Shape, profile: Profile, seed: u64, oracle: Oracle) -> Report {
    let repeats = profile.words(seed).contains(&Word::Duplicate);
    let plan = burst(&stream(case, seed, Stream::Params), shape, repeats);
    engine::run(scenario(plan, profile), case, seed, oracle)
}

/// The scenario of `plan`: slots 0 and 1 pump every source and rest while fewer than `plan.rest` pushes stand,
/// and slot 2 probes both sources.
#[must_use]
pub fn scenario(plan: BurstPlan, profile: Profile) -> Scenario {
    let BurstPlan {
        fixture,
        arrivals,
        batch,
        rest,
        expected,
        decisions,
    } = plan;
    let pump = || -> Box<dyn Role> {
        Box::new(Pump {
            batch: batch.clone(),
            hold: Box::new(move |ctx| ctx.world().pushed() < rest),
        })
    };
    let probe: Box<dyn Role> = Box::new(Probe::new(vec![0, 1]));
    Scenario {
        slots: vec![vec![pump()], vec![pump()], vec![probe]],
        decisions,
        fixture,
        arrivals: arrivals.into_iter().map(push).collect(),
        expected,
        profile,
    }
}

fn key(planned: &Planned) -> DeliveryKey {
    DeliveryKey::new(&format!("k{}", planned.key)).expect("a valid key")
}

fn push(planned: Planned) -> Push {
    let ready = move |view: &View<'_>| {
        let source = &view.world.fixture().sources[planned.source].source;
        match planned.hold {
            Hold::Free => true,
            Hold::Probe => view
                .in_flight
                .iter()
                .any(|mark| matches!(mark.verb, Verb::IntakeHealth(_))),
            Hold::Stored(length) => {
                let position = cursor(view.world, source).map_or(0, |cursor| cursor.position.get());
                usize::try_from(position).is_ok_and(|position| position >= length)
            }
            Hold::Event => {
                let delivery = DeliveryId::new(source.clone(), key(&planned));
                let event = view
                    .world
                    .host()
                    .record_store()
                    .event_by_delivery(&delivery);
                event
                    .expect("the in-memory store answers every read")
                    .is_some()
            }
        }
    };
    let content = move |_: &View<'_>| {
        let kind = EventKind::new("request").expect("a valid label");
        let payload = format!("payload {}", planned.key).into_bytes();
        Arrival::new(key(&planned), kind, Vec::new(), payload)
    };
    Push {
        source: planned.source,
        ready: Box::new(ready),
        content: Box::new(content),
    }
}

#[cfg(test)]
mod tests {
    use super::{DIGEST, I1, cases};
    use crate::report::Oracle;

    /// Seed 0 is cohort 0, which enables no word: the digest case's report lists words there, and case I1's
    /// lists none.
    #[test]
    fn the_digest_case_enables_the_five_words_at_seed_0() {
        let report = |name| {
            let case = cases().into_iter().find(|case| case.name == name);
            (case.expect("the case").run)(0, Oracle::On)
        };
        let digest = report(DIGEST);
        assert!(digest.failure.is_none(), "{:?}", digest.failure_text());
        assert!(!digest.words.is_empty(), "{}", digest.line());
        assert!(report(I1).words.is_empty());
    }
}
