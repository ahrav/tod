use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, ffi};
use tod_core::port_error::PortErrorKind;
use tod_core::records::CompartmentId;

use crate::error::{Failure, Fault};
use crate::file::{APPLICATION_ID, ENGINE_FILES, LAYOUT, open_file, orphaned, sidecar};
use crate::root::OWNER_FILE;
use crate::{FsBlobStore, hex};

static COUNTER: AtomicU64 = AtomicU64::new(0);

impl FsBlobStore {
    pub(crate) fn build(&self, compartment: CompartmentId) -> Result<(), Failure> {
        let (private, file) = loop {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let private = self.root.join(private_name(std::process::id(), counter));
            let mut options = OpenOptions::new();
            match options
                .write(true)
                .create_new(true)
                .mode(OWNER_FILE)
                .open(&private)
            {
                Ok(file) => match orphaned(&private) {
                    Ok(false) => break (private, file),
                    Ok(true) => fs::remove_file(&private)
                        .map_err(|error| Fault::io("remove the private name", &error).usable())?,
                    Err(error) => {
                        let _ = fs::remove_file(&private);
                        return Err(Fault::io("read a private file's metadata", &error).usable());
                    }
                },
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(Fault::io("create a private file", &error).usable()),
            }
        };
        let built = fill(&private, file, compartment).and_then(|()| {
            match fs::hard_link(&private, self.path(compartment)) {
                Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                    Err(Fault::io("publish the compartment's file", &error).usable())
                }
                _ => Ok(()),
            }
        });
        let removed = self.remove_private_name(&private);
        if built.is_err() {
            for suffix in ENGINE_FILES {
                let _ = fs::remove_file(sidecar(&private, suffix));
            }
        }
        built?;
        removed.map_err(|error| Fault::io("remove the private name", &error).usable())
    }

    pub(crate) fn remove_private_name(&self, name: &Path) -> std::io::Result<()> {
        match (self.remove)(name) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }
}

const PREFIX: &str = ".new-";
const SUFFIX: &str = ".db";

pub(crate) fn private_name(id: u32, counter: u64) -> String {
    format!("{PREFIX}{id}-{counter}{SUFFIX}")
}

/// `is_private_name` recognizes the `.new-<pid>-<counter>.db` filename pattern that `build` uses.
pub(crate) fn is_private_name(name: &OsStr) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    name.to_str()
        .and_then(|name| {
            name.strip_prefix(PREFIX)?
                .strip_suffix(SUFFIX)?
                .split_once('-')
        })
        .is_some_and(|(id, counter)| digits(id) && digits(counter))
}

const CHECKPOINT: &str = "checkpoint the private file";
const NO_LOG: &str = "check that no log file remains";

fn fill(private: &Path, file: File, compartment: CompartmentId) -> Result<(), Failure> {
    file.set_permissions(Permissions::from_mode(OWNER_FILE))
        .map_err(|error| Fault::io("set the private file's mode", &error).usable())?;
    let connection = open_file(private)?;
    layout(&connection, compartment)?;
    let (busy, frames, copied): (i64, i64, i64) = connection
        .query_one("PRAGMA wal_checkpoint(FULL)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|error| engine(CHECKPOINT, &error))?;
    if busy != 0 || frames != copied {
        return Err(Fault::other(CHECKPOINT).usable());
    }
    connection
        .close()
        .map_err(|(_, error)| engine("close the private file", &error))?;
    match fs::symlink_metadata(sidecar(private, "-wal")) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Ok(_) => return Err(Fault::other(NO_LOG).usable()),
        Err(error) => return Err(Fault::io(NO_LOG, &error).usable()),
    }
    file.sync_all().map_err(|error| {
        Fault::io("sync the compartment's file", &error).quarantine(PortErrorKind::Unavailable)
    })
}

fn layout(connection: &Connection, compartment: CompartmentId) -> Result<(), Failure> {
    const WAL: &str = "switch the private file to the write-ahead log";
    connection
        .execute_batch("PRAGMA page_size = 1024")
        .map_err(|error| engine("set the page size", &error))?;
    let mode: String = connection
        .query_one("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .map_err(|error| engine(WAL, &error))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(Fault::other(WAL).usable());
    }
    let hex = hex(compartment);
    connection
        .execute_batch(&format!(
            "BEGIN IMMEDIATE; PRAGMA main.application_id = {APPLICATION_ID}; {LAYOUT}\
             INSERT INTO main.meta (id, compartment) VALUES (1, X'{hex}'); PRAGMA main.user_version = 1; COMMIT;"
        ))
        .map_err(|error| engine("write the layout", &error))
}

/// A failed sync inside the engine quarantines the handle; every other engine error of the building leaves
/// it usable.
fn engine(step: &'static str, error: &rusqlite::Error) -> Failure {
    let fault = Fault::engine(step, error);
    match fault.code {
        ffi::SQLITE_IOERR_FSYNC | ffi::SQLITE_IOERR_DIR_FSYNC => {
            fault.quarantine(PortErrorKind::Unavailable)
        }
        _ => fault.usable(),
    }
}
