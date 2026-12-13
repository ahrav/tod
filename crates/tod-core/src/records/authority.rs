//! The authority value of a scope.

use std::collections::BTreeSet;

use super::{CompartmentId, DestinationId};

#[derive(serde::Serialize, serde::Deserialize)]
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

    pub fn publish_set(&self) -> impl Iterator<Item = &DestinationId> {
        self.publish.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::Authority;
    use crate::records::{CompartmentId, DestinationId, ScopeId, Timestamp};

    fn compartment(draw: u128) -> CompartmentId {
        CompartmentId::of(ScopeId::mint(Timestamp::from_millis(1), draw).unwrap())
    }

    fn destination(name: &str) -> DestinationId {
        DestinationId::new(name).unwrap()
    }

    #[test]
    fn builders_grant_exactly_what_they_add() {
        let (first, second, never) = (compartment(1), compartment(2), compartment(3));
        let (tracker, mail) = (destination("tracker"), destination("mail"));
        let empty = Authority::empty();
        assert!(!empty.can_read(first) && !empty.can_publish(&tracker));
        let read_only = Authority::empty().with_read(first);
        assert!(read_only.can_read(first) && !read_only.can_publish(&tracker));
        let publish_only = Authority::empty().with_publish(tracker.clone());
        assert!(publish_only.can_publish(&tracker) && !publish_only.can_read(first));
        let granted = empty
            .with_publish(tracker.clone())
            .with_read(first)
            .with_publish(mail.clone())
            .with_read(second);
        assert!(granted.can_read(first) && granted.can_read(second) && !granted.can_read(never));
        assert!(granted.can_publish(&tracker) && granted.can_publish(&mail));
        assert!(!granted.can_publish(&destination("Tracker")));
        assert!(!granted.can_publish(&destination("pager")));
        let listed: Vec<&DestinationId> = granted.publish_set().collect();
        assert_eq!(
            listed,
            [&mail, &tracker],
            "the publish set of grants added as tracker, then mail"
        );
        assert_eq!(read_only.publish_set().next(), None);
        assert_eq!(Authority::empty().publish_set().next(), None);
        let reordered = Authority::empty()
            .with_read(second)
            .with_read(first)
            .with_read(second)
            .with_publish(mail.clone())
            .with_publish(tracker.clone())
            .with_publish(mail);
        assert_eq!(granted, reordered);
    }
}
