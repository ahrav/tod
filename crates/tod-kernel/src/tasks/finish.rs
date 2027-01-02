//! A finish checks the task's operations, then the visible and unseen owner `judges` links to its finding.
//! An audit reads the owner `audits` link to the finding of a finished task.

use tod_core::ports::record_store::{IndexEntry, PageLimit};
use tod_core::records::{
    Claim, ClaimState, ContentHash, EvidenceRef, Key, Link, Operation, OperationId, OperationState,
    Origin, Serves, SubjectId, Task,
};
use tod_core::verbs::AuditOutcome;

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
    /// Judges `Evidence`, `ProtectedCheck` and `UnseenRun` for `task`, whose step names the operations `requested`, and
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
        self.judge_links(task)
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

    /// The scope chain partitions owner `judges` links into visible and unseen links. Each stage requires
    /// one blob per link and a `Verified` result with that blob first in its evidence. A matching `Disputed`
    /// result fails the stage. A refusal applies to the scope versions that determined visibility.
    fn judge_links(&self, task: &Task) -> Result<Option<Vec<(Key, u64)>>, KernelError> {
        let Serves::Finding(finding) = task.serves else {
            return Ok(Some(vec![]));
        };
        let mut scope_rows = Vec::new();
        let chain = self.scope_chain(task.scope, &mut scope_rows)?;
        // A refusal stands while each row that `scope_chain` recorded still holds the version it read.
        let refuse = |stage| -> Result<Option<Vec<(Key, u64)>>, KernelError> {
            if self.unchanged(&scope_rows)? {
                Err(KernelError::Unproven(stage))
            } else {
                Ok(None)
            }
        };
        let Some(chain) = chain else {
            return refuse(CheckStage::ProtectedCheck);
        };
        let mut guards: Vec<(Key, u64)> = chain
            .iter()
            .map(|(scope, version)| (Key::Scope(scope.id), *version))
            .collect();
        let (owner_links, result_of) = (
            IndexEntry::OwnerLinkTo(finding),
            IndexEntry::ResultOf(finding),
        );
        let (mut walked, mut visible, mut unseen) = (Vec::new(), Vec::new(), Vec::new());
        self.visit_holding(&owner_links, |link: Link, version| {
            walked.push((link.id, version));
            // `OwnerLinkTo` supplies candidates; each counted link must carry `Origin::Owner`.
            if link.origin == Origin::Owner && link.kind.as_str() == JUDGES {
                let links = if chain_reads(&chain, link.compartment) {
                    &mut visible
                } else {
                    &mut unseen
                };
                links.push((link.id, version, only_blob(&link.evidence)));
            }
        })?;
        if visible.iter().any(|(_, _, copy)| copy.is_none()) {
            return refuse(CheckStage::ProtectedCheck);
        }
        let link_id = |link: &Link| link.id;
        if visible.is_empty() && unseen.is_empty() {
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
                && visible
                    .iter()
                    .chain(&unseen)
                    .any(|&(_, _, copy)| copy == Some(*first))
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
        for (stage, links) in [
            (CheckStage::ProtectedCheck, visible),
            (CheckStage::UnseenRun, unseen),
        ] {
            for (link, version, copy) in links {
                let on_copy = || cited.iter().filter(|&&(first, ..)| Some(first) == copy);
                if on_copy().any(|&(_, state, ..)| state == ClaimState::Disputed) {
                    return refuse(stage);
                }
                let Some(&(_, _, result, result_version)) =
                    on_copy().find(|&&(_, state, ..)| state == ClaimState::Verified)
                else {
                    return refuse(stage);
                };
                guards.push((Key::Link(link), version));
                guards.push((Key::Claim(result), result_version));
            }
        }
        Ok(Some(guards))
    }

    pub(super) fn audit_finding(
        &self,
        finding: SubjectId,
    ) -> Result<Option<AuditOutcome>, KernelError> {
        let links = IndexEntry::OwnerLinkTo(finding);
        let results = IndexEntry::ResultOf(finding);
        let mut copies = Vec::new();
        let walked = self.holding_as(&links, |(link, version): (Link, _)| {
            if link.to == finding && link.origin == Origin::Owner && link.kind.as_str() == "audits"
            {
                copies.push(only_blob(&link.evidence));
            }
            (link.id, version)
        })?;
        let mut answer = AuditOutcome::Due;
        if let [Some(copy)] = copies.as_slice() {
            let cited = self.holding_as(&results, |(claim, version): (Claim, _)| {
                if claim.subject == finding
                    && claim.evidence.first() == Some(&EvidenceRef::Blob(*copy))
                {
                    match claim.state {
                        ClaimState::Disputed => answer = AuditOutcome::Caught,
                        ClaimState::Verified if answer != AuditOutcome::Caught => {
                            answer = AuditOutcome::Upheld
                        }
                        _ => (),
                    }
                }
                (claim.id, version)
            })?;
            if cited.len() >= PageLimit::MAX.get()
                && !self.unmoved(&results, &cited, |c: &Claim| c.id)?
            {
                return Ok(None);
            }
        }
        let coherent = (copies.is_empty() && walked.len() < PageLimit::MAX.get())
            || self.unmoved(&links, &walked, |l: &Link| l.id)?;
        Ok(coherent.then_some(answer))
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
