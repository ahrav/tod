#![cfg(all(feature = "intake-spool", feature = "destination-file"))]

use std::ffi::OsStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod::serve::projects::{Project, gain, judged, label};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction, Versioned,
};
use tod_core::ports::wiring::InMemoryPorts;
use tod_core::records::{
    Alias, Authority, Budget, CompartmentId, CorrelationId, Cost, DeliveryKey, DestinationId,
    GoalVersion, Hold, Key, Scope, ScopeId, SourceCursor, SourceId, Spend, Timestamp,
};
use tod_core::verbs::Lease;
use tod_sim::ports::{Call, Engine, Grant, Keys, Method, Outcome, Probe, SlotId, Verb, slot_ports};

const CAP: u64 = 100;
const UNREAD: &str = "the rows that TOD_PROJECTS is compared with did not read";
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

#[test]
fn a_text_of_the_name_is_admitted_exactly_in_its_form() {
    let part = "p".repeat(100);
    let longest = format!("{part}/{part}:7");
    let eight = (0..8).map(|at| format!("acme/p{at}:1:w{at}"));
    let eight = eight.collect::<Vec<_>>().join(" ");
    let numbered: Vec<String> = (0..8).map(|at| format!("acme/p{at}")).collect();
    let words: Vec<String> = (0..8).map(|at| format!("w{at}")).collect();
    let word = "a-9".repeat(21) + "z";
    let worded = format!("acme/alpha:1:{word} acme/beta:1:-");
    type Entries<'a> = Vec<(&'a str, u64, Option<&'a str>)>;
    let admitted: [(&str, u64, Entries<'_>); 7] = [
        ("acme/alpha:5", 5, vec![("acme/alpha", 5, None)]),
        (
            "Acme-1/al.pha_2:60 acme/beta:40:beta",
            CAP,
            vec![
                ("Acme-1/al.pha_2", 60, None),
                ("acme/beta", 40, Some("beta")),
            ],
        ),
        (
            "acme/alpha:1:a acme/Alpha:1:a-",
            CAP,
            vec![("acme/alpha", 1, Some("a")), ("acme/Alpha", 1, Some("a-"))],
        ),
        (
            &worded,
            CAP,
            vec![("acme/alpha", 1, Some(&word)), ("acme/beta", 1, Some("-"))],
        ),
        (&longest, CAP, vec![(&longest[..201], 7, None)]),
        (
            &eight,
            8,
            numbered
                .iter()
                .zip(&words)
                .map(|(name, word)| (name.as_str(), 1, Some(word.as_str())))
                .collect(),
        ),
        (
            "acme/alpha:18446744073709551615",
            u64::MAX,
            vec![("acme/alpha", u64::MAX, None)],
        ),
    ];
    for (text, cap, entries) in admitted {
        let read = judged(Some(OsStr::new(text)), cost(cap)).expect(text);
        let read = read
            .iter()
            .map(|project| (project.name(), project.share().billionths(), project.word()));
        assert_eq!(read.collect::<Vec<_>>(), entries, "{text}");
    }
    assert_eq!(judged(None, cost(CAP)), Ok(Vec::new()), "the name unset");
    let long = format!("{part}q/b:1");
    let behind = format!("a/{part}q:1");
    let past = format!("a/b:1:{word}z");
    let formless = [
        "",
        " ",
        "a/b",
        "a/b:",
        "a/b:0",
        "a/b:+5",
        "a/b:-5",
        "a/b:1.5",
        "a/b: 7",
        "a/b:7 ",
        " a/b:7",
        "a/b:07",
        "a/b:18446744073709551616",
        "a/b:1  a/c:1",
        "ab:1",
        "/b:1",
        "a/:1",
        "a/b/c:1",
        "a/b%:1",
        "a/b\u{e9}:1",
        "a b/c:1",
        "a/b:1:",
        "a/b:1:Word",
        "a/b:1:w.d",
        "a/b:1:w/d",
        "a/b:1:w_d",
        "a/b:1:w%64",
        "a/b:1:w\u{e9}",
        "a/b:1:w:d",
        "a/b::w",
        ":1",
        &long,
        &behind,
        &past,
    ];
    for text in formless {
        refused(text, CAP, "outside its form");
    }
    refused(&format!("{eight} acme/p8:1"), CAP, "more than 8 entries");
    refused("a/b:1 a/c:1 a/b:2", CAP, "one name twice");
    let over = "the shares sum to more than TOD_SPEND_CAP";
    refused("a/b:60 a/c:41", CAP, over);
    refused("a/b:18446744073709551615 a/c:1", u64::MAX, over);
    let bare = "two entries with no path word";
    refused("a/b:1 a/c:1", CAP, bare);
    refused("a/b:1:w a/c:1 a/d:1:v a/e:1", CAP, bare);
    let twice = "one path word twice";
    refused("a/b:1:w a/c:1:w", CAP, twice);
    refused("a/b:1:w a/c:1 a/d:1:v a/e:1:w", CAP, twice);
}

#[test]
fn a_held_key_is_the_label_and_the_digits_of_the_id_s_hash_in_91_bytes() {
    let read = projects(&[("acme/alpha", 1), ("acme/beta", 1)]);
    let [alpha, beta] = &read[..] else {
        panic!("two projects: {read:?}");
    };
    let id = |text: &str| DeliveryKey::new(text).expect("a delivery id");
    let digits = "84a59a741c8e3ad2f08ef2b7b42dd62d97b80915b0ffb7aab6b3037fb6c2ba27";
    let key = alpha.held_key(&id("t-1"));
    assert_eq!(key.as_str(), format!("p-e34aecf15fe84f1e11c304b7/{digits}"));
    let longest = "i".repeat(DeliveryKey::MAX_LEN);
    let keys = [
        alpha.held_key(&id("t-1")),
        beta.held_key(&id("t-1")),
        alpha.held_key(&id("t-2")),
        alpha.held_key(&id(&longest)),
        alpha.held_key(&id(&longest[1..])),
        alpha.held_key(&beta.held_key(&id("t-1"))),
    ];
    assert!(keys.iter().all(|key| key.as_str().len() == 91), "{keys:?}");
    let apart: std::collections::BTreeSet<_> = keys.iter().collect();
    assert_eq!(apart.len(), keys.len(), "{keys:?}");
}

fn refused(text: &str, cap: u64, found: &str) {
    let line = format!("agent: TOD_PROJECTS: {found}");
    assert_eq!(
        judged(Some(OsStr::new(text)), cost(cap)),
        Err(line),
        "{text}"
    );
}

#[cfg(unix)]
#[test]
fn a_value_that_is_no_utf_8_text_is_outside_its_form() {
    use std::os::unix::ffi::OsStrExt;
    let read = judged(Some(OsStr::from_bytes(b"a/b\xff:1")), cost(CAP));
    let line = "agent: TOD_PROJECTS: outside its form".to_owned();
    assert_eq!(read, Err(line));
}

#[test]
fn the_label_of_one_name_is_a_literal_and_the_case_of_a_letter_changes_it() {
    assert_eq!(label("acme/alpha"), "p-e34aecf15fe84f1e11c304b7");
    assert_ne!(label("acme/alpha"), label("acme/Alpha"));
}

type Act = Box<dyn FnOnce(&InMemoryRecordStore) + Send>;

type Fault = (Method, usize, Grant);

/// `Rig` returns the grant from `fault` on the `at`th call to `method`, counting from 1.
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
        self.gain_under(entries, (Method::Commit, 1, Grant::Proceed), None)
    }

    fn gain_under(
        &self,
        entries: &[(&str, u64)],
        fault: Fault,
        act: Option<Act>,
    ) -> (Result<(), String>, Vec<Call>) {
        let (answer, commits, _) = self.counted(&projects(entries), fault, act, None);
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
        let (answer, commits) = root.gain_under(&[A, B], (Method::Commit, 1, grant), None);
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

#[test]
fn a_row_that_moves_between_the_gain_s_read_and_its_commit_refuses_the_gain() {
    let root = Root::new();
    let (scope, spend) = (Key::Scope(root.id), Key::Spend(root.id));
    let first = root.spent(1, 1);
    let absent = move |records: &InMemoryRecordStore| {
        let put = Transaction::new().put(first, Expect::Absent);
        records.commit(put).expect("a first spend");
    };
    let rows: [(&str, bool, Act); 3] = [
        (
            "the scope",
            false,
            Box::new(move |records| moved(records, &scope)),
        ),
        ("the absent spend", false, Box::new(absent)),
        (
            "the spend",
            true,
            Box::new(move |records| moved(records, &spend)),
        ),
    ];
    for (moves, spent, act) in rows {
        let root = Root::new();
        if spent {
            root.spend(0, 1);
        }
        let entries = [("acme/alpha", 10), ("acme/beta", 10)];
        let proceed = (Method::Commit, 1, Grant::Proceed);
        let (answer, commits) = root.gain_under(&entries, proceed, Some(act));
        assert_eq!((answer, commits.len()), (no(REFUSED), 1), "{moves}");
        let scopes = root.family.record_store().scan(RecordKind::Scope);
        assert_eq!(scopes.expect("a scan").len(), 1, "{moves}: no project");
        assert_eq!(root.gain(&entries).0, Ok(()), "{moves}: the next call");
    }
}

#[test]
fn a_pair_that_another_writer_commits_ahead_of_the_gain_s_commit_refuses_it_whole() {
    let root = Root::new();
    let family = Arc::clone(&root.family);
    let act = move |records: &InMemoryRecordStore| {
        let ports = family.worker().ports();
        let ids = (&*ports.clock, &*ports.entropy);
        assert_eq!(gain(records, ids, &projects(&[B])), Ok(()));
    };
    let proceed = (Method::Commit, 1, Grant::Proceed);
    let (answer, commits) = root.gain_under(&[A, B], proceed, Some(Box::new(act)));
    assert_eq!((answer, commits.len()), (no(REFUSED), 1));
    let scopes = root.family.record_store().scan(RecordKind::Scope);
    assert_eq!(scopes.expect("a scan").len(), 2, "the other writer's alone");
    let kept = root.project(B.0);
    let (answer, commits) = root.gain(&[A, B]);
    assert_eq!((answer, commits.len()), (Ok(()), 1));
    assert_eq!(put_scopes(&commits[0]), 1);
    assert_eq!(root.project(B.0), kept);
    assert_eq!(root.gain(&[A, B]), (Ok(()), Vec::new()));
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
    let gained = |fault: Fault| {
        let root = Root::new();
        assert_eq!(root.gain(&[B]).0, Ok(()));
        let before = root.rows();
        let (answer, commits, calls) = root.counted(&projects(&[A, B]), fault, None, None);
        (answer, commits.len(), root.rows() == before, calls)
    };
    let reads = [
        (Method::Get, UNREAD),
        (Method::RecordsWith, UNREAD),
        (Method::Now, UNTIMED),
    ];
    for (method, found) in reads {
        let (answer, _, _, calls) = gained((method, 0, Grant::Proceed));
        assert!(answer.is_ok() && calls > 0, "{method:?}: {answer:?}");
        for at in 1..=calls {
            let (answer, commits, equal, _) = gained((method, at, Grant::FailBefore));
            let ended = (answer, commits, equal);
            assert_eq!(ended, (no(found), 0, true), "{method:?} {at}");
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
    for (entries, found) in [(vec![B], lacks), (vec![(A.0, 1), B], share)] {
        assert_eq!(root.gain(&entries), (no(found), Vec::new()));
        assert_eq!(root.rows(), before, "{found}");
    }
}

#[test]
fn a_label_that_another_project_holds_is_no_project_of_the_name() {
    let root = Root::new();
    assert_eq!(root.gain(&[A]).0, Ok(()));
    let (_, mut cursor) = root.project(A.0);
    cursor.source = SourceId::new(&label(B.0)).expect("a source");
    let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Absent);
    let put = root.family.record_store().commit(put);
    put.expect("a cursor at the label of the other name");
    let before = root.rows();
    let (answer, commits) = root.gain(&[A, B]);
    assert!(answer.is_err(), "the start would serve without {}", B.0);
    assert_eq!((commits, root.rows()), (Vec::new(), before));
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
        assert!(answer.is_err(), "{list:?}");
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

#[cfg(not(feature = "agent"))]
#[test]
fn the_name_on_a_service_with_no_agent_reads_the_landed_refusal() {
    use tod::serve::agent::{self, Names};
    let mut names = Names::default();
    names[9] = Some("acme/alpha:1".into());
    let found = "agent: the feature agent: absent from this build";
    assert_eq!(agent::judged(names), Err(found.to_owned()));
}

#[test]
fn a_stepper_takes_triage_and_each_project_in_by_label_in_a_default_build_and_binds_none_of_intake()
{
    use tod::serve::run::Stepper;
    use tod_core::ports::intake::Arrival;
    use tod_core::records::EventKind;
    let root = Root::new();
    assert_eq!(root.gain(&[A, B]).0, Ok(()));
    let at = Timestamp::from_millis(1);
    let id = ScopeId::mint(at, 8).expect("an id");
    let compartment = CompartmentId::of(id);
    let own = Authority::empty().with_read(compartment);
    let held = Scope::new(id, own, Budget::capped_at(cost(0)), compartment, at);
    let intake = SourceId::new("intake").expect("a source");
    let cursor = SourceCursor::new(intake.clone(), 60_000, id, compartment, at);
    let pair = Transaction::new()
        .put(Record::Scope(held), Expect::Absent)
        .put(Record::SourceCursor(cursor), Expect::Absent);
    let records = root.family.record_store();
    records.commit(pair).expect("the pair of intake");
    let own = projects(&[A, B]).iter().map(Project::source).collect();
    let runner = Arc::new(tod::serve::peer::runner());
    let rig = Arc::new(Rig {
        family: Arc::clone(&root.family),
        fault: (Method::Commit, 1, Grant::Proceed),
        calls: AtomicUsize::new(0),
        act: Mutex::default(),
        commits: Mutex::default(),
    });
    let (ports, _) = slot_ports(SlotId(1), Arc::clone(&root.family), rig.clone());
    let stepper = Stepper::listing(ports, runner, None, own);
    let mut stepper = stepper.expect("a stepper");
    let triage = SourceId::new("triage").expect("a source");
    let [alpha, beta] = [A, B].map(|(name, _)| SourceId::new(&label(name)).expect("a source"));
    let sources = [alpha, beta, triage, intake];
    for source in &sources {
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
    let [alpha, beta, triage, intake] = &sources;
    let order = [intake, triage, beta, alpha].map(SourceId::clone);
    assert_eq!(taken, order, "the label of {} stands first", B.0);
    let events = records.scan(RecordKind::Event).expect("a scan");
    let bound = |source: &SourceId| {
        let mut own = events.iter().filter_map(|row| match row.record() {
            Record::Event(event) if event.delivery_id.source() == source => Some(event),
            _ => None,
        });
        let event = own.next().expect("one event of the source");
        assert_eq!(own.next(), None, "{source:?}");
        event.task.is_some()
    };
    assert_eq!(sources.each_ref().map(bound), [true, true, true, false]);
}
