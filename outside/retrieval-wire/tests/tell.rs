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
const DENIAL: &str = "a denial";
const OUTAGE: &str = "an outage of one source";
const STATED: &str = "an outage of the provider, stated";
const PART: &str = "partial coverage of one source";

type Names = Vec<(&'static str, &'static str)>;

fn same(at: At, form: fn(&Pair) -> Told) -> Names {
    let same = |pair: &Pair| {
        (pair.at == at && form(pair) == Told::Same).then_some((pair.left, pair.right))
    };
    pairs().iter().filter_map(same).collect()
}

fn each_two(names: &[&'static str]) -> Names {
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
    assert_eq!(same(At::Bind, |pair| pair.rows), rows);
    assert_eq!(same(At::Bind, |pair| pair.wide), [("a binding", LATE)]);
}

#[test]
fn at_find_the_rows_give_a_denial_and_an_outage_one_value() {
    let wide = each_two(&["no matches", "a hidden key", LATE, CANCEL]);
    let mut rows = wide.clone();
    rows.insert(5, ("a denial of every source", STATED));
    rows.insert(6, (DENIAL, OUTAGE));
    assert_eq!(same(At::Find, |pair| pair.rows), rows);
    assert_eq!(same(At::Find, |pair| pair.wide), wide);
}

#[test]
fn at_find_two_values_of_coverage_give_a_part_the_value_of_a_denial() {
    let mut two = same(At::Find, |pair| pair.rows);
    two.insert(3, (PART, DENIAL));
    two.insert(4, (PART, OUTAGE));
    assert_eq!(same(At::Find, |pair| pair.two), two);
    assert_eq!(
        same(At::Bind, |pair| pair.two),
        same(At::Bind, |pair| pair.rows)
    );
    assert_eq!(
        same(At::Read, |pair| pair.two),
        same(At::Read, |pair| pair.rows)
    );
}

#[test]
fn at_read_the_rows_and_the_wider_form_tell_the_same_pairs() {
    let rows = [
        ("content", "stale data"),
        ("content", LATE),
        ("content", CANCEL),
        ("a missing key", "a hidden key"),
        ("stale data", LATE),
        ("stale data", CANCEL),
        ("a hidden key, read as denied", DENIAL),
        (OUTAGE, STATED),
        (LATE, CANCEL),
    ];
    assert_eq!(same(At::Read, |pair| pair.rows), rows);
    assert_eq!(same(At::Read, |pair| pair.wide), rows);
}

#[test]
fn a_call_with_no_reply_has_no_value_to_compare() {
    let silent = |pair: &&Pair| pair.rows == Told::Silent;
    let pairs = pairs();
    let silent: Vec<&Pair> = pairs.iter().filter(silent).collect();
    assert_eq!((pairs.len(), silent.len()), (45 + 66 + 78, 9 + 11 + 12));
    let outage = "an outage of the provider, no reply";
    let names = |pair: &&Pair| pair.left == outage || pair.right == outage;
    assert!(silent.iter().all(names));
}
