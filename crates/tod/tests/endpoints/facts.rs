use super::ep_13_reports_complete_lines::{listed, unheld};
use super::*;
use tod_core::ports::destination::Destination;
use tod_core::records::{
    Cost, DestinationId, EffectKind, Operation, OperationId, PayloadRef, RunId, ScopeId, Serves,
    TraceEntry, TraceId, TraceKind,
};
use tod_destination_file::FileDestination;

const NULLS: &str = r#"{"key":null,"at_ms":null,"cost_billionths":null}"#;

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn scope() -> ScopeId {
    ScopeId::mint(at(START), 1).expect("an id")
}

fn task(draw: u128) -> TaskId {
    TaskId::mint(at(START), draw).expect("an id")
}

fn operation(task: TaskId, created: u64) -> Operation {
    let (scope, compartment) = (scope(), CompartmentId::of(scope()));
    let kind = EffectKind::new("report").expect("a label");
    let to = DestinationId::new("private").expect("a name");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &to);
    let hash = ContentHash::of(b"a report");
    Operation::new(id, task, hash, to, scope, compartment, at(created))
}

fn entry(draw: u128, task: TaskId, run: u128, kind: &str, cost: u64) -> Record {
    let id = TraceId::mint(at(START), draw).expect("an id");
    let run = RunId::mint(at(START), run).expect("an id");
    let kind = TraceKind::new(kind).expect("a label");
    let (payload, cost) = (
        PayloadRef::Stored(ContentHash::of(b"x")),
        Cost::from_billionths(cost),
    );
    let compartment = CompartmentId::of(scope());
    let made = at(START + 1);
    let entry = TraceEntry::new(
        id,
        task,
        run,
        kind,
        payload,
        cost,
        scope(),
        compartment,
        made,
    );
    Record::TraceEntry(entry)
}

fn put(records: &dyn RecordStore, rows: impl IntoIterator<Item = Record>) {
    let rows = rows.into_iter();
    let rows = rows.fold(Transaction::new(), |rows, row| {
        rows.put(row, Expect::Absent)
    });
    records.commit(rows).expect("the case's rows");
}

fn delivered(sink: &Path, operations: &[&Operation]) -> Vec<Vec<u8>> {
    let file = FileDestination::open(sink).expect("the sink");
    for operation in operations {
        file.deliver(operation, b"a report").expect("a line");
    }
    lines(sink)
}

fn lines(sink: &Path) -> Vec<Vec<u8>> {
    let bytes = std::fs::read(sink).expect("the sink");
    let lines = bytes.split_inclusive(|byte| *byte == b'\n');
    lines
        .map(|line| line.strip_suffix(b"\n").expect("a line end").to_vec())
        .collect()
}

fn key(operation: &Operation) -> String {
    support::hex(operation.id.as_bytes())
}

fn fact(operation: &Operation, created: u64, cost: u64) -> String {
    let key = key(operation);
    format!(r#"{{"key":"{key}","at_ms":{created},"cost_billionths":{cost}}}"#)
}

#[test]
fn each_line_s_fact_holds_its_operation_s_time_and_its_task_s_cost_at_the_read() {
    let case = Case::new("ep-13-facts");
    let (layout, clock) = (case.layout(), StoreClock::at(START));
    settle(&case);
    let (older, newer) = (START - 5_000, START - 3_000);
    let mut tasks = [task(2), task(3)];
    tasks.sort_by_key(|task| std::cmp::Reverse(operation(*task, 0).id));
    let [twice, once] = tasks;
    let (first, second) = (operation(twice, newer), operation(once, older));
    let records = support::open_records(&layout, &clock);
    let rows = [
        Record::Operation(first.clone()),
        Record::Operation(second.clone()),
        entry(10, twice, 20, "request", 0),
        entry(11, twice, 20, "output", 100),
        entry(12, twice, 20, "fault", 7),
        entry(13, twice, 21, "output", 2_000),
        entry(14, once, 22, "output", 30),
        entry(15, task(4), 23, "output", 500_000),
    ];
    put(&records, rows);
    let lines = delivered(&layout.data().join(SINK), &[&first, &second]);
    let lines: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();

    let keys = support::keys();
    let stand_in = support::StandIn::serving(&keys);
    let client = support::client(&keys, true);
    let up = Up::start(case.root(), "up", &stand_in);
    let read = || support::parts(&up.exchange(&client, &get("/v1/reports"))).2;
    let other = fact(&second, older, 30);
    let expected = listed(&lines, &[&fact(&first, newer, 2_107), &other]);
    assert_eq!(
        read(),
        expected,
        "both runs, the fault and no other task's cost"
    );
    put(&records, [entry(16, twice, 21, "output", 1)]);
    let expected = listed(&lines, &[&fact(&first, newer, 2_108), &other]);
    assert_eq!(read(), expected, "one entry later");
    drop(records);
    assert_eq!(up.finish().status.code(), Some(0));
    case.finish();
}

#[test]
fn a_line_with_no_row_or_no_readable_id_gives_nulls_and_a_failed_store_read_gives_503() {
    let case = Case::new("ep-13-facts-failed");
    let clock = StoreClock::at(START);
    let served = Served::new(&case, &clock, quiet());
    let (paid, free, absent) = (
        operation(task(2), START - 2),
        operation(task(3), START - 1),
        operation(task(4), START),
    );
    let records = served.opened.as_ref().expect("the stores").records.clone();
    let rows = [
        Record::Operation(paid.clone()),
        Record::Operation(free.clone()),
        entry(10, task(2), 20, "output", 9),
    ];
    put(&*records, rows);
    let held = key(&paid);
    let foreign = [
        r#"{"key":7}"#.to_owned(),
        format!(r#"{{"key":"{}","later":1}}"#, held.to_uppercase()),
        format!(r#"{{"key":"{held}0","later":1}}"#),
        format!(r#"{{"key":"{}","later":1}}"#, &held[..62]),
        format!(r#"{{ "key" : "{held}", "later" : 1 }}"#),
    ];
    let sink = served.layout.data().join(SINK);
    delivered(&sink, &[&paid]);
    let mut writer = std::fs::OpenOptions::new()
        .append(true)
        .open(&sink)
        .expect("the sink");
    for line in &foreign {
        writeln!(writer, "{line}").expect("a foreign line");
    }
    let lines = delivered(&sink, &[&absent, &free]);
    let lines: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
    let paid_fact = fact(&paid, START - 2, 9);
    let mut facts = vec![paid_fact.as_str()];
    facts.extend(foreign.iter().map(|_| NULLS));
    let (absent, free) = (unheld(&absent), fact(&free, START - 1, 0));
    facts.extend([absent.as_str(), &free]);
    let expected = listed(&lines, &facts);
    let read = || served.exchange(&get("/v1/reports"));
    assert_eq!(support::parts(&read()).2, expected);
    served.calls.fail_scan();
    assert_eq!(read(), support::UNAVAILABLE, "a failed scan");
    assert_eq!(support::parts(&read()).2, expected, "behind the scan");
    served.calls.fail_get(Key::Operation(paid.id));
    assert_eq!(read(), support::UNAVAILABLE, "a failed row read");
    drop(records);
    served.close();
    case.finish();
}
