use std::collections::BTreeMap;

use tod::serve::layout::{AGENT, INPUTS, SANDBOX, SINK};
use tod::serve::run::{Stepped, Woke};
use tod::stores::RECORDS;
use tod::triage::judgment::investigation_wait;
use tod_core::ports::destination::Destination;
use tod_core::records::{CancelRule, Operation, OperationState, Trigger, Wait};
use tod_core::verbs::LEASE_TERM_MS;
use tod_destination_file::FileDestination;
use tod_kernel::{PassKind, RequestKind};

use super::*;
use crate::refused_root::kept_files::{Laid, files};
use crate::support::twelve::{HELD, KEYS, held, judgments, stands, twelve, unstarted};

const TORN: &[u8] = br#"{"key":"#;

fn tear(sink: &Path) {
    let mut torn = File::options().append(true).open(sink).expect("the sink");
    torn.write_all(TORN).expect("a torn line");
}

impl Service {
    /// Four bundles: the first report ends, a pause at its judgment leaves the second `Intended`, and a torn line at the
    /// sink's end leaves the last two `Dispatched`.
    fn cut(&self, rule: bool) {
        let (layout, clock) = (self.case.layout(), self.clock.clone());
        let (ended, mut sent) = (Arc::new(AtomicUsize::new(0)), 0);
        let seen = Arc::clone(&ended);
        let ahead = [RequestKind::ProviderCall, RequestKind::Read][usize::from(rule)];
        let sink = layout.data().join(SINK);
        let paused = move |at| {
            let records = support::open_records(&layout, &clock);
            let (_, mut scope) = configured::registered(&records, "triage");
            scope.paused_at = at;
            put(&records, Record::Scope(scope));
        };
        let stops = support::stops(move |stop| {
            let Stop::Stepped(Stepped::Passed(pass)) = stop else {
                return;
            };
            match (&pass.did, ended.load(Ordering::SeqCst)) {
                (PassKind::Ended(_), _) => _ = ended.fetch_add(1, Ordering::SeqCst),
                (PassKind::Relayed(turn), 1) if turn.request == ahead => {
                    paused(Some(Timestamp::from_millis(START)));
                }
                (PassKind::Relayed(turn), 1) if turn.request == RequestKind::RequestEffect => {
                    paused(None);
                }
                (PassKind::Relayed(turn), 2) if turn.request == ahead => tear(&sink),
                _ => {}
            }
        });
        let host = |keys: &Keys| {
            let door = Door::new(keys);
            let wait = move |_| {
                if seen.load(Ordering::SeqCst) < sent {
                    std::thread::yield_now();
                } else if sent == 4 {
                    return Woke::Done;
                } else {
                    sent += 1;
                    accept(&door, LANDED, &bundle(&sent.to_string(), sent as u64));
                }
                Woke::Again
            };
            (Box::new(wait) as _, stops)
        };
        self.road([!rule, rule], None, |_, own| own, host);
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_root_changes_hands_with_a_finished_an_intended_and_two_dispatched_reports() {
    use OperationState::{Confirmed, Dispatched, Intended};
    let keyed = |text: String| (verdicts(std::slice::from_ref(&text)).remove(0).1, text);
    for rule in [false, true] {
        let service = Service::new("rule-hands");
        service.cut(rule);
        let sink = service.case.layout().data().join(SINK);
        assert!(std::fs::read(&sink).expect("the sink").ends_with(TORN));
        assert_eq!(word_lines(&service, "check").0, Some(0));
        let ports = support::operator_ports(&service.case.layout(), &service.clock);
        let rows = support::rows(&*ports.record_store, RecordKind::Operation).into_iter();
        let read = |row| {
            let Record::Operation(row) = row else {
                panic!("{row:?} under an operation's key");
            };
            let bytes = ports.blob_store.get(row.compartment, &row.payload_hash);
            let text = String::from_utf8(bytes.expect("a read").expect("the judgment"));
            let (key, text) = keyed(text.expect("UTF-8"));
            (key, (row, text))
        };
        let stood: BTreeMap<String, (Operation, String)> = rows.map(read).collect();
        let states: Vec<_> = stood.values().map(|(row, _)| row.state).collect();
        assert_eq!(states, [Confirmed, Intended, Dispatched, Dispatched]);
        FileDestination::repair(&sink).expect("the torn line is cut");
        let (written, (third, text)) = (FileDestination::open(&sink), &stood["3"]);
        let written = written.expect("the sink").deliver(third, text.as_bytes());
        written.expect("a send whose receipt no row holds");
        drop(ports);
        tear(&sink);
        let layout = service.case.layout();
        let own = [layout.tod().join(AGENT), layout.data().join(SANDBOX)];
        for dir in own.iter().filter(|_| !rule) {
            std::fs::write(dir.join("own"), "own").expect("a file of the agent's");
        }
        let kept = || own.each_ref().map(|dir| files(dir));
        let agents = (!rule).then(kept);
        assert_eq!(word_lines(&service, "check").0, Some(0));
        service.clock.advance(LEASE_TERM_MS + 1);
        let later = [("again", 2), ("fresh", 5)].map(|(id, seed)| (LANDED, bundle(id, seed)));
        let later = vec![posts(&later)];
        let host = |keys: &Keys| (configured::wait(keys, later), support::no_stops());
        service.road([rule, !rule], None, |_, own| own, host);
        assert_eq!((!rule).then(kept), agents);
        let by_key = |(id, text): (String, String)| (keyed(text.clone()).0, (id, text));
        let lines = support::lines(&layout).into_iter().map(by_key);
        let lines: BTreeMap<_, _> = lines.collect();
        assert_eq!([service.lines().len(), lines.len()], [6, 6]);
        let id = |key: &str| support::hex(stood[key].0.id.as_bytes());
        for (key, (_, text)) in &stood {
            assert_eq!(lines[key], (id(key), text.clone()));
        }
        let again: Value = serde_json::from_str(&lines["again"].1).expect("a judgment");
        assert_eq!(again["verdict"], "repeat");
        assert_eq!(again["repeats"]["operation"], id("2"));
        for (key, seed, rule) in [("2", 2, rule), ("4", 4, rule), ("fresh", 5, !rule)] {
            let own = format!(r#""suspected_cause":null,"by":"rule","replay":"run {seed}"}}"#);
            let landed = r#""suspected_cause":"a guess"}"#;
            assert!(lines[key].1.ends_with(if rule { &own } else { landed }));
        }
        support::ended(&service.records(), 6);
        assert_eq!(word_lines(&service, "check").0, Some(0));
        service.finish();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_rule_judges_as_the_course_does_with_an_agent_that_answers_new() {
    let sent = twelve([FIRST, SECOND]);
    let [landed, ruled, both] = [[true, false], [false, true], [true, true]].map(|by| {
        let [agent, rule] = by;
        let service = Service::new("rule-twelve");
        let ahead = posts(&[(FIRST, HELD.to_owned())]);
        let phases = vec![ahead, posts(&sent[..5]), posts(&sent[5..])];
        let host = |keys: &Keys| (configured::wait(keys, phases), support::no_stops());
        let counts = service.road(by, Some(BOTH), |_, own| own, host);
        assert_eq!(counts, if rule { [0; 3] } else { [12, 5, 5] });
        let (records, layout) = (service.records(), service.case.layout());
        if rule && agent {
            assert_eq!(support::rows(&records, RecordKind::Spend), []);
            let own = [layout.tod().join(AGENT), layout.data().join(SANDBOX)];
            assert!(own.iter().all(|dir| dir.is_dir()), "{own:?}");
        } else if rule {
            unstarted(&records, &layout);
        }
        held(&records, &held_key(ALPHA, "item"));
        let judged = judgments(&records, &layout);
        drop(records);
        service.finish();
        judged
    });
    stands(&ruled);
    assert_eq!(both, ruled);
    let cited = r#""home":"acme/beta","cited":["acme/alpha","acme/beta"]}"#;
    assert!(ruled["10"].ends_with(cited), "{}", ruled["10"]);
    assert_eq!(landed.len(), 12);
    for (key, course) in landed {
        let first = key.parse().ok().and_then(|at: usize| KEYS.get(at));
        let expected = first.map_or(course.clone(), |(_, seed, _)| {
            let course = course.replace(r#""a guess""#, "null");
            let course = course.strip_suffix('}').expect("an object");
            format!(r#"{course},"by":"rule","replay":"run {seed}"}}"#)
        });
        assert_eq!(ruled[&key], expected);
    }
}

#[test]
fn a_task_whose_investigation_s_wait_completed_alone_reaches_the_launch() {
    let service = Service::new("rule-picks");
    let (layout, clock) = (service.case.layout(), service.clock.clone());
    let laid = Arc::new(Mutex::new(None));
    let lay = Arc::clone(&laid);
    let stops = support::stops(move |stop| {
        let Stop::Stepped(Stepped::Passed(pass)) = stop else {
            return;
        };
        let mut laid = lay.lock().expect("the laid wait's task");
        if pass.did != PassKind::Claimed || laid.is_some() {
            return;
        }
        let records = support::open_records(&layout, &clock);
        let task = support::tasks(&records).remove(0);
        let id = investigation_wait(&task).expect("an id");
        let (on, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let (at, home) = (task.created_at, task.compartment);
        let mut wait = Wait::new(id, task.id, on, at, rule, task.scope, home, at);
        wait.state = WaitState::Completed;
        put(&records, Record::Wait(wait));
        *laid = Some(task.id);
    });
    let launch = |_, own| configured::child("fixed")(own);
    let phases = [("picked", 1), ("ruled", 2)];
    let phases = phases.map(|(id, seed)| posts(&[(LANDED, bundle(id, seed))]));
    let host = |keys: &Keys| (configured::wait(keys, phases.into()), stops);
    assert_eq!(service.road([true, true], None, launch, host), [1, 0, 0]);
    let picked = laid.lock().expect("the laid wait's task").expect("a task");
    let inputs = service.case.layout().tod().join(AGENT).join(INPUTS);
    let handed = support::listing(&inputs).into_iter().map(|(name, _)| name);
    assert_eq!(handed.collect::<Vec<_>>(), [picked.to_string()]);
    assert_eq!(verdicts(&service.lines()), pairs(&[("new", "ruled")]));
    support::ended(&service.records(), 2);
    service.finish();
}

#[test]
fn an_open_wait_ends_a_start_by_the_rule_alone_and_is_carried_by_both() {
    let service = Service::new("rule-open-wait");
    let posted = vec![posts(&[(LANDED, bundle("parked", 1))])];
    let (case, clock, names) = (&service.case, &service.clock, configured::names());
    configured::served(case, clock, "quiet", names, posted).finish();
    let wait = || {
        let rows = support::rows(&service.records(), RecordKind::Wait);
        let [Record::Wait(wait)] = &rows[..] else {
            panic!("one wait: {rows:?}");
        };
        (wait.task, wait.state)
    };
    let task = wait().0;
    assert_eq!(wait(), (task, WaitState::Open));
    let layout = case.layout();
    tear(&layout.data().join(SINK));
    let line = format!(
        "stores: {}: task {task} holds an open wait, which TOD_TRIAGE=rule does not carry: the root goes on with the agent until that wait has ended",
        layout.data().join(RECORDS).display()
    );
    let alone = || {
        let names = support::by_rule(None, None);
        crate::root::started(case, names, support::no_stops(), vec![])
    };
    Laid::of(case).refuses_in_process(case, &line, alone);
    let later = clock.clone();
    let past: Phase<'static> = Box::new(move |_| later.advance(600_001));
    configured::served(case, clock, "fixed", configured::both(), vec![past]).finish();
    assert_eq!(wait(), (task, WaitState::TimedOut));
    service.finish();
}
