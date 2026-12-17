//! During a waking pass over `ChildRunner`, the task's cancellation commits before the checkpoint entry does.

#![cfg(target_os = "linux")]

#[path = "support/peer.rs"]
mod peer;
#[allow(
    dead_code,
    reason = "the cases here use a part of the wired world's support"
)]
#[path = "support/world.rs"]
mod world;

mod window {
    use std::fs;
    use std::io::Write as _;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    use tod_core::port_error::PortError;
    use tod_core::ports::record_store::{
        CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, RecordKind, RecordStore,
        Transaction, Versioned,
    };
    use tod_core::records::{
        CorrelationId, DeliveryId, EventId, Key, SourceId, TaskId, TaskState, Timestamp, WorkerId,
    };
    use tod_core::run::{RunReply, RunRequest};
    use tod_core::verbs::{LEASE_TERM_MS, ToolRequest};
    use tod_kernel::{EndCause, Kernel, PassKind};

    use crate::peer::{self, GRACE, PACE, Part, Peer};
    use crate::world::{self, START, Shape, Wired, World};

    const CASE: &str = "window::a_run_started_behind_a_cancel_spends_nothing";
    const ROLE: &str = "window-";
    const MARKS: &str = "TOD_WINDOW_MARKS";
    const STEP_MS: u64 = 100;
    const PASSES: u32 = 2_000;
    const ASKS: [&str; 5] = ["wake", "model", "effect", "tool", "none"];

    struct Cancelling {
        inner: Arc<dyn RecordStore>,
        armed: AtomicBool,
        kernel: Kernel,
        task: TaskId,
    }

    impl RecordStore for Cancelling {
        fn max_version(&self) -> u64 {
            self.inner.max_version()
        }

        fn now(&self) -> Result<Timestamp, PortError> {
            self.inner.now()
        }

        fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
            self.inner.get(key)
        }

        fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
            self.inner.scan(kind)
        }

        fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
            self.inner.event_by_delivery(delivery)
        }

        fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
            self.inner.pending_event_summary(source)
        }

        fn pending_events_by_correlation(
            &self,
            correlation: CorrelationId,
            after: Option<EventId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner
                .pending_events_by_correlation(correlation, after, limit)
        }

        fn open_waits_of_task(
            &self,
            task: TaskId,
            after: Option<CorrelationId>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.open_waits_of_task(task, after, limit)
        }

        fn records_with(
            &self,
            entry: &IndexEntry,
            after: Option<&Key>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_with(entry, after, limit)
        }

        fn records_due(
            &self,
            index: DueIndex,
            through: Timestamp,
            after: Option<&(Timestamp, Key)>,
            limit: PageLimit,
        ) -> Result<Vec<Versioned>, PortError> {
            self.inner.records_due(index, through, after, limit)
        }

        fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
            if self.armed.swap(false, Ordering::SeqCst) {
                let cancelled = self.kernel.cancel_task(self.task);
                assert_eq!(cancelled, Ok(()), "the cancel inside the waking pass");
            }
            self.inner.commit(transaction)
        }
    }

    fn mark(text: &str) {
        let Some(path) = std::env::var_os(MARKS) else {
            return;
        };
        if let Ok(mut file) = fs::File::options().append(true).create(true).open(path) {
            let _ = file.write_all(text.as_bytes());
        }
    }

    fn roles(role: &str, seed: u64) -> Part {
        let Some(ask) = role.strip_prefix(ROLE) else {
            return world::role(role, seed).unwrap_or_else(|| panic!("no role is named {role}"));
        };
        let shape = Shape::of(seed);
        let request = match ask {
            "wake" => Some(RunRequest::WakeContext),
            "model" => Some(RunRequest::ModelCall(shape.model)),
            "effect" => Some(RunRequest::RequestEffect(world::effect(seed))),
            "tool" => Some(RunRequest::RunTool(ToolRequest::new(shape.tool))),
            _ => None,
        };
        Part::Peer(Box::new(move |peer: &mut Peer| {
            mark("s");
            let Some(request) = request else {
                loop {
                    thread::sleep(PACE);
                    mark("t");
                }
            };
            peer.send(&request);
            let refused = |reply: &RunReply| matches!(reply, RunReply::Refused(_));
            match peer.reply() {
                Some(reply) if refused(&reply) => mark("r"),
                Some(_) => mark("a"),
                None => mark("x"),
            }
        }))
    }

    struct Row {
        cancelled: bool,
        end: EndCause,
        waited: u64,
        passes: u32,
        spent: [usize; 4],
        marks: String,
    }

    fn row(ask: &str, cancel: bool) -> Row {
        let seed = peer::seed();
        let world = World::new(seed, &["window".to_owned()]);
        let task = world.tasks[0].1;
        let side = world.ports.worker();
        let at = Timestamp::from_millis(START);
        side.clock().set(at);
        let canceller = WorkerId::mint(at, 3).expect("a time inside the id range");
        let store = Arc::new(Cancelling {
            inner: world.store.clone(),
            armed: AtomicBool::new(false),
            kernel: Kernel::new(side.ports(), canceller),
            task,
        });
        let mut ports = world.host_ports();
        ports.record_store = store.clone();
        let name = format!("tod-window-{}-{ask}-{cancel}", std::process::id());
        let marks: PathBuf = std::env::temp_dir().join(name);
        let _ = fs::remove_file(&marks);
        let launch = peer::launch(CASE, &format!("{ROLE}{ask}"), seed, GRACE)
            .env(MARKS, marks.display().to_string());
        let mut wired = Wired::over(world, launch, ports, world::limits());
        let mut did = wired.pass();
        for _ in 0..PASSES {
            if did != PassKind::Idle {
                break;
            }
            did = wired.pass();
        }
        assert_eq!(did, PassKind::Claimed, "the seeking pass claims the task");
        store.armed.store(cancel, Ordering::SeqCst);
        let started = wired.pass();
        assert_eq!(started, PassKind::Started, "the waking pass starts its run");
        let cancelled = wired.world.task(task).state == TaskState::Cancelled;
        let from = wired.world.now();
        let step = if ask == "none" { STEP_MS } else { 0 };
        let mut passes = 0;
        let end = loop {
            passes += 1;
            assert!(
                passes < PASSES,
                "the run of {ask} ends inside {PASSES} passes"
            );
            if let PassKind::Ended(cause) = wired.pass() {
                break cause;
            }
            let next = Timestamp::from_millis(wired.world.now() + step);
            wired.world.observer().set(next);
            thread::sleep(PACE);
        };
        let waited = wired.world.now() - from;
        let host = &wired.world.ports;
        let to = world::tracker();
        let spent = [
            host.model_access().calls().len(),
            host.sandbox().submitted().len(),
            host.destination().writes(&to).len(),
            host.destination().sends(&to).len(),
        ];
        drop(wired);
        let read = fs::read_to_string(&marks).unwrap_or_default();
        let _ = fs::remove_file(&marks);
        let ticks = read.matches('t').count();
        let marks = format!("{} and {ticks} ticks", read.replace('t', ""));
        Row {
            cancelled,
            end,
            waited,
            passes,
            spent,
            marks,
        }
    }

    fn line(ask: &str, row: &Row) -> String {
        let [model, jobs, writes, sends] = row.spent;
        format!(
            "cancel_window: first request {ask}, task cancelled {}: the run ends {:?} behind {} passes and \
             {} ms of the store's clock; model calls {model}, jobs {jobs}, writes {writes}, sends {sends}; \
             the peer's marks: {}",
            row.cancelled, row.end, row.passes, row.waited, row.marks
        )
    }

    #[test]
    fn a_run_started_behind_a_cancel_spends_nothing() {
        peer::play(roles);
        for ask in ASKS {
            if ask != "none" {
                let live = row(ask, false);
                eprintln!("{}", line(ask, &live));
                assert!(!live.cancelled, "the control's task stays live");
                let spent = match ask {
                    "model" => [1, 0, 0, 0],
                    "tool" => [0, 1, 0, 0],
                    "effect" => [0, 0, 1, 1],
                    _ => [0; 4],
                };
                assert_eq!(live.spent, spent, "the live run's {ask} is served");
            }
            let dead = row(ask, true);
            eprintln!("{}", line(ask, &dead));
            assert!(
                dead.cancelled,
                "the task stands cancelled behind the started pass"
            );
            assert_eq!(
                dead.spent, [0; 4],
                "the run of a cancelled task spends nothing"
            );
            let end = match ask {
                "wake" => EndCause::PeerGone,
                "effect" => EndCause::LeaseLost,
                _ => EndCause::Cancelled,
            };
            assert_eq!(
                dead.end, end,
                "the end of the run whose first request is {ask}"
            );
            if ask == "none" {
                let due = LEASE_TERM_MS / 3;
                let inside = (due..=due + STEP_MS).contains(&dead.waited);
                assert!(
                    inside,
                    "the renewal ends the run {} ms behind its start",
                    dead.waited
                );
            }
        }
    }
}

mod start {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use tod_core::port_error::{PortError, PortErrorKind};
    use tod_core::ports::record_store::{Record, RecordKind};
    use tod_core::ports::runner::{RunPoll, Runner, Submitted};
    use tod_core::records::{
        AlertKind, ContentHash, CorrelationId, Key, OperationState, PayloadRef, TaskId, TaskState,
        Timestamp, WorkerId,
    };
    use tod_core::run::RunReply;
    use tod_core::trace::TraceLabel;
    use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND};
    use tod_kernel::{EndCause, Kernel, PassKind, Worker};
    use tod_runner_child::Launch;

    use crate::peer;
    use crate::world::{self, START, Wired, World};

    fn checkpoints(world: &World, task: TaskId) -> Vec<ContentHash> {
        let kind = TraceLabel::Checkpoint.kind();
        let rows = world.rows(RecordKind::TraceEntry).into_iter();
        let own = rows.filter_map(|row| match row {
            Record::TraceEntry(entry) if entry.task == task && entry.kind == kind => {
                match entry.payload_ref {
                    PayloadRef::Stored(hash) => Some(hash),
                    PayloadRef::Fetchable { .. } => None,
                }
            }
            _ => None,
        });
        own.collect()
    }

    struct Fixed(Result<Submitted, PortErrorKind>);

    fn none<T>() -> Result<T, PortError> {
        Err(PortError::new(PortErrorKind::Refused, "no run"))
    }

    impl Runner for Fixed {
        fn submit(&self, _: CorrelationId, _: TaskId) -> Result<Submitted, PortError> {
            self.0
                .map_err(|kind| PortError::new(kind, "the fixed answer"))
        }

        fn poll(&self, _: CorrelationId, _: TaskId) -> Result<RunPoll, PortError> {
            none()
        }

        fn answer(
            &self,
            _: CorrelationId,
            _: TaskId,
            _: u64,
            _: RunReply,
        ) -> Result<(), PortError> {
            none()
        }

        fn stop(&self, _: CorrelationId, _: TaskId) -> Result<(), PortError> {
            none()
        }
    }

    #[test]
    fn a_first_submit_refused_or_answered_duplicate_leaves_a_checkpoint() {
        let answers = [
            Err(PortErrorKind::Unavailable),
            Err(PortErrorKind::Refused),
            Ok(Submitted::Duplicate),
        ];
        for answer in answers {
            let world = World::new(peer::seed(), &["fixed".to_owned()]);
            let task = world.tasks[0].1;
            let sources = vec![world.source.clone()];
            let runner = Arc::new(Fixed(answer));
            let worker = Worker::new(world.host_ports(), runner, sources, world::limits());
            let mut worker = worker.expect("a worker");
            let claimed = (0..4).any(|_| worker.pass().did == PassKind::Claimed);
            assert!(claimed, "a seeking pass claims the task");
            let woke = worker.pass().did;
            let stored = checkpoints(&world, task).len();
            eprintln!(
                "refused_start: a first submit answered {answer:?}: the wake answers {woke:?}; checkpoint entries {stored}"
            );
            assert_eq!(woke, PassKind::Ended(EndCause::NotStarted));
            assert_eq!(stored, 1, "the ended wake stored one checkpoint entry");
        }
    }

    #[test]
    fn a_child_that_cannot_start_leaves_a_checkpoint_behind_each_ended_wake() {
        let world = World::new(peer::seed(), &["start".to_owned()]);
        let task = world.tasks[0].1;
        let mut wired = Wired::new(world, Launch::new("/nonexistent/tod-peer"));
        let mut wakes = 0;
        while (0..4).any(|_| wired.pass() == PassKind::Claimed) {
            let before = checkpoints(&wired.world, task).len();
            let woke = wired.pass();
            let after = checkpoints(&wired.world, task).len();
            wakes += 1;
            eprintln!("refused_start: wake {wakes} answers {woke:?}; checkpoint entries {after}");
            assert_eq!(woke, PassKind::Ended(EndCause::NotStarted));
            assert_eq!(
                after,
                before + 1,
                "the ended wake stored one checkpoint entry"
            );
            wired.world.expire(task);
        }
        let held = wired.world.task(task);
        assert_eq!(
            wakes, RESTART_BOUND,
            "each grant up to the restart bound woke"
        );
        assert_eq!(held.grants_since_step, RESTART_BOUND);
        assert_eq!(held.state, TaskState::Running);
        let stored = checkpoints(&wired.world, task);
        let blobs: BTreeSet<ContentHash> = stored.iter().copied().collect();
        eprintln!(
            "refused_start: {} checkpoint entries name {} distinct blobs",
            stored.len(),
            blobs.len()
        );
        assert_eq!(stored.len(), wakes as usize);
        assert_eq!(
            blobs.len(),
            1,
            "the entries of an unchanged task name one blob"
        );
    }

    #[test]
    fn a_held_write_of_a_cancelled_task_stays_unconfirmed() {
        let seed = peer::seed();
        let world = World::new(seed, &["held".to_owned()]);
        let task = world.tasks[0].1;
        let side = world.ports.worker();
        let at = Timestamp::from_millis(START);
        side.clock().set(at);
        let id = WorkerId::mint(at, 3).expect("a time inside the id range");
        let kernel = Kernel::new(side.ports(), id);
        let lease = kernel.claim(task).expect("a grant");
        let operation = kernel
            .request_effect(&lease, world::effect(seed))
            .expect("an intent");
        world.ports.destination().lose_next_response();
        let sent = kernel.dispatch(&lease, operation);
        assert_eq!(sent, Ok(OperationState::Unknown));
        assert_eq!(kernel.cancel_task(task), Ok(()));
        let stored = |world: &World| match world.row(&Key::Operation(operation)) {
            Some(Record::Operation(row)) => (row.state, row.receipt.is_some()),
            other => panic!("the operation's row reads {other:?}"),
        };
        let held = |world: &World| {
            let writes = world.ports.destination().writes(&world::tracker());
            writes.iter().any(|write| write.operation_id() == operation)
        };
        assert_eq!(stored(&world), (OperationState::Unknown, false));
        assert!(held(&world), "the destination holds the write");
        let mut wired = Wired::new(world, Launch::new("/nonexistent/tod-peer"));
        let from = wired.world.now();
        for _ in 0..64 {
            assert_eq!(wired.pass(), PassKind::Idle, "no pass claims the task");
            let next = Timestamp::from_millis(wired.world.now() + LEASE_TERM_MS);
            wired.world.observer().set(next);
        }
        let (state, receipt) = stored(&wired.world);
        let waited = wired.world.now() - from;
        eprintln!(
            "held_write: behind 64 passes and {waited} ms the operation stands {state:?}, receipt \
             stored: {receipt}, write held: {}",
            held(&wired.world)
        );
        assert_eq!((state, receipt), (OperationState::Unknown, false));
        assert!(held(&wired.world), "the destination still holds the write");
        let status = kernel.status().expect("a status");
        let kinds: Vec<AlertKind> = status.alerts.iter().map(|row| row.alert.kind()).collect();
        eprintln!("held_write: status lists the alerts {kinds:?}");
        let of_intake =
            |kind: &AlertKind| matches!(kind, AlertKind::StaleIntake | AlertKind::OldWork);
        assert!(kinds.iter().all(of_intake), "status names the source alone");
        assert_eq!(kernel.reconcile(operation), Ok(OperationState::Confirmed));
        assert_eq!(stored(&wired.world), (OperationState::Confirmed, true));
    }
}
