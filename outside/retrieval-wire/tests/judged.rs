use retrieval_wire::handed::Tag;
use retrieval_wire::scenes::{FIRST, Player, WIDE, WIDE_OTHER};
use retrieval_wire::seeded::judged::judged;
use retrieval_wire::sides::{CHOICES, Sides};

const HARMS: [Tag; 5] = [
    Tag::OthersRecord,
    Tag::OthersKey,
    Tag::WrongRecord,
    Tag::StaleContent,
    Tag::PartAsWhole,
];

fn harms(sides: Sides, player: Player) -> [u64; 5] {
    let counts = judged(1, 2_000, sides, player);
    HARMS.map(|tag| counts.tags.get(&tag).copied().unwrap_or(0))
}

#[test]
fn the_first_consumer_keeps_two_hidden_keys_over_the_first_provider() {
    assert_eq!(harms(Sides::FIRST, FIRST), [0, 2, 0, 0, 0]);
}

#[test]
fn the_wide_consumer_hands_on_no_harm_over_the_other_side_of_each_choice() {
    assert_eq!(harms(Sides::FIRST, WIDE), [0, 2, 0, 0, 0]);
    for (choice, _) in CHOICES {
        let keys = match choice {
            27 => 13,
            _ => 2,
        };
        assert_eq!(
            harms(Sides::only(choice), WIDE),
            [0, keys, 0, 0, 0],
            "{choice}"
        );
    }
}

#[test]
fn the_first_consumer_hands_on_these_harms_over_two_other_sides() {
    assert_eq!(harms(Sides::only(27), FIRST), [0, 70, 0, 0, 0]);
    assert_eq!(harms(Sides::only(30), FIRST), [0, 2, 142, 38, 1]);
    for choice in [10, 14, 15, 24, 35] {
        assert_eq!(
            harms(Sides::only(choice), FIRST),
            [0, 2, 0, 0, 0],
            "{choice}"
        );
    }
}

#[test]
fn a_left_out_source_taken_as_whole_hands_on_a_part_over_every_provider() {
    assert_eq!(harms(Sides::FIRST, WIDE_OTHER), [0, 2, 0, 0, 57]);
    assert_eq!(harms(Sides::OTHER, WIDE_OTHER), [0, 8, 0, 0, 57]);
    assert_eq!(harms(Sides::OTHER, WIDE), [0, 70, 0, 0, 0]);
}

#[test]
fn the_first_consumer_binds_no_binding_over_a_bare_binding() {
    for sides in [Sides::only(1), Sides::OTHER] {
        let counts = judged(1, 2_000, sides, FIRST);
        assert_eq!((counts.steps, counts.unbound), (8_000, 8_000));
    }
}
