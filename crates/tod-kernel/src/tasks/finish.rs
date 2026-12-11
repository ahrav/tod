//! After the wait check, a finish must pass `Evidence` and then `ProtectedCheck`. `Evidence` passes when every
//! operation of the task, and the stored operation of every effect the step names, is `Confirmed`.
//! `ProtectedCheck` passes for a task that serves the goal, and for a task that serves a finding when each owner
//! `judges` link to the finding that the task's read set covers has a `Verified` result on its own copy and no
//! `Disputed` one. Both stages read through indexed entries with the host's own reach.

use tod_core::ports::record_store::IndexEntry;
use tod_core::records::{
    Claim, ClaimState, ContentHash, EvidenceRef, Key, Link, Operation, OperationId, OperationState,
    Origin, Serves, Task, TaskId,
};

use crate::gate::chain_reads;
use crate::{CheckStage, Kernel, KernelError};

/// The kind text of a judge link.
const JUDGES: &str = "judges";

/// The one blob a judge link holds as its evidence, or `None` for a link with no blob or more than one.
fn only_blob(evidence: &[EvidenceRef]) -> Option<ContentHash> {
    let mut blobs = evidence.iter().filter_map(|piece| match piece {
        EvidenceRef::Blob(hash) => Some(*hash),
        EvidenceRef::Event(_) | EvidenceRef::Trace(_) => None,
    });
    let first = blobs.next()?;
    blobs.next().is_none().then_some(first)
}

impl Kernel {
    /// Judges `Evidence` and then `ProtectedCheck` for `task`, whose step names the operations `requested`, and
    /// returns the keys and store versions the finishing commit checks: each scope of the chain, each counted
    /// link and the result it counted. A stage that fails returns `Unproven` with its name.
    pub(super) fn judge_finish<'a>(
        &self,
        task: &Task,
        requested: impl Iterator<Item = &'a OperationId>,
    ) -> Result<Vec<(Key, u64)>, KernelError> {
        if self.holds_unconfirmed(task.id, requested)? {
            return Err(KernelError::Unproven(CheckStage::Evidence));
        }
        self.protected_check(task)
    }

    /// `true` when `task` holds an operation that is not `Confirmed`, or one of `requested` names an operation
    /// that is absent or not `Confirmed`.
    pub(super) fn holds_unconfirmed<'a>(
        &self,
        task: TaskId,
        requested: impl Iterator<Item = &'a OperationId>,
    ) -> Result<bool, KernelError> {
        let confirmed = |operation: &Operation| operation.state == OperationState::Confirmed;
        let held = self.records_holding::<Operation>(&IndexEntry::OperationTask(task))?;
        if !held.iter().all(|(operation, _)| confirmed(operation)) {
            return Ok(true);
        }
        for &id in requested {
            match self.load::<Operation>(&Key::Operation(id))? {
                Some((operation, _)) if confirmed(&operation) => {}
                _ => return Ok(true),
            }
        }
        Ok(false)
    }

    /// The scope chain is read first, then the owner links to the finding and its results. A link counts where
    /// its kind text is `judges` and every scope of the chain can read its compartment; its result is the first
    /// `Verified` claim in key order whose evidence holds the link's blob. A chain that cannot be resolved, a
    /// counted link with other than one blob, a `Disputed` claim that holds the blob and a link with no result
    /// each fail the stage.
    fn protected_check(&self, task: &Task) -> Result<Vec<(Key, u64)>, KernelError> {
        let Serves::Finding(finding) = task.serves else {
            return Ok(vec![]);
        };
        let unproven = || KernelError::Unproven(CheckStage::ProtectedCheck);
        let chain = self
            .scope_chain(task.scope, &mut Vec::new())?
            .ok_or_else(unproven)?;
        let mut guards: Vec<(Key, u64)> = chain
            .iter()
            .map(|(scope, version)| (Key::Scope(scope.id), *version))
            .collect();
        let links = self.records_holding::<Link>(&IndexEntry::OwnerLinkTo(finding))?;
        let counted: Vec<(Link, u64)> = links
            .into_iter()
            .filter(|(link, _)| {
                link.origin == Origin::Owner
                    && link.kind.as_str() == JUDGES
                    && chain_reads(&chain, link.compartment)
            })
            .collect();
        if counted.is_empty() {
            return Ok(guards);
        }
        let results = self.records_holding::<Claim>(&IndexEntry::ResultOf(finding))?;
        for (link, version) in counted {
            let copy = only_blob(&link.evidence).ok_or_else(unproven)?;
            let holds = |claim: &Claim| claim.evidence.contains(&EvidenceRef::Blob(copy));
            let on_copy = || results.iter().filter(|(claim, _)| holds(claim));
            if on_copy().any(|(claim, _)| claim.state == ClaimState::Disputed) {
                return Err(unproven());
            }
            let (result, result_version) = on_copy()
                .find(|(claim, _)| claim.state == ClaimState::Verified)
                .ok_or_else(unproven)?;
            guards.push((Key::Link(link.id), version));
            guards.push((Key::Claim(result.id), *result_version));
        }
        Ok(guards)
    }
}
