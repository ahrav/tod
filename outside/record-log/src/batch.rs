//! The batches a writing process commits and a reader checks after the process was killed.

use tod_core::ports::record_store::{Expect, Record, Transaction};
use tod_core::records::{
    Alias, CompartmentId, Key, ScopeId, Subject, SubjectId, SubjectKind, Timestamp,
};

pub const WIDTH: u128 = 3;

fn subject(number: u64, place: u128) -> Subject {
    let at = Timestamp::from_millis(0);
    let draw = u128::from(number) * WIDTH + place;
    let id = SubjectId::mint(at, draw).expect("the least id time");
    let scope = ScopeId::mint(at, 0).expect("the least id time");
    let kind = SubjectKind::new("finding").expect("a valid label");
    let mut subject = Subject::new(id, kind, scope, CompartmentId::of(scope), at);
    // The aliases enlarge the frame so a kill is more likely to interrupt a frame write.
    let alias = format!("batch {number} place {place} {}", "x".repeat(180));
    subject.aliases = vec![Alias::new(&alias).expect("a valid alias"); 3];
    subject
}

#[must_use]
pub fn keys(number: u64) -> Vec<Key> {
    (0..WIDTH)
        .map(|place| Key::Subject(subject(number, place).id))
        .collect()
}

#[must_use]
pub fn batch(number: u64) -> Transaction {
    (0..WIDTH).fold(Transaction::new(), |puts, place| {
        puts.put(Record::Subject(subject(number, place)), Expect::Absent)
    })
}
