use std::mem;

use tod_core::records::{
    CorrelationId, EventStatus, Operation, OperationId, OperationState, Task, TaskState, Trigger,
    WaitState,
};
use tod_kernel::PassKind;

use crate::peer::Ended;

use crate::draws::Drawn;
use crate::world::{DRIVE_BOUND, World};

/// The rows and the writes that a kill must leave as an unkilled run leaves them. A minted id in a payload reads as
/// the row that it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub task: TaskState,
    pub events: Vec<(&'static str, EventStatus)>,
    pub waits: Vec<(Trigger, WaitState)>,
    pub operations: Vec<(OperationId, OperationState)>,
    pub writes: Vec<(OperationId, String)>,
    pub submissions: Vec<(String, Vec<u8>)>,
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
                .map(|submit| (named(submit.job.to_string().as_bytes()), submit.command))
                .collect(),
        }
    }
}
