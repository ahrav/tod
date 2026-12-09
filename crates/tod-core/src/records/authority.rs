//! The authority value of a scope.

use std::collections::BTreeSet;

use super::{CompartmentId, DestinationId};

/// What a scope grants: a read set of compartments and a publish set of destinations. It starts empty and
/// grows by its builders.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Authority {
    read: BTreeSet<CompartmentId>,
    publish: BTreeSet<DestinationId>,
}

impl Authority {
    /// The authority that grants nothing.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            read: BTreeSet::new(),
            publish: BTreeSet::new(),
        }
    }

    /// This authority with `compartment` added to its read set.
    #[must_use]
    pub fn with_read(mut self, compartment: CompartmentId) -> Self {
        self.read.insert(compartment);
        self
    }

    /// This authority with `destination` added to its publish set.
    #[must_use]
    pub fn with_publish(mut self, destination: DestinationId) -> Self {
        self.publish.insert(destination);
        self
    }

    /// Whether the read set holds `compartment`.
    #[must_use]
    pub fn can_read(&self, compartment: CompartmentId) -> bool {
        self.read.contains(&compartment)
    }

    /// Whether the publish set holds `destination`.
    #[must_use]
    pub fn can_publish(&self, destination: &DestinationId) -> bool {
        self.publish.contains(destination)
    }
}

#[cfg(test)]
mod tests {
    use super::Authority;
    use crate::records::{CompartmentId, DestinationId, ScopeId, Timestamp};

    #[test]
    fn builders_grant_exactly_what_they_add() {
        let kept = CompartmentId::of(ScopeId::mint(Timestamp::from_millis(1), 1));
        let other = CompartmentId::of(ScopeId::mint(Timestamp::from_millis(1), 2));
        let tracker = DestinationId::new("tracker").unwrap();
        let empty = Authority::empty();
        assert!(!empty.can_read(kept) && !empty.can_publish(&tracker));
        let granted = empty.with_read(kept).with_publish(tracker.clone());
        assert!(granted.can_read(kept) && !granted.can_read(other));
        assert!(granted.can_publish(&tracker));
        assert!(!granted.can_publish(&DestinationId::new("mail").unwrap()));
    }
}
