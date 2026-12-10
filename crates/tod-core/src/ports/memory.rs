//! `Memory` keeps claims and recalls them by compartment and subject.
//!
//! Provisional at M0: no verb calls it and `Ports` holds no field for it.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{
    Claim, ClaimId, ClaimState, CompartmentId, ContentHash, EventId, EvidenceRef, RunId, ScopeId,
    Statement, SubjectId, Timestamp,
};

pub trait Memory: Send + Sync {
    /// `remember` keeps `claim`, replacing a claim of the same id kept before.
    fn remember(&self, claim: &Claim) -> Result<(), PortError>;

    /// `recall` gives the kept claims about `subject` whose compartment is `compartment`.
    fn recall(
        &self,
        compartment: CompartmentId,
        subject: SubjectId,
    ) -> Result<Vec<Claim>, PortError>;
}

/// Keeps each claim under its id and recalls claims in id order.
#[derive(Debug, Default)]
pub struct InMemoryMemory {
    claims: Mutex<BTreeMap<ClaimId, Claim>>,
}

impl Memory for InMemoryMemory {
    fn remember(&self, claim: &Claim) -> Result<(), PortError> {
        let mut claims = self.claims.lock().unwrap_or_else(PoisonError::into_inner);
        claims.insert(claim.id, claim.clone());
        Ok(())
    }

    fn recall(
        &self,
        compartment: CompartmentId,
        subject: SubjectId,
    ) -> Result<Vec<Claim>, PortError> {
        let claims = self.claims.lock().unwrap_or_else(PoisonError::into_inner);
        let about = claims
            .values()
            .filter(|claim| claim.compartment == compartment && claim.subject == subject);
        Ok(about.cloned().collect())
    }
}

/// The suite panics at the first broken rule. It remembers only claims whose ids and compartments it mints from
/// `run`, each from its own draw, so a caller over a shared memory passes a fresh `run` for each call. The first
/// claim's scope differs from the scope that bounds its compartment, as a delegated task's does, and its fields
/// all differ from what `Claim::new` gives. A second claim about the same subject stands in another compartment.
pub fn conformance(memory: &dyn Memory, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let [home, other, delegated, moved] =
        [1, 2, 3, 4].map(|n| ScopeId::mint(at, draw | n).expect(mint));
    let [subject, unrelated] = [5, 6].map(|n| SubjectId::mint(at, draw | n).expect(mint));
    let claim = |id: u128, compartment: ScopeId, text: &str| {
        let text = format!("{text} {run:x}");
        let mut claim = Claim::new(
            ClaimId::mint(at, draw | id).expect(mint),
            subject,
            Statement::new(&text).expect("a valid statement"),
            RunId::mint(at, draw | 9).expect(mint),
            true,
            delegated,
            CompartmentId::of(compartment),
            at,
        );
        claim.evidence = vec![
            EvidenceRef::Event(EventId::mint(at, draw | 10).expect(mint)),
            EvidenceRef::Blob(ContentHash::of(text.as_bytes())),
        ];
        claim.state = ClaimState::Verified;
        claim
    };
    let (kept, peer) = (claim(7, home, "kept claim"), claim(8, other, "peer claim"));
    for remembered in [&kept, &peer] {
        assert_eq!(memory.remember(remembered), Ok(()), "remember answers");
    }
    let recalled = |compartment: ScopeId, about| {
        memory
            .recall(CompartmentId::of(compartment), about)
            .expect("recall answers")
    };
    assert_eq!(
        recalled(home, subject),
        vec![kept.clone()],
        "a remembered claim is recalled for its subject in its compartment"
    );
    assert_eq!(
        recalled(other, subject),
        vec![peer.clone()],
        "each compartment recalls its own claims"
    );
    assert_eq!(
        recalled(delegated, subject),
        Vec::new(),
        "a claim is not recalled from the compartment of its own scope"
    );
    assert_eq!(
        recalled(home, unrelated),
        Vec::new(),
        "a claim is not recalled for another subject"
    );
    let mut replacement = claim(7, moved, "replacing claim");
    replacement.state = ClaimState::Disputed;
    assert_eq!(memory.remember(&replacement), Ok(()), "remember answers");
    assert_eq!(
        recalled(home, subject),
        Vec::new(),
        "a replaced claim leaves its old compartment"
    );
    assert_eq!(
        recalled(moved, subject),
        vec![replacement],
        "the replacing claim is recalled whole"
    );
    assert_eq!(
        recalled(other, subject),
        vec![peer],
        "a replacement leaves other claims as they are"
    );
}
