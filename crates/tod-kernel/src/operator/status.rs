use tod_core::ports::record_store::IndexEntry;
use tod_core::records::{Alert, Key, Note, ScopeId, SourceCursor, SourceId, Timestamp};
use tod_core::verbs::{HealthState, IntakeHealth};

use super::conditions;
use crate::{Kernel, KernelError};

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

impl Kernel {
    /// `status` uses one clock reading to evaluate stale-intake and old-work conditions for all sources, and
    /// leaves stored state unchanged. An old-work alert uses `cursor.pending_alert_at` when set and the onset
    /// from `conditions` otherwise.
    ///
    /// # Errors
    ///
    /// `status` propagates errors from fallible calls, including `intake_health`, and returns
    /// `KernelError::Unavailable` when `SourceState::of(health.state, judged.paused)` returns `None`.
    pub fn status(&self) -> Result<FleetStatus, KernelError> {
        let at = self.now()?;
        let store = self.load_store_scope()?;
        let paused_at = store.as_ref().and_then(|(scope, _)| scope.paused_at);
        let mut alerts = Vec::new();
        if let (Some(onset), Some((_, version))) = (paused_at, &store) {
            let expected = version.saturating_sub(1);
            let scope = ScopeId::STORE;
            alerts.push(Alert::Pause {
                scope,
                onset,
                expected,
            });
        }
        let cursors = self
            .holding_as(&IndexEntry::Source, |(cursor, _): (SourceCursor, u64)| {
                cursor
            })?;
        let mut sources = Vec::with_capacity(cursors.len());
        for cursor in cursors {
            let health = self.intake_health(&cursor.source)?;
            let judged = self.judged_chain(store.as_ref(), cursor.scope, &mut Vec::new())?;
            let state = SourceState::of(health.state, judged.paused);
            let state = state.ok_or(KernelError::Unavailable)?;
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
            sources.push(SourceStatus::new(source, state, health));
        }
        let mut standing = Vec::with_capacity(alerts.len());
        for alert in alerts {
            let recorded = match alert.id() {
                Some(id) => self.load::<Note>(&Key::Note(id))?.is_some(),
                None => false,
            };
            standing.push(StandingAlert::new(alert, recorded));
        }
        Ok(FleetStatus::new(at, paused_at, sources, standing))
    }
}
