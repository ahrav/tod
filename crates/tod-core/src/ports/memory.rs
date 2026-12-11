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

    /// `recall` gives the kept claims about `subject` whose compartment is `compartment`. A recall made after
    /// `remember` answers `Ok` gives the new claim where it matches `compartment` and `subject`, until a later
    /// `remember` of that id replaces it, and no longer gives the claim it replaced, in the replaced claim's
    /// compartment as well. An adapter that cannot give the whole set of matching claims refuses with a
    /// `PortError` and gives no part of it.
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
/// `run`, each from its own draw, so a caller over a shared memory passes a fresh `run` for each call. Each claim's
/// scope differs from the scope that bounds its compartment, as a delegated task's does, and each has an
/// untrusted origin, two evidence references out of their sorted order and a state other than `Claimed`. Two
/// claims about one subject share a compartment, and a third stands in another; the suite compares results as
/// sets sorted by claim id, since the trait promises no order.
pub fn conformance(memory: &dyn Memory, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let [home, other, delegated, moved] =
        [1, 2, 3, 4].map(|n| ScopeId::mint(at, draw | n).expect(mint));
    let [subject, unrelated] = [5, 6].map(|n| SubjectId::mint(at, draw | n).expect(mint));
    let [kept_id, sibling_id, peer_id] =
        [7, 8, 9].map(|n| ClaimId::mint(at, draw | n).expect(mint));
    let origin = RunId::mint(at, draw | 10).expect(mint);
    let event = EventId::mint(at, draw | 11).expect(mint);
    let claim = |id: ClaimId, compartment: ScopeId, text: &str, state: ClaimState| {
        let mut claim = Claim::new(
            id,
            subject,
            Statement::new(text).expect("a valid statement"),
            origin,
            true,
            delegated,
            CompartmentId::of(compartment),
            at,
        );
        claim.evidence = vec![
            EvidenceRef::Blob(ContentHash::of(text.as_bytes())),
            EvidenceRef::Event(event),
        ];
        claim.state = state;
        claim
    };
    let remember = |claim: &Claim| assert_eq!(memory.remember(claim), Ok(()), "remember answers");
    let recalled = |compartment: ScopeId, about| {
        let mut claims = memory
            .recall(CompartmentId::of(compartment), about)
            .expect("recall answers");
        claims.sort_by_key(|claim| claim.id);
        claims
    };
    let kept = claim(kept_id, home, "kept claim", ClaimState::Verified);
    let sibling = claim(sibling_id, home, "sibling claim", ClaimState::Verified);
    let peer = claim(peer_id, other, "peer claim", ClaimState::Verified);
    for remembered in [&kept, &sibling, &peer] {
        remember(remembered);
    }
    assert_eq!(
        recalled(home, subject),
        vec![kept.clone(), sibling.clone()],
        "the remembered claims are recalled for their subject in their compartment"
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
    let revised = claim(kept.id, home, "revised claim", ClaimState::Disputed);
    remember(&revised);
    assert_eq!(
        recalled(home, subject),
        vec![revised, sibling.clone()],
        "remembering a claim's id again replaces the claim in place"
    );
    let replacement = claim(kept.id, moved, "moved claim", ClaimState::Disputed);
    remember(&replacement);
    assert_eq!(
        recalled(home, subject),
        vec![sibling],
        "a moved claim leaves its old compartment"
    );
    assert_eq!(
        recalled(moved, subject),
        vec![replacement],
        "the moved claim is recalled whole"
    );
    assert_eq!(
        recalled(other, subject),
        vec![peer],
        "a replacement leaves other claims as they are"
    );
}
