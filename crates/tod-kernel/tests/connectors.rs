mod support;

#[path = "support/scan.rs"]
mod scan;

use std::sync::{Arc, Mutex};

use tod_core::ports::connector::{Cover, Fault, Freshness, InMemoryConnector, Read, Window};
use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction};
use tod_core::records::{
    CompartmentId, ConnectionId, ConnectionState, ConnectorName, ContentHash, Key, Locator, Note,
    NoteId, ScopeId, Timestamp,
};
use tod_core::retention::{Content, Registered, Retention, Use, Withheld};
use tod_kernel::{Connectors, HostRefusal, KernelError, Reading};

use scan::{Hit, Place, assert_none, hex, holds, terms};
use support::{Hooked, Rig, locked, snapshot};

const TOKEN: &str = "tok-5e1f";
const CONTENT: &[u8] = b"api 503 since deploy d41 tok-5e1f";
const RESOURCE: &str = "runbooks/api";
const OBSERVED: u64 = 2_000_500;
const FROM: u64 = 2_000_000;
const TO: u64 = 2_000_600;

type Puts = Vec<(CompartmentId, Vec<u8>)>;

struct Writes {
    reading: Result<Reading, KernelError>,
    puts: Puts,
    applied: Vec<Transaction>,
}

struct World {
    rig: Rig,
    lease: tod_core::verbs::Lease,
    apart: ScopeId,
    connection: ConnectionId,
    applied: Arc<Mutex<Vec<Transaction>>>,
}

impl World {
    fn new() -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        let lease = rig.leased_task("alarm");
        let apart = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        let reads = [rig.scope, apart];
        rig.put(Record::Scope(rig.scope_record(rig.scope, None, &reads)));
        let connection = connection_at(&rig, apart, ConnectionState::Admitted);
        let applied = Arc::new(Mutex::new(Vec::new()));
        let log = applied.clone();
        store.record_commits(move |commit| locked(&log).push(commit.clone()));
        Self {
            rig,
            lease,
            apart,
            connection,
            applied,
        }
    }

    fn read(&self, connectors: &Connectors, connection: &ConnectionId, read: &Read) -> Writes {
        let (puts, applied) = (self.rig.blobs.stored().len(), locked(&self.applied).len());
        let reading = (self.rig.kernel).read_connector(connectors, &self.lease, connection, read);
        Writes {
            reading,
            puts: self.rig.blobs.stored()[puts..].to_vec(),
            applied: locked(&self.applied)[applied..].to_vec(),
        }
    }

    fn fact_put(&self) -> Transaction {
        let (mut task, version) = self.rig.task(self.lease.task);
        let scope = self.rig.row(&Key::Scope(self.rig.scope)).version();
        task.read_private = true;
        let check = Transaction::new().check(Key::Scope(self.rig.scope), Expect::Version(scope));
        check.put(Record::Task(task), Expect::Version(version))
    }

    fn kept(&self, id: NoteId, body: &[u8]) -> Transaction {
        let (task, _) = self.rig.task(self.lease.task);
        let now = self.rig.observer().now().unwrap();
        let body = ContentHash::of(body);
        let mut note = Note::new(id, body, task.scope, task.compartment, now);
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

    fn scan(&self, terms: &[Vec<u8>]) -> Vec<Hit> {
        let (puts, rows) = (self.rig.blobs.stored(), snapshot(self.rig.observer()));
        scan::scan(terms, &puts, &locked(&self.applied), &rows)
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
fn answered(writes: Writes) -> (Reading, Puts, Vec<Transaction>) {
    let reading = writes.reading.expect("the read returns a reading");
    assert!(matches!(reading, Reading::Answered { .. }), "{reading:?}");
    (reading, writes.puts, writes.applied)
}

#[track_caller]
fn parts(reading: Reading) -> (Cover, Option<usize>, Option<NoteId>, Option<Withheld>) {
    let Reading::Answered {
        held,
        kept,
        withheld,
    } = reading
    else {
        panic!("an answered reading");
    };
    let answer = held.answer();
    (
        answer.cover(),
        answer.content().map(Content::len),
        kept,
        withheld,
    )
}

#[test]
fn a_lost_lease_ends_the_read_with_no_call() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let current = world.rig.kernel.claim(world.lease.task).unwrap();
    assert!(
        current.token > world.lease.token,
        "the second claim moves the token"
    );
    let before = snapshot(world.rig.observer());
    let writes = world.read(&connectors, &world.connection, &read);
    assert!(matches!(writes.reading, Err(KernelError::LeaseLost)));
    assert!(connector.reads().is_empty(), "a lost lease makes no call");
    let counts = (writes.puts.len(), writes.applied.len());
    assert_eq!(counts, (0, 0), "no blob is put and no commit applies");
    assert_eq!(
        snapshot(world.rig.observer()),
        before,
        "every row keeps its version"
    );
    assert!(!world.rig.task(world.lease.task).0.read_private);
}

#[test]
fn a_host_refusal_makes_no_call() {
    let world = World::new();
    let rig = &world.rig;
    let read = windowed(RESOURCE);
    let hidden = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let refusals = [
        (
            connection_at(rig, hidden, ConnectionState::Admitted),
            HostRefusal::Gate,
        ),
        (ConnectionId::new("absent").unwrap(), HostRefusal::Gate),
        (
            connection_at(rig, world.apart, ConnectionState::Proposed),
            HostRefusal::State,
        ),
        (
            connection_at(rig, world.apart, ConnectionState::Suspended),
            HostRefusal::State,
        ),
        (
            connection_at(rig, world.apart, ConnectionState::Revoked),
            HostRefusal::State,
        ),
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
    for (id, _) in &refusals[..5] {
        assert!(connectors.register(
            id.clone(),
            Registered::new(entries.clone(), Retention::Durable)
        ));
    }
    for (id, want) in refusals {
        let (before, fact) = (snapshot(rig.observer()), world.fact_put());
        let writes = world.read(&connectors, &id, &read);
        let refused = matches!(writes.reading, Ok(Reading::Refused(check)) if check == want);
        assert!(refused, "{id:?} ends in {want:?}: {:?}", writes.reading);
        assert!(writes.puts.is_empty(), "{id:?}: the put log gains nothing");
        if want == HostRefusal::Gate {
            assert_eq!(
                snapshot(rig.observer()),
                before,
                "{id:?}: every row keeps its version"
            );
        }
        let facts = writes.applied.iter().all(|commit| *commit == fact);
        assert!(
            facts && writes.applied.len() <= 1,
            "{id:?}: at most the gate's fact put"
        );
    }
    assert!(
        rig.task(world.lease.task).0.read_private,
        "a served gate read left its fact"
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
        let connector = connector(&read, &[(FROM + 100, b"first "), (FROM + 400, CONTENT)]);
        connector.fail(fault);
        let (connectors, fact) = (
            listed(&world.connection, &connector, Retention::Durable),
            world.fact_put(),
        );
        let (reading, puts, applied) = answered(world.read(&connectors, &world.connection, &read));
        let (held, _, kept, withheld) = parts(reading);
        assert_eq!((held, kept, withheld), (cover, None, None), "{fault:?}");
        assert_eq!(
            connector.reads(),
            std::slice::from_ref(&read),
            "{fault:?}: one request"
        );
        assert!(puts.is_empty(), "{fault:?}: no blob is put");
        let facts = applied.iter().all(|commit| *commit == fact);
        assert!(
            facts && applied.len() <= 1,
            "{fault:?}: at most the gate's fact put"
        );
    }
    let (first, second) = (
        connector(&read, &[]),
        connector(&read, &[(FROM + 100, CONTENT)]),
    );
    let mut connectors = listed(&world.connection, &first, Retention::Durable);
    let again = Registered::new(second.clone(), Retention::Transient);
    assert!(
        !connectors.register(world.connection.clone(), again),
        "a second entry is refused"
    );
    let (reading, puts, applied) = answered(world.read(&connectors, &world.connection, &read));
    let (cover, length, kept, withheld) = parts(reading);
    let complete = (Cover::Whole(Freshness::Unstated), Some(0), None);
    assert_eq!(
        (cover, length, withheld),
        complete,
        "a complete answer of no byte"
    );
    let kept = kept.expect("a complete answer is kept");
    assert_eq!(
        applied,
        [world.kept(kept, &puts[0].1)],
        "one fenced note commit"
    );
    assert_eq!(
        (puts.len(), first.reads().len(), second.reads().len()),
        (1, 1, 0)
    );
}

#[test]
fn the_ninth_answer_of_a_resource_is_returned_and_not_kept() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let mut ids = Vec::new();
    for count in 1..=9 {
        let (reading, puts, applied) = answered(world.read(&connectors, &world.connection, &read));
        let (cover, _, kept, _) = parts(reading);
        assert_eq!(cover, Cover::Whole(Freshness::Unstated), "read {count}");
        let notes = applied
            .iter()
            .flat_map(Transaction::puts)
            .filter_map(|put| match put.record() {
                Record::Note(note) => Some((note.id, put.expect())),
                _ => None,
            });
        let notes: Vec<(NoteId, Expect)> = notes.collect();
        if count == 9 {
            let ninth = (kept, puts.len(), applied.len());
            assert_eq!(
                ninth,
                (None, 0, 0),
                "the ninth answer is returned and not kept"
            );
        } else {
            let kept = kept.expect("a free position keeps the answer");
            assert_eq!(
                notes,
                [(kept, Expect::Absent)],
                "read {count} puts its note once"
            );
            ids.push(kept);
        }
    }
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8, "eight ids that differ");
    for id in ids {
        assert_eq!(
            world.rig.row(&Key::Note(id)).version(),
            1,
            "{id:?} stands at version 1"
        );
    }
}

#[test]
fn a_durable_read_keeps_the_answer_whole() {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT), (TO, b"after the window")]);
    let connectors = listed(&world.connection, &connector, Retention::Durable);
    let fact = world.fact_put();
    let (reading, puts, applied) = answered(world.read(&connectors, &world.connection, &read));
    let text = format!("{reading:?}");
    let (_, _, kept, withheld) = parts(reading);
    let kept = kept.expect("a complete durable answer is kept");
    let head =
        "tod kept read v1\nanswer\nobserved 2000500\nfreshness unstated\nwindow 2000000 2000600\n";
    let values = "reference 12 runbooks/api\nrevision 10 scripted@2\n";
    let want = [head.as_bytes(), values.as_bytes(), CONTENT].concat();
    let (task, _) = world.rig.task(world.lease.task);
    assert_eq!(
        puts,
        [(task.compartment, want.clone())],
        "one blob of the stored form"
    );
    assert_eq!(
        applied,
        [fact, world.kept(kept, &want)],
        "the fact put and the fenced note"
    );
    assert_eq!(withheld, None);
    let shown = holds(text.as_bytes(), TOKEN.as_bytes()) || text.contains(&hex(TOKEN.as_bytes()));
    assert!(
        !shown,
        "the reading's debug text shows no byte of the token: {text}"
    );
    let hits = world.scan(&terms(TOKEN.as_bytes(), CONTENT, &puts));
    let put = world.rig.blobs.stored().len() - 1;
    let stand = [
        (Place::Put(put), 0),
        (Place::Commit(locked(&world.applied).len() - 1), 3),
        (Place::Row(Key::Note(kept)), 3),
    ];
    assert_eq!(hits, stand, "the token in the blob, its hash in the note");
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
    let mut kept = Vec::new();
    for (connector, length) in [(&inside, CONTENT.len()), (&outside, 0)] {
        let connectors = listed(&world.connection, connector, Retention::ReferenceOnly);
        let (reading, puts, applied) = answered(world.read(&connectors, &world.connection, &read));
        let (cover, held, id, withheld) = parts(reading);
        let restricted = Withheld {
            declaration: Retention::ReferenceOnly,
            asked: Use::Keep,
        };
        assert_eq!(
            (cover, held, withheld),
            (
                Cover::Whole(Freshness::Unstated),
                Some(length),
                Some(restricted)
            )
        );
        assert!(
            format!("{withheld:?}").contains("ReferenceOnly"),
            "Withheld names the declaration"
        );
        let (task, _) = world.rig.task(world.lease.task);
        assert_eq!(
            puts,
            [(task.compartment, notice.clone())],
            "the notice alone, byte for byte"
        );
        let id = id.expect("the notice is kept");
        assert_eq!(
            applied.last(),
            Some(&world.kept(id, &notice)),
            "one fenced note of the notice"
        );
        kept.push(id);
        kept.sort();
        assert_eq!(
            world.citing(),
            kept,
            "one note for each read cites the connection"
        );
    }
    assert_none(&world.scan(&terms(TOKEN.as_bytes(), CONTENT, &world.rig.blobs.stored())));
}

fn a_transient_read(
    registered_as: Retention,
) -> (
    World,
    Arc<InMemoryConnector>,
    Retention,
    Transaction,
    Writes,
) {
    let world = World::new();
    let read = windowed(RESOURCE);
    let connector = connector(&read, &[(FROM + 100, CONTENT)]);
    let registered = Registered::new(connector.clone(), registered_as);
    let declared = registered.retention();
    let mut connectors = Connectors::default();
    assert!(connectors.register(world.connection.clone(), registered));
    let fact = world.fact_put();
    let writes = world.read(&connectors, &world.connection, &read);
    assert_none(&world.scan(&terms(TOKEN.as_bytes(), CONTENT, &world.rig.blobs.stored())));
    (world, connector, declared, fact, writes)
}

#[test]
fn a_transient_read_stores_nothing_of_the_reply() {
    let (world, connector, declared, fact, writes) = a_transient_read(Retention::Transient);
    assert_eq!(
        declared,
        Retention::Transient,
        "the registration reads its declaration"
    );
    let (reading, puts, applied) = answered(writes);
    let (cover, length, kept, withheld) = parts(reading);
    let restricted = Withheld {
        declaration: Retention::Transient,
        asked: Use::Keep,
    };
    assert_eq!(
        (cover, kept, withheld),
        (Cover::Whole(Freshness::Unstated), None, Some(restricted))
    );
    assert!(
        format!("{withheld:?}").contains("Transient"),
        "Withheld names the declaration"
    );
    assert!(length > Some(0), "the content holds bytes");
    assert_eq!(connector.reads().len(), 1, "one request");
    assert!(puts.is_empty(), "the read puts no blob");
    assert_eq!(applied, [fact], "the gate's put of read_private alone");
    assert!(world.citing().is_empty(), "no note cites the connection");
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
            "the matcher finds {form:?} where it stands alone"
        );
    }
    assert_eq!(hex(&[0x0a, 0xff]), "0aff", "lowercase hex of each byte");
}
