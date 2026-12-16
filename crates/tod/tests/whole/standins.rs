//! The `ModelAccess`, `Compute` and `Sandbox` stand-ins store provider state in files under the root, so a
//! restarted host can recover that state after a crash.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest,
};
use tod_core::ports::runner::Submitted;
use tod_core::ports::sandbox::{
    COMMAND_V1, JobLog, Presence, Recovery, ResourceHandle, ResourceKind, Sandbox,
};
use tod_core::records::{CorrelationId, Cost, ModelVersion, TaskId, Timestamp};

use crate::{FAULT, INSTANCES, JOBS, LOSE_SUBMIT, MODEL_LOG};

fn unavailable(error: &std::io::Error) -> PortError {
    PortError::new(PortErrorKind::Unavailable, &error.to_string())
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort_unstable();
    names
}

/// Each answered call is one line `call <correlation> <cost in billionths>` of the root's model log.
pub struct ModelStandIn {
    inner: InMemoryModelAccess,
    log: PathBuf,
}

impl ModelStandIn {
    /// With `TOD_WHOLE_FAULT` set to `server` or `throttled`, the first call of this value faults with that
    /// class.
    pub fn new(root: &Path) -> Self {
        let inner = InMemoryModelAccess::new(7);
        let fault = match std::env::var(FAULT).as_deref() {
            Ok("server") => Some(ModelFault::Server),
            Ok("throttled") => Some(ModelFault::Throttled),
            _ => None,
        };
        if let Some(fault) = fault {
            inner.fail_next(ModelError::new(fault, "scripted"));
        }
        Self {
            inner,
            log: root.join(MODEL_LOG),
        }
    }
}

impl ModelAccess for ModelStandIn {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
        self.inner.submit(correlation, request)
    }

    fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
        self.inner.quote(model, prompt_len, max_output)
    }

    fn call(
        &self,
        correlation: CorrelationId,
        request: &ModelRequest<'_>,
    ) -> Result<ModelAnswer, ModelError> {
        let answer = self.inner.call(correlation, request)?;
        let line = format!("call {correlation} {}\n", answer.cost.billionths());
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .expect("the model log opens");
        log.write_all(line.as_bytes())
            .expect("the model log takes a line");
        Ok(answer)
    }
}

/// `billed` returns `(answered call count, total cost in billionths)` for `root`.
pub fn billed(root: &Path) -> (usize, u64) {
    let text = fs::read_to_string(root.join(MODEL_LOG)).unwrap_or_default();
    let costs = text
        .lines()
        .filter_map(|line| line.rsplit(' ').next()?.parse::<u64>().ok());
    costs.fold((0, 0), |(count, sum), cost| (count + 1, sum + cost))
}

fn backend_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// One instance is the directory `instances/<handle>` with one file `<owner>.<until>`; a file `released`
/// beside it ends the instance. The backend's clock is the system clock.
pub struct FileCompute {
    dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub handle: u64,
    pub owner: String,
    pub until: u64,
    pub live: bool,
}

impl FileCompute {
    pub fn new(root: &Path) -> Self {
        Self {
            dir: root.join(INSTANCES),
        }
    }

    /// `started` lists every instance the backend started, in handle order.
    pub fn started(&self) -> Vec<Started> {
        let now = backend_now();
        let mut started = Vec::new();
        for name in names(&self.dir) {
            let Ok(handle) = name.parse::<u64>() else {
                continue;
            };
            let inner = names(&self.dir.join(&name));
            let released = inner.iter().any(|file| file == "released");
            let Some((owner, until)) = inner.iter().find_map(|file| {
                let (owner, until) = file.split_once('.')?;
                Some((owner.to_owned(), until.parse::<u64>().ok()?))
            }) else {
                continue;
            };
            started.push(Started {
                handle,
                owner,
                until,
                live: !released && now < until,
            });
        }
        started.sort_by_key(|instance| instance.handle);
        started
    }

    fn live(&self, instance: Instance) -> bool {
        self.started()
            .iter()
            .any(|started| started.live && Instance::new(started.handle) == instance)
    }
}

impl Compute for FileCompute {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        fs::create_dir_all(&self.dir).map_err(|error| unavailable(&error))?;
        let mut handle = names(&self.dir)
            .iter()
            .filter_map(|name| name.parse::<u64>().ok())
            .max()
            .unwrap_or(0);
        loop {
            handle += 1;
            let dir = self.dir.join(handle.to_string());
            match fs::create_dir(&dir) {
                Ok(()) => {
                    let file = dir.join(format!("{owner}.{}", until.as_millis()));
                    fs::write(file, b"").map_err(|error| unavailable(&error))?;
                    return Ok(Instance::new(handle));
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(unavailable(&error)),
            }
        }
    }

    fn held(&self, owner: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        let owner = owner.to_string();
        Ok(self
            .started()
            .into_iter()
            .filter(|started| started.live && started.owner == owner)
            .map(|started| LiveInstance {
                instance: Instance::new(started.handle),
                until: Timestamp::from_millis(started.until),
            })
            .collect())
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        for started in self.started() {
            if Instance::new(started.handle) == instance {
                let file = self.dir.join(started.handle.to_string()).join("released");
                fs::write(file, b"").map_err(|error| unavailable(&error))?;
            }
        }
        Ok(())
    }
}

/// One accepted job is the directory `jobs/<correlation>` with one file named by its instance's handle.
pub struct FileSandbox {
    dir: PathBuf,
    compute: FileCompute,
    /// True until the first submit, where `TOD_WHOLE_LOSE_SUBMIT` is set: that submit accepts nothing and
    /// answers `OutcomeUnknown`.
    loses: AtomicBool,
}

impl FileSandbox {
    pub fn new(root: &Path) -> Self {
        Self {
            dir: root.join(JOBS),
            compute: FileCompute::new(root),
            loses: AtomicBool::new(std::env::var_os(LOSE_SUBMIT).is_some()),
        }
    }

    /// `accepted` lists each accepted job's correlation id with its instance's handle.
    pub fn accepted(&self) -> Vec<(String, Option<u64>)> {
        names(&self.dir)
            .into_iter()
            .map(|job| {
                let inner = names(&self.dir.join(&job));
                let handle = inner.iter().find_map(|file| file.parse::<u64>().ok());
                (job, handle)
            })
            .collect()
    }

    fn held(&self, job: CorrelationId) -> bool {
        let job = job.to_string();
        self.accepted().iter().any(|(accepted, handle)| {
            *accepted == job && handle.is_none_or(|handle| self.compute.live(Instance::new(handle)))
        })
    }

    fn output(job: CorrelationId) -> Vec<u8> {
        format!("the output of job {job}\n").into_bytes()
    }
}

impl Sandbox for FileSandbox {
    fn submit(
        &self,
        sandbox: Instance,
        correlation: CorrelationId,
        command: &[u8],
    ) -> Result<Submitted, PortError> {
        if self.loses.swap(false, Ordering::SeqCst) {
            return Err(PortError::new(
                PortErrorKind::OutcomeUnknown,
                "the answer was lost",
            ));
        }
        let dir = self.dir.join(correlation.to_string());
        if dir.exists() {
            return Ok(Submitted::Duplicate);
        }
        let started = self.compute.started();
        let Some(instance) = started
            .iter()
            .find(|started| started.live && Instance::new(started.handle) == sandbox)
        else {
            return Err(PortError::new(PortErrorKind::Refused, "the instance ended"));
        };
        if command.first() != Some(&COMMAND_V1) {
            return Err(PortError::new(PortErrorKind::Refused, "the command"));
        }
        fs::create_dir_all(&self.dir).map_err(|error| unavailable(&error))?;
        match fs::create_dir(&dir) {
            Ok(()) => {
                let file = dir.join(instance.handle.to_string());
                fs::write(file, b"").map_err(|error| unavailable(&error))?;
                Ok(Submitted::New)
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => Ok(Submitted::Duplicate),
            Err(error) => Err(unavailable(&error)),
        }
    }

    fn log(&self, job: CorrelationId, from: u64, max: usize) -> Result<JobLog, PortError> {
        if !self.held(job) {
            return Err(PortError::new(PortErrorKind::Refused, "no such job"));
        }
        let output = Self::output(job);
        let start = usize::try_from(from).unwrap_or(usize::MAX);
        if start > output.len() {
            return Err(PortError::new(PortErrorKind::Refused, "past the end"));
        }
        let end = start.saturating_add(max).min(output.len());
        Ok(JobLog {
            bytes: output[start..end].to_vec(),
            next: end as u64,
        })
    }

    fn recovery(&self, kind: ResourceKind) -> Recovery {
        match kind {
            ResourceKind::Job => Recovery::Reattach,
            ResourceKind::Workspace => Recovery::Rebuild,
            ResourceKind::Cache => Recovery::Recompute,
        }
    }

    fn probe(&self, handle: ResourceHandle) -> Presence {
        let live = match handle {
            ResourceHandle::Job(job) => self.held(job),
            ResourceHandle::Workspace(instance) | ResourceHandle::Cache(instance) => {
                self.compute.live(instance)
            }
        };
        if live { Presence::Live } else { Presence::Gone }
    }
}
