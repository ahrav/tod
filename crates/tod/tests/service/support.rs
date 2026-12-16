#![allow(
    dead_code,
    reason = "each test binary takes the part of the support it needs"
)]

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{BufRead, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tod::operator;
use tod::serve::Tls;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Wired};
use tod::serve::{Host, Stops};
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::compute::InMemoryCompute;
use tod_core::ports::destination::InMemoryDestination;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::intake::{Arrival, InMemoryIntake};
use tod_core::ports::model_access::InMemoryModelAccess;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::sandbox::InMemorySandbox;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    ContentHash, DeliveryId, DeliveryKey, Event, EventKind, EventStatus, SourceId, Task, TaskState,
    Timestamp,
};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::{HostClock, SqliteStore};

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::CertificateDer;

pub const LINE: [&str; 10] = [
    "--mode",
    "shadow",
    "--bind",
    "127.0.0.1",
    "--port",
    "0",
    "--destination",
    "private",
    "--region",
    "test-1",
];

pub const START: u64 = 1_750_000_000_000;

pub const DEADLINE: Duration = Duration::from_secs(60);

pub fn words(line: &[&str]) -> Vec<OsString> {
    line.iter().map(OsString::from).collect()
}

pub fn line() -> Vec<OsString> {
    words(&LINE)
}

pub struct Case {
    dir: PathBuf,
}

impl Case {
    pub fn new(name: &str) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("{name}-{}-{nanos}-{count}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a new case directory");
        let dir = fs::canonicalize(&dir).expect("the case directory resolves");
        Self { dir }
    }

    pub fn root(&self) -> &Path {
        &self.dir
    }

    pub fn layout(&self) -> Layout {
        Layout::new(&self.dir)
    }

    pub fn finish(self) {
        fs::remove_dir_all(&self.dir).expect("the case's directory is removed");
    }
}

#[derive(Clone)]
pub struct StoreClock(Arc<AtomicU64>);

impl StoreClock {
    pub fn at(millis: u64) -> Self {
        Self(Arc::new(AtomicU64::new(millis)))
    }

    pub fn host(&self) -> HostClock {
        let reading = Arc::clone(&self.0);
        Arc::new(move || Timestamp::from_millis(reading.load(Ordering::SeqCst)))
    }

    pub fn now(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }

    pub fn advance(&self, millis: u64) {
        self.0.fetch_add(millis, Ordering::SeqCst);
    }
}

pub fn stops(hook: impl Fn(Stop<'_>) + Send + Sync + 'static) -> Stops {
    Arc::new(hook)
}

pub fn no_stops() -> Stops {
    stops(|_| {})
}

/// Steps between two waits past this count fail the case, so a loop that spins ends red.
pub const SPIN: usize = 64;

/// A wait and stop points with a guard on spinning: each wait resets a count of steps, and a step past `SPIN`
/// panics.
pub fn guarded(mut wait: Wait, stops: Stops) -> (Wait, Stops) {
    let steps = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&steps);
    let guarded: Stops = Arc::new(move |stop: Stop<'_>| {
        if let Stop::Stepped(_) = stop {
            let count = counted.fetch_add(1, Ordering::SeqCst) + 1;
            assert!(
                count <= SPIN as u64,
                "the loop took {count} steps with no wait"
            );
        }
        stops(stop);
    });
    let done = Arc::new(AtomicBool::new(false));
    let reset: Wait = Box::new(move |period| {
        assert!(
            !done.load(Ordering::SeqCst),
            "the loop waited again after its wait answered done"
        );
        steps.store(0, Ordering::SeqCst);
        let woke = wait(period);
        done.store(woke == Woke::Done, Ordering::SeqCst);
        woke
    });
    (reset, guarded)
}

pub fn host(clock: &StoreClock, wait: Wait, stops: Stops) -> Host {
    let (wait, stops) = guarded(wait, stops);
    Host {
        store_clock: clock.host(),
        wait,
        stops,
    }
}

pub fn done_at_first_wait() -> Wait {
    Box::new(|_| Woke::Done)
}

#[derive(Debug, Clone)]
pub enum Seen {
    Stepped(Stepped),
    Waited(Duration),
}

#[derive(Clone, Default)]
pub struct Log(Arc<Mutex<Vec<Seen>>>);

impl Log {
    pub fn stops(&self) -> Stops {
        let log = self.clone();
        stops(move |stop| {
            if let Stop::Stepped(stepped) = stop {
                log.push(Seen::Stepped(stepped.clone()));
            }
        })
    }

    pub fn wait(&self, mut then: impl FnMut(usize) -> Woke + Send + 'static) -> Wait {
        let log = self.clone();
        Box::new(move |period| {
            log.push(Seen::Waited(period));
            let seen = log.seen();
            then(
                seen.iter()
                    .filter(|seen| matches!(seen, Seen::Waited(_)))
                    .count(),
            )
        })
    }

    fn push(&self, seen: Seen) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(seen);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn steps(&self) -> Vec<Stepped> {
        let seen = self.seen().into_iter();
        seen.filter_map(|seen| match seen {
            Seen::Stepped(stepped) => Some(stepped),
            Seen::Waited(_) => None,
        })
        .collect()
    }
}

pub fn arrival(id: &str) -> Arrival {
    let envelope =
        format!(r#"{{"v":1,"feed":"mail","port":"p","source":"s","id":"{id}","at":1,"body":"b"}}"#);
    let key = DeliveryKey::new(id).expect("a delivery key");
    let kind = EventKind::new("feed.mail").expect("an event kind");
    Arrival::new(key, kind, Vec::new(), envelope.into_bytes())
}

pub fn append(layout: &Layout, ids: &[&str]) {
    let spool = IntakeSpool::open(&layout.data.join(SPOOL)).expect("the case's spool handle");
    for id in ids {
        spool
            .append(&source(), &arrival(id))
            .expect("the append returns");
    }
}

pub fn open_records(layout: &Layout, clock: &StoreClock) -> SqliteStore {
    stores::open_on(&layout.data, clock.host())
        .expect("the stores open")
        .records
}

pub fn rows(records: &dyn RecordStore, kind: RecordKind) -> Vec<Record> {
    let rows = records.scan(kind).expect("a scan");
    rows.into_iter().map(|row| row.into_record()).collect()
}

pub fn events(records: &dyn RecordStore) -> Vec<Event> {
    let rows = rows(records, RecordKind::Event).into_iter();
    rows.map(|row| match row {
        Record::Event(event) => event,
        other => panic!("{other:?} under an event key"),
    })
    .collect()
}

pub fn tasks(records: &dyn RecordStore) -> Vec<Task> {
    let rows = rows(records, RecordKind::Task).into_iter();
    rows.map(|row| match row {
        Record::Task(task) => task,
        other => panic!("{other:?} under a task key"),
    })
    .collect()
}

pub fn ended(records: &dyn RecordStore, count: usize) {
    let events = events(records);
    assert_eq!(events.len(), count, "{events:?}");
    assert!(
        events
            .iter()
            .all(|event| event.status == EventStatus::Handled),
        "{events:?}"
    );
    let tasks = tasks(records);
    assert_eq!(tasks.len(), count, "{tasks:?}");
    assert!(
        tasks.iter().all(|task| task.state == TaskState::Done),
        "{tasks:?}"
    );
}

pub fn delivered(layout: &Layout, clock: &StoreClock, ids: &[&str]) {
    let opened = stores::open_on(&layout.data, clock.host()).expect("the stores open");
    ended(&opened.records, ids.len());
    let (events, tasks) = (events(&opened.records), tasks(&opened.records));
    for id in ids {
        let expected = arrival(id);
        let key = DeliveryKey::new(id).expect("a delivery key");
        let delivery = DeliveryId::new(SourceId::new("intake").expect("a source"), key);
        let found: Vec<&Event> = events
            .iter()
            .filter(|event| event.delivery_id == delivery)
            .collect();
        assert_eq!(found.len(), 1, "{id}: {events:?}");
        let event = found[0];
        assert_eq!(event.kind.as_str(), "feed.mail", "{id}");
        assert_eq!(
            event.payload_hash,
            ContentHash::of(expected.payload()),
            "{id}"
        );
        let task = event.task.expect("a bound event");
        let bound: Vec<&Task> = tasks.iter().filter(|done| done.id == task).collect();
        assert_eq!(bound.len(), 1, "{id}: the event's own task: {tasks:?}");
        let stored = opened.blobs.get(event.compartment, &event.payload_hash);
        assert_eq!(
            stored.expect("a read").as_deref(),
            Some(expected.payload()),
            "{id}: the payload's bytes"
        );
    }
}

pub fn health(layout: &Layout) -> serde_json::Value {
    let text = fs::read_to_string(&layout.health).expect("the health file reads");
    let pasted = text.lines().collect::<Vec<_>>().join(" ");
    serde_json::from_str(&pasted).expect("the pasted line parses as JSON")
}

pub fn status(layout: &Layout) -> (String, serde_json::Value) {
    let file = health(layout);
    let status = file["status"].as_str().expect("a status").to_owned();
    (status, file["reason"].clone())
}

pub fn inode(path: &Path) -> u64 {
    fs::symlink_metadata(path).expect("the name reads").ino()
}

pub fn listing(dir: &Path) -> Vec<(String, u64)> {
    let mut names: Vec<(String, u64)> = fs::read_dir(dir)
        .expect("a listing")
        .map(|entry| {
            let entry = entry.expect("an entry");
            let name = entry.file_name().into_string().expect("a UTF-8 name");
            (name, inode(&entry.path()))
        })
        .collect();
    names.sort();
    names
}

pub fn source() -> SourceId {
    SourceId::new("intake").expect("the source's name")
}

pub fn operator_ports(layout: &Layout, clock: &StoreClock) -> Ports {
    let opened = stores::open_on(&layout.data, clock.host()).expect("the stores open");
    let compute = Arc::new(InMemoryCompute::default());
    Ports {
        record_store: Arc::new(opened.records),
        blob_store: Arc::new(opened.blobs),
        clock: Arc::new(InMemoryClock::new(Timestamp::from_millis(0))),
        entropy: Arc::new(InMemoryEntropy::new(0)),
        intake: Arc::new(InMemoryIntake::new()),
        destination: Arc::new(InMemoryDestination::new()),
        sandbox: Arc::new(InMemorySandbox::new(compute.clone())),
        compute,
        model_access: Arc::new(InMemoryModelAccess::default()),
    }
}

pub fn pause(layout: &Layout, clock: &StoreClock) {
    operator::pause(&operator_ports(layout, clock)).expect("the pause commits");
}

pub fn resume(layout: &Layout, clock: &StoreClock) {
    operator::resume(&operator_ports(layout, clock)).expect("the resume commits");
}

pub fn wired(case: &Case, clock: &StoreClock) -> Wired {
    let args = tod::serve::args::parse(line()).expect("the deployment's line");
    let wired = wire::wire(&args, case.root(), &clock.host(), &no_stops(), tls());
    wired.expect("the root wires")
}

const ROLE: &str = "TOD_SERVE_ROLE";
const WORDS: &str = "TOD_SERVE_WORDS";
const PARENT: &str = "TOD_SERVE_PARENT";

pub fn role() -> Option<(String, Vec<OsString>)> {
    let role = std::env::var(ROLE).ok()?;
    let parent = std::os::unix::process::parent_id().to_string();
    assert!(
        std::env::var(PARENT).is_ok_and(|marker| marker == parent),
        "the role {role} is inherited: {PARENT} names another process than the parent {parent}"
    );
    let dir = std::env::current_dir().expect("the child's working directory");
    assert!(
        case_dir(&dir, &parent),
        "the child refuses the directory {}: it is no case directory of its parent",
        dir.display()
    );
    let words = std::env::var(WORDS).expect("the parent names the words");
    let words: Vec<String> = serde_json::from_str(&words).expect("a list of words");
    Some((role, words.into_iter().map(OsString::from).collect()))
}

fn case_dir(dir: &Path, parent: &str) -> bool {
    let (Ok(dir), Ok(root)) = (
        fs::canonicalize(dir),
        fs::canonicalize(env!("CARGO_TARGET_TMPDIR")),
    ) else {
        return false;
    };
    let Ok(rest) = dir.strip_prefix(&root) else {
        return false;
    };
    let parts: Vec<Component<'_>> = rest.components().collect();
    let [Component::Normal(name)] = parts[..] else {
        return false;
    };
    let mut fields = name.to_str().unwrap_or("").rsplitn(4, '-');
    let (_, _, process) = (fields.next(), fields.next(), fields.next());
    process == Some(parent) && fields.next().is_some_and(|name| !name.is_empty())
}

#[derive(Debug)]
pub struct Ran {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub fn spawn(test: &str, role: &str, dir: &Path, words: &[&str]) -> Ran {
    spawn_with(test, role, dir, words, &keys().text())
}

pub fn spawn_with(test: &str, role: &str, dir: &Path, words: &[&str], input: &str) -> Ran {
    let mut command = command(test, role, words);
    command
        .env(PARENT, std::process::id().to_string())
        .current_dir(dir);
    ran_with(command, role, input)
}

pub fn command(test: &str, role: &str, words: &[&str]) -> Command {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(ROLE, role)
        .env(
            WORDS,
            serde_json::to_string(words).expect("the words encode"),
        )
        .env_remove(PARENT)
        .stdin(Stdio::piped());
    command
}

pub fn ran(command: Command, role: &str) -> Ran {
    ran_with(command, role, &keys().text())
}

pub fn ran_with(mut command: Command, role: &str, input: &str) -> Ran {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().expect("the child runs");
    let mut stdin = child.stdin.take().expect("the child's input");
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    let (alive, closed) = std::sync::mpsc::channel::<()>();
    let pipe = |stream: Option<Box<dyn Read + Send>>| {
        let mut stream = stream.expect("the child's pipe");
        let alive = alive.clone();
        std::thread::spawn(move || {
            let _alive = alive;
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).expect("the pipe reads");
            bytes
        })
    };
    let out = pipe(
        child
            .stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn Read + Send>),
    );
    let err = pipe(
        child
            .stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn Read + Send>),
    );
    drop(alive);
    let status = reap(child, &closed, role);
    let stdout = out.join().expect("the child's standard output");
    let stderr = err.join().expect("the child's standard error");
    Ran {
        status,
        stdout,
        stderr,
    }
}

pub fn reap(mut child: std::process::Child, closed: &Receiver<()>, role: &str) -> ExitStatus {
    let end = Instant::now() + DEADLINE;
    let _ = closed.recv_timeout(DEADLINE);
    if let Some(status) = exited(&mut child, end) {
        return status;
    }
    kill_and_reap(&mut child);
    panic!("the child of the role {role} ran past its deadline");
}

pub fn exited(child: &mut std::process::Child, end: Instant) -> Option<ExitStatus> {
    loop {
        if let Some(status) = child.try_wait().expect("the child's state") {
            return Some(status);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::yield_now();
    }
}

pub fn kill_and_reap(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = exited(child, Instant::now() + DEADLINE);
}

pub const SIGTERM: i32 = 15;

unsafe extern "C" {
    /// For `pid > 0`, POSIX `kill` targets one process. The declaration is `safe`: the call takes two integers by
    /// value, reads no memory of the caller and reports a refusal through its return value. `pid_t` and `int`
    /// must be ABI-compatible with `i32`.
    safe fn kill(pid: i32, signal: i32) -> i32;
}

pub fn signal(pid: u32, number: i32) -> bool {
    let pid = i32::try_from(pid).expect("a process id");
    kill(pid, number) == 0
}

pub fn files_under(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("a listing") {
        let path = entry.expect("an entry").path();
        if fs::symlink_metadata(&path)
            .expect("the name reads")
            .is_dir()
        {
            files_under(&path, found);
        } else {
            found.push(path);
        }
    }
}

pub fn registered(records: &dyn RecordStore) -> tod_core::records::ScopeId {
    let scopes = rows(records, RecordKind::Scope);
    let mut ids = scopes.into_iter().filter_map(|row| match row {
        Record::Scope(scope) if scope.id != tod_core::records::ScopeId::STORE => Some(scope.id),
        _ => None,
    });
    let id = ids.next().expect("the registered scope");
    assert!(ids.next().is_none(), "one registered scope");
    id
}

/// Stop points that record the status of each write of the health file, in order.
pub fn written() -> (Stops, Arc<Mutex<Vec<&'static str>>>) {
    let words = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&words);
    let stops = stops(move |stop| {
        if let Stop::Written(status) = stop {
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(status.word());
        }
    });
    (stops, words)
}

pub fn words_of(written: &Arc<Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
    written
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The idle outcomes of the loop, read from the outcome itself.
pub fn idle(stepped: &Stepped) -> bool {
    use tod_kernel::PassKind;
    match stepped {
        Stepped::Paused(took) => took.stored == 0,
        Stepped::Unread => true,
        Stepped::Passed(pass) => matches!(pass.did, PassKind::Idle | PassKind::Quiet),
    }
}

/// `keys()` generates the listener credentials in memory. `chain_pem` holds the leaf and the intermediate that
/// signs it, and `authority` is the root that signs the intermediate.
pub struct Keys {
    pub key_pem: String,
    pub chain_pem: String,
    pub authority: CertificateDer<'static>,
}

impl Keys {
    pub fn tls(&self) -> Tls {
        Tls {
            key_pem: self.key_pem.clone(),
            chain_pem: self.chain_pem.clone(),
        }
    }

    /// `text` adds a newline after each PEM to form the empty-line delimiters for `read_tls`.
    pub fn text(&self) -> String {
        format!("{}\n{}\n", self.key_pem, self.chain_pem)
    }
}

pub fn keys() -> Keys {
    let authority = |name: &str| {
        let mut params = CertificateParams::new(Vec::new()).expect("parameters");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        (params, KeyPair::generate().expect("a key"))
    };
    let (root, root_key) = authority("case root");
    let root_cert = root.self_signed(&root_key).expect("the root");
    let (middle, middle_key) = authority("case intermediate");
    let middle_cert = middle
        .signed_by(&middle_key, &Issuer::new(root, root_key))
        .expect("the intermediate");
    let leaf_key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let leaf = leaf
        .signed_by(&leaf_key, &Issuer::new(middle, middle_key))
        .expect("the leaf");
    Keys {
        key_pem: leaf_key.serialize_pem(),
        chain_pem: leaf.pem() + &middle_cert.pem(),
        authority: root_cert.der().clone(),
    }
}

pub fn tls() -> Tls {
    keys().tls()
}

pub fn read_tls() -> Tls {
    let mut stdin = std::io::stdin().lock();
    let mut section = || {
        let mut text = String::new();
        loop {
            let mut line = String::new();
            let read = stdin.read_line(&mut line).expect("a line of the input");
            if read == 0 || line == "\n" {
                return text;
            }
            text.push_str(&line);
        }
    };
    let key_pem = section();
    let chain_pem = section();
    Tls { key_pem, chain_pem }
}

pub fn unhealthy(reason: &str) -> (String, serde_json::Value) {
    ("unhealthy".to_owned(), serde_json::Value::from(reason))
}

pub fn gate() -> (String, serde_json::Value) {
    unhealthy("gate")
}

pub const PATHS: [&str; 4] = ["/v1/intake", "/v1/health", "/v1/reports", "/v1/operator"];

pub fn probes() -> Vec<Vec<u8>> {
    let forged = "AWS4-HMAC-SHA256 Credential=case-made-credential/20260101/region/service/aws4_request, SignedHeaders=host;x-amz-date, Signature=00ff";
    let mut probes = Vec::new();
    for path in PATHS {
        probes.push(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").into_bytes());
        probes.push(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nX-Amz-Date: 20260101T000000Z\r\nAuthorization: {forged}\r\n\r\n")
                .into_bytes(),
        );
    }
    probes
}

pub fn client(keys: &Keys, certified: bool) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(keys.authority.clone()).expect("the authority");
    #[expect(
        deprecated,
        reason = "the cases' client runs on the listener's one provider"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("the versions")
        .with_root_certificates(roots);
    let config = if certified {
        let own = self::keys();
        let chain = rustls::pki_types::CertificateDer::from_pem_slice(own.chain_pem.as_bytes());
        let key = rustls::pki_types::PrivateKeyDer::from_pem_slice(own.key_pem.as_bytes());
        config
            .with_client_auth_cert(vec![chain.expect("a certificate")], key.expect("a key"))
            .expect("the client's certificate")
    } else {
        config.with_no_client_auth()
    };
    Arc::new(config)
}

use rustls::pki_types::pem::PemObject;

pub fn exchange(
    at: std::net::SocketAddr,
    config: &Arc<rustls::ClientConfig>,
    request: &[u8],
) -> Vec<u8> {
    let name = rustls::pki_types::ServerName::try_from("localhost").expect("a name");
    let tls = rustls::ClientConnection::new(Arc::clone(config), name).expect("a client");
    let socket = std::net::TcpStream::connect(at).expect("a connection");
    socket
        .set_read_timeout(Some(DEADLINE))
        .expect("the probe's hang guard");
    socket
        .set_write_timeout(Some(DEADLINE))
        .expect("the probe's hang guard");
    let mut stream = rustls::StreamOwned::new(tls, socket);
    while stream.conn.is_handshaking() {
        stream
            .conn
            .complete_io(&mut stream.sock)
            .expect("the handshake completes before the request");
    }
    let _ = stream.write_all(request).and_then(|()| stream.flush());
    let mut answer = Vec::new();
    let read = std::io::Read::read_to_end(&mut stream, &mut answer);
    let late = |error: &std::io::Error| {
        use std::io::ErrorKind::{TimedOut, WouldBlock};
        matches!(error.kind(), WouldBlock | TimedOut)
    };
    assert!(
        !read.as_ref().is_err_and(late),
        "the probe ran past its hang guard"
    );
    if refused(&answer) {
        read.expect("the refusal ends with the close alert");
    }
    answer
}

pub fn refused(answer: &[u8]) -> bool {
    let Some(end) = answer.windows(4).position(|window| window == b"\r\n\r\n") else {
        return false;
    };
    let (head, body) = (String::from_utf8_lossy(&answer[..end]), &answer[end + 4..]);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default().to_owned();
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map(|(_, value)| value.trim().to_owned());
    status.starts_with("HTTP/1.1 403 ") && length.as_deref() == Some("0") && body.is_empty()
}

pub fn started(line: &str) -> Option<std::net::SocketAddr> {
    let at = line.find(tod::serve::STARTED)?;
    line[at + tod::serve::STARTED.len()..].trim().parse().ok()
}

pub struct Up {
    process: Option<std::process::Child>,
    lines: Receiver<String>,
    closed: Receiver<()>,
    out: Option<std::thread::JoinHandle<Vec<String>>>,
    err: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl Up {
    pub fn start(test: &str, dir: &Path, words: &[&str], input: &str) -> Self {
        let process = command(test, "up", words)
            .env(PARENT, std::process::id().to_string())
            .current_dir(dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the child starts");
        let (send, lines) = std::sync::mpsc::channel();
        let (alive, closed) = std::sync::mpsc::channel::<()>();
        let mut up = Self {
            process: Some(process),
            lines,
            closed,
            out: None,
            err: None,
        };
        let process = up.process.as_mut().expect("the child");
        let stdout = process.stdout.take().expect("the child's output");
        let mut stderr = process.stderr.take().expect("the child's errors");
        let held = alive.clone();
        up.out = Some(std::thread::spawn(move || {
            let _alive = held;
            let mut seen = Vec::new();
            for line in std::io::BufReader::new(stdout).lines() {
                let line = line.expect("a line of the child's output");
                if started(&line).is_some() {
                    let _ = send.send(line.clone());
                }
                seen.push(line);
            }
            seen
        }));
        up.err = Some(std::thread::spawn(move || {
            let _alive = alive;
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut stderr, &mut bytes).expect("the child's errors read");
            bytes
        }));
        let process = up.process.as_mut().expect("the child");
        let stdin = process.stdin.as_mut().expect("the child's input");
        stdin
            .write_all(input.as_bytes())
            .expect("the child's key and chain");
        stdin.flush().expect("the child's input flushes");
        up
    }

    pub fn id(&self) -> u32 {
        self.process.as_ref().expect("the child").id()
    }

    pub fn address(&self) -> Option<std::net::SocketAddr> {
        let end = Instant::now() + DEADLINE;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            let line = self.lines.recv_timeout(left).ok()?;
            if let Some(address) = started(&line) {
                return Some(address);
            }
        }
    }

    pub fn running(&mut self) -> bool {
        let process = self.process.as_mut().expect("the child");
        process.try_wait().expect("the child's state").is_none()
    }

    pub fn finish(mut self) -> (std::process::ExitStatus, Vec<String>, Vec<u8>) {
        let mut process = self.process.take().expect("the child");
        drop(process.stdin.take());
        let status = reap(process, &self.closed, "up");
        let out = self.out.take().expect("the output's reader");
        let err = self.err.take().expect("the errors' reader");
        let out = out.join().expect("the output's reader ends");
        let err = err.join().expect("the errors' reader ends");
        (status, out, err)
    }
}

impl Drop for Up {
    fn drop(&mut self) {
        if let Some(mut process) = self.process.take() {
            kill_and_reap(&mut process);
        }
    }
}
