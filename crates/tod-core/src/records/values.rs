//! Time, money, versions, fencing and positions.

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

/// Defines a counter that only rises: each new value is the successor of the last.
macro_rules! rising_counter {
    ($($(#[$doc:meta])* $name:ident starts at $initial:literal;)+) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(u64);

        impl $name {
            #[doc = concat!("The initial value, ", stringify!($initial), ".")]
            pub const INITIAL: Self = Self($initial);

            /// The value `value`, as a store reads it back, or `None` below the initial value.
            #[must_use]
            pub const fn new(value: u64) -> Option<Self> {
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
    )+};
}

rising_counter! {
    /// The token of a lease. Each grant raises it, and a commit made under a lease carries it, so a commit under
    /// an older token is refused. The initial value stands before the first grant.
    FencingToken starts at 0;
    /// The version of a scope's goal and authority. A revocation stores the scope with the successor.
    GoalVersion starts at 1;
    /// The version of a record's form. Every record starts with the initial version.
    SchemaVersion starts at 1;
}

/// A place in a source's sequence of deliveries. The source's adapter gives it meaning and numbers its
/// deliveries from 1; the kernel only orders and stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position(u64);

impl Position {
    /// The position before the first delivery. It sorts before every other position.
    pub const START: Self = Self(0);

    /// The position `value`, as the source's adapter numbers it, or `None` for 0, which only `START` holds.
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
    use super::{FencingToken, GoalVersion, Position, SchemaVersion, Timestamp};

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
        assert_eq!(
            FencingToken::new(u64::MAX).and_then(FencingToken::successor),
            None
        );
        assert_eq!(
            GoalVersion::new(u64::MAX).and_then(GoalVersion::successor),
            None
        );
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
        assert_eq!(Position::new(0), None);
        assert!(Some(Position::START) < Position::new(1));
        assert_eq!(Position::new(u64::MAX).map(Position::get), Some(u64::MAX));
        assert_eq!(Timestamp::from_millis(7).as_millis(), 7);
    }
}
