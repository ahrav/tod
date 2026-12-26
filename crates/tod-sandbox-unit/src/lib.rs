//! [`UnitDirectory`] layout:
//!
//! ```text
//! instances/<n>/record   the owner's 32 hex digits, a space, `until` in decimal milliseconds and a line end
//! instances/<n>/ended    an empty file: the instance was released or passed its limit
//! jobs/<id>/job          the instance's number in 8 bytes, most significant first, then the command's bytes
//! jobs/<id>/log          the job's output; `log` reads an absent file as empty
//! jobs/<id>/result       one ASCII line with no line end
//! jobs/<id>/sent         an empty file: the caller stored the result's arrival
//! scratch/<pid>-<count>  a directory whose content `rename` or `hard_link` puts in place
//! ```

#![forbid(unsafe_code)]

mod store;
mod sweep;

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;

use tod_core::port_error::PortError;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::sandbox::{
    COMMAND_V1, JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox, Submitted,
};
use tod_core::records::{CorrelationId, TaskId, Timestamp};

use store::{LOG, Store, names, refused, unavailable};

#[derive(Debug)]
pub struct UnitDirectory {
    store: Store,
}

impl UnitDirectory {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PortError> {
        let store = Store::open(root.into())?;
        Ok(Self { store })
    }
}

impl Compute for UnitDirectory {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        self.store.put_instance(owner, until).map(Instance::new)
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        let live = self.store.live()?.into_iter();
        Ok(live
            .filter(|live| live.owner == owner)
            .map(|live| LiveInstance {
                instance: Instance::new(live.number),
                until: live.until,
            })
            .collect())
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        match self.store.number(instance)? {
            Some(number) => self.store.end(number),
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
        if self.store.jobs()?.contains(&correlation) {
            return Ok(Submitted::Duplicate);
        }
        let number = self
            .store
            .live_number(sandbox)?
            .ok_or_else(|| refused("the instance is not live"))?;
        if command.first() != Some(&COMMAND_V1) {
            return Err(refused("the command is not of version 1"));
        }
        let landed = self.store.put_job(correlation, number, command)?;
        Ok(if landed {
            Submitted::New
        } else {
            Submitted::Duplicate
        })
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        if !self.store.holds(job)? {
            return Err(refused("the sandbox holds no such job"));
        }
        let dir = self.store.job(job);
        let read = || -> io::Result<Option<Vec<u8>>> {
            let mut log = File::open(dir.join(LOG))?;
            if from > log.metadata()?.len() {
                return Ok(None);
            }
            log.seek(SeekFrom::Start(from))?;
            let mut bytes = Vec::new();
            log.take(u64::try_from(max).unwrap_or(u64::MAX))
                .read_to_end(&mut bytes)?;
            Ok(Some(bytes))
        };
        let bytes = if names::<String>(&dir)?.contains(LOG) {
            read().map_err(|error| unavailable("read a log", &error))?
        } else {
            (from == 0).then(Vec::new)
        };
        let bytes = bytes.ok_or_else(|| refused("the offset is past the log's end"))?;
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
            ResourceHandle::Job(id) => self.store.holds(id),
            ResourceHandle::Workspace(instance) | ResourceHandle::Cache(instance) => {
                self.store.live_number(instance).map(|live| live.is_some())
            }
        };
        live.map_or(Presence::Unknown, |live| {
            if live { Presence::Live } else { Presence::Gone }
        })
    }
}
