//! The minted identifiers and the compartment id derived from a scope's id.

use super::Timestamp;

const TIME_BITS: u32 = 48;
/// Bits of an id that hold the random draw.
const DRAW_BITS: u32 = 128 - TIME_BITS;
const MAX_MILLIS: u64 = (1 << TIME_BITS) - 1;
const DRAW_MASK: u128 = (1 << DRAW_BITS) - 1;

fn mint_bits(at: Timestamp, draw: u128) -> Option<u128> {
    let millis = at.as_millis();
    (millis <= MAX_MILLIS).then(|| (u128::from(millis) << DRAW_BITS) | (draw & DRAW_MASK))
}

const ID_DIGITS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdTextError;

impl std::fmt::Display for IdTextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an id's text is 32 lowercase hexadecimal digits")
    }
}

impl std::error::Error for IdTextError {}

fn id_bits(text: &str) -> Result<u128, IdTextError> {
    let digit = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    if text.len() != ID_DIGITS || !text.as_bytes().iter().all(digit) {
        return Err(IdTextError);
    }
    u128::from_str_radix(text, 16).map_err(|_| IdTextError)
}

/// Defines the minted id types: one definition, one distinct type for each name.
macro_rules! minted_id {
    ($($(#[$doc:meta])* $name:ident;)+) => {$(
        $(#[$doc])*
        ///
        /// 128 bits: 48 bits of milliseconds since the Unix epoch, then 80 random bits. Ids minted at different
        /// milliseconds sort by time; inside one millisecond the order is arbitrary. The id encodes the
        /// timestamp the caller passes to `mint`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u128);

        impl $name {
            /// `mint` uses the low 80 bits of `draw` and returns `None` when `at.as_millis()` exceeds
            /// 2^48 - 1.
            #[must_use]
            pub fn mint(at: Timestamp, draw: u128) -> Option<Self> {
                mint_bits(at, draw).map(Self)
            }

            /// The id's 16 bytes, most significant first, so the order of the bytes is the order of the ids.
            #[must_use]
            pub const fn to_bytes(self) -> [u8; 16] {
                self.0.to_be_bytes()
            }

            pub(crate) const fn from_bytes(bytes: [u8; 16]) -> Self {
                Self(u128::from_be_bytes(bytes))
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{:032x}", self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = IdTextError;

            fn from_str(text: &str) -> Result<Self, IdTextError> {
                id_bits(text).map(Self)
            }
        }

        /// Serde represents each id as a fixed-size array of 16 bytes, most significant byte first.
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serde::Serialize::serialize(&self.to_bytes(), serializer)
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                <[u8; 16] as serde::Deserialize>::deserialize(deserializer).map(Self::from_bytes)
            }
        }
    )+};
}

minted_id! {
    /// The id of a scope.
    ScopeId;
    /// The id of an inbox event.
    EventId;
    /// The id of a task.
    TaskId;
    /// The id of one run of a model session.
    RunId;
    /// The id of a trace entry.
    TraceId;
    /// The id of a subject.
    SubjectId;
    /// The id of a link between two subjects.
    LinkId;
    /// The id of a claim.
    ClaimId;
    /// The id that ties a wait to the event that completes it.
    CorrelationId;
    /// The id of a worker.
    WorkerId;
    /// The id of a note.
    NoteId;
}

impl ScopeId {
    /// The store's own scope: all 128 bits set, the last value of the id's range. Its record holds the store's
    /// pause.
    pub const STORE: Self = Self(u128::MAX);
}

#[derive(serde::Serialize, serde::Deserialize)]
/// The id of a compartment, derived from the id of the scope that bounds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompartmentId(ScopeId);

impl CompartmentId {
    /// The compartment that the scope `scope` bounds.
    #[must_use]
    pub const fn of(scope: ScopeId) -> Self {
        Self(scope)
    }

    /// The id of the scope that bounds this compartment.
    #[must_use]
    pub const fn scope(self) -> ScopeId {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::{CompartmentId, IdTextError, NoteId, ScopeId, TaskId};
    use crate::records::Timestamp;

    const MAX_DRAW: u128 = (1 << 80) - 1;
    const LAST_MILLI: u64 = (1 << 48) - 1;

    fn task(millis: u64, draw: u128) -> TaskId {
        TaskId::mint(Timestamp::from_millis(millis), draw).unwrap()
    }

    #[test]
    fn earlier_millisecond_sorts_first_for_any_draw() {
        // At adjacent milliseconds, the earlier id's largest draw against the later id's smallest bounds every
        // pair of draws.
        for millis in [0, 1, (1 << 32) - 1, 1_700_000_000_000, LAST_MILLI - 1] {
            assert!(task(millis, MAX_DRAW) < task(millis + 1, 0));
            assert!(task(millis, u128::MAX) < task(millis + 1, u128::MAX));
        }
    }

    #[test]
    fn a_time_past_the_range_has_no_id() {
        assert!(TaskId::mint(Timestamp::from_millis(LAST_MILLI), MAX_DRAW).is_some());
        for millis in [1 << 48, u64::MAX] {
            assert_eq!(TaskId::mint(Timestamp::from_millis(millis), 0), None);
        }
    }

    #[test]
    fn an_id_has_one_text() {
        let id = task(1, 2);
        assert_eq!(id.to_string(), "00000000000100000000000000000002");
        assert_eq!(ScopeId::STORE.to_string(), "f".repeat(32));
        let mut state = 0x9e37_79b9_7f4a_7c15_u128;
        for _ in 0..64 {
            state = state.wrapping_mul(0x2545_f491_4f6c_dd1d).wrapping_add(1);
            let millis = Timestamp::from_millis(u64::try_from(state >> 80).unwrap());
            let id = TaskId::mint(millis, state).unwrap();
            assert_eq!(id.to_string().parse::<TaskId>(), Ok(id));
            let scope = ScopeId::mint(millis, state >> 7).unwrap();
            assert_eq!(scope.to_string().parse::<ScopeId>(), Ok(scope));
            let note = NoteId::mint(millis, state >> 13).unwrap();
            assert_eq!(note.to_string().parse::<NoteId>(), Ok(note));
        }
        for text in [
            "00000000000100000000000000000002",
            &"f".repeat(32),
            &"0".repeat(32),
            "0123456789abcdef0123456789abcdef",
        ] {
            let parsed: TaskId = text.parse().unwrap();
            assert_eq!(parsed.to_string(), text, "parse then print is the identity");
        }
        let refused = [
            String::new(),
            "0".repeat(31),
            "0".repeat(33),
            "0000000000010000000000000000000A".to_owned(),
            format!("+{}", "0".repeat(31)),
            format!("0x{}", "0".repeat(30)),
            format!(" {}", "0".repeat(31)),
            format!("{}\u{660}", "0".repeat(30)),
        ];
        for text in refused {
            assert_eq!(
                text.parse::<TaskId>(),
                Err(IdTextError),
                "{text:?} is refused"
            );
        }
    }

    #[test]
    fn mint_keeps_time_and_draw_apart() {
        // The time is even, so a draw bit 80 that escaped the mask would change the time's last byte.
        let garbage = 0xffff_ffff_ffff << 80;
        assert_eq!(task(4, garbage | 1), task(4, 1));
        assert_ne!(task(5, 1), task(5, 2));
        let id = task(0x0102_0304_0506, garbage | 0x0708_090a_0b0c_0d0e_0f10);
        assert_eq!(
            id.to_bytes(),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]
        );
        let scope = ScopeId::mint(Timestamp::from_millis(5), 3).unwrap();
        assert_eq!(CompartmentId::of(scope).scope(), scope);
    }
}
