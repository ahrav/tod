use std::io::Write;

use tod::cost_line;
use tod_core::ports::record_store::Record;
use tod_core::records::{Cost, EffectKind, Key, Operation, OperationId, OperationState};
use tod_sim::eval::case::{Pin, pin};

use crate::pairs::Pair;
use crate::version::Agent;
use crate::world::{World, private_destination};

pub fn read(pairs: &[Pair], out: &mut impl Write) {
    let agent = Agent { world: 0 };
    let (mut spend, mut count) = (Cost::from_billionths(0), 0);
    for case in pairs.iter().flat_map(|pair| &pair.cases) {
        let Pin::Replayable(pinned) = pin(case) else {
            panic!("{} does not replay", case.id().as_str())
        };
        let world = agent.play(&pinned).world;
        spend = spend.checked_add(settled(&world)).expect("a sum of spends");
        count += reports(&world);
    }
    let line = cost_line(spend, count).expect("a settled spend and a confirmed report");
    let text = format!("{line}\n");
    let written = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    written.expect("the line is written");
}

fn settled(world: &World) -> Cost {
    let scope = Key::Spend(world.triage.compartment.scope());
    let row = world.ports().record_store.get(&scope);
    match row
        .expect("a store that answers")
        .map(|row| row.into_record())
    {
        Some(Record::Spend(spend)) => {
            assert!(spend.holds.is_empty(), "an unsettled call: {spend:?}");
            spend.settled
        }
        None => Cost::from_billionths(0),
        Some(other) => panic!("{other:?} under a spend key"),
    }
}

fn reports(world: &World) -> u64 {
    let (kind, to) = (
        EffectKind::new("report").expect("a label"),
        private_destination(),
    );
    let report = |row: &&Operation| {
        let task = world.task(row.task).expect("the operation's task");
        let id = OperationId::derive(row.compartment, task.id, task.serves, &kind, &to);
        row.id == id && row.state == OperationState::Confirmed
    };
    world.operations().iter().filter(report).count() as u64
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_report_counts_in_the_state_confirmed_alone() {
        use tod_core::ports::record_store::{Expect, Transaction};
        use tod_sim::eval::case::Label;

        use super::*;
        use crate::pairs::{B, case};

        let Pin::Replayable(pinned) = pin(&case("reported", Label::Distinct, &[B])) else {
            panic!("the case replays")
        };
        let world = Agent { world: 0 }.play(&pinned).world;
        assert_eq!(reports(&world), 1);
        let rows = world.operations();
        let [report] = &rows[..] else {
            panic!("one report: {rows:?}")
        };
        let store = world.ports().record_store;
        for state in [
            OperationState::Intended,
            OperationState::Dispatched,
            OperationState::Failed,
            OperationState::Unknown,
        ] {
            let stored = store.get(&Key::Operation(report.id));
            let stored = stored.expect("a store that answers");
            let version = stored.expect("the report's row").version();
            let mut changed = report.clone();
            changed.state = state;
            let put = Transaction::new().put(Record::Operation(changed), Expect::Version(version));
            store.commit(put).expect("the row is put");
            assert_eq!(reports(&world), 0, "{state:?}");
        }
    }

    #[test]
    #[should_panic(expected = "an unsettled call")]
    fn a_spend_with_a_hold_is_no_settled_reading() {
        use tod_core::ports::record_store::{Expect, Transaction};
        use tod_core::records::{Admit, CorrelationId, Hold};
        use tod_sim::eval::case::Label;

        use super::*;
        use crate::pairs::{B, case};

        let Pin::Replayable(pinned) = pin(&case("reported", Label::Distinct, &[B])) else {
            panic!("the case replays")
        };
        let world = Agent { world: 0 }.play(&pinned).world;
        let store = world.ports().record_store;
        let key = Key::Spend(world.triage.compartment.scope());
        let stored = store.get(&key).expect("a store that answers");
        let stored = stored.expect("the scope's spend");
        let Record::Spend(spend) = stored.record() else {
            panic!("a spend under a spend key")
        };
        let call = CorrelationId::mint(world.now(), 7).expect("an id");
        let hold = Hold::new(call, Cost::from_billionths(1), world.now());
        let Admit::Admitted(held) = spend.admit(Cost::from_billionths(u64::MAX), hold) else {
            panic!("the hold is admitted")
        };
        let put = Transaction::new().put(Record::Spend(held), Expect::Version(stored.version()));
        store.commit(put).expect("the row is put");
        settled(&world);
    }

    #[test]
    #[should_panic(expected = "the line is written")]
    fn a_flush_that_fails_behind_the_line_fails_the_reading() {
        let mut full: [u8; 0] = [];
        let mut out = std::io::BufWriter::new(&mut full[..]);
        super::read(&crate::pairs::pairs()[..1], &mut out);
    }
}
