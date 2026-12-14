//! `causal_root` follows the `cause` links of one trace entry within one `Snapshot`.

use std::collections::BTreeSet;

use super::Snapshot;
use crate::records::{Cause, Key, TraceId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Root {
    /// `Record` holds the key of the stored `Event` at the root.
    Record(Key),
    /// `Legacy` holds the id of the entry marked `Cause::Legacy` that ends the path.
    Legacy(TraceId),
}

/// `NoEntry` carries the requested id; each other fault carries the id of the entry where the walk detected the
/// fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathFault {
    /// `NoEntry` holds the starting id, which names no trace entry of the snapshot.
    NoEntry(TraceId),
    /// `NoCause` identifies the entry that holds `Cause::Unrecorded`.
    NoCause(TraceId),
    /// `Dangling` identifies the entry whose `cause` or `inputs` references a missing record.
    Dangling(TraceId),
    /// `NoRootKind` identifies the entry whose cause names a stored record of a kind that the root rule refuses.
    NoRootKind(TraceId),
    /// `Cycle` identifies the entry whose cause names an entry the walk has passed.
    Cycle(TraceId),
}

/// `causal_root` follows `cause` from the trace entry `entry` over `snapshot` and returns the root of the path,
/// or the first fault encountered. Before examining `cause` at each entry, including the terminal entry, the walk
/// checks that every `inputs` key names a stored record. The walk follows `cause` and identifies a record root by
/// its stored `Event` key. It keeps the entries it has passed, so it takes at most as many steps as the snapshot
/// holds trace entries.
pub fn causal_root(snapshot: &Snapshot, entry: TraceId) -> Result<Root, PathFault> {
    let mut at = snapshot
        .trace_entry(entry)
        .ok_or(PathFault::NoEntry(entry))?;
    let mut passed = BTreeSet::new();
    let stored = |key: &Key| snapshot.records().contains_key(key);
    loop {
        passed.insert(at.id);
        if !at.inputs.iter().all(stored) {
            return Err(PathFault::Dangling(at.id));
        }
        let cause = match &at.cause {
            Cause::Legacy => return Ok(Root::Legacy(at.id)),
            Cause::Unrecorded => return Err(PathFault::NoCause(at.id)),
            Cause::By(cause) => cause,
        };
        let next = match cause {
            Key::TraceEntry(next) => *next,
            key if !stored(key) => return Err(PathFault::Dangling(at.id)),
            key if starts_a_path(key) => return Ok(Root::Record(key.clone())),
            _ => return Err(PathFault::NoRootKind(at.id)),
        };
        if passed.contains(&next) {
            return Err(PathFault::Cycle(at.id));
        }
        at = snapshot
            .trace_entry(next)
            .ok_or(PathFault::Dangling(at.id))?;
    }
}

/// Only a stored `Event` can terminate the walk as `Root::Record`.
const fn starts_a_path(key: &Key) -> bool {
    match key {
        Key::Event(_) => true,
        Key::Scope(_)
        | Key::Task(_)
        | Key::Wait(_)
        | Key::Operation(_)
        | Key::TraceEntry(_)
        | Key::Subject(_)
        | Key::Link(_)
        | Key::Claim(_)
        | Key::SourceCursor(_)
        | Key::Note(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::snapshot::fixture::{
        Fixture, correlation, event_id, source, task_id, trace_id,
    };
    use super::{PathFault, Root, causal_root, starts_a_path};
    use crate::ports::record_store::RecordKind;
    use crate::records::{Cause, EventStatus, Key, TaskState, WaitState};

    fn by(key: Key) -> Cause {
        Cause::By(key)
    }

    fn entry(n: u128) -> Key {
        Key::TraceEntry(trace_id(n))
    }

    fn event(n: u128) -> Key {
        Key::Event(event_id(n))
    }

    fn walk(fixture: &Fixture, n: u128) -> Result<Root, PathFault> {
        causal_root(&fixture.snapshot(), trace_id(n))
    }

    fn with_event() -> Fixture {
        let mut fixture = Fixture::new(10);
        fixture.event(1, ("alpha", "a1"), EventStatus::Handled, Some(1), None);
        fixture
    }

    #[test]
    fn every_entry_of_a_complete_chain_reaches_its_event() {
        let mut fixture = with_event();
        fixture.entry(1, by(event(1)), Vec::new());
        fixture.entry(2, by(entry(1)), Vec::new());
        fixture.entry(3, by(entry(2)), Vec::new());
        for n in 1..=3 {
            assert_eq!(walk(&fixture, n), Ok(Root::Record(event(1))), "entry {n}");
        }
    }

    #[test]
    fn a_join_checks_each_input_at_every_entry_and_follows_its_cause() {
        let joins = [
            (by(entry(1)), Root::Record(event(1))),
            (by(event(1)), Root::Record(event(1))),
            (Cause::Legacy, Root::Legacy(trace_id(2))),
        ];
        for (join, root) in joins {
            let mut fixture = with_event();
            fixture.wait(1, 1, 50, WaitState::Completed);
            fixture.event(2, ("alpha", "a2"), EventStatus::Handled, Some(1), Some(1));
            fixture.entry(1, by(event(1)), Vec::new());
            fixture.entry(5, by(event(1)), Vec::new());
            let inputs = vec![Key::Wait(correlation(1)), event(2), entry(5)];
            fixture.entry(2, join.clone(), inputs.clone());
            fixture.entry(3, by(entry(2)), Vec::new());
            for n in [2, 3] {
                let want = Ok(root.clone());
                assert_eq!(walk(&fixture, n), want, "{join:?}, entry {n}");
            }
            for input in &inputs {
                let mut cut = fixture.clone();
                cut.remove(input);
                for n in [2, 3] {
                    let dangling = Err(PathFault::Dangling(trace_id(2)));
                    let walked = walk(&cut, n);
                    assert_eq!(walked, dangling, "{join:?}, {input:?} cut, from entry {n}");
                }
            }
        }
    }

    #[test]
    fn a_fault_in_the_middle_of_a_chain_is_named_at_the_middle_entry() {
        let fault = |make: fn(_) -> PathFault| Err(make(trace_id(2)));
        let middles = [
            (Cause::Unrecorded, fault(PathFault::NoCause)),
            (by(entry(9)), fault(PathFault::Dangling)),
            (by(event(9)), fault(PathFault::Dangling)),
            (by(Key::Task(task_id(1))), fault(PathFault::NoRootKind)),
        ];
        for (cause, want) in middles {
            let mut fixture = with_event();
            fixture.task(1, TaskState::Running, 1);
            fixture.entry(1, by(event(1)), Vec::new());
            fixture.entry(2, cause.clone(), Vec::new());
            fixture.entry(3, by(entry(2)), Vec::new());
            assert_eq!(walk(&fixture, 1), Ok(Root::Record(event(1))), "{cause:?}");
            for n in [2, 3] {
                assert_eq!(walk(&fixture, n), want, "{cause:?}, from entry {n}");
            }
        }
        let unknown = Err(PathFault::NoEntry(trace_id(7)));
        assert_eq!(walk(&with_event(), 7), unknown);
    }

    #[test]
    fn a_cycle_is_named_where_it_closes() {
        let mut fixture = Fixture::new(10);
        let causes = [
            (1, 1),
            (2, 3),
            (3, 2),
            (4, 5),
            (5, 6),
            (6, 4),
            (11, 1),
            (12, 2),
            (14, 4),
        ];
        for (n, cause) in causes {
            fixture.entry(n, by(entry(cause)), Vec::new());
        }
        let closes = [
            (1, 1),
            (11, 1),
            (2, 3),
            (3, 2),
            (12, 3),
            (4, 6),
            (5, 4),
            (6, 5),
            (14, 6),
        ];
        for (from, at) in closes {
            let cycle = Err(PathFault::Cycle(trace_id(at)));
            assert_eq!(walk(&fixture, from), cycle, "from entry {from}");
        }
        let mut through_input = with_event();
        through_input.entry(1, by(event(1)), vec![entry(2)]);
        through_input.entry(2, by(entry(1)), Vec::new());
        for n in [1, 2] {
            let root = Ok(Root::Record(event(1)));
            assert_eq!(walk(&through_input, n), root, "entry {n}");
        }
    }

    #[test]
    fn a_legacy_entry_ends_its_path_and_an_unrecorded_one_has_no_cause() {
        let mut fixture = Fixture::new(10);
        fixture.entry(1, Cause::Legacy, Vec::new());
        fixture.entry(2, by(entry(1)), Vec::new());
        fixture.entry(3, Cause::Unrecorded, Vec::new());
        fixture.entry(4, by(entry(3)), Vec::new());
        for n in [1, 2] {
            let legacy = Ok(Root::Legacy(trace_id(1)));
            assert_eq!(walk(&fixture, n), legacy, "entry {n}");
        }
        for n in [3, 4] {
            let no_cause = Err(PathFault::NoCause(trace_id(3)));
            assert_eq!(walk(&fixture, n), no_cause, "entry {n}");
        }
    }

    #[test]
    fn events_alone_start_a_path() {
        for kind in RecordKind::ALL {
            let bytes: &[u8] = match kind {
                RecordKind::Operation => &[7; 32],
                RecordKind::SourceCursor => b"alpha",
                _ => &[7; 16],
            };
            let key = Key::from_bytes(kind, bytes).expect("a key of the kind");
            assert_eq!(starts_a_path(&key), kind == RecordKind::Event, "{kind:?}");
        }
        let mut fixture = with_event();
        fixture.wait(1, 1, 50, WaitState::Open);
        fixture.cursor("alpha", 1, None, None);
        fixture.entry(1, by(Key::Wait(correlation(1))), Vec::new());
        fixture.entry(2, by(Key::SourceCursor(source("alpha"))), Vec::new());
        fixture.entry(3, by(event(1)), Vec::new());
        for n in [1, 2] {
            let no_root = Err(PathFault::NoRootKind(trace_id(n)));
            assert_eq!(walk(&fixture, n), no_root, "entry {n}");
        }
        assert_eq!(walk(&fixture, 3), Ok(Root::Record(event(1))));
    }
}
