use tod_core::port_error::PortError;
use tod_core::ports::record_store::{IndexEntry, PageLimit, Record, RecordStore, Versioned};
use tod_core::records::{DeliveryId, EventStatus, Key, OperationState, TaskId, WaitState};
use tod_listener_https::Answer;

use super::Endpoints;
use super::operator::{present, ran};
use crate::cli::{self, Show};
use crate::operator::Exit;
use crate::render::{dash, escape, task};

const EVENTS: usize = 2;
const IDS: usize = 8;
const FAILED: &str = "tod show: the read failed";

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    v: u64,
    command: String,
    #[serde(default, deserialize_with = "present")]
    kind: Option<String>,
    #[serde(default, deserialize_with = "present")]
    source: Option<String>,
    #[serde(default, deserialize_with = "present")]
    id: Option<String>,
}

/// `answer` returns `None` for a body outside the four forms of `tod show`, ahead of any store call.
pub(super) fn answer(endpoints: &Endpoints, body: &[u8]) -> Option<Answer> {
    let asked: Request = super::object(body)?;
    let [kind, source, id] = [&asked.kind, &asked.source, &asked.id].map(Option::as_deref);
    // `words` drops the absent members, so `whole` keeps each present one in its own place.
    let whole = id.is_some() == kind.is_some() && source.is_some() == (kind == Some("post"));
    if asked.v != 1 || asked.command != "show" || !whole {
        return None;
    }
    let words: Vec<&str> = [kind, source, id].into_iter().flatten().collect();
    let show = cli::show(&words)?;
    let store = &*endpoints.ports.record_store;
    let at = store.now();
    let unit = endpoints.invocation.as_ref();
    let unit = unit.filter(|text| text.parse::<TaskId>().is_ok());
    let at_ms = dash(at.as_ref().ok().map(|at| at.as_millis()));
    let mut out = vec![format!("unit invocation={} at_ms={at_ms}", dash(unit))];
    Some(match (at.and_then(|_| rows(store, &show)), kind, id) {
        (Ok(rows), Some(kind), Some(id)) if rows.is_empty() => {
            out.push(format!("absent kind={kind} id={}", escape(id)));
            ran(Exit::Failed, out, Vec::new())
        }
        (Ok(rows), ..) => {
            out.extend(rows);
            ran(Exit::Ran, out, Vec::new())
        }
        (Err(_), ..) => ran(Exit::Failed, out, vec![FAILED.to_owned()]),
    })
}

/// `rows` returns no line for `Show::Unit` and where the store holds no row under the asked key.
fn rows(store: &dyn RecordStore, show: &Show) -> Result<Vec<String>, PortError> {
    match show {
        Show::Unit => Ok(Vec::new()),
        Show::Row(key) => Ok(store.get(key)?.iter().filter_map(line).collect()),
        Show::Post(post) => chain(store, post),
    }
}

fn chain(store: &dyn RecordStore, post: &DeliveryId) -> Result<Vec<String>, PortError> {
    let with = |entry, most| {
        let limit = PageLimit::new(most).expect("a page's limit");
        store.records_with(&entry, None, limit)
    };
    let events = with(IndexEntry::Delivery(post.clone()), EVENTS)?;
    let mut lines: Vec<String> = events.iter().filter_map(line).collect();
    let mut more = "no";
    if let Some(Record::Event(event)) = events.first().map(Versioned::record)
        && let Some(task) = event.task
    {
        lines.extend(store.get(&Key::Task(task))?.iter().filter_map(line));
        for entry in [IndexEntry::OperationTask(task), IndexEntry::WaitTask(task)] {
            let rows = with(entry, IDS + 1)?;
            if rows.len() > IDS {
                more = "yes";
            }
            lines.extend(rows.iter().take(IDS).filter_map(found));
        }
    }
    if !events.is_empty() {
        lines.push(format!("chain more={more}"));
    }
    Ok(lines)
}

fn found(row: &Versioned) -> Option<String> {
    let (kind, id) = match row.record() {
        Record::Operation(held) => ("operation", hex(held.id.as_bytes())),
        Record::Wait(held) => ("wait", held.correlation_id.to_string()),
        _ => return None,
    };
    Some(format!("found kind={kind} id={id}"))
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.map(|byte| format!("{byte:02x}")).concat()
}

fn line(row: &Versioned) -> Option<String> {
    let (line, created) = match row.record() {
        Record::Operation(held) => {
            let state = match held.state {
                OperationState::Intended => "intended",
                OperationState::Dispatched => "dispatched",
                OperationState::Confirmed => "confirmed",
                OperationState::Failed => "failed",
                OperationState::Unknown => "unknown",
            };
            let receipt = dash(held.receipt.as_ref().map(|text| escape(text.as_str())));
            let (id, hash) = (hex(held.id.as_bytes()), hex(held.payload_hash.as_bytes()));
            let (task, to) = (held.task, escape(held.destination.as_str()));
            let line = format!(
                "operation id={id} task={task} state={state} receipt={receipt} destination={to} payload_hash={hash}"
            );
            (line, held.created_at)
        }
        Record::Wait(held) => {
            let state = match held.state {
                WaitState::Open => "open",
                WaitState::Completed => "completed",
                WaitState::TimedOut => "timed_out",
                WaitState::Cancelled => "cancelled",
            };
            let (id, task, due) = (held.correlation_id, held.task, held.deadline.as_millis());
            let line = format!("wait id={id} task={task} state={state} deadline_ms={due}");
            (line, held.created_at)
        }
        Record::Event(held) => {
            let status = match held.status {
                EventStatus::Pending => "pending",
                EventStatus::Handled => "handled",
            };
            let (id, task) = (held.id, dash(held.task));
            let source = escape(held.delivery_id.source().as_str());
            let line = format!("event id={id} source={source} status={status} task={task}");
            (line, held.created_at)
        }
        Record::Task(held) => return Some(task(held.id, held.state)),
        _ => return None,
    };
    let (created, version) = (created.as_millis(), row.version());
    Some(format!("{line} created_at_ms={created} version={version}"))
}

#[cfg(test)]
mod tests {
    use super::Request;

    #[test]
    fn the_request_admits_the_members_of_the_clients_model_but_task() {
        let refused = serde_json::from_str::<Request>(r#"{"x":1}"#);
        let error = refused
            .map(drop)
            .expect_err("an unknown member")
            .to_string();
        let mut admitted: Vec<&str> = error.split('`').skip(3).step_by(2).collect();
        admitted.push("task");
        admitted.sort_unstable();
        let model = serde_json::from_str::<serde_json::Value>(tod_reference_reader::MODEL);
        let model = &model.expect("JSON")["shapes"]["OperatorRequest"]["members"];
        let model: Vec<_> = model.as_object().expect("members").keys().collect();
        assert_eq!(admitted, model, "{error}");
    }
}
