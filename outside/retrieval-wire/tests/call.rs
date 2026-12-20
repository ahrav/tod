use retrieval_wire::consumer::Consumer;
use retrieval_wire::handed::Tag;
use retrieval_wire::host::{ClockKind, DrawKind};
use retrieval_wire::ported::{BY_ID_ALONE, PER_STEP, PORTED, PORTED_LOCAL, per_call, seeded};
use retrieval_wire::ruled::Ruled;
use retrieval_wire::scenes::Player;
use retrieval_wire::sides::{Picks, Sides};
use wall_clock_urandom::broken::{ClockFault, DrawFault};

type Ports = (ClockKind, DrawKind);

const SECONDS: ClockKind = ClockKind::Broken(ClockFault::Seconds);
const TWICE: DrawKind = DrawKind::Broken(DrawFault::Twice);
const NO_LOW_BITS: DrawKind = DrawKind::Broken(DrawFault::Low80Zero);
const SOUND: Ports = (ClockKind::Host, DrawKind::Shared);
const WRONG: [Ports; 4] = [
    (ClockKind::Wall, TWICE),
    (ClockKind::Wall, NO_LOW_BITS),
    (SECONDS, TWICE),
    (SECONDS, NO_LOW_BITS),
];

const PER_STEP_FRESH: Player = Player {
    name: "a binding for each step, no id twice under one binding",
    flaw: retrieval_wire::flaw::Flaw::None,
    picks: Picks {
        new_id_in_binding: true,
        ..PER_STEP.picks
    },
};

#[test]
fn with_a_bind_between_two_calls_the_reply_of_the_first_is_passed_over_under_every_pair_played() {
    for ports in [SOUND].into_iter().chain(WRONG) {
        for cancels in [false, true] {
            let ruled = per_call::<Consumer>(ports, Sides::FIRST, PORTED, cancels);
            let by_rule = per_call::<Ruled>(ports, Sides::FIRST, PORTED_LOCAL, cancels);
            for scene in [ruled, by_rule] {
                assert!(!scene.handed.tags.contains(&Tag::WrongRecord), "{ports:?}");
                let whole = scene.handed.items == scene.handed.wanted;
                let unserved = ports == (SECONDS, NO_LOW_BITS) && scene.handed.items == 0;
                assert!(whole || unserved, "{ports:?} {cancels}");
            }
        }
    }
    let alone = per_call::<Consumer>((SECONDS, TWICE), Sides::FIRST, BY_ID_ALONE, false);
    assert!(alone.handed.tags.contains(&Tag::WrongRecord));
}

#[test]
fn a_consumer_that_binds_for_each_step_hands_on_nothing_wrong_under_the_wrong_ports() {
    for ports in [SOUND].into_iter().chain(WRONG) {
        let counts = seeded(ports, Sides::FIRST, PER_STEP, true, 1, 1_000);
        assert_eq!(counts.handed_wrongly(), 0, "{ports:?}");
        let paired_draws = ports == (SECONDS, TWICE);
        assert_eq!(counts.differ > 0, paired_draws, "{ports:?}");
    }
}

#[test]
fn no_id_twice_under_one_binding_brings_the_consumer_that_binds_for_each_step_to_zero() {
    let counts = seeded(
        (SECONDS, TWICE),
        Sides::FIRST,
        PER_STEP_FRESH,
        true,
        1,
        1_000,
    );
    assert_eq!((counts.handed_wrongly(), counts.differ), (0, 0));
}
