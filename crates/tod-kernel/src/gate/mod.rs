use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::record_store::{Expect, Record, Transaction, Versioned};
use tod_core::records::{
    ClaimState, CompartmentId, CorrelationId, DestinationId, Key, Note, Scope, ScopeId, Task,
    TaskId, TaskState,
};
use tod_core::verbs::{ChangeRequest, Lease, NOTE_CHAIN_DEPTH};

use crate::{DenialKind, Kernel, KernelError, Plan};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

/// `admitted` records the greatest citation depth at which the pass admitted each source. `rows` records the
/// key and store version of every row the pass read, `None` for a key it found absent. `actor` holds the
/// actor's task row with the version the pass read. `exposes` and `private` record what the closure of the
/// served record holds: an event or a claim with `untrusted_origin` set, and a row of a compartment other than
/// the task's own.
#[derive(Default)]
struct Pass {
    admitted: BTreeMap<Key, usize>,
    rows: Vec<(Key, Option<u64>)>,
    actor: Option<(Task, u64)>,
    exposes: bool,
    private: bool,
}

impl Pass {
    /// Adds `record`, a row of the closure, to the facts the pass owes the actor's task, whose compartment is
    /// `home`.
    fn take(&mut self, record: &Record, home: CompartmentId) {
        self.exposes |= match record {
            Record::Event(_) => true,
            Record::Claim(claim) => claim.untrusted_origin,
            _ => false,
        };
        self.private |= compartment(record) != home;
    }
}

/// The chain's effective read set is the intersection of its scopes' read sets.
pub(crate) fn chain_reads(chain: &[(Scope, u64)], compartment: CompartmentId) -> bool {
    chain
        .iter()
        .all(|(scope, _)| scope.authority.can_read(compartment))
}

/// `true` for a claim with `untrusted_origin` set, in a state other than `Verified`, whose `scope` differs from
/// the reader's `scope`. Two projects can share one compartment, so the scope field decides.
fn withheld(record: &Record, scope: ScopeId) -> bool {
    matches!(
        record,
        Record::Claim(claim)
            if claim.untrusted_origin && claim.state != ClaimState::Verified && claim.scope != scope
    )
}

/// The gate's answer for a send of `task` to `destination` under the scope chain `chain`, as `scope_chain`
/// returned it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admission {
    Allow,
    /// A scope of the chain lacks the destination in its publish set, or the chain is absent, ill-formed or
    /// cyclic. The owner's commit that restores the grant lifts it.
    Block,
    /// The task row holds both `exposed` and `read_private`. No grant lifts it.
    Defer,
}

/// Judges a send: `Block` where the chain does not resolve or a scope of it lacks `destination`, then `Defer`
/// where `task` holds both facts, else `Allow`.
pub(crate) fn admission(
    task: &Task,
    chain: Option<&[(Scope, u64)]>,
    destination: &DestinationId,
) -> Admission {
    let granted = chain.is_some_and(|chain| {
        chain
            .iter()
            .all(|(scope, _)| scope.authority.can_publish(destination))
    });
    if !granted {
        Admission::Block
    } else if task.exposed && task.read_private {
        Admission::Defer
    } else {
        Admission::Allow
    }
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
    /// note, every cited record's compartment, with every citation path within `NOTE_CHAIN_DEPTH` citations. A
    /// claim with `untrusted_origin` set, in a state other than `Verified` and of a scope other than the task's,
    /// is denied, as the requested row or as a cited one. A missing task, scope chain, requested row or cited
    /// row denies the read.
    ///
    /// The closure of a served record is the record and, for a note, every row its citation walk loads. The
    /// task's `exposed` fact is owed where the closure holds an event or a claim with `untrusted_origin` set,
    /// and its `read_private` fact where a closure row's compartment differs from the task's own. Each pass
    /// judges, compares each version it recorded with the store's current one, commits the owed facts the task
    /// row lacks in one unfenced put of that row under the version the pass read, and only then returns the
    /// record. A denial and a read whose facts the row already holds commit nothing. A version mismatch or a
    /// conflict of the fact commit starts a fresh pass, and after `ATTEMPTS` passes that meet one `read`
    /// returns `Contended`; any other failure of the fact commit returns `Unavailable`.
    pub fn read(&self, actor: TaskId, key: &Key) -> Result<Record, KernelError> {
        let failed = |_| KernelError::Unavailable;
        self.attempt_mapping(failed, || {
            let mut pass = Pass::default();
            let judged = self.read_pass(actor, key, &mut pass);
            let decided = judged.is_ok() || judged.as_ref().err() == Some(&DENIED);
            if decided && !self.unchanged(&pass.rows)? {
                return Ok(Plan::Retry);
            }
            let record = judged?;
            let (mut task, version) = pass.actor.ok_or(KernelError::Unavailable)?;
            let (exposed, private) = (task.exposed, task.read_private);
            task.exposed |= pass.exposes;
            task.read_private |= pass.private;
            if (task.exposed, task.read_private) == (exposed, private) {
                return Ok(Plan::Done(record));
            }
            let put = Transaction::new().put(Record::Task(task), Expect::Version(version));
            Ok(Plan::Commit(put, record))
        })
    }

    fn read_pass(&self, actor: TaskId, key: &Key, pass: &mut Pass) -> Result<Record, KernelError> {
        let task_key = Key::Task(actor);
        let task = self.load::<Task>(&task_key)?;
        pass.rows
            .push((task_key, task.as_ref().map(|(_, version)| *version)));
        let (task, version) = task.ok_or(DENIED)?;
        let chain = self
            .scope_chain(task.scope, &mut pass.rows)?
            .ok_or(DENIED)?;
        let (scope, home) = (task.scope, task.compartment);
        let admits =
            |record: &Record| chain_reads(&chain, compartment(record)) && !withheld(record, scope);
        let record = self.read_row(key, pass)?;
        if !admits(&record) {
            return Err(DENIED);
        }
        pass.take(&record, home);
        if let Record::Note(note) = &record {
            self.check_cited(note, 1, &admits, home, pass)?;
        }
        pass.actor = Some((task, version));
        Ok(record)
    }

    fn read_row(&self, key: &Key, pass: &mut Pass) -> Result<Record, KernelError> {
        let row = self.get(key)?;
        pass.rows
            .push((key.clone(), row.as_ref().map(Versioned::version)));
        Ok(row.ok_or(DENIED)?.into_record())
    }

    /// The sources of `note` sit `depth` citations from the note the read names. A source admitted at a depth
    /// of `depth` or more fits the bound from here too, so the pass skips it; a source reached deeper is
    /// checked again, so each key is read at most once for each depth.
    fn check_cited(
        &self,
        note: &Note,
        depth: usize,
        admits: &impl Fn(&Record) -> bool,
        home: CompartmentId,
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
            let cited = self.read_row(source, pass)?;
            if !admits(&cited) {
                return Err(DENIED);
            }
            pass.take(&cited, home);
            if let Record::Note(next) = &cited {
                self.check_cited(next, depth + 1, admits, home, pass)?;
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
    /// A run's one path to ask for a change to a scope or a judge record. It refuses every target, in this
    /// order: `NotFound` for an absent task, `TaskCancelled`, the fence's `NotLeased` or `LeaseLost`,
    /// `IllegalTransition` for a task that is not `Running`, and then `Denied(Oversight)`. It reads neither the
    /// target nor the payload and writes nothing, so the answer tells a run nothing of which records judge it.
    pub fn propose_change(
        &self,
        lease: &Lease,
        request: ChangeRequest,
    ) -> Result<CorrelationId, KernelError> {
        drop(request);
        let held = self.fetch::<Task>(Key::Task(lease.task))?;
        if held.0.state == TaskState::Cancelled {
            return Err(KernelError::TaskCancelled);
        }
        let (task, _) = self.fenced(lease, held)?;
        if task.state != TaskState::Running {
            return Err(KernelError::IllegalTransition);
        }
        Err(KernelError::Denied(DenialKind::Oversight))
    }
}
