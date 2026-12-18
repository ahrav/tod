//! Further cases in the form of the port's suite: each takes the adapter as `&dyn RecordStore` with a second
//! handle, writes under keys it mints from the store's clock and `run`, and panics at the first broken rule.

use tod_core::ports::record_store::{
    Expect, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    ClaimId, CompartmentId, ConnectionId, CorrelationId, DestinationId, EffectKind, EventId, Key,
    LinkId, NoteId, OperationId, ScopeId, Serves, SourceId, SubjectId, TaskId, Timestamp, TraceId,
    encode,
};

use crate::sequence::{self, Rng};

/// The last millisecond a minted id holds.
const LAST_ID_MILLI: u64 = (1 << 48) - 1;

/// The pairs of records each kind is put with.
const PAIRS: usize = 8;

/// Moves `record` under the key that `at` and `draw` give its kind.
fn rekey(record: &mut Record, at: Timestamp, draw: u128) {
    let minted = "an id time inside the id range";
    let text = format!("further-{:x}-{draw:x}", at.as_millis());
    match record {
        Record::Scope(row) => row.id = ScopeId::mint(at, draw).expect(minted),
        Record::Event(row) => row.id = EventId::mint(at, draw).expect(minted),
        Record::Task(row) => row.id = TaskId::mint(at, draw).expect(minted),
        Record::Wait(row) => row.correlation_id = CorrelationId::mint(at, draw).expect(minted),
        Record::Operation(row) => {
            let compartment = CompartmentId::of(ScopeId::mint(at, draw).expect(minted));
            let task = TaskId::mint(at, draw).expect(minted);
            let effect = EffectKind::new("further").expect("a valid label");
            let destination = DestinationId::new("further").expect("a valid label");
            row.id = OperationId::derive(compartment, task, Serves::Goal, &effect, &destination);
        }
        Record::TraceEntry(row) => row.id = TraceId::mint(at, draw).expect(minted),
        Record::Subject(row) => row.id = SubjectId::mint(at, draw).expect(minted),
        Record::Link(row) => row.id = LinkId::mint(at, draw).expect(minted),
        Record::Claim(row) => row.id = ClaimId::mint(at, draw).expect(minted),
        Record::SourceCursor(row) => row.source = SourceId::new(&text).expect("a valid source"),
        Record::Note(row) => row.id = NoteId::mint(at, draw).expect(minted),
        Record::Spend(row) => row.scope = ScopeId::mint(at, draw).expect(minted),
        Record::Connection(row) => row.id = ConnectionId::new(&text).expect("a valid label"),
    }
}

/// A drawn record of `kind` that `encode` takes, under the key of `at` and `draw`.
fn drawn(rng: &mut Rng, kind: RecordKind, at: Timestamp, draw: u128) -> Record {
    loop {
        let mut record = sequence::record(rng, kind);
        if encode(&record).is_ok() {
            rekey(&mut record, at, draw);
            return record;
        }
    }
}

#[track_caller]
fn holds(handles: [&dyn RecordStore; 2], record: &Record, version: u64, rule: &str) {
    let row = Versioned::new(record.clone(), version);
    for handle in handles {
        let held = handle.get(&record.key()).expect("get answers");
        assert_eq!(held.as_ref(), Some(&row), "{rule}, read by key");
        let rows = handle.scan(record.kind()).expect("scan answers");
        assert!(rows.contains(&row), "{rule}, read by a scan");
    }
}

#[track_caller]
fn lands(store: &dyn RecordStore, record: &Record, expect: Expect, rule: &str) {
    let transaction = Transaction::new().put(record.clone(), expect);
    assert_eq!(store.commit(transaction), Ok(()), "{rule}");
}

/// For every kind and each of `PAIRS` pairs of drawn records under one key: the first lands under `Absent`,
/// the second under `Version(1)` and the first again under `Version(2)`, and after each put both handles read
/// the record that was put, by key and by a scan. A drawn record holds every field of its kind, so the two
/// records of a pair differ in most fields, and across the pairs each optional field is set, changed and
/// cleared by a put under `Version`.
pub fn update_stores_every_field(store: &dyn RecordStore, other: &dyn RecordStore, run: u64) {
    let now = store.now().expect("now answers");
    let at = now.min(Timestamp::from_millis(LAST_ID_MILLI));
    let mut rng = Rng::new(run);
    let mut draws = 0_u128;
    for kind in RecordKind::ALL {
        for _ in 0..PAIRS {
            draws += 1;
            let draw = (u128::from(run) << 16) | draws;
            let first = drawn(&mut rng, kind, at, draw);
            let second = drawn(&mut rng, kind, at, draw);
            assert_eq!(first.key(), second.key(), "a pair shares its key");
            let key: Key = first.key();
            let rule = format!("further: a minted {kind:?} key holds nothing");
            assert_eq!(store.get(&key).expect("get answers"), None, "{rule}");
            let rule = format!("further: a {kind:?} put under Absent is stored whole");
            lands(store, &first, Expect::Absent, &rule);
            holds([store, other], &first, 1, &rule);
            let rule =
                format!("further: a {kind:?} put under Version(1) stores every field it carries");
            lands(other, &second, Expect::Version(1), &rule);
            holds([store, other], &second, 2, &rule);
            let rule =
                format!("further: a {kind:?} put under Version(2) stores every field it carries");
            lands(store, &first, Expect::Version(2), &rule);
            holds([store, other], &first, 3, &rule);
        }
    }
}

/// A reading of `now` on one handle after a commit of one passing check through the other is at least the
/// committing handle's reading before that commit, in both directions. The case tells adapters apart where the
/// two handles read host clocks of their own and the committing handle's clock moved since its last put.
pub fn now_after_a_guard_only_commit(store: &dyn RecordStore, other: &dyn RecordStore, run: u64) {
    let now = store.now().expect("now answers");
    let at = now.min(Timestamp::from_millis(LAST_ID_MILLI));
    let mut rng = Rng::new(run);
    let held = drawn(&mut rng, RecordKind::Subject, at, u128::from(run) << 16);
    lands(
        store,
        &held,
        Expect::Absent,
        "further: the checked subject lands",
    );
    for (first, second) in [(store, other), (other, store)] {
        let before = first.now().expect("now answers");
        let check = Transaction::new().check(held.key(), Expect::Version(1));
        assert_eq!(
            first.commit(check),
            Ok(()),
            "further: a passing check commits"
        );
        let after = second.now().expect("now answers");
        let rule = "further: now on the second handle after a guard-only commit through the first is not \
                    earlier than the first handle's reading before that commit";
        assert!(before <= after, "{rule}");
    }
}
