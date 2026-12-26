use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::records::{CorrelationId, TaskId, Timestamp};
use tod_sandbox_unit::UnitDirectory;

pub const UNTIL: Timestamp = Timestamp::from_millis(60_000);

pub fn task(draw: u128) -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), draw).expect("a time inside the id range")
}

pub fn job(draw: u128) -> CorrelationId {
    let letters = 0xabcdef << 40;
    CorrelationId::mint(Timestamp::from_millis(7), letters | draw)
        .expect("a time inside the id range")
}

pub fn kind_of<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

pub struct Case {
    dir: PathBuf,
}

impl Case {
    pub fn new(name: &str) -> Self {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let dir = (0..16)
            .map(|count| parent.join(format!("unit-{name}-{}-{count}", std::process::id())))
            .find(|dir| match fs::create_dir(dir) {
                Ok(()) => true,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
                Err(error) => panic!("make {dir:?}: {error}"),
            })
            .expect("one of 16 names is free");
        let case = Self { dir };
        fs::create_dir(case.root()).expect("make the root");
        case
    }

    pub fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    pub fn open(&self) -> UnitDirectory {
        UnitDirectory::open(self.root()).expect("the directory opens")
    }

    pub fn reach(&self, reached: bool) {
        let [root, away] = [self.root(), self.dir.join("away")];
        let (from, to) = if reached { (away, root) } else { (root, away) };
        fs::rename(from, to).expect("move the directory");
    }

    pub fn instance_file(&self, number: u64, name: &str) -> PathBuf {
        let instances = self.root().join("instances");
        instances.join(number.to_string()).join(name)
    }

    pub fn job_file(&self, id: CorrelationId, name: &str) -> PathBuf {
        self.root().join("jobs").join(id.to_string()).join(name)
    }

    pub fn append_log(&self, id: CorrelationId, bytes: &[u8]) {
        File::options()
            .append(true)
            .create(true)
            .open(self.job_file(id, "log"))
            .and_then(|mut log| log.write_all(bytes))
            .expect("append to the log");
    }

    pub fn left_in_scratch(&self) -> usize {
        let scratch = fs::read_dir(self.root().join("scratch"));
        scratch.expect("list scratch").count()
    }

    pub fn finish(self) {
        fs::remove_dir_all(self.dir).expect("remove the case's directory");
    }
}
