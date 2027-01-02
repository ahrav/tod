//! `decode` types the bytes of a stored delivery by the members `v`, `feed` and `body` of the feed's envelope.

use std::fmt;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{DeserializeOwned, Error, MapAccess, SeqAccess, Unexpected, Visitor};
use serde::{Deserialize, Deserializer};
use tod_core::ports::failure_bundles::{MAX_ARTIFACTS, MAX_BUILD_LEN, MAX_INVARIANT_LEN};
use tod_core::records::Locator;

use super::hands::{EVIDENCE_MAX, digits};

/// The feed word of failure bundles.
const FEED: &str = "dst";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    Bundle {
        build: String,
        seed: u64,
        invariant: String,
        artifacts: Vec<Locator>,
    },
    /// Zero bytes, or an envelope whose `v` is 1, `feed` is `dst` and `body` is `null`, each standing once.
    Empty,
    Neither,
}

/// `decode` ignores unknown members, `id` among them, and returns `Typed::Neither` where a member it reads is
/// absent or stands twice.
///
/// If `decode` assigns a different build, seed or invariant to the same payload, `finding` gives that payload a
/// different id: `docs/decisions/521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`.
#[must_use]
pub fn decode(payload: &[u8]) -> Typed {
    if payload.is_empty() {
        return Typed::Empty;
    }
    match object::<Envelope>(payload) {
        Some(Envelope { v: 1, feed, body }) if feed == FEED => match body {
            None => Typed::Empty,
            Some(body) => body.typed().unwrap_or(Typed::Neither),
        },
        _ => Typed::Neither,
    }
}

#[derive(Deserialize)]
struct Holding<T> {
    body: T,
}

/// `evidence` gives the failed run's print from a payload that `decode` types as a bundle.
#[must_use]
pub fn evidence(payload: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Evidence {
        evidence: String,
    }
    let text = held::<Evidence>(payload)?.evidence;
    (1..=EVIDENCE_MAX).contains(&text.len()).then_some(text)
}

/// `binary` gives the hash of the simulation's binary that failed, from a payload that `decode` types as a bundle.
#[must_use]
pub fn binary(payload: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Binary {
        binary: String,
    }
    let text = held::<Binary>(payload)?.binary;
    digits(&text).then_some(text)
}

fn held<T: DeserializeOwned>(payload: &[u8]) -> Option<T> {
    let bundle = matches!(decode(payload), Typed::Bundle { .. });
    let held = bundle.then(|| object::<Holding<T>>(payload))?;
    held.map(|held| held.body)
}

pub(crate) fn object<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let text = std::str::from_utf8(bytes).ok()?;
    if !text.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str(text).ok()
}

#[derive(Deserialize)]
struct Envelope {
    v: u64,
    feed: String,
    #[serde(deserialize_with = "null_or_object")]
    body: Option<Body>,
}

#[derive(Deserialize)]
struct Body {
    build: String,
    #[serde(deserialize_with = "seed")]
    seed: u64,
    invariant: String,
    #[serde(deserialize_with = "artifacts")]
    artifacts: Vec<Locator>,
}

impl Body {
    fn typed(self) -> Option<Typed> {
        let within = (1..=MAX_BUILD_LEN).contains(&self.build.len())
            && (1..=MAX_INVARIANT_LEN).contains(&self.invariant.len());
        within.then_some(Typed::Bundle {
            build: self.build,
            seed: self.seed,
            invariant: self.invariant,
            artifacts: self.artifacts,
        })
    }
}

/// `NullOrObject` accepts only `null` or an object because a derived deserializer also accepts arrays by field position.
pub(super) fn null_or_object<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    member: D,
) -> Result<Option<T>, D::Error> {
    struct NullOrObject<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for NullOrObject<T> {
        type Value = Option<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("null or an object")
        }

        fn visit_unit<E: Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }

        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            T::deserialize(MapAccessDeserializer::new(map)).map(Some)
        }
    }

    member.deserialize_any(NullOrObject(PhantomData))
}

fn seed<'de, D: Deserializer<'de>>(seed: D) -> Result<u64, D::Error> {
    struct Seed;

    impl Visitor<'_> for Seed {
        type Value = u64;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a u64 as a number or as ASCII digits")
        }

        fn visit_u64<E: Error>(self, seed: u64) -> Result<u64, E> {
            Ok(seed)
        }

        fn visit_str<E: Error>(self, text: &str) -> Result<u64, E> {
            let digits = text.bytes().all(|byte| byte.is_ascii_digit());
            let seed = text.parse().ok().filter(|_| digits);
            seed.ok_or_else(|| E::invalid_value(Unexpected::Str(text), &self))
        }
    }

    seed.deserialize_any(Seed)
}

fn artifacts<'de, D: Deserializer<'de>>(list: D) -> Result<Vec<Locator>, D::Error> {
    struct Artifacts;

    impl<'de> Visitor<'de> for Artifacts {
        type Value = Vec<Locator>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "at most {MAX_ARTIFACTS} locators")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Self::Value, A::Error> {
            let mut artifacts = Vec::new();
            while let Some(artifact) = list.next_element()? {
                if artifacts.len() == MAX_ARTIFACTS {
                    return Err(A::Error::invalid_length(MAX_ARTIFACTS + 1, &self));
                }
                artifacts.push(artifact);
            }
            Ok(artifacts)
        }
    }

    list.deserialize_seq(Artifacts)
}

#[cfg(test)]
mod tests {
    use std::iter;

    use serde::de::value::{self, SeqDeserializer};
    use tod_core::ports::failure_bundles::{MAX_ARTIFACTS, MAX_BUILD_LEN, MAX_INVARIANT_LEN};
    use tod_core::records::Locator;

    use super::{Envelope, Typed, artifacts as read_artifacts, binary, decode, evidence};

    const SEED: u64 = 9_007_199_254_740_993;
    const FIELDS: [(&str, &str); 4] = [
        ("build", r#""build-7""#),
        ("seed", "9007199254740993"),
        ("invariant", r#""no reply is lost""#),
        ("artifacts", r#"["runs/7/trace","runs/7/log"]"#),
    ];

    fn object(members: &[(&str, &str)]) -> String {
        let members: Vec<_> = members
            .iter()
            .map(|(name, value)| format!(r#""{name}":{value}"#))
            .collect();
        format!("{{{}}}", members.join(","))
    }

    fn envelope(feed: &str, body: &str) -> String {
        object(&[
            ("v", "1"),
            ("feed", &format!(r#""{feed}""#)),
            ("id", r#""run-7/1""#),
            ("body", body),
        ])
    }

    fn with(name: &str, value: &str) -> String {
        let fields = FIELDS.map(|(field, held)| (field, if field == name { value } else { held }));
        envelope("dst", &object(&fields))
    }

    fn locator(text: &str) -> Locator {
        Locator::new(text).unwrap()
    }

    fn bundle(build: &str, seed: u64, invariant: &str, artifacts: Vec<Locator>) -> Typed {
        Typed::Bundle {
            build: build.to_owned(),
            seed,
            invariant: invariant.to_owned(),
            artifacts,
        }
    }

    fn artifacts() -> Vec<Locator> {
        vec![locator("runs/7/trace"), locator("runs/7/log")]
    }

    fn invented(seed: u64) -> Typed {
        bundle("build-7", seed, "no reply is lost", artifacts())
    }

    #[track_caller]
    fn types(payload: &str, typed: &Typed) {
        assert_eq!(&decode(payload.as_bytes()), typed, "{payload}");
    }

    #[test]
    fn a_bundle_gives_the_four_fields_it_holds() {
        types(&envelope("dst", &object(&FIELDS)), &invented(SEED));
    }

    #[test]
    fn a_text_is_given_as_it_was_sent() {
        let (sent, held) = (r#"" \u0045\u0301 ""#, " E\u{301} ");
        let build = bundle(held, SEED, "no reply is lost", artifacts());
        types(&with("build", sent), &build);
        let invariant = bundle("build-7", SEED, held, artifacts());
        types(&with("invariant", sent), &invariant);
        let artifact = bundle("build-7", SEED, "no reply is lost", vec![locator(held)]);
        types(&with("artifacts", &format!("[{sent}]")), &artifact);
    }

    #[test]
    fn a_seed_is_a_u64_as_a_token_or_as_digits() {
        for seed in ["18446744073709551615", r#""18446744073709551615""#] {
            types(&with("seed", seed), &invented(u64::MAX));
        }
        let refused = [
            "18446744073709551616",
            r#""18446744073709551616""#,
            "-1",
            "300.0",
            "3e2",
            r#"" 300""#,
            r#""+300""#,
            r#""""#,
        ];
        for seed in refused {
            types(&with("seed", seed), &Typed::Neither);
        }
    }

    #[test]
    fn a_text_outside_its_bound_is_neither() {
        let text = |len: usize| format!(r#""{}""#, "x".repeat(len));
        let build = "x".repeat(MAX_BUILD_LEN);
        types(
            &with("build", &text(MAX_BUILD_LEN)),
            &bundle(&build, SEED, "no reply is lost", artifacts()),
        );
        let invariant = "x".repeat(MAX_INVARIANT_LEN);
        types(
            &with("invariant", &text(MAX_INVARIANT_LEN)),
            &bundle("build-7", SEED, &invariant, artifacts()),
        );
        for (name, bound) in [("build", MAX_BUILD_LEN), ("invariant", MAX_INVARIANT_LEN)] {
            for len in [0, bound + 1] {
                types(&with(name, &text(len)), &Typed::Neither);
            }
            let wide = "\u{e9}".repeat(bound / 2 + 1);
            types(&with(name, &format!(r#""{wide}""#)), &Typed::Neither);
        }
    }

    #[test]
    fn a_build_and_an_invariant_of_256_bytes_are_given_whole() {
        let held = "x".repeat(256);
        let sent = format!(r#""{held}""#);
        let build = bundle(&held, SEED, "no reply is lost", artifacts());
        types(&with("build", &sent), &build);
        let invariant = bundle("build-7", SEED, &held, artifacts());
        types(&with("invariant", &sent), &invariant);
    }

    #[test]
    fn an_artifact_past_a_bound_makes_the_whole_payload_neither() {
        let list = |len: usize, text: &str| {
            let artifacts = vec![format!(r#""{text}""#); len];
            with("artifacts", &format!("[{}]", artifacts.join(",")))
        };
        let given = |artifacts| bundle("build-7", SEED, "no reply is lost", artifacts);
        types(
            &list(MAX_ARTIFACTS, "a"),
            &given(vec![locator("a"); MAX_ARTIFACTS]),
        );
        types(&list(64, "a"), &given(vec![locator("a"); 64]));
        types(&list(MAX_ARTIFACTS + 1, "a"), &Typed::Neither);
        types(&list(0, "a"), &given(Vec::new()));
        types(&list(1, ""), &Typed::Neither);
        let longest = "a".repeat(Locator::MAX_LEN);
        types(&list(1, &longest), &given(vec![locator(&longest)]));
        types(&list(1, &format!("{longest}a")), &Typed::Neither);
    }

    #[test]
    fn the_reader_stops_at_the_first_artifact_past_the_bound() {
        let mut read = 0;
        let sent = iter::repeat_n("a", 1_000).inspect(|_| read += 1);
        let list = SeqDeserializer::<_, value::Error>::new(sent);
        assert!(read_artifacts(list).is_err());
        assert_eq!(read, MAX_ARTIFACTS + 1);
    }

    #[test]
    fn the_envelope_s_reader_refuses_a_long_list_ahead_of_its_end() {
        for (name, item) in [("artifacts", r#""a""#), ("seed", "300")] {
            let list = vec![item; 1_000].join(",");
            let payload = with(name, &format!("[{list}]"));
            let Err(error) = serde_json::from_str::<Envelope>(&payload) else {
                panic!("{name} is refused");
            };
            assert!(error.column() < payload.len() / 2, "{name}: {error}");
        }
    }

    #[test]
    fn a_known_member_stands_exactly_once() {
        let body = object(&FIELDS);
        let members = [("v", "1"), ("feed", r#""dst""#), ("body", &*body)];
        types(&object(&members), &invented(SEED));
        for (nth, member) in members.iter().enumerate() {
            let mut absent = members.to_vec();
            absent.remove(nth);
            types(&object(&absent), &Typed::Neither);
            types(
                &object(&[&members[..], &[*member]].concat()),
                &Typed::Neither,
            );
        }
        for (nth, member) in FIELDS.iter().enumerate() {
            let mut absent = FIELDS.to_vec();
            absent.remove(nth);
            types(&envelope("dst", &object(&absent)), &Typed::Neither);
            let twice = [&FIELDS[..], &[*member]].concat();
            types(&envelope("dst", &object(&twice)), &Typed::Neither);
        }
    }

    #[test]
    fn an_unknown_member_is_ignored() {
        let body = object(&[&FIELDS[..], &[("host", r#"{"build":0}"#)]].concat());
        types(&envelope("dst", &body), &invented(SEED));
        let body = object(&FIELDS);
        let members = [
            ("sent", "[1,2]"),
            ("v", "1"),
            ("feed", r#""dst""#),
            ("body", &body),
        ];
        types(&object(&members), &invented(SEED));
    }

    #[test]
    fn the_sender_s_whole_form_is_a_bundle_with_white_space_behind_it() {
        let body = object(&[&FIELDS[..], &[("host", "1"), ("host", "[2]")]].concat());
        let payload = object(&[
            ("v", "1"),
            ("feed", r#""dst""#),
            ("port", r#""p""#),
            ("source", r#""s""#),
            ("id", r#""run-7/1""#),
            ("at", "1"),
            ("at", r#""t""#),
            ("body", &body),
        ]);
        types(&payload, &invented(SEED));
        types(&format!("{payload} \t\r\n"), &invented(SEED));
    }

    #[test]
    fn an_unknown_member_nested_100_000_deep_is_ignored() {
        let whole = object(&FIELDS);
        for depth in [129, 100_000] {
            let deep = "[".repeat(depth) + &"]".repeat(depth);
            let body = object(&[&FIELDS[..], &[("host", &*deep)]].concat());
            assert!(decode(envelope("dst", &body).as_bytes()) == invented(SEED));
            let members = [
                ("sent", &*deep),
                ("v", "1"),
                ("feed", r#""dst""#),
                ("body", &*whole),
            ];
            assert!(decode(object(&members).as_bytes()) == invented(SEED));
        }
    }

    #[cfg(feature = "listener-https")]
    #[test]
    fn the_listener_takes_an_intake_body_of_at_most_1_048_576_bytes() {
        assert_eq!(tod_listener_https::Action::Intake.bound(), 1_048_576);
    }

    #[test]
    fn a_stored_bundle_can_exceed_the_intake_body_limit() {
        let padding = "x".repeat(1_048_576);
        let body = object(&FIELDS);
        let payload = format!(r#"{{"padding":"{padding}","v":1,"feed":"dst","body":{body}}}"#);
        assert_eq!(decode(payload.as_bytes()), invented(SEED));
    }

    #[test]
    fn another_feed_types_as_neither() {
        for feed in ["issue", "pull", "ticket", "alarm", "review", "oncall"] {
            types(&envelope(feed, "null"), &Typed::Neither);
        }
        for feed in ["dst2", "dst-notes", "notes-dst", "DST", "ds", "st", ""] {
            types(&envelope(feed, &object(&FIELDS)), &Typed::Neither);
            types(&envelope(feed, "null"), &Typed::Neither);
        }
    }

    #[test]
    fn a_payload_outside_the_form_is_neither() {
        let whole = envelope("dst", &object(&FIELDS));
        types(&whole.replacen(r#""v":1"#, r#""v":2"#, 1), &Typed::Neither);
        types(&whole.replacen(r#""v":1"#, r#""v":0"#, 1), &Typed::Neither);
        let values = FIELDS.map(|(_, value)| value).join(",");
        types(&envelope("dst", &format!("[{values}]")), &Typed::Neither);
        types(
            &format!(r#"[1,"dst",{}]"#, object(&FIELDS)),
            &Typed::Neither,
        );
        types(&format!("{whole}x"), &Typed::Neither);
        let mut bytes = whole.into_bytes();
        let at = bytes.windows(7).position(|text| text == b"run-7/1");
        bytes[at.unwrap()] = 0xff;
        assert_eq!(decode(&bytes), Typed::Neither);
    }

    #[test]
    fn a_member_of_another_json_type_is_neither() {
        let whole = envelope("dst", &object(&FIELDS));
        for v in [r#""1""#, "1.0", "true", "null"] {
            let versioned = whole.replacen(r#""v":1"#, &format!(r#""v":{v}"#), 1);
            types(&versioned, &Typed::Neither);
        }
        let quoted = serde_json::to_string(&object(&FIELDS)).unwrap();
        for body in [&*quoted, r#""""#, "7", "true", "false"] {
            types(&envelope("dst", body), &Typed::Neither);
        }
        let lists = [
            "null",
            r#""runs/7/trace""#,
            "{}",
            r#"{"0":"runs/7/trace"}"#,
            "[7]",
            "[null]",
        ];
        for list in lists {
            types(&with("artifacts", list), &Typed::Neither);
        }
        for name in ["build", "invariant"] {
            for value in ["7", "null", "true", r#"["x"]"#] {
                types(&with(name, value), &Typed::Neither);
            }
        }
    }

    #[test]
    fn zero_bytes_and_a_null_body_are_an_empty_delivery() {
        types("", &Typed::Empty);
        types(&envelope("dst", "null"), &Typed::Empty);
    }

    #[test]
    fn a_seed_that_is_a_list_or_an_object_is_neither() {
        let nested = [
            "[300]",
            r#"["300"]"#,
            "[300,300]",
            "[]",
            r#"{"seed":300}"#,
            "{}",
            "null",
            "true",
        ];
        for seed in nested {
            types(&with("seed", seed), &Typed::Neither);
        }
    }

    #[test]
    fn a_null_body_of_another_version_is_neither() {
        let empty = envelope("dst", "null");
        types(&empty, &Typed::Empty);
        types(&empty.replacen(r#""v":1"#, r#""v":2"#, 1), &Typed::Neither);
    }

    #[test]
    fn white_space_alone_is_neither() {
        for payload in [" ", "\n", "\t \r\n"] {
            types(payload, &Typed::Neither);
        }
    }

    #[test]
    fn a_seed_text_of_digits_with_leading_zeros_is_taken() {
        for seed in [r#""0300""#, r#""00000000000000000000300""#] {
            types(&with("seed", seed), &invented(300));
        }
    }

    #[test]
    fn the_print_and_the_binary_are_each_read_from_one_member_that_changes_no_bundle() {
        let whole = |members: &[(&str, &str)]| {
            let payload = envelope("dst", &object(&[&FIELDS[..], members].concat()));
            types(&payload, &invented(SEED));
            payload
        };
        let text = |len: usize| format!(r#""{}""#, "x".repeat(len));
        let print = |members: &[(&str, &str)]| evidence(whole(members).as_bytes());
        for len in [1, 65_536] {
            assert_eq!(print(&[("evidence", &text(len))]), Some("x".repeat(len)));
        }
        let escaped = print(&[("evidence", r#""a\n\u00e9 b""#)]);
        assert_eq!(escaped.as_deref(), Some("a\n\u{e9} b"));
        let wide = format!(r#""{}""#, "\u{e9}".repeat(32_769));
        for none in ["null", r#""""#, "7", r#"["x"]"#, &text(65_537), &wide] {
            assert_eq!(print(&[("evidence", none)]), None, "{none:.20}");
        }
        assert_eq!(print(&[]), None, "an absent print");
        assert_eq!(print(&[("evidence", r#""x""#); 2]), None, "a repeated one");
        let digits = "0123456789abcdef".repeat(4);
        let named = |members: &[(&str, &str)]| binary(whole(members).as_bytes());
        let quoted = |text: &str| format!(r#""{text}""#);
        let held = &*quoted(&digits);
        assert_eq!(named(&[("binary", held)]), Some(digits.clone()));
        for none in [
            &digits[1..],
            &format!("{digits}0"),
            &digits.replacen('a', "A", 1),
            &digits.replacen('f', "g", 1),
        ] {
            assert_eq!(named(&[("binary", &quoted(none))]), None, "{none}");
        }
        assert_eq!(named(&[("binary", &"7".repeat(64))]), None, "a number");
        assert_eq!(named(&[("binary", held); 2]), None, "a repeated one");
        let empty = object(&[("v", "1"), ("feed", r#""dst""#), ("body", "null")]);
        let other = envelope(
            "issue",
            &object(&[&FIELDS[..], &[("binary", held)]].concat()),
        );
        for payload in [&empty, &other] {
            assert_eq!(binary(payload.as_bytes()), None, "no bundle: {payload}");
        }
    }
}
