use std::fmt::Write as _;

use tod_core::port_error::PortErrorKind;
use tod_core::records::{Alert, TaskId, TaskState, Timestamp};
use tod_kernel::{FleetStatus, SourceStatus, StandingAlert};

/// `escape` keeps a source's name on one line and inside its field.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        if (0x21..=0x7e).contains(&byte) && byte != b'\\' {
            escaped.push(char::from(byte));
        } else {
            let _ = write!(escaped, "\\x{byte:02x}");
        }
    }
    escaped
}

fn time(at: Option<Timestamp>) -> String {
    at.map_or_else(|| "-".to_owned(), |at| at.as_millis().to_string())
}

fn age(at: Timestamp, then: Option<Timestamp>) -> String {
    let age = then.map(|then| at.as_millis().saturating_sub(then.as_millis()));
    age.map_or_else(|| "-".to_owned(), |age| age.to_string())
}

#[must_use]
pub fn header(at: Timestamp, paused_at: Option<Timestamp>, sources: Option<usize>) -> String {
    let paused = if paused_at.is_some() { "yes" } else { "no" };
    let sources = sources.map_or_else(|| "-".to_owned(), |count| count.to_string());
    format!(
        "status at_ms={} paused={paused} paused_at_ms={} sources={sources}",
        at.as_millis(),
        time(paused_at)
    )
}

#[must_use]
pub fn source(status: &SourceStatus, at: Timestamp) -> String {
    let health = &status.health;
    let failure = health.last_failure.as_ref();
    let kind = failure.map_or("-", |failure| match failure.reason().kind() {
        PortErrorKind::Unavailable => "unavailable",
        PortErrorKind::Refused => "refused",
        _ => "outcome_unknown",
    });
    format!(
        "source={} state={} position={} pending={} oldest_pending_age_ms={} last_good_check_age_ms={} \
         last_failure_age_ms={} last_failure_kind={kind}",
        escape(status.source.as_str()),
        status.state.as_str(),
        health.position.get(),
        health.pending,
        age(at, health.oldest_pending_at),
        age(at, health.checked_at),
        age(at, failure.map(|failure| failure.at())),
    )
}

#[must_use]
pub fn alert(standing: &StandingAlert) -> String {
    let (kind, subject) = match &standing.alert {
        Alert::StaleIntake { source, .. } => ("stale", escape(source.as_str())),
        Alert::OldWork { source, .. } => ("pending", escape(source.as_str())),
        Alert::Pause { .. } => ("pause", "store".to_owned()),
    };
    let recorded = if standing.recorded { "yes" } else { "no" };
    format!(
        "alert kind={kind} subject={subject} onset_ms={} recorded={recorded}",
        standing.alert.onset().as_millis()
    )
}

#[must_use]
pub fn task(id: TaskId, state: TaskState) -> String {
    let state = match state {
        TaskState::Pending => "pending",
        TaskState::Running => "running",
        TaskState::Waiting => "waiting",
        TaskState::Done => "done",
        TaskState::Cancelled => "cancelled",
    };
    format!("task id={id} state={state}")
}

#[must_use]
pub fn fleet(status: &FleetStatus) -> Vec<String> {
    let mut lines = vec![header(
        status.at,
        status.paused_at,
        Some(status.sources.len()),
    )];
    lines.extend(status.sources.iter().map(|one| source(one, status.at)));
    lines.extend(status.alerts.iter().map(alert));
    lines
}
