use std::io::Read;

use serde::Deserialize;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId};
use tod_listener_https::{Admission, Answer, Code};

use super::{Endpoints, read, refused, unavailable};
use crate::serve::projects::Project;
use crate::serve::stop::Stop;
use crate::triage::route::{Routed, Source, route};

const KIND_PREFIX: &str = "feed.";

#[derive(Deserialize)]
struct Event {
    v: u64,
    feed: String,
    id: String,
}

pub(crate) fn answer(
    endpoints: &Endpoints,
    project: Option<&Project>,
    admission: &Admission,
    body: &mut dyn Read,
) -> Answer {
    let bytes = match read(admission, body) {
        Ok(bytes) => bytes,
        Err(answer) => return answer,
    };
    let routed = match (project, endpoints.shown.routed) {
        (Some(project), _) => route(&bytes).map(|routed| placed(project, routed, bytes)),
        (None, true) => route(&bytes).map(|routed| (routed.source.id(), routed.arrival)),
        (None, false) => arrival(bytes).map(|arrival| (Source::Held.id(), arrival)),
    };
    let Some((source, arrival)) = routed else {
        return refused();
    };
    let order = endpoints.shown.appending();
    let appended = endpoints.producer.append(&source, &arrival);
    endpoints.shown.fail(&source, failed(&appended));
    drop(order);
    (endpoints.wake)();
    if let Err(error) = appended {
        return unappended(error.kind());
    }
    (endpoints.stops)(Stop::Appended);
    Answer {
        code: Code::Accepted,
        body: br#"{"v":1}"#.to_vec(),
    }
}

fn placed(project: &Project, routed: Routed, body: Vec<u8>) -> (SourceId, Arrival) {
    let Routed { source, arrival } = routed;
    match source {
        Source::Triage => (project.source(), arrival),
        Source::Held => {
            let key = project.held_key(arrival.key());
            let arrival = Arrival::new(key, arrival.kind().clone(), Vec::new(), body);
            (source.id(), arrival)
        }
    }
}

fn failed(appended: &Result<Position, PortError>) -> Option<PortErrorKind> {
    appended.as_ref().err().map(PortError::kind)
}

/// `arrival` requires one UTF-8 JSON object and returns `None` if `v`, `feed`, or `id` appears more than once.
fn arrival(bytes: Vec<u8>) -> Option<Arrival> {
    let event: Event = super::object(&bytes)?;
    if event.v != 1 || event.feed.is_empty() {
        return None;
    }
    let kind = EventKind::new(&format!("{KIND_PREFIX}{}", event.feed)).ok()?;
    let key = DeliveryKey::new(&event.id).ok()?;
    Some(Arrival::new(key, kind, Vec::new(), bytes))
}

/// `unappended` returns HTTP 503 with an empty body for every `PortErrorKind`.
#[must_use]
pub const fn unappended(_: PortErrorKind) -> Answer {
    unavailable()
}

#[cfg(test)]
mod tests {
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::records::Position;

    use super::{failed, unappended};

    #[test]
    fn each_kind_of_a_failed_append_has_its_word() {
        let kinds = [
            (PortErrorKind::Unavailable, "unavailable"),
            (PortErrorKind::Refused, "refused"),
            (PortErrorKind::OutcomeUnknown, "outcome_unknown"),
        ];
        for (kind, word) in kinds {
            let kept = failed(&Err(PortError::new(kind, "x")));
            assert_eq!(kept, Some(kind));
            assert_eq!(kept.map(crate::render::kind), Some(word), "{kind:?}");
        }
        assert_eq!(failed(&Ok(Position::new(1).expect("a position"))), None);
    }

    #[test]
    fn each_kind_of_the_spools_errors_answers_503_with_0_bytes() {
        let kinds = [
            PortErrorKind::Refused,
            PortErrorKind::Unavailable,
            PortErrorKind::OutcomeUnknown,
        ];
        let head =
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        for kind in kinds {
            assert_eq!(unappended(kind).bytes(), head, "{kind:?}");
        }
    }
}
