use retrieval_wire::cases::under;
use retrieval_wire::flaw::Flaw;
use retrieval_wire::scenes::{FIRST, Player, WIDE};
use retrieval_wire::seeded::{Rule, Tally, sweep};
use retrieval_wire::sides::Sides;

fn swept(sides: Sides, player: Player, upsets: bool) -> Tally {
    under(sides, player.picks, || sweep(1, 2_000, Flaw::None, upsets))
}

#[test]
fn the_wide_consumer_keeps_the_fourteen_rules_over_the_first_provider() {
    for upsets in [false, true] {
        assert_eq!(swept(Sides::FIRST, FIRST, upsets).broken, 0);
        assert_eq!(swept(Sides::FIRST, WIDE, upsets).broken, 0);
    }
}

#[test]
fn the_wide_consumer_keeps_the_fourteen_rules_over_seven_other_sides() {
    for choice in [1, 10, 14, 24, 27, 30, 35] {
        let tally = swept(Sides::only(choice), WIDE, true);
        assert_eq!(tally.broken, 0, "{choice}");
    }
}

#[test]
fn the_first_consumer_breaks_eight_rules_where_binding_ids_repeat() {
    let tally = swept(Sides::only(10), FIRST, true);
    let rules = [
        Rule::Found,
        Rule::Whole,
        Rule::Hits,
        Rule::Content,
        Rule::Reads,
        Rule::Record,
        Rule::Ids,
        Rule::Denial,
    ];
    assert_eq!((tally.broken, tally.rules), (565, rules.to_vec()));
}

#[test]
fn the_fourteen_rules_pass_the_first_consumer_over_a_hidden_key_and_a_lagging_read() {
    for choice in [27, 30] {
        assert_eq!(
            swept(Sides::only(choice), FIRST, true).broken,
            0,
            "{choice}"
        );
    }
}

#[test]
fn a_consumer_that_reports_every_left_out_source_stops_with_no_upset_laid() {
    let tally = swept(Sides::only(15), FIRST, false);
    assert_eq!((tally.broken, tally.rules), (1_992, vec![Rule::Idle]));
}
