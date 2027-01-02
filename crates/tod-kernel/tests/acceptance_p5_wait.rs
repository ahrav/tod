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

        use tod_core::port_error::{PortError, PortErrorKind};
        use tod_core::ports::blob_store::BlobStore;

        use tod_core::ports::model_access::{
            InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRecovery,
            ModelRequest, Submitted,
        };
        use tod_core::ports::record_store::{
            CommitError, DueIndex, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
            RecordStore, Transaction, Versioned,
        };
        use tod_core::ports::runner::{
            FailedCall, InMemoryRunner, PeerMove, RunEvent, ScriptedPeer,
        };
        use tod_core::ports::sandbox::{COMMAND_V1, Presence, Submission};
        use tod_core::ports::wiring::InMemoryPorts;
        use tod_core::records::{
            Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
            EffectKind, EventId, InstructionVersion, Key, ModelVersion, SourceId, Statement, Task,
            TaskId, TaskState, Timestamp, Trigger, Wait, WaitState,
        };
        use tod_core::run::{RunRefusal, RunReply, RunRequest};
        use tod_core::verbs::{EffectRequest, ModelPolicy, Question, Step, StepEnd, ToolRequest};
        use tod_kernel::{
            DenialKind, EndCause, KernelError, PassKind, RequestKind, RunLimits, Turn, Worker,
        };

        use crate::support::{
            Call, Hooked, Rig, START, Stream, arrival, begun, gained, locked, snapshot, tod_seed,
            tracker, wait_on,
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

        /// Each `JobRead` targets the job named by the peer's latest `Correlation` reply.
        struct OwnReader {
            asks: VecDeque<RunRequest>,
            own: Option<CorrelationId>,
        }

        impl ScriptedPeer for OwnReader {
            fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
                if let Some(RunReply::Correlation(id)) = reply {
                    self.own = Some(*id);
                }
                match self.asks.pop_front() {
                    Some(RunRequest::JobRead { from, max, .. }) => {
                        let job = self.own.expect("a call named the run's own job");
                        PeerMove::Ask(RunRequest::JobRead { job, from, max })
                    }
                    Some(other) => PeerMove::Ask(other),
                    None => PeerMove::Exit,
                }
            }
        }

        struct LostAnswer {
            inner: Arc<Hooked>,
            armed: Mutex<Option<CorrelationId>>,
            lost: AtomicUsize,
        }

        impl LostAnswer {
            fn arm(&self, wait: CorrelationId) {
                *locked(&self.armed) = Some(wait);
            }

            fn lost(&self) -> usize {
                self.lost.load(Ordering::SeqCst)
            }
        }

        impl RecordStore for LostAnswer {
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

            fn event_by_delivery(
                &self,
                delivery: &DeliveryId,
            ) -> Result<Option<Versioned>, PortError> {
                self.inner.event_by_delivery(delivery)
            }

            fn pending_event_summary(
                &self,
                source: &SourceId,
            ) -> Result<PendingSummary, PortError> {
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
                let puts_armed = |armed: &mut CorrelationId| {
                    let key = Key::Wait(*armed);
                    transaction.puts().iter().any(|put| put.key() == key)
                };
                let armed = locked(&self.armed).take_if(puts_armed);
                let answer = self.inner.commit(transaction);
                if armed.is_some() && answer.is_ok() {
                    self.lost.fetch_add(1, Ordering::SeqCst);
                    return Err(CommitError::Unavailable);
                }
                answer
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
            forwards: usize,
            puts: usize,
        }

        /// The wrapper counts the worker kernel's blob puts and forwards every call. While `lost` is armed, it
        /// fails the first put that follows a later send of the model stand-in and disarms.
        struct Puts {
            inner: Arc<dyn BlobStore>,
            count: AtomicUsize,
            lost: Mutex<Option<(Sent, usize)>>,
        }

        /// The count of calls the model stand-in sent.
        type Sent = Box<dyn Fn() -> usize + Send + Sync>;

        impl BlobStore for Puts {
            fn put(
                &self,
                compartment: CompartmentId,
                bytes: &[u8],
            ) -> Result<ContentHash, PortError> {
                self.count.fetch_add(1, Ordering::SeqCst);
                let lost = locked(&self.lost).take_if(|(sent, armed)| sent() > *armed);
                if lost.is_some() {
                    let kind = PortErrorKind::Unavailable;
                    return Err(PortError::new(kind, "an armed put failure"));
                }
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

        /// `Reached::hold` records the scope's spend hold in billionths for the call's `CorrelationId` immediately
        /// before `inner.call`.
        #[derive(Debug, Clone)]
        struct Reached {
            hold: Option<u64>,
            prompt_len: u64,
            returned: Result<ModelAnswer, ModelError>,
        }

        struct Kept {
            inner: Arc<dyn ModelAccess>,
            hold_of: Box<dyn Fn(CorrelationId) -> Option<u64> + Send + Sync>,
            reached: Mutex<Vec<Reached>>,
        }

        impl ModelAccess for Kept {
            fn submit(
                &self,
                correlation: CorrelationId,
                request: &[u8],
            ) -> Result<Submitted, PortError> {
                self.inner.submit(correlation, request)
            }

            fn quote(&self, model: &ModelVersion, prompt_len: u64, max_output: u32) -> Cost {
                self.inner.quote(model, prompt_len, max_output)
            }

            fn call(
                &self,
                correlation: CorrelationId,
                request: &ModelRequest<'_>,
            ) -> Result<ModelAnswer, ModelError> {
                let hold = (self.hold_of)(correlation);
                let returned = self.inner.call(correlation, request);
                locked(&self.reached).push(Reached {
                    hold,
                    prompt_len: request.prompt.len() as u64,
                    returned: returned.clone(),
                });
                returned
            }

            fn forward(
                &self,
                correlation: CorrelationId,
                request: &tod_core::ports::model_access::ProviderRequest<'_>,
            ) -> Result<ModelAnswer, ModelError> {
                let hold = (self.hold_of)(correlation);
                let returned = self.inner.forward(correlation, request);
                locked(&self.reached).push(Reached {
                    hold,
                    prompt_len: request.body.len() as u64,
                    returned: returned.clone(),
                });
                returned
            }
        }

        /// The wrapper quotes every request at zero, counts its quotes and forwards every other call.
        struct Free {
            inner: Arc<dyn ModelAccess>,
            quotes: Arc<AtomicUsize>,
        }

        impl ModelAccess for Free {
            fn submit(
                &self,
                correlation: CorrelationId,
                request: &[u8],
            ) -> Result<Submitted, PortError> {
                self.inner.submit(correlation, request)
            }

            fn quote(&self, _model: &ModelVersion, _prompt_len: u64, _max_output: u32) -> Cost {
                self.quotes.fetch_add(1, Ordering::SeqCst);
                cost(0)
            }

            fn call(
                &self,
                correlation: CorrelationId,
                request: &ModelRequest<'_>,
            ) -> Result<ModelAnswer, ModelError> {
                self.inner.call(correlation, request)
            }

            fn forward(
                &self,
                correlation: CorrelationId,
                request: &tod_core::ports::model_access::ProviderRequest<'_>,
            ) -> Result<ModelAnswer, ModelError> {
                self.inner.forward(correlation, request)
            }
        }

        /// One task's runs over a worker with a model policy and a wait budget, in the rig's scope with a cap
        /// that admits every call of the case.
        struct World {
            rig: Rig,
            runner: Arc<InMemoryRunner>,
            peers: Arc<Mutex<VecDeque<Vec<RunRequest>>>>,
            worker: Worker,
            store: Arc<Hooked>,
            lost: Arc<LostAnswer>,
            puts: Arc<Puts>,
            kept: Arc<Kept>,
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
                Self::over(seed, budget, |model| model)
            }

            /// A fresh world of `seed` whose worker reaches the model through `wrap` of the rig's stand-in.
            fn over(
                seed: u64,
                budget: Cost,
                wrap: impl FnOnce(Arc<dyn ModelAccess>) -> Arc<dyn ModelAccess>,
            ) -> Self {
                let mut draws = Stream::new(seed, "wait-budget");
                let policy = policy(&mut draws);
                let rig = Rig::new();
                let mut scope = rig.scope_record(rig.scope, None, &[rig.scope]);
                scope.budget = Budget::capped_at(Cost::from_billionths(u64::MAX / 4));
                rig.put(Record::Scope(scope));
                let event = rig.take_in(arrival("goal"));
                let task = rig.kernel.bind(event).unwrap().expect("a new task");
                let own: InMemoryPorts = rig.ports.worker();
                own.clock().set(rig.at());
                let mut ports = own.ports();
                let store = Hooked::over(rig.worker_store());
                let lost = Arc::new(LostAnswer {
                    inner: store.clone(),
                    armed: Mutex::new(None),
                    lost: AtomicUsize::new(0),
                });
                ports.record_store = lost.clone();
                ports.destination = rig.destination.clone();
                let (spend, held) = (Key::Spend(rig.scope), rig.worker_store());
                let kept = Arc::new(Kept {
                    inner: ports.model_access,
                    hold_of: Box::new(move |id| match held.get(&spend).unwrap()?.into_record() {
                        Record::Spend(row) => row
                            .holds
                            .iter()
                            .find(|hold| hold.correlation == id)
                            .map(|hold| hold.amount.billionths()),
                        other => panic!("{other:?} under a spend key"),
                    }),
                    reached: Mutex::new(Vec::new()),
                });
                ports.model_access = wrap(kept.clone());
                let puts = Arc::new(Puts {
                    inner: ports.blob_store.clone(),
                    count: AtomicUsize::new(0),
                    lost: Mutex::new(None),
                });
                ports.blob_store = puts.clone();
                let runner = Arc::new(InMemoryRunner::default());
                let peers: Arc<Mutex<VecDeque<Vec<RunRequest>>>> = Arc::default();
                let queued = peers.clone();
                runner.on_submit(Box::new(move |_| {
                    let listed = locked(&queued).pop_front().unwrap_or_default();
                    Box::new(Listed(listed.into())) as Box<dyn ScriptedPeer>
                }));
                let limits = RunLimits::new(64, LONG, PageLimit::MAX);
                let sources = vec![rig.source.clone()];
                let worker = Worker::new(ports, runner.clone(), sources, limits).unwrap();
                let worker = worker.with_model(policy.clone(), budget);
                Self {
                    rig,
                    runner,
                    peers,
                    worker,
                    store,
                    lost,
                    puts,
                    kept,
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

            /// The number of the latest request that the runner handed over for the latest run.
            fn asked(&self) -> u64 {
                let run = *self.runner.runs().last().expect("an accepted run");
                let log = self.runner.log(run);
                let last = log.into_iter().rev().find_map(|event| match event {
                    RunEvent::Asked(seq) => Some(seq),
                    _ => None,
                });
                last.expect("a request handed over")
            }

            fn seen(&self) -> Seen {
                Seen {
                    rows: snapshot(self.rig.observer()),
                    sent: self.rig.destination.log(),
                    submitted: self.rig.ports.sandbox().submitted(),
                    calls: self.rig.ports.model_access().calls().len(),
                    forwards: self.rig.ports.model_access().forwards().len(),
                    puts: self.puts.count.load(Ordering::SeqCst),
                }
            }

            /// Relays one request that the wait rule refuses as quiet. The store gains the refusal's entry with the
            /// ground of the request's kind, and everything else in `Seen` is equal across it.
            #[track_caller]
            fn quiet(&mut self, what: &str) {
                let before = self.seen();
                let turn = self.relayed();
                assert_eq!(
                    turn.refused, None,
                    "{what}: the relay refuses before any verb"
                );
                assert_eq!(self.reply(), RunReply::Refused(RunRefusal::Quiet), "{what}");
                let after = self.seen();
                let ground = match turn.request {
                    RequestKind::ModelCall | RequestKind::ProviderCall => "wait-budget",
                    _ => "reads-and-plans",
                };
                let ground = format!("refused DeniedByPolicy {ground}");
                let asked = Some((begun(&before.rows, self.task), self.asked()));
                gained(&before.rows, &after.rows, self.task, asked, &[], &ground);
                let rows = before.rows.clone();
                assert_eq!(
                    Seen { rows, ..after },
                    before,
                    "{what}: a quiet request changes nothing beside its entry"
                );
            }

            /// Relays one request that a failed load of the wait `id` refuses as busy, with everything in `Seen`
            /// equal across it.
            #[track_caller]
            fn busy(&mut self, id: CorrelationId, what: &str) {
                let fault = PortErrorKind::Unavailable;
                self.store.fail_get_of(Key::Wait(id), fault);
                let (before, faults) = (self.seen(), self.store.ran().read_faults);
                let turn = self.relayed();
                assert_eq!(
                    self.store.ran().read_faults,
                    faults + 1,
                    "{what}: the load failed"
                );
                assert_eq!(
                    turn.refused, None,
                    "{what}: the relay refuses before any verb"
                );
                assert_eq!(self.reply(), RunReply::Refused(RunRefusal::Busy), "{what}");
                assert_eq!(
                    self.seen(),
                    before,
                    "{what}: a busy request changes nothing"
                );
            }

            /// Relays one request whose verb refuses it with `error`, answered invalid, with everything in `Seen`
            /// equal across it.
            #[track_caller]
            fn invalid(&mut self, error: KernelError, what: &str) {
                let before = self.seen();
                let turn = self.relayed();
                assert_eq!(turn.refused, Some(error), "{what}");
                assert_eq!(
                    self.reply(),
                    RunReply::Refused(RunRefusal::Invalid),
                    "{what}"
                );
                assert_eq!(self.seen(), before, "{what}: the refusal changes nothing");
            }

            /// Arms the blob store: the first put behind the next send of the stand-in fails, which is the put
            /// of that call's output.
            fn lose_next_output(&self) {
                let model = self.rig.ports.model_access().clone();
                let sent = model.calls().len();
                let count: Sent = Box::new(move || model.calls().len());
                *locked(&self.puts.lost) = Some((count, sent));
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

            /// `plans` asserts `Seen` equal across one relayed request, except for rows under the keys in `moved`.
            #[track_caller]
            fn plans(&mut self, moved: &[Key], what: &str) -> RunReply {
                let mut before = self.seen();
                let reply = self.passes(what);
                let mut after = self.seen();
                for seen in [&mut before, &mut after] {
                    seen.rows.retain(|row| !moved.contains(&row.record().key()));
                }
                assert_eq!(
                    after, before,
                    "{what}: an admitted request moves no other row, sends, submits and calls nothing and \
                     puts no blob"
                );
                reply
            }

            #[track_caller]
            fn answered(&mut self, what: &str) -> RunReply {
                let (reached, settled) = (locked(&self.kept.reached).len(), self.settled());
                let reply = self.passes(what);
                let calls = locked(&self.kept.reached)[reached..].to_vec();
                let [call] = &calls[..] else {
                    panic!("{what}: one call reaches the stand-in: {calls:?}");
                };
                let Ok(answer) = &call.returned else {
                    panic!("{what}: the stand-in answers: {call:?}");
                };
                assert_eq!(
                    reply,
                    RunReply::Model(answer.output.clone()),
                    "{what}: the reply carries the bytes the stand-in returned"
                );
                assert_eq!(
                    self.settled() - settled,
                    answer.cost.billionths(),
                    "{what}: the call charged the cost of the stand-in's answer"
                );
                assert_eq!(
                    call.hold,
                    Some(self.price(call.prompt_len)),
                    "{what}: the call ran under a hold of its prompt's price at the output limit"
                );
                reply
            }

            fn price(&self, len: u64) -> u64 {
                InMemoryModelAccess::PRICE_IN * len
                    + InMemoryModelAccess::PRICE_OUT * u64::from(self.policy.max_output)
            }

            #[track_caller]
            fn sent_under(&mut self, policy: &ModelPolicy, what: &str) -> Vec<u8> {
                let sent = self.rig.ports.model_access().calls().len();
                let reply = self.passes(what);
                assert!(matches!(reply, RunReply::Model(_)), "{what}: {reply:?}");
                let calls = self.rig.ports.model_access().calls();
                let [call] = &calls[sent..] else {
                    panic!("{what}: one call is sent: {:?}", &calls[sent..]);
                };
                let text = &policy.instruction_text;
                assert!(
                    call.prompt.starts_with(text),
                    "{what}: the prompt opens with the policy's instruction text"
                );
                assert_eq!(
                    call.breakpoints,
                    [text.len() as u64, call.prompt.len() as u64],
                    "{what}: the first breakpoint ends the policy's instruction text"
                );
                assert_eq!(
                    (&call.model, &call.instructions, call.max_output),
                    (&policy.model, &policy.instructions, policy.max_output),
                    "{what}: the request names the policy's model, instruction version and output limit"
                );
                call.prompt.clone()
            }

            fn bytes(&mut self, low: u64, high: u64) -> Vec<u8> {
                drawn_bytes(&mut self.draws, low, high)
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
            let read = world.plans(&[], "(i): a read");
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
            let answer = world.answered(&format!("{route:?} (ii): the next run's model call"));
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
            world.answered("the call before the wait");
            world.stored(route, named);
            let mut charges = Vec::new();
            let mut before = world.settled();
            for n in 1..=3 {
                let answer = world.answered(&format!("twin call {n}"));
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
            let unlisted = world.rig.correlation();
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
                RunRequest::JobRead {
                    job: unlisted,
                    from: 0,
                    max: 0,
                },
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
            world.answered("the call before the wait");
            let first = world.stored(route, named);

            let answer = world.answered(&format!("{route:?} (iii): call 1 under the budget"));
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            world.quiet(&format!(
                "{route:?} (iv): an effect right after the first budgeted call"
            ));
            let answer = world.answered(&format!("{route:?} (iii): call 2 under the budget"));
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
            let read = world.plans(&[], "(iv): a read");
            assert!(
                matches!(read, RunReply::Record(Record::Task(_))),
                "{read:?}"
            );
            let context = world.plans(&[], "(iv): a wake context");
            assert!(matches!(context, RunReply::WakeContext(_)), "{context:?}");
            let absent = KernelError::NotFound(Key::Wait(unlisted));
            world.invalid(absent, "(iv): a job read reaches its verb");
            assert_eq!(
                world.plans(&[Key::Task(world.task)], "(iv): a step with no effect"),
                RunReply::Stepped
            );

            let held = world.rig.row(&Key::Task(world.task));
            let moved = [Key::Wait(second), Key::Task(world.task)];
            let wait = world.plans(&moved, "(v): a second wait");
            assert_eq!(wait, RunReply::Wait(WaitState::Open));
            let put = world.rig.row(&Key::Task(world.task));
            assert_eq!(
                (put.record(), put.version()),
                (held.record(), held.version() + 1),
                "(v): the registration's commit puts the task's row as it stood, once"
            );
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
            let answer = world.answered("(vi): the model call once every wait settled");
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
            let calls = locked(&world.kept.reached).clone();
            let [call] = &calls[..] else {
                panic!("{route:?}: the faulted call reaches the stand-in once: {calls:?}");
            };
            assert!(call.returned.is_err(), "{route:?}: {call:?}");
            assert_eq!(
                call.hold,
                Some(world.price(call.prompt_len)),
                "{route:?}: the faulted call ran under a hold of its prompt's price at the output limit"
            );
            world
        }

        /// A faulted call under the open wait joins the charged sum with its hold and starts read and plan. The
        /// budget `q1 + q2 - 1`, from a twin's quotes, admits the second call only where the fault's hold did not
        /// join the sum.
        fn faulted(seed: u64, route: Route) {
            let mut twin = fault_run(seed, route, cost(u64::MAX));
            twin.quiet(&format!("{route:?}: an effect behind the faulted call"));
            let answer = twin.answered("the twin's second call");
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

        /// The charged sum holds both charges. The budget is the larger of `c1 + q2` and `q3 + c2`, from the
        /// twin: two calls pass under it, and the third fits the rest of the last charge alone and passes the rest
        /// of both.
        fn summed(seed: u64, route: Route) {
            let (quotes, charges) = twin(seed, route);
            let (&[_, q1, q2, q3], &[c1, c2]) = (&quotes[..], &charges[..]) else {
                panic!("four quotes and two charges");
            };
            let budget = (c1 + q2).max(q3 + c2);
            assert!(c1 > 0, "the first charge counts in the sum");
            assert!(q1 <= budget && q2 <= budget - c1, "two calls fit");
            assert!(
                q3 <= budget - c2,
                "the third call fits the rest of one charge"
            );
            assert!(
                q3 > budget - c1 - c2,
                "the third call passes the rest of both"
            );
            let mut world = World::new(seed, cost(budget));
            let (opening, named) = opening(&mut world, route);
            world.start(opening);
            world.answered("the call before the wait");
            world.stored(route, named);
            for n in 1..=2 {
                let answer = world.answered(&format!("{route:?}: call {n} under the budget"));
                assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            }
            world.quiet(&format!(
                "{route:?}: the third call passes the rest of both charges"
            ));
        }

        /// The run of a sent call under the open wait that returns an error, with `budget`: the request that
        /// stores the wait, the call whose output's put fails behind the send, an effect, then a second call.
        /// Returns the world after the failed call's pass.
        fn error_run(seed: u64, route: Route, budget: Cost) -> World {
            let mut world = World::new(seed, budget);
            let (store, named) = world.store(route);
            let calls = [world.model_call(), world.model_call()];
            let effect = RunRequest::RequestEffect(world.effect("send"));
            world.start(vec![store, calls[0].clone(), effect, calls[1].clone()]);
            world.stored(route, named);
            world.lose_next_output();
            let turn = world.relayed();
            let refused = turn.refused;
            assert!(
                matches!(refused, Some(KernelError::Trace(_))),
                "{route:?}: the output's write failed: {refused:?}"
            );
            assert_eq!(world.reply(), RunReply::Refused(RunRefusal::Invalid));
            assert!(locked(&world.puts.lost).is_none(), "the armed put failed");
            let sent = world.rig.ports.model_access().calls().len();
            assert_eq!(sent, 1, "{route:?}: the failed call was sent");
            world
        }

        /// A sent call that returns an error under the open wait joins the charged sum with its charge and starts
        /// read and plan. The budget `c1 + q2 - 1`, from a twin, admits the second call only where that charge did
        /// not join the sum.
        fn errored(seed: u64, route: Route) {
            let mut twin = error_run(seed, route, cost(u64::MAX));
            let c1 = twin.settled();
            assert!(c1 > 0, "the sent call charged");
            twin.quiet(&format!("{route:?}: an effect behind the failed call"));
            let answer = twin.answered("the twin's second call");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            let quotes = twin.quotes();
            let [q1, q2] = quotes[..] else {
                panic!("two quotes: {quotes:?}");
            };
            let (q1, q2) = (q1.billionths(), q2.billionths());
            let budget = c1 + q2 - 1;
            assert!(q1 <= budget, "the first call fits the budget");
            let mut world = error_run(seed, route, cost(budget));
            assert_eq!(world.settled(), c1, "{route:?}: the twin's charge");
            world.quiet(&format!("{route:?}: an effect behind the failed call"));
            world.quiet(&format!("{route:?}: the second call passes the rest"));
            let sent = world.rig.ports.model_access().calls().len();
            assert_eq!(sent, 1, "one call sent");
        }

        /// A failed load of the run's open wait refuses an effect and a model call as busy, with nothing called;
        /// the same requests pass once the load answers.
        fn failed_reload(seed: u64, route: Route) {
            let mut world = World::new(seed, cost(u64::MAX));
            let (store, named) = world.store(route);
            let call = world.model_call();
            let effect = RunRequest::RequestEffect(world.effect("send"));
            let again = vec![effect.clone(), call.clone(), effect, call];
            world.start([vec![store], again].concat());
            let id = world.stored(route, named);
            world.busy(id, &format!("{route:?}: an effect behind a failed reload"));
            world.busy(
                id,
                &format!("{route:?}: a model call behind a failed reload"),
            );
            let sent = world.passes("the effect once the load answers");
            assert!(matches!(sent, RunReply::Effect(..)), "{sent:?}");
            let answer = world.answered("the model call once the load answers");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
        }

        /// An id of the run's set that no row holds does not count, and neither does that id once another task
        /// stores an open wait under it. With the budget zero a counted wait would turn each model call quiet.
        fn uncounted(seed: u64) {
            let mut world = World::new(seed, cost(0));
            let id = world.rig.correlation();
            let unknown = EventId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let wait = wait_on(id, START + LONG);
            let step = Step::new(vec![unknown], vec![wait], vec![], StepEnd::Continue);
            let calls = [world.model_call(), world.model_call()];
            let effect = RunRequest::RequestEffect(world.effect("send"));
            let [first, second] = calls;
            world.start(vec![RunRequest::CommitStep(step), first, second, effect]);
            let absent = KernelError::NotFound(Key::Event(unknown));
            world.invalid(
                absent,
                "a step that names the wait and an event no row holds",
            );
            let row = world.rig.observer().get(&Key::Wait(id)).unwrap();
            assert!(row.is_none(), "the failed step stored no wait");
            let answer = world.answered("a model call beside an id that no row holds");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");

            let event = world.rig.take_in(arrival("another goal"));
            let other = world.rig.kernel.bind(event).unwrap().expect("a new task");
            let (task, _) = world.rig.task(other);
            let foreign = Wait::new(
                id,
                other,
                Trigger::CompletionEvent,
                Timestamp::from_millis(START + LONG),
                CancelRule::WithTask,
                task.scope,
                task.compartment,
                world.rig.at(),
            );
            world.rig.put(Record::Wait(foreign));
            assert_eq!(world.rig.wait(id).state, WaitState::Open);
            let answer = world.answered("a model call beside another task's wait under the id");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            let sent = world.passes("an effect behind both calls");
            assert!(matches!(sent, RunReply::Effect(..)), "{sent:?}");
        }

        /// With the budget zero a model call under the run's open wait is quiet where the model quotes zero
        /// too: the kernel asked the quote, and the stand-in holds no call.
        fn free_model(seed: u64, route: Route) {
            let quotes = Arc::new(AtomicUsize::new(0));
            let counted = quotes.clone();
            let mut world = World::over(seed, cost(0), move |inner| {
                Arc::new(Free {
                    inner,
                    quotes: counted,
                })
            });
            let (store, named) = world.store(route);
            let call = world.model_call();
            world.start(vec![store, call]);
            world.stored(route, named);
            world.quiet(&format!(
                "{route:?}: a model call that quotes zero under the zero budget"
            ));
            assert!(
                quotes.load(Ordering::SeqCst) > 0,
                "{route:?}: the call reached its quote"
            );
        }

        /// A load that finds a wait of the run's set settled marks it: the run names the settled wait again, and
        /// the reload of the effect behind it reads no row of that wait.
        fn settled_wait_is_read_once(seed: u64, route: Route) {
            let mut world = World::new(seed, cost(u64::MAX));
            let (store, named) = world.store(route);
            let id = named.expect("a route that names its wait");
            let again = RunRequest::RegisterWait(wait_on(id, START + LONG));
            let effect = RunRequest::RequestEffect(world.effect("send"));
            world.start(vec![store, again, effect]);
            world.stored(route, named);
            world.settle(id, route);
            let key = Key::Wait(id);
            let before = world.store.reads(&key);
            world.relayed();
            let reads = world.store.reads(&key);
            assert!(
                reads > before,
                "{route:?}: the request that names the settled wait loads it"
            );
            let sent = world.passes("an effect behind the settled wait");
            assert!(matches!(sent, RunReply::Effect(..)), "{sent:?}");
            assert_eq!(
                world.store.reads(&key),
                reads,
                "{route:?}: the effect's reload reads no settled wait"
            );
        }

        /// A job read of an id that no row holds joins nothing to the run's set. Once another session stores an
        /// open wait of the task under that id, the run's model call under the zero budget is answered and its
        /// effect passes.
        fn read_joins_nothing(seed: u64) {
            let mut world = World::new(seed, cost(0));
            let id = world.rig.correlation();
            let read = RunRequest::JobRead {
                job: id,
                from: 0,
                max: 0,
            };
            let call = world.model_call();
            let effect = RunRequest::RequestEffect(world.effect("send"));
            world.start(vec![read, call, effect]);
            let absent = KernelError::NotFound(Key::Wait(id));
            world.invalid(absent, "a job read of an id that no row holds");
            let (task, _) = world.rig.task(world.task);
            let own = Wait::new(
                id,
                world.task,
                Trigger::CompletionEvent,
                Timestamp::from_millis(START + LONG),
                CancelRule::WithTask,
                task.scope,
                task.compartment,
                world.rig.at(),
            );
            world.rig.put(Record::Wait(own));
            assert_eq!(world.rig.wait(id).state, WaitState::Open);
            let answer = world.answered("a model call beside a wait that the run did not store");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            let sent = world.passes("an effect behind that call");
            assert!(matches!(sent, RunReply::Effect(..)), "{sent:?}");
        }

        fn open_wait(rig: &Rig, id: CorrelationId, owner: TaskId, placed: &Task) -> Record {
            let deadline = Timestamp::from_millis(START + LONG);
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let (scope, home) = (placed.scope, placed.compartment);
            let wait = Wait::new(id, owner, trigger, deadline, rule, scope, home, rig.at());
            Record::Wait(wait)
        }

        fn joined_before_a_refusal(seed: u64) {
            let mut world = World::new(seed, cost(0));
            let (absent, foreign) = (world.rig.correlation(), world.rig.correlation());
            let event = world.rig.take_in(arrival("another goal"));
            let other = world.rig.kernel.bind(event).unwrap().expect("a new task");
            let (placed, _) = world.rig.task(other);
            world
                .rig
                .put(open_wait(&world.rig, foreign, other, &placed));
            let waits = vec![
                wait_on(absent, START + LONG),
                wait_on(foreign, START + LONG),
            ];
            let step = Step::new(vec![], waits, vec![], StepEnd::Continue);
            let calls = [world.model_call(), world.model_call()];
            let [first, second] = calls;
            world.start(vec![RunRequest::CommitStep(step), first, second]);
            let before = world.seen();
            let turn = world.relayed();
            assert_eq!(
                turn.refused, None,
                "the relay refuses the step before its verb"
            );
            let wrong = RunReply::Refused(RunRefusal::WrongTask);
            assert_eq!(
                world.reply(),
                wrong,
                "a step that names another task's wait"
            );
            assert_eq!(world.seen(), before, "the refused step commits nothing");
            world.busy(
                absent,
                "the id before the refused one is loaded for the next model call",
            );
            let own = open_wait(&world.rig, absent, world.task, &placed);
            world.rig.put(own);
            world
                .quiet("a model call under the wait stored at the joined id, with the budget zero");
        }

        fn lost_commit_answer(seed: u64, route: Route) {
            let mut world = World::new(seed, cost(0));
            let (store, named) = world.store(route);
            let id = named.expect("a route that names its wait");
            let call = world.model_call();
            world.start(vec![store, call]);
            world.lost.arm(id);
            let turn = world.relayed();
            assert_eq!(
                world.lost.lost(),
                1,
                "{route:?}: the commit applied and lost its answer"
            );
            assert_eq!(turn.refused, Some(KernelError::Unavailable), "{route:?}");
            let unknown = RunReply::Refused(RunRefusal::OutcomeUnknown);
            assert_eq!(world.reply(), unknown, "{route:?}");
            let stored = world.rig.wait(id);
            assert_eq!(
                (stored.state, stored.task),
                (WaitState::Open, world.task),
                "{route:?}: the lost commit stored the run's wait"
            );
            world.quiet(&format!(
                "{route:?}: a model call behind the lost answer, with the budget zero"
            ));
        }

        fn tool_result(job: CorrelationId, stored: &[u8]) -> Vec<u8> {
            let id: String = job
                .to_bytes()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let header = format!("<tool_result source=\"job {id}\">\n");
            [header.as_bytes(), stored, b"\n</tool_result>\n"].concat()
        }

        fn own_job_read(seed: u64) {
            let mut world = World::new(seed, cost(u64::MAX));
            let tool = RunRequest::RunTool(world.tool());
            let call = world.model_call();
            let effect = RunRequest::RequestEffect(world.effect("send"));
            let letters = world.bytes(8, 24);
            let log: Vec<u8> = letters.iter().map(|byte| b'a' + byte % 26).collect();
            let from = world.draws.between(0, log.len() as u64 - 1);
            let max = u32::try_from(world.draws.between(1, log.len() as u64)).unwrap();
            let read = |from, max| RunRequest::JobRead {
                job: world.rig.correlation(),
                from,
                max,
            };
            let asks = vec![
                tool,
                call,
                effect.clone(),
                read(0, 0),
                read(from, max),
                effect,
            ];
            world.runner.on_submit(Box::new(move |_| {
                Box::new(OwnReader {
                    asks: asks.clone().into(),
                    own: None,
                })
            }));
            world.start(vec![]);
            let job = world.stored(Route::Tool, None);
            world.rig.ports.sandbox().append(job, &log);
            let answer = world.answered("the call under the tool's wait");
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            world.quiet("an effect behind the budgeted call");
            let presence = world.plans(&[], "the probe of the run's own job in read and plan");
            assert_eq!(presence, RunReply::Presence(Presence::Live));
            let served = world.plans(&[], "the log of the run's own job in read and plan");
            let start = usize::try_from(from).unwrap();
            let end = log.len().min(start + max as usize);
            let expected = RunReply::JobLog {
                bytes: tool_result(job, &log[start..end]),
                next: end as u64,
            };
            assert_eq!(served, expected, "the tool result of the stored bytes");
            world.quiet("an effect behind both reads of the run's own job");
        }

        /// `Replaced` selects when the worker switches policy and budget during a run.
        #[derive(Debug, Clone, Copy)]
        enum Replaced {
            /// The worker switches after submit returns `OutcomeUnknown` and before the retry.
            Waking,
            /// The worker switches between the passes that relay the run's first and second model calls.
            Running,
        }

        fn replacement(first: &ModelPolicy) -> ModelPolicy {
            let model = ModelVersion::new("model-next").unwrap();
            let rules = InstructionVersion::new("rules-2").unwrap();
            let text = vec![b's'; first.instruction_text.len() + 1];
            ModelPolicy::new(model, rules, text, first.max_output + 1)
        }

        /// The call after the store request tests which budget governs the run's open wait.
        fn judged(world: &mut World, policy: &ModelPolicy, budget: Cost, what: &str) {
            if budget == cost(0) {
                world.quiet(what);
            } else {
                world.sent_under(policy, what);
            }
        }

        /// The test checks that the active run keeps its wake's policy and budget and that the next wake uses the
        /// replacements. One budget is zero; the other admits every quote.
        fn kept_from_the_wake(seed: u64, route: Route, budgets: (Cost, Cost), at: Replaced) {
            let (first, second) = budgets;
            let mut world = World::new(seed, first);
            let old = world.policy.clone();
            let new = replacement(&old);
            assert_ne!(
                (&new.model, &new.instructions, new.max_output),
                (&old.model, &old.instructions, old.max_output)
            );
            assert_ne!(
                new.instruction_text[0], old.instruction_text[0],
                "the first byte of a prompt tells the two instruction texts apart"
            );
            let calls = [world.model_call(), world.model_call(), world.model_call()];
            let (store, named) = world.store(route);
            let [a, b, c] = calls;
            locked(&world.peers).push_back(vec![a, b, store, c]);
            assert_eq!(world.worker.pass().did, PassKind::Claimed);
            if matches!(at, Replaced::Waking) {
                let unknown = PortErrorKind::OutcomeUnknown;
                world.runner.fail_next(FailedCall::SubmitDropped, unknown);
                let prepared = world.worker.pass().did;
                assert_eq!(prepared, PassKind::Quiet, "{at:?}: an unknown submit");
                world.worker = world.worker.with_model(new.clone(), second);
            }
            assert_eq!(world.worker.pass().did, PassKind::Started, "{at:?}");
            let what = format!("{route:?}, {at:?}");
            let opening = world.sent_under(&old, &format!("{what}: the run's first call"));
            if matches!(at, Replaced::Running) {
                world.worker = world.worker.with_model(new.clone(), second);
            }
            let next = world.sent_under(&old, &format!("{what}: the run's second call"));
            assert!(
                next.starts_with(&opening),
                "{what}: the second request keeps the first whole as its prefix"
            );
            world.stored(route, named);
            let under =
                format!("{what}: the call under the wait, judged by the budget of the run's wake");
            judged(&mut world, &old, first, &under);
            assert_eq!(world.ended(), EndCause::PeerGone);

            world.past_expiry();
            let calls = [world.model_call(), world.model_call()];
            let (store, named) = world.store(route);
            let [d, e] = calls;
            world.start(vec![d, store, e]);
            world.sent_under(&new, &format!("{what}: the next run's first call"));
            world.stored(route, named);
            let under =
                format!("{what}: the next run's call under its wait, judged by the new budget");
            judged(&mut world, &new, second, &under);
        }

        fn spent_before_the_replacement(seed: u64, route: Route) {
            let (quotes, charges) = twin(seed, route);
            let (&[_, q1, q2, _], &[c1, _]) = (&quotes[..], &charges[..]) else {
                panic!("four quotes and two charges");
            };
            assert!(c1 > 0, "the first charge counts in the sum");
            let budget = c1 + q2 - 1;
            assert!(q1 <= budget, "the first call fits the budget");
            let mut world = World::new(seed, cost(budget));
            let old = world.policy.clone();
            let new = replacement(&old);
            let (opening, named) = opening(&mut world, route);
            world.start(opening);
            world.sent_under(&old, "the call before the wait");
            let id = world.stored(route, named);
            let what = format!("{route:?}: call 1 under the wait and the budget");
            let answer = world.answered(&what);
            assert!(matches!(answer, RunReply::Model(_)), "{answer:?}");
            world.worker = world.worker.with_model(new, cost(u64::MAX));
            world.quiet(&format!(
                "{route:?}: call 2 passes what call 1 left of the budget of the run's wake"
            ));
            world.settle(id, route);
            world.sent_under(&old, &format!("{route:?}: call 3, once the wait settled"));
        }

        /// The test replaces the worker's policy and budget after the run's first charged call. It expects
        /// `Refused(Quiet)` from the second call, whose quote exceeds the wake's remaining budget.
        #[test]
        fn a_run_keeps_its_charged_sum_across_a_replacement() {
            let seed = tod_seed();
            for route in ROUTES {
                spent_before_the_replacement(seed, route);
            }
        }

        #[test]
        fn a_run_keeps_the_policy_and_budget_of_its_wake() {
            let seed = tod_seed();
            let (none, all) = (cost(0), cost(u64::MAX));
            for route in ROUTES {
                for budgets in [(none, all), (all, none)] {
                    for at in [Replaced::Running, Replaced::Waking] {
                        kept_from_the_wake(seed, route, budgets, at);
                    }
                }
            }
        }

        #[test]
        fn wait_budget_reads_and_plans_only() {
            let seed = tod_seed();
            for route in ROUTES {
                zero_budget(seed, route);
                free_model(seed, route);
                budgeted(seed, route);
                summed(seed, route);
                faulted(seed, route);
                errored(seed, route);
                denied(seed, route);
                failed_reload(seed, route);
            }
            for route in [Route::Register, Route::Step] {
                settled_wait_is_read_once(seed, route);
            }
            uncounted(seed);
            read_joins_nothing(seed);
        }

        /// A step names an absent wait id before another task's wait. The relay refuses the step as
        /// `WrongTask`, and the next model call loads the absent id.
        #[test]
        fn an_absent_wait_before_a_refused_one_stays_joined() {
            joined_before_a_refusal(tod_seed());
        }

        /// The store commits a `RegisterWait` or a step that names a wait and returns `Unavailable`. Under a
        /// zero budget the test expects `Refused(Quiet)` from the run's next model call.
        #[test]
        fn a_commit_that_lost_its_answer_leaves_its_wait_joined() {
            for route in [Route::Register, Route::Step] {
                lost_commit_answer(tod_seed(), route);
            }
        }

        /// After a budgeted model call under its tool's wait, the run probes its own job and reads its log.
        /// The test expects `Refused(Quiet)` from an effect requested after both reads.
        #[test]
        fn a_run_reads_its_own_job_while_it_reads_and_plans() {
            own_job_read(tod_seed());
        }

        fn under_a_provider_policy(mut world: World, budget: Cost) -> World {
            world.policy.max_output = 64;
            let policy = &world.policy;
            let (model, rules) = (policy.model.clone(), policy.instructions.clone());
            let policy = tod_core::verbs::ProviderPolicy::new(model, rules, policy.max_output);
            world.worker = world.worker.with_provider(policy, budget);
            world
        }

        fn drawn_bytes(draws: &mut Stream, low: u64, high: u64) -> Vec<u8> {
            let len = draws.between(low, high);
            (0..len).map(|_| draws.draw() as u8).collect()
        }

        #[test]
        fn a_provider_call_under_an_open_wait_and_no_budget_is_quoted_and_quiet() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "provider-zero-budget");
            let call = RunRequest::ProviderCall(drawn_bytes(&mut draws, 100, 100));
            let quotes = Arc::new(AtomicUsize::new(0));
            let counted = quotes.clone();
            let world = World::over(seed, cost(0), move |inner| {
                Arc::new(Free {
                    inner,
                    quotes: counted,
                })
            });
            let mut world = under_a_provider_policy(world, cost(0));
            let (store, named) = world.store(Route::Register);
            world.start(vec![store, call]);
            world.stored(Route::Register, named);
            world.quiet("a provider call under the zero budget");
            assert_eq!(quotes.load(Ordering::SeqCst), 1, "the quote was asked once");
        }

        #[derive(Debug, Clone, Copy)]
        enum Failure {
            Fault(ModelFault),
            OutputPut,
        }

        #[track_caller]
        fn failed_provider_call(
            call: &RunRequest,
            effect: &RunRequest,
            failure: Failure,
            (refusal, charge): (RunRefusal, u64),
            (budget, fits): (u64, bool),
        ) {
            let what = format!("{failure:?} under {budget}");
            let mut world = under_a_provider_policy(World::new(tod_seed(), cost(0)), cost(budget));
            let (store, named) = world.store(Route::Register);
            world.start(vec![store, call.clone(), effect.clone(), call.clone()]);
            world.stored(Route::Register, named);
            let model = world.rig.ports.model_access().clone();
            match failure {
                Failure::Fault(class) => model.fail_next(ModelError::new(class, "an armed fault")),
                Failure::OutputPut => {
                    let model = model.clone();
                    let sent: Sent = Box::new(move || model.forwards().len());
                    *locked(&world.puts.lost) = Some((sent, 0));
                }
            }
            let refused = world.relayed().refused;
            match failure {
                Failure::Fault(_) => assert_eq!(refused, None, "{what}: no verb refused it"),
                Failure::OutputPut => assert!(
                    matches!(refused, Some(KernelError::Trace(_))),
                    "{what}: the output's write failed: {refused:?}"
                ),
            }
            assert_eq!(world.reply(), RunReply::Refused(refusal), "{what}");
            assert_eq!(world.settled(), charge, "{what}");
            assert_eq!(model.forwards().len(), 1, "{what}: the call was sent");
            world.quiet(&format!("{what}: an effect behind the failed call"));
            if fits {
                world.answered(&format!("{what}: the next quote fits the rest"));
            } else {
                world.quiet(&format!("{what}: the next quote passes the rest"));
            }
            let sent = (model.calls().len(), model.forwards().len());
            assert_eq!(sent, (0, 1 + usize::from(fits)), "{what}");
        }

        #[test]
        fn a_wait_budget_holds_the_quotes_and_the_charges_of_provider_calls() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "provider-wait-budget");
            let calls: [RunRequest; 3] = std::array::from_fn(|_| {
                RunRequest::ProviderCall(drawn_bytes(&mut draws, 100, 100))
            });
            let effect = RunRequest::RequestEffect(EffectRequest::new(
                EffectKind::new("send").unwrap(),
                tracker(),
                drawn_bytes(&mut draws, 1, 16),
            ));
            let model_call = RunRequest::ModelCall(drawn_bytes(&mut draws, 1, 24));
            for (budget, served) in [(400_000, 1), (583_999, 1), (584_000, 2), (800_000, 2)] {
                let world = World::new(seed, cost(0));
                let mut world = under_a_provider_policy(world, cost(budget));
                let (store, named) = world.store(Route::Register);
                let mut requests = vec![store];
                requests.extend_from_slice(&calls[..=served as usize]);
                requests.push(effect.clone());
                world.start(requests);
                world.stored(Route::Register, named);
                for call in 1..=served {
                    world.answered(&format!("{budget}: call {call} fits the rest"));
                    assert_eq!(world.settled(), 228_000 * call);
                }
                world.quiet(&format!("{budget}: a quote of 356,000 passes the rest"));
                world.quiet(&format!("{budget}: an effect behind a budgeted call"));
                let forwards = world.rig.ports.model_access().forwards();
                assert_eq!(forwards.len() as u64, served);
            }

            let retry = RunRefusal::Recover(ModelRecovery::Retry);
            let server = Failure::Fault(ModelFault::Server);
            let failed = |failure, outcome, budget| {
                failed_provider_call(&calls[0], &effect, failure, outcome, budget);
            };
            failed(server, (retry, 356_000), (711_999, false));
            failed(server, (retry, 356_000), (712_000, true));
            let invalid = Failure::Fault(ModelFault::Invalid);
            failed(invalid, (RunRefusal::Invalid, 0), (356_000, true));
            let unwritten = (RunRefusal::Invalid, 228_000);
            failed(Failure::OutputPut, unwritten, (583_999, false));
            failed(Failure::OutputPut, unwritten, (584_000, true));

            let roomy = cost(u64::MAX);
            let mut world = under_a_provider_policy(World::new(tod_seed(), cost(0)), roomy);
            world.worker = world.worker.with_model(world.policy.clone(), cost(0));
            let (store, named) = world.store(Route::Register);
            world.start(vec![store, model_call]);
            world.stored(Route::Register, named);
            world.quiet("a model policy set behind a provider policy rules by its own zero budget");
        }

        #[test]
        fn a_provider_fault_is_counted_by_its_charge_under_an_open_wait() {
            let mut draws = Stream::new(tod_seed(), "provider-fault-charges");
            let call = RunRequest::ProviderCall(drawn_bytes(&mut draws, 100, 100));
            let effect = RunRequest::RequestEffect(EffectRequest::new(
                EffectKind::new("send").unwrap(),
                tracker(),
                drawn_bytes(&mut draws, 1, 16),
            ));
            let failed = |class, outcome, budget| {
                failed_provider_call(&call, &effect, Failure::Fault(class), outcome, budget);
            };
            let back_off = RunRefusal::Recover(ModelRecovery::BackOff);
            let compact = RunRefusal::Recover(ModelRecovery::Compact);
            for (class, refusal) in [
                (ModelFault::Throttled, back_off),
                (ModelFault::Overloaded, back_off),
                (ModelFault::TooLong, compact),
            ] {
                failed(class, (refusal, 0), (356_000, true));
            }
            let retry = RunRefusal::Recover(ModelRecovery::Retry);
            failed(ModelFault::Server, (retry, 356_000), (356_000, false));
            failed(ModelFault::Unknown, (retry, 356_000), (356_000, false));
            failed(ModelFault::Unknown, (retry, 356_000), (711_999, false));
            failed(ModelFault::Unknown, (retry, 356_000), (712_000, true));
        }

        #[test]
        fn a_wait_budget_counts_no_quiet_provider_call_and_none_ahead_of_the_wait() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "provider-uncounted-calls");
            let wide = RunRequest::ProviderCall(drawn_bytes(&mut draws, 100, 100));
            let narrow = RunRequest::ProviderCall(drawn_bytes(&mut draws, 10, 10));
            let mut world = under_a_provider_policy(World::new(seed, cost(0)), cost(300_000));
            let (store, named) = world.store(Route::Register);
            world.start(vec![wide.clone(), store, wide, narrow.clone(), narrow]);
            world.answered("a call ahead of the wait runs under no budget");
            world.stored(Route::Register, named);
            world.quiet("a quote of 356,000 passes the budget of 300,000");
            world.answered("a quote of 266,000 fits the budget, which no earlier call reduced");
            assert_eq!(world.settled(), 228_000 + 138_000);
            world.quiet("a quote of 266,000 passes the rest of 162,000");
            let forwards = world.rig.ports.model_access().forwards();
            assert_eq!(forwards.len(), 2, "neither quiet call was sent");
        }

        #[test]
        fn a_provider_policy_set_behind_another_replaces_it_and_its_budget() {
            let seed = tod_seed();
            let mut draws = Stream::new(seed, "provider-policy-replaced");
            let call = RunRequest::ProviderCall(drawn_bytes(&mut draws, 100, 100));
            let roomy = cost(u64::MAX);

            let world = under_a_provider_policy(World::new(seed, cost(0)), roomy);
            let mut world = under_a_provider_policy(world, cost(0));
            let (store, named) = world.store(Route::Register);
            world.start(vec![store, call.clone()]);
            world.stored(Route::Register, named);
            world.quiet("the later provider policy rules by its own zero budget");

            let mut world = under_a_provider_policy(World::new(seed, cost(0)), cost(0));
            let later = replacement(&world.policy);
            let (model, rules) = (later.model.clone(), later.instructions.clone());
            let policy = tod_core::verbs::ProviderPolicy::new(model, rules, 32);
            world.worker = world.worker.with_provider(policy, roomy);
            let (store, named) = world.store(Route::Register);
            world.start(vec![store, call]);
            world.stored(Route::Register, named);
            let reply = world.passes("the later provider policy rules by its own roomy budget");
            assert!(matches!(reply, RunReply::Model(_)), "{reply:?}");
            let forwards = world.rig.ports.model_access().forwards();
            let [sent] = &forwards[..] else {
                panic!("one forward: {}", forwards.len());
            };
            assert_eq!((&sent.model, sent.max_output), (&later.model, 32));
        }
    }
}
