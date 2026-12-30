use std::ffi::OsStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::{Project, gain_locked as gain, judged, label};
use crate::cli::SpendAct;
use crate::serve::spend;
use crate::triage::projects::scopes;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::AliasSet;
use tod_core::records::{
    Alias, Authority, Budget, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryKey,
    DestinationId, GoalVersion, Hold, Key, Scope, ScopeId, SourceCursor, SourceId, Spend,
    Timestamp,
};
use tod_core::verbs::Lease;
use tod_sim::ports::{
    Call, Engine, Grant, Keys, Method, Outcome, Probe, Reading, SlotId, Verb, slot_ports,
};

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
fn over(spent: &str) -> Result<(), String> {
    Err(format!(
        "the shares of TOD_PROJECTS and the triage root's spend, {spent}, sum to more than its cap, 100"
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
        let answer = match ids {
            Some((clock, entropy)) => gain(&*ports.record_store, (clock, entropy), projects),
            None => gain(
                &*ports.record_store,
                (&*ports.clock, &*ports.entropy),
                projects,
            ),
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
        (cursors, keys.len()),
        "{keys:?}"
    );
    scopes
}

#[test]
fn a_gain_writes_the_two_rows_of_each_project_that_the_root_lacks_in_one_commit() {
    let root = Root::new();
    let before = root.rows();
    let (answer, commits) = root.gain(&[A, B]);
    assert_eq!((answer, commits.len()), (Ok(()), 1));
    assert_eq!(put_scopes(&commits[0]), 2);
    let guards = vec![
        (Key::Scope(root.id), Expect::Version(1)),
        (Key::Spend(root.id), Expect::Absent),
    ];
    assert_eq!(commits[0].checks, guards);
    let gained = root.rows();
    assert_eq!(gained.len(), before.len() + 4);
    assert!(before.iter().all(|row| gained.contains(row)), "{gained:?}");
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
        let (answer, commits) = root.gain(&[A, B]);
        let second = usize::from(added == 0);
        assert_eq!((answer, commits.len()), (Ok(()), second), "{grant:?}");
        let gained = root.rows();
        assert_eq!(gained.len(), before.len() + 4, "{grant:?}");
        assert_eq!(root.gain(&[A, B]), (Ok(()), Vec::new()), "{grant:?}");
        assert_eq!(root.rows(), gained, "{grant:?}");
    }
}

fn moved(records: &InMemoryRecordStore, key: &Key) {
    let row = records.get(key).expect("a read").expect("a row");
    let version = Expect::Version(row.version());
    let same = Transaction::new().put(row.into_record(), version);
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
        assert_eq!(gain(records, ids, &projects(&entries[1..])), Ok(()));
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
        let answer = gain(&*ports.record_store, ids, &projects(&entries));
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
        assert!(before.iter().all(|row| gained.contains(row)), "{moves}");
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
        answer
    };
    let (a, b) = (A.0, B.0);
    assert_eq!(gained(None, &[], &[(a, 60), (b, 40)]), Ok(()));
    assert_eq!(gained(None, &[], &[(a, 60), (b, 41)]), over("0"));
    assert_eq!(gained(None, &[A], &[A, (b, 40)]), Ok(()));
    assert_eq!(
        gained(None, &[A], &[A, (b, 41)]),
        over("0"),
        "a stored share"
    );
    let spent = Some((10, 5));
    assert_eq!(gained(spent, &[], &[(a, 45), (b, 40)]), Ok(()));
    assert_eq!(gained(spent, &[], &[(a, 46), (b, 40)]), over("15"));
    assert_eq!(gained(Some((1, 0)), &[], &[(a, u64::MAX)]), over("1"));
    let past = over("out of range");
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
fn a_triage_scope_that_stops_being_a_root_at_any_read_takes_no_project() {
    let gained = |at: usize, act: Option<Act>, root: &Root| {
        root.counted(
            &projects(&[A]),
            (Method::Get, at, Grant::Proceed),
            act,
            None,
        )
    };
    let (_, _, calls) = gained(0, None, &Root::new());
    assert!(calls > 1, "{calls}");
    for at in 1..=calls {
        let root = Root::new();
        let mut scope = root.root();
        scope.parent = ScopeId::mint(Timestamp::from_millis(1), 7);
        let act = move |records: &InMemoryRecordStore| {
            let put = Transaction::new().put(Record::Scope(scope), Expect::Version(1));
            records.commit(put).expect("the row changes");
        };
        let (answer, _, _) = gained(at, Some(Box::new(act)), &root);
        assert!(answer.is_err(), "{at}");
        let scopes = root.family.record_store().scan(RecordKind::Scope);
        assert_eq!(scopes.expect("a scan").len(), 1, "{at}: no project");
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
    assert_eq!((put_scopes(&commits[0]), commits[0].checks.len()), (8, 2));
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

struct Draws(Mutex<Vec<u128>>);
impl Entropy for Draws {
    fn next_u128(&self) -> u128 {
        self.0.lock().expect("the draws").pop().expect("a draw")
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
        let roster = super::gain_roster_locked(&*ports.record_store, ids, &list);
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
    plant_intake(&root);
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let foreign = |draw: u128| plant_apart(&root, &format!("held-{draw}"), draw);
    let held = foreign(20);
    let read = || scopes(root.family.record_store(), CompartmentId::of(root.id));
    let (kept, other) = (root.project(A.0).0, root.project(B.0).0.id);
    let whole = Ok(vec![(other, B.0.to_owned()), (kept.id, A.0.to_owned())]);
    assert_eq!(
        read(),
        whole,
        "a root scope under a foreign label is passed over"
    );
    for parent in [None, Some(held.id), Some(other)] {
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
    let mut below = held.clone();
    below.parent = Some(other);
    replace_scope(&root, below);
    let error = read().expect_err("a foreign label over a scope below a project");
    assert!(error.detail().contains(&held.id.to_string()), "{error}");
    replace_scope(&root, held);
    assert_eq!(read(), whole);
    for draw in 21..30 {
        foreign(draw);
    }
    let cut = read().expect_err("a page that ends ahead of a project");
    assert_eq!(cut.detail(), CUT);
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
    use crate::serve::health::HealthFile;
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
    let layout = Layout::new(std::path::Path::new("/")).expect("a layout");
    let clock = Arc::new(InMemoryClock::new(at));
    let health = HealthFile::new(&layout, args.region().clone(), clock, Arc::new(|_| {}));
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
    drop(spool);
    let files = crate::stores::engine_files(&dir, FILE_NAME);
    let files: Vec<_> = files.chain([dir.join(LOCK_FILE)]).collect();
    let dirs = [dir, case.path().to_path_buf()];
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
    for (stored, gets) in [(&[][..], 3), (&[A, B][..], 7)] {
        let root = Root::new();
        plant_intake(&root);
        assert_eq!(root.gain(stored).0, Ok(()));
        let own = |&(name, share): &(&str, u64)| {
            let id = root.project(name).0.id;
            (label(name), id, share, format!(" project={name}"))
        };
        let mut scopes: Vec<_> = stored.iter().map(own).collect();
        scopes.sort_unstable();
        scopes.insert(0, ("triage".to_owned(), root.id, CAP, String::new()));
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
        for (method, calls) in [(Method::Get, gets), (Method::RecordsWith, 1)] {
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

impl Root {
    fn said(&self, word: &SpendAct, fault: Fault, act: Option<Act>) -> Said {
        let rig = counting(self, fault);
        *rig.act.lock().expect("the act") = act;
        let (ports, _) = slot_ports(SlotId(1), Arc::clone(&self.family), rig.clone());
        let answer = spend::write(&*ports.record_store, &*ports.blob_store, word);
        (answer, rig.calls.load(Ordering::SeqCst))
    }
    fn says(&self, word: &SpendAct) -> Result<String, String> {
        self.said(word, (Method::Commit, 0, Grant::Proceed), None).0
    }
}

#[test]
fn a_row_that_moves_between_a_spend_word_s_read_and_its_commit_refuses_the_word() {
    for word in [SpendAct::Carry(9, None), SpendAct::Cap(150)] {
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
    let named = SpendAct::Carry(9, Some(A.0.to_owned()));
    let idle = [SpendAct::Carry(0, None), SpendAct::Cap(CAP)];
    let writing = [SpendAct::Carry(9, None), named, SpendAct::Cap(150)];
    let words = idle.map(|word| (word, false)).into_iter();
    for (word, writes) in words.chain(writing.map(|word| (word, true))) {
        let alone = !matches!(word, SpendAct::Carry(_, Some(_)));
        let roots = [&[A, B][..], &[]].into_iter().take(1 + usize::from(alone));
        let methods = [Method::Get, Method::RecordsWith, Method::Now];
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

#[derive(Default)]
struct Full(AtomicUsize);

impl BlobStore for Full {
    fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(PortError::new(PortErrorKind::Unavailable, "a full disk"))
    }
    fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        panic!("the word reads no blob")
    }
}

#[test]
fn a_spend_word_whose_note_or_commit_fails_names_the_cause_and_leaves_both_records_or_none() {
    let refused = |text: &str| Err(text.to_owned());
    let words = [SpendAct::Carry(9, None), SpendAct::Cap(150)];
    for (word, back) in words.iter().zip([None, Some(SpendAct::Cap(CAP))]) {
        let root = Root::new();
        let (store, before) = (root.family.record_store(), root.rows());
        let answer = spend::write(store, &Full::default(), word);
        assert_eq!(answer, refused("the text of the act's note was not stored"));
        let fails = (Method::Commit, 1, Grant::FailBefore);
        assert_eq!(root.said(word, fails, None).0, refused(SPEND_UNKNOWN));
        assert_eq!(root.rows(), before, "{word:?}");
        let applies = (Method::Commit, 1, Grant::ApplyAndFail);
        assert_eq!(root.said(word, applies, None).0, refused(SPEND_UNKNOWN));
        let count = root.rows().len() - before.len();
        assert_eq!(count, if back.is_some() { 1 } else { 2 }, "{word:?}");
        let Some(back) = back else { continue };
        assert!(root.says(&back).is_ok());
        let before = root.rows();
        assert_eq!(
            root.says(word),
            refused(SPEND_REFUSED),
            "in one millisecond"
        );
        assert_eq!(root.rows(), before);
        store.advance(1);
        assert!(root.says(word).is_ok(), "one millisecond later");
    }
    let root = Root::new();
    let last = (1 << 48) - 1;
    root.family.record_store().set(Timestamp::from_millis(last));
    assert!(root.says(&words[0]).is_ok(), "the last time of an id");
    root.family.record_store().advance(1);
    let before = root.rows();
    let late = "the store's time is past the range of an id";
    assert_eq!(root.says(&words[1]), refused(late));
    assert_eq!(root.rows(), before);

    let (root, full) = (Root::new(), Full::default());
    root.spend(5, 1);
    let quiet = [4, 5].map(|figure| SpendAct::Carry(figure, None));
    for word in quiet.into_iter().chain([5, CAP].map(SpendAct::Cap)) {
        let answer = spend::write(root.family.record_store(), &full, &word);
        assert_ne!(answer, refused("the text of the act's note was not stored"));
    }
    assert_eq!(
        full.0.into_inner(),
        0,
        "no text of an act that writes nothing"
    );
}

#[test]
fn two_stored_projects_of_one_name_end_each_spend_word_ahead_of_its_commit() {
    let root = Root::new();
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let named = SpendAct::Carry(9, Some(A.0.to_owned()));
    assert!(root.says(&named).is_ok(), "the control");
    let (first, mut second) = (root.project(A.0).0, root.project(B.0).0);
    second.aliases = first.aliases;
    replace_scope(&root, second);
    let before = root.rows();
    let named = SpendAct::Carry(10, Some(A.0.to_owned()));
    for word in [named, SpendAct::Carry(9, None), SpendAct::Cap(150)] {
        assert_eq!(root.says(&word), Err(SPEND_UNREAD.to_owned()), "{word:?}");
    }
    assert_eq!(root.rows(), before);
}
