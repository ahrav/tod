//! Time, money, versions, fencing and positions.

use std::fmt;

/// Why a rising counter's conversion refused a number: it lies below the counter's initial value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CounterError;

impl fmt::Display for CounterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the number is below the counter's initial value")
    }
}

impl std::error::Error for CounterError {}

#[derive(serde::Serialize, serde::Deserialize)]
/// A point in time: milliseconds since the Unix epoch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(u64);

impl Timestamp {
    /// The time `millis` milliseconds after the Unix epoch.
    #[must_use]
    pub const fn from_millis(millis: u64) -> Self {
        Self(millis)
    }

    /// Milliseconds since the Unix epoch.
    #[must_use]
    pub const fn as_millis(self) -> u64 {
        self.0
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
/// An amount of money: a whole count of billionths of a dollar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cost(u64);

impl Cost {
    /// The cost of `billionths` billionths of a dollar.
    #[must_use]
    pub const fn from_billionths(billionths: u64) -> Self {
        Self(billionths)
    }

    /// The cost in billionths of a dollar.
    #[must_use]
    pub const fn billionths(self) -> u64 {
        self.0
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A spend cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Budget {
    cap: Cost,
}

impl Budget {
    /// A budget whose cap is `cap`.
    #[must_use]
    pub const fn capped_at(cap: Cost) -> Self {
        Self { cap }
    }

    /// The most this budget allows to be spent.
    #[must_use]
    pub const fn cap(self) -> Cost {
        self.cap
    }
}

macro_rules! rising_counter {
    ($($(#[$doc:meta])* $name:ident starts at $initial:literal;)+) => {$(
        #[derive(serde::Serialize, serde::Deserialize)]
        #[serde(try_from = "u64")]
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            #[doc = concat!("The initial value, ", stringify!($initial), ".")]
            pub const INITIAL: Self = Self($initial);

            /// The value `value`, as a store reads it back, or `None` below the initial value.
            #[must_use]
            pub const fn new(value: u64) -> Option<Self> {
                // `checked_sub` tests `value >= $initial` for every start; when `$initial` is 0, subtraction
                // succeeds for every `u64`.
                match value.checked_sub($initial) {
                    Some(_) => Some(Self(value)),
                    None => None,
                }
            }

            /// The value as a number.
            #[must_use]
            pub const fn get(self) -> u64 {
                self.0
            }

            /// The next value, greater than this one, or `None` at the largest value.
            #[must_use]
            pub const fn successor(self) -> Option<Self> {
                match self.0.checked_add(1) {
                    Some(next) => Some(Self(next)),
                    None => None,
                }
            }
        }

        /// The conversion a decode runs: it accepts what `new` accepts and refuses a number below the initial
        /// value with `CounterError`.
        impl TryFrom<u64> for $name {
            type Error = CounterError;

            fn try_from(value: u64) -> Result<Self, CounterError> {
                Self::new(value).ok_or(CounterError)
            }
        }
    )+};
}

rising_counter! {
    /// `FencingToken::new` returns `Some` for every `u64`.
    FencingToken starts at 0;
    /// The version of a scope's goal and authority. A revocation stores the scope with the successor.
    GoalVersion starts at 1;
    /// The version of a record's form. Every record starts with the initial version.
    SchemaVersion starts at 1;
}

impl FencingToken {
    /// Whether this presented token passes a fence: true exactly when `stored`, the task row's token or `None`
    /// where no task row stands, is `Some` and holds this token's value.
    #[must_use]
    pub const fn passes(self, stored: Option<Self>) -> bool {
        match stored {
            Some(s) => self.get() == s.get(),
            None => false, // absent task
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
/// A place in a source's sequence of deliveries. The source's adapter gives it meaning and numbers its
/// deliveries upward from a start of its own choosing above 0; the kernel only orders and stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position(u64);

impl Position {
    /// The position before the first delivery. It sorts before every other position.
    pub const START: Self = Self(0);

    /// The position `value`, as the source's adapter numbers it, or `None` for 0, which only `START` holds.
    /// Decode a stored 0 as `START`.
    #[must_use]
    pub const fn new(value: u64) -> Option<Self> {
        if value == 0 { None } else { Some(Self(value)) }
    }

    /// The position as the source's adapter numbers it.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::{Budget, Cost, FencingToken, GoalVersion, Position, SchemaVersion, Timestamp};

    #[test]
    fn successor_is_greater() {
        for value in [1, 41, u64::MAX - 1] {
            let token = FencingToken::new(value).unwrap();
            assert_eq!(token.successor().map(FencingToken::get), Some(value + 1));
            assert!(token.successor() > Some(token));
            let version = GoalVersion::new(value).unwrap();
            assert_eq!(version.successor().map(GoalVersion::get), Some(value + 1));
            assert!(version.successor() > Some(version));
        }
        assert_eq!(FencingToken::INITIAL.successor(), FencingToken::new(1));
        let token = FencingToken::new(u64::MAX).unwrap();
        assert_eq!((token.get(), token.successor()), (u64::MAX, None));
        let version = GoalVersion::new(u64::MAX).unwrap();
        assert_eq!((version.get(), version.successor()), (u64::MAX, None));
        let schema = SchemaVersion::new(u64::MAX).unwrap();
        assert_eq!((schema.get(), schema.successor()), (u64::MAX, None));
    }

    #[test]
    fn versions_start_at_one() {
        assert_eq!(GoalVersion::new(0), None);
        assert_eq!(GoalVersion::new(1), Some(GoalVersion::INITIAL));
        assert_eq!(SchemaVersion::new(0), None);
        assert_eq!(SchemaVersion::INITIAL.get(), 1);
        assert_eq!(FencingToken::new(0), Some(FencingToken::INITIAL));
    }

    #[test]
    fn start_position_sorts_first() {
        let at = |value| Position::new(value).unwrap();
        assert_eq!(Position::new(0), None);
        assert_eq!(Position::START.get(), 0);
        assert!(Position::START < at(1));
        assert_eq!(at(1).get(), 1);
        assert!(at(1) < at(2));
        assert!(at(u64::MAX - 1) < at(u64::MAX));
        assert_eq!(at(u64::MAX).get(), u64::MAX);
    }

    #[test]
    fn plain_values_read_back() {
        assert_eq!(Timestamp::from_millis(7).as_millis(), 7);
        for millis in [1_700_000_000_000, u64::MAX - 1] {
            assert!(Timestamp::from_millis(millis) < Timestamp::from_millis(millis + 1));
        }
        for billionths in [37, 5_000_000_001] {
            let cost = Cost::from_billionths(billionths);
            assert_eq!(cost.billionths(), billionths);
            assert_eq!(Budget::capped_at(cost).cap().billionths(), billionths);
        }
        assert_ne!(
            Budget::capped_at(Cost::from_billionths(37)),
            Budget::capped_at(Cost::from_billionths(38))
        );
    }
}
