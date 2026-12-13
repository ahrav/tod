use std::collections::{BTreeMap, BTreeSet};

use tod_core::message::is_owner_bound;
use tod_core::ports::record_store::{Record, Versioned};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Key, Note, Operation, Scope, ScopeId, Task, TaskId,
};
use tod_core::verbs::{ChangeRequest, Lease, NOTE_CHAIN_DEPTH};

use crate::{DenialKind, Kernel, KernelError, Plan};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

/// `admitted` records the greatest citation depth at which the pass admitted each source. `rows` records the
/// key and store version of every row the pass read, `None` for a key it found absent.
#[derive(Default)]
struct Pass {
    admitted: BTreeMap<Key, usize>,
    rows: Vec<(Key, Option<u64>)>,
}

/// The chain's effective read set is the intersection of its scopes' read sets.
pub(crate) fn chain_reads(chain: &[(Scope, u64)], compartment: CompartmentId) -> bool {
    chain
        .iter()
        .all(|(scope, _)| scope.authority.can_read(compartment))
}

pub(crate) fn run_view(mut operation: Operation) -> Operation {
    if is_owner_bound(&operation.destination) {
        operation.payload_hash = ContentHash::of(&[]);
    }
    operation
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
    /// A missing task, scope chain, requested row or cited row denies the read. After a pass that admits or
    /// denies, `read` compares each recorded version with the store's current one, so the answer rests on
    /// rows that held their values at one instant; a mismatch starts a fresh pass, and after `ATTEMPTS`
    /// passes that meet one `read` returns `Contended`.
    ///
    /// For an operation to `owner`, the returned row's `payload_hash` is `ContentHash::of(&[])`, and the stored
    /// row keeps its own.
    pub fn read(&self, actor: TaskId, key: &Key) -> Result<Record, KernelError> {
        self.attempt(|| {
            let mut pass = Pass::default();
            let judged = self.read_pass(actor, key, &mut pass);
            let decided = judged.is_ok() || judged.as_ref().err() == Some(&DENIED);
            if decided && !self.unchanged(&pass.rows)? {
                return Ok(Plan::Retry);
            }
            judged
                .map(|record| match record {
                    Record::Operation(operation) => Record::Operation(run_view(operation)),
                    record => record,
                })
                .map(Plan::Done)
        })
    }

    fn read_pass(&self, actor: TaskId, key: &Key, pass: &mut Pass) -> Result<Record, KernelError> {
        let task_key = Key::Task(actor);
        let task = self.load::<Task>(&task_key)?;
        pass.rows
            .push((task_key, task.as_ref().map(|(_, version)| *version)));
        let (task, _) = task.ok_or(DENIED)?;
        let chain = self
            .scope_chain(task.scope, &mut pass.rows)?
            .ok_or(DENIED)?;
        let readable = |compartment: CompartmentId| chain_reads(&chain, compartment);
        let record = self.read_row(key, pass)?;
        if !readable(compartment(&record)) {
            return Err(DENIED);
        }
        if let Record::Note(note) = &record {
            self.check_cited(note, 1, &readable, pass)?;
        }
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
            let cited = self.read_row(source, pass)?;
            if !readable(compartment(&cited)) {
                return Err(DENIED);
            }
            if let Record::Note(next) = &cited {
                self.check_cited(next, depth + 1, readable, pass)?;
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

#[expect(
    unused_variables,
    reason = "propose_change stays NotBuilt through the reference kernel and reads no parameter"
)]
impl Kernel {
    /// A run's one path to ask for a change to a scope or a judge record.
    pub fn propose_change(
        &self,
        lease: &Lease,
        request: ChangeRequest,
    ) -> Result<CorrelationId, KernelError> {
        Err(KernelError::NotBuilt)
    }
}
