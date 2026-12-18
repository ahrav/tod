//! Each `Mutant` changes one adapter step to violate its associated `Rule`.

/// A sentence of the port's documents: the rustdoc of `RecordStore` and of its types in
/// `crates/tod-core/src/ports/record_store.rs`, and the port's entries under `docs/decisions/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rule {
    Visible,
    NowOneHandle,
    NowAfterCommit,
    Durable,
    Atomic,
    Applied,
    Get,
    Whole,
    Scan,
    Delivery,
    Summary,
    Paged,
    Entries,
    Due,
    Invalid,
    Schema,
    BodyBound,
    JudgeOrder,
    Expect,
    Fence,
    Versions,
    VersionBound,
    Unchanged,
    Stopped,
    /// A point the documents leave open: the variant takes the side the adapter did not take.
    Unstated,
}

impl Rule {
    pub const ALL: [Self; 25] = [
        Self::Visible,
        Self::NowOneHandle,
        Self::NowAfterCommit,
        Self::Durable,
        Self::Atomic,
        Self::Applied,
        Self::Get,
        Self::Whole,
        Self::Scan,
        Self::Delivery,
        Self::Summary,
        Self::Paged,
        Self::Entries,
        Self::Due,
        Self::Invalid,
        Self::Schema,
        Self::BodyBound,
        Self::JudgeOrder,
        Self::Expect,
        Self::Fence,
        Self::Versions,
        Self::VersionBound,
        Self::Unchanged,
        Self::Stopped,
        Self::Unstated,
    ];

    /// The rule in the words of the document that states it.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Visible => {
                "A commit that returns `Ok(())` on one handle is visible to every later read and commit on every handle of the same store"
            }
            Self::NowOneHandle => "Readings of `now` on one handle form a nondecreasing sequence",
            Self::NowAfterCommit => {
                "Once a commit applies, every `now` call that starts later, on any handle, returns at least every reading the committing handle took before the commit"
            }
            Self::Durable => {
                "A store that outlives its process makes a commit visible [...] and returns `Ok(())` for it, only once the whole commit survives a restart of that store"
            }
            Self::Atomic => {
                "`commit` judges the transaction and applies its puts in one atomic step against every other commit; one scan reads one committed state"
            }
            Self::Applied => {
                "`commit` judges the transaction and applies its puts in one atomic step"
            }
            Self::Get => {
                "`get` returns the versioned record at `key`, or `None` if `key` is absent"
            }
            Self::Whole => "an adapter keeps a record's bytes whole",
            Self::Scan => {
                "The records of `kind` with their store versions, in key order, read from one committed state"
            }
            Self::Delivery => {
                "`event_by_delivery` returns the least-key event whose `delivery_id` matches both the source and the key of `delivery`, regardless of event status"
            }
            Self::Summary => {
                "The count of `Pending` events whose delivery id names `source`, and the least `created_at` among them"
            }
            Self::Paged => {
                "at most `limit` matching records in key order, starting strictly after the supplied key; a page shorter than its limit is the last one"
            }
            Self::Entries => {
                "[`index_entries`] decides which records each indexed read matches: exactly the records of its kind whose entries hold the wanted entry"
            }
            Self::Due => {
                "The records [...] whose time under `index` is at or before `through` and whose pair of that time and their key is greater than `after`, in that order; the store reads no clock for the answer"
            }
            Self::Invalid => {
                "A valid transaction holds at most [`TRANSACTION_BOUND`] guards and puts, puts each key at most once, and keeps check keys disjoint from put keys"
            }
            Self::Schema => {
                "[`CommitError::Invalid`] [...] when a put's record holds a `schema_version` that differs from its [`RecordKind::level`]"
            }
            Self::BodyBound => {
                "[`CommitError::Invalid`] [...] when a put's record holds [...] a stored body longer than [`MAX_BODY_LEN`]"
            }
            Self::JudgeOrder => {
                "[`CommitError::Invalid`] [...], then judges the guards in list order, then each put's expectation in list order, against the state before the commit, and returns the first failure"
            }
            Self::Expect => {
                "`Expect::Absent` holds for an empty key and `Expect::Version(n)` for a key at version `n`"
            }
            Self::Fence => {
                "a `Fence` holds when the task exists and its `fencing_token` equals the token"
            }
            Self::Versions => "A key's first put sets its version to 1, and each later put adds 1",
            Self::VersionBound => {
                "An adapter must report its exact maximum version; a put under `Version(u64::MAX)` conflicts even when its key holds that version"
            }
            Self::Unchanged => "`Conflict`, `Fenced` and `Invalid` leave every record unchanged",
            Self::Stopped => {
                "A stopped handle reads the store's records and refuses every commit with `Unavailable`, applying nothing"
            }
            Self::Unstated => "a point the documents leave open",
        }
    }
}

macro_rules! mutants {
    ($($name:ident, $rule:ident, $what:literal;)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Mutant { $($name),+ }

        impl Mutant {
            pub const ALL: &[Self] = &[$(Self::$name),+];

            #[must_use]
            pub const fn name(self) -> &'static str {
                match self { $(Self::$name => stringify!($name)),+ }
            }

            #[must_use]
            pub const fn rule(self) -> Rule {
                match self { $(Self::$name => Rule::$rule),+ }
            }

            /// What the variant does in place of the adapter's step.
            #[must_use]
            pub const fn what(self) -> &'static str {
                match self { $(Self::$name => $what),+ }
            }
        }
    };
}

mutants! {
    HandleReadsAtItsMaking, Visible, "a handle made by `handle` reads the state of its making and of its own commits";
    GetCachesMiss, Visible, "`get` answers none for a key that an earlier `get` of the handle missed";
    IndexedReadsRefreshAtScan, Visible, "a handle's indexed reads answer from the state of its last scan or commit";
    SecondOpenReplaysOnce, Visible, "a store value replays the file at its open and at its own commits, and its reads replay nothing";
    NowStepsBackEveryFifth, NowOneHandle, "every fifth reading of a store value is one millisecond below the reading before it";
    OtherHandleNowLags, NowOneHandle, "a handle made by `handle` reads one millisecond below the value's last reading";
    NowIsHostClock, NowAfterCommit, "`now` returns the host clock's reading and keeps no mark";
    MarkNotInFrame, NowAfterCommit, "a frame holds a clock mark of 0";
    StoppedNowLags, NowAfterCommit, "a stopped handle reads one millisecond below the value's last reading";
    CommitWritesNoFrame, Durable, "a commit applies in memory and writes no frame";
    FrameHoldsFirstPutOnly, Durable, "a commit's frame holds its first put alone";
    FrameVersionsAllOne, Durable, "a commit's frame holds version 1 for every row";
    CommitJudgesOutsideTheLock, Atomic, "a commit judges under the shared lock, releases it, and applies under the exclusive lock with no second judgment";
    ScanReadsTwoStates, Atomic, "a scan reads the first half of its rows, releases the locks, and reads the second half";
    GetVersionLow32, Get, "`get` returns the low 32 bits of the version";
    GetFindsRowOfSameBytes, Get, "`get` of an absent key returns a row of another kind whose key holds the same bytes";
    TaskGrantsReset, Whole, "a put stores a task with `grants_since_step` of 0";
    TaskWokenCleared, Whole, "a put stores a task with `woken` false";
    CreatedAtClampedToI64, Whole, "a put stores a `created_at` above `i64::MAX` as `i64::MAX`";
    EventSubjectsDeduped, Whole, "a put stores an event's subjects once each";
    SubjectAliasesSorted, Whole, "a put stores a subject's aliases in sorted order";
    NoteSourcesSorted, Whole, "a put stores a note's sources in key order";
    SpendHoldsSorted, Whole, "a put stores a spend's holds in the order of their correlation ids";
    LinkEvidenceDeduped, Whole, "a put stores a link's evidence once each";
    TraceInputsSorted, Whole, "a put stores a trace entry's inputs in key order";
    UpdateKeepsCreatedAt, Whole, "a put under `Version` keeps the `created_at` of the row it replaces";
    UpdateKeepsScopeAndCompartment, Whole, "a put under `Version` keeps the `scope` and `compartment` of the row it replaces";
    UpdateKeepsScopeGoalVersion, Whole, "a put of a scope under `Version` keeps the row's `goal_version`";
    UpdateKeepsScopeAuthority, Whole, "a put of a scope under `Version` keeps the row's `authority`";
    UpdateKeepsScopeBudget, Whole, "a put of a scope under `Version` keeps the row's `budget`";
    UpdateKeepsEventTask, Whole, "a put of an event under `Version` keeps the row's `task`";
    UpdateKeepsEventSubjects, Whole, "a put of an event under `Version` keeps the row's `subjects`";
    UpdateKeepsEventPayloadHash, Whole, "a put of an event under `Version` keeps the row's `payload_hash`";
    UpdateKeepsTaskGrants, Whole, "a put of a task under `Version` keeps the row's `grants_since_step`";
    UpdateKeepsTaskLease, Whole, "a put of a task under `Version` keeps the row's lease holder and expiry";
    UpdateKeepsTaskServes, Whole, "a put of a task under `Version` keeps the row's `serves`";
    UpdateKeepsWaitDeadline, Whole, "a put of a wait under `Version` keeps the row's `deadline`";
    UpdateKeepsOperationReceipt, Whole, "a put of an operation under `Version` keeps the row's `receipt`";
    UpdateKeepsOperationPayloadHash, Whole, "a put of an operation under `Version` keeps the row's `payload_hash`";
    UpdateKeepsTraceEndedAt, Whole, "a put of a trace entry under `Version` keeps the row's `ended_at`";
    UpdateKeepsTraceOutcome, Whole, "a put of a trace entry under `Version` keeps the row's `outcome`";
    UpdateKeepsSubjectAliases, Whole, "a put of a subject under `Version` keeps the row's `aliases`";
    UpdateKeepsSubjectKind, Whole, "a put of a subject under `Version` keeps the row's `kind`";
    UpdateKeepsLinkEvidence, Whole, "a put of a link under `Version` keeps the row's `evidence`";
    UpdateKeepsLinkCheckedCommit, Whole, "a put of a link under `Version` keeps the row's `checked_commit`";
    UpdateKeepsClaimEvidence, Whole, "a put of a claim under `Version` keeps the row's `evidence`";
    UpdateKeepsClaimStatement, Whole, "a put of a claim under `Version` keeps the row's `statement`";
    UpdateKeepsCursorPosition, Whole, "a put of a source cursor under `Version` keeps the row's `position`";
    UpdateKeepsCursorStaleAfter, Whole, "a put of a source cursor under `Version` keeps the row's `stale_after_ms`";
    UpdateKeepsNoteBody, Whole, "a put of a note under `Version` keeps the row's `body`";
    UpdateKeepsNoteSubjects, Whole, "a put of a note under `Version` keeps the row's `subjects`";
    UpdateKeepsSpendSettled, Whole, "a put of a spend under `Version` keeps the row's `settled`";
    UpdateKeepsSpendHolds, Whole, "a put of a spend under `Version` keeps the row's `holds`";
    UpdateKeepsConnectionCredentials, Whole, "a put of a connection under `Version` keeps the row's `credentials`";
    UpdateKeepsConnectionDefinition, Whole, "a put of a connection under `Version` keeps the row's `definition`";
    ScanReversed, Scan, "a scan returns its rows in descending key order";
    ScanTextsCaseFolded, Scan, "a scan of source cursors or connections orders keys by their lower-case text";
    ScanCapsAt1000, Scan, "a scan returns its first 1,000 rows";
    ScanVersionsAllOne, Scan, "a scan returns every row at version 1";
    ScanDropsLastRow, Scan, "a scan leaves out the row of the greatest key";
    ScanLeaksNextKind, Scan, "a scan also returns the first row of the next kind";
    UpdateKeepsScopeParent, Whole, "a put of a scope under `Version` keeps the row's `parent`";
    UpdateKeepsScopeName, Whole, "a put of a scope under `Version` keeps the row's `name`";
    UpdateKeepsScopeAliases, Whole, "a put of a scope under `Version` keeps the row's `aliases`";
    UpdateKeepsScopePurpose, Whole, "a put of a scope under `Version` keeps the row's `purpose`";
    UpdateKeepsScopeState, Whole, "a put of a scope under `Version` keeps the row's `state`";
    UpdateKeepsScopePausedAt, Whole, "a put of a scope under `Version` keeps the row's `paused_at`";
    UpdateKeepsEventDeliveryId, Whole, "a put of an event under `Version` keeps the row's `delivery_id`";
    UpdateKeepsEventKind, Whole, "a put of an event under `Version` keeps the row's `kind`";
    UpdateKeepsEventStatus, Whole, "a put of an event under `Version` keeps the row's `status`";
    UpdateKeepsEventCorrelationId, Whole, "a put of an event under `Version` keeps the row's `correlation_id`";
    UpdateKeepsEventDeliveredBy, Whole, "a put of an event under `Version` keeps the row's `delivered_by`";
    UpdateKeepsTaskParent, Whole, "a put of a task under `Version` keeps the row's `parent_task`";
    UpdateKeepsTaskToken, Whole, "a put of a task under `Version` keeps the row's `fencing_token`";
    UpdateKeepsTaskState, Whole, "a put of a task under `Version` keeps the row's `state`";
    UpdateKeepsTaskExposed, Whole, "a put of a task under `Version` keeps the row's `exposed`";
    UpdateKeepsTaskReadPrivate, Whole, "a put of a task under `Version` keeps the row's `read_private`";
    UpdateKeepsTaskWoken, Whole, "a put of a task under `Version` keeps the row's `woken`";
    UpdateKeepsWaitTask, Whole, "a put of a wait under `Version` keeps the row's `task`";
    UpdateKeepsWaitState, Whole, "a put of a wait under `Version` keeps the row's `state`";
    UpdateKeepsOperationTask, Whole, "a put of an operation under `Version` keeps the row's `task`";
    UpdateKeepsOperationState, Whole, "a put of an operation under `Version` keeps the row's `state`";
    UpdateKeepsOperationDestination, Whole, "a put of an operation under `Version` keeps the row's `destination`";
    UpdateKeepsTraceTask, Whole, "a put of a trace entry under `Version` keeps the row's `task`";
    UpdateKeepsTraceRun, Whole, "a put of a trace entry under `Version` keeps the row's `run`";
    UpdateKeepsTraceKind, Whole, "a put of a trace entry under `Version` keeps the row's `kind`";
    UpdateKeepsTraceModelVersion, Whole, "a put of a trace entry under `Version` keeps the row's `model_version`";
    UpdateKeepsTraceInstructionVersion, Whole, "a put of a trace entry under `Version` keeps the row's `instruction_version`";
    UpdateKeepsTracePayloadRef, Whole, "a put of a trace entry under `Version` keeps the row's `payload_ref`";
    UpdateKeepsTraceCost, Whole, "a put of a trace entry under `Version` keeps the row's `cost`";
    UpdateKeepsTraceTrace, Whole, "a put of a trace entry under `Version` keeps the row's `trace`";
    UpdateKeepsTraceCause, Whole, "a put of a trace entry under `Version` keeps the row's `cause`";
    UpdateKeepsTraceInputs, Whole, "a put of a trace entry under `Version` keeps the row's `inputs`";
    UpdateKeepsTraceStartedAt, Whole, "a put of a trace entry under `Version` keeps the row's `started_at`";
    UpdateKeepsTraceComponent, Whole, "a put of a trace entry under `Version` keeps the row's `component`";
    UpdateKeepsLinkFrom, Whole, "a put of a link under `Version` keeps the row's `from`";
    UpdateKeepsLinkTo, Whole, "a put of a link under `Version` keeps the row's `to`";
    UpdateKeepsLinkKind, Whole, "a put of a link under `Version` keeps the row's `kind`";
    UpdateKeepsLinkOrigin, Whole, "a put of a link under `Version` keeps the row's `origin`";
    UpdateKeepsClaimSubject, Whole, "a put of a claim under `Version` keeps the row's `subject`";
    UpdateKeepsClaimOriginRun, Whole, "a put of a claim under `Version` keeps the row's `origin_run`";
    UpdateKeepsClaimUntrustedOrigin, Whole, "a put of a claim under `Version` keeps the row's `untrusted_origin`";
    UpdateKeepsClaimState, Whole, "a put of a claim under `Version` keeps the row's `state`";
    UpdateKeepsCursorCheckedAt, Whole, "a put of a source cursor under `Version` keeps the row's `checked_at`";
    UpdateKeepsCursorLastFailure, Whole, "a put of a source cursor under `Version` keeps the row's `last_failure`";
    UpdateKeepsCursorPendingAfter, Whole, "a put of a source cursor under `Version` keeps the row's `pending_after_ms`";
    UpdateKeepsCursorPendingAlertAt, Whole, "a put of a source cursor under `Version` keeps the row's `pending_alert_at`";
    UpdateKeepsNoteSources, Whole, "a put of a note under `Version` keeps the row's `sources`";
    UpdateKeepsConnectionConnector, Whole, "a put of a connection under `Version` keeps the row's `connector`";
    UpdateKeepsConnectionConnectorVersion, Whole, "a put of a connection under `Version` keeps the row's `connector_version`";
    UpdateKeepsConnectionManifest, Whole, "a put of a connection under `Version` keeps the row's `manifest`";
    UpdateKeepsConnectionState, Whole, "a put of a connection under `Version` keeps the row's `state`";
    DeliveryMatchesJoinedText, Delivery, "the delivery read matches an event whose source and key join to the same text";
    DeliveryGreatestKey, Delivery, "the delivery read returns the greatest key of its matches";
    DeliveryPendingOnly, Delivery, "the delivery read matches pending events alone";
    DeliveryIgnoresCase, Delivery, "the delivery read matches source and key without regard to ASCII case";
    SummaryCountsHandled, Summary, "the summary counts every event of the source";
    SummaryOldestOfLeastKey, Summary, "the summary's time is the `created_at` of the source's least pending key";
    SummarySourcePrefix, Summary, "the summary counts the pending events whose source starts with the name";
    SummaryCapsAt1000, Summary, "the summary reads the source's first 1,000 pending events";
    SummarySignedMin, Summary, "the summary takes the least `created_at` as a signed number";
    SummaryCountsDeliveryIds, Summary, "the summary counts the source's distinct pending delivery ids";
    PageIncludesCursor, Paged, "a page starts at the supplied key";
    PageIgnoresCursor, Paged, "a page starts at the least match whatever key is supplied";
    PageOneShort, Paged, "a page of a limit above 1 holds one record fewer than its limit";
    PageSkipsNext, Paged, "a page behind a supplied key leaves out its first record";
    CursorComparedByBytes, Paged, "a page's cursor is compared by the key's bytes alone";
    LaterKindCursorStartsOver, Paged, "a cursor of a later kind starts at the first match";
    IndexKeepsOldEntries, Entries, "a put adds its record's entries and removes none of the row it replaces";
    IndexSetAtFirstPut, Entries, "a key's entries are those of its first put";
    RefusedCommitIndexesItsPuts, Entries, "a refused commit adds the entries of its puts' records";
    OpenWaitsHoldSettled, Entries, "the open waits of a task hold its waits of every state";
    CorrelationHoldsHandled, Entries, "the pending events of a correlation id hold its handled events";
    TimeEntryReadsThrough, Entries, "`records_with` over a time entry returns the records at or before that time";
    ResultOfHoldsClaimed, Entries, "a claimed claim holds the result entry of its subject";
    OwnerLinkHoldsAgents, Entries, "an agent's link holds the owner entry of its `to` subject";
    ClaimableIgnoresExpiry, Entries, "a task's claimable time is its `created_at` whatever its expiry";
    ClaimableAtLargestExpiry, Entries, "a task whose expiry is the largest time is claimable from the largest time";
    SourceEntryDropsFailedCursors, Entries, "a source cursor with a stored failure holds no `Source` entry";
    DueReadsTheClock, Due, "a due read returns no record past the store's last clock reading";
    DueThroughExclusive, Due, "a due read returns the records before `through`";
    DueCursorByKey, Due, "a due read's cursor bounds by the key alone";
    DueInKeyOrder, Due, "a due read returns its page in key order";
    DueCursorInclusive, Due, "a due read starts at the supplied pair";
    DueOtherKindSkipsTime, Due, "a due cursor of another kind starts at the first row of the next time";
    BoundIs65, Invalid, "a transaction of 65 guards and puts is valid";
    BoundCountsPutsOnly, Invalid, "the bound counts a transaction's puts alone";
    DuplicatePutLastWins, Invalid, "of two puts on one key the last is stored";
    CheckOnPutKeyJudged, Invalid, "a check on a key the transaction puts is judged against the stored row";
    InvalidAfterGuards, Invalid, "validity is judged behind the guards";
    NormalizesSchema, Schema, "a put's `schema_version` is set to its kind's level before it is judged";
    SchemaComparedLow32, Schema, "a put's `schema_version` is compared in its low 32 bits";
    SchemaCheckedOnInsertOnly, Schema, "a put under `Version` is stored at its kind's level whatever version it carries";
    SchemaCheckedOnFirstPutOnly, Schema, "the first put's `schema_version` alone is judged";
    SchemaBelowLevelAccepted, Schema, "a put below its kind's level is stored at the level";
    OversizedIsConflict, BodyBound, "a body past the bound is a conflict on its key";
    OversizedPutSkipped, BodyBound, "a put whose body lies past the bound is left out and the others land";
    BodyBoundOneLess, BodyBound, "a body of exactly the bound is invalid";
    PutsJudgedBeforeGuards, JudgeOrder, "the puts' expectations are judged ahead of the guards";
    GuardsJudgedInKeyOrder, JudgeOrder, "the guards are judged in key order";
    PutsJudgedInKeyOrder, JudgeOrder, "the puts' expectations are judged in key order";
    ChecksJudgedBeforeFences, JudgeOrder, "every check is judged ahead of every fence";
    LastFailureReturned, JudgeOrder, "the last failure in list order is the result";
    RepeatedGuardJudgedOnce, JudgeOrder, "of several guards on one key or task the first alone is judged";
    FenceSeesPutToken, JudgeOrder, "a fence is judged against the token of the task the same commit puts";
    VersionComparedLow32, Expect, "an expected version is compared in its low 32 bits";
    VersionZeroIsAbsent, Expect, "`Version(0)` holds on an absent key";
    StaleVersionLands, Expect, "`Version(n)` holds on a key at version `n` or above";
    GuardOnlyAlwaysCommits, Expect, "a transaction with no put commits whatever its guards";
    AbsentHoldsOnEqualRecord, Expect, "a put under `Absent` lands on a key that holds an equal record";
    FencePassesAbsentTask, Fence, "a fence on an absent task passes";
    FencePassesHigherToken, Fence, "a fence passes a token at or above the stored one";
    FenceComparesLow32, Fence, "a fence compares tokens in their low 32 bits";
    FenceRefusesLapsedLease, Fence, "a fence refuses a task whose lease expiry is at or before the store's last reading";
    FenceRefusesSettledTask, Fence, "a fence refuses a task that is done or cancelled";
    EqualPutKeepsVersion, Versions, "a put of the record the key holds keeps the row's version";
    AbsentStoresZero, Versions, "a put under `Absent` stores version 0";
    MaxVersionUnderstated, VersionBound, "`max_version` states one less than the layout stores";
    MaxVersionZero, VersionBound, "`max_version` states 0";
    LastVersionWraps, VersionBound, "a put under `Version(u64::MAX)` on a key at that version stores version 0";
    FailedPutKeepsEarlierPuts, Unchanged, "a conflict on a put leaves the puts listed before it stored";
    FencedAppliesPuts, Unchanged, "a fenced commit stores its puts and answers `Fenced`";
    InvalidAppliesFirstPut, Unchanged, "an invalid transaction stores its first put";
    ConflictOnCheckAppliesPuts, Unchanged, "a failing check leaves the transaction's puts stored and answers `Conflict`";
    ConflictOnPutAppliesTheOthers, Unchanged, "a failing put leaves the transaction's other puts stored and answers `Conflict`";
    OverBoundAppliesPuts, Unchanged, "a transaction over the bound stores its puts and answers `Invalid`";
    InvalidPutAppliesTheOthers, Unchanged, "a put that `encode` refuses leaves the transaction's other puts stored and answers `Invalid`";
    RefusalAppliesAtNextCommit, Unchanged, "the puts of a refused commit are stored behind the store value's next commit that lands";
    TenthCommitAppliesNothing, Applied, "every tenth commit of a store value that lands with puts answers `Ok` and stores nothing";
    FencedCommitAppliesNothing, Applied, "a commit whose fences pass answers `Ok` and stores nothing";
    CheckedCommitAppliesNothing, Applied, "a commit whose checks pass answers `Ok` and stores nothing";
    OtherHandleCommitAppliesNothing, Applied, "a commit through a handle made by `handle` answers `Ok` and stores nothing";
    AppliesFirstPutOnly, Applied, "a commit stores its first put alone";
    DropsLastPut, Applied, "a commit of several puts stores all but the last";
    AppliesFirst32Puts, Applied, "a commit stores its first 32 puts";
    DropsInsertsBesideUpdates, Applied, "a commit that holds a put under `Version` stores none of its puts under `Absent`";
    DropsPutsOfOtherKinds, Applied, "a commit stores the puts of its first put's kind alone";
    StoppedJudgesFirst, Stopped, "a stopped handle answers a judged failure ahead of `Unavailable`";
    StoppedAppliesThenRefuses, Stopped, "a stopped handle applies the commit and answers `Unavailable`";
    StoppedReadsAtItsMaking, Stopped, "a stopped handle reads the state of its making";
    StoppedGuardOnlyLands, Stopped, "a stopped handle answers `Ok` for a transaction with no put whose guards pass";
    StoppedRefusalAppliesAtNextCommit, Stopped, "the puts a stopped handle refused are stored behind the store value's next commit that lands";
    GuardOnlyCommitWritesNoMark, Unstated, "a commit with no put writes no frame, so another value's `now` learns nothing from it";
    FailedReadIsOutcomeUnknown, Unstated, "a failed read carries `OutcomeUnknown`";
}
