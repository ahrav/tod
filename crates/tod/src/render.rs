use std::fmt::Write as _;

use tod_core::port_error::PortErrorKind;
use tod_core::records::{Alert, ScopeId, TaskId, TaskState, Timestamp};
use tod_kernel::{FleetStatus, SourceStatus, StandingAlert};

use crate::operator::{LastWord, Spooled};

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

pub(crate) fn dash(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| value.to_string())
}

fn age(at: Timestamp, then: Option<Timestamp>) -> String {
    dash(then.map(|then| at.as_millis().saturating_sub(then.as_millis())))
}

#[must_use]
pub fn header(at: Timestamp, paused_at: Option<Timestamp>, sources: Option<usize>) -> String {
    let paused = if paused_at.is_some() { "yes" } else { "no" };
    let sources = dash(sources);
    format!(
        "status at_ms={} paused={paused} paused_at_ms={} sources={sources}",
        at.as_millis(),
        dash(paused_at.map(Timestamp::as_millis))
    )
}

#[must_use]
pub fn source(status: &SourceStatus, at: Timestamp) -> String {
    let health = &status.health;
    let failure = health.last_failure.as_ref();
    let kind = failure.map_or("-", |failure| kind(failure.reason().kind()));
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
pub fn kind(kind: PortErrorKind) -> &'static str {
    match kind {
        PortErrorKind::Unavailable => "unavailable",
        PortErrorKind::Refused => "refused",
        _ => "outcome_unknown",
    }
}

/// A cursor that has taken nothing in stands at 0, under the spool's base, so `acked` bounds what reads as
/// taken; a delivery between `acked` and the cursor's `position` is stored and counts as read.
#[must_use]
pub fn unread(last: Option<u64>, acked: Option<u64>, position: Option<u64>) -> Option<u64> {
    Some(last?.saturating_sub(acked?.max(position?)))
}

/// `spool` returns a string with `unread` equal to `max(0, last - max(acked, position))` when all three inputs
/// are present.
#[must_use]
pub fn spool(spooled: &Spooled, position: Option<u64>, at: Timestamp) -> String {
    let unread = unread(spooled.last, spooled.acked, position);
    let since = spooled.failed.and(spooled.failing_since_ms);
    format!(
        "spool source={} layout={} left={} unread={} range={} append_failure_kind={} \
         append_failure_age_ms={}",
        escape(&spooled.source),
        spooled.layout,
        dash(spooled.left),
        dash(unread),
        spooled.range.unwrap_or("-"),
        spooled.failed.map_or("-", kind),
        dash(since.map(|since| at.as_millis().saturating_sub(since))),
    )
}

#[must_use]
pub fn store(form_level: u64, layout: i64) -> String {
    format!("store form_level={form_level} layout={layout}")
}

pub(crate) const UNHELD: &str = "operations_unheld";
pub(crate) const CANCEL: &str = "cancel=tod_cancel_through_the_front_or_with_service_stopped";

#[must_use]
pub fn alert(standing: &StandingAlert) -> String {
    let (kind, subject) = match &standing.alert {
        Alert::StaleIntake { source, .. } => ("stale", escape(source.as_str())),
        Alert::OldWork { source, .. } => ("pending", escape(source.as_str())),
        Alert::Pause { .. } => ("pause", "store".to_owned()),
        Alert::Budget { scope, .. } if *scope == ScopeId::STORE => ("budget", "store".to_owned()),
        Alert::Budget { scope, .. } => ("budget", scope.to_string()),
        Alert::RestartBound { task, .. } => ("restarts", task.to_string()),
        Alert::OperationUnheld { task, .. } | Alert::EventUnheld { task, .. } => {
            ("unheld", task.to_string())
        }
    };
    let recorded = if standing.recorded { "yes" } else { "no" };
    let mut line = format!(
        "alert kind={kind} subject={subject} onset_ms={} recorded={recorded}",
        standing.alert.onset().as_millis()
    );
    let reason = match &standing.alert {
        Alert::OperationUnheld { .. } => UNHELD.to_owned(),
        Alert::EventUnheld { event, .. } => format!("payload_missing event={event}"),
        _ => return line,
    };
    let _ = write!(line, " reason={reason} {CANCEL}");
    line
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
pub fn fleet(status: &FleetStatus, host: Option<Timestamp>) -> Vec<String> {
    let mut lines = vec![header(
        status.at,
        status.paused_at,
        Some(status.sources.len()),
    )];
    if let Some(host) = host.map(Timestamp::as_millis) {
        let ahead = status.at.as_millis().saturating_sub(host);
        let _ = write!(lines[0], " host_ms={host} store_ahead_ms={ahead}");
    }
    lines.extend(status.sources.iter().map(|one| source(one, status.at)));
    lines.extend(status.alerts.iter().map(alert));
    lines
}

#[must_use]
pub fn service(word: &LastWord, host: Option<Timestamp>) -> String {
    let at_age = host
        .zip(word.at_ms)
        .map(|(host, at)| host.as_millis().saturating_sub(at));
    format!(
        "service status={} reason={} pid={} process={} at_age_ms={}",
        dash(word.status.as_deref().map(escape)),
        dash(word.reason.as_deref().map(escape)),
        dash(word.pid),
        word.process.word(),
        dash(at_age),
    )
}

#[cfg(test)]
mod tests {
    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::records::{
        Alert, EventId, FencingToken, IntakeFailure, Position, ScopeId, SourceId, TaskId,
        TaskState, Timestamp,
    };
    use tod_core::verbs::{HealthState, IntakeHealth};
    use tod_kernel::{SourceState, SourceStatus, StandingAlert};

    use super::{alert, escape, header, service, source, spool, store, task};
    use crate::operator::{LastWord, Process, Spooled};

    fn at(millis: u64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    #[test]
    fn escape_keeps_each_byte_from_0x21_to_0x7e_but_the_backslash() {
        let cases = [
            ("!~az09", "!~az09"),
            (" ", r"\x20"),
            ("\u{7f}", r"\x7f"),
            ("\0", r"\x00"),
            ("\n", r"\x0a"),
            ("\\", r"\x5c"),
            ("\u{e9}", r"\xc3\xa9"),
            ("a=b", "a=b"),
        ];
        for (text, printed) in cases {
            assert_eq!(escape(text), printed, "{text:?}");
        }
        for byte in 0x21..=0x7e_u8 {
            let text = char::from(byte).to_string();
            let printed = if byte == b'\\' {
                r"\x5c".to_owned()
            } else {
                text.clone()
            };
            assert_eq!(escape(&text), printed, "byte {byte:#04x}");
        }
        for byte in (0x00..=0x20_u8).chain([0x7f]) {
            let text = char::from(byte).to_string();
            assert_eq!(escape(&text), format!("\\x{byte:02x}"), "byte {byte:#04x}");
        }
    }

    #[test]
    fn each_line_holds_its_fields_in_order() {
        assert_eq!(
            header(at(9), None, Some(0)),
            "status at_ms=9 paused=no paused_at_ms=- sources=0"
        );
        assert_eq!(
            header(at(9), Some(at(4)), None),
            "status at_ms=9 paused=yes paused_at_ms=4 sources=-"
        );
        let name = SourceId::new("a b").unwrap();
        let mut health = IntakeHealth::new(HealthState::Busy, Position::new(7).unwrap(), 2);
        health.oldest_pending_at = Some(at(3));
        health.checked_at = Some(at(12));
        let quiet = SourceStatus::new(name.clone(), SourceState::Busy, health.clone());
        let line = "source=a\\x20b state=busy position=7 pending=2 oldest_pending_age_ms=7 \
                    last_good_check_age_ms=0 last_failure_age_ms=- last_failure_kind=-";
        assert_eq!(source(&quiet, at(10)), line, "an age saturates at zero");
        let kinds = [
            (PortErrorKind::Unavailable, "unavailable"),
            (PortErrorKind::Refused, "refused"),
            (PortErrorKind::OutcomeUnknown, "outcome_unknown"),
        ];
        for (kind, word) in kinds {
            let mut failed = health.clone();
            failed.last_failure = Some(IntakeFailure::new(at(6), PortError::new(kind, "x")));
            let line = source(
                &SourceStatus::new(name.clone(), SourceState::Unreadable, failed),
                at(10),
            );
            let tail = format!("last_failure_age_ms=4 last_failure_kind={word}");
            assert!(line.ends_with(&tail), "{line}");
            let whole = format!(
                "source=a\\x20b state=unreadable position=7 pending=2 oldest_pending_age_ms=7 \
                 last_good_check_age_ms=0 {tail}"
            );
            assert_eq!(line, whole, "a failing source's line holds every field");
        }
        let stale = Alert::StaleIntake {
            source: name,
            onset: at(5),
        };
        assert_eq!(
            alert(&StandingAlert::new(stale, true)),
            "alert kind=stale subject=a\\x20b onset_ms=5 recorded=yes"
        );
        let pause = Alert::Pause {
            scope: ScopeId::STORE,
            onset: at(5),
            expected: 0,
        };
        assert_eq!(
            alert(&StandingAlert::new(pause, false)),
            "alert kind=pause subject=store onset_ms=5 recorded=no"
        );
        let budget = Alert::Budget {
            scope: ScopeId::mint(at(1), 1).unwrap(),
            onset: at(6),
            version: 2,
        };
        assert_eq!(
            alert(&StandingAlert::new(budget, true)),
            "alert kind=budget subject=00000000000100000000000000000001 onset_ms=6 recorded=yes"
        );
        let budget = Alert::Budget {
            scope: ScopeId::STORE,
            onset: at(7),
            version: 1,
        };
        assert_eq!(
            alert(&StandingAlert::new(budget, false)),
            "alert kind=budget subject=store onset_ms=7 recorded=no"
        );
        let id = TaskId::mint(at(1), 2).unwrap();
        let states = [
            (TaskState::Pending, "pending"),
            (TaskState::Running, "running"),
            (TaskState::Waiting, "waiting"),
            (TaskState::Done, "done"),
            (TaskState::Cancelled, "cancelled"),
        ];
        for (state, word) in states {
            let line = format!("task id=00000000000100000000000000000002 state={word}");
            assert_eq!(task(id, state), line);
        }
        let old = Alert::OldWork {
            source: SourceId::new("s").unwrap(),
            onset: at(8),
        };
        assert_eq!(
            alert(&StandingAlert::new(old, false)),
            "alert kind=pending subject=s onset_ms=8 recorded=no"
        );
        let restarts = Alert::RestartBound {
            task: id,
            onset: at(9),
            token: FencingToken::new(8).unwrap(),
        };
        assert_eq!(
            alert(&StandingAlert::new(restarts, false)),
            "alert kind=restarts subject=00000000000100000000000000000002 onset_ms=9 recorded=no"
        );
        let (task, onset, event) = (id, at(9), EventId::mint(at(9), 5).unwrap());
        let unnoted = StandingAlert::new(Alert::EventUnheld { task, onset, event }, false);
        let named = format!(" onset_ms=9 recorded=no reason=payload_missing event={event} ");
        assert!(alert(&unnoted).contains(&named), "{}", alert(&unnoted));
    }

    #[test]
    fn the_spool_line_and_the_store_line_hold_their_fields_in_order() {
        let spooled = Spooled {
            source: "intake".to_owned(),
            layout: 1,
            left: Some(1_048_573),
            range: Some("open"),
            last: Some(10),
            acked: Some(7),
            failed: None,
            failing_since_ms: Some(2),
            form_level: 2,
            records_layout: 2,
        };
        let line = "spool source=intake layout=1 left=1048573 unread=3 range=open \
                    append_failure_kind=- append_failure_age_ms=-";
        assert_eq!(spool(&spooled, Some(0), at(9)), line, "the acked position");
        let line = "spool source=intake layout=1 left=1048573 unread=1 range=open \
                    append_failure_kind=- append_failure_age_ms=-";
        assert_eq!(
            spool(&spooled, Some(9), at(9)),
            line,
            "the cursor's position"
        );
        let failing = Spooled {
            failed: Some(PortErrorKind::Unavailable),
            ..spooled.clone()
        };
        let line = "spool source=intake layout=1 left=1048573 unread=0 range=open \
                    append_failure_kind=unavailable append_failure_age_ms=7";
        assert_eq!(spool(&failing, Some(12), at(9)), line, "unread saturates");
        let line = "spool source=intake layout=1 left=1048573 unread=- range=open \
                    append_failure_kind=- append_failure_age_ms=-";
        assert_eq!(
            spool(&spooled, None, at(9)),
            line,
            "no cursor of the source"
        );
        let unacked = Spooled {
            acked: None,
            ..spooled.clone()
        };
        assert_eq!(
            spool(&unacked, Some(0), at(9)),
            line,
            "no acknowledged position"
        );
        let unread = Spooled {
            left: None,
            range: None,
            last: None,
            failed: Some(PortErrorKind::Refused),
            failing_since_ms: None,
            ..spooled
        };
        let line = "spool source=intake layout=1 left=- unread=- range=- \
                    append_failure_kind=refused append_failure_age_ms=-";
        assert_eq!(spool(&unread, Some(0), at(9)), line, "a failed read");
        assert_eq!(store(2, 2), "store form_level=2 layout=2");
        assert_eq!(store(3, 4), "store form_level=3 layout=4");
    }

    #[test]
    fn the_service_line_holds_its_five_fields_in_order() {
        let word = LastWord {
            status: Some("healthy".to_owned()),
            reason: None,
            pid: Some(4242),
            process: Process::Gone,
            at_ms: Some(1_000),
        };
        assert_eq!(
            service(&word, Some(at(74_211))),
            "service status=healthy reason=- pid=4242 process=gone at_age_ms=73211"
        );
        let word = LastWord {
            status: Some("un healthy".to_owned()),
            reason: Some("no spool".to_owned()),
            process: Process::Live,
            ..word
        };
        assert_eq!(
            service(&word, Some(at(900))),
            "service status=un\\x20healthy reason=no\\x20spool pid=4242 process=live at_age_ms=0",
            "a word is escaped and an age saturates at zero"
        );
        assert_eq!(
            service(&word, None),
            "service status=un\\x20healthy reason=no\\x20spool pid=4242 process=live at_age_ms=-"
        );
        let word = LastWord {
            reason: Some("spool".to_owned()),
            ..word
        };
        assert_eq!(
            service(&word, Some(at(900))),
            "service status=un\\x20healthy reason=spool pid=4242 process=live at_age_ms=0",
            "a word is escaped and an age saturates at zero"
        );
        assert_eq!(
            service(&word, None),
            "service status=un\\x20healthy reason=spool pid=4242 process=live at_age_ms=-"
        );
        assert_eq!(
            service(&LastWord::default(), Some(at(9))),
            "service status=- reason=- pid=- process=- at_age_ms=-"
        );
    }
}
