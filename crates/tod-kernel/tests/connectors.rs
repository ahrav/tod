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
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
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
}

struct World {
    rig: Rig,
    store: Arc<Hooked>,
    lease: Lease,
    apart: ScopeId,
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
        let reading = (self.rig.kernel).read_connector(connectors, &self.lease, connection, read);
        Writes {
            reading,
            puts: self.rig.blobs.stored()[puts..].to_vec(),
            applied: self.commits()[applied..].to_vec(),
        }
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
    a_leased_task_that_lacks_exposed_ends_the_read_with_no_call();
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
    let failed = (failed.puts.len(), failed.applied.len());
    assert_eq!(
        failed,
        (0, 0),
        "a store fault of the gate read writes nothing"
    );
    let root = Key::Scope(rig.scope);
    let version = rig.row(&root).version();
    for _ in 0..16 {
        let scope = rig.scope_record(rig.scope, None, &[rig.scope, world.apart]);
        (world.store).after_get(root.clone(), peer_put(rig, Record::Scope(scope)));
    }
    let moved = world.read(&connectors, &world.connection, &read);
    let wrote = (moved.puts.len(), moved.applied.len());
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
    an_answer_that_states_no_revision_is_kept_under_the_word_none();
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
    world.store.fail_next_clock(PortErrorKind::Unavailable);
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
    let counts = (world.rig.blobs.stored().len(), world.commits().len());
    let refused = other.read_connector(&connectors, &world.lease, &world.connection, &read);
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
        "a refused blob put reaches no put log and applies no commit"
    );
    assert_eq!(
        snapshot(world.rig.observer()),
        before,
        "a refused blob put leaves every row at its version"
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
    let taken = world.read(&connectors, &world.connection, &read);
    let contended = matches!(taken.reading, Err(KernelError::Contended));
    assert!(
        contended,
        "a taken position ends the read: {:?}",
        taken.reading
    );
    let wrote = (taken.puts.len(), taken.applied.len());
    assert_eq!(wrote, (1, 0), "one blob, and no note commit applies");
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
    records.kill_after(records.commits());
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
    assert!(killed.applied.is_empty(), "no note commit applies");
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
    let others = |world: &World| {
        let rows = snapshot(world.rig.observer()).into_iter();
        let others = rows.filter(|row| row.record().key() != Key::Task(held.task));
        others.collect::<Vec<_>>()
    };
    let before = others(&fresh);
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
    assert_eq!(
        others(&fresh),
        before,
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
    let wrote = (writes.puts.len(), writes.applied.len());
    assert_eq!(wrote, (0, 0), "{row} leaves no blob and no note");
}

struct Stating(Option<&'static str>);

impl Connector for Stating {
    fn read(&self, _: &Read) -> Answer {
        let reference = Locator::new("runbooks/stated").unwrap();
        let revision = self.0.map(|text| Revision::new(text).unwrap());
        let (window, content) = (
            Window::new(at(FROM), at(TO)),
            Content::new(CONTENT.to_vec()),
        );
        let fresh = Freshness::Unstated;
        Answer::whole(reference, at(OBSERVED), fresh, window, revision, content)
    }
}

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
