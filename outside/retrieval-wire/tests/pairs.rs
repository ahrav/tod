use retrieval_wire::files::Crash;
use retrieval_wire::flaw::Flaw;
use retrieval_wire::handed::Tag;
use retrieval_wire::restart::rows_for;
use retrieval_wire::scenes::{Player, RULED};
use retrieval_wire::seeded::pair::{Counts, Setup, pairs};
use retrieval_wire::sides::{Picks, Sides};
use retrieval_wire::start::Way;

fn run(sides: Sides, way: Way, kind: Crash, player: Player) -> Counts {
    let setup = Setup {
        sides,
        way,
        kind,
        player,
        third: false,
    };
    pairs(1, 500, &setup)
}

fn flawed(name: &'static str, flaw: Flaw) -> Player {
    Player {
        name,
        flaw,
        picks: Picks::RULED,
    }
}

#[test]
fn the_ruled_consumer_hands_on_nothing_wrong_and_equals_the_second_world() {
    for sides in [Sides::FIRST, Sides::only(10)] {
        let counts = run(sides, Way::Claimed, Crash::Death, RULED);
        assert_eq!(counts.steps, 3_000);
        assert_eq!(counts.unserved, 0);
        assert_eq!(counts.handed_wrongly(), 0);
        assert_eq!(counts.of(Tag::OthersRecord), 0);
        assert_eq!(counts.differ, 0);
    }
}

#[test]
fn the_second_world_finds_two_consumers_that_the_rows_of_the_restart_pass() {
    for (name, flaw) in [
        ("reuses ids", Flaw::ReusesIds),
        ("keeps across a Bind", Flaw::KeepsAcrossBind),
    ] {
        let player = flawed(name, flaw);
        let rows = rows_for(&[player]);
        assert_eq!(rows.len(), 42);
        assert!(rows.iter().all(|row| row.learned == "nothing"), "{name}");
        let counts = run(Sides::FIRST, Way::Claimed, Crash::Death, player);
        assert!(counts.differ > 0, "{name}");
    }
}

#[test]
fn the_seeded_run_finds_again_each_kind_that_the_rows_found() {
    let first = |flaw: Flaw| run(Sides::FIRST, Way::Claimed, Crash::Death, flawed("", flaw));
    assert!(first(Flaw::ResumesBinding).of(Tag::OthersRecord) > 0);
    assert!(first(Flaw::ResumesRevisions).of(Tag::OthersRecord) > 0);
    assert!(first(Flaw::CounterAlone).differ > 0);
    let picked = |picks: Picks| Player {
        name: "",
        flaw: Flaw::None,
        picks,
    };
    let by_binding = picked(Picks {
        ids_from_store: false,
        ..Picks::RULED
    });
    let bare = picked(Picks {
        takes_bare_binding: true,
        ..Picks::RULED
    });
    assert_eq!(
        run(Sides::FIRST, Way::Claimed, Crash::Death, by_binding).differ,
        0
    );
    assert!(run(Sides::only(10), Way::Claimed, Crash::Death, by_binding).differ > 0);
    assert_eq!(
        run(Sides::FIRST, Way::Claimed, Crash::Death, bare).differ,
        0
    );
    assert!(run(Sides::only(1), Way::Claimed, Crash::Death, bare).of(Tag::OthersRecord) > 0);
}

#[test]
fn a_count_that_a_loss_of_power_takes_back_shows_in_the_seeded_run() {
    for way in [Way::InPlace, Way::Renamed, Way::Late, Way::ClaimedUnsynced] {
        let counts = run(Sides::FIRST, way, Crash::Power, RULED);
        assert!(counts.differ > 0, "{}", way.name());
    }
    for way in [Way::Synced, Way::LockBroken, Way::Claimed] {
        for kind in [Crash::Death, Crash::Power] {
            let counts = run(Sides::FIRST, way, kind, RULED);
            assert_eq!((counts.differ, counts.unserved), (0, 0), "{}", way.name());
        }
    }
    let late = run(Sides::FIRST, Way::Late, Crash::Death, RULED);
    assert!(late.differ > 0);
    let locked = run(Sides::FIRST, Way::Locked, Crash::Death, RULED);
    assert!(locked.unserved > 0 && locked.differ == 0);
}
