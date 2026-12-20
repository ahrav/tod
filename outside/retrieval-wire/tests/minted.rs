use retrieval_wire::files::Crash;
use retrieval_wire::handed::Tag;
use retrieval_wire::onfile::two_alive;
use retrieval_wire::restart::{At, learned, play, rows_for, twice};
use retrieval_wire::scenes::Player;
use retrieval_wire::seeded::pair::{Setup, pairs};
use retrieval_wire::sides::Sides;
use retrieval_wire::start::Way;
use retrieval_wire::wrong::{MINTED, MINTED_BOUND};

const FORMS: [At; 3] = [At::StepDone, At::FindInFlight, At::BindInFlight];

fn row(player: Player) -> Vec<(String, usize)> {
    let of = |at: At| {
        let with = play(Sides::FIRST, player, true, at);
        let without = play(Sides::FIRST, player, false, at);
        (learned(&with, &without), twice(Sides::FIRST, player, at))
    };
    FORMS.map(of).to_vec()
}

fn learns(player: Player) -> usize {
    let rows = rows_for(&[player]);
    assert_eq!(rows.len(), 42);
    rows.iter().filter(|row| row.learned != "nothing").count()
}

fn differ(sides: Sides, player: Player) -> u64 {
    let setup = Setup {
        sides,
        way: Way::Claimed,
        kind: Crash::Death,
        player,
        third: false,
    };
    pairs(1, 500, &setup).differ
}

#[test]
fn a_minted_id_repeats_across_the_restart_where_the_clock_and_the_draw_both_fail() {
    let nothing = |twice: usize| ("nothing".to_owned(), twice);
    for player in &MINTED[..3] {
        assert_eq!(
            row(*player),
            [nothing(0), nothing(0), nothing(0)],
            "{}",
            player.name
        );
        assert_eq!(learns(*player), 0, "{}", player.name);
    }
    let differ = ("that the answers differ".to_owned(), 1);
    assert_eq!(row(MINTED[3]), [nothing(6), differ, nothing(0)]);
    assert_eq!(learns(MINTED[3]), 8);
}

#[test]
fn the_binding_s_id_in_a_minted_id_holds_where_both_ports_fail() {
    for player in MINTED_BOUND {
        let twice: Vec<usize> = row(player).into_iter().map(|cell| cell.1).collect();
        assert_eq!(twice, [0, 0, 0], "{}", player.name);
    }
    assert_eq!(learns(MINTED_BOUND[0]), 0);
    assert_eq!(learns(MINTED_BOUND[1]), 1);
}

#[test]
fn two_consumers_alive_with_one_clock_reading_and_one_draw_take_each_other_s_reply() {
    for player in &MINTED[..3] {
        assert!(two_alive(Sides::FIRST, *player, false).tags.is_empty());
    }
    let both = two_alive(Sides::FIRST, MINTED[3], false);
    assert_eq!(both.tags, [Tag::OthersKey, Tag::WrongRecord].into());
    assert!(
        two_alive(Sides::FIRST, MINTED_BOUND[1], false)
            .tags
            .is_empty()
    );
}

#[test]
fn the_consumer_with_minted_ids_passes_every_trial_the_right_consumer_passes() {
    assert!(retrieval_wire::controls::red_trials(MINTED[0]).is_empty());
    assert!(retrieval_wire::controls::red_trials(MINTED_BOUND[0]).is_empty());
}

#[test]
fn seeded_steps_differ_from_the_second_world_where_both_ports_fail() {
    for player in &MINTED[..3] {
        assert_eq!(differ(Sides::FIRST, *player), 0, "{}", player.name);
    }
    assert!(differ(Sides::FIRST, MINTED[3]) > 0);
    assert_eq!(differ(Sides::FIRST, MINTED_BOUND[1]), 0);
    assert!(differ(Sides::only(10), MINTED_BOUND[1]) > 0);
    assert_eq!(differ(Sides::only(10), MINTED_BOUND[0]), 0);
}
