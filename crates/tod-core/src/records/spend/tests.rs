use super::{Admit, Hold, Settle, Spend};
use crate::ports::entropy::split_mix;
use crate::records::{Alert, CompartmentId, CorrelationId, Cost, NoteId, ScopeId, Timestamp};

const ONSET: u64 = 1_700_000_000_000;
const SEEDS: [u64; 4] = [0, 1, 0x5eed, u64::MAX];

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn cost(billionths: u64) -> Cost {
    Cost::from_billionths(billionths)
}

fn row() -> Spend {
    let scope = ScopeId::mint(at(1), 1).unwrap();
    Spend::new(scope, CompartmentId::of(scope), at(2))
}

fn hold(draw: u128, amount: u64) -> Hold {
    Hold::new(
        CorrelationId::mint(at(3), draw).unwrap(),
        cost(amount),
        at(4),
    )
}

fn admitted(spend: &Spend, cap: u64, hold: Hold) -> Spend {
    match spend.admit(cost(cap), hold) {
        Admit::Admitted(next) => next,
        other => panic!("{other:?} for a hold that fits"),
    }
}

fn settled(spend: &Spend, draw: u128, charge: u64) -> Spend {
    let correlation = CorrelationId::mint(at(3), draw).unwrap();
    match spend.settle(correlation, cost(charge)) {
        Settle::Settled(next) => next,
        other => panic!("{other:?} for a standing hold"),
    }
}

fn below(state: &mut u64, bound: u64) -> u64 {
    split_mix(state) % bound
}

/// The row's total by this file's own arithmetic: the settled sum and the amount of each hold.
fn total(spend: &Spend) -> u64 {
    let held: u64 = spend
        .holds
        .iter()
        .map(|held| held.amount.billionths())
        .sum();
    spend.settled.billionths() + held
}

#[test]
fn charges_at_or_below_their_holds_keep_the_sum_under_the_cap() {
    for seed in SEEDS {
        let mut draws = seed;
        let cap = 1 + below(&mut draws, 1_000);
        let (mut spend, mut open, mut next) = (row(), Vec::new(), 0u128);
        for _ in 0..200 {
            if open.is_empty() || below(&mut draws, 2) == 0 {
                next += 1;
                let amount = below(&mut draws, cap / 4 + 2);
                match spend.admit(cost(cap), hold(next, amount)) {
                    Admit::Admitted(grown) => {
                        assert_eq!(grown.holds.last(), Some(&hold(next, amount)));
                        open.push((next, amount));
                        spend = grown;
                    }
                    Admit::OverCap => {
                        let sum = total(&spend);
                        let carried = Some(cost(sum));
                        assert_eq!(spend.sum(), carried, "seed {seed}: sum of a refusing row");
                        assert!(sum + amount > cap, "seed {seed}: a refused hold fits");
                    }
                    Admit::Held => panic!("seed {seed}: a fresh id is held"),
                }
            } else {
                let (draw, amount) = open.remove(below(&mut draws, open.len() as u64) as usize);
                let charge = below(&mut draws, amount + 1);
                let before = spend.settled.billionths();
                spend = settled(&spend, draw, charge);
                assert_eq!(spend.settled.billionths(), before + charge);
            }
            let sum = total(&spend);
            let row = Some(cost(sum));
            assert_eq!(spend.sum(), row, "seed {seed}: sum of the step's row");
            assert!(
                sum <= cap,
                "seed {seed}: the sum {sum} passes the cap {cap}"
            );
            let want: Vec<_> = open.iter().map(|(d, _)| hold(*d, 0).correlation).collect();
            let got: Vec<_> = spend.holds.iter().map(|kept| kept.correlation).collect();
            assert_eq!(got, want, "seed {seed}: holds keep their commit order");
        }
    }
}

#[test]
fn a_charge_above_its_hold_is_recorded_whole() {
    let spend = admitted(&row(), 10, hold(1, 4));
    let spend = admitted(&spend, 10, hold(2, 3));
    let charged = settled(&spend, 1, 9);
    assert_eq!(charged.settled, cost(9));
    assert_eq!(charged.holds, [hold(2, 3)]);
    assert_eq!(charged.sum(), Some(cost(12)), "the sum passes the cap");
    assert_eq!(charged.admit(cost(10), hold(3, 0)), Admit::OverCap);
}

#[test]
fn admit_judges_a_held_id_first_and_the_inequality_alone() {
    let spend = admitted(&row(), 5, hold(1, 5));
    assert_eq!(spend.admit(cost(0), hold(1, 0)), Admit::Held);
    assert_eq!(spend.admit(cost(u64::MAX), hold(1, 1)), Admit::Held);
    assert_eq!(
        spend.admit(cost(4), hold(2, 0)),
        Admit::OverCap,
        "a lowered cap"
    );
    let zero = admitted(&spend, 5, hold(2, 0));
    assert_eq!(zero.holds, [hold(1, 5), hold(2, 0)]);
    assert_eq!(
        zero.admit(cost(5), hold(2, 0)),
        Admit::Held,
        "the second hold's id"
    );
    assert_eq!(
        zero.admit(cost(4), hold(2, 9)),
        Admit::Held,
        "judged before the cap"
    );
    let three = admitted(&zero, 9, hold(4, 1));
    assert_eq!(
        three.admit(cost(9), hold(2, 1)),
        Admit::Held,
        "a hold neither first nor last"
    );
    assert_eq!(
        three.admit(cost(6), hold(2, 1)),
        Admit::Held,
        "a cap it would pass"
    );
    assert_eq!(row().admit(cost(0), hold(3, 1)), Admit::OverCap);
    assert_eq!(admitted(&row(), 0, hold(3, 0)).holds, [hold(3, 0)]);
}

#[test]
fn a_sum_past_the_range_is_over_the_cap_and_a_settled_past_it_overflows() {
    let full = admitted(&row(), u64::MAX, hold(1, u64::MAX));
    assert_eq!(full.sum(), Some(cost(u64::MAX)));
    assert_eq!(full.admit(cost(u64::MAX), hold(2, 1)), Admit::OverCap);
    let mut past = full.clone();
    past.holds.push(hold(2, 1));
    assert_eq!(past.sum(), None);
    assert_eq!(past.admit(cost(u64::MAX), hold(3, 0)), Admit::OverCap);
    let mut spent = admitted(&row(), u64::MAX, hold(4, 1));
    spent.settled = cost(u64::MAX);
    let correlation = hold(4, 0).correlation;
    assert_eq!(spent.settle(correlation, cost(1)), Settle::Overflow);
    assert_eq!(
        spent.settle(hold(5, 0).correlation, cost(1)),
        Settle::NoHold
    );
    assert_eq!(settled(&spent, 4, 0).settled, cost(u64::MAX));
}

fn budget(scope: ScopeId, onset: u64, version: u64) -> Option<NoteId> {
    let onset = at(onset);
    Alert::Budget {
        scope,
        onset,
        version,
    }
    .id()
}

#[test]
fn budget_alert_ids_are_the_known_answers() {
    let scope = ScopeId::mint(at(1), 1).unwrap();
    assert_eq!(scope.to_string(), "00000000000100000000000000000001");
    let first = budget(scope, ONSET, 1).unwrap();
    assert_eq!(first.to_string(), "018bcfe56800c90b2be8b1f631288b7e");
    let second = budget(scope, ONSET, 2).unwrap();
    assert_eq!(second.to_string(), "018bcfe568007867efad03c20621b96c");
    let store = budget(ScopeId::STORE, ONSET, 1).unwrap();
    assert_eq!(store.to_string(), "018bcfe56800ff6c9951d0a491fe2e1d");
    let other = ScopeId::mint(at(1), 2).unwrap();
    let later = budget(scope, ONSET + 1, 1).unwrap();
    assert_ne!(budget(other, ONSET, 1).unwrap(), first, "the scope alone");
    assert_eq!(
        later.to_bytes()[6..],
        first.to_bytes()[6..],
        "the onset keeps the draw"
    );
    assert_ne!(later, first, "the onset alone");
    assert!(budget(scope, (1 << 48) - 1, 1).is_some());
    assert_eq!(
        budget(scope, 1 << 48, 1),
        None,
        "an onset past the id range"
    );
    let pause = Alert::Pause {
        scope,
        onset: at(ONSET),
        expected: 1,
    };
    assert_ne!(pause.id().unwrap(), first, "the kind alone");
}
