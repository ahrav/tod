use std::{collections::BTreeMap, mem};

use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{
    CorrelationId, EventStatus, Operation, OperationId, OperationState, Task, TaskState, Trigger,
    WaitState,
};
use tod_kernel::PassKind;

use crate::peer::Ended;

use crate::draws::Drawn;
use crate::world::{DRIVE_BOUND, World};

/// `writes` identifies the operations whose payloads matched the expected report bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub task: TaskState,
    pub waits: Vec<(Trigger, WaitState)>,
    pub operations: Vec<(OperationId, OperationState)>,
    pub writes: Vec<OperationId>,
    pub submissions: Vec<Vec<u8>>,
}

/// One world with one delivery, whose session asks for a replay and then for a report.
pub struct Run<'a> {
    pub world: World,
    drawn: &'a Drawn,
    pushed: bool,
}

pub type States = (Option<TaskState>, Option<WaitState>, Option<OperationState>);

impl<'a> Run<'a> {
    pub fn new(seed: u64, drawn: &'a Drawn, at: &str) -> Self {
        let mut world = World::new(seed);
        world.at = at.into();
        world.hire();
        world.host_replays(drawn.script(), None);
        world.deliver(&drawn.envelope);
        let pushed = false;
        Self {
            world,
            drawn,
            pushed,
        }
    }

    /// Steps the worker until its store handle refuses a commit, or until it is idle with no job left to finish.
    pub fn drive(&mut self) {
        for _ in 0..DRIVE_BOUND {
            let idle = self.world.step() == PassKind::Idle;
            if self.world.store().killed() {
                return;
            }
            match self.job() {
                Some((job, WaitState::Open)) if idle => {
                    let again = mem::replace(&mut self.pushed, true);
                    let at = &self.world.at;
                    assert!(!again, "{at}: the job's result is owed a second time");
                    self.world.finish(job, "exited 1");
                }
                _ if idle => return,
                _ => {}
            }
        }
        let at = &self.world.at;
        panic!("{at}: the drive ends within {DRIVE_BOUND} passes");
    }

    pub fn restart(&mut self) {
        if let Some(task) = self.task() {
            self.world.past_the_lease(task.id);
        }
        let ends = Some(Ended::Stepped);
        self.world.host_replays(self.drawn.script(), ends);
        self.world.hire();
        self.drive();
    }

    pub fn task(&self) -> Option<Task> {
        self.world.task(self.world.stored(&self.drawn.key)?.task?)
    }

    pub fn job(&self) -> Option<(CorrelationId, WaitState)> {
        let waits = self.world.waits(self.task()?.id);
        waits
            .first()
            .map(|(wait, _)| (wait.correlation_id, wait.state))
    }

    pub fn judgment(&self) -> Option<Operation> {
        self.world.operations().into_iter().next()
    }

    pub fn states(&self) -> States {
        let wait = self.job().map(|(_, state)| state);
        let judgment = self.judgment().map(|row| row.state);
        (self.task().map(|task| task.state), wait, judgment)
    }

    pub fn outcome(&self) -> Outcome {
        let (world, task) = (&self.world, self.task().expect("a task"));
        let (job, _) = self.job().expect("a wait");
        let bundle = world.stored(&self.drawn.key).expect("the bundle's event");
        let completion = world.stored(&job.to_string()).expect("the completion");
        let at = &world.at;
        let events: BTreeMap<_, _> = world
            .store()
            .scan(RecordKind::Event)
            .unwrap()
            .into_iter()
            .map(|row| match row.into_record() {
                Record::Event(event) => (event.id, event.status),
                other => panic!("{at}: {other:?} under an event key"),
            })
            .collect();
        let expected = BTreeMap::from([
            (bundle.id, EventStatus::Handled),
            (completion.id, EventStatus::Handled),
        ]);
        assert_eq!(events, expected, "{at}: event identities and statuses");
        let report = self.drawn.reproduced(bundle.id, (job, completion.id, 1));
        let writes = world.writes();
        let payloads: Vec<_> = writes.iter().map(|write| write.payload()).collect();
        assert_eq!(payloads, [report.as_bytes()], "{at}: report bytes");
        let waits = world.waits(task.id).into_iter();
        let submits = world.submits().into_iter().filter(|submit| submit.reached);
        Outcome {
            task: task.state,
            waits: waits.map(|(wait, _)| (wait.trigger, wait.state)).collect(),
            operations: world
                .operations()
                .iter()
                .map(|row| (row.id, row.state))
                .collect(),
            writes: writes.iter().map(|write| write.operation_id()).collect(),
            submissions: submits
                .map(|submit| {
                    assert_eq!(submit.job, job, "{at}: submitted job");
                    submit.command
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draws::Failure;
    use crate::seed::Stream;
    use tod_core::ports::record_store::{Expect, Transaction};
    use tod_core::records::{ContentHash, DeliveryId, DeliveryKey, EventId};

    fn drawn() -> Drawn {
        let mut stream = Stream::new(1, "sweep outcome");
        let failure = Failure::draw(&mut stream);
        Drawn::said_new(&mut stream, &failure)
    }

    #[test]
    #[should_panic(expected = "event identities and statuses")]
    fn outcome_rejects_an_extra_handled_event() {
        let drawn = drawn();
        let mut run = Run::new(1, &drawn, "extra event");
        run.drive();
        let mut extra = run.world.stored(&drawn.key).unwrap();
        assert_eq!(extra.status, EventStatus::Handled);
        extra.id = EventId::mint(run.world.now(), 0).unwrap();
        extra.delivery_id = DeliveryId::new(
            run.world.triage.source.clone(),
            DeliveryKey::new("extra").unwrap(),
        );
        let extra = Transaction::new().put(Record::Event(extra), Expect::Absent);
        run.world.store().commit(extra).unwrap();
        run.outcome();
    }

    #[test]
    #[should_panic(expected = "report bytes")]
    fn outcome_rejects_a_literal_job_label_in_the_report() {
        let drawn = drawn();
        let mut clean = Run::new(1, &drawn, "clean report");
        clean.drive();
        let job = clean.job().unwrap().0;
        let [write] = &clean.world.writes()[..] else {
            panic!("one report")
        };
        let field = format!(r#""job":"{job}""#);
        let report = std::str::from_utf8(write.payload()).unwrap();
        assert_eq!(report.matches(&field).count(), 1);
        let wrong = report.replacen(&field, r#""job":"the job""#, 1);
        let mut operation = clean.judgment().unwrap();
        operation.payload_hash = ContentHash::of(wrong.as_bytes());
        let mut run = Run::new(1, &drawn, "literal job label");
        run.world
            .ports()
            .destination
            .deliver(&operation, wrong.as_bytes())
            .unwrap();
        run.drive();
        assert_eq!(run.world.writes()[0].payload(), wrong.as_bytes());
        run.outcome();
    }
}
