//! The minted identifiers and the compartment id derived from a scope's id.

use super::Timestamp;

/// Bits of an id that hold the time: milliseconds since the Unix epoch, up to the year 10889.
const TIME_BITS: u32 = 48;
/// Bits of an id that hold the random draw.
const DRAW_BITS: u32 = 128 - TIME_BITS;
const MAX_MILLIS: u64 = (1 << TIME_BITS) - 1;
const DRAW_MASK: u128 = (1 << DRAW_BITS) - 1;

/// The 128 bits of an id: the time in the top 48 bits, then the low 80 bits of the draw. A time past the
/// 48-bit range takes the largest prefix.
fn mint_bits(at: Timestamp, draw: u128) -> u128 {
    let millis = if at.as_millis() > MAX_MILLIS {
        MAX_MILLIS
    } else {
        at.as_millis()
    };
    (u128::from(millis) << DRAW_BITS) | (draw & DRAW_MASK)
}

/// Defines the minted id types: one definition, one distinct type for each name.
macro_rules! minted_id {
    ($($(#[$doc:meta])* $name:ident;)+) => {$(
        $(#[$doc])*
        ///
        /// 128 bits: 48 bits of milliseconds since the Unix epoch, then 80 random bits. Ids minted at different
        /// milliseconds sort by time; inside one millisecond the order is arbitrary.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u128);

        impl $name {
            /// Mints an id from a time reading and a random draw, both passed in as values. Only the draw's low
            /// 80 bits are used; a time past the 48-bit range takes the largest time prefix.
            #[must_use]
            pub fn mint(at: Timestamp, draw: u128) -> Self {
                Self(mint_bits(at, draw))
            }

            /// The id's 16 bytes, most significant first, so the order of the bytes is the order of the ids.
            #[must_use]
            pub const fn to_bytes(self) -> [u8; 16] {
                self.0.to_be_bytes()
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
    use super::{CompartmentId, ScopeId, TaskId};
    use crate::records::Timestamp;

    const MAX_DRAW: u128 = (1 << 80) - 1;

    #[test]
    fn earlier_millisecond_sorts_first_for_any_draw() {
        // The order is the time first, then the draw, so the extremes of the draw decide every case.
        for millis in [0, 1, 1_700_000_000_000, (1 << 48) - 2] {
            let at = Timestamp::from_millis(millis);
            let later = Timestamp::from_millis(millis + 1);
            assert!(TaskId::mint(at, MAX_DRAW) < TaskId::mint(later, 0));
            assert!(TaskId::mint(at, u128::MAX) < TaskId::mint(later, u128::MAX));
        }
        let mut draw: u128 = 0x9e37_79b9_7f4a_7c15;
        for millis in 0..256 {
            let a = draw;
            draw = draw.wrapping_mul(0x2545_f491_4f6c_dd1d).wrapping_add(1);
            let early = ScopeId::mint(Timestamp::from_millis(millis), a);
            let late = ScopeId::mint(Timestamp::from_millis(millis + 1), draw);
            assert!(early < late);
        }
    }

    #[test]
    fn mint_keeps_time_and_draw_apart() {
        let at = Timestamp::from_millis(5);
        assert_eq!(TaskId::mint(at, 1 << 80), TaskId::mint(at, 0));
        assert_ne!(TaskId::mint(at, 1), TaskId::mint(at, 2));
        let past_range = Timestamp::from_millis(u64::MAX);
        assert_eq!(
            TaskId::mint(past_range, 0),
            TaskId::mint(Timestamp::from_millis((1 << 48) - 1), 0)
        );
        let scope = ScopeId::mint(at, 3);
        assert_eq!(CompartmentId::of(scope).scope(), scope);
    }
}
