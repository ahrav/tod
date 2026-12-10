//! `VersionControl` reads one change under review: its repository, the commit it proposes and its reviews.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::CommitId;

/// The port's own key of a change under review, unique across the repositories the port reads.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChangeKey(String);

impl ChangeKey {
    /// The change key `key`.
    #[must_use]
    pub fn new(key: &str) -> Self {
        Self(key.to_owned())
    }
}

/// One change under review: its key, its repository, the commit it proposes and its reviews in the order the
/// repository holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    key: ChangeKey,
    repository: String,
    commit: CommitId,
    reviews: Vec<String>,
}

impl Change {
    /// The change `key` of `repository` that proposes `commit`, with `reviews`.
    #[must_use]
    pub const fn new(
        key: ChangeKey,
        repository: String,
        commit: CommitId,
        reviews: Vec<String>,
    ) -> Self {
        Self {
            key,
            repository,
            commit,
            reviews,
        }
    }
}

pub trait VersionControl: Send + Sync {
    /// `change` gives the change under review under `key` whole, or `None` for a key the port does not hold.
    /// An adapter that cannot give the whole change refuses with a `PortError` and gives no part of it.
    fn change(&self, key: &ChangeKey) -> Result<Option<Change>, PortError>;
}

/// Holds each prepared change under its key.
#[derive(Debug, Default)]
pub struct InMemoryVersionControl {
    changes: Mutex<BTreeMap<ChangeKey, Change>>,
}

impl InMemoryVersionControl {
    /// `prepare` holds `change` under its key, replacing a change prepared there before.
    pub fn prepare(&self, change: Change) {
        let mut changes = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        changes.insert(change.key.clone(), change);
    }
}

impl VersionControl for InMemoryVersionControl {
    fn change(&self, key: &ChangeKey) -> Result<Option<Change>, PortError> {
        let changes = self.changes.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(changes.get(key).cloned())
    }
}

/// The suite panics at the first broken rule. The port holds `prepared`, and `unknown` is a key it does not
/// hold. A read consumes nothing, so the prepared change reads back again after the unknown key.
pub fn conformance(version_control: &dyn VersionControl, prepared: &Change, unknown: &ChangeKey) {
    assert_eq!(
        version_control.change(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared change reads back whole"
    );
    assert_eq!(
        version_control.change(unknown),
        Ok(None),
        "an unknown key gives none"
    );
    assert_eq!(
        version_control.change(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared change reads back again"
    );
}
