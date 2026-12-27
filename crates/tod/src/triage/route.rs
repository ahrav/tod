use serde::Deserialize;
use tod_core::ports::failure_bundles::finding;
use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, SourceId, SubjectId};

use super::envelope::{Typed, decode, object};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Triage,
    /// When `sort` returns `Sorted::Held`, `route` selects `Source::Held` and creates an `Arrival` with an empty
    /// subject list.
    Held,
}

impl Source {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Triage => "triage",
            Self::Held => "intake",
        }
    }

    #[must_use]
    pub fn id(self) -> SourceId {
        SourceId::new(self.name()).expect("the source's name is valid")
    }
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

/// `route` must check `v`, `feed` and `id` in the same order as `arrival` in
/// `crates/tod/src/serve/endpoints/intake.rs`.
///
/// `route` must return `None` exactly when `arrival` returns `None` for the same body.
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

/// `sort` returns `Sorted::Empty` for an empty payload.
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
        let members = r#""v":1,"task":"t","correlation_id":"c","subjects":["s"]"#;
        let named = body.replacen(r#""v":1"#, members, 1);
        routes(&named, Source::Triage, "run-7/1", "feed.dst", &[found()]);
    }

    #[test]
    fn the_sender_s_whole_form_is_stored_to_its_last_byte() {
        let twice = BUNDLE.replacen(r#""host":7"#, r#""host":7,"host":[8]"#, 1);
        let members = r#""v":1,"port":"p","source":"s","at":1,"at":"t""#;
        let whole = envelope("dst", "run-7/1", &twice).replacen(r#""v":1"#, members, 1);
        let sent = whole + " \t\r\n";
        routes(&sent, Source::Triage, "run-7/1", "feed.dst", &[found()]);
    }

    #[test]
    fn the_key_is_the_id_as_it_was_sent() {
        let body = envelope("dst", r" Run\u002d7\/1 E\u0301 \u00c9 ", "null");
        let key = " Run-7/1 E\u{301} \u{c9} ";
        routes(&body, Source::Triage, key, "feed.dst", &[]);
    }

    #[test]
    fn a_value_nested_100_000_deep_changes_no_route() {
        for depth in [129, 100_000] {
            let deep = "[".repeat(depth) + &"]".repeat(depth);
            let source = |body: &str| route(body.as_bytes()).map(|routed| routed.source);
            let sent = format!(r#""v":1,"sent":{deep}"#);
            let whole = envelope("dst", "run-7/1", BUNDLE).replacen(r#""v":1"#, &sent, 1);
            assert_eq!(source(&whole), Some(Source::Triage), "{depth}");
            let other = envelope("issue", "run-7/1", &deep);
            assert_eq!(source(&other), Some(Source::Held), "{depth}");
        }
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
        for value in [r#""build-7""#, "7", "true", "[]"] {
            let body = envelope("dst", "run-7/1", value);
            routes(&body, Source::Held, "run-7/1", "feed.dst", &[]);
        }
    }

    #[test]
    fn a_body_the_door_refuses_has_no_route() {
        let whole = envelope("dst", "run-7/1", BUNDLE);
        let refused = [
            String::new(),
            whole.replacen(r#""id":"run-7/1","#, "", 1),
            whole.replacen(r#""v":1"#, r#""v":2"#, 1),
            whole.replacen(r#""v":1"#, r#""v":0"#, 1),
        ];
        for body in refused {
            assert_eq!(route(body.as_bytes()), None, "{body}");
        }
        assert_eq!(sort(b""), Sorted::Empty);
    }

    #[test]
    fn a_feed_or_an_id_outside_its_form_has_no_route() {
        let (feed, id) = ("a".repeat(60), "i".repeat(257));
        let refused = [
            envelope("", "run-7/1", "null"),
            envelope("Dst", "run-7/1", "null"),
            envelope(&feed, "run-7/1", "null"),
            envelope("dst", "", "null"),
            envelope("dst", &id, "null"),
        ];
        for body in refused {
            assert_eq!(route(body.as_bytes()), None, "{body}");
        }
        let (feed, id) = (&feed[1..], &id[1..]);
        let longest = envelope(feed, id, "null");
        routes(&longest, Source::Held, id, &format!("feed.{feed}"), &[]);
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
