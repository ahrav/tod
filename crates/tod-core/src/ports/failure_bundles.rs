//! `FailureBundles` reads one failure bundle: the build that failed, its seed, the invariant it broke and the
//! locations of its artifacts.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.
//!
//! A bundle's form 1 is its stored bytes: the tag 1 as a `postcard` varint, then the `postcard` encoding of the
//! build, the seed, the invariant and the artifacts, in that order, with no framing between them. The key stays
//! outside the bytes: it is the producer's delivery key, so `encode` gives one bundle under two keys the same
//! bytes, and the blob store, which keys bytes by compartment and hash, holds them as one blob in a compartment.
//! `docs/decisions/` records the form under "Ports".

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use serde::de::DeserializeOwned;

use crate::port_error::PortError;
use crate::ports::intake::Arrival;
use crate::records::{ContentHasher, SubjectId, Timestamp};
use crate::records::{DeliveryKey, EventKind, Locator, TextError};

/// The event kind of every bundle's arrival, for every form version: the version tag stands in the payload.
pub const FAILURE_BUNDLE_KIND: &str = "failure-bundle";

/// The longest build text, in bytes. A working figure that no measurement backs.
pub const MAX_BUILD_LEN: usize = 256;

/// The longest invariant text, in bytes. A working figure that no measurement backs.
pub const MAX_INVARIANT_LEN: usize = 256;

/// The most artifact locations a bundle holds. A working figure that no measurement backs.
pub const MAX_ARTIFACTS: usize = 64;

/// The tag of form 1, the one form `encode` writes and `decode` reads.
const FORM: u64 = 1;

/// The failures of `FailureBundle::encode`, `FailureBundle::decode` and `FailureBundle::arrival`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleError {
    /// `arrival` refuses the key as a `DeliveryKey`, for the reason it holds.
    Key(TextError),
    /// The build or the invariant is longer than its bound, or the bundle holds more than `MAX_ARTIFACTS`
    /// artifacts.
    TooLong,
    /// `decode` reached the end of the bytes inside the tag or inside a field.
    Truncated,
    /// The tag `found` is no form version `decode` reads: 0, or 2 or more.
    Version { found: u64 },
    /// The build or the invariant is empty, or the tag's or a field's bytes break the wire format: text outside
    /// UTF-8, a varint longer than its type, or a locator its type refuses.
    Malformed,
    /// `decode` read the last field and bytes remain after it.
    TrailingBytes,
}

impl fmt::Display for BundleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key(reason) => write!(f, "the bundle's key is no delivery key: {reason}"),
            Self::TooLong => f.write_str("a field of the bundle is longer than its bound"),
            Self::Truncated => f.write_str("the bytes end inside the bundle"),
            Self::Version { found } => write!(f, "the bundle's form version {found} is not {FORM}"),
            Self::Malformed => {
                f.write_str("a field of the bundle is empty or breaks the wire format")
            }
            Self::TrailingBytes => f.write_str("bytes follow the bundle"),
        }
    }
}

impl std::error::Error for BundleError {}

fn from_postcard(error: postcard::Error) -> BundleError {
    match error {
        postcard::Error::DeserializeUnexpectedEnd => BundleError::Truncated,
        _ => BundleError::Malformed,
    }
}

/// The value of type `T` at the start of `bytes`, and the bytes after it.
fn take<T: DeserializeOwned>(bytes: &[u8]) -> Result<(T, &[u8]), BundleError> {
    postcard::take_from_bytes(bytes).map_err(from_postcard)
}

/// Checks a text's length in bytes: `Malformed` for 0, `TooLong` past `max`.
fn check_len(len: u64, max: usize) -> Result<(), BundleError> {
    match len {
        0 => Err(BundleError::Malformed),
        len if len > max as u64 => Err(BundleError::TooLong),
        _ => Ok(()),
    }
}

/// The text at the start of `bytes`, of 1 to `max` bytes, and the bytes after it. The length is bounded before
/// the text's bytes are read, so a length past `max` is `TooLong` whatever follows it.
fn text(bytes: &[u8], max: usize) -> Result<(String, &[u8]), BundleError> {
    let (len, rest) = take::<u64>(bytes)?;
    check_len(len, max)?;
    let (text, rest) = rest
        .split_at_checked(len as usize)
        .ok_or(BundleError::Truncated)?;
    let text = std::str::from_utf8(text).map_err(|_| BundleError::Malformed)?;
    Ok((text.to_owned(), rest))
}

/// The locator at the start of `bytes`, and the bytes after it: `Truncated` when its bytes are not all present,
/// then `Malformed` for a length past `Locator::MAX_LEN` before its bytes are read as text, for text outside
/// UTF-8 and for a text `Locator` refuses.
fn locator(bytes: &[u8]) -> Result<(Locator, &[u8]), BundleError> {
    let (len, rest) = take::<u64>(bytes)?;
    let len = usize::try_from(len).map_err(|_| BundleError::Truncated)?;
    let (text, rest) = rest.split_at_checked(len).ok_or(BundleError::Truncated)?;
    if len > Locator::MAX_LEN {
        return Err(BundleError::Malformed);
    }
    let text = std::str::from_utf8(text).map_err(|_| BundleError::Malformed)?;
    let locator = Locator::new(text).map_err(|_| BundleError::Malformed)?;
    Ok((locator, rest))
}

/// The key of a failure bundle.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BundleKey(String);

impl BundleKey {
    /// The bundle key `key`.
    #[must_use]
    pub fn new(key: &str) -> Self {
        Self(key.to_owned())
    }
}

/// One failure bundle: its key, the build that failed, the seed that replays it, the invariant it broke and
/// the locations of its artifacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailureBundle {
    key: BundleKey,
    build: String,
    seed: u64,
    invariant: String,
    artifacts: Vec<Locator>,
}

impl FailureBundle {
    /// The bundle `key` of `build`, replayed by `seed`, that broke `invariant`, with its `artifacts`.
    #[must_use]
    pub const fn new(
        key: BundleKey,
        build: String,
        seed: u64,
        invariant: String,
        artifacts: Vec<Locator>,
    ) -> Self {
        Self {
            key,
            build,
            seed,
            invariant,
            artifacts,
        }
    }

    /// The form 1 bytes of the bundle: a function of its build, seed, invariant and artifacts alone, so equal
    /// fields give equal bytes whatever the key, and `decode` of them under the bundle's key returns the bundle.
    /// Refuses, in field order, an empty build or invariant with `Malformed`, and a build or invariant past its
    /// bound or more than `MAX_ARTIFACTS` artifacts with `TooLong`.
    pub fn encode(&self) -> Result<Vec<u8>, BundleError> {
        check_len(self.build.len() as u64, MAX_BUILD_LEN)?;
        check_len(self.invariant.len() as u64, MAX_INVARIANT_LEN)?;
        if self.artifacts.len() > MAX_ARTIFACTS {
            return Err(BundleError::TooLong);
        }
        let fields = (
            FORM,
            &self.build,
            self.seed,
            &self.invariant,
            &self.artifacts,
        );
        Ok(postcard::to_allocvec(&fields).expect("a growing `Vec` takes every bundle's bytes"))
    }

    /// The bundle under `key` whose form 1 bytes are `bytes`. Reads the tag as a varint into a `u64`, then each
    /// field in order with its bound, and checks for a trailing byte last; of two defects the earlier in that
    /// order is reported. The build's and the invariant's length and the artifact count are bounded before
    /// the bytes they count are read. Accepts a varint that carries a needless byte: the bytes are not compared
    /// with their re-encoding. `key` is taken as given; `arrival` checks it as a `DeliveryKey`.
    ///
    /// # Errors
    ///
    /// In read order: `Truncated` for bytes that end inside the tag, `Malformed` for a tag varint longer than a
    /// `u64`, and `Version` for a tag other than 1. Then, field by field: `Truncated` for bytes that end inside
    /// the field; `Malformed` for an empty build or invariant, text outside UTF-8, a varint longer than its type
    /// or a locator its type refuses; and `TooLong` for a build's or invariant's length or an artifact count
    /// past its bound, judged before the bytes it counts. Last, `TrailingBytes` for bytes after the last field.
    /// `decode` never returns `Key`.
    pub fn decode(key: BundleKey, bytes: &[u8]) -> Result<Self, BundleError> {
        let (found, rest) = take::<u64>(bytes)?;
        if found != FORM {
            return Err(BundleError::Version { found });
        }
        let (build, rest) = text(rest, MAX_BUILD_LEN)?;
        let (seed, rest) = take::<u64>(rest)?;
        let (invariant, rest) = text(rest, MAX_INVARIANT_LEN)?;
        let (count, mut rest) = take::<u64>(rest)?;
        if count > MAX_ARTIFACTS as u64 {
            return Err(BundleError::TooLong);
        }
        let mut artifacts = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (artifact, after) = locator(rest)?;
            artifacts.push(artifact);
            rest = after;
        }
        if !rest.is_empty() {
            return Err(BundleError::TrailingBytes);
        }
        Ok(Self::new(key, build, seed, invariant, artifacts))
    }

    /// The bundle's arrival: its key as the delivery key, the kind `FAILURE_BUNDLE_KIND`, no subject, no task,
    /// no correlation id, and `encode`'s bytes as the payload. Refuses a key that `DeliveryKey` refuses with
    /// `Key`, before any refusal of `encode`.
    pub fn arrival(&self) -> Result<Arrival, BundleError> {
        let key = DeliveryKey::new(&self.key.0).map_err(BundleError::Key)?;
        let kind = EventKind::new(FAILURE_BUNDLE_KIND).expect("the bundle kind is a valid label");
        Ok(Arrival::new(key, kind, Vec::new(), self.encode()?))
    }
}

/// The version byte that opens the bytes `finding` hashes. A change of the derivation takes a new version.
const FINDING_ENCODING: u8 = 1;

/// The build, seed and invariant alone determine the finding's `SubjectId`.
///
/// The id is `SubjectId::mint(t, draw)`, where `t` is the time 0 and `draw` the first 16 bytes, as a big-endian
/// number, of the BLAKE3 digest that `ContentHasher::default()` computes over these bytes in order: the byte
/// `FINDING_ENCODING`; the build's length in bytes as 8 little-endian bytes; the build's UTF-8 bytes; the seed
/// as 8 little-endian bytes; the invariant's length in bytes as 8 little-endian bytes; the invariant's UTF-8
/// bytes. The mint keeps the draw's low 80 bits: the id's 16 bytes are six zero bytes and then the digest's
/// bytes 6 to 15.
///
/// `finding` checks `build` before `invariant` and returns `Malformed` for an empty text and `TooLong` for one
/// past its bound, `MAX_BUILD_LEN` or `MAX_INVARIANT_LEN`.
///
/// From the first deployed store on, `finding` keeps accepting a build and an invariant of 1 to 256 bytes:
/// `docs/decisions/521-a-bundle-s-finding-is-an-id-of-its-build-seed-and-invariant.md`.
///
/// # Panics
///
/// Never: the time 0 lies inside the time range of an id.
pub fn finding(build: &str, seed: u64, invariant: &str) -> Result<SubjectId, BundleError> {
    check_len(build.len() as u64, MAX_BUILD_LEN)?;
    check_len(invariant.len() as u64, MAX_INVARIANT_LEN)?;
    let mut hasher = ContentHasher::default();
    hasher.update(&[FINDING_ENCODING]);
    hasher.update(&(build.len() as u64).to_le_bytes());
    hasher.update(build.as_bytes());
    hasher.update(&seed.to_le_bytes());
    hasher.update(&(invariant.len() as u64).to_le_bytes());
    hasher.update(invariant.as_bytes());
    let mut head = [0; 16];
    head.copy_from_slice(&hasher.finish().as_bytes()[..16]);
    let id = SubjectId::mint(Timestamp::from_millis(0), u128::from_be_bytes(head))
        .expect("the time 0 lies inside the time range of an id");
    Ok(id)
}

pub trait FailureBundles: Send + Sync {
    /// `bundle` gives the failure bundle under `key` whole, or `None` for a key the port does not hold.
    /// An adapter that cannot give the whole bundle refuses with a `PortError` and gives no part of it.
    fn bundle(&self, key: &BundleKey) -> Result<Option<FailureBundle>, PortError>;
}

/// Holds each prepared bundle under its key.
#[derive(Debug, Default)]
pub struct InMemoryFailureBundles {
    bundles: Mutex<BTreeMap<BundleKey, FailureBundle>>,
}

impl InMemoryFailureBundles {
    /// `prepare` holds `bundle` under its key, replacing a bundle prepared there before.
    pub fn prepare(&self, bundle: FailureBundle) {
        let mut bundles = self.bundles.lock().unwrap_or_else(PoisonError::into_inner);
        bundles.insert(bundle.key.clone(), bundle);
    }
}

impl FailureBundles for InMemoryFailureBundles {
    fn bundle(&self, key: &BundleKey) -> Result<Option<FailureBundle>, PortError> {
        let bundles = self.bundles.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(bundles.get(key).cloned())
    }
}

/// The suite panics at the first broken rule. The port holds `prepared`, and `unknown` is a key it does not
/// hold. A read consumes nothing, so the prepared bundle reads back again after the unknown key.
pub fn conformance(bundles: &dyn FailureBundles, prepared: &FailureBundle, unknown: &BundleKey) {
    assert_eq!(
        bundles.bundle(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared bundle reads back whole"
    );
    assert_eq!(
        bundles.bundle(unknown),
        Ok(None),
        "an unknown key gives none"
    );
    assert_eq!(
        bundles.bundle(&prepared.key),
        Ok(Some(prepared.clone())),
        "a prepared bundle reads back again"
    );
}

#[cfg(test)]
mod tests {
    use super::{
        BundleError, BundleKey, FAILURE_BUNDLE_KIND, FailureBundle, MAX_ARTIFACTS, MAX_BUILD_LEN,
        MAX_INVARIANT_LEN,
    };
    use crate::records::{ContentHash, DeliveryKey, EventKind, Locator, TextError};

    fn bundle(
        key: &str,
        build: &str,
        seed: u64,
        invariant: &str,
        artifacts: &[&str],
    ) -> FailureBundle {
        let artifacts = artifacts
            .iter()
            .map(|text| Locator::new(text).unwrap())
            .collect();
        FailureBundle::new(
            BundleKey::new(key),
            build.to_owned(),
            seed,
            invariant.to_owned(),
            artifacts,
        )
    }

    /// The two vectors of form 1, written as bytes.
    const FIRST: [u8; 7] = [0x01, 0x01, 0x62, 0x01, 0x01, 0x69, 0x00];
    const SECOND: [u8; 19] = [
        0x01, 0x07, 0x62, 0x75, 0x69, 0x6c, 0x64, 0x2d, 0x37, 0xac, 0x02, 0x02, 0x69, 0x32, 0x01,
        0x03, 0x61, 0x2f, 0x62,
    ];

    fn first() -> FailureBundle {
        bundle("k", "b", 1, "i", &[])
    }

    fn second() -> FailureBundle {
        bundle("k", "build-7", 300, "i2", &["a/b"])
    }

    fn decode(bytes: &[u8]) -> Result<FailureBundle, BundleError> {
        FailureBundle::decode(BundleKey::new("k"), bytes)
    }

    #[test]
    fn the_two_vectors_are_the_encodings() {
        assert_eq!(first().encode(), Ok(FIRST.to_vec()));
        assert_eq!(second().encode(), Ok(SECOND.to_vec()));
    }

    #[test]
    fn the_artifacts_keep_their_order() {
        // Two artifacts out of sorted order: a writer or reader that sorts or reverses them changes the bytes.
        let bytes = [
            0x01, 0x01, 0x62, 0x01, 0x01, 0x69, 0x02, 0x01, 0x7a, 0x03, 0x61, 0x2f, 0x62,
        ];
        let ordered = bundle("k", "b", 1, "i", &["z", "a/b"]);
        assert_eq!(ordered.encode(), Ok(bytes.to_vec()));
        assert_eq!(decode(&bytes), Ok(ordered));
    }

    #[test]
    fn the_bounds_are_the_working_figures() {
        assert_eq!(
            (MAX_BUILD_LEN, MAX_INVARIANT_LEN, MAX_ARTIFACTS),
            (256, 256, 64)
        );
    }

    #[test]
    fn the_arrival_carries_the_key_the_kind_and_the_encoding_alone() {
        assert_eq!(FAILURE_BUNDLE_KIND, "failure-bundle");
        let arrival = bundle("run-9/bundle", "build-7", 300, "i2", &["a/b"])
            .arrival()
            .unwrap();
        assert_eq!(arrival.key(), &DeliveryKey::new("run-9/bundle").unwrap());
        assert_eq!(arrival.kind(), &EventKind::new("failure-bundle").unwrap());
        assert_eq!(arrival.subjects(), []);
        assert_eq!(arrival.task(), None);
        assert_eq!(arrival.correlation_id(), None);
        assert_eq!(arrival.payload(), SECOND);
    }

    #[test]
    fn decode_returns_what_encode_took() {
        let longest = bundle(
            "k",
            &"b".repeat(MAX_BUILD_LEN),
            u64::MAX,
            &"\u{e9}".repeat(MAX_INVARIANT_LEN / 2),
            &vec!["a/\u{e9}\0"; MAX_ARTIFACTS],
        );
        for bundle in [
            first(),
            second(),
            bundle("k", "b", 0, "i", &["x"; 2]),
            longest,
        ] {
            let bytes = bundle.encode().unwrap();
            assert_eq!(decode(&bytes), Ok(bundle));
        }
        assert_eq!(decode(&FIRST), Ok(first()));
        assert_eq!(decode(&SECOND), Ok(second()));
        let other = FailureBundle::decode(BundleKey::new("other"), &SECOND);
        assert_eq!(other, Ok(bundle("other", "build-7", 300, "i2", &["a/b"])));
    }

    #[test]
    fn a_field_past_its_bound_is_too_long_both_ways() {
        let long_build = bundle("k", &"b".repeat(MAX_BUILD_LEN + 1), 1, "i", &[]);
        let long_invariant = bundle("k", "b", 1, &"i".repeat(MAX_INVARIANT_LEN + 1), &[]);
        let many = bundle("k", "b", 1, "i", &vec!["a"; MAX_ARTIFACTS + 1]);
        // 129 characters of two bytes each: the bound counts bytes.
        let wide = "\u{e9}".repeat(MAX_INVARIANT_LEN / 2 + 1);
        let wide_invariant = bundle("k", "b", 1, &wide, &[]);
        for bundle in [long_build, long_invariant, many, wide_invariant] {
            assert_eq!(bundle.encode(), Err(BundleError::TooLong));
            assert_eq!(bundle.arrival(), Err(BundleError::TooLong));
        }
        // The same bytes, as an unchecked writer gives them.
        let unchecked = |build: &str, invariant: &str, artifacts: Vec<Locator>| {
            postcard::to_allocvec(&(1_u64, build, 1_u64, invariant, artifacts)).unwrap()
        };
        let a = || Locator::new("a").unwrap();
        let rows = [
            unchecked(&"b".repeat(MAX_BUILD_LEN + 1), "i", vec![]),
            unchecked("b", &"i".repeat(MAX_INVARIANT_LEN + 1), vec![]),
            unchecked("b", "i", vec![a(); MAX_ARTIFACTS + 1]),
            unchecked("b", &wide, vec![]),
        ];
        for bytes in rows {
            assert_eq!(decode(&bytes), Err(BundleError::TooLong));
        }
        let at_bounds = unchecked(
            &"b".repeat(MAX_BUILD_LEN),
            &"i".repeat(MAX_INVARIANT_LEN),
            vec![a(); MAX_ARTIFACTS],
        );
        let at_bounds_bundle = bundle(
            "k",
            &"b".repeat(MAX_BUILD_LEN),
            1,
            &"i".repeat(MAX_INVARIANT_LEN),
            &vec!["a"; MAX_ARTIFACTS],
        );
        assert_eq!(decode(&at_bounds), Ok(at_bounds_bundle));
    }

    #[test]
    fn an_empty_build_or_invariant_is_malformed_both_ways() {
        for bundle in [bundle("k", "", 1, "i", &[]), bundle("k", "b", 1, "", &[])] {
            assert_eq!(bundle.encode(), Err(BundleError::Malformed));
        }
        assert_eq!(
            decode(&[0x01, 0x00, 0x01, 0x01, 0x69, 0x00]),
            Err(BundleError::Malformed)
        );
        assert_eq!(
            decode(&[0x01, 0x01, 0x62, 0x01, 0x00, 0x00]),
            Err(BundleError::Malformed)
        );
    }

    #[test]
    fn every_proper_prefix_is_truncated() {
        // The longest bundle holds two-byte length prefixes and many artifacts, so its cuts fall inside a
        // length varint and between artifacts as well.
        let longest = bundle(
            "k",
            &"b".repeat(MAX_BUILD_LEN),
            u64::MAX,
            &"i".repeat(MAX_INVARIANT_LEN),
            &["a/b"; 3],
        )
        .encode()
        .unwrap();
        for whole in [&FIRST[..], &SECOND[..], &longest[..]] {
            for end in 0..whole.len() {
                assert_eq!(
                    decode(&whole[..end]),
                    Err(BundleError::Truncated),
                    "{:02x?}",
                    &whole[..end]
                );
            }
        }
        assert_eq!(decode(&[0x80]), Err(BundleError::Truncated));
    }

    /// `decode` answers every byte string of a fixed stream of 4,096: either vector with one byte changed or one
    /// byte inserted, and random bytes after the tag 1. Each string that decodes encodes back to bytes that
    /// decode to an equal bundle. Cuts stand in `every_proper_prefix_is_truncated`.
    #[test]
    fn decode_answers_arbitrary_bytes() {
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut decoded = 0;
        for nth in 0..4096 {
            let mut bytes = [&FIRST[..], &SECOND[..]][(next() % 2) as usize].to_vec();
            match nth % 3 {
                0 => {
                    let at = (next() % bytes.len() as u64) as usize;
                    bytes[at] = next() as u8;
                }
                1 => {
                    let at = (next() % (bytes.len() as u64 + 1)) as usize;
                    bytes.insert(at, next() as u8);
                }
                _ => {
                    let len = (next() % 65) as usize;
                    bytes = [0x01]
                        .into_iter()
                        .chain((0..len).map(|_| next() as u8))
                        .collect();
                }
            }
            if let Ok(bundle) = decode(&bytes) {
                decoded += 1;
                assert_eq!(decode(&bundle.encode().unwrap()), Ok(bundle));
            }
        }
        assert!(decoded > 0, "some changed vectors still decode");
    }

    #[test]
    fn a_tag_other_than_one_is_another_version() {
        for (tag, found) in [(vec![0x00], 0), (vec![0x02], 2), (vec![0xac, 0x02], 300)] {
            let bytes = [&tag[..], &FIRST[1..]].concat();
            assert_eq!(decode(&bytes), Err(BundleError::Version { found }));
        }
        let longer_than_u64 = [
            0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01,
        ];
        assert_eq!(decode(&longer_than_u64), Err(BundleError::Malformed));
        let seed_longer_than_u64 = [&FIRST[..3], &longer_than_u64[..], &FIRST[4..]].concat();
        assert_eq!(decode(&seed_longer_than_u64), Err(BundleError::Malformed));
        let max = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        assert_eq!(decode(&max), Err(BundleError::Version { found: u64::MAX }));
        // A tag 1 with a needless byte is still the tag 1: the bytes are not compared with their re-encoding.
        let needless = [&[0x81, 0x00][..], &FIRST[1..]].concat();
        assert_eq!(decode(&needless), Ok(first()));
    }

    #[test]
    fn a_body_varint_with_a_needless_byte_still_decodes() {
        // One varint of the second vector padded at a time: the build's length, the seed, the invariant's
        // length, the artifact count and the locator's length.
        let padded = [
            (1, &[0x87, 0x00][..]),
            (9, &[0xac, 0x82, 0x00][..]),
            (11, &[0x82, 0x00][..]),
            (14, &[0x81, 0x00][..]),
            (15, &[0x83, 0x00][..]),
        ];
        for (at, varint) in padded {
            let width = if at == 9 { 2 } else { 1 };
            let bytes = [&SECOND[..at], varint, &SECOND[at + width..]].concat();
            assert_eq!(decode(&bytes), Ok(second()), "{bytes:02x?}");
        }
    }

    #[test]
    fn a_refused_locator_and_text_outside_utf8_are_malformed() {
        let empty_locator = [&FIRST[..6], &[0x01, 0x00][..]].concat();
        assert_eq!(decode(&empty_locator), Err(BundleError::Malformed));
        let long = "a".repeat(Locator::MAX_LEN + 1);
        let long_locator =
            postcard::to_allocvec(&(1_u64, "b", 1_u64, "i", vec![long.as_str()])).unwrap();
        assert_eq!(decode(&long_locator), Err(BundleError::Malformed));
        let bad_build = [0x01, 0x01, 0xff, 0x01, 0x01, 0x69, 0x00];
        assert_eq!(decode(&bad_build), Err(BundleError::Malformed));
        let bad_invariant = [0x01, 0x01, 0x62, 0x01, 0x01, 0xc3, 0x00];
        assert_eq!(decode(&bad_invariant), Err(BundleError::Malformed));
        let bad_locator = [&FIRST[..6], &[0x01, 0x01, 0x80][..]].concat();
        assert_eq!(decode(&bad_locator), Err(BundleError::Malformed));
        // A locator at its bound decodes; one past it is refused whole and `Truncated` when its bytes are cut.
        let at_bound = "a".repeat(Locator::MAX_LEN);
        let longest = bundle("k", "b", 1, "i", &[at_bound.as_str()]);
        assert_eq!(decode(&longest.encode().unwrap()), Ok(longest));
        let cut = &long_locator[..long_locator.len() - 1];
        assert_eq!(decode(cut), Err(BundleError::Truncated));
        let long_not_utf8 = [&long_locator[..9], &[0xff; Locator::MAX_LEN + 1][..]].concat();
        assert_eq!(decode(&long_not_utf8), Err(BundleError::Malformed));
    }

    #[test]
    fn a_byte_after_the_last_field_is_trailing() {
        for whole in [&FIRST[..], &SECOND[..]] {
            for extra in [0x00, 0x01, 0xff] {
                let bytes = [whole, &[extra][..]].concat();
                assert_eq!(decode(&bytes), Err(BundleError::TrailingBytes));
            }
        }
    }

    #[test]
    fn the_earlier_defect_is_reported() {
        // A tag of 2 before a cut body; an empty build before a long invariant; a long build before an empty
        // invariant; a count past the bound before its cut artifacts; a refused key before an empty build.
        assert_eq!(decode(&[0x02]), Err(BundleError::Version { found: 2 }));
        let empty_then_long = postcard::to_allocvec(&(
            1_u64,
            "",
            1_u64,
            "i".repeat(MAX_INVARIANT_LEN + 1),
            Vec::<u8>::new(),
        ))
        .unwrap();
        assert_eq!(decode(&empty_then_long), Err(BundleError::Malformed));
        let long_then_bad =
            postcard::to_allocvec(&(1_u64, "b".repeat(MAX_BUILD_LEN + 1), 1_u64, "")).unwrap();
        assert_eq!(decode(&long_then_bad), Err(BundleError::TooLong));
        let long_then_cut = [&[0x01, 0x81, 0x02][..], &[0x62; 8][..]].concat();
        assert_eq!(decode(&long_then_cut), Err(BundleError::TooLong));
        let long_and_not_utf8 = [&[0x01, 0x81, 0x02][..], &[0xff; 257][..]].concat();
        assert_eq!(decode(&long_and_not_utf8), Err(BundleError::TooLong));
        // The invariant's length is bounded before its bytes as the build's is: 257 over cut bytes and over
        // bytes outside UTF-8.
        let long_invariant = [&FIRST[..4], &[0x81, 0x02][..]].concat();
        let invariant_then_cut = [&long_invariant[..], &[0x69; 8][..]].concat();
        assert_eq!(decode(&invariant_then_cut), Err(BundleError::TooLong));
        let invariant_not_utf8 = [&long_invariant[..], &[0xff; 257][..]].concat();
        assert_eq!(decode(&invariant_not_utf8), Err(BundleError::TooLong));
        let many_then_cut = [&FIRST[..6], &[0x41][..]].concat();
        assert_eq!(decode(&many_then_cut), Err(BundleError::TooLong));
        let bad = bundle("", "", 1, "i", &[]);
        assert_eq!(bad.arrival(), Err(BundleError::Key(TextError::Empty)));
        // `encode` refuses in field order: build before invariant, invariant before the artifact count.
        let long = "x".repeat(MAX_BUILD_LEN + 1);
        let many = vec!["a"; MAX_ARTIFACTS + 1];
        let rows = [
            (bundle("k", "", 1, &long, &[]), BundleError::Malformed),
            (bundle("k", &long, 1, "", &[]), BundleError::TooLong),
            (bundle("k", "b", 1, "", &many), BundleError::Malformed),
        ];
        for (bundle, error) in rows {
            assert_eq!(bundle.encode(), Err(error));
        }
    }

    #[test]
    fn a_key_the_delivery_key_refuses_gives_key() {
        let empty = bundle("", "b", 1, "i", &[]);
        assert_eq!(empty.arrival(), Err(BundleError::Key(TextError::Empty)));
        let long = bundle(&"k".repeat(DeliveryKey::MAX_LEN + 1), "b", 1, "i", &[]);
        assert_eq!(long.arrival(), Err(BundleError::Key(TextError::TooLong)));
        let longest = bundle(&"k".repeat(DeliveryKey::MAX_LEN), "b", 1, "i", &[]);
        assert_eq!(
            longest.arrival().map(|arrival| arrival.payload().to_vec()),
            Ok(FIRST.to_vec())
        );
        // `encode` and `decode` take the key as given, a key `DeliveryKey` refuses included.
        for key in [String::new(), "k".repeat(DeliveryKey::MAX_LEN + 1)] {
            let refused = bundle(&key, "b", 1, "i", &[]);
            assert_eq!(refused.encode(), Ok(FIRST.to_vec()));
            assert_eq!(
                FailureBundle::decode(BundleKey::new(&key), &FIRST),
                Ok(refused)
            );
        }
    }

    #[test]
    fn two_keys_give_one_hash() {
        let one = bundle("one", "build-7", 300, "i2", &["a/b"])
            .encode()
            .unwrap();
        let two = bundle("two", "build-7", 300, "i2", &["a/b"])
            .encode()
            .unwrap();
        assert_eq!(ContentHash::of(&one), ContentHash::of(&two));
        let three = bundle("one", "build-7", 301, "i2", &["a/b"])
            .encode()
            .unwrap();
        assert_ne!(ContentHash::of(&one), ContentHash::of(&three));
    }

    #[test]
    fn each_error_reads_as_text() {
        let texts = [
            (
                BundleError::Key(TextError::Empty),
                "the bundle's key is no delivery key: the text is empty",
            ),
            (
                BundleError::TooLong,
                "a field of the bundle is longer than its bound",
            ),
            (BundleError::Truncated, "the bytes end inside the bundle"),
            (
                BundleError::Version { found: 2 },
                "the bundle's form version 2 is not 1",
            ),
            (
                BundleError::Malformed,
                "a field of the bundle is empty or breaks the wire format",
            ),
            (BundleError::TrailingBytes, "bytes follow the bundle"),
        ];
        for (error, text) in texts {
            assert_eq!(error.to_string(), text);
        }
        // The error is `Copy` and an `std::error::Error`, as the core's other error types are.
        fn value<E: Copy + std::error::Error>(_: E) {}
        value(BundleError::TooLong);
    }
}

#[cfg(test)]
mod finding_tests {
    use super::{BundleError, BundleKey, FailureBundle, MAX_BUILD_LEN, MAX_INVARIANT_LEN, finding};

    #[test]
    fn two_known_answers_fix_the_derivation() {
        let rows = [
            (("b", 1, "i"), "00000000000054f99d4d7da291ef1360"),
            (("build-7", 300, "i2"), "000000000000be7d2180a04044e4c087"),
        ];
        for ((build, seed, invariant), id) in rows {
            let found = finding(build, seed, invariant).unwrap();
            assert_eq!(found.to_string(), id, "{build} {seed} {invariant}");
        }
    }

    #[test]
    fn each_field_changed_alone_gives_another_finding() {
        let base = finding("build-7", 300, "i2").unwrap();
        let rows = [
            ("build-8", 300, "i2"),
            ("build-7", 301, "i2"),
            ("build-7", 300 | (1 << 32), "i2"),
            ("build-7", 300 | (1 << 63), "i2"),
            ("build-7", 300, "i3"),
        ];
        for (build, seed, invariant) in rows {
            let other = finding(build, seed, invariant).unwrap();
            assert_ne!(other, base, "{build} {seed} {invariant}");
        }
    }

    #[test]
    fn the_texts_are_hashed_as_given() {
        let text = " E\u{301} ";
        let found = finding(text, 300, text).unwrap();
        assert_eq!(found.to_string(), "000000000000ae68bdb49d583696a062");
    }

    #[test]
    fn each_byte_of_the_seed_has_its_place() {
        let found = finding("build-7", 0x0807_0605_0403_0201, "i2").unwrap();
        assert_eq!(found.to_string(), "00000000000075f6373749e7fc345f0f");
    }

    #[test]
    fn a_build_and_an_invariant_of_256_bytes_keep_their_id() {
        let found = finding(&"b".repeat(256), 1, &"i".repeat(256)).unwrap();
        assert_eq!(found.to_string(), "000000000000fb11c1872a81a8af969c");
    }

    #[test]
    fn two_splits_of_one_text_are_two_findings() {
        let all_b = 7_089_336_938_131_513_954;
        let (one, two) = (finding("ab", all_b, "c"), finding("a", all_b, "bc"));
        assert_ne!(one.unwrap(), two.unwrap());
    }

    #[test]
    fn a_text_outside_its_bound_gives_the_error_of_encode() {
        let encoded = |build: &str, invariant: &str| {
            let (build, invariant) = (build.to_owned(), invariant.to_owned());
            FailureBundle::new(BundleKey::new("k"), build, 1, invariant, vec![]).encode()
        };
        let long_build = "b".repeat(MAX_BUILD_LEN + 1);
        let long_invariant = "i".repeat(MAX_INVARIANT_LEN + 1);
        let rows = [
            ("", "i", BundleError::Malformed),
            (&long_build, "i", BundleError::TooLong),
            ("b", "", BundleError::Malformed),
            ("b", &long_invariant, BundleError::TooLong),
        ];
        for (build, invariant, error) in rows {
            let lengths = (build.len(), invariant.len());
            assert_eq!(finding(build, 1, invariant), Err(error), "{lengths:?}");
            assert_eq!(encoded(build, invariant), Err(error), "{lengths:?}");
        }
        assert!(finding(&long_build[1..], 1, "i").is_ok());
        assert!(finding("b", 1, &long_invariant[1..]).is_ok());
    }

    // Each expected id starts with twelve zeros followed by hex digits 13 through 32 of the b3sum digest.
    #[test]
    fn a_text_of_its_greatest_length_and_a_composed_letter_keep_their_ids() {
        let (build, invariant) = ("b".repeat(MAX_BUILD_LEN), "i".repeat(MAX_INVARIANT_LEN));
        let rows = [
            ((&*build, &*invariant), "000000000000fb11c1872a81a8af969c"),
            (("\u{c9}", "\u{e9}"), "0000000000007f4dbb5a3894ddaad592"),
        ];
        for ((build, invariant), id) in rows {
            let found = finding(build, 1, invariant).unwrap();
            assert_eq!(found.to_string(), id, "{build} {invariant}");
        }
    }

    #[test]
    fn a_bound_counts_bytes_and_the_build_is_judged_first() {
        let encoded = |build: &str, invariant: &str| {
            let (build, invariant) = (build.to_owned(), invariant.to_owned());
            FailureBundle::new(BundleKey::new("k"), build, 1, invariant, vec![]).encode()
        };
        let wide_build = "\u{e9}".repeat(MAX_BUILD_LEN / 2 + 1);
        let wide_invariant = "\u{e9}".repeat(MAX_INVARIANT_LEN / 2 + 1);
        let long_build = "b".repeat(MAX_BUILD_LEN + 1);
        let long_invariant = "i".repeat(MAX_INVARIANT_LEN + 1);
        let rows = [
            (&*wide_build, "i", BundleError::TooLong),
            ("b", &*wide_invariant, BundleError::TooLong),
            ("", &*long_invariant, BundleError::Malformed),
            (&*long_build, "", BundleError::TooLong),
        ];
        for (build, invariant, error) in rows {
            let lengths = (build.len(), invariant.len());
            assert_eq!(finding(build, 1, invariant), Err(error), "{lengths:?}");
            assert_eq!(encoded(build, invariant), Err(error), "{lengths:?}");
        }
        assert!(finding(&wide_build[2..], 1, &wide_invariant[2..]).is_ok());
    }

    #[test]
    fn a_build_whose_last_bytes_read_as_a_seed_is_another_finding() {
        let all_b = 7_089_336_938_131_513_954;
        let one = finding("xbbbbbbbb", 9, "c");
        let two = finding("x", all_b, "\u{1}\0\0\0\0\0\0\0c");
        assert_ne!(one.unwrap(), two.unwrap());
    }
}
