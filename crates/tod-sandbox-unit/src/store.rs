use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fmt::Display;
use std::fs::{self, DirBuilder, File, FileType};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::Instance;
use tod_core::records::{CorrelationId, TaskId, Timestamp};

use crate::UnitDirectory;

const INSTANCES: &str = "instances";
const JOBS: &str = "jobs";
const SCRATCH: &str = "scratch";
const PARTS: [&str; 3] = [INSTANCES, JOBS, SCRATCH];
const RECORD: &str = "record";
pub(crate) const ENDED: &str = "ended";
const JOB: &str = "job";
pub(crate) const LOG: &str = "log";
pub(crate) const RESULT: &str = "result";
pub(crate) const SENT: &str = "sent";
const LINE_MAX: u8 = 64;

/// `O_NONBLOCK | O_NOFOLLOW` of the target.
const READ_FLAGS: Option<i32> = if !cfg!(target_os = "linux") {
    None
} else if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    Some(0o4000 | 0o100000)
} else if cfg!(any(
    target_arch = "x86",
    target_arch = "x86_64",
    target_arch = "riscv64"
)) {
    Some(0o4000 | 0o400000)
} else {
    None
};

pub(crate) fn refused(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Refused, detail)
}

pub(crate) fn unavailable(step: impl Display, error: &io::Error) -> PortError {
    PortError::new(PortErrorKind::Unavailable, &format!("{step}: {error}"))
}

fn out_of_form(name: impl AsRef<OsStr>) -> io::Error {
    let name = name.as_ref();
    io::Error::new(
        ErrorKind::InvalidData,
        format!("{name:?} is out of its form"),
    )
}

/// `names` returns `Unavailable` when `dir` is missing, so callers can infer a name's absence only from a
/// successful listing.
fn names<T: FromStr + Display + Ord>(
    dir: &Path,
    kind: fn(&FileType) -> bool,
) -> Result<BTreeSet<T>, PortError> {
    let name = |entry: io::Result<fs::DirEntry>| {
        let entry = entry?;
        let text = entry.file_name();
        let name = text.to_str().and_then(|text| {
            let name = text.parse::<T>().ok()?;
            (name.to_string() == text).then_some(name)
        });
        match name {
            Some(name) if kind(&entry.file_type()?) => Ok(name),
            _ => Err(out_of_form(text)),
        }
    };
    let listed = dir.file_name().unwrap_or_default();
    let list = || -> io::Result<_> {
        check_dir(dir)?;
        fs::read_dir(dir)?.map(name).collect()
    };
    list().map_err(|error| unavailable(format_args!("list {}", listed.display()), &error))
}

fn check_dir(dir: &Path) -> io::Result<()> {
    if fs::symlink_metadata(dir)?.is_dir() {
        Ok(())
    } else {
        Err(out_of_form(dir.file_name().unwrap_or_default()))
    }
}

pub(crate) fn has(dir: &Path, name: &str) -> Result<bool, PortError> {
    Ok(names::<String>(dir, FileType::is_file)?.contains(name))
}

/// `regular` rejects a final symlink. A nonblocking open lets `regular` reject a FIFO even when its writer has
/// yet to connect.
pub(crate) fn regular(path: &Path) -> io::Result<File> {
    let flags = READ_FLAGS.ok_or(ErrorKind::Unsupported)?;
    let file = File::options().read(true).custom_flags(flags).open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(out_of_form(path.file_name().unwrap_or_default()))
    }
}

pub(crate) fn line(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut file = regular(path)?.take(u64::from(LINE_MAX) + 1);
    if file.read_to_end(&mut bytes)? > usize::from(LINE_MAX) {
        return Err(out_of_form(path.file_name().unwrap_or_default()));
    }
    Ok(bytes)
}

pub(crate) fn mark(dir: &Path, name: &str) -> Result<(), PortError> {
    let path = dir.join(name);
    let made = match create_private(&path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => regular(&path),
        made => made,
    };
    made.map(drop).map_err(|error| {
        let marked = dir.file_name().unwrap_or_default().display();
        unavailable(format_args!("mark {marked} as {name}"), &error)
    })
}

fn run_user() -> io::Result<u32> {
    let (read, _) = io::pipe()?;
    Ok(File::from(OwnedFd::from(read)).metadata()?.uid())
}

/// `open` returns `AlreadyExists` when `path` names a symlink.
fn create_private(path: &Path) -> io::Result<File> {
    let mut private = File::options();
    private.write(true).create_new(true).mode(0o600).open(path)
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(path)
}

fn check_private_dir(path: &Path, user: u32) -> io::Result<()> {
    let found = fs::symlink_metadata(path)?;
    if found.is_dir() && found.uid() == user && found.mode() & 0o077 == 0 {
        return Ok(());
    }
    let open = "no directory that this user alone reaches";
    Err(io::Error::new(ErrorKind::PermissionDenied, open))
}

fn open_parts(root: &Path, flags: Option<i32>) -> io::Result<()> {
    let of =
        |name: &str, error: io::Error| io::Error::new(error.kind(), format!("{name}: {error}"));
    flags.ok_or(ErrorKind::Unsupported)?;
    let user = run_user()?;
    check_private_dir(root, user).map_err(|error| of("the root", error))?;
    let issued = match fs::read_dir(root.join(INSTANCES)) {
        Ok(mut listed) => listed.next().is_some(),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => return Err(of(INSTANCES, error)),
    };
    let mut later = None;
    for name in PARTS.into_iter().rev() {
        if name == JOBS && issued {
            later = Some("an issued instance");
        }
        let stands = match fs::symlink_metadata(root.join(name)) {
            Ok(_) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => return Err(of(name, error)),
        };
        if stands {
            later = Some(name);
        } else if let Some(later) = later {
            let lost = format!("{name} is absent beside {later}");
            return Err(io::Error::new(ErrorKind::NotFound, lost));
        }
    }
    for name in PARTS {
        let part = root.join(name);
        let made = match create_private_dir(&part) {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(error),
            _ => check_private_dir(&part, user),
        };
        made.map_err(|error| of(name, error))?;
    }
    Ok(())
}

fn record_text(owner: TaskId, until: Timestamp) -> String {
    format!("{owner} {}\n", until.as_millis())
}

fn parse_record(line: &[u8]) -> Option<(TaskId, Timestamp)> {
    let text = str::from_utf8(line).ok()?;
    let (owner, until) = text.trim_end().split_once(' ')?;
    let owner = owner.parse().ok()?;
    let until = Timestamp::from_millis(until.parse().ok()?);
    (record_text(owner, until) == text).then_some((owner, until))
}

impl UnitDirectory {
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, PortError> {
        let given = std::path::absolute(root.into())
            .map_err(|error| unavailable("resolve the root", &error))?;
        let root: PathBuf = given.components().collect();
        open_parts(&root, READ_FLAGS).map_err(|error| unavailable("open the directory", &error))?;
        Ok(Self { root })
    }

    pub(crate) fn instance(&self, number: u64) -> PathBuf {
        self.root.join(INSTANCES).join(number.to_string())
    }

    pub(crate) fn job(&self, id: CorrelationId) -> PathBuf {
        self.root.join(JOBS).join(id.to_string())
    }

    fn instances(&self) -> Result<BTreeSet<u64>, PortError> {
        names(&self.root.join(INSTANCES), FileType::is_dir)
    }

    pub(crate) fn jobs(&self) -> Result<BTreeSet<CorrelationId>, PortError> {
        names(&self.root.join(JOBS), FileType::is_dir)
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

    pub(crate) fn live(&self) -> Result<Vec<(u64, TaskId, Timestamp)>, PortError> {
        let mut live = Vec::new();
        for number in self.instances()? {
            if self.is_live(number)? {
                let (owner, until) = line(&self.instance(number).join(RECORD))
                    .and_then(|text| parse_record(&text).ok_or_else(|| out_of_form(RECORD)))
                    .map_err(|error| {
                        unavailable(format_args!("read the record of instance {number}"), &error)
                    })?;
                live.push((number, owner, until));
            }
        }
        Ok(live)
    }

    pub(crate) fn holds(&self, id: CorrelationId) -> Result<bool, PortError> {
        if !self.jobs()?.contains(&id) {
            return Ok(false);
        }
        let mut number = [0; size_of::<u64>()];
        regular(&self.job(id).join(JOB))
            .and_then(|mut job| job.read_exact(&mut number))
            .map_err(|error| unavailable(format_args!("read the instance of job {id}"), &error))?;
        check_dir(&self.root.join(INSTANCES)).map_err(|error| unavailable(INSTANCES, &error))?;
        self.is_live(u64::from_be_bytes(number))
    }

    pub(crate) fn put_instance(&self, owner: TaskId, until: Timestamp) -> Result<u64, PortError> {
        let record = record_text(owner, until);
        let last = self.instances()?.last().copied().unwrap_or(0);
        for number in last.saturating_add(1)..=u64::MAX {
            let what = format!("instance {number}");
            let target = self.instance(number);
            if self.put(&what, RECORD, record.as_bytes(), |made| {
                fs::rename(made, target)
            })? {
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
        let what = format!("job {id}");
        self.put(&what, JOB, &job, |made| fs::rename(made, self.job(id)))
    }

    pub(crate) fn put_result(&self, id: CorrelationId, line: &[u8]) -> Result<(), PortError> {
        let what = format!("the result of job {id}");
        self.put(&what, RESULT, line, |made| {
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
        what: &str,
        file: &str,
        bytes: &[u8],
        place: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<bool, PortError> {
        let staged = |error| unavailable(format_args!("write {what} under {SCRATCH}"), &error);
        let made = self.scratch().map_err(staged)?;
        let written = create_private(&made.join(file)).and_then(|mut made| made.write_all(bytes));
        let landed = written.map_err(staged).and_then(|()| match place(&made) {
            Ok(()) => Ok(true),
            Err(error) => match error.kind() {
                ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty => Ok(false),
                _ => Err(unavailable(format_args!("put {what} in place"), &error)),
            },
        });
        if landed != Ok(true) {
            let _inert = fs::remove_dir_all(&made);
        }
        landed
    }

    /// A killed process leaves its `scratch` directories, and a later process can take the same process id, so
    /// `AlreadyExists` moves `COUNT` to the next name.
    fn scratch(&self) -> io::Result<PathBuf> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        loop {
            let count = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("{}-{count}", process::id());
            let made = self.root.join(SCRATCH).join(name);
            match create_private_dir(&made) {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                answer => return answer.map(|()| made),
            }
        }
    }
}

#[cfg(test)]
#[path = "../tests/support/store_unit.rs"]
mod tests;
