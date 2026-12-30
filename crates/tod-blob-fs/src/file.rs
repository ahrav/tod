use std::ffi::OsStr;
use std::fs::{self, File, Metadata, Permissions};
use std::io::{ErrorKind, Seek, SeekFrom};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::config::DbConfig;
use rusqlite::types::{FromSql, ValueRef};
use rusqlite::{
    Connection, FileControl, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use tod_core::records::CompartmentId;

use crate::build::private;
use crate::root::OWNER_FILE;
use crate::write::SMALLEST_FRAME;
use crate::{Compartment, Durability, FsBlobStore, OpenError, State};

pub(crate) const APPLICATION_ID: i64 = 0x546F_6442;

pub(crate) const LAYOUT: &str = "\
CREATE TABLE blob (id INTEGER PRIMARY KEY, hash BLOB NOT NULL UNIQUE CHECK (length(hash) = 32), data BLOB NOT NULL) STRICT;
CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK (id = 1), compartment BLOB NOT NULL CHECK (length(compartment) = 16)) STRICT;
";

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// The engine files beside a compartment's file: the log, its shared-memory index and a rollback journal.
pub(crate) const ENGINE_FILES: [&str; 3] = ["-wal", "-shm", "-journal"];
/// The longest expected schema cell is the `blob` table definition, so a cell longer than `CELL_BOUND`
/// indicates a schema mismatch.
const CELL_BOUND: usize = 1024;
const WRITABLE: &str = "check that the connection writes";
const LOCKING: &str = "check the locking mode";
const TEMP: &str = "check the temporary schema";
const CHECKS: &str = "begin the checks";
const SCHEMA: &str = "read the schema";
const GUARD: &str = "turn off the checkpoint on close";
const METADATA: &str = "read a compartment file's metadata";
const ORPHANS: &str = "refuse engine files beside no file";
const WRITES: &str = "check that the files write";
const CAP: &str = "bound the file's pages";
const CHUNK: &str = "clear the chunk size";
const AUTOMATIC: &str = "turn the automatic checkpoint off";
const OWNER: &str = "refuse a file of another owner";
const USER: &str = "read this process's user";
const LINKED: &str = "refuse a linked engine file";
const LINKED_FILE: &str = "refuse a linked compartment's file";
const SWEEP: &str = "remove a builder's private name";
const LOG_LENGTH: &str = "check the log's length";
/// `MAX_FRAMES` ends at the last frame of region 65,527, as `MAX_FRAMES` in `crates/tod-store-sqlite/src/lib.rs`
/// and in `crates/tod-intake-spool/src/lib.rs` does.
const MAX_FRAMES: u64 = 4_096 * (u16::MAX as u64 - 8) + 4_062;
const NO_CHECKPOINT_ON_CLOSE: DbConfig = DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE;
const STABLE_PLANS: DbConfig = DbConfig::SQLITE_DBCONFIG_ENABLE_QPSG;
const PLANS: &str = "turn on the planner stability setting";
/// `READ_FLAGS` encodes `O_NONBLOCK | O_NOFOLLOW` on Linux arm, aarch64, x86, x86_64, and riscv64 targets; it is
/// zero elsewhere.
const READ_FLAGS: i32 = if !cfg!(target_os = "linux") {
    0
} else if cfg!(any(target_arch = "aarch64", target_arch = "arm")) {
    0o4000 | 0o100_000
} else if cfg!(any(
    target_arch = "x86",
    target_arch = "x86_64",
    target_arch = "riscv64"
)) {
    0o4000 | 0o400_000
} else {
    0
};

impl FsBlobStore {
    /// `adopt` runs the checks of a compartment's file on a connection the caller opened on
    /// `<root>/<compartment, 32 hex>.db`, and installs it as the compartment's connection. `adopt` turns off
    /// the connection's checkpoint on close first and restores the caller's setting only on success, so a
    /// refused connection, which `adopt` drops, leaves the log it found as it was and copies no frame into the
    /// file; where `adopt` found no log, index or journal before its first read, the close removes an idle
    /// log and index that read made; under the engine's persistent log (`SQLITE_FCNTL_PERSIST_WAL`), which
    /// the caller can set on the connection, and on a connection the engine opened read-only, which the write
    /// check refuses, the close leaves both. A failed put that leaves the
    /// connection inside its transaction after one more `ROLLBACK` closes it, hooks and settings with it, and
    /// the next call on the compartment opens the file through the lazy open.
    ///
    /// A busy handler the caller set lasts until the handle's first `pass`, which installs its own and then restores the busy timeout.
    /// rusqlite drops the caller's closure inside `pass`'s `busy_handler` call, while `put_bytes` or the read that runs
    /// `first_use` holds the handle's lock.
    /// A closure whose `Drop` waits on the same handle therefore deadlocks that handle.
    /// While installed, the connection keeps its busy timeout, remaining hooks, limits, cache size and checkpoint
    /// settings; `adopt` turns `SQLITE_DBCONFIG_ENABLE_QPSG` on, sets `synchronous` from the marker and
    /// `read_uncommitted` to 0 and reads both back,
    /// clears the main file's chunk size, sets `mmap_size` to 0 and reads it back, and sets `max_page_count` to
    /// the page cap, or keeps the connection's own limit where that is lower, and reads the engine's answer, so
    /// a put past the cap fails as a full file. The cap is set once at admission, and the engine raises a
    /// connection's limit at a read to the file's page count, so after `adopt` returns, the connection's own
    /// lower limit can remain raised after either of two reads: a read after a peer grew the file's image and
    /// shrank it again, and a read that counts a padded tail past the image's last page. The store's bound
    /// holds, since `admit` refuses with `Length` a connection whose committed page count, read back after the
    /// cap, passes the bound in whole pages. An accepted `adopt` leaves these settings
    /// changed. An accepted `adopt` restores the caller's `NO_CHECKPOINT_ON_CLOSE` setting immediately unless
    /// both conditions hold: `Durability::Full` and a nonempty WAL at admission; then the handle's first use
    /// restores it. A refused `adopt` drops the connection with its
    /// checkpoint on close held, or interrupted and given back as `release` states, and with the settings its
    /// checks reached. The transaction and attachment checks inspect the connection. The file check reads the
    /// main database's name and the length check reads the file's metadata. All four checks preserve the
    /// connection's settings. `admit` clears the chunk size and sets `mmap_size` to 0 after these four
    /// checks, so from there on the close's
    /// checkpoint writes whole pages alone, and from the synchronous level on `synchronous` and
    /// `read_uncommitted` are set too.
    /// The caller opens the connection on a private cache and the engine's default file system, finalizes
    /// every statement, blob handle and backup of it, and runs the lazy open's checks of the path, the modes,
    /// the file's length, the engine files and their link counts before the engine opens the file. A
    /// statement that loads the schema, such as `PRAGMA cache_size` or `PRAGMA synchronous`, deletes the log
    /// beside a file of 0 or 1 bytes, so a caller that configures its connection with such a statement before
    /// `adopt` checks the file's length first; `adopt`'s own length check keeps the log as it receives it.
    /// The caller's duties have these reasons: a peer on a shared cache can
    /// lower the pager's synchronous level after `adopt` reads it back, a file system that holds the file
    /// locked reads as locking mode normal, and an unfinalized statement keeps a closed connection's
    /// transaction alive. The connection owns its native handle, so closing a stuck connection releases its
    /// transaction and its write lock; a wrapper from `Connection::from_handle` releases neither when the
    /// handle closes it. The caller keeps the root, its ancestors, the compartment's file and its engine files
    /// in place, and mounts nothing over any of them, from the connection's open until `adopt` returns: the
    /// engine's moved-file check compares the inode number at the file's name with the open file's and leaves
    /// the device out, so a replacement on another file system whose file has the same inode number passes it.
    /// The caller hands the connection over configured and unused: a write or a checkpoint made through it
    /// before `adopt` at a lower `synchronous` level can leave rows in the compartment's file that no sync
    /// covers, and the syncs before a handle's first put cover the log, and the compartment's file only where
    /// `empty` copies frames into it; every other connection that
    /// writes or checkpoints the file runs at the store's `synchronous` level too, as the crate's
    /// durability section states. A connection that the store did not open or adopt, another program's or a
    /// peer inside this process, that writes or checkpoints a compartment's file is outside the store's cap and
    /// chunk clear, and its owner keeps the duties the crate's durability section states for such a writer:
    /// the file's length and its log's committed size within both limbs of the bound, in whole pages. The caller
    /// closes its own connections on a compartment's file before a [`Durability::Full`] handle opens it: `beside_another`
    /// counts `Share` values, so a handle can close with an unsynced copy while such a connection stands, and that
    /// connection's next commit can restart the log before any sync covers the copied pages. A
    /// restore copies one snapshot into a new directory, places the marker last and must close every
    /// descriptor it opened on a restored file before any
    /// connection opens that file; under `Full` it syncs the restored files, any
    /// log beside them and the root, then syncs the marker under a private name, renames it into place last
    /// and syncs the root again, with no marker where a sync failed before the rename, all before any
    /// connection opens a restored file, the connection handed to `adopt` included, as the crate's restore
    /// paragraph states. The caller hands over a
    /// connection with no authorizer of its own: an authorizer that ignores a read of any column reads that
    /// column as NULL, and one that ignores a `SELECT` makes the statement return no row, so under an ignored
    /// `SELECT` or an ignored read of `blob.hash`, `get` answers none for a stored payload. Under an ignored
    /// read of `blob.hash` the engine refuses the upsert, whose conflict target names that column, so a `put`
    /// fails at the step "write the payload" inside its transaction and quarantines the handle. The
    /// handle holds its lock during the checks and throughout `put`, `put_batch`, `get`, and `get_within`.
    /// A connection hook that calls or waits on this handle deadlocks, even for `fault` or another compartment.
    /// Hooks on two handles that call each other can form a lock cycle.
    ///
    /// # Errors
    ///
    /// The refusals, in the order the code runs them: `AlreadyOpen`; `InTransaction` for a connection
    /// inside a transaction or with an active statement; `Unsupported` for an attached database; `OtherFile`
    /// for a connection whose main database is
    /// a file other than the compartment's file under this root, or whose moved-file check fails or reports
    /// a move, which refuses it before any statement runs, or whose file name is no UTF-8 while the engine
    /// reads it back as UTF-8, which a connection whose text is UTF-16 does; `ApplicationId { found: 0 }`
    /// for a compartment's file of 0 or 1 bytes and `Length` for one longer than 2^41 - 512 bytes, by its
    /// metadata, before the first statement that loads the schema, since that load deletes the log beside a
    /// file the engine reads as empty; `Unsupported` for a setting
    /// whose read-back value differs from the value set, a read-only or `query_only` connection, an
    /// exclusive locking mode, an object in the `temp` schema, and a check transaction that does not start or
    /// does not end; then the file checks, `ApplicationId` through `Meta`; then `Length` for a file whose
    /// length in whole pages, a partial last page counted, passes 2^31 pages or the byte limit in whole pages;
    /// then a page cap the engine answers below the cap set or with no row, as an authorizer that ignores the
    /// assignment of `max_page_count` makes it answer; then `Length` where the engine's committed page count,
    /// which a read of `max_page_count` after the cap gives, passes that bound. The file-name read loads no
    /// schema, and an engine error there is `Failed`. An engine error at any step from the first setting on
    /// is `Damaged` where the engine reads the file as damaged and `Failed` otherwise.
    pub fn adopt(
        &self,
        compartment: CompartmentId,
        connection: Connection,
    ) -> Result<(), OpenError> {
        let share = fs::symlink_metadata(self.path(compartment)).map_err(OpenError::io(METADATA));
        let share = share.map(|file| Share::take(&file));
        // Locals drop in reverse declaration order, so on an error return `connection` closes before `share` drops.
        let connection = connection;
        let saved = connection
            .db_config(NO_CHECKPOINT_ON_CLOSE)
            .map_err(OpenError::engine(GUARD))?;
        connection
            .set_db_config(NO_CHECKPOINT_ON_CLOSE, true)
            .map_err(OpenError::engine(GUARD))?;
        let mut state = self.lock();
        if state.open.contains_key(&compartment) {
            return Err(OpenError::AlreadyOpen);
        }
        self.install(&mut state, compartment, share, connection, Some(saved))
    }

    /// Before the engine opens a compartment's file, the lazy open refuses, in this order, engine files beside
    /// no file (`Unsupported`), an entry that is
    /// no regular file at the file's name or at an engine file's name (`NotRegularFile`), a group or other
    /// mode bit on any of them (`ModeBits`), a file of 0 or 1 bytes (`ApplicationId { found: 0 }`), a file
    /// longer than 2^41 - 512 bytes (`Length`), a rollback journal, and an engine file that holds bytes
    /// without its owner's write bit (both `Unsupported`); then it gives 0600 by path to an empty log or index at
    /// another mode through `owner_only`.
    pub(crate) fn opened<'s>(
        &self,
        state: &'s mut State,
        compartment: CompartmentId,
    ) -> Result<Option<&'s mut Compartment>, OpenError> {
        if !state.open.contains_key(&compartment) {
            let path = self.path(compartment);
            let file = match regular(&path)? {
                Some(file) => file,
                None if !orphaned(&path).map_err(OpenError::io(METADATA))? => return Ok(None),
                None => regular(&path)?.ok_or(OpenError::unsupported(ORPHANS))?,
            };
            let mut mode = file.permissions().mode();
            let (mut journal, mut protected, mut linked) = (false, mode & 0o200 == 0, Ok(()));
            let (mut log, mut masked) = (None, Vec::new());
            for suffix in ENGINE_FILES {
                if let Some(found) = regular(&sidecar(&path, suffix))? {
                    let bits = found.permissions().mode();
                    mode |= bits;
                    linked = linked.and(single(&found));
                    journal |= suffix == "-journal";
                    let unreadable = suffix == "-wal" && bits & 0o400 == 0;
                    if suffix == "-wal" {
                        log = Some((found.uid(), found.len()));
                    }
                    if found.len() == 0 && bits & 0o777 != OWNER_FILE {
                        masked.push((sidecar(&path, suffix), found));
                    } else {
                        protected |= bits & 0o200 == 0 || unreadable;
                    }
                }
            }
            let user = run_user().map_err(OpenError::io(USER))?;
            if file.uid() != user || log.is_some_and(|(owner, _)| owner != user) {
                return Err(OpenError::unsupported(OWNER));
            }
            if mode & 0o077 != 0 {
                return Err(OpenError::ModeBits);
            }
            self.bound.length(file.len())?;
            if log.is_some_and(|(_, len)| len.saturating_sub(32) / SMALLEST_FRAME > MAX_FRAMES) {
                return Err(OpenError::Failed {
                    step: LOG_LENGTH,
                    class: crate::ErrorClass::Other,
                    code: 0,
                });
            }
            if journal {
                return Err(OpenError::unsupported("refuse a rollback journal"));
            }
            if protected {
                return Err(OpenError::unsupported(WRITES));
            }
            linked?;
            self.sweep(&path, &file)?;
            for (at, found) in masked {
                owner_only(&at, &found)?;
            }
            let share = Share::take(&file);
            let mut connection = open_file(&path)?;
            crate::write::poll(&mut connection, BUSY_TIMEOUT)
                .map_err(OpenError::engine("set the busy timeout"))?;
            connection
                .set_db_config(NO_CHECKPOINT_ON_CLOSE, true)
                .map_err(OpenError::engine(GUARD))?;
            self.install(state, compartment, Ok(share), connection, None)?;
        }
        Ok(state.open.get_mut(&compartment))
    }

    /// `install` admits the connection, which holds its close checkpoint, and then restores `saved`, or the
    /// engine's default for the lazy open. Under `Durability::Full`, where the log holds bytes, the connection
    /// keeps its close checkpoint held. A refused connection closes with its close checkpoint held, so the
    /// refused file keeps its bytes. `admit` refuses an attached database before its first statement, so
    /// every connection that reaches `release` holds the main file alone. `admit` clears the chunk size and
    /// the memory map and then reads whether a log, an index or a journal stands beside the file (`made`);
    /// where none does, `release` lets the close remove the log and index that the first read made, on a
    /// connection that writes and holds no persistent log.
    /// After `admit` succeeds, a `held_log` error takes precedence in `checked` over an error stored in `share`.
    fn install(
        &self,
        state: &mut State,
        compartment: CompartmentId,
        // Parameters drop in reverse declaration order, so on an error return `connection` closes before `share` drops.
        mut share: Result<Share, OpenError>,
        connection: Connection,
        saved: Option<bool>,
    ) -> Result<(), OpenError> {
        let mut made = false;
        let checked = self.admit(&connection, compartment, saved.is_some(), &mut made);
        let checked = checked.and_then(|page| {
            let log = held_log(&self.path(compartment))?;
            share.as_mut().map_err(|unread| unread.clone())?.1 = log;
            Ok(page)
        });
        if checked.is_err() && made {
            release(&connection);
        }
        let page = checked?;
        let close = saved.unwrap_or(false);
        let deferred = self.durability == Durability::Full
            && fs::symlink_metadata(sidecar(&self.path(compartment), "-wal"))
                .is_ok_and(|log| log.len() > 0);
        if !deferred {
            connection
                .set_db_config(NO_CHECKPOINT_ON_CLOSE, close)
                .map_err(OpenError::engine(GUARD))?;
        }
        state.open.insert(
            compartment,
            Compartment {
                slices: None,
                named: state.named.remove(&self.path(compartment)),
                durability: self.durability,
                path: self.path(compartment),
                connection,
                synced: false,
                used: false,
                catching_up: false,
                page,
                close: deferred.then_some(close),
                wait: saved.is_none().then_some(BUSY_TIMEOUT),
                share: share.ok(),
            },
        );
        Ok(())
    }

    fn admit(
        &self,
        connection: &Connection,
        compartment: CompartmentId,
        adopted: bool,
        made: &mut bool,
    ) -> Result<u64, OpenError> {
        if !connection.is_autocommit() || connection.is_busy() {
            return Err(OpenError::InTransaction);
        }
        if !matches!(
            connection.db_name(2),
            Err(rusqlite::Error::InvalidDatabaseIndex(_))
        ) {
            return Err(OpenError::unsupported("check for attached databases"));
        }
        if adopted && !names_file(connection, &self.path(compartment))? {
            return Err(OpenError::OtherFile);
        }
        if adopted {
            let path = self.path(compartment);
            let file = fs::symlink_metadata(&path).map_err(OpenError::io(METADATA))?;
            if file.uid() != run_user().map_err(OpenError::io(USER))? {
                return Err(OpenError::unsupported(OWNER));
            }
            self.bound.length(file.len())?;
            self.sweep(&path, &file)?;
        }
        connection
            .set_db_config(STABLE_PLANS, true)
            .map_err(OpenError::engine(PLANS))?;
        connection
            .file_control(Some(rusqlite::MAIN_DB), FileControl::ChunkSize(&mut 0))
            .map_err(OpenError::engine(CHUNK))?;
        set(connection, "mmap_size", 0, "turn off the memory map")?;
        *made = !orphaned(&self.path(compartment)).map_err(OpenError::io(METADATA))?;
        set(
            connection,
            "synchronous",
            self.durability.synchronous(),
            "set the synchronous level",
        )?;
        if !adopted {
            set(connection, "wal_autocheckpoint", 0, AUTOMATIC)?;
        }
        set(
            connection,
            "read_uncommitted",
            0,
            "turn off uncommitted reads",
        )?;
        let read_only = connection
            .is_readonly(rusqlite::MAIN_DB)
            .map_err(OpenError::engine(WRITABLE))?;
        if read_only || scalar::<bool>(connection, "PRAGMA query_only", WRITABLE)? {
            return Err(OpenError::unsupported(WRITABLE));
        }
        let locking: String = scalar(connection, "PRAGMA main.locking_mode", LOCKING)?;
        if !locking.eq_ignore_ascii_case("normal") {
            return Err(OpenError::unsupported(LOCKING));
        }
        if scalar::<bool>(
            connection,
            "SELECT EXISTS (SELECT 1 FROM temp.sqlite_schema)",
            TEMP,
        )? {
            return Err(OpenError::unsupported(TEMP));
        }
        let guard = Transaction::new_unchecked(connection, TransactionBehavior::Deferred)
            .map_err(OpenError::engine(CHECKS))?;
        if connection.is_autocommit() {
            return Err(OpenError::unsupported(CHECKS));
        }
        check(&guard, compartment)?;
        if adopted {
            const CHECK: &str = "check the payload byte count";
            let mut stmt = guard
                .prepare("SELECT narg FROM pragma_function_list WHERE name='octet_length' AND NOT builtin")
                .map_err(OpenError::engine(CHECK))?;
            let arities = stmt
                .query_map([], |row| row.get::<_, i32>(0))
                .map_err(OpenError::engine(CHECK))?;
            for arity in arities {
                if matches!(arity.map_err(OpenError::engine(CHECK))?, -1 | 1) {
                    return Err(OpenError::unsupported(CHECK));
                }
            }
        }
        drop(guard);
        if !connection.is_autocommit() {
            return Err(OpenError::unsupported("end the checks"));
        }
        connection
            .query_one("PRAGMA main.wal_checkpoint(NOOP)", [], |_| Ok(()))
            .map_err(OpenError::engine(WRITABLE))?;
        let page: i64 = scalar(connection, "PRAGMA main.page_size", CAP)?;
        self.bound.holds(
            fs::symlink_metadata(self.path(compartment))
                .map_err(OpenError::io(METADATA))?
                .len(),
            page,
        )?;
        let own: i64 = scalar(connection, "PRAGMA main.max_page_count", CAP)?;
        let cap = self.bound.pages(page).min(own);
        let set: Option<i64> = connection
            .query_row(&format!("PRAGMA main.max_page_count = {cap}"), [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(OpenError::engine(CAP))?;
        if set.is_none_or(|set| set < cap) {
            return Err(OpenError::unsupported(CAP));
        }
        let held: i64 = scalar(connection, "PRAGMA main.max_page_count", CAP)?;
        self.bound.holds(
            held.unsigned_abs().saturating_mul(page.unsigned_abs()),
            page,
        )?;
        Ok(page_bytes(page))
    }
}

/// The page size in bytes that the bound and the handle's pass count with: the engine's answer, at least its
/// smallest page of 512 bytes.
fn page_bytes(page: i64) -> u64 {
    page.max(512).unsigned_abs()
}

/// `Bound` holds the largest compartment's file the checks pass, in two limbs: its length in bytes and its
/// count of pages of its own page size. A handle carries `BOUND`; a unit test gives a handle a smaller pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bound {
    /// The longest file the checks pass, in bytes.
    pub(crate) longest: u64,
    /// The most pages of the file's own page size that the checks pass, the length rounded up to a page.
    pub(crate) most: u64,
}

/// 2^32 - 1 pages of 512 bytes, the smallest page the engine takes, and 2^31 pages of any page size, half
/// the engine's 32-bit page numbers.
pub(crate) const BOUND: Bound = Bound {
    longest: 512 * 0xFFFF_FFFF,
    most: 1 << 31,
};

impl Bound {
    /// `length` refuses, by metadata, a file the engine can read as empty, before the first schema load: that
    /// load deletes the log beside such a file. The engine reads a file of 1 byte as empty, and it counts a
    /// file's pages in 32 bits, rounded up, so at 512-byte pages a file longer than `BOUND.longest` can count
    /// 0 pages.
    pub(crate) const fn length(self, len: u64) -> Result<(), OpenError> {
        if len <= 1 {
            return Err(OpenError::ApplicationId { found: 0 });
        }
        if len > self.longest {
            return Err(OpenError::Length { found: len });
        }
        Ok(())
    }

    /// `holds` refuses `len` bytes where they count more whole pages of `page` bytes, a partial last page
    /// counted as a page, than the lower of `most` and `longest` in whole pages. Admission calls it on the
    /// file's length by metadata and on the engine's committed page count times the page size.
    pub(crate) fn holds(self, len: u64, page: i64) -> Result<(), OpenError> {
        let page = page_bytes(page);
        if len.div_ceil(page) > self.most.min(self.longest / page) {
            return Err(OpenError::Length { found: len });
        }
        Ok(())
    }

    /// The page cap is the smaller of `longest / page`, rounded down, and `most - 1`. At 1,024 bytes per page,
    /// both terms give a cap of `BOUND.most - 1` pages. With the chunk size cleared, a store connection's file
    /// is its pages alone, so a file at the cap passes both limbs.
    pub(crate) fn pages(self, page: i64) -> i64 {
        let pages = (self.longest / page_bytes(page)).min(self.most.saturating_sub(1));
        i64::try_from(pages).unwrap_or(i64::MAX)
    }
}

/// An attachment refusal returns before `admit` reads `made`, so it reaches no `release`, and its close, with
/// the checkpoint held, checkpoints no database; every connection `release` receives holds the main file
/// alone. Before `admit` reads `made`, the main file's chunk size is cleared and `mmap_size` is 0, so the
/// close checkpoint's size hint leaves the file's length unchanged before the checkpoint reads the
/// interrupt. The interrupt stays set until a statement starts, and none runs before the close, so the
/// close's checkpoint stops before it copies a frame's first page: where frames wait in the log, the close
/// fails its checkpoint and keeps the log and index. With zero pending frames, the engine identifies the
/// last connection by acquiring an exclusive lock on the file, then removes the log and index unless
/// `SQLITE_FCNTL_PERSIST_WAL` is enabled or the engine opened the connection read-only.
pub(crate) fn release(connection: &Connection) {
    connection.get_interrupt_handle().interrupt();
    drop(connection.set_db_config(NO_CHECKPOINT_ON_CLOSE, false));
}

fn check(connection: &Connection, compartment: CompartmentId) -> Result<(), OpenError> {
    let scratch = Connection::open_in_memory()
        .and_then(|scratch| {
            scratch.execute_batch(LAYOUT)?;
            schema(&scratch, i64::MAX)
        })
        .map_err(OpenError::engine("build the scratch layout"))?;
    let limit = i64::try_from(scratch.len() + 1).unwrap_or(i64::MAX);
    let rows = schema(connection, limit).map_err(OpenError::engine(SCHEMA))?;
    let found: i64 = scalar(
        connection,
        "PRAGMA main.application_id",
        "read the application id",
    )?;
    if found != APPLICATION_ID {
        return Err(OpenError::ApplicationId { found });
    }
    let layout: i64 = scalar(
        connection,
        "PRAGMA main.user_version",
        "read the layout number",
    )?;
    if layout <= 0 {
        return Err(OpenError::NoLayout);
    }
    if layout > 1 {
        return Err(OpenError::NewerLayout { found: layout });
    }
    let mode: String = scalar(
        connection,
        "PRAGMA main.journal_mode",
        "read the journal mode",
    )?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(OpenError::JournalMode);
    }
    if rows != scratch {
        return Err(OpenError::Schema);
    }
    let meta: Option<bool> = connection
        .query_row(
            "SELECT count(*) = 1 AND sum(id = 1 AND compartment = ?1) = 1 FROM main.meta",
            [&compartment.scope().to_bytes()[..]],
            |row| row.get(0),
        )
        .map_err(OpenError::engine("read the meta row"))?;
    if meta != Some(true) {
        return Err(OpenError::Meta);
    }
    Ok(())
}

fn schema(connection: &Connection, limit: i64) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare(
        "SELECT type, name, tbl_name, sql FROM main.sqlite_schema ORDER BY type, name LIMIT ?1",
    )?;
    let rows = statement.query_map([limit], |row| {
        let cells = [
            row.get_ref(0)?,
            row.get_ref(1)?,
            row.get_ref(2)?,
            row.get_ref(3)?,
        ];
        let long = cells.iter().any(|cell| {
            matches!(cell, ValueRef::Text(bytes) | ValueRef::Blob(bytes) if bytes.len() > CELL_BOUND)
        });
        Ok(if long { String::new() } else { format!("{cells:?}") })
    })?;
    rows.collect()
}

pub(crate) fn open_file(path: &Path) -> Result<Connection, OpenError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX
        | OpenFlags::SQLITE_OPEN_PRIVATE_CACHE;
    let connection = Connection::open_with_flags(path, flags)
        .map_err(OpenError::engine("open a compartment's file"))?;
    connection
        .busy_timeout(BUSY_TIMEOUT)
        .map_err(OpenError::engine("set the busy timeout"))?;
    Ok(connection)
}

pub(crate) fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// `held_log` returns a read-only handle to the `-wal` sidecar when the opened file is regular, and `None` when
/// `regular` finds no entry at its name. An entry of another kind yields `NotRegularFile`, and a regular file
/// whose open fails yields `Failed` at `LOG_LENGTH` with the system's code.
pub(crate) fn held_log(path: &Path) -> Result<Option<File>, OpenError> {
    let name = sidecar(path, "-wal");
    let mut options = File::options();
    let opened = options.read(true).custom_flags(READ_FLAGS).open(&name);
    match opened.and_then(|log| Ok((log.metadata()?.is_file(), log))) {
        Ok((true, log)) => Ok(Some(log)),
        Ok(_) => Err(OpenError::NotRegularFile),
        Err(error) => regular(&name)?.map_or(Ok(None), |_| Err(OpenError::io(LOG_LENGTH)(error))),
    }
}

fn regular(path: &Path) -> Result<Option<Metadata>, OpenError> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Ok(Some(found)),
        Ok(_) => Err(OpenError::NotRegularFile),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(OpenError::io(METADATA)(error)),
    }
}

fn single(found: &Metadata) -> Result<(), OpenError> {
    if found.nlink() > 1 {
        Err(OpenError::unsupported(LINKED))
    } else {
        Ok(())
    }
}

pub(crate) fn log_entry(
    path: &Path,
    open: impl FnOnce(&Path) -> std::io::Result<File>,
) -> Result<std::io::Result<File>, OpenError> {
    let found = regular(path)?;
    if let Some(found) = &found {
        single(found)?;
    }
    let log = match open(path) {
        Ok(log) => log,
        Err(error) => {
            let identity = |file: &Metadata| (file.dev(), file.ino());
            if found.as_ref().map(identity) != regular(path)?.as_ref().map(identity) {
                return Err(OpenError::NotRegularFile);
            }
            return Ok(Err(error));
        }
    };
    let opened = match log.metadata() {
        Ok(opened) => opened,
        Err(error) => return Ok(Err(error)),
    };
    match found {
        Some(found) if (found.dev(), found.ino()) == (opened.dev(), opened.ino()) => Ok(Ok(log)),
        _ => Err(OpenError::NotRegularFile),
    }
}

fn run_user() -> std::io::Result<u32> {
    let (read, _) = std::io::pipe()?;
    Ok(File::from(OwnedFd::from(read)).metadata()?.uid())
}

impl FsBlobStore {
    pub(crate) fn leftovers(
        &self,
        path: &Path,
        file: &Metadata,
    ) -> Result<Vec<PathBuf>, OpenError> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.root).map_err(OpenError::io("read the root"))? {
            let name = entry.map_err(OpenError::io("read the root"))?.file_name();
            if !private(&name) {
                continue;
            }
            let at = self.root.join(name);
            match fs::symlink_metadata(&at) {
                Ok(held) if (held.dev(), held.ino()) == (file.dev(), file.ino()) => found.push(at),
                Err(error) if error.kind() != ErrorKind::NotFound => {
                    return Err(OpenError::io(METADATA)(error));
                }
                _ => {}
            }
        }
        let count = u64::try_from(found.len()).unwrap_or(u64::MAX);
        if file.nlink().saturating_sub(1) != count {
            let again = fs::symlink_metadata(path).map_err(OpenError::io(METADATA))?;
            let moved = (again.dev(), again.ino()) != (file.dev(), file.ino());
            if moved || again.nlink().saturating_sub(1) != count {
                return Err(OpenError::unsupported(LINKED_FILE));
            }
        }
        Ok(found)
    }

    fn sweep(&self, path: &Path, file: &Metadata) -> Result<(), OpenError> {
        if file.nlink() <= 1 {
            return Ok(());
        }
        for at in self.leftovers(path, file)? {
            self.unlink(&at).map_err(OpenError::io(SWEEP))?;
        }
        Ok(())
    }

    pub(crate) fn unlink(&self, at: &Path) -> std::io::Result<()> {
        match (self.remove)(at) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    }
}

/// `owner_only` sets 0600 by path when a second metadata read finds an empty, singly linked file with
/// `found`'s device and inode. The engine sets 0600 on a log or index right after it creates one under the
/// umask, so this repairs the mode where a process died between the create and the mode change. The change
/// by path keeps the process's POSIX locks on the file, which a close of any descriptor of it releases; the
/// engine holds its log locks on the index. A mode change by path needs no read or write permission, so a
/// file at 0000 is repaired too. A name that vanished between the reads passes, and the engine creates it
/// again. Another file, and one that meanwhile holds bytes at a mode other than 0600, are `Unsupported`.
pub(crate) fn owner_only(path: &Path, found: &Metadata) -> Result<(), OpenError> {
    let Some(held) = regular(path)? else {
        return Ok(());
    };
    let same = (held.dev(), held.ino(), held.nlink()) == (found.dev(), found.ino(), 1);
    if same && held.len() == 0 {
        fs::set_permissions(path, Permissions::from_mode(OWNER_FILE))
            .map_err(OpenError::io("set an engine file's mode"))?;
    } else if !same || held.permissions().mode() & 0o777 != OWNER_FILE {
        return Err(OpenError::unsupported(WRITES));
    }
    Ok(())
}

fn resolved(path: &Path) -> std::io::Result<PathBuf> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(ErrorKind::InvalidInput.into());
    };
    Ok(fs::canonicalize(parent)?.join(name))
}

fn names_file(connection: &Connection, expected: &Path) -> Result<bool, OpenError> {
    let mut moved = 0;
    let checked =
        connection.file_control(Some(rusqlite::MAIN_DB), FileControl::HasMoved(&mut moved));
    if checked.is_err() || moved != 0 {
        return Ok(false);
    }
    let step = "read the connection's file name";
    let name = match connection.path() {
        Some(path) => path.as_bytes().to_vec(),
        None => {
            let mut statement = connection
                .prepare("PRAGMA database_list")
                .map_err(OpenError::engine(step))?;
            let mut rows = statement.query([]).map_err(OpenError::engine(step))?;
            let mut name = Vec::new();
            while let Some(row) = rows.next().map_err(OpenError::engine(step))? {
                if row.get::<_, i64>(0).map_err(OpenError::engine(step))? == 0 {
                    let file = row.get_ref(2).map_err(OpenError::engine(step))?;
                    name = file.as_bytes().map(<[u8]>::to_vec).unwrap_or_default();
                }
            }
            // `path` is none for a native name that is no UTF-8, and a name the engine converted
            // through UTF-16 reads back as UTF-8, which can spell another root's name.
            if std::str::from_utf8(&name).is_ok() {
                return Ok(false);
            }
            name
        }
    };
    let expected = resolved(expected).map_err(OpenError::io("resolve the root"))?;
    let found = resolved(Path::new(OsStr::from_bytes(&name)));
    Ok(found.is_ok_and(|found| found == expected))
}

pub(crate) fn orphaned(path: &Path) -> std::io::Result<bool> {
    for suffix in ENGINE_FILES {
        match fs::symlink_metadata(sidecar(path, suffix)) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

fn set(
    connection: &Connection,
    name: &str,
    value: i64,
    step: &'static str,
) -> Result<(), OpenError> {
    connection
        .execute_batch(&format!("PRAGMA {name} = {value}"))
        .map_err(OpenError::engine(step))?;
    if scalar::<i64>(connection, &format!("PRAGMA {name}"), step)? == value {
        Ok(())
    } else {
        Err(OpenError::unsupported(step))
    }
}

pub(crate) fn scalar<T: FromSql>(
    connection: &Connection,
    sql: &str,
    step: &'static str,
) -> Result<T, OpenError> {
    connection
        .query_row(sql, [], |row| row.get(0))
        .map_err(OpenError::engine(step))
}

/// `INDEXES` groups live shares by device and inode.
static INDEXES: Mutex<Vec<Index>> = Mutex::new(Vec::new());
/// `STRAYS` keeps descriptors that `header` cannot verify against `named` open until `INDEXES` becomes empty.
/// Closing one earlier could release the process's POSIX locks on that inode.
static STRAYS: Mutex<Vec<File>> = Mutex::new(Vec::new());

pub(crate) fn strays(
    _list: &mut MutexGuard<'static, Vec<Index>>,
) -> MutexGuard<'static, Vec<File>> {
    STRAYS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `WORD` locates a native-endian `u32` at a byte offset in the index.
const WORD: u64 = 132;

pub(crate) struct Index {
    pub(crate) file: (u64, u64),
    pub(crate) shares: usize,
    pub(crate) descriptor: Option<File>,
    retired: Vec<File>,
}

pub(crate) fn indexes() -> MutexGuard<'static, Vec<Index>> {
    INDEXES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Dropping the last `Share` removes the file's `INDEXES` entry and closes its descriptor under the list's lock.
/// Each `Share` owns its optional log descriptor and closes it on drop.
pub(crate) struct Share((u64, u64), pub(crate) Option<File>, pub(crate) Option<File>);

impl Share {
    pub(crate) fn take(file: &Metadata) -> Self {
        let key = (file.dev(), file.ino());
        let mut list = indexes();
        match list.iter_mut().find(|index| index.file == key) {
            Some(index) => index.shares += 1,
            None => list.push(Index {
                file: key,
                shares: 1,
                descriptor: None,
                retired: Vec::new(),
            }),
        }
        Self(key, None, None)
    }

    /// `log_length` returns 0 where the share holds no log or the seek fails.
    pub(crate) fn log_length(&self) -> u64 {
        let end = self.1.as_ref().map(|mut log| log.seek(SeekFrom::End(0)));
        end.and_then(Result::ok).unwrap_or(0)
    }

    pub(crate) fn beside_another(&self) -> bool {
        let another = |index: &Index| index.file == self.0 && index.shares > 1;
        indexes().iter().any(another)
    }

    /// `header` reads the header of a regular file with exactly one hard link at `index`. It reuses the cached
    /// descriptor when its device and inode match the `symlink_metadata` for `index`; otherwise it opens `index`.
    /// If `opened.metadata()` fails or its device and inode differ from `named`'s, `header` retains `opened` in
    /// `STRAYS` and returns `None`.
    pub(crate) fn header(&self, index: &Path) -> Option<[u8; 136]> {
        let mut list = indexes();
        let entry = list.iter_mut().find(|entry| entry.file == self.0)?;
        let named = fs::symlink_metadata(index).ok();
        let named = named.filter(|named| named.is_file() && single(named).is_ok())?;
        let held = entry
            .descriptor
            .as_ref()
            .and_then(|held| held.metadata().ok());
        if held.is_none_or(|held| (held.dev(), held.ino()) != (named.dev(), named.ino())) {
            let mut options = File::options();
            let options = options.read(true).write(true).custom_flags(READ_FLAGS);
            let opened = options.open(index).ok()?;
            let found = opened.metadata().ok();
            if found.is_none_or(|found| (found.dev(), found.ino()) != (named.dev(), named.ino())) {
                strays(&mut list).push(opened);
                return None;
            }
            entry.retired.extend(entry.descriptor.replace(opened));
        }
        let mut header = [0; 136];
        let descriptor = entry.descriptor.as_ref()?;
        descriptor.read_exact_at(&mut header, 0).ok()?;
        Some(header)
    }

    pub(crate) fn set_word(&self, index: &Path, word: u32) -> Option<()> {
        self.header(index)?;
        let list = indexes();
        let entry = list.iter().find(|entry| entry.file == self.0)?;
        let held = entry.descriptor.as_ref()?;
        let mut stands = [0; 4];
        held.read_exact_at(&mut stands, WORD).ok()?;
        if word > 0 && stands != [0; 4] {
            return None;
        }
        held.write_all_at(&word.to_ne_bytes(), WORD).ok()?;
        held.read_exact_at(&mut stands, WORD).ok()?;
        (stands == word.to_ne_bytes()).then_some(())
    }

    pub(crate) fn main(&mut self, path: &Path) -> Option<()> {
        let same = |found: &Metadata| (found.dev(), found.ino()) == self.0;
        fs::symlink_metadata(path).ok().filter(same)?;
        if self.2.is_none() {
            let mut options = File::options();
            let options = options.read(true).custom_flags(READ_FLAGS);
            let opened = options.open(path).ok()?;
            if opened.metadata().ok().filter(same).is_none() {
                strays(&mut indexes()).push(opened);
                return None;
            }
            self.2 = Some(opened);
        }
        Some(())
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let mut list = indexes();
        if let Some(at) = list.iter().position(|index| index.file == self.0) {
            // Closing the main file's descriptor here could release the process's POSIX locks on that file.
            list[at].retired.extend(self.2.take());
            list[at].shares -= 1;
            if list[at].shares == 0 {
                drop(list.swap_remove(at));
                if list.is_empty() {
                    strays(&mut list).clear();
                }
            }
        }
    }
}
