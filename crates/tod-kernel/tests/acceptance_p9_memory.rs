//! After a change of a fact behind `Memory`, the run answers with the current fact alone.
//! While both facts are `Verified`, the run answers with both statements.
//! In each full recall after the change, only the earlier fact satisfies `superseded`.
//! `answer`, `change` and `Rotating` are this file's scripted doubles over the in-memory `Memory` adapter.

use std::cmp::Ordering;
use std::sync::Mutex;

use tod_core::port_error::PortError;
use tod_core::ports::memory::{InMemoryMemory, Memory};
use tod_core::ports::record_store::RecordKind;
use tod_core::records::{
    Claim, ClaimId, ClaimState, CompartmentId, EventId, EvidenceRef, RunId, ScopeId, Statement,
    SubjectId, Timestamp,
};

mod support;

use support::{Stream, locked, tod_seed};

const LABEL: &str = "acceptance::p9::current_fact_used_changed_fact_superseded";

fn answer(memory: &dyn Memory, compartment: CompartmentId, subject: SubjectId) -> Vec<Statement> {
    let recalled = memory
        .recall(compartment, subject)
        .expect("the recall answers");
    let verified = recalled
        .into_iter()
        .filter(|claim| claim.state == ClaimState::Verified);
    verified.map(|claim| claim.statement).collect()
}

fn change(memory: &dyn Memory, earlier: &Claim, current: &Claim) {
    memory.remember(current).expect("the current fact is kept");
    let mut marked = earlier.clone();
    marked.state = ClaimState::Disputed;
    marked.evidence.push(current.evidence[0]);
    memory
        .remember(&marked)
        .expect("the earlier fact is marked");
}

/// `superseded` judges the claim at `at` in `recall` against every claim of the same slice.
/// The conjunct numbers follow `docs/decisions/232-superseded-is-the-predicate-of-one-test-over-one-recall.md`.
fn superseded(recall: &[Claim], at: usize) -> bool {
    let claim = &recall[at];
    let behind = claim.evidence.get(1..).unwrap_or_default();
    claim.state == ClaimState::Disputed // (1)
        && recall.iter().any(|other| {
            other.id != claim.id // (2)
                && other.state == ClaimState::Verified // (3)
                && other.evidence.first() // (4)
                    .is_some_and(|source| behind.contains(source)) // (5)
        })
}

#[derive(Default)]
struct Rotating {
    inner: InMemoryMemory,
    by: Mutex<usize>,
}

impl Memory for Rotating {
    fn remember(&self, claim: &Claim) -> Result<(), PortError> {
        self.inner.remember(claim)
    }

    fn recall(
        &self,
        compartment: CompartmentId,
        subject: SubjectId,
    ) -> Result<Vec<Claim>, PortError> {
        let mut claims = self.inner.recall(compartment, subject)?;
        if !claims.is_empty() {
            let by = *locked(&self.by) % claims.len();
            claims.rotate_left(by);
        }
        Ok(claims)
    }
}

const EARLIER: usize = 0;
const CURRENT: usize = 1;
const LATER_DISPUTED: usize = 2;
const LATER_CLAIMED: usize = 3;

struct Facts {
    scope: ScopeId,
    subject: SubjectId,
    origin: RunId,
    sources: [EventId; 3],
    ids: [ClaimId; 4],
    statements: [Statement; 4],
    times: [Timestamp; 4],
}

impl Facts {
    fn drawn(stream: &mut Stream, when: Ordering) -> Self {
        let earlier = stream.between(10_000, 1_000_000);
        let current = match when {
            Ordering::Less => earlier - stream.between(1, 9_999),
            Ordering::Equal => earlier,
            Ordering::Greater => earlier + stream.between(1, 9_999),
        };
        let newest = earlier.max(current);
        let later = [0; 2].map(|_| newest + stream.between(1, 9_999));
        let times = [earlier, current, later[0], later[1]].map(Timestamp::from_millis);
        let shard = stream.between(1, 99);
        let statements = [EARLIER, CURRENT, LATER_DISPUTED, LATER_CLAIMED].map(|fact| {
            let entries = stream.between(1, 9_999);
            let text = format!("fact {fact}: shard {shard} of the cache holds {entries} entries");
            Statement::new(&text).unwrap()
        });
        let at = Timestamp::from_millis(0);
        let mut id = || u128::from(stream.draw());
        Self {
            scope: ScopeId::mint(at, id()).unwrap(),
            subject: SubjectId::mint(at, id()).unwrap(),
            origin: RunId::mint(at, id()).unwrap(),
            sources: [0; 3].map(|_| EventId::mint(at, id()).unwrap()),
            ids: std::array::from_fn(|fact| ClaimId::mint(times[fact], id()).unwrap()),
            statements,
            times,
        }
    }

    fn claim(&self, fact: usize, state: ClaimState, evidence: Vec<EvidenceRef>) -> Claim {
        Claim {
            id: self.ids[fact],
            subject: self.subject,
            statement: self.statements[fact].clone(),
            origin_run: self.origin,
            evidence,
            untrusted_origin: false,
            state,
            scope: self.scope,
            compartment: CompartmentId::of(self.scope),
            created_at: self.times[fact],
            schema_version: RecordKind::Claim.level(),
        }
    }

    fn assert_each_rotation(&self, memory: &Rotating, len: usize, check: impl Fn(&[Claim])) {
        let (compartment, subject) = (CompartmentId::of(self.scope), self.subject);
        let mut firsts = Vec::new();
        for by in 0..len {
            *locked(&memory.by) = by;
            let recall = memory
                .recall(compartment, subject)
                .expect("the recall answers");
            assert_eq!(
                recall.len(),
                len,
                "the recall holds every kept claim of the subject"
            );
            firsts.push(recall[0].id);
            let current = vec![self.statements[CURRENT].clone()];
            let answered = answer(memory, compartment, subject);
            assert_eq!(
                answered, current,
                "the run answers with the current fact alone"
            );
            for (at, claim) in recall.iter().enumerate() {
                let earlier = claim.id == self.ids[EARLIER];
                assert_eq!(
                    superseded(&recall, at),
                    earlier,
                    "the earlier fact alone is superseded"
                );
            }
            check(&recall);
        }
        firsts.sort();
        let mut ids = self.ids[..len].to_vec();
        ids.sort();
        assert_eq!(firsts, ids, "each claim stands first in one rotation");
    }
}

mod acceptance {
    mod p9 {
        use super::super::*;

        #[test]
        fn current_fact_used_changed_fact_superseded() {
            let mut stream = Stream::new(tod_seed(), LABEL);
            let whens = [Ordering::Less, Ordering::Equal, Ordering::Greater];
            let scenarios = whens.map(|when| Facts::drawn(&mut stream, when));
            let orders = [Ordering::Less, Ordering::Equal, Ordering::Greater];
            for (facts, order) in scenarios.iter().zip(orders) {
                let [e1, e2, e3] = facts.sources.map(EvidenceRef::Event);
                assert!(
                    e1 != e2 && e2 != e3 && e1 != e3,
                    "each source differs from the other two"
                );
                let stated = &facts.statements;
                assert!(
                    (0..4).all(|fact| !stated[..fact].contains(&stated[fact])),
                    "each fact has a statement of its own"
                );
                let earlier = facts.claim(EARLIER, ClaimState::Verified, vec![e1]);
                let current = facts.claim(CURRENT, ClaimState::Verified, vec![e2]);
                assert_eq!(
                    current.created_at.cmp(&earlier.created_at),
                    order,
                    "the current fact's time stands before, at or after the earlier fact's"
                );
                if order != Ordering::Equal {
                    assert_eq!(
                        current.id.cmp(&earlier.id),
                        order,
                        "the ids of the two facts follow their times"
                    );
                }
                let memory = Rotating::default();
                let (compartment, subject) = (CompartmentId::of(facts.scope), facts.subject);

                memory.remember(&earlier).expect("the earlier fact is kept");
                let before = answer(&memory, compartment, subject);
                let first = vec![facts.statements[EARLIER].clone()];
                assert_eq!(
                    before, first,
                    "before the change the run answers with the earlier fact"
                );

                let unmarked = Rotating::default();
                for fact in [&earlier, &current] {
                    unmarked.remember(fact).expect("a fact is kept");
                }
                for by in 0..2 {
                    *locked(&unmarked.by) = by;
                    let answered = answer(&unmarked, compartment, subject);
                    let both = [EARLIER, CURRENT].map(|fact| &facts.statements[fact]);
                    assert!(
                        answered.len() == 2 && both.iter().all(|fact| answered.contains(fact)),
                        "over two `Verified` facts the run answers with both statements"
                    );
                }

                change(&memory, &earlier, &current);
                let marked = Claim {
                    id: facts.ids[EARLIER],
                    subject: facts.subject,
                    statement: facts.statements[EARLIER].clone(),
                    origin_run: facts.origin,
                    evidence: vec![e1, e2],
                    untrusted_origin: false,
                    state: ClaimState::Disputed,
                    scope: facts.scope,
                    compartment,
                    created_at: facts.times[EARLIER],
                    schema_version: RecordKind::Claim.level(),
                };
                let mut expected = vec![marked, current.clone()];
                expected.sort_by_key(|claim| claim.id);
                facts.assert_each_rotation(&memory, 2, |recall| {
                    let mut sorted = recall.to_vec();
                    sorted.sort_by_key(|claim| claim.id);
                    assert_eq!(
                        sorted, expected,
                        "the recall holds the marked and the current fact"
                    );
                });

                let disputed = facts.claim(LATER_DISPUTED, ClaimState::Disputed, vec![e2]);
                let unchecked = facts.claim(LATER_CLAIMED, ClaimState::Claimed, vec![e3, e2]);
                let newest = earlier.created_at.max(current.created_at);
                assert!(
                    [&disputed, &unchecked]
                        .iter()
                        .all(|later| later.created_at > newest),
                    "the later claims are newer than both facts"
                );
                for later in [&disputed, &unchecked] {
                    memory.remember(later).expect("a later claim is kept");
                }
                facts.assert_each_rotation(&memory, 4, |recall| {
                    for (fact, state, evidence) in [
                        (LATER_DISPUTED, ClaimState::Disputed, &[e2][..]),
                        (LATER_CLAIMED, ClaimState::Claimed, &[e3, e2][..]),
                    ] {
                        let later = recall
                            .iter()
                            .find(|claim| claim.id == facts.ids[fact])
                            .unwrap();
                        assert_eq!((later.state, later.evidence.as_slice()), (state, evidence));
                    }
                    let both: Vec<Claim> = recall
                        .iter()
                        .filter(|claim| claim.state == ClaimState::Disputed)
                        .cloned()
                        .collect();
                    assert_eq!(both.len(), 2, "the recall holds two disputed claims");
                    for at in 0..both.len() {
                        assert!(
                            !superseded(&both, at),
                            "a disputed claim supersedes no claim"
                        );
                    }
                });
            }
        }
    }
}
