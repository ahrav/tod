//! After the wait check, a finish must pass `Evidence` and then `ProtectedCheck`, by the rules that `CheckStage`
//! states for each. Both stages read the task's operations, the finding's links and its results through indexed
//! entries and load the scope chain and each named operation by key.

use tod_core::ports::record_store::{IndexEntry, PageLimit};
use tod_core::records::{
    Claim, ClaimState, ContentHash, EvidenceRef, Key, Link, Operation, OperationId, OperationState,
    Origin, Serves, Task, TaskId,
};

use crate::gate::chain_reads;
use crate::{CheckStage, Kernel, KernelError, Stored};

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
    /// link and the result it counted, or `None` where a second walk of the links or of a result history longer
    /// than one page yields a different sequence of (id, store version) pairs, so the step plans again. A stage
    /// that fails returns `Unproven` with its name.
    pub(super) fn judge_finish<'a>(
        &self,
        task: &Task,
        requested: impl Iterator<Item = &'a OperationId>,
    ) -> Result<Option<Vec<(Key, u64)>>, KernelError> {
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

    /// `protected_check` reads the scope chain first, then the owner links to the finding, then the results for
    /// counted links. A link counts where its origin is `Owner`, its kind text is `judges` and every scope of the
    /// chain can read its compartment; its result is the first `Verified` claim in key order whose
    /// `evidence.first()` is the link's blob. `protected_check` requires a resolvable scope chain regardless of how many links count.
    /// A counted link with other than one blob fails the stage before `protected_check` reads any results.
    fn protected_check(&self, task: &Task) -> Result<Option<Vec<(Key, u64)>>, KernelError> {
        let Serves::Finding(finding) = task.serves else {
            return Ok(Some(vec![]));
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
        let mut counted = Vec::new();
        for (link, version) in &links {
            // `OwnerLinkTo` supplies candidates; each counted link must carry `Origin::Owner`.
            if link.origin == Origin::Owner
                && link.kind.as_str() == JUDGES
                && chain_reads(&chain, link.compartment)
            {
                let copy = only_blob(&link.evidence).ok_or_else(unproven)?;
                counted.push((link.id, *version, copy));
            }
        }
        if counted.is_empty() {
            return Ok(Some(guards));
        }
        let results = self.records_holding::<Claim>(&IndexEntry::ResultOf(finding))?;
        for &(link, version, copy) in &counted {
            let holds = |claim: &Claim| claim.evidence.first() == Some(&EvidenceRef::Blob(copy));
            let on_copy = || results.iter().filter(|(claim, _)| holds(claim));
            if on_copy().any(|(claim, _)| claim.state == ClaimState::Disputed) {
                return Err(unproven());
            }
            let (result, result_version) = on_copy()
                .find(|(claim, _)| claim.state == ClaimState::Verified)
                .ok_or_else(unproven)?;
            guards.push((Key::Link(link), version));
            guards.push((Key::Claim(result.id), *result_version));
        }
        let link_id = |link: &Link| link.id;
        let claim_id = |claim: &Claim| claim.id;
        let coherent = self.unmoved(&IndexEntry::OwnerLinkTo(finding), &links, link_id)?
            && (results.len() < PageLimit::MAX.get()
                || self.unmoved(&IndexEntry::ResultOf(finding), &results, claim_id)?);
        Ok(coherent.then_some(guards))
    }

    /// `unmoved` returns `Ok(true)` exactly when a second walk of `entry` yields the same sequence of (id,
    /// store version) pairs as `first`.
    fn unmoved<T: Stored, K: PartialEq>(
        &self,
        entry: &IndexEntry,
        first: &[(T, u64)],
        id: impl Fn(&T) -> K,
    ) -> Result<bool, KernelError> {
        let again = self.records_holding::<T>(entry)?;
        let same = |(a, x): (&(T, u64), &(T, u64))| id(&a.0) == id(&x.0) && a.1 == x.1;
        Ok(first.len() == again.len() && first.iter().zip(&again).all(same))
    }
}
