use serde::Deserialize;
use tod_core::ports::failure_bundles::finding;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, SubjectId};

use super::envelope::{Typed, decode, object};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Triage,
    Held,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routed {
    pub source: Source,
    pub arrival: Arrival,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sorted {
    Bundle(SubjectId),
    Empty,
    Held,
}

#[derive(Deserialize)]
struct Event {
    v: u64,
    feed: String,
    id: String,
}

#[must_use]
pub fn route(body: &[u8]) -> Option<Routed> {
    let event: Event = object(body)?;
    if event.v != 1 || event.feed.is_empty() {
        return None;
    }
    let kind = EventKind::new(&format!("feed.{}", event.feed)).ok()?;
    let key = DeliveryKey::new(&event.id).ok()?;
    let (source, subjects) = match sort(body) {
        Sorted::Bundle(finding) => (Source::Triage, vec![finding]),
        Sorted::Empty => (Source::Triage, Vec::new()),
        Sorted::Held => (Source::Held, Vec::new()),
    };
    let arrival = Arrival::new(key, kind, subjects, body.to_vec());
    Some(Routed { source, arrival })
}

#[must_use]
pub fn sort(payload: &[u8]) -> Sorted {
    match decode(payload) {
        Typed::Bundle {
            build,
            seed,
            invariant,
            ..
        } => finding(&build, seed, &invariant).map_or(Sorted::Held, Sorted::Bundle),
        Typed::Empty => Sorted::Empty,
        Typed::Neither => Sorted::Held,
    }
}

#[cfg(test)]
mod tests {
    use tod_core::ports::failure_bundles::finding;
    use tod_core::ports::intake::Arrival;
    use tod_core::records::{DeliveryKey, EventKind, SubjectId};

    use super::{Routed, Sorted, Source, route, sort};

    const BUNDLE: &str =
        r#"{"seed":300, "build":"build-7","invariant":"i2","artifacts":["a/b"],"host":7}"#;

    fn envelope(feed: &str, id: &str, body: &str) -> String {
        format!(r#" {{"v":1,"feed":"{feed}","id":"{id}","body":{body}}}"#)
    }

    fn found() -> SubjectId {
        finding("build-7", 300, "i2").unwrap()
    }

    #[track_caller]
    fn routes(body: &str, source: Source, key: &str, kind: &str, subjects: &[SubjectId]) {
        let key = DeliveryKey::new(key).unwrap();
        let kind = EventKind::new(kind).unwrap();
        let arrival = Arrival::new(key, kind, subjects.to_vec(), body.as_bytes().to_vec());
        let routed = Some(Routed { source, arrival });
        assert_eq!(route(body.as_bytes()), routed, "{body}");
    }

    #[test]
    fn a_bundle_goes_to_the_triage_source_under_its_finding() {
        let body = envelope("dst", r"run\u002d7\/1", BUNDLE);
        routes(&body, Source::Triage, "run-7/1", "feed.dst", &[found()]);
        assert_eq!(sort(body.as_bytes()), Sorted::Bundle(found()));
    }

    #[test]
    fn two_deliveries_of_one_finding_keep_their_own_keys() {
        for key in ["run-7/1", "run-7/2"] {
            let body = envelope("dst", key, BUNDLE);
            routes(&body, Source::Triage, key, "feed.dst", &[found()]);
        }
    }

    #[test]
    fn an_empty_delivery_goes_to_the_triage_source_with_no_subject() {
        let body = envelope("dst", "run-7/1", "null");
        routes(&body, Source::Triage, "run-7/1", "feed.dst", &[]);
    }

    #[test]
    fn every_other_envelope_goes_to_the_held_source_with_no_subject() {
        let untyped = envelope("dst", "run-7/1", r#"{"build":"build-7"}"#);
        routes(&untyped, Source::Held, "run-7/1", "feed.dst", &[]);
        let bodiless = r#"{"v":1,"feed":"dst","id":"run-7/1"}"#;
        routes(bodiless, Source::Held, "run-7/1", "feed.dst", &[]);
        let issue = envelope("issue", "run-7/1", BUNDLE);
        routes(&issue, Source::Held, "run-7/1", "feed.issue", &[]);
    }

    #[test]
    fn a_body_the_door_refuses_has_no_route() {
        let whole = envelope("dst", "run-7/1", BUNDLE);
        let refused = [
            String::new(),
            whole.replacen(r#""id":"run-7/1","#, "", 1),
            whole.replacen(r#""v":1"#, r#""v":2"#, 1),
        ];
        for body in refused {
            assert_eq!(route(body.as_bytes()), None, "{body}");
        }
        assert_eq!(sort(b""), Sorted::Empty);
    }

    #[test]
    fn a_member_of_the_door_that_stands_twice_has_no_route() {
        let whole = envelope("dst", "run-7/1", BUNDLE);
        routes(&whole, Source::Triage, "run-7/1", "feed.dst", &[found()]);
        let twice = [
            (r#""v":1,"#, r#""v":1,"v":1,"#),
            (r#""feed":"dst","#, r#""feed":"issue","feed":"dst","#),
            (r#""id":"run-7/1","#, r#""id":"run-7/2","id":"run-7/1","#),
        ];
        for (once, twice) in twice {
            let body = whole.replacen(once, twice, 1);
            assert_eq!(route(body.as_bytes()), None, "{body}");
        }
    }
}
