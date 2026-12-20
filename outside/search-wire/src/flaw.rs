#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flaw {
    PartialShardsAsWhole,
    CutAsWhole,
    BadDocSkipped,
    StaleAsFresh,
    IndexOkBehindView,
    DeniedAsEmpty,
    DeniedAsUnavailable,
    DeniedIndexOk,
    UnknownSpaceRefused,
    UnreachedAsEmpty,
    DeclinedAsEmpty,
    NoReplyAsEmpty,
    BrokenReplyAsEmpty,
    UnavailableAsRefused,
    FailedIndexOk,
    LostIndexOk,
    EveryFailureUnknown,
    NoLimit,
    LimitPlusOne,
    LimitInU32,
    FirstPageAlone,
    OneSpace,
    KeyBytesAlone,
    KeepsOldText,
    IndexWithoutWait,
    CachesAnswers,
    TextCutAt64,
    IndexEmptyTextSkipped,
    ZeroHitsRefused,
}

/// `Merge(a, b)` means the adapter reports provider outcome `a` as `b`. `Stated` quotes the trait requirement
/// that the corresponding `Flaw` violates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Breaks {
    Merge(&'static str, &'static str),
    Stated(&'static str),
}

const HOLDS: &str = "`index` holds `text` for `key` in `compartment`";
const REPLACES: &str = "replacing the text indexed there for `key` before";
const OWN: &str = "Text indexed in another compartment never contributes to a match";
const SEES: &str = "A query made after `index` answers `Ok` sees the new text";
const EVERY: &str = "A query gives every distinct matching key when they number at most `limit`";
const AT_MOST: &str = "`query` gives at most `limit` keys";

pub const FLAWS: [(Flaw, Breaks); 29] = [
    (
        Flaw::PartialShardsAsWhole,
        Breaks::Merge("partial", "complete"),
    ),
    (Flaw::CutAsWhole, Breaks::Merge("partial", "complete")),
    (Flaw::BadDocSkipped, Breaks::Merge("partial", "complete")),
    (Flaw::StaleAsFresh, Breaks::Merge("stale", "complete")),
    (Flaw::IndexOkBehindView, Breaks::Merge("stale", "complete")),
    (Flaw::DeniedAsEmpty, Breaks::Merge("denied", "empty")),
    (
        Flaw::DeniedAsUnavailable,
        Breaks::Merge("denied", "unavailable"),
    ),
    (Flaw::DeniedIndexOk, Breaks::Merge("denied", "complete")),
    (Flaw::UnknownSpaceRefused, Breaks::Merge("empty", "denied")),
    (
        Flaw::UnreachedAsEmpty,
        Breaks::Merge("unavailable", "empty"),
    ),
    (Flaw::DeclinedAsEmpty, Breaks::Merge("unavailable", "empty")),
    (Flaw::NoReplyAsEmpty, Breaks::Merge("unavailable", "empty")),
    (
        Flaw::BrokenReplyAsEmpty,
        Breaks::Merge("unavailable", "empty"),
    ),
    (
        Flaw::UnavailableAsRefused,
        Breaks::Merge("unavailable", "denied"),
    ),
    (
        Flaw::FailedIndexOk,
        Breaks::Merge("unavailable", "complete"),
    ),
    (Flaw::LostIndexOk, Breaks::Merge("unavailable", "complete")),
    (
        Flaw::EveryFailureUnknown,
        Breaks::Merge("denied", "unavailable"),
    ),
    (Flaw::NoLimit, Breaks::Stated(AT_MOST)),
    (Flaw::LimitPlusOne, Breaks::Stated(AT_MOST)),
    (Flaw::LimitInU32, Breaks::Stated(EVERY)),
    (Flaw::FirstPageAlone, Breaks::Stated(EVERY)),
    (Flaw::OneSpace, Breaks::Stated(OWN)),
    (Flaw::KeyBytesAlone, Breaks::Stated(HOLDS)),
    (Flaw::KeepsOldText, Breaks::Stated(REPLACES)),
    (Flaw::IndexWithoutWait, Breaks::Stated(SEES)),
    (Flaw::CachesAnswers, Breaks::Stated(SEES)),
    (Flaw::TextCutAt64, Breaks::Stated(HOLDS)),
    (Flaw::IndexEmptyTextSkipped, Breaks::Stated(REPLACES)),
    (Flaw::ZeroHitsRefused, Breaks::Stated(EVERY)),
];
