use retrieval_wire::cases::{Case, controls, plain, run, under};
use retrieval_wire::consumer::BindEnd;
use retrieval_wire::flaw::Flaw;
use retrieval_wire::handed::Tag;
use retrieval_wire::restart::rows_for;
use retrieval_wire::scenes::{RULED, scenes};
use retrieval_wire::seeded::judged::judged;
use retrieval_wire::seeded::sweep;
use retrieval_wire::sides::{CHOICES, Sides};

fn red(sides: Sides) -> usize {
    let mut cases: Vec<Case> = plain();
    cases.extend(controls());
    let fails = |case: &&Case| under(sides, RULED.picks, || run(case, Flaw::None)).is_err();
    cases.iter().filter(fails).count()
}

fn wrong(sides: fn(u8) -> Sides) -> Vec<(u8, &'static str)> {
    let wrong = |scene: &retrieval_wire::scenes::Scene| {
        let sides = sides(scene.choice);
        !(scene.right)(sides, &(scene.play)(sides, RULED))
    };
    let named = |scene: retrieval_wire::scenes::Scene| (scene.choice, scene.name);
    scenes().into_iter().filter(wrong).map(named).collect()
}

#[test]
fn the_ruled_consumer_passes_every_case_and_scene_over_the_first_provider() {
    assert_eq!(red(Sides::FIRST), 0);
    assert_eq!(scenes().len(), 15);
    assert_eq!(wrong(|_| Sides::FIRST), []);
}

#[test]
fn the_ruled_consumer_fails_these_counts_of_cases_over_each_other_side() {
    let counts = CHOICES.map(|(choice, _)| red(Sides::only(choice)));
    assert_eq!(counts, [41, 0, 6, 15, 2, 2, 0, 1]);
}

#[test]
fn six_scenes_show_a_provider_on_the_other_side_to_the_ruled_consumer() {
    let shown = [
        (1, "a late reply to an earlier Bind for another principal"),
        (
            10,
            "two consumers at once under one directory and session name",
        ),
        (14, "a denial of a needed source"),
        (15, "every source whole"),
        (27, "a key hidden between the Find and the Read"),
        (
            30,
            "a write between the Find and a Read from a lagging view",
        ),
    ];
    assert_eq!(wrong(Sides::only), shown);
}

#[test]
fn the_ruled_consumer_holds_the_row_with_a_restart_over_the_first_provider() {
    let rows = rows_for(&[RULED]);
    assert_eq!(rows.len(), 42);
    let first: Vec<_> = rows.iter().filter(|row| row.provider == "first").collect();
    assert_eq!(first.len(), 3);
    for row in first {
        assert_eq!(
            (row.bind, row.verdict, row.items),
            (BindEnd::Bound, "go", 5)
        );
        assert_eq!(row.learned, "nothing");
    }
    assert!(rows.iter().all(|row| row.learned == "nothing"));
}

#[test]
fn the_ruled_consumer_hands_on_no_harm_over_the_first_provider() {
    let harms = |sides: Sides| {
        let counts = judged(1, 2_000, sides, RULED);
        let tag = |tag: Tag| counts.tags.get(&tag).copied().unwrap_or(0);
        [
            tag(Tag::OthersRecord),
            tag(Tag::OthersKey),
            tag(Tag::WrongRecord),
            tag(Tag::StaleContent),
            tag(Tag::PartAsWhole),
        ]
    };
    assert_eq!(harms(Sides::FIRST), [0, 2, 0, 0, 0]);
    assert_eq!(harms(Sides::only(30)), [0, 2, 142, 38, 1]);
    assert_eq!(harms(Sides::only(27)), [0, 70, 0, 0, 0]);
}

#[test]
fn the_ruled_consumer_keeps_the_fourteen_rules_where_binding_ids_repeat() {
    for sides in [Sides::FIRST, Sides::only(10)] {
        for upsets in [false, true] {
            let tally = under(sides, RULED.picks, || sweep(1, 2_000, Flaw::None, upsets));
            assert_eq!(tally.broken, 0);
        }
    }
}
