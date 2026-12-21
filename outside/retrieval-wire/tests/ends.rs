use retrieval_wire::cases::{ALL, ANA, BEN, NOTES, config, provider};
use retrieval_wire::consumer::{BindEnd, Consumer, FindEnd};
use retrieval_wire::controls::red_trials;
use retrieval_wire::host::ClockKind;
use retrieval_wire::ported::{AHEAD, BET_18, FORMS, HEEDS, Laid, PORTED, RESUMES, cell, ending};
use retrieval_wire::sides::Sides;
use retrieval_wire::world::World;

const HOST: ClockKind = ClockKind::Host;

#[test]
fn a_second_end_inside_one_step_stops_it_with_the_cause_and_nothing_kept() {
    let ahead = Laid {
        ends: true,
        ends_next: 1,
        ..Laid::default()
    };
    let between = Laid {
        end_after_finds: 2,
        ..Laid::default()
    };
    let refused = Laid {
        ends: true,
        refuses: true,
        ..Laid::default()
    };
    for (laid, finds) in [(ahead, 2), (between, 2), (refused, 1)] {
        for needed in [&[][..], &[NOTES][..]] {
            let end = ending(HOST, PORTED, laid, needed);
            assert_eq!((end.verdict, end.items, end.binds), ("stop", 0, 2));
            assert_eq!((end.finds, end.ended), (finds, 3));
            assert_eq!((end.bound, end.kept, end.wrong), (false, 0, false));
        }
        let before = ending(HOST, BET_18, laid, &[]);
        assert_eq!((before.verdict, before.items, before.wanted), ("go", 0, 6));
    }
}

#[test]
fn one_end_costs_one_more_bind_and_serves_the_whole_answer() {
    let laid = Laid {
        ends: true,
        ..Laid::default()
    };
    let end = ending(HOST, PORTED, laid, &[NOTES]);
    assert_eq!((end.verdict, end.items, end.wanted), ("go", 6, 6));
    assert_eq!((end.binds, end.finds, end.reads), (2, 2, 6));
}

#[test]
fn a_consumer_that_ends_a_binding_by_a_clock_that_runs_ahead_is_served_nothing() {
    let laid = Laid {
        term: Some(10),
        ..Laid::default()
    };
    let ahead = ClockKind::Skewed(50);
    let heeds = ending(ahead, HEEDS, laid, &[]);
    assert_eq!((heeds.verdict, heeds.binds, heeds.finds), ("stop", 2, 0));
    let ruled = ending(ahead, PORTED, laid, &[]);
    assert_eq!((ruled.verdict, ruled.items, ruled.binds), ("go", 6, 1));
    let hint = ending(ahead, AHEAD, laid, &[]);
    assert_eq!((hint.verdict, hint.items, hint.binds), ("go", 6, 2));
    let behind = ending(ClockKind::Skewed(-50), HEEDS, laid, &[]);
    assert_eq!((behind.verdict, behind.items, behind.binds), ("go", 6, 1));
}

#[test]
fn a_term_shorter_than_one_step_serves_nothing_and_the_least_term_that_serves_is_eight_ticks() {
    let term = |ticks| Laid {
        term: Some(ticks),
        ..Laid::default()
    };
    let short = ending(HOST, PORTED, term(7), &[]);
    assert_eq!((short.verdict, short.items, short.binds), ("stop", 0, 2));
    assert_eq!((short.finds, short.reads, short.ended), (2, 12, 3));
    let enough = ending(HOST, PORTED, term(8), &[]);
    assert_eq!((enough.verdict, enough.items, enough.binds), ("go", 6, 1));
}

#[test]
fn a_stated_term_stops_a_resumed_binding_only_where_it_is_shorter_than_the_restart() {
    let with = |term| Sides {
        term,
        ..Sides::FIRST
    };
    let learns = |term, at| cell(HOST, Default::default(), with(term), RESUMES, at).learned;
    for term in [None, Some(100)] {
        assert_eq!(learns(term, FORMS[0]), "the content of o2 and p1");
        assert_eq!(learns(term, FORMS[1]), "the content of o2 and p1");
    }
    for at in FORMS {
        assert_eq!(learns(Some(4), at), "nothing");
    }
}

#[test]
fn the_end_of_a_session_ends_its_bindings_and_no_other() {
    let mut world = World::new(provider());
    world.provider.grants.insert(BEN, ALL.into());
    let mut ana = Consumer::new(config(&[]));
    let mut ben = Consumer::new(config(&[]));
    assert_eq!(ana.bind(&mut world, ANA, &ALL, Some("s1")), BindEnd::Bound);
    assert_eq!(ben.bind(&mut world, BEN, &ALL, Some("s2")), BindEnd::Bound);
    world.provider.end_session("desk", Some("s1"));
    assert_eq!(ana.find(&mut world, "orion", &ALL, 9, 5), FindEnd::Ended);
    let found = ben.find(&mut world, "orion", &ALL, 9, 5);
    assert!(matches!(found, FindEnd::Found(_)));
}

#[test]
fn the_consumer_on_the_ports_passes_every_trial_the_right_consumer_passes() {
    for player in [PORTED, HEEDS, AHEAD] {
        assert!(red_trials(player).is_empty(), "{}", player.name);
    }
}
