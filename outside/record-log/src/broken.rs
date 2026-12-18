//! The steps each `Mutant` runs in place of the adapter's. `store.rs` calls these where `LogStore` holds a
//! mutant, and each function answers as the adapter does for a mutant it does not name.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, Guard, IndexEntry, PageLimit, PendingSummary, Record,
    RecordKind, Transaction, Versioned, index_entries,
};
use tod_core::records::{
    ClaimState, CompartmentId, DeliveryId, Event, EventStatus, FormError, Key, Origin,
    SchemaVersion, ScopeId, SourceId, TaskState, Timestamp, encode,
};

use crate::mutant::Mutant;
use crate::state::State;

/// What one handle keeps for itself under a mutant: a state it reads in place of the value's, and the keys its
/// `get` missed.
#[derive(Default)]
pub(crate) struct Own {
    pub frozen: Mutex<Option<Arc<State>>>,
    pub misses: Mutex<BTreeSet<Key>>,
}

macro_rules! each_kind {
    ($record:expr, $row:ident => $body:expr) => {
        match $record {
            Record::Scope($row) => $body,
            Record::Event($row) => $body,
            Record::Task($row) => $body,
            Record::Wait($row) => $body,
            Record::Operation($row) => $body,
            Record::TraceEntry($row) => $body,
            Record::Subject($row) => $body,
            Record::Link($row) => $body,
            Record::Claim($row) => $body,
            Record::SourceCursor($row) => $body,
            Record::Note($row) => $body,
            Record::Spend($row) => $body,
            Record::Connection($row) => $body,
        }
    };
}

fn created_at_mut(record: &mut Record) -> &mut Timestamp {
    each_kind!(record, row => &mut row.created_at)
}

pub(crate) fn schema_mut(record: &mut Record) -> &mut SchemaVersion {
    each_kind!(record, row => &mut row.schema_version)
}

fn home_mut(record: &mut Record) -> (&mut ScopeId, &mut CompartmentId) {
    each_kind!(record, row => (&mut row.scope, &mut row.compartment))
}

fn to_level(record: &mut Record) {
    *schema_mut(record) = record.kind().level();
}

const LOW_32: u64 = 0xffff_ffff;
const LAST: Timestamp = Timestamp::from_millis(u64::MAX);

/// The entries a put files its record under.
pub(crate) fn entries(mutant: Option<Mutant>, record: &Record) -> Vec<IndexEntry> {
    let mut entries = index_entries(record);
    let claimable = |task: &tod_core::records::Task| {
        matches!(task.state, TaskState::Pending | TaskState::Running)
    };
    match (mutant, record) {
        (Some(Mutant::ResultOfHoldsClaimed), Record::Claim(claim))
            if claim.state == ClaimState::Claimed =>
        {
            entries.push(IndexEntry::ResultOf(claim.subject));
        }
        (Some(Mutant::OwnerLinkHoldsAgents), Record::Link(link))
            if link.origin == Origin::Agent =>
        {
            entries.push(IndexEntry::OwnerLinkTo(link.to));
        }
        (Some(Mutant::ClaimableIgnoresExpiry), Record::Task(task)) if claimable(task) => {
            entries.retain(|entry| !matches!(entry, IndexEntry::ClaimableFrom(_)));
            entries.push(IndexEntry::ClaimableFrom(task.created_at));
        }
        (Some(Mutant::ClaimableAtLargestExpiry), Record::Task(task))
            if claimable(task) && task.lease_expires_at == Some(LAST) =>
        {
            entries.push(IndexEntry::ClaimableFrom(LAST));
        }
        (Some(Mutant::SourceEntryDropsFailedCursors), Record::SourceCursor(cursor))
            if cursor.last_failure.is_some() =>
        {
            entries.clear();
        }
        _ => {}
    }
    entries
}

fn once_each<T: PartialEq>(list: &mut Vec<T>) {
    let mut kept = Vec::with_capacity(list.len());
    for item in list.drain(..) {
        if !kept.contains(&item) {
            kept.push(item);
        }
    }
    *list = kept;
}

macro_rules! keep_fields {
    ($mutant:expr, $old:expr, $new:expr; $($name:ident => $kind:ident: $($field:ident),+;)+) => {
        match ($mutant, $old, $new) {
            $((Mutant::$name, Record::$kind(old), Record::$kind(new)) => {
                $(new.$field = old.$field.clone();)+
            })+
            _ => {}
        }
    };
}

/// The record a put stores in place of `record`, where `old` is the row's record before the put.
fn lossy(mutant: Mutant, old: Option<&Record>, mut record: Record) -> Record {
    match (mutant, &mut record) {
        (Mutant::TaskGrantsReset, Record::Task(task)) => task.grants_since_step = 0,
        (Mutant::TaskWokenCleared, Record::Task(task)) => task.woken = false,
        (Mutant::CreatedAtClampedToI64, record) => {
            let at = created_at_mut(record);
            *at = Timestamp::from_millis(at.as_millis().min(i64::MAX as u64));
        }
        (Mutant::EventSubjectsDeduped, Record::Event(event)) => once_each(&mut event.subjects),
        (Mutant::SubjectAliasesSorted, Record::Subject(subject)) => subject.aliases.sort(),
        (Mutant::NoteSourcesSorted, Record::Note(note)) => note.sources.sort(),
        (Mutant::SpendHoldsSorted, Record::Spend(spend)) => {
            spend.holds.sort_by_key(|hold| hold.correlation);
        }
        (Mutant::LinkEvidenceDeduped, Record::Link(link)) => once_each(&mut link.evidence),
        (Mutant::TraceInputsSorted, Record::TraceEntry(entry)) => entry.inputs.sort(),
        _ => {}
    }
    let Some(old) = old else {
        return record;
    };
    let mut before = old.clone();
    match mutant {
        Mutant::UpdateKeepsCreatedAt => *created_at_mut(&mut record) = *created_at_mut(&mut before),
        Mutant::UpdateKeepsScopeAndCompartment => {
            let (scope, compartment) = home_mut(&mut before);
            let (scope, compartment) = (*scope, *compartment);
            let home = home_mut(&mut record);
            (*home.0, *home.1) = (scope, compartment);
        }
        _ => {}
    }
    keep_fields! { mutant, old, &mut record;
        UpdateKeepsScopeGoalVersion => Scope: goal_version;
        UpdateKeepsScopeAuthority => Scope: authority;
        UpdateKeepsScopeBudget => Scope: budget;
        UpdateKeepsEventTask => Event: task;
        UpdateKeepsEventSubjects => Event: subjects;
        UpdateKeepsEventPayloadHash => Event: payload_hash;
        UpdateKeepsTaskGrants => Task: grants_since_step;
        UpdateKeepsTaskLease => Task: lease_holder, lease_expires_at;
        UpdateKeepsTaskServes => Task: serves;
        UpdateKeepsWaitDeadline => Wait: deadline;
        UpdateKeepsOperationReceipt => Operation: receipt;
        UpdateKeepsOperationPayloadHash => Operation: payload_hash;
        UpdateKeepsTraceEndedAt => TraceEntry: ended_at;
        UpdateKeepsTraceOutcome => TraceEntry: outcome;
        UpdateKeepsSubjectAliases => Subject: aliases;
        UpdateKeepsSubjectKind => Subject: kind;
        UpdateKeepsLinkEvidence => Link: evidence;
        UpdateKeepsLinkCheckedCommit => Link: checked_commit;
        UpdateKeepsClaimEvidence => Claim: evidence;
        UpdateKeepsClaimStatement => Claim: statement;
        UpdateKeepsCursorPosition => SourceCursor: position;
        UpdateKeepsCursorStaleAfter => SourceCursor: stale_after_ms;
        UpdateKeepsNoteBody => Note: body;
        UpdateKeepsNoteSubjects => Note: subjects;
        UpdateKeepsSpendSettled => Spend: settled;
        UpdateKeepsSpendHolds => Spend: holds;
        UpdateKeepsConnectionCredentials => Connection: credentials;
        UpdateKeepsConnectionDefinition => Connection: definition;
        UpdateKeepsScopeParent => Scope: parent;
        UpdateKeepsScopeName => Scope: name;
        UpdateKeepsScopeAliases => Scope: aliases;
        UpdateKeepsScopePurpose => Scope: purpose;
        UpdateKeepsScopeState => Scope: state;
        UpdateKeepsScopePausedAt => Scope: paused_at;
        UpdateKeepsEventDeliveryId => Event: delivery_id;
        UpdateKeepsEventKind => Event: kind;
        UpdateKeepsEventStatus => Event: status;
        UpdateKeepsEventCorrelationId => Event: correlation_id;
        UpdateKeepsEventDeliveredBy => Event: delivered_by;
        UpdateKeepsTaskParent => Task: parent_task;
        UpdateKeepsTaskToken => Task: fencing_token;
        UpdateKeepsTaskState => Task: state;
        UpdateKeepsTaskExposed => Task: exposed;
        UpdateKeepsTaskReadPrivate => Task: read_private;
        UpdateKeepsTaskWoken => Task: woken;
        UpdateKeepsWaitTask => Wait: task;
        UpdateKeepsWaitState => Wait: state;
        UpdateKeepsOperationTask => Operation: task;
        UpdateKeepsOperationState => Operation: state;
        UpdateKeepsOperationDestination => Operation: destination;
        UpdateKeepsTraceTask => TraceEntry: task;
        UpdateKeepsTraceRun => TraceEntry: run;
        UpdateKeepsTraceKind => TraceEntry: kind;
        UpdateKeepsTraceModelVersion => TraceEntry: model_version;
        UpdateKeepsTraceInstructionVersion => TraceEntry: instruction_version;
        UpdateKeepsTracePayloadRef => TraceEntry: payload_ref;
        UpdateKeepsTraceCost => TraceEntry: cost;
        UpdateKeepsTraceTrace => TraceEntry: trace;
        UpdateKeepsTraceCause => TraceEntry: cause;
        UpdateKeepsTraceInputs => TraceEntry: inputs;
        UpdateKeepsTraceStartedAt => TraceEntry: started_at;
        UpdateKeepsTraceComponent => TraceEntry: component;
        UpdateKeepsLinkFrom => Link: from;
        UpdateKeepsLinkTo => Link: to;
        UpdateKeepsLinkKind => Link: kind;
        UpdateKeepsLinkOrigin => Link: origin;
        UpdateKeepsClaimSubject => Claim: subject;
        UpdateKeepsClaimOriginRun => Claim: origin_run;
        UpdateKeepsClaimUntrustedOrigin => Claim: untrusted_origin;
        UpdateKeepsClaimState => Claim: state;
        UpdateKeepsCursorCheckedAt => SourceCursor: checked_at;
        UpdateKeepsCursorLastFailure => SourceCursor: last_failure;
        UpdateKeepsCursorPendingAfter => SourceCursor: pending_after_ms;
        UpdateKeepsCursorPendingAlertAt => SourceCursor: pending_alert_at;
        UpdateKeepsNoteSources => Note: sources;
        UpdateKeepsConnectionConnector => Connection: connector;
        UpdateKeepsConnectionConnectorVersion => Connection: connector_version;
        UpdateKeepsConnectionManifest => Connection: manifest;
        UpdateKeepsConnectionState => Connection: state;
    }
    record
}

/// A guard's place in the order of `GuardsJudgedInKeyOrder` and its identity for `RepeatedGuardJudgedOnce`.
fn guard_key(guard: &Guard) -> (bool, Key) {
    match guard {
        Guard::Check(key, _) => (false, key.clone()),
        Guard::Fence(task, _) => (true, Key::Task(*task)),
    }
}

/// The expectation a mutant judges in place of `expect` on a key at `version`.
fn expectation(mutant: Mutant, expect: Expect, version: Option<u64>) -> Expect {
    match (mutant, expect, version) {
        (Mutant::VersionZeroIsAbsent, Expect::Version(0), None) => Expect::Absent,
        (Mutant::StaleVersionLands, Expect::Version(wanted), Some(held))
            if (1..=held).contains(&wanted) =>
        {
            Expect::Version(held)
        }
        (Mutant::VersionComparedLow32, Expect::Version(wanted), Some(held))
            if wanted & LOW_32 == held & LOW_32 =>
        {
            Expect::Version(held)
        }
        _ => expect,
    }
}

/// The transaction the adapter judges in place of `transaction`.
pub(crate) fn rewrite(
    mutant: Mutant,
    state: &State,
    transaction: &Transaction,
) -> Result<Transaction, CommitError> {
    let mut guards: Vec<Guard> = transaction.guards().to_vec();
    let mut puts: Vec<(Record, Expect)> = transaction
        .puts()
        .iter()
        .map(|put| (put.record().clone(), put.expect()))
        .collect();
    let level = |record: &Record| record.kind().level().get();
    let schema = |record: &Record| schema_mut(&mut record.clone()).get();
    match mutant {
        Mutant::DuplicatePutLastWins => {
            let mut kept: Vec<(Record, Expect)> = Vec::new();
            for put in puts {
                match kept.iter().position(|held| held.0.key() == put.0.key()) {
                    Some(at) => kept[at] = put,
                    None => kept.push(put),
                }
            }
            puts = kept;
        }
        Mutant::CheckOnPutKeyJudged => {
            let put_keys: BTreeSet<Key> = puts.iter().map(|put| put.0.key()).collect();
            for guard in &guards {
                if let Guard::Check(key, expect) = guard
                    && put_keys.contains(key)
                    && !expect.holds(state.version(key))
                {
                    return Err(CommitError::Conflict(key.clone()));
                }
            }
            guards.retain(|guard| !matches!(guard, Guard::Check(key, _) if put_keys.contains(key)));
        }
        Mutant::NormalizesSchema => puts.iter_mut().for_each(|put| to_level(&mut put.0)),
        Mutant::SchemaComparedLow32 => {
            for put in &mut puts {
                if schema(&put.0) & LOW_32 == level(&put.0) {
                    to_level(&mut put.0);
                }
            }
        }
        Mutant::SchemaCheckedOnInsertOnly => {
            for put in &mut puts {
                if matches!(put.1, Expect::Version(_)) {
                    to_level(&mut put.0);
                }
            }
        }
        Mutant::SchemaCheckedOnFirstPutOnly => {
            puts.iter_mut().skip(1).for_each(|put| to_level(&mut put.0));
        }
        Mutant::SchemaBelowLevelAccepted => {
            for put in &mut puts {
                if schema(&put.0) < level(&put.0) {
                    to_level(&mut put.0);
                }
            }
        }
        Mutant::OversizedPutSkipped => {
            puts.retain(|put| encode(&put.0) != Err(FormError::TooLarge));
        }
        Mutant::GuardsJudgedInKeyOrder => guards.sort_by_key(guard_key),
        Mutant::PutsJudgedInKeyOrder => puts.sort_by_key(|put| put.0.key()),
        Mutant::ChecksJudgedBeforeFences => {
            guards.sort_by_key(|guard| matches!(guard, Guard::Fence(..)));
        }
        Mutant::RepeatedGuardJudgedOnce => {
            let mut seen = BTreeSet::new();
            guards.retain(|guard| seen.insert(guard_key(guard)));
        }
        Mutant::GuardOnlyAlwaysCommits if puts.is_empty() => guards.clear(),
        Mutant::AbsentHoldsOnEqualRecord => {
            for put in &mut puts {
                if let Some(row) = state.get(&put.0.key())
                    && put.1 == Expect::Absent
                    && row.record() == &put.0
                {
                    put.1 = Expect::Version(row.version());
                }
            }
        }
        _ => {}
    }
    let mut rebuilt = Transaction::new();
    for guard in guards {
        rebuilt = match guard {
            Guard::Check(key, expect) => {
                let expect = expectation(mutant, expect, state.version(&key));
                rebuilt.check(key, expect)
            }
            Guard::Fence(task, token) => rebuilt.fence(task, token),
        };
    }
    for (record, expect) in puts {
        let key = record.key();
        let expect = expectation(mutant, expect, state.version(&key));
        let old = state.get(&key).map(Versioned::record);
        rebuilt = rebuilt.put(lossy(mutant, old, record), expect);
    }
    Ok(rebuilt)
}

pub(crate) fn get(mutant: Mutant, own: &Own, state: &State, key: &Key) -> Option<Versioned> {
    let row = state.get(key).cloned();
    match mutant {
        Mutant::GetVersionLow32 => {
            row.map(|row| Versioned::new(row.record().clone(), row.version() & LOW_32))
        }
        Mutant::GetFindsRowOfSameBytes => row.or_else(|| {
            let bytes = key.to_bytes();
            let mut rows = RecordKind::ALL
                .into_iter()
                .flat_map(|kind| state.scan(kind));
            rows.find(|row| row.record().key().to_bytes() == bytes)
                .cloned()
        }),
        Mutant::GetCachesMiss => {
            let mut misses = own.misses.lock().expect("the handle's misses");
            if misses.contains(key) {
                return None;
            }
            if row.is_none() {
                misses.insert(key.clone());
            }
            row
        }
        _ => row,
    }
}

pub(crate) fn scan(mutant: Mutant, state: &State, kind: RecordKind) -> Vec<Versioned> {
    let mut rows: Vec<Versioned> = state.scan(kind).cloned().collect();
    let text =
        |row: &Versioned| String::from_utf8_lossy(&row.record().key().to_bytes()).to_lowercase();
    match mutant {
        Mutant::ScanReversed => rows.reverse(),
        Mutant::ScanTextsCaseFolded
            if matches!(kind, RecordKind::SourceCursor | RecordKind::Connection) =>
        {
            rows.sort_by_key(text);
        }
        Mutant::ScanCapsAt1000 => rows.truncate(1_000),
        Mutant::ScanVersionsAllOne => {
            rows = rows
                .into_iter()
                .map(|row| Versioned::new(row.into_record(), 1))
                .collect();
        }
        Mutant::ScanDropsLastRow => {
            rows.pop();
        }
        Mutant::ScanLeaksNextKind => {
            let next = RecordKind::ALL
                .into_iter()
                .find(|other| other.code() == kind.code() + 1);
            rows.extend(next.and_then(|next| state.scan(next).next()).cloned());
        }
        _ => {}
    }
    rows
}

fn events(state: &State) -> impl Iterator<Item = (&Versioned, &Event)> {
    state
        .scan(RecordKind::Event)
        .filter_map(|row| match row.record() {
            Record::Event(event) => Some((row, event)),
            _ => None,
        })
}

pub(crate) fn event_by_delivery(
    mutant: Mutant,
    state: &State,
    delivery: &DeliveryId,
) -> Option<Versioned> {
    let joined = |id: &DeliveryId| [id.source().as_str(), id.key().as_str()].concat();
    let folded = |id: &DeliveryId| {
        id.source()
            .as_str()
            .eq_ignore_ascii_case(delivery.source().as_str())
            && id
                .key()
                .as_str()
                .eq_ignore_ascii_case(delivery.key().as_str())
    };
    let found = match mutant {
        Mutant::DeliveryMatchesJoinedText => {
            events(state).find(|(_, event)| joined(&event.delivery_id) == joined(delivery))
        }
        Mutant::DeliveryGreatestKey => events(state)
            .filter(|(_, event)| event.delivery_id == *delivery)
            .last(),
        Mutant::DeliveryPendingOnly => events(state).find(|(_, event)| {
            event.delivery_id == *delivery && event.status == EventStatus::Pending
        }),
        Mutant::DeliveryIgnoresCase => events(state).find(|(_, event)| folded(&event.delivery_id)),
        _ => return state.event_by_delivery(delivery),
    };
    found.map(|(row, _)| row.clone())
}

pub(crate) fn summary(mutant: Mutant, state: &State, source: &SourceId) -> Option<PendingSummary> {
    let pending = |event: &&Event| event.status == EventStatus::Pending;
    let named = |event: &&Event| event.delivery_id.source() == source;
    let all = || events(state).map(|(_, event)| event);
    let chosen: Vec<&Event> = match mutant {
        Mutant::SummaryCountsHandled => all().filter(named).collect(),
        Mutant::SummarySourcePrefix => all()
            .filter(pending)
            .filter(|event| {
                let name = event.delivery_id.source().as_str();
                name.starts_with(source.as_str())
            })
            .collect(),
        Mutant::SummaryCapsAt1000 => all().filter(pending).filter(named).take(1_000).collect(),
        Mutant::SummaryOldestOfLeastKey
        | Mutant::SummarySignedMin
        | Mutant::SummaryCountsDeliveryIds => all().filter(pending).filter(named).collect(),
        _ => return state.pending_event_summary(source),
    };
    let count = if mutant == Mutant::SummaryCountsDeliveryIds {
        let ids: BTreeSet<&DeliveryId> = chosen.iter().map(|event| &event.delivery_id).collect();
        ids.len()
    } else {
        chosen.len()
    };
    let times = chosen.iter().map(|event| event.created_at);
    let oldest = match mutant {
        Mutant::SummaryOldestOfLeastKey => chosen.first().map(|event| event.created_at),
        Mutant::SummarySignedMin => times.min_by_key(|at| at.as_millis().cast_signed()),
        _ => times.min(),
    };
    PendingSummary::new(count, oldest)
}

/// The keys of the records a page of `records_with` draws from, in key order.
fn matches(mutant: Mutant, state: &State, entry: &IndexEntry) -> Vec<Key> {
    let keys = |entry: &IndexEntry| -> Vec<Key> {
        state
            .keys_of(entry)
            .map(|keys| keys.iter().cloned().collect())
            .unwrap_or_default()
    };
    match (mutant, entry) {
        (Mutant::OpenWaitsHoldSettled, IndexEntry::OpenWaitTask(task)) => {
            keys(&IndexEntry::WaitTask(*task))
        }
        (Mutant::CorrelationHoldsHandled, IndexEntry::PendingCorrelation(correlation)) => {
            events(state)
                .filter(|(_, event)| event.correlation_id == Some(*correlation))
                .map(|(row, _)| row.record().key())
                .collect()
        }
        (
            Mutant::TimeEntryReadsThrough,
            IndexEntry::ClaimableFrom(at) | IndexEntry::OpenWaitDeadline(at),
        ) => {
            let index = match entry {
                IndexEntry::ClaimableFrom(_) => DueIndex::ClaimableFrom,
                _ => DueIndex::OpenWaitDeadline,
            };
            let through = state.due(index).iter().filter(|pair| pair.0 <= *at);
            let keys: BTreeSet<Key> = through.map(|pair| pair.1.clone()).collect();
            keys.into_iter().collect()
        }
        _ => keys(entry),
    }
}

pub(crate) fn records_with(
    mutant: Mutant,
    state: &State,
    entry: &IndexEntry,
    after: Option<&Key>,
    limit: PageLimit,
) -> Vec<Versioned> {
    let behind = |key: &Key| match (mutant, after) {
        (_, None) | (Mutant::PageIgnoresCursor, _) => true,
        (Mutant::PageIncludesCursor, Some(after)) => key >= after,
        (Mutant::CursorComparedByBytes, Some(after)) => key.to_bytes() > after.to_bytes(),
        (Mutant::LaterKindCursorStartsOver, Some(after)) if after.kind() > entry.kind() => true,
        (_, Some(after)) => key > after,
    };
    let skipped = usize::from(mutant == Mutant::PageSkipsNext && after.is_some());
    let size = match mutant {
        Mutant::PageOneShort if limit.get() > 1 => limit.get() - 1,
        _ => limit.get(),
    };
    let keys = matches(mutant, state, entry);
    let page = keys
        .iter()
        .filter(|key| behind(key))
        .skip(skipped)
        .take(size);
    page.filter_map(|key| state.get(key)).cloned().collect()
}

pub(crate) fn records_due(
    mutant: Mutant,
    state: &State,
    (index, through, mark): (DueIndex, Timestamp, u64),
    after: Option<&(Timestamp, Key)>,
    limit: PageLimit,
) -> Vec<Versioned> {
    let through = match mutant {
        Mutant::DueReadsTheClock => through.min(Timestamp::from_millis(mark)),
        _ => through,
    };
    let in_time = |at: Timestamp| match mutant {
        Mutant::DueThroughExclusive => at < through,
        _ => at <= through,
    };
    let behind = |pair: &(Timestamp, Key)| match (mutant, after) {
        (_, None) => true,
        (Mutant::DueCursorByKey, Some(after)) => pair.1 > after.1,
        (Mutant::DueCursorInclusive, Some(after)) => pair >= after,
        (Mutant::DueOtherKindSkipsTime, Some(after)) if after.1.kind() != index.kind() => {
            pair.0 > after.0
        }
        (_, Some(after)) => pair > after,
    };
    let pairs = state.due(index).iter();
    let mut page: Vec<&(Timestamp, Key)> = pairs
        .filter(|pair| in_time(pair.0) && behind(pair))
        .collect();
    if mutant == Mutant::DueInKeyOrder {
        page.sort_by(|one, two| one.1.cmp(&two.1));
    }
    let page = page.into_iter().take(limit.get());
    page.filter_map(|pair| state.get(&pair.1))
        .cloned()
        .collect()
}

/// Which puts of a landing commit a mutant stores. `landed` counts the store value's commits that landed with
/// puts, this one included, and `further` is true for a handle made by `handle`.
pub(crate) fn kept(
    mutant: Option<Mutant>,
    transaction: &Transaction,
    landed: u64,
    further: bool,
) -> Vec<bool> {
    let puts = transaction.puts();
    let guards = transaction.guards();
    let fenced = guards.iter().any(|guard| matches!(guard, Guard::Fence(..)));
    let checked = guards.iter().any(|guard| matches!(guard, Guard::Check(..)));
    let updates = puts
        .iter()
        .any(|put| matches!(put.expect(), Expect::Version(_)));
    let first_kind = puts.first().map(|put| put.record().kind());
    let keep = |(at, put): (usize, &tod_core::ports::record_store::Put)| match mutant {
        Some(Mutant::TenthCommitAppliesNothing) => !landed.is_multiple_of(10),
        Some(Mutant::FencedCommitAppliesNothing) => !fenced,
        Some(Mutant::CheckedCommitAppliesNothing) => !checked,
        Some(Mutant::OtherHandleCommitAppliesNothing) => !further,
        Some(Mutant::AppliesFirstPutOnly) => at == 0,
        Some(Mutant::DropsLastPut) => puts.len() == 1 || at + 1 < puts.len(),
        Some(Mutant::AppliesFirst32Puts) => at < 32,
        Some(Mutant::DropsInsertsBesideUpdates) => !(updates && put.expect() == Expect::Absent),
        Some(Mutant::DropsPutsOfOtherKinds) => Some(put.record().kind()) == first_kind,
        _ => true,
    };
    puts.iter().enumerate().map(keep).collect()
}
