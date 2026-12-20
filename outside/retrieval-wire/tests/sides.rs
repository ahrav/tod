use retrieval_wire::cases::{Case, controls, plain, run, under};
use retrieval_wire::flaw::Flaw;
use retrieval_wire::scenes::{FIRST, Player, WIDE, WIDE_OTHER, players, scenes};
use retrieval_wire::sides::{CHOICES, Picks, Sides};
use retrieval_wire::twins;

fn red(sides: Sides, player: Player) -> Vec<&'static str> {
    let mut cases: Vec<Case> = plain();
    cases.extend(controls());
    let fails = |case: &&Case| under(sides, player.picks, || run(case, Flaw::None)).is_err();
    cases.iter().filter(fails).map(|case| case.name).collect()
}

fn wrong(provider: &str, sides: fn(u8) -> Sides, more: &[Player]) -> Vec<String> {
    let mut rows = Vec::new();
    for scene in scenes() {
        let sides = sides(scene.choice);
        for player in [players(scene.choice), more.to_vec()].concat() {
            let handed = (scene.play)(sides, player);
            if !(scene.right)(sides, &handed) {
                let tags: Vec<String> = handed.tags.iter().map(|tag| format!("{tag:?}")).collect();
                let (choice, name, verdict) = (scene.choice, player.name, handed.verdict);
                let tags = tags.join("+");
                rows.push(format!(
                    "{choice}|{provider}|{name}|{verdict}|{tags}|{}",
                    handed.finds
                ));
            }
        }
    }
    rows
}

#[test]
fn the_first_consumer_fails_these_counts_of_cases_over_each_other_side() {
    let counts = CHOICES.map(|(choice, _)| red(Sides::only(choice), FIRST).len());
    assert_eq!(counts, [41, 1, 6, 15, 2, 2, 0, 0]);
    assert_eq!(red(Sides::FIRST, FIRST).len(), 0);
    assert_eq!(red(Sides::OTHER, FIRST).len(), 41);
    assert_eq!(red(Sides::OTHER, WIDE).len(), 21);
    assert_eq!(red(Sides::OTHER, WIDE_OTHER).len(), 17);
}

#[test]
fn the_wide_consumer_fails_three_cases_that_count_finds_over_the_first_provider() {
    let counted = [
        "the_step_reads_every_hit",
        "a_step_stops_at_a_changed_revision_or_finds_again",
        "a_denied_read_is_told_and_asked_once",
    ];
    assert_eq!(red(Sides::FIRST, WIDE), counted);
}

#[test]
fn the_first_provider_shows_these_wrong_rows() {
    let rows = [
        "1|first|other|go|OthersRecord+OthersKey|1",
        "10|first|other|go|OthersKey+WrongRecord|2",
        "15|first|other|go|PartAsWhole|1",
        "27|first|other|go|PartAsWhole|1",
        "35|first|other|go|PartAsWhole|1",
        "35|first|other|go|PartAsWhole|1",
    ];
    assert_eq!(wrong("first", |_| Sides::FIRST, &[]), rows);
}

#[test]
fn the_second_provider_shows_three_wrong_rows_for_the_wide_consumer() {
    let wide: Vec<String> = wrong("second", |_| Sides::OTHER, &[WIDE_OTHER])
        .into_iter()
        .filter(|row| row.contains(WIDE_OTHER.name))
        .collect();
    let rows = [
        "10|second|wide, a source left out is whole|go|OthersRecord+OthersKey|2",
        "14|second|wide, a source left out is whole|stop|Nothing|2",
        "15|second|wide, a source left out is whole|go|PartAsWhole|2",
    ];
    assert_eq!(wide, rows);
}

#[test]
fn the_replies_of_each_pair_of_worlds_are_equal_on_the_other_side_alone() {
    let rows = twins::rows();
    assert_eq!(rows.len(), 12);
    for row in rows {
        let privacy = row.wanted_equal;
        let other = row.provider == "other";
        assert_eq!(row.equal, other != privacy, "{} {}", row.choice, row.name);
        assert_eq!(row.equal == row.wanted_equal, !other, "{}", row.name);
    }
}

#[test]
fn each_rule_for_both_sides_fails_these_cases_over_the_first_provider() {
    let alone = |picks: Picks| {
        let player = Player {
            name: "one rule",
            flaw: Flaw::None,
            picks,
        };
        red(Sides::FIRST, player)
    };
    let none = Picks::NONE;
    let no_case: [&str; 0] = [];
    let bare = Picks {
        takes_bare_binding: true,
        ..none
    };
    let ids = Picks {
        ids_from_store: true,
        ..none
    };
    let gaps = Picks {
        every_gap_lacks: true,
        ..none
    };
    let after_denied = Picks {
        finds_after_denied: true,
        ..none
    };
    let confirms = Picks {
        confirms_by_find: true,
        ..none
    };
    assert_eq!(alone(bare), no_case);
    assert_eq!(alone(ids), no_case);
    assert_eq!(alone(gaps), no_case);
    assert_eq!(
        alone(after_denied),
        ["a_denied_read_is_told_and_asked_once"]
    );
    let counted = [
        "the_step_reads_every_hit",
        "a_step_stops_at_a_changed_revision_or_finds_again",
    ];
    assert_eq!(alone(confirms), counted);
}
