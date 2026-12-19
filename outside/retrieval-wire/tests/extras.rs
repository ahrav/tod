use retrieval_wire::files::Crash;
use retrieval_wire::onfile::rows;
use retrieval_wire::restart::{own_reads, rows_for};
use retrieval_wire::scenes::{Player, RULED};
use retrieval_wire::seeded::pair::{Setup, pairs};
use retrieval_wire::sides::Sides;
use retrieval_wire::start::Way;
use retrieval_wire::wire::OWN;
use retrieval_wire::wrong::{BOTH, BY_BINDING, OWN_LOCAL, RESUMES_LOCAL, RESUMES_REVISIONS};

fn differ(sides: Sides, way: Way, kind: Crash, player: Player) -> u64 {
    let setup = Setup {
        sides,
        way,
        kind,
        player,
        third: false,
    };
    pairs(1, 500, &setup).differ
}

#[test]
fn ids_from_the_store_and_the_binding_repeat_only_where_both_repeat() {
    let holds = (Way::Claimed, Crash::Death);
    let loses = (Way::Renamed, Crash::Power);
    let new_ids = Sides::FIRST;
    let named_ids = Sides::only(10);
    let cells = |sides: Sides, (way, kind): (Way, Crash)| {
        [RULED, BY_BINDING, BOTH].map(|player| differ(sides, way, kind, player) > 0)
    };
    assert_eq!(cells(new_ids, holds), [false, false, false]);
    assert_eq!(cells(new_ids, loses), [true, false, false]);
    assert_eq!(cells(named_ids, holds), [false, true, false]);
    assert_eq!(cells(named_ids, loses), [true, true, true]);
}

#[test]
fn ids_from_both_learn_nothing_in_the_restart_over_each_way_to_keep_the_count() {
    let rows = rows(BOTH);
    assert_eq!(rows.len(), 348);
    assert_eq!(rows.iter().filter(|row| row.repeats()).count(), 89);
    assert!(rows.iter().all(|row| row.learned == "nothing"));
}

#[test]
fn a_read_of_an_own_record_stays_in_the_consumer() {
    let (asked, items) = own_reads(RULED);
    let (local, same) = own_reads(OWN_LOCAL);
    assert_eq!((asked, local), (2, 0));
    assert_eq!(items, same);
    assert_eq!(items.iter().filter(|item| item.0 == OWN).count(), 2);
}

#[test]
fn a_consumer_that_resumes_revisions_is_handed_no_own_record_through_the_read_gate() {
    let content = |player: Player| {
        let rows = rows_for(&[player]);
        let learns = |row: &&retrieval_wire::restart::Row| row.learned.starts_with("the content");
        (rows.len(), rows.iter().filter(learns).count())
    };
    assert_eq!(content(RESUMES_REVISIONS), (42, 8));
    assert_eq!(content(RESUMES_LOCAL), (42, 0));
    let nothing = |row: &retrieval_wire::restart::Row| row.learned == "nothing";
    assert!(rows_for(&[OWN_LOCAL]).iter().all(nothing));
}
