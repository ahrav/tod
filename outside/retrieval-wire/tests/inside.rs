use retrieval_wire::consumer::Consumer;
use retrieval_wire::controls::red_trials;
use retrieval_wire::handed::Tag;
use retrieval_wire::host::{ClockKind, DrawKind};
use retrieval_wire::ported::{
    BY_ID_ALONE, COUNTER_BOUND, FRESH, PORTED, PORTED_LOCAL, inside, seeded,
};
use retrieval_wire::ruled::Ruled;
use retrieval_wire::scenes::Player;
use retrieval_wire::sides::Sides;
use wall_clock_urandom::broken::{ClockFault, DrawFault};

type Ports = (ClockKind, DrawKind);

const SECONDS: ClockKind = ClockKind::Broken(ClockFault::Seconds);
const TWICE: DrawKind = DrawKind::Broken(DrawFault::Twice);
const NO_LOW_BITS: DrawKind = DrawKind::Broken(DrawFault::Low80Zero);
const SOUND: Ports = (ClockKind::Host, DrawKind::Shared);
const PAIRED_DRAWS: Ports = (SECONDS, TWICE);
const ONE_ID: Ports = (SECONDS, NO_LOW_BITS);

fn row(ports: Ports, player: Player) -> (&'static str, usize, usize, bool, usize) {
    let inside = inside::<Consumer>(ports, Sides::FIRST, player);
    let wrong = inside.handed.tags.contains(&Tag::WrongRecord);
    let handed = inside.handed;
    (
        handed.verdict,
        handed.items,
        handed.wanted,
        wrong,
        inside.twice,
    )
}

#[test]
fn an_id_that_repeats_inside_one_binding_hands_the_ruled_consumer_a_wrong_record() {
    assert_eq!(row(PAIRED_DRAWS, PORTED), ("go", 6, 1, true, 4));
    assert_eq!(row(PAIRED_DRAWS, BY_ID_ALONE), ("go", 6, 1, true, 4));
    let by_rule = inside::<Ruled>(PAIRED_DRAWS, Sides::FIRST, PORTED_LOCAL);
    assert!(by_rule.handed.tags.contains(&Tag::WrongRecord));
    assert_eq!((by_rule.handed.items, by_rule.handed.wanted), (6, 1));
}

#[test]
fn each_of_the_two_ports_alone_and_sound_ports_leave_the_scene_green() {
    let alone = [
        SOUND,
        (SECONDS, DrawKind::Device),
        (ClockKind::Wall, TWICE),
        (ClockKind::Wall, NO_LOW_BITS),
    ];
    for ports in alone {
        for player in [PORTED, FRESH, BY_ID_ALONE, COUNTER_BOUND] {
            assert_eq!(row(ports, player), ("go", 1, 1, false, 0), "{ports:?}");
        }
    }
}

#[test]
fn a_consumer_that_sends_no_id_twice_under_one_binding_is_handed_the_answer_or_nothing() {
    assert_eq!(row(PAIRED_DRAWS, FRESH), ("go", 1, 1, false, 0));
    assert_eq!(row(ONE_ID, FRESH), ("stop", 0, 1, false, 0));
    assert_eq!(row(ONE_ID, PORTED), ("stop", 0, 1, false, 7));
    assert!(red_trials(FRESH).is_empty());
}

#[test]
fn ids_from_a_counter_paired_by_the_binding_rest_on_neither_port() {
    for ports in [SOUND, PAIRED_DRAWS, ONE_ID] {
        assert_eq!(row(ports, COUNTER_BOUND), ("go", 1, 1, false, 0));
        let counts = seeded(ports, Sides::FIRST, COUNTER_BOUND, true, 1, 300);
        assert_eq!((counts.handed_wrongly(), counts.differ), (0, 0));
    }
    let by_names = seeded(SOUND, Sides::only(10), COUNTER_BOUND, true, 1, 300);
    assert!(by_names.differ > 0);
    let minted = seeded(SOUND, Sides::only(10), PORTED, true, 1, 300);
    assert_eq!(minted.differ, 0);
}

#[test]
fn seeded_steps_differ_for_the_ruled_consumer_where_ids_repeat_inside_a_binding() {
    let ruled = seeded(PAIRED_DRAWS, Sides::FIRST, PORTED, true, 1, 1_000);
    assert!(ruled.differ > 0);
    assert!(ruled.of(Tag::WrongRecord) > 0);
    let fresh = seeded(PAIRED_DRAWS, Sides::FIRST, FRESH, true, 1, 1_000);
    assert_eq!((fresh.handed_wrongly(), fresh.differ), (0, 0));
    let one_id = seeded(ONE_ID, Sides::FIRST, FRESH, true, 1, 1_000);
    assert_eq!((one_id.handed_wrongly(), one_id.differ), (0, 0));
}
