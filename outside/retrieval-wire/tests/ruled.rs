use retrieval_wire::cases::NOTES;
use retrieval_wire::consumer::Consumer;
use retrieval_wire::host::{ClockKind, DrawKind};
use retrieval_wire::ported::{
    FORMS, Laid, PORTED_LOCAL, cell_of, ending_of, seeded_by_rule, twinned,
};
use retrieval_wire::ruled::Ruled;
use retrieval_wire::sides::Sides;
use wall_clock_urandom::broken::{ClockFault, DrawFault};

type Ports = (ClockKind, DrawKind);

const SOUND: Ports = (ClockKind::Host, DrawKind::Shared);
const CLOCK_ALONE: Ports = (ClockKind::Broken(ClockFault::SinceStart), DrawKind::Device);
const SOURCE_ALONE: Ports = (
    ClockKind::Wall,
    DrawKind::Broken(DrawFault::SameSeedEveryValue),
);
const BOTH: Ports = (
    ClockKind::Broken(ClockFault::SinceStart),
    DrawKind::Broken(DrawFault::SameSeedEveryValue),
);
const OWN_ANEW: Ports = (ClockKind::Unmoved, DrawKind::SameSeed);
const PAIRS: [Ports; 5] = [SOUND, CLOCK_ALONE, SOURCE_ALONE, BOTH, OWN_ANEW];

#[test]
fn the_consumer_by_rule_sends_the_requests_and_gives_the_outcomes_of_the_flagged_one() {
    for ports in PAIRS {
        for sides in [Sides::FIRST, Sides::only(10)] {
            for third in [false, true] {
                let twins = twinned(ports, sides, third, 1, 300);
                assert_eq!(twins.steps, 1_800);
                assert!(twins.requests > 5_000, "{}", twins.requests);
                assert_eq!(twins.steps_that_differ, 0, "{ports:?} {third}");
                assert_eq!(
                    twins.sequences_whose_requests_differ, 0,
                    "{ports:?} {third}"
                );
            }
        }
    }
}

#[test]
fn seeded_steps_of_the_consumer_by_rule_equal_the_second_world() {
    for ports in PAIRS {
        for third in [false, true] {
            let counts = seeded_by_rule(ports, Sides::FIRST, third, 1, 300);
            assert_eq!(counts.steps, 1_800);
            assert_eq!(counts.unserved, 0);
            assert_eq!(counts.handed_wrongly(), 0, "{ports:?} {third}");
            assert_eq!(counts.differ, 0, "{ports:?} {third}");
        }
    }
    let by_names = seeded_by_rule(BOTH, Sides::only(10), true, 1, 300);
    assert!(by_names.differ > 0);
}

#[test]
fn the_consumer_by_rule_is_green_in_the_case_of_the_two_made_ports() {
    for ports in PAIRS {
        for at in FORMS {
            let by_rule = cell_of::<Ruled>(ports, Sides::FIRST, PORTED_LOCAL, at);
            let flagged = cell_of::<Consumer>(ports, Sides::FIRST, PORTED_LOCAL, at);
            assert!(by_rule.green(), "{ports:?} {at:?}");
            assert_eq!(by_rule, flagged, "{ports:?} {at:?}");
        }
    }
    let repeats = |at| cell_of::<Ruled>(BOTH, Sides::FIRST, PORTED_LOCAL, at).twice;
    assert_eq!(FORMS.map(repeats), [5, 1, 0]);
}

#[test]
fn the_consumer_by_rule_ends_a_step_as_the_flagged_one_does() {
    let off = Laid::default();
    let scenes = [
        Laid { ends: true, ..off },
        Laid {
            ends: true,
            ends_next: 1,
            ..off
        },
        Laid {
            end_after_finds: 2,
            ..off
        },
        Laid {
            ends: true,
            refuses: true,
            ..off
        },
        Laid {
            term: Some(10),
            idle: 20,
            ..off
        },
        Laid {
            term: Some(7),
            ..off
        },
    ];
    let clocks = [
        ClockKind::Host,
        ClockKind::Skewed(-50),
        ClockKind::Skewed(50),
    ];
    for laid in scenes {
        for needed in [&[][..], &[NOTES][..]] {
            for clock in clocks {
                let by_rule = ending_of::<Ruled>(clock, PORTED_LOCAL, laid, needed);
                let flagged = ending_of::<Consumer>(clock, PORTED_LOCAL, laid, needed);
                assert_eq!(by_rule, flagged, "{laid:?} {clock:?}");
            }
        }
    }
    let second = ending_of::<Ruled>(ClockKind::Host, PORTED_LOCAL, scenes[1], &[]);
    assert_eq!(
        (second.verdict, second.ended, second.bound),
        ("stop", 3, false)
    );
}
