//! `ModelAccess` submits a request to a model under the correlation id of the wait that its answer settles;
//! `Submitted` states the repeat rule.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeSet;
use std::sync::Mutex;

pub use super::runner::Submitted;

use super::runner::{accept, submits_once};
use crate::port_error::PortError;
use crate::records::CorrelationId;

pub trait ModelAccess: Send + Sync {
    /// `submit` sends `request` to the model under `correlation` and returns without waiting for the answer;
    /// see `Submitted` for the repeat rule and how the answer arrives.
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError>;
}

/// Keeps each correlation id it has accepted.
#[derive(Debug, Default)]
pub struct InMemoryModelAccess {
    accepted: Mutex<BTreeSet<CorrelationId>>,
}

impl ModelAccess for InMemoryModelAccess {
    fn submit(&self, correlation: CorrelationId, _request: &[u8]) -> Result<Submitted, PortError> {
        Ok(accept(&self.accepted, correlation))
    }
}

/// The suite panics at the first broken rule. `requests` are two distinct requests a model accepts. It submits
/// only under correlation ids it mints from `run`, so a caller over a shared adapter passes a fresh `run` for
/// each call. It checks `New` and `Duplicate` on calls that answer `Ok`, made in sequence, by their replies
/// alone. It leaves unchecked what a failed call leaves, a retry after `OutcomeUnknown`, that a `New` starts
/// the work and that a `Duplicate` starts nothing. It leaves accepted the first submission under each of the
/// three ids the shared check mints.
pub fn conformance(model: &dyn ModelAccess, requests: [&[u8]; 2], run: u64) {
    submits_once(
        &|correlation, request| model.submit(correlation, request),
        requests,
        run,
    );
}
