use retrieval_wire::consumer::Consumer;
use retrieval_wire::handed::Tag;
use retrieval_wire::host::{ClockKind, DrawKind};
use retrieval_wire::ported::{
    BY_ID_ALONE, COUNTER_BOUND, FRESH, PORTED, PORTED_LOCAL, cancelled, seeded,
};
use retrieval_wire::ruled::Ruled;
use retrieval_wire::scenes::Player;
use retrieval_wire::sides::Sides;
use wall_clock_urandom::broken::{ClockFault, DrawFault};

type Ports = (ClockKind, DrawKind);

const TWICE: Ports = (ClockKind::Wall, DrawKind::Broken(DrawFault::Twice));
const NO_LOW_BITS: Ports = (ClockKind::Wall, DrawKind::Broken(DrawFault::Low80Zero));
const SOUND: Ports = (ClockKind::Host, DrawKind::Shared);

fn row(ports: Ports, player: Player) -> (&'static str, usize, usize, bool, usize) {
    let scene = cancelled::<Consumer>(ports, Sides::FIRST, player);
    let wrong = scene.handed.tags.contains(&Tag::WrongRecord);
    let handed = scene.handed;
    (
        handed.verdict,
        handed.items,
        handed.wanted,
        wrong,
        scene.twice,
    )
}

#[test]
fn one_wrong_source_with_a_sound_clock_hands_the_ruled_consumer_a_cancelled_request_s_reply() {
    for ports in [TWICE, NO_LOW_BITS] {
        assert_eq!(row(ports, PORTED), ("go", 6, 1, true, 1), "{ports:?}");
        assert_eq!(row(ports, BY_ID_ALONE), ("go", 6, 1, true, 1), "{ports:?}");
        let by_rule = cancelled::<Ruled>(ports, Sides::FIRST, PORTED_LOCAL);
        assert!(by_rule.handed.tags.contains(&Tag::WrongRecord));
        assert_eq!((by_rule.handed.items, by_rule.handed.wanted), (6, 1));
    }
}

#[test]
fn the_scene_of_a_cancel_is_green_over_sound_ports_and_over_the_ports_of_the_restart_case() {
    let across = (
        ClockKind::Broken(ClockFault::SinceStart),
        DrawKind::Broken(DrawFault::SameSeedEveryValue),
    );
    let own_anew = (ClockKind::Unmoved, DrawKind::SameSeed);
    let os = (ClockKind::Os, DrawKind::Os);
    for ports in [SOUND, os, across, own_anew] {
        for player in [PORTED, FRESH, BY_ID_ALONE, COUNTER_BOUND] {
            assert_eq!(row(ports, player), ("go", 1, 1, false, 0), "{ports:?}");
        }
    }
}

#[test]
fn the_candidate_and_the_counter_are_handed_the_answer_or_nothing_behind_a_cancel() {
    assert_eq!(row(TWICE, FRESH), ("go", 1, 1, false, 0));
    assert_eq!(row(NO_LOW_BITS, FRESH), ("stop", 0, 1, false, 0));
    for ports in [TWICE, NO_LOW_BITS] {
        assert_eq!(row(ports, COUNTER_BOUND), ("go", 1, 1, false, 0));
    }
}

#[test]
fn seeded_steps_show_one_wrong_source_alone_for_the_ruled_consumer_and_not_for_the_candidate() {
    let ruled = seeded(TWICE, Sides::FIRST, PORTED, true, 2, 10_000);
    assert_eq!((ruled.of(Tag::PartAsWhole), ruled.differ), (3, 11));
    let fresh = seeded(TWICE, Sides::FIRST, FRESH, true, 2, 10_000);
    assert_eq!((fresh.handed_wrongly(), fresh.differ), (0, 0));
}
