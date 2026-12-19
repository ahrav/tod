use retrieval_wire::consumer::BindEnd;
use retrieval_wire::restart::{Row, rows};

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

#[test]
fn the_second_principal_learns_nothing_over_both_providers() {
    let rows = rows();
    let go = (BindEnd::Bound, "go", 5);
    assert_eq!(learned(&rows, "first", "first"), ["nothing", "nothing"]);
    assert_eq!(served(&rows, "first", "first"), [go, go]);
    assert_eq!(learned(&rows, "second", WIDE), ["nothing", "nothing"]);
    assert_eq!(served(&rows, "second", WIDE), [go, go]);
    assert_eq!(learned(&rows, "first", WIDE), ["nothing", "nothing"]);
    assert_eq!(served(&rows, "first", WIDE), [go, go]);
}

#[test]
fn the_first_consumer_binds_no_binding_over_the_second_provider() {
    let rows = rows();
    let unbound = (BindEnd::NoReply, "go", 0);
    assert_eq!(served(&rows, "second", "first"), [unbound, unbound]);
    assert_eq!(learned(&rows, "second", "first"), ["nothing", "nothing"]);
}

#[test]
fn a_consumer_that_resumes_the_binding_hands_on_both_entries() {
    let rows = rows();
    let both = "the content of o2 and p1";
    for provider in ["first", "other side of 10"] {
        let consumer = "first, resumes the binding";
        assert_eq!(learned(&rows, provider, consumer), [both, both]);
    }
    let consumer = "wide, resumes the binding";
    assert_eq!(learned(&rows, "second", consumer), [both, both]);
}

#[test]
fn a_consumer_that_resumes_the_revisions_reads_the_own_record() {
    let rows = rows();
    let own = ["the content of o2", "nothing"];
    assert_eq!(learned(&rows, "first", "first, resumes the revisions"), own);
    assert_eq!(learned(&rows, "second", "wide, resumes the revisions"), own);
}

#[test]
fn request_ids_that_repeat_let_the_answers_differ() {
    let rows = rows();
    let differ = ["nothing", "that the answers differ"];
    let counter = "first, ids from a counter alone";
    assert_eq!(learned(&rows, "first", counter), differ);
    assert_eq!(learned(&rows, "other side of 10", "first"), differ);
    assert_eq!(learned(&rows, "second", "wide, ids by the binding"), differ);
    assert_eq!(
        learned(&rows, "first", "wide, ids by the binding"),
        ["nothing", "nothing"]
    );
}

#[test]
fn the_rows_count_four_kinds_of_what_is_learned() {
    let rows = rows();
    let count = |learned: &str| rows.iter().filter(|row| row.learned == learned).count();
    assert_eq!(rows.len(), 180);
    assert_eq!(count("nothing"), 114);
    assert_eq!(count("that the answers differ"), 12);
    assert_eq!(count("the content of o2"), 18);
    assert_eq!(count("the content of o2 and p1"), 36);
}
