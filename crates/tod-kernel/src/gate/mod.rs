use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::record_store::Record;
use tod_core::records::{CompartmentId, Key, Note, Scope, ScopeId, Task, TaskId};
use tod_core::verbs::NOTE_CHAIN_DEPTH;

use crate::{DenialKind, Kernel, KernelError};

const DENIED: KernelError = KernelError::Denied(DenialKind::Read);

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
    /// The actor's effective read set is the intersection of the read sets of the current scope records from
    /// the task's scope to the root, read inside the call. A note is admitted when that set also holds the
    /// compartment of every record its sources reach, through notes, within `NOTE_CHAIN_DEPTH` citations.
    /// Every input the gate cannot resolve denies the read.
    pub fn read(&self, actor: TaskId, key: &Key) -> Result<Record, KernelError> {
        let (task, _) = self.load::<Task>(&Key::Task(actor))?.ok_or(DENIED)?;
        let chain = self.scope_chain(task.scope)?.ok_or(DENIED)?;
        let readable = |compartment: CompartmentId| {
            chain
                .iter()
                .all(|(scope, _)| scope.authority.can_read(compartment))
        };
        let record = self.get(key)?.ok_or(DENIED)?.into_record();
        if !readable(compartment(&record)) {
            return Err(DENIED);
        }
        if let Record::Note(note) = &record {
            self.check_cited(note, 1, &readable, &mut BTreeMap::new())?;
        }
        Ok(record)
    }

    /// Checks each source of `note`, which sits `depth` citations from the note that is read. `checked` holds
    /// each source admitted so far with the least depth it was reached at; a source reached again no deeper
    /// reaches nothing new, so each key is read at most once for each depth.
    fn check_cited(
        &self,
        note: &Note,
        depth: usize,
        readable: &impl Fn(CompartmentId) -> bool,
        checked: &mut BTreeMap<Key, usize>,
    ) -> Result<(), KernelError> {
        for source in &note.sources {
            if depth > NOTE_CHAIN_DEPTH {
                return Err(DENIED);
            }
            if checked.get(source).is_some_and(|&at| at <= depth) {
                continue;
            }
            let cited = self.get(source)?.ok_or(DENIED)?.into_record();
            if !readable(compartment(&cited)) {
                return Err(DENIED);
            }
            if let Record::Note(next) = &cited {
                self.check_cited(next, depth + 1, readable, checked)?;
            }
            checked.insert(source.clone(), depth);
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
