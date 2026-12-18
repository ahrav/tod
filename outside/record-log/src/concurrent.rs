//! Cases on two threads over two handles of one store. Each returns the count of wrong answers it saw, which
//! is 0 over an adapter that keeps the port's rules on one atomic step and one committed state.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    Alias, CompartmentId, Key, ScopeId, Subject, SubjectId, SubjectKind, Timestamp,
};

const LAST_ID_MILLI: u64 = (1 << 48) - 1;

/// The subjects one commit of `scan_beside_commits` puts.
const WIDTH: usize = 32;

fn subject(store: &dyn RecordStore, run: u64, place: u128) -> Subject {
    let now = store.now().expect("now answers");
    let at = now.min(Timestamp::from_millis(LAST_ID_MILLI));
    let draw = (u128::from(run) << 16) | place;
    let id = SubjectId::mint(at, draw).expect("an id time inside the id range");
    let scope = ScopeId::mint(at, draw).expect("an id time inside the id range");
    let kind = SubjectKind::new("finding").expect("a valid label");
    Subject::new(id, kind, scope, CompartmentId::of(scope), now)
}

fn version(handle: &dyn RecordStore, key: &Key) -> u64 {
    let row = handle.get(key).expect("get answers");
    row.expect("the fixture's row").version()
}

/// Each of the two handles takes `rounds` turns on a thread of its own: it reads the version of one row and
/// puts the row under that version. Every put that lands adds 1 to the version, so the row ends at 1 plus the
/// count of landed puts. Returns the distance between the two.
pub fn racing_puts(store: &dyn RecordStore, other: &dyn RecordStore, run: u64, rounds: u64) -> u64 {
    let record = Record::Subject(subject(store, run, 1));
    let key = record.key();
    let first = Transaction::new().put(record.clone(), Expect::Absent);
    assert_eq!(store.commit(first), Ok(()), "the fixture's row lands");
    let landed = AtomicU64::new(0);
    thread::scope(|scope| {
        for handle in [store, other] {
            scope.spawn(|| {
                for _ in 0..rounds {
                    let held = Expect::Version(version(handle, &key));
                    let put = Transaction::new().put(record.clone(), held);
                    if handle.commit(put) == Ok(()) {
                        landed.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    (1 + landed.load(Ordering::SeqCst)).abs_diff(version(store, &key))
}

/// `other` puts `WIDTH` subjects in one commit, `rounds` times, each commit with one new alias on every row,
/// while `store` scans. One scan reads one committed state, so the fixture's rows of a scan share one alias.
/// Returns the count of scans and the count of them whose rows hold two aliases or miss a row.
pub fn scan_beside_commits(
    store: &dyn RecordStore,
    other: &dyn RecordStore,
    run: u64,
    rounds: u64,
) -> (u64, u64) {
    let subjects: Vec<Subject> = (0..WIDTH)
        .map(|place| subject(store, run, 100 + place as u128))
        .collect();
    let keys: BTreeSet<Key> = subjects.iter().map(|row| Key::Subject(row.id)).collect();
    let commit = |handle: &dyn RecordStore, round: u64| {
        let alias = Alias::new(&format!("round-{round}")).expect("a valid alias");
        let expect = match round {
            0 => Expect::Absent,
            held => Expect::Version(held),
        };
        let puts = subjects.iter().fold(Transaction::new(), |puts, row| {
            let mut row = row.clone();
            row.aliases = vec![alias.clone()];
            puts.put(Record::Subject(row), expect)
        });
        assert_eq!(handle.commit(puts), Ok(()), "round {round} lands");
    };
    commit(store, 0);
    let done = AtomicBool::new(false);
    let (mut scans, mut wrong) = (0, 0);
    thread::scope(|scope| {
        scope.spawn(|| {
            (1..=rounds).for_each(|round| commit(other, round));
            done.store(true, Ordering::SeqCst);
        });
        while !done.load(Ordering::SeqCst) {
            let rows = store.scan(RecordKind::Subject).expect("scan answers");
            let fixture = rows.iter().filter(|row| keys.contains(&row.record().key()));
            let aliases: Vec<&Record> = fixture.map(|row| row.record()).collect();
            let rounds: BTreeSet<_> = aliases
                .iter()
                .filter_map(|record| match record {
                    Record::Subject(row) => row.aliases.first(),
                    _ => None,
                })
                .collect();
            scans += 1;
            wrong += u64::from(aliases.len() != WIDTH || rounds.len() != 1);
        }
    });
    (scans, wrong)
}
