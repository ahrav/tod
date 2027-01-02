//! `Tracker` reads one item of a work tracker: its state, its labels and its comments.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;

/// The tracker's own key of an item.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemKey(String);

impl ItemKey {
    /// The item key `key`.
    #[must_use]
    pub fn new(key: &str) -> Self {
        Self(key.to_owned())
    }
}

/// One item: its key, its state, its labels and its comments in the order the tracker holds them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    key: ItemKey,
    state: String,
    labels: Vec<String>,
    comments: Vec<String>,
}

impl Item {
    /// The item `key` in `state` with `labels` and `comments`.
    #[must_use]
    pub const fn new(
        key: ItemKey,
        state: String,
        labels: Vec<String>,
        comments: Vec<String>,
    ) -> Self {
        Self {
            key,
            state,
            labels,
            comments,
        }
    }
}

pub trait Tracker: Send + Sync {
    /// `item` gives the item under `key` whole, or `None` for a key the tracker does not hold.
    /// An adapter that cannot give the whole item refuses with a `PortError` and gives no part of it.
    fn item(&self, key: &ItemKey) -> Result<Option<Item>, PortError>;
}

/// Holds each prepared item under its key.
#[derive(Debug, Default)]
pub struct InMemoryTracker {
    items: Mutex<BTreeMap<ItemKey, Item>>,
}

impl InMemoryTracker {
    /// `prepare` holds `item` under its key, replacing an item prepared there before.
    pub fn prepare(&self, item: Item) {
        let mut items = self.items.lock().unwrap_or_else(PoisonError::into_inner);
        items.insert(item.key.clone(), item);
    }
}

impl Tracker for InMemoryTracker {
    fn item(&self, key: &ItemKey) -> Result<Option<Item>, PortError> {
        let items = self.items.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(items.get(key).cloned())
    }
}

/// The suite panics at the first broken rule. The tracker holds `prepared`, and `unknown` is a key it does not
/// hold. A read consumes nothing, so the prepared item reads back again after the unknown key.
pub fn conformance(tracker: &dyn Tracker, prepared: &Item, unknown: &ItemKey) {
    assert_eq!(
        tracker.item(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared item reads back whole"
    );
    assert_eq!(tracker.item(unknown), Ok(None), "an unknown key gives none");
    assert_eq!(
        tracker.item(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared item reads back again"
    );
}
