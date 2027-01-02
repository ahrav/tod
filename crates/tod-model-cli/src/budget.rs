use std::sync::{Arc, Mutex, PoisonError};

use tod_core::ports::clock::Clock;
use tod_core::ports::model_access::{ModelError, ModelFault};

use crate::{Values, unsent};

struct Start {
    region: String,
    at: u64,
    units: u64,
}

pub(crate) struct Budget {
    clock: Arc<dyn Clock>,
    starts: Mutex<Vec<Start>>,
}

impl Budget {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            starts: Mutex::default(),
        }
    }

    /// Returns the moment of the look where no region has room for `units`.
    pub(crate) fn room(&self, values: &Values, units: u64) -> Result<Option<u64>, ModelError> {
        let starts = &mut self.starts.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.clock.now().as_millis();
        match Self::look(starts, values, units, now) {
            Err(error) if error.fault() == ModelFault::Overloaded => Ok(Some(now)),
            looked => looked.map(|_| None),
        }
    }

    pub(crate) fn admit<'a>(&self, values: &'a Values, units: u64) -> Result<&'a str, ModelError> {
        let mut starts = self.starts.lock().unwrap_or_else(PoisonError::into_inner);
        let at = self.clock.now().as_millis();
        let region = Self::look(&mut starts, values, units, at)?;
        starts.push(Start {
            region: region.to_owned(),
            at,
            units,
        });
        Ok(region)
    }

    fn look<'a>(
        starts: &mut Vec<Start>,
        values: &'a Values,
        units: u64,
        now: u64,
    ) -> Result<&'a str, ModelError> {
        starts.retain(|start| now.saturating_sub(start.at) < values.window_ms.get());
        let held = |region: &str| -> u64 {
            let held = starts.iter().filter(|start| start.region == region);
            held.map(|start| start.units).sum()
        };
        let region = values
            .regions
            .iter()
            .min_by_key(|region| held(region))
            .ok_or_else(|| unsent("no region is given"))?;
        if units > values.budget {
            return Err(unsent("the call is above a region's whole budget"));
        }
        if units > values.budget.saturating_sub(held(region)) {
            let detail = "no region has room for the call";
            return Err(ModelError::new(ModelFault::Overloaded, detail));
        }
        Ok(region)
    }
}

#[cfg(test)]
#[path = "../tests/support/budget_doubles.rs"]
mod doubles;

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;
    use std::sync::Arc;

    use super::Budget;
    use super::doubles::Probe;
    use crate::Values;

    #[test]
    fn the_clock_is_read_under_the_budgets_lock() {
        let budget = Arc::new_cyclic(|budget| Budget::new(Arc::new(Probe(budget.clone()))));
        let values = Values {
            price_in: NonZeroU64::MIN,
            price_out: NonZeroU64::MIN,
            framing: 0,
            regions: vec!["region-a".to_owned()],
            budget: 1,
            window_ms: NonZeroU64::MIN,
        };
        assert_eq!(budget.admit(&values, 1), Ok("region-a"));
        let starts = budget.starts.lock().expect("the lock is free again");
        assert_eq!(starts.iter().map(|start| start.at).collect::<Vec<_>>(), [7]);
    }
}
