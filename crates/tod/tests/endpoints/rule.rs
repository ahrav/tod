use super::*;
use tod::serve::peer;
use tod::triage::judgment::Rule;
use tod::triage::route::route;
use tod_core::records::Cost;
use tod_core::verbs::LEASE_TERM_MS;
use tod_kernel::RequestKind;

#[test]
fn a_store_that_fails_under_the_rule_leaves_the_task_s_line_and_the_next_grant_ends_it() {
    for (point, cause, behind) in [
        ("grant", ": no session is launched: Read(", 1),
        ("snapshot", ": no session is launched: Session(Read(", 1),
        ("report", " ended with no result: host", 1),
        ("finish", " ended with no result: host", 2),
    ] {
        let (case, clock) = (Case::new("endpoints-rule"), StoreClock::at(START));
        let (rule, stops) = (Rule { replay: None }, support::no_stops());
        let mut args = tod::serve::args::parse(support::line()).expect("the line");
        args.rule = Some((Cost::from_billionths(9), rule.clone()));
        let stand_in = support::StandIn::serving(&support::keys());
        let (reads, fns) = (support::reads(&stand_in), support::fns());
        let wired = wire::wire(&args, case.root(), &clock.host(), &stops, reads, fns);
        let wired = wired.expect("the root wires");
        let records: Arc<dyn RecordStore> = wired.opened.records.clone();
        let (own, peers) = (Calls::default(), Calls::default());
        let counted = |calls: &Calls| {
            let (inner, calls) = (records.clone(), calls.clone());
            Arc::new(Counted { inner, calls })
        };
        let (inner, calls) = (
            wired.opened.blobs.clone() as Arc<dyn BlobStore>,
            peers.clone(),
        );
        let (blobs, told) = (Counted { inner, calls }, Arc::new(Mutex::new(vec![])));
        let lines = told.clone();
        let tell = Arc::new(move |line| lines.lock().expect("the lines").push(line));
        let runner = peer::by_rule((counted(&peers), Arc::new(blobs)), rule, tell);
        let (host, entropy) = (wired.clock.clone(), wired.entropy.clone());
        let mut ports = wire::service_ports(&wired.opened, &wired.fixed, host, entropy);
        ports.record_store = counted(&own);
        let stepper = Stepper::for_projects(ports, Arc::new(runner), None, Some(vec![]));
        let mut stepper = stepper.expect("a worker");
        let held = || {
            let mut events = support::events(&*records);
            events.retain(|event| event.status == EventStatus::Pending);
            events[0].task.expect("the held event's task")
        };
        let mut run = |id: Option<&str>, point: &str| {
            if let Some(id) = id {
                let body = r#"{"build":"b","seed":1,"invariant":"i","artifacts":[]}"#;
                let body = format!(r#"{{"v":1,"feed":"dst","id":"{id}","body":{body}}}"#);
                let sent = route(body.as_bytes()).expect("a bundle");
                let appended = wired.producer.append(&sent.source.id(), &sent.arrival);
                appended.expect("a delivery");
            }
            for _ in 0..16 {
                let Stepped::Passed(pass) = stepper.step() else {
                    panic!("the store's scope reads");
                };
                let turn = match pass.did {
                    PassKind::Ended(cause) => return cause,
                    PassKind::Relayed(turn) => turn.request,
                    _ => continue,
                };
                let report = || support::rows(&*records, RecordKind::Operation)[0].key();
                match (point, turn) {
                    ("report", RequestKind::WakeContext) => own.fail_get(report()),
                    ("report", RequestKind::Read) => *own.key.lock().unwrap() = None,
                    ("finish", RequestKind::RequestEffect) => own.fail_get(Key::Task(held())),
                    _ => {}
                }
            }
            panic!("no run ends at {point}")
        };
        let stood = || {
            let sink = std::fs::read_to_string(case.layout().data().join(SINK));
            let (sink, repeat) = (sink.expect("the sink"), br#"{"verdict":"repeat""#);
            let repeats = sink.matches(&support::hex(repeat)).count();
            (sink.lines().count(), repeats, told.lock().unwrap().len())
        };
        assert_eq!(run(Some("first"), ""), EndCause::Finished);
        peers.blob.store(point == "snapshot", Ordering::SeqCst);
        let scope = support::events(&*records)[0].scope;
        *peers.key.lock().unwrap() = (point == "grant").then_some(Key::Scope(scope));
        assert_ne!(run(Some("again"), point), EndCause::Finished, "{point}");
        let named = format!("task {}{cause}", held());
        assert!(told.lock().unwrap()[0].starts_with(&named), "{told:?}");
        assert_eq!(stood(), (behind, behind - 1, 1), "{point}");
        (*own.key.lock().unwrap(), *peers.key.lock().unwrap()) = (None, None);
        clock.advance(LEASE_TERM_MS + 1);
        assert_eq!(run(None, ""), EndCause::Finished);
        assert_eq!(stood(), (2, 1, 1), "{point}");
        support::ended(&*records, 2);
        drop((stepper, records, wired));
        case.finish();
    }
}

/// Each `submit` of `peer::by_rule` runs `granted` ahead of `snapshot` and reads the task's rows anew.
#[test]
fn each_run_by_the_rule_reads_the_authority_and_then_the_task_s_rows() {
    use tod_core::ports::{blob_store::InMemoryBlobStore, runner::Runner};
    use tod_core::{ports::record_store::InMemoryRecordStore, records::*};
    let (at, seen) = (Timestamp::from_millis(START), Calls::default());
    let (id, scope) = (TaskId::mint(at, 7).unwrap(), ScopeId::mint(at, 1).unwrap());
    let (home, sink) = (CompartmentId::of(scope), DestinationId::new("private"));
    let (own, cap) = (Authority::empty().with_read(home), Cost::from_billionths(9));
    let (own, cap) = (own.with_publish(sink.unwrap()), Budget::capped_at(cap));
    let row = Record::Scope(Scope::new(scope, own, cap, home, at));
    let task = Record::Task(Task::new(id, Serves::Goal, scope, home, at));
    let rows = Transaction::new().put(row, Expect::Absent);
    let inner: Arc<dyn RecordStore> = Arc::new(InMemoryRecordStore::new());
    inner.commit(rows.put(task, Expect::Absent)).unwrap();
    let (calls, blobs) = (seen.clone(), Arc::new(InMemoryBlobStore::new()));
    let stores = (Arc::new(Counted { inner, calls }) as _, blobs as _);
    let runner = peer::by_rule(stores, Rule { replay: None }, Arc::new(|_| {}));
    let reads = |draw| {
        let run = CorrelationId::mint(at, draw).unwrap();
        runner.submit(run, id).map(|_| seen.count())
    };
    let first = reads(8).unwrap();
    assert_eq!(reads(9), Ok(2 * first), "the second run's reads");
    seen.fail_get(Key::Scope(scope));
    assert_eq!(reads(10), Ok(2 * first + 2));
}
