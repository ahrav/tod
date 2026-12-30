use std::sync::{TryLockError, Weak};

use tod_core::ports::clock::Clock;
use tod_core::records::Timestamp;

use super::Budget;

pub(super) struct Probe(pub(super) Weak<Budget>);

impl Clock for Probe {
    fn now(&self) -> Timestamp {
        let budget = self.0.upgrade().expect("the budget stands");
        let held = matches!(budget.starts.try_lock(), Err(TryLockError::WouldBlock));
        assert!(held, "the clock is read under the budget's lock");
        Timestamp::from_millis(7)
    }
}
