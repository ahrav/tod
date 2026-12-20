use retrieval_wire::ends::{
    AGAIN, AS_DENIED, ENDINGS, FORMS, RESUMES, RESUMES_AGAIN, STATED, an_end_reads_as_a_denial,
    play, right,
};
use retrieval_wire::files::Crash;
use retrieval_wire::handed::Tag;
use retrieval_wire::lives::{crash_rows, race};
use retrieval_wire::onfile::{Laid, row, rows, two_alive};
use retrieval_wire::scenes::RULED;
use retrieval_wire::sides::Sides;
use retrieval_wire::start::{WAYS, Way};

fn whole_under_a_crash() -> Vec<Way> {
    let rows = crash_rows();
    let holds = |way: &&Way| {
        rows.iter()
            .filter(|row| row.way == **way)
            .all(|row| row.holds())
    };
    WAYS.iter().filter(holds).copied().collect()
}

fn apart_under_two_starts() -> Vec<Way> {
    let apart = |way: &&Way| {
        let race = race(**way);
        race.same == 0 && race.unstarted == 0
    };
    WAYS.iter().filter(apart).copied().collect()
}

#[test]
fn three_ways_give_a_new_number_behind_a_crash_at_each_point() {
    assert_eq!(crash_rows().len(), 116);
    let whole = [Way::Synced, Way::LockBroken, Way::Claimed];
    assert_eq!(whole_under_a_crash(), whole);
}

#[test]
fn three_ways_give_two_starts_at_once_two_numbers() {
    let apart = [Way::Locked, Way::Claimed, Way::ClaimedUnsynced];
    assert_eq!(apart_under_two_starts(), apart);
    assert_eq!(race(Way::Synced).same, 3360);
    assert_eq!(race(Way::Synced).orders, 3432);
}

#[test]
fn one_way_holds_under_a_crash_and_under_two_starts() {
    let crash = whole_under_a_crash();
    let both: Vec<Way> = apart_under_two_starts()
        .into_iter()
        .filter(|way| crash.contains(way))
        .collect();
    assert_eq!(both, [Way::Claimed]);
}

#[test]
fn the_ruled_consumer_holds_the_restart_over_a_file_where_its_number_is_new() {
    let rows = rows(RULED);
    assert_eq!(rows.len(), 348);
    let repeats = rows.iter().filter(|row| row.repeats()).count();
    let unstarted = rows.iter().filter(|row| row.second.is_none()).count();
    let learns: Vec<_> = rows.iter().filter(|row| row.learned != "nothing").collect();
    assert_eq!((repeats, unstarted, learns.len()), (89, 54, 31));
    assert!(learns.iter().all(|row| row.repeats()));
    assert!(
        learns
            .iter()
            .all(|row| row.learned == "that the answers differ")
    );
    let new = |row: &&retrieval_wire::onfile::Row| row.second.is_some() && !row.repeats();
    assert_eq!(rows.iter().filter(new).count(), 205);
    assert!(rows.iter().filter(new).all(|row| row.holds()));
    for way in [Way::Synced, Way::LockBroken, Way::Claimed] {
        assert!(
            rows.iter()
                .filter(|row| row.laid.way == way)
                .all(|row| row.holds())
        );
    }
}

#[test]
fn two_consumers_alive_under_one_number_hand_on_a_wrong_record() {
    let apart = two_alive(Sides::FIRST, RULED, false);
    assert!(apart.tags.is_empty());
    let one = two_alive(Sides::FIRST, RULED, true);
    assert_eq!(one.tags, [Tag::OthersKey, Tag::WrongRecord].into());
    assert_eq!(one.items, 4);
}

#[test]
fn a_consumer_that_binds_again_serves_the_step_behind_a_stated_end() {
    for ending in &ENDINGS {
        let ruled = play(STATED, RULED, ending);
        assert_eq!(ruled.handed.verdict, "stop", "{}", ending.name);
        let again = play(STATED, AGAIN, ending);
        assert!(right(&again), "{}", ending.name);
        assert_eq!(again.binds, 2);
        for player in [RULED, AGAIN] {
            let denied = play(AS_DENIED, player, ending);
            assert_eq!(denied.handed.verdict, "stop", "{}", ending.name);
            assert_eq!(denied.binds, 1);
        }
    }
    assert!(!an_end_reads_as_a_denial(STATED));
    assert!(an_end_reads_as_a_denial(AS_DENIED));
}

#[test]
fn a_binding_that_ends_at_the_restart_keeps_a_resumed_binding_from_serving() {
    for sides in [STATED, AS_DENIED] {
        for (player, items) in [(RESUMES, 0), (RESUMES_AGAIN, 5)] {
            for at in FORMS {
                let laid = |ends: bool| Laid {
                    sides,
                    way: Way::Synced,
                    kind: Crash::Death,
                    middle: None,
                    at,
                    ends,
                };
                let stays = row(laid(false), player);
                let ends = row(laid(true), player);
                let flight = at == retrieval_wire::restart::At::BindInFlight;
                assert_eq!(stays.learned == "nothing", flight);
                assert_eq!(ends.learned, "nothing");
                let served = if flight || sides == STATED { items } else { 0 };
                assert_eq!(ends.items, if flight { 5 } else { served });
            }
        }
    }
}
