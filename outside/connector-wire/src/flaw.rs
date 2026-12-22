//! Each `Flaw` breaks one sentence of the port's documents.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flaw {
    ReadsTwice,
    AnswersAnEqualReadFromItsLastAnswer,
    StopsCallingBehindAnOutage,
    TrimsTheReference,
    ObservesAtTheNewestRow,
    ObservesNothingAtAnEnd,
    ClampsTimes,
    GarbledReadsAsEmpty,
    OutageReadsAsDenied,
    DenialReadsAsUnavailable,
    PartAndLagStatesPartAlone,
    LagUnstatedOnAnEmptyView,
    LagUnstatedWithNoWindow,
    TruncatedGivenWhole,
    LagStatesTheCurrentRevision,
    RevisionNamesTheCall,
    RevisionIsConstant,
    RevisionIsADigest,
    ReadsByPrefix,
    FoldsCase,
    WholeResourceStatesNoWindow,
    WidensLongWindows,
    StatesAWiderWindowThanItRead,
    ClosesTheWindowAtTo,
    PartStatesTheWindowAsked,
    TruncatesLongContent,
    WholeStatesNoWindow,
    StatesTheSpanOfItsRows,
    MovesLongWindows,
    PartReachesOutsideTheWindowAsked,
}

impl Flaw {
    pub const ALL: [Self; 30] = [
        Self::ReadsTwice,
        Self::AnswersAnEqualReadFromItsLastAnswer,
        Self::StopsCallingBehindAnOutage,
        Self::TrimsTheReference,
        Self::ObservesAtTheNewestRow,
        Self::ObservesNothingAtAnEnd,
        Self::ClampsTimes,
        Self::GarbledReadsAsEmpty,
        Self::OutageReadsAsDenied,
        Self::DenialReadsAsUnavailable,
        Self::PartAndLagStatesPartAlone,
        Self::LagUnstatedOnAnEmptyView,
        Self::LagUnstatedWithNoWindow,
        Self::TruncatedGivenWhole,
        Self::LagStatesTheCurrentRevision,
        Self::RevisionNamesTheCall,
        Self::RevisionIsConstant,
        Self::RevisionIsADigest,
        Self::ReadsByPrefix,
        Self::FoldsCase,
        Self::WholeResourceStatesNoWindow,
        Self::WidensLongWindows,
        Self::StatesAWiderWindowThanItRead,
        Self::ClosesTheWindowAtTo,
        Self::PartStatesTheWindowAsked,
        Self::TruncatesLongContent,
        Self::WholeStatesNoWindow,
        Self::StatesTheSpanOfItsRows,
        Self::MovesLongWindows,
        Self::PartReachesOutsideTheWindowAsked,
    ];

    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::ReadsTwice
            | Self::AnswersAnEqualReadFromItsLastAnswer
            | Self::StopsCallingBehindAnOutage => "trait 1: each call reads the resource once",
            Self::TrimsTheReference => "trait 2: every answer carries the resource asked",
            Self::ObservesAtTheNewestRow | Self::ObservesNothingAtAnEnd | Self::ClampsTimes => {
                "trait 2: every answer carries the connector's observation time"
            }
            Self::GarbledReadsAsEmpty => "448: a read with no usable answer is unavailable",
            Self::OutageReadsAsDenied | Self::DenialReadsAsUnavailable => {
                "trait 3: an outage is unavailable and a denial is denied"
            }
            Self::PartAndLagStatesPartAlone
            | Self::LagUnstatedOnAnEmptyView
            | Self::LagUnstatedWithNoWindow => "trait 5: a view known to be behind states behind",
            Self::TruncatedGivenWhole => "448 table: a partial answer has the cover part",
            Self::LagStatesTheCurrentRevision
            | Self::RevisionNamesTheCall
            | Self::RevisionIsConstant => "trait 6: the revision identifies the source's state",
            Self::RevisionIsADigest => "448 rule 7: a revision holds no digest of content",
            Self::ReadsByPrefix | Self::FoldsCase => {
                "trait 6: the reference identifies the resource asked"
            }
            Self::WholeStatesNoWindow
            | Self::StatesTheSpanOfItsRows
            | Self::MovesLongWindows
            | Self::WholeResourceStatesNoWindow
            | Self::WidensLongWindows
            | Self::StatesAWiderWindowThanItRead => {
                "448 rule 5: whole over an asked window states that window"
            }
            Self::ClosesTheWindowAtTo => "448 rule 5: the stated window is half-open",
            Self::PartStatesTheWindowAsked | Self::PartReachesOutsideTheWindowAsked => {
                "448 rule 5: part states the window read"
            }
            Self::TruncatesLongContent => "448 rule 9: a content has no size bound",
        }
    }
}
