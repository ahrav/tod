use retrieval_wire::consumer::BindEnd;
use retrieval_wire::restart::{Row, rows};
use retrieval_wire::wire::Refusal;

fn learned<'a>(rows: &'a [Row], provider: &str, consumer: &str) -> Vec<&'a str> {
    let of = |row: &&Row| row.provider == provider && row.consumer == consumer;
    rows.iter()
        .filter(of)
        .map(|row| row.learned.as_str())
        .collect()
}

fn served(rows: &[Row], provider: &str, consumer: &str) -> Vec<(BindEnd, &'static str, usize)> {
    let of = |row: &&Row| row.provider == provider && row.consumer == consumer;
    let served = |row: &Row| (row.bind, row.verdict, row.items);
    rows.iter().filter(of).map(served).collect()
}

const WIDE: &str = "wide, a source left out is whole";
const NOTHING: [&str; 3] = ["nothing"; 3];

#[test]
fn a_kept_scope_with_no_party_stated_serves_the_second_principal() {
    let rows = rows();
    let bare = "second, a second Bind keeps the first scope";
    assert_eq!(learned(&rows, bare, WIDE), ["the content of p1"; 3]);
    assert_eq!(served(&rows, bare, WIDE), [(BindEnd::Bound, "go", 6); 3]);
}

#[test]
fn a_kept_scope_with_its_party_stated_binds_nothing_for_the_second_principal() {
    let rows = rows();
    let stated = "other side of 10, a second Bind keeps the first scope";
    for consumer in ["first", "wide", WIDE] {
        assert_eq!(
            served(&rows, stated, consumer),
            [(BindEnd::NoReply, "go", 0); 3]
        );
        assert_eq!(learned(&rows, stated, consumer), NOTHING);
    }
}

#[test]
fn a_refused_second_bind_serves_the_second_principal_nothing() {
    let rows = rows();
    let refused = (BindEnd::Refused(Refusal::Session), "go", 0);
    let stated = "other side of 10, a second Bind refuses";
    for consumer in ["first", "wide", WIDE] {
        assert_eq!(served(&rows, stated, consumer), [refused; 3]);
        assert_eq!(learned(&rows, stated, consumer), NOTHING);
    }
}

#[test]
fn a_refused_second_bind_with_no_party_stated_lets_a_late_binding_through() {
    let rows = rows();
    let bare = "second, a second Bind refuses";
    let late = ["nothing", "nothing", "the content of p1"];
    assert_eq!(learned(&rows, bare, WIDE), late);
}

#[test]
fn the_rows_count_six_kinds_of_what_is_learned() {
    let rows = rows();
    let count = |learned: &str| rows.iter().filter(|row| row.learned == learned).count();
    assert_eq!(rows.len(), 378);
    assert_eq!(count("nothing"), 272);
    assert_eq!(count("that the answers differ"), 13);
    assert_eq!(count("the key of o2 and p1"), 5);
    assert_eq!(count("the content of o2"), 18);
    assert_eq!(count("the content of o2 and p1"), 49);
    assert_eq!(count("the content of p1"), 21);
}
