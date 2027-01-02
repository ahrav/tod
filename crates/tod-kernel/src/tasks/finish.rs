//! After the wait check, a finish must pass `Evidence` and then `ProtectedCheck`, by the rules that `CheckStage`
//! states for each. Both stages read the task's operations, the finding's links and its results through indexed
//! entries and load the scope chain and each named operation by key.

use std::collections::{BTreeMap, BTreeSet};

use tod_core::ports::record_store::{Expect, IndexEntry, PageLimit};
use tod_core::records::{
    Claim, ClaimState, ContentHash, EvidenceRef, Key, Link, Operation, OperationId, OperationState,
    Origin, Serves, Task,
};

use crate::gate::chain_reads;
use crate::{CheckStage, Kernel, KernelError, Plan, Stored};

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
    /// returns the keys and store versions the verdict counted: each scope of the chain first, then each counted
    /// link and the result it counted. The step's plan checks the counted rows while its commit has room and
    /// reads the rest again by key. `judge_finish` returns `None` when the two walks yield different sequences
    /// of (id, store version) pairs or a refusal finds a moved scope row.
    /// `judge_finish` walks the links again if any link counts or the links fill at least one page. It walks the
    /// results again if they fill at least one page. A stage that fails returns `Unproven` with its name; a
    /// refusal over the results runs the same second walks first.
    pub(super) fn judge_finish<'a>(
        &self,
        task: &Task,
        requested: impl Iterator<Item = &'a OperationId>,
    ) -> Result<Option<Vec<(Key, u64)>>, KernelError> {
        if self.holds_unconfirmed(task, requested)? {
            return Err(KernelError::Unproven(CheckStage::Evidence));
        }
        self.protected_check(task)
    }

    /// `judge_finish` for a run's step, which names the operations `named` in its order. It loads each once, in the
    /// order of the ids, up to the first that is no evidence. Each loaded row of another task in the task's
    /// compartment is then served through `inherit`, in the step's order, ahead of the verdict.
    pub(super) fn judge_own_finish(
        &self,
        (task, version): (&mut Task, &mut u64),
        named: &[OperationId],
    ) -> Result<Option<Vec<(Key, u64)>>, KernelError> {
        let (mut ids, mut others) = (named.iter().collect::<BTreeSet<_>>(), BTreeMap::new());
        let mut unconfirmed = self.holds_unconfirmed(task, [].iter())?;
        while !unconfirmed && let Some(&id) = ids.pop_first() {
            let row = self.load::<Operation>(&Key::Operation(id))?;
            let row = row.filter(|(row, _)| row.compartment == task.compartment);
            unconfirmed = !matches!(&row, Some((row, _)) if row.state == OperationState::Confirmed);
            let other = row.filter(|(row, _)| row.task != task.id);
            others.extend(other.map(|(_, at)| (id, Expect::Version(at))));
        }
        for id in named {
            if let Some(at) = others.remove(id)
                && let Plan::Retry = self.inherit((task, version), (*id, at), Ok(()))?
            {
                return Ok(None);
            }
        }
        if unconfirmed {
            return Err(KernelError::Unproven(CheckStage::Evidence));
        }
        self.protected_check(task)
    }

    /// An operation counts as evidence for `task` when it is `Confirmed` in the task's compartment.
    /// `holds_unconfirmed` returns `true` when an operation indexed under `task`, or one that `requested` names,
    /// belongs to a different compartment or has a state other than `Confirmed`, and when `load` finds no row
    /// for a requested id.
    pub(super) fn holds_unconfirmed<'a>(
        &self,
        task: &Task,
        requested: impl Iterator<Item = &'a OperationId>,
    ) -> Result<bool, KernelError> {
        let confirmed = |operation: &Operation| {
            operation.state == OperationState::Confirmed
                && operation.compartment == task.compartment
        };
        let mut unconfirmed = false;
        self.visit_holding(
            &IndexEntry::OperationTask(task.id),
            |operation: Operation, _| {
                unconfirmed |= !confirmed(&operation);
            },
        )?;
        if unconfirmed {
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
    /// A `ProtectedCheck` refusal applies only to the scope-row versions that `scope_chain` recorded.
    fn protected_check(&self, task: &Task) -> Result<Option<Vec<(Key, u64)>>, KernelError> {
        let Serves::Finding(finding) = task.serves else {
            return Ok(Some(vec![]));
        };
        let unproven = || KernelError::Unproven(CheckStage::ProtectedCheck);
        let mut scope_rows = Vec::new();
        let chain = self.scope_chain(task.scope, &mut scope_rows)?;
        // A refusal stands while each row that `scope_chain` recorded still holds the version it read.
        let refuse = || -> Result<Option<Vec<(Key, u64)>>, KernelError> {
            if self.unchanged(&scope_rows)? {
                Err(unproven())
            } else {
                Ok(None)
            }
        };
        let Some(chain) = chain else {
            return refuse();
        };
        let mut guards: Vec<(Key, u64)> = chain
            .iter()
            .map(|(scope, version)| (Key::Scope(scope.id), *version))
            .collect();
        let (owner_links, result_of) = (
            IndexEntry::OwnerLinkTo(finding),
            IndexEntry::ResultOf(finding),
        );
        let (mut walked, mut counted, mut malformed) = (Vec::new(), Vec::new(), false);
        self.visit_holding(&owner_links, |link: Link, version| {
            walked.push((link.id, version));
            // `OwnerLinkTo` supplies candidates; each counted link must carry `Origin::Owner`.
            if link.origin == Origin::Owner
                && link.kind.as_str() == JUDGES
                && chain_reads(&chain, link.compartment)
            {
                match only_blob(&link.evidence) {
                    Some(copy) => counted.push((link.id, version, copy)),
                    None => malformed = true,
                }
            }
        })?;
        if malformed {
            return refuse();
        }
        let link_id = |link: &Link| link.id;
        if counted.is_empty() {
            // A walk shorter than one page is one read of one committed state.
            let coherent = walked.len() < PageLimit::MAX.get()
                || self.unmoved(&owner_links, &walked, link_id)?;
            return Ok(coherent.then_some(guards));
        }
        // `results` keeps every claim's (id, store version) for the second walk, and `cited` the claims whose
        // first evidence entry is a counted link's blob, in key order.
        let (mut results, mut cited) = (Vec::new(), Vec::new());
        self.visit_holding(&result_of, |claim: Claim, version| {
            results.push((claim.id, version));
            if let Some(EvidenceRef::Blob(first)) = claim.evidence.first()
                && counted.iter().any(|&(_, _, copy)| copy == *first)
            {
                cited.push((*first, claim.state, claim.id, version));
            }
        })?;
        let claim_id = |claim: &Claim| claim.id;
        let coherent = self.unmoved(&owner_links, &walked, link_id)?
            && (results.len() < PageLimit::MAX.get()
                || self.unmoved(&result_of, &results, claim_id)?);
        if !coherent {
            return Ok(None);
        }
        for &(link, version, copy) in &counted {
            let on_copy = || cited.iter().filter(|&&(first, ..)| first == copy);
            if on_copy().any(|&(_, state, ..)| state == ClaimState::Disputed) {
                return refuse();
            }
            let Some(&(_, _, result, result_version)) =
                on_copy().find(|&&(_, state, ..)| state == ClaimState::Verified)
            else {
                return refuse();
            };
            guards.push((Key::Link(link), version));
            guards.push((Key::Claim(result), result_version));
        }
        Ok(Some(guards))
    }

    /// `unmoved` returns `Ok(true)` exactly when a second walk of `entry` yields the sequence of (id, store
    /// version) pairs `first`. It compares each record as its page is read.
    fn unmoved<T: Stored, K: PartialEq>(
        &self,
        entry: &IndexEntry,
        first: &[(K, u64)],
        id: impl Fn(&T) -> K,
    ) -> Result<bool, KernelError> {
        let (mut expected, mut same) = (first.iter(), true);
        self.visit_holding(entry, |record: T, version| {
            same &= expected
                .next()
                .is_some_and(|(key, at)| *key == id(&record) && *at == version);
        })?;
        Ok(same && expected.next().is_none())
    }
}
