use super::*;
use support::twelve::{KEYS, bundle};
use tod::serve::peer;
use tod::triage::{judgment::Rule, route::route};
use tod_core::{ports::wiring::InMemoryPorts, records::*};
use tod_core::{records::Cost, verbs::LEASE_TERM_MS};
use tod_kernel::RequestKind;

/// At `grant` the peer reads the task and its scope alone. At `report` the second run reads as many rows as the first.
#[test]
fn a_store_that_fails_under_the_rule_leaves_the_task_s_line_and_the_next_grant_ends_it() {
    let (at, sink) = (Timestamp::from_millis(1), DestinationId::new("private"));
    let (scope, sink) = (ScopeId::mint(at, 9).unwrap(), sink.unwrap());
    let (home, triage) = (CompartmentId::of(scope), SourceId::new("triage").unwrap());
    for (point, cause, behind) in [
        ("grant", ": no session is launched: Read(", 1),
        ("snapshot", ": no session is launched: Session(Read(", 1),
        ("report", " ended with no result: host", 1),
        ("finish", " ended with no result: host", 2),
    ] {
        let (family, cap) = (InMemoryPorts::new(756), Cost::from_billionths(9));
        let own = Authority::empty()
            .with_read(home)
            .with_publish(sink.clone());
        let root = Scope::new(scope, own, Budget::capped_at(cap), home, at);
        let cursor = SourceCursor::new(triage.clone(), 60_000, scope, home, at);
        let rows = Transaction::new().put(Record::Scope(root), Expect::Absent);
        let rows = rows.put(Record::SourceCursor(cursor), Expect::Absent);
        family.record_store().commit(rows).expect("the triage pair");
        let (own, peers) = (Calls::default(), Calls::default());
        let told = Arc::new(Mutex::new(Vec::<String>::new()));
        let (mut ports, lines) = (family.ports(), told.clone());
        let (inner, calls) = (ports.record_store.clone(), peers.clone());
        let records = Arc::new(Counted { inner, calls });
        let (inner, calls) = (ports.blob_store.clone(), peers.clone());
        let stores = (records as _, Arc::new(Counted { inner, calls }) as _);
        let tell = Arc::new(move |line| lines.lock().unwrap().push(line));
        let runner = Arc::new(peer::by_rule(stores, Rule { replay: None }, tell));
        let (inner, calls) = (ports.record_store, own.clone());
        ports.record_store = Arc::new(Counted { inner, calls });
        let stepper = Stepper::for_projects(ports, runner, None, Some(vec![]));
        let mut stepper = stepper.expect("a worker");
        let held = || {
            let mut events = support::events(family.record_store());
            events.retain(|event| event.status == EventStatus::Pending);
            events[0].task.expect("the held event's task")
        };
        let send = |id| {
            let sent = route(bundle(id, KEYS[0]).as_bytes()).expect("a bundle");
            family.intake().push(&triage, sent.arrival);
        };
        let mut run = |point| {
            let before = peers.count();
            for _ in 0..16 {
                let Stepped::Passed(pass) = stepper.step() else {
                    panic!("the store's scope reads");
                };
                let turn = match pass.did {
                    PassKind::Ended(cause) => return (cause, peers.count() - before),
                    PassKind::Relayed(turn) => turn.request,
                    _ => continue,
                };
                let report = || support::rows(family.record_store(), RecordKind::Operation);
                match (point, turn) {
                    ("report", RequestKind::WakeContext) => own.fail_get(report()[0].key()),
                    ("report", RequestKind::Read) => *own.key.lock().unwrap() = None,
                    ("finish", RequestKind::RequestEffect) => own.fail_get(Key::Task(held())),
                    _ => {}
                }
            }
            panic!("no run ends at {point}")
        };
        let stood = || {
            let writes = family.destination().writes(&sink);
            let repeats = writes
                .iter()
                .filter(|write| write.payload()[12..].starts_with(b"repeat"));
            (writes.len(), repeats.count(), told.lock().unwrap().len())
        };
        send("first");
        assert_eq!(run("").0, EndCause::Finished);
        peers.blob.store(point == "snapshot", Ordering::SeqCst);
        *peers.key.lock().unwrap() = (point == "grant").then_some(Key::Scope(scope));
        send("again");
        let (ended, reads) = run(point);
        assert_ne!(ended, EndCause::Finished, "{point}");
        let named = format!("task {}{cause}", held());
        assert!(told.lock().unwrap()[0].starts_with(&named), "{told:?}");
        assert_eq!(stood(), (behind, behind - 1, 1), "{point}");
        (*own.key.lock().unwrap(), *peers.key.lock().unwrap()) = (None, None);
        family.record_store().advance(LEASE_TERM_MS + 1);
        let (ended, again) = run("");
        assert_eq!(ended, EndCause::Finished);
        assert!(point != "grant" || reads == 2, "{reads} reads");
        assert!(point != "report" || reads == again, "{reads}, {again}");
        assert_eq!(stood(), (2, 1, 1), "{point}");
        support::ended(family.record_store(), 2);
    }
}
