#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flaw {
    #[default]
    None,
    PartAsWhole,
    AnyRequestId,
    WaitsPastDeadline,
    DeafToCancel,
    AnyRevision,
    CountsHits,
    OffersEveryOwnRecord,
    StaleAsFresh,
    GapAsWhole,
    NoReplyAsEmpty,
    UnreportedAsWhole,
    AnyVersion,
    AnyBinding,
    ReusesIds,
    CounterAlone,
    CachesReads,
    KeepsOldRevision,
    KeepsAcrossBind,
    KeyAlone,
    MissingAsEmpty,
    DeniedAsMissing,
    UnavailableAsMissing,
    OverLimit,
    UnaskedSource,
    RetriesDenial,
    DropsGaps,
    GoesOn,
    RowsAsksAgain,
    RowsAsksOnce,
    ResumesBinding,
    ResumesRevisions,
}

pub const TOLD: &str =
    "an empty complete search differs from a partial, stale, denied or unavailable one";
pub const PRIVATE: &str = "a hidden key leaves no trace";
pub const REJECTED: &str = "another version or another request's reply is rejected";
pub const IGNORED: &str = "a reply behind a cancel or a deadline is passed over";
pub const RECORDED: &str = "a gap is recorded and a step stops where needed evidence is missing";
pub const READ_ROW: &str =
    "a read gives content under the expected revision, or one of four other outcomes";
pub const FIND_ROW: &str = "a find gives keys with their source and revision";
pub const LIMIT: &str = "a find gives at most the limit";
pub const SOURCES: &str = "a find covers the sources asked";
pub const BIND_ROW: &str = "a binding holds for the scope it was made for";

/// Each `FLAWS` entry identifies the contract requirement its flaw violates.
pub const FLAWS: [(Flaw, &str, bool); 27] = [
    (Flaw::PartAsWhole, TOLD, true),
    (Flaw::AnyRequestId, REJECTED, true),
    (Flaw::WaitsPastDeadline, IGNORED, true),
    (Flaw::DeafToCancel, IGNORED, true),
    (Flaw::AnyRevision, READ_ROW, true),
    (Flaw::CountsHits, PRIVATE, true),
    (Flaw::OffersEveryOwnRecord, PRIVATE, true),
    (Flaw::StaleAsFresh, TOLD, false),
    (Flaw::GapAsWhole, TOLD, false),
    (Flaw::NoReplyAsEmpty, TOLD, false),
    (Flaw::UnreportedAsWhole, TOLD, false),
    (Flaw::AnyVersion, REJECTED, false),
    (Flaw::AnyBinding, REJECTED, false),
    (Flaw::ReusesIds, REJECTED, false),
    (Flaw::CounterAlone, REJECTED, false),
    (Flaw::CachesReads, READ_ROW, false),
    (Flaw::KeepsOldRevision, READ_ROW, false),
    (Flaw::KeepsAcrossBind, BIND_ROW, false),
    (Flaw::KeyAlone, FIND_ROW, false),
    (Flaw::MissingAsEmpty, READ_ROW, false),
    (Flaw::DeniedAsMissing, READ_ROW, false),
    (Flaw::UnavailableAsMissing, READ_ROW, false),
    (Flaw::OverLimit, LIMIT, false),
    (Flaw::UnaskedSource, SOURCES, false),
    (Flaw::RetriesDenial, RECORDED, false),
    (Flaw::DropsGaps, RECORDED, false),
    (Flaw::GoesOn, RECORDED, false),
];

pub const ROWS_ALONE: [Flaw; 2] = [Flaw::RowsAsksAgain, Flaw::RowsAsksOnce];
