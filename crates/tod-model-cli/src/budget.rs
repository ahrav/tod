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
        starts.retain(|start| start.at.saturating_add(values.window.get()) > now);
        let room = |region: &str| {
            let held = starts.iter().filter(|start| start.region == region);
            let held = held.map(|start| start.units).sum();
            values.budget.saturating_sub(held)
        };
        let last_to_first = values.regions.iter().rev();
        let region = last_to_first
            .max_by_key(|region| room(region))
            .ok_or_else(|| unsent("no region is given"))?;
        if units > values.budget {
            return Err(unsent("the call is above a region's whole budget"));
        }
        if units > room(region) {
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
