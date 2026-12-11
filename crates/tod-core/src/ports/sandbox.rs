//! `Sandbox` submits a command to an isolated environment under the correlation id of the wait that its result
//! settles; `Submitted` states the repeat rule.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeSet;
use std::sync::Mutex;

pub use super::runner::Submitted;

use super::runner::{accept, submits_once};
use crate::port_error::PortError;
use crate::records::CorrelationId;

pub trait Sandbox: Send + Sync {
    /// `submit` runs `command` under `correlation` and returns without waiting for the result; see `Submitted`
    /// for the repeat rule and how the result arrives.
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

/// The suite panics at the first broken rule. `commands` are two distinct commands the sandbox accepts. It
/// submits only under correlation ids it mints from `run`, so a caller over a shared adapter passes a fresh
/// `run` for each call. It checks `New` and `Duplicate` on calls that answer `Ok`, made in sequence, by their
/// replies alone. It leaves unchecked what a failed call leaves, a retry after `OutcomeUnknown`, that a `New`
/// starts the work and that a `Duplicate` starts nothing. It leaves accepted the first submission under each of
/// the three ids the shared check mints.
pub fn conformance(sandbox: &dyn Sandbox, commands: [&[u8]; 2], run: u64) {
    submits_once(
        &|correlation, command| sandbox.submit(correlation, command),
        commands,
        run,
    );
}
