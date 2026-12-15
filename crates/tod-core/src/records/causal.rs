//! This module defines stored field types for `Event` and `TraceEntry`. [`deliverer`] identifies an event's delivery
//! origin.

use super::{ComponentName, ComponentVersion, ConnectionId, Event, FaultCode, Key, SourceCursor};

#[derive(serde::Serialize, serde::Deserialize)]
/// `Cause` represents the primary cause of a [`TraceEntry`](super::TraceEntry). Variant order defines the stored
/// representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    Legacy,
    Unrecorded,
    By(Key),
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum DeliveredBy {
    Unrecorded,
    Internal,
    Connection(ConnectionId),
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The class of a failed step's fault. Variant order defines the stored representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultClass {
    InvalidInput,
    Unauthorized,
    DeniedByPolicy,
    NotFound,
    Conflict,
    RateLimited,
    Timeout,
    Unavailable,
    UnknownOutcome,
    InternalFault,
}

#[derive(serde::Serialize, serde::Deserialize)]
/// How a step ended. Variant order defines the stored representation, and `Failed` carries a stable fault
/// code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Failed { class: FaultClass, code: FaultCode },
}

impl Outcome {
    #[must_use]
    pub const fn failed(class: FaultClass, code: FaultCode) -> Self {
        Self::Failed { class, code }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The component that took a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    name: ComponentName,
    version: ComponentVersion,
}

impl Component {
    #[must_use]
    pub const fn new(name: ComponentName, version: ComponentVersion) -> Self {
        Self { name, version }
    }

    #[must_use]
    pub const fn name(&self) -> &ComponentName {
        &self.name
    }

    #[must_use]
    pub const fn version(&self) -> &ComponentVersion {
        &self.version
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deliverer {
    /// The event names this connection in `delivered_by`.
    Recorded(ConnectionId),
    /// `Inferred` identifies the intake connection when `event.delivered_by` is `DeliveredBy::Unrecorded` and
    /// the cursor matches the source in the event's delivery id.
    Inferred(ConnectionId),
    /// The event explicitly records an internal origin.
    Internal,
    /// `event.delivered_by` is `DeliveredBy::Unrecorded`, and the cursor is absent or of another source.
    Uncertain,
}

/// The delivery origin of `event`. `event.delivered_by` takes precedence over `cursor`.
///
/// `cursor` is the stored cursor the caller read for the source of `event.delivery_id`, or `None` where the store
/// holds none.
///
/// `deliverer` returns `Inferred(intake)` when `event.delivered_by` is `DeliveredBy::Unrecorded` and `cursor`
/// matches the source in `event.delivery_id`. Inferring `intake` requires every registered source to belong to
/// the intake connection.
#[must_use]
pub fn deliverer(event: &Event, cursor: Option<&SourceCursor>, intake: &ConnectionId) -> Deliverer {
    match &event.delivered_by {
        DeliveredBy::Connection(id) => Deliverer::Recorded(id.clone()),
        DeliveredBy::Internal => Deliverer::Internal,
        DeliveredBy::Unrecorded => match cursor {
            Some(cursor) if cursor.source == *event.delivery_id.source() => {
                Deliverer::Inferred(intake.clone())
            }
            _ => Deliverer::Uncertain,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{DeliveredBy, Deliverer, deliverer};
    use crate::ports::record_store::{Record, RecordKind};
    use crate::records::form::tests::{LEVEL_1_GOLDENS, hex};
    use crate::records::{ConnectionId, Event, SourceCursor, SourceId, decode};

    #[test]
    fn deliverer_answers_the_stored_value_before_the_cursor() {
        let (kind, shape, golden) = LEVEL_1_GOLDENS[0];
        assert_eq!((kind, shape), (RecordKind::Event, "plain"));
        let Ok(Record::Event(event)) = decode(kind, &hex(golden)) else {
            panic!("the plain level 1 event golden decodes");
        };
        assert_eq!(event.delivered_by, DeliveredBy::Unrecorded);
        let intake = ConnectionId::new("intake").unwrap();
        let cursor = |source: &str| {
            let source = SourceId::new(source).unwrap();
            SourceCursor::new(
                source,
                60_000,
                event.scope,
                event.compartment,
                event.created_at,
            )
        };
        let own = cursor(event.delivery_id.source().as_str());
        let other = cursor("mail");
        let cased = cursor(&event.delivery_id.source().as_str().to_ascii_uppercase());
        assert_ne!(cased.source, own.source);
        let inferred = Deliverer::Inferred(intake.clone());
        assert_eq!(deliverer(&event, Some(&own), &intake), inferred);
        let gateway = ConnectionId::new("gateway").unwrap();
        assert_eq!(
            deliverer(&event, Some(&own), &gateway),
            Deliverer::Inferred(gateway.clone())
        );
        for foreign in [&other, &cased] {
            assert_eq!(
                deliverer(&event, Some(foreign), &intake),
                Deliverer::Uncertain
            );
        }
        assert_eq!(deliverer(&event, None, &intake), Deliverer::Uncertain);
        let internal = Event {
            delivered_by: DeliveredBy::Internal,
            ..event.clone()
        };
        let tracker = ConnectionId::new("tracker").unwrap();
        let named = Event {
            delivered_by: DeliveredBy::Connection(tracker.clone()),
            ..event.clone()
        };
        let recorded = Deliverer::Recorded(tracker);
        let same = Event {
            delivered_by: DeliveredBy::Connection(intake.clone()),
            ..event.clone()
        };
        let recorded_intake = Deliverer::Recorded(intake.clone());
        for handed in [Some(&own), Some(&other), None] {
            assert_eq!(deliverer(&internal, handed, &intake), Deliverer::Internal);
            assert_eq!(deliverer(&named, handed, &intake), recorded);
            assert_eq!(deliverer(&same, handed, &intake), recorded_intake);
        }
        assert_ne!(recorded_intake, inferred);
    }
}
