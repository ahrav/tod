use std::any::Any;
use std::io::{self, BufRead, Read, Write};
use std::mem;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::{NoServerSessionStorage, ParsedCertificate, WebPkiClientVerifier};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::gate::{Admission, Gate, Refusals, refusal};
use crate::http::{self, HeadError};

/// The count of worker threads that accept on the listening socket.
pub const WORKERS: usize = 8;

/// The deadline of the handshake and the head, counted from the worker's accept.
pub const HEAD: Duration = Duration::from_secs(10);

/// The deadline of the body, counted from the worker's accept.
pub const BODY: Duration = Duration::from_secs(30);

/// The deadline of the answer's write, counted from the worker's accept.
pub const ANSWER: Duration = Duration::from_secs(40);

/// `Listener::bind` sets `PAUSE` as the receive timeout of the listening socket, so on Linux an idle `accept`
/// returns after `PAUSE` and `work` reads the stop flag. After an `accept` that fails for another cause, `work`
/// sleeps `PAUSE` before its next `accept`, which limits retries while the descriptor table is full.
pub const PAUSE: Duration = Duration::from_millis(100);

/// The greatest length in bytes of the chain's PEM text.
pub const CHAIN_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Ok,
    Accepted,
    BadRequest,
    Unavailable,
}

pub struct Answer {
    pub code: Code,
    pub body: Vec<u8>,
}

impl Answer {
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let line = match self.code {
            Code::Ok => "200 OK",
            Code::Accepted => "202 Accepted",
            Code::BadRequest => "400 Bad Request",
            Code::Unavailable => "503 Service Unavailable",
        };
        let json = "Content-Type: application/json\r\n";
        let (kind, length) = (
            if self.body.is_empty() { "" } else { json },
            self.body.len(),
        );
        let head = format!(
            "HTTP/1.1 {line}\r\nContent-Length: {length}\r\n{kind}Connection: close\r\n\r\n"
        );
        [head.as_bytes(), &self.body].concat()
    }
}

/// A handler reads at most the admitted body length.
pub type Handler = Box<dyn Fn(&Admission, &mut dyn Read) -> Answer + Send + Sync>;

/// Workers use `WorkerClock` to timestamp connection acceptance and check deadlines.
pub type WorkerClock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// A stream that the listener limits before each read and each write.
pub trait Transport: Read + Write {
    fn limit(&mut self, within: Duration) -> io::Result<()>;
}

impl Transport for TcpStream {
    fn limit(&mut self, within: Duration) -> io::Result<()> {
        self.set_read_timeout(Some(within))?;
        self.set_write_timeout(Some(within))
    }
}

/// `ListenerError` exposes only the failure category and, for bind failures, the `io::ErrorKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerError {
    Key,
    Chain,
    Anchor,
    Address,
    Bind(io::ErrorKind),
    Spawn(io::ErrorKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    Handshake,
    Deadline,
    Head(HeadError),
    Stream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Closed(Closed),
    Refused,
    Answered(Code),
}

pub struct Listener {
    tls: Arc<ServerConfig>,
    gate: Gate,
}

impl Listener {
    /// `new` parses the PEM text and turns session resumption off.
    ///
    /// # Errors
    ///
    /// [`ListenerError::Chain`] where the PEM parser refuses the chain, the chain holds no certificate, or an
    /// entry after the leaf fails to parse as a certificate. [`ListenerError::Key`] where the PEM parser or the
    /// TLS library refuses the key, the leaf fails to parse, or the private key and the leaf's public key belong
    /// to different key pairs.
    ///
    /// # Panics
    ///
    /// `new` panics when the process installs no default TLS provider and the TLS library's features enable
    /// more than one provider.
    pub fn new(key: &str, chain: &str, gate: Gate) -> Result<Self, ListenerError> {
        Self::new_on(key, chain, gate, &SystemTime::now)
    }

    /// A wired gate uses one `clock` reading to find a possible client leaf among its pins.
    ///
    /// # Errors
    ///
    /// `new_on` returns the errors of [`Listener::new`], and [`ListenerError::Anchor`] when a wired gate's
    /// reading of `clock` precedes the Unix epoch.
    ///
    /// # Panics
    ///
    /// The TLS provider requirements are the same as for [`Listener::new`].
    pub fn new_on(
        key: &str,
        chain: &str,
        gate: Gate,
        clock: &dyn Fn() -> SystemTime,
    ) -> Result<Self, ListenerError> {
        if chain.len() > CHAIN_BYTES || crate::gate::nested(chain) {
            return Err(ListenerError::Chain);
        }
        let chain = CertificateDer::pem_slice_iter(chain.as_bytes()).collect::<Result<Vec<_>, _>>();
        let chain = chain.ok().filter(|chain| !chain.is_empty());
        let chain = chain.ok_or(ListenerError::Chain)?;
        let unparsed = |cert| ParsedCertificate::try_from(cert).is_err();
        if chain.iter().skip(1).any(unparsed) {
            return Err(ListenerError::Chain);
        }
        let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| ListenerError::Key)?;
        #[expect(
            deprecated,
            reason = "the process-default provider is `ring`, the one provider that the crate's features enable"
        )]
        let builder = ServerConfig::builder();
        let builder = if gate.wired() {
            #[expect(
                deprecated,
                reason = "the process-default provider is `ring`, the one provider that the crate's features enable"
            )]
            let verifier = WebPkiClientVerifier::builder(gate.roots());
            let verifier = verifier.allow_unauthenticated().build();
            let verifier = verifier.map_err(|_| ListenerError::Anchor)?;
            let now = clock().duration_since(UNIX_EPOCH);
            let now = UnixTime::since_unix_epoch(now.map_err(|_| ListenerError::Anchor)?);
            if !gate.presentable(|pinned| verifier.verify_client_cert(pinned, &[], now)) {
                return Err(ListenerError::Anchor);
            }
            builder.with_client_cert_verifier(verifier)
        } else {
            builder.with_no_client_auth()
        };
        let single = builder.with_single_cert(chain, key);
        let mut tls = single.map_err(|_| ListenerError::Key)?;
        tls.session_storage = Arc::new(NoServerSessionStorage {});
        tls.send_tls13_tickets = 0;
        let tls = Arc::new(tls);
        Ok(Self { tls, gate })
    }

    /// `bind` binds `127.0.0.1` for an unwired gate and `address` for a wired one, at `port`, where 0 binds a
    /// port the system picks.
    ///
    /// # Errors
    ///
    /// `bind` returns [`ListenerError::Address`] when `address` falls outside all four IPv4 ranges: `127/8`,
    /// `10/8`, `172.16/12`, and `192.168/16`, and [`ListenerError::Bind`] for a bind that fails.
    pub fn bind(self, address: IpAddr, port: u16) -> Result<Bound, ListenerError> {
        let asked = match address {
            IpAddr::V4(asked) if asked.is_loopback() || asked.is_private() => asked,
            _ => return Err(ListenerError::Address),
        };
        let host = if self.gate.wired() {
            asked
        } else {
            Ipv4Addr::LOCALHOST
        };
        let failed = |error: io::Error| ListenerError::Bind(error.kind());
        let socket = TcpListener::bind((host, port)).map_err(failed)?;
        let socket = TcpStream::from(OwnedFd::from(socket));
        socket.set_read_timeout(Some(PAUSE)).map_err(failed)?;
        let socket = TcpListener::from(OwnedFd::from(socket));
        let address = socket.local_addr().map_err(failed)?;
        Ok(Bound {
            listener: self,
            socket,
            address,
        })
    }

    /// `connection` serves one request on `transport`. It uses `now` to measure elapsed time from `accepted`
    /// for every deadline.
    pub fn connection<T: Transport>(
        &self,
        transport: T,
        accepted: Instant,
        now: &dyn Fn() -> Instant,
        handler: &Handler,
    ) -> Outcome {
        let Ok(tls) = ServerConnection::new(Arc::clone(&self.tls)) else {
            return Outcome::Closed(Closed::Handshake);
        };
        let deadline = accepted + HEAD;
        let mut stream = StreamOwned::new(
            tls,
            Timed {
                transport,
                now,
                deadline,
            },
        );
        if let Err(error) = handshake(&mut stream) {
            return Outcome::Closed(closed(&error, Closed::Handshake));
        }
        let connection = self.gate.connection(stream.conn.peer_certificates());
        let head = match http::read_head(&mut stream) {
            Ok(read) => read,
            Err(HeadError::Stream(kind)) if late(kind) => return Outcome::Closed(Closed::Deadline),
            Err(error) => return Outcome::Closed(Closed::Head(error)),
        };
        if now() >= deadline {
            return Outcome::Closed(Closed::Deadline);
        }
        let (bytes, outcome) = match self.gate.admit(connection, &head) {
            Err(cause) => (refusal(cause, connection).to_vec(), Outcome::Refused),
            Ok(admission) => {
                stream.sock.deadline = accepted + BODY;
                let take = (&mut stream).take(admission.length());
                let mut body = Body { take, late: false };
                let answer = handler(&admission, &mut body);
                if body.late {
                    return Outcome::Closed(Closed::Deadline);
                }
                (answer.bytes(), Outcome::Answered(answer.code))
            }
        };
        stream.sock.deadline = accepted + ANSWER;
        let sent = send(&mut stream, &bytes);
        sent.map_or_else(
            |error| Outcome::Closed(closed(&error, Closed::Stream)),
            |()| outcome,
        )
    }
}

pub struct Bound {
    listener: Listener,
    socket: TcpListener,
    address: SocketAddr,
}

impl Bound {
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    #[must_use]
    pub fn wired(&self) -> bool {
        self.listener.gate.wired()
    }

    /// `refusals` returns a handle to the gate's refusal counts.
    #[must_use]
    pub fn refusals(&self) -> Refusals {
        self.listener.gate.refusals()
    }

    /// `serve` starts [`WORKERS`] threads that accept on the bound socket. Workers use the system's monotonic
    /// clock to timestamp acceptance and check deadlines.
    ///
    /// # Errors
    ///
    /// `serve` propagates errors from [`Bound::serve_on`].
    pub fn serve(self, handler: Handler) -> Result<Serving, ListenerError> {
        self.serve_on(handler, Arc::new(Instant::now))
    }

    /// `serve_on` starts workers as `serve` does. Workers use `clock` to timestamp acceptance and check
    /// deadlines.
    ///
    /// # Errors
    ///
    /// `serve_on` holds the lock of `Shared::stop` while it spawns, so each worker waits in `Shared::stop`
    /// before its first `accept`. If a worker fails to spawn, `serve_on` sets the flag to `true`, the workers
    /// already started exit `work` at the first stop check, dropping the `Serving` joins them, and `serve_on`
    /// returns [`ListenerError::Spawn`].
    pub fn serve_on(self, handler: Handler, clock: WorkerClock) -> Result<Serving, ListenerError> {
        let shared = Arc::new(Shared {
            bound: self,
            handler,
            stop: Mutex::new(false),
            clock,
        });
        let mut serving = Serving {
            shared,
            workers: Vec::with_capacity(WORKERS),
            owner: std::marker::PhantomData,
        };
        let mut stop = serving.shared.stop();
        for _ in 0..WORKERS {
            let shared = Arc::clone(&serving.shared);
            let worker = thread::Builder::new().spawn(move || work(&shared));
            *stop = worker.is_err();
            let failed = |error: io::Error| ListenerError::Spawn(error.kind());
            serving.workers.push(worker.map_err(failed)?);
        }
        drop(stop);
        Ok(serving)
    }
}

/// Dropping a `Serving` sets the stop flag to `true` and joins every worker. An idle worker returns when its
/// `accept` ends at the socket's receive timeout of `PAUSE`. A worker inside `Listener::connection` returns
/// when that call returns, under the connection's own deadlines. The listening socket closes when the last
/// worker has returned and the `Serving` is dropped.
///
/// Only the thread that creates a `Serving` can drop it to stop its workers.
///
/// ```compile_fail
/// fn sent<T: Send>() {}
/// sent::<tod_listener_https::Serving>();
/// ```
///
/// ```
/// fn sent<T: Send>() {}
/// sent::<tod_listener_https::Bound>();
/// ```
#[must_use = "dropping the `Serving` stops its workers"]
pub struct Serving {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    owner: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl Drop for Serving {
    fn drop(&mut self) {
        *self.shared.stop() = true;
        for worker in self.workers.drain(..) {
            if let Err(payload) = worker.join() {
                discard(payload);
            }
        }
    }
}

struct Shared {
    bound: Bound,
    handler: Handler,
    stop: Mutex<bool>,
    clock: WorkerClock,
}

impl Shared {
    fn stop(&self) -> MutexGuard<'_, bool> {
        self.stop.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `work` closes a connection that `accept` returns after the stop flag is set.
fn work(shared: &Shared) {
    while !*shared.stop() {
        let accepted = shared.bound.socket.accept();
        if *shared.stop() {
            return;
        }
        let stream = match accepted {
            Ok((stream, _)) => stream,
            Err(error) if late(error.kind()) => continue,
            Err(_) => {
                thread::sleep(PAUSE);
                continue;
            }
        };
        let (listener, now) = (&shared.bound.listener, &*shared.clock);
        let serve = || listener.connection(stream, now(), now, &shared.handler);
        if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(serve)) {
            discard(payload);
        }
    }
}

fn discard(payload: Box<dyn Any + Send>) {
    if payload.is::<String>() || payload.is::<&'static str>() {
        drop(payload);
    } else {
        mem::forget(payload);
    }
}

struct Timed<'a, T> {
    transport: T,
    now: &'a dyn Fn() -> Instant,
    deadline: Instant,
}

impl<T: Transport> Timed<'_, T> {
    fn limit(&mut self) -> io::Result<()> {
        let left = self.deadline.saturating_duration_since((self.now)());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.transport.limit(left)
    }
}

impl<T: Transport> Read for Timed<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.limit()?;
        self.transport.read(buf)
    }
}

impl<T: Transport> Write for Timed<'_, T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = loop {
            self.limit()?;
            match self.transport.write(buf) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                ended => break ended?,
            }
        };
        if written == 0 && !buf.is_empty() {
            return Err(io::ErrorKind::WriteZero.into());
        }
        Ok(written)
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        let joined: Vec<u8> = bufs.iter().flat_map(|buf| buf.iter().copied()).collect();
        self.write(&joined)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.limit()?;
        self.transport.flush()
    }
}

type Stream<'a, T> = StreamOwned<ServerConnection, Timed<'a, T>>;

fn handshake<T: Transport>(stream: &mut Stream<'_, T>) -> io::Result<()> {
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock)?;
    }
    Ok(())
}

/// `send` uses the transport in write-only mode.
fn send<T: Transport>(stream: &mut Stream<'_, T>, bytes: &[u8]) -> io::Result<()> {
    let mut left = bytes;
    while !left.is_empty() {
        let taken = stream.conn.writer().write(left)?;
        left = &left[taken..];
        drain(stream)?;
    }
    stream.conn.send_close_notify();
    let _ = drain(stream);
    Ok(())
}

fn drain<T: Transport>(stream: &mut Stream<'_, T>) -> io::Result<()> {
    while stream.conn.wants_write() {
        stream.conn.write_tls(&mut stream.sock)?;
    }
    stream.sock.flush()
}

/// `Body::read` returns `TimedOut` if the deadline has arrived when a nonempty buffer requests remaining body
/// bytes or when the underlying read returns bytes.
struct Body<'s, 'a, T: Transport> {
    take: io::Take<&'s mut Stream<'a, T>>,
    late: bool,
}

impl<T: Transport> Read for Body<'_, '_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let wanted = !buf.is_empty() && self.take.limit() > 0;
        if !wanted {
            return Ok(0);
        }
        let (now, deadline) = {
            let timed = &self.take.get_ref().sock;
            (timed.now, timed.deadline)
        };
        if now() >= deadline {
            self.late = true;
            return Err(io::ErrorKind::TimedOut.into());
        }
        let filled = self.take.fill_buf();
        let passed = now() >= deadline;
        let held = match filled {
            Err(error) if late(error.kind()) => {
                self.late = true;
                return Err(error);
            }
            Ok(_) | Err(_) if passed => {
                self.late = true;
                return Err(io::ErrorKind::TimedOut.into());
            }
            Err(error) => return Err(error),
            Ok(held) => held,
        };
        if held.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let taken = held.len().min(buf.len());
        buf[..taken].copy_from_slice(&held[..taken]);
        self.take.consume(taken);
        Ok(taken)
    }
}

fn late(kind: io::ErrorKind) -> bool {
    matches!(kind, io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
}

fn closed(error: &io::Error, otherwise: Closed) -> Closed {
    if late(error.kind()) {
        Closed::Deadline
    } else {
        otherwise
    }
}
