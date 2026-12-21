macro_rules! flaws {
    ($($name:ident => $sentence:literal,)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Flaw {
            None,
            $($name,)+
        }

        impl Flaw {
            pub const ALL: &[Self] = &[$(Self::$name,)+];

            /// `sentence` identifies the rule a flaw violates and returns `""` for `Flaw::None`.
            pub const fn sentence(self) -> &'static str {
                match self {
                    Self::None => "",
                    $(Self::$name => $sentence,)+
                }
            }
        }
    };
}

flaws! {
    ABindAtAVersionNotOffered => "C3 version; the Bind row",
    ABindGrantsATakenSource => "states: take_source",
    ABindRefusesTheVersionAheadOfAnOutage => "open choice 2: Unavailable ahead of a refusal for the version",
    ABindWithNoOperationIsBound => "rule rejected-request",
    ABindingIdIsGivenAgainBehindARestart => "C18",
    ABindingOutlivesARestart => "C4",
    ABindingOutlivesItsStatedEnd => "C23",
    ABindingStatesAnEndBehindItsBind => "C23",
    ABindingStatesAnotherPrincipal => "C2",
    ADenialSpeaksOfTheKeysTheSourceHolds => "open choice 2: Denied for every key of a taken source",
    AFindIsServedUnderABindingForRead => "C10 never held",
    AFindPassesItsLimit => "the values: limit",
    AFindServesASourceNeverHeld => "C10 never held",
    AHiddenKeyReadsDenied => "C10",
    AHiddenMatchMovesMore => "C15",
    AHiddenMatchTurnsTheOrder => "C15",
    AHitIsGivenTwice => "the suite's rule on distinct hits",
    AKeyIsComparedWithoutItsCase => "the values: byte for byte",
    ALagOfTheCandidatesIsNotStated => "faults: a source control takes the candidates' source tod as any other",
    ALagCountsAWriteToAHiddenKey => "faults: a write that changes nothing the principal reads moves neither the state nor the view",
    ALagIsNotStated => "C13",
    ALagServesAKeyTheViewHides => "C10; states: lag_stated",
    APartIsHandedOnAsTheWhole => "C13",
    AReadStatesNoLag => "C11",
    ARecordBehindADeleteCountsAnew => "states: record, delete; C9",
    ARecordHitStatesAnotherVersion => "the Find row: the row version its candidate carried",
    AReplyNamesNoBinding => "C22",
    AReplySpeaksAnotherVersion => "C19",
    ARestartForgetsTheHides => "states: hide",
    ARestartForgetsTheTakenSources => "states: take_source",
    AScopeIsKeyedBySessionName => "C18",
    ASessionNameSelects => "the values: session name",
    ASourceNameIsComparedWithoutItsTrailingSpace => "the values: byte for byte",
    ASourceNeverHeldReadsDenied => "C10 never held",
    ASourceThatIsDownReadsWhole => "states: source_down",
    ATakenSourceReadsMissing => "C10",
    ATakenSourceStillGivesHits => "states: take_source",
    AVersionRefusalListsAnOfferedVersion => "C3 version",
    AVersionRefusalListsNothing => "C3 version",
    AViewCountsEveryWrite => "C15",
    AnAdapterDropsTheSessionName => "the Bind row: a session name where the caller gives one",
    AnAdapterFillsAnUnreportedCover => "C8",
    AnAdapterGivesARecordHitItsCandidatesVersion => "the Find row: the row version its candidate carried",
    AnAdapterGivesContentTheExpectedRevision => "C9",
    AnAdapterKeepsABindingForTheNextBind => "accepting a reply: an earlier Bind",
    AnAdapterKeepsContentBetweenCalls => "C17",
    AnAdapterNamesTheBindingItAsked => "C22",
    AnAdapterReadsADeniedCoverAsUnavailable => "C13",
    AnAdapterReadsAPartAsTheWhole => "C13",
    AnAdapterReadsAnUnreadableReplyAsEmpty => "C13: a failed read is Unavailable",
    AnAdapterReadsBehindAsCurrent => "C13",
    AnAdapterReadsEndedAsUnavailable => "C4",
    AnAdapterReadsMissingAsDenied => "C10",
    AnAdapterSendsEachSourceOnce => "rule rejected-request",
    AnAdapterSpeaksItsOwnVersion => "C19",
    AnAdapterStatesItsOwnGrants => "C3 scope; the Bind row",
    AnAdapterStatesItsOwnParty => "C2",
    AnAdapterStatesItsOwnRequestId => "accepting a reply: a binding of an earlier Bind",
    AnAdapterTakesABindingOfAnotherParty => "C2",
    AnAdapterTakesTheFirstFrame => "accepting a reply: a transport of messages",
    AnEmptyFindStatesMore => "the suite's rule on more",
    AnEndedBindingIsToldAheadOfAnOutage => "open choice 2: Unavailable ahead of Ended",
    AnEndedBindingReadsUnavailable => "C4",
    AnOutageAnswersAnEmptyResult => "states: available",
    ChangedCarriesTheExpectedRevision => "C10",
    ClearLiftsTheTakenSources => "states: clear",
    ContentIsCutAtSixteenBytes => "the values: content",
    EntriesKeyedWithoutTheWorkspace => "rule workspaces-apart",
    MoreIsNeverStated => "the Find row: more",
    RevisionHoldsADigest => "C16",
    RevisionHoldsTheText => "C16",
    RevisionsFromOneCount => "C16",
    TheCoverOfTheCandidatesIsLeftOut => "the values: one cover under the source name tod",
    TheCurrentContentIsMarkedBehindUnderALag => "states: lag_stated",
    TheCurrentContentIsServedInPlaceOfChanged => "C9; C10",
}
