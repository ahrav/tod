//! The cases exercise the loopback listener with a client certificate verified against `keys.front_pem`.
#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;
#[path = "service/unheld.rs"]
mod unheld;

use std::io::{Read, Write};
use std::net::SocketAddr;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use tod::serve::endpoints::{self, Endpoints, Sink};
use tod::serve::health::HealthFile;
use tod::serve::layout::{Layout, SINK, SPOOL};
use tod::serve::run::{Board, Stepped, Stepper, Wait, Wake, Woke};
use tod::serve::setup::Opened;
use tod::serve::stop::Stop;
use tod::serve::wire;
use tod::serve::wire::Wired;
use tod_core::port_error::PortError;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Expect, IndexEntry, PageLimit, PendingSummary, Record, RecordKind,
    RecordStore, TaskRow, Transaction, Versioned,
};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, EventId, EventKind,
    EventStatus, Key, SourceId, TaskId, Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{EndCause, PassKind};
use tod_listener_https::{Handler, Serving};

use support::{Case, LINE, PRINCIPAL, START, StoreClock, declared, post};

#[path = "endpoints/facts.rs"]
mod facts;
#[path = "endpoints/pages.rs"]
mod pages;
#[path = "endpoints/repair.rs"]
mod repair;
#[path = "endpoints/undecoded.rs"]
mod undecoded;

const CHILD: &str = "child";

fn get(path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nx-tod-principal: {PRINCIPAL}\r\n\r\n")
        .into_bytes()
}

fn event(feed: &str, id: &str, body: &str) -> Vec<u8> {
    format!(
        r#"{{"v":1,"feed":"{feed}","port":"p","source":"s","id":"{id}","at":1,"body":"{body}"}}"#
    )
    .into_bytes()
}

const ACCEPTED: &[u8] =
    b"HTTP/1.1 202 Accepted\r\nContent-Length: 7\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"v\":1}";
const NULLS: &str = r#"{"key":null,"at_ms":null,"cost_billionths":null}"#;
const REFUSED: &[u8] =
    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

fn status_line(answer: &[u8]) -> String {
    support::parts(answer).0
}

fn members(value: &serde_json::Value) -> Vec<String> {
    value
        .as_object()
        .expect("an object")
        .keys()
        .cloned()
        .collect()
}

fn spool(layout: &Layout) -> IntakeSpool {
    IntakeSpool::open(&layout.data().join(SPOOL)).expect("a second handle of the spool")
}

fn last(layout: &Layout) -> tod_core::records::Position {
    spool(layout).last(&support::source()).expect("last")
}

fn sent(body: &[u8]) -> Arrival {
    let key = DeliveryKey::new("one").expect("a key");
    let kind = EventKind::new("feed.mail").expect("a kind");
    Arrival::new(key, kind, Vec::new(), body.to_vec())
}

#[derive(Clone, Default)]
struct Calls {
    count: Arc<AtomicUsize>,
    now: Arc<std::sync::atomic::AtomicBool>,
    scan: Arc<AtomicBool>,
    summary: Arc<AtomicBool>,
    refuse_commit: Arc<Mutex<Option<CommitStop>>>,
    key: Arc<Mutex<Option<Key>>>,
    entered: Hook,
    scanned: Hook,
    listed: Hook,
}

type Hook = Arc<Mutex<Option<CommitStop>>>;

fn run(hook: &Hook) {
    let armed = hook.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(armed) = armed {
        armed();
    }
}

impl Calls {
    fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    fn one(&self) {
        self.count.fetch_add(1, Ordering::SeqCst);
    }

    fn fail_now(&self) {
        self.now.store(true, Ordering::SeqCst);
    }

    fn fail_scan(&self) {
        self.scan.store(true, Ordering::SeqCst);
    }

    fn fail_summary(&self) {
        self.summary.store(true, Ordering::SeqCst);
    }

    fn fail_get(&self, key: Key) {
        *self.key.lock().unwrap_or_else(PoisonError::into_inner) = Some(key);
    }

    fn planted() -> PortError {
        PortError::new(
            tod_core::port_error::PortErrorKind::Unavailable,
            "a planted fault",
        )
    }
}

struct Counted<T: ?Sized> {
    inner: Arc<T>,
    calls: Calls,
}

type CommitStop = Box<dyn FnOnce() + Send>;

impl RecordStore for Counted<dyn RecordStore> {
    fn max_version(&self) -> u64 {
        self.calls.one();
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.calls.one();
        if self.calls.now.swap(false, Ordering::SeqCst) {
            return Err(Calls::planted());
        }
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.calls.one();
        let failed = self
            .calls
            .key
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if failed.as_ref() == Some(key) {
            return Err(Calls::planted());
        }
        drop(failed);
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.calls.one();
        if self.calls.scan.swap(false, Ordering::SeqCst) {
            run(&self.calls.scanned);
            return Err(Calls::planted());
        }
        let rows = self.inner.scan(kind);
        run(&self.calls.scanned);
        rows
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.calls.one();
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.calls.one();
        if self.calls.summary.swap(false, Ordering::SeqCst) {
            return Err(Calls::planted());
        }
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.calls.one();
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.calls.one();
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.calls.one();
        run(&self.calls.listed);
        self.inner.records_with(entry, after, limit)
    }

    fn task_row(&self, task: TaskId) -> Result<Option<TaskRow>, PortError> {
        self.calls.one();
        self.inner.task_row(task)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.calls.one();
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.calls.one();
        if let Some(stop) = self.calls.refuse_commit.lock().unwrap().take() {
            stop();
            return Err(CommitError::Unavailable);
        }
        self.inner.commit(transaction)
    }
}

impl BlobStore for Counted<dyn BlobStore> {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.calls.one();
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        self.calls.one();
        self.inner.get(compartment, hash)
    }
}

struct Body<'a> {
    body: &'a mut dyn Read,
    read: u64,
}

impl Read for Body<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let held = buf.len().min(1024);
        let count = self.body.read(&mut buf[..held])?;
        self.read += count as u64;
        Ok(count)
    }
}

type Hold = Arc<Mutex<Option<Receiver<()>>>>;

struct Upload {
    left: usize,
    fails_at: Option<usize>,
}

impl Read for Upload {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.fails_at == Some(self.left) {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        let taken = buf.len().min(self.left).min(4096);
        self.left -= taken;
        Ok(taken)
    }
}

type Script = Arc<Mutex<Option<Upload>>>;
type Scripted = (Upload, tod_listener_https::Code, Vec<u8>);

#[derive(Clone)]
struct Turned(Arc<Mutex<std::time::Instant>>);

impl Turned {
    fn advance(&self, millis: u64) {
        *self.0.lock().expect("the clock") += std::time::Duration::from_millis(millis);
    }
}

struct Served {
    serving: Option<Serving>,
    address: SocketAddr,
    client: Arc<rustls::ClientConfig>,
    layout: Layout,
    producer: Arc<IntakeSpool>,
    opened: Option<Opened>,
    stepper: Stepper,
    health: HealthFile,
    board: Board,
    calls: Calls,
    turned: Turned,
    hold: Hold,
    reads: Receiver<(u64, u64)>,
    settled: Arc<AtomicBool>,
    script: Script,
    uploads: Receiver<Scripted>,
}

impl Served {
    fn peer(&self) -> rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream> {
        let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let tls = rustls::ClientConnection::new(self.client.clone(), name).unwrap();
        rustls::StreamOwned::new(tls, std::net::TcpStream::connect(self.address).unwrap())
    }
    fn new(case: &Case, clock: &StoreClock, wake: Wake) -> Self {
        let keys = support::keys();
        let wired = support::wired_with(case.root(), clock, &keys);
        Self::from_wired(case, &keys, wired, wake)
    }

    fn from_wired(case: &Case, keys: &support::Keys, wired: Wired, wake: Wake) -> Self {
        let Wired {
            layout,
            health,
            opened,
            fixed,
            clock: host_clock,
            entropy,
            listener,
            producer,
            ..
        } = wired;
        let calls = Calls::default();
        let mut ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
        let stepper = Stepper::new(ports.clone(), fixed.runner.clone()).expect("a worker");
        ports.clock = Arc::new(tod_core::ports::clock::InMemoryClock::new(
            Timestamp::from_millis(0),
        ));
        let mut board = support::board(&stepper, &health, &opened.spool);
        ports.record_store = Arc::new(Counted {
            inner: ports.record_store,
            calls: calls.clone(),
        });
        ports.blob_store = Arc::new(Counted {
            inner: ports.blob_store,
            calls: calls.clone(),
        });
        let settled = Arc::new(AtomicBool::new(true));
        let turned = Turned(Arc::new(Mutex::new(std::time::Instant::now())));
        let (mut sink, read) = (Sink::new(&layout, &opened), turned.clone());
        let made = std::time::Instant::now();
        assert!((sink.clock)() >= made, "the shipped clock runs");
        sink.clock = Arc::new(move || *read.0.lock().expect("the clock"));
        board.shown.clock = sink.clock.clone();
        let inner = endpoints::handler(Endpoints {
            producer: Arc::clone(&producer),
            spool: Arc::clone(&opened.spool),
            wake,
            stops: support::no_stops(),
            shown: board.shown.clone(),
            ports,
            root: case.root().to_path_buf(),
            sink,
            settled: Arc::clone(&settled),
        });
        let hold: Hold = Arc::default();
        let (read, reads) = mpsc::channel();
        let (held, read) = (Arc::clone(&hold), Mutex::new(read));
        let script: Script = Arc::default();
        let (upload, uploads) = mpsc::channel();
        let (given, upload) = (Arc::clone(&script), Mutex::new(upload));
        let entered = Arc::clone(&calls.entered);
        let handler: Handler = Box::new(move |admission, body| {
            let _disarms = facts::Disarms;
            let gate = held.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(gate) = gate {
                gate.recv_timeout(support::DEADLINE)
                    .expect("the case releases the request");
            }
            let scripted = given.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(mut scripted) = scripted {
                let answer = inner(admission, &mut scripted);
                let _ = std::io::copy(body, &mut std::io::sink());
                let kept = (scripted, answer.code, answer.body.clone());
                let _ = upload
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .send(kept);
                return answer;
            }
            let mut counted = Body { body, read: 0 };
            run(&entered);
            let answer = inner(admission, &mut counted);
            let reading = read.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = reading.send((admission.length(), counted.read));
            answer
        });
        let address = listener.address();
        let serving = listener.serve(handler).expect("the workers start");
        Self {
            serving: Some(serving),
            address,
            client: support::client(keys, true),
            layout,
            producer,
            opened: Some(opened),
            stepper,
            health,
            board,
            calls,
            turned,
            hold,
            reads,
            settled,
            script,
            uploads,
        }
    }

    fn exchange(&self, request: &[u8]) -> Vec<u8> {
        support::exchange(self.address, &self.client, request)
    }

    /// `handled` returns the declared length and the bytes read of the next request the handler answered.
    fn handled(&self) -> (u64, u64) {
        let handled = self.reads.recv_timeout(support::DEADLINE);
        handled.expect("the handler answers within the hang guard")
    }

    fn scripted(&self, upload: Upload, request: &[u8]) -> (Vec<u8>, Scripted) {
        *self.script.lock().unwrap_or_else(PoisonError::into_inner) = Some(upload);
        let answer = self.exchange(request);
        let scripted = self.uploads.recv_timeout(support::DEADLINE);
        (answer, scripted.expect("the handler read the upload"))
    }

    fn close(mut self) {
        drop(self.serving.take());
        drop(self.opened.take());
    }
}

#[derive(Default)]
struct Control {
    woken: bool,
    passes: usize,
    idles: usize,
    done: bool,
}

type Shared = Arc<(Mutex<Control>, Condvar)>;

fn control(shared: &Shared) -> std::sync::MutexGuard<'_, Control> {
    shared.0.lock().unwrap_or_else(PoisonError::into_inner)
}

fn waking(clock: &StoreClock) -> (Wait, Wake, Shared) {
    let shared: Shared = Arc::default();
    let (read, at, lines) = (Arc::clone(&shared), clock.clone(), Arc::clone(&shared));
    std::thread::spawn(move || {
        for line in std::io::BufRead::lines(std::io::stdin().lock()) {
            let line = line.unwrap_or_default();
            let mut held = control(&read);
            match line.split_once(' ') {
                Some(("advance", millis)) => at.advance(millis.parse().expect("a count")),
                _ if line == "pass" => held.passes += 1,
                _ if line == "idle" => held.idles += 1,
                _ => panic!("an unknown line {line:?}"),
            }
            drop(held);
            read.1.notify_all();
        }
        control(&read).done = true;
        read.1.notify_all();
    });
    let woken = Arc::clone(&shared);
    let wake: Wake = Arc::new(move || {
        control(&woken).woken = true;
        woken.1.notify_all();
    });
    let wait: Wait = Box::new(move |_| {
        let mut held = control(&shared);
        loop {
            if held.woken {
                held.woken = false;
                return Woke::Again;
            }
            if held.passes > 0 {
                held.passes -= 1;
                return Woke::Again;
            }
            if held.idles > 0 {
                held.idles -= 1;
                println!("@idle");
                continue;
            }
            if held.done {
                return Woke::Done;
            }
            held = shared.1.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
    });
    (wait, wake, lines)
}

/// `held` prints `@at <mark>` and consumes one parent `pass`, waiting only if none is pending.
fn held(lines: &Shared, mark: &str) {
    println!("@at {mark}");
    let mut held = control(lines);
    while held.passes == 0 {
        assert!(!held.done, "the parent closed its input at {mark}");
        held = lines.1.wait(held).unwrap_or_else(PoisonError::into_inner);
    }
    held.passes -= 1;
}

fn claimed(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed)
}

fn finished(stepped: &Stepped) -> bool {
    matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Ended(EndCause::Finished))
}

fn park(mark: &str) -> ! {
    println!("@at {mark}");
    let _ = std::io::stdout().flush();
    loop {
        std::thread::park();
    }
}

#[test]
fn child() {
    use tod::serve::health::Status;
    let Some((role, words)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    if role == "named" {
        let name = dir.file_name().expect("the case directory's name");
        for spelled in [PathBuf::from("."), Path::new("..").join(name)] {
            let values = std::array::from_fn(|at| words.get(at).cloned());
            let front = tod::forward::named(&spelled, values).is_some();
            println!("\n@named {} {front}", spelled.display());
        }
        return;
    }
    let late = START + tod_core::verbs::LEASE_TERM_MS + 1;
    let clock = StoreClock::at(if role == "late" { late } else { START });
    let (wait, wake, lines) = waking(&clock);
    let woken = !matches!(role.as_str(), "appended" | "spooled" | "late");
    let stops = support::stops(move |stop| match (role.as_str(), stop) {
        ("appended", Stop::Appended) => park("appended"),
        ("claimed", Stop::Stepped(stepped)) if claimed(stepped) => park("claimed"),
        ("finished", Stop::Stepped(stepped)) if finished(stepped) => park("finished"),
        ("written", Stop::Written(Status::Healthy)) => park("written"),
        ("held", Stop::Written(Status::Healthy)) => held(&lines, "written"),
        ("stepped", Stop::Stepped(_)) => held(&lines, "stepped"),
        _ => {}
    });
    let (references, client) = support::given();
    let mut host = support::host(&clock, wait, stops);
    if woken {
        host.wake = wake;
    }
    let status = tod::serve::entry(words, &dir, host, references, &client, Default::default());
    std::process::exit(i32::from(status));
}

struct Up {
    child: support::Child,
    address: SocketAddr,
}

fn spawned(root: &Path, role: &str, stand_in: &support::StandIn) -> support::Child {
    spawned_over(root, role, stand_in, Stdio::piped())
}

fn spawned_over(
    root: &Path,
    role: &str,
    stand_in: &support::StandIn,
    err: Stdio,
) -> support::Child {
    let mut command = support::rerun(CHILD, role, root, &LINE);
    support::give(&mut command, stand_in, &support::references());
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(err);
    support::Child::start(command, role)
}

fn line_of(child: &mut support::Child, token: &str) -> String {
    loop {
        let line = child.line(support::OUT, "");
        if line.contains(token) {
            return line;
        }
    }
}

impl Up {
    fn start(root: &Path, role: &str, stand_in: &support::StandIn) -> Self {
        Self::of(spawned(root, role, stand_in))
    }

    fn of(mut child: support::Child) -> Self {
        let line = line_of(&mut child, tod::serve::STARTED);
        let address = support::started(&line).expect("the start line names the address");
        Self { child, address }
    }

    fn line(&mut self, token: &str) -> String {
        line_of(&mut self.child, token)
    }

    fn send(&mut self, line: &str) {
        self.child.feed(format!("{line}\n").as_bytes());
    }

    fn idle(&mut self) {
        self.send("idle");
        self.line("@idle");
    }

    fn pass(&mut self) {
        self.send("pass");
        self.idle();
    }

    fn exchange(&self, client: &Arc<rustls::ClientConfig>, request: &[u8]) -> Vec<u8> {
        support::exchange(self.address, client, request)
    }

    fn finish(mut self) -> support::Ran {
        self.child.close_input();
        self.child.ended()
    }

    fn kill(self) {
        let ran = self.child.kill();
        assert_eq!(ran.status.signal(), Some(9), "SIGKILL ended the child");
    }
}

/// `listening` reads the address of the one socket that the process `pid` holds in the listening state on
/// 127.0.0.1, from its descriptors and its network namespace's table under `/proc`.
fn listening(pid: u32) -> SocketAddr {
    let descriptors =
        std::fs::read_dir(format!("/proc/{pid}/fd")).expect("the child's descriptors");
    let sockets: Vec<String> = descriptors
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .filter_map(|link| {
            let link = link.to_str()?;
            let inode = link.strip_prefix("socket:[")?.strip_suffix(']')?;
            Some(inode.to_owned())
        })
        .collect();
    let table = std::fs::read_to_string(format!("/proc/{pid}/net/tcp")).expect("the table");
    let prefix = format!("{:08X}:", u32::from_ne_bytes([127, 0, 0, 1]));
    let found: Vec<SocketAddr> = table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (local, state, inode) = (fields.get(1)?, fields.get(3)?, fields.get(9)?);
            let port = local.strip_prefix(prefix.as_str())?;
            let held = *state == "0A" && sockets.iter().any(|socket| socket == inode);
            let port = u16::from_str_radix(port, 16).ok()?;
            held.then(|| SocketAddr::from(([127, 0, 0, 1], port)))
        })
        .collect();
    assert_eq!(found.len(), 1, "one listening socket: {found:?}");
    found[0]
}

fn health(up: &Up, client: &Arc<rustls::ClientConfig>) -> serde_json::Value {
    support::document(&up.exchange(client, &get("/v1/health")))
}

fn accepted(up: &Up, client: &Arc<rustls::ClientConfig>) -> Option<u64> {
    health(up, client)["sources"][0]["accepted"].as_u64()
}

fn spool_of(answer: &[u8]) -> String {
    let ran = support::document(answer);
    let out = ran["out"].as_array().expect("the lines");
    let spool = out.iter().filter_map(serde_json::Value::as_str);
    let found: Vec<&str> = spool.filter(|line| line.starts_with("spool ")).collect();
    let [line] = found[..] else {
        panic!("one spool line: {ran}")
    };
    line.to_owned()
}

fn intake(document: &serde_json::Value) -> &serde_json::Value {
    let sources = document["sources"].as_array().expect("a list of sources");
    assert_eq!(sources.len(), 1, "one source");
    assert_eq!(sources[0]["source"], "intake");
    &sources[0]
}

fn quiet() -> Wake {
    Arc::new(|| {})
}

fn settle(case: &Case) {
    let clock = StoreClock::at(START);
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(support::entry(support::line(), case.root(), host), 0);
}

mod ep_1_intake_reads_three_members {
    use super::*;

    fn padded(id: &str, length: usize) -> Vec<u8> {
        let head = format!(r#"{{"v":1,"feed":"mail","id":"{id}","body":""#);
        let pad = length - head.len() - 2;
        format!("{head}{}\"}}", "x".repeat(pad)).into_bytes()
    }

    fn accepted_rows() -> Vec<(String, Vec<u8>)> {
        let feed = "a".repeat(59);
        let id = "i".repeat(256);
        vec![
            ("sender's form".into(), event("mail", "a", "hello")),
            ("feed at 59".into(), event(&feed, "b", "x")),
            ("id at 256".into(), event("mail", &id, "x")),
            ("alphabet".into(), event("m_a-i.l9", "c", "x")),
            ("members absent".into(), br#"{"v":1,"feed":"mail","id":"d"}"#.to_vec()),
            ("escaped id".into(), br#"{"id":"e\u0041","feed":"mail","v":1}"#.to_vec()),
            ("repeated other".into(), br#"{"v":1,"feed":"mail","id":"f","x":1,"x":2}"#.to_vec()),
            ("names a task".into(), br#"{"v":1,"feed":"mail","id":"g","task":"00000000000000000000000000000001","correlation_id":"c","subjects":["s"]}"#.to_vec()),
            ("body at the bound".into(), padded("h", 1_048_576)),
            (" leading space".into(), b" {\"v\":1,\"feed\":\"mail\",\"id\":\"j\"} ".to_vec()),
            ("body nested".into(), br#"{"v":1,"feed":"mail","id":"k","at":1,"body":{"to":["a",{"b":null}],"n":null,"list":[]}}"#.to_vec()),
        ]
    }

    fn refused_rows() -> Vec<(&'static str, Vec<u8>)> {
        let feed = "a".repeat(60);
        let id = "i".repeat(257);
        vec![
            ("empty body", Vec::new()),
            ("feed empty", event("", "a", "x")),
            ("feed at 60", event(&feed, "a", "x")),
            ("feed upper", event("Mail", "a", "x")),
            ("feed space", event("ma il", "a", "x")),
            ("id empty", event("mail", "", "x")),
            ("id at 257", event("mail", &id, "x")),
            ("v 2", br#"{"v":2,"feed":"mail","id":"a"}"#.to_vec()),
            ("v 1.0", br#"{"v":1.0,"feed":"mail","id":"a"}"#.to_vec()),
            ("v text", br#"{"v":"1","feed":"mail","id":"a"}"#.to_vec()),
            ("v absent", br#"{"feed":"mail","id":"a"}"#.to_vec()),
            ("feed absent", br#"{"v":1,"id":"a"}"#.to_vec()),
            ("id absent", br#"{"v":1,"feed":"mail"}"#.to_vec()),
            (
                "id repeated",
                br#"{"v":1,"feed":"mail","id":"a","id":"b"}"#.to_vec(),
            ),
            (
                "feed repeated",
                br#"{"v":1,"feed":"mail","feed":"mail","id":"a"}"#.to_vec(),
            ),
            (
                "v repeated",
                br#"{"v":1,"v":1,"feed":"mail","id":"a"}"#.to_vec(),
            ),
            ("id a number", br#"{"v":1,"feed":"mail","id":1}"#.to_vec()),
            (
                "malformed tail",
                br#"{"v":1,"feed":"mail","id":"a"}x"#.to_vec(),
            ),
            (
                "second object",
                br#"{"v":1,"feed":"mail","id":"a"}{}"#.to_vec(),
            ),
            ("an array", br#"[1,"mail","a"]"#.to_vec()),
            ("unclosed", br#"{"v":1,"feed":"mail","id":"a""#.to_vec()),
            (
                "invalid UTF-8 unread",
                [
                    &br#"{"v":1,"feed":"mail","id":"a","body":""#[..],
                    &[0xff, 0xfe],
                    b"\"}",
                ]
                .concat(),
            ),
            (
                "malformed nested body",
                br#"{"v":1,"feed":"mail","id":"a","body":{"to":[1,}}"#.to_vec(),
            ),
        ]
    }

    #[test]
    fn the_table_reads_202_for_the_rule_and_400_with_the_last_position_unchanged_for_the_rest() {
        let case = Case::new("ep-1-table");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let reader = spool(&served.layout);
        let source = support::source();
        for (row, body) in refused_rows() {
            let before = reader.last(&source).expect("last");
            let answer = served.exchange(&post("/v1/intake", &body));
            assert_eq!(answer, REFUSED, "{row}");
            assert_eq!(
                reader.last(&source).expect("last"),
                before,
                "{row}: nothing appended"
            );
        }
        let start = reader.last(&source).expect("last");
        let rows = accepted_rows();
        for (row, body) in &rows {
            let answer = served.exchange(&post("/v1/intake", body));
            assert_eq!(answer, ACCEPTED, "{row}");
        }
        let read = reader.read(&source, start, rows.len() + 1).expect("a read");
        assert_eq!(read.arrivals().len(), rows.len());
        for ((row, body), arrival) in rows.iter().zip(read.arrivals()) {
            assert_eq!(
                arrival.payload(),
                body.as_slice(),
                "{row}: the body byte for byte"
            );
            assert!(arrival.subjects().is_empty(), "{row}");
            assert_eq!(
                (arrival.task(), arrival.correlation_id()),
                (None, None),
                "{row}"
            );
        }
        let stored: Vec<(&str, &str)> = read
            .arrivals()
            .iter()
            .map(|arrival| (arrival.key().as_str(), arrival.kind().as_str()))
            .collect();
        let (long_feed, long_id) = (format!("feed.{}", "a".repeat(59)), "i".repeat(256));
        let expected = [
            ("a", "feed.mail"),
            ("b", long_feed.as_str()),
            (long_id.as_str(), "feed.mail"),
            ("c", "feed.m_a-i.l9"),
            ("d", "feed.mail"),
            ("eA", "feed.mail"),
            ("f", "feed.mail"),
            ("g", "feed.mail"),
            ("h", "feed.mail"),
            ("j", "feed.mail"),
            ("k", "feed.mail"),
        ];
        assert_eq!(stored, expected, "each key decoded and each kind");
        drop(reader);
        served.close();
        settle(&case);
        let records = support::open_records(&case.layout(), &clock);
        let events = support::events(&records);
        assert_eq!(
            events.len(),
            rows.len(),
            "each 202 row has its event: {events:?}"
        );
        let cursor = records.get(&Key::SourceCursor(source));
        let Some(Record::SourceCursor(cursor)) =
            cursor.expect("a read").map(|row| row.into_record())
        else {
            panic!("the cursor");
        };
        assert_eq!(cursor.last_failure, None, "the take-in refused no arrival");
        case.finish();
    }
}

fn short(served: &Served, request: &[u8]) -> Vec<u8> {
    let name = rustls::pki_types::ServerName::try_from("localhost").expect("a name");
    let tls = rustls::ClientConnection::new(Arc::clone(&served.client), name).expect("a client");
    let socket = std::net::TcpStream::connect(served.address).expect("a connection");
    socket
        .set_read_timeout(Some(support::DEADLINE))
        .expect("the probe's hang guard");
    let mut stream = rustls::StreamOwned::new(tls, socket);
    stream.write_all(request).expect("the request goes");
    stream.conn.send_close_notify();
    stream.flush().expect("the close alert goes");
    stream
        .sock
        .shutdown(std::net::Shutdown::Write)
        .expect("the write half ends");
    let mut answer = Vec::new();
    let read = stream.read_to_end(&mut answer);
    let late = |error: &std::io::Error| {
        use std::io::ErrorKind::{TimedOut, WouldBlock};
        matches!(error.kind(), WouldBlock | TimedOut)
    };
    assert!(!read.as_ref().is_err_and(late), "the hang guard ran out");
    answer
}

mod ep_3_intake_durable_before_202 {
    use super::*;

    #[test]
    fn the_wake_follows_the_append_and_the_answers_carry_their_header_sets() {
        let case = Case::new("ep-3-wake");
        let clock = StoreClock::at(START);
        settle(&case);
        let layout = case.layout();
        let woken = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&woken);
        let read = layout.clone();
        let wake: Wake = Arc::new(move || {
            let last = spool(&read).last(&support::source()).expect("last");
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(last);
        });
        let served = Served::new(&case, &clock, wake);
        let start = last(&layout);
        let mut answers = Vec::new();
        for id in ["a", "b"] {
            let answer = served.exchange(&post("/v1/intake", &event("mail", id, "x")));
            assert_eq!(answer, ACCEPTED);
            answers.push(answer);
        }
        let woken = woken.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let after =
            |count: u64| tod_core::records::Position::new(start.get() + count).expect("a position");
        assert_eq!(
            woken,
            [after(1), after(2)],
            "each wake reads its own append"
        );
        let answer = served.exchange(&post("/v1/intake", b"{}"));
        assert_eq!(answer, REFUSED);
        let body = support::parts(&answers[0]).2;
        let golden: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
        assert_eq!(members(&golden), ["v"], "the answer's members");
        served.close();
        case.finish();
    }

    #[test]
    fn an_append_that_kills_the_producer_answers_503_with_0_bytes_and_one_wake_behind_it() {
        let case = Case::new("ep-3-dead");
        let clock = StoreClock::at(START);
        settle(&case);
        let layout = case.layout();
        let seen: Arc<Mutex<Vec<bool>>> = Arc::default();
        let slot: Arc<Mutex<Option<Arc<IntakeSpool>>>> = Arc::default();
        let (sampled, handle) = (Arc::clone(&seen), Arc::clone(&slot));
        let wake: Wake = Arc::new(move || {
            let handle = handle
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            let dead = handle.is_some_and(|handle| handle.is_dead());
            sampled
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(dead);
        });
        let served = Served::new(&case, &clock, wake);
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&served.producer));
        let before = last(&layout);
        let connection = orphan(&layout);
        assert!(!served.producer.is_dead(), "a live producer handle");
        let answer = served.exchange(&post("/v1/intake", &event("mail", "a", "x")));
        assert_eq!(answer, support::UNAVAILABLE, "the exact 503");
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        assert_eq!(
            seen,
            [true],
            "one wake, behind the append that closed the handle"
        );
        connection
            .execute("DELETE FROM delivery WHERE position = 1", [])
            .expect("the damage goes");
        drop(connection);
        assert_eq!(last(&layout), before, "nothing appended");
        served.close();
        case.finish();
    }

    #[test]
    fn a_dead_producer_handle_answers_503_with_0_bytes_and_leaves_the_last_position() {
        let case = Case::new("ep-3-dead-on-entry");
        let clock = StoreClock::at(START);
        settle(&case);
        let layout = case.layout();
        let served = Served::new(&case, &clock, quiet());
        let producer = Arc::clone(&served.producer);
        let connection = orphan(&layout);
        let source = support::source();
        assert!(producer.last(&source).is_err(), "the read meets the damage");
        assert!(
            producer.is_dead(),
            "the damage leaves the producer handle dead"
        );
        connection
            .execute("DELETE FROM delivery WHERE position = 1", [])
            .expect("the damage goes");
        drop(connection);
        let before = last(&layout);
        let answer = served.exchange(&post("/v1/intake", &event("mail", "a", "x")));
        assert_eq!(answer, support::UNAVAILABLE, "the exact 503");
        assert_eq!(last(&layout), before, "nothing appended");
        drop(producer);
        served.close();
        case.finish();
    }

    #[test]
    fn an_admitted_post_larger_than_the_sockets_buffer_reads_the_endpoints_status_line() {
        let case = Case::new("ep-3-large");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let length = 1_048_576;
        let head = br#"{"v":1,"feed":"mail","id":"large","body":""#;
        let mut body = head.to_vec();
        body.resize(length - 2, b'x');
        body.extend_from_slice(b"\"}");
        let answer = served.exchange(&post("/v1/intake", &body));
        assert_eq!(answer, ACCEPTED, "the event's answer reaches the client");
        assert_eq!(
            served.handled(),
            (length as u64, length as u64),
            "read whole"
        );
        let refused = vec![b'x'; length];
        let answer = served.exchange(&post("/v1/intake", &refused));
        assert_eq!(answer, REFUSED, "the refusal reaches the client");
        assert_eq!(
            served.handled(),
            (length as u64, length as u64),
            "read whole"
        );
        let bound = tod_listener_https::Action::Operator.bound();
        let operator = vec![b' '; bound as usize];
        let answer = served.exchange(&post("/v1/operator", &operator));
        assert_eq!(answer, REFUSED, "the operator's refusal reaches the client");
        assert_eq!(served.handled(), (bound, bound), "read whole");
        let mut padded = br#"{"v":1,"command":"status"}"#.to_vec();
        padded.resize(bound as usize, b' ');
        let answer = served.exchange(&post("/v1/operator", &padded));
        assert_eq!(
            status_line(&answer),
            "HTTP/1.1 200 OK",
            "a padded command runs"
        );
        assert_eq!(served.handled(), (bound, bound), "read whole");
        served.close();
        case.finish();
    }

    #[test]
    fn a_body_that_ends_before_its_declared_length_reads_503_and_a_resend_reads_202() {
        let case = Case::new("ep-3-short");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let source = support::source();
        let before = last(&served.layout);
        let body = event("mail", "short", "x");
        let answer = short(&served, &declared("/v1/intake", &body, body.len() + 1));
        assert_eq!(answer, support::UNAVAILABLE, "the sender keeps the event");
        assert_eq!(last(&served.layout), before, "nothing appended");
        let records = support::open_records(&served.layout, &clock);
        let versions = support::versioned(&records);
        let pause = br#"{"v":1,"command":"pause"}"#;
        let calls = served.calls.count();
        let answer = short(&served, &declared("/v1/operator", pause, pause.len() + 1));
        assert_eq!(answer, support::UNAVAILABLE, "no command ran");
        assert_eq!(served.calls.count(), calls, "no store call");
        assert_eq!(
            support::versioned(&records),
            versions,
            "every version unchanged"
        );
        assert_eq!(served.exchange(&post("/v1/intake", &body)), ACCEPTED);
        let read = spool(&served.layout)
            .read(&source, before, 2)
            .expect("a read");
        assert_eq!(read.arrivals().len(), 1, "one append");
        assert_eq!(read.arrivals()[0].payload(), body.as_slice());
        drop(records);
        served.close();
        case.finish();
    }

    #[test]
    fn a_read_that_fails_ends_the_reading_and_the_handler_answers_the_empty_503() {
        use tod_listener_https::Code;
        let case = Case::new("ep-3-failing-read");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let upload = Upload {
            left: 8192,
            fails_at: Some(4096),
        };
        let request = post("/v1/intake", &[b'x'; 8192]);
        let (sent, (failing, code, body)) = served.scripted(upload, &request);
        assert_eq!(failing.left, 4096, "a read that fails ends the reading");
        assert_eq!((code, body), (Code::Unavailable, Vec::new()));
        assert_eq!(
            sent,
            support::UNAVAILABLE,
            "the handler's answer on the wire"
        );
        served.close();
        case.finish();
    }
}

mod ep_5_intake_repeat_is_one_event {
    use super::*;

    #[test]
    fn two_bodies_under_one_id_and_a_third_post_after_handled_leave_one_event_and_one_task() {
        let case = Case::new("ep-5-repeat");
        let clock = StoreClock::at(START);
        let (first, second) = (
            event("mail", "one", "first"),
            event("chat", "one", "second"),
        );
        let served = Served::new(&case, &clock, quiet());
        let start = last(&served.layout);
        assert_eq!(served.exchange(&post("/v1/intake", &first)), ACCEPTED);
        assert_eq!(served.exchange(&post("/v1/intake", &second)), ACCEPTED);
        assert_eq!(last(&served.layout).get(), start.get() + 2, "two positions");
        served.close();
        settle(&case);
        let held = |clock: &StoreClock| {
            let events = support::delivered_arrivals(&case.layout(), clock, &[sent(&first)]);
            let records = support::open_records(&case.layout(), clock);
            (events[0].clone(), support::tasks(&records).remove(0))
        };
        let (event, task) = held(&clock);
        let served = Served::new(&case, &clock, quiet());
        let before = last(&served.layout);
        assert_eq!(
            served.exchange(&post("/v1/intake", &second)),
            ACCEPTED,
            "a post after handled"
        );
        assert_eq!(
            last(&served.layout).get(),
            before.get() + 1,
            "one more position"
        );
        served.close();
        settle(&case);
        let (again, done) = held(&clock);
        let identity = |event: &tod_core::records::Event| {
            (event.id, event.task, event.payload_hash, event.kind.clone())
        };
        assert_eq!(identity(&again), identity(&event), "the first event stands");
        assert_eq!(done, task, "no second run");
        case.finish();
    }
}

fn operator(word: &str, task: Option<&str>) -> Vec<u8> {
    let task = task
        .map(|task| format!(r#","task":"{task}""#))
        .unwrap_or_default();
    post(
        "/v1/operator",
        format!(r#"{{"v":1,"command":"{word}"{task}}}"#).as_bytes(),
    )
}

fn task_id() -> String {
    let at = Timestamp::from_millis(0xabc_def);
    TaskId::mint(at, 0xfed).expect("an id").to_string()
}

mod ep_7_operator_closed_route {
    use super::*;

    const OTHER_WORDS: [&str; 4] = ["load", "drill", "drill-holder", "serve"];

    #[test]
    fn the_four_forms_read_200_and_every_other_form_reads_400_with_no_store_call() {
        let case = Case::new("ep-7-closed");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let id = task_id();
        let mut bodies: Vec<Vec<u8>> = OTHER_WORDS
            .iter()
            .chain(&["stat", "Status", ""])
            .map(|word| format!(r#"{{"v":1,"command":"{word}"}}"#).into_bytes())
            .collect();
        for word in ["status", "pause", "resume"] {
            bodies.push(format!(r#"{{"v":1,"command":{{"{word}":null}}}}"#).into_bytes());
            bodies.push(format!(r#"{{"v":1,"command":"{word}","task":null}}"#).into_bytes());
        }
        bodies.extend([
            format!(r#"{{"v":1,"command":{{"cancel":null}},"task":"{id}"}}"#).into_bytes(),
            br#"{"v":1,"command":["pause"]}"#.to_vec(),
            br#"{"v":1,"command":null}"#.to_vec(),
            br#"{"v":1,"command":1}"#.to_vec(),
            br#"{"v":1,"command":"cancel"}"#.to_vec(),
            format!(r#"{{"v":1,"command":"status","task":"{id}"}}"#).into_bytes(),
            br#"{"v":1,"command":"status","x":1}"#.to_vec(),
            br#"{"v":2,"command":"status"}"#.to_vec(),
            br#"{"command":"status"}"#.to_vec(),
            br#"{"v":1,"command":"status","command":"status"}"#.to_vec(),
            br#"{"v":1,"command":"cancel","task":null}"#.to_vec(),
            br#"{"v":1,"command":"cancel","task":"0123"}"#.to_vec(),
            format!(
                r#"{{"v":1,"command":"cancel","task":"{}"}}"#,
                id.to_uppercase()
            )
            .into_bytes(),
            br#"["status"]"#.to_vec(),
            br#"{"v":1,"command":"status"}x"#.to_vec(),
            Vec::new(),
        ]);
        let records = support::open_records(&served.layout, &clock);
        for body in bodies {
            let (before, calls) = (support::versioned(&records), served.calls.count());
            let answer = served.exchange(&post("/v1/operator", &body));
            let shown = String::from_utf8_lossy(&body);
            assert_eq!(answer, REFUSED, "{shown}");
            assert_eq!(served.calls.count(), calls, "{shown}: no store call");
            assert_eq!(support::versioned(&records), before, "{shown}");
        }
        let calls = served.calls.count();
        let escaped = post("/v1/operator", br#"{"v":1,"command":"st\u0061tus"}"#);
        assert_eq!(status_line(&served.exchange(&escaped)), "HTTP/1.1 200 OK");
        assert!(
            served.calls.count() > calls,
            "a command that ran calls the store"
        );
        for (word, task) in [
            ("status", None),
            ("pause", None),
            ("resume", None),
            ("cancel", Some(id.as_str())),
        ] {
            let answer = served.exchange(&operator(word, task));
            assert_eq!(status_line(&answer), "HTTP/1.1 200 OK", "{word}");
        }
        drop(records);
        served.close();
        case.finish();
    }

    #[test]
    fn the_binarys_word_version_reads_400_with_no_store_call() {
        let line = tod::cli::line([std::ffi::OsString::from("version")]);
        assert_eq!(line, Ok(tod::cli::Line::Version), "a word of the binary");
        let case = Case::new("ep-7-version");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let records = support::open_records(&served.layout, &clock);
        let (before, calls) = (support::versioned(&records), served.calls.count());
        let answer = served.exchange(&operator("version", None));
        assert_eq!(answer, REFUSED);
        assert_eq!(served.calls.count(), calls, "no store call");
        assert_eq!(support::versioned(&records), before);
        drop(records);
        served.close();
        case.finish();
    }
}

mod ep_8_operator_answer_is_the_command {
    use super::*;
    use tod_core::records::{ScopeId, Serves, Task, TaskState};

    fn ran(answer: &[u8]) -> (u64, Vec<String>, Vec<String>) {
        let ran = support::document(answer);
        assert_eq!(members(&ran), ["err", "exit", "out", "v"]);
        assert_eq!(ran["v"], serde_json::json!(1), "the integer 1");
        let lines = |name: &str| {
            let lines = ran[name].as_array().expect("a list");
            lines
                .iter()
                .map(|line| line.as_str().expect("a line").to_owned())
                .collect()
        };
        (
            ran["exit"].as_u64().expect("an exit"),
            lines("out"),
            lines("err"),
        )
    }

    fn binary(case: &Case, clock: &StoreClock, words: &[&str]) -> (u64, Vec<String>, Vec<String>) {
        let command = tod::cli::parse(support::words(words)).expect("the binary's words");
        let ports = support::operator_ports(&case.layout(), clock);
        let spool = spool(&case.layout());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let zero = tod::operator::Beside {
            host: Some(Box::new(|| Timestamp::from_millis(0))),
            service: None,
            spooled: Some(tod::serve::status::read(&spool, None, None)),
        };
        let exit = tod::operator::run_with(&command, &ports, &zero, &mut out, &mut err);
        let lines = |text: &[u8]| {
            String::from_utf8_lossy(text)
                .lines()
                .map(str::to_owned)
                .collect()
        };
        (exit as u64, lines(&out), lines(&err))
    }

    #[test]
    fn pause_answers_with_the_commit_outcome() {
        let case = Case::new("ep-8-commit");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        let request = operator("pause", None);
        let (proceed, release) = mpsc::channel();
        let (entered, waiting) = mpsc::channel();
        *served.calls.refuse_commit.lock().unwrap() = Some(Box::new(move || {
            entered.send(()).unwrap();
            release
                .recv_timeout(support::DEADLINE)
                .expect("the case releases the commit");
        }));
        let mut peer = served.peer();
        let guard = Some(support::DEADLINE);
        peer.sock.set_read_timeout(guard).expect("the hang guard");
        peer.sock.set_write_timeout(guard).expect("the hang guard");
        use std::io::{Read, Write};
        peer.write_all(&request).unwrap();
        peer.flush().unwrap();
        waiting
            .recv_timeout(support::DEADLINE)
            .expect("the handler enters the commit");
        peer.sock.set_nonblocking(true).unwrap();
        let observed = peer.read(&mut [0; 1]);
        peer.sock.set_nonblocking(false).unwrap();
        proceed.send(()).unwrap();
        assert_eq!(observed.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        let mut response = Vec::new();
        let read = peer.read_to_end(&mut response);
        let late = |error: &std::io::Error| {
            use std::io::ErrorKind::{TimedOut, WouldBlock};
            matches!(error.kind(), WouldBlock | TimedOut)
        };
        assert!(!read.as_ref().is_err_and(late), "the hang guard ran out");
        let (exit, out, err) = ran(&response);
        assert_eq!(exit, 1);
        assert!(out.is_empty());
        let line = "tod pause: the commit's outcome is unknown; tod status shows whether the store is paused";
        assert_eq!(err, [line]);
        assert_eq!(ran(&served.exchange(&request)).0, 0);
        served.close();
        case.finish();
    }

    fn planted(case: &Case, clock: &StoreClock) -> Task {
        let records = support::open_records(&case.layout(), clock);
        let scope = support::registered(&records);
        let at = Timestamp::from_millis(START);
        let id = TaskId::mint(at, 0x5ca).expect("a task id");
        let task = Task::new(id, Serves::Goal, scope, CompartmentId::of(scope), at);
        records
            .commit(Transaction::new().put(Record::Task(task.clone()), Expect::Absent))
            .expect("one pending task");
        task
    }

    fn stored(case: &Case, clock: &StoreClock, id: TaskId) -> Task {
        let records = support::open_records(&case.layout(), clock);
        let tasks = support::tasks(&records);
        tasks
            .into_iter()
            .find(|task| task.id == id)
            .expect("the task")
    }

    #[test]
    fn each_command_answers_the_binarys_status_and_lines_and_a_repeat_the_same_rows() {
        let case = Case::new("ep-8-equal");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            served.exchange(&post("/v1/intake", &event("mail", "a", "x"))),
            ACCEPTED
        );
        served.close();
        settle(&case);
        let done = support::tasks(&support::open_records(&case.layout(), &clock))[0]
            .id
            .to_string();
        let served = Served::new(&case, &clock, quiet());
        let root = case.root().display().to_string();
        let absent = task_id();
        let rows = [
            ("status", None),
            ("pause", None),
            ("status", None),
            ("resume", None),
            ("cancel", Some(absent.as_str())),
            ("cancel", Some(done.as_str())),
        ];
        for (word, task) in rows {
            let answer = served.exchange(&operator(word, task));
            let words: Vec<&str> = [word, root.as_str()].into_iter().chain(task).collect();
            assert_eq!(
                ran(&answer),
                binary(&case, &clock, &words),
                "{word} {task:?}"
            );
        }
        let records = support::open_records(&case.layout(), &clock);
        for (word, task) in [
            ("pause", None),
            ("resume", None),
            ("cancel", Some(absent.as_str())),
        ] {
            let first = ran(&served.exchange(&operator(word, task)));
            let rows = support::versioned(&records);
            let second = ran(&served.exchange(&operator(word, task)));
            assert_eq!(first.0, second.0, "{word}: the same exit");
            assert_eq!(support::versioned(&records), rows, "{word}: the same rows");
        }
        drop(records);
        served.close();
        case.finish();
    }

    #[test]
    fn a_cancel_of_a_pending_task_answers_the_binarys_line_and_a_repeat_the_same_rows() {
        let (case, twin) = (Case::new("ep-8-cancel"), Case::new("ep-8-twin"));
        let clock = StoreClock::at(START);
        settle(&case);
        settle(&twin);
        let (task, other) = (planted(&case, &clock), planted(&twin, &clock));
        assert_eq!(task.id, other.id, "one task id on both roots");
        let served = Served::new(&case, &clock, quiet());
        let id = task.id.to_string();
        let answer = ran(&served.exchange(&operator("cancel", Some(&id))));
        let cancelled = stored(&case, &clock, task.id);
        assert_eq!(
            cancelled.state,
            TaskState::Cancelled,
            "the endpoint's cancel"
        );
        assert_eq!(
            cancelled.fencing_token.get(),
            task.fencing_token.get() + 1,
            "the fencing token rises"
        );
        let root = twin.root().display().to_string();
        let words = ["cancel", root.as_str(), id.as_str()];
        assert_eq!(answer, binary(&twin, &clock, &words), "the binary's cancel");
        assert_eq!(answer.1, [format!("task id={id} state=cancelled")]);
        let records = support::open_records(&case.layout(), &clock);
        let rows = support::versioned(&records);
        let again = ran(&served.exchange(&operator("cancel", Some(&id))));
        assert_eq!(again.0, answer.0, "the same exit");
        assert_eq!(support::versioned(&records), rows, "the same rows");
        drop(records);
        served.close();
        twin.finish();
        case.finish();
    }

    #[test]
    fn a_status_that_records_a_stale_alert_answers_the_binarys_lines_on_a_twin_root() {
        let (case, twin) = (Case::new("ep-8-stale"), Case::new("ep-8-stale-twin"));
        let clock = StoreClock::at(START);
        settle(&case);
        settle(&twin);
        let served = Served::new(&case, &clock, quiet());
        clock.advance(tod::serve::setup::STALE_AFTER_MS + 1);
        let records = support::open_records(&case.layout(), &clock);
        let before = support::rows(&records, RecordKind::Note).len();
        let answer = ran(&served.exchange(&operator("status", None)));
        let notes = support::rows(&records, RecordKind::Note).len();
        assert_eq!(notes, before + 1, "the endpoint's status records the alert");
        let root = twin.root().display().to_string();
        let words = ["status", root.as_str()];
        assert_eq!(answer, binary(&twin, &clock, &words), "the binary's status");
        drop(records);
        served.close();
        twin.finish();
        case.finish();
    }

    #[test]
    fn a_pause_whose_caller_closes_before_the_answer_stands_and_the_host_answers_on() {
        let case = Case::new("ep-8-closed");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let (release, held) = mpsc::channel();
        *served.hold.lock().unwrap_or_else(PoisonError::into_inner) = Some(held);
        let mut stream = served.peer();
        stream
            .write_all(&operator("pause", None))
            .and_then(|()| stream.flush())
            .expect("the request goes");
        drop(stream);
        release.send(()).expect("the handler waits for the release");
        assert_eq!(served.handled().0, 25, "the pause's body");
        let records = support::open_records(&case.layout(), &clock);
        let scope = records.get(&Key::Scope(ScopeId::STORE)).expect("a read");
        let paused = scope.map(|row| match row.into_record() {
            Record::Scope(scope) => scope.paused_at.is_some(),
            other => panic!("{other:?}"),
        });
        assert_eq!(paused, Some(true), "the pause stands");
        let notes = support::rows(&records, RecordKind::Note);
        assert_eq!(notes.len(), 1, "the pause's alert note: {notes:?}");
        let rows = support::versioned(&records);
        let answer = ran(&served.exchange(&operator("pause", None)));
        assert_eq!(answer.0, 0, "the host answers on a new connection");
        assert_eq!(
            support::versioned(&records),
            rows,
            "a repeat leaves the rows"
        );
        drop(records);
        served.close();
        case.finish();
    }

    #[test]
    fn a_pause_or_a_resume_that_a_store_refuses_answers_the_stores_cause() {
        let case = Case::new("ep-8-refused");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        support::pause(&served.layout, &clock);
        support::resume(&served.layout, &clock);
        let compartment = served.layout.data().join("blobs");
        let compartment = compartment.join("ffffffffffffffffffffffffffffffff.db");
        let second = case.root().join("second-name.db");
        std::fs::hard_link(&compartment, &second).expect("a second name of the compartment's file");
        let records = support::open_records(&served.layout, &clock);
        let rows = support::versioned(&records);
        let paused = ran(&served.exchange(&operator("pause", None)));
        let line = r#"tod pause: a store is unavailable: refused: the compartment's file: Unsupported { check: "refuse a linked compartment's file" }"#;
        assert_eq!(paused, (1, Vec::new(), vec![line.to_owned()]));
        assert_eq!(
            support::versioned(&records),
            rows,
            "the pause stored nothing"
        );
        served.calls.fail_now();
        let resumed = ran(&served.exchange(&operator("resume", None)));
        let line = "tod resume: a store is unavailable: unavailable: a planted fault";
        assert_eq!(resumed, (1, Vec::new(), vec![line.to_owned()]));
        assert_eq!(
            support::versioned(&records),
            rows,
            "the resume stored nothing"
        );
        drop(records);
        served.close();
        let held = Case::new("ep-8-refused-paused");
        let clock = StoreClock::at(START);
        let served = Served::new(&held, &clock, quiet());
        support::pause(&served.layout, &clock);
        let records = support::open_records(&served.layout, &clock);
        let scope = records.get(&Key::Scope(ScopeId::STORE)).expect("a read");
        let paused = scope.map(|row| match row.into_record() {
            Record::Scope(scope) => scope.paused_at.is_some(),
            other => panic!("{other:?}"),
        });
        assert_eq!(paused, Some(true), "the pause stands ahead of the resume");
        let rows = support::versioned(&records);
        served.calls.fail_now();
        let resumed = ran(&served.exchange(&operator("resume", None)));
        assert_eq!(resumed, (1, Vec::new(), vec![line.to_owned()]));
        assert_eq!(
            support::versioned(&records),
            rows,
            "the refused resume leaves the pause"
        );
        drop(records);
        served.close();
        held.finish();
        case.finish();
    }
}

mod ep_13_reports_complete_lines {
    use super::*;
    use tod_core::ports::destination::Destination;

    fn reports(served: &Served) -> serde_json::Value {
        let document = support::document(&served.exchange(&get("/v1/reports")));
        assert_eq!(
            members(&document),
            ["costs_at_ms", "cutoff", "facts", "next", "reports", "v"]
        );
        document
    }

    pub(super) fn listed(lines: &[&[u8]], facts: &[&str]) -> Vec<u8> {
        let bytes: usize = lines.iter().map(|line| line.len() + 1).sum();
        let costs_at = (!lines.is_empty()).then_some(START);
        page(lines, facts, (lines.len(), bytes), "null", costs_at)
    }

    pub(super) fn page(
        lines: &[&[u8]],
        facts: &[&str],
        (count, bytes): (usize, usize),
        next: &str,
        costs_at: Option<u64>,
    ) -> Vec<u8> {
        let costs_at = costs_at.map_or("null".to_owned(), |at| at.to_string());
        let totals = format!(
            r#"],"cutoff":{{"lines":{count},"bytes":{bytes}}},"next":{next},"costs_at_ms":{costs_at}}}"#
        );
        let lines = lines.join(&b","[..]);
        let facts = facts.join(",");
        [
            &br#"{"v":1,"reports":["#[..],
            &lines,
            br#"],"facts":["#,
            facts.as_bytes(),
            totals.as_bytes(),
        ]
        .concat()
    }

    pub(super) fn unheld(operation: &tod_core::records::Operation) -> String {
        let key = support::hex(operation.id.as_bytes());
        format!(r#"{{"key":"{key}","at_ms":null,"cost_billionths":null}}"#)
    }

    #[test]
    fn reports_recognizes_the_wired_sink_when_its_path_returns() {
        let case = Case::new("ep-13-wired");
        let keys = support::keys();
        let wired = support::wired_with(case.root(), &StoreClock::at(START), &keys);
        let path = wired.layout.data().join(SINK);
        let held = case.root().join("held-sink");
        std::fs::rename(&path, &held).unwrap();
        let served = Served::from_wired(&case, &keys, wired, quiet());
        std::fs::rename(held, path).unwrap();
        assert_eq!(reports(&served)["reports"], serde_json::json!([]));
        served.close();
        case.finish();
    }

    pub(super) fn report() -> (tod_core::records::Operation, Vec<u8>) {
        let mut operation = facts::operation("report", facts::task(2), START);
        operation.state = tod_core::records::OperationState::Dispatched;
        (operation, facts::REPORT.to_vec())
    }

    #[test]
    fn the_list_holds_each_complete_line_verbatim_and_an_unreadable_sink_reads_503() {
        let case = Case::new("ep-13-reports");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            reports(&served)["reports"],
            serde_json::json!([]),
            "a fresh root"
        );
        for id in ["a", "b", "c"] {
            assert_eq!(
                served.exchange(&post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        served.close();
        settle(&case);
        support::ended(&support::open_records(&case.layout(), &clock), 3);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            reports(&served)["reports"],
            serde_json::json!([]),
            "three events ran"
        );
        let sink = served.layout.data().join(SINK);
        let file =
            tod_destination_file::FileDestination::open(&sink).expect("the sink's own handle");
        let (operation, payload) = report();
        file.deliver(&operation, &payload).expect("one line");
        let line = std::fs::read(&sink).expect("the sink");
        let answer = served.exchange(&get("/v1/reports"));
        let body = support::parts(&answer).2;
        let (first, unheld) = (&line[..line.len() - 1], unheld(&operation));
        let expected = listed(&[first], &[&unheld]);
        assert_eq!(body, expected, "the line byte for byte");
        let entry: serde_json::Value = serde_json::from_slice(&line).expect("the line's object");
        assert_eq!(reports(&served)["reports"], serde_json::json!([entry]));
        let mut tail = std::fs::OpenOptions::new()
            .append(true)
            .open(&sink)
            .expect("the sink");
        tail.write_all(br#"{"key":"torn"#).expect("a torn tail");
        assert_eq!(
            support::parts(&served.exchange(&get("/v1/reports"))).2,
            expected,
            "the torn tail"
        );
        tail.set_len(line.len() as u64).expect("the tail goes");
        drop(tail);
        let mut torn = std::fs::OpenOptions::new()
            .append(true)
            .open(&sink)
            .expect("the sink");
        let written = br#"{ "receipt":"r",  "key" : "k", "later": [1, 2] }"#;
        torn.write_all(written)
            .and_then(|()| torn.write_all(b"\n"))
            .expect("a second line");
        let expected = listed(&[first, written], &[&unheld, NULLS]);
        let answer = served.exchange(&get("/v1/reports"));
        assert_eq!(
            support::parts(&answer).2,
            expected,
            "a written line verbatim"
        );
        torn.write_all(br#"{"key":"torn"#).expect("a torn tail");
        drop(torn);
        assert_eq!(
            support::parts(&served.exchange(&get("/v1/reports"))).2,
            expected,
            "the torn tail"
        );
        drop(file);
        std::fs::remove_file(&sink).expect("the sink goes");
        std::fs::create_dir(&sink).expect("a directory in its place");
        assert_eq!(served.exchange(&get("/v1/reports")), support::UNAVAILABLE);
        std::fs::remove_dir(&sink).expect("the directory goes");
        served.close();
        case.finish();
    }

    struct Unblock(PathBuf);

    impl Drop for Unblock {
        fn drop(&mut self) {
            use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
            let fifo =
                std::fs::symlink_metadata(&self.0).is_ok_and(|found| found.file_type().is_fifo());
            if fifo {
                let mut writer = std::fs::OpenOptions::new();
                drop(writer.write(true).custom_flags(0o4000).open(&self.0));
            }
        }
    }

    #[test]
    fn a_pipe_a_link_a_second_link_or_another_file_in_the_sinks_place_reads_503() {
        let case = Case::new("ep-13-pipe");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let sink = served.layout.data().join(SINK);
        let unblock = Unblock(sink.clone());
        let saved = case.root().join("saved.jsonl");
        std::fs::rename(&sink, &saved).expect("the sink moves aside");
        let made = std::process::Command::new("mkfifo").arg(&sink).status();
        assert!(made.expect("mkfifo runs").success(), "a named pipe");
        let answer = served.exchange(&get("/v1/reports"));
        assert_eq!(answer, support::UNAVAILABLE, "a pipe");
        std::fs::remove_file(&sink).expect("the pipe goes");
        let marker = case.root().join("marker.jsonl");
        std::fs::write(&marker, b"{\"marker\":\"9e1d\"}\n").expect("a marker file");
        std::fs::set_permissions(&marker, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("the marker's mode");
        std::os::unix::fs::symlink(&marker, &sink).expect("a link in the sink's place");
        let answer = served.exchange(&get("/v1/reports"));
        assert_eq!(answer, support::UNAVAILABLE, "a link");
        std::fs::remove_file(&sink).expect("the link goes");
        std::fs::hard_link(&marker, &sink).expect("a second name of the marker");
        let answer = served.exchange(&get("/v1/reports"));
        assert_eq!(answer, support::UNAVAILABLE, "a file of two links");
        std::fs::remove_file(&marker).expect("the marker's first name goes");
        let answer = served.exchange(&get("/v1/reports"));
        assert_eq!(answer, support::UNAVAILABLE, "another private file");
        assert!(!support::found(&answer, &[b"9e1d".to_vec()]));
        std::fs::remove_file(&sink).expect("the marker goes");
        std::fs::rename(&saved, &sink).expect("the sink returns");
        assert_eq!(
            reports(&served)["reports"],
            serde_json::json!([]),
            "the listener answers on"
        );
        drop(unblock);
        served.close();
        case.finish();
    }
}

mod ep_11_health_is_the_last_pass {
    use super::*;

    const DOCUMENT: [&str; 15] = [
        "at_ms",
        "gate",
        "host_ms",
        "leases_held",
        "mode",
        "passes",
        "paused",
        "pid",
        "reason",
        "region",
        "sources",
        "started_at_ms",
        "status",
        "store_ahead_ms",
        "v",
    ];
    const SOURCE: [&str; 10] = [
        "accepted",
        "append_failure_age_ms",
        "append_failure_kind",
        "old_work",
        "oldest_pending_age_ms",
        "pending",
        "pending_after_ms",
        "source",
        "state",
        "unread",
    ];

    fn figures(document: &serde_json::Value) -> (u64, u64, String, bool) {
        let source = intake(document);
        (
            source["accepted"].as_u64().expect("accepted"),
            source["pending"].as_u64().expect("pending"),
            source["state"].as_str().expect("a state").to_owned(),
            document["paused"].as_bool().expect("paused"),
        )
    }

    fn every_member(document: &serde_json::Value, file: &serde_json::Value) {
        assert_eq!(members(document), DOCUMENT);
        assert_eq!(members(intake(document)), SOURCE);
        assert_eq!(
            members(&document["gate"]),
            ["refused_direct", "refused_verified"]
        );
        for name in [
            "v",
            "status",
            "reason",
            "started_at_ms",
            "pid",
            "mode",
            "region",
        ] {
            assert_eq!(document[name], file[name], "{name}: the file's member");
        }
    }

    #[test]
    fn ahead_of_the_settled_write_the_document_holds_every_member_and_the_files_starting() {
        let case = Case::new("ep-11-written");
        let layout = case.layout();
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut child = spawned(case.root(), "written", &stand_in);
        line_of(&mut child, "@at written");
        let address = listening(child.id());
        let answer = support::exchange(address, &client, &get("/v1/health"));
        let document = support::document(&answer);
        let file = support::health(&layout);
        assert_eq!(file["status"], "starting", "the file before its rename");
        every_member(&document, &file);
        assert_eq!(document["at_ms"], START);
        assert_eq!(figures(&document), (0, 0, "quiet".into(), false));
        let ran = child.kill();
        assert_eq!(ran.status.signal(), Some(9), "SIGKILL ended the child");
        case.finish();
    }

    #[test]
    fn the_handler_answers_the_slots_document_with_no_store_call() {
        let case = Case::new("ep-11-slot");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let calls = served.calls.count();
        let first = served.exchange(&get("/v1/health"));
        let document = support::document(&first);
        assert_eq!(members(&document), DOCUMENT, "the slot's first document");
        assert_eq!(document["status"], "starting", "the file's status");
        assert_eq!(support::parts(&first).2, &*served.board.shown.bytes());
        assert_eq!(
            served.exchange(&get("/v1/health")),
            first,
            "no pass between"
        );
        assert_eq!(served.calls.count(), calls, "no store call");
        served.board.post(&served.stepper, &served.health);
        let posted = served.exchange(&get("/v1/health"));
        assert_eq!(support::parts(&posted).2, &*served.board.shown.bytes());
        assert_eq!(served.calls.count(), calls, "no store call of the handler");
        let figures = tod::serve::health::Figures {
            at_ms: Some(START + 11),
            paused: Some(true),
            leases_held: 1,
            state: "busy",
            accepted: Some(11),
            pending: Some(7),
            oldest_pending_age_ms: Some(5),
            append_failure_kind: None,
            append_failure_age_ms: None,
            unread: Some(2),
            pending_after_ms: Some(0),
            old_work: Some(true),
            refused_direct: 3,
            refused_verified: 2,
            passes: 4,
        };
        let document = served.health.document(&figures);
        let shown = document.bytes().to_vec();
        assert_ne!(shown, support::parts(&posted).2, "the case's own figures");
        let last = concat!(
            r#""sources":[{"source":"intake","state":"busy","accepted":11,"pending":7,"#,
            r#""oldest_pending_age_ms":5,"append_failure_kind":null,"append_failure_age_ms":null,"#,
            r#""unread":2,"pending_after_ms":0,"old_work":true}],"#,
            r#""gate":{"refused_direct":3,"refused_verified":2}}"#,
        );
        assert!(
            shown.ends_with(last.as_bytes()),
            "the source's members and the gate in their order"
        );
        served.board.shown.show(document);
        for _ in 0..2 {
            let answer = served.exchange(&get("/v1/health"));
            assert_eq!(support::parts(&answer).2, shown, "the slot's bytes");
        }
        assert_eq!(served.calls.count(), calls, "no store call");
        served.close();
        case.finish();
    }

    fn passes(answer: &[u8]) -> u64 {
        support::document(answer)["passes"]
            .as_u64()
            .expect("a count of passes")
    }

    #[test]
    fn the_count_of_passes_stands_while_the_loop_is_held_at_a_stop_point_and_rises_with_each_pass()
    {
        let case = Case::new("ep-11-passes");
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "stepped", &stand_in);
        up.line("@at stepped");
        let first = up.exchange(&client, &get("/v1/health"));
        let again = up.exchange(&client, &get("/v1/health"));
        assert_eq!(first, again, "two reads at one hold");
        up.send("pass");
        up.send("pass");
        up.line("@at stepped");
        let second = up.exchange(&client, &get("/v1/health"));
        assert_eq!([passes(&first), passes(&again), passes(&second)], [1, 1, 2]);
        up.kill();
        case.finish();
    }

    #[test]
    fn the_count_of_passes_rises_while_the_stores_time_stands_ahead_of_the_hosts_clock() {
        let case = Case::new("ep-11-ahead");
        let layout = case.layout();
        let keys = support::keys();
        let mut stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "up", &stand_in);
        up.idle();
        let row = |up: &Up, ahead: bool| {
            let answer = up.exchange(&client, &get("/v1/health"));
            let document = support::document(&answer);
            let at = document["at_ms"].as_u64().expect("the store's time");
            let count = passes(&answer);
            if ahead {
                let host = document["host_ms"].as_u64().expect("the host's time");
                assert!(at > host, "pass {count}: store {at}, host {host}");
                assert_eq!(document["store_ahead_ms"], at - host);
                assert_eq!(document["reason"], "store_clock_ahead");
            }
            (at, count)
        };
        let mut rows = vec![row(&up, false)];
        let ahead = StoreClock::at(START + 60_000);
        support::pause(&layout, &ahead);
        support::resume(&layout, &ahead);
        up.pass();
        rows.push(row(&up, false));
        up.send("advance 3");
        up.pass();
        rows.push(row(&up, false));
        assert_eq!(rows, [(START, 1), (START + 60_000, 2), (START + 60_000, 3)]);
        let mark = (1_u64 << 48) - 1;
        let ahead = StoreClock::at(mark);
        support::pause(&layout, &ahead);
        support::resume(&layout, &ahead);
        for count in [4, 5] {
            up.send("advance 3");
            up.pass();
            assert_eq!(row(&up, true), (mark, count));
        }
        let told = |up: Up| {
            let text = String::from_utf8(up.finish().stderr).expect("UTF-8");
            text.matches("tod serve: the store's time stands ").count()
        };
        assert_eq!(told(up), 0, "ahead from a later pass on");
        stand_in.serve(&keys);
        let mut up = Up::start(case.root(), "up", &stand_in);
        up.pass();
        assert_eq!(row(&up, true), (mark, 2));
        assert_eq!(told(up), 1, "ahead from the first of two passes on");
        case.finish();
    }

    #[test]
    fn the_document_holds_every_member_from_the_first_connection_and_moves_with_each_pass_alone() {
        let case = Case::new("ep-11-health");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let keys = support::keys();
        let mut stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "up", &stand_in);
        let first = health(&up, &client);
        every_member(&first, &support::health(&layout));
        assert_eq!(first["status"], "healthy");
        assert_eq!(
            first["at_ms"], START,
            "the store's clock at the settled start"
        );
        assert_eq!(figures(&first), (0, 0, "quiet".into(), false));
        assert_eq!(
            intake(&first)["oldest_pending_age_ms"],
            serde_json::Value::Null
        );
        assert_eq!(first["leases_held"], 0);
        for id in ["a", "b", "a", "c", "b"] {
            assert_eq!(
                up.exchange(&client, &post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        up.idle();
        let read = up.exchange(&client, &get("/v1/health"));
        assert_eq!(
            figures(&support::document(&read)),
            (5, 0, "quiet".into(), false)
        );
        assert_eq!(
            up.exchange(&client, &get("/v1/health")),
            read,
            "no pass between two reads"
        );
        let records = support::open_records(&layout, &clock);
        let before = support::versioned(&records);
        let held = up.exchange(&client, &get("/v1/health"));
        assert_eq!(
            support::versioned(&records),
            before,
            "a read writes nothing"
        );
        support::pause(&layout, &clock);
        let paused = support::versioned(&records);
        assert_eq!(
            up.exchange(&client, &get("/v1/health")),
            held,
            "a pause through the case's handles"
        );
        assert_eq!(
            support::versioned(&records),
            paused,
            "a read writes nothing"
        );
        support::resume(&layout, &clock);
        let direct = support::client(&keys, false);
        assert!(support::refused(&up.exchange(&direct, &get("/v1/health"))));
        up.pass();
        let counted = health(&up, &client);
        assert_eq!(
            counted["gate"],
            serde_json::json!({"refused_direct": 1, "refused_verified": 0})
        );
        let unnamed = b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n";
        for _ in 0..2 {
            assert!(support::refused(&up.exchange(&client, unnamed)));
        }
        up.pass();
        let counted = health(&up, &client);
        assert_eq!(
            counted["gate"],
            serde_json::json!({"refused_direct": 1, "refused_verified": 2})
        );
        let answer = up.exchange(&client, &operator("pause", None));
        assert_eq!(status_line(&answer), "HTTP/1.1 200 OK");
        up.pass();
        assert_eq!(
            figures(&health(&up, &client)),
            (5, 0, "paused".into(), true)
        );
        assert_eq!(
            up.exchange(&client, &post("/v1/intake", &event("mail", "d", "x"))),
            ACCEPTED
        );
        up.idle();
        up.send("advance 3");
        up.idle();
        for id in ["e", "d"] {
            assert_eq!(
                up.exchange(&client, &post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        up.idle();
        let stored = support::events(&records);
        let unbound: Vec<_> = stored
            .iter()
            .filter(|event| event.status == EventStatus::Pending)
            .collect();
        assert_eq!(unbound.len(), 2, "the pause holds the arrivals: {stored:?}");
        assert!(
            unbound.iter().all(|event| event.task.is_none()),
            "unbound: {unbound:?}"
        );
        let created: Vec<u64> = unbound
            .iter()
            .map(|event| event.created_at.as_millis())
            .collect();
        assert_eq!(created.len(), 2);
        assert_ne!(created[0], created[1], "two take-ins at two store times");
        up.send("advance 4");
        up.pass();
        let behind = health(&up, &client);
        assert_eq!(
            figures(&behind),
            (8, 2, "paused".into(), true),
            "held behind a take-in"
        );
        assert_eq!(
            intake(&behind)["oldest_pending_age_ms"],
            7,
            "the age of the oldest by the store's clock"
        );
        assert_eq!(behind["at_ms"], START + 7);
        let answer = up.exchange(&client, &operator("resume", None));
        assert_eq!(status_line(&answer), "HTTP/1.1 200 OK");
        up.pass();
        support::ended(&records, 5);
        assert_eq!(
            figures(&health(&up, &client)),
            (8, 0, "quiet".into(), false)
        );
        drop(records);
        up.kill();
        stand_in.serve(&keys);
        let again = Up::start(case.root(), "up", &stand_in);
        let restarted = health(&again, &client);
        assert_eq!(
            figures(&restarted),
            (8, 0, "quiet".into(), false),
            "accepted holds"
        );
        assert_eq!(
            restarted["gate"],
            serde_json::json!({"refused_direct": 0, "refused_verified": 0})
        );
        assert_eq!(again.finish().status.code(), Some(0));
        case.finish();
    }

    #[test]
    fn a_process_exits_0_behind_eight_posts_a_pause_and_a_resume() {
        let case = Case::new("ep-11-exit");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "up", &stand_in);
        for id in ["a", "b", "a", "c", "b"] {
            assert_eq!(
                up.exchange(&client, &post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        up.idle();
        let records = support::open_records(&layout, &clock);
        support::pause(&layout, &clock);
        support::resume(&layout, &clock);
        let direct = support::client(&keys, false);
        assert!(support::refused(&up.exchange(&direct, &get("/v1/health"))));
        up.pass();
        let answer = up.exchange(&client, &operator("pause", None));
        assert_eq!(status_line(&answer), "HTTP/1.1 200 OK");
        up.pass();
        assert_eq!(
            figures(&health(&up, &client)),
            (5, 0, "paused".into(), true)
        );
        for id in ["d", "e", "d"] {
            assert_eq!(
                up.exchange(&client, &post("/v1/intake", &event("mail", id, "x"))),
                ACCEPTED
            );
        }
        up.idle();
        up.send("advance 7");
        up.pass();
        assert_eq!(
            figures(&health(&up, &client)),
            (8, 2, "paused".into(), true),
            "held behind a take-in"
        );
        let answer = up.exchange(&client, &operator("resume", None));
        assert_eq!(status_line(&answer), "HTTP/1.1 200 OK");
        up.pass();
        support::ended(&records, 5);
        assert_eq!(
            figures(&health(&up, &client)),
            (8, 0, "quiet".into(), false)
        );
        drop(records);
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }
}

mod the_posts_wait_for_the_settled_write {
    use super::*;

    #[test]
    fn ahead_of_the_settled_write_a_post_reads_503_and_behind_the_start_line_its_answer() {
        let posts = [
            post("/v1/intake", &event("mail", "a", "x")),
            operator("pause", None),
        ];

        let case = Case::new("ep-posts-unsettled");
        let clock = StoreClock::at(START);
        let wakes = Arc::new(AtomicUsize::new(0));
        let woken = Arc::clone(&wakes);
        let wake: Wake = Arc::new(move || {
            woken.fetch_add(1, Ordering::SeqCst);
        });
        let served = Served::new(&case, &clock, wake);
        served.settled.store(false, Ordering::SeqCst);
        let (calls, position) = (served.calls.count(), last(&served.layout));
        for request in &posts {
            assert_eq!(served.exchange(request), support::UNAVAILABLE);
            let (declared, read) = served.handled();
            assert!(declared > 0, "a post with a body");
            assert_eq!(read, declared, "the body is read to its declared length");
        }
        assert_eq!(served.calls.count(), calls, "no store call");
        assert_eq!(last(&served.layout), position, "no append");
        assert_eq!(wakes.load(Ordering::SeqCst), 0, "no wake");
        served.close();
        case.finish();

        let case = Case::new("ep-posts-settled");
        let layout = case.layout();
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut child = spawned(case.root(), "held", &stand_in);
        line_of(&mut child, "@at written");
        let address = listening(child.id());
        let file = support::health(&layout);
        assert_eq!(file["status"], "starting", "the file before its rename");
        let records = support::open_records(&layout, &clock);
        let rows = support::versioned(&records);
        for request in &posts {
            let answer = support::exchange(address, &client, request);
            assert_eq!(answer, support::UNAVAILABLE, "ahead of the settled write");
        }
        assert_eq!(support::versioned(&records), rows, "no command ran");
        let read = support::exchange(address, &client, &get("/v1/health"));
        assert_eq!(support::document(&read)["status"], "starting");
        let listed = support::exchange(address, &client, &get("/v1/reports"));
        assert_eq!(
            support::document(&listed),
            serde_json::json!({
                "v": 1, "reports": [], "facts": [],
                "cutoff": {"lines": 0, "bytes": 0}, "next": null, "costs_at_ms": null,
            })
        );
        child.feed(b"pass\n");
        let line = line_of(&mut child, tod::serve::STARTED);
        assert_eq!(support::started(&line), Some(address));
        let mut up = Up { child, address };
        up.idle();
        assert_eq!(accepted(&up, &client), Some(0), "no append");
        assert_eq!(up.exchange(&client, &posts[0]), ACCEPTED);
        let ran = support::document(&up.exchange(&client, &posts[1]));
        assert_eq!(ran["exit"], 0, "the pause ran: {ran}");
        up.idle();
        assert_eq!(accepted(&up, &client), Some(1), "one append");
        let notes = support::rows(&records, RecordKind::Note);
        assert_eq!(notes.len(), 1, "the pause's alert note: {notes:?}");
        drop(records);
        assert_eq!(up.finish().status.code(), Some(0));
        case.finish();
    }
}

mod sv_30_kills_behind_a_202 {
    use super::*;

    fn killed_at(point: &str) {
        let case = Case::new(&format!("sv-30-{point}"));
        let layout = case.layout();
        let keys = support::keys();
        let mut stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), point, &stand_in);
        let (first, second) = (
            event("mail", "one", "first"),
            event("chat", "one", "second"),
        );
        let late = StoreClock::at(START + tod_core::verbs::LEASE_TERM_MS + 1);
        match point {
            "appended" => {
                up.idle();
                let (address, posting) = (up.address, Arc::clone(&client));
                let request = post("/v1/intake", &first);
                let poster =
                    std::thread::spawn(move || support::ended_by(address, &posting, &request));
                up.line("@at appended");
                up.kill();
                let start = tod_core::records::Position::START;
                let read = spool(&layout)
                    .read(&support::source(), start, 2)
                    .expect("a read");
                let keys: Vec<&str> = read
                    .arrivals()
                    .iter()
                    .map(|arrival| arrival.key().as_str())
                    .collect();
                assert_eq!(
                    keys,
                    ["one"],
                    "a second handle reads the delivery ahead of the answer"
                );
                assert_eq!(read.arrivals()[0].payload(), first.as_slice());
                let (answer, ended) = poster.join().expect("the poster ends");
                assert!(
                    answer.is_empty(),
                    "the client read no answer byte: {answer:?}"
                );
                let kind = ended.map(|error| error.kind());
                let timed = matches!(
                    kind,
                    Some(std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock)
                );
                assert!(!timed, "the exchange ended by the kill: {kind:?}");
            }
            "spooled" => {
                up.idle();
                assert_eq!(up.exchange(&client, &post("/v1/intake", &first)), ACCEPTED);
                up.kill();
                let records = support::open_records(&layout, &late);
                let stored = support::events(&records);
                assert!(stored.is_empty(), "the spool alone holds it: {stored:?}");
            }
            _ => {
                assert_eq!(up.exchange(&client, &post("/v1/intake", &first)), ACCEPTED);
                up.line(&format!("@at {point}"));
                let held = u64::from(point == "claimed");
                assert_eq!(health(&up, &client)["leases_held"], held, "{point}");
                up.kill();
            }
        }
        stand_in.serve(&keys);
        let mut after = Up::start(case.root(), "late", &stand_in);
        after.idle();
        let events = support::delivered_arrivals(&layout, &late, &[sent(&first)]);
        let before = accepted(&after, &client);
        let before = before.expect("the count of accepted deliveries");
        let status = operator("status", None);
        let unread_is = |up: &Up, field: &str| {
            let line = spool_of(&up.exchange(&client, &status));
            assert!(line.split_whitespace().any(|word| word == field), "{line}");
        };
        unread_is(&after, "unread=0");
        assert_eq!(
            after.exchange(&client, &post("/v1/intake", &second)),
            ACCEPTED,
            "the repeat"
        );
        unread_is(&after, "unread=1");
        after.pass();
        assert_eq!(
            accepted(&after, &client),
            Some(before + 1),
            "the repeat's position"
        );
        let again = support::delivered_arrivals(&layout, &late, &[sent(&first)]);
        assert_eq!(
            (again[0].id, again[0].task),
            (events[0].id, events[0].task),
            "the first event stands"
        );
        assert_eq!(after.finish().status.code(), Some(0));
        case.finish();
    }

    #[test]
    fn a_kill_between_the_append_and_the_answer_leaves_the_delivery_and_one_event_after_a_repeat() {
        killed_at("appended");
    }

    #[test]
    fn a_kill_behind_a_202_with_the_delivery_in_the_spool_alone_ends_with_one_event_handled() {
        killed_at("spooled");
    }

    #[test]
    fn a_kill_behind_the_claim_of_a_posted_event_ends_with_one_event_handled_and_one_task_done() {
        killed_at("claimed");
    }

    #[test]
    fn a_kill_behind_the_finish_of_a_posted_event_ends_with_one_event_handled_and_one_task_done() {
        killed_at("finished");
    }
}

mod ep_14_no_clear_payload {
    use super::*;

    const PAYLOAD: &str = "marker-5c07e2a1-endpoint-payload";
    const TEXT: &str = "marker-77b0c3d4-endpoint-text";

    fn marked(principal: &str, path: &str, body: &[u8]) -> Vec<u8> {
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {TEXT}\r\nx-tod-principal: {principal}\r\nX-Note: {TEXT}\r\nContent-Type: {TEXT}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        [head.as_bytes(), body].concat()
    }

    fn engine_files(layout: &Layout, clock: &StoreClock) -> Vec<PathBuf> {
        let records = support::open_records(layout, clock);
        let scope = support::registered(&records);
        let data = layout.data();
        let bases = [
            data.join("records").join(tod_store_sqlite::FILE_NAME),
            data.join(SPOOL).join(tod_intake_spool::FILE_NAME),
            data.join("blobs")
                .join(support::hex(&scope.to_bytes()) + ".db"),
        ];
        let ends = ["", "-wal", "-shm"];
        let named = |base: &PathBuf, end: &str| {
            let mut name = base.clone().into_os_string();
            name.push(end);
            PathBuf::from(name)
        };
        bases
            .iter()
            .flat_map(|base| ends.map(|end| named(base, end)))
            .collect()
    }

    fn held(root: &Path, needles: &[Vec<u8>], engine: &[PathBuf]) -> Vec<PathBuf> {
        let scan =
            support::scanned_beside(root, needles, |file| engine.iter().any(|kept| kept == file));
        scan.unwrap_or_else(|refused| panic!("{refused}"))
    }

    fn everywhere(root: &Path, needles: &[Vec<u8>]) -> Vec<PathBuf> {
        support::scanned(root, needles).unwrap_or_else(|refused| panic!("{refused}"))
    }

    fn streams(ran: &support::Ran, needles: &[Vec<u8>]) {
        for (name, bytes) in [("stdout", &ran.stdout), ("stderr", &ran.stderr)] {
            assert!(
                !support::found(bytes, needles),
                "{name}: {}",
                String::from_utf8_lossy(bytes)
            );
        }
    }

    #[test]
    fn a_marker_in_a_payload_a_refused_body_and_each_header_stands_in_no_answer_output_or_text_file()
     {
        let case = Case::new("ep-14-marker");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "up", &stand_in);
        let (payload, text) = (
            support::spellings(PAYLOAD.as_bytes()),
            support::spellings(TEXT.as_bytes()),
        );
        let all = [payload.clone(), text.clone()].concat();
        let accepted = event("mail", PAYLOAD, PAYLOAD);
        let mut answers = vec![up.exchange(&client, &marked(TEXT, "/v1/intake", &accepted))];
        assert_eq!(answers[0], ACCEPTED, "the marked event is admitted");
        let refused = format!(r#"{{"v":2,"feed":"mail","id":"{TEXT}","body":"{TEXT}"}}"#);
        answers.push(up.exchange(
            &client,
            &marked(PRINCIPAL, "/v1/intake", refused.as_bytes()),
        ));
        assert_eq!(answers[1], REFUSED);
        let unread = format!(r#"{{"v":"{TEXT}","feed":"mail","id":"{TEXT}"}}"#);
        answers.push(up.exchange(&client, &marked(PRINCIPAL, "/v1/intake", unread.as_bytes())));
        assert_eq!(answers[2], REFUSED, "the reader refuses the marked v");
        let command = format!(r#"{{"v":1,"command":"{TEXT}"}}"#);
        answers.push(up.exchange(
            &client,
            &marked(PRINCIPAL, "/v1/operator", command.as_bytes()),
        ));
        assert_eq!(answers[3], REFUSED);
        up.idle();
        answers.push(up.exchange(&client, &get("/v1/health")));
        let reports = up.exchange(&client, &get("/v1/reports"));
        let empty = super::ep_13_reports_complete_lines::listed(&[], &[]);
        assert_eq!(support::parts(&reports).2, empty);
        answers.push(reports);
        let sink = layout.data().join(SINK);
        let file = tod_destination_file::FileDestination::open(&sink).expect("the sink");
        let (operation, report) = super::ep_13_reports_complete_lines::report();
        tod_core::ports::destination::Destination::deliver(&file, &operation, &report)
            .expect("one line");
        drop(file);
        let line = std::fs::read(&sink).expect("the sink");
        let reports = up.exchange(&client, &get("/v1/reports"));
        let unheld = super::ep_13_reports_complete_lines::unheld(&operation);
        let expected =
            super::ep_13_reports_complete_lines::listed(&[&line[..line.len() - 1]], &[&unheld]);
        assert_eq!(
            support::parts(&reports).2,
            expected,
            "the entry's sink line"
        );
        answers.push(reports);
        answers.push(up.exchange(&client, &operator("status", None)));
        for answer in &answers {
            let shown = String::from_utf8_lossy(answer);
            assert!(!support::found(answer, &all), "{shown}");
        }
        support::ended(&support::open_records(&layout, &clock), 1);
        let ran = up.finish();
        assert_eq!(ran.status.code(), Some(0));
        assert!(
            ran.stdout.len() > 20,
            "the child's output: {:?}",
            ran.stdout
        );
        streams(&ran, &all);
        let engine = engine_files(&layout, &clock);
        assert_eq!(
            everywhere(case.root(), &text),
            Vec::<PathBuf>::new(),
            "headers and refusals"
        );
        assert_eq!(
            held(case.root(), &payload, &engine),
            Vec::<PathBuf>::new(),
            "payloads"
        );
        let control = layout.data().join("records").join("control.txt");
        std::fs::write(&control, PAYLOAD).expect("the control");
        let found = held(case.root(), &payload, &engine);
        assert_eq!(
            found,
            std::slice::from_ref(&control),
            "the control is found"
        );
        std::fs::remove_file(&control).expect("the control goes");
        let journal = layout.data().join("records").join("store.db-journal");
        std::fs::write(&journal, PAYLOAD).expect("a control at a journal's name");
        let found = held(case.root(), &payload, &engine);
        assert_eq!(
            found,
            std::slice::from_ref(&journal),
            "the journal's name is scanned"
        );
        std::fs::remove_file(&journal).expect("the control goes");
        case.finish();
    }

    #[test]
    fn a_marked_post_that_kills_the_producer_holds_the_marker_in_no_output_and_ends_the_host() {
        let case = Case::new("ep-14-unavailable");
        let (layout, clock) = (case.layout(), StoreClock::at(START));
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "spooled", &stand_in);
        up.idle();
        let all = [
            support::spellings(PAYLOAD.as_bytes()),
            support::spellings(TEXT.as_bytes()),
        ]
        .concat();
        let connection = orphan(&layout);
        let accepted = event("mail", PAYLOAD, PAYLOAD);
        let answer = up.exchange(&client, &marked(TEXT, "/v1/intake", &accepted));
        assert_eq!(answer, support::UNAVAILABLE, "the append meets the damage");
        connection
            .execute("DELETE FROM delivery WHERE position = 1", [])
            .expect("the damage goes");
        drop(connection);
        up.send("pass");
        let ran = up.finish();
        assert_eq!(
            ran.status.code(),
            Some(1),
            "the dead producer ends the host"
        );
        assert_eq!(support::status(&layout), support::unhealthy("stores"));
        drop(orphan(&layout));
        let fault = spool(&layout)
            .last(&support::source())
            .expect_err("the damage");
        support::repaired(&layout);
        let texts = [format!("{fault}"), format!("{fault:?}")];
        assert!(
            texts
                .iter()
                .all(|text| !support::found(text.as_bytes(), &all))
        );
        let all = [all, texts.map(String::into_bytes).to_vec()].concat();
        streams(&ran, &all);
        assert_eq!(everywhere(case.root(), &all), Vec::<PathBuf>::new());
        let records = support::open_records(&layout, &clock);
        assert!(support::events(&records).is_empty(), "nothing taken in");
        drop(records);
        case.finish();
    }
}

use support::orphan;

mod figures_of_a_pass {
    use super::*;
    use tod::serve::health::Figures;
    use tod::serve::health::Status;
    use tod::serve::run::{Faults, GateCounts};
    use tod::serve::setup;
    use tod_core::records::{Alert, IntakeFailure, SourceCursor, WorkerId};
    use tod_core::records::{Budget, Cost, Scope, ScopeId};

    const BOUND: u64 = 20_000;

    fn stepper(wired: &Wired, calls: &Calls) -> Stepper {
        let (clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
        let mut ports = wire::service_ports(&wired.opened, &wired.fixed, clock, entropy);
        ports.record_store = Arc::new(Counted {
            inner: ports.record_store,
            calls: calls.clone(),
        });
        Stepper::new(ports, wired.fixed.runner.clone()).expect("a worker")
    }

    fn figures(wired: &Wired) -> Figures {
        let stepper = stepper(wired, &Calls::default());
        stepper.figures(&wired.opened.spool, tod::serve::run::GateCounts::default())
    }

    fn published(wired: &Wired, read: &Figures) -> serde_json::Value {
        serde_json::from_slice(wired.health.document(read).bytes()).expect("the document")
    }

    fn null(document: &serde_json::Value, name: &str) -> bool {
        document.get(name) == Some(&serde_json::Value::Null)
    }

    fn rescoped(wired: &Wired, change: impl FnOnce(&mut Scope)) {
        let records = &wired.opened.records;
        let id = support::registered(&**records);
        let row = records
            .get(&Key::Scope(id))
            .expect("a read")
            .expect("the scope");
        let version = row.version();
        let Record::Scope(mut scope) = row.into_record() else {
            panic!("the registered scope");
        };
        change(&mut scope);
        let put = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
        records.commit(put).expect("the scope's change");
    }

    fn recursored(wired: &Wired, change: impl FnOnce(&mut SourceCursor)) {
        let records = &wired.opened.records;
        let row = records
            .get(&Key::SourceCursor(support::source()))
            .expect("a read")
            .expect("the cursor");
        let version = row.version();
        let Record::SourceCursor(mut cursor) = row.into_record() else {
            panic!("the registered cursor");
        };
        change(&mut cursor);
        let put = Transaction::new().put(Record::SourceCursor(cursor), Expect::Version(version));
        records.commit(put).expect("the cursor's change");
    }

    fn settled(case: &Case, clock: &StoreClock) -> Wired {
        settled_with(case, clock, &support::keys())
    }

    fn settled_with(case: &Case, clock: &StoreClock, keys: &support::Keys) -> Wired {
        let layout = case.layout();
        layout.make().expect("the service directory");
        let lock = tod::stores::lock(layout.tod()).expect("the service lock");
        let host = Arc::new(tod_host_os::OsClock::system());
        let entropy = Arc::new(tod_host_os::OsEntropy::system().expect("the random device"));
        let stops = support::no_stops();
        let opened = setup::set_up_named(
            &layout,
            &clock.host(),
            &Default::default(),
            (&*host, &*entropy),
            &stops,
            support::fns(),
        )
        .expect("the service stores");
        let producer = IntakeSpool::open_sole(&layout.data().join(SPOOL)).expect("the producer");
        let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
        let mut health = HealthFile::new(&layout, args.region().clone(), host.clone(), stops);
        health.write(Status::Starting).expect("the starting write");
        health.write(Status::Healthy).expect("the settled write");
        let gate = tod_listener_https::Gate::anchored(&keys.front_pem).expect("the front's anchor");
        let listener = tod_listener_https::Listener::new(&keys.key_pem, &keys.chain_pem, gate)
            .expect("the listener credentials")
            .bind(args.bind().into(), args.port())
            .expect("the loopback listener");
        let reader = tod_reference_reader::Reader::new(
            case.root().join("absent-client"),
            args.region().as_str().to_owned(),
            layout.client().to_owned(),
            tod::serve::READ_DEADLINE,
            support::guarded_read(),
        );
        let wired = Wired {
            layout,
            health,
            producer: Arc::new(producer),
            opened,
            fixed: wire::Fixed::default(),
            agent: None,
            clock: host,
            entropy,
            reader,
            listener,
            projects: wire::Gated::default(),
            lock,
        };
        recursored(&wired, |cursor| cursor.pending_after_ms = BOUND);
        wired
    }

    fn one_pending_under_a_pause(wired: &Wired, clock: &StoreClock) {
        let mut stepper = stepper(wired, &Calls::default());
        support::pause(&wired.layout, clock);
        let arrival = support::arrival("a");
        let appended = wired.producer.append(&support::source(), &arrival);
        appended.expect("one append");
        assert!(matches!(stepper.step(), Stepped::Paused(took) if took.stored == 1));
    }

    fn still_healthy(document: &serde_json::Value) -> &serde_json::Value {
        assert_eq!(document["status"], "healthy", "the word of the last write");
        assert!(null(document, "reason"), "the reason of the last write");
        intake(document)
    }

    fn clock_unread(document: &serde_json::Value) -> &serde_json::Value {
        let word = [&document["status"], &document["reason"]];
        assert_eq!(word, ["degraded", "store_clock_unreadable"]);
        intake(document)
    }

    /// `settled` with a health file over `clock`, whose own times hold the greatest reading.
    fn settled_over(case: &Case, clock: &StoreClock) -> Wired {
        let (mut wired, read) = (settled(case, clock), clock.host());
        let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
        let (region, stops) = (args.region().clone(), support::no_stops());
        let file = Arc::new(tod_host_os::OsClock::new(move || read()));
        let sampled = file.clone();
        wired.health = HealthFile::new(&wired.layout, region, file, stops);
        wired.health.host = Arc::new(move || sampled.sample());
        wired.health.write(Status::Starting).expect("a write");
        wired.health.write(Status::Healthy).expect("a write");
        wired
    }

    fn shown(board: &Board) -> (serde_json::Value, serde_json::Value) {
        let document = serde_json::from_slice(&board.shown.bytes());
        let document: serde_json::Value = document.expect("the shown document");
        let names = ["status", "reason", "at_ms", "host_ms", "store_ahead_ms"];
        let read = names.map(|name| document.get(name).expect(name).clone());
        (read.to_vec().into(), intake(&document).clone())
    }

    #[test]
    fn a_store_ahead_past_the_bound_degrades_each_document_and_is_told_at_the_first_pass_alone() {
        let case = Case::new("figures-store-ahead");
        drop(settled(&case, &StoreClock::at(START)));
        let (healthy, stores) = ((Some("healthy"), None), (Some("unhealthy"), Some("stores")));
        let ahead = (Some("degraded"), Some("store_clock_ahead"));
        for (lead, word, behind, written, lines) in [
            (10_001, ahead, healthy, true, [1, 0, 0]),
            (10_001, stores, stores, true, [1, 0, 0]),
            (10_000, healthy, healthy, true, [0; 3]),
            (10_002, ahead, ahead, false, [1, 0, 1]),
        ] {
            let clock = StoreClock::at(START - lead);
            let mut wired = settled_over(&case, &clock);
            let _ = (word == stores).then(|| tod::serve::run::unhealthy(&mut wired.health));
            let mut stepper = stepper(&wired, &Calls::default());
            let board = support::board(&stepper, &wired.health, &wired.opened.spool);
            let (mut told, (said, lines_said)) = (Default::default(), mpsc::channel());
            let mut say = |line, _| said.send(line).is_ok() && written;
            let passes = [(word, lead), (word, lead), (behind, lead - 1)];
            for (pass, ((status, reason), lead)) in passes.into_iter().enumerate() {
                clock.advance(START - lead - clock.now());
                let (_, period) = (stepper.step(), pass == 2);
                board.tell(&stepper, &mut wired.health, &mut told, period, &mut say);
                let read = serde_json::json!([status, reason, START, START - lead, lead]);
                assert_eq!(shown(&board).0, read);
                let line = format!(
                    "the store's time stands {lead} ms ahead of the host's clock: until the host's clock has passed it no source turns stale and no work grows old"
                );
                let read = Vec::from_iter(lines_said.try_iter());
                assert_eq!(read, vec![line; lines[pass]], "behind pass {pass}");
            }
        }
        case.finish();
    }

    /// The first pass itself gives the line, with the lead that the host's clock leaves behind the figures of that pass.
    #[test]
    fn a_store_ahead_is_told_at_the_first_pass_by_the_clock_behind_its_figures() {
        let case = Case::new("figures-first-line");
        drop(settled(&case, &StoreClock::at(START)));
        let clock = StoreClock::at(START - 30_000);
        let mut wired = settled_over(&case, &clock);
        let mut stepper = stepper(&wired, &Calls::default());
        let slow = Box::new(move || {
            clock.advance(9_000);
            GateCounts::default()
        });
        let board = Board::new(&stepper, &wired.health, wired.opened.spool.clone(), slow);
        let (mut told, (said, lines)) = (Default::default(), mpsc::channel());
        let mut say = |line, _| said.send(line).is_ok();
        let _ = stepper.step();
        board.tell(&stepper, &mut wired.health, &mut told, false, &mut say);
        let line: String = lines.try_recv().expect("the line of the first pass");
        assert!(line.contains(" 12000 ms ahead "), "{line}");
        case.finish();
    }

    #[test]
    fn a_step_back_of_the_host_and_an_unread_time_each_degrade_the_next_post_alone() {
        const STEP: u64 = 3_600_000;
        let (case, clock) = (Case::new("figures-step-back"), StoreClock::at(START));
        let (mut wired, calls) = (settled_over(&case, &clock), Calls::default());
        one_pending_under_a_pause(&wired, &clock);
        let stepper = stepper(&wired, &calls);
        let board = support::board(&stepper, &wired.health, &wired.opened.spool);
        let (at, back) = (START + 7, START + 7 - STEP);
        let level = serde_json::json!(["healthy", null, at, at, 0]);
        let ahead = serde_json::json!(["degraded", "store_clock_ahead", at, back, STEP]);
        let unread = serde_json::json!(["degraded", "store_clock_unreadable", null, at, null]);
        let rows = [(at, &level, 0), (back, &ahead, 0), (at, &unread, 1)];
        for (host, read, backlog) in rows.into_iter().chain([(at, &level, 2)]) {
            support::append(&wired.layout, &["b", "c"][backlog.max(1) - 1..backlog]);
            clock.advance(host.wrapping_sub(clock.now()));
            calls.now.store(read == &unread, Ordering::SeqCst);
            board.post(&stepper, &wired.health);
            let (word, source) = shown(&board);
            assert_eq!(word, *read);
            let figures = ["accepted", "pending", "unread", "oldest_pending_age_ms"];
            let age = (read != &unread).then_some(7);
            let read = [Some(1 + backlog), Some(1), Some(backlog), age].map(|it| Some(it.into()));
            assert_eq!(figures.map(|name| source.get(name).cloned()), read);
        }
        clock.advance(STEP.wrapping_neg());
        let _ = tod::serve::run::unhealthy(&mut wired.health);
        let file = std::fs::read(wired.layout.health()).expect("the health file");
        let file: serde_json::Value = serde_json::from_slice(&file).expect("one line");
        assert_eq!([&file["at_ms"], &file["started_at_ms"]], [at, START]);
        drop((board, stepper, wired));
        case.finish();
    }

    #[test]
    fn a_post_of_the_wired_service_takes_one_raw_reading_and_the_ports_keep_the_greatest() {
        // The reading of the next call, which then falls by 7 ms, and the count of the calls.
        static RAW: [AtomicU64; 2] = [const { AtomicU64::new(START) }; 2];
        let (case, clock) = (Case::new("figures-wired-clock"), StoreClock::at(START));
        let mut fns = support::fns();
        fns.system_millis = || {
            RAW[1].fetch_add(1, Ordering::SeqCst);
            Timestamp::from_millis(RAW[0].fetch_sub(7, Ordering::SeqCst))
        };
        let mut wired = support::wired_by(case.root(), &clock, &support::keys(), fns);
        wired.health.write(Status::Healthy).expect("a write");
        let stepper = stepper(&wired, &Calls::default());
        let board = support::board(&stepper, &wired.health, &wired.opened.spool);
        let (high, low) = (START + 90_000, START - 3_600_000);
        let level = serde_json::json!(["healthy", null, START, high, 0]);
        let ahead = serde_json::json!(["degraded", "store_clock_ahead", START, low, 3_600_000]);
        for (host, read) in [(high, level), (low, ahead)] {
            RAW[0].store(host, Ordering::SeqCst);
            RAW[1].store(0, Ordering::SeqCst);
            board.post(&stepper, &wired.health);
            let calls = RAW[1].load(Ordering::SeqCst);
            assert_eq!((shown(&board).0, calls), (read, 1), "of one raw reading");
        }
        let greatest = tod_core::ports::clock::Clock::now(&*wired.clock);
        assert_eq!(greatest.as_millis(), high);
        drop((board, stepper, wired));
        case.finish();
    }

    #[test]
    fn a_healthy_document_past_the_bound_reads_a_standing_pass_until_the_next_post() {
        let (case, clock) = (Case::new("figures-standing"), StoreClock::at(START));
        let (keys, calls) = (support::keys(), Calls::default());
        let wired = support::wired_with(case.root(), &clock, &keys);
        let mut stepper = stepper(&wired, &calls);
        let mut served = Served::from_wired(&case, &keys, wired, quiet());
        let (address, client) = (served.address, served.client.clone());
        let read = move || {
            let answer = support::exchange(address, &client, &get("/v1/health"));
            String::from_utf8(support::parts(&answer).2).expect("a text")
        };
        let past = |own: &str| {
            let standing = r#""status":"degraded","reason":"pass_standing","#;
            own.replace(r#""status":"healthy","reason":null,"#, standing)
        };
        let row = |served: &Served, stepper: &Stepper, word: &str| {
            served.board.post(stepper, &served.health);
            let own = read();
            assert!(own.contains(&format!(r#""status":"{word}","#)), "{own}");
            served.turned.advance(90_000);
            assert_eq!(read(), own, "at the bound");
            served.turned.advance(1);
            assert_eq!(read(), past(&own), "past the bound");
        };
        row(&served, &stepper, "starting");
        served.health.write(Status::Healthy).expect("a write");
        row(&served, &stepper, "healthy");
        calls.fail_now();
        row(&served, &stepper, "degraded");
        row(&served, &stepper, "healthy");
        served.board.post(&stepper, &served.health);
        let (turned, within, (sent, held)) = (served.turned.clone(), read.clone(), mpsc::channel());
        *calls.refuse_commit.lock().unwrap() = Some(Box::new(move || {
            let own = within();
            turned.advance(90_001);
            sent.send([own, within()]).expect("the case holds both");
        }));
        support::append(&served.layout, &["a"]);
        let _ = stepper.step();
        let [own, held] = held.try_recv().expect("a commit of the pass");
        assert!(held != own && held == past(&own), "{held}");
        let _ = tod::serve::run::unhealthy(&mut served.health);
        row(&served, &stepper, "unhealthy");
        served.close();
        drop(stepper);
        case.finish();
    }

    fn kernels_own(wired: &Wired, clock: &StoreClock) -> (&'static str, bool) {
        let worker = WorkerId::mint(Timestamp::from_millis(0), 1).expect("a worker's id");
        let ports = support::operator_ports(&wired.layout, clock);
        let status = tod_kernel::Kernel::new(ports, worker).status();
        let status = status.expect("the fleet's status");
        let [intake] = &status.sources[..] else {
            panic!("one source");
        };
        let old = status.alerts.iter().any(|standing| {
            matches!(&standing.alert, Alert::OldWork { source, .. } if *source == intake.source)
        });
        (intake.state.as_str(), old)
    }

    fn first_step_of_the_loop(wired: &mut Wired) -> serde_json::Value {
        let health = wired.layout.health().to_path_buf();
        let file = std::fs::read(&health).expect("the health file");
        let stepper = stepper(wired, &Calls::default());
        let faults = Faults::of(&wired.opened, &wired.producer);
        let board = support::board(&stepper, &wired.health, &wired.opened.spool);
        let (step, steps) = mpsc::channel();
        let (shown, during) = (board.shown.clone(), health.clone());
        let hook = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let during = std::fs::read(&during).expect("the health file");
                step.send((shown.bytes(), during))
                    .expect("the case holds the steps");
            }
        });
        let (wait, stops) = support::guarded(support::done_at_first_wait(), hook);
        let ended = support::looped(stepper, &faults, wait, &stops, &mut wired.health, &board);
        assert_eq!(ended, 0, "the loop ends at its first wait");
        let (document, during) = steps.try_recv().expect("a first step");
        assert_eq!(during, file, "the file's bytes at the loop's first step");
        let behind = std::fs::read(&health).expect("the health file");
        assert_eq!(behind, file, "the file's bytes behind the loop");
        let document: serde_json::Value =
            serde_json::from_slice(&document).expect("the loop's document");
        assert_eq!(
            document["passes"], 1,
            "the document of the loop's first pass"
        );
        document
    }

    fn source_row(layout: &Layout, position: i64) {
        let connection = support::spool_file(layout);
        connection
            .execute("DELETE FROM delivery", [])
            .expect("the source's deliveries go");
        connection
            .execute(
                "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)
                 ON CONFLICT (name) DO UPDATE SET last = ?2, acked = ?2",
                rusqlite::params![support::source().as_str().as_bytes(), position],
            )
            .expect("a source row at its ceiling");
    }

    #[test]
    fn the_count_of_passes_rises_at_a_paused_step_and_at_an_unread_step() {
        let case = Case::new("figures-passes");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let calls = Calls::default();
        let mut stepper = stepper(&wired, &calls);
        let passes = |stepper: &Stepper| {
            let counts = tod::serve::run::GateCounts::default();
            let figures = stepper.figures(&wired.opened.spool, counts);
            assert_eq!(
                published(&wired, &figures)["passes"],
                figures.passes,
                "the document holds the figures' count as a number"
            );
            figures.passes
        };
        assert_eq!(passes(&stepper), 0, "a new stepper");
        support::pause(&wired.layout, &clock);
        assert!(matches!(stepper.step(), Stepped::Paused(_)));
        assert_eq!(passes(&stepper), 1, "behind a paused step");
        calls.fail_get(Key::Scope(ScopeId::STORE));
        assert!(matches!(stepper.step(), Stepped::Unread));
        assert_eq!(passes(&stepper), 2, "behind an unread step");
        for _ in 0..300 {
            let _ = stepper.step();
        }
        assert_eq!(
            passes(&stepper),
            302,
            "behind 300 more steps, past the width of one byte"
        );
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_stores_pause_reads_null_paused_and_an_unreadable_state() {
        let case = Case::new("figures-pause");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let mut row = Scope::store(Timestamp::from_millis(START));
        row.budget = Budget::capped_at(Cost::from_billionths(1));
        let planted = Transaction::new().put(Record::Scope(row), Expect::Absent);
        wired
            .opened
            .records
            .commit(planted)
            .expect("the planted row");
        let document = published(&wired, &figures(&wired));
        assert!(null(&document, "paused"), "the pause did not read");
        assert_eq!(intake(&document)["state"], "unreadable");
        assert_eq!(document["at_ms"], START);
        assert_eq!(intake(&document)["accepted"], 0);
        drop(wired);
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_spool_reads_null_accepted_and_an_unreadable_state() {
        let case = Case::new("figures-spool");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let connection = orphan(&wired.layout);
        let document = published(&wired, &figures(&wired));
        let source = intake(&document);
        assert!(null(source, "accepted"), "the spool did not read");
        assert_eq!(source["state"], "unreadable");
        assert_eq!(
            (&document["paused"], &source["pending"]),
            (&false.into(), &0.into())
        );
        drop(connection);
        drop(wired);
        case.finish();
    }

    #[test]
    fn a_failed_first_clock_read_nulls_the_time_and_the_age_and_reads_unreadable() {
        let case = Case::new("figures-clock");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let calls = Calls::default();
        let mut stepper = stepper(&wired, &calls);
        support::pause(&wired.layout, &clock);
        let arrival = support::arrival("a");
        wired
            .producer
            .append(&support::source(), &arrival)
            .expect("one append");
        assert!(matches!(stepper.step(), Stepped::Paused(took) if took.stored == 1));
        calls.fail_now();
        let read = stepper.figures(&wired.opened.spool, tod::serve::run::GateCounts::default());
        let document = published(&wired, &read);
        let source = intake(&document);
        assert!(null(&document, "at_ms") && null(source, "oldest_pending_age_ms"));
        assert_eq!(source["state"], "unreadable");
        assert_eq!(
            (&source["pending"], &source["accepted"]),
            (&1.into(), &1.into())
        );
        assert_eq!(document["paused"], true);
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_intake_scope_reads_an_unreadable_state_beside_the_stores_pause() {
        let case = Case::new("figures-scope-read");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let calls = Calls::default();
        let stepper = stepper(&wired, &calls);
        let id = support::registered(&*wired.opened.records);
        calls.fail_get(Key::Scope(id));
        let read = stepper.figures(&wired.opened.spool, tod::serve::run::GateCounts::default());
        let document = published(&wired, &read);
        assert_eq!(document["paused"], false, "the store's own pause reads");
        assert_eq!(intake(&document)["state"], "unreadable");
        assert_eq!(intake(&document)["accepted"], 0);
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn a_pause_on_the_intake_scope_reads_paused_beside_an_unpaused_store() {
        let case = Case::new("figures-scope");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        rescoped(&wired, |scope| {
            scope.paused_at = Some(Timestamp::from_millis(START))
        });
        let read = figures(&wired);
        assert_eq!(read.paused, Some(false), "the store's own pause");
        assert_eq!(read.state, "paused", "the source's chain holds a pause");
        rescoped(&wired, |scope| scope.parent = Some(ScopeId::STORE));
        let read = figures(&wired);
        assert_eq!(read.state, "unreadable", "a scope that is no root");
        assert_eq!(read.paused, Some(false));
        drop(wired);
        case.finish();
    }

    #[test]
    fn the_source_shows_the_cursors_bound_and_reads_old_work_1_ms_past_it() {
        let case = Case::new("figures-bound");
        let clock = StoreClock::at(START);
        let wired = settled(&case, &clock);
        one_pending_under_a_pause(&wired, &clock);
        support::resume(&wired.layout, &clock);
        clock.advance(BOUND);
        let onset = |at| recursored(&wired, |cursor| cursor.pending_alert_at = at);
        onset(Some(Timestamp::from_millis(START)));
        let document = published(&wired, &figures(&wired));
        let source = still_healthy(&document);
        assert_eq!(source["oldest_pending_age_ms"], BOUND);
        assert_eq!(source["old_work"], false, "a stored onset at the bound");
        onset(None);
        for (age, old) in [(BOUND, false), (BOUND + 1, true)] {
            let document = published(&wired, &figures(&wired));
            let source = still_healthy(&document);
            assert_eq!(source["oldest_pending_age_ms"], age);
            assert_eq!(source["state"], "busy", "under the stale bound");
            assert_eq!(source["pending_after_ms"], BOUND, "the stored figure");
            assert_eq!(source["old_work"], old, "at an age of {age} ms");
            assert_eq!(kernels_own(&wired, &clock), ("busy", old), "the kernel");
            clock.advance(1);
        }
        let (cursor, _) = setup::intake_root(&*wired.opened.records).expect("the registration");
        assert_eq!(cursor.pending_alert_at, None, "no alert is raised");
        drop(wired);
        case.finish();
    }

    #[test]
    fn an_empty_source_reads_no_old_work_beside_a_stored_onset_with_no_further_store_call() {
        let case = Case::new("figures-bound-empty");
        let clock = StoreClock::at(START);
        let wired = settled(&case, &clock);
        let calls = Calls::default();
        let stepper = stepper(&wired, &calls);
        for onset in [None, Some(Timestamp::from_millis(START))] {
            recursored(&wired, |cursor| cursor.pending_alert_at = onset);
            let ahead = calls.count();
            let read = stepper.figures(&wired.opened.spool, GateCounts::default());
            assert_eq!(calls.count() - ahead, 9, "the store calls of one pass");
            let document = published(&wired, &read);
            let source = still_healthy(&document);
            assert!(null(source, "oldest_pending_age_ms"), "nothing is pending");
            assert_eq!(source["pending_after_ms"], BOUND);
            assert_eq!(source["old_work"], false, "the stored onset: {onset:?}");
        }
        let of = |word: fn(&serde_json::Value) -> &serde_json::Value| {
            let read = stepper.figures(&wired.opened.spool, GateCounts::default());
            word(&published(&wired, &read));
            (read.state, read.old_work)
        };
        let read = || of(still_healthy);
        assert_eq!(read(), ("quiet", Some(false)));
        let paused = |at| rescoped(&wired, |scope| scope.paused_at = at);
        paused(Some(Timestamp::from_millis(START)));
        assert_eq!(
            read(),
            ("paused", Some(false)),
            "a pause between two passes"
        );
        paused(None);
        clock.advance(setup::STALE_AFTER_MS + 1);
        assert_eq!(read(), ("stale", Some(false)), "an empty, stale source");
        let failed = ("unreadable", None);
        calls.fail_now();
        assert_eq!(of(clock_unread), failed, "behind the store's clock");
        calls.fail_get(Key::Scope(support::registered(&*wired.opened.records)));
        assert_eq!(read(), failed, "an empty source behind the cursor's scope");
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn old_work_reads_true_under_each_pause_and_the_loop_leaves_the_health_file() {
        let case = Case::new("figures-bound-paused");
        let clock = StoreClock::at(START);
        let mut wired = settled(&case, &clock);
        one_pending_under_a_pause(&wired, &clock);
        let read = |document: &serde_json::Value, store: bool, state: &str, old: bool| {
            let source = still_healthy(document);
            assert_eq!(document["paused"], store, "the store's own pause");
            assert_eq!(source["state"], state);
            assert_eq!(source["old_work"], old);
        };
        let bound = |wired: &Wired, at| recursored(wired, |cursor| cursor.pending_after_ms = at);
        clock.advance(BOUND);
        read(&published(&wired, &figures(&wired)), true, "paused", false);
        clock.advance(1);
        read(&published(&wired, &figures(&wired)), true, "paused", true);
        assert_eq!(kernels_own(&wired, &clock), ("paused", true));
        read(&first_step_of_the_loop(&mut wired), true, "paused", true);
        support::resume(&wired.layout, &clock);
        rescoped(&wired, |scope| {
            scope.paused_at = Some(Timestamp::from_millis(START))
        });
        bound(&wired, BOUND + 1);
        read(&published(&wired, &figures(&wired)), false, "paused", false);
        bound(&wired, BOUND);
        read(&published(&wired, &figures(&wired)), false, "paused", true);
        assert_eq!(kernels_own(&wired, &clock), ("paused", true));
        read(&first_step_of_the_loop(&mut wired), false, "paused", true);
        rescoped(&wired, |scope| scope.paused_at = None);
        read(&first_step_of_the_loop(&mut wired), false, "busy", true);
        drop(wired);
        case.finish();
    }

    #[test]
    fn old_work_reads_true_beside_a_stale_source_a_stored_failure_and_a_refused_append() {
        let case = Case::new("figures-bound-states");
        let clock = StoreClock::at(START);
        let keys = support::keys();
        let wired = settled_with(&case, &clock, &keys);
        one_pending_under_a_pause(&wired, &clock);
        support::resume(&wired.layout, &clock);
        let age = setup::STALE_AFTER_MS + 1;
        clock.advance(age);
        let read = |document: &serde_json::Value, state: &str, append: Option<&str>| {
            let source = append.map_or_else(|| still_healthy(document), |_| intake(document));
            let word = ["status", "reason"].map(|name| document[name].as_str());
            let refused = ["degraded", "source_refuses_posts"].map(Some);
            assert_eq!(word, append.map_or([Some("healthy"), None], |_| refused));
            assert_eq!(source["state"], state);
            assert_eq!(source.get("append_failure_kind"), Some(&append.into()));
            assert_eq!(source["oldest_pending_age_ms"], age);
            assert_eq!(source["pending_after_ms"], BOUND, "beside `{state}`");
            assert_eq!(source["old_work"], true, "beside `{state}`");
        };
        read(&published(&wired, &figures(&wired)), "stale", None);
        let failed = |failure| recursored(&wired, |cursor| cursor.last_failure = failure);
        let now = Timestamp::from_millis(clock.now());
        failed(Some(IntakeFailure::new(now, Calls::planted())));
        read(&published(&wired, &figures(&wired)), "unreadable", None);
        failed(None);
        let served = Served::from_wired(&case, &keys, wired, quiet());
        let base = i64::try_from(START << 20).expect("a base");
        source_row(&served.layout, base + (1 << 20));
        let request = post("/v1/intake", &event("mail", "one", "body"));
        assert_eq!(served.exchange(&request), support::UNAVAILABLE);
        served.board.post(&served.stepper, &served.health);
        let document = support::document(&served.exchange(&get("/v1/health")));
        read(&document, "unreadable", Some("refused"));
        served.close();
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_clock_the_summary_or_the_cursors_root_reads_null_old_work() {
        let case = Case::new("figures-bound-failed");
        let clock = StoreClock::at(START);
        let wired = settled(&case, &clock);
        one_pending_under_a_pause(&wired, &clock);
        clock.advance(BOUND + 1);
        let calls = Calls::default();
        let stepper = stepper(&wired, &calls);
        let of = |word: fn(&serde_json::Value) -> &serde_json::Value| {
            let read = stepper.figures(&wired.opened.spool, GateCounts::default());
            let source = word(&published(&wired, &read)).clone();
            let names = [
                "state",
                "oldest_pending_age_ms",
                "pending_after_ms",
                "old_work",
            ];
            names.map(|name| source.get(name).cloned())
        };
        let read = || of(still_healthy);
        let members = |state: &str, age: Option<u64>, bound: Option<u64>, old: Option<bool>| {
            [state.into(), age.into(), bound.into(), old.into()].map(Some::<serde_json::Value>)
        };
        let (age, bound) = (Some(BOUND + 1), Some(BOUND));
        let all = members("paused", age, bound, Some(true));
        let ahead = calls.count();
        assert_eq!(read(), all, "no read failed");
        assert_eq!(calls.count() - ahead, 9, "the store calls of one pass");
        let stored = |at| recursored(&wired, |cursor| cursor.pending_after_ms = at);
        stored(BOUND + 1);
        let raised = members("paused", age, age, Some(false));
        assert_eq!(read(), raised, "a bound stored between two passes");
        stored(BOUND);
        recursored(&wired, |cursor| {
            cursor.pending_alert_at = Some(Timestamp::from_millis(START));
        });
        let failed = |age, bound, old| members("unreadable", age, bound, old);
        calls.fail_now();
        let unread = of(clock_unread);
        assert_eq!(unread, failed(None, bound, None), "the store's clock");
        calls.fail_summary();
        assert_eq!(read(), failed(None, bound, None), "the pending summary");
        calls.fail_get(Key::Scope(ScopeId::STORE));
        assert_eq!(read(), failed(age, bound, Some(true)), "the store's pause");
        stored(BOUND + 1);
        assert_eq!(
            read(),
            failed(age, age, Some(false)),
            "the same, at the bound"
        );
        stored(BOUND);
        calls.fail_get(Key::Scope(support::registered(&*wired.opened.records)));
        assert_eq!(read(), failed(age, None, None), "the cursor's scope");
        calls.fail_get(Key::SourceCursor(support::source()));
        assert_eq!(read(), failed(None, None, None), "the cursor");
        rescoped(&wired, |scope| scope.parent = Some(ScopeId::STORE));
        let document = published(&wired, &figures(&wired));
        let source = still_healthy(&document);
        assert_eq!(source["state"], "unreadable");
        assert_eq!(source["oldest_pending_age_ms"], BOUND + 1);
        assert!(null(source, "pending_after_ms"), "the scope has a parent");
        assert!(null(source, "old_work"), "the scope has a parent");
        rescoped(&wired, |scope| scope.parent = None);
        let connection = orphan(&wired.layout);
        let document = published(&wired, &figures(&wired));
        let source = still_healthy(&document);
        assert!(null(source, "accepted"), "the spool did not read");
        assert_eq!(source["state"], "unreadable");
        assert_eq!(source["pending_after_ms"], BOUND);
        assert_eq!(source["old_work"], true, "the spool");
        drop(connection);
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn accepted_counts_the_appends_of_a_spool_made_in_the_last_millisecond_under_2_43() {
        let case = Case::new("figures-ceiling");
        let clock = StoreClock::at((1 << 43) - 1);
        let wired = support::wired(&case, &clock);
        assert_eq!(figures(&wired).accepted, Some(0), "a fresh spool");
        let appended = wired
            .producer
            .append(&support::source(), &support::arrival("a"));
        appended.expect("one append");
        assert_eq!(figures(&wired).accepted, Some(1), "one append");
        drop(wired);
        clock.advance(10);
        let wired = support::wired(&case, &clock);
        assert_eq!(figures(&wired).accepted, Some(1), "after a reopen");
        source_row(&wired.layout, i64::MAX);
        assert_eq!(
            figures(&wired).accepted,
            Some((1 << 20) - 1),
            "a full source"
        );
        drop(wired);
        case.finish();
    }

    #[test]
    fn accepted_reads_the_whole_range_of_a_full_source() {
        let case = Case::new("figures-full");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let base = i64::try_from(START << 20).expect("a base");
        source_row(&wired.layout, base + (1 << 20));
        assert_eq!(wired.opened.spool.left(&support::source()).ok(), Some(0));
        assert_eq!(figures(&wired).accepted, Some(1 << 20), "every position");
        drop(wired);
        case.finish();
    }

    fn spool_line(served: &Served) -> String {
        spool_of(&served.exchange(&operator("status", None)))
    }

    fn posted(served: &Served) -> [serde_json::Value; 3] {
        served.board.post(&served.stepper, &served.health);
        let document = support::document(&served.exchange(&get("/v1/health")));
        let source = intake(&document);
        ["append_failure_kind", "append_failure_age_ms", "state"].map(|name| source[name].clone())
    }

    #[test]
    fn a_busy_spool_names_the_failure_with_its_kind_and_its_age_in_the_document_and_the_status_line()
     {
        let case = Case::new("figures-append-busy");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let lock = support::spool_file(&served.layout);
        lock.execute_batch("BEGIN IMMEDIATE")
            .expect("the spool's write lock");
        let request = post("/v1/intake", &event("mail", "one", "body"));
        assert_eq!(served.exchange(&request), support::UNAVAILABLE);
        let failing = |age: u64| -> [serde_json::Value; 3] {
            ["unavailable".into(), age.into(), "unreadable".into()]
        };
        assert_eq!(posted(&served), failing(0));
        clock.advance(7_000);
        let line = "spool source=intake layout=1 left=1048576 unread=0 range=open \
                    append_failure_kind=unavailable append_failure_age_ms=7000";
        assert_eq!(spool_line(&served), line);
        let document = support::document(&served.exchange(&get("/v1/health")));
        assert_eq!(intake(&document)["append_failure_age_ms"], 0);
        assert_eq!(posted(&served), failing(7_000));
        assert_eq!(spool_line(&served), line);
        lock.execute_batch("ROLLBACK")
            .expect("the lock is released");
        drop(lock);
        assert_eq!(served.exchange(&request), ACCEPTED);
        let null = serde_json::Value::Null;
        assert_eq!(posted(&served), [null.clone(), null, "quiet".into()]);
        served.close();
        case.finish();
    }

    #[test]
    fn a_refused_append_names_the_kind_refused() {
        let case = Case::new("figures-append-refused");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        let base = i64::try_from(START << 20).unwrap();
        source_row(&served.layout, base + (1 << 20));
        let request = post("/v1/intake", &event("mail", "one", "body"));
        assert_eq!(served.exchange(&request), support::UNAVAILABLE);
        let refused: [serde_json::Value; 3] = ["refused".into(), 0.into(), "unreadable".into()];
        assert_eq!(posted(&served), refused);
        let line = "spool source=intake layout=1 left=0 unread=0 range=ended \
                    append_failure_kind=refused append_failure_age_ms=0";
        assert_eq!(spool_line(&served), line);
        served.close();
        case.finish();
    }

    #[test]
    fn a_second_failure_behind_a_clear_pass_counts_its_age_from_its_own_first_pass() {
        let case = Case::new("figures-append-again");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        let base = i64::try_from(START << 20).unwrap();
        let refused = |age: u64| -> [serde_json::Value; 3] {
            ["refused".into(), age.into(), "unreadable".into()]
        };
        source_row(&served.layout, base + (1 << 20));
        let one = post("/v1/intake", &event("mail", "one", "body"));
        assert_eq!(served.exchange(&one), support::UNAVAILABLE);
        assert_eq!(posted(&served), refused(0));
        clock.advance(3_000);
        assert_eq!(posted(&served), refused(3_000));
        source_row(&served.layout, base + 1);
        assert_eq!(served.exchange(&one), ACCEPTED);
        source_row(&served.layout, base + (1 << 20));
        let two = post("/v1/intake", &event("mail", "two", "body"));
        assert_eq!(served.exchange(&two), support::UNAVAILABLE);
        let line = "spool source=intake layout=1 left=0 unread=0 range=ended \
                    append_failure_kind=refused append_failure_age_ms=3000";
        assert_eq!(spool_line(&served), line, "no pass observed the success");
        assert_eq!(posted(&served), refused(3_000));
        source_row(&served.layout, base + 1);
        assert_eq!(served.exchange(&two), ACCEPTED);
        let null = serde_json::Value::Null;
        assert_eq!(posted(&served), [null.clone(), null, "quiet".into()]);
        clock.advance(4_000);
        source_row(&served.layout, base + (1 << 20));
        assert_eq!(served.exchange(&two), support::UNAVAILABLE);
        let line = "spool source=intake layout=1 left=0 unread=0 range=ended \
                    append_failure_kind=refused append_failure_age_ms=-";
        assert_eq!(
            spool_line(&served),
            line,
            "ahead of the second failure's pass"
        );
        assert_eq!(
            posted(&served),
            refused(0),
            "the second failure's first pass"
        );
        clock.advance(2_000);
        assert_eq!(posted(&served), refused(2_000));
        served.close();
        case.finish();
    }

    #[test]
    fn the_endpoints_status_reads_the_loops_handle_of_the_spool_beside_a_dead_producer() {
        let case = Case::new("figures-dead-producer");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        let connection = orphan(&served.layout);
        let request = post("/v1/intake", &event("mail", "one", "body"));
        assert_eq!(served.exchange(&request), support::UNAVAILABLE);
        assert!(served.producer.is_dead(), "the append meets the damage");
        connection
            .execute("DELETE FROM delivery WHERE position = 1", [])
            .expect("the damage goes");
        drop(connection);
        let line = "spool source=intake layout=1 left=1048576 unread=0 range=open \
                    append_failure_kind=unavailable append_failure_age_ms=-";
        assert_eq!(spool_line(&served), line, "the loop's handle reads");
        served.close();
        case.finish();
    }

    #[test]
    fn a_live_services_status_reads_the_loops_handle_of_the_spool_beside_a_dead_producer() {
        let case = Case::new("figures-live-dead-producer");
        let layout = case.layout();
        let keys = support::keys();
        let stand_in = support::StandIn::serving(&keys);
        let client = support::client(&keys, true);
        let mut up = Up::start(case.root(), "spooled", &stand_in);
        up.idle();
        let connection = orphan(&layout);
        let request = post("/v1/intake", &event("mail", "one", "body"));
        let answer = up.exchange(&client, &request);
        assert_eq!(answer, support::UNAVAILABLE, "the append meets the damage");
        connection
            .execute("DELETE FROM delivery WHERE position = 1", [])
            .expect("the damage goes");
        drop(connection);
        let line = "spool source=intake layout=1 left=1048576 unread=0 range=open \
                    append_failure_kind=unavailable append_failure_age_ms=-";
        let answer = up.exchange(&client, &operator("status", None));
        assert_eq!(spool_of(&answer), line, "the loop's handle reads");
        up.send("pass");
        let ran = up.finish();
        assert_eq!(
            ran.status.code(),
            Some(1),
            "the dead producer ends the host"
        );
        case.finish();
    }

    #[test]
    fn the_endpoints_status_over_a_spool_whose_reads_fail_prints_a_dash_for_each_figure() {
        let case = Case::new("figures-unread-spool");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        let connection = orphan(&served.layout);
        let line = "spool source=intake layout=1 left=- unread=- range=- \
                    append_failure_kind=- append_failure_age_ms=-";
        assert_eq!(spool_line(&served), line);
        drop(connection);
        served.close();
        case.finish();
    }

    #[test]
    fn the_endpoints_status_counts_the_unread_deliveries_of_a_live_source() {
        let case = Case::new("figures-unread");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        for id in ["one", "two"] {
            let request = post("/v1/intake", &event("mail", id, "body"));
            assert_eq!(served.exchange(&request), ACCEPTED, "{id}");
        }
        let line = "spool source=intake layout=1 left=1048574 unread=2 range=open \
                    append_failure_kind=- append_failure_age_ms=-";
        assert_eq!(spool_line(&served), line);
        served.close();
        case.finish();
    }

    #[test]
    fn the_documents_unread_and_the_status_lines_unread_read_one_figure() {
        let case = Case::new("figures-unread-member");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        for id in ["one", "two", "three"] {
            let request = post("/v1/intake", &event("mail", id, "body"));
            assert_eq!(served.exchange(&request), ACCEPTED, "{id}");
        }
        let null = serde_json::Value::Null;
        assert_eq!(posted(&served), [null.clone(), null, "quiet".into()]);
        let document = support::document(&served.exchange(&get("/v1/health")));
        let source = intake(&document);
        let read = (&source["unread"], &source["pending"]);
        assert_eq!(read, (&3.into(), &0.into()));
        let line = "spool source=intake layout=1 left=1048573 unread=3 range=open \
                    append_failure_kind=- append_failure_age_ms=-";
        assert_eq!(spool_line(&served), line);
        served.close();
        case.finish();
    }

    #[test]
    fn a_take_in_moves_the_unread_deliveries_to_pending_and_drops_the_repeat() {
        let case = Case::new("figures-unread-taken");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let calls = Calls::default();
        let mut stepper = stepper(&wired, &calls);
        for id in ["a", "b", "a"] {
            let arrival = support::arrival(id);
            let appended = wired.producer.append(&support::source(), &arrival);
            appended.expect("one append");
        }
        let counts = tod::serve::run::GateCounts::default;
        let read = stepper.figures(&wired.opened.spool, counts());
        assert_eq!(read.unread, Some(3), "ahead of the take-in");
        support::pause(&wired.layout, &clock);
        assert!(matches!(stepper.step(), Stepped::Paused(took) if took.stored == 2));
        let read = stepper.figures(&wired.opened.spool, counts());
        let figures = (read.unread, read.pending, read.accepted);
        assert_eq!(figures, (Some(0), Some(2), Some(3)), "behind the take-in");
        let document = published(&wired, &read);
        let source = intake(&document);
        let members = (&source["unread"], &source["pending"], &source["accepted"]);
        assert_eq!(members, (&0.into(), &2.into(), &3.into()));
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_cursor_or_of_the_spool_reads_null_unread() {
        let case = Case::new("figures-unread-null");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let calls = Calls::default();
        let stepper = stepper(&wired, &calls);
        let appended = wired
            .producer
            .append(&support::source(), &support::arrival("a"));
        appended.expect("one append");
        calls.fail_get(Key::SourceCursor(support::source()));
        let read = stepper.figures(&wired.opened.spool, tod::serve::run::GateCounts::default());
        let figures_read = (read.unread, read.accepted);
        assert_eq!(figures_read, (None, Some(1)), "the cursor did not read");
        assert!(
            null(intake(&published(&wired, &read)), "unread"),
            "the cursor"
        );
        let connection = orphan(&wired.layout);
        let read = figures(&wired);
        let figures_read = (read.unread, read.accepted, read.pending);
        assert_eq!(
            figures_read,
            (None, None, Some(0)),
            "the spool did not read"
        );
        assert!(
            null(intake(&published(&wired, &read)), "unread"),
            "the spool"
        );
        drop(connection);
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn a_cursor_ahead_of_the_acknowledged_position_counts_its_deliveries_as_read() {
        let case = Case::new("figures-unread-cursor");
        let clock = StoreClock::at(START);
        let wired = support::wired(&case, &clock);
        let calls = Calls::default();
        let mut stepper = stepper(&wired, &calls);
        for id in ["a", "b", "c"] {
            let appended = wired
                .producer
                .append(&support::source(), &support::arrival(id));
            appended.expect("one append");
        }
        let at = last(&wired.layout).get();
        let stored = i64::try_from(at).expect("a stored position");
        let connection = support::spool_file(&wired.layout);
        let name = support::source();
        let name = name.as_str().as_bytes();
        connection.execute(
            "CREATE TEMP TABLE kept AS SELECT * FROM delivery WHERE source = ?1 AND position > ?2",
            rusqlite::params![name, stored - 2],
        ).expect("keep the last two deliveries");
        support::pause(&wired.layout, &clock);
        assert!(matches!(stepper.step(), Stepped::Paused(took) if took.stored == 3));
        let lowered = "UPDATE source SET acked = ?2 WHERE name = ?1";
        let lowered = connection.execute(lowered, rusqlite::params![name, stored - 2]);
        assert_eq!(
            lowered.expect("the update"),
            1,
            "the acknowledged position under the cursor"
        );
        let restored = connection.execute("INSERT INTO delivery SELECT * FROM kept", []);
        assert_eq!(restored.expect("restore the retained deliveries"), 2);
        let acked = wired.opened.spool.acked(&support::source()).expect("acked");
        assert_eq!(acked.get(), at - 2, "the spool reads the planted position");
        let kept = wired
            .opened
            .spool
            .read(&support::source(), acked, 2)
            .expect("read the retained deliveries");
        assert_eq!(
            kept.arrivals(),
            [support::arrival("b"), support::arrival("c")]
        );
        let read = stepper.figures(&wired.opened.spool, tod::serve::run::GateCounts::default());
        let figures_read = (read.unread, read.pending, read.accepted);
        assert_eq!(
            figures_read,
            (Some(0), Some(3), Some(3)),
            "the cursor's position"
        );
        drop(connection);
        drop(stepper);
        drop(wired);
        case.finish();
    }

    #[test]
    fn health_distinguishes_an_append_failure_on_a_live_spool_from_quiet() {
        let case = Case::new("figures-append-failed");
        let served = Served::new(&case, &StoreClock::at(START), quiet());
        let base = i64::try_from(START << 20).unwrap();
        source_row(&served.layout, base + (1 << 20));
        let request = post("/v1/intake", &event("mail", "one", "body"));
        assert_eq!(served.exchange(&request), support::UNAVAILABLE);
        assert!(!served.producer.is_dead());
        served.board.post(&served.stepper, &served.health);
        let doc = support::document(&served.exchange(&get("/v1/health")));
        assert_eq!(intake(&doc)["state"], "unreadable");
        source_row(&served.layout, base + 1);
        assert_eq!(served.exchange(&request), ACCEPTED);
        served.board.post(&served.stepper, &served.health);
        let doc = support::document(&served.exchange(&get("/v1/health")));
        assert_eq!(intake(&doc)["state"], "quiet");
        served.close();
        case.finish();
    }

    #[test]
    fn an_append_refused_behind_an_accepted_one_whose_worker_stands_in_its_wake_reads_unreadable() {
        let case = Case::new("figures-append-order");
        let (entered, standing) = mpsc::channel();
        let (release, go) = mpsc::channel::<()>();
        let first = Mutex::new(Some((entered, go)));
        let wake: Wake = Arc::new(move || {
            let first = first.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some((entered, go)) = first {
                entered.send(()).expect("the case waits for the first wake");
                go.recv_timeout(support::DEADLINE)
                    .expect("the case releases the first worker");
            }
        });
        let served = Served::new(&case, &StoreClock::at(START), wake);
        let base = i64::try_from(START << 20).unwrap();
        let accepted = post("/v1/intake", &event("mail", "one", "body"));
        let refused = post("/v1/intake", &event("mail", "two", "body"));
        let (at, client) = (served.address, Arc::clone(&served.client));
        let first = std::thread::spawn(move || support::exchange(at, &client, &accepted));
        standing
            .recv_timeout(support::DEADLINE)
            .expect("the first worker stands in its wake");
        source_row(&served.layout, base + (1 << 20));
        assert_eq!(served.exchange(&refused), support::UNAVAILABLE);
        release.send(()).expect("the first worker waits");
        assert_eq!(first.join().expect("the first post's answer"), ACCEPTED);
        served.board.post(&served.stepper, &served.health);
        let doc = support::document(&served.exchange(&get("/v1/health")));
        assert_eq!(intake(&doc)["state"], "unreadable");
        served.close();
        case.finish();
    }

    #[test]
    fn a_failed_read_of_the_unheld_operations_keeps_the_documents_last_word() {
        let case = Case::new("figures-unheld");
        let clock = StoreClock::at(START);
        let mut wired = settled(&case, &clock);
        let note = unheld::plant(&wired.opened).alert().id();
        let note = Key::Note(note.expect("a note id"));
        wired.fixed.runner = unheld::runner();
        let calls = Calls::default();
        let stepper = stepper(&wired, &calls);
        let faults = Faults::of(&wired.opened, &wired.producer);
        let board = support::board(&stepper, &wired.health, &wired.opened.spool);
        let (told, shown) = (Arc::new(Mutex::new(Vec::new())), board.shown.clone());
        let words = Arc::clone(&told);
        let wait: Wait = Box::new(move |_| {
            let document: serde_json::Value =
                serde_json::from_slice(&shown.bytes()).expect("the loop's document");
            let mut words = words.lock().unwrap_or_else(PoisonError::into_inner);
            words.push(document["status"].as_str().expect("a word").to_owned());
            if words.len() == 4 {
                return Woke::Done;
            }
            let failing = (words.len() % 2 == 1).then(|| note.clone());
            *calls.key.lock().unwrap_or_else(PoisonError::into_inner) = failing;
            clock.advance(tod::serve::run::ALERTS_MS);
            Woke::Again
        });
        let (wait, stops) = support::guarded(wait, support::no_stops());
        let ended = support::looped(stepper, &faults, wait, &stops, &mut wired.health, &board);
        assert_eq!(ended, 0, "the loop ends at its last wait");
        let told = told.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let want = ["healthy", "healthy", "degraded", "degraded"];
        assert_eq!(told, want, "a failed read stands second and fourth");
        drop(wired);
        case.finish();
    }

    #[test]
    fn the_unheld_operations_are_read_once_a_period_whatever_the_other_alerts_answer() {
        let case = Case::new("figures-unheld-period");
        let clock = StoreClock::at(START);
        let mut wired = settled(&case, &clock);
        support::pause(&wired.layout, &clock);
        let made = unheld::plant(&wired.opened);
        let own = made.operation.clone();
        let note = made
            .alert()
            .note(own.scope, own.compartment, own.created_at);
        let note = Record::Note(note.expect("a note"));
        let put = Transaction::new().put(note, Expect::Absent);
        wired.opened.records.commit(put).expect("the note");
        let notes = support::rows(&*wired.opened.records, RecordKind::Note).len();
        let calls = Calls::default();
        let stepper = stepper(&wired, &calls);
        let faults = Faults::of(&wired.opened, &wired.producer);
        let board = support::board(&stepper, &wired.health, &wired.opened.spool);
        calls.fail_get(Key::SourceCursor(support::source()));
        let (seen, shown) = (Arc::new(Mutex::new(Vec::new())), board.shown.clone());
        let passes = Arc::clone(&seen);
        let stops = support::stops(move |stop| {
            if let Stop::Stepped(_) = stop {
                let document: serde_json::Value =
                    serde_json::from_slice(&shown.bytes()).expect("the loop's document");
                let mut passes = passes.lock().unwrap_or_else(PoisonError::into_inner);
                passes.push((
                    calls.count.swap(0, Ordering::SeqCst),
                    document["reason"].clone(),
                ));
            }
        });
        let (records, mut waits) = (Arc::clone(&wired.opened.records), 0);
        let wait: Wait = Box::new(move |_| {
            waits += 1;
            if waits == 2 {
                let (mut settled, held) = (own.clone(), made.row(&*records));
                settled.state = tod_core::records::OperationState::Failed;
                let expect = Expect::Version(held.version());
                let put = Transaction::new().put(Record::Operation(settled), expect);
                records.commit(put).expect("the settled operation");
            }
            if waits < 3 { Woke::Again } else { Woke::Done }
        });
        let (wait, stops) = support::guarded(wait, stops);
        let ended = support::looped(stepper, &faults, wait, &stops, &mut wired.health, &board);
        assert_eq!(ended, 0, "the loop ends at its last wait");
        let behind = support::rows(&*wired.opened.records, RecordKind::Note).len();
        assert_eq!(behind, notes, "the old work's note did not land");
        let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let [(_, first), second, third] = &seen[..] else {
            panic!("three passes: {seen:?}");
        };
        assert_eq!(first, "operations_unheld", "at the first pass");
        assert_eq!(second, third, "no read of the operation inside the period");
        drop(wired);
        case.finish();
    }
}

mod held_words_go_through_the_front {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::fs::MetadataExt;
    use std::time::Duration;
    use tod::cli::Command;
    use tod::forward::{self, Client};
    use tod::operator::Exit;
    use tod_reference_reader::OPERATOR_BOUND;

    const REGION: &str = "test-1";
    const ADDRESS: &str = "https://front.invalid/stage";
    const LIMIT: Duration = Duration::from_secs(7);
    const UNNAMED: &str = "another process holds the root, and no front is named for it";
    const UNSENT: &str = "another process holds the root, and the client sent nothing to its front";
    const REFUSAL: &str = "the front or the service answered with a refusal or an error; the command was sent once, and tod status shows what stands";
    const UNREAD: &str =
        "no answer was read; the command was sent at most once, and tod status shows what stands";

    type Values = [Option<OsString>; 3];
    type Reply = Option<(u8, Vec<u8>)>;
    type Ran = (Exit, String, String);

    enum Seen {
        Opened(std::fs::File),
        Ended(Exit, String),
    }

    /// `Front` keeps the stand-in, `starts`, `report`, and the `answer` pipe outside the client's initially empty
    /// `scratch` directory.
    struct Front {
        dir: Case,
        scratch: Case,
        marker: String,
        waits: Arc<Mutex<Vec<Duration>>>,
    }

    impl Front {
        fn new() -> Self {
            let (dir, scratch) = (Case::new("front"), Case::new("front-scratch"));
            let marker = format!("caller-text-{}", task_id());
            let root = dir.root().display();
            let script = format!(
                "#!/bin/sh\necho $$ >> \"{root}/starts\"\nn=0\nwhile read -r line; do n=$((n+1)); done < \"{root}/starts\"\nread -r allowed < \"{root}/allowed\"\n[ \"$n\" -gt \"$allowed\" ] && exit 98\n{{ printf '%s\\n' \"$HOME\" \"$@\"; }} > \"{root}/report\"\n/usr/bin/readlink /proc/$$/fd/2 > \"{root}/stderr\"\necho {marker} >&2\nexec 3< \"{root}/answer\"\nread -r status <&3 || exit 99\n/bin/cat <&3\nexit \"$status\"\n"
            );
            let program = dir.root().join("client");
            std::fs::write(&program, script).expect("the stand-in");
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
            std::fs::set_permissions(&program, mode).expect("the stand-in's mode");
            let mut made = std::process::Command::new("mkfifo");
            let made = made.arg(dir.root().join("answer")).status();
            assert!(made.expect("mkfifo").success(), "the pipe");
            Self {
                dir,
                scratch,
                marker,
                waits: Arc::default(),
            }
        }

        fn client(&self) -> Client {
            let waits = Arc::clone(&self.waits);
            Client {
                program: self.dir.root().join("client"),
                scratch: self.scratch.root().to_path_buf(),
                deadline: LIMIT,
                wait: Box::new(move |ended, deadline| {
                    let mut waits = waits.lock().unwrap_or_else(PoisonError::into_inner);
                    waits.push(deadline);
                    drop(waits);
                    ended.within(Duration::MAX)
                }),
            }
        }

        fn starts(&self) -> usize {
            let starts = std::fs::read_to_string(self.dir.root().join("starts"));
            starts.map_or(0, |starts| starts.lines().count())
        }

        fn report(&self) -> Vec<String> {
            let report = std::fs::read_to_string(self.dir.root().join("report"));
            report
                .expect("the report")
                .lines()
                .map(str::to_owned)
                .collect()
        }

        fn call(
            &self,
            command: &Command,
            (values, client): (Values, Client),
            out: &mut (dyn Write + Send),
            reply: impl FnOnce(&[String]) -> Reply,
        ) -> (Exit, String) {
            let pipe = self.dir.root().join("answer");
            let (before, scratch) = (self.starts(), client.scratch.clone());
            let allowed = (before + 1).to_string();
            std::fs::write(self.dir.root().join("allowed"), allowed).expect("the allowance");
            let (sender, seen) = mpsc::channel();
            let ended = std::thread::scope(|scope| {
                let ended = sender.clone();
                scope.spawn(move || {
                    let mut err = Vec::new();
                    let exit = forward::held(command, values, client, out, &mut err);
                    let err = String::from_utf8(err).expect("UTF-8");
                    ended.send(Seen::Ended(exit, err)).expect("the case reads");
                });
                let writer = pipe.clone();
                scope.spawn(move || {
                    let opened = std::fs::OpenOptions::new().write(true).open(writer);
                    let _ = sender.send(Seen::Opened(opened.expect("the pipe opens")));
                });
                let (mut reply, mut ended, mut opened, mut _reader) =
                    (Some(reply), None, false, None);
                while ended.is_none() || !opened {
                    match seen.recv().expect("each thread sends once") {
                        Seen::Opened(mut file) => {
                            opened = true;
                            let reply = reply.take().filter(|_| ended.is_none());
                            if let Some((status, output)) =
                                reply.and_then(|reply| self.replied(&scratch, reply))
                            {
                                let status = format!("{status}\n").into_bytes();
                                let _ = file.write_all(&[status, output].concat());
                            } else {
                                _reader = Some(file);
                            }
                        }
                        Seen::Ended(exit, err) => {
                            if !opened {
                                let mut reader = std::fs::File::options();
                                _reader = reader.read(true).write(true).open(&pipe).ok();
                            }
                            ended = Some((exit, err));
                        }
                    }
                }
                ended.expect("held ended")
            });
            assert!(
                self.starts() <= before + 1,
                "the word started the client once at most"
            );
            let left = std::fs::read_dir(self.scratch.root())
                .expect("the scratch")
                .count();
            assert_eq!(left, 0, "behind the call the scratch holds no entry");
            let waits = self.waits.lock().unwrap_or_else(PoisonError::into_inner);
            assert!(
                waits.iter().all(|deadline| *deadline == LIMIT),
                "each wait took the client's deadline: {waits:?}"
            );
            drop(waits);
            ended
        }

        /// `replied` checks the call's home and the client's standard error while the stand-in waits on its pipe.
        fn replied(&self, scratch: &Path, reply: impl FnOnce(&[String]) -> Reply) -> Reply {
            let report = self.report();
            let replied = reply(&report);
            if replied.is_some() {
                let home = std::fs::symlink_metadata(&report[0]).expect("the call's home");
                let scratch = std::fs::canonicalize(scratch).expect("the scratch");
                assert_eq!(Path::new(&report[0]).parent(), Some(scratch.as_path()));
                assert!(
                    home.is_dir() && home.mode() & 0o7777 == 0o700,
                    "a private home"
                );
                let stderr = std::fs::read_to_string(self.dir.root().join("stderr"));
                assert_eq!(stderr.expect("the descriptor"), "/dev/null\n");
            }
            replied
        }

        fn ran(
            &self,
            command: &Command,
            given: (Values, Client),
            reply: impl FnOnce(&[String]) -> Reply,
        ) -> Ran {
            let mut out = Vec::new();
            let (exit, err) = self.call(command, given, &mut out, reply);
            (exit, String::from_utf8(out).expect("UTF-8"), err)
        }

        fn finish(self) {
            self.scratch.finish();
            self.dir.finish();
        }
    }

    fn named(root: &Path) -> Values {
        [Some(root.into()), Some(ADDRESS.into()), Some(REGION.into())]
    }

    fn word(words: &[&str]) -> Command {
        tod::cli::parse(support::words(words)).expect("the binary's words")
    }

    fn forwarded<'a>(
        served: &'a Served,
        sent: &'a mut Vec<String>,
    ) -> impl FnOnce(&[String]) -> Reply + 'a {
        move |report| {
            sent.clone_from(&report.to_vec());
            let request = report.last().expect("the request");
            let answer = served.exchange(&post("/v1/operator", request.as_bytes()));
            let (status, _, body) = support::parts(&answer);
            Some(if status == "HTTP/1.1 200 OK" {
                (0, body)
            } else {
                (254, Vec::new())
            })
        }
    }

    fn binary(case: &Case, clock: &StoreClock, words: &[&str]) -> (u64, Vec<String>, Vec<String>) {
        let command = tod::cli::parse(support::words(words)).expect("the binary's words");
        let ports = support::operator_ports(&case.layout(), clock);
        let spool = spool(&case.layout());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let zero = tod::operator::Beside {
            host: Some(Box::new(|| Timestamp::from_millis(0))),
            service: None,
            spooled: Some(tod::serve::status::read(&spool, None, None)),
        };
        let exit = tod::operator::run_with(&command, &ports, &zero, &mut out, &mut err);
        let lines = |text: &[u8]| {
            String::from_utf8_lossy(text)
                .lines()
                .map(str::to_owned)
                .collect()
        };
        (exit as u64, lines(&out), lines(&err))
    }

    fn lines(ran: &Ran) -> (u64, Vec<String>, Vec<String>) {
        let lines = |text: &str| text.lines().map(str::to_owned).collect();
        (ran.0 as u64, lines(&ran.1), lines(&ran.2))
    }

    fn failed(word: &str, line: &str) -> Ran {
        (Exit::Failed, String::new(), format!("tod {word}: {line}\n"))
    }

    #[test]
    fn each_word_through_the_front_prints_the_endpoints_lines_and_takes_its_exit() {
        let case = Case::new("forward-equal");
        let clock = StoreClock::at(START);
        let served = Served::new(&case, &clock, quiet());
        assert_eq!(
            served.exchange(&post("/v1/intake", &event("mail", "a", "x"))),
            ACCEPTED
        );
        served.close();
        settle(&case);
        let done = support::tasks(&support::open_records(&case.layout(), &clock))[0]
            .id
            .to_string();
        let served = Served::new(&case, &clock, quiet());
        let front = Front::new();
        let root = case.root().display().to_string();
        let absent = task_id();
        let rows = [
            ("status", None),
            ("pause", None),
            ("status", None),
            ("resume", None),
            ("cancel", Some(absent.as_str())),
            ("cancel", Some(done.as_str())),
        ];
        for (name, task) in rows {
            let words: Vec<&str> = [name, root.as_str()].into_iter().chain(task).collect();
            let mut sent = Vec::new();
            let given = (named(case.root()), front.client());
            let ran = front.ran(&word(&words), given, forwarded(&served, &mut sent));
            let due = binary(&case, &clock, &words);
            assert_eq!(lines(&ran), due, "{name} {task:?}");
            let task = task
                .map(|task| format!(r#","task":"{task}""#))
                .unwrap_or_default();
            let request = format!(r#"{{"v":1,"command":"{name}"{task}}}"#);
            let tail = [
                "--region",
                REGION,
                "--endpoint-url",
                ADDRESS,
                "--cli-input-json",
                &request,
            ];
            assert_eq!(
                sent[sent.len() - 6..],
                tail,
                "{name}: the stand-in's last six words"
            );
            assert!(!ran.1.contains(&front.marker) && !ran.2.contains(&front.marker));
        }
        let spelled = format!("{root}/");
        let mut sent = Vec::new();
        let given = (named(case.root()), front.client());
        let ran = front.ran(
            &word(&["status", &spelled]),
            given,
            forwarded(&served, &mut sent),
        );
        assert_eq!(
            ran.0,
            Exit::Ran,
            "a root with a trailing separator is forwarded: {ran:?}"
        );
        assert_eq!(front.starts(), rows.len() + 1, "one start for each word");
        front.finish();
        served.close();
        case.finish();
    }

    #[test]
    fn a_denied_caller_runs_nothing() {
        let case = Case::new("forward-denied");
        let clock = StoreClock::at(START);
        settle(&case);
        let served = Served::new(&case, &clock, quiet());
        let root = served.layout.data().to_path_buf();
        let records = support::open_records(&served.layout, &clock);
        let (before, calls) = (support::versioned(&records), served.calls.count());
        let front = Front::new();
        let given = (named(&root), front.client());
        let ran = front.ran(
            &word(&["pause", &root.display().to_string()]),
            given,
            |_| Some((254, Vec::new())),
        );
        assert_eq!(ran, failed("pause", REFUSAL));
        assert_eq!(served.calls.count(), calls, "no store call");
        assert_eq!(support::versioned(&records), before, "the rows as before");
        front.finish();
        served.close();
        case.finish();
    }

    #[test]
    fn a_lost_answer_says_so_and_the_command_stands() {
        let case = Case::new("forward-lost");
        let clock = StoreClock::at(START);
        settle(&case);
        let served = Served::new(&case, &clock, quiet());
        let front = Front::new();
        let root = case.root().display().to_string();
        let mut sent = Vec::new();
        let forwarded = forwarded(&served, &mut sent);
        let given = (named(case.root()), front.client());
        let ran = front.ran(&word(&["pause", &root]), given, move |report| {
            forwarded(report).map(|_| (255, Vec::new()))
        });
        assert_eq!(ran, failed("pause", UNREAD));
        let (_, out, _) = binary(&case, &clock, &["status", &root]);
        assert!(out[0].contains(" paused=yes "), "the pause stands: {out:?}");
        assert_eq!(front.starts(), 1, "the stand-in started once");
        front.finish();
        served.close();
        case.finish();
    }

    #[test]
    fn a_call_past_its_deadline_kills_the_client() {
        let case = Case::new("forward-late");
        let clock = StoreClock::at(START);
        settle(&case);
        let served = Served::new(&case, &clock, quiet());
        let front = Front::new();
        let pipe = front.dir.root().join("answer");
        let mut client = front.client();
        let waits = Arc::clone(&front.waits);
        client.wait = Box::new(move |ended, deadline| {
            let mut waits = waits.lock().unwrap_or_else(PoisonError::into_inner);
            waits.push(deadline);
            let first = waits.len() == 1;
            drop(waits);
            if first {
                drop(std::fs::File::options().write(true).open(&pipe));
            }
            !first && ended.within(Duration::MAX)
        });
        let given = (named(case.root()), client);
        let command = word(&["pause", &case.root().display().to_string()]);
        let ran = front.ran(&command, given, |_| None);
        assert_eq!(ran, failed("pause", UNREAD));
        assert_eq!(front.starts(), 1, "one start");
        let pid = std::fs::read_to_string(front.dir.root().join("starts")).expect("the start");
        let proc = Path::new("/proc").join(pid.trim());
        assert!(!proc.exists(), "the reader killed and reaped the stand-in");
        assert!(served.reads.try_recv().is_err(), "no request");
        front.finish();
        served.close();
        case.finish();
    }

    #[test]
    fn an_output_that_is_no_answer_reads_as_no_answer() {
        let front = Front::new();
        let root = front.dir.root().to_path_buf();
        let mut padded = br#"{"v":1,"exit":0,"out":[],"err":[]}"#.to_vec();
        padded.resize(OPERATOR_BOUND + 1, b' ');
        let whole = br#"{"v":1,"exit":0,"out":["x"],"err":[]}"#.to_vec();
        let rows: [(u8, Vec<u8>, &str); 14] = [
            (0, Vec::new(), UNREAD),
            (0, b"no JSON".to_vec(), UNREAD),
            (0, br#"{"v":2,"exit":0,"out":[],"err":[]}"#.to_vec(), UNREAD),
            (0, br#"{"v":1,"exit":7,"out":[],"err":[]}"#.to_vec(), UNREAD),
            (0, br#"{"v":1,"exit":0,"out":[]}"#.to_vec(), UNREAD),
            (0, padded, UNREAD),
            (252, Vec::new(), UNREAD),
            (253, Vec::new(), UNREAD),
            (0, br#"[1,0,["x"],[]]"#.to_vec(), UNREAD),
            (
                0,
                br#"{"v":1,"exit":0,"out":["a\nb"],"err":[]}"#.to_vec(),
                UNREAD,
            ),
            (
                0,
                br#"{"v":1,"exit":0,"out":[],"err":["\u001b[2J"]}"#.to_vec(),
                UNREAD,
            ),
            (254, whole.clone(), REFUSAL),
            (255, whole.clone(), UNREAD),
            (7, whole, UNREAD),
        ];
        for (status, output, line) in rows {
            let shown = String::from_utf8_lossy(&output[..output.len().min(40)]).into_owned();
            let given = (named(&root), front.client());
            let ran = front.ran(
                &word(&["status", &root.display().to_string()]),
                given,
                |_| Some((status, output)),
            );
            assert_eq!(ran, failed("status", line), "{status} {shown}");
        }
        front.finish();
    }

    #[test]
    fn nothing_sent_keeps_status_3() {
        let front = Front::new();
        let root = front.dir.root().to_path_buf();
        let held = |client: Client| {
            let given = (named(&root), client);
            front.ran(
                &word(&["pause", &root.display().to_string()]),
                given,
                |_| panic!("a call"),
            )
        };
        let mut absent = front.client();
        absent.program = front.dir.root().join("absent");
        let mut unmade = front.client();
        unmade.scratch = front.dir.root().join("absent");
        for client in [absent, unmade] {
            let line = format!("tod pause: {UNSENT}\n");
            assert_eq!(held(client), (Exit::Held, String::new(), line));
        }
        let scratch = front.scratch.root().canonicalize();
        let scratch = scratch.expect("the scratch resolves");
        let outside = !scratch.starts_with(root.canonicalize().expect("the root resolves"));
        assert!(outside, "the scratch lies outside the root");
        let mode = std::os::unix::fs::PermissionsExt::from_mode;
        std::fs::set_permissions(&scratch, mode(0o777)).expect("the scratch's mode");
        let line = format!("tod pause: {UNSENT}\n");
        assert_eq!(
            held(front.client()),
            (Exit::Held, String::new(), line),
            "a scratch that others can write, with no sticky bit"
        );
        std::fs::set_permissions(&scratch, mode(0o700)).expect("the scratch's mode");
        assert_eq!(front.starts(), 0, "the made front saw no call");
        let given = (named(&root), front.client());
        let command = word(&["pause", &root.display().to_string()]);
        let ran = front.ran(&command, given, |_| Some((254, Vec::new())));
        assert_eq!(
            ran,
            failed("pause", REFUSAL),
            "the control: the scratch at 0700"
        );
        assert_eq!(front.starts(), 1, "the control's client started");
        front.finish();
    }

    #[test]
    fn a_root_with_no_front_named_keeps_status_3_and_starts_no_client() {
        let (front, other) = (Front::new(), Case::new("forward-other"));
        let root = front.scratch.root().to_path_buf();
        let [served, address, region] = named(&root);
        let with = |at: usize, value: Option<&str>| {
            let mut values = [served.clone(), address.clone(), region.clone()];
            values[at] = value.map(OsString::from);
            values
        };
        let rows = [
            [None, None, None],
            with(0, other.root().to_str()),
            with(1, Some("http://front.invalid/stage")),
            with(1, Some("https://front .invalid")),
            with(1, Some("https://caller@front.invalid")),
            with(2, Some("")),
            with(2, Some("test 1")),
            with(2, Some("-x")),
            with(1, None),
            with(1, Some("https://front\u{7}.invalid")),
            with(2, Some("test\u{7f}1")),
            with(2, Some("t\u{e9}st-1")),
            with(2, None),
        ];
        let command = word(&["resume", &root.display().to_string()]);
        for (at, values) in rows.into_iter().enumerate() {
            let ran = front.ran(&command, (values, front.client()), |_| {
                panic!("row {at}: a client started")
            });
            let line = format!("tod resume: {UNNAMED}\n");
            assert_eq!(ran, (Exit::Held, String::new(), line), "row {at}");
        }
        assert_eq!(front.starts(), 0, "no client started");
        other.finish();
        front.finish();
    }

    #[test]
    fn a_word_is_forwarded_for_its_root_however_the_root_is_spelled() {
        let (front, case, other) = (
            Front::new(),
            Case::new("forward-spelled"),
            Case::new("forward-spelled-other"),
        );
        let root = case.root().to_path_buf();
        let name = root.file_name().expect("the case directory's name");
        let (link, elsewhere) = (
            front.dir.root().join("root"),
            front.dir.root().join("other"),
        );
        std::os::unix::fs::symlink(&root, &link).expect("a link to the root");
        std::os::unix::fs::symlink(other.root(), &elsewhere).expect("a link to another directory");
        let dotted = root.join("..").join(name);
        let document = br#"{"v":1,"exit":0,"out":["an out"],"err":["an err"]}"#;
        let ran = |served: &Path, given: &Path| {
            let command = word(&["status", &given.display().to_string()]);
            front.ran(&command, (named(served), front.client()), |_| {
                Some((0, document.to_vec()))
            })
        };
        let plain = ran(&root, &root);
        let answered = (Exit::Ran, "an out\n".to_owned(), "an err\n".to_owned());
        assert_eq!(plain, answered, "the plain row");
        let rows = [(&root, &link), (&root, &dotted), (&link, &root)];
        for (served, given) in rows {
            let row = format!("{} for {}", given.display(), served.display());
            assert_eq!(ran(served, given), plain, "{row}");
        }
        let command = word(&["status", &elsewhere.display().to_string()]);
        let unnamed = front.ran(&command, (named(&root), front.client()), |_| {
            panic!("a client started for another directory")
        });
        let line = format!("tod status: {UNNAMED}\n");
        assert_eq!(unnamed, (Exit::Held, String::new(), line));
        let absent = root.join("absent").join("name");
        for (served, given) in [(&absent, &root), (&root, &absent), (&absent, &absent)] {
            let command = word(&["status", &given.display().to_string()]);
            let ran = front.ran(&command, (named(served), front.client()), |_| {
                panic!("a client started for a path that does not resolve")
            });
            let row = format!("{} for {}", given.display(), served.display());
            let line = format!("tod status: {UNNAMED}\n");
            assert_eq!(ran, (Exit::Held, String::new(), line), "{row}");
        }
        assert_eq!(
            front.starts(),
            rows.len() + 1,
            "one start for each named row"
        );
        let inside = root.join("scratch");
        let mode = std::os::unix::fs::PermissionsExt::from_mode;
        std::fs::create_dir(&inside).expect("a scratch under the root");
        std::fs::set_permissions(&inside, mode(0o700)).expect("the scratch's mode");
        let under = || {
            let mut client = front.client();
            client.scratch.clone_from(&inside);
            client
        };
        for given in [&link, &dotted] {
            let command = word(&["status", &given.display().to_string()]);
            let ran = front.ran(&command, (named(&root), under()), |_| {
                panic!("a client started with its scratch under the root")
            });
            let line = format!("tod status: {UNSENT}\n");
            let row = format!("a scratch under {}", given.display());
            assert_eq!(ran, (Exit::Held, String::new(), line), "{row}");
        }
        assert_eq!(
            front.starts(),
            rows.len() + 1,
            "no start beside the scratch's rows"
        );
        let plainly = root.display().to_string();
        let words = [plainly.as_str(), ADDRESS, REGION];
        let command = support::rerun(CHILD, "named", &root, &words);
        let child = support::ran_with(command, "named", "");
        assert_eq!(child.status.code(), Some(0), "{child:?}");
        let out = String::from_utf8_lossy(&child.stdout);
        let lines: Vec<&str> = out
            .lines()
            .filter(|line| line.starts_with("@named "))
            .collect();
        let above = format!("@named ../{} true", name.display());
        assert_eq!(lines, ["@named . true", above.as_str()], "{child:?}");
        other.finish();
        case.finish();
        front.finish();
    }

    #[test]
    fn a_forwarded_word_touches_no_entry_of_its_root() {
        let (front, case) = (Front::new(), Case::new("forward-untouched"));
        settle(&case);
        let data = case.layout().data().to_path_buf();
        let parts = ["records", "blobs", "spool"].map(|part| data.join(part));
        for part in &parts {
            assert!(part.is_dir(), "a part of the root: {part:?}");
        }
        let mut dirs = vec![data.clone()];
        dirs.extend(parts);
        let mut queue = support::watch::Queue::new(dirs, support::watch::ALL_EVENTS);
        let document = br#"{"v":1,"exit":1,"out":["own out"],"err":["own err"],"more":0}"#;
        let root = data.display().to_string();
        let rows: [(Reply, Ran); 4] = [
            (
                Some((0, document.to_vec())),
                (Exit::Failed, "own out\n".into(), "own err\n".into()),
            ),
            (Some((254, Vec::new())), failed("cancel", REFUSAL)),
            (Some((255, Vec::new())), failed("cancel", UNREAD)),
            (Some((0, b"no JSON".to_vec())), failed("cancel", UNREAD)),
        ];
        for (reply, due) in rows {
            let given = (named(&data), front.client());
            let ran = front.ran(&word(&["cancel", &root, &task_id()]), given, |_| reply);
            assert_eq!(
                queue.drain(),
                Vec::new(),
                "no event under the root: {due:?}"
            );
            assert_eq!(ran, due);
        }
        let starts = front.starts();
        for scratch in [&data, &data.join("records")] {
            let mut client = front.client();
            client.scratch = scratch.clone();
            let ran = front.ran(&word(&["status", &root]), (named(&data), client), |_| {
                Some((0, document.to_vec()))
            });
            assert_eq!(queue.drain(), Vec::new(), "scratch under the held root");
            assert_eq!(
                ran,
                (Exit::Held, String::new(), format!("tod status: {UNSENT}\n"))
            );
        }
        assert_eq!(front.starts(), starts, "no client for overlapping scratch");
        drop(tod::stores::open(&data).expect("the stores open on the root"));
        assert_ne!(
            queue.drain(),
            Vec::new(),
            "the control: an open of the stores is an event of the watch"
        );
        case.finish();
        front.finish();
    }

    #[test]
    fn a_client_that_leaves_an_entry_in_its_home_still_prints_the_answer() {
        let front = Front::new();
        let root = front.scratch.root().to_path_buf();
        let (keeps, kept) = (
            front.dir.root().join("keeps"),
            front.dir.root().join("kept"),
        );
        let script = format!(
            "#!/bin/sh\n/bin/mkdir \"$HOME/own\"\nexec \"{}\" \"$@\"\n",
            front.client().program.display()
        );
        std::fs::write(&keeps, script).expect("the wrapper");
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        std::fs::set_permissions(&keeps, mode).expect("the wrapper's mode");
        std::fs::create_dir(&kept).expect("the client's scratch");
        let mut client = front.client();
        (client.program, client.scratch) = (keeps, kept.clone());
        let document = br#"{"v":1,"exit":0,"out":["kept out"],"err":["kept err"]}"#;
        let command = word(&["status", &root.display().to_string()]);
        let ran = front.ran(&command, (named(&root), client), |_| {
            Some((0, document.to_vec()))
        });
        assert_eq!(ran, (Exit::Ran, "kept out\n".into(), "kept err\n".into()));
        let left: Vec<_> = std::fs::read_dir(&kept).expect("the scratch").collect();
        assert_eq!(
            left.len(),
            1,
            "the call's home stays behind the client's entry"
        );
        let home = left[0].as_ref().expect("the call's home").path();
        let entries: Vec<_> = std::fs::read_dir(&home).expect("the home").collect();
        assert_eq!(
            entries.len(),
            1,
            "the client's entry alone: the model removed"
        );
        assert!(home.join("own").is_dir(), "the client's entry stays");
        std::fs::remove_dir_all(&kept).expect("the leftover removed");
        front.finish();
    }

    struct Refused {
        flush: bool,
    }

    impl Write for Refused {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.flush {
                Ok(bytes.len())
            } else {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            if self.flush {
                Err(std::io::ErrorKind::BrokenPipe.into())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn a_failed_write_of_standard_output_is_one_line_at_status_1() {
        let front = Front::new();
        let root = front.dir.root().to_path_buf();
        let document = br#"{"v":1,"exit":0,"out":["a line"],"err":["kept back"]}"#;
        let command = word(&["status", &root.display().to_string()]);
        for flush in [false, true] {
            let given = (named(&root), front.client());
            let ran = front.call(&command, given, &mut Refused { flush }, |_| {
                Some((0, document.to_vec()))
            });
            let line = "tod status: standard output failed\n".to_owned();
            assert_eq!(ran, (Exit::Failed, line), "the flush fails: {flush}");
        }
        front.finish();
    }

    #[test]
    fn the_systems_client_is_the_constant_path_under_var_tmp_with_40_seconds() {
        let client = Client::system();
        assert_eq!(client.program, Path::new(tod::serve::CLIENT_PROGRAM));
        assert_eq!(client.scratch, Path::new("/var/tmp"));
        assert_eq!(client.deadline, Duration::from_secs(40));
    }

    mod carry {
        use super::*;
        use std::fs::{self, File};
        use std::os::unix::ffi::OsStringExt;
        use std::os::unix::fs::{PermissionsExt, symlink};
        use tod::carry::carry;
        use tod_core::records::Position;

        const ANSWERED: &str = "the front or the service answered with a refusal or an error";
        const NO_ANSWER: &str = "no answer was read";
        const NOTHING: &str = "the client sent nothing";
        const BOUND: usize = 1_048_576;
        const HEAD: &str = "tod-carry 1 https://front.invalid/stage test-1\n";

        type Told = Option<(&'static str, Vec<u8>, Vec<u8>)>;

        fn answered(output: &[u8]) -> Told {
            Some(("0", output.to_vec(), Vec::new()))
        }

        fn taken(_: &[u8]) -> Told {
            answered(br#"{"status":202,"answer":{"v":1}}"#)
        }

        fn coded(code: &str) -> Told {
            let model: serde_json::Value =
                serde_json::from_str(tod_reference_reader::INTAKE_MODEL).expect("the model");
            let operations = model["operations"].as_object().expect("the operations");
            let name = operations.keys().next().expect("the one operation");
            let line = format!(
                "\naws: [ERROR]: An error occurred ({code}) when calling the {name} operation (reached max retries: 0):\n"
            );
            Some(("254", Vec::new(), line.into_bytes()))
        }

        fn line(outcome: &str, bytes: &[u8], path: &str) -> String {
            let digest = support::hex(ContentHash::of(bytes).as_bytes());
            format!("{outcome} {digest} {path}\n")
        }

        fn ran(counts: [usize; 6], last: Option<&str>) -> Ran {
            let [files, retired, posted, accepted, refused, left] = counts;
            let out = format!(
                "carry files={files} retired={retired} posted={posted} accepted={accepted} refused={refused} left={left}\n"
            );
            match last {
                None => (Exit::Ran, out, String::new()),
                Some(text) => (Exit::Failed, out, format!("tod carry: {text}\n")),
            }
        }

        fn unrun(text: &str) -> Ran {
            (Exit::Failed, String::new(), format!("tod carry: {text}\n"))
        }

        const LIMITED: &str = "TOD_CARRY_LIMITED";

        fn rerun(case: &str, ahead: &str, value: &Path) -> String {
            let (_, module) = module_path!().split_once("::").expect("the module's path");
            let mut command = std::process::Command::new("/bin/sh");
            command.args(["-c", &format!("{ahead} exec \"$0\" \"$@\"")]);
            command.arg(std::env::current_exe().expect("the test binary"));
            command
                .args(["--exact", &format!("{module}::{case}"), "--nocapture"])
                .env(LIMITED, value);
            let ran = support::ran(command, case);
            let streams = [ran.stdout, ran.stderr].concat();
            let streams = String::from_utf8_lossy(&streams).into_owned();
            assert!(streams.contains("test result: ok. 1 passed"), "{streams}");
            streams
        }

        fn limited(case: &str, value: &Path) {
            rerun(case, "trap '' XFSZ && umask 022 && ulimit -f 8 &&", value);
        }

        fn filtered<T: Send>(run: impl FnOnce() -> T + Send) -> T {
            std::thread::scope(|scope| scope.spawn(run).join().expect("the filtered thread"))
        }

        fn refuse_syncs_of(descriptor: i32) {
            use libc::{BPF_ABS, BPF_JEQ, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W};
            let step = |code: u32, jf: u8, k: u32| libc::sock_filter {
                code: u16::try_from(code).expect("a code of sixteen bits"),
                jt: 0,
                jf,
                k,
            };
            let word = |value: libc::c_long| u32::try_from(value).expect("a word of 32 bits");
            let first = if cfg!(target_endian = "big") { 20 } else { 16 };
            let refusal = libc::SECCOMP_RET_ERRNO | word(libc::EIO.into());
            let filter = [
                step(BPF_LD | BPF_W | BPF_ABS, 0, 0),
                step(BPF_JMP | BPF_JEQ | BPF_K, 3, word(libc::SYS_fsync)),
                step(BPF_LD | BPF_W | BPF_ABS, 0, first),
                step(BPF_JMP | BPF_JEQ | BPF_K, 1, word(descriptor.into())),
                step(BPF_RET | BPF_K, 0, refusal),
                step(BPF_RET | BPF_K, 0, libc::SECCOMP_RET_ALLOW),
            ];
            let program = libc::sock_fprog {
                len: 6,
                filter: filter.as_ptr().cast_mut(),
            };
            let installed = unsafe {
                libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                    && libc::prctl(
                        libc::PR_SET_SECCOMP,
                        libc::SECCOMP_MODE_FILTER,
                        &raw const program,
                    ) == 0
            };
            assert!(installed, "the host installs a filter");
        }

        struct Sender {
            front: Front,
            place: Case,
            events: PathBuf,
        }

        impl Sender {
            fn new() -> Self {
                let (front, place) = (Front::new(), Case::new("carry"));
                let root = front.dir.root().display();
                let model = tod_reference_reader::MODEL_PATH;
                let script = format!(
                    "#!/bin/sh\necho $$ >> \"{root}/starts\"\nprintf '%s\\n' \"$@\" > \"{root}/words\"\nfor word; do case $word in fileb://*) /bin/cat \"${{word#fileb://}}\" > \"{root}/sent\";; esac; done\n/bin/cat \"$HOME/{model}\" > \"{root}/model\"\nexec 3< \"{root}/answer\"\nread -r status <&3\nexec 3<&-\n/bin/cat \"{root}/error\" >&2\n/bin/cat \"{root}/output\"\n[ \"$status\" = kill ] && kill -9 $$\nexit \"$status\"\n"
                );
                let program = front.dir.root().join("carrier");
                fs::write(&program, script).expect("the made client");
                fs::set_permissions(&program, PermissionsExt::from_mode(0o700)).expect("its mode");
                let events = place.root().join("events");
                fs::create_dir(&events).expect("the directory of the event files");
                Self {
                    front,
                    place,
                    events,
                }
            }

            fn file(&self, path: &str, bytes: &[u8]) {
                let path = self.events.join(path);
                fs::create_dir_all(path.parent().expect("a parent")).expect("the directories");
                fs::write(path, bytes).expect("an event file");
            }

            fn record(&self) -> PathBuf {
                self.place.root().join("events.carried")
            }

            fn recorded(&self) -> String {
                fs::read_to_string(self.record()).unwrap_or_default()
            }

            fn place_record(&self, bytes: &[u8], mode: u32) {
                fs::write(self.record(), bytes).expect("a record");
                let mode = PermissionsExt::from_mode(mode);
                fs::set_permissions(self.record(), mode).expect("the record's mode");
            }

            fn mode(&self) -> u32 {
                fs::metadata(self.record()).expect("the record").mode() & 0o7777
            }

            fn client(&self, reply: impl Fn(&[u8]) -> Told + Send + Sync + 'static) -> Client {
                let root = self.front.dir.root().to_path_buf();
                let scratch = self.front.scratch.root().to_path_buf();
                let marker = format!("{}\n", self.front.marker);
                Client {
                    program: root.join("carrier"),
                    scratch: scratch.clone(),
                    deadline: LIMIT,
                    wait: Box::new(move |ended, deadline| {
                        assert_eq!(deadline, LIMIT);
                        let pipe = File::options().write(true).open(root.join("answer"));
                        let mut pipe = pipe.expect("the made client reads its pipe");
                        let words = fs::read_to_string(root.join("words")).expect("its words");
                        let front = format!("\n--region\n{REGION}\n--endpoint-url\n{ADDRESS}\n");
                        assert!(words.ends_with(&front), "the pass's front: {words}");
                        let sent = fs::read(root.join("sent"))
                            .expect("the bytes that the client was handed");
                        let Some((status, output, error)) = reply(&sent) else {
                            return false;
                        };
                        let error = [&error, marker.as_bytes()].concat();
                        fs::write(root.join("error"), error).expect("the client's error text");
                        fs::write(root.join("output"), output).expect("the client's output");
                        writeln!(pipe, "{status}").expect("the client's end");
                        drop(pipe);
                        let ended = ended.within(Duration::MAX);
                        let mut files = Vec::new();
                        support::files_under(&scratch, &mut files);
                        assert_eq!(files.len(), 2, "the model and the copy: {files:?}");
                        for file in files {
                            let held = fs::read(&file).expect("a file of the home");
                            let held = String::from_utf8_lossy(&held);
                            assert!(!held.contains(marker.trim_end()), "{}", file.display());
                        }
                        ended
                    }),
                }
            }

            fn ran(&self, client: Client) -> Ran {
                self.ran_at(ADDRESS, client)
            }

            fn ran_at(&self, address: &str, client: Client) -> Ran {
                self.ran_to(address, None, client)
            }

            fn ran_to(&self, address: &str, word: Option<&str>, client: Client) -> Ran {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let names = [Some(address.into()), Some(REGION.into())];
                let exit = carry(&self.events, word, names, client, &mut out, &mut err);
                let [out, err] = [out, err].map(|text| String::from_utf8(text).expect("UTF-8"));
                let scratch = fs::read_dir(self.front.scratch.root()).expect("the scratch");
                assert_eq!(
                    scratch.count(),
                    0,
                    "behind the pass the scratch holds no entry"
                );
                let seen = [out.as_str(), &err, &self.recorded()].concat();
                assert!(
                    !seen.contains(&self.front.marker),
                    "the client's text: {seen}"
                );
                (exit, out, err)
            }

            fn pass(&self, starts: usize, reply: fn(&[u8]) -> Told) -> Ran {
                self.pass_to(None, starts, reply)
            }

            fn pass_to(&self, word: Option<&str>, starts: usize, reply: fn(&[u8]) -> Told) -> Ran {
                let before = self.front.starts();
                let ran = self.ran_to(ADDRESS, word, self.client(reply));
                assert_eq!(
                    self.front.starts() - before,
                    starts,
                    "the client's starts: {ran:?}"
                );
                ran
            }

            fn finish(self) {
                self.place.finish();
                self.front.finish();
            }
        }

        #[test]
        fn each_event_file_is_posted_once_with_its_bytes_and_a_second_pass_posts_nothing() {
            let (mut sender, case) = (Sender::new(), Case::new("carry-door"));
            let served = Served::new(&case, &StoreClock::at(START), quiet());
            let mut whole = event("mail", "whole", "");
            let padding = "x".repeat(BOUND - whole.len());
            whole = event("mail", "whole", &padding);
            assert_eq!(whole.len(), BOUND);
            let crlf = b"{\"v\":1,\r\n\"feed\":\"mail\",\r\n\"id\":\"crlf\"}\r\n".to_vec();
            let feed = [&event("mail", "feed", "x")[..], b"\n"].concat();
            let files = [
                ("a.json", event("mail", "plain", "x")),
                ("b-crlf.json", crlf),
                ("b/in ner/fe ed.json", feed),
                ("b0.json", whole),
            ];
            for (path, bytes) in files.iter().rev() {
                sender.file(path, bytes);
            }
            sender.file("b/note.txt", b"no event file");
            let lines = files
                .each_ref()
                .map(|(path, bytes)| line("202", bytes, path));
            let record = HEAD.to_owned() + &lines.concat();
            let (address, client) = (served.address, Arc::clone(&served.client));
            let (written, due) = (sender.record(), files.clone().map(|(_, bytes)| bytes));
            let door = move |sent: &[u8]| {
                let at = due.iter().position(|bytes| bytes == sent);
                let ahead = lines[..at.expect("the bytes of one file")].concat();
                let written = fs::read_to_string(&written).expect("the record");
                assert_eq!(
                    written,
                    HEAD.to_owned() + &ahead,
                    "each line ahead of a call"
                );
                let answer = support::exchange(address, &client, &post("/v1/intake", sent));
                assert_eq!(answer, ACCEPTED);
                taken(sent)
            };
            let first = sender.ran(sender.client(door));
            assert_eq!(first, ran([4, 0, 4, 4, 0, 0], None));
            assert_eq!(sender.front.starts(), files.len(), "one start a file");
            let source = support::source();
            let spool = spool(&served.layout);
            let read = spool
                .read(&source, Position::START, files.len() + 1)
                .expect("a read");
            let payloads: Vec<&[u8]> = read.arrivals().iter().map(Arrival::payload).collect();
            let bytes: Vec<&[u8]> = files.iter().map(|(_, bytes)| bytes.as_slice()).collect();
            assert!(
                payloads == bytes,
                "one arrival a file, each with the file's bytes"
            );
            assert_eq!(sender.recorded(), record);
            assert_eq!(sender.pass(0, taken), ran([4, 4, 0, 0, 0, 0], None));
            assert_eq!(sender.recorded(), record);
            let (events, alias) = (sender.events.clone(), sender.place.root().join("alias"));
            symlink(&events, &alias).expect("a link to the directory");
            for other in [events.join(""), events.join("../events"), alias.clone()] {
                sender.events = other;
                let again = sender.pass(0, taken);
                let named = sender.events.display();
                assert_eq!(again, ran([4, 4, 0, 0, 0, 0], None), "{named}");
                assert_eq!(sender.recorded(), record, "{named}");
            }
            for other in [events.join(".carried"), alias.with_extension("carried")] {
                assert!(!other.exists(), "a second record: {}", other.display());
            }
            drop((read, spool));
            served.close();
            case.finish();
            sender.finish();
        }

        #[test]
        fn an_event_file_is_opened_once_a_pass_for_its_digest_and_its_copy() {
            use support::watch::{Event, OPEN, Queue, USES};
            let sender = Sender::new();
            sender.file("a.json", b"a");
            let mut queue = Queue::new(vec![sender.events.clone()], USES);
            let mut opens = || {
                let opened = |(_, mask, name): &Event| mask & OPEN != 0 && name == "a.json";
                queue.drain().iter().filter(|event| opened(event)).count()
            };
            assert_eq!(sender.pass(1, taken), ran([1, 0, 1, 1, 0, 0], None));
            assert_eq!(
                opens(),
                1,
                "no second open follows a read or a close of the file; two opens with no event between them count as one"
            );
            let path = sender.events.join("a.json");
            for _ in 0..2 {
                drop(File::open(&path).expect("the file"));
            }
            assert_eq!(
                opens(),
                2,
                "the control: the queue counts each open by the case"
            );
            let mut first = File::open(&path).expect("the file");
            first.read_exact(&mut [0]).expect("its byte");
            drop((File::open(&path).expect("the file"), first));
            assert_eq!(
                opens(),
                2,
                "the control: a second open behind a read, with the first one held"
            );
            sender.finish();
        }

        #[test]
        fn a_refusal_leaves_its_file_and_the_next_pass_posts_it_again() {
            const BYTES: &[u8] = b"no event\xff";
            let (sender, case) = (Sender::new(), Case::new("carry-refused"));
            let served = Served::new(&case, &StoreClock::at(START), quiet());
            sender.file("a.json", BYTES);
            sender.file("b.json", b"b");
            let record = HEAD.to_owned() + &line("202", b"b", "b.json");
            for due in [[2, 0, 2, 1, 0, 1], [2, 1, 1, 0, 0, 1]] {
                let (address, client) = (served.address, Arc::clone(&served.client));
                let client = sender.client(move |sent| {
                    if sent != BYTES {
                        return taken(sent);
                    }
                    let sent = post("/v1/intake", sent);
                    assert_eq!(support::exchange(address, &client, &sent), REFUSED);
                    coded("400")
                });
                assert_eq!(sender.ran(client), ran(due, Some(ANSWERED)));
                assert_eq!(sender.recorded(), record, "no line for the file");
            }
            assert_eq!(sender.front.starts(), 3, "two calls for the file");
            let due = ran([2, 1, 1, 1, 0, 0], None);
            assert_eq!(sender.pass(1, taken), due, "the control: a 202 retires it");
            sender.finish();
            served.close();
            case.finish();
        }

        #[test]
        fn every_other_outcome_leaves_its_file_and_an_end_with_no_answer_ends_the_pass() {
            fn ending(status: &'static str) -> Told {
                let accepted = br#"{"status":202,"answer":{"v":1}}"#;
                Some((status, accepted.to_vec(), coded("400")?.2))
            }
            type Row = (&'static str, fn() -> Told);
            let answers: [Row; 12] = [
                ("403", || coded("403")),
                ("429", || coded("429")),
                ("503", || coded("503")),
                ("200", || answered(br#"{"status":200,"answer":{"v":1}}"#)),
                ("v 2", || answered(br#"{"status":202,"answer":{"v":2}}"#)),
                ("no v", || answered(br#"{"status":202,"answer":{}}"#)),
                ("positional answer", || {
                    answered(br#"{"status":202,"answer":[1]}"#)
                }),
                ("v outside the answer", || {
                    answered(br#"{"status":202,"v":1}"#)
                }),
                ("a 400's text at status 0", || {
                    Some(("0", Vec::new(), coded("400")?.2))
                }),
                ("a 202's output at status 254", || {
                    Some(("254", taken(b"")?.1, coded("403")?.2))
                }),
                ("no object", || answered(b"[202,1]")),
                ("no JSON", || answered(b"no answer")),
            ];
            let unanswered: [Row; 6] = [
                ("255", || ending("255")),
                ("253", || ending("253")),
                ("7", || ending("7")),
                ("a signal", || ending("kill")),
                ("the deadline", || None),
                ("an output over the bound", || {
                    answered(&vec![b' '; OPERATOR_BOUND + 1])
                }),
            ];
            let sender = Sender::new();
            let mut head = HEAD.to_owned();
            let mut files = 0;
            let rows = answers.map(|row| (row, true)).into_iter();
            for ((name, reply), answer) in rows.chain(unanswered.map(|row| (row, false))) {
                let bytes = [
                    format!("{name} first").into_bytes(),
                    format!("{name} later").into_bytes(),
                ];
                let paths = [format!("{files:03}.json"), format!("{:03}.json", files + 1)];
                for (path, bytes) in paths.iter().zip(&bytes) {
                    sender.file(path, bytes);
                }
                let lines = [0, 1].map(|at| line("202", &bytes[at], &paths[at]));
                let first = bytes[0].clone();
                let starts = sender.front.starts();
                let found = sender.ran(sender.client(move |sent| match sent == first {
                    true => reply(),
                    false => taken(sent),
                }));
                if answer {
                    let due = ran([files + 2, files, 2, 1, 0, 1], Some(ANSWERED));
                    assert_eq!(found, due, "{name}");
                    head += &lines[1];
                } else {
                    let due = ran([files + 2, files, 1, 0, 0, 2], Some(NO_ANSWER));
                    assert_eq!(found, due, "{name}");
                }
                assert_eq!(
                    sender.front.starts() - starts,
                    1 + usize::from(answer),
                    "{name}"
                );
                assert_eq!(sender.recorded(), head, "{name}: no line for the file left");
                let again = 2 - usize::from(answer);
                let due = ran([files + 2, files + 2 - again, again, again, 0, 0], None);
                assert_eq!(sender.pass(again, taken), due, "{name}: the next pass");
                head += &lines[0];
                head += if answer { "" } else { &lines[1] };
                assert_eq!(sender.recorded(), head, "{name}: the next pass");
                files += 2;
            }
            sender.file("000.json", b"changed");
            sender.file("later\u{7f}.json", b"a name that is left");
            let refused = sender.pass(1, |_| coded("403"));
            let due = ran([files + 1, files - 1, 1, 0, 0, 2], Some(NOTHING));
            assert_eq!(refused, due, "the last file left names the line");
            let ended = sender.pass(1, |_| ("255", Vec::new(), Vec::new()).into());
            let due = ran([files + 1, files - 1, 1, 0, 0, 2], Some(NO_ANSWER));
            assert_eq!(
                ended, due,
                "the files behind the end are still read as retired"
            );
            sender.file("001.json", b"changed too");
            let both = sender.pass(2, |sent| match sent == b"changed" {
                true => coded("403"),
                false => Some(("255", Vec::new(), Vec::new())),
            });
            let due = ran([files + 1, files - 2, 2, 0, 0, 3], Some(NO_ANSWER));
            assert_eq!(both, due, "the pass's end names the line behind a refusal");
            assert_eq!(sender.recorded(), head);
            sender.finish();
        }

        #[test]
        fn behind_the_end_of_a_pass_a_file_with_no_line_is_not_opened() {
            use support::watch::{OPEN, Queue};
            let sender = Sender::new();
            sender.file("c.json", b"c");
            sender.file("d.json", b"d");
            sender.file("e.json", b"e");
            assert_eq!(sender.pass(3, taken), ran([3, 0, 3, 3, 0, 0], None));
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            sender.file("d.json", b"changed");
            let mut queue = Queue::new(vec![sender.events.clone()], OPEN);
            let gone = sender.events.join("e.json");
            let ended = sender.ran(sender.client(move |_| {
                fs::remove_file(&gone).expect("a retired file goes");
                Some(("255", Vec::new(), Vec::new()))
            }));
            assert_eq!(ended, ran([5, 1, 1, 0, 0, 4], Some(NO_ANSWER)));
            assert_eq!(sender.front.starts(), 4, "one call in this pass");
            let names = queue.drain().into_iter().map(|(_, _, name)| name);
            let names: Vec<String> = names.filter(|name| !name.is_empty()).collect();
            assert_eq!(names, ["a.json", "c.json", "d.json"]);
            sender.finish();
        }

        #[test]
        fn the_clients_text_stands_in_no_stream_of_the_process() {
            for case in [
                "a_refusal_leaves_its_file_and_the_next_pass_posts_it_again",
                "every_other_outcome_leaves_its_file_and_an_end_with_no_answer_ends_the_pass",
            ] {
                let streams = rerun(case, "", Path::new("1"));
                assert!(!streams.contains("caller-text-"), "{streams}");
            }
        }

        #[test]
        fn a_call_that_sends_nothing_leaves_its_file_and_ends_the_pass() {
            let sender = Sender::new();
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            sender.file("c.json", &vec![b'x'; BOUND + 1]);
            let mode = |bits| {
                let scratch = sender.front.scratch.root();
                fs::set_permissions(scratch, PermissionsExt::from_mode(bits)).expect("a mode");
            };
            let mut absent = sender.client(taken);
            absent.program = sender.front.dir.root().join("absent");
            let nothing = ran([3, 0, 0, 0, 0, 3], Some(NOTHING));
            assert_eq!(sender.ran(absent), nothing, "a client that does not start");
            assert_eq!(sender.recorded(), HEAD, "no line behind the end");
            mode(0o777);
            assert_eq!(sender.pass(0, taken), nothing, "a scratch that is refused");
            mode(0o700);
            assert_eq!(sender.recorded(), HEAD);
            assert_eq!(sender.pass(2, taken), ran([3, 0, 2, 2, 1, 0], None));
            sender.finish();
        }

        #[test]
        fn a_home_that_takes_no_copy_ends_the_pass() {
            let Some(large) = std::env::var_os(LIMITED) else {
                let place = Case::new("carry-large");
                let large = place.root().join("large");
                fs::write(&large, [b'x'; 20_000]).expect("a file above the limit");
                limited("a_home_that_takes_no_copy_ends_the_pass", &large);
                place.finish();
                return;
            };
            let sender = Sender::new();
            fs::hard_link(large, sender.events.join("a.json")).expect("an event file");
            sender.file("b.json", b"b");
            assert_eq!(
                sender.pass(0, taken),
                ran([2, 0, 0, 0, 0, 2], Some(NOTHING))
            );
            assert_eq!(sender.recorded(), HEAD);
            assert_eq!(sender.mode(), 0o600, "a record made under the mask 022");
            fs::remove_file(sender.events.join("a.json")).expect("the large file goes");
            let due = ran([1, 0, 1, 1, 0, 0], None);
            assert_eq!(sender.pass(1, taken), due, "the control: a copy that fits");
            sender.finish();
        }

        #[test]
        fn a_pipe_in_a_listed_files_place_is_left_with_no_wait() {
            if std::env::var_os(LIMITED).is_none() {
                limited(
                    "a_pipe_in_a_listed_files_place_is_left_with_no_wait",
                    Path::new("1"),
                );
                return;
            }
            let sender = Sender::new();
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            let piped = sender.events.join("b.json");
            let client = sender.client(move |sent| {
                fs::remove_file(&piped).expect("the listed file goes");
                let made = std::process::Command::new("mkfifo").arg(&piped).status();
                assert!(made.expect("mkfifo").success(), "a pipe with no writer");
                taken(sent)
            });
            assert_eq!(sender.ran(client), ran([2, 0, 1, 1, 0, 1], Some(NOTHING)));
            assert_eq!(sender.front.starts(), 1);
            let record = HEAD.to_owned() + &line("202", b"a", "a.json");
            assert_eq!(sender.recorded(), record);
            let due = ran([1, 1, 0, 0, 0, 0], None);
            assert_eq!(sender.pass(0, taken), due, "the listing passes a pipe over");
            assert_eq!(sender.recorded(), record);
            sender.finish();
        }

        #[test]
        fn a_record_that_takes_no_line_ends_the_pass() {
            if std::env::var_os(LIMITED).is_none() {
                limited("a_record_that_takes_no_line_ends_the_pass", Path::new("1"));
                return;
            }
            let sender = Sender::new();
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            let mut record = File::create(sender.record()).expect("a record");
            record.write_all(HEAD.as_bytes()).expect("its first line");
            let filler = line("202", b"x", "x.json");
            let mut writes = (0..1_000).map(|_| record.write_all(filler.as_bytes()));
            assert!(writes.any(|written| written.is_err()), "the limit stands");
            let written = fs::metadata(sender.record()).expect("the record").len();
            let lines = (written - HEAD.len() as u64) / filler.len() as u64;
            let whole = HEAD.len() as u64 + lines * filler.len() as u64;
            assert!(whole < written, "the limit admits a part of a line");
            record.set_len(whole).expect("the whole lines alone");
            sender.place_record(&fs::read(sender.record()).expect("the record"), 0o600);
            let before = sender.recorded();
            let due = ran([2, 0, 1, 0, 0, 2], Some("the record did not take a line"));
            assert_eq!(sender.pass(1, taken), due);
            assert_eq!(sender.recorded(), before, "the cut write is taken back");
            sender.finish();
        }

        #[test]
        fn a_cleanup_failure_keeps_the_acceptance_and_stops_further_calls() {
            let sender = Sender::new();
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            let scratch = sender.front.scratch.root().to_owned();
            let home = move || {
                fs::read_dir(&scratch)
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path()
            };
            let client = sender.client(move |sent| {
                assert_eq!(sent, b"a", "no call after the failed cleanup");
                fs::set_permissions(home(), PermissionsExt::from_mode(0o500)).unwrap();
                taken(sent)
            });
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let exit = carry(
                &sender.events,
                None,
                [Some(ADDRESS.into()), Some(REGION.into())],
                client,
                &mut out,
                &mut err,
            );
            for dir in fs::read_dir(sender.front.scratch.root()).unwrap() {
                let dir = dir.unwrap().path();
                fs::set_permissions(&dir, PermissionsExt::from_mode(0o700)).unwrap();
                assert!(dir.join("event").is_file());
                fs::remove_dir_all(dir).unwrap();
            }
            assert_eq!(
                (
                    exit,
                    String::from_utf8(out).unwrap(),
                    String::from_utf8(err).unwrap()
                ),
                ran(
                    [2, 0, 1, 1, 0, 1],
                    Some("the client's home was not removed")
                )
            );
            assert_eq!(
                sender.recorded(),
                HEAD.to_owned() + &line("202", b"a", "a.json")
            );
            assert_eq!(sender.pass(1, taken), ran([2, 1, 1, 1, 0, 0], None));
            sender.finish();
        }

        #[test]
        fn a_failed_sync_of_the_record_or_of_its_directory_ends_the_pass() {
            use std::os::fd::AsRawFd;
            let sender = Sender::new();
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            let record = sender.record();
            let client = sender.client(move |sent| {
                let table = fs::read_dir("/proc/self/fd").expect("the descriptors");
                let mut table = table.map(|entry| entry.expect("a descriptor").path());
                let held = table.find(|path| fs::read_link(path).is_ok_and(|aim| aim == record));
                let held = held.expect("the record's descriptor");
                let number = held.file_name().and_then(|name| name.to_str());
                refuse_syncs_of(number.expect("a number").parse().expect("a number"));
                taken(sent)
            });
            let failed = filtered(|| sender.ran(client));
            let due = ran([2, 0, 1, 0, 0, 2], Some("the record did not take a line"));
            assert_eq!(failed, due);
            assert_eq!(sender.front.starts(), 1, "no call behind the failed sync");
            assert_eq!(sender.recorded(), HEAD, "the written line is cut off");
            let due = ran([2, 0, 2, 2, 0, 0], None);
            assert_eq!(sender.pass(2, taken), due, "the next pass posts both");
            let whole = sender.recorded();
            for (ahead, name) in ["the record", "its directory"].into_iter().enumerate() {
                let ahead = i32::try_from(ahead).expect("a small number");
                let behind = |past: i32| {
                    filtered(|| {
                        let next = File::open("/dev/null").expect("a descriptor").as_raw_fd();
                        refuse_syncs_of(next + past);
                        sender.pass(0, taken)
                    })
                };
                assert_eq!(behind(ahead), unrun("the record did not read"), "{name}");
                assert_eq!(sender.recorded(), whole, "{name}");
                let due = ran([2, 2, 0, 0, 0, 0], None);
                assert_eq!(behind(2), due, "the control: a filter on no open file");
            }
            sender.finish();
        }

        #[test]
        fn a_long_line_is_read_by_pieces_and_a_large_file_to_one_byte_past_the_bound() {
            fn count() -> usize {
                let text = fs::read_to_string("/proc/thread-self/io").expect("the thread's counts");
                let count = text.lines().find_map(|line| line.strip_prefix("rchar: "));
                count.and_then(|count| count.parse().ok()).expect("a count")
            }
            let sender = Sender::new();
            let large = File::create(sender.events.join("big.json")).expect("an event file");
            large.set_len(64 << 20).expect("a sparse file");
            let read = || {
                let (mut out, mut err) = (Vec::new(), Vec::new());
                let names = [Some(ADDRESS.into()), Some(REGION.into())];
                let (client, before) = (sender.client(taken), count());
                let exit = carry(&sender.events, None, names, client, &mut out, &mut err);
                let read = count() - before;
                let [out, err] = [out, err].map(|text| String::from_utf8(text).expect("UTF-8"));
                ((exit, out, err), read)
            };
            let spare = 1_024;
            let long = [HEAD.as_bytes(), &vec![b'x'; 1 << 20]].concat();
            sender.place_record(&long, 0o600);
            let (found, bytes) = read();
            assert_eq!(found, unrun("the record did not read"));
            let due = 3 * 4_096;
            assert!((due..due + spare).contains(&bytes), "the record: {bytes}");
            fs::remove_file(sender.record()).expect("the record moved away");
            let (found, bytes) = read();
            assert_eq!(found, ran([1, 0, 0, 0, 1, 0], None));
            let due = BOUND + 1;
            assert!((due..due + spare).contains(&bytes), "the event: {bytes}");
            sender.finish();
        }

        #[test]
        fn a_link_is_passed_over_and_a_name_or_a_file_that_does_not_read_is_left() {
            let sender = Sender::new();
            let elsewhere = sender.place.root().join("elsewhere");
            fs::create_dir(&elsewhere).expect("a directory outside");
            fs::write(elsewhere.join("x.json"), b"x").expect("a file outside");
            symlink(elsewhere.join("x.json"), sender.events.join("link.json"))
                .expect("a link to a file");
            symlink(&elsewhere, sender.events.join("linked")).expect("a link to a directory");
            let ruling = line("202", b"b", "b.json");
            let forged = format!("a.json\n{}", ruling.trim_end());
            for name in [
                forged.as_bytes(),
                b"c\x7f.json",
                b"d\xc2\x85.json",
                b"e\xff.json",
            ] {
                let path = sender.events.join(OsString::from_vec(name.to_vec()));
                fs::write(path, b"named").expect("a file");
            }
            for path in [
                "b.json",
                "gone.json",
                "relinked.json",
                "sub/x.json",
                "z.json",
            ] {
                sender.file(path, path.as_bytes());
            }
            let events = sender.events.clone();
            let client = sender.client(move |sent| {
                if sent == b"z.json" {
                    return coded("403");
                }
                for path in ["gone.json", "relinked.json", "sub/x.json"] {
                    fs::remove_file(events.join(path)).expect("a listed file goes");
                }
                fs::remove_dir(events.join("sub")).expect("its directory goes");
                symlink(elsewhere.join("x.json"), events.join("relinked.json"))
                    .expect("a link in the file's place");
                symlink(&elsewhere, events.join("sub")).expect("a link in the directory's place");
                taken(sent)
            });
            let due = ran([9, 0, 2, 1, 0, 8], Some(ANSWERED));
            assert_eq!(sender.ran(client), due, "the last file left names the line");
            let head = HEAD.to_owned() + &line("202", b"b.json", "b.json");
            assert_eq!(sender.recorded(), head);
            fs::remove_file(sender.events.join("z.json")).expect("the refused file goes");
            let due = ran([5, 1, 0, 0, 0, 4], Some(NOTHING));
            assert_eq!(sender.pass(0, taken), due, "the names stay left");
            sender.finish();
        }

        #[test]
        fn a_file_above_the_bound_takes_one_line_and_starts_no_client() {
            let sender = Sender::new();
            let path = "big.json";
            sender.file(path, &vec![b'x'; BOUND + 1]);
            let scratch = sender.front.scratch.root().to_path_buf();
            let mut queue = support::watch::Queue::new(vec![scratch], support::watch::ALL_EVENTS);
            assert_eq!(sender.pass(0, taken), ran([1, 0, 0, 0, 1, 0], None));
            let record = format!("{HEAD}over 1048577 {path}\n");
            assert_eq!(sender.recorded(), record);
            sender.file(path, &vec![b'x'; BOUND + 2]);
            assert_eq!(sender.pass(0, taken), ran([1, 1, 0, 0, 0, 0], None));
            assert_eq!(sender.recorded(), record);
            let homes = |events: Vec<support::watch::Event>| {
                let named = events.iter().filter(|(_, _, name)| !name.is_empty());
                named.count()
            };
            assert_eq!(homes(queue.drain()), 0, "no home is made, so no copy");
            sender.file(path, &vec![b'x'; BOUND]);
            assert_eq!(sender.pass(1, taken), ran([1, 0, 1, 1, 0, 0], None));
            assert!(homes(queue.drain()) > 0, "the control: a call makes a home");
            sender.file(path, &vec![b'x'; BOUND + 1]);
            assert_eq!(
                sender.pass(0, taken),
                ran([1, 0, 0, 0, 1, 0], None),
                "the last line of a path rules"
            );
            sender.finish();
        }

        #[test]
        fn the_record_is_made_once_and_a_cut_line_or_a_changed_file_is_posted_anew() {
            let sender = Sender::new();
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            sender.place_record(b"tod-carry 1 htt", 0o644);
            assert_eq!(sender.pass(2, taken), ran([2, 0, 2, 2, 0, 0], None));
            assert_eq!(sender.mode(), 0o600);
            let [a, b] =
                ["a", "b"].map(|name| line("202", name.as_bytes(), &format!("{name}.json")));
            let whole = [HEAD, &a, &b].concat();
            assert_eq!(sender.recorded(), whole);
            fs::write(sender.record(), [HEAD, &a].concat()).expect("the last line cut off");
            assert_eq!(sender.pass(1, taken), ran([2, 1, 1, 1, 0, 0], None));
            assert_eq!(sender.recorded(), whole, "the same line again");
            let cut = [whole.as_str(), &line("202", b"c", "c.json")[..70], "\u{e9}"].concat();
            fs::write(sender.record(), &cut.as_bytes()[..cut.len() - 1]).expect("a cut line");
            sender.file("b.json", b"changed");
            assert_eq!(sender.pass(1, taken), ran([2, 1, 1, 1, 0, 0], None));
            let changed = whole + &line("202", b"changed", "b.json");
            assert_eq!(sender.recorded(), changed);
            let long = [changed.as_bytes(), &[b'x'; 8_260]].concat();
            fs::write(sender.record(), long).expect("a cut line of more than one piece");
            assert_eq!(sender.pass(0, taken), ran([2, 2, 0, 0, 0, 0], None));
            assert_eq!(sender.recorded(), changed, "the long tail cut off");
            fs::remove_file(sender.record()).expect("the record moved away");
            assert_eq!(sender.pass(2, taken), ran([2, 0, 2, 2, 0, 0], None));
            assert_eq!(sender.mode(), 0o600, "a record made where none stood");
            sender.file("a.json", b"early");
            let path = sender.events.join("a.json");
            let client = sender.client(move |sent| {
                fs::write(&path, b"later").expect("the sender changes its file");
                taken(sent)
            });
            assert_eq!(sender.ran(client), ran([2, 1, 1, 1, 0, 0], None));
            let early = line("202", b"early", "a.json");
            assert!(
                sender.recorded().ends_with(&early),
                "the posted bytes' digest"
            );
            assert_eq!(sender.pass(1, taken), ran([2, 1, 1, 1, 0, 0], None));
            sender.finish();
        }

        #[test]
        fn a_record_that_another_user_can_write_or_that_has_a_second_name_is_refused() {
            const UNRECORDED: &str = "the record did not read";
            let sender = Sender::new();
            sender.file("a.json", b"a");
            let whole = HEAD.to_owned() + &line("202", b"a", "a.json");
            for mode in [0o620, 0o602, 0o666] {
                for bytes in [whole.as_bytes(), b"tod-carry 1 htt"] {
                    sender.place_record(bytes, mode);
                    let lock = File::open(sender.record()).expect("the record");
                    lock.try_lock().expect("another pass's lock");
                    let due = unrun(UNRECORDED);
                    assert_eq!(sender.pass(0, taken), due, "{mode:o}, ahead of the lock");
                    assert_eq!(sender.recorded().as_bytes(), bytes, "{mode:o}");
                    assert_eq!(sender.mode(), mode);
                }
            }
            let second = sender.place.root().join("second");
            sender.place_record(whole.as_bytes(), 0o600);
            fs::hard_link(sender.record(), &second).expect("a second name");
            let lock = File::open(sender.record()).expect("the record");
            lock.try_lock().expect("another pass's lock");
            assert_eq!(sender.pass(0, taken), unrun(UNRECORDED), "a second name");
            drop(lock);
            assert_eq!(sender.recorded(), whole);
            fs::remove_file(second).expect("the second name goes");
            sender.place_record(whole.as_bytes(), 0o644);
            assert_eq!(sender.pass(0, taken), ran([1, 1, 0, 0, 0, 0], None));
            assert_eq!(sender.recorded(), whole);
            assert_eq!(sender.mode(), 0o600, "a record that others could read");
            sender.finish();
        }

        #[test]
        fn the_longest_path_that_an_open_takes_is_posted_once_and_a_longer_one_is_left() {
            let sender = Sender::new();
            let top = sender.events.join("t".repeat(200));
            let mut path = top.clone();
            let left = |path: &Path| 4_095 - path.as_os_str().len();
            while left(&path) > 256 {
                path.push("d".repeat(200));
            }
            path.push("f".repeat(left(&path) - 6) + ".json");
            assert_eq!(path.as_os_str().len(), 4_095);
            fs::create_dir_all(path.parent().expect("a parent")).expect("the directories");
            fs::write(&path, b"a").expect("an event file");
            assert_eq!(sender.pass(1, taken), ran([1, 0, 1, 1, 0, 0], None));
            let listed = path.strip_prefix(&sender.events).expect("a listed path");
            let record = HEAD.to_owned() + &line("202", b"a", listed.to_str().expect("UTF-8"));
            assert_eq!(sender.recorded(), record);
            assert_eq!(sender.pass(0, taken), ran([1, 1, 0, 0, 0, 0], None));
            fs::rename(&top, sender.events.join("t".repeat(201))).expect("one byte more");
            let due = ran([1, 0, 0, 0, 0, 1], Some(NOTHING));
            assert_eq!(sender.pass(0, taken), due, "listed, and no open takes it");
            assert_eq!(sender.recorded(), record);
            sender.finish();
        }

        fn headed(word: Option<&str>) -> String {
            let tail = word.map_or_else(String::new, |word| format!(" {word}"));
            HEAD.replace('\n', &(tail + "\n"))
        }

        #[test]
        fn a_path_word_stands_in_the_models_request_path_and_in_no_word_of_the_client() {
            let sender = Sender::new();
            sender.file("a.json", b"a");
            sender.file("b.json", b"b");
            let calls = |word: Option<&str>| {
                let root = sender.front.dir.root().to_path_buf();
                let (told, calls) = mpsc::channel();
                let client = sender.client(move |sent| {
                    let model = fs::read(root.join("model")).expect("the call's model");
                    let model: serde_json::Value = serde_json::from_slice(&model).expect("JSON");
                    let path = model["operations"]["Intake"]["http"]["requestUri"].clone();
                    let words = fs::read_to_string(root.join("words")).expect("its words");
                    told.send((path, words)).expect("the case takes the call");
                    taken(sent)
                });
                let found = sender.ran_to(ADDRESS, word, client);
                assert_eq!(found, ran([2, 0, 2, 2, 0, 0], None), "{word:?}");
                fs::remove_file(sender.record()).expect("the record moved away");
                calls.into_iter().unzip::<_, _, Vec<_>, Vec<_>>()
            };
            let (paths, words) = calls(Some("beta"));
            assert_eq!(paths, ["/v1/intake/beta"; 2]);
            let (paths, bare) = calls(None);
            assert_eq!(paths, ["/v1/intake"; 2]);
            assert_eq!(words, bare, "the client's words");
            sender.finish();
        }

        #[test]
        fn a_path_word_outside_its_rule_makes_no_record_and_no_call() {
            let sender = Sender::new();
            sender.file("a.json", b"a");
            let usage = "usage: tod carry <directory> [<path word>]\n".to_owned();
            for word in ["Beta", "", "beta\n", "a/b", "\""] {
                let due = (Exit::Usage, String::new(), usage.clone());
                assert_eq!(sender.pass_to(Some(word), 0, taken), due, "{word:?}");
                assert!(!sender.record().exists(), "{word:?}");
            }
            fs::remove_dir_all(&sender.events).expect("the directory");
            let [bad, sound] = ["Beta", "beta"].map(|word| sender.pass_to(Some(word), 0, taken));
            assert_eq!(bad, (Exit::Usage, String::new(), usage));
            assert_eq!(sound, unrun("the directory did not read"));
            sender.finish();
        }

        #[test]
        fn a_record_stands_for_the_path_that_its_first_line_names() {
            let sender = Sender::new();
            for (own, other) in [
                (None, Some("beta")),
                (Some("beta"), None),
                (Some("beta"), Some("bet")),
                (Some("bet"), Some("beta")),
                (Some("--help"), Some("-")),
            ] {
                let row = format!("the record of {own:?} under {other:?}");
                sender.file("a.json", b"a");
                let found = sender.pass_to(own, 1, taken);
                assert_eq!(found, ran([1, 0, 1, 1, 0, 0], None), "{row}");
                let record = headed(own) + &line("202", b"a", "a.json");
                assert_eq!(sender.recorded(), record, "{row}");
                let again = sender.pass_to(own, 0, taken);
                assert_eq!(again, ran([1, 1, 0, 0, 0, 0], None), "{row}: its own path");
                sender.file("b.json", b"no line rules this file");
                let cut = record + "202";
                sender.place_record(cut.as_bytes(), 0o644);
                let found = sender.pass_to(other, 0, taken);
                assert_eq!(found, unrun("the record is another path's"), "{row}");
                let kept = (sender.recorded(), sender.mode());
                assert_eq!(kept, (cut.clone(), 0o644), "{row}: each byte and the mode");
                let front = format!("{ADDRESS}/other");
                let found = sender.ran_to(&front, other, sender.client(taken));
                let due = unrun("the record is another front's");
                assert_eq!(found, due, "{row}: another front and another path");
                assert_eq!(sender.recorded(), cut, "{row}: each byte kept");
                fs::remove_file(sender.record()).expect("the record moved away");
                fs::remove_file(sender.events.join("b.json")).expect("the file goes");
            }
            let long = "b".repeat(65);
            for path in [long.as_str(), "Beta", "", "beta bet"] {
                for place in ["/stage", "/other"] {
                    let record = headed(Some(path)).replace("/stage", place) + "202";
                    sender.place_record(record.as_bytes(), 0o644);
                    for word in [None, Some("beta")] {
                        let found = sender.pass_to(word, 0, taken);
                        let due = unrun("the record did not read");
                        assert_eq!(found, due, "{record:?} under {word:?}");
                        assert_eq!(sender.recorded(), record);
                        assert_eq!(sender.mode(), 0o644);
                    }
                }
            }
            sender.finish();
        }

        #[test]
        fn a_path_word_is_read_to_each_byte_of_a_whole_line_and_under_the_lock() {
            let (sender, beta) = (Sender::new(), headed(Some("beta")));
            sender.file("a.json", b"a");
            let kept = |record: &str, word: &str, text: &str| {
                sender.place_record(record.as_bytes(), 0o600);
                let found = sender.pass_to(Some(word), 0, taken);
                assert_eq!(found, unrun(text), "{record:?} under {word}");
                assert_eq!(sender.recorded(), record);
            };
            for word in ["betb", "aeta"] {
                kept(&beta, word, "the record is another path's");
            }
            for path in ["beta ", " beta", "beta\t", "beta\r"] {
                kept(&headed(Some(path)), "beta", "the record did not read");
            }
            sender.place_record(b"", 0o600);
            let lock = File::open(sender.record()).expect("the record");
            lock.try_lock().expect("another pass's lock");
            kept("", "beta", "another pass holds the record");
            drop(lock);
            sender.place_record(beta.trim_end().as_bytes(), 0o600);
            let found = sender.pass_to(Some("bet"), 1, taken);
            assert_eq!(found, ran([1, 0, 1, 1, 0, 0], None), "a cut line 1");
            let record = headed(Some("bet")) + &line("202", b"a", "a.json");
            assert_eq!(sender.recorded(), record);
            sender.finish();
        }

        #[test]
        fn a_long_first_line_bounds_the_path_word_that_a_pass_reads() {
            const UNRECORDED: &str = "the record did not read";
            let sender = Sender::new();
            sender.file("big.json", &vec![b'x'; BOUND + 1]);
            let address = format!("{ADDRESS}/{}", "x".repeat(8_260));
            let found = |word| sender.ran_to(&address, Some(word), sender.client(taken));
            for due in [[1, 0, 0, 0, 1, 0], [1, 1, 0, 0, 0, 0]] {
                assert_eq!(found("beta"), ran(due, None));
            }
            let cut = sender.recorded() + "over";
            sender.place_record(cut.as_bytes(), 0o644);
            for (word, text) in [
                ("betas", "the record is another path's"),
                ("bet", UNRECORDED),
            ] {
                assert_eq!(found(word), unrun(text), "the record of beta under {word}");
                assert_eq!((sender.recorded(), sender.mode()), (cut.clone(), 0o644));
            }
            sender.finish();
        }

        #[test]
        fn a_front_longer_than_the_bound_of_a_line_reads_its_own_record() {
            let sender = Sender::new();
            sender.file("big.json", &vec![b'x'; BOUND + 1]);
            let address = format!("{ADDRESS}/{}", "x".repeat(8_260));
            for due in [[1, 0, 0, 0, 1, 0], [1, 1, 0, 0, 0, 0]] {
                let found = sender.ran_at(&address, sender.client(taken));
                assert_eq!(found, ran(due, None));
            }
            let due = unrun("the record did not read");
            assert_eq!(sender.pass(0, taken), due, "a pass under a shorter front");
            sender.finish();
        }

        #[test]
        fn a_front_longer_than_the_bound_of_a_line_lengthens_no_later_line() {
            let sender = Sender::new();
            sender.file("a.json", b"a");
            let address = format!("{ADDRESS}/{}", "x".repeat(8_260));
            let head = format!("tod-carry 1 {address} {REGION}\n");
            let unanswered = ran([1, 0, 1, 0, 0, 1], Some(NO_ANSWER));
            for (tail, due, starts, kept) in [
                (8_261, unrun("the record did not read"), 0, 8_261),
                (8_260, unanswered, 1, 0),
            ] {
                let record = head.clone() + &"x".repeat(tail);
                sender.place_record(record.as_bytes(), 0o600);
                let pipe = sender.front.dir.root().join("answer");
                let client = Client {
                    wait: Box::new(move |_, _| File::options().write(true).open(&pipe).is_err()),
                    ..sender.client(taken)
                };
                let found = sender.ran_at(&address, client);
                assert_eq!(found, due, "a tail of {tail} bytes");
                assert_eq!(sender.front.starts(), starts, "a tail of {tail} bytes");
                let kept = head.clone() + &"x".repeat(kept);
                assert_eq!(sender.recorded(), kept, "a tail of {tail} bytes");
            }
            sender.finish();
        }

        #[test]
        fn a_record_of_another_form_another_front_or_another_pass_makes_no_call() {
            const UNRECORDED: &str = "the record did not read";
            let sender = Sender::new();
            sender.file("a.json", b"a");
            let stands = |bytes: &[u8], text: &str| {
                sender.place_record(bytes, 0o600);
                assert_eq!(
                    sender.pass(0, taken),
                    unrun(text),
                    "{}",
                    bytes.escape_ascii()
                );
                assert_eq!(fs::read(sender.record()).expect("the record"), bytes);
            };
            let digest = support::hex(ContentHash::of(b"a").as_bytes());
            let bad = [
                String::new(),
                format!("202 {digest}"),
                format!("200 {digest} a.json"),
                format!("400 {digest} a.json"),
                format!("202 {} gone.json", &digest[1..]),
                format!("202 {digest} {}.json", "x".repeat(8_186)),
                format!("202 {} a.json", digest.to_uppercase()),
                format!("202 {} a.json", &digest[1..]),
                format!("202  {digest} a.json"),
                format!("202 {digest} a.txt"),
                format!("202 {digest} /old.json"),
                "over 1048577 ../old.json".into(),
                format!("202 {digest} a/./old.json"),
                format!("202 {digest} a//old.json"),
                format!("202 {digest} a\r.json"),
                "over 01048577 a.json".into(),
            ];
            for bad in bad {
                let good = line("202", b"a", "a.json");
                stands(format!("{HEAD}{bad}\n{good}").as_bytes(), UNRECORDED);
            }
            let unread = [HEAD, "202 ", &digest].concat().into_bytes();
            stands(&[&unread[..], b" \xff.json\n"].concat(), UNRECORDED);
            for first in [
                "tod-carry 2 https://front.invalid/stage test-1\n",
                "\n",
                "tod-carry 1 https://front.invalid/stage\n",
            ] {
                stands(first.as_bytes(), UNRECORDED);
            }
            for ahead in [HEAD, ""] {
                stands(&[ahead.as_bytes(), &[b'x'; 8_261]].concat(), UNRECORDED);
            }
            for (one, other) in [("/stage", "/other"), ("test-1", "test-2")] {
                let cut = HEAD.replace(one, other) + "202";
                stands(cut.as_bytes(), "the record is another front's");
            }
            let cut = HEAD.to_owned() + "202";
            for held in [cut.replace("/stage", "/other"), cut] {
                sender.place_record(held.as_bytes(), 0o600);
                let lock = File::open(sender.record()).expect("the record");
                lock.try_lock().expect("another pass's lock");
                let due = unrun("another pass holds the record");
                assert_eq!(
                    sender.pass(0, taken),
                    due,
                    "the lock is asked ahead of the names"
                );
                assert_eq!(sender.recorded(), held, "the refused pass changes no byte");
            }
            let record = sender.record();
            let client = sender.client(move |sent| {
                let second = File::open(&record).expect("the record").try_lock_shared();
                assert!(
                    matches!(second, Err(fs::TryLockError::WouldBlock)),
                    "{second:?}"
                );
                taken(sent)
            });
            assert_eq!(sender.ran(client), ran([1, 0, 1, 1, 0, 0], None));
            fs::remove_file(sender.record()).expect("the record moved away");
            for target in ["absent", "events/a.json"] {
                symlink(sender.place.root().join(target), sender.record()).expect("a link");
                assert_eq!(
                    sender.pass(0, taken),
                    unrun(UNRECORDED),
                    "a link to {target}"
                );
                fs::remove_file(sender.record()).expect("the link");
            }
            assert!(!sender.place.root().join("absent").exists());
            assert_eq!(
                fs::read(sender.events.join("a.json")).expect("the file"),
                b"a"
            );
            fs::create_dir(sender.record()).expect("a directory at the record's path");
            assert_eq!(sender.pass(0, taken), unrun(UNRECORDED));
            sender.finish();
        }

        #[test]
        fn a_pass_beside_a_locked_root_opens_none_of_it_and_no_socket() {
            let sender = Sender::new();
            settle(&sender.place);
            let layout = sender.place.layout();
            let locks = [layout.tod(), layout.data(), &sender.events]
                .map(|dir| tod::stores::lock(dir).expect("a lock"));
            let root = layout.tod().to_path_buf();
            let entries = {
                let root = root.clone();
                move || {
                    let mut files = Vec::new();
                    support::files_under(&root, &mut files);
                    files.sort();
                    let read = |path: PathBuf| (fs::read(&path).expect("a file of the root"), path);
                    files.into_iter().map(read).collect::<Vec<_>>()
                }
            };
            let walked = |root: &Path| {
                let under = support::watch::descriptors_under(root);
                let table = fs::read_dir("/proc/self/fd").expect("the descriptors");
                let targets = table.filter_map(|entry| fs::read_link(entry.ok()?.path()).ok());
                let sockets = targets.filter(|target| {
                    target
                        .as_os_str()
                        .as_encoded_bytes()
                        .starts_with(b"socket:")
                });
                (under, sockets.collect::<Vec<_>>())
            };
            let before = entries();
            assert!(before.len() > 3, "the root holds its stores: {before:?}");
            let ahead = walked(&root);
            assert_eq!(
                ahead.0.len(),
                2,
                "the control: the walk sees the case's two locks of the root"
            );
            let control = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a socket");
            assert_eq!(
                walked(&root).1.len(),
                ahead.1.len() + 1,
                "the control: a socket"
            );
            drop(control);
            sender.file("a.json", b"a");
            let client = sender.client(move |sent| {
                assert_eq!(walked(&root), ahead, "the word's descriptors in the call");
                taken(sent)
            });
            assert_eq!(sender.ran(client), ran([1, 0, 1, 1, 0, 0], None));
            assert_eq!(entries(), before, "every file of the root as before");
            drop(locks);
            sender.finish();
        }

        #[test]
        fn a_pass_beside_a_locked_root_opens_no_directory_of_it() {
            use support::watch::{OPEN, Queue};
            let sender = Sender::new();
            settle(&sender.place);
            let layout = sender.place.layout();
            let dirs = [layout.tod(), layout.data()].map(Path::to_path_buf);
            let locks = dirs
                .each_ref()
                .map(|dir| tod::stores::lock(dir).expect("a lock"));
            sender.file("a.json", b"a");
            let mut queue = Queue::new(dirs.to_vec(), OPEN);
            assert_eq!(sender.pass(1, taken), ran([1, 0, 1, 1, 0, 0], None));
            assert_eq!(
                queue.drain(),
                Vec::new(),
                "the pass opens neither directory, so it asks no lease"
            );
            let asked = tod::stores::lock(&dirs[0]).err();
            assert_eq!(
                asked,
                Some(tod::stores::Unlocked::Held),
                "the control: the lease is held"
            );
            assert!(
                !queue.drain().is_empty(),
                "the control: the queue sees an ask of the lease"
            );
            drop(locks);
            sender.finish();
        }

        #[test]
        fn a_pass_with_no_front_no_directory_or_no_standard_output_says_so() {
            let sender = Sender::new();
            sender.file("a.json", b"a");
            let over = |values: [Option<&str>; 2], out: &mut dyn Write, events: &Path| {
                let mut err = Vec::new();
                let values = values.map(|value| value.map(OsString::from));
                let exit = carry(events, None, values, sender.client(taken), out, &mut err);
                (exit, String::new(), String::from_utf8(err).expect("UTF-8"))
            };
            let good = [Some(ADDRESS), Some(REGION)];
            let rows = [
                [None, good[1]],
                [Some("https://caller@front.invalid"), good[1]],
                [good[0], Some("-x")],
                [good[1], good[0]],
            ];
            for row in rows {
                let mut out = Vec::new();
                assert_eq!(
                    over(row, &mut out, &sender.events),
                    unrun("no front is named"),
                    "{row:?}"
                );
                assert!(out.is_empty());
            }
            assert!(!sender.record().exists(), "no record under no front");
            let file = sender.events.join("a.json");
            for path in [sender.place.root().join("absent"), file] {
                let mut out = Vec::new();
                assert_eq!(
                    over(good, &mut out, &path),
                    unrun("the directory did not read")
                );
                assert!(out.is_empty());
            }
            let closed = sender.events.join("closed");
            fs::create_dir(&closed).expect("a directory below");
            let mode = |bits| fs::set_permissions(&closed, PermissionsExt::from_mode(bits));
            mode(0).expect("a directory that does not read");
            let mut out = Vec::new();
            assert_eq!(
                over(good, &mut out, &sender.events),
                unrun("the directory did not read"),
                "a directory below does not read"
            );
            assert!(out.is_empty());
            mode(0o700).expect("its mode");
            assert_eq!(sender.front.starts(), 0);
            for flush in [false, true] {
                let found = over(good, &mut Refused { flush }, &sender.events);
                assert_eq!(
                    found,
                    unrun("standard output failed"),
                    "the flush fails: {flush}"
                );
            }
            assert_eq!(
                sender.front.starts(),
                1,
                "the file was retired ahead of the line"
            );
            sender.file("a.json", b"changed");
            let (mut out, mut err) = (Refused { flush: false }, Vec::new());
            let names = good.map(|name| name.map(OsString::from));
            let client = sender.client(|_| coded("403"));
            let exit = carry(&sender.events, None, names, client, &mut out, &mut err);
            let text = b"tod carry: standard output failed\n".to_vec();
            assert_eq!((exit, err), (Exit::Failed, text), "ahead of the file left");
            sender.finish();
        }

        #[test]
        fn the_binary_hands_the_word_its_directory_and_the_two_names_of_the_environment() {
            let sender = Sender::new();
            sender.file("big.json", &vec![b'x'; BOUND + 1]);
            let binary = |names: [Option<&str>; 2], words: &[&str]| {
                let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tod"));
                command.arg("carry").args(words).stdin(Stdio::null());
                for (name, value) in ["TOD_FRONT", "TOD_FRONT_REGION"].iter().zip(names) {
                    command
                        .env_remove(name)
                        .envs(value.map(|value| (name, value)));
                }
                let ran = support::ran(command, "carry");
                let [out, err] =
                    [ran.stdout, ran.stderr].map(|text| String::from_utf8(text).expect("UTF-8"));
                (ran.status.code(), out, err)
            };
            let failed = |text: &str| (Some(1), String::new(), format!("tod carry: {text}\n"));
            let events = sender.events.to_str().expect("a UTF-8 path");
            let names = [Some(ADDRESS), Some(REGION)];
            let usage = "usage: tod carry <directory> [<path word>]\n".to_owned();
            for words in [
                &[][..],
                &[events, events],
                &[events, "Beta"],
                &[events, "beta", "beta"],
            ] {
                assert_eq!(
                    binary(names, words),
                    (Some(2), String::new(), usage.clone())
                );
            }
            for names in [[None, names[1]], [names[0], None]] {
                assert_eq!(binary(names, &[events]), failed("no front is named"));
            }
            assert!(!sender.record().exists());
            let (_, out, err) = ran([1, 0, 0, 0, 1, 0], None);
            assert_eq!(
                binary(names, &[events]),
                (Some(0), out.clone(), err.clone())
            );
            assert_eq!(sender.recorded(), format!("{HEAD}over 1048577 big.json\n"));
            for word in ["beta", "--help"] {
                fs::remove_file(sender.record()).expect("the record moved away");
                let due = (Some(0), out.clone(), err.clone());
                assert_eq!(binary(names, &[events, word]), due, "{word}");
                let record = headed(Some(word)) + "over 1048577 big.json\n";
                assert_eq!(sender.recorded(), record, "{word} on line 1");
            }
            sender.finish();
        }
    }
}

mod ep_8_the_wake_follows_each_command {
    use super::*;

    #[test]
    fn each_command_wakes_the_loop_once_behind_its_return() {
        let case = Case::new("ep-8-wake");
        let clock = StoreClock::at(START);
        settle(&case);
        let records = Arc::new(support::open_records(&case.layout(), &clock));
        let woken = Arc::new(Mutex::new(Vec::new()));
        let (read, seen) = (Arc::clone(&records), Arc::clone(&woken));
        let wake: Wake = Arc::new(move || {
            let rows = support::versioned(&*read);
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(rows);
        });
        let served = Served::new(&case, &clock, wake);
        let id = task_id();
        let bodies = [
            operator("status", None),
            operator("pause", None),
            operator("resume", None),
            operator("cancel", Some(&id)),
            post("/v1/operator", br#"{"v":1,"command":"stat"}"#),
        ];
        for (index, body) in bodies.iter().enumerate() {
            let ahead = support::versioned(&*records);
            let _ = served.exchange(body);
            let behind = support::versioned(&*records);
            let mut woken = woken.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(
                woken.as_slice(),
                std::slice::from_ref(&behind),
                "request {index}"
            );
            woken.clear();
            if index == 1 {
                assert_ne!(ahead, behind, "pause changes the rows");
            }
        }
        served.close();
        case.finish();
    }
}
