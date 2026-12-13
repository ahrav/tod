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

/// Case I1: 20 to 50 arrivals with the pumps running, on both sources in half the plans and on the first source
/// alone in the other half, repeats inside a read and across reads,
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
fn scenario(plan: BurstPlan, profile: Profile) -> Scenario {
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
    use super::{DIGEST, I1, I5, I5_PROFILE, cases};
    use crate::engine::KIND_PUSH;
    use crate::engine::witness::ROW_1_STORED;
    use crate::plan::{Shape, burst};
    use crate::report::{Decision, Oracle, Report, Word};
    use crate::roles::intake::{PROBE, PUMP};
    use crate::seed::{Stream, stream};

    fn report(name: &str, seed: u64) -> Report {
        let case = cases().into_iter().find(|case| case.name == name);
        (case.expect("the case").run)(seed, Oracle::On)
    }

    /// Seed 0 is cohort 0, which enables no word: the digest case's report lists words there, and case I1's
    /// lists none.
    #[test]
    fn the_digest_case_enables_the_five_words_at_seed_0() {
        let digest = report(DIGEST, 0);
        assert!(digest.failure.is_none(), "{:?}", digest.failure_text());
        assert!(!digest.words.is_empty(), "{}", digest.line());
        assert!(report(I1, 0).words.is_empty());
    }

    fn first(records: &[Decision], kind: u16) -> usize {
        let at = records.iter().position(|record| record.kind == kind);
        at.unwrap_or_else(|| panic!("a record of kind {kind:#x}"))
    }

    /// Case I5 at seed 0, fault-free and with no repeat: the trace starts with the plan's decisions, the probe's
    /// pick comes ahead of the first push, every planned push comes ahead of the first pump's pick, and the
    /// pumps then store the burst.
    #[test]
    fn the_stopped_burst_is_pushed_under_the_first_probe_ahead_of_every_pump() {
        let repeats = I5_PROFILE.words(0).contains(&Word::Duplicate);
        let plan = burst(&stream(I5, 0, Stream::Params), Shape::Stopped, repeats);
        assert!(!repeats && plan.rest > 0 && plan.rest == plan.arrivals.len());
        let run = report(I5, 0);
        assert!(run.failure.is_none(), "{:?}", run.failure_text());
        let records = run.trace.records();
        let head: Vec<(u16, u64)> = records[..plan.decisions.len()]
            .iter()
            .map(|record| (record.kind, record.value))
            .collect();
        assert_eq!(head, plan.decisions, "the plan leads the trace");
        let pump = first(records, PUMP);
        assert!(first(records, PROBE) < first(records, KIND_PUSH));
        let pushed = records[..pump]
            .iter()
            .filter(|record| record.kind == KIND_PUSH);
        assert_eq!(
            pushed.count(),
            plan.rest,
            "the whole burst ahead of the pumps"
        );
        assert!(
            run.witnesses
                .get(ROW_1_STORED)
                .is_some_and(|count| *count > 0)
        );
    }

    /// Case I1 at seed 0: the trace starts with the plan's decisions, and a held push lands after the first
    /// pump's pick, inside the running pumps.
    #[test]
    fn an_interleaved_plan_pushes_its_held_arrivals_after_the_pumps_start() {
        let plan = burst(&stream(I1, 0, Stream::Params), Shape::Interleaved, false);
        let run = report(I1, 0);
        assert!(run.failure.is_none(), "{:?}", run.failure_text());
        let records = run.trace.records();
        let head: Vec<(u16, u64)> = records[..plan.decisions.len()]
            .iter()
            .map(|record| (record.kind, record.value))
            .collect();
        assert_eq!(head, plan.decisions);
        let pump = first(records, PUMP);
        assert!(
            records[pump..]
                .iter()
                .any(|record| record.kind == KIND_PUSH)
        );
    }

    /// Case I5 over seeds 0 to 63: the probe slot picks each of the two sources in every run, also in the plans
    /// whose second source receives no arrival, so the health of a source that was never checked is probed.
    #[test]
    fn the_probe_slot_of_a_stopped_burst_picks_the_unread_source_too() {
        let mut unread = 0;
        for seed in 0..64 {
            let repeats = I5_PROFILE.words(seed).contains(&Word::Duplicate);
            let plan = burst(&stream(I5, seed, Stream::Params), Shape::Stopped, repeats);
            unread += usize::from(plan.arrivals.iter().all(|planned| planned.source == 0));
            let run = report(I5, seed);
            assert!(run.failure.is_none(), "{:?}", run.failure_text());
            let probes = run.trace.records().iter();
            let picked: std::collections::BTreeSet<u64> = probes
                .filter(|record| record.kind == PROBE)
                .map(|record| record.value & u64::from(u32::MAX))
                .collect();
            assert_eq!(
                picked.into_iter().collect::<Vec<_>>(),
                [0, 1],
                "seed {seed}: the sources the probe slot picked"
            );
        }
        assert!(
            unread > 0,
            "a plan of seeds 0 to 63 leaves the second source unread"
        );
    }

    /// The registered digest case at seeds 0 and 64, which share their cohort and their episode digit, records two
    /// different plans: the case's params stream follows the seed, for this sampled pair.
    #[test]
    fn the_digest_case_draws_its_plan_from_the_seed() {
        let plan = |seed| {
            let run = report(DIGEST, seed);
            let records = run.trace.records().iter();
            let planned = records.filter(|record| (0x0410..=0x0415).contains(&record.kind));
            planned
                .map(|record| (record.kind, record.value))
                .collect::<Vec<_>>()
        };
        let (first, second) = (plan(0), plan(64));
        assert!(!first.is_empty());
        assert_ne!(first, second);
    }

    /// A stored-length hold opens once its own source has stored that many deliveries, and an event hold once
    /// its own delivery's event is stored; the peer source and another key leave both shut.
    #[test]
    fn each_hold_opens_on_its_own_source_and_its_own_delivery() {
        use crate::plan::{Hold, Planned};
        use crate::roles::fixture::always;
        use crate::roles::{Did, Role};
        use crate::scenarios::View;
        use crate::world::testing::{A, arrival, rig};

        let rig = rig();
        let world = &rig.shared.world;
        let mut slot = rig.slot(A, 0);
        let mut pump = always();
        let mut drain = || while pump.step(&mut slot) == Ok(Did::Acted) {};
        let stored = super::push(Planned {
            source: 0,
            key: 9,
            hold: Hold::Stored(2),
            repeat: false,
        });
        let event = super::push(Planned {
            source: 0,
            key: 0,
            hold: Hold::Event,
            repeat: true,
        });
        let ready = || {
            let view = View {
                world,
                pushed: 0,
                in_flight: &[],
            };
            ((stored.ready)(&view), (event.ready)(&view))
        };
        assert_eq!(ready(), (false, false));
        world.push(1, arrival("k0"));
        world.push(1, arrival("k1"));
        drain();
        assert_eq!(
            ready(),
            (false, false),
            "the peer source stored two, k0 among them"
        );
        world.push(0, arrival("k5"));
        drain();
        assert_eq!(ready(), (false, false), "one stored, another key");
        world.push(0, arrival("k0"));
        assert_eq!(ready(), (false, false), "k0 pushed and not stored");
        drain();
        assert_eq!(ready(), (true, true), "two stored, k0 among them");
    }
}
