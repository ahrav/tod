use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::record_store::{CommitError, Expect, Record, Transaction, Versioned};
use tod_core::records::{
    ClaimState, CompartmentId, CorrelationId, DestinationId, Key, Note, Scope, ScopeId, Task,
    TaskId, TaskState,
};
use tod_core::verbs::{ChangeRequest, Lease, NOTE_CHAIN_DEPTH};

use crate::{DenialKind, Kernel, KernelError, Plan};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

/// `admitted` records the greatest citation depth at which the pass admitted each source. `rows` records each
/// key the pass read and its store version, or `None` if the key was absent. `exposed` and `read_private` are
/// the facts the served record's closure owes the actor's task.
#[derive(Default)]
struct Pass {
    admitted: BTreeMap<Key, usize>,
    rows: Vec<(Key, Option<u64>)>,
    exposed: bool,
    read_private: bool,
}

impl Pass {
    /// `fact_commit` builds a put at `version` for facts missing from the actor's task. It returns `None` when
    /// the task already holds every fact required by the closure.
    fn fact_commit(&self, mut task: Task, version: u64) -> Option<Transaction> {
        let stored = (task.exposed, task.read_private);
        task.exposed |= self.exposed;
        task.read_private |= self.read_private;
        if (task.exposed, task.read_private) == stored {
            return None;
        }
        Some(Transaction::new().put(Record::Task(task), Expect::Version(version)))
    }
}

/// What the gate gives a send at the dispatch mark: the scope chain with its versions where every scope
/// publishes to the destination and the task holds at most one of its two facts, else a refusal.
pub(crate) enum Admission {
    Allow(Vec<(Scope, u64)>),
    /// A scope of the chain lacks the destination, or the chain is absent, ill-formed or cyclic.
    Block,
    /// The task is exposed and has read private data.
    Defer,
}

/// The compartment field that every record carries among its four common fields.
fn compartment(record: &Record) -> CompartmentId {
    match record {
        Record::Scope(record) => record.compartment,
        Record::Event(record) => record.compartment,
        Record::Task(record) => record.compartment,
        Record::Wait(record) => record.compartment,
        Record::Operation(record) => record.compartment,
        Record::TraceEntry(record) => record.compartment,
        Record::Subject(record) => record.compartment,
        Record::Link(record) => record.compartment,
        Record::Claim(record) => record.compartment,
        Record::SourceCursor(record) => record.compartment,
        Record::Note(record) => record.compartment,
    }
}

impl Kernel {
    /// The effective read set is the intersection of the read sets of the scope chain from the task's scope
    /// to the root. Admission requires that set to include the requested record's compartment and, for a
    /// note, every cited record's compartment, with every citation path within `NOTE_CHAIN_DEPTH` citations.
    /// A missing task, scope chain, requested row or cited row denies the read, and so does a flagged claim
    /// that is not `Verified` and stands in another scope than the actor's, as the record or a cited row.
    /// After a pass that admits or denies, `read` compares each recorded version with the store's current one,
    /// so the answer rests on rows that held their values at one instant; a mismatch starts a fresh pass.
    /// Before it serves the record, `read` commits the facts the record and its cited rows owe the actor's
    /// task row, in one put under the version the pass read; a conflict of that put starts a fresh pass, and
    /// any other failure of it returns `Unavailable`. After `ATTEMPTS` passes that meet a mismatch or a
    /// conflict, `read` returns `Contended`.
    pub fn read(&self, actor: TaskId, key: &Key) -> Result<Record, KernelError> {
        self.attempt(|| {
            let mut pass = Pass::default();
            let judged = self.read_pass(actor, key, &mut pass);
            let decided = judged.is_ok() || judged.as_ref().err() == Some(&DENIED);
            if decided && !self.unchanged(&pass.rows)? {
                return Ok(Plan::Retry);
            }
            let (record, task, version) = judged?;
            let Some(facts) = pass.fact_commit(task, version) else {
                return Ok(Plan::Done(record));
            };
            match self.ports.record_store.commit(facts) {
                Ok(()) => Ok(Plan::Done(record)),
                Err(CommitError::Conflict(_)) => Ok(Plan::Retry),
                Err(_) => Err(KernelError::Unavailable),
            }
        })
    }

    /// `read_pass` returns the served record, the actor's task, and the task row's store version.
    fn read_pass(
        &self,
        actor: TaskId,
        key: &Key,
        pass: &mut Pass,
    ) -> Result<(Record, Task, u64), KernelError> {
        let task_key = Key::Task(actor);
        let task = self.load::<Task>(&task_key)?;
        pass.rows
            .push((task_key, task.as_ref().map(|(_, version)| *version)));
        let (task, version) = task.ok_or(DENIED)?;
        let chain = self
            .scope_chain(task.scope, &mut pass.rows)?
            .ok_or(DENIED)?;
        let readable = |compartment: CompartmentId| {
            chain
                .iter()
                .all(|(scope, _)| scope.authority.can_read(compartment))
        };
        let record = self.read_row(&task, key, &readable, pass)?;
        if let Record::Note(note) = &record {
            self.check_cited(&task, note, 1, &readable, pass)?;
        }
        Ok((record, task, version))
    }

    /// The requested record and every cited source must satisfy the same admission rules. `read_row` records
    /// the facts an admitted row owes the actor's task.
    fn read_row(
        &self,
        actor: &Task,
        key: &Key,
        readable: &impl Fn(CompartmentId) -> bool,
        pass: &mut Pass,
    ) -> Result<Record, KernelError> {
        let row = self.get(key)?;
        pass.rows
            .push((key.clone(), row.as_ref().map(Versioned::version)));
        let record = row.ok_or(DENIED)?.into_record();
        let exposing = match &record {
            Record::Event(_) => true,
            Record::Claim(claim) => {
                let flagged = claim.untrusted_origin;
                if flagged && claim.state != ClaimState::Verified && claim.scope != actor.scope {
                    return Err(DENIED);
                }
                flagged
            }
            Record::Scope(_)
            | Record::Task(_)
            | Record::Wait(_)
            | Record::Operation(_)
            | Record::TraceEntry(_)
            | Record::Subject(_)
            | Record::Link(_)
            | Record::SourceCursor(_)
            | Record::Note(_) => false,
        };
        if !readable(compartment(&record)) {
            return Err(DENIED);
        }
        pass.exposed |= exposing;
        pass.read_private |= compartment(&record) != actor.compartment;
        Ok(record)
    }

    /// The sources of `note` sit `depth` citations from the note the read names. A source admitted at a depth
    /// of `depth` or more fits the bound from here too, so the pass skips it; a source reached deeper is
    /// checked again, so each key is read at most once for each depth.
    fn check_cited(
        &self,
        actor: &Task,
        note: &Note,
        depth: usize,
        readable: &impl Fn(CompartmentId) -> bool,
        pass: &mut Pass,
    ) -> Result<(), KernelError> {
        for source in &note.sources {
            if depth > NOTE_CHAIN_DEPTH {
                return Err(DENIED);
            }
            if pass
                .admitted
                .get(source)
                .is_some_and(|&reached| reached >= depth)
            {
                continue;
            }
            let cited = self.read_row(actor, source, readable, pass)?;
            if let Record::Note(next) = &cited {
                self.check_cited(actor, next, depth + 1, readable, pass)?;
            }
            pass.admitted.insert(source.clone(), depth);
        }
        Ok(())
    }

    /// The scope records from `scope` to the root with their store versions, or `None` when a scope of the
    /// chain is absent or ill-formed, or the chain returns to a scope it holds. `rows` gains the key and
    /// version of each scope the walk loaded, `None` for an absent one.
    pub(crate) fn scope_chain(
        &self,
        scope: ScopeId,
        rows: &mut Vec<(Key, Option<u64>)>,
    ) -> Result<Option<Vec<(Scope, u64)>>, KernelError> {
        let (mut chain, mut seen, mut next) = (Vec::new(), BTreeSet::new(), Some(scope));
        while let Some(id) = next {
            if !seen.insert(id) {
                return Ok(None);
            }
            let key = Key::Scope(id);
            let loaded = self.load::<Scope>(&key)?;
            rows.push((key, loaded.as_ref().map(|(_, version)| *version)));
            let Some((record, version)) = loaded.filter(|(record, _)| record.is_well_formed())
            else {
                return Ok(None);
            };
            next = record.parent;
            chain.push((record, version));
        }
        Ok(Some(chain))
    }
}

impl Kernel {
    /// The gate's admission of a send of `task` to `to`, judged at the dispatch mark. It loads the scope chain
    /// and records each scope's key and version in `rows`. A chain that is absent, ill-formed or cyclic, or a
    /// scope that lacks the destination, blocks the send; a task that holds both of its facts defers it.
    pub(crate) fn admission(
        &self,
        task: &Task,
        to: &DestinationId,
        rows: &mut Vec<(Key, Option<u64>)>,
    ) -> Result<Admission, KernelError> {
        let chain = self.scope_chain(task.scope, rows)?;
        let Some(chain) = chain.filter(|chain| {
            chain
                .iter()
                .all(|(scope, _)| scope.authority.can_publish(to))
        }) else {
            return Ok(Admission::Block);
        };
        if task.exposed && task.read_private {
            return Ok(Admission::Defer);
        }
        Ok(Admission::Allow(chain))
    }

    /// A run's one path to ask for a change to a scope or a judge record. It refuses an absent task with
    /// `NotFound`, a cancelled one with `TaskCancelled`, a lease the fence refuses with `NotLeased` or
    /// `LeaseLost`, and a task that is not `Running` with `IllegalTransition`. Under a current lease of a
    /// `Running` task it returns `Denied(Oversight)` for every target. It reads neither the target nor the
    /// payload, and writes nothing.
    pub fn propose_change(
        &self,
        lease: &Lease,
        request: ChangeRequest,
    ) -> Result<CorrelationId, KernelError> {
        drop(request);
        let (task, _) = self.fetch::<Task>(Key::Task(lease.task))?;
        if task.state == TaskState::Cancelled {
            return Err(KernelError::TaskCancelled);
        }
        if task.fencing_token != lease.token {
            return Err(KernelError::LeaseLost);
        }
        if task.lease_holder.is_none() || !task.is_well_formed() {
            return Err(KernelError::NotLeased);
        }
        if task.state != TaskState::Running {
            return Err(KernelError::IllegalTransition);
        }
        Err(KernelError::Denied(DenialKind::Oversight))
    }
}
