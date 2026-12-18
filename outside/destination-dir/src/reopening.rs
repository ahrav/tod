//! A destination that opens a new handle on the directory for each call, as a process that starts for each
//! call does.

use std::path::{Path, PathBuf};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::destination::Destination;
use tod_core::records::{Operation, Receipt};

use crate::{DirDestination, Durability};

#[derive(Debug)]
pub struct Reopening {
    root: PathBuf,
    durability: Durability,
}

impl Reopening {
    #[must_use]
    pub fn new(root: &Path, durability: Durability) -> Self {
        Self {
            root: root.to_owned(),
            durability,
        }
    }

    fn open(&self) -> Result<DirDestination, PortError> {
        DirDestination::open(&self.root, self.durability).map_err(|error| {
            PortError::new(
                PortErrorKind::Unavailable,
                &format!("open of the directory: {error}"),
            )
        })
    }
}

impl Destination for Reopening {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.open()?.deliver(operation, payload)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.open()?.lookup(operation)
    }
}
