use super::facts::{REPORT, at, operation, scope, task};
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

pub(super) fn kernel(mut ports: Ports, destination: Arc<dyn Destination>, worker: u128) -> Kernel {
    ports.destination = destination;
    Kernel::new(ports, WorkerId::mint(at(START), worker).expect("an id"))
}

fn opening(operation: &Operation) -> String {
    let key = support::hex(operation.id.as_bytes());
    format!(r#"{{"key":"{key}","#)
}

struct StopsInsideTheAppend {
    file: Arc<FileDestination>,
    sink: PathBuf,
}

impl Destination for StopsInsideTheAppend {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        // The file-size limit leaves room for the key prefix; writing the remainder raises SIGXFSZ.
        let size = std::fs::metadata(&self.sink).expect("the sink").len();
        let limit = size + opening(operation).len() as u64;
        let status = std::process::Command::new("prlimit")
            .args(["--pid", &std::process::id().to_string(), "--core=0"])
            .arg(format!("--fsize={limit}"))
            .status()
            .expect("prlimit runs");
        assert!(status.success(), "prlimit: {status}");
        let answer = self.file.deliver(operation, payload);
        // Bypass store teardown: a later write to another file could raise the same signal.
        eprintln!("the limited append returned: {answer:?}");
        std::process::abort()
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.file.lookup(operation)
    }
}

/// `granted` stores the publishing scope and its task, and returns the service's ports over `wired`.
pub(super) fn granted(wired: &Wired) -> Ports {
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
    wire::service_ports(opened, &wired.fixed, clock, entropy)
}

#[test]
fn child() {
    let Some((role, _)) = support::role() else {
        return;
    };
    assert_eq!(role, TORN);
    let root = std::env::current_dir().expect("the child's working directory");
    let wired = support::wired_with(&root, &StoreClock::at(START), &support::keys());
    let (opened, ports) = (&wired.opened, granted(&wired));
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
        let request = EffectRequest::new(label, row.destination, REPORT.to_vec());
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
    let command = support::rerun("repair::child", TORN, case.root(), &[]);
    let killed = support::ran_with(command, TORN, "");
    assert_eq!(
        killed.status.signal(),
        Some(25),
        "expected SIGXFSZ: {killed:?}"
    );

    let torn = bytes();
    let ends: Vec<usize> = (0..torn.len()).filter(|at| torn[*at] == b'\n').collect();
    let [end] = ends[..] else {
        panic!("one line end: {ends:?}");
    };
    let (first, tail) = torn.split_at(end + 1);
    let id = sent(TORN).id;
    assert_eq!(tail, opening(&sent(TORN)).as_bytes(), "the torn line");
    let (other, _) = super::ep_13_reports_complete_lines::report();
    let copy = case.root().join("torn-copy");
    std::fs::write(&copy, &torn).expect("a copy of the torn bytes");
    let refused = FileDestination::open(&copy).expect("the copy");
    let refused = refused.deliver(&other, REPORT);
    std::fs::remove_file(&copy).expect("the copy goes");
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
    let _ = std::fs::hard_link(data.join(SINK), data.join(SECOND));
    None
}

#[test]
fn a_refused_start_keeps_the_bytes_of_a_torn_sink() {
    let case = Case::new("ep-repair-refused");
    settle(&case);
    let layout = case.layout();
    let (sink, second) = (layout.data().join(SINK), layout.data().join(SECOND));
    let (kept, torn) = (b"{\"complete\":1}\n", b"{\"complete\":1}\n{\"key\":\"torn");
    std::fs::write(&sink, torn).expect("a torn sink");
    let refused = |row: &str, reason: &str, read_pair: fn(&Path) -> Option<&'static str>| {
        let clock = StoreClock::at(START);
        let mut host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        host.fns.read_pair = read_pair;
        let status = support::entry(support::line(), case.root(), host);
        assert_eq!(status, 1, "{row}");
        assert_eq!(
            support::status(&layout),
            support::unhealthy(reason),
            "{row}"
        );
        assert_eq!(std::fs::read(&sink).expect("the file"), torn, "{row}");
    };
    let lease = stores::lock(layout.data()).expect("another holder of the lease");
    refused("a held lease", "stores", |_| None);
    drop(lease);
    let row = "a file of two names, the second made behind the first check";
    refused(row, "sink", a_second_name_behind_the_first_check);
    std::fs::remove_file(&sink).expect("the sink's name goes");
    std::os::unix::fs::symlink(&second, &sink).expect("a link in the sink's place");
    refused("a link", "sink", |_| None);
    std::fs::rename(&second, &sink).expect("the sink returns");
    let held = std::fs::File::open(&sink).expect("another holder of the lock");
    held.lock_shared().expect("the holder's lock");
    let stand_in = support::StandIn::serving(&support::keys());
    let cause =
        "the destination file could not be repaired: another open of the file holds its lock";
    let said = format!("tod serve: sink: {}: {cause}\n", sink.display());
    for (row, bytes) in [
        ("a held lock over complete lines", &kept[..]),
        ("a held lock over an empty sink", b""),
        ("a held lock over a torn sink", torn),
    ] {
        std::fs::write(&sink, bytes).expect(row);
        let ran = spawned(case.root(), "up", &stand_in).ended();
        assert_eq!(ran.status.code(), Some(1), "{row}");
        assert_eq!(String::from_utf8_lossy(&ran.stderr), said, "{row}");
        let status = support::status(&layout);
        assert_eq!(status, support::unhealthy("sink"), "{row}");
        assert_eq!(std::fs::read(&sink).expect("the file"), bytes, "{row}");
    }
    held.unlock().expect("the holder's release");
    settle(&case);
    assert_eq!(std::fs::read(&sink).expect("the sink"), kept);
    case.finish();
}
