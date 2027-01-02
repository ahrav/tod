use std::process::Command;

use tod::serve::layout::SINK;
use tod::serve::run::Woke;
use tod_core::ports::destination::Destination;
use tod_core::records::{Operation, OperationState};
use tod_core::verbs::LEASE_TERM_MS;
use tod_destination_file::FileDestination;
use tod_kernel::{PassKind, RequestKind};

use super::*;

impl Service {
    fn judged(&self, rule: bool, projects: Option<&str>, phases: Vec<Phase<'static>>) {
        if !rule {
            self.sessions(projects, |_, own| own, phases);
            return;
        }
        let names = support::by_rule(projects, Some("run {seed}"));
        configured::served(&self.case, &self.clock, "fixed", names, phases).finish();
    }

    /// Three bundles: one report ends, a pause at its judgment leaves the next `Intended`, and a torn line at
    /// the sink's end leaves the last `Dispatched`.
    fn cut(&self, rule: bool) {
        let (keys, root) = (support::keys(), self.case.root());
        let (client, door) = (Client::new(&keys), Door::new(&keys));
        let (ended, mut seed) = (Arc::new(AtomicUsize::new(0)), 0);
        let (seen, layout) = (Arc::clone(&ended), self.case.layout());
        let wait = Box::new(move |_| {
            if seen.load(Ordering::SeqCst) < seed {
                std::thread::yield_now();
            } else if seed == 3 {
                return Woke::Done;
            } else {
                seed += 1;
                accept(&door, LANDED, &bundle(&seed.to_string(), seed as u64));
            }
            Woke::Again
        });
        let (clock, ahead) = (
            self.clock.clone(),
            [RequestKind::ProviderCall, RequestKind::Read],
        );
        let ahead = ahead[usize::from(rule)];
        let paused = move |at| {
            let records = support::open_records(&layout, &clock);
            let (_, mut scope) = configured::registered(&records, "triage");
            scope.paused_at = at;
            put(&records, Record::Scope(scope));
        };
        let sink = self.case.layout().data().join(SINK);
        let stops = support::stops(move |stop| {
            let Stop::Stepped(tod::serve::run::Stepped::Passed(pass)) = stop else {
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
                (PassKind::Relayed(turn), 2) if turn.request == ahead => {
                    let mut torn = File::options().append(true).open(&sink).expect("the sink");
                    torn.write_all(br#"{"key":"#).expect("a torn line");
                }
                _ => {}
            }
        });
        let mut names = support::by_rule(None, Some("run {seed}"));
        if !rule {
            names = configured::names();
            names[0] = Some(program(root).into());
            names[1] = Some(agent::pairs().join(" ").into());
            names[6] = Some("1000000".into());
        }
        let mut host = support::host(&self.clock, wait, stops);
        host.on_launch = Arc::new(|own| own.env(VARIABLE, "1"));
        assert_eq!(configured::entry(root, host, &client.program(), names), 0);
        client.finish();
    }

    fn checked(&self) {
        let mut check = Command::new(env!("CARGO_BIN_EXE_tod"));
        check.arg("check").arg(self.case.layout().data());
        let ran = support::ran_with(check, "check", "");
        assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_root_changes_hands_with_a_finished_an_intended_and_a_dispatched_report() {
    for rule in [false, true] {
        let service = Service::new("rule-hands");
        service.cut(rule);
        service.checked();
        let ports = support::operator_ports(&service.case.layout(), &service.clock);
        let rows = support::rows(&*ports.record_store, RecordKind::Operation).into_iter();
        let stood = |state| {
            let own = |row: Record| match row {
                Record::Operation(row) => Some(row).filter(|row: &Operation| row.state == state),
                _ => None,
            };
            let row = rows.clone().find_map(own).expect("a report in the state");
            let bytes = ports.blob_store.get(row.compartment, &row.payload_hash);
            (row, bytes.expect("a read").expect("the judgment"))
        };
        let (_, intended) = stood(OperationState::Intended);
        let (row, sent) = stood(OperationState::Dispatched);
        let sink = service.case.layout().data().join(SINK);
        FileDestination::repair(&sink).expect("the torn line is cut");
        let sink = FileDestination::open(&sink).expect("the sink");
        sink.deliver(&row, &sent)
            .expect("a send whose receipt no row holds");
        drop((sink, ports));
        service.checked();
        let before = service.lines();
        service.clock.advance(LEASE_TERM_MS + 1);
        service.judged(!rule, None, vec![posts(&[(LANDED, bundle("again", 2))])]);
        let (intended, sent) = [intended, sent]
            .map(|text| String::from_utf8(text).expect("UTF-8"))
            .into();
        let after = service.lines();
        assert_eq!((&after[..2], &before[1]), (&before[..], &sent));
        assert_eq!((after.len(), &after[2]), (4, &intended));
        assert_eq!(intended.contains(r#","by":"rule","replay":"run 2"}"#), rule);
        assert_eq!(
            verdicts(&after)[3],
            ("repeat".to_owned(), "again".to_owned())
        );
        support::ended(&service.records(), 4);
        service.checked();
        service.finish();
    }
}

/// Each judgment by its delivery's key, with the key of the delivery whose report it names in the place of the
/// ids that a root mints, and with the members `suspected_cause`, `by` and `replay` beside it.
fn table(service: &Service) -> Vec<(String, Value, [Option<Value>; 3])> {
    let sink = std::fs::read_to_string(service.case.layout().data().join(SINK));
    let read = |line: &str| serde_json::from_str::<Value>(line).expect("an object");
    let ids: Vec<_> = sink
        .expect("the sink")
        .lines()
        .map(|line| read(line)["key"].clone())
        .collect();
    let lines: Vec<_> = service.lines().iter().map(|line| read(line)).collect();
    let keyed = |line: &Value| line["delivery"]["key"].to_string();
    let row = |line: &Value| {
        let mut own = line.clone();
        own["delivery"]["event"].take();
        if let Some(cited) = own.get_mut("repeats") {
            let at = ids.iter().position(|id| *id == cited["operation"]);
            cited["operation"] = keyed(&lines[at.expect("a line of the sink")]).into();
        }
        let members = own.as_object_mut().expect("an object");
        let apart = ["suspected_cause", "by", "replay"].map(|name| members.remove(name));
        (keyed(line), own, apart)
    };
    let mut rows: Vec<_> = lines.iter().map(row).collect();
    rows.sort_by(|one, other| one.0.cmp(&other.0));
    rows
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_rule_judges_as_the_course_does_with_an_agent_that_answers_new() {
    const FIRSTS: [(&str, u64); 5] = [(FIRST, 1), (SECOND, 2), (FIRST, 3), (SECOND, 4), (FIRST, 5)];
    for projects in [Some(BOTH), None] {
        let path = |own| projects.map_or(LANDED, |_| own);
        let sent = |id: &str, (own, seed)| (path(own), bundle(&format!("{id}-{seed}"), seed));
        let first: Vec<_> = FIRSTS.map(|row| sent("new", row)).into();
        let mut again: Vec<_> = FIRSTS.map(|row| sent("again", row)).into();
        again.push(sent("other", (SECOND, 1)));
        again.push((path(FIRST), envelope("dst", "empty", "null")));
        let roads = [false, true].map(|rule| {
            let service = Service::new("rule-twelve");
            service.judged(rule, projects, vec![posts(&first), posts(&again)]);
            let (rows, lines) = (table(&service), service.lines());
            let last = |line: &String| line.ends_with(r#","by":"rule","replay":"run 5"}"#);
            assert_eq!(lines.iter().any(last), rule, "the last two members");
            service.finish();
            rows
        });
        let mut counts = [0; 3];
        for ((_, course, cause), (_, own, by)) in roads[0].iter().zip(&roads[1]) {
            assert_eq!(course, own);
            let words = ["new", "repeat", "quiet"];
            let at = words
                .iter()
                .position(|word| own["verdict"] == *word)
                .expect("a verdict");
            counts[at] += 1;
            let run = Value::from(format!("run {}", own["observed"]["seed"]));
            let guess = [Some("a guess".into()), None, None];
            let ruled = [Some(Value::Null), Some("rule".into()), Some(run)];
            let expected = if at == 0 {
                [guess, ruled]
            } else {
                [[None, None, None], [None, None, None]]
            };
            assert_eq!([cause, by], expected.each_ref(), "{own}");
        }
        assert_eq!(
            (counts, roads.map(|rows| rows.len())),
            ([5, 6, 1], [12, 12])
        );
    }
}
