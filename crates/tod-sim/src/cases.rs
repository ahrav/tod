//! The list of the rig's cases, each a name, the invariant it gives evidence for, and its run.

use crate::report::Case;
use crate::scenarios::{burst, tasks, waits};

/// The cases of the three scenario files, `burst`, `tasks` and `waits`, in that order.
#[must_use]
pub fn all() -> Vec<Case> {
    [burst::cases(), tasks::cases(), waits::cases()].concat()
}
