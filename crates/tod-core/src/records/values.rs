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

/// The version of a record's form. The first version is 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SchemaVersion(u32);

impl SchemaVersion {
    /// Version 1, the form every record starts with.
    pub const FIRST: Self = Self(1);

    /// Version `version`, or `None` for 0, which comes before the first version.
    #[must_use]
    pub const fn new(version: u32) -> Option<Self> {
        if version == 0 {
            None
        } else {
            Some(Self(version))
        }
    }

    /// The version number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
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

            /// The value `value`, as a store reads it back.
            #[must_use]
            pub const fn new(value: u64) -> Self {
                Self(value)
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
}

/// A place in a source's sequence of deliveries. The source's adapter gives it meaning; the kernel only
/// orders and stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position(u64);

impl Position {
    /// The position before the first delivery. It sorts before every other position.
    pub const START: Self = Self(0);

    /// The position `value`, as the source's adapter numbers it.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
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
        for value in [0, 1, 41, u64::MAX - 1] {
            let token = FencingToken::new(value);
            assert!(token.successor().is_some_and(|next| next > token));
            let version = GoalVersion::new(value);
            assert!(version.successor().is_some_and(|next| next > version));
        }
        assert_eq!(FencingToken::new(u64::MAX).successor(), None);
        assert_eq!(GoalVersion::new(u64::MAX).successor(), None);
    }

    #[test]
    fn start_position_sorts_first() {
        assert!(Position::START < Position::new(1));
        assert!(Position::START <= Position::new(0));
    }

    #[test]
    fn schema_version_starts_at_one() {
        assert_eq!(SchemaVersion::new(0), None);
        assert_eq!(SchemaVersion::new(1), Some(SchemaVersion::FIRST));
        assert_eq!(Timestamp::from_millis(7).as_millis(), 7);
    }
}
