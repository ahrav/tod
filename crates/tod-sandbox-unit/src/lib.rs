//! [`UnitDirectory`] layout:
//!
//! ```text
//! instances/<n>/record   the owner's 32 hex digits, a space, `until` in decimal milliseconds and a line end
//! instances/<n>/ended    an empty file: the instance was released or passed its limit
//! jobs/<id>/job          the instance's number in 8 bytes, most significant first, then the command's bytes
//! jobs/<id>/log          the job's output; `log` reads an absent file as empty
//! jobs/<id>/result       one ASCII line with no line end
//! jobs/<id>/sent         an empty file: the caller stored the result's arrival
//! scratch/<pid>-<count>  a directory that `rename` puts in place, or whose `result` `hard_link` puts in place
//! ```

#![forbid(unsafe_code)]

mod store;
mod sweep;
pub mod unit;

use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;

use tod_core::port_error::PortError;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::sandbox::{
    COMMAND_V1, JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
};
use tod_core::records::{CorrelationId, TaskId, Timestamp};

use store::{ENDED, LOG, has, mark, refused, regular, unavailable};

#[derive(Debug)]
pub struct UnitDirectory {
    root: PathBuf,
}

impl Compute for UnitDirectory {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        self.put_instance(owner, until).map(Instance::new)
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        let mut live = self.live()?;
        live.retain(|&(_, holder, _)| holder == owner);
        let held = live.into_iter().map(|(number, _, until)| LiveInstance {
            instance: Instance::new(number),
            until,
        });
        Ok(held.collect())
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        match self.live_number(instance)? {
            Some(number) => mark(&self.instance(number), ENDED),
            None => Ok(()),
        }
    }
}

impl Sandbox for UnitDirectory {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        // An id accepted before `sandbox` ended stands in `jobs` once `live_number` reads the end.
        let live = self.live_number(sandbox)?;
        if self.jobs()?.contains(&correlation) {
            return Ok(Submitted::Duplicate);
        }
        let number = live.ok_or_else(|| refused("the instance is not live"))?;
        if command.first() != Some(&COMMAND_V1) {
            return Err(refused("the command is not of version 1"));
        }
        let landed = self.put_job(correlation, number, command)?;
        Ok(if landed {
            Submitted::New
        } else {
            Submitted::Duplicate
        })
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        if !self.holds(job)? {
            return Err(refused("the sandbox holds no such job"));
        }
        let dir = self.job(job);
        let read = || -> io::Result<(u64, Vec<u8>)> {
            let mut log = regular(&dir.join(LOG))?;
            let end = log.metadata()?.len();
            let mut bytes = Vec::new();
            if from < end {
                log.seek(SeekFrom::Start(from))?;
                log.take(u64::try_from(max).unwrap_or(u64::MAX))
                    .read_to_end(&mut bytes)?;
            }
            Ok((end, bytes))
        };
        let (end, bytes) = if has(&dir, LOG)? {
            read()
                .map_err(|error| unavailable(format_args!("read the log of job {job}"), &error))?
        } else {
            (0, Vec::new())
        };
        if from > end {
            return Err(refused("the offset is past the log's end"));
        }
        let next = from + u64::try_from(bytes.len()).expect("a log's length fits in u64");
        Ok(JobLog { bytes, next })
    }

    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    fn recovery(&self, kind: ResourceKind) -> Recovery {
        match kind {
            ResourceKind::Job => Recovery::Reattach,
            ResourceKind::Workspace => Recovery::Rebuild,
            ResourceKind::Cache => Recovery::Recompute,
        }
    }

    #[deny(
        clippy::wildcard_enum_match_arm,
        clippy::match_wildcard_for_single_variants
    )]
    fn probe(&self, handle: ResourceHandle) -> Presence {
        let live = match handle {
            ResourceHandle::Job(id) => self.holds(id),
            ResourceHandle::Workspace(instance) | ResourceHandle::Cache(instance) => {
                self.live_number(instance).map(|number| number.is_some())
            }
        };
        match live {
            Ok(true) => Presence::Live,
            Ok(false) => Presence::Gone,
            Err(_) => Presence::Unknown,
        }
    }
}
