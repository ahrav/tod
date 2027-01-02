use std::ffi::OsStr;
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::{Project, gain_locked as gain, judged, label};
use crate::cli::SpendAct;
use crate::serve::spend;
use crate::triage::projects::scopes;
use doubles::{Draws, Full};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::AliasSet;
use tod_core::records::{
    Alias, Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryKey, DestinationId,
    GoalVersion, Hold, Key, Scope, ScopeId, Serves, SourceCursor, SourceId, Spend, Task, TaskId,
    Timestamp, WorkerId,
};
use tod_core::verbs::Lease;
use tod_kernel::{DenialKind, Kernel, KernelError};
use tod_sim::ports::{
    Call, Engine, Grant, Keys, Method, Outcome, Probe, Reading, SlotId, Verb, slot_ports,
};

#[cfg(test)]
#[path = "../../../tests/support/projects_doubles.rs"]
mod doubles;

const CAP: u64 = 100;
const UNREAD: &str =
    "the rows that TOD_PROJECTS is compared with did not read as a triage root and its projects";
const UNSOUND: &str =
    "a project of TOD_PROJECTS holds a scope or a cursor that no gain under the triage root writes";
const UNTIMED: &str = "the store gave no time for the projects of TOD_PROJECTS";
const UNMINTED: &str = "no scope id was minted for a project of TOD_PROJECTS";
const UNKNOWN: &str =
    "the commit of the projects of TOD_PROJECTS has an unknown outcome, and the root may hold them";
const REFUSED: &str = "the store refused the commit of the projects of TOD_PROJECTS";

fn no(found: &str) -> Result<(), String> {
    Err(found.to_owned())
}
fn over(spent: &str, part: u64) -> Result<(), String> {
    Err(format!(
        "the shares of TOD_PROJECTS and the triage root's spend, {spent}, sum to more than its cap, {part}"
    ))
}
fn cost(billionths: u64) -> Cost {
    Cost::from_billionths(billionths)
}
fn projects(entries: &[(&str, u64)]) -> Vec<Project> {
    let entries = entries.iter().enumerate();
    let entries = entries.map(|(at, (name, share))| format!("{name}:{share}:w{at}"));
    let text = entries.collect::<Vec<_>>().join(" ");
    let text = (!text.is_empty()).then_some(OsStr::new(&text));
    judged(text, cost(u64::MAX)).expect("a text in its form")
}

type Act = Box<dyn FnOnce(&InMemoryRecordStore) + Send>;
type Fault = (Method, usize, Grant);

struct Rig {
    family: Arc<InMemoryPorts>,
    fault: Fault,
    calls: AtomicUsize,
    act: Mutex<Option<Act>>,
    commits: Mutex<Vec<Call>>,
}

impl Engine for Rig {
    fn before(&self, _: SlotId, call: &Call) -> Grant {
        if call.method == Method::Commit {
            self.commits.lock().expect("the calls").push(call.clone());
        }
        let (method, at, grant) = self.fault;
        if call.method != method || self.calls.fetch_add(1, Ordering::SeqCst) + 1 != at {
            return Grant::Proceed;
        }
        if let Some(act) = self.act.lock().expect("the act").take() {
            act(self.family.record_store());
        }
        grant
    }
    fn after(&self, _: SlotId, _: &Call, _: &Outcome) {}
    fn start(&self, _: SlotId, _: &Verb, _: Option<&Lease>) {}
    fn end(&self, _: SlotId, _: &Verb, _: Option<&Probe>) {}
    fn local(&self, _: SlotId) -> bool {
        true
    }
}

struct Root {
    family: Arc<InMemoryPorts>,
    id: ScopeId,
}

impl Root {
    fn new() -> Self {
        let family = Arc::new(InMemoryPorts::new(605));
        let at = Timestamp::from_millis(1);
        let id = ScopeId::mint(at, 9).expect("an id");
        let compartment = CompartmentId::of(id);
        let sink = DestinationId::new("private").expect("a destination");
        let own = Authority::empty().with_read(compartment).with_publish(sink);
        let mut root = Scope::new(id, own, Budget::capped_at(cost(CAP)), compartment, at);
        root.goal_version = GoalVersion::INITIAL.successor().expect("a version");
        let triage = SourceId::new("triage").expect("a source");
        let cursor = SourceCursor::new(triage, 60_000, id, compartment, at);
        let pair = Transaction::new()
            .put(Record::Scope(root), Expect::Absent)
            .put(Record::SourceCursor(cursor), Expect::Absent);
        family.record_store().commit(pair).expect("the triage pair");
        Self { family, id }
    }
    fn rows(&self) -> Vec<Versioned> {
        let scan = |kind| self.family.record_store().scan(kind).expect("a scan");
        RecordKind::ALL.into_iter().flat_map(scan).collect()
    }
    fn row(&self, key: &Key) -> Option<Versioned> {
        self.family.record_store().get(key).expect("a read")
    }
    fn root(&self) -> Scope {
        scope(self.row(&Key::Scope(self.id)))
    }
    fn whole(&self) -> u64 {
        let caps = self.rows().into_iter().map(|row| match row.record() {
            Record::Scope(s) if s.parent.unwrap_or(s.id) == self.id => s.budget.cap().billionths(),
            _ => 0,
        });
        caps.sum()
    }
    fn project(&self, name: &str) -> (Scope, SourceCursor) {
        let source = SourceId::new(&label(name)).expect("a source");
        let cursor = self.row(&Key::SourceCursor(source)).expect("a cursor");
        let Record::SourceCursor(cursor) = cursor.into_record() else {
            panic!("a cursor's row");
        };
        (scope(self.row(&Key::Scope(cursor.scope))), cursor)
    }
    fn gain(&self, entries: &[(&str, u64)]) -> (Result<(), String>, Vec<Call>) {
        self.gain_under(entries, (Method::Commit, 1, Grant::Proceed))
    }
    fn gain_under(&self, entries: &[(&str, u64)], fault: Fault) -> (Result<(), String>, Vec<Call>) {
        let (answer, commits, _) = self.counted(&projects(entries), fault, None, None);
        (answer, commits)
    }
    fn counted(
        &self,
        projects: &[Project],
        fault: Fault,
        act: Option<Act>,
        ids: Option<(&InMemoryClock, &dyn Entropy)>,
    ) -> (Result<(), String>, Vec<Call>, usize) {
        let rig = Arc::new(Rig {
            family: Arc::clone(&self.family),
            fault,
            calls: AtomicUsize::new(0),
            act: Mutex::new(act),
            commits: Mutex::default(),
        });
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&self.family), rig.clone());
        let (store, whole) = (&*ports.record_store, Some(cost(self.whole())));
        let answer = match ids {
            Some((clock, entropy)) => gain(store, (clock, entropy), projects, whole),
            None => gain(store, (&*ports.clock, &*ports.entropy), projects, whole),
        };
        let commits = rig.commits.lock().expect("the calls").clone();
        (answer, commits, rig.calls.load(Ordering::SeqCst))
    }
}

fn scope(row: Option<Versioned>) -> Scope {
    let Record::Scope(scope) = row.expect("a scope").into_record() else {
        panic!("a scope's row");
    };
    scope
}
const A: (&str, u64) = ("acme/alpha", 60);
const B: (&str, u64) = ("acme/beta", 40);
fn put_scopes(call: &Call) -> usize {
    let Keys::Puts(keys) = &call.keys else {
        panic!("a commit's puts");
    };
    let count = |kind| keys.iter().filter(|key| key.kind() == kind).count();
    let (scopes, cursors) = (count(RecordKind::Scope), count(RecordKind::SourceCursor));
    assert_eq!(
        (scopes, scopes + cursors),
        (cursors + 1, keys.len()),
        "{keys:?}"
    );
    cursors
}

#[test]
fn a_gain_writes_the_two_rows_of_each_project_that_the_root_lacks_in_one_commit() {
    let root = Root::new();
    let before = root.rows();
    let (answer, commits) = root.gain(&[A, B]);
    assert_eq!((answer, commits.len()), (Ok(()), 1));
    assert_eq!(put_scopes(&commits[0]), 2);
    let ids = [root.id, root.project(A.0).0.id, root.project(B.0).0.id];
    let guards = ids.map(|id| (Key::Spend(id), Expect::Absent));
    let triage = SourceId::new("triage").expect("a source");
    let cursor = [(Key::SourceCursor(triage), Expect::Version(1))];
    assert_eq!(commits[0].checks, [&cursor[..], &guards].concat());
    let gained = root.rows();
    assert_eq!((gained.len(), root.whole()), (before.len() + 4, CAP));
    let moved = before.iter().filter(|row| !gained.contains(row));
    assert_eq!(moved.count(), 1, "the triage root's scope: {gained:?}");
    let own = root.root();
    for (name, share) in [A, B] {
        let (scope, cursor) = root.project(name);
        let aliases: Vec<&str> = scope.aliases.iter().map(Alias::as_str).collect();
        assert_eq!(aliases, [name]);
        assert_eq!(scope.name.as_str(), label(name));
        assert_eq!(scope.budget, Budget::capped_at(cost(share)));
        assert_eq!((scope.parent, scope.scope), (Some(root.id), scope.id));
        assert_eq!(scope.compartment, own.compartment);
        assert_eq!(scope.authority, own.authority);
        assert_eq!(scope.goal_version, own.goal_version);
        assert_eq!(
            (cursor.scope, cursor.compartment),
            (scope.id, own.compartment)
        );
        assert_eq!(cursor.stale_after_ms, 60_000);
    }
    let (answer, commits) = root.gain(&[B, A]);
    assert_eq!(
        (answer, commits),
        (Ok(()), Vec::new()),
        "nothing is lacking"
    );
    assert_eq!(root.rows(), gained);
}

#[test]
fn a_failed_commit_leaves_all_rows_of_the_gain_or_none_and_is_called_once() {
    let rows = [(Grant::FailBefore, 0), (Grant::ApplyAndFail, 4)];
    for (grant, added) in rows {
        let root = Root::new();
        let before = root.rows();
        let (answer, commits) = root.gain_under(&[A, B], (Method::Commit, 1, grant));
        assert_eq!((answer, commits.len()), (no(UNKNOWN), 1), "{grant:?}");
        assert_eq!(root.rows().len(), before.len() + added, "{grant:?}");
        assert_eq!(root.whole(), CAP, "{grant:?}: none of the gain or all");
        let twin = Root::new();
        assert!(added == 0 || twin.gain(&[A, B]).0.is_ok());
        assert_eq!(root.rows(), twin.rows(), "{grant:?}: each version");
        let (answer, commits) = root.gain(&[A, B]);
        let second = usize::from(added == 0);
        assert_eq!((answer, commits.len()), (Ok(()), second), "{grant:?}");
        let gained = root.rows();
        assert_eq!(gained.len(), before.len() + 4, "{grant:?}");
        assert_eq!(root.gain(&[A, B]), (Ok(()), Vec::new()), "{grant:?}");
        assert_eq!(root.rows(), gained, "{grant:?}");
    }
}

/// Puts the row under `key` once more, or the first `Spend` of its scope.
fn moved(records: &InMemoryRecordStore, key: &Key) {
    let row = records.get(key).expect("a read");
    let version = row.as_ref().map(|row| Expect::Version(row.version()));
    let first = || match key {
        Key::Spend(id) => {
            let own = CompartmentId::of(Root::new().id);
            Record::Spend(Spend::new(*id, own, Timestamp::from_millis(1)))
        }
        _ => panic!("a row"),
    };
    let row = row.map_or_else(first, Versioned::into_record);
    let same = Transaction::new().put(row, version.unwrap_or(Expect::Absent));
    records.commit(same).expect("the row moves");
}

impl Root {
    fn spent(&self, settled: u64, held: u64) -> Record {
        let at = Timestamp::from_millis(1);
        let mut spend = Spend::new(self.id, CompartmentId::of(self.id), at);
        spend.settled = cost(settled);
        let run = CorrelationId::mint(at, 3).expect("an id");
        spend.holds.push(Hold::new(run, cost(held), at));
        Record::Spend(spend)
    }
    fn spend(&self, settled: u64, held: u64) {
        let put = Transaction::new().put(self.spent(settled, held), Expect::Absent);
        let put = self.family.record_store().commit(put);
        put.expect("the triage root's spend");
    }
}

struct Behind {
    family: Arc<InMemoryPorts>,
    key: Key,
    act: Mutex<Option<Act>>,
    commits: AtomicUsize,
}

impl Engine for Behind {
    fn before(&self, _: SlotId, call: &Call) -> Grant {
        if call.method == Method::Commit {
            self.commits.fetch_add(1, Ordering::SeqCst);
        }
        Grant::Proceed
    }
    fn after(&self, _: SlotId, _: &Call, _: &Outcome) {}
    fn start(&self, _: SlotId, _: &Verb, _: Option<&Lease>) {}
    fn end(&self, _: SlotId, _: &Verb, _: Option<&Probe>) {}
    fn local(&self, _: SlotId) -> bool {
        true
    }
    fn reading(&self, _: SlotId, read: &dyn Fn() -> Reading) {
        if read().rows.iter().any(|(key, _)| *key == self.key)
            && let Some(act) = self.act.lock().expect("the act").take()
        {
            act(self.family.record_store());
        }
    }
}

/// Each act changes the store after `gain` first reads the triage root's `Spend` key and before `gain` attempts its
/// commit.
#[test]
fn a_row_that_moves_between_the_gain_s_read_and_its_commit_refuses_the_gain() {
    let entries = [("acme/alpha", 10), ("acme/beta", 10)];
    let root = Root::new();
    let [scope, spend] = [Key::Scope(root.id), Key::Spend(root.id)];
    let (last, first) = (spend.clone(), root.spent(1, 1));
    let absent = move |records: &InMemoryRecordStore| {
        let put = Transaction::new().put(first, Expect::Absent);
        records.commit(put).expect("a first spend");
    };
    let pair = move |records: &InMemoryRecordStore| {
        let ports = InMemoryPorts::new(606).worker().ports();
        let ids = (&*ports.clock, &*ports.entropy);
        let list = projects(&entries[1..]);
        assert_eq!(gain(records, ids, &list, Some(cost(CAP))), Ok(()));
    };
    let rows: [(&str, bool, usize, Act); 4] = [
        (
            "the scope",
            false,
            2,
            Box::new(move |records| moved(records, &scope)),
        ),
        ("the absent spend", false, 2, Box::new(absent)),
        (
            "the spend",
            true,
            2,
            Box::new(move |records| moved(records, &spend)),
        ),
        ("another writer's pair", false, 1, Box::new(pair)),
    ];
    for (moves, spent, lacking, act) in rows {
        let root = Root::new();
        if spent {
            root.spend(0, 1);
        }
        let behind = Arc::new(Behind {
            family: Arc::clone(&root.family),
            key: last.clone(),
            act: Mutex::new(Some(act)),
            commits: AtomicUsize::new(0),
        });
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), behind.clone());
        let ids = (&*ports.clock, &*ports.entropy);
        let (store, list) = (&*ports.record_store, projects(&entries));
        let answer = gain(store, ids, &list, Some(cost(CAP)));
        let ran = behind.act.lock().expect("the act").is_none();
        assert!(ran, "{moves}: the gain reads the root's spend");
        let commits = behind.commits.load(Ordering::SeqCst);
        assert_eq!((answer, commits), (no(REFUSED), 1), "{moves}");
        let scopes = root.family.record_store().scan(RecordKind::Scope);
        let stored = scopes.expect("a scan").len();
        assert_eq!(stored, 3 - lacking, "{moves}: no row of the gain");
        let before = root.rows();
        let (answer, commits) = root.gain(&entries);
        assert_eq!((answer, commits.len()), (Ok(()), 1), "{moves}: the next");
        assert_eq!(put_scopes(&commits[0]), lacking, "{moves}");
        let gained = root.rows();
        let moved = before.iter().filter(|row| !gained.contains(row));
        assert_eq!(moved.count(), 1, "{moves}: the triage root's scope");
        assert_eq!(root.gain(&entries), (Ok(()), Vec::new()), "{moves}");
    }
}

#[test]
fn a_gain_counts_every_share_and_what_the_triage_root_settled_and_holds() {
    let gained = |spend: Option<(u64, u64)>, stored: &[(&str, u64)], entries: &[(&str, u64)]| {
        let root = Root::new();
        assert_eq!(root.gain(stored).0, Ok(()));
        if let Some((settled, held)) = spend {
            root.spend(settled, held);
        }
        let before = root.rows();
        let (answer, commits) = root.gain(entries);
        assert_eq!(commits.len(), usize::from(answer.is_ok()));
        assert_eq!(root.rows() == before, answer.is_err());
        let again = root.gain(if answer.is_ok() { entries } else { stored });
        assert_eq!((again, root.whole()), ((Ok(()), Vec::new()), CAP));
        answer
    };
    let (a, b) = (A.0, B.0);
    assert_eq!(gained(None, &[], &[(a, 60), (b, 40)]), Ok(()));
    assert_eq!(gained(None, &[], &[(a, 60), (b, 41)]), over("0", 100));
    assert_eq!(gained(None, &[A], &[A, (b, 40)]), Ok(()));
    assert_eq!(
        gained(None, &[A], &[A, (b, 41)]),
        over("0", 40),
        "a stored share"
    );
    let spent = Some((10, 5));
    assert_eq!(gained(spent, &[A], &[A, (b, 25)]), Ok(()));
    assert_eq!(gained(spent, &[A], &[A, (b, 26)]), over("15", 40));
    let two = [A, (b, 10), ("acme/gamma", 15)];
    assert_eq!(gained(spent, &[A], &two), Ok(()), "two at a later gain");
    assert_eq!(gained(spent, &[], &[(a, 45), (b, 40)]), Ok(()));
    assert_eq!(gained(spent, &[], &[(a, 46), (b, 40)]), over("15", 100));
    assert_eq!(gained(Some((1, 0)), &[], &[(a, u64::MAX)]), over("1", 100));
    let past = over("out of range", 100);
    assert_eq!(gained(Some((u64::MAX, 1)), &[], &[(a, 1)]), past);
}

#[test]
fn a_gain_whose_read_fails_at_any_place_commits_nothing() {
    let gained = |stored: &[(&str, u64)], fault: Fault| {
        let root = Root::new();
        assert_eq!(root.gain(stored).0, Ok(()));
        let before = root.rows();
        let (answer, commits, calls) = root.counted(&projects(&[A, B]), fault, None, None);
        (answer, commits.len(), root.rows() == before, calls)
    };
    let reads = [
        (Method::Get, UNREAD),
        (Method::RecordsWith, UNREAD),
        (Method::Scan, UNREAD),
        (Method::Now, UNTIMED),
    ];
    for stored in [&[][..], &[B][..]] {
        for (method, found) in reads {
            let (answer, _, _, calls) = gained(stored, (method, 0, Grant::Proceed));
            assert!(answer.is_ok() && calls > 0, "{method:?}: {answer:?}");
            for at in 1..=calls {
                let (answer, commits, equal, _) = gained(stored, (method, at, Grant::FailBefore));
                assert_eq!(
                    (answer, commits, equal),
                    (no(found), 0, true),
                    "{stored:?} {method:?} {at}"
                );
            }
        }
    }
}

#[test]
fn a_start_s_check_whose_read_fails_at_any_place_refuses_the_start() {
    let root = shared(&STORED, Some((5, 1)));
    let check = |records: &dyn RecordStore| super::divided(records, Some(cost(CAP)));
    for method in [Method::Get, Method::RecordsWith, Method::Scan] {
        let (found, calls) = under(&root, (method, 0, Grant::Proceed), check);
        assert!(found == Ok(()) && calls > 0, "{method:?}: {found:?}");
        for at in 1..=calls {
            let (found, _) = under(&root, (method, at, Grant::FailBefore), check);
            assert_eq!(found, Err(UNREAD.to_owned()), "{method:?} {at}");
        }
    }
}

fn under<T>(root: &Root, fault: Fault, read: impl Fn(&dyn RecordStore) -> T) -> (T, usize) {
    let rig = counting(root, fault);
    let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
    let found = read(&*ports.record_store);
    (found, rig.calls.load(Ordering::SeqCst))
}

#[test]
fn a_start_s_check_ends_at_its_first_fault_and_names_the_triage_root_by_its_id() {
    let [sound, above] = [(5, 1), (29, 2)].map(|spent| shared(&STORED, Some(spent)));
    let mut own = above.root();
    own.aliases = AliasSet::new([Alias::new("acme/root").expect("an alias")]).expect("one");
    replace_scope(&above, own);
    let over = "a root with projects serves no scope above its cap: the triage root holds a spend with its reserved sum of 31 over a cap of 30";
    let other = "TOD_SPEND_CAP is unset or differs from the stored triage cap with the projects' shares, 100; it is 99, and the least that fits is 76";
    let fault = |at| (Method::Get, at, Grant::FailBefore);
    let (_, listing) = under(&sound, fault(0), |records| super::listed(records).is_some());
    for at in [0, listing + 2, listing + 3] {
        for (root, whole, found) in [(&above, CAP, over), (&sound, CAP - 1, other)] {
            let check = |records: &dyn RecordStore| super::divided(records, Some(cost(whole)));
            let (answer, _) = under(root, fault(at), check);
            assert_eq!(answer, no(found), "read {at} behind a listing of {listing}");
        }
    }
    let bare = Root::new();
    bare.spend(CAP, 1);
    let found = super::divided(bare.family.record_store(), Some(cost(CAP)));
    assert_eq!(found, Ok(()), "a root with no project above its cap");
    let unused = super::divided(Root::new().family.record_store(), Some(cost(CAP - 1)));
    assert!(unused.is_err_and(|found| found.ends_with(" is 99, and the least that fits is 1")));
}

#[test]
fn a_triage_scope_that_stops_being_a_root_at_any_read_takes_no_project() {
    let gained = |method, at: usize, act: Option<Act>, root: &Root| {
        root.counted(&projects(&[A]), (method, at, Grant::Proceed), act, None)
    };
    for method in [Method::RecordsWith, Method::Scan, Method::Get, Method::Now] {
        let calls = gained(method, 0, None, &Root::new()).2;
        assert_eq!(calls, 1, "{method:?}");
        let root = Root::new();
        let mut scope = root.root();
        scope.parent = ScopeId::mint(Timestamp::from_millis(1), 7);
        let act = move |records: &InMemoryRecordStore| {
            let put = Transaction::new().put(Record::Scope(scope), Expect::Version(1));
            records.commit(put).expect("the row changes");
        };
        let (answer, _, _) = gained(method, 1, Some(Box::new(act)), &root);
        assert!(answer.is_err(), "{method:?}");
        let scopes = root.family.record_store().scan(RecordKind::Scope);
        assert_eq!(scopes.expect("a scan").len(), 1, "{method:?}: no project");
    }
}

#[test]
fn a_gain_ends_on_a_stored_project_that_its_list_passes_over_or_gives_another_share() {
    let root = Root::new();
    assert_eq!(root.gain(&[A]).0, Ok(()));
    let before = root.rows();
    let lacks = "TOD_PROJECTS lacks acme/alpha:60, which the root holds";
    let share = "the share of acme/alpha in TOD_PROJECTS differs from the stored cap, 60";
    for (entries, found) in [
        (vec![B], lacks),
        (vec![(A.0, 1), B], share),
        (vec![], lacks),
        (vec![(A.0, 1)], share),
    ] {
        assert_eq!(root.gain(&entries), (no(found), Vec::new()));
        assert_eq!(root.rows(), before, "{found}");
    }
    let mut twice = projects(&[A]);
    twice.extend(projects(&[(A.0, 1)]));
    for _ in 0..2 {
        let proceed = (Method::Commit, 1, Grant::Proceed);
        let (answer, commits, _) = root.counted(&twice, proceed, None, None);
        let found = no("TOD_PROJECTS: one name twice");
        assert_eq!((answer, commits), (found, Vec::new()), "{twice:?}");
        assert_eq!(root.rows(), before, "{twice:?}");
        twice.reverse();
    }
}

#[test]
fn a_cursor_at_another_name_s_label_over_a_stored_scope_ends_the_gain_ahead_of_its_commit() {
    let root = Root::new();
    assert_eq!(root.gain(&[A]).0, Ok(()));
    let (_, mut cursor) = root.project(A.0);
    cursor.source = SourceId::new(&label(B.0)).expect("a source");
    let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
    let put = root.family.record_store().commit(put);
    put.expect("a cursor at the label of the other name");
    let before = root.rows();
    assert_eq!(root.gain(&[A, B]), (no(UNSOUND), Vec::new()));
    assert_eq!(root.rows(), before);
}

#[test]
fn eight_projects_are_gained_in_one_commit_and_no_ninth_joins_them() {
    let root = Root::new();
    let before = root.rows().len();
    let named: Vec<String> = (0..8).map(|at| format!("acme/p{at}")).collect();
    let eight: Vec<_> = named.iter().map(|name| (name.as_str(), 1)).collect();
    let (answer, commits) = root.gain(&eight);
    assert_eq!((answer, commits.len()), (Ok(()), 1));
    assert_eq!((put_scopes(&commits[0]), commits[0].checks.len()), (8, 10));
    let gained = root.rows();
    assert_eq!(gained.len(), before + 16);
    assert_eq!(root.gain(&eight), (Ok(()), Vec::new()));
    let ninth = projects(&[("acme/p8", 1)]);
    let mut nine = projects(&eight);
    nine.extend(ninth.clone());
    for list in [ninth, nine] {
        let proceed = (Method::Commit, 1, Grant::Proceed);
        let (answer, commits, _) = root.counted(&list, proceed, None, None);
        let named = answer.is_err_and(|found| found.starts_with("TOD_PROJECTS"));
        assert!(named, "{list:?}");
        assert_eq!((commits, root.rows()), (Vec::new(), gained.clone()));
    }
}

#[test]
fn a_second_project_with_no_scope_id_of_its_own_ends_the_gain_ahead_of_its_commit() {
    let last = Timestamp::from_millis((1 << 48) - 1);
    let rows = [
        (InMemoryClock::ticking(last), 6),
        (InMemoryClock::new(last), u128::MAX),
    ];
    for (clock, second) in rows {
        let (root, draws) = (Root::new(), Draws(Mutex::new(vec![second, 5])));
        let before = root.rows();
        let proceed = (Method::Commit, 1, Grant::Proceed);
        let ids: Option<(&InMemoryClock, &dyn Entropy)> = Some((&clock, &draws));
        let (answer, commits, _) = root.counted(&projects(&[A, B]), proceed, None, ids);
        assert_eq!((answer, commits), (no(UNMINTED), Vec::new()), "{second}");
        assert!(draws.0.lock().expect("the draws").is_empty(), "two draws");
        assert_eq!(root.rows(), before, "{second}");
    }
}

const STORED: [(&str, u64); 2] = [(A.0, 30), B];
const MORE: [(&str, u64); 3] = [STORED[0], B, ("acme/gamma", 1)];

#[test]
fn a_gain_and_each_spend_word_end_at_any_row_of_their_one_read_that_moves_behind_it() {
    let root = shared(&STORED, None);
    let (own, other) = (root.project(A.0), root.project(B.0));
    let ids = [root.id, own.0.id, other.0.id];
    let triage = SourceId::new("triage").expect("a source");
    let cursors = [triage, own.1.source, other.1.source].map(Key::SourceCursor);
    let rows = [cursors, ids.map(Key::Scope), ids.map(Key::Spend)].concat();
    let words = [carry(9), named(9, A.0), cap(150), share(31)].map(Some);
    let words = [None].into_iter().chain(words);
    for (word, spends) in words.zip([0..3, 0..1, 1..2, 0..1, 0..2]) {
        let behind_the_scan = rows[..6].iter().map(|key| (Method::Get, key));
        let ahead = rows[..6].iter().chain(&rows[6..][spends]);
        let ahead = ahead.map(|key| (Method::Commit, key));
        for (method, key) in behind_the_scan.chain(ahead) {
            let [root, twin] = [(); 2].map(|()| shared(&STORED, None));
            moved(twin.family.record_store(), key);
            let (moves, more) = (key.clone(), projects(&MORE));
            let act: Act = Box::new(move |records| moved(records, &moves));
            let fault = (method, 1, Grant::Proceed);
            let (answer, found) = match &word {
                Some(word) => (root.said(word, fault, Some(act)).0.map(drop), SPEND_REFUSED),
                None => (root.counted(&more, fault, Some(act), None).0, REFUSED),
            };
            let row = format!("{word:?}, or a gain: {method:?} {key:?}");
            assert_eq!((answer, root.rows()), (no(found), twin.rows()), "{row}");
        }
    }
}

/// A second writer moves 5 from the root's part to the share and names the project anew, ahead of any one call.
#[test]
fn a_second_writer_ahead_of_any_call_of_a_spend_word_leaves_the_whole_and_the_name_as_judged() {
    for word in [cap(CAP), cap(150), named(41, B.0)] {
        let said = |method, at| {
            let root = shared(&[B], None);
            let (mut own, mut other) = (root.root(), root.project(B.0).0);
            own.budget = Budget::capped_at(cost(55));
            other.budget = Budget::capped_at(cost(45));
            other.aliases = unbound();
            let (family, id) = (Arc::clone(&root.family), root.id);
            let second = Root { family, id };
            let act: Act = Box::new(move |_| {
                replace_scope(&second, own);
                replace_scope(&second, other);
            });
            let (answer, calls) = root.said(&word, (method, at, Grant::Proceed), Some(act));
            (answer.is_ok_and(|line| line.ends_with("yes")), calls, root)
        };
        for method in [Method::RecordsWith, Method::Scan, Method::Get, Method::Now] {
            // The last `Get` reads the line of the answer.
            for at in 1..=said(method, 0).1 - usize::from(method == Method::Get) {
                let (written, _, root) = said(method, at);
                assert!(!written || word == cap(150), "{word:?}: {method:?} {at}");
                let whole = if written { 150 } else { CAP };
                assert_eq!(root.whole(), whole, "{word:?}: {method:?} {at}");
            }
        }
    }
}

fn unbound() -> AliasSet {
    AliasSet::new([Alias::new("acme/other").expect("an alias")]).expect("one")
}

#[test]
fn a_use_above_a_share_and_another_whole_end_the_last_comparison_of_a_gain() {
    let root = shared(&STORED, None);
    assert!(root.says(&named(41, B.0)).is_ok(), "a carry above");
    let above = "a root with projects serves no scope above its cap: acme/beta holds a spend with its reserved sum of 41 over a cap of 40";
    for list in [&STORED[..], &MORE] {
        assert_eq!(root.gain(list), (no(above), Vec::new()), "{list:?}");
    }
    let mut own = root.project(B.0).0;
    own.budget = Budget::capped_at(cost(41));
    replace_scope(&root, own.clone());
    let whole = "TOD_SPEND_CAP is unset or differs from the stored triage cap with the projects' shares, 101; it is 100, and the least that fits is 71";
    let ports = InMemoryPorts::new(790).worker().ports();
    let (ids, list) = ((&*ports.clock, &*ports.entropy), projects(&STORED));
    let found = gain(root.family.record_store(), ids, &list, Some(cost(CAP)));
    assert_eq!(found, no(whole), "the whole ahead of the share");
    own.id = ScopeId::mint(Timestamp::from_millis(1), 8).expect("an id");
    own.scope = own.id;
    let put = Transaction::new().put(Record::Scope(own), Expect::Absent);
    root.family.record_store().commit(put).expect("a scope");
    root.reads_none(&[cap(150), share(9)], "a project's scope with no cursor");
    assert_eq!(super::project_sources(root.family.record_store()), None);
}

#[test]
fn a_root_of_intake_alone_scans_no_scope_and_holds_no_spend_and_no_cap() {
    let (family, id) = (Arc::new(InMemoryPorts::new(790)), Root::new().id);
    let root = Root { family, id };
    plant_intake(&root);
    let said = root.said(&cap(9), (Method::Scan, 1, Grant::FailBefore), None);
    let rootless = "the root holds no triage root, so no spend and no cap";
    assert_eq!(said, (Err(rootless.to_owned()), 0));
}

#[test]
fn a_spend_row_at_the_id_that_a_gain_mints_refuses_the_whole_gain() {
    let (root, id) = (Root::new(), shared(&[B], None).project(B.0).0.id);
    moved(root.family.record_store(), &Key::Spend(id));
    let before = root.rows();
    assert_eq!((root.gain(&[B]).0, root.rows()), (no(REFUSED), before));
}

#[test]
fn a_gain_gives_a_project_the_compartment_and_the_authority_that_the_triage_root_s_row_holds() {
    let root = Root::new();
    let mut own = root.root();
    let other = ScopeId::mint(Timestamp::from_millis(2), 7).expect("an id");
    let elsewhere = CompartmentId::of(other);
    let further = DestinationId::new("another").expect("a destination");
    own.compartment = elsewhere;
    own.authority = own.authority.with_read(elsewhere).with_publish(further);
    let held = Transaction::new().put(Record::Scope(own.clone()), Expect::Version(1));
    root.family
        .record_store()
        .commit(held)
        .expect("the root's row");
    assert_eq!(root.gain(&[A]).0, Ok(()));
    let (scope, cursor) = root.project(A.0);
    assert_eq!(
        (scope.compartment, cursor.compartment),
        (elsewhere, elsewhere)
    );
    assert_eq!(scope.authority, own.authority);
}

#[test]
fn a_stepper_takes_triage_and_then_each_project_in_by_label_in_a_default_build() {
    use crate::serve::run::Stepper;
    use tod_core::ports::intake::Arrival;
    use tod_core::records::EventKind;
    let root = Root::new();
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let rig = Arc::new(Rig {
        family: Arc::clone(&root.family),
        fault: (Method::Commit, 1, Grant::Proceed),
        calls: AtomicUsize::new(0),
        act: Mutex::default(),
        commits: Mutex::default(),
    });
    let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
    let own = projects(&[A, B]).iter().map(Project::source).collect();
    let runner = Arc::new(crate::serve::peer::runner());
    let stepper = Stepper::for_projects(ports, runner, None, own);
    let mut stepper = stepper.expect("a stepper");
    let labels = ["triage", &label(B.0), &label(A.0)];
    let order = labels.map(|name| SourceId::new(name).expect("a source"));
    for source in order.iter().rev() {
        let key = DeliveryKey::new("one").expect("a key");
        let kind = EventKind::new("feed.dst").expect("a kind");
        let arrival = Arrival::new(key, kind, Vec::new(), b"one".to_vec());
        root.family.intake().push(source, arrival);
    }
    for _ in 0..32 {
        stepper.step();
    }
    let commits = rig.commits.lock().expect("the commits");
    let mut taken = Vec::new();
    for commit in commits.iter() {
        let Keys::Puts(keys) = &commit.keys else {
            panic!("a commit's puts");
        };
        for key in keys {
            if let Key::SourceCursor(source) = key
                && !taken.contains(source)
            {
                taken.push(source.clone());
            }
        }
    }
    assert_eq!(taken, order, "the label of {} stands first", B.0);
    let events = root.family.record_store().scan(RecordKind::Event);
    let events = events.expect("a scan");
    let bound =
        |row: &Versioned| matches!(row.record(), Record::Event(event) if event.task.is_some());
    assert_eq!((events.len(), events.iter().all(bound)), (3, true));
}

fn plant_intake(root: &Root) {
    plant_apart(root, "intake", 8);
}

fn plant_apart(root: &Root, source: &str, draw: u128) -> Scope {
    let at = Timestamp::from_millis(1);
    let id = ScopeId::mint(at, draw).expect("an id");
    let budget = Budget::capped_at(cost(CAP));
    let scope = Scope::new(id, Authority::empty(), budget, CompartmentId::of(id), at);
    plant_source(root, source, scope.clone());
    scope
}

fn plant_source(root: &Root, source: &str, scope: Scope) {
    let source = SourceId::new(source).expect("a source");
    let at = Timestamp::from_millis(1);
    let cursor = SourceCursor::new(source, 60_000, scope.id, scope.compartment, at);
    let pair = Transaction::new()
        .put(Record::Scope(scope), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    root.family.record_store().commit(pair).expect("the pair");
}

fn replace_scope(root: &Root, scope: Scope) {
    let row = root.row(&Key::Scope(scope.id)).expect("the scope");
    let put = Transaction::new().put(Record::Scope(scope), Expect::Version(row.version()));
    root.family.record_store().commit(put).expect("a commit");
}

fn counting(root: &Root, fault: Fault) -> Arc<Rig> {
    Arc::new(Rig {
        family: Arc::clone(&root.family),
        fault,
        calls: AtomicUsize::new(0),
        act: Mutex::default(),
        commits: Mutex::default(),
    })
}

const CUT: &str = "the store holds more source cursors than a start admits";

#[test]
fn a_gain_hands_back_each_stored_and_each_gained_project_in_the_order_of_the_names() {
    let (upper, last) = (("acme/Beta", 1), ("acme/beta", 30));
    let root = Root::new();
    assert_eq!(root.gain(&[last]).0, Ok(()));
    let gain = |grant: Grant| {
        let rig = counting(&root, (Method::Commit, 1, grant));
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
        let (ids, list) = (
            (&*ports.clock, &*ports.entropy),
            projects(&[A, last, upper]),
        );
        let whole = Some(cost(CAP));
        let roster = super::gain_roster_locked(&*ports.record_store, ids, &list, whole);
        let commits = rig.commits.lock().expect("the calls").len();
        (roster, commits)
    };
    let named = |name: &str| {
        let source = SourceId::new(&label(name)).expect("a source");
        (name.to_owned(), source)
    };
    let whole = Ok(vec![named(upper.0), named(A.0), named(last.0)]);
    assert_eq!(gain(Grant::FailBefore), (Err(UNKNOWN.to_owned()), 1));
    assert_eq!(gain(Grant::Proceed), (whole.clone(), 1));
    assert_eq!(gain(Grant::Proceed), (whole, 0), "nothing is lacking");
}

#[test]
fn one_name_or_one_scope_of_two_stored_projects_ends_the_launch_s_table_and_the_listing() {
    let root = Root::new();
    plant_intake(&root);
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let records = root.family.record_store();
    let (own, other) = (root.project(A.0).0, root.project(B.0).0);
    let home = CompartmentId::of(root.id);
    let listed = || super::project_sources(records).map(|listed| listed.len());
    assert_eq!(
        (listed(), scopes(records, home).map(|table| table.len())),
        (Some(2), Ok(2))
    );
    let mut same = other.clone();
    same.aliases = own.aliases.clone();
    replace_scope(&root, same);
    let error = scopes(records, home).expect_err("the alias differs from the cursor's label");
    assert!(error.detail().contains(&other.id.to_string()), "{error}");
    assert_eq!((listed(), super::roster(records)), (None, Err(UNSOUND)));
    replace_scope(&root, other);
    assert_eq!(listed(), Some(2));

    let root = Root::new();
    assert_eq!(root.gain(&[A]).0, Ok(()));
    let (own, at) = (root.project(A.0).0, Timestamp::from_millis(1));
    let source = SourceId::new(&label(B.0)).expect("a source");
    let cursor = SourceCursor::new(source, 60_000, own.id, own.compartment, at);
    let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
    let records = root.family.record_store();
    records.commit(put).expect("a second cursor of one scope");
    assert_eq!(super::roster(records), Err(UNSOUND));
    let mut renamed = own.clone();
    renamed.aliases = AliasSet::new([Alias::new(B.0).expect("an alias")]).expect("one");
    assert!(label(B.0) < label(A.0));
    replace_scope(&root, renamed);
    let duplicate = own.id;
    let rig = counting(&root, (Method::Get, 2, Grant::Proceed));
    *rig.act.lock().expect("the act") = Some(Box::new(move |records: &InMemoryRecordStore| {
        let row = records.get(&Key::Scope(own.id)).expect("a read");
        let version = Expect::Version(row.expect("the scope").version());
        let put = Transaction::new().put(Record::Scope(own), version);
        records
            .commit(put)
            .expect("another name between the two reads");
    }));
    let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig);
    let error = scopes(&*ports.record_store, CompartmentId::of(root.id))
        .expect_err("one scope of two names");
    let twice = format!("a stored project's scope id or name stands twice, at scope {duplicate}");
    assert_eq!(error.detail(), twice);
}

#[test]
fn the_launch_s_table_holds_each_project_and_a_failed_read_is_an_error_and_no_absent_project() {
    let root = Root::new();
    plant_intake(&root);
    let read = |fault: Fault| {
        let rig = counting(&root, fault);
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
        let scopes = scopes(&*ports.record_store, CompartmentId::of(root.id));
        (scopes, rig.calls.load(Ordering::SeqCst))
    };
    let gets = (Method::Get, usize::MAX, Grant::Proceed);
    assert_eq!(
        read(gets),
        (Ok(Vec::new()), 0),
        "no project and no row read"
    );
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let own = |name: &str| (root.project(name).0.id, name.to_owned());
    assert!(
        label(B.0) < label(A.0),
        "the page stands in the labels' order"
    );
    assert_eq!(read(gets), (Ok(vec![own(B.0), own(A.0)]), 2));
    for (method, at) in [(Method::RecordsWith, 1), (Method::Get, 1), (Method::Get, 2)] {
        let (scopes, _) = read((method, at, Grant::FailBefore));
        let error = scopes.expect_err("a failed read");
        assert!(
            !error.detail().contains("scope"),
            "{method:?} {at}: {error}"
        );
    }
    let (mut scope, _) = root.project(A.0);
    let aliases = [A.0, B.0].map(|name| Alias::new(name).expect("an alias"));
    scope.aliases = AliasSet::new(aliases).expect("two aliases");
    let id = scope.id.to_string();
    replace_scope(&root, scope);
    let error = read(gets).0.expect_err("a project with two names");
    assert!(error.detail().contains(&id), "{error}");
}

#[test]
fn the_launch_s_table_ends_at_a_project_whose_parent_is_not_the_triage_root() {
    let root = Root::new();
    let apart = plant_apart(&root, "intake", 8);
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let foreign = |draw: u128| plant_apart(&root, &format!("held-{draw}"), draw);
    let read = || scopes(root.family.record_store(), CompartmentId::of(root.id));
    let (kept, other) = (root.project(A.0).0, root.project(B.0).0.id);
    let whole = Ok(vec![(other, B.0.to_owned()), (kept.id, A.0.to_owned())]);
    assert_eq!(read(), whole);
    for parent in [None, Some(apart.id), Some(other)] {
        for aliases in [kept.aliases.clone(), AliasSet::empty()] {
            let mut moved = kept.clone();
            (moved.parent, moved.aliases) = (parent, aliases);
            replace_scope(&root, moved.clone());
            let error = read().expect_err("a project under no triage root");
            assert!(
                error.detail().contains(&kept.id.to_string()),
                "{moved:?}: {error}"
            );
        }
    }
    replace_scope(&root, kept);
    assert_eq!(read(), whole);
    let held = foreign(20);
    let error = read().expect_err("a root scope under a foreign label");
    assert!(error.detail().contains(&held.id.to_string()), "{error}");
    let mut below = held.clone();
    below.parent = Some(other);
    replace_scope(&root, below);
    let error = read().expect_err("a foreign label over a scope below a project");
    assert!(error.detail().contains(&held.id.to_string()), "{error}");
    for draw in 21..30 {
        foreign(draw);
    }
    let cut = read().expect_err("a page that ends ahead of a project");
    assert_eq!(cut.detail(), CUT);
    let sound = Root::new();
    assert_eq!(sound.gain(&[A, B]).0, Ok(()));
    let own = |name: &str| (sound.project(name).0.id, name.to_owned());
    let table = scopes(sound.family.record_store(), CompartmentId::of(sound.id));
    assert_eq!(table, Ok(vec![own(B.0), own(A.0)]));
}

#[test]
fn the_start_s_list_holds_each_project_by_name_and_a_root_that_a_start_refuses_gives_none() {
    let root = Root::new();
    plant_intake(&root);
    let list = || super::roster(root.family.record_store());
    assert_eq!(list(), Ok(Vec::new()));
    let upper = ("acme/Beta", 1);
    assert_eq!(root.gain(&[A, upper]).0, Ok(()));
    let named = |name: &str| (name.to_owned(), root.project(name).1.source);
    let whole = Ok(vec![named(upper.0), named(A.0)]);
    assert_eq!(list(), whole, "the order of the names' bytes");
    let kept = root.project(A.0).0;
    let mut twice = kept.clone();
    let aliases = [A.0, B.0].map(|name| Alias::new(name).expect("an alias"));
    twice.aliases = AliasSet::new(aliases).expect("two aliases");
    let mut orphan = kept.clone();
    orphan.parent = None;
    let mut other = kept.clone();
    other.authority = Authority::empty();
    for (scope, found) in [(twice, UNSOUND), (orphan, UNREAD), (other, UNSOUND)] {
        replace_scope(&root, scope);
        assert_eq!(list(), Err(found));
    }
    replace_scope(&root, kept.clone());
    assert_eq!(list(), whole);
    for at in 2..9 {
        let name = format!("acme/p{at}");
        let mut scope = kept.clone();
        scope.id = ScopeId::mint(Timestamp::from_millis(1), 100 + at).expect("an id");
        scope.scope = scope.id;
        scope.name = tod_core::records::ScopeName::new(&label(&name)).expect("a name");
        scope.aliases = AliasSet::new([Alias::new(&name).expect("an alias")]).expect("one");
        plant_source(&root, &label(&name), scope);
    }
    let crowded = "the store holds more than 8 projects, the most that TOD_PROJECTS names";
    assert_eq!(list(), Err(crowded), "nine projects");
}

#[test]
fn a_post_reads_the_rows_of_each_listed_project_and_no_page_of_an_index() {
    use crate::serve::health::{HealthFile, Status};
    use crate::serve::layout::Layout;
    use crate::serve::run::{Board, GateCounts, Stepper};
    use tod_intake_spool::{FILE_NAME, IntakeSpool, LOCK_FILE};
    let at = Timestamp::from_millis(1);
    let binary = std::env::current_exe().expect("the test binary");
    let place = binary.parent().expect("its directory");
    let case = crate::stores::Scratch::new(place, "projects-post").expect("a directory");
    let dir = case.path().join("spool");
    let spool = Arc::new(IntakeSpool::create(&dir, at).expect("a spool"));
    let line = "--mode shadow --port 0 --destination private --region r1".split(' ');
    let args = crate::serve::args::parse(line.map(Into::into)).expect("a line");
    let layout = Layout::new(case.path()).expect("a layout");
    let clock = Arc::new(InMemoryClock::new(at));
    let mut health = HealthFile::new(&layout, args.region().clone(), clock, Arc::new(|_| {}));
    health.write(Status::Starting).expect("the first line");
    health.write(Status::Healthy).expect("the settled line");
    let reads = |count: usize, method: Method| {
        let root = Root::new();
        plant_intake(&root);
        let named: Vec<String> = (0..count).map(|at| format!("acme/p{at}")).collect();
        let entries: Vec<_> = named.iter().map(|name| (name.as_str(), 1)).collect();
        assert_eq!(root.gain(&entries).0, Ok(()));
        let rig = counting(&root, (method, usize::MAX, Grant::Proceed));
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
        let runner = Arc::new(crate::serve::peer::runner());
        let own = projects(&entries).iter().map(Project::source).collect();
        let mut stepper = Stepper::for_projects(ports, runner, None, own).expect("a stepper");
        assert_eq!(stepper.list_projects(), Ok(()));
        let refused = Box::new(GateCounts::default);
        let board = Board::new(&stepper, &health, Arc::clone(&spool), refused);
        let ahead = rig.calls.load(Ordering::SeqCst);
        board.post(&stepper, &health);
        let shown = String::from_utf8(board.shown.bytes().to_vec()).expect("a text");
        assert_eq!(shown.matches(r#"{"name":"#).count(), count, "{shown}");
        rig.calls.load(Ordering::SeqCst) - ahead
    };
    let [one, two, eight] = [0, 2, 8].map(|count| {
        assert_eq!(reads(count, Method::RecordsWith), 0, "{count} projects");
        reads(count, Method::Get)
    });
    let both_and_the_root = 2 * one + 2;
    assert_eq!(
        [two, eight],
        [2, 8].map(|count| both_and_the_root + count * one),
        "a root with no project gets the {one} rows of `intake` alone"
    );
    let root = Root::new();
    plant_intake(&root);
    assert_eq!(root.gain(&[A]).0, Ok(()));
    let [held, own] = ["intake", &label(A.0)].map(|name| SourceId::new(name).expect("a source"));
    let refused = Some(tod_core::port_error::PortErrorKind::Refused);
    // The figures of a source read the clock three times. In the post call 10 opens those of `triage`, call 16 the project's.
    for (at, grant, from, to, age, line) in [
        (16, Grant::Proceed, &own, &held, "0", "age_ms=-"),
        (16, Grant::Proceed, &held, &own, "0", "age_ms=0"),
        (10, Grant::Proceed, &held, &own, "0", "age_ms=0"),
        (16, Grant::FailBefore, &own, &held, "null", "age_ms=-"),
    ] {
        let rig = counting(&root, (Method::Now, at, grant));
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
        let runner = Arc::new(crate::serve::peer::runner());
        let stepper = Stepper::for_projects(ports, runner, None, vec![own.clone()]);
        let mut stepper = stepper.expect("a stepper");
        assert_eq!(stepper.list_projects(), Ok(()));
        let counts = Box::new(GateCounts::default);
        let board = Board::new(&stepper, &health, Arc::clone(&spool), counts);
        let (shown, clear, failed) = (board.shown.clone(), from.clone(), to.clone());
        shown.fail(from, refused);
        *rig.act.lock().expect("the act") = Some(Box::new(move |_| {
            shown.fail(&failed, refused);
            shown.fail(&clear, None);
        }));
        let posted = |source: &SourceId, age: &str| {
            board.post(&stepper, &health);
            let shown = String::from_utf8(board.shown.bytes().to_vec()).expect("a text");
            let failed = format!(r#"kind":"refused","append_failure_age_ms":{age},"#);
            let (ahead, _) = shown.split_once(&failed).expect("a failed row");
            let (_, row) = ahead.rsplit_once(r#""source":""#).expect("its source");
            let clear = shown.matches(r#"append_failure_kind":null"#).count();
            let word = r#"{"v":1,"status":"degraded","reason":"source_refuses_posts","#;
            let own = shown.starts_with(word) && row.starts_with(source.as_str());
            assert!(own && clear == 2, "{source:?} alone: {shown}");
        };
        posted(from, age);
        assert!(rig.act.lock().expect("the act").is_none(), "it ran");
        let told = crate::serve::status::read_of(&spool, to, board.shown.failure(to));
        let told = crate::render::spool(&told, None, Timestamp::from_millis(0));
        assert!(told.ends_with(line), "the operator's line, {at}: {told}");
        posted(to, "0");
    }
    drop(Arc::into_inner(spool).expect("no board holds the spool"));
    let files = crate::stores::engine_files(&dir, FILE_NAME);
    let files = Vec::from_iter(files.chain([dir.join(LOCK_FILE), layout.health().into()]));
    let dirs = ["spool", "var/tod", "var", ""].map(|name| case.path().join(name));
    case.remove(&files, &dirs)
        .expect("the case's files are removed");
}

#[test]
fn the_launch_s_table_holds_all_of_eight_projects_and_ends_at_a_ninth() {
    for served in [true, false] {
        let root = Root::new();
        if served {
            plant_intake(&root);
        }
        let named: Vec<String> = (0..8).map(|at| format!("acme/p{at}")).collect();
        let eight: Vec<_> = named.iter().map(|name| (name.as_str(), 1)).collect();
        assert_eq!(root.gain(&eight).0, Ok(()));
        let home = CompartmentId::of(root.id);
        let table = scopes(root.family.record_store(), home).expect("a table");
        let mut names: Vec<_> = table.into_iter().map(|(_, name)| name).collect();
        names.sort_unstable();
        assert_eq!(names, named);
        for ninth in 8..12 {
            let (name, at) = (format!("acme/p{ninth}"), Timestamp::from_millis(1));
            let mut scope = root.project(&named[0]).0;
            scope.id = ScopeId::mint(at, 100 + ninth).expect("an id");
            scope.scope = scope.id;
            scope.aliases = AliasSet::new([Alias::new(&name).expect("an alias")]).expect("one");
            plant_source(&root, &label(&name), scope);
            let table = scopes(root.family.record_store(), home);
            let error = table.expect_err("a table past eight projects");
            assert_eq!(error.detail(), CUT, "served {served}, {name}");
        }
    }
}

#[test]
fn a_read_that_fails_at_any_place_leaves_every_spend_line_as_stored_or_ends_the_listing() {
    use tod_intake_spool::{FILE_NAME, IntakeSpool, LOCK_FILE};
    let at = Timestamp::from_millis(1);
    let binary = std::env::current_exe().expect("the test binary");
    let place = binary.parent().expect("its directory");
    let case = crate::stores::Scratch::new(place, "projects-spends").expect("a directory");
    let dir = case.path().join("spool");
    let spool = IntakeSpool::create(&dir, at).expect("a spool");
    for (stored, gets) in [(&[][..], 1), (&[A, B][..], 3)] {
        let root = Root::new();
        plant_intake(&root);
        assert_eq!(root.gain(stored).0, Ok(()));
        let own = |&(name, share): &(&str, u64)| {
            let id = root.project(name).0.id;
            (label(name), id, share, format!(" project={name}"))
        };
        let mut scopes: Vec<_> = stored.iter().map(own).collect();
        scopes.sort_unstable();
        let part = root.root().budget.cap().billionths();
        scopes.insert(0, ("triage".to_owned(), root.id, part, String::new()));
        for (_, id, ..) in &scopes {
            let mut row = Spend::new(*id, CompartmentId::of(root.id), at);
            row.settled = cost(7);
            let hold = CorrelationId::mint(at, 3).expect("an id");
            row.holds.push(Hold::new(hold, cost(2), at));
            let put = Transaction::new().put(Record::Spend(row), Expect::Absent);
            root.family.record_store().commit(put).expect("a row");
        }
        let lines = scopes.iter().map(|(source, id, cap, end)| {
            format!(
                "spend source={source} scope={id} settled_billionths=7 reserved_billionths=2 \
                 cap_billionths={cap}{end}"
            )
        });
        let want = Some(lines.collect::<Vec<_>>());
        let listed = |fault: Fault| {
            let rig = counting(&root, fault);
            let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
            let failure = |_: &SourceId| (None, None);
            let listed = crate::serve::status::projects(&*ports.record_store, &spool, failure);
            let spends = listed.map(|listing| listing.spend_lines);
            (spends, rig.calls.load(Ordering::SeqCst))
        };
        let once = [Method::RecordsWith, Method::Scan].map(|method| (method, 1));
        for (method, calls) in once.into_iter().chain([(Method::Get, gets)]) {
            let (whole, read) = listed((method, 0, Grant::Proceed));
            assert_eq!(read, calls, "{method:?} over {stored:?}");
            assert_eq!(whole, want);
            for at in 1..=calls {
                let (answer, _) = listed((method, at, Grant::FailBefore));
                assert!(answer.is_none() || answer == whole, "{method:?} {at}");
            }
        }
        if let [(first, _), (second, _)] = stored {
            let (first, mut second) = (root.project(first).0, root.project(second).0);
            assert_ne!(first.id, second.id);
            second.aliases = first.aliases;
            replace_scope(&root, second);
            let (answer, _) = listed((Method::Get, 0, Grant::Proceed));
            assert_eq!(answer, None, "two scopes under one name");
        }
    }
    drop(spool);
    let files = crate::stores::engine_files(&dir, FILE_NAME);
    let files: Vec<_> = files.chain([dir.join(LOCK_FILE)]).collect();
    let dirs = [dir, case.path().to_path_buf()];
    case.remove(&files, &dirs)
        .expect("the case's files are removed");
}

const SPEND_UNREAD: &str = "the rows of the triage root did not read";
const SPEND_UNKNOWN: &str = "the commit's outcome is unknown; tod status shows what stands";
const SPEND_REFUSED: &str = "the store refused the commit, and nothing was written";

type Said = (Result<String, String>, usize);

const fn carry(figure: u64) -> SpendAct {
    SpendAct::Carry(figure, None)
}
fn cap(figure: u64) -> SpendAct {
    SpendAct::Cap(NonZeroU64::new(figure).expect("a cap"))
}
fn named(figure: u64, name: &str) -> SpendAct {
    SpendAct::Carry(figure, Some(name.to_owned()))
}

impl Root {
    fn said(&self, word: &SpendAct, fault: Fault, act: Option<Act>) -> Said {
        let rig = counting(self, fault);
        *rig.act.lock().expect("the act") = act;
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&self.family), rig.clone());
        let answer = spend::write_locked(&*ports.record_store, &*ports.blob_store, word);
        (answer, rig.calls.load(Ordering::SeqCst))
    }
    fn says(&self, word: &SpendAct) -> Result<String, String> {
        self.said(word, (Method::Commit, 0, Grant::Proceed), None).0
    }
    fn puts(&self, word: &SpendAct) -> Said {
        self.said(word, (Method::BlobPut, 0, Grant::Proceed), None)
    }
    fn reads_none(&self, words: &[SpendAct], found: &str) {
        let before = self.rows();
        for word in words {
            let unread = (Err(SPEND_UNREAD.to_owned()), 0);
            assert_eq!(self.puts(word), unread, "{word:?}: {found}");
        }
        assert_eq!(self.rows(), before, "{found}");
    }
}

#[test]
fn a_row_that_moves_between_a_spend_word_s_read_and_its_commit_refuses_the_word() {
    for word in [carry(9), cap(150)] {
        for (moves, stands) in [
            ("scope", true),
            ("scope", false),
            ("spend", true),
            ("spend", false),
        ] {
            let (root, control) = (Root::new(), Root::new());
            let [scope, spend] = [Key::Scope(root.id), Key::Spend(root.id)];
            if stands {
                root.spend(5, 1);
                control.spend(5, 1);
            }
            let first = root.spent(5, 1);
            let act = move |records: &InMemoryRecordStore| match (moves, stands) {
                ("scope", _) => moved(records, &scope),
                (_, true) => moved(records, &spend),
                _ => {
                    let put = Transaction::new().put(first, Expect::Absent);
                    records.commit(put).expect("a first spend");
                }
            };
            let (alone, act) = (act.clone(), Box::new(act));
            alone(control.family.record_store());
            let fault = (Method::Commit, 1, Grant::Proceed);
            let (answer, _) = root.said(&word, fault, Some(act));
            let row = format!("{word:?}: the {moves}, a row stands: {stands}");
            assert_eq!(answer, Err(SPEND_REFUSED.to_owned()), "{row}");
            assert_eq!(root.rows(), control.rows(), "{row}");
            assert!(control.says(&word).is_ok(), "{row}: the control");
        }
    }
}

#[test]
fn a_spend_word_whose_read_fails_writes_nothing_or_ends_with_an_unknown_outcome() {
    let idle = [carry(0), cap(CAP)];
    let writing = [carry(9), named(9, A.0), cap(150)];
    let words = idle.map(|word| (word, false)).into_iter();
    for (word, writes) in words.chain(writing.map(|word| (word, true))) {
        let alone = !matches!(word, SpendAct::Carry(_, Some(_)));
        let roots = [&[A, B][..], &[]].into_iter().take(1 + usize::from(alone));
        let methods = [Method::Get, Method::RecordsWith, Method::Scan, Method::Now];
        for (stored, method) in roots.flat_map(|stored| methods.map(|method| (stored, method))) {
            let said = |fault| {
                let root = Root::new();
                assert_eq!(root.gain(stored).0, Ok(()));
                let before = root.rows();
                let (answer, calls) = root.said(&word, fault, None);
                (answer, root.rows() == before, calls)
            };
            let (answer, still, calls) = said((method, 0, Grant::Proceed));
            assert!(answer.is_ok() && calls > 0 && still != writes, "{word:?}");
            for at in 1..=calls {
                let behind = writes && method == Method::Get && at == calls;
                let text = if behind { SPEND_UNKNOWN } else { SPEND_UNREAD };
                let (answer, still, _) = said((method, at, Grant::FailBefore));
                let want = (Err(text.to_owned()), !behind);
                let row = format!("{word:?} over {stored:?}: {method:?} {at}");
                assert_eq!((answer, still), want, "{row}");
            }
        }
    }
}

#[test]
fn a_spend_word_whose_note_or_commit_fails_names_the_cause_and_leaves_both_records_or_none() {
    let refused = |text: &str| Err(text.to_owned());
    for (word, added) in [(carry(9), 2), (cap(150), 1)] {
        let root = Root::new();
        let (store, before) = (root.family.record_store(), root.rows());
        let answer = spend::write_locked(store, &Full, &word);
        assert_eq!(answer, refused("the text of the act's note was not stored"));
        let fails = (Method::Commit, 1, Grant::FailBefore);
        assert_eq!(root.said(&word, fails, None).0, refused(SPEND_UNKNOWN));
        assert_eq!(root.rows(), before, "{word:?}");
        let applies = (Method::Commit, 1, Grant::ApplyAndFail);
        assert_eq!(root.said(&word, applies, None).0, refused(SPEND_UNKNOWN));
        assert_eq!(root.rows().len(), before.len() + added, "{word:?}");
    }
}

#[test]
fn the_second_of_two_acts_of_one_text_at_one_time_of_the_store_is_refused_whole() {
    let again = |root: &Root, word: SpendAct| {
        let before = root.rows();
        assert_eq!(root.says(&word), Err(SPEND_REFUSED.to_owned()), "{word:?}");
        assert_eq!(root.rows(), before, "{word:?}");
        root.family.record_store().advance(1);
        assert!(root.says(&word).is_ok(), "{word:?} one millisecond later");
    };
    let root = Root::new();
    assert_eq!(root.gain(&[A]).0, Ok(()));
    for word in [cap(150), cap(CAP)] {
        assert!(root.says(&word).is_ok(), "{word:?}");
    }
    again(&root, cap(150));
    assert!(root.says(&named(9, A.0)).is_ok(), "the project's carry");
    again(&root, carry(9));
}

#[test]
fn an_act_past_the_last_time_of_an_id_is_refused() {
    let root = Root::new();
    let last = (1 << 48) - 1;
    root.family.record_store().set(Timestamp::from_millis(last));
    assert!(root.says(&carry(9)).is_ok(), "the last time of an id");
    root.family.record_store().advance(1);
    let before = root.rows();
    let late = "the store's time is past the range of an id";
    assert_eq!(root.says(&cap(150)), Err(late.to_owned()));
    assert_eq!(root.rows(), before);
}

#[test]
fn a_refused_figure_and_an_equal_one_put_no_text_and_a_written_one_puts_its_own() {
    let root = Root::new();
    root.spend(5, 1);
    let carried = "the carry 4 is below the stored spend 5; a carry only raises";
    let capped =
        "the cap 5 is below the stored spend with its reserved sum, 6 (settled 5, reserved 1)";
    for (word, text) in [(carry(4), carried), (cap(5), capped)] {
        assert_eq!(root.puts(&word), (Err(text.to_owned()), 0));
    }
    let ends = |cap, said| format!(" cap_billionths={cap} was_billionths=100 written={said}");
    for (word, end, count) in [
        (carry(5), " was_billionths=5 written=no", 0),
        (cap(CAP), &ends(CAP, "no"), 0),
        (carry(9), " was_billionths=5 written=yes", 1),
        (cap(150), &ends(150, "yes"), 1),
    ] {
        let (answer, puts) = root.puts(&word);
        assert!(answer.is_ok_and(|line| line.ends_with(end)), "{word:?}");
        assert_eq!(puts, count, "{word:?}");
    }
}

#[test]
fn a_spend_row_in_another_compartment_than_its_scope_s_ends_each_spend_word_ahead_of_its_text() {
    let root = Root::new();
    assert_eq!(root.gain(&[A]).0, Ok(()));
    let (at, own) = (Timestamp::from_millis(1), root.project(A.0).0.id);
    let of_root = vec![carry(5), carry(9), cap(CAP), cap(150)];
    let of_own = vec![named(5, A.0), named(8, A.0)];
    for (id, words) in [(root.id, of_root), (own, of_own)] {
        let stands = |compartment, at_version| {
            let mut row = Spend::new(id, compartment, at);
            row.settled = cost(5);
            let put = Transaction::new().put(Record::Spend(row), at_version);
            root.family.record_store().commit(put).expect("a row");
        };
        stands(CompartmentId::of(own), Expect::Absent);
        root.reads_none(&words, "another compartment");
        let found = super::divided(root.family.record_store(), Some(cost(root.whole())));
        assert_eq!(found, no(UNREAD), "a start's check");
        let found = root.gain(&[A, B]).0;
        assert_eq!(found, no(UNREAD), "a gain reads each scope's row");
        stands(CompartmentId::of(root.id), Expect::Version(1));
        for word in words {
            assert!(root.says(&word).is_ok(), "{word:?}: the scope's own");
        }
    }
}

#[test]
fn an_unsound_or_a_ninth_project_ends_each_spend_word_ahead_of_its_text() {
    let root = Root::new();
    let names: Vec<String> = (0..9).map(|at| format!("acme/p{at}")).collect();
    let eight: Vec<_> = names[..8].iter().map(|name| (name.as_str(), 1)).collect();
    assert_eq!(root.gain(&eight).0, Ok(()));
    let words = |figure| {
        [
            carry(figure),
            named(figure + 1, &names[0]),
            cap(CAP + figure),
        ]
    };
    for word in words(5) {
        assert!(root.says(&word).is_ok(), "{word:?} over eight");
    }
    let kept = root.project(&names[1]).0;
    let mut unsound = kept.clone();
    unsound.authority = Authority::empty();
    replace_scope(&root, unsound);
    root.reads_none(&words(7), "an unsound project");
    replace_scope(&root, kept.clone());
    let mut ninth = kept;
    ninth.id = ScopeId::mint(Timestamp::from_millis(1), 109).expect("an id");
    ninth.scope = ninth.id;
    ninth.name = tod_core::records::ScopeName::new(&label(&names[8])).expect("a name");
    ninth.aliases = AliasSet::new([Alias::new(&names[8]).expect("an alias")]).expect("one");
    plant_source(&root, &label(&names[8]), ninth);
    root.reads_none(&words(7), "a ninth project");
}

#[test]
fn two_stored_projects_of_one_name_end_each_spend_word_ahead_of_its_text() {
    let root = Root::new();
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let answer = root.says(&named(9, A.0)).expect("the control");
    assert!(answer.contains(" settled_billionths=9 "), "{answer}");
    assert!(root.says(&named(41, B.0)).is_ok(), "above the share");
    assert!(root.says(&cap(CAP + 1)).is_ok(), "room for a raise");
    let (first, mut second) = (root.project(A.0).0, root.project(B.0).0);
    second.aliases = unbound();
    replace_scope(&root, second.clone());
    let (name, before) = ("acme/other", root.rows());
    let raise = NonZeroU64::new(41).expect("a share that fits");
    for word in [named(42, name), SpendAct::Share(raise, name.to_owned())] {
        let unnamed = Err("the root holds no project of that name".to_owned());
        let answer = (root.puts(&word), root.rows());
        assert_eq!(answer, ((unnamed, 0), before.clone()), "{word:?}");
    }
    let found = super::divided(root.family.record_store(), Some(cost(CAP + 1)));
    assert_eq!(found, no(UNSOUND), "the line names no unbound alias");
    second.aliases = first.aliases;
    replace_scope(&root, second);
    root.reads_none(&[named(10, A.0), carry(9), cap(150)], "one name");
}

#[test]
fn a_project_at_the_id_of_the_store_s_own_scope_ends_each_word_and_a_start() {
    let root = shared(&[B], None);
    let at = Timestamp::from_millis(1);
    let (_, own) = super::pair(&root.root(), &projects(&[A])[0], ScopeId::STORE, at);
    plant_source(&root, &label(A.0), own);
    root.reads_none(&[share(9), cap(150)], "the store's own scope");
    let found = super::divided(root.family.record_store(), Some(cost(CAP + A.1)));
    assert_eq!(found, no(UNSOUND));
}

#[test]
fn a_carry_takes_the_project_whose_name_is_equal_in_each_byte() {
    let root = Root::new();
    let own = [("acme/Alpha", 7), ("acme/alpha", 9)];
    assert_eq!(root.gain(&own.map(|(name, _)| (name, 30))).0, Ok(()));
    for (name, figure) in own {
        assert!(root.says(&named(figure, name)).is_ok(), "{name}");
    }
    for (name, figure) in own {
        let row = root.row(&Key::Spend(root.project(name).0.id));
        let Some(Record::Spend(row)) = row.map(Versioned::into_record) else {
            panic!("no spend of {name}");
        };
        assert_eq!(row.settled, cost(figure), "{name}");
    }
    let before = root.rows();
    let unnamed = "the root holds no project of that name";
    let answer = root.says(&named(20, "acme/ALPHA"));
    assert_eq!(answer, Err(unnamed.to_owned()));
    assert_eq!(root.rows(), before);
}

#[test]
fn a_cap_is_held_to_the_shares_of_all_eight_projects() {
    let root = Root::new();
    let names: Vec<String> = (0..8).map(|at| format!("acme/p{at}")).collect();
    let shares: Vec<_> = names.iter().map(String::as_str).zip(1..).collect();
    assert_eq!(root.gain(&shares).0, Ok(()));
    let below = "the cap 35 is below the stored projects' shares with the triage root's spend and its reserved sum, 36";
    assert_eq!(root.says(&cap(35)), Err(below.to_owned()));
    assert!(root.says(&cap(36)).is_ok(), "the sum itself");
}

#[test]
fn a_member_that_moves_ahead_of_any_read_of_a_spend_word_stands_behind_the_word() {
    fn moves(records: &InMemoryRecordStore, key: &Key) {
        let row = records.get(key).expect("a read").expect("a row");
        let at = Expect::Version(row.version());
        let mut record = row.into_record();
        match &mut record {
            Record::Spend(row) => row.settled = cost(70),
            Record::Scope(scope) => {
                scope.goal_version = scope.goal_version.successor().expect("a version");
            }
            other => panic!("{other:?}"),
        }
        let put = Transaction::new().put(record, at);
        records.commit(put).expect("the row moves");
    }
    for word in [carry(9), cap(150)] {
        let said = |at| {
            let root = Root::new();
            root.spend(5, 1);
            let goal = root.root().goal_version.successor();
            let of_cap = matches!(word, SpendAct::Cap(_));
            let keys = [Key::Spend(root.id), Key::Scope(root.id)];
            let key = keys[usize::from(of_cap)].clone();
            let act = Box::new(move |records: &InMemoryRecordStore| moves(records, &key));
            let (_, calls) = root.said(&word, (Method::Get, at, Grant::Proceed), Some(act));
            let row = root.row(&keys[0]).map(Versioned::into_record);
            let Some(Record::Spend(row)) = row else {
                panic!("no spend");
            };
            let stands = if of_cap {
                Some(root.root().goal_version) == goal
            } else {
                row.settled == cost(70)
            };
            (stands, calls)
        };
        let (moved, calls) = said(0);
        assert!(!moved && calls > 0, "{word:?} with no move");
        for at in 1..=calls {
            assert!(said(at).0, "{word:?}: a move ahead of read {at}");
        }
    }
}

#[test]
fn each_of_eight_shares_is_raised_to_what_the_others_leave_at_the_version_first_read() {
    let names = ["a/A", "a/a", "a/b", "a/c", "a/d", "a/e", "a/f", "a/g"];
    let most = u64::MAX - 7;
    for name in names {
        let root = Root::new();
        assert_eq!(root.gain(&names.map(|name| (name, 1))).0, Ok(()));
        let raised = |figure, name: &str, (method, at), act| {
            let figure = NonZeroU64::new(figure).expect("a share");
            let fault = (method, at, Grant::Proceed);
            root.said(&SpendAct::Share(figure, name.to_owned()), fault, act)
        };
        let (unnamed, _) = raised(most, "A/a", (Method::Get, 0), None);
        let text = "the root holds no project of that name";
        assert_eq!(unnamed, Err(text.to_owned()), "past the root's cap");
        assert!(root.says(&cap(u64::MAX)).is_ok(), "the root's cap");
        for (other, spent) in names.into_iter().zip(50..).filter(|own| own.0 != name) {
            assert!(root.says(&named(spent, other)).is_ok(), "{other} spent");
        }
        let (past, reads) = raised(most + 1, name, (Method::Get, 0), None);
        assert!(past.is_err(), "{name}: past the sum");
        let key = Key::Scope(root.project(name).0.id);
        let act: Act = Box::new(move |records| moved(records, &key));
        let (answer, _) = raised(most, name, (Method::Get, reads), Some(act));
        assert_eq!(answer, Err(SPEND_REFUSED.to_owned()), "{name} moves");
        let (answer, commits) = raised(most, name, (Method::Commit, 0), None);
        assert_eq!((answer.is_ok(), commits), (true, 1), "{name}: at the sum");
        assert_eq!(root.project(name).0.budget.cap(), cost(most), "{name}");
    }
}

fn share(figure: u64) -> SpendAct {
    let figure = NonZeroU64::new(figure).expect("a share");
    SpendAct::Share(figure, A.0.to_owned())
}

fn shared(stored: &[(&str, u64)], spent: Option<(u64, u64)>) -> Root {
    let root = Root::new();
    assert_eq!(root.gain(stored).0, Ok(()));
    assert!(root.says(&named(9, B.0)).is_ok(), "the other's spend");
    if let Some((settled, held)) = spent {
        root.spend(settled, held);
    }
    root
}

#[test]
fn a_share_is_raised_exactly_where_a_gain_of_the_same_share_is_taken() {
    for spent in [None, Some((5, 1)), Some((60, 0)), Some((u64::MAX, 1))] {
        for figure in (2..=CAP).chain([u64::MAX - B.1]) {
            let gained = shared(&[B], spent).gain(&[(A.0, figure), B]).0;
            let want = gained.map_err(|text| {
                let text = text.replace("the shares of TOD_PROJECTS", "this raise");
                text.replace("cap, 60", "cap, 59")
            });
            let (raised, puts) = shared(&[(A.0, 1), B], spent).puts(&share(figure));
            assert_eq!(puts, usize::from(raised.is_ok()), "{spent:?}: {figure}");
            assert_eq!(raised.map(drop), want, "{spent:?}: {figure}");
        }
    }
}

#[test]
fn a_share_word_ends_at_each_failed_read_and_at_each_row_that_moves_ahead_of_its_commit() {
    let made = || shared(&[(A.0, 30), B], Some((5, 1)));
    let said = |method, at, grant| {
        let (root, before) = (made(), made().rows());
        let (answer, calls) = root.said(&share(54), (method, at, grant), None);
        assert_eq!(root.whole(), CAP, "both rows of the share or none");
        (answer, root.rows() == before, calls)
    };
    for method in [Method::Get, Method::RecordsWith, Method::Scan, Method::Now] {
        let (answer, still, calls) = said(method, 0, Grant::Proceed);
        assert!(answer.is_ok() && !still && calls > 0, "{method:?}");
        for at in 1..=calls {
            let behind = method == Method::Get && at == calls;
            let text = if behind { SPEND_UNKNOWN } else { SPEND_UNREAD };
            let (answer, still, _) = said(method, at, Grant::FailBefore);
            let want = (Err(text.to_owned()), !behind);
            assert_eq!((answer, still), want, "{method:?} {at}");
        }
    }
    for (grant, stays) in [(Grant::FailBefore, true), (Grant::ApplyAndFail, false)] {
        let (answer, still, _) = said(Method::Commit, 1, grant);
        assert_eq!((answer, still), (Err(SPEND_UNKNOWN.to_owned()), stays));
    }
    type Moves = fn(&InMemoryRecordStore, ScopeId);
    let moves: [(bool, Moves); 4] = [
        (false, |r, _| moved(r, &Key::Spend(Root::new().id))),
        (false, |records, id| moved(records, &Key::Scope(id))),
        (true, |records, id| moved(records, &Key::Spend(id))),
        (false, |records, id| {
            let row = Spend::new(id, CompartmentId::of(id), Timestamp::from_millis(1));
            let first = Transaction::new().put(Record::Spend(row), Expect::Absent);
            records.commit(first).expect("a first spend");
        }),
    ];
    for (stands, moves) in moves {
        let root = made();
        if stands {
            assert!(root.says(&named(3, A.0)).is_ok(), "the project's spend");
        }
        let id = root.project(A.0).0.id;
        let act: Act = Box::new(move |records| moves(records, id));
        let fault = (Method::Commit, 1, Grant::Proceed);
        let answer = root.said(&share(54), fault, Some(act)).0;
        assert_eq!(answer, Err(SPEND_REFUSED.to_owned()), "{stands}");
        assert_eq!(root.project(A.0).0.budget.cap(), cost(30), "{stands}");
    }
    let (root, at) = (made(), Timestamp::from_millis(1));
    let row = Spend::new(root.id, CompartmentId::of(root.project(A.0).0.id), at);
    let put = Transaction::new().put(Record::Spend(row), Expect::Version(1));
    root.family.record_store().commit(put).expect("a row");
    root.reads_none(&[share(54)], "the root's row in another compartment");
    for figure in [30, 29] {
        let answer = root.says(&share(figure));
        assert!(answer.is_ok(), "{figure} reads no such row: {answer:?}");
    }
}

#[test]
fn a_task_bound_ahead_of_the_gain_and_the_projects_spend_the_whole_together_and_no_more() {
    let (root, at) = (Root::new(), Timestamp::from_millis(1));
    assert!(root.says(&cap(10)).is_ok(), "the whole");
    let worker = WorkerId::mint(at, 1).expect("an id");
    let kernel = Kernel::new(root.family.worker().ports(), worker);
    let bound = |scope: ScopeId, draw| {
        let id = TaskId::mint(at, draw).expect("an id");
        let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(root.id), at);
        let put = Transaction::new().put(Record::Task(task), Expect::Absent);
        root.family.record_store().commit(put).expect("a task");
        (scope, kernel.claim(id).expect("a lease"))
    };
    let used = || {
        let used = root.rows().into_iter().map(|row| match row.record() {
            Record::Spend(row) => row.sum().expect("a sum").billionths(),
            _ => 0,
        });
        used.sum::<u64>()
    };
    let mut ids = (1..).map(|draw| CorrelationId::mint(at, draw).expect("an id"));
    let (own, across) = (bound(root.id, 1), ids.next().expect("an id"));
    assert_eq!(kernel.reserve_spend(&own.1, across, cost(1)), Ok(()));
    let held = root.row(&Key::Spend(root.id));
    assert_eq!(root.gain(&[(A.0, 3), (B.0, 2)]).0, Ok(()));
    assert_eq!(root.row(&Key::Spend(root.id)), held, "the hold across");
    let [a, b] = [(A.0, 2), (B.0, 3)].map(|(name, draw)| bound(root.project(name).0.id, draw));
    let (scopes, mut through) = ([own, a, b], Vec::new());
    for ((scope, lease), id) in scopes.iter().flat_map(|own| vec![own; 10]).zip(ids) {
        let held = kernel.reserve_spend(lease, id, cost(1));
        assert!(used() <= 10, "{} of a whole of 10 behind {held:?}", used());
        assert_eq!(kernel.settle_spend(*scope, id, cost(1)), Ok(()));
        assert!(used() <= 10, "{} of a whole of 10, settled", used());
        match held {
            Ok(()) => through.push(*scope),
            Err(found) => assert_eq!(found, KernelError::Denied(DenialKind::Budget)),
        }
    }
    let count = |of: ScopeId| through.iter().filter(|own| **own == of).count();
    assert_eq!(scopes.map(|own| count(own.0)), [4, 3, 2], "got through");
    assert_eq!(kernel.settle_spend(root.id, across, cost(1)), Ok(()));
    assert_eq!(used(), 10, "each scope at its refusal");
}
