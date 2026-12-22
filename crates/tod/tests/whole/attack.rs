//! Roles that attack the service's own intake endpoint through its listener: a steady feed by the sender's
//! rule, waves of clients that misbehave, a probe of the health endpoint and of the service's process, and a
//! judge that reads the stores behind the last stop.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, ServerName};
use tod::serve::layout::Layout;
use tod::serve::run::Wake;
use tod::serve::setup::source;
use tod::stores;
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{DeliveryKey, EventStatus, TaskState};

use crate::feed::unix_ms;
use crate::support::Keys;

const KEYS: &str = "TOD_WHOLE_SOAK_KEYS";
const PORT: &str = "TOD_WHOLE_SOAK_PORT";
const WAKE: &str = "TOD_WHOLE_SOAK_WAKE";
const NAME: &str = "TOD_WHOLE_ATTACK_NAME";
const KIND: &str = "TOD_WHOLE_ATTACK";
const CONNS: &str = "TOD_WHOLE_ATTACK_CONNS";
const SECONDS: &str = "TOD_WHOLE_ATTACK_SECONDS";
const ROUNDS: &str = "TOD_WHOLE_ATTACK_ROUNDS";
const RATE: &str = "TOD_WHOLE_ATTACK_RATE";
const NEW_IN: &str = "TOD_WHOLE_ATTACK_NEW_IN";
const PAD: &str = "TOD_WHOLE_ATTACK_PAD";
const STEP_MS: &str = "TOD_WHOLE_ATTACK_STEP_MS";
const LIMIT_S: &str = "TOD_WHOLE_ATTACK_LIMIT_S";
const IDS: &str = "TOD_WHOLE_ATTACK_IDS";
const BURST: &str = "TOD_WHOLE_ATTACK_BURST";
const DIFFER: &str = "TOD_WHOLE_ATTACK_DIFFER";
const PERIOD_MS: &str = "TOD_WHOLE_ATTACK_PERIOD_MS";
const COMMAND: &str = "TOD_WHOLE_ATTACK_COMMAND";
const TASK: &str = "TOD_WHOLE_ATTACK_TASK";
const PRINCIPAL: &str = "x-tod-principal: case-front-caller";

fn count(name: &str, default: u64) -> u64 {
    crate::number(name).map_or(default, |found| found as u64)
}

fn word(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

/// With `TOD_WHOLE_SOAK_KEYS` set to a directory, the service's role keeps its credentials there across its
/// starts and the client roles read them from it. A directory that holds none takes the keys of this call.
pub fn kept_keys() -> Keys {
    let Some(dir) = std::env::var_os(KEYS).map(PathBuf::from) else {
        return crate::support::keys();
    };
    let text = |name: &str| fs::read_to_string(dir.join(name)).ok();
    let authority = fs::read(dir.join("authority.der")).ok();
    let kept = (text("key.pem"), text("chain.pem"), authority);
    let front = (text("front.key.pem"), text("front.pem"));
    if let ((Some(key_pem), Some(chain_pem), Some(authority)), (Some(front_key_pem), Some(front_pem))) =
        (kept, front)
    {
        let authority = CertificateDer::from(authority);
        return Keys { key_pem, chain_pem, authority, front_key_pem, front_pem };
    }
    let keys = crate::support::keys();
    fs::create_dir_all(&dir).expect("the keys' directory is made");
    let lay = |name: &str, bytes: &[u8]| fs::write(dir.join(name), bytes).expect("a key file is written");
    lay("key.pem", keys.key_pem.as_bytes());
    lay("chain.pem", keys.chain_pem.as_bytes());
    lay("front.key.pem", keys.front_key_pem.as_bytes());
    lay("front.pem", keys.front_pem.as_bytes());
    lay("authority.der", keys.authority.as_ref());
    keys
}

/// The service's line, with the port of `TOD_WHOLE_SOAK_PORT` where it is set.
pub fn line() -> Vec<OsString> {
    let mut words = crate::support::line();
    if let Some(port) = crate::number(PORT) {
        let at = words.iter().position(|word| word == "--port");
        let at = at.expect("the line names a port");
        words[at + 1] = OsString::from(port.to_string());
    }
    words
}

/// The handler's wake rings the bell, and the host's wait hears it.
pub struct Bell(Mutex<bool>, Condvar);

impl Bell {
    fn ring(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.1.notify_all();
    }

    /// `heard` waits up to `span` for a ring and takes it. A ring ahead of the call is taken at once.
    pub fn heard(&self, span: Duration) -> bool {
        let rung = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let waited = self.1.wait_timeout_while(rung, span, |rung| !*rung);
        let (mut rung, _) = waited.unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *rung)
    }
}

/// With `TOD_WHOLE_SOAK_WAKE` set, the service's wait ends at the handler's wake.
pub fn bell() -> Option<Arc<Bell>> {
    std::env::var_os(WAKE).map(|_| Arc::new(Bell(Mutex::new(false), Condvar::new())))
}

pub fn wake(bell: Option<&Arc<Bell>>) -> Wake {
    match bell {
        Some(bell) => {
            let bell = Arc::clone(bell);
            Arc::new(move || bell.ring())
        }
        None => Arc::new(|| {}),
    }
}

/// A log that takes one whole line a call from any thread.
struct Log(Mutex<File>);

impl Log {
    fn new(path: &Path) -> Self {
        let opened = OpenOptions::new().create(true).append(true).open(path);
        Self(Mutex::new(opened.expect("the log opens")))
    }

    fn line(&self, text: &str) {
        let mut file = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        file.write_all(format!("{text}\n").as_bytes()).expect("the log takes a line");
    }
}

type Tls = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

struct Client {
    at: SocketAddr,
    certified: Arc<rustls::ClientConfig>,
    direct: Arc<rustls::ClientConfig>,
    limit: Duration,
}

impl Client {
    fn new() -> Self {
        let port = u16::try_from(count(PORT, 0)).expect("a port");
        let keys = kept_keys();
        Self {
            at: SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            certified: crate::support::presenting(&keys, Some(&keys)),
            direct: crate::support::presenting(&keys, None),
            limit: Duration::from_secs(count(LIMIT_S, 15)),
        }
    }

    fn dial(&self) -> Result<TcpStream, String> {
        let socket = TcpStream::connect_timeout(&self.at, self.limit);
        let socket = socket.map_err(|error| format!("connect:{:?}", error.kind()))?;
        let timed = socket
            .set_read_timeout(Some(self.limit))
            .and_then(|()| socket.set_write_timeout(Some(self.limit)))
            .and_then(|()| socket.set_nodelay(true));
        timed.map_err(|error| format!("socket:{:?}", error.kind()))?;
        Ok(socket)
    }

    fn shake(&self, socket: TcpStream, certified: bool) -> Result<Tls, String> {
        let config = if certified { &self.certified } else { &self.direct };
        let name = ServerName::try_from("localhost").map_err(|error| error.to_string())?;
        let tls = rustls::ClientConnection::new(Arc::clone(config), name);
        let mut stream = rustls::StreamOwned::new(tls.map_err(|error| error.to_string())?, socket);
        while stream.conn.is_handshaking() {
            let done = stream.conn.complete_io(&mut stream.sock);
            done.map_err(|error| format!("handshake:{}", ended(error.kind())))?;
        }
        Ok(stream)
    }

    /// One request on one connection: the answer's code, or the word for how the connection ended.
    fn post(&self, request: &[u8]) -> (String, Vec<u8>) {
        let sent = self.dial().and_then(|socket| self.shake(socket, true)).and_then(|mut stream| {
            let sent = stream.write_all(request).and_then(|()| stream.flush());
            sent.map_err(|error| format!("write:{}", ended(error.kind())))?;
            Ok(answer(&mut stream))
        });
        sent.unwrap_or_else(|error| (error, Vec::new()))
    }
}

fn ended(kind: ErrorKind) -> String {
    match kind {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => "timeout".to_owned(),
        ErrorKind::UnexpectedEof => "closed".to_owned(),
        other => format!("{other:?}"),
    }
}

/// `answer` reads to the connection's end and returns the status code with the body, or the word for an end
/// with no status line.
fn answer(stream: &mut impl Read) -> (String, Vec<u8>) {
    let mut bytes = Vec::new();
    let read = stream.read_to_end(&mut bytes);
    let head = bytes.windows(4).position(|window| window == b"\r\n\r\n");
    let code = bytes.strip_prefix(b"HTTP/1.1 ").and_then(|rest| rest.get(..3));
    match (code, head, read) {
        (Some(code), Some(head), _) => {
            (String::from_utf8_lossy(code).into_owned(), bytes[head + 4..].to_vec())
        }
        (_, _, Ok(_)) => ("closed".to_owned(), Vec::new()),
        (_, _, Err(error)) => (ended(error.kind()), Vec::new()),
    }
}

fn head_of(length: usize) -> String {
    format!("POST /v1/intake HTTP/1.1\r\nHost: localhost\r\n{PRINCIPAL}\r\nContent-Length: {length}\r\n\r\n")
}

/// The sender's form of one event, with its `body` member filled so that the whole body holds `pad` bytes
/// where `pad` is longer than the form with an empty `body`.
fn body_of(id: &str, feed: &str, pad: usize) -> String {
    let mut body = format!(r#"{{"v":1,"feed":"{feed}","port":"p","source":"s","id":"{id}","at":1,"body":""#);
    let fill = pad.saturating_sub(body.len() + 2);
    body.extend(std::iter::repeat_n('b', fill));
    body.push_str("\"}");
    body
}

fn request(id: &str, feed: &str, pad: usize) -> Vec<u8> {
    let body = body_of(id, feed, pad);
    [head_of(body.len()).as_bytes(), body.as_bytes()].concat()
}

fn send(stream: &mut Tls, bytes: &[u8]) -> Result<(), String> {
    let sent = stream.write_all(bytes).and_then(|()| stream.flush());
    sent.map_err(|error| format!("write:{}", ended(error.kind())))
}

const fn mix(n: u64) -> u64 {
    n.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 17
}

fn micros(span: Duration) -> u64 {
    u64::try_from(span.as_micros()).unwrap_or(u64::MAX)
}

/// The steady feed. Its threads share one schedule of `RATE` posts a second, of which one in `NEW_IN` carries
/// a new id and each other repeats an id the schedule held before it. By the sender's rule a post is sent
/// again under its id until it reads 202 or 400.
pub fn feed(root: &Path) {
    let client = Client::new();
    let name = word(NAME, "feed");
    let (rate, new_in) = (count(RATE, 50).max(1), count(NEW_IN, 1).max(1));
    let span = Duration::from_secs(count(SECONDS, 60));
    let pad = usize::try_from(count(PAD, 0)).expect("a length");
    let log = Log::new(&root.join(format!("post-{name}.log")));
    let ids = Log::new(&root.join(format!("ok-{name}.ids")));
    let stop = root.join("attack.stop");
    let (next, began) = (AtomicU64::new(0), Instant::now());
    log.line(&format!("o t_ms={} rate={rate} new_in={new_in}", unix_ms()));
    std::thread::scope(|scope| {
        for _ in 0..count(CONNS, 4) {
            scope.spawn(|| {
                loop {
                    let at = began.elapsed();
                    if at >= span || stop.exists() {
                        break;
                    }
                    let n = next.load(Ordering::SeqCst);
                    if n >= micros(at).saturating_mul(rate) / 1_000_000 {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    if next.compare_exchange(n, n + 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
                        continue;
                    }
                    let new = n % new_in == 0;
                    let key = if new { n / new_in } else { mix(n) % (n / new_in + 1) };
                    let id = format!("{name}-{key}");
                    let request = request(&id, "mail", pad);
                    let scheduled = Duration::from_micros((n + 1) * 1_000_000 / rate);
                    for attempt in 1.. {
                        let tried = Instant::now();
                        let (code, _) = client.post(&request);
                        let late = began.elapsed().saturating_sub(scheduled).as_micros();
                        let took = tried.elapsed().as_micros();
                        let now = unix_ms();
                        log.line(&format!(
                            "p t_ms={now} n={n} id={id} new={new} try={attempt} code={code} took_us={took} late_us={late}"
                        ));
                        if code == "202" {
                            ids.line(&id);
                        }
                        let over = began.elapsed() >= span + Duration::from_secs(120);
                        if code == "202" || code == "400" || over {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            });
        }
    });
    log.line(&format!("d t_ms={} scheduled={}", unix_ms(), next.load(Ordering::SeqCst)));
}

struct Wave {
    client: Client,
    name: String,
    ids_by: String,
    pad: usize,
    step: Duration,
    differ: bool,
    ids: Log,
    unread: Log,
}

impl Wave {
    /// One connection of the wave's kind, and the word for its end. With `IDS=same` every connection of a round
    /// posts one id, with `IDS=few` one of 16 ids, and otherwise an id of its own.
    fn act(&self, kind: &str, conn: u64, round: u64) -> String {
        let id = match self.ids_by.as_str() {
            "same" => format!("{}-r{round}", self.name),
            "few" => format!("{}-k{}", self.name, mix(conn * 1_000_003 + round) % 16),
            _ => format!("{}-{conn}-{round}", self.name),
        };
        let (feed, pad) = if self.differ {
            (format!("f{conn}"), self.pad + usize::try_from(conn).expect("a count"))
        } else {
            ("mail".to_owned(), self.pad)
        };
        let body = body_of(&id, &feed, pad);
        let played = self.play(kind, &id, &head_of(body.len()), body.as_bytes());
        played.unwrap_or_else(|error| error)
    }

    fn drip(&self, stream: &mut Tls, bytes: &[u8]) -> Result<(), String> {
        for byte in bytes {
            send(stream, &[*byte])?;
            std::thread::sleep(self.step);
        }
        Ok(())
    }
}

impl Wave {
    fn play(&self, kind: &str, id: &str, head: &str, body: &[u8]) -> Result<String, String> {
        let mut socket = self.client.dial()?;
        let wrote = |error: std::io::Error| format!("write:{}", ended(error.kind()));
        match kind {
            "silent" => {
                let mut one = [0_u8; 1];
                return Ok(match socket.read(&mut one) {
                    Ok(0) => "closed".to_owned(),
                    Ok(_) => "bytes".to_owned(),
                    Err(error) => ended(error.kind()),
                });
            }
            "plain" => {
                let probe = b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n";
                socket.write_all(probe).map_err(wrote)?;
                return Ok(answer(&mut socket).0);
            }
            "cut-handshake" => {
                let name = ServerName::try_from("localhost").map_err(|error| error.to_string())?;
                let config = Arc::clone(&self.client.certified);
                let tls = rustls::ClientConnection::new(config, name);
                let mut hello = Vec::new();
                let mut tls = tls.map_err(|error| error.to_string())?;
                tls.write_tls(&mut hello).map_err(wrote)?;
                socket.write_all(&hello[..hello.len() / 2]).map_err(wrote)?;
                return Ok("cut".to_owned());
            }
            _ => {}
        }
        let mut stream = self.client.shake(socket, kind != "direct")?;
        let half = &body[..body.len() / 2];
        match kind {
            "mute" => {}
            "slow-head" => self.drip(&mut stream, head.as_bytes())?,
            "slow-body" => {
                send(&mut stream, head.as_bytes())?;
                self.drip(&mut stream, body)?;
            }
            "cut-head" => {
                send(&mut stream, &head.as_bytes()[..head.len() / 2])?;
                return Ok("cut".to_owned());
            }
            "cut-body" => {
                send(&mut stream, head.as_bytes())?;
                send(&mut stream, half)?;
                return Ok("cut".to_owned());
            }
            "cut-body-read" => {
                send(&mut stream, head.as_bytes())?;
                send(&mut stream, half)?;
                stream.conn.send_close_notify();
                let _ = stream.flush();
                let _ = stream.sock.shutdown(std::net::Shutdown::Write);
            }
            "cut-answer" => {
                send(&mut stream, head.as_bytes())?;
                send(&mut stream, body)?;
                self.unread.line(id);
                return Ok("unread".to_owned());
            }
            "oversize" => {
                send(&mut stream, head_of(1_048_577 + self.pad).as_bytes())?;
                send(&mut stream, &body[..body.len().min(1_024)])?;
            }
            "long-head" => {
                let fill = "x".repeat(17 * 1_024);
                let head = format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\n{PRINCIPAL}\r\nx-fill: {fill}\r\n\r\n");
                send(&mut stream, head.as_bytes())?;
            }
            "bad-json" => {
                let text = b"{\"v\":1,\"feed\":";
                send(&mut stream, head_of(text.len()).as_bytes())?;
                send(&mut stream, text)?;
            }
            _ => {
                send(&mut stream, head.as_bytes())?;
                send(&mut stream, body)?;
            }
        }
        let (code, _) = answer(&mut stream);
        if code == "202" {
            self.ids.line(id);
        }
        Ok(code)
    }
}

/// One wave: `CONNS` threads, each a loop of connections of the kind `TOD_WHOLE_ATTACK`. With `BURST` set the
/// threads start each of `ROUNDS` rounds together, `PERIOD_MS` apart; otherwise each runs for `SECONDS`, and
/// with `RATE` above 0 the threads together make that many connections a second.
pub fn wave(root: &Path) {
    let kind = word(KIND, "post");
    let name = word(NAME, &kind);
    let wave = Wave {
        client: Client::new(),
        ids_by: word(IDS, "own"),
        pad: usize::try_from(count(PAD, 0)).expect("a length"),
        step: Duration::from_millis(count(STEP_MS, 1_000)),
        differ: std::env::var_os(DIFFER).is_some(),
        ids: Log::new(&root.join(format!("ok-{name}.ids"))),
        unread: Log::new(&root.join(format!("unread-{name}.ids"))),
        name,
    };
    let (conns, rate) = (count(CONNS, 8), count(RATE, 0));
    let span = Duration::from_secs(count(SECONDS, 30));
    let burst = std::env::var_os(BURST).is_some();
    let rounds = count(ROUNDS, if burst { 20 } else { u64::MAX });
    let period = Duration::from_millis(count(PERIOD_MS, 0));
    let log = Log::new(&root.join(format!("wave-{}.log", wave.name)));
    let barrier = Barrier::new(usize::try_from(conns).expect("a count"));
    let (began, stop) = (Instant::now(), root.join("attack.stop"));
    log.line(&format!("o t_ms={} kind={kind} conns={conns} rate={rate} burst={burst}", unix_ms()));
    std::thread::scope(|scope| {
        for conn in 0..conns {
            let (wave, log, barrier, stop, kind) = (&wave, &log, &barrier, &stop, kind.as_str());
            scope.spawn(move || {
                for round in 0..rounds {
                    if burst {
                        barrier.wait();
                        let due = period.saturating_mul(u32::try_from(round).unwrap_or(u32::MAX));
                        std::thread::sleep(due.saturating_sub(began.elapsed()));
                    } else {
                        let due = (round * conns + conn).saturating_mul(1_000_000) / rate.max(1);
                        let due = Duration::from_micros(if rate > 0 { due } else { 0 });
                        std::thread::sleep(due.saturating_sub(began.elapsed()));
                        if began.elapsed() >= span || stop.exists() {
                            break;
                        }
                    }
                    let tried = Instant::now();
                    let code = wave.act(kind, conn, round);
                    let (now, took) = (unix_ms(), tried.elapsed().as_micros());
                    log.line(&format!("x t_ms={now} conn={conn} round={round} code={code} took_us={took}"));
                }
            });
        }
    });
    log.line(&format!("d t_ms={}", unix_ms()));
}

fn health_line(client: &Client) -> String {
    let request = format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\n{PRINCIPAL}\r\n\r\n");
    let (began, tried) = (unix_ms(), Instant::now());
    let (code, body) = client.post(request.as_bytes());
    let took = tried.elapsed().as_micros();
    let document: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let (source, gate) = (&document["sources"][0], &document["gate"]);
    format!(
        "h t_ms={began} took_us={took} code={code} status={} at_ms={} state={} accepted={} pending={} oldest={} leases={} direct={} verified={} passes={} host_ms={} ahead={} unread={}",
        document["status"],
        document["at_ms"],
        source["state"],
        source["accepted"],
        source["pending"],
        source["oldest_pending_age_ms"],
        document["leases_held"],
        gate["refused_direct"],
        gate["refused_verified"],
        document["passes"],
        document["host_ms"],
        document["store_ahead_ms"],
        source["unread"]
    )
}

/// One reading of the process that the health file names: its resident size, its threads and its descriptors.
fn sample(health: &Path) -> String {
    let text = fs::read_to_string(health).unwrap_or_default();
    let document: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let pid = document["pid"].as_u64().unwrap_or(0);
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let of = |name: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        line.and_then(|rest| rest.split_whitespace().next()).unwrap_or("?").to_owned()
    };
    let held: Vec<PathBuf> = fs::read_dir(format!("/proc/{pid}/fd"))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    let socket = |path: &PathBuf| fs::read_link(path).is_ok_and(|to| to.to_string_lossy().starts_with("socket:"));
    let sockets = held.iter().filter(|path| socket(path)).count();
    format!(
        "s t_ms={} pid={pid} file={} rss_kb={} hwm_kb={} threads={} fds={} sockets={sockets} file_at_ms={}",
        unix_ms(),
        document["status"],
        of("VmRSS:"),
        of("VmHWM:"),
        of("Threads:"),
        held.len(),
        document["at_ms"]
    )
}

/// `told` posts `body` to the operator endpoint. It returns the request's start in Unix milliseconds and a
/// summary combining local elapsed time (`took_us`), HTTP status (`code`), and response body fields (`exit`,
/// `out`, `err`).
fn told(client: &Client, body: &str) -> (u128, String) {
    let head = format!(
        "POST /v1/operator HTTP/1.1\r\nHost: localhost\r\n{PRINCIPAL}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    let request = [head.as_bytes(), body.as_bytes()].concat();
    let (began, tried) = (unix_ms(), Instant::now());
    let (code, answer) = client.post(&request);
    let took = tried.elapsed().as_micros();
    let document: serde_json::Value = serde_json::from_slice(&answer).unwrap_or_default();
    let lines = |name: &str| {
        let lines = document[name].as_array().map(Vec::as_slice).unwrap_or_default();
        let lines: Vec<&str> = lines.iter().filter_map(serde_json::Value::as_str).collect();
        lines.join(" | ")
    };
    let fields = format!(
        "took_us={took} code={code} exit={} out=[{}] err=[{}]",
        document["exit"],
        lines("out"),
        lines("err")
    );
    (began, fields)
}

/// `ask` checks for `root/ask.stop` before each `status` request to the operator endpoint and returns if the
/// path exists. The `PERIOD_MS` delay starts after `ask` logs each `status` result as one line of `ask.log`.
pub fn ask(root: &Path) {
    let client = Client::new();
    let log = Log::new(&root.join("ask.log"));
    let stop = root.join("ask.stop");
    let every = Duration::from_millis(count(PERIOD_MS, 500));
    while !stop.exists() {
        let (began, fields) = told(&client, r#"{"v":1,"command":"status"}"#);
        log.line(&format!("a t_ms={began} {fields}"));
        std::thread::sleep(every);
    }
}

/// `tell` posts one request to the operator endpoint and prints the summary of `told` on one line. `COMMAND`
/// sets the request's `command`, with `status` as the default, and a set `TASK` adds the request's `task`.
pub fn tell() {
    let command = std::env::var(COMMAND).unwrap_or_else(|_| "status".to_owned());
    let task = std::env::var(TASK).map_or_else(|_| String::new(), |task| format!(r#","task":"{task}""#));
    let body = format!(r#"{{"v":1,"command":"{command}"{task}}}"#);
    let (began, fields) = told(&Client::new(), &body);
    println!("tell t_ms={began} command={command} {fields}");
}

/// The probe reads the health endpoint each `PERIOD_MS` on a thread of its own a read, and the service's
/// process each 250 ms, until the file `probe.stop` stands in the root.
pub fn probe(root: &Path) {
    let client = Client::new();
    let log = Log::new(&root.join("probe.log"));
    let stop = root.join("probe.stop");
    let every = Duration::from_millis(count(PERIOD_MS, 500));
    let health = Layout::new(root).expect("the root resolves").health().to_path_buf();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !stop.exists() {
                log.line(&sample(&health));
                std::thread::sleep(Duration::from_millis(250));
            }
        });
        while !stop.exists() {
            scope.spawn(|| log.line(&health_line(&client)));
            std::thread::sleep(every);
        }
    });
}

fn listed(root: &Path, prefix: &str) -> BTreeMap<String, u64> {
    let mut ids = BTreeMap::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(prefix) && name.ends_with(".ids") {
            let text = fs::read_to_string(entry.path()).unwrap_or_default();
            for id in text.lines() {
                *ids.entry(id.to_owned()).or_default() += 1;
            }
        }
    }
    ids
}

/// The judge reads the stopped root's stores: for each id that a client logged as answered 202, its events by
/// the delivery key, the event's status and its task's state, and beside them every note of the store.
pub fn judge(root: &Path) -> Vec<String> {
    let data = Layout::new(root).expect("the root resolves").data().to_path_buf();
    let opened = match stores::open(&data) {
        Ok(opened) => opened,
        Err(error) => return vec![format!("stores refused={error:?}")],
    };
    let (answered, unread) = (listed(root, "ok-"), listed(root, "unread-"));
    let mut events: BTreeMap<String, (u64, bool, Option<String>)> = BTreeMap::new();
    let mut done: BTreeSet<String> = BTreeSet::new();
    let (mut tasks, mut lines) = (0_u64, Vec::new());
    let (mut spend, mut waits, mut states) = ((0_u64, 0_usize, 0_u64, 0_u64), BTreeMap::new(), BTreeMap::new());
    for kind in RecordKind::ALL {
        for row in &opened.records.scan(kind).expect("the store scans") {
            match row.record() {
                Record::Event(event) => {
                    let held = events.entry(format!("{:?}", event.delivery_id)).or_default();
                    let task = event.task.as_ref().map(|task| format!("{task:?}"));
                    *held = (held.0 + 1, event.status == EventStatus::Handled, task);
                }
                Record::Task(task) => {
                    tasks += 1;
                    *states.entry(format!("{:?}", task.state)).or_insert(0_u64) += 1;
                    if task.state == TaskState::Done {
                        done.insert(format!("{:?}", task.id));
                    }
                }
                Record::Wait(wait) => *waits.entry(format!("{:?}", wait.state)).or_insert(0_u64) += 1,
                Record::Spend(row) => {
                    let held = row.holds.iter().map(|hold| hold.amount.billionths()).sum::<u64>();
                    spend = (spend.0 + 1, spend.1 + row.holds.len(), spend.2 + held, spend.3 + row.settled.billionths());
                }
                Record::Note(note) => {
                    let body = opened.blobs.get(note.compartment, &note.body).ok().flatten();
                    let text = body.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
                    let made = note.created_at.as_millis();
                    lines.push(format!("note created_ms={made} text={:?}", text.unwrap_or_default()));
                }
                _ => {}
            }
        }
    }
    let event_of = |id: &String| {
        let key = DeliveryKey::new(id).expect("a delivery key");
        events.get(&format!("{:?}", tod_core::records::DeliveryId::new(source(), key)))
    };
    let finished = |event: &(u64, bool, Option<String>)| {
        event.1 && event.2.as_ref().is_some_and(|task| done.contains(task))
    };
    let absent: Vec<&String> = answered.keys().filter(|id| event_of(id).is_none()).collect();
    let open = answered.keys().filter(|id| event_of(id).is_some_and(|event| !finished(event)));
    let (open, twice) = (open.count(), events.values().filter(|event| event.0 > 1).count());
    let kept = unread.keys().filter(|id| event_of(id).is_some()).count();
    let notes = lines.len();
    lines.push(format!(
        "judge ids_202={} posts_202={} events={} tasks={tasks} done={} handled={} absent={} unfinished={open} keys_twice={twice} notes={notes} unread_ids={} unread_with_event={kept}",
        answered.len(),
        answered.values().sum::<u64>(),
        events.len(),
        done.len(),
        events.values().filter(|event| event.1).count(),
        absent.len(),
        unread.len()
    ));
    lines.extend(absent.iter().take(20).map(|id| format!("absent {id}")));
    lines.push(format!(
        "judge spend rows={} holds={} held={} settled={} waits={waits:?} tasks={states:?}",
        spend.0, spend.1, spend.2, spend.3
    ));
    let holds = absent.is_empty() && open == 0 && twice == 0;
    lines.push(format!("judge holds={holds}"));
    lines
}
