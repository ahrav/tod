//! `FailureBundles` reads one failure bundle: the build that failed, its seed, the invariant it broke and the
//! locations of its artifacts.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::Locator;

/// The key of a failure bundle.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BundleKey(String);

impl BundleKey {
    /// The bundle key `key`.
    #[must_use]
    pub fn new(key: &str) -> Self {
        Self(key.to_owned())
    }
}

/// One failure bundle: its key, the build that failed, the seed that replays it, the invariant it broke and
/// the locations of its artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureBundle {
    key: BundleKey,
    build: String,
    seed: u64,
    invariant: String,
    artifacts: Vec<Locator>,
}

impl FailureBundle {
    /// The bundle `key` of `build`, replayed by `seed`, that broke `invariant`, with its `artifacts`.
    #[must_use]
    pub const fn new(
        key: BundleKey,
        build: String,
        seed: u64,
        invariant: String,
        artifacts: Vec<Locator>,
    ) -> Self {
        Self {
            key,
            build,
            seed,
            invariant,
            artifacts,
        }
    }
}

pub trait FailureBundles: Send + Sync {
    /// `bundle` gives the failure bundle under `key` whole, or `None` for a key the port does not hold.
    /// An adapter that cannot give the whole bundle refuses with a `PortError` and gives no part of it.
    fn bundle(&self, key: &BundleKey) -> Result<Option<FailureBundle>, PortError>;
}

/// Holds each prepared bundle under its key.
#[derive(Debug, Default)]
pub struct InMemoryFailureBundles {
    bundles: Mutex<BTreeMap<BundleKey, FailureBundle>>,
}

impl InMemoryFailureBundles {
    /// `prepare` holds `bundle` under its key, replacing a bundle prepared there before.
    pub fn prepare(&self, bundle: FailureBundle) {
        let mut bundles = self.bundles.lock().unwrap_or_else(PoisonError::into_inner);
        bundles.insert(bundle.key.clone(), bundle);
    }
}

impl FailureBundles for InMemoryFailureBundles {
    fn bundle(&self, key: &BundleKey) -> Result<Option<FailureBundle>, PortError> {
        let bundles = self.bundles.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(bundles.get(key).cloned())
    }
}

/// The suite panics at the first broken rule. The port holds `prepared`, and `unknown` is a key it does not
/// hold. A read consumes nothing, so the prepared bundle reads back again after the unknown key.
pub fn conformance(bundles: &dyn FailureBundles, prepared: &FailureBundle, unknown: &BundleKey) {
    assert_eq!(
        bundles.bundle(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared bundle reads back whole"
    );
    assert_eq!(
        bundles.bundle(unknown),
        Ok(None),
        "an unknown key gives none"
    );
    assert_eq!(
        bundles.bundle(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared bundle reads back again"
    );
}
