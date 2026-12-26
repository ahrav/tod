use std::fs::{self, DirBuilder, File};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::compute::{Compute, Instance};
use tod_core::records::{CorrelationId, TaskId, Timestamp};
use tod_sandbox_unit::UnitDirectory;

pub const EARLY: Timestamp = Timestamp::from_millis(0);
pub const UNTIL: Timestamp = Timestamp::from_millis(60_000);
pub const V1: &[u8] = b"\x01build 7";
const LETTERS: u128 = 0xabcdef << 40;

pub fn task(draw: u128) -> TaskId {
    TaskId::mint(Timestamp::from_millis(5), LETTERS | draw).expect("a time inside the id range")
}

pub fn job(draw: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(7), LETTERS | draw)
        .expect("a time inside the id range")
}

pub fn kind_of<T>(answer: Result<T, PortError>) -> Result<T, PortErrorKind> {
    answer.map_err(|error| error.kind())
}

pub fn make_private(dir: &Path) {
    let made = DirBuilder::new().mode(0o700).create(dir);
    made.expect("make a private directory");
}

pub fn provisioned(name: &str) -> (Case, UnitDirectory, Instance) {
    let case = Case::new(name);
    let unit = case.open();
    let instance = unit.provision(task(1), UNTIL).expect("provision answers");
    (case, unit, instance)
}

pub struct Case {
    dir: PathBuf,
}

impl Case {
    pub fn new(name: &str) -> Self {
        Self::new_in(Path::new(env!("CARGO_TARGET_TMPDIR")), name)
    }

    pub fn new_in(parent: &Path, name: &str) -> Self {
        let dir = (0..16)
            .map(|count| parent.join(format!("unit-{name}-{}-{count}", std::process::id())))
            .find(|dir| match fs::create_dir(dir) {
                Ok(()) => true,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
                Err(error) => panic!("make {dir:?}: {error}"),
            })
            .expect("one of 16 names is free");
        let case = Self { dir };
        make_private(&case.root());
        case
    }

    pub fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    pub fn open(&self) -> UnitDirectory {
        UnitDirectory::open(self.root()).expect("the directory opens")
    }

    pub fn reach(&self, reached: bool) {
        self.reach_of(&self.root(), reached);
    }

    pub fn reach_of(&self, path: &Path, reached: bool) {
        let away = self.dir.join("away");
        let (from, to) = if reached {
            (away.as_path(), path)
        } else {
            (path, away.as_path())
        };
        fs::rename(from, to).expect("move the directory");
    }

    pub fn move_behind_a_link(&self, path: &Path) -> PathBuf {
        let target = self.dir.join("target");
        fs::rename(path, &target).expect("move the name");
        symlink(&target, path).expect("link the name to where it went");
        target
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
