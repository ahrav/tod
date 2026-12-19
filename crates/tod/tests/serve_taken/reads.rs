//! Counts what the service's loop reads through the record store's port: calls, rows and stored bytes for each
//! kind of pass, kernel function, port function and selector.

use std::backtrace::Backtrace;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

use tod::serve::health::{Reason, Status};
use tod::serve::layout::Layout;
use tod::serve::run::{self, Faults, Stepped, Stepper, Wait};
use tod::serve::stop::Stop;
use tod::serve::wire;
use tod_core::port_error::PortError;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::records::{
    ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event, EventId, EventKind, Key, SourceId,
    SubjectId, TaskId, Timestamp, encode,
};
use tod_intake_spool::IntakeSpool;
use tod_kernel::PassKind;

use super::support::{self, Case, Keys, START, StoreClock};
use super::{
    NAMESPACE, Process, Stdio, TERM, TEST, TOKEN, alerts, fill_volume_but, found, health_line,
    kill, made, namespaces, numbers, restarted, spool_dir, unavailable,
};

/// `chain` filters `HELPERS`, so each chain names the kernel's verbs and their callers.
const HELPERS: [&str; 17] = [
    "attempt",
    "load",
    "fetch",
    "get",
    "hold",
    "unchanged",
    "stands",
    "visit_rows",
    "visit_holding",
    "holding_as",
    "select_indexed",
    "walk",
    "repeated",
    "advance",
    "pass",
    "step",
    "now",
];

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Count {
    calls: u64,
    rows: u64,
    bytes: u64,
    event_rows: u64,
    event_bytes: u64,
    io: [u64; 4],
}

impl Count {
    fn add(&mut self, other: Self) {
        self.calls += other.calls;
        self.rows += other.rows;
        self.bytes += other.bytes;
        self.event_rows += other.event_rows;
        self.event_bytes += other.event_bytes;
        for (sum, more) in self.io.iter_mut().zip(other.io) {
            *sum += more;
        }
    }
}

/// `io` returns the calling thread's counters in this order: read bytes, read calls, write bytes, write calls.
fn io() -> [u64; 4] {
    let text = std::fs::read_to_string("/proc/thread-self/io").expect("the thread's counts read");
    ["rchar:", "syscr:", "wchar:", "syscw:"].map(|name| {
        let value = text.lines().find_map(|line| line.strip_prefix(name));
        let value = value.and_then(|value| value.trim().parse().ok());
        value.expect("a count under its name")
    })
}

/// `chain` lists matching functions on the calling thread's stack, outermost first.
fn chain() -> String {
    let trace = Backtrace::force_capture().to_string();
    let mut names: Vec<&str> = Vec::new();
    for line in trace.lines() {
        let line = line.trim_start();
        let symbol = match line.split_once(": ") {
            Some((index, rest)) if index.bytes().all(|byte| byte.is_ascii_digit()) => rest,
            _ => line,
        };
        let symbol = symbol.trim_start_matches('<');
        let symbol = symbol.split_once("::<").map_or(symbol, |(path, _)| path);
        let ours = ["tod_kernel::", "tod::serve::run::", "tod::operator::"];
        if !ours.iter().any(|prefix| symbol.starts_with(prefix)) {
            continue;
        }
        let name = symbol.rsplit("::").find(|part| !part.starts_with('{'));
        let name = name.unwrap_or(symbol);
        if !HELPERS.contains(&name) && names.last() != Some(&name) {
            names.push(name);
        }
    }
    names.reverse();
    names.join(">")
}

type Row = Result<Option<Versioned>, PortError>;
type Page = Result<Vec<Versioned>, PortError>;
type Open = BTreeMap<(String, &'static str, String), Count>;
type Closed = BTreeMap<(String, String, &'static str, String), Count>;

/// `Reads` attributes pending counts to the `pass` supplied to the next `close`.
struct Reads {
    inner: Arc<dyn RecordStore>,
    traced: bool,
    sample: [u64; 4],
    open: Mutex<Open>,
    closed: Mutex<Closed>,
    passes: Mutex<BTreeMap<String, u64>>,
}

fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn variant(shown: &str) -> String {
    let end = shown.find(['(', ' ', '{']).unwrap_or(shown.len());
    shown[..end].to_owned()
}

impl Reads {
    fn new(inner: Arc<dyn RecordStore>, traced: bool) -> Self {
        let (first, second) = (io(), io());
        Self {
            inner,
            traced,
            sample: [0, 1, 2, 3].map(|at| second[at] - first[at]),
            open: Mutex::default(),
            closed: Mutex::default(),
            passes: Mutex::default(),
        }
    }

    /// `spent` returns the calling thread's counters across `call`, less one sample's own.
    fn spent<T>(&self, call: impl FnOnce() -> T) -> (T, [u64; 4]) {
        let before = io();
        let answer = call();
        let after = io();
        let spent = [0, 1, 2, 3].map(|at| (after[at] - before[at]).saturating_sub(self.sample[at]));
        (answer, spent)
    }

    fn note<'a>(
        &self,
        port: &'static str,
        selector: String,
        io: [u64; 4],
        rows: impl Iterator<Item = &'a Record>,
    ) {
        let mut count = Count {
            calls: 1,
            io,
            ..Count::default()
        };
        for record in rows {
            let len = encode(record).map_or(0, |body| body.len()) as u64;
            count.rows += 1;
            count.bytes += len;
            if matches!(record, Record::Event(_)) {
                count.event_rows += 1;
                count.event_bytes += len;
            }
        }
        let chain = if self.traced { chain() } else { String::new() };
        held(&self.open)
            .entry((chain, port, selector))
            .or_default()
            .add(count);
    }

    fn one(&self, port: &'static str, selector: String, read: impl FnOnce() -> Row) -> Row {
        let (row, io) = self.spent(read);
        let rows = row.iter().flatten().map(Versioned::record);
        self.note(port, selector, io, rows);
        row
    }

    fn page(&self, port: &'static str, selector: String, read: impl FnOnce() -> Page) -> Page {
        let (rows, io) = self.spent(read);
        let records = rows.iter().flatten().map(Versioned::record);
        self.note(port, selector, io, records);
        rows
    }

    fn close(&self, pass: &str) {
        let open = std::mem::take(&mut *held(&self.open));
        let mut closed = held(&self.closed);
        for ((chain, port, selector), count) in open {
            let key = (pass.to_owned(), chain, port, selector);
            closed.entry(key).or_default().add(count);
        }
        *held(&self.passes).entry(pass.to_owned()).or_default() += 1;
    }
}

impl RecordStore for Reads {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        let (now, io) = self.spent(|| self.inner.now());
        self.note("now", String::new(), io, std::iter::empty());
        now
    }

    fn get(&self, key: &Key) -> Row {
        let kind = format!("{:?}", key.kind());
        self.one("get", kind, || self.inner.get(key))
    }

    fn scan(&self, kind: RecordKind) -> Page {
        self.page("scan", format!("{kind:?}"), || self.inner.scan(kind))
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Row {
        let read = || self.inner.event_by_delivery(delivery);
        self.one("event_by_delivery", String::new(), read)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        let (summary, io) = self.spent(|| self.inner.pending_event_summary(source));
        self.note(
            "pending_event_summary",
            String::new(),
            io,
            std::iter::empty(),
        );
        summary
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Page {
        let inner = &self.inner;
        let read = || inner.pending_events_by_correlation(correlation, after, limit);
        self.page("pending_events_by_correlation", String::new(), read)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Page {
        let read = || self.inner.open_waits_of_task(task, after, limit);
        self.page("open_waits_of_task", String::new(), read)
    }

    fn records_with(&self, entry: &IndexEntry, after: Option<&Key>, limit: PageLimit) -> Page {
        let read = || self.inner.records_with(entry, after, limit);
        self.page("records_with", variant(&format!("{entry:?}")), read)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Page {
        let read = || self.inner.records_due(index, through, after, limit);
        self.page("records_due", format!("{index:?}"), read)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        let mut kinds: BTreeMap<RecordKind, usize> = BTreeMap::new();
        for put in transaction.puts() {
            *kinds.entry(put.key().kind()).or_default() += 1;
        }
        let kinds = kinds
            .iter()
            .map(|(kind, count)| format!("{count} {kind:?}"));
        let kinds: Vec<String> = kinds.collect();
        let put: Vec<Record> = transaction
            .puts()
            .iter()
            .map(|put| put.record().clone())
            .collect();
        let (answer, io) = self.spent(|| self.inner.commit(transaction));
        self.note("commit", kinds.join(", "), io, put.iter());
        answer
    }
}

fn label(stepped: &Stepped) -> String {
    match stepped {
        Stepped::Paused(_) => "paused".to_owned(),
        Stepped::Unread => "unread".to_owned(),
        Stepped::Passed(pass) => match &pass.did {
            PassKind::Idle => "seek, idle".to_owned(),
            PassKind::Claimed => "seek, claimed".to_owned(),
            PassKind::Started => "wake, started".to_owned(),
            PassKind::Quiet => "quiet".to_owned(),
            PassKind::Relayed(turn) => format!("relay {:?}", turn.request),
            PassKind::Ended(cause) => format!("relay, ended {cause:?}"),
        },
    }
}

struct Served {
    status: u8,
    millis: u128,
    whole: [u64; 4],
    reads: Arc<Reads>,
}

/// `served` runs the service loop on the calling thread; each step's stop point closes that step's counts
/// under the step's label.
fn served(case: &Case, clock: &StoreClock, keys: &Keys, wait: Wait, traced: bool) -> Served {
    let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
    let slot = Arc::new(OnceLock::<Arc<Reads>>::new());
    let filled = Arc::clone(&slot);
    let stops = support::stops(move |stop| {
        if let (Stop::Stepped(stepped), Some(reads)) = (stop, filled.get()) {
            reads.close(&label(stepped));
        }
    });
    let fns = support::fns();
    let stand_in = support::StandIn::serving(keys);
    let reads = tod::serve::Reads {
        references: support::unwired(),
        ..support::reads(&stand_in)
    };
    let wired = wire::wire(&args, case.root(), &clock.host(), &stops, reads, fns);
    let wired = wired.expect("the service wires");
    let (faults, mut health) = (Faults::of(&wired.opened, &wired.producer), wired.health);
    let mut ports = wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
    let reads = Arc::new(Reads::new(ports.record_store.clone(), traced));
    ports.record_store = reads.clone();
    assert!(slot.set(reads.clone()).is_ok(), "the slot is set once");
    let stepper = Stepper::new(ports, wired.fixed.runner.clone()).expect("a worker");
    let board = support::board(&stepper, &health, &wired.opened.spool);
    let settled = if wired.listener.wired() {
        Status::Healthy
    } else {
        Status::Unhealthy(Reason::Gate)
    };
    health.write(settled).expect("the settled line is written");
    let _serving = wired.listener.serve(unavailable());
    reads.close("the start");
    let (began, before) = (Instant::now(), io());
    let status = run::run(stepper, &faults, wait, &stops, &mut health, &board);
    let after = io();
    Served {
        status,
        millis: began.elapsed().as_millis(),
        whole: [0, 1, 2, 3].map(|at| after[at] - before[at]),
        reads,
    }
}

fn send_all(layout: &Layout, prefix: &str, count: usize, subjects: u128, len: usize) {
    let spool = IntakeSpool::open(&spool_dir(layout)).expect("the spool opens");
    let at = Timestamp::from_millis(START);
    let kind = EventKind::new("feed.mail").expect("an event kind");
    for nth in 0..count {
        let key = format!("{prefix}{nth:03}");
        let name = DeliveryKey::new(&key).expect("a delivery key");
        let ids = (0..subjects).map(|id| SubjectId::mint(at, id).expect("an id inside the range"));
        let mut payload = key.into_bytes();
        payload.resize(payload.len().max(len), b'.');
        let arrival = Arrival::new(name, kind.clone(), ids.collect(), payload);
        let taken = spool.append(&support::source(), &arrival);
        taken.expect("the spool takes the arrival");
    }
}

/// `ends` groups task and trace summaries by delivery key so runs can be compared across different task IDs.
fn ends(layout: &Layout, clock: &StoreClock) -> Vec<String> {
    let records = support::open_records(layout, clock);
    let (mut events, mut tasks) = (Vec::new(), BTreeMap::new());
    let mut entries: BTreeMap<TaskId, Vec<String>> = BTreeMap::new();
    let mut others: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for row in support::versioned(&records).into_iter().flatten() {
        let version = row.version();
        match row.into_record() {
            Record::Event(event) => events.push((event, version)),
            Record::Task(task) => drop(tasks.insert(task.id, (task, version))),
            Record::TraceEntry(entry) => {
                let kind = variant(&format!("{:?}", entry.kind));
                let shown = format!("{kind}/{}/v{version}", entry.inputs.len());
                entries.entry(entry.task).or_default().push(shown);
            }
            other => {
                let kind = variant(&format!("{other:?}"));
                others.entry(kind).or_default().push(version);
            }
        }
    }
    events.sort_by_key(|(event, _)| event.delivery_id.key().as_str().to_owned());
    let mut lines = Vec::new();
    for (event, version) in events {
        let task = event.task.and_then(|id| tasks.get(&id));
        let task = task.map_or_else(
            || "no task".to_owned(),
            |(task, version)| {
                let (state, grants) = (task.state, task.grants_since_step);
                let token = task.fencing_token;
                format!("task {state:?} v{version} grants {grants} token {token:?}")
            },
        );
        let mut trace = event.task.and_then(|id| entries.remove(&id));
        if let Some(trace) = &mut trace {
            trace.sort();
        }
        let trace = trace.map_or_else(String::new, |trace| trace.join(","));
        let (key, status) = (event.delivery_id.key().as_str(), event.status);
        let (subjects, payload) = (event.subjects.len(), event.payload_hash);
        lines.push(format!(
            "{key} {status:?} v{version} subjects {subjects} payload {payload:?}; {task}; trace {trace}"
        ));
    }
    lines.push(format!("rows of other kinds, by version: {others:?}"));
    lines
}

fn digest(lines: &[String]) -> u64 {
    let mut hasher = DefaultHasher::new();
    lines.hash(&mut hasher);
    hasher.finish()
}

fn table(reads: &Reads, head: &str) -> String {
    let passes = held(&reads.passes).clone();
    let mut lines = String::new();
    for ((pass, chain, port, selector), count) in held(&reads.closed).iter() {
        let steps = passes.get(pass).copied().unwrap_or(0);
        let Count {
            calls,
            rows,
            bytes,
            event_rows,
            event_bytes,
            io: [read, reads, written, writes],
        } = *count;
        writeln!(
            lines,
            "row\t{head}\t{pass}\t{steps}\t{chain}\t{port}\t{selector}\t{calls}\t{rows}\t{bytes}\t\
             {event_rows}\t{event_bytes}\t{read}\t{reads}\t{written}\t{writes}"
        )
        .expect("a line joins the table");
    }
    lines
}

/// When `earlier.0 > 0`, a separate start processes `earlier.0` arrivals with `earlier.1` subjects each before
/// measurement. `Served` reports measurements from the start that processes `count` arrivals.
fn run_of(
    [count, subjects, len]: [usize; 3],
    traced: bool,
    earlier: (usize, usize),
) -> (Served, Vec<String>) {
    let case = Case::new("serve-taken-reads");
    let (clock, keys) = (StoreClock::at(START), support::keys());
    let first = restarted(case.root(), &clock, &keys, 1);
    assert!(first[0].starts_with("status 0;"), "{first:?}");
    if earlier.0 > 0 {
        send_all(&case.layout(), "e", earlier.0, earlier.1 as u128, 0);
        clock.advance(TERM);
        let ahead = restarted(case.root(), &clock, &keys, 1);
        assert!(ahead[0].starts_with("status 0;"), "{ahead:?}");
    }
    send_all(&case.layout(), "a", count, subjects as u128, len);
    clock.advance(TERM);
    if let Some(dir) = std::env::var_os("TOD_TAKEN_READS_FILL") {
        let filler = std::path::Path::new(&dir).join("fill");
        let mut file = std::fs::File::create(&filler).expect("the filler opens");
        while std::io::Write::write_all(&mut file, &[0; 4096]).is_ok() {}
        let stalled = restarted(case.root(), &clock, &keys, 1);
        let health = health_line(&case.layout());
        let left = ends(&case.layout(), &clock);
        let pending = left.iter().filter(|line| line.contains(" Pending "));
        let pending = pending.count();
        println!("filled\t{stalled:?}\thealth {health}\t{pending} pending of {count}");
        drop(file);
        std::fs::remove_file(filler).expect("the filler is removed");
        clock.advance(TERM);
    }
    let served = served(&case, &clock, &keys, made(&clock), traced);
    let ends = ends(&case.layout(), &clock);
    if let Some(keep) = std::env::var_os("TOD_TAKEN_READS_KEEP") {
        let records = case.layout().data().join("records");
        for name in ["store.db", "store.db-wal"] {
            if records.join(name).exists() {
                let kept = std::path::Path::new(&keep).join(name);
                std::fs::copy(records.join(name), kept).expect("a store file is copied");
            }
        }
    }
    case.finish();
    (served, ends)
}

#[test]
#[ignore = "rows for a table: TOD_TAKEN_READS holds the count of arrivals, the count of subjects an arrival, \
            the payload's length, and 1 where each call's chain of kernel functions is read from a backtrace; \
            two further numbers give a count of arrivals and their subjects that an earlier start ends; \
            TOD_TAKEN_READS_FILL names a directory that the case fills for one start ahead of the counted one"]
fn a_table_of_what_the_loop_reads_through_the_record_store() {
    let spec = std::env::var("TOD_TAKEN_READS").expect("TOD_TAKEN_READS is set");
    let (spec, earlier) = match spec.match_indices(' ').nth(3) {
        Some((at, _)) => (&spec[..at], numbers::<2>(&spec[at + 1..])),
        None => (spec.as_str(), [0, 0]),
    };
    let [count, subjects, len, traced] = numbers(spec);
    let (served, ends) = run_of(
        [count, subjects, len],
        traced == 1,
        (earlier[0], earlier[1]),
    );
    let head = format!("{count}\t{subjects}\t{len}");
    println!();
    print!("{}", table(&served.reads, &head));
    for line in &ends {
        println!("end\t{line}");
    }
    let (status, millis) = (served.status, served.millis);
    let passes = held(&served.reads.passes).clone();
    let [read, reads, written, writes] = served.whole;
    let sample = served.reads.sample[0];
    println!(
        "ran\t{head}\tstatus {status}\t{millis} ms\tdigest {:016x}\tthe loop's thread read {read} bytes in \
         {reads} calls and wrote {written} in {writes}, a sample {sample} bytes\tearlier {earlier:?}\tpasses \
         {passes:?}",
        digest(&ends)
    );
}

fn event_rows(reads: &Reads, pass: &str, port: &str, selector: &str) -> u64 {
    let closed = held(&reads.closed);
    let wanted = closed
        .iter()
        .filter(|((at, _, by, of), _)| at == pass && *by == port && of == selector);
    wanted.map(|(_, count)| count.event_rows).sum()
}

#[test]
fn a_start_over_a_page_of_arrivals_reads_an_events_record_once_for_each_pending_event_and_five_times_more()
 {
    const ARRIVALS: u64 = 8;
    let (served, ends) = run_of([8, 62, 0], false, (0, 0));
    assert_eq!(served.status, 0, "the start ends clean");
    let ended = |line: &&String| line.contains(" Handled ") && line.contains("; task Done ");
    assert_eq!(ends.iter().filter(ended).count(), 8, "{ends:?}");
    let rows = |pass, port, selector| event_rows(&served.reads, pass, port, selector);
    let listed = rows("seek, claimed", "records_with", "PendingSource");
    assert_eq!(
        listed,
        ARRIVALS * (ARRIVALS + 1) / 2,
        "each claiming pass lists the page"
    );
    let by_key = rows("seek, claimed", "get", "Event");
    let again = ARRIVALS * (ARRIVALS - 1) / 2;
    assert_eq!(
        by_key,
        ARRIVALS + again,
        "the bind, and each bound event at each later pass"
    );
    let woken = rows("wake, started", "records_with", "PendingEventTask");
    assert_eq!(woken, 2 * ARRIVALS, "the waking pass lists its event twice");
    let asked = rows("relay WakeContext", "records_with", "PendingEventTask");
    assert_eq!(asked, ARRIVALS, "the run's context lists its event");
    let handled = rows("relay, ended Finished", "get", "Event");
    assert_eq!(handled, ARRIVALS, "the step reads the event it handles");
    let closed = held(&served.reads.closed);
    let reads = closed
        .iter()
        .filter(|((_, _, port, _), _)| *port != "commit");
    let read: u64 = reads.map(|(_, count)| count.event_rows).sum();
    assert_eq!(read, ARRIVALS * ARRIVALS + 5 * ARRIVALS);
}

#[test]
fn a_read_of_a_small_row_reads_a_whole_event_of_the_largest_count_of_subjects_from_the_files() {
    let case = Case::new("serve-taken-reads-row");
    let (clock, keys) = (StoreClock::at(START), support::keys());
    let first = restarted(case.root(), &clock, &keys, 1);
    assert!(first[0].starts_with("status 0;"), "{first:?}");
    let (source, at) = (support::source(), Timestamp::from_millis(START));
    let small = Key::SourceCursor(source.clone());
    let mut longest = 0;
    {
        let records = support::open_records(&case.layout(), &clock);
        let cursor = records.get(&small).expect("the cursor reads");
        let Some(Record::SourceCursor(cursor)) = cursor.map(Versioned::into_record) else {
            panic!("the set-up stores the source's cursor");
        };
        for nth in 0..8 {
            let id = EventId::mint(at, nth).expect("an id inside the range");
            let name = DeliveryKey::new(&format!("b{nth:03}")).expect("a delivery key");
            let delivery = DeliveryId::new(source.clone(), name);
            let kind = EventKind::new("feed.mail").expect("an event kind");
            let payload = ContentHash::of(b"a payload");
            let (scope, home) = (cursor.scope, cursor.compartment);
            let mut event = Event::new(id, delivery, kind, payload, scope, home, at);
            let ids =
                (0..65_280).map(|id| SubjectId::mint(at, id).expect("an id inside the range"));
            event.subjects = ids.collect();
            let record = Record::Event(event);
            longest = encode(&record).expect("the event fits a record").len();
            let put = Transaction::new().put(record, Expect::Absent);
            records.commit(put).expect("the event is stored");
        }
    }
    let records = support::open_records(&case.layout(), &clock);
    let before = io();
    let row = records.get(&small).expect("the cursor reads");
    let after = io();
    let row = row.expect("the cursor stands");
    let len = encode(row.record())
        .expect("the cursor fits a record")
        .len();
    let read = usize::try_from(after[0] - before[0]).expect("a count of bytes");
    println!(
        "a row of {len} bytes read {read} bytes of the files beside events of {longest} bytes"
    );
    assert!(len < 4096, "the cursor's row is {len} bytes");
    assert!(
        read >= longest,
        "{read} bytes read for a row of {len} bytes"
    );
    drop(records);
    case.finish();
}

pub(super) const TEMP: &str = "temp ";

pub(super) fn temp_child(spec: &str) {
    let [count, subjects] = numbers(spec);
    let root = kill::dir();
    let temp = std::env::var_os("SQLITE_TMPDIR").expect("the temporary volume is named");
    let (clock, keys) = (StoreClock::at(START), support::keys());
    let layout = Layout::new(&root).expect("the root resolves");
    let first = restarted(&root, &clock, &keys, 1);
    kill::report(&format!("the set-up: {first:?}"));
    send_all(&layout, "a", count, subjects as u128, 0);
    let fill = std::path::Path::new(&temp).join("fill");
    fill_volume_but(&fill, 0);
    clock.advance(TERM);
    let stalled = restarted(&root, &clock, &keys, 1);
    let left = ends(&layout, &clock);
    let pending = left.iter().filter(|line| line.contains(" Pending "));
    kill::report(&format!(
        "full: {stalled:?}; health {}; {} pending of {count}; {}",
        health_line(&layout),
        pending.count(),
        alerts(&layout, &root, &clock)
    ));
    std::fs::remove_file(&fill).expect("the fill file is removed");
    clock.advance(TERM);
    let freed = restarted(&root, &clock, &keys, 1);
    let left = ends(&layout, &clock);
    let ended = |line: &&String| line.contains(" Handled ") && line.contains("; task Done ");
    kill::report(&format!(
        "freed: {freed:?}; health {}; {} ended of {count}; {}",
        health_line(&layout),
        left.iter().filter(ended).count(),
        alerts(&layout, &root, &clock)
    ));
}

fn with_a_temporary_volume(case: &Case, kib: usize, role: &str) -> Vec<String> {
    let (volume, root) = (case.root().join("temp"), case.root().join("root"));
    std::fs::create_dir(&volume).expect("the mount point is made");
    std::fs::create_dir(&root).expect("the root's directory is made");
    let script = format!(
        "mount -t tmpfs -o size={kib}k,mode=700 tmpfs \"$1\" || exit 71; shift; exec \"$@\""
    );
    let exe = std::env::current_exe().expect("the test binary's path");
    let ran = Process::new("unshare")
        .args(["-Urm", "sh", "-c", &script, "sh"])
        .arg(&volume)
        .arg(exe)
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", role)
        .env("TOD_KILL_DIR", &root)
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .env("SQLITE_TMPDIR", &volume)
        .stdin(Stdio::null())
        .output()
        .expect("the case runs in a mount namespace");
    let out = String::from_utf8_lossy(&ran.stdout);
    let err = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "the child: {out}\n{err}");
    let lines = out.lines().filter_map(|line| line.strip_prefix(TOKEN));
    lines.map(str::to_owned).collect()
}

#[test]
fn a_full_temporary_directory_leaves_a_page_of_large_events_pending_with_no_fault_until_it_is_freed()
 {
    if !namespaces() {
        return support::waived("taken-reads-temporary", NAMESPACE);
    }
    let spec = std::env::var("TOD_TAKEN_READS_TEMP");
    let spec = spec.unwrap_or_else(|_| "6 32640 65536".to_owned());
    let [count, subjects, kib] = numbers(&spec);
    let case = Case::new("serve-taken-reads-temp");
    let lines = with_a_temporary_volume(&case, kib, &format!("{TEMP}{count} {subjects}"));
    eprintln!("reads: a full temporary directory: {lines:?}");
    let full = found(&lines, "full: ");
    assert!(
        full.contains("\"status 0; records=- blobs=- spool=-; "),
        "{full}"
    );
    assert!(full.contains(", finished 0, ended otherwise 0\""), "{full}");
    assert!(
        full.contains(&format!("; {count} pending of {count}; ")),
        "{full}"
    );
    let freed = found(&lines, "freed: ");
    assert!(
        freed.contains("\"status 0; records=- blobs=- spool=-; "),
        "{freed}"
    );
    assert!(
        freed.contains(&format!("; {count} ended of {count}; ")),
        "{freed}"
    );
    case.finish();
}
