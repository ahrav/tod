use std::io::Read;

use serde::Deserialize;
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind};
use tod_listener_https::{Admission, Answer, Code};

use super::{Endpoints, read, refused, unavailable};
use crate::serve::setup::source;
use crate::serve::stop::Stop;

/// The `feed.` prefix uses five bytes of the `EventKind::MAX_LEN` budget.
pub const FEED_BYTES: usize = EventKind::MAX_LEN - KIND_PREFIX.len();

const KIND_PREFIX: &str = "feed.";

#[derive(Deserialize)]
struct Event {
    v: u64,
    feed: String,
    id: String,
}

pub fn answer(endpoints: &Endpoints, admission: &Admission, body: &mut dyn Read) -> Answer {
    let Some(bytes) = read(admission, body) else {
        return refused();
    };
    let Some(arrival) = arrival(bytes) else {
        return refused();
    };
    if let Err(error) = endpoints.producer.append(&source(), &arrival) {
        return unappended(error.kind());
    }
    (endpoints.wake)();
    (endpoints.stops)(Stop::Appended);
    Answer {
        code: Code::Accepted,
        body: br#"{"v":1}"#.to_vec(),
    }
}

/// `arrival` requires one UTF-8 JSON object and returns `None` if `v`, `feed`, or `id` appears more than once.
fn arrival(bytes: Vec<u8>) -> Option<Arrival> {
    let text = std::str::from_utf8(&bytes).ok()?;
    if !text.trim_start().starts_with('{') {
        return None;
    }
    let event: Event = serde_json::from_str(text).ok()?;
    if event.v != 1 || event.feed.is_empty() || event.feed.len() > FEED_BYTES {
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
