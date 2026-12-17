use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::version::{TLS12, TLS13};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned, SupportedProtocolVersion,
};
use tod_listener_https::{
    ANSWER, Answer, BODY, Closed, Code, Gate, HEAD, Handler, HeadError, Listener, ListenerError,
    Outcome, PAUSE, Refusals, Serving, Transport, WORKERS, WorkerClock,
};

const REFUSAL: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
const PATHS: [&str; 4] = ["/v1/intake", "/v1/health", "/v1/reports", "/v1/operator"];
const VERSIONS: [&SupportedProtocolVersion; 2] = [&TLS12, &TLS13];

struct Keys {
    key: String,
    chain: String,
    authority: CertificateDer<'static>,
}

fn keys() -> Keys {
    let authority_key = KeyPair::generate().expect("a key");
    let mut authority = CertificateParams::new(Vec::new()).expect("parameters");
    authority.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let authority_cert = authority
        .self_signed(&authority_key)
        .expect("the authority");
    let leaf_key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let issuer = Issuer::new(authority, authority_key);
    let leaf = leaf.signed_by(&leaf_key, &issuer).expect("the leaf");
    Keys {
        key: leaf_key.serialize_pem(),
        chain: leaf.pem() + &authority_cert.pem(),
        authority: authority_cert.der().clone(),
    }
}

fn ring() -> Arc<rustls::crypto::CryptoProvider> {
    #[expect(
        deprecated,
        reason = "the cases' client runs on the listener's one provider"
    )]
    Arc::new(rustls::crypto::ring::default_provider())
}

fn versioned(
    keys: &Keys,
    version: &'static SupportedProtocolVersion,
) -> rustls::ConfigBuilder<ClientConfig, rustls::client::WantsClientCert> {
    let mut roots = RootCertStore::empty();
    roots.add(keys.authority.clone()).expect("the authority");
    ClientConfig::builder_with_provider(ring())
        .with_protocol_versions(&[version])
        .expect("the version")
        .with_root_certificates(roots)
}

fn client(keys: &Keys, version: &'static SupportedProtocolVersion) -> Arc<ClientConfig> {
    Arc::new(versioned(keys, version).with_no_client_auth())
}

#[derive(Debug, Default)]
struct Asked(AtomicUsize);

impl rustls::client::ResolvesClientCert for Asked {
    fn resolve(
        &self,
        _: &[&[u8]],
        _: &[rustls::SignatureScheme],
    ) -> Option<Arc<rustls::sign::CertifiedKey>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        None
    }

    fn has_certs(&self) -> bool {
        true
    }
}

fn counting() -> (Handler, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let handler: Handler = Box::new(move |_, _| {
        counted.fetch_add(1, Ordering::SeqCst);
        Answer {
            code: Code::Ok,
            body: b"{}".to_vec(),
        }
    });
    (handler, calls)
}

struct Served {
    _serving: Serving,
    address: SocketAddr,
    refusals: Refusals,
    calls: Arc<AtomicUsize>,
}

fn serve(keys: &Keys) -> Served {
    let bound = listener(keys)
        .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
        .expect("a bind on loopback");
    let (address, refusals) = (bound.address(), bound.refusals());
    let (handler, calls) = counting();
    let serving = bound.serve(handler).expect("the workers start");
    Served {
        _serving: serving,
        address,
        refusals,
        calls,
    }
}

fn handshaken(
    at: SocketAddr,
    config: &Arc<ClientConfig>,
) -> StreamOwned<ClientConnection, TcpStream> {
    let name = ServerName::try_from("localhost").expect("a name");
    let tls = ClientConnection::new(Arc::clone(config), name).expect("a client");
    let socket = TcpStream::connect(at).expect("a connection");
    let guard = Some(Duration::from_secs(60));
    socket
        .set_read_timeout(guard)
        .expect("the probe's hang guard");
    socket
        .set_write_timeout(guard)
        .expect("the probe's hang guard");
    let mut stream = StreamOwned::new(tls, socket);
    while stream.conn.is_handshaking() {
        stream
            .conn
            .complete_io(&mut stream.sock)
            .expect("the handshake completes before the request");
    }
    stream
}

/// `exchange` returns the plaintext read from the server, including partial data if a read fails.
fn exchange(at: SocketAddr, config: &Arc<ClientConfig>, request: &[u8]) -> Vec<u8> {
    let mut stream = handshaken(at, config);
    let _ = stream.write_all(request).and_then(|()| stream.flush());
    let mut answer = Vec::new();
    let read = stream.read_to_end(&mut answer);
    let late = |error: &io::Error| {
        matches!(
            error.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        )
    };
    assert!(
        !read.as_ref().is_err_and(late),
        "the probe ran past its hang guard"
    );
    if answer == REFUSAL {
        read.expect("the refusal ends with the close alert");
    }
    answer
}

/// `Script` models the listener's TLS peer in memory. Each successful `Duplex::read` returns at most
/// `per_read` bytes of client TLS output and advances the clock by `step`. `Duplex::read` counts a read as
/// late when the handshake is complete and the client has no buffered or pending TLS output. The first late
/// read queues `on_late`.
struct Script {
    client: ClientConnection,
    out: Vec<u8>,
    at: usize,
    per_read: usize,
    step: Duration,
    elapsed: Duration,
    given: usize,
    late: usize,
    on_late: Vec<u8>,
    received: Vec<u8>,
    limits: Vec<(Duration, Duration)>,
    silent: Option<usize>,
    zero: Zero,
    zeros: usize,
    per_write: usize,
    write_step: Duration,
    fail_from: Option<usize>,
    wire: Vec<u8>,
    calls: String,
    records: Vec<usize>,
    answer_limits: Vec<(Duration, Duration)>,
    after_step: Duration,
    failed: Vec<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Zero {
    Never,
    Always,
    Answer,
}

#[derive(Clone)]
struct Duplex(Rc<RefCell<Script>>);

impl Duplex {
    fn new(config: &Arc<ClientConfig>, head: &[u8], per_read: usize, step: Duration) -> Self {
        let name = ServerName::try_from("localhost").expect("a name");
        let mut client = ClientConnection::new(Arc::clone(config), name).expect("a client");
        client.writer().write_all(head).expect("the head is queued");
        Self(Rc::new(RefCell::new(Script {
            client,
            out: Vec::new(),
            at: 0,
            per_read,
            step,
            elapsed: Duration::ZERO,
            given: 0,
            late: 0,
            on_late: Vec::new(),
            received: Vec::new(),
            limits: Vec::new(),
            silent: None,
            zero: Zero::Never,
            zeros: 0,
            per_write: usize::MAX,
            write_step: Duration::ZERO,
            fail_from: None,
            wire: Vec::new(),
            calls: String::new(),
            records: Vec::new(),
            answer_limits: Vec::new(),
            after_step: Duration::ZERO,
            failed: Vec::new(),
        })))
    }

    fn script(&self) -> std::cell::RefMut<'_, Script> {
        self.0.borrow_mut()
    }

    fn served(&self, listener: &Listener) -> Outcome {
        let base = Instant::now();
        let clock = self.clone();
        let now = move || base + clock.0.borrow().elapsed;
        let (handler, calls) = counting();
        let outcome = listener.connection(self.clone(), base, &now, &handler);
        assert_eq!(calls.load(Ordering::SeqCst), 0, "no handler ran");
        outcome
    }
}

impl Read for Duplex {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut guard = self.0.borrow_mut();
        let script = &mut *guard;
        script.calls.push('R');
        if !script.client.is_handshaking() {
            script.elapsed += script.after_step;
        }
        if script.at == script.out.len() {
            script.out.clear();
            script.at = 0;
            while script.client.wants_write() {
                script.client.write_tls(&mut script.out)?;
            }
            if script.out.is_empty() && !script.client.is_handshaking() {
                script.late += 1;
                let late = std::mem::take(&mut script.on_late);
                script.client.writer().write_all(&late)?;
                while script.client.wants_write() {
                    script.client.write_tls(&mut script.out)?;
                }
            }
        }
        let nothing = script.at == script.out.len();
        if let Some(after) = script.silent
            && (script.given >= after || nothing)
        {
            let (_, left) = *script.limits.last().expect("a limit before the read");
            script.elapsed += left;
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let taken = buf
            .len()
            .min(script.per_read)
            .min(script.out.len() - script.at);
        buf[..taken].copy_from_slice(&script.out[script.at..script.at + taken]);
        script.at += taken;
        script.given += taken;
        script.elapsed += script.step;
        Ok(taken)
    }
}

impl Duplex {
    fn accept(&self, bytes: &[u8]) -> io::Result<usize> {
        let mut guard = self.0.borrow_mut();
        let script = &mut *guard;
        let answering = !script.client.is_handshaking();
        if script.zero == Zero::Always || (script.zero == Zero::Answer && answering) {
            script.zeros += 1;
            assert!(
                script.zeros < 100,
                "the listener retries a write that took 0 bytes"
            );
            return Ok(0);
        }
        if answering {
            if script
                .fail_from
                .is_some_and(|from| script.received.len() >= from)
            {
                script.failed.push(script.received.len());
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let limit = *script.limits.last().expect("a limit before the write");
            script.answer_limits.push(limit);
            script.elapsed += script.write_step;
        }
        let taken = &bytes[..bytes.len().min(script.per_write)];
        script.wire.extend_from_slice(taken);
        let (mut at, mut records) = (0, 0);
        while at + 5 <= taken.len() {
            at += 5 + usize::from(u16::from_be_bytes([taken[at + 3], taken[at + 4]]));
            records += 1;
        }
        script.records.push(records);
        let mut rest = taken;
        while !rest.is_empty() && script.client.read_tls(&mut rest)? > 0 {
            if script.client.process_new_packets().is_err() {
                break;
            }
        }
        let mut chunk = [0; 4_096];
        while let Ok(read @ 1..) = script.client.reader().read(&mut chunk) {
            script.received.extend_from_slice(&chunk[..read]);
        }
        Ok(taken.len())
    }
}

impl Write for Duplex {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.script().calls.push('W');
        self.accept(bytes)
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        self.script().calls.push('V');
        let joined: Vec<u8> = bufs.iter().flat_map(|buf| buf.iter().copied()).collect();
        self.accept(&joined)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.script().calls.push('F');
        Ok(())
    }
}

impl Transport for Duplex {
    fn limit(&mut self, within: Duration) -> io::Result<()> {
        let mut script = self.0.borrow_mut();
        let elapsed = script.elapsed;
        script.limits.push((elapsed, within));
        script.calls.push('L');
        Ok(())
    }
}

fn probes() -> Vec<Vec<u8>> {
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

mod ls_1_bind_loopback_or_private {
    use super::*;

    #[test]
    fn an_unwired_gate_binds_127_0_0_1_whatever_the_address() {
        let keys = keys();
        for asked in [
            Ipv4Addr::new(127, 0, 0, 1),
            Ipv4Addr::new(127, 0, 0, 2),
            Ipv4Addr::new(10, 1, 2, 3),
            Ipv4Addr::new(172, 16, 0, 1),
            Ipv4Addr::new(172, 31, 255, 254),
            Ipv4Addr::new(192, 168, 1, 1),
        ] {
            let bound = listener(&keys).bind(IpAddr::V4(asked), 0).expect("a bind");
            assert!(!bound.wired());
            assert_eq!(
                bound.address().ip(),
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                "{asked}"
            );
            assert_ne!(
                bound.address().port(),
                0,
                "{asked}: the system picks a port"
            );
        }
    }

    #[test]
    fn the_bind_site_refuses_an_address_outside_loopback_and_the_private_ranges() {
        let keys = keys();
        let refused: [IpAddr; 17] = [
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            "8.8.8.8".parse().expect("an address"),
            "169.254.0.1".parse().expect("an address"),
            "172.32.0.1".parse().expect("an address"),
            "100.64.0.1".parse().expect("an address"),
            "11.0.0.1".parse().expect("an address"),
            "255.255.255.255".parse().expect("an address"),
            IpAddr::V4(Ipv4Addr::new(9, 255, 255, 255)),
            IpAddr::V4(Ipv4Addr::new(126, 255, 255, 255)),
            IpAddr::V4(Ipv4Addr::new(128, 0, 0, 0)),
            IpAddr::V4(Ipv4Addr::new(172, 15, 255, 255)),
            IpAddr::V4(Ipv4Addr::new(192, 167, 255, 255)),
            IpAddr::V4(Ipv4Addr::new(192, 169, 0, 0)),
            IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1)),
            IpAddr::V4(Ipv4Addr::new(192, 255, 255, 255)),
        ];
        for address in refused {
            let bound = listener(&keys).bind(address, 0);
            assert_eq!(bound.err(), Some(ListenerError::Address), "{address}");
        }
    }

    #[test]
    fn a_port_in_use_fails_the_bind() {
        let keys = keys();
        let serving = serve(&keys);
        let taken = listener(&keys).bind(IpAddr::V4(Ipv4Addr::LOCALHOST), serving.address.port());
        assert_eq!(
            taken.err(),
            Some(ListenerError::Bind(io::ErrorKind::AddrInUse))
        );
    }
}

mod ls_7_closed_outcome_set {
    use super::*;

    #[test]
    fn the_eight_probes_complete_the_handshake_and_read_the_refusal_over_tls_1_2_and_1_3() {
        let keys = keys();
        let serving = serve(&keys);
        let probes = probes();
        assert_eq!(probes.len(), 8);
        for version in VERSIONS {
            let config = client(&keys, version);
            for probe in &probes {
                let answer = exchange(serving.address, &config, probe);
                assert_eq!(
                    answer,
                    REFUSAL,
                    "{version:?} {:?}",
                    String::from_utf8_lossy(probe)
                );
            }
        }
        assert_eq!(serving.calls.load(Ordering::SeqCst), 0);
        assert_eq!(serving.refusals.read().direct, 16);
    }

    #[test]
    fn two_whole_requests_in_one_write_read_one_answer_then_the_end() {
        let keys = keys();
        let Served {
            _serving: serving,
            address,
            refusals,
            calls,
        } = serve(&keys);
        let first = b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n";
        let twice = [&first[..], first].concat();
        for (at, version) in VERSIONS.into_iter().enumerate() {
            let answer = exchange(address, &client(&keys, version), &twice);
            assert_eq!(answer, REFUSAL, "{version:?}");
            let read = refusals.read();
            assert_eq!(
                (read.direct, read.verified),
                (at as u64 + 1, 0),
                "{version:?}"
            );
        }
        drop(serving);
        assert_eq!(refusals.read().direct, 2, "one judgment a connection");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_framing_fault_and_a_near_miss_read_the_refusal() {
        let keys = keys();
        let serving = serve(&keys);
        let config = client(&keys, &TLS13);
        let refused = [
            &b"POST /v1/intake HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"[..],
            b"POST /v1/intake HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n",
            b"POST /v1/intake HTTP/1.1\r\nContent-Length: x\r\n\r\n",
            b"GET http://localhost/v1/health HTTP/1.1\r\n\r\n",
            b"GET /v1/health?x=1 HTTP/1.1\r\n\r\n",
            b"HEAD /v1/health HTTP/1.1\r\n\r\n",
            b"GET /v1/unknown HTTP/1.1\r\n\r\n",
        ];
        for request in refused {
            let answer = exchange(serving.address, &config, request);
            assert_eq!(answer, REFUSAL, "{:?}", String::from_utf8_lossy(request));
        }
        assert_eq!(serving.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_failed_handshake_and_a_head_that_does_not_parse_close_with_no_http_byte() {
        let keys = keys();
        let serving = serve(&keys);
        let mut plain = TcpStream::connect(serving.address).expect("a connection");
        let _ = plain.write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let mut answer = Vec::new();
        let _ = plain.read_to_end(&mut answer);
        let http = |bytes: &[u8]| bytes.windows(5).any(|window| window == b"HTTP/");
        assert!(!http(&answer), "{answer:?}");
        assert!(!answer.starts_with(b"HTTP"), "{answer:?}");
        assert!(!unframed(&answer), "{answer:?}");
        let config = client(&keys, &TLS13);
        for request in [
            &b"GET /v1/health HTTP/9.9\r\n\r\n"[..],
            b"GET /v1/health HTTP/1.1\r\nX Y: z\r\n\r\n",
        ] {
            let answer = exchange(serving.address, &config, request);
            assert_eq!(answer, b"", "{:?}", String::from_utf8_lossy(request));
        }
        assert_eq!(serving.calls.load(Ordering::SeqCst), 0);
        assert_eq!(serving.refusals.read().direct, 0);
    }
}

fn listener(keys: &Keys) -> Listener {
    Listener::new(&keys.key, &keys.chain, Gate::unwired()).expect("the listener")
}

mod ls_9_no_certificate_request_while_unwired {
    use rustls::pki_types::PrivateKeyDer;
    use rustls::pki_types::pem::PemObject;
    use rustls::server::WebPkiClientVerifier;
    use rustls::{ServerConfig, ServerConnection};

    use super::*;

    fn asking(keys: &Keys) -> Arc<ServerConfig> {
        let mut roots = RootCertStore::empty();
        roots.add(keys.authority.clone()).expect("the authority");
        let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), ring())
            .allow_unauthenticated()
            .build()
            .expect("a verifier that asks");
        let chain = CertificateDer::pem_slice_iter(keys.chain.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .expect("the chain");
        let key = PrivateKeyDer::from_pem_slice(keys.key.as_bytes()).expect("the key");
        let config = ServerConfig::builder_with_provider(ring())
            .with_safe_default_protocol_versions()
            .expect("the versions")
            .with_client_cert_verifier(verifier)
            .with_single_cert(chain, key)
            .expect("the server");
        Arc::new(config)
    }

    fn shake(client: &mut ClientConnection, server: &mut ServerConnection) {
        while client.is_handshaking() || server.is_handshaking() {
            let mut flight = Vec::new();
            while client.wants_write() {
                client.write_tls(&mut flight).expect("the client's flight");
            }
            let mut rest = &flight[..];
            while !rest.is_empty() {
                server.read_tls(&mut rest).expect("the server reads");
                server.process_new_packets().expect("the client's flight");
            }
            let mut flight = Vec::new();
            while server.wants_write() {
                server.write_tls(&mut flight).expect("the server's flight");
            }
            let mut rest = &flight[..];
            while !rest.is_empty() {
                client.read_tls(&mut rest).expect("the client reads");
                client.process_new_packets().expect("the server's flight");
            }
        }
    }

    #[test]
    fn the_unwired_listener_asks_its_client_for_no_certificate_over_tls_1_2_and_1_3() {
        let keys = keys();
        let serving = serve(&keys);
        for version in VERSIONS {
            let asked = Arc::new(Asked::default());
            let resolver = Arc::clone(&asked);
            let config = Arc::new(versioned(&keys, version).with_client_cert_resolver(resolver));
            let mut stream = handshaken(serving.address, &config);
            let spoken = stream.conn.protocol_version();
            assert_eq!(spoken, Some(version.version), "{version:?}");
            stream
                .write_all(b"GET /v1/health HTTP/1.1\r\n\r\n")
                .expect("the probe");
            let mut answer = Vec::new();
            let read = stream.read_to_end(&mut answer);
            read.expect("the refusal ends with the close alert");
            assert_eq!(answer, REFUSAL, "{version:?}");
            assert_eq!(
                asked.0.load(Ordering::SeqCst),
                0,
                "{version:?}: the listener asked its client for a certificate"
            );

            let name = ServerName::try_from("localhost").expect("a name");
            let mut client = ClientConnection::new(config, name).expect("a client");
            let mut server = ServerConnection::new(asking(&keys)).expect("a server");
            shake(&mut client, &mut server);
            assert_eq!(client.protocol_version(), Some(version.version));
            assert_eq!(
                asked.0.load(Ordering::SeqCst),
                1,
                "{version:?}: the control, a server that asks, reaches the client's resolver"
            );
        }
    }
}

mod ls_6_one_deadline_of_handshake_and_head {
    use super::*;

    #[test]
    fn one_byte_a_second_from_the_handshakes_first_byte_closes_at_ten_seconds() {
        let keys = keys();
        for version in VERSIONS {
            let duplex = Duplex::new(
                &client(&keys, version),
                b"GET /v1/health HTTP/1.1\r\n\r\n",
                1,
                Duration::from_secs(1),
            );
            let outcome = duplex.served(&listener(&keys));
            assert_eq!(outcome, Outcome::Closed(Closed::Deadline), "{version:?}");
            let script = duplex.script();
            assert_eq!(
                script.given, 10,
                "{version:?}: one byte a read up to the deadline"
            );
            assert_eq!(script.elapsed, HEAD, "{version:?}");
            let lefts: Vec<Duration> = script.limits.iter().map(|(_, left)| *left).collect();
            let expected: Vec<Duration> = (1..=10).rev().map(Duration::from_secs).collect();
            assert_eq!(
                lefts, expected,
                "{version:?}: each read takes the time left"
            );
            assert!(script.client.is_handshaking(), "{version:?}");
            assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
            assert!(
                !unframed(&script.wire),
                "{version:?}: no HTTP byte on the wire"
            );
        }
    }

    #[test]
    fn a_silent_peer_reads_its_socket_timeout_as_the_deadline() {
        let keys = keys();
        for version in VERSIONS {
            let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
            let first = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
            first.script().silent = Some(0);
            let outcome = first.served(&listener(&keys));
            assert_eq!(outcome, Outcome::Closed(Closed::Deadline), "{version:?}");
            let script = first.script();
            assert_eq!((script.given, script.elapsed), (0, HEAD), "{version:?}");
            assert!(script.wire.is_empty(), "{version:?}: no byte written");
            drop(script);
            let after = Duplex::new(&client(&keys, version), b"", usize::MAX, Duration::ZERO);
            after.script().silent = Some(usize::MAX);
            let outcome = after.served(&listener(&keys));
            assert_eq!(outcome, Outcome::Closed(Closed::Deadline), "{version:?}");
            let script = after.script();
            assert!(
                !script.client.is_handshaking(),
                "{version:?}: the handshake completed"
            );
            assert_eq!(script.elapsed, HEAD, "{version:?}");
            assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
            assert!(
                !unframed(&script.wire),
                "{version:?}: no HTTP byte on the wire"
            );
        }
    }

    #[test]
    fn a_head_that_trickles_past_a_quick_handshake_closes_at_the_same_deadline() {
        let keys = keys();
        let unended = [&b"GET /v1/health HTTP/1.1\r\nX-Pad: "[..], &[b'a'; 8_000]].concat();
        for version in VERSIONS {
            let step = Duration::from_millis(5);
            let duplex = Duplex::new(&client(&keys, version), &unended, 1, step);
            let outcome = duplex.served(&listener(&keys));
            assert_eq!(outcome, Outcome::Closed(Closed::Deadline), "{version:?}");
            let script = duplex.script();
            assert!(
                !script.client.is_handshaking(),
                "{version:?}: the handshake completed"
            );
            assert_eq!(script.elapsed, HEAD, "{version:?}");
            assert_eq!(
                script.given, 2_000,
                "{version:?}: the reads up to the one deadline"
            );
            assert!(
                script.limits.iter().all(|(at, left)| *at + *left == HEAD),
                "{version:?}: each read and write takes the time left: {:?}",
                script.limits
            );
            assert!(script.limits.len() >= 2_000, "{version:?}");
            assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
            assert!(
                !unframed(&script.wire),
                "{version:?}: no HTTP byte on the wire"
            );
        }
    }
}

mod ls_3_no_read_behind_the_head {
    use super::*;

    #[test]
    fn a_refusal_takes_no_read_behind_the_heads_end() {
        let keys = keys();
        let heads = [
            &b"POST /v1/intake HTTP/1.1\r\nContent-Length: 10\r\n\r\n"[..],
            b"POST /v1/operator HTTP/1.1\r\nContent-Length: 2\r\n\r\n",
            b"POST /v1/intake HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"GET /v1/health?x=1 HTTP/1.1\r\nContent-Length: 4\r\n\r\n",
        ];
        for version in VERSIONS {
            for head in heads {
                for on_late in [Vec::new(), b"marker-body-bytes".to_vec()] {
                    let duplex =
                        Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
                    duplex.script().on_late = on_late.clone();
                    let outcome = duplex.served(&listener(&keys));
                    let shown = String::from_utf8_lossy(head);
                    assert_eq!(outcome, Outcome::Refused, "{version:?} {shown:?}");
                    let script = duplex.script();
                    assert_eq!(
                        script.late, 0,
                        "{version:?} {shown:?}: a read behind the head"
                    );
                    assert_eq!(script.received, REFUSAL, "{version:?} {shown:?}");
                }
            }
        }
    }

    #[test]
    fn the_control_a_head_that_never_ends_takes_a_late_read() {
        let keys = keys();
        let duplex = Duplex::new(
            &client(&keys, &TLS13),
            b"GET /v1/health HTTP/1.1\r\n",
            usize::MAX,
            Duration::ZERO,
        );
        let outcome = duplex.served(&listener(&keys));
        assert_eq!(outcome, Outcome::Closed(Closed::Head(HeadError::Ended)));
        assert_eq!(duplex.script().late, 1);
    }
}

mod ls_3_bounds_through_the_listener {
    use super::*;

    fn sized(total: usize) -> Vec<u8> {
        let (start, end) = (&b"GET /v1/health HTTP/1.1\r\nX-Pad: "[..], &b"\r\n\r\n"[..]);
        let pad = vec![b'a'; total - start.len() - end.len()];
        [start, &pad, end].concat()
    }

    fn with_headers(count: usize) -> Vec<u8> {
        let lines: String = (0..count).map(|at| format!("X-{at}: v\r\n")).collect();
        format!("GET /v1/health HTTP/1.1\r\n{lines}\r\n").into_bytes()
    }

    #[test]
    fn each_bound_reads_the_refusal_at_its_value_and_closes_one_past_it() {
        let keys = keys();
        let serving = serve(&keys);
        for version in VERSIONS {
            let config = client(&keys, version);
            let at = exchange(serving.address, &config, &sized(16_384));
            assert_eq!(at, REFUSAL, "{version:?}: a head of 16 KiB");
            let past = exchange(serving.address, &config, &sized(16_385));
            assert_eq!(past, b"", "{version:?}: one byte past");
            let at = exchange(serving.address, &config, &with_headers(64));
            assert_eq!(at, REFUSAL, "{version:?}: 64 headers");
            let past = exchange(serving.address, &config, &with_headers(65));
            assert_eq!(past, b"", "{version:?}: 65 headers");
        }
        assert_eq!(serving.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_head_one_byte_past_the_bound_leaves_its_last_record_unread_in_the_transport() {
        let keys = keys();
        for version in VERSIONS {
            let config = client(&keys, version);
            let duplex = Duplex::new(&config, &sized(16_385), 1, Duration::ZERO);
            let outcome = duplex.served(&listener(&keys));
            let long = Outcome::Closed(Closed::Head(HeadError::Long));
            assert_eq!(outcome, long, "{version:?}");
            let script = duplex.script();
            let unread = &script.out[script.at..];
            let [23, 3, _, high, low, body @ ..] = unread else {
                panic!(
                    "{version:?}: {} bytes of the head's last record stay unread",
                    unread.len()
                );
            };
            assert_eq!(
                body.len(),
                usize::from(u16::from_be_bytes([*high, *low])),
                "{version:?}: the record of the byte past 16 KiB stays whole in the transport"
            );
            assert_eq!(script.late, 0, "{version:?}");
        }
    }

    #[test]
    fn each_head_past_a_bound_or_unparsed_closes_with_its_outcome_and_no_http_byte() {
        let keys = keys();
        let rows = [
            (sized(16_385), HeadError::Long),
            (with_headers(65), HeadError::Many),
            (
                b"GET /v1/health HTTP/9.9\r\n\r\n".to_vec(),
                HeadError::Malformed,
            ),
        ];
        for version in VERSIONS {
            for (head, error) in &rows {
                let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
                let outcome = duplex.served(&listener(&keys));
                let expected = Outcome::Closed(Closed::Head(*error));
                assert_eq!(outcome, expected, "{version:?} {error:?}");
                let script = duplex.script();
                assert!(!script.client.is_handshaking(), "{version:?} {error:?}");
                assert!(
                    script.received.is_empty(),
                    "{version:?} {error:?}: no HTTP byte"
                );
                assert!(!unframed(&script.wire), "{version:?} {error:?}");
            }
        }
    }
}

mod gt_2_the_direct_count {
    use super::*;

    #[test]
    fn a_refusal_moves_the_direct_count_and_a_connection_with_no_request_moves_neither() {
        let keys = keys();
        let serving = serve(&keys);
        assert_eq!(
            (
                serving.refusals.read().direct,
                serving.refusals.read().verified
            ),
            (0, 0)
        );
        let config = client(&keys, &TLS13);
        let mut closing = handshaken(serving.address, &config);
        closing.conn.send_close_notify();
        closing
            .conn
            .complete_io(&mut closing.sock)
            .expect("the close");
        let mut rest = Vec::new();
        let _ = closing.read_to_end(&mut rest);
        assert_eq!(rest, b"", "no HTTP byte");
        assert_eq!(
            (
                serving.refusals.read().direct,
                serving.refusals.read().verified
            ),
            (0, 0)
        );
        let probe = b"GET /v1/health HTTP/1.1\r\n\r\n";
        assert_eq!(exchange(serving.address, &config, probe), REFUSAL);
        assert_eq!(
            (
                serving.refusals.read().direct,
                serving.refusals.read().verified
            ),
            (1, 0)
        );
        let mut silent = TcpStream::connect(serving.address).expect("a connection");
        silent
            .shutdown(std::net::Shutdown::Write)
            .expect("a half close");
        let mut rest = Vec::new();
        let _ = silent.read_to_end(&mut rest);
        assert_eq!(
            (
                serving.refusals.read().direct,
                serving.refusals.read().verified
            ),
            (1, 0)
        );
    }
}

mod ls_9_resumption_off {
    use super::*;

    #[test]
    fn a_second_connection_with_the_first_ones_client_makes_a_full_handshake() {
        let keys = keys();
        let serving = serve(&keys);
        for version in VERSIONS {
            let config = client(&keys, version);
            for round in 0..2 {
                let name = ServerName::try_from("localhost").expect("a name");
                let tls = ClientConnection::new(Arc::clone(&config), name).expect("a client");
                let socket = TcpStream::connect(serving.address).expect("a connection");
                let mut stream = StreamOwned::new(tls, socket);
                stream
                    .write_all(b"GET /v1/health HTTP/1.1\r\n\r\n")
                    .expect("the probe");
                let mut answer = Vec::new();
                let _ = stream.read_to_end(&mut answer);
                assert_eq!(answer, REFUSAL, "{version:?} round {round}");
                let kind = stream.conn.handshake_kind();
                assert_eq!(
                    kind,
                    Some(rustls::HandshakeKind::Full),
                    "{version:?} round {round}"
                );
            }
        }
    }
}

#[test]
fn an_answer_writes_content_type_exactly_for_a_body() {
    let lines = [
        (Code::Ok, "200 OK"),
        (Code::Accepted, "202 Accepted"),
        (Code::BadRequest, "400 Bad Request"),
        (Code::Unavailable, "503 Service Unavailable"),
    ];
    for (code, line) in lines {
        let empty = Answer {
            code,
            body: Vec::new(),
        }
        .bytes();
        let expected = format!("HTTP/1.1 {line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(empty, expected.as_bytes(), "{code:?} with no body");
        let full = Answer {
            code,
            body: b"{\"v\":1}".to_vec(),
        }
        .bytes();
        let expected = format!(
            "HTTP/1.1 {line}\r\nContent-Length: 7\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{{\"v\":1}}"
        );
        assert_eq!(full, expected.as_bytes(), "{code:?} with a body");
    }
}

struct Raw {
    bytes: Vec<u8>,
    at: usize,
}

impl Read for Raw {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let taken = buf.len().min(self.bytes.len() - self.at);
        buf[..taken].copy_from_slice(&self.bytes[self.at..self.at + taken]);
        self.at += taken;
        Ok(taken)
    }
}

impl Write for Raw {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Transport for Raw {
    fn limit(&mut self, _: Duration) -> io::Result<()> {
        Ok(())
    }
}

mod ep_14_no_request_text_and_no_key {
    use super::*;

    const MARKER: &str = "marker-7c1e04aa-request-text";

    fn hex(bytes: &[u8], upper: bool) -> String {
        let digits = bytes.iter().map(|byte| format!("{byte:02x}"));
        let text: String = digits.collect();
        if upper {
            text.to_ascii_uppercase()
        } else {
            text
        }
    }

    fn base64(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let digit = |word: u32, at: u32| char::from(DIGITS[(word >> (18 - 6 * at) & 63) as usize]);
        let (groups, _) = bytes.as_chunks::<3>();
        let words = groups
            .iter()
            .map(|[a, b, c]| u32::from_be_bytes([0, *a, *b, *c]));
        words
            .flat_map(|word| (0..4).map(move |at| digit(word, at)))
            .collect()
    }

    fn spellings(marker: &[u8]) -> Vec<Vec<u8>> {
        let mut spellings = vec![
            marker.to_vec(),
            hex(marker, false).into_bytes(),
            hex(marker, true).into_bytes(),
        ];
        for lead in 0..3 {
            let led = [&[0_u8; 2][..lead], marker].concat();
            let text = base64(&led[..led.len() / 3 * 3]);
            spellings.push(text.as_bytes()[4 * lead.min(1)..].to_vec());
        }
        spellings
    }

    fn needles(key_pem: &str) -> Vec<Vec<u8>> {
        let der = rustls::pki_types::PrivateKeyDer::from_pem_slice(key_pem.as_bytes())
            .map(|key| key.secret_der().to_vec())
            .unwrap_or_default();
        let mut needles = spellings(MARKER.as_bytes());
        if !der.is_empty() {
            needles.push(der.clone());
            needles.push(hex(&der, false).into_bytes());
            needles.push(hex(&der, true).into_bytes());
        }
        let body = key_pem.lines().filter(|line| !line.starts_with("-----"));
        needles.extend(
            body.filter(|line| line.len() >= 16)
                .map(|line| line.as_bytes().to_vec()),
        );
        needles
    }

    fn holds(text: &str, needles: &[Vec<u8>]) -> bool {
        needles.iter().any(|needle| {
            text.as_bytes()
                .windows(needle.len())
                .any(|window| window == needle.as_slice())
        })
    }

    use rustls::pki_types::pem::PemObject;

    const JUNK: &str =
        "-----BEGIN CERTIFICATE-----\nbm90IGEgY2VydGlmaWNhdGU=\n-----END CERTIFICATE-----\n";
    const UNDECODED: &str = "-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n";

    fn refusals(keys: &Keys, other: &str, planted: &str) -> Vec<(String, String, ListenerError)> {
        let (key, chain) = (keys.key.clone(), keys.chain.clone());
        let end = "-----END CERTIFICATE-----\n";
        let (leaf, issuer) = chain.split_once(end).expect("a leaf and its issuer");
        let block = |body: &str| {
            let (dashes, label) = ("-----", "PRIVATE KEY");
            format!("{dashes}BEGIN {label}{dashes}\n{body}\n{dashes}END {label}{dashes}\n")
        };
        let framed = [
            "-----", "BEGIN ", "PRIVATE ", "KEY", "-----\n", "body", "\n-----", "END ", "PRIVATE ",
            "KEY", "-----\n",
        ];
        assert_eq!(block("body"), framed.concat());
        let decoded = base64(format!("{MARKER}\r\n").as_bytes());
        vec![
            (other.to_owned(), chain.clone(), ListenerError::Key),
            (planted.to_owned(), chain.clone(), ListenerError::Key),
            (String::new(), chain.clone(), ListenerError::Key),
            (block(MARKER), chain.clone(), ListenerError::Key),
            (block(&decoded), chain.clone(), ListenerError::Key),
            ("not a key".to_owned(), chain.clone(), ListenerError::Key),
            (key.clone(), format!("{JUNK}{chain}"), ListenerError::Key),
            (key.clone(), MARKER.to_owned(), ListenerError::Chain),
            (key.clone(), String::new(), ListenerError::Chain),
            (
                key.clone(),
                format!("{chain}{UNDECODED}"),
                ListenerError::Chain,
            ),
            (
                key.clone(),
                format!("{leaf}{end}{JUNK}{issuer}"),
                ListenerError::Chain,
            ),
            (key, format!("{chain}{JUNK}"), ListenerError::Chain),
        ]
    }

    #[test]
    fn no_error_text_of_the_listener_holds_the_marker_or_the_key() {
        let keys = keys();
        let other = keys_of_another_leaf();
        let planted_key = format!("{MARKER}\n");
        let mut texts = Vec::new();
        let mut searched = needles(&keys.key);
        searched.extend(needles(&other));
        assert!(Listener::new(&keys.key, &keys.chain, Gate::unwired()).is_ok());
        let rows = refusals(&keys, &other, &planted_key);
        let count = rows.len();
        for (key, chain, expected) in rows {
            let error = Listener::new(&key, &chain, Gate::unwired())
                .err()
                .expect("a refusal");
            assert_eq!(error, expected);
            texts.push((format!("{error:?}"), format!("{error:#?}")));
        }
        let unparsed =
            format!("GET /v1/health HTTP/1.1\r\nX-Note: {MARKER}\r\nX {MARKER}: v\r\n\r\n");
        let error = tod_listener_https::read_head(&mut unparsed.as_bytes())
            .err()
            .expect("no head");
        texts.push((format!("{error:?}"), format!("{error:#?}")));
        let handshake = Raw {
            bytes: format!("{MARKER}\r\n\r\n").into_bytes(),
            at: 0,
        };
        let (handler, _) = counting();
        let base = Instant::now();
        let outcomes = [
            listener(&keys).connection(handshake, base, &|| base, &handler),
            Duplex::new(
                &client(&keys, &TLS13),
                unparsed.as_bytes(),
                usize::MAX,
                Duration::ZERO,
            )
            .served(&listener(&keys)),
            refused(&keys),
        ];
        let expected = [
            Outcome::Closed(Closed::Handshake),
            Outcome::Closed(Closed::Head(HeadError::Malformed)),
            Outcome::Refused,
        ];
        assert_eq!(outcomes, expected, "each path reached its outcome");
        for outcome in outcomes {
            texts.push((format!("{outcome:?}"), format!("{outcome:#?}")));
        }
        assert_eq!(texts.len(), count + 4);
        for (shown, debug) in &texts {
            assert!(
                !holds(shown, &searched) && !holds(debug, &searched),
                "{shown} / {debug}"
            );
        }
        let control = format!("Planted({MARKER:?})");
        assert!(
            holds(&control, &searched),
            "the control: a text that holds the marker is found"
        );
        let key_line = keys.key.lines().nth(1).expect("a body line").to_owned();
        assert!(
            holds(&key_line, &searched),
            "the control: the key's base64 is found"
        );
        let der =
            rustls::pki_types::PrivateKeyDer::from_pem_slice(keys.key.as_bytes()).expect("the key");
        let shown = hex(der.secret_der(), false);
        assert!(
            holds(&shown, &searched),
            "the control: the key's hexadecimal digits are found"
        );
        for lead in 0..3 {
            let note = format!("{}{MARKER}\r\n\r\n", "x".repeat(lead));
            for upper in [false, true] {
                assert!(
                    holds(&hex(note.as_bytes(), upper), &searched),
                    "the control: the marker's hexadecimal digits are found"
                );
            }
            let encoded = base64(&note.as_bytes()[..note.len() / 3 * 3]);
            assert!(
                holds(&encoded, &searched),
                "the control: the marker's base64 is found behind {lead} bytes"
            );
        }
    }

    fn refused(keys: &Keys) -> Outcome {
        let head =
            format!("POST /v1/intake HTTP/1.1\r\nX-Note: {MARKER}\r\nContent-Length: 28\r\n\r\n");
        let duplex = Duplex::new(
            &client(keys, &TLS13),
            head.as_bytes(),
            usize::MAX,
            Duration::ZERO,
        );
        duplex.script().on_late = MARKER.as_bytes().to_vec();
        let outcome = duplex.served(&listener(keys));
        assert_eq!(outcome, Outcome::Refused);
        outcome
    }

    fn keys_of_another_leaf() -> String {
        KeyPair::generate().expect("a key").serialize_pem()
    }
}

const FIXTURE_GUARD: Duration = Duration::from_secs(60);

/// Only stdout lines beginning with `@` count as checkpoints. All checkpoints and the exit share one deadline.
fn child_case(command: &mut std::process::Command, checkpoints: &[&str], code: i32) {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, ExitStatus, Stdio};
    use std::{sync::mpsc, thread};

    struct Reap(Child);
    impl Reap {
        fn wait_until(&mut self, deadline: Instant) -> io::Result<Option<ExitStatus>> {
            loop {
                let status = self.0.try_wait()?;
                if status.is_some() || Instant::now() >= deadline {
                    return Ok(status);
                }
                thread::yield_now();
            }
        }
    }

    impl Drop for Reap {
        fn drop(&mut self) {
            if let Ok(None) = self.0.try_wait() {
                let _ = self.0.kill();
                let _ = self.wait_until(Instant::now() + FIXTURE_GUARD);
            }
        }
    }

    let mut child = Reap(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("start the fixture"),
    );
    let stdout = child.0.stdout.take().expect("the fixture pipe");
    let (send, lines) = mpsc::channel();
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let line = line.expect("read the fixture pipe");
            if line.starts_with('@') && send.send(line).is_err() {
                return;
            }
        }
    });
    let deadline = Instant::now() + FIXTURE_GUARD;
    let next = || lines.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    for checkpoint in checkpoints {
        assert_eq!(next().as_deref(), Ok(*checkpoint), "fixture checkpoint");
    }
    assert_eq!(
        next(),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "fixture EOF"
    );
    reader.join().expect("read the fixture lines");
    let status = child
        .wait_until(deadline)
        .expect("check the fixture status")
        .expect("fixture did not exit");
    assert_eq!(status.code(), Some(code), "{status}");
}

mod gt_5_no_bypass {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::*;

    const ROLE: &str = "TOD_LISTENER_CASE_ROLE";
    const SHAPED: [&str; 8] = [
        "TOD_AUTH_TEST_BYPASS",
        "TOD_TEST_BYPASS",
        "TOD_BYPASS",
        "TOD_GATE_BYPASS",
        "TOD_INSECURE",
        "TOD_AUTH_INSECURE",
        "TOD_NO_AUTH",
        "TOD_TEST",
    ];

    pub(super) fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("a listing") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }

    pub(super) fn crate_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    pub(super) fn hits(files: &[PathBuf], needles: &[&str]) -> Vec<(PathBuf, String)> {
        let mut hits = Vec::new();
        for file in files {
            let text = std::fs::read_to_string(file).expect("a source file reads");
            for needle in needles {
                if text.contains(needle) {
                    hits.push((file.clone(), (*needle).to_owned()));
                }
            }
        }
        hits
    }

    #[test]
    fn the_workspace_implements_no_certificate_verifier_and_names_no_danger_item() {
        let mut files = Vec::new();
        sources(&crate_dir().join(".."), &mut files);
        assert!(files.len() > 50, "the workspace's sources: {}", files.len());
        let needles = [
            concat!("Client", "CertVerifier"),
            concat!("Server", "CertVerifier"),
            concat!("::dan", "ger"),
            concat!("dan", "ger::"),
        ];
        assert_eq!(hits(&files, &needles), Vec::new());
    }

    #[test]
    fn the_listeners_sources_read_no_environment_branch_on_no_feature_or_test_and_print_nothing() {
        let mut files = Vec::new();
        sources(&crate_dir().join("src"), &mut files);
        assert_eq!(files.len(), 4, "{files:?}");
        let needles = [
            "std::env",
            "env::",
            "env!",
            "var_os",
            "cfg(",
            "cfg!(",
            "cfg_attr(",
            "print!",
            "println!",
            "eprint",
            "dbg!",
            "log::",
            "tracing",
            "stderr",
            "stdout",
            "include!",
            "#[path",
        ];
        assert_eq!(hits(&files, &needles), Vec::new());
        let manifest =
            std::fs::read_to_string(crate_dir().join("Cargo.toml")).expect("the manifest");
        assert!(
            !manifest.contains("[features]"),
            "the crate declares no feature"
        );
        let planted = crate_dir().join("tests").join("listener.rs");
        assert!(
            !hits(&[planted], &needles).is_empty(),
            "the control: this file reads the environment"
        );
    }

    trait Unbuilt {
        const BY_DEFAULT: bool = false;
    }

    impl<T> Unbuilt for T {}

    struct Probe<T>(std::marker::PhantomData<T>);

    impl<T: Default> Probe<T> {
        const BY_DEFAULT: bool = true;
    }

    fn code_lines<'a>(texts: &'a [String], holds: &dyn Fn(&str) -> bool) -> Vec<&'a str> {
        let code = texts.iter().flat_map(|text| text.lines()).map(str::trim);
        let mut found: Vec<&str> = code
            .filter(|line| !line.starts_with("//") && holds(line))
            .collect();
        found.sort_unstable();
        found
    }

    #[test]
    fn the_sources_build_an_admission_in_one_expression_that_admit_alone_hands_out() {
        let mut files = Vec::new();
        sources(&crate_dir().join("src"), &mut files);
        let texts: Vec<String> = files
            .iter()
            .map(|file| std::fs::read_to_string(file).expect("a source file reads"))
            .collect();
        let lines = |holds: &dyn Fn(&str) -> bool| code_lines(&texts, holds);
        assert_eq!(
            lines(&|line| line.contains("Admission")),
            [
                "Action, Admission, Cause, Connection, Framing, Gate, PRINCIPAL, PRINCIPAL_HEADER, Refusals,",
                "Ok(Admission {",
                "fn judge(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> {",
                "impl Admission {",
                "pub struct Admission {",
                "pub type Handler = Box<dyn Fn(&Admission, &mut dyn Read) -> Answer + Send + Sync>;",
                "pub(crate) fn admit(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> {",
                "use crate::gate::{Admission, Gate, Refusals, refusal};",
            ],
            "each line of code that names the type"
        );
        let aliased = [concat!(
            "type Pass = Admission;\n",
            "fn pass() -> Pass {\n",
            "    Pass { action: Action::Health, length: 0 }\n",
            "}\n"
        )
        .to_owned()];
        assert_eq!(
            code_lines(&aliased, &|line| line.contains("Admission")),
            ["type Pass = Admission;"],
            "the control: an alias names the type on one more line"
        );
        let built = |line: &str| line.contains("Admission {") || line.contains("-> Admission");
        assert_eq!(
            code_lines(&aliased, &built),
            Vec::<&str>::new(),
            "the control: the searches below read the type's own name"
        );
        assert_eq!(
            lines(&|line| line.contains("Admission {")),
            [
                "Ok(Admission {",
                "impl Admission {",
                "pub struct Admission {",
            ],
            "the lines that open or build an `Admission`"
        );
        let built = "Ok(Admission {\n            action,\n            length,\n            principal,\n        })";
        let gate = texts.iter().find(|text| text.contains("impl Admission {"));
        let gate = gate.expect("the gate's module");
        assert_eq!(
            gate.matches(built).count(),
            1,
            "one literal names each of the three fields and no rest"
        );
        assert_eq!(
            lines(&|line| line.contains("-> Admission") || line.contains("<Admission")),
            [
                "fn judge(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> {",
                "pub(crate) fn admit(&self, connection: Connection, head: &Head) -> Result<Admission, Cause> {",
            ],
            "the functions that return an `Admission`"
        );
        assert_eq!(
            lines(&|line| line.contains("for Admission") || line.contains("macro_rules")),
            Vec::<&str>::new(),
            "no trait builds an `Admission` and no macro writes code"
        );
        let gate = texts.iter().find(|text| text.contains("impl Admission {"));
        let (_, rest) = gate
            .and_then(|text| text.split_once("impl Admission {"))
            .expect("the gate's module");
        let (methods, _) = rest.split_once("\n}\n").expect("the block's end");
        assert_eq!(methods.matches("fn ").count(), 3, "{methods}");
        assert!(!methods.contains("Self"), "{methods}");
        let by_default = (
            <Probe<tod_listener_https::Admission>>::BY_DEFAULT,
            <Probe<u64>>::BY_DEFAULT,
        );
        assert_eq!(
            by_default,
            (false, true),
            "`Admission` implements no `Default`, and the control, `u64`, does"
        );
        assert_eq!(
            lines(&|line| line.contains("Answer {")),
            ["impl Answer {", "pub struct Answer {"],
            "the control: the search reads a type that the sources build nowhere"
        );
    }

    #[test]
    fn child() {
        let Ok(role) = std::env::var(ROLE) else {
            return;
        };
        assert_eq!(role, "bypass");
        let seen = SHAPED
            .iter()
            .filter(|name| std::env::var_os(name).is_some())
            .count();
        let keys = keys();
        let serving = serve(&keys);
        println!("\n@gt5 ready");
        let mut requests = probes();
        requests.push(b"POST /v1/intake HTTP/1.1\r\nx-tod-principal: arn:case:role/front\r\nContent-Length: 2\r\n\r\n{}".to_vec());
        requests.push(b"POST /v1/intake HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec());
        for version in VERSIONS {
            let config = client(&keys, version);
            for request in &requests {
                let answer = exchange(serving.address, &config, request);
                assert_eq!(
                    answer,
                    REFUSAL,
                    "{version:?} {:?}",
                    String::from_utf8_lossy(request)
                );
            }
        }
        assert_eq!(serving.calls.load(Ordering::SeqCst), 0, "no handler ran");
        println!(
            "\n@gt5 seen {seen} refused {}",
            serving.refusals.read().direct
        );
    }

    #[test]
    fn bypass_shaped_variables_change_no_refusal() {
        let exe = std::env::current_exe().expect("the test binary");
        let mut command = Command::new(exe);
        command
            .args([
                "gt_5_no_bypass::child",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(ROLE, "bypass");
        for name in SHAPED {
            command.env(name, "1");
        }
        child_case(
            &mut command,
            &[
                "@gt5 ready",
                &format!("@gt5 seen {} refused 20", SHAPED.len()),
            ],
            0,
        );
    }
}

mod ls_1_one_bind_site {
    use std::path::PathBuf;

    use super::gt_5_no_bypass::{crate_dir, hits, sources};

    fn workspace_sources() -> (PathBuf, Vec<PathBuf>) {
        let crates = crate_dir()
            .join("..")
            .canonicalize()
            .expect("the crates' directory");
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&crates).expect("a listing") {
            let src = entry.expect("an entry").path().join("src");
            if src.is_dir() {
                sources(&src, &mut files);
            }
        }
        (crates, files)
    }

    fn relative(crates: &PathBuf, found: Vec<(PathBuf, String)>) -> Vec<(String, String)> {
        let shown = found.into_iter().map(|(file, needle)| {
            let file = file
                .strip_prefix(crates)
                .expect("under the crates")
                .display()
                .to_string();
            (file, needle)
        });
        shown.collect()
    }

    #[test]
    fn one_bind_call_stands_in_the_workspaces_sources() {
        let (crates, files) = workspace_sources();
        let needles = [
            "TcpListener::bind",
            "UdpSocket::bind",
            "UnixListener::bind",
            "UnixDatagram::bind",
            "TcpSocket",
            "listen(",
        ];
        let mut found = relative(&crates, hits(&files, &needles));
        found.sort_unstable();
        let wire = ("tod/src/serve/wire.rs".to_owned(), "listen(".to_owned());
        let expected = vec![
            (
                "tod-listener-https/src/server.rs".to_owned(),
                "TcpListener::bind".to_owned(),
            ),
            wire.clone(),
        ];
        assert_eq!(found, expected);
        let wiring = std::fs::read_to_string(crates.join(&wire.0)).expect("the wiring's source");
        let calls: Vec<&str> = wiring
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("listen("))
            .collect();
        assert_eq!(
            calls,
            [
                "let listener = listen(args, &reader, &reads.references)?;",
                "fn listen(args: &Args, reader: &Reader, references: &References) -> Result<Bound, Reason> {",
            ],
            "the wiring's one `listen(` is its own function, which binds through `Listener::bind`"
        );
        let text =
            std::fs::read_to_string(crates.join(&expected[0].0)).expect("the server's source");
        assert_eq!(text.matches("TcpListener::bind").count(), 1);
        let sockets = ["TcpListener", "UdpSocket", "UnixListener", "UnixDatagram"];
        let naming = relative(&crates, hits(&files, &sockets));
        let server = (expected[0].0.clone(), sockets[0].to_owned());
        assert_eq!(naming, [server], "the files that name a type that binds");
        let named = |text: &str| -> Vec<String> {
            let code = text.lines().map(str::trim);
            let named = code.filter(|line| {
                !line.starts_with("//") && sockets.iter().any(|socket| line.contains(socket))
            });
            named.map(str::to_owned).collect()
        };
        let lines = [
            "use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};",
            "let socket = TcpListener::bind((host, port)).map_err(failed)?;",
            "let socket = TcpListener::from(OwnedFd::from(socket));",
            "socket: TcpListener,",
        ];
        assert_eq!(named(&text), lines, "each line of code that names the type");
        let alias = "use std::net::TcpListener as Quiet;";
        let aliased =
            format!("{text}{alias}\nfn second() {{\n    let _ = Quiet::bind(\"[::1]:0\");\n}}\n");
        assert_eq!(
            aliased.matches("TcpListener::bind").count(),
            1,
            "the control: a bind through an alias adds no spelling of the first census"
        );
        assert_eq!(
            named(&aliased),
            [&lines[..], &[alias]].concat(),
            "the control: the alias names the type on one more line"
        );
    }

    #[test]
    fn no_wildcard_address_stands_in_the_workspaces_sources_outside_the_model_lanes_refusal() {
        let (crates, files) = workspace_sources();
        let needles = [
            "\"0.0.0.0",
            "\"[::]",
            "\"::\"",
            "\":::",
            "UNSPECIFIED",
            "INADDR_ANY",
            "Ipv4Addr::new(0, 0, 0, 0)",
            "Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0)",
            "from([0, 0, 0, 0])",
            "from([0; 4])",
            "from([0u8; 16])",
            "from_bits(0)",
            "Ipv4Addr::from(0",
        ];
        let found = relative(&crates, hits(&files, &needles));
        let files: Vec<&str> = found.iter().map(|(file, _)| file.as_str()).collect();
        assert!(
            files.iter().all(|file| *file == "xtask/src/model.rs"),
            "{found:?}"
        );
        assert!(
            !files.is_empty(),
            "the control: the model lane's refusal names the wildcards"
        );
        let model =
            std::fs::read_to_string(crates.join("xtask/src/model.rs")).expect("the model lane");
        for spelled in ["\"0.0.0.0:8822\"", "\"[::]:8822\"", "\":::8822\""] {
            assert!(model.contains(spelled), "the control holds {spelled}");
            assert!(
                needles.iter().any(|needle| spelled.contains(needle)),
                "a needle finds the wildcard with a port: {spelled}"
            );
        }
        let private = std::net::Ipv4Addr::new(10, 0, 0, 0);
        for private in [
            format!("\"{private}\""),
            format!("\"{private}:8822\""),
            "\"::1\"".to_owned(),
        ] {
            let hit = needles.iter().find(|needle| private.contains(*needle));
            assert_eq!(hit, None, "{private} reads as no wildcard");
        }
    }
}

mod one_tls_provider {
    use super::gt_5_no_bypass::crate_dir;
    use super::*;

    const FEATURES: [&str; 3] = ["ring", "std", "tls12"];

    fn features(line: &str) -> Vec<&str> {
        let list = line.split_once("features = [");
        let list = list.and_then(|(_, list)| list.split_once(']'));
        let (list, _) = list.unwrap_or_default();
        let features = list
            .split(',')
            .map(|feature| feature.trim().trim_matches('"'));
        features.filter(|feature| !feature.is_empty()).collect()
    }

    fn names_the_library(line: &str) -> bool {
        let rest = line.strip_prefix("rustls");
        rest.is_some_and(|rest| rest.starts_with([' ', '=', '.']))
    }

    fn faults(manifest: &str) -> Vec<&str> {
        let lines = manifest.lines().map(str::trim);
        let faulty = lines.filter(|line| {
            let other = line.contains("aws-lc") || line.contains("aws_lc");
            let set = line.contains("default-features = false") && features(line) == FEATURES;
            other || (names_the_library(line) && !set)
        });
        faulty.collect()
    }

    #[test]
    fn each_manifest_names_ring_alone_and_the_built_listener_installs_it() {
        let crates = crate_dir().join("..");
        let mut manifests = vec![crates.join("..").join("Cargo.toml")];
        for entry in std::fs::read_dir(&crates).expect("a listing") {
            let manifest = entry.expect("an entry").path().join("Cargo.toml");
            if manifest.is_file() {
                manifests.push(manifest);
            }
        }
        assert!(manifests.len() > 10, "the workspace's manifests");
        let mut naming = 0;
        for manifest in &manifests {
            let text = std::fs::read_to_string(manifest).expect("a manifest reads");
            assert_eq!(faults(&text), Vec::<&str>::new(), "{}", manifest.display());
            naming += usize::from(text.lines().any(names_the_library));
        }
        assert_eq!(naming, 2, "the listener's crate and the package `tod`");
        let own = std::fs::read_to_string(crate_dir().join("Cargo.toml")).expect("the manifest");
        let line = own.lines().find(|line| names_the_library(line));
        let line = line.expect("the listener's line for the TLS library");
        assert_eq!(features(line), FEATURES);
        for planted in [
            line.replace("\"ring\"", "\"aws_lc_rs\", \"ring\""),
            line.replace("\"ring\", ", ""),
            line.replace("default-features = false, ", ""),
            "rustls = \"0.23\"".to_owned(),
            "aws-lc-rs = \"1\"".to_owned(),
        ] {
            assert_ne!(
                planted, line,
                "the control differs from the manifest's line"
            );
            assert_eq!(faults(&planted), [planted.as_str()], "the control");
        }
        let _ = listener(&keys());
        let installed = rustls::crypto::CryptoProvider::get_default();
        let installed = installed.expect("the listener's build installs the process's provider");
        assert_eq!(
            format!("{installed:?}"),
            format!("{:?}", ring()),
            "the process's provider reads as ring's"
        );
    }
}

#[test]
fn the_working_figures_stand_at_their_values() {
    let figures = (WORKERS, HEAD, BODY, ANSWER, PAUSE);
    let expected = (
        8,
        Duration::from_secs(10),
        Duration::from_secs(30),
        Duration::from_secs(40),
        Duration::from_millis(100),
    );
    assert_eq!(figures, expected);
}

#[test]
fn a_tcp_stream_takes_the_time_left_as_its_read_and_write_timeouts() {
    let peer = std::net::TcpListener::bind("127.0.0.1:0").expect("a peer on loopback");
    let mut stream = TcpStream::connect(peer.local_addr().expect("the peer")).expect("a stream");
    let left = Duration::from_millis(3_500);
    stream.limit(left).expect("the limit");
    assert_eq!(stream.read_timeout().expect("a read timeout"), Some(left));
    assert_eq!(stream.write_timeout().expect("a write timeout"), Some(left));
}

#[test]
fn a_dropped_serving_ends_its_workers_and_closes_its_socket() {
    let keys = keys();
    let serving = serve(&keys);
    let at = serving.address;
    assert_eq!(
        exchange(
            at,
            &client(&keys, &TLS13),
            b"GET /v1/health HTTP/1.1\r\n\r\n"
        ),
        REFUSAL
    );
    drop(serving);
    let refused = TcpStream::connect(at).err().map(|error| error.kind());
    assert_eq!(refused, Some(io::ErrorKind::ConnectionRefused));
}

/// The child runs in a process of its own because its two limits bind a whole process. Its address space holds
/// `STACKS` thread stacks, so the system refuses a later worker's thread. Its descriptor table is full, so each
/// new socket of the process fails and the rollback runs with every wake connection refused a descriptor.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod a_start_that_the_system_refuses {
    use std::fs::File;
    use std::process::Command;
    use std::sync::Mutex;
    use std::thread;

    use super::*;

    pub(super) const ROLE: &str = "TOD_LISTENER_CASE_ROLE";
    /// The stack of each thread that the child spawns, which the standard library reads from `RUST_MIN_STACK`.
    const STACK: usize = 1 << 30;
    /// The child's address space in stacks, fewer than `WORKERS`.
    const STACKS: usize = 5;
    /// The size of the child's descriptor table, which bounds the descriptors that fill it.
    pub(super) const DESCRIPTORS: usize = 64;
    /// The child's exit status behind its last assertion.
    const ROLLED_BACK: i32 = 86;
    pub(super) const EMFILE: i32 = 24;

    /// `fitting` spawns threads that wait on one lock until the system refuses a thread or `WORKERS` threads
    /// wait, and returns the count that started.
    fn fitting() -> usize {
        let hold = Arc::new(Mutex::new(()));
        let held = hold.lock().expect("the hold");
        let mut probes = Vec::with_capacity(WORKERS);
        while probes.len() < WORKERS {
            let hold = Arc::clone(&hold);
            match thread::Builder::new().spawn(move || drop(hold.lock())) {
                Ok(probe) => probes.push(probe),
                Err(error) => {
                    assert_eq!(error.kind(), io::ErrorKind::WouldBlock, "{error}");
                    break;
                }
            }
        }
        drop(held);
        let fit = probes.len();
        for probe in probes {
            probe.join().expect("a probe ends");
        }
        fit
    }

    /// `descriptors` opens descriptors until the system refuses one for the full table, and returns them.
    pub(super) fn descriptors() -> Vec<File> {
        let mut held = Vec::with_capacity(DESCRIPTORS);
        held.push(File::open("/dev/null").expect("a descriptor"));
        loop {
            match held[0].try_clone() {
                Ok(next) => held.push(next),
                Err(error) => {
                    assert_eq!(error.raw_os_error(), Some(EMFILE), "{error}");
                    return held;
                }
            }
        }
    }

    #[test]
    fn child() {
        if std::env::var(ROLE).as_deref() != Ok("refused") {
            return;
        }
        let bound = listener(&keys())
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let (handler, calls) = counting();
        let fit = fitting();
        assert!(
            (2..WORKERS).contains(&fit),
            "{fit} stacks fit: the first worker starts and a later one is refused"
        );
        let held = descriptors();
        let wake = TcpStream::connect(address).map_err(|error| error.raw_os_error());
        assert_eq!(wake.err(), Some(Some(EMFILE)), "a wake connection");
        println!("\n@refused full");
        let refused = bound.serve(handler).err();
        let spawn = ListenerError::Spawn(io::ErrorKind::WouldBlock);
        assert_eq!(refused, Some(spawn), "the start's answer");
        assert_eq!(
            Arc::strong_count(&calls),
            1,
            "a worker outlives the start and holds the handler"
        );
        std::net::TcpListener::bind(address)
            .expect("the port binds on the descriptor the start closed");
        drop(held);
        println!("@rolled back");
        std::process::exit(ROLLED_BACK);
    }

    #[test]
    fn a_refused_later_worker_ends_the_start_with_each_worker_joined_and_the_port_free() {
        let limits = format!(
            "ulimit -n {DESCRIPTORS} && ulimit -v {} && exec \"$0\" \"$@\"",
            STACKS * STACK / 1024
        );
        child_case(
            Command::new("/bin/sh")
                .args(["-c", &limits])
                .arg(std::env::current_exe().expect("the test binary"))
                .args(["a_start_that_the_system_refuses::child", "--exact"])
                .args(["--nocapture", "--test-threads=1"])
                .env(ROLE, "refused")
                .env("RUST_MIN_STACK", STACK.to_string()),
            &["@refused full", "@rolled back"],
            ROLLED_BACK,
        );
    }
}

/// Each child exhausts its descriptors before the stop, so a wake connection fails with `EMFILE`.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
mod a_stop_of_a_running_listener {
    use std::fs::File;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;

    use super::a_start_that_the_system_refuses::{DESCRIPTORS, EMFILE, ROLE, descriptors};
    use super::*;

    /// The child exits with `STOPPED` after the stop's checks pass.
    const STOPPED: i32 = 88;
    /// While a task waits in `accept4`, procfs reports `ACCEPT4` in the first field of its `syscall` file.
    const ACCEPT4: &str = if cfg!(target_arch = "aarch64") {
        "242"
    } else {
        "288"
    };

    fn accepting(count: usize) -> Vec<PathBuf> {
        let waits = |task: std::io::Result<std::fs::DirEntry>| {
            let path = task.expect("a task").path();
            let call = std::fs::read_to_string(path.join("syscall")).expect("a task's system call");
            (call.split(' ').next() == Some(ACCEPT4)).then_some(path)
        };
        loop {
            let tasks = std::fs::read_dir("/proc/self/task").expect("the process's tasks");
            let idle: Vec<_> = tasks.filter_map(waits).collect();
            if idle.len() == count {
                return idle;
            }
            thread::yield_now();
        }
    }

    fn tasks() -> usize {
        let tasks = std::fs::read_dir("/proc/self/task").expect("the process's tasks");
        tasks.count()
    }

    fn full(address: SocketAddr) -> Vec<File> {
        let held = descriptors();
        let wake = TcpStream::connect(address).map_err(|error| error.raw_os_error());
        assert_eq!(wake.err(), Some(Some(EMFILE)), "a wake connection");
        held
    }

    fn freed(address: SocketAddr, calls: &Arc<AtomicUsize>, held: Vec<File>) -> ! {
        assert_eq!(
            Arc::strong_count(calls),
            1,
            "a worker outlives the stop and holds the handler"
        );
        std::net::TcpListener::bind(address)
            .expect("the port binds on a descriptor the stop closed");
        drop(held);
        println!("@stopped");
        std::process::exit(STOPPED);
    }

    fn idle() -> ! {
        let bound = listener(&keys())
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let (handler, calls) = counting();
        let before = tasks();
        let serving = bound.serve(handler).expect("the workers start");
        accepting(WORKERS);
        assert_eq!(
            tasks(),
            before + WORKERS,
            "the start adds eight tasks to the {before} of the test binary"
        );
        let held = full(address);
        println!("\n@idle full");
        drop(serving);
        freed(address, &calls, held)
    }

    fn serving() -> ! {
        let base = Instant::now();
        let accepted = std::sync::atomic::AtomicBool::new(false);
        let (reached, reaches) = mpsc::channel();
        let (release, idle) = mpsc::channel::<Vec<PathBuf>>();
        let idle = std::sync::Mutex::new(idle);
        let (expire, expired) = mpsc::channel();
        let clock: WorkerClock = Arc::new(move || {
            if !accepted.swap(true, Ordering::SeqCst) {
                return base;
            }
            reached.send(()).expect("report the first deadline check");
            let workers = idle
                .lock()
                .expect("the release")
                .recv()
                .expect("the idle workers");
            // Task-path lookups work at the descriptor limit. Idle workers exit once they observe the stop flag.
            for worker in workers {
                while worker.try_exists().expect("an idle worker's task state") {
                    thread::yield_now();
                }
            }
            expire.send(()).expect("report the deadline");
            base + HEAD
        });
        let bound = listener(&keys())
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let (handler, calls) = counting();
        let before = tasks();
        let serving = bound.serve_on(handler, clock).expect("the workers start");
        let mut peer = TcpStream::connect(address).expect("a connection");
        reaches
            .recv()
            .expect("the worker reads the clock before its first read");
        let idle = accepting(WORKERS - 1);
        assert_eq!(
            tasks(),
            before + WORKERS,
            "seven idle workers and the one that serves, beside the {before} of the test binary"
        );
        let held = full(address);
        println!("\n@serving full");
        release.send(idle).expect("identify the idle workers");
        drop(serving);
        expired
            .try_recv()
            .expect("the stop joined the worker after its deadline check");
        let mut answer = Vec::new();
        peer.read_to_end(&mut answer).expect("the connection's end");
        assert_eq!(answer, b"", "the connection ends with no HTTP byte");
        freed(address, &calls, held)
    }

    #[test]
    fn child() {
        let role = std::env::var(ROLE);
        let role = match role.as_deref() {
            Ok("idle") => idle,
            Ok("serving") => serving,
            _ => return,
        };
        role()
    }

    fn stop_case(role: &str) {
        let limit = format!("ulimit -n {DESCRIPTORS} && exec \"$0\" \"$@\"");
        child_case(
            Command::new("/bin/sh")
                .args(["-c", &limit])
                .arg(std::env::current_exe().expect("the test binary"))
                .args(["a_stop_of_a_running_listener::child", "--exact"])
                .args(["--nocapture", "--test-threads=1"])
                .env(ROLE, role),
            &[&format!("@{role} full"), "@stopped"],
            STOPPED,
        );
    }

    #[test]
    fn a_stop_with_every_worker_idle_joins_all_eight_and_frees_the_port() {
        stop_case("idle");
    }

    #[test]
    fn a_stop_while_a_worker_serves_joins_after_the_connection_ends_at_its_deadline() {
        stop_case("serving");
    }
}

#[test]
fn the_refusals_writes_take_the_time_left_to_the_answers_deadline() {
    let keys = keys();
    for version in VERSIONS {
        let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
        let duplex = Duplex::new(&client(&keys, version), head, 1, Duration::from_millis(5));
        duplex.script().per_write = 16;
        duplex.script().write_step = Duration::from_millis(250);
        assert_eq!(
            duplex.served(&listener(&keys)),
            Outcome::Refused,
            "{version:?}"
        );
        let script = duplex.script();
        assert_eq!(script.received, REFUSAL, "{version:?}");
        let writes = &script.answer_limits;
        assert!(
            writes.len() >= 5,
            "{version:?}: the refusal in short writes: {writes:?}"
        );
        for (at, left) in writes {
            assert_eq!(
                *at + *left,
                Duration::from_secs(40),
                "{version:?}: {writes:?}"
            );
        }
        assert!(
            writes[0].0 < HEAD,
            "{version:?}: the head arrived inside its deadline"
        );
        assert!(
            writes[0].0 < writes[1].0,
            "{version:?}: the writes at distinct times"
        );
        let calls: Vec<char> = script.calls.chars().collect();
        let unlimited =
            (0..calls.len()).filter(|at| calls[*at] != 'L' && (*at == 0 || calls[at - 1] != 'L'));
        assert_eq!(
            unlimited.count(),
            0,
            "{version:?}: each call follows a limit: {}",
            script.calls
        );
        assert!(script.calls.contains('F'), "{version:?}: {}", script.calls);
    }
}

#[test]
fn the_workers_read_their_accept_time_and_deadlines_from_the_clock_they_are_given() {
    let keys = keys();
    let offset = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let (base, read) = (Instant::now(), Arc::clone(&offset));
    let clock: WorkerClock =
        Arc::new(move || base + Duration::from_millis(read.load(Ordering::SeqCst)));
    let bound = listener(&keys)
        .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
        .expect("a bind on loopback");
    let address = bound.address();
    let (handler, calls) = counting();
    let _serving = bound.serve_on(handler, clock).expect("the workers start");
    let config = client(&keys, &TLS13);
    let probe = b"GET /v1/health HTTP/1.1\r\n\r\n";
    offset.store(100_000, Ordering::SeqCst);
    assert_eq!(
        exchange(address, &config, probe),
        REFUSAL,
        "the accept reads the clock"
    );
    let mut stream = handshaken(address, &config);
    offset.store(110_000, Ordering::SeqCst);
    let _ = stream.write_all(probe).and_then(|()| stream.flush());
    let mut answer = Vec::new();
    let read = stream.read_to_end(&mut answer);
    assert_eq!(
        answer, b"",
        "a head sent at the head's deadline reads no HTTP byte"
    );
    let ended = read.map_err(|error| error.kind());
    assert!(
        matches!(
            ended,
            Err(io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset)
        ),
        "the listener ends the connection at the deadline, where the probe read {ended:?}"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn the_records_of_one_flight_reach_the_transport_in_one_write() {
    let keys = keys();
    for version in VERSIONS {
        let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
        let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
        assert_eq!(
            duplex.served(&listener(&keys)),
            Outcome::Refused,
            "{version:?}"
        );
        let script = duplex.script();
        assert!(
            script.records.iter().any(|records| *records >= 2),
            "{version:?}: {:?}",
            script.records
        );
        assert!(!script.calls.contains('V'), "{version:?}: {}", script.calls);
        assert_eq!(script.received, REFUSAL, "{version:?}");
    }
}

#[test]
fn a_write_that_takes_no_byte_ends_the_connection_on_a_still_clock() {
    let keys = keys();
    for version in VERSIONS {
        for (zero, closed) in [
            (Zero::Always, Closed::Handshake),
            (Zero::Answer, Closed::Stream),
        ] {
            let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
            let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
            duplex.script().zero = zero;
            let outcome = duplex.served(&listener(&keys));
            assert_eq!(outcome, Outcome::Closed(closed), "{version:?} {closed:?}");
            let script = duplex.script();
            assert_eq!(
                script.zeros, 1,
                "{version:?} {closed:?}: one write that took no byte"
            );
            assert!(script.received.is_empty(), "{version:?} {closed:?}");
            assert!(!unframed(&script.wire), "{version:?} {closed:?}");
            assert_eq!(script.elapsed, Duration::ZERO, "{version:?} {closed:?}");
        }
    }
}

#[test]
fn a_close_alert_that_fails_after_the_whole_refusal_reads_refused() {
    let keys = keys();
    for version in VERSIONS {
        for (from, outcome, received) in [
            (REFUSAL.len(), Outcome::Refused, REFUSAL),
            (0, Outcome::Closed(Closed::Stream), &b""[..]),
        ] {
            let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
            let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
            duplex.script().fail_from = Some(from);
            assert_eq!(
                duplex.served(&listener(&keys)),
                outcome,
                "{version:?} {from}"
            );
            assert_eq!(duplex.script().received, received, "{version:?} {from}");
            assert_eq!(
                duplex.script().failed,
                [from],
                "{version:?}: the fault fired once"
            );
            assert!(!unframed(&duplex.script().wire), "{version:?} {from}");
        }
    }
}

/// `unframed` reads `wire` as TLS records: each opens with a content type from 20 to 23, the major version 3 and
/// its length. `unframed` flags bytes outside complete TLS records as possible plaintext.
fn unframed(wire: &[u8]) -> bool {
    let mut rest = wire;
    while let [kind, 3, _, high, low, after @ ..] = rest {
        let length = usize::from(u16::from_be_bytes([*high, *low]));
        if !(20..=23).contains(kind) || after.len() < length {
            return true;
        }
        rest = &after[length..];
    }
    !rest.is_empty() || wire.windows(5).any(|window| window == b"HTTP/")
}

#[test]
fn the_wire_check_reads_whole_tls_records_and_finds_each_byte_outside_one() {
    let alert = [21, 3, 3, 0, 2, 2, 50];
    let data = [&[23, 3, 3, 0, 5][..], b"HTTP/"].concat();
    assert!(!unframed(b"") && !unframed(&alert));
    assert!(!unframed(&[alert, alert].concat()));
    for plain in [&b"HTTP"[..], b"H", b"HTTP/1.1 403 Forbidden\r\n\r\n"] {
        assert!(unframed(plain), "{plain:?}");
        assert!(unframed(&[&alert[..], plain].concat()), "{plain:?}");
        assert!(unframed(&[plain, &alert[..]].concat()), "{plain:?}");
    }
    assert!(unframed(&alert[..6]), "a record cut inside its body");
    assert!(unframed(&alert[..3]), "a record cut inside its header");
    assert!(unframed(&[24, 3, 3, 0, 0]), "a content type past 23");
    assert!(unframed(&[21, 2, 0, 0, 0]), "a major version other than 3");
    assert!(unframed(&data), "a whole record that holds the marker");
}

#[test]
fn a_head_that_completes_at_its_deadline_closes_with_no_http_byte() {
    let keys = keys();
    let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
    for version in VERSIONS {
        for (after, outcome, count) in [
            (HEAD, Outcome::Closed(Closed::Deadline), 0),
            (HEAD - Duration::from_nanos(1), Outcome::Refused, 1),
        ] {
            let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
            duplex.script().after_step = after;
            let gate = Gate::unwired();
            let refusals = gate.refusals();
            let listener = Listener::new(&keys.key, &keys.chain, gate).expect("the listener");
            assert_eq!(duplex.served(&listener), outcome, "{version:?} {after:?}");
            assert_eq!(refusals.read().direct, count, "{version:?} {after:?}");
            let script = duplex.script();
            assert_eq!(
                script.elapsed, after,
                "{version:?}: one read after the handshake"
            );
            let expected: &[u8] = if count == 0 { b"" } else { REFUSAL };
            assert_eq!(script.received, expected, "{version:?} {after:?}");
            assert!(!unframed(&script.wire), "{version:?} {after:?}");
        }
    }
}

#[test]
fn a_deadline_that_passes_inside_the_answers_last_write_enters_no_flush() {
    let keys = keys();
    let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
    for version in VERSIONS {
        let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
        duplex.script().write_step = ANSWER;
        let outcome = duplex.served(&listener(&keys));
        assert_eq!(outcome, Outcome::Closed(Closed::Deadline), "{version:?}");
        let script = duplex.script();
        assert!(
            script.calls.ends_with("LW"),
            "{version:?}: {}",
            script.calls
        );
        assert_eq!(
            script.received, REFUSAL,
            "{version:?}: the write before the flush"
        );
    }
}

#[test]
fn a_client_that_trusts_the_root_alone_verifies_the_leaf_through_the_sent_intermediate() {
    let authority = |params: &mut CertificateParams, name: &str| {
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
    };
    let root_key = KeyPair::generate().expect("a key");
    let mut root = CertificateParams::new(Vec::new()).expect("parameters");
    authority(&mut root, "case root");
    let root_cert = root.self_signed(&root_key).expect("the root");
    let middle_key = KeyPair::generate().expect("a key");
    let mut middle = CertificateParams::new(Vec::new()).expect("parameters");
    authority(&mut middle, "case intermediate");
    let middle_cert = middle
        .signed_by(&middle_key, &Issuer::new(root, root_key))
        .expect("the intermediate");
    let leaf_key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
    let leaf = leaf
        .signed_by(&leaf_key, &Issuer::new(middle, middle_key))
        .expect("the leaf");
    let chained = Keys {
        key: leaf_key.serialize_pem(),
        chain: leaf.pem() + &middle_cert.pem(),
        authority: root_cert.der().clone(),
    };
    let probe = b"GET /v1/health HTTP/1.1\r\n\r\n";
    let serving = serve(&chained);
    for version in VERSIONS {
        let answer = exchange(serving.address, &client(&chained, version), probe);
        assert_eq!(answer, REFUSAL, "{version:?}");
    }
    let alone = Keys {
        chain: leaf.pem(),
        ..chained
    };
    let serving = serve(&alone);
    for version in VERSIONS {
        let name = ServerName::try_from("localhost").expect("a name");
        let tls = ClientConnection::new(client(&alone, version), name).expect("a client");
        let socket = TcpStream::connect(serving.address).expect("a connection");
        let mut stream = StreamOwned::new(tls, socket);
        let error = loop {
            match stream.conn.complete_io(&mut stream.sock) {
                Err(error) => break error,
                Ok(_) => assert!(
                    stream.conn.is_handshaking(),
                    "{version:?}: the leaf alone verifies"
                ),
            }
        };
        let cause = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>());
        let unknown = rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer);
        assert_eq!(cause, Some(&unknown), "{version:?}: {error:?}");
    }
}
