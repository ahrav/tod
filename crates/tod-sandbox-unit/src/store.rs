use std::collections::BTreeSet;
use std::fmt::Display;
use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::{Instance, LiveInstance};
use tod_core::records::{CorrelationId, TaskId, Timestamp};

use crate::UnitDirectory;

const INSTANCES: &str = "instances";
const JOBS: &str = "jobs";
const SCRATCH: &str = "scratch";
const RECORD: &str = "record";
pub(crate) const ENDED: &str = "ended";
const JOB: &str = "job";
pub(crate) const LOG: &str = "log";
pub(crate) const RESULT: &str = "result";
pub(crate) const SENT: &str = "sent";

pub(crate) fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

pub(crate) fn unavailable(step: impl Display, error: &io::Error) -> PortError {
    PortError::new(PortErrorKind::Unavailable, &format!("{step}: {error}"))
}

fn out_of_form() -> io::Error {
    io::Error::new(ErrorKind::InvalidData, "out of its form")
}

/// `names` returns `Unavailable` when `dir` is missing, so callers can infer a name's absence only from a
/// successful listing.
fn names<T: FromStr + Display + Ord>(dir: &Path) -> Result<BTreeSet<T>, PortError> {
    let name = |entry: io::Result<fs::DirEntry>| {
        let text = entry?.file_name();
        let name = text.to_str().and_then(|text| {
            let name = text.parse::<T>().ok()?;
            (name.to_string() == text).then_some(name)
        });
        name.ok_or_else(out_of_form)
    };
    fs::read_dir(dir)
        .and_then(|entries| entries.map(name).collect())
        .map_err(|error| {
            let listed = dir.file_name().unwrap_or_default().display();
            unavailable(format_args!("list {listed}"), &error)
        })
}

pub(crate) fn has(dir: &Path, name: &str) -> Result<bool, PortError> {
    Ok(names::<String>(dir)?.contains(name))
}

pub(crate) fn mark(dir: &Path, name: &str) -> Result<(), PortError> {
    fs::write(dir.join(name), b"").map_err(|error| unavailable("write a mark", &error))
}

fn record_text(owner: TaskId, until: Timestamp) -> String {
    format!("{owner} {}\n", until.as_millis())
}

fn parse_record(text: &str) -> Option<(TaskId, Timestamp)> {
    let (owner, until) = text.trim_end().split_once(' ')?;
    let owner = owner.parse().ok()?;
    let until = Timestamp::from_millis(until.parse().ok()?);
    (record_text(owner, until) == text).then_some((owner, until))
}

impl UnitDirectory {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PortError> {
        let root = root.into();
        for name in [INSTANCES, JOBS, SCRATCH] {
            match DirBuilder::new().mode(0o700).create(root.join(name)) {
                Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                    return Err(unavailable("open the directory", &error));
                }
                _ => {}
            }
        }
        Ok(Self { root })
    }

    pub(crate) fn instance(&self, number: u64) -> PathBuf {
        self.root.join(INSTANCES).join(number.to_string())
    }

    pub(crate) fn job(&self, id: CorrelationId) -> PathBuf {
        self.root.join(JOBS).join(id.to_string())
    }

    fn instances(&self) -> Result<BTreeSet<u64>, PortError> {
        names(&self.root.join(INSTANCES))
    }

    pub(crate) fn jobs(&self) -> Result<BTreeSet<CorrelationId>, PortError> {
        names(&self.root.join(JOBS))
    }

    fn is_live(&self, number: u64) -> Result<bool, PortError> {
        Ok(!has(&self.instance(number), ENDED)?)
    }

    pub(crate) fn live_number(&self, instance: Instance) -> Result<Option<u64>, PortError> {
        let mut issued = self.instances()?.into_iter();
        match issued.find(|&number| Instance::new(number) == instance) {
            Some(number) if self.is_live(number)? => Ok(Some(number)),
            _ => Ok(None),
        }
    }

    pub(crate) fn live(&self) -> Result<Vec<(TaskId, LiveInstance)>, PortError> {
        let mut live = Vec::new();
        for number in self.instances()? {
            if self.is_live(number)? {
                let (owner, until) = fs::read_to_string(self.instance(number).join(RECORD))
                    .and_then(|text| parse_record(&text).ok_or_else(out_of_form))
                    .map_err(|error| {
                        unavailable(format_args!("read the record of instance {number}"), &error)
                    })?;
                let instance = Instance::new(number);
                live.push((owner, LiveInstance { instance, until }));
            }
        }
        Ok(live)
    }

    pub(crate) fn holds(&self, id: CorrelationId) -> Result<bool, PortError> {
        if !self.jobs()?.contains(&id) {
            return Ok(false);
        }
        let mut number = [0; size_of::<u64>()];
        File::open(self.job(id).join(JOB))
            .and_then(|mut job| job.read_exact(&mut number))
            .map_err(|error| unavailable("read a job's instance", &error))?;
        self.is_live(u64::from_be_bytes(number))
    }

    pub(crate) fn put_instance(&self, owner: TaskId, until: Timestamp) -> Result<u64, PortError> {
        let record = record_text(owner, until);
        let last = self.instances()?.last().copied().unwrap_or(0);
        for number in last.saturating_add(1)..=u64::MAX {
            let target = self.instance(number);
            if self.put(RECORD, record.as_bytes(), |made| fs::rename(made, target))? {
                return Ok(number);
            }
        }
        Err(refused("every instance number is used"))
    }

    pub(crate) fn put_job(
        &self,
        id: CorrelationId,
        number: u64,
        command: &[u8],
    ) -> Result<bool, PortError> {
        let job = [&number.to_be_bytes(), command].concat();
        self.put(JOB, &job, |made| fs::rename(made, self.job(id)))
    }

    pub(crate) fn put_result(&self, id: CorrelationId, line: &[u8]) -> Result<(), PortError> {
        self.put(RESULT, line, |made| {
            fs::hard_link(made.join(RESULT), self.job(id).join(RESULT))?;
            let _inert = fs::remove_dir_all(made);
            Ok(())
        })
        .map(drop)
    }

    /// `fs::rename` replaces an empty target directory and fails over one that holds a file, so `made` holds
    /// `file` before `place` runs. After a successful `rename` another process can create a directory named
    /// `made`, so `put` removes `made` only when a step fails.
    fn put(
        &self,
        file: &str,
        bytes: &[u8],
        place: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<bool, PortError> {
        let landed = self.scratch().and_then(|made| {
            fs::write(made.join(file), bytes)
                .and_then(|()| place(&made))
                .inspect_err(|_| {
                    let _inert = fs::remove_dir_all(&made);
                })
        });
        match landed {
            Ok(()) => Ok(true),
            Err(error) => match error.kind() {
                ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty => Ok(false),
                _ => Err(unavailable("put a name in place", &error)),
            },
        }
    }

    /// A killed process leaves its `scratch` directories, and a later process can take the same process id, so
    /// `AlreadyExists` moves `COUNT` to the next name.
    fn scratch(&self) -> io::Result<PathBuf> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        loop {
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("{}-{count}", process::id());
            let made = self.root.join(SCRATCH).join(name);
            match fs::create_dir(&made) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                answer => return answer.map(|()| made),
            }
        }
    }
}
