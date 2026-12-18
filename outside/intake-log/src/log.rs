//! `IntakeLog` is an intake adapter over one append-only file.
//!
//! Each handle holds every delivery of the file in memory. A call locks the file, applies the frames that
//! other handles appended since the handle's last call, and then answers from memory. A push and an advancing
//! acknowledgement append one frame under the exclusive lock. A frame cut short by a dead writer is removed by
//! the next writer and left unread by a reader.

use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::records::{MAX_BODY_LEN, Position, SourceId};

use crate::frame::{self, Entry, HEADER, MAGIC, Next};
use crate::mutant::Mutant;
use crate::state::{State, position};

/// The longest payload `push` takes, the bound of a stored body in `tod-core`.
pub const MAX_PAYLOAD: usize = MAX_BODY_LEN;
/// The most subjects `push` takes. At 16 bytes a subject they leave 4,096 bytes of an event's body for its
/// other fields.
pub const MAX_SUBJECTS: usize = 65_280;

/// Whether a write reaches the device before its call returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// `push`, the advancing `ack` and `create` sync the file before they return.
    Synced,
    /// A write stands in the file when its call returns and reaches the device when the system writes it.
    Unsynced,
}

/// Why `create` or `open` gave no handle.
#[derive(Debug)]
pub enum OpenError {
    Io(io::Error),
    /// The file's first bytes are another format's, or its frames hold damage.
    NotALog(&'static str),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "the log file: {error}"),
            Self::NotALog(why) => write!(f, "no intake log: {why}"),
        }
    }
}

impl std::error::Error for OpenError {}

impl From<io::Error> for OpenError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

struct Inner {
    file: File,
    /// The bytes of the file that `state` holds.
    offset: u64,
    state: State,
}

pub struct IntakeLog {
    path: PathBuf,
    durability: Durability,
    mutant: Option<Mutant>,
    inner: Mutex<Inner>,
}

fn unavailable(detail: &str) -> PortError {
    PortError::new(PortErrorKind::Unavailable, detail)
}

/// What a call does with the frames of other handles: a writer removes a cut frame at the file's end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Reader,
    Writer,
}

impl Inner {
    /// `catch_up` applies every whole frame from `offset` to the file's end and moves `offset` behind them. It
    /// applies the acknowledgements among them where `acks` is set.
    fn catch_up(&mut self, role: Role, acks: bool) -> Result<(), PortError> {
        let failed = |error: io::Error| unavailable(&format!("the log could not be read: {error}"));
        self.file
            .seek(SeekFrom::Start(self.offset))
            .map_err(failed)?;
        let mut bytes = Vec::new();
        self.file.read_to_end(&mut bytes).map_err(failed)?;
        let mut at = 0;
        while at < bytes.len() {
            match frame::next(&bytes[at..]) {
                Next::Frame { len, entry } => {
                    match entry {
                        Entry::Push { source, arrival } => {
                            self.state.push(&source, arrival);
                        }
                        Entry::Ack { source, through } if acks => self.state.ack(&source, through),
                        Entry::Ack { .. } => {}
                    }
                    at += len;
                    self.offset += len as u64;
                }
                Next::Torn => {
                    if role == Role::Writer {
                        self.file.set_len(self.offset).map_err(failed)?;
                    }
                    break;
                }
                Next::Damaged(why) => {
                    return Err(unavailable(&format!(
                        "the log is damaged at byte {}: {why}",
                        self.offset
                    )));
                }
            }
        }
        Ok(())
    }

    /// `append` writes one frame at `offset`. A failed write whose bytes it removed answers `Unavailable`; a
    /// failed write whose bytes may stand, and a failed sync, answer `OutcomeUnknown`.
    fn append(&mut self, bytes: &[u8], durability: Durability) -> Result<(), PortError> {
        let written = self
            .file
            .seek(SeekFrom::Start(self.offset))
            .and_then(|_| self.file.write_all(bytes));
        if let Err(error) = written {
            let kind = match self.file.set_len(self.offset) {
                Ok(()) => PortErrorKind::Unavailable,
                Err(_) => PortErrorKind::OutcomeUnknown,
            };
            return Err(PortError::new(
                kind,
                &format!("the log took no whole frame: {error}"),
            ));
        }
        self.offset += bytes.len() as u64;
        if durability == Durability::Synced {
            self.file.sync_data().map_err(|error| {
                let detail = format!("the frame stands in the file and its sync failed: {error}");
                PortError::new(PortErrorKind::OutcomeUnknown, &detail)
            })?;
        }
        Ok(())
    }
}

fn header(file: &mut File) -> Result<u64, OpenError> {
    let mut head = [0; HEADER];
    file.seek(SeekFrom::Start(0))?;
    file.read_exact(&mut head)
        .map_err(|_| OpenError::NotALog("the file is shorter than a log's header"))?;
    if &head[..MAGIC.len()] != MAGIC {
        return Err(OpenError::NotALog(
            "the file opens with other bytes than a log's",
        ));
    }
    let base: [u8; 8] = head[MAGIC.len()..].try_into().expect("eight bytes");
    Ok(u64::from_le_bytes(base))
}

impl IntakeLog {
    /// `create` makes the file at `path`, which must not exist, and returns its first handle. The k-th push of a
    /// source takes the position `base + k`.
    ///
    /// # Errors
    ///
    /// The file exists, or a step of the file system failed.
    pub fn create(path: &Path, base: u64, durability: Durability) -> Result<Self, OpenError> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        file.write_all(MAGIC)?;
        file.write_all(&base.to_le_bytes())?;
        if durability == Durability::Synced {
            file.sync_all()?;
            if let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                File::open(parent)?.sync_all()?;
            }
        }
        drop(file);
        Self::open(path, durability)
    }

    /// `open` returns a further handle of the log at `path`. It holds the file's lock while it removes a frame
    /// that a dead writer cut short and reads every frame.
    ///
    /// # Errors
    ///
    /// The file is absent or no log, a frame is damaged, or a step of the file system failed.
    pub fn open(path: &Path, durability: Durability) -> Result<Self, OpenError> {
        Self::opened(path, durability, None)
    }

    /// `open_broken` opens the variant `mutant` of the adapter on the log at `path`.
    ///
    /// # Errors
    ///
    /// As `open`.
    #[cfg(feature = "mutants")]
    pub fn open_broken(
        path: &Path,
        durability: Durability,
        mutant: Mutant,
    ) -> Result<Self, OpenError> {
        Self::opened(path, durability, Some(mutant))
    }

    pub(crate) fn opened(
        path: &Path,
        durability: Durability,
        mutant: Option<Mutant>,
    ) -> Result<Self, OpenError> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        file.lock()?;
        let base = header(&mut file)?;
        let mut inner = Inner {
            file,
            offset: HEADER as u64,
            state: State::new(base, mutant),
        };
        let caught = inner.catch_up(Role::Writer, true);
        inner.file.unlock()?;
        if caught.is_err() {
            return Err(OpenError::NotALog(
                "a frame is damaged or could not be read",
            ));
        }
        if mutant == Some(Mutant::RenumbersAtOpen) {
            inner.state.renumber_at_open();
        }
        Ok(Self {
            path: path.to_owned(),
            durability,
            mutant,
            inner: Mutex::new(inner),
        })
    }

    /// `handle` opens a further handle of this handle's file, in its durability and of its variant.
    ///
    /// # Errors
    ///
    /// As `open`.
    pub fn handle(&self) -> Result<Self, OpenError> {
        Self::opened(&self.path, self.durability, self.mutant)
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `locked` runs `call` over the handle's memory after the frames of other handles are applied, with the
    /// file's lock held: the exclusive lock for a writer and the shared lock for a reader.
    fn locked<T>(
        &self,
        role: Role,
        call: impl FnOnce(&mut Inner) -> Result<T, PortError>,
    ) -> Result<T, PortError> {
        let mut inner = self.inner();
        let locked = match role {
            Role::Writer => inner.file.lock(),
            Role::Reader => inner.file.lock_shared(),
        };
        locked.map_err(|error| unavailable(&format!("the log's lock: {error}")))?;
        let caught = if self.mutant == Some(Mutant::NoCatchUp) {
            let end = inner.file.seek(SeekFrom::End(0));
            end.map(|end| inner.offset = end)
                .map_err(|error| unavailable(&format!("the log's end: {error}")))
        } else {
            inner.catch_up(role, self.mutant != Some(Mutant::OthersAcksUnseen))
        };
        let answer = caught.and_then(|()| call(&mut inner));
        let _ = inner.file.unlock();
        answer
    }

    /// `push` appends one delivery of `source` and returns its position. Each push is a delivery of its own,
    /// also under a key the source holds.
    ///
    /// # Errors
    ///
    /// [`PortErrorKind::Refused`] for a payload above [`MAX_PAYLOAD`] bytes, for more than [`MAX_SUBJECTS`]
    /// subjects and for a source whose last position is the last one. The file's errors are those of `ack`.
    pub fn push(&self, source: &SourceId, arrival: Arrival) -> Result<Position, PortError> {
        let refused = |detail: &str| PortError::new(PortErrorKind::Refused, detail);
        if arrival.payload().len() > MAX_PAYLOAD && self.mutant != Some(Mutant::DoorTakesAnyPayload)
        {
            return Err(refused("the payload is longer than a stored body"));
        }
        if arrival.subjects().len() > MAX_SUBJECTS
            && self.mutant != Some(Mutant::DoorTakesAnySubjects)
        {
            return Err(refused(
                "the arrival names more subjects than an event holds",
            ));
        }
        let Some(bytes) = frame::push_frame(source, &arrival) else {
            return Err(refused("the arrival is longer than a frame"));
        };
        self.locked(Role::Writer, |inner| {
            if inner.state.exhausted(source) {
                return Err(refused("EXHAUSTED"));
            }
            if self.mutant != Some(Mutant::KeepsInMemoryOnly) {
                inner.append(&bytes, self.durability)?;
            }
            Ok(position(inner.state.push(source, arrival)))
        })
    }

    /// `acked` returns the acknowledged position of `source`, [`Position::START`] before any acknowledgement.
    ///
    /// # Errors
    ///
    /// [`PortErrorKind::Unavailable`] where the file could not be read.
    pub fn acked(&self, source: &SourceId) -> Result<Position, PortError> {
        self.locked(Role::Reader, |inner| {
            Ok(position(inner.state.acked(source)))
        })
    }

    /// `last` returns the position of the last delivery pushed into `source`, [`Position::START`] before any.
    ///
    /// # Errors
    ///
    /// [`PortErrorKind::Unavailable`] where the file could not be read.
    pub fn last(&self, source: &SourceId) -> Result<Position, PortError> {
        self.locked(Role::Reader, |inner| Ok(position(inner.state.last(source))))
    }

    /// The next `reads` reads of `source` on this handle answer [`PortErrorKind::Unavailable`] and change
    /// nothing. Each call sets the count, and 0 ends it.
    pub fn fail_next_reads(&self, source: &SourceId, reads: u64) {
        self.inner().state.fail_next_reads(source, reads);
    }
}

impl Intake for IntakeLog {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        let role = match self.mutant {
            Some(_) => Role::Writer,
            None => Role::Reader,
        };
        self.locked(role, |inner| {
            let read = inner.state.read(source, after.get(), max);
            if let Some(through) = read.acked {
                inner.append(&frame::ack_frame(source, through), self.durability)?;
            }
            read.answer
        })
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.locked(Role::Writer, |inner| {
            let through = through.get();
            if inner.state.refuses_ack(source, through) {
                let detail = "the acknowledgement lies past the source's last delivery";
                return Err(PortError::new(PortErrorKind::Refused, detail));
            }
            let advances = through > inner.state.acked(source);
            let written = match self.mutant {
                None => advances,
                Some(Mutant::AcksInMemoryOnly) => false,
                Some(_) => true,
            };
            if written {
                inner.append(&frame::ack_frame(source, through), self.durability)?;
            }
            inner.state.ack(source, through);
            Ok(())
        })
    }
}
