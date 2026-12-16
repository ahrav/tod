use std::fmt;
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

impl Code {
    const fn line(self) -> &'static str {
        match self {
            Self::Ok => "200 OK",
            Self::Accepted => "202 Accepted",
            Self::BadRequest => "400 Bad Request",
            Self::Unavailable => "503 Service Unavailable",
        }
    }
}

pub struct Answer {
    pub code: Code,
    pub body: Vec<u8>,
}

impl Answer {
    #[must_use]
    pub fn bytes(&self) -> Vec<u8> {
        let kind = if self.body.is_empty() {
            ""
        } else {
            "Content-Type: application/json\r\n"
        };
        let head = format!(
            "HTTP/1.1 {}\r\nContent-Length: {}\r\n{kind}Connection: close\r\n\r\n",
            self.code.line(),
            self.body.len()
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

impl fmt::Display for ListenerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Key => f.write_str("the TLS library refuses the listener's key"),
            Self::Chain => f.write_str("the certificate chain holds zero certificates"),
            Self::Address => {
                f.write_str("the address lies outside loopback and the private ranges")
            }
            Self::Bind(kind) => write!(f, "the bind fails: {kind}"),
        }
    }
}

impl std::error::Error for ListenerError {}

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
        let chain = CertificateDer::pem_slice_iter(chain.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ListenerError::Chain)?;
        if chain.is_empty() {
            return Err(ListenerError::Chain);
        }
        let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).map_err(|_| ListenerError::Key)?;
        #[expect(
            deprecated,
            reason = "the process-default provider is `ring`, the one provider that the crate's features enable"
        )]
        let builder = ServerConfig::builder();
        let mut tls = builder
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(|_| ListenerError::Key)?;
        tls.session_storage = Arc::new(NoServerSessionStorage {});
        tls.send_tls13_tickets = 0;
        Ok(Self {
            tls: Arc::new(tls),
            gate,
        })
    }

    #[must_use]
    pub fn wired(&self) -> bool {
        self.gate.wired()
    }

    #[must_use]
    pub fn refused(&self) -> Refused {
        self.gate.refused()
    }

    /// `bind` binds `127.0.0.1` for an unwired gate and `address` for a wired one, at `port`, where 0 binds a
    /// port the system picks.
    ///
    /// # Errors
    ///
    /// [`ListenerError::Address`] for an address outside `127.0.0.0/8`, `10.0.0.0/8`, `172.16.0.0/12` and
    /// `192.168.0.0/16`, and [`ListenerError::Bind`] for a bind that fails.
    pub fn bind(self, address: IpAddr, port: u16) -> Result<Bound, ListenerError> {
        let IpAddr::V4(asked) = address else {
            return Err(ListenerError::Address);
        };
        if !(asked.is_loopback() || asked.is_private()) {
            return Err(ListenerError::Address);
        }
        let bound = if self.gate.wired() {
            asked
        } else {
            Ipv4Addr::LOCALHOST
        };
        let socket =
            TcpListener::bind((bound, port)).map_err(|error| ListenerError::Bind(error.kind()))?;
        let address = socket
            .local_addr()
            .map_err(|error| ListenerError::Bind(error.kind()))?;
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
        let mut io = Timed {
            transport,
            now,
            deadline: accepted + HEAD,
        };
        let Ok(mut tls) = ServerConnection::new(Arc::clone(&self.tls)) else {
            return Outcome::Closed(Closed::Handshake);
        };
        while tls.is_handshaking() {
            if let Err(error) = tls.complete_io(&mut io) {
                return Outcome::Closed(closed(&error, Closed::Handshake));
            }
        }
        let connection = Connection::Direct;
        let read = http::read_head(&mut Plain {
            tls: &mut tls,
            io: &mut io,
        });
        let (head, rest) = match read {
            Ok(read) => read,
            Err(HeadError::Stream(kind)) if late(kind) => return Outcome::Closed(Closed::Deadline),
            Err(error) => return Outcome::Closed(Closed::Head(error)),
        };
        let (bytes, outcome) = match self.gate.admit(connection, &head) {
            Err(cause) => (refusal(cause, connection).to_vec(), Outcome::Refused),
            Ok(admission) => {
                io.deadline = accepted + BODY;
                let mut body = Body {
                    rest: &rest,
                    left: admission.length(),
                    plain: Plain {
                        tls: &mut tls,
                        io: &mut io,
                    },
                };
                let answer = handler(&admission, &mut body);
                (answer.bytes(), Outcome::Answered(answer.code))
            }
        };
        io.deadline = accepted + ANSWER;
        match send(&mut tls, &mut io, &bytes) {
            Ok(()) => outcome,
            Err(error) => Outcome::Closed(closed(&error, Closed::Stream)),
        }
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
        self.listener.wired()
    }

    /// `serve` starts [`WORKERS`] threads that each accept on the bound socket.
    #[must_use]
    pub fn serve(self, handler: Handler) -> Serving {
        let shared = Arc::new(Shared {
            listener: self.listener,
            socket: self.socket,
            handler,
            stop: AtomicBool::new(false),
        });
        let workers = (0..WORKERS)
            .map(|_| {
                let shared = Arc::clone(&shared);
                thread::spawn(move || work(&shared))
            })
            .collect();
        Serving {
            shared,
            workers,
            address: self.address,
        }
    }
}

/// Dropping a `Serving` ends its workers.
pub struct Serving {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
    address: SocketAddr,
}

impl Serving {
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    #[must_use]
    pub fn refused(&self) -> Refused {
        self.shared.listener.refused()
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        let woken = self
            .workers
            .iter()
            .all(|_| TcpStream::connect_timeout(&self.address, Duration::from_secs(1)).is_ok());
        for worker in self.workers.drain(..) {
            if woken {
                let _ = worker.join();
            }
        }
    }
}

struct Shared {
    listener: Listener,
    socket: TcpListener,
    handler: Handler,
    stop: AtomicBool,
}

fn work(shared: &Shared) {
    loop {
        let accepted = shared.socket.accept();
        if shared.stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok((stream, _)) = accepted else {
            continue;
        };
        let at = Instant::now();
        let _ = panic::catch_unwind(AssertUnwindSafe(|| {
            shared
                .listener
                .connection(stream, at, &Instant::now, &shared.handler)
        }));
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

struct Plain<'a, 'b, T> {
    tls: &'a mut ServerConnection,
    io: &'a mut Timed<'b, T>,
}

impl<T: Transport> Read for Plain<'_, '_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.tls.reader().read(buf) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                read => return read,
            }
            self.tls.read_tls(self.io)?;
            self.tls
                .process_new_packets()
                .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        }
    }
}

struct Body<'a, 'b, 'c, T> {
    rest: &'a [u8],
    left: u64,
    plain: Plain<'b, 'c, T>,
}

impl<T: Transport> Read for Body<'_, '_, '_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let room = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        if room == 0 {
            return Ok(0);
        }
        let read = if self.rest.is_empty() {
            self.plain.read(&mut buf[..room])?
        } else {
            let taken = room.min(self.rest.len());
            buf[..taken].copy_from_slice(&self.rest[..taken]);
            self.rest = &self.rest[taken..];
            taken
        };
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u64;
        Ok(read)
    }
}

fn send<T: Transport>(
    tls: &mut ServerConnection,
    io: &mut Timed<'_, T>,
    bytes: &[u8],
) -> io::Result<()> {
    let mut left = bytes;
    while !left.is_empty() {
        let taken = tls.writer().write(left)?;
        if taken == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        left = &left[taken..];
        flush(tls, io)?;
    }
    tls.send_close_notify();
    flush(tls, io)
}

fn flush<T: Transport>(tls: &mut ServerConnection, io: &mut Timed<'_, T>) -> io::Result<()> {
    while tls.wants_write() {
        tls.write_tls(io)?;
    }
    io.flush()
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
