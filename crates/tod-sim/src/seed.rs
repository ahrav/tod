//! The seed of a run, its named streams, and `below`, a draw below a bound.
//!
//! One case name and one seed give one sub-seed for each stream: the first eight bytes, read little-endian, of
//! the core's content hash over a length-prefixed encoding of `STREAM_TAG`, the case name, the seed and the
//! stream's label. A stream is the core's seeded generator built from its sub-seed, so a draw on one stream
//! leaves every other stream's values as they are.

use std::env::{self, VarError};

use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
use tod_core::records::ContentHash;

use crate::ports::SlotId;

/// The first field of every sub-seed's encoding. A change of the encoding takes a new tag.
pub const STREAM_TAG: &str = "tod-sim/streams/v1";

/// `below` consumes one stream value per call, for a bound of 1 too, and returns its remainder modulo `bound`.
/// The stream's position after a decision is then the same however many candidates stood.
///
/// # Panics
///
/// Where `bound` is 0.
#[must_use]
pub fn below(stream: &InMemoryEntropy, bound: u64) -> u64 {
    let draw = stream
        .next_u128()
        .checked_rem(u128::from(bound))
        .expect("a draw's bound is at least 1");
    u64::try_from(draw).expect("a remainder by a 64-bit bound fits in 64 bits")
}

/// A draw below a small bound as an index.
///
/// # Panics
///
/// Where `value` does not fit in `usize`.
#[must_use]
pub(crate) fn index(value: u64) -> usize {
    usize::try_from(value).expect("a draw below a small bound fits in usize")
}

/// An absent value is seed 0. A present value is ASCII decimal digits alone and parses as a `u64`, or gives
/// the standard library's text of why it does not; a leading `+` gives the text of an invalid digit.
///
/// # Errors
///
/// The text of `u64`'s parse error where `value` is present and does not parse.
pub fn parse_seed(value: Option<&str>) -> Result<u64, String> {
    value.map_or(Ok(0), |text| {
        // `u64` reads a leading `+` as a sign. A bare `+` gives the standard library's invalid-digit text.
        let digits = if text.starts_with('+') { "+" } else { text };
        digits.parse::<u64>().map_err(|error| error.to_string())
    })
}

/// The one read of the seed variable. The graded test files pass its result to `report::run_case`.
///
/// # Errors
///
/// The standard library's text where the variable holds text that is not Unicode, or text that `parse_seed`
/// refuses.
pub fn read_seed() -> Result<u64, String> {
    seed_of(env::var("TOD_SEED"))
}

fn seed_of(read: Result<String, VarError>) -> Result<u64, String> {
    match read {
        Ok(text) => parse_seed(Some(&text)),
        Err(VarError::NotPresent) => parse_seed(None),
        Err(error) => Err(error.to_string()),
    }
}

/// The cohort of fault words: `seed % 8` of the raw seed.
#[must_use]
pub const fn cohort(seed: u64) -> u8 {
    (seed % 8) as u8
}

/// The digit that selects an aimed episode: `(seed / 8) % 8` of the raw seed.
#[must_use]
pub const fn episode_digit(seed: u64) -> u8 {
    ((seed / 8) % 8) as u8
}

/// The run's named streams. `docs/decisions/` records which decision draws from which stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stream {
    /// The scenario's workload plan.
    Params,
    /// One slot's role steps, continued across the slot's refills.
    Workload(SlotId),
    /// The loop's pick of a slot.
    Schedule,
    /// This stream supplies the fault rate, the nested-step order and grant at gate admission, and the refill delay
    /// when the engine draws a crash.
    Fault,
    /// This stream supplies the clock move at gate admission and the clock offset at slot fill.
    Clock,
    /// The seed of `InMemoryPorts::new`, so minted ids follow the case and the seed.
    Ports,
    /// The cap of a plan whose runs make provider calls.
    Cap,
}

impl Stream {
    /// The last field of the stream's encoding; a slot's stream is `workload-<slot>`.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Params => "params".to_owned(),
            Self::Workload(slot) => format!("workload-{}", slot.0),
            Self::Schedule => "schedule".to_owned(),
            Self::Fault => "fault".to_owned(),
            Self::Clock => "clock".to_owned(),
            Self::Ports => "ports".to_owned(),
            Self::Cap => "cap".to_owned(),
        }
    }
}

/// Four fields in order, each a `u32` little-endian byte length and then its bytes: `STREAM_TAG`, the case
/// name, the seed as eight little-endian bytes, and the stream's label.
#[must_use]
pub fn encoding(case: &str, seed: u64, stream: Stream) -> Vec<u8> {
    let label = stream.label();
    let fields: [&[u8]; 4] = [
        STREAM_TAG.as_bytes(),
        case.as_bytes(),
        &seed.to_le_bytes(),
        label.as_bytes(),
    ];
    let mut bytes = Vec::new();
    for field in fields {
        let len = u32::try_from(field.len()).expect("a case name is shorter than 4 GiB");
        bytes.extend_from_slice(&len.to_le_bytes());
        bytes.extend_from_slice(field);
    }
    bytes
}

/// The first eight bytes, read little-endian, of the content hash of `encoding`.
#[must_use]
pub fn sub_seed(case: &str, seed: u64, stream: Stream) -> u64 {
    let hash = ContentHash::of(&encoding(case, seed, stream));
    let mut head = [0; 8];
    head.copy_from_slice(&hash.as_bytes()[..8]);
    u64::from_le_bytes(head)
}

/// The core's seeded generator over the stream's sub-seed.
#[must_use]
pub fn stream(case: &str, seed: u64, stream: Stream) -> InMemoryEntropy {
    InMemoryEntropy::new(sub_seed(case, seed, stream))
}

/// The streams that every case draws from at one seed, with `ports` as the seed of `InMemoryPorts::new`. The paying case
/// makes its `Stream::Cap` for itself.
#[derive(Debug)]
pub struct Streams {
    pub params: InMemoryEntropy,
    /// The stream of slot `n` stands at index `n`.
    pub workloads: Vec<InMemoryEntropy>,
    pub schedule: InMemoryEntropy,
    pub fault: InMemoryEntropy,
    pub clock: InMemoryEntropy,
    pub ports: u64,
}

impl Streams {
    #[must_use]
    pub fn new(case: &str, seed: u64, slots: u16) -> Self {
        let workload = |slot| stream(case, seed, Stream::Workload(SlotId(slot)));
        Self {
            params: stream(case, seed, Stream::Params),
            workloads: (0..slots).map(workload).collect(),
            schedule: stream(case, seed, Stream::Schedule),
            fault: stream(case, seed, Stream::Fault),
            clock: stream(case, seed, Stream::Clock),
            ports: sub_seed(case, seed, Stream::Ports),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};

    use std::env::VarError;

    use super::{
        Stream, Streams, below, cohort, encoding, episode_digit, parse_seed, seed_of, stream,
        sub_seed,
    };
    use crate::ports::SlotId;

    const CASE: &str = "sim::i6::stale_holder_is_fenced_inside_a_verb";

    const STREAMS: [Stream; 7] = [
        Stream::Params,
        Stream::Workload(SlotId(0)),
        Stream::Workload(SlotId(1)),
        Stream::Schedule,
        Stream::Fault,
        Stream::Clock,
        Stream::Ports,
    ];

    /// The written vectors of `docs/decisions/`: for each seed, the sub-seeds of `CASE` in the order of
    /// `STREAMS`.
    const VECTORS: [(u64, [u64; 7]); 4] = [
        (
            0,
            [
                0xb8fd_f299_fd79_d2c1,
                0x6010_678c_73af_08d9,
                0x9590_c510_999b_7a5c,
                0x46d1_2f0a_1336_adea,
                0xc4a5_7f0b_8ce4_d8ea,
                0xa1ca_3562_92cf_6ad1,
                0x3ba0_81ff_a23f_f5a8,
            ],
        ),
        (
            1,
            [
                0x0e4f_55dc_4c6c_bdb3,
                0x64fe_239d_b1b7_937f,
                0xd020_01e1_6c40_4c19,
                0x0ba9_02e1_679a_ba05,
                0x854b_b404_71a6_36f5,
                0xed4b_056c_7b53_ccbc,
                0xf512_ba48_f5ad_05b2,
            ],
        ),
        (
            4_294_967_296,
            [
                0x96cf_1f0f_ad8c_6cb3,
                0x863b_3514_a476_1cca,
                0x3217_9853_052d_f4d9,
                0x46d2_8c67_873b_332a,
                0x011a_a35d_a516_5bff,
                0xcc52_af67_9eb9_c3c8,
                0xfd49_ac92_d01d_1c94,
            ],
        ),
        (
            u64::MAX,
            [
                0x66b4_0088_bf0c_8022,
                0x0e8b_84c8_d751_0d74,
                0x8396_c04d_0bd0_341c,
                0x14db_6872_4447_378b,
                0x8287_d08a_0fdb_6a17,
                0xd961_8382_4686_6ad5,
                0xdad9_f113_2bbf_b846,
            ],
        ),
    ];

    #[test]
    fn sub_seeds_equal_the_written_vectors_and_differ_by_stream_and_seed() {
        let mut seen = BTreeSet::new();
        for (seed, vector) in VECTORS {
            for (stream, expected) in STREAMS.into_iter().zip(vector) {
                let found = sub_seed(CASE, seed, stream);
                assert_eq!(found, expected, "seed {seed}, stream {stream:?}");
                assert!(
                    seen.insert(found),
                    "seed {seed}, stream {stream:?} repeats a sub-seed"
                );
            }
        }
        assert_eq!(seen.len(), 28);
        let other = sub_seed(
            "sim::i6::two_workers_crash_one_other_finishes",
            0,
            Stream::Fault,
        );
        assert!(!seen.contains(&other), "the case name enters the sub-seed");
    }

    #[test]
    fn the_encoding_prefixes_each_field_with_its_length() {
        let mut expected = vec![18, 0, 0, 0];
        expected.extend_from_slice(b"tod-sim/streams/v1");
        expected.extend_from_slice(&[1, 0, 0, 0, b'c', 8, 0, 0, 0]);
        expected.extend_from_slice(&[1, 2, 0, 0, 0, 0, 0, 0]);
        expected.extend_from_slice(&[10, 0, 0, 0]);
        expected.extend_from_slice(b"workload-3");
        assert_eq!(encoding("c", 0x0201, Stream::Workload(SlotId(3))), expected);
        let wide = encoding("\u{e9}", 0, Stream::Params);
        assert_eq!(wide[22..28], [2, 0, 0, 0, 0xc3, 0xa9], "a byte length");
        let last = Stream::Workload(SlotId(u16::MAX)).label();
        assert_eq!(last, "workload-65535", "a slot's number in decimal");
        let labels: Vec<String> = STREAMS.iter().map(|s| s.label()).collect();
        let written = [
            "params",
            "workload-0",
            "workload-1",
            "schedule",
            "fault",
            "clock",
            "ports",
        ];
        assert_eq!(labels, written);
    }

    #[test]
    fn an_absent_seed_is_zero_and_text_that_is_no_decimal_u64_is_an_error() {
        assert_eq!(parse_seed(None), Ok(0));
        assert_eq!(parse_seed(Some("0")), Ok(0));
        assert_eq!(parse_seed(Some("18446744073709551615")), Ok(u64::MAX));
        let digit = "x7".parse::<u64>().expect_err("x7 is no decimal");
        assert_eq!(parse_seed(Some("x7")), Err(digit.to_string()));
        assert_eq!(parse_seed(Some("007")), Ok(7));
        for text in [
            "",
            "18446744073709551616",
            "-1",
            " 7",
            "0x10",
            "+7",
            "+0",
            "+",
        ] {
            assert!(parse_seed(Some(text)).is_err(), "{text:?} parses");
        }
        assert_eq!(parse_seed(Some("+7")), Err(digit.to_string()));
        for other in (0..=127).map(char::from) {
            if other.is_ascii_digit() {
                continue;
            }
            for text in [
                format!("{other}7"),
                format!("7{other}"),
                format!("7{other}7"),
            ] {
                assert!(parse_seed(Some(&text)).is_err(), "{text:?} parses");
            }
        }
        assert!(
            parse_seed(Some("\u{667}")).is_err(),
            "a digit outside ASCII"
        );
    }

    #[test]
    fn the_read_of_the_variable_maps_each_result() {
        assert_eq!(seed_of(Err(VarError::NotPresent)), Ok(0));
        assert_eq!(seed_of(Ok("7".to_owned())), Ok(7));
        let digit = "x7".parse::<u64>().expect_err("x7 is no decimal");
        assert_eq!(seed_of(Ok("x7".to_owned())), Err(digit.to_string()));
        for text in ["", " 7", "7 ", "7\n", "+7"] {
            assert!(seed_of(Ok(text.to_owned())).is_err(), "{text:?} parses");
        }
        let raw = VarError::NotUnicode(std::ffi::OsString::from("7"));
        let text = raw.to_string();
        assert_eq!(seed_of(Err(raw)), Err(text));
    }

    #[test]
    fn a_draw_on_one_stream_leaves_the_others_as_they_are() {
        let plain = Streams::new(CASE, 7, 2);
        let moved = Streams::new(CASE, 7, 2);
        let _ = below(&moved.fault, 3);
        let _ = moved.params.next_u128();
        for _ in 0..16 {
            assert_eq!(plain.schedule.next_u128(), moved.schedule.next_u128());
            assert_eq!(plain.clock.next_u128(), moved.clock.next_u128());
            assert_eq!(
                plain.workloads[1].next_u128(),
                moved.workloads[1].next_u128()
            );
        }
        assert_ne!(plain.fault.next_u128(), moved.fault.next_u128());
    }

    #[test]
    fn the_streams_draw_as_the_generators_of_the_written_vectors() {
        for (seed, vector) in VECTORS {
            let built = Streams::new(CASE, seed, 2);
            assert_eq!(built.ports, vector[6], "seed {seed}");
            let pairs = [
                (&built.params, vector[0]),
                (&built.workloads[0], vector[1]),
                (&built.workloads[1], vector[2]),
                (&built.schedule, vector[3]),
                (&built.fault, vector[4]),
                (&built.clock, vector[5]),
            ];
            for (stream, written) in pairs {
                let fresh = InMemoryEntropy::new(written);
                for _ in 0..4 {
                    assert_eq!(stream.next_u128(), fresh.next_u128(), "seed {seed}");
                }
            }
        }
    }

    #[test]
    fn the_streams_are_the_generators_of_their_sub_seeds() {
        let streams = Streams::new(CASE, 9, 3);
        assert_eq!(streams.workloads.len(), 3);
        assert_eq!(streams.ports, sub_seed(CASE, 9, Stream::Ports));
        let pairs = [
            (&streams.params, Stream::Params),
            (&streams.workloads[2], Stream::Workload(SlotId(2))),
            (&streams.schedule, Stream::Schedule),
            (&streams.fault, Stream::Fault),
            (&streams.clock, Stream::Clock),
        ];
        for (built, named) in pairs {
            let fresh = stream(CASE, 9, named);
            for _ in 0..4 {
                assert_eq!(built.next_u128(), fresh.next_u128(), "{named:?}");
            }
        }
    }

    #[test]
    fn the_cohort_and_the_episode_digit_come_from_the_raw_seed() {
        let table = [
            (0, 0, 0),
            (7, 7, 0),
            (8, 0, 1),
            (63, 7, 7),
            (64, 0, 0),
            (4_294_967_296, 0, 0),
            (u64::MAX, 7, 7),
        ];
        for (seed, c, d) in table {
            assert_eq!((cohort(seed), episode_digit(seed)), (c, d), "seed {seed}");
        }
    }
}
