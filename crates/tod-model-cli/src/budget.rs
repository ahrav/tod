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

    pub(crate) fn admit<'a>(&self, values: &'a Values, units: u64) -> Result<&'a str, ModelError> {
        let mut starts = self.starts.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.clock.now().as_millis();
        starts.retain(|start| now.saturating_sub(start.at) < values.window.get());
        let held = |region: &str| -> u64 {
            let held = starts.iter().filter(|start| start.region == region);
            held.map(|start| start.units).sum()
        };
        let region = values
            .regions
            .iter()
            .min_by_key(|region| held(region))
            .ok_or_else(|| unsent("no region is given"))?;
        if region.contains("://") {
            return Err(unsent("the region has the form of an address"));
        }
        if units > values.budget {
            return Err(unsent("the call is above a region's whole budget"));
        }
        if units > values.budget.saturating_sub(held(region)) {
            let detail = "no region has room for the call";
            return Err(ModelError::new(ModelFault::Overloaded, detail));
        }
        starts.push(Start {
            region: region.clone(),
            at: now,
            units,
        });
        Ok(region)
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;
    use std::sync::{Arc, TryLockError, Weak};

    use tod_core::ports::clock::Clock;
    use tod_core::records::Timestamp;

    use super::Budget;
    use crate::Values;

    struct Probe(Weak<Budget>);

    impl Clock for Probe {
        fn now(&self) -> Timestamp {
            let budget = self.0.upgrade().expect("the budget stands");
            let held = matches!(budget.starts.try_lock(), Err(TryLockError::WouldBlock));
            assert!(held, "the clock is read under the budget's lock");
            Timestamp::from_millis(7)
        }
    }

    #[test]
    fn the_clock_is_read_under_the_budgets_lock() {
        let budget = Arc::new_cyclic(|budget| Budget::new(Arc::new(Probe(budget.clone()))));
        let values = Values {
            price_in: NonZeroU64::MIN,
            price_out: NonZeroU64::MIN,
            framing: 0,
            regions: vec!["region-a".to_owned()],
            budget: 1,
            window: NonZeroU64::MIN,
        };
        assert_eq!(budget.admit(&values, 1), Ok("region-a"));
        let starts = budget.starts.lock().expect("the lock is free again");
        assert_eq!(starts.iter().map(|start| start.at).collect::<Vec<_>>(), [7]);
    }
}
