use std::io::Read;

use serde::Deserialize;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind};
use tod_listener_https::{Admission, Answer, Code};

use super::{Endpoints, read, refused, unavailable};
use crate::serve::setup::source;
use crate::serve::stop::Stop;

const KIND_PREFIX: &str = "feed.";

#[derive(Deserialize)]
struct Event {
    v: u64,
    feed: String,
    id: String,
}

pub(crate) fn answer(endpoints: &Endpoints, admission: &Admission, body: &mut dyn Read) -> Answer {
    let bytes = match read(admission, body) {
        Ok(bytes) => bytes,
        Err(answer) => return answer,
    };
    let Some(arrival) = arrival(bytes) else {
        return refused();
    };
    let order = endpoints.shown.appending();
    let appended = endpoints.producer.append(&source(), &arrival);
    endpoints
        .shown
        .append_failed
        .store(appended.is_err(), std::sync::atomic::Ordering::Relaxed);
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
    use tod_core::port_error::PortErrorKind;

    use super::unappended;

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
