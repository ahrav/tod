//! `Memory` keeps claims and recalls them by compartment and subject.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use crate::port_error::PortError;
use crate::records::{
    Claim, ClaimId, CompartmentId, RunId, ScopeId, Statement, SubjectId, Timestamp,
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

/// The suite panics at the first broken rule. It remembers only a claim whose ids and compartments it mints
/// from `run`, so a caller over a shared memory passes a fresh `run` for each call. The claim's scope differs
/// from the scope that bounds its compartment, as a delegated task's does.
pub fn conformance(memory: &dyn Memory, run: u64) {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(run) << 16;
    let mint = "time 0 lies inside the id range";
    let [home, other, delegated] = [1, 2, 3].map(|n| ScopeId::mint(at, draw | n).expect(mint));
    let [subject, unrelated] = [1, 2].map(|n| SubjectId::mint(at, draw | n).expect(mint));
    let claim = Claim::new(
        ClaimId::mint(at, draw).expect(mint),
        subject,
        Statement::new(&format!("conformance claim {run:x}")).expect("a valid statement"),
        RunId::mint(at, draw).expect(mint),
        false,
        delegated,
        CompartmentId::of(home),
        at,
    );
    assert_eq!(memory.remember(&claim), Ok(()), "remember answers");
    assert_eq!(
        memory.recall(CompartmentId::of(home), subject),
        Ok(vec![claim]),
        "a remembered claim is recalled for its subject in its compartment"
    );
    assert_eq!(
        memory.recall(CompartmentId::of(other), subject),
        Ok(Vec::new()),
        "a claim is not recalled from another compartment"
    );
    assert_eq!(
        memory.recall(CompartmentId::of(home), unrelated),
        Ok(Vec::new()),
        "a claim is not recalled for another subject"
    );
}
