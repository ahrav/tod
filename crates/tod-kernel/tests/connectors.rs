mod support;

#[path = "support/scan.rs"]
mod scan;

#[path = "support/p5_model.rs"]
#[allow(
    dead_code,
    reason = "the model path's support serves its own cases too"
)]
mod p5_model;

use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::connector::{
    Answer, Connector, Cover, Fault, Freshness, InMemoryConnector, Read, Revision, Window,
};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    CompartmentId, ConnectionId, ConnectionState, ConnectorName, ContentHash, Key, Locator, Note,
    NoteId, ScopeId, Serves, SourceCursor, SourceId, Task, TaskId, Timestamp, WorkerId,
};
use tod_core::retention::{Content, Registered, Retention, Use, Withheld};
use tod_core::verbs::{Lease, Step, StepEnd};
use tod_kernel::{Connectors, HostRefusal, Kernel, KernelError, Reading};

use p5_model::Blobs;
use scan::{Hit, Place, assert_none, hex, holds, terms};
use support::{Hooked, Rig, STALE_AFTER_MS, START, arrival, locked, peer_put, snapshot, wait_on};
use tod_core::records::{Cause, PayloadRef, RunId, TraceEntry, TraceId};
use tod_core::trace::TraceError;
use tod_kernel::{Consulted, Need, Reuse};

use p5_model::{entry_at, payload_of};

const TOKEN: &str = "tok-5e1f";
const CONTENT: &[u8] = b"api 503 since deploy d41 tok-5e1f";
const RESOURCE: &str = "runbooks/api";
const OBSERVED: u64 = 2_000_500;
const FROM: u64 = 2_000_000;
const TO: u64 = 2_000_600;

type Puts = Vec<(CompartmentId, Vec<u8>)>;

type End<'a> = (&'a dyn Fn(&World), KernelError, &'a str);

struct Writes {
    reading: Result<Reading, KernelError>,
    puts: Puts,
    applied: Vec<Transaction>,
    asked: usize,
}

struct World {
    rig: Rig,
    store: Arc<Hooked>,
    lease: Lease,
    apart: ScopeId,
    run: RunId,
    connection: ConnectionId,
    applied: Arc<Mutex<Vec<(Transaction, usize)>>>,
}

impl World {
    fn new() -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        let (apart, child) = (
            ScopeId::mint(rig.at(), rig.draw()),
            ScopeId::mint(rig.at(), rig.draw()),
        );
        let (apart, child) = (apart.unwrap(), child.unwrap());
        let reads = [rig.scope, apart];
        rig.put(Record::Scope(rig.scope_record(rig.scope, None, &reads)));
        rig.put(Record::Scope(rig.scope_record(
            child,
            Some(rig.scope),
            &reads,
        )));
        let (source, home) = (
            SourceId::new("delegated").unwrap(),
            CompartmentId::of(rig.scope),
        );
        let cursor = SourceCursor::new(source.clone(), STALE_AFTER_MS, child, home, rig.at());
        rig.put(Record::SourceCursor(cursor));
        rig.ports.intake().push(&source, arrival("alarm"));
        let stored = rig.kernel.intake(&source, 8).unwrap().stored;
        let task = rig.kernel.bind(stored[0]).unwrap().expect("a new task");
        let lease = rig.kernel.claim(task).unwrap();
        let run = RunId::mint(rig.at(), rig.draw()).unwrap();
        rig.kernel.begin_run(&lease, run, &[]).unwrap();
        let connection = connection_at(&rig, apart, ConnectionState::Admitted);
        let applied = Arc::new(Mutex::new(Vec::new()));
        let (log, blobs) = (applied.clone(), rig.blobs.clone());
        store.record_commits(move |commit| {
            locked(&log).push((commit.clone(), blobs.stored().len()));
        });
        Self {
            rig,
            store,
            lease,
            apart,
            run,
            connection,
            applied,
        }
    }

    fn lease_unexposed(&mut self, read_private: bool) -> TaskId {
        let rig = &self.rig;
        let (bound, _) = rig.task(self.lease.task);
        let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
        let mut row = Task::new(id, Serves::Goal, bound.scope, bound.compartment, rig.at());
        row.read_private = read_private;
        rig.put(Record::Task(row));
        self.lease = rig.kernel.claim(id).unwrap();
        id
    }

    fn commits(&self) -> Vec<Transaction> {
        locked(&self.applied)
            .iter()
            .map(|(commit, _)| commit.clone())
            .collect()
    }

    fn read(&self, connectors: &Connectors, connection: &ConnectionId, read: &Read) -> Writes {
        let (puts, applied) = (self.rig.blobs.stored().len(), locked(&self.applied).len());
        let before = snapshot(self.rig.observer());
        let reading =
            (self.rig.kernel).read_connector(connectors, &self.lease, self.run, connection, read);
        let (asked, applied) = self.behind(applied);
        assert_eq!(self.gained(&before).0, asked, "one row for each commit");
        if let Ok(reading) = &reading {
            let called = matches!(reading, Reading::Answered { .. });
            assert_eq!(asked, usize::from(called), "one entry for each call");
        }
        Writes {
            reading,
            puts: self.rig.blobs.stored()[puts..].to_vec(),
            applied,
            asked,
        }
    }

    /// `behind` counts the commits after the first `from` that put a source read's entry and returns the other ones.
    #[track_caller]
    fn behind(&self, from: usize) -> (usize, Vec<Transaction>) {
        let fence = Transaction::new().fence(self.lease.task, self.lease.token);
        let of_a_read = |commit: &Transaction| match commit.puts() {
            [put] => is_source_read(put.record()),
            _ => false,
        };
        let commits = self.commits().split_off(from).into_iter();
        let (asked, rest): (Vec<_>, _) = commits.partition(of_a_read);
        let fenced = |commit: &Transaction| commit.guards() == fence.guards();
        assert!(asked.iter().all(fenced), "the fence alone: {asked:?}");
        (asked.len(), rest)
    }

    /// The count of source-read entries that the store gained behind `before`, and its other rows. Each trace row of
    /// `before` stands at its version.
    #[track_caller]
    fn gained(&self, before: &[Versioned]) -> (usize, Vec<Versioned>) {
        let rows = snapshot(self.rig.observer());
        let old = |row: &&Versioned| matches!(row.record(), Record::TraceEntry(_));
        let stands = before.iter().filter(old).all(|row| rows.contains(row));
        assert!(stands, "an older entry moved");
        let new = |row: &Versioned| is_source_read(row.record()) && !before.contains(row);
        let (gained, rest): (Vec<_>, _) = rows.into_iter().partition(new);
        (gained.len(), rest)
    }

    fn owed(&self) -> Vec<Transaction> {
        let (mut task, version) = self.rig.task(self.lease.task);
        if task.read_private {
            return Vec::new();
        }
        let mut commit = Transaction::new();
        for scope in [task.scope, self.rig.scope] {
            let held = self.rig.row(&Key::Scope(scope)).version();
            commit = commit.check(Key::Scope(scope), Expect::Version(held));
        }
        task.read_private = true;
        vec![commit.put(Record::Task(task), Expect::Version(version))]
    }

    fn kept(&self, id: NoteId, body: &[u8]) -> Transaction {
        let (task, _) = self.rig.task(self.lease.task);
        let now = self.rig.observer().now().unwrap();
        let mut note = Note::new(id, ContentHash::of(body), task.scope, task.compartment, now);
        note.sources = vec![Key::Connection(self.connection.clone())];
        let fenced = Transaction::new().fence(self.lease.task, self.lease.token);
        fenced.put(Record::Note(note), Expect::Absent)
    }

    fn citing(&self) -> Vec<NoteId> {
        let cites = |note: &Note| {
            note.sources
                .contains(&Key::Connection(self.connection.clone()))
        };
        let rows = snapshot(self.rig.observer()).into_iter();
        let notes = rows.filter_map(|row| match row.into_record() {
            Record::Note(note) if cites(&note) => Some(note.id),
            _ => None,
        });
        notes.collect()
    }

    fn blobs_at_last_commit(&self) -> Option<usize> {
        locked(&self.applied).last().map(|(_, count)| *count)
    }

    fn scan(&self, terms: &[Vec<u8>]) -> Vec<Hit> {
        let (puts, rows) = (self.rig.blobs.stored(), snapshot(self.rig.observer()));
        scan::scan(terms, &puts, &self.commits(), &rows)
    }
}

fn is_source_read(record: &Record) -> bool {
    matches!(record, Record::TraceEntry(entry) if entry.kind.as_str() == "source-read")
}

fn source_reads(rows: &[Versioned]) -> usize {
    let read = |row: &&Versioned| is_source_read(row.record());
    rows.iter().filter(read).count()
}

fn connection_at(rig: &Rig, scope: ScopeId, state: ConnectionState) -> ConnectionId {
    let key = rig.connection_in(scope, CompartmentId::of(scope));
    let Record::Connection(mut row) = rig.row(&key).into_record() else {
        panic!("a connection row under {key:?}");
    };
    row.state = state;
    rig.put(Record::Connection(row.clone()));
    row.id
}

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn windowed(resource: &str) -> Read {
    let resource = Locator::new(resource).unwrap();
    Read {
        resource,
        window: Window::new(at(FROM), at(TO)),
    }
}

fn connector(read: &Read, points: &[(u64, &[u8])]) -> Arc<InMemoryConnector> {
    let connector = InMemoryConnector::new(ConnectorName::new("scripted").unwrap());
    for (time, bytes) in points {
        connector.hold(read.resource.clone(), at(*time), bytes.to_vec());
    }
    connector.set_clock(at(OBSERVED));
    Arc::new(connector)
}

fn listed(
    id: &ConnectionId,
    connector: &Arc<InMemoryConnector>,
    declared: Retention,
) -> Connectors {
    let mut connectors = Connectors::default();
    let registered = Registered::new(connector.clone(), declared);
    assert!(
        connectors.register(id.clone(), registered),
        "a free id takes its entry"
    );
    connectors
}

#[track_caller]
fn parts(
    reading: Result<Reading, KernelError>,
) -> (Cover, Option<usize>, Option<NoteId>, Option<Withheld>) {
    let Ok(Reading::Answered {
        held,
        kept,
        withheld,
    }) = reading
    else {
        panic!("an answered reading");
    };
    (held.cover(), held.length(), kept, withheld)
}

fn framed(into: &mut Vec<u8>, part: &[u8]) {
    into.extend_from_slice(&(part.len() as u64).to_le_bytes());
    into.extend_from_slice(part);
}

fn position_id(task: TaskId, connection: &ConnectionId, resource: &str, position: u8) -> NoteId {
    let mut field = Vec::new();
    for part in [
        connection.as_str().as_bytes(),
        resource.as_bytes(),
        &[position],
    ] {
        framed(&mut field, part);
    }
    let mut input = vec![1];
    for part in [b"kept-read".as_slice(), &task.to_bytes(), &field] {
        framed(&mut input, part);
    }
    let (mut draw, mut millis) = ([0; 16], [0; 8]);
    draw.copy_from_slice(&ContentHash::of(&input).as_bytes()[..16]);
    millis[2..].copy_from_slice(&task.to_bytes()[..6]);
    let time = at(u64::from_be_bytes(millis));
    NoteId::mint(time, u128::from_be_bytes(draw)).expect("a task id's time part is a note id's")
}

#[test]
fn a_lost_lease_ends_the_read_with_no_call() {
    let read = windowed(RESOURCE);
    let claim = |world: &World| {
        world.rig.kernel.claim(world.lease.task).unwrap();
    };
    let park = |world: &World| {
        let wait = wait_on(world.rig.correlation(), START + 3_600_000);
        let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
        world.rig.kernel.commit_step(&world.lease, park).unwrap();
    };
    let cancel = |world: &World| world.rig.kernel.cancel_task(world.lease.task).unwrap();
    let ends: [End; 3] = [
        (&claim, KernelError::LeaseLost, "a stale token"),
        (&park, KernelError::IllegalTransition, "a parked task"),
        (&cancel, KernelError::TaskCancelled, "a cancelled task"),
    ];
    for (end, want, what) in ends {
        for exposed in [true, false] {
            let mut world = World::new();
            if !exposed {
                world.lease_unexposed(false);
            }
            let what = format!("{what} on a task whose exposed is {exposed}");
            let connector = connector(&read, &[(FROM + 100, CONTENT)]);
            let connectors = listed(&world.connection, &connector, Retention::Durable);
            end(&world);
            let before = snapshot(world.rig.observer());
            let writes = world.read(&connectors, &world.connection, &read);
            let ended = writes.reading.as_ref().err();
            assert_eq!(
                ended,
                Some(&want),
                "{what} ends the read: {:?}",
                writes.reading
            );
            assert!(connector.reads().is_empty(), "{what}: no call");
            let counts = (writes.puts.len(), writes.applied.len());
            assert_eq!(
                counts,
                (0, 0),
                "{what}: no blob is put and no commit applies"
            );
            assert_eq!(
                snapshot(world.rig.observer()),
                before,
                "{what}: every row keeps its version"
            );
            assert!(
                !world.rig.task(world.lease.task).0.read_private,
                "{what}: the task row lacks read_private"
            );
        }
    }
}

#[test]
fn a_leased_task_that_lacks_exposed_ends_the_read_with_no_call() {
    for read_private in [false, true] {
        let mut world = World::new();
        let id = world.lease_unexposed(read_private);
        let rig = &world.rig;
        let read = windowed(RESOURCE);
        let connector = connector(&read, &[(FROM + 100, CONTENT)]);
        let connectors = listed(&world.connection, &connector, Retention::Durable);
        let held = rig.task(id);
        let facts = (held.0.exposed, held.0.read_private);
        assert_eq!(facts, (false, read_private), "the leased row lacks exposed");
        assert_ne!(
            held.0.compartment,
            CompartmentId::of(world.apart),
            "the connection stands in another compartment"
        );
        assert_eq!(
            world.owed().len(),
            usize::from(!read_private),
            "the gate's read would put read_private where the row lacks it"
        );
        let before = snapshot(rig.observer());
        let writes = world.read(&connectors, &world.connection, &read);
        let ended = (
            writes.reading.as_ref().err(),
            connector.reads().len(),
            writes.puts.len(),
            writes.applied.len(),
        );
        assert_eq!(
            ended,
            (Some(&KernelError::Unavailable), 0, 0, 0),
            "the read ends ahead of the gate: no request, no blob put and no commit applied"
        );
        assert_eq!(
            snapshot(rig.observer()),
            before,
            "every row keeps its version"
        );
        assert_eq!(
            rig.task(id),
            held,
            "the task row and its facts stand as before"
        );
    }
}

#[test]
fn a_host_refusal_makes_no_call() {
    let world = World::new();
    let rig = &world.rig;
    let read = windowed(RESOURCE);
    let hidden = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let state = |state| connection_at(rig, world.apart, state);
    let refusals = [
        (
            connection_at(rig, hidden, ConnectionState::Admitted),
            HostRefusal::Gate,
        ),
        (ConnectionId::new("absent").unwrap(), HostRefusal::Gate),
        (state(ConnectionState::Proposed), HostRefusal::State),
        (state(ConnectionState::Suspended), HostRefusal::State),
        (state(ConnectionState::Revoked), HostRefusal::State),
        (world.connection.clone(), HostRefusal::Unlisted),
    ];
    let (entries, other) = (
        connector(&read, &[(FROM + 100, CONTENT)]),
        connector(&read, &[]),
    );
    let mut connectors = listed(
        &ConnectionId::new("other").unwrap(),
        &other,
        Retention::Durable,
    );
    for (id, _) in refusals
        .iter()
        .filter(|(_, want)| *want != HostRefusal::Unlisted)
    {
        assert!(connectors.register(
            id.clone(),
            Registered::new(entries.clone(), Retention::Durable)
        ));
    }
    for (id, want) in refusals {
        let (before, owed) = (snapshot(rig.observer()), world.owed());
        let writes = world.read(&connectors, &id, &read);
        let refused = matches!(writes.reading, Ok(Reading::Refused(check)) if check == want);
        assert!(refused, "{id:?} ends in {want:?}: {:?}", writes.reading);
        assert!(writes.puts.is_empty(), "{id:?}: the put log gains nothing");
        if want == HostRefusal::Gate {
            assert!(
                writes.applied.is_empty(),
                "{id:?}: a gate denial applies no commit"
            );
            let after = snapshot(rig.observer());
            assert_eq!(after, before, "{id:?}: every row keeps its version");
        } else {
            let rule = "the gate's fact put where it is owed, alone";
            assert_eq!(writes.applied, owed, "{id:?}: {rule}");
        }
    }
    assert!(
        rig.task(world.lease.task).0.read_private,
        "a served gate read left its fact"
    );
    assert!(connectors.register(
        world.connection.clone(),
        Registered::new(entries.clone(), Retention::Durable)
    ));
    world.store.fail_get_of(
        Key::Connection(world.connection.clone()),
        PortErrorKind::Unavailable,
    );
    let failed = world.read(&connectors, &world.connection, &read);
    let passed = matches!(failed.reading, Err(KernelError::Unavailable));
    assert!(
        passed,
        "a store fault of the gate read passes through: {:?}",
        failed.reading
    );
    let failed = (failed.puts.len(), failed.applied.len(), failed.asked);
    assert_eq!(
        failed,
        (0, 0, 0),
        "a store fault of the gate read writes nothing"
    );
    let root = Key::Scope(rig.scope);
    let version = rig.row(&root).version();
    for _ in 0..16 {
        let scope = rig.scope_record(rig.scope, None, &[rig.scope, world.apart]);
        (world.store).after_get(root.clone(), peer_put(rig, Record::Scope(scope)));
    }
    let moved = world.read(&connectors, &world.connection, &read);
    let wrote = (moved.puts.len(), moved.applied.len() + moved.asked);
    assert_eq!(
        moved.reading.err(),
        Some(KernelError::Contended),
        "a gate read whose scope moves on each pass passes Contended through"
    );
    assert_eq!(
        rig.row(&root).version(),
        version + 16,
        "the peer moved the root scope at each of the 16 reads of it"
    );
    assert_eq!(wrote, (0, 0), "a contended gate read writes nothing");
    let fresh = World::new();
    let apart = listed(
        &ConnectionId::new("other").unwrap(),
        &other,
        Retention::Durable,
    );
    let owed = fresh.owed();
    let unlisted = fresh.read(&apart, &fresh.connection, &read);
    let refused = matches!(
        unlisted.reading,
        Ok(Reading::Refused(HostRefusal::Unlisted))
    );
    assert!(
        refused,
        "an unlisted connection whose gate read owes the fact: {:?}",
        unlisted.reading
    );
    assert_eq!(
        (owed.len(), unlisted.applied),
        (1, owed),
        "the list is read behind the gate: an unlisted refusal leaves the gate's fact put"
    );
    let logs = (entries.reads().len(), other.reads().len());
    assert_eq!(logs, (0, 0), "no connector of the list is called");
}

#[test]
fn each_end_is_handed_through_and_only_a_complete_answer_is_kept() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let ends = [
        (Fault::InPart, Cover::Part(Freshness::Unstated)),
        (Fault::Lag, Cover::Whole(Freshness::Behind)),
        (Fault::Denied, Cover::Denied),
        (Fault::Down, Cover::Unavailable),
    ];
    for (fault, cover) in ends {
        for declared in [
            Retention::Durable,
            Retention::ReferenceOnly,
            Retention::Transient,
        ] {
            let connector = connector(&read, &[(FROM + 100, b"first "), (FROM + 400, CONTENT)]);
            connector.fail(fault);
            let (connectors, owed) = (
                listed(&world.connection, &connector, declared),
                world.owed(),
            );
            let writes = world.read(&connectors, &world.connection, &read);
            let (got, _, kept, withheld) = parts(writes.reading);
            assert_eq!(
                (got, kept, withheld),
                (cover, None, None),
                "{fault:?} under {declared:?}"
            );
            assert_eq!(
                connector.reads(),
                std::slice::from_ref(&read),
                "{fault:?} under {declared:?}: one request"
            );
            assert!(
                writes.puts.is_empty(),
                "{fault:?} under {declared:?}: no blob is put"
            );
            assert_eq!(
                writes.applied, owed,
                "{fault:?} under {declared:?}: the gate's fact put where it is owed, alone"
            );
        }
    }
    let empty = Read {
        resource: Locator::new("runbooks/ap\u{ed}").unwrap(),
        window: None,
    };
    let (first, second) = (
        connector(&empty, &[]),
        connector(&empty, &[(FROM + 100, CONTENT)]),
    );
    let mut connectors = listed(&world.connection, &first, Retention::Durable);
    let again = Registered::new(second.clone(), Retention::Transient);
    assert!(
        !connectors.register(world.connection.clone(), again),
        "a second entry is refused"
    );
    assert!(
        world.owed().is_empty(),
        "the gate owes no fact ahead of the empty answer's read"
    );
    let writes = world.read(&connectors, &world.connection, &empty);
    let (cover, length, kept, withheld) = parts(writes.reading);
    let complete = (Cover::Whole(Freshness::Unstated), Some(0), None);
    assert_eq!(
        (cover, length, withheld),
        complete,
        "a complete answer of no byte"
    );
    let expected = position_id(world.lease.task, &world.connection, "runbooks/ap\u{ed}", 0);
    assert_eq!(
        kept,
        Some(expected),
        "the empty answer's note stands at position 0 of the resource asked"
    );
    let head = "tod kept read v1\nanswer\nobserved 2000500\nfreshness unstated\nwindow none\n";
    let want = [
        head,
        "reference 13 runbooks/ap\u{ed}\nrevision 10 scripted@0\n",
    ]
    .concat();
    let (task, _) = world.rig.task(world.lease.task);
    let stored = [(task.compartment, want.clone().into_bytes())];
    assert_eq!(
        writes.puts, stored,
        "the stored form of an empty answer with no window"
    );
    assert_eq!(
        writes.applied,
        [world.kept(expected, want.as_bytes())],
        "one fenced note commit"
    );
    assert_eq!(
        (first.reads().len(), second.reads().len()),
        (1, 0),
        "the first entry answers"
    );
}

#[test]
fn the_ninth_answer_of_a_resource_is_returned_and_not_kept() {
    let lines: &[u8] = b"line one\r\nbyte \xff tok-5e1f\n";
    let values = "observed 2000500\nfreshness unstated\nwindow 2000000 2000600\n\
                  reference 12 runbooks/api\nrevision 10 scripted@1\n";
    let answer = [b"tod kept read v1\nanswer\n", values.as_bytes(), lines].concat();
    let notice = [b"tod kept read v1\nnotice\n", values.as_bytes()].concat();
    let restricted = Withheld {
        declaration: Retention::ReferenceOnly,
        asked: Use::Keep,
    };
    let declared = [
        (Retention::Durable, answer, None),
        (Retention::ReferenceOnly, notice, Some(restricted)),
    ];
    for (declaration, first, withheld_at_ninth) in declared {
        let world = World::new();
        let read = windowed(RESOURCE);
        let connector = connector(&read, &[(FROM + 100, lines)]);
        let connectors = listed(&world.connection, &connector, declaration);
        let mut ids = Vec::new();
        let (task, _) = world.rig.task(world.lease.task);
        let stored = [(task.compartment, first.clone())];
        for count in 1..=8 {
            let owed = world.owed();
            let writes = world.read(&connectors, &world.connection, &read);
            assert_eq!(
                writes.puts, stored,
                "{declaration:?}: read {count} stores its form"
            );
            let (cover, _, kept, _) = parts(writes.reading);
            let shown = Cover::Whole(Freshness::Unstated);
            assert_eq!(cover, shown, "{declaration:?}: read {count}");
            let kept = kept.expect("a free position keeps the answer");
            assert_eq!(
                writes.applied,
                [owed, vec![world.kept(kept, &first)]].concat(),
                "{declaration:?}: read {count} commits its fenced note with the connection as its sole source"
            );
            ids.push(kept);
        }
        assert!(
            world.owed().is_empty(),
            "the gate owes no fact ahead of the ninth read"
        );
        let suffix = b"ninth";
        connector.hold(read.resource.clone(), at(FROM + 200), suffix.to_vec());
        let writes = world.read(&connectors, &world.connection, &read);
        assert_eq!(connector.reads(), vec![read.clone(); 9]);
        let (puts, applied) = (writes.puts.len(), writes.applied.len());
        let Ok(Reading::Answered {
            held,
            kept,
            withheld,
        }) = writes.reading
        else {
            panic!("the ninth read returns the connector's answer");
        };
        let latest = [lines, suffix].concat();
        assert_eq!(held.length(), Some(latest.len()));
        assert_eq!(held.revision().map(Revision::as_str), Some("scripted@2"));
        let expected = withheld_at_ninth.map_or(Ok(latest.as_slice()), Err);
        assert_eq!(held.bytes(Use::Keep), Some(expected));
        let cover = held.cover();
        let ninth = (cover, kept, withheld, puts, applied);
        let returned = (
            Cover::Whole(Freshness::Unstated),
            None,
            withheld_at_ninth,
            0,
            0,
        );
        assert_eq!(
            ninth, returned,
            "{declaration:?}: the ninth answer is returned and not kept"
        );
        let positions =
            (0..8).map(|at| position_id(world.lease.task, &world.connection, RESOURCE, at));
        assert_eq!(
            ids,
            positions.collect::<Vec<_>>(),
            "{declaration:?}: the keep takes positions 0 to 7 in order"
        );
        let mut distinct = ids.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 8, "eight ids that differ");
        for id in ids {
            assert_eq!(
                world.rig.row(&Key::Note(id)).version(),
                1,
                "{id:?} stands at version 1"
            );
        }
    }
}

#[test]
fn a_durable_read_keeps_the_answer_whole() {
    let world = World::new();
    world.rig.ports.clock().set(at(START + 7));
    world.rig.observer().set(at(START + 9));
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT), (TO, b"after the window")]);
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let (listing, owed) = (format!("{connectors:?}"), world.owed());
    let writes = world.read(&connectors, &world.connection, &read);
    let text = format!("{:?}", writes.reading);
    let (_, _, kept, withheld) = parts(writes.reading);
    let kept = kept.expect("a complete durable answer is kept");
    let head =
        "tod kept read v1\nanswer\nobserved 2000500\nfreshness unstated\nwindow 2000000 2000600\n";
    let values = "reference 12 runbooks/api\nrevision 10 scripted@2\n";
    let want = [head.as_bytes(), values.as_bytes(), CONTENT].concat();
    let (task, _) = world.rig.task(world.lease.task);
    let apart = (task.compartment, CompartmentId::of(task.scope));
    assert_ne!(
        apart.0, apart.1,
        "the task's compartment differs from its scope's"
    );
    let stored = [(task.compartment, want.clone())];
    assert_eq!(
        writes.puts, stored,
        "one blob of the stored form, in the task's compartment"
    );
    let note = [owed, vec![world.kept(kept, &want)]].concat();
    assert_eq!(
        writes.applied, note,
        "the fact put and the fenced note on the store's clock"
    );
    let blobs = Some(world.rig.blobs.stored().len());
    assert_eq!(
        world.blobs_at_last_commit(),
        blobs,
        "the blob stands before the note commits"
    );
    let first = position_id(world.lease.task, &world.connection, RESOURCE, 0);
    assert_eq!(
        (kept, withheld),
        (first, None),
        "the note at position 0 and no Withheld"
    );
    let decimal: Vec<String> = TOKEN.bytes().map(|byte| byte.to_string()).collect();
    let forms = [TOKEN.to_owned(), hex(TOKEN.as_bytes()), decimal.join(", ")];
    let fixed = [
        format!("Content({} bytes)", CONTENT.len()),
        String::from("connector: dyn Connector"),
    ];
    for (shown, fixed) in [text, listing].into_iter().zip(fixed) {
        let found = forms.iter().any(|form| shown.contains(form.as_str()));
        assert!(!found, "a debug text shows no byte of the token: {shown}");
        assert!(
            shown.contains(&fixed) && shown.contains("retention: Durable"),
            "a debug text shows {fixed} and the declaration: {shown}"
        );
    }
    let hunt = terms(TOKEN.as_bytes(), CONTENT, &writes.puts);
    let index = |bytes: &[u8]| hunt.iter().position(|term| term == bytes).expect("a term");
    let (token, blob) = (
        index(TOKEN.as_bytes()),
        index(ContentHash::of(&want).as_bytes()),
    );
    let (put, commit) = (
        world.rig.blobs.stored().len() - 1,
        locked(&world.applied).len() - 1,
    );
    let stand = [
        (Place::Put(put), token),
        (Place::Commit(commit), blob),
        (Place::Row(Key::Note(kept)), blob),
    ];
    assert_eq!(
        world.scan(&hunt),
        stand,
        "the token in the blob, its hash in the note"
    );
    let free = Key::Note(position_id(
        world.lease.task,
        &world.connection,
        RESOURCE,
        1,
    ));
    let vacant = |world: &World| world.rig.observer().get(&free).unwrap().is_none();
    assert!(
        world.owed().is_empty(),
        "the gate owes no fact ahead of the fault rows"
    );
    assert!(vacant(&world), "position 1 is free ahead of the fault rows");
    let called = connector.reads().len();
    let store = world.store.clone();
    let fail = move || store.fail_next_clock(PortErrorKind::Unavailable);
    world.store.before_commit(fail);
    unavailable(
        world.read(&connectors, &world.connection, &read),
        "a failed clock read",
    );
    world
        .store
        .fail_get_of(free.clone(), PortErrorKind::Unavailable);
    unavailable(
        world.read(&connectors, &world.connection, &read),
        "a failed probe read",
    );
    let refusing = Blobs::over(world.rig.blobs.clone());
    let mut ports: Ports = world.rig.ports.worker().ports();
    ports.record_store = world.store.clone();
    ports.blob_store = refusing.clone();
    let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let other = Kernel::new(ports, worker);
    let error = PortError::new(PortErrorKind::Unavailable, "a refused put");
    refusing.fail_put_of(&want, error);
    let before = snapshot(world.rig.observer());
    let counts = (world.rig.blobs.stored().len(), world.commits().len() + 1);
    let refused = other.read_connector(
        &connectors,
        &world.lease,
        world.run,
        &world.connection,
        &read,
    );
    let ended = matches!(refused, Err(KernelError::Unavailable));
    assert!(ended, "a refused blob put ends the read: {refused:?}");
    assert_eq!(
        refusing.puts(),
        std::slice::from_ref(&want),
        "one put of the stored form"
    );
    assert_eq!(
        (world.rig.blobs.stored().len(), world.commits().len()),
        counts,
        "a refused blob put reaches no put log and applies no commit behind the call's entry"
    );
    assert_eq!(
        world.gained(&before),
        (1, before),
        "a refused blob put leaves every row at its version beside the call's entry"
    );
    assert_eq!(
        connector.reads()[called..],
        [read.clone(), read.clone(), read.clone()],
        "one request for each fault row"
    );
    assert!(vacant(&world), "position 1 is free ahead of the peer's put");
    let peer = Note::new(
        position_id(world.lease.task, &world.connection, RESOURCE, 1),
        ContentHash::of(b"a peer's note"),
        task.scope,
        task.compartment,
        world.rig.at(),
    );
    world
        .store
        .before_commit(peer_put(&world.rig, Record::Note(peer)));
    world.store.before_commit(|| ());
    let taken = world.read(&connectors, &world.connection, &read);
    let contended = matches!(taken.reading, Err(KernelError::Contended));
    assert!(
        contended,
        "a taken position ends the read: {:?}",
        taken.reading
    );
    let wrote = (taken.puts.len(), taken.applied.len(), taken.asked);
    assert_eq!(wrote, (1, 0, 1), "one blob, and no note commit applies");
    let third = Key::Note(position_id(
        world.lease.task,
        &world.connection,
        RESOURCE,
        2,
    ));
    assert!(
        world.rig.observer().get(&third).unwrap().is_none(),
        "no second attempt"
    );
    let asked = Read {
        resource: Locator::new("runbooks/db").unwrap(),
        window: None,
    };
    let mut stating = Connectors::default();
    let registered = Registered::new(
        Arc::new(Stating(Some(" st\u{e4}ted\n@9 "))),
        Retention::Durable,
    );
    assert!(stating.register(world.connection.clone(), registered));
    assert!(
        world.owed().is_empty(),
        "the gate owes no fact ahead of the stating read"
    );
    let writes = world.read(&stating, &world.connection, &asked);
    let (_, _, kept, _) = parts(writes.reading);
    let first = position_id(world.lease.task, &world.connection, "runbooks/db", 0);
    assert_eq!(
        kept,
        Some(first),
        "the note's id follows the resource asked"
    );
    let values = "reference 15 runbooks/stated\nrevision 12  st\u{e4}ted\n@9 \n";
    let stated = [head.as_bytes(), values.as_bytes(), CONTENT].concat();
    assert_eq!(
        writes.puts,
        [(task.compartment, stated.clone())],
        "the stored form holds the window and reference the connector stated"
    );
    assert_eq!(
        writes.applied,
        [world.kept(first, &stated)],
        "one fenced note"
    );
    let records = world.store.records();
    records.kill_after(records.commits() + 1);
    let calls = connector.reads().len();
    let killed = world.read(&connectors, &world.connection, &read);
    let ended = matches!(killed.reading, Err(KernelError::Unavailable));
    assert!(
        ended,
        "a refused note commit ends the read: {:?}",
        killed.reading
    );
    assert!(records.killed(), "the kill refused the note's commit");
    assert_eq!(connector.reads().len(), calls + 1, "the connector answered");
    assert_eq!(
        killed.puts,
        [(task.compartment, want.clone())],
        "the blob of the stored form stands ahead of the refused commit"
    );
    let wrote = (killed.applied.len(), killed.asked);
    assert_eq!(wrote, (0, 1), "no note commit applies");
    assert!(
        world.rig.observer().get(&third).unwrap().is_none(),
        "position 2 holds no note"
    );
    let fresh = World::new();
    let source = crate::connector(&read, &[(FROM + 100, CONTENT), (TO, b"after the window")]);
    let list = listed(&fresh.connection, &source, Retention::Durable);
    let first = fresh.read(&list, &fresh.connection, &read);
    assert_eq!(
        (first.puts.len(), fresh.owed().len()),
        (1, 0),
        "a first read keeps its answer, and the gate owes no fact ahead of the takeover"
    );
    let (held, peer) = (fresh.lease.clone(), fresh.rig.other_worker());
    let (row, version) = fresh.rig.task(held.task);
    fresh
        .rig
        .observer()
        .set(at(held.expires_at.as_millis() + 1));
    fresh.store.before_commit(move || {
        let claimed = peer.claim(held.task);
        claimed.expect("a second worker's claim behind the expiry");
    });
    fresh.store.before_commit(|| ());
    let others = |mut rows: Vec<Versioned>| {
        rows.retain(|row| row.record().key() != Key::Task(held.task));
        rows
    };
    let before = snapshot(fresh.rig.observer());
    let lost = fresh.read(&list, &fresh.connection, &read);
    assert_eq!(
        lost.reading.as_ref().err(),
        Some(&KernelError::LeaseLost),
        "a lease lost ahead of the note's commit ends the read: {:?}",
        lost.reading
    );
    assert_eq!(
        (lost.puts, lost.applied.len(), source.reads().len()),
        (vec![(row.compartment, want)], 0, 2),
        "one request, one blob of the stored form and no commit of the read"
    );
    let (asked, rest) = fresh.gained(&before);
    assert_eq!(
        (asked, others(rest)),
        (1, others(before)),
        "no note is written: every row but the task's keeps its version"
    );
    let (taken, moved) = fresh.rig.task(held.task);
    assert_eq!(
        (taken.fencing_token.get(), moved),
        (held.token.get() + 1, version + 1),
        "the second claim moved the task row once"
    );
}

#[track_caller]
fn unavailable(writes: Writes, row: &str) {
    let ended = matches!(writes.reading, Err(KernelError::Unavailable));
    assert!(ended, "{row} ends the read: {:?}", writes.reading);
    let wrote = (writes.puts.len(), writes.applied.len(), writes.asked);
    assert_eq!(wrote, (0, 0, 1), "{row} leaves no blob and no note");
}

struct Stating(Option<&'static str>);

impl Connector for Stating {
    fn read(&self, read: &Read) -> Answer {
        let reference = Locator::new("runbooks/stated").unwrap();
        let revision = self.0.map(|text| Revision::new(text).unwrap());
        let (window, content) = (
            read.window.or(Window::new(at(FROM), at(TO))),
            Content::new(CONTENT.to_vec()),
        );
        let fresh = Freshness::Unstated;
        Answer::whole(reference, at(OBSERVED), fresh, window, revision, content)
    }
}

#[test]
fn an_answer_that_states_no_revision_is_kept_under_the_word_none() {
    let world = World::new();
    let asked = Read {
        resource: Locator::new("runbooks/db").unwrap(),
        window: None,
    };
    let mut connectors = Connectors::default();
    let registered = Registered::new(Arc::new(Stating(None)), Retention::Durable);
    assert!(connectors.register(world.connection.clone(), registered));
    let owed = world.owed();
    let writes = world.read(&connectors, &world.connection, &asked);
    let (_, _, kept, _) = parts(writes.reading);
    let first = position_id(world.lease.task, &world.connection, "runbooks/db", 0);
    assert_eq!(kept, Some(first), "the answer is kept at position 0");
    let head =
        "tod kept read v1\nanswer\nobserved 2000500\nfreshness unstated\nwindow 2000000 2000600\n";
    let values = "reference 15 runbooks/stated\nrevision none\n";
    let stored = [head.as_bytes(), values.as_bytes(), CONTENT].concat();
    let (task, _) = world.rig.task(world.lease.task);
    assert_eq!(
        writes.puts,
        [(task.compartment, stored.clone())],
        "the stored form holds the word none where the connector states no revision"
    );
    let note = [owed, vec![world.kept(first, &stored)]].concat();
    assert_eq!(writes.applied, note, "the fact put and one fenced note");
}

#[test]
fn a_reference_only_read_keeps_the_notice_alone() {
    let world = World::new();
    let read = windowed("runbooks/api\nprod");
    let inside = connector(&read, &[(FROM + 100, CONTENT)]);
    let outside = connector(&read, &[(TO + 100, CONTENT)]);
    let head =
        "tod kept read v1\nnotice\nobserved 2000500\nfreshness unstated\nwindow 2000000 2000600\n";
    let values = "reference 17 runbooks/api\nprod\nrevision 10 scripted@1\n";
    let notice = [head, values].concat().into_bytes();
    let restricted = Withheld {
        declaration: Retention::ReferenceOnly,
        asked: Use::Keep,
    };
    let (task, _) = world.rig.task(world.lease.task);
    let mut kept = Vec::new();
    let reads = [(0, &inside, CONTENT.len()), (1, &outside, 0)];
    for (position, connector, length) in reads {
        let connectors = listed(&world.connection, connector, Retention::ReferenceOnly);
        let owed = world.owed();
        let writes = world.read(&connectors, &world.connection, &read);
        let (cover, got, id, withheld) = parts(writes.reading);
        let complete = (
            Cover::Whole(Freshness::Unstated),
            Some(length),
            Some(restricted),
        );
        assert_eq!(
            (cover, got, withheld),
            complete,
            "a complete answer of {length} bytes"
        );
        let stored = [(task.compartment, notice.clone())];
        assert_eq!(writes.puts, stored, "the notice alone, byte for byte");
        let id = id.expect("the notice is kept");
        let asked = "runbooks/api\nprod";
        let expected = position_id(world.lease.task, &world.connection, asked, position);
        assert_eq!(id, expected, "the notice stands at position {position}");
        let note = [owed, vec![world.kept(expected, &notice)]].concat();
        assert_eq!(
            writes.applied, note,
            "the fact put where it is owed and one fenced note"
        );
        kept.push(expected);
        kept.sort();
        assert_eq!(
            world.citing(),
            kept,
            "one note for each read cites the connection"
        );
    }
    assert_none(&world.scan(&terms(TOKEN.as_bytes(), CONTENT, &world.rig.blobs.stored())));
}

fn a_transient_read(registered_as: Retention) {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    let registered = Registered::new(connector.clone(), registered_as);
    assert_eq!(
        registered.retention(),
        registered_as,
        "the registration reads its declaration"
    );
    let mut connectors = Connectors::default();
    assert!(connectors.register(world.connection.clone(), registered));
    let owed = world.owed();
    let writes = world.read(&connectors, &world.connection, &read);
    assert_none(&world.scan(&terms(TOKEN.as_bytes(), CONTENT, &world.rig.blobs.stored())));
    let (cover, length, kept, withheld) = parts(writes.reading);
    let restricted = Withheld {
        declaration: Retention::Transient,
        asked: Use::Keep,
    };
    let complete = (Cover::Whole(Freshness::Unstated), None, Some(restricted));
    assert_eq!(
        (cover, kept, withheld),
        complete,
        "a complete answer, withheld"
    );
    assert!(length > Some(0), "the content holds bytes");
    assert_eq!(connector.reads().len(), 1, "one request");
    assert!(writes.puts.is_empty(), "the read puts no blob");
    assert_eq!(
        (owed.len(), writes.applied),
        (1, owed),
        "the gate's put of read_private alone"
    );
    assert!(world.citing().is_empty(), "no note cites the connection");
}

#[test]
fn a_transient_read_stores_nothing_of_the_reply() {
    a_transient_read(Retention::Transient);
}

#[test]
#[should_panic(expected = "no byte of a restricted read stands in a store")]
fn a_transient_connector_registered_as_durable_turns_the_scan_red() {
    a_transient_read(Retention::Durable);
}

#[test]
fn the_matcher_finds_each_form_of_a_term() {
    let hash = ContentHash::of(CONTENT);
    let forms = [
        TOKEN.as_bytes().to_vec(),
        hash.as_bytes().to_vec(),
        hex(hash.as_bytes()).into_bytes(),
    ];
    assert_eq!(
        terms(TOKEN.as_bytes(), CONTENT, &[]),
        forms,
        "the token, the hash and its hex"
    );
    let blob = [b"tod kept read v1\n".as_slice(), CONTENT].concat();
    let puts = [(CompartmentId::of(ScopeId::STORE), blob.clone())];
    let blob = ContentHash::of(&blob);
    let with_blob = [
        forms.to_vec(),
        vec![blob.as_bytes().to_vec(), hex(blob.as_bytes()).into_bytes()],
    ];
    assert_eq!(
        terms(TOKEN.as_bytes(), CONTENT, &puts),
        with_blob.concat(),
        "a blob of the token adds its hash"
    );
    for form in with_blob.concat() {
        let planted = [b"left ".as_slice(), &form, b" right"].concat();
        assert!(
            holds(&planted, &form),
            "the matcher finds {form:?} between other bytes"
        );
        assert!(
            !holds(b"left  right", &form),
            "the matcher finds no {form:?} in bytes that lack it"
        );
    }
    assert_eq!(hex(&[0x0a, 0xff]), "0aff", "lowercase hex of each byte");
    let shown = format!("{blob:?}").into_bytes();
    let home = ScopeId::STORE;
    let id = NoteId::mint(at(START), 1).unwrap();
    let note = Note::new(id, blob, home, CompartmentId::of(home), at(START));
    let commit = [Transaction::new().put(Record::Note(note), Expect::Absent)];
    let both = [blob.as_bytes().to_vec(), shown];
    assert_eq!(
        scan::scan(&both, &[], &commit, &[]),
        [(Place::Commit(0), 0), (Place::Commit(0), 1)],
        "the scan reads a record's stored bytes and its debug text"
    );
}

fn ask(world: &World, connectors: &Connectors, need: &Need, reuse: Reuse) -> Consulted {
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    ask_in(world, run, connectors, need, reuse)
}

fn ask_in(
    world: &World,
    run: RunId,
    connectors: &Connectors,
    need: &Need,
    reuse: Reuse,
) -> Consulted {
    let kernel = &world.rig.kernel;
    let before = snapshot(world.rig.observer());
    let asked = kernel.consult_connector(connectors, &world.lease, run, need, reuse);
    let asked = asked.expect("the question returns Ok");
    let called = |reading: &&Reading| matches!(reading, Reading::Answered { .. });
    let called = asked.readings.iter().filter(called).count();
    assert_eq!(
        world.gained(&before).0,
        called,
        "one entry for each window that the question asks"
    );
    asked
}

fn need(connection: &ConnectionId, read: &Read) -> Need {
    Need {
        connection: connection.clone(),
        read: read.clone(),
        allowance_ms: 0,
    }
}

fn statement(world: &World, id: TraceId) -> (TraceEntry, String) {
    let entry = entry_at(world.rig.observer(), id).expect("the statement entry stands");
    let payload = payload_of(&*world.rig.ports.ports().blob_store, &entry);
    (
        entry,
        String::from_utf8(payload).expect("a statement is text"),
    )
}

fn reuse_entries(world: &World) -> usize {
    let entries = world.rig.trace_entries().into_iter();
    entries
        .filter(|entry| entry.kind.as_str() == "reuse")
        .count()
}

/// `refused` asserts that the question's one reading is `want`, that it hands no content, and that its
/// statement is the one line `unchecked <connection> refused`.
#[track_caller]
fn refused(world: &World, consulted: &Consulted, connection: &ConnectionId, want: HostRefusal) {
    let refusal = matches!(consulted.readings[..], [Reading::Refused(check)] if check == want);
    assert!(refusal, "one reading, {want:?}: {:?}", consulted.readings);
    let handed = consulted.readings.iter().filter_map(Reading::turn_bytes);
    assert_eq!(handed.count(), 0, "a refused question hands no content");
    let (_, payload) = statement(world, consulted.statement);
    let line = format!("tod reuse v1\nunchecked {} refused\n", connection.as_str());
    assert_eq!(payload, line, "{want:?}: the statement says refused");
}

fn kept_once(world: &World, connectors: &Connectors, read: &Read) -> NoteId {
    let first = ask(
        world,
        connectors,
        &need(&world.connection, read),
        Reuse::Fresh,
    );
    let [Reading::Answered { kept, .. }] = &first.readings[..] else {
        panic!("one answered reading: {:?}", first.readings);
    };
    kept.expect("a complete durable answer is kept")
}

/// `covered` asks the kept question with `Reuse::Shared` and asserts that the keep's cover holds it: the kept
/// content is handed, no call is made, a walk reads the kept note's key and the debug text shows no token.
#[track_caller]
fn covered(
    world: &World,
    connectors: &Connectors,
    connector: &InMemoryConnector,
    read: &Read,
    kept: &Key,
) {
    let (walks, calls) = (world.store.reads(kept), connector.reads().len());
    let consulted = ask(
        world,
        connectors,
        &need(&world.connection, read),
        Reuse::Shared,
    );
    let handed = consulted.readings.iter().filter_map(Reading::turn_bytes);
    let handed: Vec<_> = handed.map(|bytes| bytes.map(<[u8]>::to_vec)).collect();
    assert_eq!(
        handed,
        [Ok(CONTENT.to_vec())],
        "the keep's cover holds the question"
    );
    assert!(
        world.store.reads(kept) > walks,
        "the walk reads the kept note's key"
    );
    assert!(
        matches!(consulted.readings[..], [Reading::Reused(_)]),
        "one kept reading"
    );
    let shown = format!("{:?}", consulted.readings);
    let decimal: Vec<String> = TOKEN.bytes().map(|byte| byte.to_string()).collect();
    assert!(
        !shown.contains(TOKEN)
            && !shown.contains(&hex(TOKEN.as_bytes()))
            && !shown.contains(&decimal.join(", ")),
        "{shown}"
    );
    assert_eq!(
        connector.reads().len(),
        calls,
        "the covered question makes no call"
    );
}

#[test]
fn a_question_checks_the_connection_before_any_walk() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    connector.set_clock(at(TO));
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let kept = Key::Note(kept_once(&world, &connectors, &read));
    covered(&world, &connectors, &connector, &read, &kept);
    let unlisted = Connectors::default();
    let set_state = |state: ConnectionState| {
        let key = Key::Connection(world.connection.clone());
        let Record::Connection(mut row) = world.rig.row(&key).into_record() else {
            panic!("a connection row");
        };
        row.state = state;
        world.rig.put(Record::Connection(row));
    };
    let breaks: [(&Connectors, HostRefusal); 2] = [
        (&unlisted, HostRefusal::Unlisted),
        (&connectors, HostRefusal::State),
    ];
    for (list, want) in breaks {
        if want == HostRefusal::State {
            set_state(ConnectionState::Suspended);
        }
        for reuse in [Reuse::Fresh, Reuse::Shared] {
            let walks = world.store.reads(&kept);
            let consulted = ask(&world, list, &need(&world.connection, &read), reuse);
            refused(&world, &consulted, &world.connection, want);
            let what = format!("{want:?} under {reuse:?}");
            assert_eq!(
                world.store.reads(&kept),
                walks,
                "{what}: no read of the kept note's key"
            );
            assert_eq!(connector.reads().len(), 1, "{what}: no call");
        }
    }
    set_state(ConnectionState::Admitted);
    let rig = &world.rig;
    let (bound, _) = rig.task(world.lease.task);
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let row = Task::new(id, Serves::Goal, bound.scope, bound.compartment, rig.at());
    rig.put(Record::Task(row));
    let lease = rig.kernel.claim(id).unwrap();
    let (held, before) = (rig.task(id), snapshot(rig.observer()));
    let facts = (held.0.exposed, held.0.read_private);
    assert_eq!(facts, (false, false), "the leased row holds neither fact");
    for reuse in [Reuse::Fresh, Reuse::Shared] {
        let run = RunId::mint(rig.at(), rig.draw()).unwrap();
        let entries = reuse_entries(&world);
        let unexposed = need(&world.connection, &read);
        let ended = rig
            .kernel
            .consult_connector(&connectors, &lease, run, &unexposed, reuse);
        let ended = (ended.err(), connector.reads().len(), reuse_entries(&world));
        let want = (Some(KernelError::Unavailable), 1, entries);
        let what = "a task that lacks exposed ends the question with no call and no entry";
        assert_eq!(ended, want, "{reuse:?}: {what}");
        let rows = (rig.task(id), snapshot(rig.observer()));
        let still = (held.clone(), before.clone());
        assert_eq!(
            rows, still,
            "{reuse:?}: ahead of the gate, every row keeps its version"
        );
    }
    let live = rig.kernel.claim(world.lease.task).unwrap();
    let covering = need(&world.connection, &read);
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    let (walks, entries) = (world.store.reads(&kept), reuse_entries(&world));
    let lost =
        rig.kernel
            .consult_connector(&connectors, &world.lease, run, &covering, Reuse::Shared);
    let ended = (
        lost.err(),
        world.store.reads(&kept),
        connector.reads().len(),
        reuse_entries(&world),
    );
    assert_eq!(
        ended,
        (Some(KernelError::LeaseLost), walks, 1, entries),
        "a stale token ends a covered question with no walk, no call and no entry"
    );
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    let again = rig
        .kernel
        .consult_connector(&connectors, &live, run, &covering, Reuse::Shared);
    let again = again.expect("the question returns Ok").readings;
    assert!(
        matches!(again[..], [Reading::Reused(_)]),
        "under the live lease the cover holds the question: {again:?}"
    );
    let (mut own, _) = rig.task(live.task);
    assert!(
        own.exposed && own.read_private,
        "the task that kept the note holds both facts"
    );
    own.exposed = false;
    rig.put(Record::Task(own));
    let row = Key::Connection(world.connection.clone());
    let before = snapshot(rig.observer());
    for reuse in [Reuse::Fresh, Reuse::Shared] {
        let run = RunId::mint(rig.at(), rig.draw()).unwrap();
        let reads = (world.store.reads(&row), world.store.reads(&kept));
        let entries = reuse_entries(&world);
        let ended = rig
            .kernel
            .consult_connector(&connectors, &live, run, &covering, reuse);
        let ended = (ended.err(), connector.reads().len(), reuse_entries(&world));
        let want = (Some(KernelError::Unavailable), 1, entries);
        let what = "the task that kept the note and lacks exposed ends the covered question";
        assert_eq!(ended, want, "{reuse:?}: {what} with no call and no entry");
        assert_eq!(
            (world.store.reads(&row), world.store.reads(&kept)),
            reads,
            "{reuse:?}: {what} ahead of the gate read and the walk"
        );
        assert_eq!(
            snapshot(rig.observer()),
            before,
            "{reuse:?}: {what} and every row keeps its version"
        );
    }
}

#[test]
fn a_grant_that_leaves_before_the_walk_hands_nothing() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    connector.set_clock(at(TO));
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let kept = Key::Note(kept_once(&world, &connectors, &read));
    covered(&world, &connectors, &connector, &read, &kept);
    let (task, _) = world.rig.task(world.lease.task);
    let rig = &world.rig;
    let narrowed = [task.scope, rig.scope].map(|scope| {
        let parent = (scope != rig.scope).then_some(rig.scope);
        peer_put(
            rig,
            Record::Scope(rig.scope_record(scope, parent, &[rig.scope])),
        )
    });
    let [child, parent] = narrowed;
    world.store.before_get(kept, move || {
        child();
        parent();
    });
    let ran = world.store.ran().before_get;
    let next = Key::Note(position_id(
        world.lease.task,
        &world.connection,
        RESOURCE,
        1,
    ));
    let beyond = world.store.reads(&next);
    let consulted = ask(
        &world,
        &connectors,
        &need(&world.connection, &read),
        Reuse::Shared,
    );
    assert_eq!(
        world.store.ran().before_get,
        ran + 1,
        "the hook at the kept note's key ran"
    );
    assert_eq!(
        world.store.reads(&next),
        beyond,
        "the walk ends at the position the gate does not serve"
    );
    refused(&world, &consulted, &world.connection, HostRefusal::Gate);
    assert_eq!(connector.reads().len(), 1, "the question makes no call");
}

#[test]
fn a_kept_notice_is_not_walked() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    connector.set_clock(at(TO));
    let connectors = listed(&world.connection, &connector, Retention::ReferenceOnly);
    let name = world.connection.as_str();
    let notice = position_id(world.lease.task, &world.connection, RESOURCE, 0);
    let first = ask(
        &world,
        &connectors,
        &need(&world.connection, &read),
        Reuse::Shared,
    );
    let (_, payload) = statement(&world, first.statement);
    let want =
        format!("tod reuse v1\nread {name} {notice} {FROM} {TO}\nunchecked {name} withheld\n");
    assert_eq!(payload, want, "the first question keeps the notice");
    let turn: Vec<_> = first.readings.iter().map(Reading::turn_bytes).collect();
    let restricted = Withheld {
        declaration: Retention::ReferenceOnly,
        asked: Use::Turn,
    };
    assert_eq!(
        turn,
        [Some(Err(restricted))],
        "a reference-only answer withholds its content from a turn"
    );
    connector.hold(
        read.resource.clone(),
        at(FROM + 300),
        b"a later point".to_vec(),
    );
    let probes = world.store.reads(&Key::Note(notice));
    let second = ask(
        &world,
        &connectors,
        &need(&world.connection, &read),
        Reuse::Shared,
    );
    let shared = world.store.reads(&Key::Note(notice)) - probes;
    assert_eq!(
        connector.reads().len(),
        2,
        "the second question calls the source again"
    );
    let next = position_id(world.lease.task, &world.connection, RESOURCE, 1);
    let (_, payload) = statement(&world, second.statement);
    let want = format!("tod reuse v1\nread {name} {next} {FROM} {TO}\nunchecked {name} withheld\n");
    assert_eq!(
        payload, want,
        "read and withheld, with no reused and no changed line"
    );
    let reused = second
        .readings
        .iter()
        .filter(|reading| matches!(reading, Reading::Reused(_)));
    assert_eq!(reused.count(), 0, "no kept reading is handed");
    let probes = world.store.reads(&Key::Note(notice));
    ask(
        &world,
        &connectors,
        &need(&world.connection, &read),
        Reuse::Fresh,
    );
    let fresh = world.store.reads(&Key::Note(notice)) - probes;
    assert_eq!(
        shared, fresh,
        "the shared question reads the notice's key as the keep's probe alone does"
    );
}

#[test]
fn a_kept_window_is_cut_at_its_observation_time() {
    let world = World::new();
    let minute = |h: u64, m: u64| at(h * 3_600_000 + m * 60_000);
    let kept = Read {
        resource: Locator::new(RESOURCE).unwrap(),
        window: Window::new(minute(9, 56), minute(10, 30)),
    };
    let connector = connector(&kept, &[(minute(9, 58).as_millis(), CONTENT)]);
    connector.set_clock(minute(10, 6));
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let first = kept_once(&world, &connectors, &kept);
    let position = |at| position_id(world.lease.task, &world.connection, RESOURCE, at);
    assert_eq!(
        first,
        position(0),
        "the keep of [09:56, 10:30) observed at 10:06"
    );
    connector.set_clock(minute(10, 40));
    let asked = Read {
        window: Window::new(minute(10, 10), minute(10, 40)),
        ..kept.clone()
    };
    let consulted = ask(
        &world,
        &connectors,
        &need(&world.connection, &asked),
        Reuse::Shared,
    );
    assert_eq!(
        connector.reads(),
        [kept, asked],
        "one call for the whole question"
    );
    assert!(
        matches!(consulted.readings[..], [Reading::Answered { .. }]),
        "the new answer alone, and no kept reading: {:?}",
        consulted.readings
    );
    let (name, note) = (world.connection.as_str(), position(1));
    let (from, to) = (minute(10, 10).as_millis(), minute(10, 40).as_millis());
    let (_, payload) = statement(&world, consulted.statement);
    let want = format!("tod reuse v1\nread {name} {note} {from} {to}\n");
    assert_eq!(payload, want, "one read line and no reused line");
    let again = connector.reads()[1].clone();
    world
        .store
        .fail_get_of(Key::Note(first), PortErrorKind::Unavailable);
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let (calls, entries) = (connector.reads().len(), reuse_entries(&world));
    let failed = world.rig.kernel.consult_connector(
        &connectors,
        &world.lease,
        run,
        &need(&world.connection, &again),
        Reuse::Shared,
    );
    let ended = (failed.err(), connector.reads().len(), reuse_entries(&world));
    assert_eq!(
        ended,
        (Some(KernelError::Unavailable), calls, entries),
        "a failed read of a kept note's key ends the question with no call and no entry"
    );
}

#[test]
fn each_end_of_a_read_has_its_statement() {
    let world = World::new();
    let ends = [
        (None, ""),
        (Some(Fault::InPart), "part"),
        (Some(Fault::Lag), "stale"),
        (Some(Fault::Denied), "denied"),
        (Some(Fault::Down), "unavailable"),
    ];
    let (task, _) = world.rig.task(world.lease.task);
    for declared in [Retention::Durable, Retention::Transient] {
        for (fault, word) in ends {
            let c = connection_at(&world.rig, world.apart, ConnectionState::Admitted);
            let read = windowed("runbooks/api\nprod");
            let connector = connector(&read, &[(FROM + 100, b"first "), (FROM + 400, CONTENT)]);
            connector.set_clock(at(TO));
            if let Some(fault) = fault {
                connector.fail(fault);
            }
            let connectors = listed(&c, &connector, declared);
            let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let consulted = ask_in(&world, run, &connectors, &need(&c, &read), Reuse::Fresh);
            let (entry, payload) = statement(&world, consulted.statement);
            let name = c.as_str();
            let kept = position_id(world.lease.task, &c, "runbooks/api\nprod", 0).to_string();
            let plain_durable = fault.is_none() && declared == Retention::Durable;
            let note = if plain_durable { kept.as_str() } else { "-" };
            let mut want = format!("tod reuse v1\nread {name} {note} {FROM} {TO}\n");
            if !word.is_empty() {
                want += &format!("unchecked {name} {word}\n");
            }
            let restricted = declared == Retention::Transient;
            if restricted && matches!(fault, None | Some(Fault::InPart | Fault::Lag)) {
                want += &format!("unchecked {name} withheld\n");
            }
            let what = format!("{fault:?} under {declared:?}");
            assert_eq!(payload, want, "{what}: the statement byte for byte");
            assert_eq!(connector.reads().len(), 1, "{what}: one call");
            let held = (
                entry.kind.as_str(),
                entry.task,
                entry.run,
                entry.inputs.len(),
                &entry.cause,
            );
            let first = world.rig.entry(world.lease.task, "bind", &[]);
            let first = Cause::By(Key::TraceEntry(first.id));
            let stored = ("reuse", world.lease.task, run, 0, &first);
            assert_eq!(
                held, stored,
                "{what}: the entry's label, task, run, inputs and cause"
            );
            let placed = (entry.scope, entry.compartment, entry.cost.billionths());
            assert_eq!(
                placed,
                (task.scope, task.compartment, 0),
                "{what}: the entry's place and cost"
            );
            if !plain_durable {
                continue;
            }
            let entries = reuse_entries(&world);
            let again = ask(&world, &connectors, &need(&c, &read), Reuse::Shared);
            let (_, payload) = statement(&world, again.statement);
            let reused = format!("tod reuse v1\nreused {name} {kept} {FROM} {TO}\n");
            assert_eq!(payload, reused, "the kept line-end resource reads reused");
            assert_eq!(connector.reads().len(), 1, "a reuse makes no call");
            assert_eq!(
                reuse_entries(&world),
                entries + 1,
                "one entry for the question"
            );
            let (mut ports, _) = world.rig.worker_ports();
            let losing = Blobs::over(ports.blob_store.clone());
            ports.blob_store = losing.clone();
            let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let other = Kernel::new(ports, worker);
            losing.lose_next_get();
            let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let lost = other.consult_connector(
                &connectors,
                &world.lease,
                run,
                &need(&c, &read),
                Reuse::Shared,
            );
            let missing = matches!(lost, Err(KernelError::Trace(TraceError::MissingPart(0))));
            assert!(missing, "a lost kept blob ends the question: {lost:?}");
            assert_eq!(losing.refused().len(), 1, "the lost get ran");
            assert_eq!(connector.reads().len(), 1, "a lost kept blob makes no call");
            assert_eq!(
                reuse_entries(&world),
                entries + 1,
                "a lost kept blob adds no entry"
            );
            losing.fail_next_get(PortError::new(
                PortErrorKind::Unavailable,
                "the get's detail",
            ));
            let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let failed = other.consult_connector(
                &connectors,
                &world.lease,
                run,
                &need(&c, &read),
                Reuse::Shared,
            );
            let kind = PortError::new(PortErrorKind::Unavailable, "");
            let want = KernelError::Trace(TraceError::Port(kind));
            assert_eq!(
                failed.err(),
                Some(want),
                "a failed get keeps its kind alone"
            );
            assert_eq!(losing.refused().len(), 2, "the failed get ran");
            assert_eq!(connector.reads().len(), 1, "a failed get makes no call");
            assert_eq!(
                reuse_entries(&world),
                entries + 1,
                "a failed get adds no entry"
            );
            let later = Read {
                window: Window::new(at(TO), at(TO + 100)),
                ..read.clone()
            };
            connector.set_clock(at(TO + 100));
            let second = ask(&world, &connectors, &need(&c, &later), Reuse::Fresh);
            let next = position_id(world.lease.task, &c, "runbooks/api\nprod", 1);
            let at_one = matches!(second.readings[..], [Reading::Answered { kept, .. }] if kept == Some(next));
            assert!(at_one, "a second answer is kept at position 1");
            let (mut ports, _) = world.rig.worker_ports();
            ports.record_store = world.store.clone();
            ports.blob_store = losing.clone();
            let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let hooked = Kernel::new(ports, worker);
            let arm = losing.clone();
            world
                .store
                .before_get(Key::Note(next), move || arm.lose_next_get());
            let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
            let lost = hooked.consult_connector(
                &connectors,
                &world.lease,
                run,
                &need(&c, &later),
                Reuse::Shared,
            );
            let missing = matches!(lost, Err(KernelError::Trace(TraceError::MissingPart(1))));
            assert!(
                missing,
                "a lost kept blob at position 1 names its position: {lost:?}"
            );
            assert_eq!(losing.refused().len(), 3, "the lost get of position 1 ran");
        }
    }
    let unlisted = connection_at(&world.rig, world.apart, ConnectionState::Admitted);
    let asked = need(&unlisted, &windowed(RESOURCE));
    let consulted = ask(&world, &Connectors::default(), &asked, Reuse::Fresh);
    refused(&world, &consulted, &unlisted, HostRefusal::Unlisted);
    let both = connection_at(&world.rig, world.apart, ConnectionState::Admitted);
    let mut list = Connectors::default();
    let registered = Registered::new(Arc::new(PartBehind), Retention::Transient);
    assert!(list.register(both.clone(), registered));
    let consulted = ask(
        &world,
        &list,
        &need(&both, &windowed(RESOURCE)),
        Reuse::Fresh,
    );
    let (_, payload) = statement(&world, consulted.statement);
    let name = both.as_str();
    let want = format!(
        "tod reuse v1\nread {name} - {FROM} {TO}\nunchecked {name} part\nunchecked {name} stale\n\
         unchecked {name} withheld\n"
    );
    assert_eq!(
        payload, want,
        "a part that is behind writes part, then stale, then withheld"
    );
    let c = connection_at(&world.rig, world.apart, ConnectionState::Admitted);
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, b"first ")]);
    let connectors = listed(&c, &connector, Retention::Durable);
    let early = Read {
        window: Window::new(at(FROM), at(FROM + 300)),
        ..read.clone()
    };
    let stated = |consulted: &Consulted| {
        let mut revisions = consulted
            .readings
            .iter()
            .filter_map(|reading| match reading {
                Reading::Answered { held, .. } => held.revision().cloned(),
                Reading::Refused(_) | Reading::Reused(_) => None,
            });
        revisions
            .next_back()
            .expect("an answer that states a revision")
    };
    let first = ask(&world, &connectors, &need(&c, &early), Reuse::Fresh);
    for time in [FROM + 350, FROM + 400] {
        connector.hold(read.resource.clone(), at(time), b"later ".to_vec());
    }
    connector.fail(Fault::Lag);
    let wider = ask(&world, &connectors, &need(&c, &read), Reuse::Shared);
    assert_ne!(
        stated(&first),
        stated(&wider),
        "the lagging answer states another revision than the kept one"
    );
    let (name, kept) = (c.as_str(), position_id(world.lease.task, &c, RESOURCE, 0));
    let (_, payload) = statement(&world, wider.statement);
    let middle = FROM + 300;
    let want = format!(
        "tod reuse v1\nreused {name} {kept} {FROM} {middle}\nread {name} - {middle} {TO}\n\
         unchecked {name} stale\n"
    );
    assert_eq!(
        payload, want,
        "a lagging read behind a keep writes stale and no changed line"
    );
}

struct PartBehind;

impl Connector for PartBehind {
    fn read(&self, read: &Read) -> Answer {
        let (reference, content) = (read.resource.clone(), Content::new(CONTENT.to_vec()));
        let behind = Freshness::Behind;
        Answer::part(reference, at(OBSERVED), behind, read.window, None, content)
    }
}

#[test]
fn a_kept_answer_of_another_reference_is_not_reused() {
    let world = World::new();
    let stating = |revision| {
        let mut stating = Connectors::default();
        let registered = Registered::new(Arc::new(Stating(Some(revision))), Retention::Durable);
        assert!(stating.register(world.connection.clone(), registered));
        stating
    };
    let asked = Read {
        resource: Locator::new("runbooks/db").unwrap(),
        window: Window::new(at(FROM), at(OBSERVED)),
    };
    let position = |at| position_id(world.lease.task, &world.connection, "runbooks/db", at);
    assert_eq!(
        kept_once(&world, &stating(" st\u{e4}ted\n@9 "), &asked),
        position(0),
        "the keep of an answer that states runbooks/stated"
    );
    let again = ask(
        &world,
        &stating("st\u{e4}ted@10"),
        &need(&world.connection, &asked),
        Reuse::Shared,
    );
    let answered = matches!(again.readings[..], [Reading::Answered { .. }]);
    assert!(answered, "the source answers again: {:?}", again.readings);
    let (name, note) = (world.connection.as_str(), position(1));
    let (_, payload) = statement(&world, again.statement);
    let want = format!("tod reuse v1\nread {name} {note} {FROM} {OBSERVED}\n");
    assert_eq!(
        payload, want,
        "another revision: a read line, and no reused and no changed line"
    );
    let conforming = connector(&asked, &[(FROM + 100, CONTENT)]);
    let matching = listed(&world.connection, &conforming, Retention::Durable);
    assert_eq!(
        kept_once(&world, &matching, &asked),
        position(2),
        "an answer of the asked reference is kept behind both"
    );
    let calls = conforming.reads().len();
    let reused = ask(
        &world,
        &matching,
        &need(&world.connection, &asked),
        Reuse::Shared,
    );
    let walked =
        matches!(&reused.readings[..], [Reading::Reused(kept)] if kept.note == position(2));
    assert!(
        walked,
        "the walk goes on to position 2: {:?}",
        reused.readings
    );
    assert_eq!(conforming.reads().len(), calls, "the reuse makes no call");
}

struct WholeStating(Freshness, Option<Window>);

impl Connector for WholeStating {
    fn read(&self, read: &Read) -> Answer {
        let (reference, content) = (read.resource.clone(), Content::new(CONTENT.to_vec()));
        Answer::whole(reference, at(OBSERVED), self.0, self.1, None, content)
    }
}

#[test]
fn a_whole_answer_is_kept_under_a_window_inside_the_one_asked_or_not_at_all() {
    use Retention::{Durable, ReferenceOnly, Transient};
    let (complete, lagging) = (Freshness::Unstated, Freshness::Behind);
    let span = |from, to| Window::new(at(from), at(to));
    let (inside, moved) = (span(FROM + 100, TO - 100), span(FROM + 100, TO + 100));
    let wide = span(FROM - 100, TO);
    let (as_asked, as_stated) = (Some("2000000 2000600"), Some("2000100 2000500"));
    let full = &windowed(RESOURCE);
    let open = &Read {
        window: None,
        ..full.clone()
    };
    let rows = [
        (Durable, complete, full, None, as_asked, ""),
        (Durable, complete, full, inside, as_stated, ""),
        (Durable, complete, full, wide, None, "window"),
        (Durable, complete, full, moved, None, "window"),
        (ReferenceOnly, complete, full, wide, None, "withheld window"),
        (Transient, complete, full, wide, None, "withheld window"),
        (Durable, lagging, full, wide, None, "stale window"),
        (ReferenceOnly, complete, full, None, as_asked, "withheld"),
        (ReferenceOnly, complete, full, inside, as_stated, "withheld"),
        (Durable, complete, open, wide, Some("1999900 2000600"), ""),
        (Durable, complete, full, span(FROM - 1, TO), None, "window"),
        (Durable, complete, full, span(FROM, TO + 1), None, "window"),
    ];
    let world = World::new();
    let (task, _) = world.rig.task(world.lease.task);
    for (row, (declared, freshness, read, stated, kept, words)) in (1..).zip(rows) {
        let c = connection_at(&world.rig, world.apart, ConnectionState::Admitted);
        let mut connectors = Connectors::default();
        let registered = Registered::new(Arc::new(WholeStating(freshness, stated)), declared);
        assert!(connectors.register(c.clone(), registered));
        let before = world.rig.blobs.stored().len();
        let consulted = ask(&world, &connectors, &need(&c, read), Reuse::Fresh);
        let name = c.as_str();
        let first = position_id(world.lease.task, &c, RESOURCE, 0).to_string();
        let note = kept.map_or("-", |_| &first);
        let asked = read.window.map_or("- -", |_| "2000000 2000600");
        let mut statement = format!("tod reuse v1\nread {name} {note} {asked}\n");
        for word in words.split_whitespace() {
            statement += &format!("unchecked {name} {word}\n");
        }
        let (form, body) = match declared {
            ReferenceOnly => ("notice", ""),
            Durable | Transient => ("answer", "api 503 since deploy d41 tok-5e1f"),
        };
        let stored = kept.map(|window| {
            format!(
                "tod kept read v1\n{form}\nobserved 2000500\nfreshness unstated\nwindow {window}\n\
                 reference 12 runbooks/api\nrevision none\n{body}"
            )
        });
        let want = stored.into_iter().chain([statement]);
        let want: Vec<_> = want.map(|text| (task.compartment, text)).collect();
        let puts = world.rig.blobs.stored().split_off(before).into_iter();
        let puts = puts.map(|(place, blob)| (place, String::from_utf8(blob).unwrap()));
        assert_eq!(
            puts.collect::<Vec<_>>(),
            want,
            "row {row}: the blobs that the question put"
        );
        let [Reading::Answered { held, withheld, .. }] = &consulted.readings[..] else {
            panic!("row {row}: one answered reading: {:?}", consulted.readings);
        };
        let restricted = (declared != Durable).then_some(Withheld {
            declaration: declared,
            asked: Use::Keep,
        });
        assert_eq!(
            (held.length(), *withheld),
            (Some(CONTENT.len()), restricted),
            "row {row}: the answer is returned, with the Withheld that the keep met"
        );
    }
}

struct During<F, C>(F, C);

impl<F: Fn() + Send + Sync, C: Connector> Connector for During<F, C> {
    fn read(&self, read: &Read) -> Answer {
        (self.0)();
        self.1.read(read)
    }
}

#[test]
fn a_claim_inside_the_call_ends_the_read_with_nothing_put() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let (held, peer) = (world.lease.clone(), world.rig.other_worker());
    let clock = world.rig.worker_store();
    let claim = move || {
        clock.set(at(held.expires_at.as_millis() + 1));
        let claimed = peer.claim(held.task);
        claimed.expect("a second worker's claim behind the expiry");
    };
    let during = During(claim, WholeStating(Freshness::Unstated, read.window));
    let mut connectors = Connectors::default();
    let registered = Registered::new(Arc::new(during), Retention::Durable);
    assert!(connectors.register(world.connection.clone(), registered));
    let owed = world.owed();
    let writes = world.read(&connectors, &world.connection, &read);
    let applied = (writes.asked, writes.applied);
    let ended = (writes.reading.err(), writes.puts.len(), applied);
    assert_eq!(
        ended,
        (Some(KernelError::LeaseLost), 0, (1, owed)),
        "the read ends with no blob put and no commit behind the gate's fact"
    );
}

#[test]
fn a_cancel_inside_the_call_ends_the_question_with_no_statement() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let (task, peer) = (world.lease.task, world.rig.other_worker());
    let cancel = move || peer.cancel_task(task).expect("the task is cancelled");
    let mut connectors = Connectors::default();
    let registered = Registered::new(Arc::new(During(cancel, PartBehind)), Retention::Durable);
    assert!(connectors.register(world.connection.clone(), registered));
    let (owed, asked) = (world.owed(), need(&world.connection, &read));
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let (puts, applied) = (world.rig.blobs.stored().len(), world.commits().len());
    let kernel = &world.rig.kernel;
    let consulted = kernel.consult_connector(&connectors, &world.lease, run, &asked, Reuse::Fresh);
    let ended = (
        consulted.err(),
        world.rig.blobs.stored().len() - puts,
        world.behind(applied),
    );
    assert_eq!(
        ended,
        (Some(KernelError::TaskCancelled), 0, (1, owed)),
        "the question ends with no blob put, no statement and no commit behind the call's entry"
    );
}

#[test]
fn a_park_inside_the_call_ends_the_question_with_nothing_kept_and_no_statement() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let (held, peer) = (world.lease.clone(), world.rig.other_worker());
    let wait = wait_on(world.rig.correlation(), START + 3_600_000);
    let step = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
    let park = move || {
        let parked = peer.commit_step(&held, step.clone());
        parked.expect("the holder's step parks the task");
    };
    let during = During(park, WholeStating(Freshness::Unstated, read.window));
    let mut connectors = Connectors::default();
    let registered = Registered::new(Arc::new(during), Retention::Durable);
    assert!(connectors.register(world.connection.clone(), registered));
    let (owed, asked) = (world.owed(), need(&world.connection, &read));
    let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let (puts, applied) = (world.rig.blobs.stored().len(), world.commits().len());
    let kernel = &world.rig.kernel;
    let consulted = kernel.consult_connector(&connectors, &world.lease, run, &asked, Reuse::Fresh);
    let ended = (
        consulted.err(),
        world.rig.blobs.stored().len() - puts,
        world.behind(applied),
        world.citing(),
    );
    assert_eq!(
        ended,
        (Some(KernelError::IllegalTransition), 0, (1, owed), vec![]),
        "the question ends with no blob put, no note, no statement and no commit behind the call's entry"
    );
}

#[test]
fn a_served_note_out_of_place_ends_the_question() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    connector.set_clock(at(TO));
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let kept = Key::Note(kept_once(&world, &connectors, &read));
    covered(&world, &connectors, &connector, &read, &kept);
    let Record::Note(note) = world.rig.row(&kept).into_record() else {
        panic!("a note row");
    };
    let (apart, blobs) = (
        CompartmentId::of(world.apart),
        world.rig.ports.ports().blob_store,
    );
    let stored = blobs.get(note.compartment, &note.body).unwrap();
    let copied = blobs.put(apart, &stored.expect("the kept blob")).unwrap();
    assert_eq!(copied, note.body, "the kept blob stands apart as well");
    let other = connection_at(&world.rig, world.apart, ConnectionState::Admitted);
    let (other, asked) = (
        Key::Connection(other),
        Key::Connection(world.connection.clone()),
    );
    let (mut ports, _) = world.rig.worker_ports();
    let counted = Blobs::over(ports.blob_store.clone());
    ports.blob_store = counted.clone();
    let worker = WorkerId::mint(world.rig.at(), world.rig.draw()).unwrap();
    let kernel = Kernel::new(ports, worker);
    let home = note.compartment;
    let legs = [
        (Vec::new(), home),
        (vec![other.clone()], home),
        (vec![asked.clone(), other], home),
        (vec![asked], apart),
    ];
    let entries = reuse_entries(&world);
    for (sources, compartment) in legs {
        let mut moved = note.clone();
        (moved.sources, moved.compartment) = (sources, compartment);
        world.rig.put(Record::Note(moved.clone()));
        let run = RunId::mint(world.rig.at(), world.rig.draw()).unwrap();
        let asked = kernel.consult_connector(
            &connectors,
            &world.lease,
            run,
            &need(&world.connection, &read),
            Reuse::Shared,
        );
        let ended = (
            asked.err(),
            counted.gets(),
            connector.reads().len(),
            reuse_entries(&world),
        );
        assert_eq!(
            ended,
            (Some(KernelError::Unavailable), 0, 1, entries),
            "{moved:?}: a served note out of place ends the question with no get and no call"
        );
    }
}

#[test]
fn kept_windows_are_reused_up_to_their_own_ends_in_window_order() {
    let world = World::new();
    let whole = windowed(RESOURCE);
    let points: [(u64, &[u8]); 3] = [
        (FROM + 100, b"early "),
        (FROM + 400, CONTENT),
        (TO + 50, b"late"),
    ];
    let connector = connector(&whole, &points);
    connector.set_clock(at(TO + 100));
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let span = |from: u64, to: u64| Read {
        window: Window::new(at(from), at(to)),
        ..whole.clone()
    };
    let later = kept_once(&world, &connectors, &span(FROM + 300, TO));
    let earlier = kept_once(&world, &connectors, &span(FROM, FROM + 300));
    let consulted = ask(
        &world,
        &connectors,
        &need(&world.connection, &span(FROM, TO + 100)),
        Reuse::Shared,
    );
    assert_eq!(
        connector.reads().last(),
        Some(&span(TO, TO + 100)),
        "the source is read past the later window's own end alone"
    );
    let name = world.connection.as_str();
    let next = position_id(world.lease.task, &world.connection, RESOURCE, 2);
    let (_, payload) = statement(&world, consulted.statement);
    let middle = FROM + 300;
    let want = format!(
        "tod reuse v1\nreused {name} {earlier} {FROM} {middle}\nreused {name} {later} {middle} {TO}\n\
         read {name} {next} {TO} {}\n",
        TO + 100
    );
    assert_eq!(
        payload, want,
        "the reused lines in window order, then the read"
    );
    let ordered = matches!(
        &consulted.readings[..],
        [Reading::Reused(first), Reading::Reused(second), Reading::Answered { .. }]
            if [first.note, second.note] == [earlier, later]
    );
    assert!(
        ordered,
        "the kept readings in window order, then the new answer: {:?}",
        consulted.readings
    );
    connector.set_clock(at(TO + 200));
    let position = |at| position_id(world.lease.task, &world.connection, RESOURCE, at);
    let mut last = whole.clone();
    for at in 3..8 {
        let from = TO + 100 + 10 * u64::from(at);
        last = span(from, from + 10);
        assert_eq!(
            kept_once(&world, &connectors, &last),
            position(at),
            "a further window is kept at the next position"
        );
    }
    let calls = connector.reads().len();
    let bound = ask(
        &world,
        &connectors,
        &need(&world.connection, &last),
        Reuse::Shared,
    );
    let reached =
        matches!(&bound.readings[..], [Reading::Reused(kept)] if kept.note == position(7));
    assert!(
        reached,
        "the walk reaches the last of the eight positions: {:?}",
        bound.readings
    );
    assert_eq!(
        connector.reads().len(),
        calls,
        "the answer kept at the last position makes no call"
    );
}

#[test]
fn a_source_read_leaves_behind_its_entry_and_none_behind_a_failed_or_outdated_one() {
    use tod_core::ports::record_store::CommitError;
    let read = windowed(RESOURCE);
    for (cut, want, stored) in [
        ("none", None, 1),
        ("refused", Some(KernelError::Unavailable), 0),
        ("lost", Some(KernelError::Unavailable), 1),
        ("cancelled", Some(KernelError::TaskCancelled), 0),
        ("parked", Some(KernelError::IllegalTransition), 1),
        ("revoked", None, 1),
        ("unexposed", Some(KernelError::Unavailable), 1),
        ("moved", Some(KernelError::Contended), 1),
        ("apart", Some(KernelError::Contended), 1),
    ] {
        let world = World::new();
        let (rig, task) = (&world.rig, world.lease.task);
        let (store, calls) = (rig.worker_store(), Arc::new(Mutex::new(0)));
        let seen = calls.clone();
        let stands = move || {
            *locked(&seen) += 1;
            let stored = source_reads(&snapshot(&store));
            assert_eq!(stored, *locked(&seen), "an entry of its own");
        };
        let during = During(stands, WholeStating(Freshness::Unstated, read.window));
        let mut connectors = Connectors::default();
        let registered = Registered::new(Arc::new(during), Retention::Transient);
        assert!(connectors.register(world.connection.clone(), registered));
        let (owed, made) = (world.owed().len(), world.store.commit_attempts().len());
        let (peer, held) = (rig.other_worker(), world.lease.clone());
        let wait = wait_on(rig.correlation(), START + 3_600_000);
        let hook: support::Hook = match cut {
            "cancelled" => Box::new(move || peer.cancel_task(task).unwrap()),
            "parked" => Box::new(move || {
                let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
                peer.commit_step(&held, park).unwrap();
            }),
            "revoked" => Box::new(peer_put(
                rig,
                Record::Scope(rig.scope_record(rig.scope, None, &[rig.scope])),
            )),
            "unexposed" | "moved" | "apart" => {
                let mut row = rig.task(task).0;
                row.read_private = true;
                match cut {
                    "unexposed" => row.exposed = false,
                    "moved" => row.scope = rig.scope,
                    _ => row.compartment = CompartmentId::of(world.apart),
                }
                Box::new(peer_put(rig, Record::Task(row)))
            }
            _ => Box::new(|| ()),
        };
        world.store.before_commit(hook);
        (0..owed).for_each(|_| world.store.before_commit(|| ()));
        match cut {
            "refused" => (world.store).refuse_attempt_after(made + owed, CommitError::Unavailable),
            "lost" => world.store.lose_commit_reply_after(owed),
            _ => {}
        }
        let (id, run) = (&world.connection, world.run);
        let ended = (rig.kernel).read_connector(&connectors, &world.lease, run, id, &read);
        let gate = matches!(ended, Ok(Reading::Refused(HostRefusal::Gate)));
        assert_eq!(gate, cut == "revoked", "{cut}: {ended:?}");
        assert_eq!(ended.err(), want, "{cut}");
        assert_eq!(*locked(&calls), usize::from(cut == "none"), "{cut}");
        let connection = [Key::Connection(world.connection.clone())];
        let entries = rig.asked(task, "source-read", &connection);
        let empty = PayloadRef::Stored(ContentHash::of(&[]));
        let own = |entry: &TraceEntry| (entry.run, &entry.payload_ref) == (world.run, &empty);
        assert!(entries.iter().all(own), "{cut}: {entries:?}");
        assert_eq!(entries.len(), stored, "{cut}");
    }
}
