use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::record_store::Record;
use tod_core::records::{CompartmentId, Key, Note, Scope, ScopeId, Task, TaskId};
use tod_core::verbs::NOTE_CHAIN_DEPTH;

use crate::{ATTEMPTS, DenialKind, Kernel, KernelError};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

/// `admitted` records the greatest citation depth at which the pass admitted each source. `rows` records the
/// key and store version of every row the pass read.
#[derive(Default)]
struct Pass {
    admitted: BTreeMap<Key, usize>,
    rows: Vec<(Key, u64)>,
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
    /// A missing task, scope chain, requested row or cited row denies the read. After an admitting pass,
    /// `read` compares each recorded version with the store's current one until the first mismatch. If each
    /// key's version increases on every change, matching versions show that the rows held their recorded
    /// values at one instant. `read` retries a version mismatch while attempts remain and returns `Contended`
    /// if all `ATTEMPTS` passes encounter a mismatch.
    pub fn read(&self, actor: TaskId, key: &Key) -> Result<Record, KernelError> {
        for _ in 0..ATTEMPTS {
            let mut pass = Pass::default();
            let record = self.read_pass(actor, key, &mut pass)?;
            if self.unchanged(&pass.rows)? {
                return Ok(record);
            }
        }
        Err(KernelError::Contended)
    }

    fn read_pass(&self, actor: TaskId, key: &Key, pass: &mut Pass) -> Result<Record, KernelError> {
        let (task, version) = self.load::<Task>(&Key::Task(actor))?.ok_or(DENIED)?;
        pass.rows.push((Key::Task(actor), version));
        let chain = self.scope_chain(task.scope)?.ok_or(DENIED)?;
        let scopes = chain
            .iter()
            .map(|(scope, version)| (Key::Scope(scope.id), *version));
        pass.rows.extend(scopes);
        let readable = |compartment: CompartmentId| {
            chain
                .iter()
                .all(|(scope, _)| scope.authority.can_read(compartment))
        };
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
        let row = self.get(key)?.ok_or(DENIED)?;
        pass.rows.push((key.clone(), row.version()));
        Ok(row.into_record())
    }

    fn unchanged(&self, rows: &[(Key, u64)]) -> Result<bool, KernelError> {
        for (key, version) in rows {
            if self.get(key)?.map(|row| row.version()) != Some(*version) {
                return Ok(false);
            }
        }
        Ok(true)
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
    /// chain is absent or the chain returns to a scope it holds.
    pub(crate) fn scope_chain(
        &self,
        scope: ScopeId,
    ) -> Result<Option<Vec<(Scope, u64)>>, KernelError> {
        let (mut chain, mut seen, mut next) = (Vec::new(), BTreeSet::new(), Some(scope));
        while let Some(id) = next {
            if !seen.insert(id) {
                return Ok(None);
            }
            let Some((record, version)) = self.load::<Scope>(&Key::Scope(id))? else {
                return Ok(None);
            };
            next = record.parent;
            chain.push((record, version));
        }
        Ok(Some(chain))
    }
}
