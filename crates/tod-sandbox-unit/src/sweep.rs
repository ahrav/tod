use std::fs;

use tod_core::port_error::PortError;
use tod_core::ports::intake::Arrival;
use tod_core::records::{CorrelationId, DeliveryKey, EventKind, Timestamp};

use crate::UnitDirectory;
use crate::store::{RESULT, SENT, names, refused, unavailable};

const NOT_STARTED: &[u8] = b"not started: no command";
const TOOL_RESULT: &str = "tool-result";

impl UnitDirectory {
    /// Each successful `sweep` returns an arrival for each job that [`sent`](Self::sent) has yet to mark.
    pub fn sweep(&self, now: Timestamp) -> Result<Vec<Arrival>, PortError> {
        for live in self.store.live()? {
            if live.until <= now {
                self.store.end(live.number)?;
            }
        }
        let mut arrivals = Vec::new();
        for job in self.store.jobs()? {
            let dir = self.store.job(job);
            if names::<String>(&dir)?.contains(SENT) {
                continue;
            }
            self.store.put_result(job, NOT_STARTED)?;
            let line =
                fs::read(dir.join(RESULT)).map_err(|error| unavailable("read a result", &error))?;
            arrivals.push(arrival(job, line));
        }
        Ok(arrivals)
    }

    pub fn sent(&self, job: CorrelationId) -> Result<(), PortError> {
        if !self.store.jobs()?.contains(&job)
            || !names::<String>(&self.store.job(job))?.contains(RESULT)
        {
            return Err(refused("the job has no result"));
        }
        self.store.mark_sent(job)
    }
}

fn arrival(job: CorrelationId, line: Vec<u8>) -> Arrival {
    let key = DeliveryKey::new(&job.to_string()).expect("32 hexadecimal digits make a valid key");
    let kind = EventKind::new(TOOL_RESULT).expect("a valid label");
    Arrival::new(key, kind, Vec::new(), line).with_correlation_id(job)
}
