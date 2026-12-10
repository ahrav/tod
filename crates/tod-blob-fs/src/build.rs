use std::fs::{self, File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, Transaction, TransactionBehavior};
use tod_core::port_error::PortErrorKind;
use tod_core::records::CompartmentId;

use crate::FsBlobStore;
use crate::error::{Failure, Fault};
use crate::file::{APPLICATION_ID, LAYOUT, open_file};
use crate::root::OWNER_FILE;

static COUNTER: AtomicU64 = AtomicU64::new(0);

impl FsBlobStore {
    pub(crate) fn build(&self, compartment: CompartmentId) -> Result<(), Failure> {
        let (private, file) = loop {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let name = format!(".new-{}-{counter}.db", std::process::id());
            let private = self.root.join(name);
            let mut options = OpenOptions::new();
            match options
                .write(true)
                .create_new(true)
                .mode(OWNER_FILE)
                .open(&private)
            {
                Ok(file) => break (private, file),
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
        let removed = fs::remove_file(&private);
        built?;
        removed.map_err(|error| Fault::io("remove the private name", &error).usable())
    }
}

fn fill(private: &Path, file: File, compartment: CompartmentId) -> Result<(), Failure> {
    file.set_permissions(Permissions::from_mode(OWNER_FILE))
        .map_err(|error| Fault::io("set the private file's mode", &error).usable())?;
    drop(file);
    let connection = open_file(private)?;
    layout(&connection, compartment)?;
    connection
        .close()
        .map_err(|(_, error)| Fault::engine("close the private file", &error).usable())?;
    let mut log = private.as_os_str().to_owned();
    log.push("-wal");
    if fs::symlink_metadata(&log).is_ok() {
        return Err(Fault::other("check that no log file remains").usable());
    }
    File::open(private)
        .and_then(|file| file.sync_all())
        .map_err(|error| {
            Fault::io("sync the compartment's file", &error).quarantine(PortErrorKind::Unavailable)
        })
}

fn layout(connection: &Connection, compartment: CompartmentId) -> Result<(), Failure> {
    const WAL: &str = "switch the private file to the write-ahead log";
    let engine = |step| move |error| Fault::engine(step, &error).usable();
    connection
        .execute_batch("PRAGMA page_size = 1024")
        .map_err(engine("set the page size"))?;
    let mode: String = connection
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .map_err(engine(WAL))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(Fault::other(WAL).usable());
    }
    let step = "write the layout";
    let guard = Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
        .map_err(engine(step))?;
    guard
        .execute_batch(&format!(
            "PRAGMA main.application_id = {APPLICATION_ID}; {LAYOUT}"
        ))
        .and_then(|()| {
            guard.execute(
                "INSERT INTO main.meta (id, compartment) VALUES (1, ?1)",
                [&compartment.scope().to_bytes()[..]],
            )
        })
        .and_then(|_| guard.execute_batch("PRAGMA main.user_version = 1"))
        .and_then(|()| guard.commit())
        .map_err(engine(step))
}
