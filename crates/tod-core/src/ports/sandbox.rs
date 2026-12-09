//! `Sandbox` submits a command to an isolated environment under the wake's correlation id, and a repeat under
//! that id runs nothing.

use std::collections::BTreeSet;
use std::sync::Mutex;

pub use super::runner::Submitted;

use super::runner::{accept, submits_once};
use crate::port_error::PortError;
use crate::records::CorrelationId;

pub trait Sandbox: Send + Sync {
    /// `submit` runs `command` under `correlation`, the wake's correlation id. A repeat under the same id returns
    /// `Duplicate` and runs nothing, whatever bytes it carries.
    fn submit(&self, correlation: CorrelationId, command: &[u8]) -> Result<Submitted, PortError>;
}

/// Keeps each correlation id it has accepted.
#[derive(Debug, Default)]
pub struct InMemorySandbox {
    accepted: Mutex<BTreeSet<CorrelationId>>,
}

impl Sandbox for InMemorySandbox {
    fn submit(&self, correlation: CorrelationId, _command: &[u8]) -> Result<Submitted, PortError> {
        Ok(accept(&self.accepted, correlation))
    }
}

/// The suite panics at the first broken rule. `commands` are two distinct commands the sandbox accepts. It submits only under
/// correlation ids it mints from `run`, so a caller over a shared adapter passes a fresh `run` for each call.
pub fn conformance(sandbox: &dyn Sandbox, commands: [&[u8]; 2], run: u64) {
    submits_once(
        &|correlation, n| sandbox.submit(correlation, commands[n]),
        run,
    );
}
