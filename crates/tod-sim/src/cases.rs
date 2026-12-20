//! The list of the rig's cases, each a name, the invariant it gives evidence for, and its run.

use crate::report::Case;
use crate::scenarios::{authority, bound, burst, refusals, replies, strays, tasks, waits};

#[must_use]
pub fn all() -> Vec<Case> {
    [
        burst::cases(),
        tasks::cases(),
        waits::cases(),
        authority::cases(),
        bound::cases(),
        strays::cases(),
        refusals::cases(),
        replies::cases(),
    ]
    .concat()
}
