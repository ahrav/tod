//! The `burst` scenario: two pump slots and one probe slot on two sources.

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::RecordStore;
use tod_core::records::{DeliveryId, DeliveryKey, EventKind};

use crate::engine;
use crate::faults::Profile;
use crate::plan::{BurstPlan, Hold, Planned, Shape, burst};
use crate::ports::{Verb, hold};
use crate::report::{Case, Oracle, Report, Word};
use crate::roles::Role;
use crate::roles::intake::{LastProbes, Probe, Pump, cursor};
use crate::scenarios::{Push, Scenario, View};
use crate::seed::{Stream, stream};
use crate::slot::SlotContext;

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
/// and slot 2 probes both sources. In a stopped plan, an unread failure holds new pump steps. An intake already
/// on the stack can retry after a source cursor conflict and clear the failure with a successful commit before a
/// probe runs.
fn scenario(plan: BurstPlan, profile: Profile) -> Scenario {
    let BurstPlan {
        fixture,
        arrivals,
        batch,
        rest,
        expected,
        decisions,
    } = plan;
    let probe = Probe::new(vec![0, 1]);
    let seen = probe.seen.clone();
    let pump = || -> Box<dyn Role> {
        let seen = seen.clone();
        let stopped = move |ctx: &SlotContext| rest > 0 && unread_failure(ctx, &seen);
        Box::new(Pump {
            batch: batch.clone(),
            hold: Box::new(move |ctx| ctx.world().pushed() < rest || stopped(ctx)),
        })
    };
    let probe: Box<dyn Role> = Box::new(probe);
    Scenario {
        slots: vec![vec![pump()], vec![pump()], vec![probe]],
        decisions,
        fixture,
        arrivals: arrivals.into_iter().map(push).collect(),
        expected,
        profile,
    }
}

/// `true` where a source's cursor holds a failure that the probe slot has not read at the run's present count of
/// applied commits and store time, which `seen` holds for the probe's last read of each source.
fn unread_failure(ctx: &SlotContext, seen: &LastProbes) -> bool {
    let now = (ctx.applied(), ctx.world().store_time());
    let seen = hold(seen, "the probe's last reads");
    let failed =
        |source| cursor(ctx.world(), source).is_some_and(|held| held.last_failure.is_some());
    let mut sources = ctx.world().fixture().sources.iter().enumerate();
    sources.any(|(ordinal, plan)| failed(&plan.source) && seen.get(&ordinal) != Some(&now))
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
    use super::{DIGEST, DIGEST_PROFILE, I1, I1_PROFILE, I5, I5_PROFILE, cases};
    use crate::engine::witness::ROW_1_STORED;
    use crate::engine::{KIND_PICK, KIND_PUSH};
    use crate::plan::{Hold, Shape, burst};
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
        let enabled: std::collections::BTreeSet<&str> = DIGEST_PROFILE
            .words(0)
            .iter()
            .map(|word| word.name())
            .collect();
        let five = ["crash", "duplicate", "reorder", "delay", "skew"];
        assert_eq!(
            enabled,
            five.into_iter().collect(),
            "the words enabled at seed 0"
        );
        let digest = report(DIGEST, 0);
        assert!(digest.failure.is_none(), "{:?}", digest.failure_text());
        assert!(!digest.words.is_empty(), "{}", digest.line());
        assert!(report(I1, 0).words.is_empty());
    }

    /// `drawn` pairs each recognized fault word with a flag indicating whether the plan answered the draw. A fill
    /// offset other than 0 counts as an answered `skew` draw.
    fn drawn(run: &Report) -> Vec<(&'static str, bool)> {
        use crate::faults::{KIND_CLOCK, KIND_GRANT, KIND_OFFSET, KIND_ORDER, QUIET};

        let mut drawn = Vec::new();
        for record in run.trace.records() {
            let (status, draw) = (record.value >> 48, record.value & 0xffff_ffff_ffff);
            let word = match (record.kind, draw) {
                (KIND_OFFSET, _) if record.value != 0 => {
                    drawn.push(("skew", true));
                    continue;
                }
                (KIND_GRANT, 0) | (KIND_CLOCK, 0..=2) => "delay",
                (KIND_GRANT, 1) => "duplicate",
                (KIND_GRANT, 2) => "crash",
                (KIND_ORDER, 0..=2) => "reorder",
                _ => continue,
            };
            drawn.push((word, status != QUIET));
        }
        drawn
    }

    /// Case `I1` provides the quiet baseline for the `DIGEST` comparison in cohort 0.
    #[test]
    fn the_digest_case_s_fault_plan_answers_its_draws_for_all_five_words_in_cohort_0() {
        let mut answered = std::collections::BTreeSet::new();
        for seed in (0..64).step_by(8) {
            assert_eq!(crate::seed::cohort(seed), 0);
            let digest = report(DIGEST, seed);
            assert!(digest.failure.is_none(), "{:?}", digest.failure_text());
            let draws = drawn(&digest);
            let quiet: Vec<&str> = draws.iter().filter(|draw| !draw.1).map(|d| d.0).collect();
            assert!(
                quiet.is_empty(),
                "seed {seed}: the digest case's plan left draws unanswered: {quiet:?}"
            );
            answered.extend(draws.into_iter().map(|(word, _)| word));
            let plain = drawn(&report(I1, seed));
            let live: Vec<&str> = plain.iter().filter(|draw| draw.1).map(|d| d.0).collect();
            assert!(
                live.is_empty(),
                "seed {seed}: case I1's plan answered draws: {live:?}"
            );
            assert!(!plain.is_empty(), "seed {seed}: case I1's plan draws");
        }
        let five = ["crash", "duplicate", "reorder", "delay", "skew"];
        assert_eq!(
            answered,
            five.into_iter().collect(),
            "the words whose draws the digest case's plan answered over the eight seeds"
        );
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
        let probe = first(records, PROBE);
        let next = records[probe..]
            .iter()
            .position(|record| record.kind == KIND_PICK);
        let next = &records[probe + next.expect("a pick after the probe's")];
        let inside = records[probe..]
            .iter()
            .take_while(|record| record.kind != KIND_PICK);
        let inside: Vec<&Decision> = inside.filter(|record| record.kind == KIND_PUSH).collect();
        assert_eq!(
            inside.len(),
            plan.rest,
            "the whole burst inside the probe's step"
        );
        for push in inside {
            assert!(
                push.call < next.call,
                "push {push:?} lands before the probe's last port call"
            );
        }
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
        let late = records[pump..]
            .iter()
            .filter(|record| record.kind == KIND_PUSH);
        for push in late {
            let ordinal = usize::try_from(push.value).expect("an ordinal");
            let hold = plan.arrivals[ordinal].hold;
            assert_ne!(
                hold,
                Hold::Free,
                "arrival {ordinal} pushed after the first pump's pick"
            );
        }
    }

    #[test]
    fn a_held_arrival_of_an_interleaved_plan_is_pushed_inside_a_running_intake() {
        use std::sync::{Arc, Mutex};

        use crate::engine::{Hooks, execute};
        use crate::ports::{Verb, hold};
        use crate::scenarios::Push;

        type Pushes = Arc<Mutex<Vec<(usize, Vec<Verb>)>>>;
        let plan = burst(&stream(I1, 0, Stream::Params), Shape::Interleaved, false);
        let holds: Vec<Hold> = plan.arrivals.iter().map(|planned| planned.hold).collect();
        let mut scenario = super::scenario(plan, I1_PROFILE);
        let seen = Pushes::default();
        let arrivals = std::mem::take(&mut scenario.arrivals);
        let noted = |(ordinal, push): (usize, Push)| {
            let (sink, content) = (Arc::clone(&seen), push.content);
            Push {
                content: Box::new(move |view| {
                    let verbs = view.in_flight.iter().map(|mark| mark.verb.clone());
                    hold(&sink, "the pushes").push((ordinal, verbs.collect()));
                    content(view)
                }),
                ..push
            }
        };
        scenario.arrivals = arrivals.into_iter().enumerate().map(noted).collect();
        let (run, _) = execute(scenario, I1, 0, Oracle::On, Hooks::default());
        assert!(run.failure.is_none(), "{:?}", run.failure_text());
        assert_eq!(
            run.digest(),
            report(I1, 0).digest(),
            "the run is the registered case's run at seed 0"
        );
        let seen = hold(&seen, "the pushes").clone();
        assert_eq!(seen.len(), holds.len(), "each arrival is pushed once");
        let mut held = 0;
        for (ordinal, verbs) in &seen {
            if holds[*ordinal] == Hold::Free {
                assert!(
                    verbs.is_empty(),
                    "free arrival {ordinal} is pushed ahead of the first verb: {verbs:?}"
                );
                continue;
            }
            held += 1;
            assert!(
                verbs.iter().any(|verb| matches!(verb, Verb::Intake(_))),
                "held arrival {ordinal} is pushed between two port calls of an intake: {verbs:?}"
            );
        }
        assert!(held > 0, "the plan of seed 0 holds an arrival");
    }

    /// Case I5 over seeds 0 to 63: the probe slot picks each of the two sources in every run, also in the plans
    /// whose second source receives no arrival, so the health of a source that was never checked is probed.
    #[test]
    fn the_probe_slot_of_a_stopped_burst_picks_the_unread_source_too() {
        let mut unread = 0;
        for seed in 0..64 {
            let plan = i5_plan(seed);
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

    /// Stores a failure on the cursor of source 0 through the host handle, which raises no count of the run.
    fn fail_source(world: &crate::world::World) {
        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
        use tod_core::records::{IntakeFailure, Key};

        let store = world.host().record_store();
        let key = Key::SourceCursor(crate::world::testing::source(0));
        let row = store.get(&key).expect("a read").expect("the cursor");
        let Record::SourceCursor(mut cursor) = row.record().clone() else {
            panic!("a cursor under its key");
        };
        let reason = PortError::new(PortErrorKind::Unavailable, "a failed read");
        cursor.last_failure = Some(IntakeFailure::new(world.store_time(), reason));
        let put =
            Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(row.version()));
        store.commit(put).expect("the cursor takes the failure");
    }

    /// With the burst pushed and a failure stored on source 0: a pump of a stopped plan rests until the probe
    /// slot has read both sources at the present state, then takes the failed source up; a pump of an interleaved
    /// plan takes it up at once.
    #[test]
    fn a_pump_of_a_stopped_plan_rests_on_a_failure_until_the_probe_slot_read_it() {
        use crate::ports::SlotId;
        use crate::roles::Did;
        use crate::scenarios::Scenario;
        use crate::slot::SlotContext;
        use crate::world::testing::{A, arrival, rig, source};

        for shape in [Shape::Stopped, Shape::Interleaved] {
            let plan = burst(&stream(I5, 0, Stream::Params), shape, false);
            let pushes = plan.arrivals.len();
            let Scenario { mut slots, .. } = super::scenario(plan, I5_PROFILE);
            let rig = rig();
            for at in 0..pushes {
                rig.shared.world.push(0, arrival(&format!("k{at}")));
            }
            fail_source(&rig.shared.world);
            let mut pump_slot = rig.slot(A, 0);
            let mut probe_slot = rig.slot(SlotId(2), 0);
            let (pump, probe) = (0, 2);
            let rests =
                |role: &mut Box<dyn crate::roles::Role>, slot: &mut SlotContext, why: &str| {
                    let state = || (rig.shared.world.snapshot(), rig.engine.seen());
                    let (store, calls) = state();
                    assert_eq!(role.step(slot), Ok(Did::Idle), "{why}");
                    let (after, log) = state();
                    let acked =
                        |held: &tod_core::predicates::Snapshot| held.sources()[&source(0)].acked;
                    assert_eq!(
                        acked(&after),
                        acked(&store),
                        "{why}: the acknowledged position"
                    );
                    assert_eq!(after, store, "{why}: the store");
                    assert_eq!(log, calls, "{why}: the call log");
                };
            if shape == Shape::Stopped {
                rests(&mut slots[pump][0], &mut pump_slot, "the failure is unread");
                for _ in 0..2 {
                    let slot = SlotId(2);
                    let call = crate::roles::fixture::before_calls(&rig, slot);
                    rig.engine
                        .grant(slot, call, crate::ports::Grant::FailBefore);
                    assert_eq!(slots[probe][0].step(&mut probe_slot), Ok(Did::Acted));
                }
                assert_eq!(slots[probe][0].step(&mut probe_slot), Ok(Did::Idle));
                rests(
                    &mut slots[pump][0],
                    &mut pump_slot,
                    "unavailable reads supplied no health answer",
                );
                probe_slot.set_phase(crate::slot::Phase::Liveness);
                assert_eq!(slots[probe][0].step(&mut probe_slot), Ok(Did::Acted));
                assert_eq!(slots[probe][0].step(&mut probe_slot), Ok(Did::Acted));
                assert_eq!(slots[probe][0].step(&mut probe_slot), Ok(Did::Idle));
            }
            assert_eq!(
                slots[pump][0].step(&mut pump_slot),
                Ok(Did::Acted),
                "{shape:?}"
            );
        }
    }

    #[test]
    fn liveness_revisits_stopped_pumps_after_the_probe_slot_observes_the_failure() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        use crate::engine::{Hooks, execute};
        use crate::faults::KIND_STOP;
        use crate::ports::{Grant, Method, hold};
        use crate::roles::{Did, Role};
        use crate::slot::{Phase, SlotContext};

        struct LivenessProbe(Box<dyn Role>);
        impl Role for LivenessProbe {
            fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, crate::report::Failure> {
                if ctx.phase() == Phase::Liveness {
                    self.0.step(ctx)
                } else {
                    Ok(Did::Idle)
                }
            }
        }

        type Steps = Arc<Mutex<Vec<(usize, Did)>>>;
        struct Logged(usize, Box<dyn Role>, Steps);
        impl Role for Logged {
            fn step(&mut self, ctx: &mut SlotContext) -> Result<Did, crate::report::Failure> {
                let did = self.1.step(ctx)?;
                if ctx.phase() == Phase::Liveness {
                    hold(&self.2, "the liveness steps").push((self.0, did));
                }
                Ok(did)
            }
        }

        let mut plan = burst(&stream(I5, 0, Stream::Params), Shape::Stopped, false);
        for arrival in &mut plan.arrivals {
            arrival.hold = crate::plan::Hold::Free;
        }
        let mut scenario = super::scenario(plan, I5_PROFILE);
        let probe = scenario.slots[2].pop().expect("the probe role");
        scenario.slots[2].push(Box::new(LivenessProbe(probe)));
        let steps = Steps::default();
        for (slot, roles) in scenario.slots.iter_mut().enumerate() {
            let role = roles.pop().expect("the slot's one role");
            assert!(roles.is_empty(), "slot {slot} holds one role");
            roles.push(Box::new(Logged(slot, role, Arc::clone(&steps))));
        }
        let failed = AtomicBool::new(false);
        let mut hooks = Hooks::default();
        hooks.forced = Some(Box::new(move |_, call| {
            (call.method == Method::Read && !failed.swap(true, Ordering::Relaxed))
                .then_some(Grant::FailBefore)
        }));
        let (run, _) = execute(scenario, I5, 0, Oracle::On, hooks);
        let live = &run.trace.records()[first(run.trace.records(), KIND_STOP)..];
        assert!(live.iter().any(|decision| decision.kind == PROBE));
        assert!(
            live.iter().any(|decision| decision.kind == PUMP),
            "the released pumps get another turn"
        );
        assert!(run.failure.is_none(), "{:?}", run.failure_text());
        assert!(
            first(live, PROBE) < first(live, PUMP),
            "the probe slot picks the failed source ahead of a pump's pick in the liveness phase"
        );
        let steps = hold(&steps, "the liveness steps").clone();
        let probed = steps.iter().position(|step| *step == (2, Did::Acted));
        let probed = probed.expect("the probe slot acts in the liveness phase");
        assert_eq!(
            steps[..probed],
            [(0, Did::Idle), (1, Did::Idle)],
            "each pump is stepped and rests ahead of the probe slot's first read"
        );
        let released = steps[probed..].iter().position(|(slot, _)| *slot < 2);
        let released = released.expect("a pump is stepped behind the probe slot's reads");
        assert_eq!(
            steps[probed + released].1,
            Did::Acted,
            "the first pump stepped behind the probe slot's reads takes the failed source up"
        );
    }

    /// Case I5's scenario at the eight seeds of cohort 0, which injects no fault, with the first source read
    /// failed: the probe slot is picked ahead of the pump's retry and its probe of the failed source is judged
    /// inside the bound, so the run counts `PROBE_FAILURE_STORED` once; and the pumps take the source up again
    /// inside the fault phase, so the liveness phase makes no port call. With no failed read the run counts
    /// none.
    #[test]
    fn a_failed_read_of_a_stopped_burst_is_probed_ahead_of_the_pump_s_retry() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use crate::engine::witness::FAILED_SOURCE_READ;
        use crate::engine::{Hooks, execute};
        use crate::ports::{Call, Grant, Method};
        use crate::roles::intake::PROBE_FAILURE_STORED;

        let run = |seed: u64, fail: bool| {
            let plan = burst(&stream(I5, seed, Stream::Params), Shape::Stopped, false);
            let failed = AtomicBool::new(!fail);
            let mut hooks = Hooks::default();
            hooks.forced = Some(Box::new(move |_, call: &Call| {
                let first = call.method == Method::Read && !failed.swap(true, Ordering::Relaxed);
                first.then_some(Grant::FailBefore)
            }));
            let scenario = super::scenario(plan, I5_PROFILE);
            let (report, _) = execute(scenario, I5, seed, Oracle::On, hooks);
            assert!(report.failure.is_none(), "{:?}", report.failure_text());
            report
        };
        let count = |report: &Report, name| report.witnesses.get(name).copied().unwrap_or(0);
        for seed in (0..64).step_by(8) {
            let failed = run(seed, true);
            let line = failed.line();
            assert_eq!(count(&failed, FAILED_SOURCE_READ), 1, "{line}");
            assert_eq!(count(&failed, PROBE_FAILURE_STORED), 1, "{line}");
            assert_eq!(failed.liveness_calls, 0, "{line}");
            let picks: Vec<u16> = failed
                .trace
                .records()
                .iter()
                .map(|record| record.kind)
                .filter(|kind| [PUMP, PROBE].contains(kind))
                .collect();
            let pumped = picks.iter().position(|kind| *kind == PUMP);
            let pumped = pumped.expect("a pump's pick");
            assert_eq!(
                picks[pumped + 1],
                PROBE,
                "seed {seed}: after the failed intake"
            );
            let plain = run(seed, false);
            assert_eq!(count(&plain, FAILED_SOURCE_READ), 0, "{}", plain.line());
            assert_eq!(count(&plain, PROBE_FAILURE_STORED), 0, "{}", plain.line());
            assert_eq!(plain.liveness_calls, 0, "{}", plain.line());
        }
    }

    /// `Entry` is one `after` of a run: its slot, method, outcome and stack, and whether a source's cursor holds
    /// a failure when the call returns.
    type Entry = (
        crate::ports::SlotId,
        crate::ports::Method,
        crate::ports::Outcome,
        Vec<crate::ports::SlotId>,
        bool,
    );

    type ForcedRead = (crate::ports::SlotId, crate::ports::SlotId, usize);

    fn i5_plan(seed: u64) -> crate::plan::BurstPlan {
        let repeats = I5_PROFILE.words(seed).contains(&Word::Duplicate);
        burst(&stream(I5, seed, Stream::Params), Shape::Stopped, repeats)
    }

    fn nested_read_failure(seed: u64) -> (Report, Vec<Entry>, Option<ForcedRead>) {
        nested_read_failure_under(seed, Oracle::On)
    }

    #[test]
    fn nested_read_failure_preserves_the_registered_i5_workload() {
        use crate::plan::{KIND_BATCH, KIND_ORIGINAL, KIND_PUSHES};

        let workload = |run: Report| {
            run.trace
                .records()
                .iter()
                .copied()
                .take_while(|record| (KIND_PUSHES..=KIND_BATCH).contains(&record.kind))
                .collect::<Vec<_>>()
        };
        let bound = crate::faults::COHORTS.len() as u64;
        let mut seeds =
            crate::search::with_words(&[Word::Reorder, Word::Duplicate], bound).peekable();
        assert!(seeds.peek().is_some());
        for seed in seeds {
            let expected = workload(report(I5, seed));
            assert!(expected.iter().any(|record| record.kind == KIND_ORIGINAL));
            assert_eq!(
                workload(nested_read_failure(seed).0),
                expected,
                "seed {seed}"
            );
        }
    }

    fn nested_read_failure_under(
        seed: u64,
        oracle: Oracle,
    ) -> (Report, Vec<Entry>, Option<ForcedRead>) {
        use std::sync::{Arc, Mutex, OnceLock};

        use crate::engine::{Hooks, execute};
        use crate::ports::{Call, Grant, Keys, Method, SlotId, hold};
        use crate::roles::intake::cursor;

        let plan = i5_plan(seed);
        let reading: Arc<Mutex<Option<(SlotId, Keys)>>> = Arc::default();
        let left = Arc::clone(&reading);
        let forced = Arc::new(OnceLock::new());
        let failed = Arc::clone(&forced);
        let log: Arc<Mutex<Vec<Entry>>> = Arc::default();
        let before = Arc::clone(&log);
        let mut hooks = Hooks::default();
        hooks.forced = Some(Box::new(move |slot, call: &Call| {
            if call.method != Method::Read {
                return None;
            }
            let mut outer = hold(&reading, "the read in flight");
            match &*outer {
                Some((first, keys)) if *first != slot && *keys == call.keys => {
                    let at = hold(&before, "the log").len();
                    failed
                        .set((*first, slot, at))
                        .is_ok()
                        .then_some(Grant::FailBefore)
                }
                Some(_) => None,
                None => {
                    *outer = Some((slot, call.keys.clone()));
                    None
                }
            }
        }));
        hooks.grant = Some(Box::new(move |slot, _: &Call, _| {
            let mut outer = hold(&left, "the read in flight");
            if outer.as_ref().is_some_and(|(first, _)| *first == slot) {
                *outer = None;
            }
        }));
        let cell = Arc::new(Mutex::new(std::sync::Weak::new()));
        hooks.run = Some(Arc::clone(&cell));
        let sink = Arc::clone(&log);
        hooks.watch = Some(Box::new(move |slot, call: &Call, outcome, stack| {
            let run = hold(&cell, "the run's handle").upgrade();
            let run: Arc<crate::engine::Run> = run.expect("the run stands while its call returns");
            let world = run.world();
            let mut sources = world.fixture().sources.iter();
            let stored = sources.any(|plan| {
                cursor(world, &plan.source).is_some_and(|held| held.last_failure.is_some())
            });
            let entry = (slot, call.method, outcome.clone(), stack.to_vec(), stored);
            hold(&sink, "the log").push(entry);
        }));
        let (report, _) = execute(super::scenario(plan, I5_PROFILE), I5, seed, oracle, hooks);
        let log = std::mem::take(&mut *hold(&log, "the log"));
        (report, log, forced.get().copied())
    }

    #[test]
    fn an_intake_in_flight_clears_a_nested_pump_s_failure_ahead_of_any_probe() {
        use tod_core::ports::record_store::CommitError;

        use crate::engine::witness::FAILED_SOURCE_READ;
        use crate::ports::{Method, Outcome};
        use crate::roles::intake::PROBE_FAILURE_STORED;

        let (report, log, _) = nested_read_failure(561);
        assert!(report.failure.is_none(), "{:?}", report.failure_text());
        let count = |name| report.witnesses.get(name).copied().unwrap_or(0);
        assert_eq!(count(FAILED_SOURCE_READ), 1, "{}", report.line());
        let stored = log.iter().position(|entry| entry.4);
        let stored = stored.expect("a call that leaves a failure stored");
        let (nested, method, outcome, stack, _) = &log[stored];
        let [outer, top] = stack.as_slice() else {
            panic!("the failure is stored inside one nested step: {stack:?}");
        };
        assert_eq!(
            (top, method, outcome),
            (nested, &Method::Commit, &Outcome::Done),
            "the nested pump's failure record"
        );
        assert!(
            outer != nested && outer.0 < 2 && nested.0 < 2,
            "one pump's step runs inside the other pump's read: {stack:?}"
        );
        let later = log[stored + 1..].iter().enumerate();
        let commits: Vec<_> = later
            .filter(|(_, entry)| entry.0 == *outer && entry.1 == Method::Commit)
            .map(|(at, entry)| (stored + 1 + at, &entry.2, entry.4))
            .take(2)
            .collect();
        let [(_, conflict, unread), (cleared, retry, left)] = commits.as_slice() else {
            panic!("the outer intake commits twice behind the nested failure: {commits:?}");
        };
        assert!(
            matches!(conflict, Outcome::Refused(CommitError::Conflict(_))) && *unread,
            "the outer commit meets the failure record's version: {conflict:?}"
        );
        assert_eq!(
            (*retry, *left),
            (&Outcome::Done, false),
            "the retry inside the same verb clears the failure"
        );
        let between = &log[stored + 1..=*cleared];
        assert!(
            between.iter().all(|entry| entry.0 == *outer),
            "the outer pump alone calls a port from the failure record to the retry's commit, so no \
             probe and no new pump step comes between: {between:?}"
        );
        assert_eq!(
            count(PROBE_FAILURE_STORED),
            0,
            "no probe judged the stored failure: {}",
            report.line()
        );
    }

    #[test]
    fn an_intake_in_flight_clears_a_nested_pump_s_failure_at_a_searched_seed() {
        use tod_core::ports::record_store::CommitError;

        use crate::engine::witness::FAILED_SOURCE_READ;
        use crate::ports::{Method, Outcome};
        use crate::roles::intake::PROBE_FAILURE_STORED;

        const SEARCH_BOUND: u64 = 4096;
        let retry_of = |report: &Report, log: &[Entry], forced: Option<ForcedRead>| {
            let stored = log.iter().position(|entry| entry.4)?;
            let (nested, method, outcome, stack, _) = &log[stored];
            let [outer, top] = stack.as_slice() else {
                return None;
            };
            let (reading, failed, at) = forced?;
            let resumed = log.get(stored + 1)?;
            if (reading, failed) != (*outer, *nested)
                || log.get(at..=stored)?.iter().any(|entry| entry.3 != *stack)
                || (resumed.0, resumed.1, &resumed.2) != (*outer, Method::Read, &Outcome::Done)
            {
                return None;
            }
            let mut commits = (stored + 1..log.len())
                .filter(|at| log[*at].0 == *outer && log[*at].1 == Method::Commit);
            let conflict = commits.next()?;
            let cleared = commits.next()?;
            let pumps = outer != nested && outer.0 < 2 && nested.0 < 2;
            let recorded =
                pumps && (top, method, outcome) == (nested, &Method::Commit, &Outcome::Done);
            let (_, _, met, _, unread) = &log[conflict];
            let refused = matches!(met, Outcome::Refused(CommitError::Conflict(_))) && *unread;
            let ahead_of_retry = &log[conflict + 1..cleared];
            let puts = ahead_of_retry
                .iter()
                .any(|entry| entry.1 == Method::BlobPut);
            let alone = log[stored + 1..=cleared]
                .iter()
                .all(|entry| entry.0 == *outer);
            let counted = report.witnesses.get(FAILED_SOURCE_READ).copied();
            let reached = recorded && refused && puts && alone && counted == Some(1);
            reached.then_some(cleared)
        };
        let nested_failure = |seed: u64| {
            let (report, log, forced) = nested_read_failure_under(seed, Oracle::Off);
            retry_of(&report, &log, forced).map(|_| ())
        };
        let premise = "one failed source read, whose failure record a pump's nested step stores inside \
                       the other pump's read, the outer intake's commit behind it refused by a conflict \
                       while the failure stands, a blob put ahead of its retry's commit, and no other \
                       slot's call up to that commit";
        let nests = crate::search::with_words(&[Word::Reorder], SEARCH_BOUND);
        let (seed, ()) = crate::search::first_seed(nests, premise, nested_failure);
        let (report, log, forced) = nested_read_failure(seed);
        assert!(
            report.failure.is_none(),
            "seed {seed}: {:?}",
            report.failure_text()
        );
        let cleared = retry_of(&report, &log, forced).expect(premise);
        assert_eq!(
            (&log[cleared].2, log[cleared].4),
            (&Outcome::Done, false),
            "seed {seed}: the retry inside the same verb clears the failure"
        );
        let probed = report.witnesses.get(PROBE_FAILURE_STORED).copied();
        assert_eq!(
            probed.unwrap_or(0),
            0,
            "seed {seed}: no probe judged the stored failure: {}",
            report.line()
        );
        let stored = log.iter().position(|entry| entry.4).unwrap();
        let conflict = (stored + 1..log.len())
            .find(|at| log[*at].1 == Method::Commit)
            .unwrap();
        assert_eq!(retry_of(&report, &log, None), None, "drawn read failure");
        let mut during_commit = log;
        during_commit.drain(stored + 1..conflict);
        assert_eq!(
            retry_of(&report, &during_commit, forced),
            None,
            "nested during commit"
        );
    }

    /// The registered digest case at seeds 0 and 64, which share their cohort and their episode digit, records two
    /// different plans: the case's params stream follows the seed, for this sampled pair.
    #[test]
    fn the_digest_case_draws_its_plan_from_the_seed() {
        let plan = |seed| {
            let run = report(DIGEST, seed);
            assert!(
                run.failure.is_none(),
                "seed {seed}: {:?}",
                run.failure_text()
            );
            let records = run.trace.records().iter();
            let planned = records.filter(|record| (0x0410..=0x0415).contains(&record.kind));
            planned
                .map(|record| (record.kind, record.value))
                .collect::<Vec<_>>()
        };
        let (first, second) = (plan(0), plan(64));
        assert!(!first.is_empty());
        assert!(!second.is_empty());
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
        world.push(0, arrival("k6"));
        drain();
        assert_eq!(
            ready(),
            (true, false),
            "the length hold opens at exactly two stored"
        );
        world.push(0, arrival("k0"));
        assert_eq!(ready(), (true, false), "k0 pushed and not stored");
        world.push(0, arrival("k7"));
        drain();
        assert_eq!(
            ready(),
            (true, true),
            "four stored, k0 among them and k7 the last"
        );
    }
}
