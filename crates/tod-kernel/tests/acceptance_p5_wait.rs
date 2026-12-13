//! While a wait that its run stored stands open, a run reads and plans only, within one budget. The worker runs
//! over the scripted runner and the core's in-memory adapters.

#[path = "support/script.rs"]
mod script;
mod support;

mod acceptance {
    mod p5 {
        use std::collections::VecDeque;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        use tod_core::port_error::PortError;
        use tod_core::ports::blob_store::BlobStore;

        use tod_core::ports::model_access::{ModelAccess, ModelError, ModelFault, ModelRecovery};
        use tod_core::ports::record_store::{PageLimit, Record, RecordStore, Versioned};
        use tod_core::ports::runner::{InMemoryRunner, PeerMove, RunEvent, ScriptedPeer};
        use tod_core::ports::sandbox::{COMMAND_V1, Submission};
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::records::{
            Budget, CompartmentId, ContentHash, CorrelationId, Cost, EffectKind,
            InstructionVersion, Key, ModelVersion, Statement, TaskId, TaskState, Timestamp,
            WaitState,
        };
        use tod_core::run::{RunRefusal, RunReply, RunRequest};
        use tod_core::verbs::{EffectRequest, ModelPolicy, Question, Step, StepEnd, ToolRequest};
        use tod_kernel::{DenialKind, EndCause, KernelError, PassKind, RunLimits, Turn, Worker};

        use crate::support::{
            Call, NoScan, Rig, START, Stream, arrival, locked, snapshot, tod_seed, tracker, wait_on,
        };

        const LONG: u64 = 600_000;
        const ROUTES: [Route; 4] = [Route::Register, Route::Step, Route::Tool, Route::Ask];

        /// The four requests that store a wait.
        #[derive(Debug, Clone, Copy)]
        enum Route {
            Register,
            Step,
            Tool,
            Ask,
        }

        /// A peer that asks its listed requests in order and then exits.
        struct Listed(VecDeque<RunRequest>);

        impl ScriptedPeer for Listed {
            fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
                self.0.pop_front().map_or(PeerMove::Exit, PeerMove::Ask)
            }
        }

        /// Everything a quiet request leaves equal: the store, the destination's log, the sandbox's
        /// submissions and the count of calls the stand-in sent.
        #[derive(Debug, PartialEq, Eq)]
        struct Seen {
            rows: Vec<Versioned>,
            sent: Vec<Call>,
            submitted: Vec<Submission>,
            calls: usize,
            puts: usize,
        }

        /// Counts the blob puts of the worker's kernel and forwards every call.
        struct Puts {
            inner: Arc<dyn BlobStore>,
            count: AtomicUsize,
        }

        impl BlobStore for Puts {
            fn put(
                &self,
                compartment: CompartmentId,
                bytes: &[u8],
            ) -> Result<ContentHash, PortError> {
                self.count.fetch_add(1, Ordering::SeqCst);
                self.inner.put(compartment, bytes)
            }

            fn get(
                &self,
                compartment: CompartmentId,
                hash: &ContentHash,
            ) -> Result<Option<Vec<u8>>, PortError> {
                self.inner.get(compartment, hash)
            }
        }

        /// One task's runs over a worker with a model policy and a wait budget, in the rig's scope with a cap
        /// that admits every call of the case.
        struct World {
            rig: Rig,
            runner: Arc<InMemoryRunner>,
            peers: Arc<Mutex<VecDeque<Vec<RunRequest>>>>,
            worker: Worker,
            puts: Arc<Puts>,
            policy: ModelPolicy,
            task: TaskId,
            draws: Stream,
        }

        fn policy(draws: &mut Stream) -> ModelPolicy {
            let model = ModelVersion::new(&format!("model-{}", draws.between(1, 9))).unwrap();
            let rules = InstructionVersion::new("rules-1").unwrap();
            let len = usize::try_from(draws.between(4, 40)).unwrap();
            let max_output = u32::try_from(draws.between(33, 64)).unwrap();
            ModelPolicy::new(model, rules, vec![b'r'; len], max_output)
        }

        impl World {
            /// A fresh world of `seed`: the same seed draws the same policy, task and bytes in every world.
            fn new(seed: u64, budget: Cost) -> Self {
                let mut draws = Stream::new(seed, "wait-budget");
                let rig = Rig::new();
                let mut scope = rig.scope_record(rig.scope, None, &[rig.scope]);
                scope.budget = Budget::capped_at(Cost::from_billionths(u64::MAX / 4));
                rig.put(Record::Scope(scope));
                let event = rig.take_in(arrival("goal"));
                let task = rig.kernel.bind(event).unwrap().expect("a new task");
                let own: InMemoryPorts = rig.ports.worker();
                own.clock().set(rig.at());
                let mut ports = own.ports();
                ports.record_store = NoScan::over(rig.worker_store());
                ports.destination = rig.destination.clone();
                let puts = Arc::new(Puts {
                    inner: ports.blob_store.clone(),
                    count: AtomicUsize::new(0),
                });
                ports.blob_store = puts.clone();
                let runner = Arc::new(InMemoryRunner::default());
                let peers: Arc<Mutex<VecDeque<Vec<RunRequest>>>> = Arc::default();
                let queued = peers.clone();
                runner.on_submit(Box::new(move |_| {
                    let listed = locked(&queued).pop_front().unwrap_or_default();
                    Box::new(Listed(listed.into())) as Box<dyn ScriptedPeer>
                }));
                let policy = policy(&mut draws);
                let limits = RunLimits::new(64, LONG, PageLimit::MAX);
                let sources = vec![rig.source.clone()];
                let worker = Worker::new(ports, runner.clone(), sources, limits).unwrap();
                let worker = worker.with_model(policy.clone(), budget);
                Self {
                    rig,
                    runner,
                    peers,
                    worker,
                    puts,
                    policy,
                    task,
                    draws,
                }
            }

            /// Queues the requests of the next run, then claims the task and starts that run.
            fn start(&mut self, requests: Vec<RunRequest>) {
                locked(&self.peers).push_back(requests);
                assert_eq!(self.worker.pass().did, PassKind::Claimed);
                assert_eq!(self.worker.pass().did, PassKind::Started);
            }

            fn relayed(&mut self) -> Turn {
                match self.worker.pass().did {
                    PassKind::Relayed(turn) => turn,
                    other => panic!("the pass relays a request: {other:?}"),
                }
            }

            fn ended(&mut self) -> EndCause {
                match self.worker.pass().did {
                    PassKind::Ended(cause) => cause,
                    other => panic!("the pass ends the run: {other:?}"),
                }
            }

            /// The reply to the latest answered request of the latest run.
            fn reply(&self) -> RunReply {
                let run = *self.runner.runs().last().expect("an accepted run");
                let log = self.runner.log(run);
                let last = log.into_iter().rev().find_map(|event| match event {
                    RunEvent::Answered(_, reply) => Some(reply),
                    _ => None,
                });
                last.expect("an answered request")
            }

            fn seen(&self) -> Seen {
                Seen {
                    rows: snapshot(self.rig.observer()),
                    sent: self.rig.destination.log(),
                    submitted: self.rig.ports.sandbox().submitted(),
                    calls: self.rig.ports.model_access().calls().len(),
                    puts: self.puts.count.load(Ordering::SeqCst),
                }
            }

            /// Relays one request that the wait rule refuses as quiet, with everything in `Seen` equal across it.
            #[track_caller]
            fn quiet(&mut self, what: &str) {
                let before = self.seen();
                let turn = self.relayed();
                assert_eq!(
                    turn.refused, None,
                    "{what}: the relay refuses before any verb"
                );
                assert_eq!(self.reply(), RunReply::Refused(RunRefusal::Quiet), "{what}");
                assert_eq!(
                    self.seen(),
                    before,
                    "{what}: a quiet request changes nothing"
                );
            }

            /// Relays one request that passes, and returns its reply.
            #[track_caller]
            fn passes(&mut self, what: &str) -> RunReply {
                let turn = self.relayed();
                assert_eq!(turn.refused, None, "{what}: no verb refused it");
                let reply = self.reply();
                assert!(!matches!(reply, RunReply::Refused(_)), "{what}: {reply:?}");
                reply
            }

            fn bytes(&mut self, low: u64, high: u64) -> Vec<u8> {
                let len = self.draws.between(low, high);
                (0..len).map(|_| self.draws.draw() as u8).collect()
            }

            fn model_call(&mut self) -> RunRequest {
                RunRequest::ModelCall(self.bytes(1, 24))
            }

            fn effect(&mut self, kind: &str) -> EffectRequest {
                let kind = EffectKind::new(kind).unwrap();
                EffectRequest::new(kind, tracker(), self.bytes(1, 16))
            }

            /// The request of `route` that stores a wait, and the wait's id where the request names it.
            fn store(&mut self, route: Route) -> (RunRequest, Option<CorrelationId>) {
                let deadline = START + LONG;
                match route {
                    Route::Register => {
                        let id = self.rig.correlation();
                        (RunRequest::RegisterWait(wait_on(id, deadline)), Some(id))
                    }
                    Route::Step => {
                        let id = self.rig.correlation();
                        let wait = wait_on(id, deadline);
                        let step = Step::new(vec![], vec![wait], vec![], StepEnd::Continue);
                        (RunRequest::CommitStep(step), Some(id))
                    }
                    Route::Tool => (RunRequest::RunTool(self.tool()), None),
                    Route::Ask => (RunRequest::AskPerson(question()), None),
                }
            }

            fn tool(&mut self) -> ToolRequest {
                ToolRequest::new([vec![COMMAND_V1], self.bytes(1, 8)].concat())
            }

            /// Relays the request that stores the run's first wait and returns the wait's id, stored `Open`.
            #[track_caller]
            fn stored(&mut self, route: Route, named: Option<CorrelationId>) -> CorrelationId {
                let reply = self.passes("the request that stores a wait");
                let id = match (named, reply) {
                    (Some(id), RunReply::Wait(WaitState::Open) | RunReply::Stepped) => id,
                    (None, RunReply::Correlation(id)) => id,
                    (_, other) => panic!("{route:?} stores a wait: {other:?}"),
                };
                assert_eq!(self.rig.wait(id).state, WaitState::Open, "{route:?}");
                id
            }

            /// Delivers the completion of the wait `id` through the rig's source and runs the worker's take-in,
            /// which settles the wait.
            fn settle(&mut self, id: CorrelationId, route: Route) {
                let arrival = match route {
                    Route::Tool => self.rig.ports.sandbox().finish(id, b"done"),
                    _ => arrival(&format!("answer-{}", self.draws.draw())).with_correlation_id(id),
                };
                self.rig.ports.intake().push(&self.rig.source, arrival);
                let done = self.worker.take_in();
                assert_eq!(done.settled, 1, "the take-in settles the wait: {done:?}");
                assert_ne!(self.rig.wait(id).state, WaitState::Open);
            }

            /// Moves the store's clock 1 ms past the task's lease expiry, so the task is listed again.
            fn past_expiry(&self) {
                let (task, _) = self.rig.task(self.task);
                assert_eq!(task.state, TaskState::Running);
                let expiry = task.lease_expires_at.expect("a leased task").as_millis();
                self.rig.observer().set(Timestamp::from_millis(expiry + 1));
            }

            /// The quote of each call the stand-in sent, from its prompt's length.
            fn quotes(&self) -> Vec<Cost> {
                let model = self.rig.ports.model_access();
                let sent = model.calls().into_iter();
                let len = |prompt: &[u8]| prompt.len() as u64;
                sent.map(|call| {
                    model.quote(
                        &self.policy.model,
                        len(&call.prompt),
                        self.policy.max_output,
                    )
                })
                .collect()
            }

            /// What the scope's spend row holds as settled, zero for an absent row.
            fn settled(&self) -> u64 {
                let row = self
                    .rig
                    .observer()
                    .get(&Key::Spend(self.rig.scope))
                    .unwrap();
                match row.map(Versioned::into_record) {
                    None => 0,
                    Some(Record::Spend(spend)) => spend.settled.billionths(),
                    Some(other) => panic!("{other:?} under a spend key"),
                }
            }
        }

        fn question() -> Question {
            Question::new(Statement::new("which branch?").unwrap())
        }

        fn cost(billionths: u64) -> Cost {
            Cost::from_billionths(billionths)
        }

        /// Legs (i) and (ii): with the budget zero a model call under the run's open wait is quiet, the state
        /// stays, so an effect and a read pass; a wait that an earlier run stored, still `Open`, quiets nothing in
        /// the next run, which names that wait again and stays free of the rule.
        fn zero_budget(seed: u64, route: Route) {
            let mut world = World::new(seed, cost(0));
            let (store, named) = world.store(route);
            let call = world.model_call();
            let effect = RunRequest::RequestEffect(world.effect("send"));
            let read = RunRequest::Read(Key::Task(world.task));
            world.start(vec![store, call, effect, read]);
            let id = world.stored(route, named);
            world.quiet(&format!(
                "{route:?} (i): a model call under the zero budget"
            ));
            let sent = world.passes("(i): an effect behind a call the limit refused");
            assert!(matches!(sent, RunReply::Effect(..)), "{sent:?}");
            let read = world.passes("(i): a read");
            assert!(
                matches!(read, RunReply::Record(Record::Task(_))),
                "{read:?}"
            );
            assert_eq!(world.ended(), EndCause::PeerGone);

            world.past_expiry();
            let again = RunRequest::RegisterWait(wait_on(id, START + LONG));
            let later = world.model_call();
            world.start(vec![again, later]);
            world.relayed();
            let answer = world.passes(&format!("{route:?} (ii): the next run's model call"));
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            assert_eq!(
                world.rig.wait(id).state,
                WaitState::Open,
                "the earlier wait stays open"
            );
        }

        /// The calls of the twin and the budgeted world up to the third under the wait: one call before the
        /// wait, the request that stores it, then three calls. Both worlds draw them in this order.
        fn opening(world: &mut World, route: Route) -> (Vec<RunRequest>, Option<CorrelationId>) {
            let before = world.model_call();
            let (store, named) = world.store(route);
            let calls = vec![world.model_call(), world.model_call(), world.model_call()];
            ([vec![before, store], calls].concat(), named)
        }

        /// The twin of the budgeted world, with a budget no call reaches: the quotes of its three model calls
        /// under the open wait and the charges of the first two. Its run then parks in read and plan.
        fn twin(seed: u64, route: Route) -> (Vec<u64>, Vec<u64>) {
            let mut world = World::new(seed, cost(u64::MAX));
            let (opening, named) = opening(&mut world, route);
            let park = Step::new(vec![], vec![], vec![], StepEnd::Park);
            world.start([opening, vec![RunRequest::CommitStep(park)]].concat());
            world.passes("the call before the wait");
            world.stored(route, named);
            let mut charges = Vec::new();
            let mut before = world.settled();
            for n in 1..=3 {
                let answer = world.passes(&format!("twin call {n}"));
                assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
                let now = world.settled();
                charges.push(now - before);
                before = now;
            }
            assert_eq!(
                world.ended(),
                EndCause::Parked,
                "{route:?}: a park in read and plan"
            );
            assert_eq!(
                world.reply(),
                RunReply::Stepped,
                "the parking step is answered"
            );
            assert_eq!(world.rig.task(world.task).0.state, TaskState::Waiting);
            let quotes = world
                .quotes()
                .iter()
                .map(|quote| quote.billionths())
                .collect();
            charges.truncate(2);
            (quotes, charges)
        }

        /// Legs (iii) to (vi) with the budget `c1 + q2`, from the twin's quotes and charges, and the return to
        /// the first column with the charged sum kept.
        fn budgeted(seed: u64, route: Route) {
            let (quotes, charges) = twin(seed, route);
            let (&[_, q1, q2, q3], &[c1, c2]) = (&quotes[..], &charges[..]) else {
                panic!("four quotes and two charges");
            };
            let budget = c1 + q2;
            assert!(
                q1 <= budget,
                "the first call fits the budget: {q1} > {budget}"
            );
            assert!(
                c2 < q2,
                "a charge below its quote leaves a rest: {c2} >= {q2}"
            );
            assert!(
                q3 + c2 > q2,
                "the third call passes the rest: {q3} <= {q2} - {c2}"
            );
            assert!(
                q3 + c1 + c2 <= 2 * budget,
                "a budget for each wait would admit the third call, so leg (v) can tell them apart"
            );
            let mut world = World::new(seed, cost(budget));
            let (mut opening, named) = opening(&mut world, route);
            let third = opening[4].clone();
            let effect = RunRequest::RequestEffect(world.effect("send"));
            opening.insert(3, effect.clone());
            let planned = Step::new(
                vec![],
                vec![],
                vec![world.effect("plan")],
                StepEnd::Continue,
            );
            let plain = Step::new(vec![], vec![], vec![], StepEnd::Continue);
            let (second, later) = (world.rig.correlation(), world.rig.correlation());
            let last = world.model_call();
            let after = RunRequest::RequestEffect(world.effect("sent-later"));
            let held = vec![
                effect.clone(),
                RunRequest::RunTool(world.tool()),
                RunRequest::AskPerson(question()),
                RunRequest::CommitStep(planned),
            ];
            let tail = vec![
                RunRequest::Read(Key::Task(world.task)),
                RunRequest::WakeContext,
                RunRequest::CommitStep(plain),
                RunRequest::RegisterWait(wait_on(second, START + LONG)),
                third.clone(),
                effect.clone(),
                effect,
                last,
                RunRequest::RegisterWait(wait_on(later, START + LONG)),
                after,
                third,
            ];
            world.start([opening, held, tail].concat());
            world.passes("the call before the wait");
            let first = world.stored(route, named);

            let answer = world.passes(&format!("{route:?} (iii): call 1 under the budget"));
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            world.quiet(&format!(
                "{route:?} (iv): an effect right after the first budgeted call"
            ));
            let answer = world.passes(&format!("{route:?} (iii): call 2 under the budget"));
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            world.quiet(&format!("{route:?} (iii): the third call passes the rest"));

            for what in [
                "an effect",
                "a tool call",
                "a question",
                "a step with an effect",
            ] {
                world.quiet(&format!("{route:?} (iv): {what} after the budgeted call"));
            }
            let read = world.passes("(iv): a read");
            assert!(
                matches!(read, RunReply::Record(Record::Task(_))),
                "{read:?}"
            );
            let context = world.passes("(iv): a wake context");
            assert!(matches!(context, RunReply::WakeContext(_)), "{context:?}");
            assert_eq!(
                world.passes("(iv): a step with no effect"),
                RunReply::Stepped
            );

            let wait = world.passes("(v): a second wait");
            assert_eq!(wait, RunReply::Wait(WaitState::Open));
            world.quiet(&format!("{route:?} (v): a second wait adds no budget"));
            world.settle(second, Route::Register);
            world.quiet(&format!(
                "{route:?} (v): the second wait's settle clears nothing"
            ));

            world.settle(first, route);
            let sent = world.passes(&format!(
                "{route:?} (vi): the effect once every wait settled"
            ));
            assert!(matches!(sent, RunReply::Effect(..)), "{sent:?}");
            let answer = world.passes("(vi): the model call once every wait settled");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");

            let wait = world.passes("a third wait");
            assert_eq!(wait, RunReply::Wait(WaitState::Open));
            let sent = world.passes(&format!(
                "{route:?}: the state returned to the first column"
            ));
            assert!(matches!(sent, RunReply::Effect(..)), "{sent:?}");
            world.quiet(&format!(
                "{route:?}: the charged sum stands across the return"
            ));
            assert_eq!(world.ended(), EndCause::PeerGone);
        }

        /// The run of a faulted call under the open wait, with `budget`: the request that stores the wait, the call
        /// that the stand-in fails with a fault of the class `Server`, which charges its hold, a second call, then an
        /// effect. Returns the world after the fault's pass.
        fn fault_run(seed: u64, route: Route, budget: Cost) -> World {
            let mut world = World::new(seed, budget);
            let (store, named) = world.store(route);
            let calls = [world.model_call(), world.model_call()];
            let effect = RunRequest::RequestEffect(world.effect("send"));
            world.start(vec![store, calls[0].clone(), effect, calls[1].clone()]);
            world.stored(route, named);
            let fault = ModelError::new(ModelFault::Server, "an armed fault");
            world.rig.ports.model_access().fail_next(fault);
            let turn = world.relayed();
            assert_eq!(
                turn.refused, None,
                "{route:?}: the fault is the call's outcome"
            );
            let retry = RunRefusal::Recover(ModelRecovery::Retry);
            assert_eq!(world.reply(), RunReply::Refused(retry), "{route:?}");
            world
        }

        /// A faulted call under the open wait joins the charged sum with its hold and starts read and plan. The
        /// budget `q1 + q2 - 1`, from a twin's quotes, admits the second call only where the fault's hold did not
        /// join the sum.
        fn faulted(seed: u64, route: Route) {
            let mut twin = fault_run(seed, route, cost(u64::MAX));
            twin.quiet(&format!("{route:?}: an effect behind the faulted call"));
            let answer = twin.passes("the twin's second call");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            let quotes = twin.quotes();
            let [q1, q2] = quotes[..] else {
                panic!("two quotes: {quotes:?}");
            };
            let (q1, q2) = (q1.billionths(), q2.billionths());
            assert!(q2 > 0, "the second quote leaves a budget below it");
            let mut world = fault_run(seed, route, cost(q1 + q2 - 1));
            assert_eq!(world.settled(), q1, "{route:?}: the fault charged its hold");
            world.quiet(&format!("{route:?}: an effect behind the faulted call"));
            world.quiet(&format!("{route:?}: the second call passes the rest"));
            assert_eq!(
                world.rig.ports.model_access().calls().len(),
                1,
                "one call sent"
            );
        }

        /// A reservation that the scope's cap refuses under the open wait starts read and plan.
        fn denied(seed: u64, route: Route) {
            let mut world = World::new(seed, cost(u64::MAX));
            let (store, named) = world.store(route);
            let call = world.model_call();
            let effect = RunRequest::RequestEffect(world.effect("send"));
            world.start(vec![store, call, effect]);
            world.stored(route, named);
            let mut scope = world
                .rig
                .scope_record(world.rig.scope, None, &[world.rig.scope]);
            scope.budget = Budget::capped_at(cost(0));
            world.rig.put(Record::Scope(scope));
            let turn = world.relayed();
            let refused = Some(KernelError::Denied(DenialKind::Budget));
            assert_eq!(turn.refused, refused, "{route:?}: the cap refuses the hold");
            assert_eq!(world.reply(), RunReply::Refused(RunRefusal::Denied));
            assert!(
                world.rig.ports.model_access().calls().is_empty(),
                "no call sent"
            );
            world.quiet(&format!("{route:?}: an effect behind the refused hold"));
        }

        #[test]
        fn wait_budget_reads_and_plans_only() {
            let seed = tod_seed();
            for route in ROUTES {
                zero_budget(seed, route);
                budgeted(seed, route);
                faulted(seed, route);
                denied(seed, route);
            }
        }
    }
}
