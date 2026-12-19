//! One task's settled rows fill its checkpoint until a request passes the model port's limit.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::ports::sandbox::{COMMAND_V1, Presence};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    AlertKind, CompartmentId, CorrelationId, Cost, DeliveryKey, EffectKind, EventId, EventKind,
    InstructionVersion, Key, ModelVersion, OperationId, OperationState, Receipt, RunId, Serves,
    Statement, SubjectId, TaskId, Wait, WaitState,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::{TraceContext, TraceLabel, TracePayload, run_entry_id};
use tod_core::verbs::{
    EffectRequest, LEASE_TERM_MS, Lease, ModelOutcome, ModelPolicy, Question, RESTART_BOUND,
    SettleOutcome, Settlement, Step, StepEnd, ToolRequest, WaitRequest, WakeContext,
};
use tod_kernel::{EndCause, KernelError, PassKind, RunLimits, Worker};
use tod_store_sqlite::HostClock;

use super::super::{arrival, tracker};
use super::{
    ANSWER, APPEND, EACH, LATE, LIMIT_LINES, LINE, NO_LIMIT, NONE, PAGE, ROOMY, RULES, Rig,
    Scratch, TOO_LONG, Turn, WAKES, append, at, fill_capped, line, park, policy, scope_id, source,
    wait_at,
};

const fn wait_line(state: WaitState) -> u64 {
    let name = match state {
        WaitState::Open => 4,
        WaitState::TimedOut => 8,
        WaitState::Completed | WaitState::Cancelled => 9,
    };
    4 + 32 + name + 3
}

const fn operation_line(state: OperationState) -> u64 {
    let name = match state {
        OperationState::Failed => 6,
        OperationState::Unknown => 7,
        OperationState::Intended => 8,
        OperationState::Confirmed => 9,
        OperationState::Dispatched => 10,
    };
    9 + 64 + name + 3
}

const fn job_line(presence: Presence) -> u64 {
    let name = match presence {
        Presence::Unknown => 7,
        Presence::Gone | Presence::Live => 4,
    };
    3 + 32 + name + 3
}

const EVENT_LINE: u64 = 5 + 32 + 7 + 3;

const fn ended(state: OperationState) -> bool {
    matches!(state, OperationState::Confirmed | OperationState::Failed)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Rows {
    waits: BTreeMap<CorrelationId, WaitState>,
    operations: BTreeMap<OperationId, OperationState>,
    events: u64,
}

impl Rows {
    /// `settled` counts line bytes for rows in terminal states: completed, cancelled or timed-out waits and
    /// confirmed or failed operations.
    fn settled(&self) -> u64 {
        let waits = self
            .waits
            .values()
            .filter(|state| **state != WaitState::Open);
        let operations = self.operations.values().filter(|state| ended(**state));
        waits.map(|state| wait_line(*state)).sum::<u64>()
            + operations.map(|state| operation_line(*state)).sum::<u64>()
    }

    fn lines(&self) -> u64 {
        let waits = self.waits.values().map(|state| wait_line(*state));
        let operations = self.operations.values().map(|state| operation_line(*state));
        waits.sum::<u64>() + operations.sum::<u64>() + EVENT_LINE * self.events
    }

    fn keeps(&self, before: &Self, step: &str) {
        for (id, state) in &before.waits {
            let now = self.waits.get(id);
            assert!(now.is_some(), "{step}: the wait {id:?} left the context");
            if *state != WaitState::Open {
                assert_eq!(now, Some(state), "{step}: a settled wait moved");
            }
        }
        for (id, state) in &before.operations {
            let now = self.operations.get(id);
            assert!(now.is_some(), "{step}: an operation left the context");
            if ended(*state) {
                assert_eq!(now, Some(state), "{step}: an ended operation moved");
            }
        }
    }
}

fn open(case: &mut Scratch, name: &str, now: &Arc<AtomicU64>) -> (Rig, InMemoryPorts, [TaskId; 2]) {
    let dir = case.store(name);
    let reading = Arc::clone(now);
    let clock: HostClock = Arc::new(move || at(reading.load(Ordering::Relaxed)));
    let family = InMemoryPorts::new(0);
    family.clock().set(at(LATE));
    let tasks = fill_capped(&dir, &clock, &family, None, 0, ROOMY);
    (Rig::over(&dir, &clock, &family), family, tasks)
}

fn rows_of(context: &WakeContext) -> Rows {
    let waits = context.waits.iter();
    let operations = context.operations.iter();
    Rows {
        waits: waits
            .map(|wait| (wait.correlation_id, wait.state))
            .collect(),
        operations: operations.map(|row| (row.id, row.state)).collect(),
        events: context.pending_events.len() as u64,
    }
}

struct Walk<'a> {
    rig: &'a Rig,
    family: &'a InMemoryPorts,
    now: &'a AtomicU64,
    task: TaskId,
    lease: Lease,
    seed: u64,
    draw: u128,
    timers: Vec<(CorrelationId, u64)>,
    calls: Vec<CorrelationId>,
    arrived: Vec<(CorrelationId, EventId)>,
    intents: Vec<OperationId>,
    unsettled: Vec<OperationId>,
    refused_calls: usize,
}

const STEPS: [&str; 14] = [
    "register_wait",
    "settle_wait by timeout",
    "settle_wait by completion",
    "run_tool",
    "ask_person",
    "request_effect",
    "dispatch",
    "reconcile_task",
    "commit_step, continue",
    "commit_step, park",
    "a bound completion",
    "settle_wait by a bound completion",
    "record_receipt",
    "reconcile",
];

impl Walk<'_> {
    fn pick(&mut self, bound: usize) -> usize {
        let next = self.seed.wrapping_mul(6_364_136_223_846_793_005);
        self.seed = next.wrapping_add(1_442_695_040_888_963_407);
        (self.seed >> 33) as usize % bound
    }

    fn next_draw(&mut self) -> u128 {
        self.draw += 1;
        self.draw
    }

    fn clock(&self) -> u64 {
        self.now.load(Ordering::Relaxed)
    }

    fn timer(&mut self) -> WaitRequest {
        let deadline = self.clock() + 1_000;
        let wait = wait_at(self.next_draw(), deadline);
        self.timers.push((wait.correlation_id, deadline));
        wait
    }

    fn effect(&mut self) -> EffectRequest {
        let name = format!("walk-{}", self.next_draw());
        let kind = EffectKind::new(&name).expect("a valid label");
        let home = CompartmentId::of(scope_id());
        let id = OperationId::derive(home, self.task, Serves::Goal, &kind, &tracker());
        self.intents.push(id);
        EffectRequest::new(kind, tracker(), name.into_bytes())
    }

    fn completion(&mut self, wait: CorrelationId) -> EventId {
        let key = format!("walk-{}", self.next_draw());
        let done = arrival(&key).with_correlation_id(wait);
        let own = source("own");
        self.family.intake().push(&own, done);
        let taken = self.rig.kernel.intake(&own, 1).expect("the intake");
        assert_eq!(taken.stored.len(), 1, "the completion is stored");
        taken.stored[0]
    }

    fn settle(&self, wait: CorrelationId, by: Settlement) {
        let settled = self.rig.kernel.settle_wait(wait, by);
        assert_eq!(settled, Ok(SettleOutcome::Settled), "the wait {wait:?}");
    }

    fn open_wait(&mut self) -> Option<CorrelationId> {
        let count = self.timers.len() + self.calls.len();
        if count == 0 {
            return None;
        }
        let at = self.pick(count);
        Some(match at.checked_sub(self.timers.len()) {
            None => self.timers.swap_remove(at).0,
            Some(call) => self.calls.swap_remove(call),
        })
    }

    fn observe(&mut self, step: &str) -> (Rows, u64) {
        let kernel = &self.rig.kernel;
        let context = kernel.wake_context(self.task).expect("wake_context");
        let rows = rows_of(&context);
        let jobs = kernel.jobs(self.task).expect("jobs");
        let pairs: Vec<_> = jobs.iter().map(|job| (job.job, job.presence)).collect();
        let run = RunId::mint(at(LATE), self.next_draw()).expect("an id time inside the id range");
        self.rig.take();
        let begun = kernel.begin_run(&self.lease, run, &pairs);
        assert!(begun.is_ok(), "{step}: begin_run: {begun:?}");
        let checkpoint = self.rig.take().store.bytes;
        let probed: u64 = pairs.iter().map(|(_, probe)| job_line(*probe)).sum();
        assert_eq!(
            checkpoint,
            rows.lines() + probed,
            "{step}: the checkpoint is a line for each row and each open job"
        );
        (rows, checkpoint)
    }
}

impl Walk<'_> {
    fn register(&mut self) -> usize {
        let wait = self.timer();
        let stored = self.rig.kernel.register_wait(&self.lease, wait);
        assert_eq!(stored, Ok(WaitState::Open), "register_wait");
        0
    }

    /// `step` returns `choice` when it executes the selected operation and `0` when it falls back to
    /// `register()`.
    fn step(&mut self, choice: usize) -> usize {
        let kernel = &self.rig.kernel;
        self.lease = kernel.renew(&self.lease).expect("renew");
        match choice {
            1 if !self.timers.is_empty() => {
                let at = self.pick(self.timers.len());
                let (wait, deadline) = self.timers.swap_remove(at);
                self.now.fetch_max(deadline, Ordering::Relaxed);
                self.settle(wait, Settlement::Timeout);
            }
            2 | 10 => {
                let Some(wait) = self.open_wait() else {
                    return self.register();
                };
                let event = self.completion(wait);
                if choice == 2 {
                    self.settle(wait, Settlement::Completion(event));
                } else {
                    assert_eq!(kernel.bind(event), Ok(Some(self.task)), "bind");
                    self.arrived.push((wait, event));
                }
            }
            3 => {
                let refused = self.pick(4) == 0;
                if refused {
                    let sandbox = self.family.sandbox();
                    sandbox.fail_next_submit(PortErrorKind::Refused);
                }
                let tool = ToolRequest::new(vec![COMMAND_V1]);
                match kernel.run_tool(&self.lease, tool) {
                    Ok(job) if !refused => self.calls.push(job),
                    Err(KernelError::Refused) if refused => self.refused_calls += 1,
                    other => panic!("run_tool with a refused submit {refused}: {other:?}"),
                }
            }
            4 => {
                let text = Statement::new("proceed").expect("a valid statement");
                let asked = kernel.ask_person(&self.lease, Question::new(text));
                self.calls.push(asked.expect("ask_person"));
            }
            5 => {
                let effect = self.effect();
                let asked = kernel.request_effect(&self.lease, effect);
                asked.expect("request_effect");
            }
            6 if !self.intents.is_empty() => {
                let at = self.pick(self.intents.len());
                let id = self.intents.swap_remove(at);
                match self.pick(3) {
                    1 => self.family.destination().lose_next_response(),
                    2 => self.family.destination().drop_next_request(),
                    _ => {}
                }
                let sent = kernel.dispatch(&self.lease, id);
                let known = matches!(sent, Ok(_) | Err(KernelError::OutcomeUnknown));
                assert!(known, "dispatch: {sent:?}");
                if !sent.is_ok_and(ended) {
                    self.unsettled.push(id);
                }
            }
            7 => kernel.reconcile_task(self.task).expect("reconcile_task"),
            8 => {
                let (wait, effect) = (self.timer(), self.effect());
                let onward = Step::new(Vec::new(), vec![wait], vec![effect], StepEnd::Continue);
                let stepped = kernel.commit_step(&self.lease, onward);
                stepped.expect("the continuing step");
            }
            9 => {
                let wait = self.timer();
                let (id, deadline) = self.timers.pop().expect("the timer this step made");
                let park = Step::new(Vec::new(), vec![wait], Vec::new(), StepEnd::Park);
                kernel
                    .commit_step(&self.lease, park)
                    .expect("the parking step");
                self.now.fetch_max(deadline, Ordering::Relaxed);
                self.settle(id, Settlement::Timeout);
                self.lease = kernel.claim(self.task).expect("the claim behind the park");
            }
            11 if !self.arrived.is_empty() => {
                let at = self.pick(self.arrived.len());
                let (wait, event) = self.arrived.swap_remove(at);
                self.settle(wait, Settlement::Completion(event));
            }
            12 | 13 if !self.unsettled.is_empty() => {
                let at = self.pick(self.unsettled.len());
                let id = self.unsettled.swap_remove(at);
                let settled = if choice == 12 {
                    let receipt = Receipt::new("walk").expect("a valid receipt");
                    kernel.record_receipt(id, receipt)
                } else {
                    kernel.reconcile(id)
                };
                let known = matches!(settled, Ok(_) | Err(KernelError::IllegalTransition));
                assert!(known, "{}: {settled:?}", STEPS[choice]);
            }
            _ => return self.register(),
        }
        choice
    }
}

const WALK: usize = 320;
const SEEDS: [u64; 6] = [1, 2, 3, 5, 8, 13];

#[test]
fn no_verb_takes_a_settled_row_out_of_a_tasks_checkpoint() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-walk");
    let mut spans = [Span::EMPTY; STEPS.len()];
    for seed in SEEDS {
        let now = Arc::new(AtomicU64::new(LATE));
        let (rig, family, [task, _]) = open(&mut case, &format!("walk-{seed}"), &now);
        let lease = rig.kernel.claim(task).expect("claim");
        let mut walk = Walk {
            rig: &rig,
            family: &family,
            now: &now,
            task,
            lease,
            seed,
            draw: 1_000,
            timers: Vec::new(),
            calls: Vec::new(),
            arrived: Vec::new(),
            intents: Vec::new(),
            unsettled: Vec::new(),
            refused_calls: 0,
        };
        let (mut rows, mut checkpoint) = walk.observe("the start");
        let mut taken = [0_usize; STEPS.len()];
        let (mut falls, mut largest) = (0_u64, 0_u64);
        for nth in 0..WALK {
            let choice = walk.pick(STEPS.len());
            let did = walk.step(choice);
            taken[did] += 1;
            let step = format!("seed {seed}, step {nth}, {}", STEPS[did]);
            let (next, bytes) = walk.observe(&step);
            next.keeps(&rows, &step);
            assert!(
                next.settled() >= rows.settled(),
                "{step}: the settled lines hold fewer bytes"
            );
            assert!(
                bytes >= next.settled(),
                "{step}: a checkpoint shorter than its settled lines"
            );
            if bytes < checkpoint {
                falls += 1;
                largest = largest.max(checkpoint - bytes);
            }
            spans[did].take((&rows, checkpoint), (&next, bytes));
            (rows, checkpoint) = (next, bytes);
        }
        rig.kernel.cancel_task(task).expect("cancel_task");
        let context = rig.kernel.wake_context(task);
        let last = rows_of(&context.expect("the cancelled task's context"));
        last.keeps(&rows, "cancel_task");
        let open = last
            .waits
            .values()
            .filter(|state| **state == WaitState::Open);
        assert_eq!(open.count(), 0, "the cancel settles each open wait");
        let ended = last.operations.values().filter(|state| ended(**state));
        println!(
            "past_limit: walk seed {seed}: {WALK} steps; {} wait rows; {} operation rows, {} confirmed or failed; the last checkpoint {checkpoint} bytes, {} of them settled lines; the checkpoint fell at {falls} steps, by {largest} bytes at most; behind the cancel the settled lines hold {} bytes",
            last.waits.len(),
            last.operations.len(),
            ended.count(),
            rows.settled(),
            last.settled()
        );
        let tally: Vec<String> = STEPS
            .iter()
            .zip(taken)
            .map(|(name, count)| format!("{name} {count}"))
            .collect();
        println!(
            "past_limit: walk seed {seed}: {}; of the tool calls {} met a refused submit",
            tally.join("; "),
            walk.refused_calls
        );
    }
    for (name, span) in STEPS.iter().zip(spans) {
        let [waits, operations, checkpoint, settled] = span.changes;
        println!(
            "past_limit: walk: {name}: {} steps; wait rows {:+} to {:+}; operation rows {:+} to {:+}; checkpoint bytes {:+} to {:+}; bytes of settled lines {:+} to {:+}",
            span.steps,
            waits[0],
            waits[1],
            operations[0],
            operations[1],
            checkpoint[0],
            checkpoint[1],
            settled[0],
            settled[1]
        );
    }
    case.remove();
}

/// `changes` stores `[min, max]` per-step deltas for wait row count, operation row count, checkpoint bytes
/// and settled-line bytes.
#[derive(Clone, Copy)]
struct Span {
    steps: usize,
    changes: [[i64; 2]; 4],
}

impl Span {
    const EMPTY: Self = Self {
        steps: 0,
        changes: [[i64::MAX, i64::MIN]; 4],
    };

    fn take(&mut self, before: (&Rows, u64), after: (&Rows, u64)) {
        let sizes = |(rows, checkpoint): (&Rows, u64)| {
            let (waits, operations) = (rows.waits.len() as u64, rows.operations.len() as u64);
            [waits, operations, checkpoint, rows.settled()]
        };
        self.steps += 1;
        let (before, after) = (sizes(before), sizes(after));
        for (n, change) in self.changes.iter_mut().enumerate() {
            let moved = after[n].cast_signed() - before[n].cast_signed();
            *change = [change[0].min(moved), change[1].max(moved)];
        }
    }
}

#[derive(Default)]
struct Script {
    exit: Option<RunRequest>,
    again: bool,
    draw: u128,
    job: Option<CorrelationId>,
    replies: Vec<String>,
}

struct Exits {
    script: Arc<Mutex<Script>>,
    now: Arc<AtomicU64>,
    stage: u8,
}

fn label(reply: &RunReply) -> String {
    match reply {
        RunReply::WakeContext(context) => format!("WakeContext({} waits)", context.waits.len()),
        RunReply::Record(_) => "Record".to_owned(),
        RunReply::Stepped => "Stepped".to_owned(),
        RunReply::Wait(state) => format!("Wait({state:?})"),
        RunReply::Effect(_, state) => format!("Effect({state:?})"),
        RunReply::Correlation(_) => "Correlation".to_owned(),
        RunReply::Model(output) => format!("Model({} bytes)", output.len()),
        RunReply::JobLog { next, .. } => format!("JobLog(next {next})"),
        RunReply::Refused(refusal) => format!("Refused({refusal:?})"),
        RunReply::Presence(presence) => format!("Presence({presence:?})"),
        RunReply::RowKeys { keys, more } => format!("RowKeys({} keys, more {more})", keys.len()),
    }
}

impl Exits {
    fn park(&self, script: &mut Script) -> PeerMove {
        script.draw += 1;
        let wait = wait_at(script.draw, self.now.load(Ordering::Relaxed) + 1_000);
        let park = Step::new(Vec::new(), vec![wait], Vec::new(), StepEnd::Park);
        PeerMove::Ask(RunRequest::CommitStep(park))
    }
}

impl ScriptedPeer for Exits {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let script = Arc::clone(&self.script);
        let mut script = script.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(reply) = reply {
            script.replies.push(label(reply));
        }
        let refused = matches!(reply, Some(RunReply::Refused(_)));
        let stage = self.stage;
        self.stage += 1;
        let again = PeerMove::Ask(RunRequest::ModelCall(Vec::new()));
        match stage {
            0 => PeerMove::Ask(RunRequest::ModelCall(append(0))),
            1 if refused && script.exit.is_some() => {
                PeerMove::Ask(script.exit.take().expect("the exit the test set"))
            }
            1 if refused && script.again => {
                self.stage = 3;
                again
            }
            2 if script.again => {
                if let Some(RunReply::Correlation(id)) = reply {
                    script.job = Some(*id);
                }
                again
            }
            1..=3 => {
                self.stage = 4;
                self.park(&mut script)
            }
            _ => PeerMove::Exit,
        }
    }
}

fn pass_until_end(worker: &mut Worker, rig: &Rig) -> (EndCause, Turn, Vec<Turn>) {
    let (mut whole, mut relayed) = (NONE, Vec::new());
    for _ in 0..64 {
        let pass = worker.pass();
        let cost = rig.take();
        whole = whole.and(&cost, 1);
        match pass.did {
            PassKind::Ended(cause) => return (cause, whole, relayed),
            PassKind::Relayed(_) => relayed.push(cost),
            _ => {}
        }
    }
    panic!("the wake has no end within 64 passes");
}

fn row_counts(rig: &Rig, task: TaskId) -> [usize; 2] {
    let context = rig.kernel.wake_context(task).expect("wake_context");
    rig.take();
    [context.waits.len(), context.operations.len()]
}

fn sent(relayed: &[Turn]) -> Vec<u64> {
    let asked = relayed.iter().filter(|turn| turn.sent > 0);
    asked.map(|turn| turn.sent).collect()
}

const REFUSED: &str = "Refused(Recover(Compact))";
const EXITS: [&str; 10] = [
    "ModelCall",
    "WakeContext",
    "RowKeys",
    "Read",
    "CommitStep",
    "RequestEffect",
    "RegisterWait",
    "RunTool",
    "JobRead",
    "AskPerson",
];
const PLAIN: usize = 128;
/// A seeking pass lists a woken task one millisecond past the expiry of its last lease.
const NEXT_WAKE_MS: u64 = LEASE_TERM_MS + 2_000;

fn exit(kind: &str, script: &Script, task: TaskId, now: u64) -> Option<RunRequest> {
    let onward = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Continue);
    let effect = EffectKind::new("exit").expect("a valid label");
    let text = Statement::new("proceed").expect("a valid statement");
    Some(match kind {
        "ModelCall" => return None,
        "WakeContext" => RunRequest::WakeContext,
        "RowKeys" => RunRequest::RowKeys { after: None },
        "Read" => RunRequest::Read(Key::Task(task)),
        "CommitStep" => RunRequest::CommitStep(onward),
        "RequestEffect" => {
            RunRequest::RequestEffect(EffectRequest::new(effect, tracker(), b"exit".to_vec()))
        }
        "RegisterWait" => RunRequest::RegisterWait(wait_at(script.draw, now + 1_000)),
        "RunTool" => RunRequest::RunTool(ToolRequest::new(vec![COMMAND_V1])),
        "JobRead" => RunRequest::JobRead {
            job: script.job.expect("the job of the tool call"),
            from: 0,
            max: 0,
        },
        _ => RunRequest::AskPerson(Question::new(text)),
    })
}

fn limit_at(rig: &Rig, lines: usize) -> u64 {
    let limit = (RULES + APPEND) as u64 + LINE * lines as u64;
    rig.gauge.limit.store(limit, Ordering::Relaxed);
    limit
}

fn wakes(rig: &Rig, task: TaskId, now: &AtomicU64, count: usize) {
    for wake in 0..count {
        let draw = 1_000 + wake as u128;
        let (lease, _) = rig.begin(task, draw);
        park(rig, &lease, draw, now);
    }
}

#[test]
fn past_the_limit_no_request_of_a_run_brings_a_model_answer_back() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-relay");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, _family, [task, other]) = open(&mut case, "relay", &now);
    rig.kernel.cancel_task(other).expect("cancel_task");
    let limit = limit_at(&rig, LIMIT_LINES);
    wakes(&rig, task, &now, LIMIT_LINES + 1);
    let first = Script {
        draw: 10_000,
        ..Script::default()
    };
    let script = Arc::new(Mutex::new(first));
    let runner = Arc::new(InMemoryRunner::default());
    let (held, clock) = (Arc::clone(&script), Arc::clone(&now));
    runner.on_submit(Box::new(move |_| {
        Box::new(Exits {
            script: Arc::clone(&held),
            now: Arc::clone(&clock),
            stage: 0,
        })
    }));
    let limits = RunLimits::new(8, 60_000, PAGE);
    let sources = vec![source("own")];
    let worker = Worker::new(rig.ports.clone(), runner, sources, limits).expect("a worker");
    let mut worker = worker.with_model(policy(), Cost::from_billionths(ROOMY));
    rig.take();
    println!("past_limit: the model port answers a prompt over {limit} bytes as too long");
    let mut last = 0;
    let mut seen = Vec::new();
    for kind in EXITS {
        let woken = now.fetch_add(NEXT_WAKE_MS, Ordering::Relaxed) + NEXT_WAKE_MS;
        {
            let mut script = script.lock().unwrap_or_else(PoisonError::into_inner);
            script.draw += 1;
            script.exit = exit(kind, &script, task, woken);
            script.again = true;
            script.replies.clear();
        }
        let before = row_counts(&rig, task);
        let (cause, _, relayed) = pass_until_end(&mut worker, &rig);
        let after = row_counts(&rig, task);
        let sent = sent(&relayed);
        assert_eq!(cause, EndCause::Parked, "{kind}: the run parks");
        let script = script.lock().unwrap_or_else(PoisonError::into_inner);
        let replies: Vec<&str> = script.replies.iter().map(String::as_str).collect();
        let [REFUSED, between @ .., REFUSED, "Stepped"] = &replies[..] else {
            panic!("{kind}: the run's replies are {replies:?}");
        };
        match between {
            [] => assert_eq!(kind, "ModelCall", "the second call stands alone"),
            [reply] => assert!(!reply.starts_with("Refused"), "{kind}: {reply}"),
            _ => panic!("{kind}: the run's replies are {replies:?}"),
        }
        let [one, two] = sent[..] else {
            panic!("{kind}: the run's requests hold {sent:?} bytes");
        };
        assert!(one > limit && two >= one, "{kind}: {one} then {two} bytes");
        assert!(one >= last + LINE, "{kind}: each wake adds a settled wait");
        last = one;
        seen.push((kind, before, after, one));
        println!(
            "past_limit: {kind}: the replies {between:?}; the model call before it sends {one} bytes and the one behind it {two}; both too long"
        );
        if let [_, asked, _] = &relayed[..] {
            println!("past_limit: {kind}: the request costs: {}", line(asked));
        }
    }
    let mut whole = NONE;
    for wake in 0..PLAIN {
        {
            let mut script = script.lock().unwrap_or_else(PoisonError::into_inner);
            script.again = false;
            script.replies.clear();
        }
        now.fetch_add(NEXT_WAKE_MS, Ordering::Relaxed);
        let (cause, cost, relayed) = pass_until_end(&mut worker, &rig);
        let sent = sent(&relayed);
        assert_eq!(
            cause,
            EndCause::Parked,
            "refused wake {wake}: the run parks"
        );
        let script = script.lock().unwrap_or_else(PoisonError::into_inner);
        let replies: Vec<&str> = script.replies.iter().map(String::as_str).collect();
        assert_eq!(replies, [REFUSED, "Stepped"], "refused wake {wake}");
        let [one] = sent[..] else {
            panic!("refused wake {wake}: the run's requests hold {sent:?} bytes");
        };
        assert!(one > last, "refused wake {wake}: {one} bytes behind {last}");
        last = one;
        if wake == 0 {
            let policy = (RULES + APPEND) as u64;
            let next = seen.iter().skip(1).map(|exit| exit.3).chain([one]);
            for ((kind, before, after, own), next) in seen.iter().zip(next) {
                println!(
                    "past_limit: {kind}: the run and its park: wait rows {} to {}, operation rows {} to {}; this run's checkpoint {} bytes, the next run's {}",
                    before[0],
                    after[0],
                    before[1],
                    after[1],
                    own - policy,
                    next - policy
                );
            }
        }
        whole = whole.and(&cost, 1);
        if wake % 64 == 0 || wake + 1 == PLAIN {
            println!("past_limit: refused wake {wake}: {}", line(&cost));
        }
    }
    println!(
        "past_limit: {PLAIN} refused wakes of one model call and a park: {}",
        line(&whole)
    );
    let alerts = restart_alerts(&rig);
    assert_eq!(
        alerts,
        [],
        "each park's step keeps the task under the bound"
    );
    println!(
        "past_limit: behind them status lists {} alerts of the restart bound",
        alerts.len()
    );
    drop(worker);
    case.remove();
}

fn bare() -> ModelPolicy {
    let model = ModelVersion::new("model-1").expect("a valid model version");
    let rules = InstructionVersion::new("rules-0").expect("a valid instruction version");
    ModelPolicy::new(model, rules, Vec::new(), ANSWER as u32)
}

fn is_answered(outcome: Result<ModelOutcome, KernelError>, wake: usize) -> bool {
    match outcome {
        Ok(ModelOutcome::Answered { .. }) => true,
        Ok(refused) if refused == TOO_LONG => false,
        other => panic!("wake {wake}: {other:?}"),
    }
}

const FROM: usize = 62;
const USUAL: usize = LIMIT_LINES;
const SHORT: usize = USUAL + RULES / LINE as usize;
const LEAST: usize = SHORT + 1;

#[test]
fn past_the_limit_a_shorter_policy_is_answered_until_the_checkpoint_alone_passes_it() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-host");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, _family, [task, _]) = open(&mut case, "host", &now);
    let limit = limit_at(&rig, LIMIT_LINES);
    println!("past_limit: the model port answers a prompt over {limit} bytes as too long");
    wakes(&rig, task, &now, FROM);
    let bare = bare();
    for wake in FROM..=LEAST + 2 {
        let draw = 1_000 + wake as u128;
        let (lease, run) = rig.begin(task, draw);
        let kernel = &rig.kernel;
        let usual = kernel.model_call(&lease, run, &rig.policy, &append(0), NO_LIMIT);
        let usual_sent = rig.take().sent;
        let ask = |nth: u128, bytes: &[u8]| {
            let run = RunId::mint(at(LATE), 50_000 + 2 * draw + nth);
            let run = run.expect("an id time inside the id range");
            kernel.begin_run(&lease, run, &[]).expect("begin_run");
            rig.take();
            let outcome = kernel.model_call(&lease, run, &bare, bytes, NO_LIMIT);
            (outcome, rig.take().sent)
        };
        let (short, short_sent) = ask(0, &append(0));
        let (least, least_sent) = ask(1, &[]);
        let answers = [usual, short, least].map(|outcome| is_answered(outcome, wake));
        println!(
            "past_limit: wake {wake}: the usual policy sends {usual_sent} bytes, answered {}; with an empty instruction text {short_sent}, answered {}; with an empty append as well {least_sent}, answered {}",
            answers[0], answers[1], answers[2]
        );
        assert_eq!(least_sent, LINE * wake as u64, "the checkpoint alone");
        let expected = [wake <= USUAL, wake <= SHORT, wake <= LEAST];
        assert_eq!(answers, expected, "wake {wake}");
        park(&rig, &lease, draw, &now);
    }
    case.remove();
}

#[test]
fn a_run_past_the_limit_by_its_own_turns_is_answered_in_its_tasks_next_run() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-turns");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, _family, [task, _]) = open(&mut case, "turns", &now);
    let limit = limit_at(&rig, 1) + 3 * EACH;
    rig.gauge.limit.store(limit, Ordering::Relaxed);
    let (lease, run) = rig.begin(task, 1_000);
    let within: Vec<u64> = (0..4).map(|turn| rig.ask(&lease, run, turn).sent).collect();
    let kernel = &rig.kernel;
    let mut refused = Vec::new();
    for turn in 4..6 {
        let outcome = kernel.model_call(&lease, run, &rig.policy, &append(turn), NO_LIMIT);
        assert_eq!(outcome, Ok(TOO_LONG), "turn {turn}");
        refused.push(rig.take().sent);
    }
    park(&rig, &lease, 1_000, &now);
    let (lease, run) = rig.begin(task, 1_001);
    let next = rig.ask(&lease, run, 0).sent;
    assert_eq!(
        next,
        (RULES + APPEND) as u64 + LINE,
        "the next run's first request"
    );
    println!(
        "past_limit: control: a limit of {limit} bytes; one run's requests {within:?} are answered and {refused:?} are too long; the next run's first request of {next} bytes is answered"
    );
    case.remove();
}

#[test]
fn past_the_limit_a_finish_ends_the_task_and_a_later_event_starts_a_task_with_no_settled_row() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-ends");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, family, [task, other]) = open(&mut case, "ends", &now);
    limit_at(&rig, LIMIT_LINES);
    wakes(&rig, task, &now, LIMIT_LINES + 1);
    let kernel = &rig.kernel;
    let (lease, run) = rig.begin(task, 2_000);
    let outcome = kernel.model_call(&lease, run, &rig.policy, &append(0), NO_LIMIT);
    assert_eq!(outcome, Ok(TOO_LONG), "the task is past the limit");
    let finish = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Finish);
    kernel
        .commit_step(&lease, finish)
        .expect("the finishing step");
    let finished = kernel.claim(task);
    assert_eq!(finished, Err(KernelError::IllegalTransition), "a claim");
    let kept = rows_of(&kernel.wake_context(task).expect("wake_context"));
    assert_eq!(
        kept.waits.len(),
        LIMIT_LINES + 1,
        "the finished task's waits"
    );

    let own = source("own");
    family.intake().push(&own, arrival("later"));
    let taken = kernel.intake(&own, 1).expect("the intake");
    let bound = kernel.bind(taken.stored[0]).expect("bind");
    let next = bound.expect("a task for the later event");
    assert!(
        next != task && next != other,
        "the later event's task is new"
    );
    let fresh = rows_of(&kernel.wake_context(next).expect("wake_context"));
    assert_eq!((fresh.waits.len(), fresh.events), (0, 1), "the new task");
    let (lease, run) = rig.begin(next, 3_000);
    let sent = rig.ask(&lease, run, 0).sent;
    assert_eq!(sent, (RULES + APPEND) as u64 + EVENT_LINE, "the new task");

    kernel.cancel_task(next).expect("cancel_task");
    let cancelled = kernel.claim(next);
    assert_eq!(cancelled, Err(KernelError::IllegalTransition), "a claim");
    println!(
        "past_limit: ends: a claim of the finished task answers {finished:?} and its context keeps {} waits; a later event of the source makes a task whose first request of {sent} bytes is answered; a claim of that task behind its cancel answers {cancelled:?}",
        kept.waits.len()
    );
    case.remove();
}

const NEWEST: usize = 8;

fn hex(bytes: &[u8]) -> String {
    let digits = bytes.iter().map(|byte| format!("{byte:02x}"));
    digits.collect()
}

/// Settled waits contribute at most `NEWEST + 1` lines to the checkpoint payload.
fn bounded(context: &WakeContext) -> Vec<u8> {
    let id = |wait: &Wait| hex(&wait.correlation_id.to_bytes());
    let open = context
        .waits
        .partition_point(|wait| wait.state == WaitState::Open);
    let (open, settled) = context.waits.split_at(open);
    let (older, newest) = settled.split_at(settled.len().saturating_sub(NEWEST));
    let mut text = String::new();
    for wait in open {
        text += &format!("wait {} Open\n", id(wait));
    }
    if let (Some(first), Some(last)) = (older.first(), older.last()) {
        let count = older.len();
        text += &format!("waits {count} settled from {} to {}\n", id(first), id(last));
    }
    for wait in newest {
        text += &format!("wait {} {:?}\n", id(wait), wait.state);
    }
    for event in &context.pending_events {
        text += &format!("event {} Pending\n", hex(&event.to_bytes()));
    }
    text.into_bytes()
}

#[test]
fn a_checkpoint_entry_that_stands_at_the_runs_id_is_the_one_its_requests_carry() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-stored");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, _family, [task, _]) = open(&mut case, "stored", &now);
    let limit = limit_at(&rig, LIMIT_LINES);
    let home = CompartmentId::of(scope_id());
    let kernel = &rig.kernel;
    let (mut whole, mut longest) = (0, 0);
    for wake in 0..WAKES {
        let draw = 1_000 + wake as u128;
        let lease = kernel.claim(task).expect("claim");
        let run = RunId::mint(at(LATE), draw).expect("an id time inside the id range");
        let context = kernel.wake_context(task).expect("wake_context");
        assert!(context.operations.is_empty(), "the task asks no effect");
        let short = bounded(&context);
        let context = TraceContext::new(task, run, Cost::from_billionths(0), scope_id(), home);
        let payload = TracePayload::Bytes(short.clone());
        let minted = kernel.record_trace(&context, TraceLabel::Checkpoint.kind(), payload);
        let minted = Key::TraceEntry(minted.expect("record_trace"));
        let row = rig.store.get(&minted).expect("the store answers");
        let Some(Record::TraceEntry(mut entry)) = row.map(Versioned::into_record) else {
            panic!("the minted entry stands");
        };
        let checkpoint = run_entry_id(run, TraceLabel::Checkpoint, 0);
        entry.id = checkpoint;
        let placed = Transaction::new().put(Record::TraceEntry(entry), Expect::Absent);
        rig.store.commit(placed).expect("the entry lands");
        rig.take();
        assert_eq!(
            kernel.begin_run(&lease, run, &[]),
            Ok(checkpoint),
            "begin_run"
        );
        assert_eq!(
            rig.take().store.bytes,
            0,
            "begin_run keeps the standing entry"
        );
        let sent = rig.ask(&lease, run, 0).sent;
        assert_eq!(sent, (RULES + APPEND + short.len()) as u64, "wake {wake}");
        (whole, longest) = (whole + sent, longest.max(sent));
        if wake % 64 == 0 {
            println!(
                "past_limit: stored checkpoint: wake {wake}: the first request holds {sent} bytes and is answered"
            );
        }
        park(&rig, &lease, draw, &now);
    }
    assert!(longest <= limit, "each request stays under the limit");
    println!(
        "past_limit: stored checkpoint: {WAKES} wakes of one turn send {whole} request bytes; the longest request holds {longest} bytes under a limit of {limit}"
    );
    case.remove();
}

#[test]
fn an_unsent_intent_of_a_finding_moves_to_the_task_that_asks_it_again() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-intent");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, family, _) = open(&mut case, "intent", &now);
    let kernel = &rig.kernel;
    let own = source("own");
    let subject = SubjectId::mint(at(LATE), 7).expect("an id time inside the id range");
    let report = EventKind::new("report").expect("a valid label");
    for key in ["finding-a", "finding-b"] {
        let key = DeliveryKey::new(key).expect("a valid key");
        let found = Arrival::new(key, report.clone(), vec![subject], b"payload".to_vec());
        family.intake().push(&own, found);
    }
    let taken = kernel.intake(&own, 2).expect("the intake");
    assert_eq!(taken.stored.len(), 2, "both events are stored");
    let [first, second] = [0, 1].map(|n| {
        let bound = kernel.bind(taken.stored[n]).expect("bind");
        bound.expect("a task for the finding's event")
    });
    let leases = [first, second].map(|task| kernel.claim(task).expect("claim"));
    let ask = |lease: &Lease, label: &str| {
        let kind = EffectKind::new(label).expect("a valid label");
        let effect = EffectRequest::new(kind, tracker(), label.as_bytes().to_vec());
        kernel
            .request_effect(lease, effect)
            .expect("request_effect")
    };
    let listed = |task: TaskId, id: OperationId| {
        let context = kernel.wake_context(task).expect("wake_context");
        rows_of(&context).operations.get(&id).copied()
    };
    let (intended, confirmed) = (OperationState::Intended, OperationState::Confirmed);

    let unsent = ask(&leases[0], "unsent");
    assert_eq!(
        listed(first, unsent),
        Some(intended),
        "the first task's intent"
    );
    assert_eq!(ask(&leases[1], "unsent"), unsent, "one finding, one id");
    assert_eq!(
        listed(first, unsent),
        None,
        "the intent left the first task"
    );
    assert_eq!(listed(second, unsent), Some(intended), "the second task's");

    let sent = ask(&leases[0], "sent");
    assert_eq!(kernel.dispatch(&leases[0], sent), Ok(confirmed), "dispatch");
    assert_eq!(ask(&leases[1], "sent"), sent, "one finding, one id");
    assert_eq!(listed(first, sent), Some(confirmed), "a sent row stays");
    assert_eq!(listed(second, sent), None, "a sent row stays");
    println!(
        "past_limit: one finding, two tasks: an unsent intent moves to the task that asks it again and takes {} bytes out of the first task's checkpoint; a confirmed operation stays with its task",
        operation_line(intended)
    );
    case.remove();
}

struct GivesUp {
    replies: Arc<Mutex<Vec<String>>>,
}

impl ScriptedPeer for GivesUp {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            return PeerMove::Ask(RunRequest::ModelCall(append(0)));
        };
        let mut replies = self.replies.lock().unwrap_or_else(PoisonError::into_inner);
        replies.push(label(reply));
        PeerMove::Exit
    }
}

const ROUNDS: usize = RESTART_BOUND as usize + 16;
const RESTED_ROUNDS: usize = 11;

fn restart_alerts(rig: &Rig) -> Vec<(Key, bool)> {
    let status = rig.kernel.status().expect("status");
    let restarts = status
        .alerts
        .iter()
        .filter(|standing| standing.alert.kind() == AlertKind::RestartBound);
    restarts
        .map(|standing| (standing.alert.subject(), standing.recorded))
        .collect()
}

#[test]
fn past_the_limit_a_run_that_ends_with_no_step_takes_eight_grants_and_a_ninth_behind_the_rest() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "past-limit-bound");
    let now = Arc::new(AtomicU64::new(LATE));
    let (rig, _family, [task, other]) = open(&mut case, "bound", &now);
    rig.kernel.cancel_task(other).expect("cancel_task");
    limit_at(&rig, LIMIT_LINES);
    wakes(&rig, task, &now, LIMIT_LINES + 1);
    let replies = Arc::new(Mutex::new(Vec::new()));
    let runner = Arc::new(InMemoryRunner::default());
    let seen = Arc::clone(&replies);
    runner.on_submit(Box::new(move |_| {
        Box::new(GivesUp {
            replies: Arc::clone(&seen),
        })
    }));
    let limits = RunLimits::new(8, 60_000, PAGE);
    let sources = vec![source("own")];
    let worker = Worker::new(rig.ports.clone(), runner, sources, limits).expect("a worker");
    let mut worker = worker.with_model(policy(), Cost::from_billionths(ROOMY));
    rig.take();
    let (mut ends, mut idle, mut whole) = (Vec::new(), 0, NONE);
    for round in 0..ROUNDS {
        now.fetch_add(NEXT_WAKE_MS, Ordering::Relaxed);
        let mut quiet = 0;
        while quiet < 2 {
            let pass = worker.pass();
            whole = whole.and(&rig.take(), 1);
            match pass.did {
                PassKind::Ended(cause) => {
                    ends.push((round, cause));
                    break;
                }
                PassKind::Idle => quiet += 1,
                _ => {}
            }
        }
        idle += usize::from(quiet == 2);
    }
    let bound = RESTART_BOUND as usize;
    let rested = bound - 1 + RESTED_ROUNDS;
    let granted = bound + 1;
    let rounds: Vec<(usize, EndCause)> = (0..bound)
        .chain([rested])
        .map(|round| (round, EndCause::PeerGone))
        .collect();
    assert_eq!(ends, rounds, "the runs");
    let replies = replies.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(*replies, vec![REFUSED; granted], "each run's one reply");
    assert_eq!(idle, ROUNDS - granted, "the rounds behind the bound");
    let held = rig.kernel.claim(task);
    assert_eq!(held, Err(KernelError::RestartBound), "a claim at the bound");
    let alerts = restart_alerts(&rig);
    assert_eq!(alerts, [(Key::Task(task), true)], "the restart alert");
    println!(
        "past_limit: a run that ends with no step: {granted} grants, each with one model call refused as too long; {idle} later rounds stay idle; a claim answers {held:?}; status lists {} recorded alert of the restart bound; in all: {}",
        alerts.len(),
        line(&whole)
    );
    drop(worker);
    case.remove();
}
