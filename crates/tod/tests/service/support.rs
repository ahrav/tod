#![allow(
    dead_code,
    reason = "each test binary takes the part of the support it needs"
)]

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io::{BufRead, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tod::operator;
use tod::serve::Tls;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Stepped, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::{Host, Stops};
use tod::stores;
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
    DeliveryKey, Event, EventKind, EventStatus, SourceId, Task, TaskState, Timestamp,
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
            .expect("a time after the epoch")
            .as_nanos();
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("{name}-{}-{nanos}-{count}", std::process::id());
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .expect("a new case directory");
        Self { dir }
    }

    pub fn at(dir: PathBuf) -> Self {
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
    let reset: Wait = Box::new(move |period| {
        steps.store(0, Ordering::SeqCst);
        wait(period)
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

pub fn gate() -> (String, serde_json::Value) {
    (
        "unhealthy".to_owned(),
        serde_json::Value::String("gate".to_owned()),
    )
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
    tod::serve::setup::source()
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

const ROLE: &str = "TOD_SERVE_ROLE";
const WORDS: &str = "TOD_SERVE_WORDS";

/// `role` returns the role and words that `spawn` passed to the child process.
pub fn role() -> Option<(String, Vec<OsString>)> {
    let role = std::env::var(ROLE).ok()?;
    let words = std::env::var(WORDS).expect("the parent names the words");
    let words: Vec<String> = serde_json::from_str(&words).expect("a list of words");
    Some((role, words.into_iter().map(OsString::from).collect()))
}

pub fn spawn(test: &str, role: &str, dir: &Path, words: &[&str]) -> Output {
    spawn_with(test, role, dir, words, &keys().text())
}

pub fn spawn_with(test: &str, role: &str, dir: &Path, words: &[&str], input: &str) -> Output {
    let mut child = command(test, role, dir, words)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts");
    let mut stdin = child.stdin.take().expect("the child's input");
    let _ = stdin.write_all(input.as_bytes());
    drop(stdin);
    child.wait_with_output().expect("the child runs")
}

pub fn command(test: &str, role: &str, dir: &Path, words: &[&str]) -> Command {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Command::new(exe);
    command
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(ROLE, role)
        .env(
            WORDS,
            serde_json::to_string(words).expect("the words encode"),
        )
        .current_dir(dir)
        .stdin(Stdio::piped());
    command
}

/// `keys()` generates the listener credentials in memory. `authority` identifies the issuer of the leaf
/// certificate in `chain_pem`.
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
    let authority_key = KeyPair::generate().expect("a key");
    let mut authority = CertificateParams::new(Vec::new()).expect("parameters");
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let authority_cert = authority
        .self_signed(&authority_key)
        .expect("the authority");
    let leaf_key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let leaf = leaf
        .signed_by(&leaf_key, &Issuer::new(authority, authority_key))
        .expect("the leaf");
    Keys {
        key_pem: leaf_key.serialize_pem(),
        chain_pem: leaf.pem() + &authority_cert.pem(),
        authority: authority_cert.der().clone(),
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
    let mut stream = rustls::StreamOwned::new(tls, socket);
    let _ = stream.write_all(request).and_then(|()| stream.flush());
    let mut answer = Vec::new();
    let _ = std::io::Read::read_to_end(&mut stream, &mut answer);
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

pub const DEADLINE: Duration = Duration::from_secs(20);

pub struct Up {
    process: std::process::Child,
    lines: std::sync::mpsc::Receiver<String>,
    out: std::thread::JoinHandle<Vec<String>>,
    err: std::thread::JoinHandle<Vec<u8>>,
}

impl Up {
    pub fn start(test: &str, dir: &Path, words: &[&str], input: &str) -> Self {
        let mut process = command(test, "up", dir, words)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the child starts");
        let stdin = process.stdin.as_mut().expect("the child's input");
        stdin
            .write_all(input.as_bytes())
            .expect("the child's key and chain");
        stdin.flush().expect("the child's input flushes");
        let stdout = process.stdout.take().expect("the child's output");
        let mut stderr = process.stderr.take().expect("the child's errors");
        let (send, lines) = std::sync::mpsc::channel();
        let out = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for line in std::io::BufReader::new(stdout).lines() {
                let line = line.expect("a line of the child's output");
                let _ = send.send(line.clone());
                seen.push(line);
            }
            seen
        });
        let err = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stderr, &mut bytes);
            bytes
        });
        Self {
            process,
            lines,
            out,
            err,
        }
    }

    pub fn address(&self) -> Option<std::net::SocketAddr> {
        loop {
            let line = self.lines.recv_timeout(DEADLINE).ok()?;
            if let Some(address) = started(&line) {
                return Some(address);
            }
        }
    }

    pub fn running(&mut self) -> bool {
        self.process
            .try_wait()
            .expect("the child's state")
            .is_none()
    }

    pub fn finish(mut self) -> (std::process::ExitStatus, Vec<String>, Vec<u8>) {
        drop(self.process.stdin.take());
        let status = self.process.wait().expect("the child ends");
        let out = self.out.join().expect("the output's reader");
        let err = self.err.join().expect("the errors' reader");
        (status, out, err)
    }
}
