use std::collections::BTreeSet;

use tod_core::ports::record_store::{DueIndex, Expect, IndexEntry, PageLimit, Record, Transaction};
use tod_core::records::{
    Alert, AlertKind, CompartmentId, Event, EventId, EventStatus, Key, Note, Operation,
    OperationState, Scope, ScopeId, SourceCursor, SourceId, Task, TaskId, TaskState, Timestamp,
};
use tod_core::verbs::{HealthState, IntakeHealth, Lease, RESTART_BOUND};

use super::conditions;
use crate::leases::restart_alert;
use crate::spend::budget_alert;
use crate::{Kernel, KernelError, Plan, advances, unavailable, unpack};

/// `Stale` and `Unreadable` take precedence over `Paused`, which replaces `Busy` and `Quiet` on a paused chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Quiet,
    Busy,
    Stale,
    Unreadable,
    Paused,
}

impl SourceState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Busy => "busy",
            Self::Stale => "stale",
            Self::Unreadable => "unreadable",
            Self::Paused => "paused",
        }
    }

    /// `of` returns `None` for any other `HealthState` variant.
    #[must_use]
    pub const fn of(health: HealthState, paused: bool) -> Option<Self> {
        Some(match (health, paused) {
            (HealthState::Stale, _) => Self::Stale,
            (HealthState::Unreadable, _) => Self::Unreadable,
            (HealthState::Busy | HealthState::Quiet, true) => Self::Paused,
            (HealthState::Busy, false) => Self::Busy,
            (HealthState::Quiet, false) => Self::Quiet,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SourceStatus {
    pub source: SourceId,
    pub state: SourceState,
    pub health: IntakeHealth,
}

impl SourceStatus {
    #[must_use]
    pub const fn new(source: SourceId, state: SourceState, health: IntakeHealth) -> Self {
        Self {
            source,
            state,
            health,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StandingAlert {
    pub alert: Alert,
    pub recorded: bool,
}

impl StandingAlert {
    #[must_use]
    pub const fn new(alert: Alert, recorded: bool) -> Self {
        Self { alert, recorded }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct FleetStatus {
    pub at: Timestamp,
    pub paused_at: Option<Timestamp>,
    pub sources: Vec<SourceStatus>,
    pub alerts: Vec<StandingAlert>,
}

impl FleetStatus {
    #[must_use]
    pub const fn new(
        at: Timestamp,
        paused_at: Option<Timestamp>,
        sources: Vec<SourceStatus>,
        alerts: Vec<StandingAlert>,
    ) -> Self {
        Self {
            at,
            paused_at,
            sources,
            alerts,
        }
    }
}

const fn unheld_alert(operation: &Operation) -> Alert {
    Alert::OperationUnheld {
        task: operation.task,
        onset: operation.created_at,
        operation: operation.id,
    }
}

fn unheld_event_alert(event: &Event, task: TaskId) -> Option<Alert> {
    let needed = (event.status, event.task, event.correlation_id)
        == (EventStatus::Pending, Some(task), None);
    let (onset, event) = (event.created_at, event.id);
    needed.then_some(Alert::EventUnheld { task, onset, event })
}

impl Kernel {
    /// `status` reads the store's clock once, first, as `at`, judges every stale-intake and old-work condition
    /// at `at`, and leaves stored state unchanged. `paused_at` is the store's own scope's pause; a pause on a
    /// scope of a cursor's chain shows in that source's `state` alone. `sources` holds every cursor in the byte
    /// order of its name, each page as that page's read found it. Each `health` is `intake_health`'s answer from
    /// its own later reads and clock readings, and `state` is `SourceState::of` that answer and the chain's pause.
    /// The stale condition takes the last good check from `health` and the cursor's creation and stale bound
    /// from the page's row. The old-work condition takes the oldest pending time from `health` and the pending
    /// bound from the row, and where it holds its onset is the row's `pending_alert_at` where set. A state word
    /// and an alert can disagree: the health answer judges staleness from the newest attempt, good or failed, at
    /// its own later clock reading, and a writer can commit between the reads. `paused_at` comes from the scope
    /// read after `at`, so it can be later than `at`.
    /// `alerts` holds the store's pause first, then for each source stale intake before old work, then the
    /// restart alerts of a walk of `DueIndex::AtRestartBound` at `at`: one for each task whose row the walk reads at a
    /// `grants_since_step` of at least `RESTART_BOUND`, in the order each task first qualifies.
    /// The walk pages through that index. A commit that moves a row across the page boundary can cause
    /// the walk to skip or reread the row.
    /// `recorded` says that the later lookup found a note at the alert's id; an id out of range reads as not
    /// recorded.
    ///
    /// # Errors
    ///
    /// The first error of any source or of the walk ends the read. `Unavailable` for a failed port read, a stored
    /// record that does not decode or is of another kind than its key names, a store scope row out of the shape
    /// that [`Kernel::store_scope_row`] names, a page exceeding its limit or containing a pair of index time and
    /// key less than or equal to the preceding pair, a row of the walk whose `DueIndex::AtRestartBound` time is
    /// missing or later than `at`, or a health state outside the set `SourceState::of` recognizes;
    /// `Contended` where `intake_health` exhausts its retries; `NotFound` where a listed cursor reads absent
    /// at `intake_health`'s read. A stored intake failure is part of `health`, never an error.
    /// A noted event whose payload fails to read keeps its alert and ends no read.
    pub fn status(&self) -> Result<FleetStatus, KernelError> {
        let at = self.now()?;
        let store = self.load_store_scope()?;
        let paused_at = store.as_ref().and_then(|(scope, _)| scope.paused_at);
        let mut alerts = Vec::new();
        if let (Some(onset), Some((_, version))) = (paused_at, &store) {
            // `pause` in the package `tod` commits a pause at the version it read plus one, and `resume`
            // clears it in a further commit, so a standing pause sits one version past the `expected` its id
            // took. A writer of the store's scope keeps that rule while the pause stands.
            alerts.push(Alert::Pause {
                scope: ScopeId::STORE,
                onset,
                expected: version.saturating_sub(1),
            });
        }
        let cursors: Vec<SourceCursor> =
            self.holding_as(&IndexEntry::Source, |(cursor, _)| cursor)?;
        let mut sources = Vec::with_capacity(cursors.len());
        let mut seen = BTreeSet::new();
        for mut cursor in cursors {
            let health = self.intake_health(&cursor.source)?;
            let chain = self.judged_chain(store.as_ref(), cursor.scope, &mut Vec::new())?;
            let state = SourceState::of(health.state, chain.paused);
            let state = state.ok_or(KernelError::Unavailable)?;
            cursor.checked_at = health.checked_at;
            let held = conditions(&cursor, health.oldest_pending_at, at);
            let source = cursor.source;
            if let Some(onset) = held.stale {
                let source = source.clone();
                alerts.push(Alert::StaleIntake { source, onset });
            }
            if let Some(onset) = held.old_work {
                let onset = cursor.pending_alert_at.unwrap_or(onset);
                let source = source.clone();
                alerts.push(Alert::OldWork { source, onset });
            }
            if let Some((scope, version)) = chain.chain.iter().flatten().next()
                && seen.insert(scope.id)
            {
                alerts.push(budget_alert(scope, *version));
            }
            sources.push(SourceStatus::new(source, state, health));
        }
        alerts.extend(self.restart_alerts(at)?);
        let mut standing = Vec::with_capacity(alerts.len());
        for alert in alerts {
            let recorded = match alert.id() {
                Some(id) => self.load::<Note>(&Key::Note(id))?.is_some(),
                None => false,
            };
            if recorded || alert.kind() != AlertKind::Budget {
                standing.push(StandingAlert::new(alert, recorded));
            }
        }
        standing.extend(self.unheld_of(sources.iter().map(|one| &one.source))?);
        Ok(FleetStatus::new(at, paused_at, sources, standing))
    }

    pub fn unheld_alerts(&self) -> Result<Vec<StandingAlert>, KernelError> {
        let sources = self.holding_as(&IndexEntry::Source, |(cursor, _): (SourceCursor, _)| {
            cursor.source
        })?;
        self.unheld_of(&sources)
    }

    fn unheld_of<'a>(
        &self,
        sources: impl IntoIterator<Item = &'a SourceId>,
    ) -> Result<Vec<StandingAlert>, KernelError> {
        let store = &self.ports.record_store;
        let (mut standing, mut read) = (Vec::new(), BTreeSet::new());
        for source in sources {
            let first_page = store.pending_of(source, None, PageLimit::MAX);
            let first_page = first_page.map_err(unavailable)?;
            if first_page.len() > PageLimit::MAX.get()
                || first_page.windows(2).any(|pair| pair[0].id >= pair[1].id)
            {
                return Err(KernelError::Unavailable);
            }
            for task in first_page.iter().filter_map(|event| event.task) {
                if read.insert(task) {
                    standing.extend(self.unheld_of_task(task)?);
                }
            }
        }
        Ok(standing)
    }

    fn unheld_of_task(&self, id: TaskId) -> Result<Vec<StandingAlert>, KernelError> {
        let task = self.load::<Task>(&Key::Task(id))?;
        if task.is_none_or(|(task, _)| task.state == TaskState::Cancelled && task.is_well_formed())
        {
            return Ok(Vec::new());
        }
        let mut standing = self.select_indexed(&IndexEntry::OperationTask(id), |row| {
            let (operation, _) = unpack::<Operation>(row)?;
            if operation.task != id {
                return Err(KernelError::Unavailable);
            }
            let alert = unheld_alert(&operation);
            let note = match operation.state {
                OperationState::Intended | OperationState::Dispatched => alert.id(),
                OperationState::Unknown | OperationState::Confirmed | OperationState::Failed => {
                    None
                }
            };
            let Some(note) = note else { return Ok(None) };
            let note = self.load::<Note>(&Key::Note(note))?;
            Ok(note.map(|_| StandingAlert::new(alert, true)))
        })?;
        standing.extend(self.unheld_events(id, Some(false))?);
        Ok(standing)
    }

    /// The alert of each pending event of `task` whose note stands and whose payload is missing. `unread` says whether
    /// a payload stands where its read fails, and with `None` that failure ends the call. Where `unread` is `Some` and one
    /// such alert stands, each event with no note whose payload reads as missing adds its alert, with `recorded` false.
    pub(crate) fn unheld_events(
        &self,
        task: TaskId,
        unread: Option<bool>,
    ) -> Result<Vec<StandingAlert>, KernelError> {
        let mut unnoted = Vec::new();
        let mut standing = self.select_indexed(&IndexEntry::PendingEventTask(task), |row| {
            let (event, _) = unpack::<Event>(row)?;
            let member = (event.status, event.task) == (EventStatus::Pending, Some(task));
            member.then_some(()).ok_or(KernelError::Unavailable)?;
            let alert = unheld_event_alert(&event, task);
            let Some(alert) = alert else { return Ok(None) };
            let note = alert.id().map(|id| self.load::<Note>(&Key::Note(id)));
            if note.transpose()?.flatten().is_none() {
                unnoted.push((alert, event));
                return Ok(None);
            }
            let stands = self.holds_payload(&event).or_else(|e| unread.ok_or(e))?;
            Ok((!stands).then(|| StandingAlert::new(alert, true)))
        })?;
        if unread.is_some() && !standing.is_empty() {
            unnoted.retain(|(_, event)| self.holds_payload(event) == Ok(false));
            let lost = unnoted.into_iter();
            standing.extend(lost.map(|(alert, _)| StandingAlert::new(alert, false)));
        }
        Ok(standing)
    }

    pub(crate) fn holds_payload(&self, event: &Event) -> Result<bool, KernelError> {
        match self.payload_stands(event) {
            Err(KernelError::PayloadMissing) => Ok(false),
            stands => stands.map(|()| true),
        }
    }

    /// Whether a noted event of `task` lacks its payload and no operation or call hold of it waits for a start to settle it.
    pub(crate) fn is_passed_by(&self, task: &Task) -> Result<bool, KernelError> {
        Ok(!self.unheld_events(task.id, None)?.is_empty()
            && self.open_operations(task.id)?.is_empty()
            && !self.has_call_hold(task)?)
    }

    /// Raises the alert of each missing payload of `events`, and answers the first failed read ahead of a loss.
    pub(crate) fn payloads_stand(
        &self,
        lease: &Lease,
        events: &[EventId],
    ) -> Result<(), KernelError> {
        let mut lost = Vec::new();
        let look = |id: &EventId| {
            let row = self.load::<Event>(&Key::Event(*id))?;
            let (event, _) = row.ok_or(KernelError::Unavailable)?;
            if let Some(alert) = unheld_event_alert(&event, lease.task)
                && !self.holds_payload(&event)?
            {
                lost.push((alert, event.scope, event.compartment));
            }
            Ok(())
        };
        let ids = BTreeSet::from_iter(events).into_iter();
        let read = ids.map(look).reduce(Result::and).unwrap_or(Ok(()));
        let _ = self.raise(&lost);
        let stand = lost.is_empty().then_some(());
        read.and(stand.ok_or(KernelError::PayloadMissing))
    }

    pub(crate) fn raise_unheld(&self, operation: &Operation) -> Result<(), KernelError> {
        let alert = unheld_alert(operation);
        alert.id().ok_or(KernelError::OutOfRange)?;
        self.raise(&[(alert, operation.scope, operation.compartment)])
    }

    /// Puts each missing note behind its text, `TRANSACTION_BOUND` to a commit. A conflict plans that commit anew.
    fn raise(&self, alerts: &[(Alert, ScopeId, CompartmentId)]) -> Result<(), KernelError> {
        let bound = tod_core::ports::record_store::TRANSACTION_BOUND;
        for _ in alerts.chunks(bound) {
            self.attempt(|| {
                let mut put = Transaction::new();
                for (alert, scope, compartment) in alerts {
                    if put.len() < bound
                        && let Some(id) = alert.id()
                        && self.load::<Note>(&Key::Note(id))?.is_none()
                        && let Some(note) = alert.note(*scope, *compartment, self.now()?)
                    {
                        let text = alert.text().as_bytes();
                        let text = self.ports.blob_store.put(*compartment, text);
                        text.map_err(unavailable)?;
                        put = put.put(Record::Note(note), Expect::Absent);
                    }
                }
                let done = put.is_empty().then_some(Plan::Done(()));
                Ok(done.unwrap_or(Plan::Commit(put, ())))
            })?;
        }
        Ok(())
    }

    /// The store's own scope with its store version, `None` where no row stands at [`ScopeId::STORE`], read by
    /// the loader that `status`, `claim`, `bind` and the dispatch mark read it by. The operator's `pause` and `resume`
    /// read the row here, so each verb that reads the store's pause takes one row shape.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a failed read, a record of another kind at the key, and a row whose fields other than
    /// `created_at` and `paused_at` differ from [`Scope::store`]'s: the kernel honours no pause on such a row.
    pub fn store_scope_row(&self) -> Result<Option<(Scope, u64)>, KernelError> {
        self.load_store_scope()
    }

    /// The restart alert of each task that `DueIndex::AtRestartBound` lists at or before `at` with `grants_since_step`
    /// at or above `RESTART_BOUND`, in index order, once per `task.id` at its first qualifying row.
    /// `restart_alerts` returns `KernelError::Unavailable` for a page longer than its limit, a row whose index
    /// time is missing or past `at`, and a row whose pair of time and key is less than or equal to the preceding
    /// row's pair.
    fn restart_alerts(&self, at: Timestamp) -> Result<Vec<Alert>, KernelError> {
        let index = DueIndex::AtRestartBound;
        let (mut alerts, mut listed, mut after) = (Vec::new(), BTreeSet::new(), None);
        loop {
            let page = self
                .ports
                .record_store
                .records_due(index, at, after.as_ref(), PageLimit::MAX)
                .map_err(unavailable)?;
            if page.len() > PageLimit::MAX.get() {
                return Err(KernelError::Unavailable);
            }
            let last = page.len() < PageLimit::MAX.get();
            for row in page {
                let due = index.time_of(row.record()).filter(|time| *time <= at);
                let next = (due.ok_or(KernelError::Unavailable)?, row.record().key());
                advances(after.as_ref(), &next)?;
                after = Some(next);
                let (task, _) = unpack::<Task>(row)?;
                if task.grants_since_step >= RESTART_BOUND && listed.insert(task.id) {
                    alerts.push(restart_alert(&task));
                }
            }
            if last {
                return Ok(alerts);
            }
        }
    }
}
