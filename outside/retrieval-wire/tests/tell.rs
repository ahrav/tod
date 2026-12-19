use retrieval_wire::tell::{At, Pair, Told, pairs};

const REFUSALS: [&str; 5] = [
    "an incompatible version, refused",
    "an untrusted workspace",
    "an unknown principal",
    "no source granted",
    "a session is needed",
];
const LATE: &str = "a reply behind its deadline";
const CANCEL: &str = "a reply behind a cancel";
const EARLIER: &str = "a reply to an earlier Bind of another principal";

fn same(at: At, wide: bool) -> Vec<(&'static str, &'static str)> {
    let same = |pair: &Pair| {
        let told = if wide { pair.wide } else { pair.rows };
        (pair.at == at && told == Told::Same).then_some((pair.left, pair.right))
    };
    pairs().iter().filter_map(same).collect()
}

fn each_two(names: &[&'static str]) -> Vec<(&'static str, &'static str)> {
    let mut two = Vec::new();
    for (index, left) in names.iter().enumerate() {
        two.extend(names[index + 1..].iter().map(|right| (*left, *right)));
    }
    two
}

#[test]
fn at_bind_the_rows_give_every_refusal_one_value_and_a_binding_no_principal() {
    let mut rows = vec![("a binding", LATE), ("a binding", EARLIER)];
    rows.extend(each_two(&REFUSALS));
    rows.push((LATE, EARLIER));
    assert_eq!(same(At::Bind, false), rows);
    assert_eq!(same(At::Bind, true), [("a binding", LATE)]);
}

#[test]
fn at_find_the_rows_give_a_denial_and_an_outage_of_a_source_one_value() {
    let by_design = each_two(&["no matches", "a hidden key", LATE, CANCEL]);
    let mut rows = by_design.clone();
    rows.insert(5, ("a denial", "an outage of one source"));
    assert_eq!(same(At::Find, false), rows);
    assert_eq!(same(At::Find, true), by_design);
}

#[test]
fn at_read_the_rows_and_the_wider_form_tell_the_same_pairs() {
    let stated = "an outage of the provider, stated";
    let rows = [
        ("content", "stale data"),
        ("content", LATE),
        ("content", CANCEL),
        ("a missing key", "a hidden key"),
        ("stale data", LATE),
        ("stale data", CANCEL),
        ("a hidden key, read as denied", "a denial"),
        ("an outage of one source", stated),
        (LATE, CANCEL),
    ];
    assert_eq!(same(At::Read, false), rows);
    assert_eq!(same(At::Read, true), rows);
}

#[test]
fn a_call_with_no_reply_has_no_value_to_compare() {
    let silent = |pair: &&Pair| pair.rows == Told::Silent;
    let pairs = pairs();
    let silent: Vec<&Pair> = pairs.iter().filter(silent).collect();
    assert_eq!(silent.len(), 9 + 10 + 12);
    let outage = "an outage of the provider, no reply";
    assert!(
        silent
            .iter()
            .all(|pair| pair.left == outage || pair.right == outage)
    );
}
