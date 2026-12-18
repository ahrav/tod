//! `Reopening` opens the log anew for each call, so each call reads what the file holds.

use std::path::{Path, PathBuf};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Batch, Intake};
use tod_core::records::{Position, SourceId};

use crate::mutant::Mutant;
use crate::{Durability, IntakeLog};

pub struct Reopening {
    path: PathBuf,
    durability: Durability,
    mutant: Option<Mutant>,
}

impl Reopening {
    #[must_use]
    pub fn new(path: &Path, durability: Durability) -> Self {
        Self {
            path: path.to_owned(),
            durability,
            mutant: None,
        }
    }

    /// `broken` opens the variant `mutant` of the adapter for each call.
    #[cfg(feature = "mutants")]
    #[must_use]
    pub fn broken(path: &Path, durability: Durability, mutant: Mutant) -> Self {
        Self {
            path: path.to_owned(),
            durability,
            mutant: Some(mutant),
        }
    }

    fn open(&self) -> Result<IntakeLog, PortError> {
        IntakeLog::opened(&self.path, self.durability, self.mutant)
            .map_err(|error| PortError::new(PortErrorKind::Unavailable, &error.to_string()))
    }

    /// `push` appends one delivery through a handle of its own.
    ///
    /// # Errors
    ///
    /// [`PortErrorKind::Unavailable`] where the open fails, and the errors of [`IntakeLog::push`].
    pub fn push(&self, source: &SourceId, arrival: Arrival) -> Result<Position, PortError> {
        self.open()?.push(source, arrival)
    }
}

impl Intake for Reopening {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        self.open()?.read(source, after, max)
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.open()?.ack(source, through)
    }
}
