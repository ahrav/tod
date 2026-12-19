#![cfg(billed_cost)]

use std::sync::{Arc, Mutex, PoisonError};

use tod_core::port_error::PortError;
use tod_core::ports::model_access::{
    InMemoryModelAccess, ModelAccess, ModelAnswer, ModelError, ModelFault, ModelRequest, Submitted,
};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Authority, Budget, CompartmentId, CorrelationId, Cost, InstructionVersion, Key, ModelVersion,
    RunId, Scope, ScopeId, Serves, Spend, Task, TaskId, Timestamp, TraceEntry, WorkerId,
};
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{Lease, ModelOutcome, ModelPolicy};
use tod_kernel::{DenialKind, Kernel, KernelError};

const START: u64 = 1_800_000_000_000;
const NO_LIMIT: Cost = Cost::from_billionths(u64::MAX);
const ROOMY: u64 = 1 << 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bill {
    TwiceTheQuote,
    HalfTheQuote,
    Nothing,
    Unstated,
}

struct Faults {
    inner: InMemoryModelAccess,
    fault: ModelFault,
    bill: Bill,
    seen: Mutex<Vec<(Cost, Option<Cost>)>>,
}

impl ModelAccess for Faults {
    fn submit(&self, correlation: CorrelationId, request: &[u8]) -> Result<Submitted, PortError> {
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
        let quote = self.quote(
            request.model,
            request.prompt.len() as u64,
            request.max_output,
        );
        let _served = self.inner.call(correlation, request);
        let billed = match self.bill {
            Bill::TwiceTheQuote => Some(Cost::from_billionths(quote.billionths() * 2)),
            Bill::Nothing => Some(Cost::from_billionths(0)),
            Bill::HalfTheQuote => Some(Cost::from_billionths(quote.billionths() / 2)),
            Bill::Unstated => None,
        };
        let error = ModelError::new(self.fault, "made");
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.push((quote, billed));
        Err(match billed {
            Some(cost) => error.with_cost(cost),
            None => error,
        })
    }
}

struct World {
    memory: InMemoryPorts,
    kernel: Kernel,
    model: Arc<Faults>,
    scope: ScopeId,
    lease: Lease,
    run: RunId,
    policy: ModelPolicy,
}

fn at() -> Timestamp {
    Timestamp::from_millis(START)
}

fn world(fault: ModelFault, bill: Bill, cap: u64) -> World {
    let memory = InMemoryPorts::new(7);
    memory.record_store().set(at());
    let scope = ScopeId::mint(at(), 1).expect("a time inside the id range");
    let home = CompartmentId::of(scope);
    let authority = Authority::empty().with_read(home);
    let budget = Budget::capped_at(Cost::from_billionths(cap));
    let task = TaskId::mint(at(), 2).expect("a time inside the id range");
    let rows = [
        Record::Scope(Scope::new(scope, authority, budget, home, at())),
        Record::Task(Task::new(task, Serves::Goal, scope, home, at())),
    ];
    for row in rows {
        let put = Transaction::new().put(row, Expect::Absent);
        assert_eq!(memory.record_store().commit(put), Ok(()));
    }
    let inner = InMemoryModelAccess::new(11);
    let seen = Mutex::default();
    let model = Arc::new(Faults {
        inner,
        fault,
        bill,
        seen,
    });
    let mut ports = memory.ports();
    ports.model_access = model.clone();
    let worker = WorkerId::mint(at(), 3).expect("a time inside the id range");
    let kernel = Kernel::new(ports, worker);
    let lease = kernel.claim(task).expect("a new task is claimable");
    let run = RunId::mint(at(), 4).expect("a time inside the id range");
    kernel.begin_run(&lease, run, &[]).expect("the run begins");
    let model_version = ModelVersion::new("small").expect("a model name of 1 to 256 bytes");
    let rules = InstructionVersion::new("rules-1").expect("a version of 1 to 256 bytes");
    let text = b"Answer in one line.\n".to_vec();
    let policy = ModelPolicy::new(model_version, rules, text, 64);
    World {
        memory,
        kernel,
        model,
        scope,
        lease,
        run,
        policy,
    }
}

impl World {
    fn turn(&self, n: usize) -> Result<ModelOutcome, KernelError> {
        let append = format!("turn {n}: what is next?");
        let (kernel, lease) = (&self.kernel, &self.lease);
        kernel.model_call(lease, self.run, &self.policy, append.as_bytes(), NO_LIMIT)
    }

    fn last(&self) -> (Cost, Option<Cost>) {
        let seen = self
            .model
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *seen.last().expect("a call reached the adapter")
    }

    fn billed(&self) -> u64 {
        let seen = self
            .model
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let costs = seen.iter().filter_map(|call| call.1);
        costs.map(Cost::billionths).sum()
    }

    fn spend(&self) -> Spend {
        let row = self.memory.record_store().get(&Key::Spend(self.scope));
        let Some(Record::Spend(spend)) = row.expect("a read").map(|row| row.into_record()) else {
            panic!("the scope holds a spend row");
        };
        spend
    }

    fn entry(&self, label: TraceLabel, position: u64) -> Option<TraceEntry> {
        let id = run_entry_id(self.run, label, position);
        let row = self.memory.record_store().get(&Key::TraceEntry(id));
        match row.expect("a read")?.into_record() {
            Record::TraceEntry(entry) => Some(entry),
            other => panic!("a trace key holds {other:?}"),
        }
    }

    fn notes(&self) -> usize {
        let rows = self.memory.record_store().scan(RecordKind::Note);
        rows.expect("the store scans its notes").len()
    }
}

#[test]
fn a_fault_that_carries_its_cost_settles_that_cost_whole() {
    for fault in ModelFault::ALL {
        for bill in [Bill::TwiceTheQuote, Bill::HalfTheQuote, Bill::Nothing] {
            let world = world(fault, bill, ROOMY);
            let outcome = world.turn(0);
            let (quote, billed) = world.last();
            let billed = billed.expect("a stated bill");
            let Ok(ModelOutcome::Faulted { recovery, charge }) = outcome else {
                panic!("{fault:?} {bill:?}: {outcome:?}");
            };
            assert_eq!((recovery, charge), (fault.recovery(), billed), "{fault:?}");
            let spend = world.spend();
            assert_eq!((spend.settled, spend.holds.len()), (billed, 0), "{fault:?}");
            let entry = world.entry(TraceLabel::Fault, 0).expect("a fault entry");
            assert_eq!(entry.cost, billed, "{fault:?} {bill:?}");
            assert!(world.entry(TraceLabel::Output, 0).is_none(), "{fault:?}");
            let notes = usize::from(billed > quote);
            assert_eq!(world.notes(), notes, "{fault:?} {bill:?}");
            println!(
                "{fault:?}\t{bill:?}\tsettled {}\t{notes} notes",
                billed.billionths()
            );
        }
    }
}

#[test]
fn a_fault_with_no_cost_settles_by_its_class() {
    for fault in ModelFault::ALL {
        let world = world(fault, Bill::Unstated, ROOMY);
        let outcome = world.turn(0);
        let (quote, _) = world.last();
        let Ok(ModelOutcome::Faulted { recovery, charge }) = outcome else {
            panic!("{fault:?}: {outcome:?}");
        };
        assert_eq!((recovery, charge), (fault.recovery(), fault.charge(quote)));
        let spend = world.spend();
        assert_eq!((spend.settled, spend.holds.len()), (fault.charge(quote), 0));
        assert_eq!(world.notes(), 0, "{fault:?}");
        let word = if charge == quote { "the hold" } else { "zero" };
        println!("{fault:?}\tno cost stated\tsettled {word}");
    }
}

#[test]
fn a_scope_is_refused_once_billed_faults_pass_its_cap() {
    let probe = world(ModelFault::Server, Bill::Unstated, ROOMY);
    let _ = probe.turn(0);
    let cap = probe.last().0.billionths() * 4;
    let world = world(ModelFault::Server, Bill::TwiceTheQuote, cap);
    let mut denied = None;
    for n in 0..64 {
        let outcome = world.turn(n);
        if outcome == Err(KernelError::Denied(DenialKind::Budget)) {
            denied = Some(n);
            break;
        }
        let settled = world.spend().settled.billionths();
        println!("turn {n}\tsettled {settled} under a cap of {cap}");
        assert_eq!(settled, world.billed(), "turn {n}");
    }
    let turns = denied.expect("the cap denies a turn");
    let settled = world.spend().settled.billionths();
    let notes = world.notes();
    println!("denied at turn {turns}\tsettled {settled} under a cap of {cap}\t{notes} notes");
    assert!(settled > cap && settled == world.billed());
}
