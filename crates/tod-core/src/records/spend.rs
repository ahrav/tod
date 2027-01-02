//! Each `Spend` row accounts for one scope's spend: what settled requests cost and what requests in flight hold.
//!
//! `admit` returns `OverCap` if the total exceeds the range of `Cost`; `settle` returns `Overflow` if
//! `settled + charge` exceeds that range.

use super::{CompartmentId, CorrelationId, Cost, RunId, SchemaVersion, ScopeId, Timestamp};
use crate::ports::record_store::RecordKind;

#[derive(serde::Serialize, serde::Deserialize)]
/// A `Hold` reserves `amount` against the cap while the request is in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    pub correlation: CorrelationId,
    pub amount: Cost,
    pub reserved_at: Timestamp,
    /// `Kernel::provider_call` records `(run, position)` in the hold; `position` identifies the call within `run`.
    pub call: Option<(RunId, u64)>,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The spend of one scope: `settled`, the sum of the charges of settled requests, and `holds`, the reservations
/// of requests in flight in the order their reservations committed. The record's key is `scope`. A hold counts
/// against the cap until a settle removes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spend {
    pub settled: Cost,
    pub holds: Vec<Hold>,
    pub scope: ScopeId,
    pub compartment: CompartmentId,
    pub created_at: Timestamp,
    pub schema_version: SchemaVersion,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit {
    Held,
    Admitted(Spend),
    OverCap,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settle {
    NoHold,
    Overflow,
    Settled(Spend),
}

impl Cost {
    #[must_use]
    pub const fn checked_add(self, other: Self) -> Option<Self> {
        match self.billionths().checked_add(other.billionths()) {
            Some(sum) => Some(Self::from_billionths(sum)),
            None => None,
        }
    }
}

impl Hold {
    #[must_use]
    pub const fn new(correlation: CorrelationId, amount: Cost, reserved_at: Timestamp) -> Self {
        Self {
            correlation,
            amount,
            reserved_at,
            call: None,
        }
    }
}

impl Spend {
    #[must_use]
    pub fn new(scope: ScopeId, compartment: CompartmentId, created_at: Timestamp) -> Self {
        Self {
            settled: Cost::from_billionths(0),
            holds: Vec::new(),
            scope,
            compartment,
            created_at,
            schema_version: RecordKind::Spend.level(),
        }
    }

    #[must_use]
    pub fn sum(&self) -> Option<Cost> {
        self.holds
            .iter()
            .try_fold(self.settled, |sum, hold| sum.checked_add(hold.amount))
    }

    /// `admit` returns `Held` for a matching `correlation` before checking `cap`, so the holds' correlation ids
    /// stay distinct. `admit` appends the hold if the resulting total is at most `cap`.
    #[must_use]
    pub fn admit(&self, cap: Cost, hold: Hold) -> Admit {
        if self
            .holds
            .iter()
            .any(|held| held.correlation == hold.correlation)
        {
            return Admit::Held;
        }
        match self.sum().and_then(|sum| sum.checked_add(hold.amount)) {
            Some(total) if total <= cap => {
                let mut grown = self.clone();
                grown.holds.push(hold);
                Admit::Admitted(grown)
            }
            _ => Admit::OverCap,
        }
    }

    /// On success, `settle` removes the matching hold and adds `charge` to `settled`, regardless of the reserved
    /// `amount`.
    #[must_use]
    pub fn settle(&self, correlation: CorrelationId, charge: Cost) -> Settle {
        let Some(at) = self
            .holds
            .iter()
            .position(|held| held.correlation == correlation)
        else {
            return Settle::NoHold;
        };
        let Some(settled) = self.settled.checked_add(charge) else {
            return Settle::Overflow;
        };
        let mut next = self.clone();
        next.holds.remove(at);
        next.settled = settled;
        Settle::Settled(next)
    }
}

#[cfg(test)]
mod tests;
