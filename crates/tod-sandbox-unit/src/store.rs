use std::collections::BTreeSet;
use std::fmt::Display;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::Instance;
use tod_core::records::{CorrelationId, TaskId, Timestamp};

const INSTANCES: &str = "instances";
const JOBS: &str = "jobs";
const SCRATCH: &str = "scratch";
const RECORD: &str = "record";
const ENDED: &str = "ended";
const JOB: &str = "job";
pub(crate) const LOG: &str = "log";
pub(crate) const RESULT: &str = "result";
pub(crate) const SENT: &str = "sent";

pub(crate) fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

pub(crate) fn unavailable(step: &str, error: &io::Error) -> PortError {
    PortError::new(PortErrorKind::Unavailable, &format!("{step}: {error}"))
}

/// `names` returns `Unavailable` when `dir` is missing, so callers can infer a name's absence only from a
/// successful listing.
pub(crate) fn names<T: FromStr + Display + Ord>(dir: &Path) -> Result<BTreeSet<T>, PortError> {
    let name = |entry: io::Result<fs::DirEntry>| {
        let text = entry?.file_name();
        let name = text.to_str().and_then(|text| {
            let name = text.parse::<T>().ok()?;
            (name.to_string() == text).then_some(name)
        });
        name.ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "a name out of its form"))
    };
    fs::read_dir(dir)
        .and_then(|entries| entries.map(name).collect())
        .map_err(|error| unavailable("list a directory", &error))
}

fn mark(dir: &Path, name: &str) -> Result<(), PortError> {
    File::options()
        .append(true)
        .create(true)
        .open(dir.join(name))
        .map(drop)
        .map_err(|error| unavailable("write a mark", &error))
}

fn record_text(owner: TaskId, until: u64) -> String {
    format!("{owner} {until}\n")
}

pub(crate) struct Live {
    pub(crate) number: u64,
    pub(crate) owner: TaskId,
    pub(crate) until: Timestamp,
}

#[derive(Debug)]
pub(crate) struct Store {
    root: PathBuf,
}

impl Store {
    pub(crate) fn open(root: PathBuf) -> Result<Self, PortError> {
        for name in [INSTANCES, JOBS, SCRATCH] {
            match fs::create_dir(root.join(name)) {
                Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                    return Err(unavailable("open the directory", &error));
                }
                _ => {}
            }
        }
        Ok(Self { root })
    }

    fn instance(&self, number: u64) -> PathBuf {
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

    pub(crate) fn number(&self, instance: Instance) -> Result<Option<u64>, PortError> {
        let mut issued = self.instances()?.into_iter();
        Ok(issued.find(|&number| Instance::new(number) == instance))
    }

    fn is_live(&self, number: u64) -> Result<bool, PortError> {
        Ok(!names::<String>(&self.instance(number))?.contains(ENDED))
    }

    pub(crate) fn live_number(&self, instance: Instance) -> Result<Option<u64>, PortError> {
        match self.number(instance)? {
            Some(number) if self.is_live(number)? => Ok(Some(number)),
            _ => Ok(None),
        }
    }

    pub(crate) fn live(&self) -> Result<Vec<Live>, PortError> {
        let mut live = Vec::new();
        for number in self.instances()? {
            if self.is_live(number)? {
                live.push(self.record(number)?);
            }
        }
        Ok(live)
    }

    fn record(&self, number: u64) -> Result<Live, PortError> {
        let text = fs::read_to_string(self.instance(number).join(RECORD))
            .map_err(|error| unavailable("read a record", &error))?;
        let fields = text.trim_end().split_once(' ').and_then(|(owner, until)| {
            let (owner, until) = (owner.parse().ok()?, until.parse().ok()?);
            (record_text(owner, until) == text).then_some((owner, until))
        });
        let (owner, until) = fields.ok_or_else(|| {
            PortError::new(PortErrorKind::Unavailable, "a record out of its form")
        })?;
        Ok(Live {
            number,
            owner,
            until: Timestamp::from_millis(until),
        })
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
        let record = record_text(owner, until.as_millis());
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

    pub(crate) fn put_result(&self, id: CorrelationId, line: &[u8]) -> Result<bool, PortError> {
        self.put(RESULT, line, |made| {
            fs::hard_link(made.join(RESULT), self.job(id).join(RESULT))?;
            let _inert = fs::remove_dir_all(made);
            Ok(())
        })
    }

    /// `fs::rename` replaces an empty target directory and fails over one that holds a file, so `made` holds
    /// `file` before `place` runs.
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
            let name = format!(
                "{}-{}",
                process::id(),
                COUNT.fetch_add(1, Ordering::Relaxed)
            );
            let made = self.root.join(SCRATCH).join(name);
            match fs::create_dir(&made) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                answer => return answer.map(|()| made),
            }
        }
    }

    pub(crate) fn end(&self, number: u64) -> Result<(), PortError> {
        mark(&self.instance(number), ENDED)
    }

    pub(crate) fn mark_sent(&self, id: CorrelationId) -> Result<(), PortError> {
        mark(&self.job(id), SENT)
    }
}
