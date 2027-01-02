//! The crate's harnesses share this module's score line and kernel fixture.
//!
//! A `Score` holds members under `&'static str` keys, and each value is a count, a flag or a nested score. A
//! key is one or more lowercase ASCII letters, digits and `_`, and is unique among the members of its own
//! object; a nested score holds keys of its own. `line` writes the members in the order they were set, as one
//! JSON object behind the prefix `tod-score `. A reader of the line parses its integers exactly, since a count
//! spans the whole `u64` range.

use std::sync::Arc;

use tod_core::ports::destination::Destination;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::ports::wiring::{InMemoryPorts, Ports};
use tod_core::records::{
    Authority, Budget, CompartmentId, Cost, DeliveryKey, DestinationId, EventId, EventKind, Scope,
    ScopeId, SourceCursor, SourceId, TaskId, Timestamp, WorkerId,
};
use tod_kernel::Kernel;

/// One benchmark run's score: members in the order their setters were called.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Score {
    members: Vec<(&'static str, Value)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    Count(u64),
    Flag(bool),
    Nested(Score),
}

impl Score {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            members: Vec::new(),
        }
    }

    /// This score with the count `value` under `key`.
    ///
    /// # Panics
    ///
    /// `count`, `flag` and `nested` panic if `key` is empty, holds a byte outside `[a-z0-9_]`, or already
    /// occurs in the same object.
    #[must_use]
    pub fn count(self, key: &'static str, value: u64) -> Self {
        self.member(key, Value::Count(value))
    }

    /// This score with the flag `value` under `key`.
    #[must_use]
    pub fn flag(self, key: &'static str, value: bool) -> Self {
        self.member(key, Value::Flag(value))
    }

    /// This score with `value` nested under `key`.
    #[must_use]
    pub fn nested(self, key: &'static str, value: Self) -> Self {
        self.member(key, Value::Nested(value))
    }

    /// A key is one or more lowercase ASCII letters, digits and `_`, so it needs no escape in a JSON string.
    fn member(mut self, key: &'static str, value: Value) -> Self {
        let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
        assert!(
            !key.is_empty() && key.bytes().all(plain),
            "a score key is lowercase ASCII letters, digits and underscores"
        );
        let repeated = self.members.iter().any(|(held, _)| *held == key);
        assert!(!repeated, "a score object holds each key once");
        self.members.push((key, value));
        self
    }

    /// `tod-score ` and the score as one JSON object, on one line with no line end.
    #[must_use]
    pub fn line(&self) -> String {
        let mut line = String::from("tod-score ");
        self.write(&mut line);
        line
    }

    /// Writes a line end, the line and its line end to standard error as one string, so the line starts a
    /// line of its own after any partial line, such as the progress marks of a quiet test run.
    pub fn emit(&self) {
        let text = format!("\n{}\n", self.line());
        eprint!("{text}");
    }

    fn write(&self, out: &mut String) {
        out.push('{');
        for (n, (key, value)) in self.members.iter().enumerate() {
            if n > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(key);
            out.push_str("\":");
            match value {
                Value::Count(count) => out.push_str(&count.to_string()),
                Value::Flag(flag) => out.push_str(if *flag { "true" } else { "false" }),
                Value::Nested(score) => score.write(out),
            }
        }
        out.push('}');
    }
}

/// Fresh in-memory ports that hold one root scope, which reads its own compartment and publishes to each
/// granted destination, and one registered source in that compartment. The fixture writes at store time 0
/// through the first worker's store handle.
pub(crate) struct Fixture {
    pub(crate) ports: InMemoryPorts,
    source: SourceId,
}

impl Fixture {
    pub(crate) fn new(seed: u64, grants: &[DestinationId]) -> Self {
        let ports = InMemoryPorts::new(seed);
        let at = Timestamp::from_millis(0);
        let draw = ports.ports().entropy.next_u128();
        let scope = ScopeId::mint(at, draw).expect("time 0 lies inside the id range");
        let compartment = CompartmentId::of(scope);
        let own = Authority::empty().with_read(compartment);
        let authority = grants.iter().cloned().fold(own, Authority::with_publish);
        let budget = Budget::capped_at(Cost::from_billionths(0));
        let source = SourceId::new("harness").expect("a valid source name");
        let cursor = SourceCursor::new(source.clone(), 60_000, scope, compartment, at);
        let root = Scope::new(scope, authority, budget, compartment, at);
        let setup = Transaction::new()
            .put(Record::Scope(root), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
        let committed = ports.record_store().commit(setup);
        committed.expect("a fresh store takes the fixture's records");
        Self { ports, source }
    }

    /// A kernel over `worker`, the first worker of a fixture or a later one, with `destination` in place of
    /// the in-memory destination and a worker id minted from `draw`.
    pub(crate) fn kernel(
        worker: &InMemoryPorts,
        destination: Arc<dyn Destination>,
        draw: u128,
    ) -> Kernel {
        let ports = Ports {
            destination,
            ..worker.ports()
        };
        let at = Timestamp::from_millis(0);
        let id = WorkerId::mint(at, draw).expect("time 0 lies inside the id range");
        Kernel::new(ports, id)
    }

    /// The goal-serving task that `bind` creates for one arrival under `key`, which `kernel` takes in.
    pub(crate) fn task(&self, kernel: &Kernel, key: &str) -> TaskId {
        let kind = EventKind::new("request").expect("a valid label");
        let delivery = DeliveryKey::new(key).expect("a valid delivery key");
        let arrival = Arrival::new(delivery, kind, Vec::new(), key.as_bytes().to_vec());
        let bound = kernel
            .bind(self.arrive(kernel, arrival))
            .expect("bind answers");
        bound.expect("an event with no correlation id binds to a new task")
    }

    /// The fixture pushes `arrival` to its source and returns the event `kernel` stores for `arrival`.
    pub(crate) fn arrive(&self, kernel: &Kernel, arrival: Arrival) -> EventId {
        self.ports.intake().push(&self.source, arrival);
        let taken = kernel
            .intake(&self.source, 1)
            .expect("the in-memory intake answers");
        let [event] = taken.stored[..] else {
            panic!("one arrival stores one event");
        };
        event
    }
}

#[cfg(test)]
mod tests {
    use super::Score;

    #[test]
    fn the_line_writes_members_in_order_as_one_json_object() {
        let inner = Score::new()
            .flag("held", false)
            .nested("empty", Score::new());
        let score = Score::new()
            .count("seed", u64::MAX)
            .flag("passed", true)
            .nested("arm_2", inner)
            .count("zero", 0);
        let line = r#"tod-score {"seed":18446744073709551615,"passed":true,"arm_2":{"held":false,"empty":{}},"zero":0}"#;
        assert_eq!(score.line(), line);
        assert_eq!(Score::new().line(), "tod-score {}");
    }

    #[test]
    #[should_panic(expected = "a score key is lowercase ASCII letters, digits and underscores")]
    fn a_key_that_needs_an_escape_is_refused() {
        let _ = Score::new().count("a\"b", 1);
    }

    #[test]
    #[should_panic(expected = "a score key is lowercase ASCII letters, digits and underscores")]
    fn an_empty_key_is_refused() {
        let _ = Score::new().count("", 1);
    }

    #[test]
    #[should_panic(expected = "a score key is lowercase ASCII letters, digits and underscores")]
    fn an_uppercase_key_is_refused() {
        let _ = Score::new().count("Sends", 1);
    }

    #[test]
    #[should_panic(expected = "a score object holds each key once")]
    fn a_key_one_object_holds_twice_is_refused() {
        let _ = Score::new().count("sends", 1).flag("sends", true);
    }

    #[test]
    fn two_nested_objects_each_hold_a_key_of_one_name() {
        let arm = || Score::new().count("sends", 1);
        let score = Score::new()
            .nested("ledger", arm())
            .nested("baseline", arm());
        let line = r#"tod-score {"ledger":{"sends":1},"baseline":{"sends":1}}"#;
        assert_eq!(score.line(), line);
    }
}
