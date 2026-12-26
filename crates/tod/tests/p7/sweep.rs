use tod::triage::route::route;
use tod_core::records::{
    CorrelationId, DeliveryKey, Event, EventStatus, Operation, OperationId, OperationState, Task,
    TaskState, Timestamp, Trigger, WaitState,
};
use tod_kernel::PassKind;

use tod::peer::Ended;

use crate::draws::Drawn;
use crate::world::World;

const PASS_BOUND: usize = 1_000;

/// The rows and the writes that a kill must leave as an unkilled run leaves them. A minted id in a payload reads as
/// the row that it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub task: TaskState,
    pub events: Vec<(&'static str, EventStatus)>,
    pub waits: Vec<(Trigger, WaitState)>,
    pub operations: Vec<(OperationId, OperationState)>,
    pub writes: Vec<(OperationId, String)>,
    pub submissions: Vec<(&'static str, Vec<u8>)>,
}

/// One world with one delivery, whose session asks for a replay and then for a report.
pub struct Run<'a> {
    pub world: World,
    drawn: &'a Drawn,
    finished: bool,
}

impl<'a> Run<'a> {
    pub fn new(seed: u64, drawn: &'a Drawn) -> Self {
        let mut world = World::new(seed);
        world.hire();
        world.host_replays(drawn.script(), None);
        world.push(route(drawn.envelope.as_bytes()).expect("a route"));
        Self {
            world,
            drawn,
            finished: false,
        }
    }

    /// Steps the worker until its store handle refuses a commit, or until it is idle with no job left to finish.
    /// Each run finishes the job of its open wait once.
    pub fn drive(&mut self) {
        for _ in 0..PASS_BOUND {
            let idle = self.world.step() == PassKind::Idle;
            if self.world.store().killed() {
                return;
            }
            match self.job().filter(|_| !self.finished) {
                Some((job, WaitState::Open)) if idle => {
                    self.world.finish(job, "exited 1");
                    self.finished = true;
                }
                _ if idle => return,
                _ => {}
            }
        }
        panic!("the drive ends within {PASS_BOUND} passes");
    }

    pub fn restart(&mut self) {
        let expiry = self.task().and_then(|task| task.lease_expires_at);
        if let Some(expiry) = expiry {
            let behind = Timestamp::from_millis(expiry.as_millis() + 1);
            self.world.set_clock(behind);
        }
        let ends = Some(Ended::Stepped);
        self.world.host_replays(self.drawn.script(), ends);
        self.world.hire();
        self.drive();
    }

    fn stored(&self, key: &str) -> Option<Event> {
        let key = DeliveryKey::new(key).expect("a key");
        self.world.event(&self.world.triage, &key)
    }

    pub fn task(&self) -> Option<Task> {
        let task = self.stored(&self.drawn.key)?.task?;
        self.world.tasks().into_iter().find(|row| row.id == task)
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

    pub fn outcome(&self) -> Outcome {
        let (world, task) = (&self.world, self.task().expect("a task"));
        let (job, _) = self.job().expect("a wait");
        let bundle = self.stored(&self.drawn.key).expect("the bundle's event");
        let completion = self.stored(&job.to_string()).expect("the completion");
        let named = |payload: &[u8]| {
            let text = String::from_utf8(payload.to_vec()).expect("a text");
            text.replace(&bundle.id.to_string(), "the bundle's event")
                .replace(&completion.id.to_string(), "the completion")
                .replace(&job.to_string(), "the job")
        };
        let waits = world.waits(task.id).into_iter();
        let submits = world.submits().into_iter().filter(|submit| submit.reached);
        Outcome {
            task: task.state,
            events: vec![
                ("the bundle's event", bundle.status),
                ("the completion", completion.status),
            ],
            waits: waits.map(|(wait, _)| (wait.trigger, wait.state)).collect(),
            operations: world
                .operations()
                .iter()
                .map(|row| (row.id, row.state))
                .collect(),
            writes: world
                .writes()
                .iter()
                .map(|write| (write.operation_id(), named(write.payload())))
                .collect(),
            submissions: submits
                .map(|submit| {
                    let of = if submit.job == job {
                        "the job"
                    } else {
                        "another job"
                    };
                    (of, submit.command)
                })
                .collect(),
        }
    }
}
