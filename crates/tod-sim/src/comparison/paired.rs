//! `Paired::new` counts the subsets of the units' differences whose sum is at or below 0, and at or above 0.

use std::collections::BTreeMap;

use serde::Serialize;

use super::set::{Refusal, rule};

const MOST_UNITS: usize = 40;
pub(super) const LEAST_UNITS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Cell<T> {
    Held(T),
    Word(&'static str),
}

impl<T> Cell<T> {
    pub(super) fn or(held: Option<T>, word: &'static str) -> Self {
        held.map_or(Self::Word(word), Self::Held)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Paired {
    pub n: usize,
    pub k: usize,
    pub sum: i64,
    pub low: u64,
    pub high: u64,
    pub lo: Cell<i64>,
    pub hi: Cell<i64>,
}

fn low(differences: &[i64], shift: i64) -> u64 {
    let mut sums = BTreeMap::from([(0, 1)]);
    for difference in differences {
        for (sum, count) in sums.clone() {
            *sums.entry(sum + difference - shift).or_default() += count;
        }
    }
    sums.range(..=0).map(|(_, count)| count).sum()
}

#[must_use]
pub fn is_rare(count: u64, units: usize) -> bool {
    40 * u128::from(count) <= 1 << units
}

fn least_common_shift(differences: &[i64]) -> Option<i64> {
    let n = differences.len();
    let shifts = *differences.iter().min()?..=*differences.iter().max()?;
    let shifts: Vec<i64> = shifts.collect();
    let rare = shifts.partition_point(|shift| is_rare(low(differences, *shift), n));
    (n >= LEAST_UNITS).then(|| shifts[rare])
}

impl Paired {
    pub fn new(differences: &[i64]) -> Result<Self, Refusal> {
        let n = differences.len();
        rule(n <= MOST_UNITS, "units", n)?;
        let negated: Vec<i64> = differences.iter().map(|one| -one).collect();
        let hi = least_common_shift(&negated).map(|shift| -shift);
        Ok(Self {
            n,
            k: differences.iter().filter(|one| **one != 0).count(),
            sum: differences.iter().sum(),
            low: low(differences, 0),
            high: low(&negated, 0),
            lo: Cell::or(least_common_shift(differences), "none"),
            hi: Cell::or(hi, "none"),
        })
    }
}

#[must_use]
pub fn ratio_holds(ratio_per_mille: u16, [agent, rule]: [i64; 2]) -> bool {
    rule > 0 && 1_000 * i128::from(agent) <= i128::from(ratio_per_mille) * i128::from(rule)
}
