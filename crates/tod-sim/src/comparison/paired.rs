//! `Paired::new` counts subsets of `differences` by sum: `low` counts nonpositive sums, and `high` counts nonnegative sums.
//! See `docs/decisions/697-the-comparison-prints-one-table-and-reads-it-behind-a-gate.md` for the decision on the
//! paired counts.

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

    pub(super) fn unless(self, is_kept: bool) -> Self {
        match is_kept {
            true => Self::Word("kept-back"),
            false => self,
        }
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

pub fn is_rare(count: u64, units: usize) -> bool {
    40 * u128::from(count) <= 1 << units.min(127)
}

fn low_end(differences: &[i64]) -> Option<i64> {
    let n = differences.len();
    let least = differences.iter().min().filter(|_| n >= LEAST_UNITS);
    let (mut least, mut most) = (*least?, *differences.iter().max()?);
    while least < most {
        let middle = (least + most).div_euclid(2);
        match is_rare(low(differences, middle), n) {
            true => least = middle + 1,
            false => most = middle,
        }
    }
    Some(least)
}

impl Paired {
    pub fn new(differences: &[i32]) -> Result<Self, Refusal> {
        let n = differences.len();
        rule(n <= MOST_UNITS, "units", n)?;
        let differences: &Vec<i64> = &differences.iter().map(|one| i64::from(*one)).collect();
        let negated: Vec<i64> = differences.iter().map(|one| -one).collect();
        let hi = low_end(&negated).map(|shift| -shift);
        Ok(Self {
            n,
            k: differences.iter().filter(|one| **one != 0).count(),
            sum: differences.iter().sum(),
            low: low(differences, 0),
            high: low(&negated, 0),
            lo: Cell::or(low_end(differences), "none"),
            hi: Cell::or(hi, "none"),
        })
    }
}

pub fn ratio_holds(ratio_per_mille: u16, [agent, rule]: [i64; 2]) -> bool {
    rule > 0 && 1_000 * i128::from(agent) <= i128::from(ratio_per_mille) * i128::from(rule)
}
