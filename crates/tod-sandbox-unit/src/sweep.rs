use tod_core::port_error::PortError;
use tod_core::ports::compute::Compute;
use tod_core::ports::intake::Arrival;
use tod_core::records::{CorrelationId, DeliveryKey, EventKind, Timestamp};

use crate::UnitDirectory;
use crate::store::{RESULT, SENT, has, line, mark, refused, unavailable};

const NOT_STARTED: &[u8] = b"not started: no command";
const TOOL_RESULT: &str = "tool-result";

impl UnitDirectory {
    /// Each successful `sweep` returns an arrival for each job that [`sent`](Self::sent) has yet to mark.
    pub fn sweep(&self, now: Timestamp) -> Result<Vec<Arrival>, PortError> {
        for (_, live) in self.live()? {
            if live.until <= now {
                self.release(live.instance)?;
            }
        }
        let mut arrivals = Vec::new();
        for job in self.jobs()? {
            let dir = self.job(job);
            if has(&dir, SENT)? {
                continue;
            }
            self.put_result(job, NOT_STARTED)?;
            let result = line(&dir.join(RESULT)).map_err(|error| {
                unavailable(format_args!("read the result of job {job}"), &error)
            })?;
            arrivals.push(arrival(job, result));
        }
        Ok(arrivals)
    }

    pub fn sent(&self, job: CorrelationId) -> Result<(), PortError> {
        let dir = self.job(job);
        if !self.jobs()?.contains(&job) || !has(&dir, RESULT)? {
            return Err(refused("the job has no result"));
        }
        mark(&dir, SENT)
    }
}

fn arrival(job: CorrelationId, line: Vec<u8>) -> Arrival {
    let key = DeliveryKey::new(&job.to_string()).expect("32 hexadecimal digits make a valid key");
    let kind = EventKind::new(TOOL_RESULT).expect("a valid label");
    Arrival::new(key, kind, Vec::new(), line).with_correlation_id(job)
}
