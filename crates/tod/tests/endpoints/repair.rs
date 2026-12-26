use super::facts::{at, operation, scope, task};
use super::*;
use tod::stores;
use tod_core::ports::destination::Destination;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Authority, Budget, Cost, EffectKind, Operation, OperationId, OperationState, Receipt, Scope,
    Serves, Task, WorkerId,
};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS};
use tod_destination_file::FileDestination;
use tod_kernel::Kernel;

const TORN: &str = "torn";
const JUDGED: u128 = 6;

fn sent(kind: &str) -> Operation {
    operation(kind, task(JUDGED), START)
}

fn kernel(mut ports: Ports, destination: Arc<dyn Destination>, worker: u128) -> Kernel {
    ports.destination = destination;
    Kernel::new(ports, WorkerId::mint(at(START), worker).expect("an id"))
}

struct StopsInsideTheAppend {
    file: Arc<FileDestination>,
    sink: PathBuf,
}

impl Destination for StopsInsideTheAppend {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        self.file.deliver(operation, payload).expect("a whole line");
        let sink = std::fs::OpenOptions::new().write(true).open(&self.sink);
        let sink = sink.expect("the sink");
        let whole = sink.metadata().expect("the sink's length").len();
        sink.set_len(whole - 30).expect("the line's first part");
        park(TORN)
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.file.lookup(operation)
    }
}

#[test]
fn child() {
    let Some((role, _)) = support::role() else {
        return;
    };
    assert_eq!(role, TORN);
    let root = std::env::current_dir().expect("the child's working directory");
    let wired = support::wired_with(&root, &StoreClock::at(START), &support::keys());
    let (opened, clock, entropy) = (&wired.opened, wired.clock.clone(), wired.entropy.clone());
    let compartment = CompartmentId::of(scope());
    let authority = Authority::empty()
        .with_read(compartment)
        .with_publish(sent(TORN).destination);
    let budget = Budget::capped_at(Cost::from_billionths(0));
    let publisher = Scope::new(scope(), authority, budget, compartment, at(START));
    let judged = Task::new(task(JUDGED), Serves::Goal, scope(), compartment, at(START));
    let rows = Transaction::new()
        .put(Record::Scope(publisher), Expect::Absent)
        .put(Record::Task(judged), Expect::Absent);
    opened.records.commit(rows).expect("the case's rows");
    let ports = wire::service_ports(opened, &wired.fixed, clock, entropy);
    let stopping = StopsInsideTheAppend {
        file: opened.sink.clone(),
        sink: wired.layout.data().join(SINK),
    };
    let whole = kernel(ports.clone(), opened.sink.clone(), 3);
    let stopping = kernel(ports, Arc::new(stopping), 3);
    let lease = whole.claim(task(JUDGED)).expect("the task's lease");
    for (kernel, kind) in [(whole, "report"), (stopping, TORN)] {
        let row = sent(kind);
        let label = EffectKind::new(kind).expect("a label");
        let request = EffectRequest::new(label, row.destination, b"a report".to_vec());
        assert_eq!(kernel.request_effect(&lease, request), Ok(row.id));
        let answer = kernel.dispatch(&lease, row.id);
        assert_eq!(answer, Ok(OperationState::Confirmed), "{kind}");
    }
}

fn stored(records: &dyn RecordStore, id: OperationId) -> (OperationState, Option<Receipt>) {
    let row = records.get(&Key::Operation(id)).expect("a read");
    match row.expect("the operation's row").into_record() {
        Record::Operation(operation) => (operation.state, operation.receipt),
        other => panic!("{other:?} under an operation key"),
    }
}

#[test]
fn a_start_behind_a_kill_inside_the_append_serves_the_sink_and_the_operation_is_confirmed_once() {
    let case = Case::new("ep-repair-start");
    let layout = case.layout();
    let sink = layout.data().join(SINK);
    let bytes = || std::fs::read(&sink).expect("the sink");
    let mut command = support::rerun("repair::child", TORN, case.root(), &[]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut killed = support::Child::start(command, TORN);
    line_of(&mut killed, "@at torn");
    assert_eq!(killed.kill().status.signal(), Some(9));

    let torn = bytes();
    let ends: Vec<usize> = (0..torn.len()).filter(|at| torn[*at] == b'\n').collect();
    let [end] = ends[..] else {
        panic!("one line end: {ends:?}");
    };
    let (first, tail) = torn.split_at(end + 1);
    let id = sent(TORN).id;
    let opens = format!(r#"{{"key":"{}","#, support::hex(id.as_bytes()));
    assert!(tail.starts_with(opens.as_bytes()), "the torn line's key");
    let (other, _) = super::ep_13_reports_complete_lines::report();
    let refused = FileDestination::open(&sink).expect("the sink");
    let refused = refused.deliver(&other, b"a report");
    let unavailable = tod_core::port_error::PortErrorKind::Unavailable;
    assert_eq!(refused.map_err(|error| error.kind()), Err(unavailable));
    let lease = stores::lock(layout.data()).expect("the root's lease");
    let judged = wire::judged(layout.data(), lease).map(drop);
    assert_eq!(judged, Ok(()), "the status word's open");
    assert_eq!(bytes(), torn, "the status word cuts nothing");

    let keys = support::keys();
    let stand_in = support::StandIn::serving(&keys);
    let client = support::client(&keys, true);
    let up = Up::start(case.root(), "up", &stand_in);
    let reports = || support::document(&up.exchange(&client, &get("/v1/reports")));
    let line = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).expect("a line");
    assert_eq!(bytes(), first, "the start cuts the torn line alone");
    assert_eq!(reports()["reports"], serde_json::json!([line(first)]));

    let clock = StoreClock::at(START + LEASE_TERM_MS + 1);
    let ports = support::operator_ports(&layout, &clock);
    let records = ports.record_store.clone();
    assert_eq!(stored(&*records, id), (OperationState::Dispatched, None));
    let file = FileDestination::open(&sink).expect("the sink");
    let successor = kernel(ports, Arc::new(file), 4);
    let taken = successor
        .claim(task(JUDGED))
        .expect("the successor's lease");
    let answer = successor.dispatch(&taken, id);
    assert_eq!(answer, Ok(OperationState::Confirmed));
    let receipt = Receipt::new("line-2").expect("a receipt");
    let confirmed = (OperationState::Confirmed, Some(receipt));
    assert_eq!(stored(&*records, id), confirmed);
    let whole = bytes();
    let second = whole.strip_prefix(first).expect("the first line stays");
    assert!(second.starts_with(tail), "the torn line, whole");
    let listed = serde_json::json!([line(first), line(second)]);
    assert_eq!(reports()["reports"], listed, "one line under the key");
    drop((successor, records));
    assert_eq!(up.finish().status.code(), Some(0));
    case.finish();
}

const SECOND: &str = "second";

fn a_second_name_behind_the_first_check(main: &Path) -> Option<&'static str> {
    let data = main.ancestors().find(|dir| dir.join(SINK).exists());
    let data = data.expect("the data directory");
    if !data.join(SECOND).exists() {
        std::fs::hard_link(data.join(SINK), data.join(SECOND)).expect("a second name");
    }
    None
}

#[test]
fn a_refused_start_keeps_the_bytes_of_a_torn_sink() {
    let case = Case::new("ep-repair-refused");
    settle(&case);
    let layout = case.layout();
    let (sink, second) = (layout.data().join(SINK), layout.data().join(SECOND));
    let torn = b"{\"complete\":1}\n{\"key\":\"torn";
    std::fs::write(&sink, torn).expect("a torn sink");
    let start = |read_pair: Option<fn(&Path) -> Option<&'static str>>| {
        let clock = StoreClock::at(START);
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns.read_pair = read_pair.unwrap_or(host.fns.read_pair);
        support::entry(support::line(), case.root(), host)
    };
    let refused = |row: &str, reason: &str, read_pair| {
        assert_eq!(start(read_pair), 1, "{row}");
        assert_eq!(
            support::status(&layout),
            support::unhealthy(reason),
            "{row}"
        );
        assert_eq!(std::fs::read(&sink).expect("the file"), torn, "{row}");
    };
    let lease = stores::lock(layout.data()).expect("another holder of the lease");
    refused("a held lease", "stores", None);
    drop(lease);
    let planted = Some(a_second_name_behind_the_first_check as fn(&Path) -> _);
    refused("a second name behind the first check", "sink", planted);
    refused("a file of two names", "sink", None);
    std::fs::remove_file(&sink).expect("the sink's name goes");
    std::os::unix::fs::symlink(&second, &sink).expect("a link in the sink's place");
    refused("a link", "sink", None);
    std::fs::rename(&second, &sink).expect("the sink returns");
    let held = std::fs::File::open(&sink).expect("another holder of the lock");
    held.lock_shared().expect("the holder's lock");
    refused("a held lock", "sink", None);
    held.unlock().expect("the holder's release");
    assert_eq!(start(None), 0);
    assert_eq!(std::fs::read(&sink).expect("the sink"), torn[..15]);
    case.finish();
}
