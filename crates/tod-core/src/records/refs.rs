//! What a task serves, what evidence and payloads point to, and a failed intake read.

use super::{ContentHash, EventId, Locator, SubjectId, Timestamp, TraceId};
use crate::port_error::PortError;

#[derive(serde::Serialize, serde::Deserialize)]
/// What a task serves: its scope's goal, or a finding, which is a subject of kind `finding`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Serves {
    /// The goal of the task's scope.
    Goal,
    /// The finding with this subject id.
    Finding(SubjectId),
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A typed reference to a piece of evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EvidenceRef {
    /// An inbox event.
    Event(EventId),
    /// A trace entry.
    Trace(TraceId),
    /// A blob, by the hash of its bytes.
    Blob(ContentHash),
}

#[derive(serde::Serialize, serde::Deserialize)]
/// Where a payload's bytes are.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PayloadRef {
    /// A blob of the blob store, by the hash of its bytes.
    Stored(ContentHash),
    /// Bytes held elsewhere that can be fetched again from `locator`; `hash` is the hash of those bytes, so a
    /// fetch can be checked.
    Fetchable {
        /// Where the bytes can be fetched.
        locator: Locator,
        /// The hash of the bytes.
        hash: ContentHash,
    },
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A failed intake read: the store's time of the read and why it failed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IntakeFailure {
    at: Timestamp,
    reason: PortError,
}

impl IntakeFailure {
    /// The read at store time `at` failed with `reason`.
    #[must_use]
    pub const fn new(at: Timestamp, reason: PortError) -> Self {
        Self { at, reason }
    }

    /// The store's time of the failed read.
    #[must_use]
    pub const fn at(&self) -> Timestamp {
        self.at
    }

    /// Why the read failed.
    #[must_use]
    pub const fn reason(&self) -> &PortError {
        &self.reason
    }
}

#[cfg(test)]
mod tests {
    use super::IntakeFailure;
    use crate::port_error::{PortError, PortErrorKind};
    use crate::records::Timestamp;

    #[test]
    fn intake_failure_keeps_its_time_and_reason() {
        for (millis, kind, detail) in [
            (1_700_000_000_123, PortErrorKind::Unavailable, "source busy"),
            (42, PortErrorKind::OutcomeUnknown, "reply lost"),
        ] {
            let failure =
                IntakeFailure::new(Timestamp::from_millis(millis), PortError::new(kind, detail));
            assert_eq!(failure.at(), Timestamp::from_millis(millis));
            assert_eq!(failure.reason(), &PortError::new(kind, detail));
        }
    }
}
