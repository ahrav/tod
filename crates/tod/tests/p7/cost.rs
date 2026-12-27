use std::io::Write;

use tod::cost_line;
use tod_core::ports::record_store::Record;
use tod_core::records::{Cost, EffectKind, Key, Operation, OperationId, OperationState};
use tod_sim::eval::case::{Case, Pin, pin};

use crate::version::Agent;
use crate::world::{World, private_destination};

pub fn read<'a>(cases: impl IntoIterator<Item = &'a Case>, out: &mut impl Write) {
    let agent = Agent { world: 0 };
    let (mut spend, mut count) = (Cost::from_billionths(0), 0);
    for case in cases {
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
        Some(Record::Spend(spend)) => spend.settled,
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
