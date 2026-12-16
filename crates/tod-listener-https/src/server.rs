use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::NoServerSessionStorage;
use rustls::{ServerConfig, ServerConnection};

use crate::gate::{Admission, Connection, Gate, Refused, refusal};
use crate::http::{self, HeadError};

/// The count of worker threads that accept on the listening socket.
pub const WORKERS: usize = 8;

/// The deadline of the handshake and the head, counted from the worker's accept.
pub const HEAD: Duration = Duration::from_secs(10);

/// The deadline of the body, counted from the worker's accept.
pub const BODY: Duration = Duration::from_secs(30);

/// The deadline of the answer's write, counted from the worker's accept.
pub const ANSWER: Duration = Duration::from_secs(40);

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

/// A stream that the listener bounds before each read and each write.
pub trait Transport: Read + Write {
    fn bound(&mut self, within: Duration) -> io::Result<()>;
}

impl Transport for TcpStream {
    fn bound(&mut self, within: Duration) -> io::Result<()> {
        self.set_read_timeout(Some(within))?;
        self.set_write_timeout(Some(within))
    }
}

/// `ListenerError` exposes only the failure category and, for bind failures, the `io::ErrorKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenerError {
    Key,
    Chain,
    Address,
    Bind(io::ErrorKind),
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
    /// [`ListenerError::Chain`] for a chain of zero certificates and [`ListenerError::Key`] for a key that the
    /// TLS library rejects as invalid or incompatible with the certificate chain.
    pub fn new(key: &str, chain: &str, gate: Gate) -> Result<Self, ListenerError> {
        let chain = CertificateDer::pem_slice_iter(chain.as_bytes()).collect::<Result<Vec<_>, _>>();
        let chain = chain.ok().filter(|chain| !chain.is_empty());
        let chain = chain.ok_or(ListenerError::Chain)?;
        let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| ListenerError::Key)?;
        #[expect(
            deprecated,
            reason = "the process-default provider is `ring`, the one provider that the crate's features enable"
        )]
        let builder = ServerConfig::builder();
        let single = builder.with_no_client_auth().with_single_cert(chain, key);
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
    /// [`ListenerError::Address`] for an address outside `127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12` and
    /// `192.168.0.0/16`, and [`ListenerError::Bind`] for a bind that fails.
    pub fn bind(self, address: IpAddr, port: u16) -> Result<Bound, ListenerError> {
        let asked = match address {
            IpAddr::V4(asked) if asked.is_loopback() || asked.is_private() => asked,
            _ => return Err(ListenerError::Address),
        };
        let bound = self.gate.wired().then_some(asked);
        let failed = |error: io::Error| ListenerError::Bind(error.kind());
        let socket =
            TcpListener::bind((bound.unwrap_or(Ipv4Addr::LOCALHOST), port)).map_err(failed)?;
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
        let io = Timed {
            transport,
            now,
            deadline,
        };
        let mut conn = Conn { tls, io };
        if let Err(error) = conn.handshake() {
            return Outcome::Closed(closed(&error, Closed::Handshake));
        }
        let connection = Connection::Direct;
        let (head, rest) = match http::read_head(&mut conn) {
            Ok(read) => read,
            Err(HeadError::Stream(kind)) if late(kind) => return Outcome::Closed(Closed::Deadline),
            Err(error) => return Outcome::Closed(Closed::Head(error)),
        };
        let (bytes, outcome) = match self.gate.admit(connection, &head) {
            Err(cause) => (refusal(cause, connection).to_vec(), Outcome::Refused),
            Ok(admission) => {
                conn.io.deadline = accepted + BODY;
                let (left, conn) = (admission.length(), &mut conn);
                let answer = handler(
                    &admission,
                    &mut Body {
                        rest: &rest,
                        left,
                        conn,
                    },
                );
                (answer.bytes(), Outcome::Answered(answer.code))
            }
        };
        conn.io.deadline = accepted + ANSWER;
        let sent = conn.send(&bytes);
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

    /// `serve` starts [`WORKERS`] threads that each accept on the bound socket.
    #[must_use]
    pub fn serve(self, handler: Handler) -> Serving {
        let stop = AtomicBool::new(false);
        let shared = Arc::new(Shared {
            bound: self,
            handler,
            stop,
        });
        let spawn = |_| {
            let shared = Arc::clone(&shared);
            thread::spawn(move || work(&shared))
        };
        let workers = (0..WORKERS).map(spawn).collect();
        Serving { shared, workers }
    }
}

/// Dropping a `Serving` ends its workers.
pub struct Serving {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl Serving {
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.shared.bound.address
    }

    #[must_use]
    pub fn refused(&self) -> Refused {
        self.shared.bound.listener.gate.refused()
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let address = self.address();
        let wake = |_: &_| TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_ok();
        if self.workers.iter().all(wake) {
            for worker in self.workers.drain(..) {
                let _ = worker.join();
            }
        }
    }
}

struct Shared {
    bound: Bound,
    handler: Handler,
    stop: AtomicBool,
}

fn work(shared: &Shared) {
    loop {
        let accepted = shared.bound.socket.accept();
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        if let Ok((stream, _)) = accepted {
            let (at, listener) = (Instant::now(), &shared.bound.listener);
            let serve = || listener.connection(stream, at, &Instant::now, &shared.handler);
            let _ = panic::catch_unwind(AssertUnwindSafe(serve));
        }
    }
}

struct Timed<'a, T> {
    transport: T,
    now: &'a dyn Fn() -> Instant,
    deadline: Instant,
}

impl<T: Transport> Timed<'_, T> {
    fn bound(&mut self) -> io::Result<()> {
        let left = self.deadline.saturating_duration_since((self.now)());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.transport.bound(left)
    }
}

impl<T: Transport> Read for Timed<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.bound()?;
        self.transport.read(buf)
    }
}

impl<T: Transport> Write for Timed<'_, T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bound()?;
        self.transport.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.transport.flush()
    }
}

struct Conn<'a, T> {
    tls: ServerConnection,
    io: Timed<'a, T>,
}

impl<T: Transport> Conn<'_, T> {
    fn handshake(&mut self) -> io::Result<()> {
        while self.tls.is_handshaking() {
            self.tls.complete_io(&mut self.io)?;
        }
        Ok(())
    }

    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.tls.set_buffer_limit(None);
        self.tls.writer().write_all(bytes)?;
        self.tls.send_close_notify();
        while self.tls.wants_write() {
            self.tls.write_tls(&mut self.io)?;
        }
        self.io.flush()
    }
}

impl<T: Transport> Read for Conn<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.tls.reader().read(buf) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                read => return read,
            }
            self.tls.read_tls(&mut self.io)?;
            let processed = self.tls.process_new_packets();
            processed.map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        }
    }
}

struct Body<'a, 'b, T> {
    rest: &'a [u8],
    left: u64,
    conn: &'a mut Conn<'b, T>,
}

impl<T: Transport> Read for Body<'_, '_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let room = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let read = match self.rest.is_empty() {
            true => self.conn.read(&mut buf[..room])?,
            false => self.rest.read(&mut buf[..room])?,
        };
        if read == 0 && room > 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u64;
        Ok(read)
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
