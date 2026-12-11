//! `Secrets` reads a named secret of a scope.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::ScopeId;

/// A secret's bytes. `Debug` shows no byte of them. Equality compares the bytes in time that depends on them and
/// serves suites and tests alone: no code compares a secret with outside input through `==`. The type has no other
/// comparison yet; the first code that checks outside input against a secret adds one whose time depends on
/// neither value's bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    /// The secret whose bytes are `bytes`.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

pub trait Secrets: Send + Sync {
    /// `get` gives the secret set under `name` in `scope`, or `None` where that scope holds no such name.
    fn get(&self, scope: ScopeId, name: &str) -> Result<Option<Secret>, PortError>;
}

/// Holds each secret under its scope and name.
#[derive(Debug, Default)]
pub struct InMemorySecrets {
    secrets: Mutex<BTreeMap<(ScopeId, String), Secret>>,
}

impl InMemorySecrets {
    /// `set` holds `secret` under `name` in `scope`, replacing a secret set there before.
    pub fn set(&self, scope: ScopeId, name: &str, secret: Secret) {
        let mut secrets = self.secrets.lock().unwrap_or_else(PoisonError::into_inner);
        secrets.insert((scope, name.to_owned()), secret);
    }
}

impl Secrets for InMemorySecrets {
    fn get(&self, scope: ScopeId, name: &str) -> Result<Option<Secret>, PortError> {
        let secrets = self.secrets.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(secrets.get(&(scope, name.to_owned())).cloned())
    }
}

/// The suite panics at the first broken rule. The caller has set `secret` under `name` in `scope`; `unset` is a
/// name that `scope` holds no secret under, and `other` is a scope that holds no secret under `name`. One call
/// reads one set name, so a caller runs the suite for two names that stay set at once in one scope to two
/// different secrets, passing on each call the secret of the name it reads, as the in-memory case does. A suite
/// call that reads two set names needs a further parameter and is left to the first real secrets adapter's
/// ticket.
pub fn conformance(
    secrets: &dyn Secrets,
    scope: ScopeId,
    [name, unset]: [&str; 2],
    secret: &Secret,
    other: ScopeId,
) {
    assert_ne!(name, unset, "the caller passes two distinct names");
    assert_eq!(
        secrets.get(scope, name),
        Ok(Some(secret.clone())),
        "a set secret reads back in its scope"
    );
    assert_eq!(
        secrets.get(scope, unset),
        Ok(None),
        "a name not set in a scope is absent there"
    );
    assert_eq!(
        secrets.get(other, name),
        Ok(None),
        "a name set in one scope is absent in another"
    );
    assert_eq!(
        secrets.get(scope, name),
        Ok(Some(secret.clone())),
        "a set secret reads back again"
    );
}
