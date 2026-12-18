//! `Turns` sends each call to the next of several handles of one log, in turn.

use std::sync::atomic::{AtomicUsize, Ordering};

use tod_core::port_error::PortError;
use tod_core::ports::intake::{Batch, Intake};
use tod_core::records::{Position, SourceId};

use crate::IntakeLog;

pub struct Turns {
    handles: Vec<IntakeLog>,
    next: AtomicUsize,
}

impl Turns {
    /// # Panics
    ///
    /// When `handles` is empty.
    #[must_use]
    pub fn new(handles: Vec<IntakeLog>) -> Self {
        assert!(!handles.is_empty(), "at least one handle");
        Self {
            handles,
            next: AtomicUsize::new(0),
        }
    }

    fn handle(&self) -> &IntakeLog {
        let turn = self.next.fetch_add(1, Ordering::Relaxed);
        &self.handles[turn % self.handles.len()]
    }
}

impl Intake for Turns {
    fn read(&self, source: &SourceId, after: Position, max: usize) -> Result<Batch, PortError> {
        self.handle().read(source, after, max)
    }

    fn ack(&self, source: &SourceId, through: Position) -> Result<(), PortError> {
        self.handle().ack(source, through)
    }
}
