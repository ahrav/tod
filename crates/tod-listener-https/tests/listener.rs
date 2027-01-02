use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, IsCa, Issuer, KeyPair,
};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName};
use rustls::version::{TLS12, TLS13};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned, SupportedProtocolVersion,
};
use tod_listener_https::{
    ANCHOR_BYTES, ANSWER, Action, Answer, BODY, CHAIN_BYTES, Closed, Code, Cutoff, Gate, HEAD,
    Handler, HeadError, Listener, ListenerError, Outcome, PAUSE, PRINCIPAL_BYTES, PRINCIPAL_HEADER,
    Query, Refusals, Refused, Serving, Transport, WORKERS, WorkerClock,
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
    let guard = Some(FIXTURE_GUARD);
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
/// read queues `on_late` and, where `closes` is set, the client's close alert behind it. `late_out` holds the
/// client's whole TLS output written in late reads, before `per_read` splits its delivery.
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
    closes: bool,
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
    late_out: Vec<u8>,
    interrupted: Option<(bool, usize, Duration)>,
    interrupted_reads: Option<(bool, usize, Duration)>,
    broken: Option<(bool, usize, Duration)>,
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
            closes: false,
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
            late_out: Vec::new(),
            interrupted: None,
            interrupted_reads: None,
            broken: None,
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
        let shaking = script.client.is_handshaking();
        let refill = script.at == script.out.len() && !script.client.wants_write();
        if let Some((of_the_body, left @ 1.., takes)) = script.interrupted_reads
            && if of_the_body {
                !shaking && refill
            } else {
                shaking
            }
        {
            script.interrupted_reads = Some((of_the_body, left - 1, takes));
            script.elapsed += takes;
            return Err(io::ErrorKind::Interrupted.into());
        }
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
                if std::mem::take(&mut script.closes) {
                    script.client.send_close_notify();
                }
                while script.client.wants_write() {
                    script.client.write_tls(&mut script.out)?;
                }
                script.late_out.extend_from_slice(&script.out);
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
        if let Some((of_the_answer, left @ 1.., takes)) = script.interrupted
            && of_the_answer == answering
        {
            script.interrupted = Some((answering, left - 1, takes));
            script.elapsed += takes;
            return Err(io::ErrorKind::Interrupted.into());
        }
        if let Some((of_the_answer, left @ 1.., takes)) = script.broken
            && of_the_answer == answering
        {
            script.broken = Some((answering, left - 1, takes));
            script.elapsed += takes;
            return Err(io::ErrorKind::BrokenPipe.into());
        }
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
        let guard = Some(FIXTURE_GUARD);
        plain
            .set_read_timeout(guard)
            .expect("the probe's hang guard");
        plain
            .set_write_timeout(guard)
            .expect("the probe's hang guard");
        plain
            .write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .expect("the plaintext reaches the listener's socket");
        let mut answer = Vec::new();
        plain
            .read_to_end(&mut answer)
            .expect("the listener closes the socket inside the guard");
        assert!(!unframed(&answer), "{answer:?}");
        assert!(alerts(&answer), "{answer:?}");
        let config = client(&keys, &TLS13);
        let gate = Gate::unwired();
        let refusals = gate.refusals();
        let unwired = Listener::new(&keys.key, &keys.chain, gate).expect("the listener");
        for request in [
            &b"GET /v1/health HTTP/9.9\r\n\r\n"[..],
            b"GET /v1/health HTTP/1.1\r\nX Y: z\r\n\r\n",
        ] {
            let shown = String::from_utf8_lossy(request);
            let duplex = Duplex::new(&config, request, usize::MAX, Duration::ZERO);
            let malformed = Outcome::Closed(Closed::Head(HeadError::Malformed));
            assert_eq!(duplex.served(&unwired), malformed, "{shown:?}");
            let script = duplex.script();
            assert_eq!(script.received, b"", "{shown:?}");
            assert!(!unframed(&script.wire), "{shown:?}");
            let live = exchange(serving.address, &config, request);
            assert_eq!(live, b"", "{shown:?}: the bound listener's workers");
        }
        assert_eq!(serving.calls.load(Ordering::SeqCst), 0);
        assert_eq!(serving.refusals.read().direct, 0);
        assert_eq!(refusals.read().direct, 0);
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
    fn an_oversized_buffered_head_leaves_every_plaintext_byte_past_the_limit() {
        let mut input = sized(16_385);
        input.extend_from_slice(b"buffered suffix");
        let mut remaining = input.as_slice();
        let result = tod_listener_https::read_head(&mut remaining);
        assert_eq!(result.err(), Some(HeadError::Long));
        assert_eq!(remaining, b"\nbuffered suffix");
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

    pub(super) const JUNK: &str =
        "-----BEGIN CERTIFICATE-----\nbm90IGEgY2VydGlmaWNhdGU=\n-----END CERTIFICATE-----\n";
    pub(super) const UNDECODED: &str =
        "-----BEGIN CERTIFICATE-----\n!!!!\n-----END CERTIFICATE-----\n";

    pub(super) fn restarted(pem: &str, end: &str) -> String {
        let mut lines: Vec<&str> = pem.lines().collect();
        lines.insert(2, lines[0]);
        lines.join(end) + end
    }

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
        let over = format!("{chain}{}", "\n".repeat(CHAIN_BYTES + 1 - chain.len()));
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
            (key.clone(), restarted(&chain, "\r"), ListenerError::Chain),
            (key.clone(), over, ListenerError::Chain),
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
        assert_eq!(CHAIN_BYTES, 16_384);
        let at = "\n".repeat(CHAIN_BYTES - keys.chain.len()) + &keys.chain;
        assert!(
            Listener::new(&keys.key, &at, Gate::unwired()).is_ok(),
            "the control: a chain at the bound"
        );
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
                "ANCHOR_BYTES, Action, Admission, Cause, Connection, Framing, Gate, PRINCIPAL_BYTES,",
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
        let built = "Ok(Admission {\n            action,\n            query,\n            length,\n            principal,\n        })";
        let gate = texts.iter().find(|text| text.contains("impl Admission {"));
        let gate = gate.expect("the gate's module");
        assert_eq!(
            gate.matches(built).count(),
            1,
            "one literal names each of the four fields and no rest"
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
        let signatures = methods.lines().filter(|line| line.contains("fn "));
        assert_eq!(
            signatures.map(str::trim).collect::<Vec<_>>(),
            [
                "pub fn action(&self) -> Action {",
                "pub fn query(&self) -> Query {",
                "pub fn length(&self) -> u64 {",
                "pub fn principal(&self) -> &str {",
            ],
            "the methods of an `Admission`, in order"
        );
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
    fn the_sources_read_a_heads_headers_by_three_names_alone() {
        let mut files = Vec::new();
        sources(&crate_dir().join("src"), &mut files);
        let texts: Vec<String> = files
            .iter()
            .map(|file| std::fs::read_to_string(file).expect("a source file reads"))
            .collect();
        let reads = |line: &str| line.contains("values(") || line.contains("headers");
        assert_eq!(
            code_lines(&texts, &reads),
            [
                ".headers",
                "headers: Vec<(String, Vec<u8>)>,",
                "headers: request",
                "if head.values(\"transfer-encoding\").next().is_some() {",
                "let declared = head.values(\"content-length\").next().is_some();",
                "let mut lengths = head.values(\"content-length\");",
                "let mut values = head.values(PRINCIPAL_HEADER);",
                "let named = self.headers.iter();",
            ],
            "each line of code that reads a head's headers"
        );
        let planted = [concat!(
            "if connection == Connection::Direct && head.values(\"x-verified\").next().is_none() {\n",
            "    return Err(Cause::Direct);\n",
            "}\n"
        )
        .to_owned()];
        assert_eq!(
            code_lines(&planted, &reads).len(),
            1,
            "the control: a verdict read from a fourth header is one more line"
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
        files.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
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
        let found = relative(&crates, hits(&files, &needles));
        let expected = ["tod-listener-https/src/server.rs", "tod/src/link/http.rs"]
            .map(|file| (file.to_owned(), "TcpListener::bind".to_owned()));
        assert_eq!(found, expected);
        let wiring = std::fs::read_to_string(crates.join("tod/src/serve/wire.rs"))
            .expect("the wiring's source");
        let calls: Vec<&str> = wiring
            .lines()
            .map(str::trim)
            .filter(|line| line.contains("bound("))
            .collect();
        assert_eq!(
            calls,
            [
                "let listener = bound(args, &reader, &reads.references)?;",
                "fn bound(args: &Args, reader: &Reader, references: &References) -> Result<(Bound, Gated), Refusal> {",
            ],
            "the wiring's one `bound(` is its own function, which binds through `Listener::bind`"
        );
        let text =
            std::fs::read_to_string(crates.join(&expected[0].0)).expect("the server's source");
        assert_eq!(text.matches("TcpListener::bind").count(), 1);
        let link = std::fs::read_to_string(crates.join(&expected[1].0)).expect("the link's source");
        assert_eq!(link.matches("TcpListener::bind").count(), 1);
        let read = |file| std::fs::read_to_string(file).expect("a source file");
        let texts: Vec<String> = files.iter().map(read).collect();
        let lines = texts.iter().flat_map(|text| text.lines().map(str::trim));
        let binds: Vec<&str> = lines
            .filter(|line| line.contains("link_listener"))
            .collect();
        assert_eq!(
            binds,
            [
                "pub fn link_listener(port: Option<NonZeroU16>) -> io::Result<(TcpListener, u16)> {",
                "let (listener, port) = http::link_listener(link.port).map_err(|_| Unstarted::Listener)?;",
            ],
            "the link's one bind is its own function, called on one line of the word's run"
        );
        let sockets = ["TcpListener", "UdpSocket", "UnixListener", "UnixDatagram"];
        let naming = relative(&crates, hits(&files, &sockets));
        let binding = expected.map(|(file, _)| (file, sockets[0].to_owned()));
        assert_eq!(naming, binding, "the files that name a type that binds");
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
        assert_eq!(naming, 3, "the listener, `tod-front` and the package `tod`");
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
fn an_interrupted_write_goes_on_until_its_deadline() {
    let keys = keys();
    let second = Duration::from_secs(1);
    for version in VERSIONS {
        for (answering, deadline) in [(false, HEAD), (true, ANSWER)] {
            for (count, outcome, received) in [
                (3, Outcome::Refused, REFUSAL),
                (100, Outcome::Closed(Closed::Deadline), &b""[..]),
            ] {
                let row = format!("{version:?} {answering} {count}");
                let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
                let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
                duplex.script().interrupted = Some((answering, count, second));
                assert_eq!(duplex.served(&listener(&keys)), outcome, "{row}");
                let script = duplex.script();
                assert_eq!(script.received, received, "{row}");
                let ended = if received.is_empty() {
                    deadline
                } else {
                    3 * second
                };
                assert_eq!(script.elapsed, ended, "{row}: the clock at the end");
                assert!(!unframed(&script.wire), "{row}");
                let limited = script.calls.matches("LW").count();
                assert_eq!(
                    limited,
                    script.calls.matches('W').count(),
                    "{row}: {}",
                    script.calls
                );
            }
        }
    }
}

#[test]
fn a_broken_write_is_not_asked_again() {
    let keys = keys();
    let second = Duration::from_secs(1);
    for version in VERSIONS {
        for (answering, outcome) in [
            (false, Outcome::Closed(Closed::Handshake)),
            (true, Outcome::Closed(Closed::Stream)),
        ] {
            let row = format!("{version:?} {answering}");
            let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
            let duplex = Duplex::new(&client(&keys, version), head, usize::MAX, Duration::ZERO);
            duplex.script().broken = Some((answering, 3, second));
            assert_eq!(duplex.served(&listener(&keys)), outcome, "{row}");
            let script = duplex.script();
            assert_eq!(
                script.broken,
                Some((answering, 2, second)),
                "{row}: one write fails"
            );
            assert_eq!(script.received, b"", "{row}");
            assert_eq!(script.elapsed, second, "{row}: the clock at the end");
            assert!(!unframed(&script.wire), "{row}");
        }
    }
}

#[test]
fn an_interrupted_read_goes_on_until_its_deadline() {
    let keys = keys();
    let front = front("case front");
    let lines = format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\nContent-Length: 10\r\n");
    let head = request("POST", "/v1/intake", &lines, b"abc");
    let second = Duration::from_secs(1);
    for version in VERSIONS {
        for (of_the_body, deadline) in [(false, HEAD), (true, BODY)] {
            for (count, outcome) in [
                (3, Outcome::Answered(Code::Ok)),
                (100, Outcome::Closed(Closed::Deadline)),
            ] {
                let row = format!("{version:?} {of_the_body} {count}");
                let config = presenting(&keys, version, &front);
                let duplex = Duplex::new(&config, &head, usize::MAX, Duration::ZERO);
                duplex.script().on_late = b"defghij".to_vec();
                duplex.script().interrupted_reads = Some((of_the_body, count, second));
                let (listener, _) = wired(&keys, &front.pem);
                let (handler, log) = recording();
                assert_eq!(duplex.handled(&listener, &handler), outcome, "{row}");
                let bodies: Vec<_> = seen(&log).into_iter().map(|seen| seen.body).collect();
                let script = duplex.script();
                if outcome == Outcome::Answered(Code::Ok) {
                    assert_eq!(bodies, [b"abcdefghij"], "{row}");
                    assert_eq!(script.received, answered(), "{row}");
                    assert_eq!(script.elapsed, 3 * second, "{row}");
                } else {
                    let read: &[&[u8]] = if of_the_body { &[b"abc"] } else { &[] };
                    assert_eq!(bodies, read, "{row}");
                    assert!(script.received.is_empty(), "{row}: no HTTP byte");
                    assert_eq!(script.elapsed, deadline, "{row}");
                }
                assert_eq!(
                    script.calls.matches("LR").count(),
                    script.calls.matches('R').count(),
                    "{row}: {}",
                    script.calls
                );
            }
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
    !rest.is_empty()
}

/// `alerts` holds for a `wire` of whole TLS alert records in the clear, two bytes of level and description each,
/// and for an empty `wire`. The plaintext HTTP probe reaches the listener before TLS key exchange, so any TLS
/// alert the listener sends is in the clear.
fn alerts(wire: &[u8]) -> bool {
    let mut rest = wire;
    while let [21, 3, _, 0, 2, _, _, after @ ..] = rest {
        rest = after;
    }
    rest.is_empty()
}

#[test]
fn the_wire_check_reads_whole_tls_records_and_finds_each_byte_outside_one() {
    let alert = [21, 3, 3, 0, 2, 2, 50];
    let data = [&[23, 3, 3, 0, 5][..], b"HTTP/"].concat();
    assert!(!unframed(b"") && !unframed(&alert));
    assert!(!unframed(&[alert, alert].concat()));
    assert!(alerts(b"") && alerts(&alert));
    assert!(alerts(&[alert, alert].concat()));
    for plain in [&b"HTTP"[..], b"H", b"HTTP/1.1 403 Forbidden\r\n\r\n"] {
        assert!(unframed(plain), "{plain:?}");
        assert!(unframed(&[&alert[..], plain].concat()), "{plain:?}");
        assert!(unframed(&[plain, &alert[..]].concat()), "{plain:?}");
        assert!(!alerts(plain), "{plain:?}");
        assert!(!alerts(&[&alert[..], plain].concat()), "{plain:?}");
        assert!(!alerts(&[plain, &alert[..]].concat()), "{plain:?}");
    }
    assert!(unframed(&alert[..6]), "a record cut inside its body");
    assert!(unframed(&alert[..3]), "a record cut inside its header");
    assert!(unframed(&[24, 3, 3, 0, 0]), "a content type past 23");
    assert!(unframed(&[21, 2, 0, 0, 0]), "a major version other than 3");
    assert!(!unframed(&data), "a framed payload can contain HTTP/");
    assert!(!alerts(&alert[..6]), "an alert cut inside its body");
    assert!(!alerts(&alert[..3]), "an alert cut inside its header");
    assert!(
        !alerts(&[21, 2, 3, 0, 2, 2, 50]),
        "a major version other than 3"
    );
    assert!(!alerts(&data), "a whole record of application data");
    assert!(
        !alerts(&[&alert[..], &data].concat()),
        "an alert, then data"
    );
    let long = [&[21, 3, 3, 0, 5][..], b"HTTP/"].concat();
    assert!(!alerts(&long), "an alert record of another length than 2");
    for kind in [20, 22] {
        let other = [kind, 3, 3, 0, 2, 2, 50];
        assert!(!unframed(&other) && !alerts(&other), "content type {kind}");
    }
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

/// `Front` holds a certificate as PEM text and as DER bytes, and its private key as PKCS #8 DER bytes.
struct Front {
    pem: String,
    der: CertificateDer<'static>,
    key: Vec<u8>,
}

fn named(name: &str) -> CertificateParams {
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    params
}

fn front(name: &str) -> Front {
    let key = KeyPair::generate().expect("a key");
    let cert = named(name)
        .self_signed(&key)
        .expect("the front's certificate");
    Front {
        pem: cert.pem(),
        der: cert.der().clone(),
        key: key.serialize_der(),
    }
}

fn authority(count: usize) -> (String, Vec<Front>) {
    let (root, leaves) = issuing(count);
    (root.pem, leaves)
}

/// `issuing` returns an authority's self-signed certificate with its key, and `count` leaves that it signs.
fn issuing(count: usize) -> (Front, Vec<Front>) {
    let key = KeyPair::generate().expect("a key");
    let mut params = named("case authority");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let cert = params.self_signed(&key).expect("the authority");
    let root = Front {
        pem: cert.pem(),
        der: cert.der().clone(),
        key: key.serialize_der(),
    };
    let issuer = Issuer::new(params, key);
    let leaf = |at: usize| {
        let key = KeyPair::generate().expect("a key");
        let name = format!("case leaf {at}");
        let cert = named(&name).signed_by(&key, &issuer).expect("a leaf");
        Front {
            pem: cert.pem(),
            der: cert.der().clone(),
            key: key.serialize_der(),
        }
    };
    (root, (0..count).map(leaf).collect())
}

fn presenting(
    keys: &Keys,
    version: &'static SupportedProtocolVersion,
    front: &Front,
) -> Arc<ClientConfig> {
    let key = PrivatePkcs8KeyDer::from(front.key.clone());
    let certified =
        versioned(keys, version).with_client_auth_cert(vec![front.der.clone()], key.into());
    Arc::new(certified.expect("the client's certificate"))
}

fn wired(keys: &Keys, bundle: &str) -> (Listener, Refusals) {
    let gate = Gate::anchored(bundle).expect("the trust anchor");
    let refusals = gate.refusals();
    let listener = Listener::new(&keys.key, &keys.chain, gate).expect("the wired listener");
    (listener, refusals)
}

/// `Seen` pairs an admission's action, principal and length with the body bytes the handler read, partial
/// ones included where `ended` is an error.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    action: Action,
    query: Query,
    principal: String,
    length: u64,
    body: Vec<u8>,
    ended: Result<(), io::ErrorKind>,
}

type Log = Arc<Mutex<Vec<Seen>>>;

fn seen(log: &Log) -> Vec<Seen> {
    log.lock().expect("the handler's log").clone()
}

fn answered() -> Vec<u8> {
    Answer {
        code: Code::Ok,
        body: b"{}".to_vec(),
    }
    .bytes()
}

/// On a body read error, the handler records the error kind in `Seen::ended` and still returns `Code::Ok`.
fn recording() -> (Handler, Log) {
    let log = Log::default();
    let kept = Arc::clone(&log);
    let handler: Handler = Box::new(move |admission, body| {
        let mut read = Vec::new();
        let ended = body.read_to_end(&mut read).map(|_| ());
        kept.lock().expect("the handler's log").push(Seen {
            action: admission.action(),
            query: admission.query(),
            principal: admission.principal().to_owned(),
            length: admission.length(),
            body: read,
            ended: ended.map_err(|error| error.kind()),
        });
        Answer {
            code: Code::Ok,
            body: b"{}".to_vec(),
        }
    });
    (handler, log)
}

struct Wired {
    _serving: Serving,
    address: SocketAddr,
    refusals: Refusals,
    log: Log,
}

fn serve_wired(keys: &Keys, bundle: &str) -> Wired {
    let (listener, refusals) = wired(keys, bundle);
    let bound = listener
        .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
        .expect("a bind on loopback");
    let address = bound.address();
    let (handler, log) = recording();
    let serving = bound.serve(handler).expect("the workers start");
    Wired {
        _serving: serving,
        address,
        refusals,
        log,
    }
}

/// `talk` preserves partial plaintext on read errors; `WouldBlock` and `TimedOut` fail the probe.
fn talk(
    at: SocketAddr,
    config: &Arc<ClientConfig>,
    request: &[u8],
) -> (Vec<u8>, Result<(), io::ErrorKind>) {
    let mut stream = handshaken(at, config);
    let _ = stream.write_all(request).and_then(|()| stream.flush());
    let mut answer = Vec::new();
    let read = stream.read_to_end(&mut answer).map(|_| ());
    let read = read.map_err(|error| error.kind());
    let late = matches!(
        read,
        Err(io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
    );
    assert!(!late, "the probe ran past its hang guard");
    (answer, read)
}

fn request(method: &str, target: &str, lines: &str, body: &[u8]) -> Vec<u8> {
    let head = format!("{method} {target} HTTP/1.1\r\nHost: localhost\r\n{lines}\r\n");
    [head.as_bytes(), body].concat()
}

fn principal(method: &str, target: &str, value: &str, body: &[u8]) -> Vec<u8> {
    let lines = format!(
        "{PRINCIPAL_HEADER}: {value}\r\nContent-Length: {}\r\n",
        body.len()
    );
    request(method, target, &lines, body)
}

const PAIRS: [(&str, &str, Action); 4] = [
    ("POST", "/v1/intake", Action::Intake),
    ("GET", "/v1/health", Action::Health),
    ("GET", "/v1/reports", Action::Reports),
    ("POST", "/v1/operator", Action::Operator),
];

/// `Tape` captures incoming TLS bytes before rustls decrypts them.
struct Tape {
    socket: TcpStream,
    read: Vec<u8>,
}

impl Read for Tape {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.socket.read(buf)?;
        self.read.extend_from_slice(&buf[..read]);
        Ok(read)
    }
}

impl Write for Tape {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.socket.write(bytes)
    }

    fn write_vectored(&mut self, bufs: &[io::IoSlice<'_>]) -> io::Result<usize> {
        self.socket.write_vectored(bufs)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

fn taped(at: SocketAddr, config: &Arc<ClientConfig>) -> StreamOwned<ClientConnection, Tape> {
    let name = ServerName::try_from("localhost").expect("a name");
    let tls = ClientConnection::new(Arc::clone(config), name).expect("a client");
    let socket = TcpStream::connect(at).expect("a connection");
    let guard = Some(FIXTURE_GUARD);
    socket
        .set_read_timeout(guard)
        .expect("the probe's hang guard");
    socket
        .set_write_timeout(guard)
        .expect("the probe's hang guard");
    let read = Vec::new();
    StreamOwned::new(tls, Tape { socket, read })
}

fn alert(error: &io::Error) -> Option<&rustls::Error> {
    let inner = error.get_ref();
    inner.and_then(|inner| inner.downcast_ref::<rustls::Error>())
}

impl Duplex {
    fn handled(&self, listener: &Listener, handler: &Handler) -> Outcome {
        let base = Instant::now();
        let clock = self.clone();
        let now = move || base + clock.0.borrow().elapsed;
        listener.connection(self.clone(), base, &now, handler)
    }
}

/// `records` counts complete TLS records in `wire` using their declared lengths.
fn records(wire: &[u8]) -> usize {
    let (mut at, mut records) = (0, 0);
    while at + 5 <= wire.len() {
        at += 5 + usize::from(u16::from_be_bytes([wire[at + 3], wire[at + 4]]));
        records += usize::from(at <= wire.len());
    }
    records
}

mod gt_6_verified_connection_only {
    use rustls::AlertDescription;
    use rustls::pki_types::pem::PemObject;

    use super::*;

    fn element(bytes: &[u8]) -> (u8, &[u8], &[u8]) {
        let [tag, first, rest @ ..] = bytes else {
            panic!("a DER element: {bytes:?}");
        };
        let (length, rest) = if *first < 0x80 {
            (usize::from(*first), rest)
        } else {
            let (digits, rest) = rest.split_at(usize::from(first & 0x7f));
            let length = digits
                .iter()
                .fold(0, |length, digit| length << 8 | usize::from(*digit));
            (length, rest)
        };
        let (contents, behind) = rest.split_at(length);
        (*tag, contents, behind)
    }

    /// `fields` returns the tag and contents of each field of a certificate's `TBSCertificate`.
    fn fields(der: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let (_, certificate, _) = element(der);
        let (_, mut tbs, _) = element(certificate);
        let mut fields = Vec::new();
        while !tbs.is_empty() {
            let (tag, contents, behind) = element(tbs);
            fields.push((tag, contents.to_vec()));
            tbs = behind;
        }
        fields
    }

    #[test]
    fn the_fronts_certificate_is_self_signed_and_holds_no_extension() {
        let front = front("case front");
        let tbs = fields(&front.der);
        let tags: Vec<u8> = tbs.iter().map(|(tag, _)| *tag).collect();
        assert_eq!(
            tags,
            [0xA0, 0x02, 0x30, 0x30, 0x30, 0x30, 0x30],
            "version, serial, signature, issuer, validity, subject and key, and no extensions"
        );
        assert_eq!(tbs[3], tbs[5], "the issuer is the subject");
        let key = KeyPair::generate().expect("a key");
        let control = CertificateParams::new(vec!["localhost".to_owned()]).expect("parameters");
        let control = control.self_signed(&key).expect("the control");
        let tags: Vec<u8> = fields(control.der()).iter().map(|(tag, _)| *tag).collect();
        assert_eq!(
            tags.last(),
            Some(&0xA3),
            "the control: a certificate with a name holds the extensions field"
        );
    }

    #[test]
    fn a_certificate_equal_to_the_anchors_is_admitted_over_tls_1_2_and_1_3() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            let answer = talk(served.address, &config, &probe);
            assert_eq!(answer, (answered(), Ok(())), "{version:?}");
        }
        let admitted = Seen {
            query: Query::default(),
            action: Action::Health,
            principal: "arn:case:role/front".to_owned(),
            length: 0,
            body: Vec::new(),
            ended: Ok(()),
        };
        assert_eq!(seen(&served.log), [admitted.clone(), admitted]);
        let none = Refused {
            direct: 0,
            verified: 0,
        };
        assert_eq!(served.refusals.read(), none);
    }

    #[test]
    fn a_bundle_of_two_certificates_admits_either() {
        let keys = keys();
        let (one, two) = (front("case front one"), front("case front two"));
        let served = serve_wired(&keys, &format!("{}{}", one.pem, two.pem));
        for version in VERSIONS {
            for (at, presented) in [&one, &two].into_iter().enumerate() {
                let value = format!("arn:case:role/front-{at}");
                let probe = principal("GET", "/v1/reports", &value, b"");
                let config = presenting(&keys, version, presented);
                let answer = talk(served.address, &config, &probe);
                assert_eq!(answer, (answered(), Ok(())), "{version:?} certificate {at}");
            }
        }
        let principals: Vec<String> = seen(&served.log)
            .into_iter()
            .map(|seen| seen.principal)
            .collect();
        let expected = ["arn:case:role/front-0", "arn:case:role/front-1"].repeat(2);
        assert_eq!(principals, expected);
        assert_eq!(served.refusals.read().verified, 0);
    }

    #[test]
    fn a_second_leaf_of_an_authority_in_the_bundle_and_no_certificate_read_the_refusal_as_direct() {
        let keys = keys();
        let (issuer, leaves) = authority(2);
        let served = serve_wired(&keys, &format!("{issuer}{}", leaves[0].pem));
        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        let mut bare = Refused {
            direct: 0,
            verified: 0,
        };
        for version in VERSIONS {
            let ahead = served.refusals.read();
            let first = talk(
                served.address,
                &presenting(&keys, version, &leaves[0]),
                &probe,
            );
            assert_eq!(
                first,
                (answered(), Ok(())),
                "{version:?}: the leaf in the bundle"
            );
            let second = talk(
                served.address,
                &presenting(&keys, version, &leaves[1]),
                &probe,
            );
            assert_eq!(
                second,
                (REFUSAL.to_vec(), Ok(())),
                "{version:?}: the leaf that verifies and equals no certificate of the bundle"
            );
            let none = talk(served.address, &client(&keys, version), &probe);
            assert_eq!(
                none,
                (REFUSAL.to_vec(), Ok(())),
                "{version:?}: no certificate"
            );
            let behind = served.refusals.read();
            bare.direct += behind.direct - ahead.direct;
            bare.verified += behind.verified - ahead.verified;
            let authority =
                CertificateDer::from_pem_slice(issuer.as_bytes()).expect("the authority");
            for tail in [authority, leaves[0].der.clone()] {
                let key = PrivatePkcs8KeyDer::from(leaves[1].key.clone());
                let chain = vec![leaves[1].der.clone(), tail];
                let config = versioned(&keys, version).with_client_auth_cert(chain, key.into());
                let config = Arc::new(config.expect("the client's chain"));
                let chained = talk(served.address, &config, &probe);
                assert_eq!(
                    chained,
                    (REFUSAL.to_vec(), Ok(())),
                    "{version:?}: a chain whose leaf equals no certificate of the bundle and whose tail does"
                );
            }
        }
        assert_eq!(
            seen(&served.log).len(),
            2,
            "the two admissions of the first leaf"
        );
        let direct = Refused {
            direct: 8,
            verified: 0,
        };
        assert_eq!(served.refusals.read(), direct);
        let direct = Refused {
            direct: 4,
            verified: 0,
        };
        assert_eq!(
            bare, direct,
            "the unequal leaf and no certificate, counted ahead of each version's chains"
        );
    }

    fn issued(key: &KeyPair, serial: u64) -> Front {
        let mut params = named("case front");
        params.serial_number = Some(serial.into());
        let cert = params.self_signed(key).expect("the front's certificate");
        Front {
            pem: cert.pem(),
            der: cert.der().clone(),
            key: key.serialize_der(),
        }
    }

    #[test]
    fn a_certificate_issued_again_for_the_fronts_key_and_name_reads_the_refusal_as_direct() {
        let keys = keys();
        let key = KeyPair::generate_for(&rcgen::PKCS_ED25519).expect("a key");
        let (anchor, again) = (issued(&key, 1), issued(&key, 2));
        assert_eq!(
            (again.der.len(), again.der == anchor.der),
            (anchor.der.len(), false),
            "the second certificate has the first one's length and other bytes"
        );
        let served = serve_wired(&keys, &anchor.pem);
        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        for version in VERSIONS {
            let first = talk(served.address, &presenting(&keys, version, &anchor), &probe);
            assert_eq!(
                first,
                (answered(), Ok(())),
                "{version:?}: the certificate in the bundle"
            );
            let second = talk(served.address, &presenting(&keys, version, &again), &probe);
            assert_eq!(
                second,
                (REFUSAL.to_vec(), Ok(())),
                "{version:?}: the library verifies the second certificate, and its bytes equal none of the bundle's"
            );
        }
        assert_eq!(
            seen(&served.log).len(),
            2,
            "the two admissions of the certificate in the bundle"
        );
        let direct = Refused {
            direct: 2,
            verified: 0,
        };
        assert_eq!(served.refusals.read(), direct);
    }

    /// `shaken` returns `(false, error)` for a handshake error, or `(true, error)` for a read error after the
    /// handshake completed.
    fn shaken(stream: &mut StreamOwned<ClientConnection, Tape>) -> (bool, io::Error) {
        while stream.conn.is_handshaking() {
            if let Err(error) = stream.conn.complete_io(&mut stream.sock) {
                return (false, error);
            }
        }
        let mut answer = Vec::new();
        let read = stream.read_to_end(&mut answer);
        assert_eq!(answer, b"", "no HTTP byte");
        (true, read.expect_err("an alert ends the read"))
    }

    #[test]
    fn a_certificate_of_another_authority_reads_an_alert_with_no_http_byte_and_no_count() {
        let keys = keys();
        let (anchor, other) = (front("case front"), front("case other front"));
        let served = serve_wired(&keys, &anchor.pem);
        for version in VERSIONS {
            let config = presenting(&keys, version, &other);
            let mut stream = taped(served.address, &config);
            let (completed, error) = shaken(&mut stream);
            assert_eq!(
                completed,
                version.version == TLS13.version,
                "{version:?}: the alert ends the handshake over TLS 1.2 and the first read over TLS 1.3"
            );
            let unknown = rustls::Error::AlertReceived(AlertDescription::UnknownCA);
            assert_eq!(alert(&error), Some(&unknown), "{version:?}: {error:?}");
            assert!(
                !unframed(&stream.sock.read),
                "{version:?}: no HTTP byte on the wire"
            );

            let (listener, refusals) = wired(&keys, &anchor.pem);
            let duplex = Duplex::new(&config, &probe(), usize::MAX, Duration::ZERO);
            let outcome = duplex.served(&listener);
            assert_eq!(outcome, Outcome::Closed(Closed::Handshake), "{version:?}");
            let script = duplex.script();
            assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
            assert!(
                !unframed(&script.wire),
                "{version:?}: no HTTP byte on the wire"
            );
            assert_eq!(refusals.read().direct + refusals.read().verified, 0);
        }
        assert_eq!(seen(&served.log), Vec::new());
        let none = Refused {
            direct: 0,
            verified: 0,
        };
        assert_eq!(served.refusals.read(), none, "the gate counts no refusal");
    }

    #[test]
    fn the_authority_of_the_bundle_presented_as_a_leaf_reads_the_librarys_alert_and_no_admission() {
        let keys = keys();
        let (root, leaves) = issuing(1);
        let bundle = format!("{}{}", root.pem, leaves[0].pem);
        let served = serve_wired(&keys, &bundle);
        for version in VERSIONS {
            let leaf = presenting(&keys, version, &leaves[0]);
            assert_eq!(
                talk(served.address, &leaf, &probe()),
                (answered(), Ok(())),
                "{version:?}: the control: the bundle's leaf is admitted"
            );
            let config = presenting(&keys, version, &root);
            let mut stream = taped(served.address, &config);
            let (completed, error) = shaken(&mut stream);
            assert_eq!(
                completed,
                version.version == TLS13.version,
                "{version:?}: the alert ends the handshake over TLS 1.2 and the first read over TLS 1.3"
            );
            let refused = rustls::Error::AlertReceived(AlertDescription::CertificateUnknown);
            assert_eq!(
                alert(&error),
                Some(&refused),
                "{version:?}: the library refuses a pinned authority as a client's leaf: {error:?}"
            );
            assert!(
                !unframed(&stream.sock.read),
                "{version:?}: no HTTP byte on the wire"
            );

            let (listener, refusals) = wired(&keys, &bundle);
            let duplex = Duplex::new(&config, &probe(), usize::MAX, Duration::ZERO);
            let outcome = duplex.served(&listener);
            assert_eq!(outcome, Outcome::Closed(Closed::Handshake), "{version:?}");
            assert!(
                duplex.script().received.is_empty(),
                "{version:?}: no HTTP byte"
            );
            assert_eq!(refusals.read().direct + refusals.read().verified, 0);
        }
        assert_eq!(
            seen(&served.log).len(),
            2,
            "the two admissions of the bundle's leaf, and none of its authority"
        );
        let none = Refused {
            direct: 0,
            verified: 0,
        };
        assert_eq!(served.refusals.read(), none, "the gate counts no refusal");
    }

    fn probe() -> Vec<u8> {
        principal("GET", "/v1/health", "arn:case:role/front", b"")
    }
}

mod gt_8_principal_on_verified_only {
    use super::*;

    const ROWS: [(&str, &str); 7] = [
        ("absent", ""),
        ("empty", "x-tod-principal: \r\n"),
        ("one value", "x-tod-principal: arn:case:role/front\r\n"),
        (
            "identical duplicates",
            "x-tod-principal: arn:case:role/front\r\nx-tod-principal: arn:case:role/front\r\n",
        ),
        (
            "two values",
            "x-tod-principal: arn:case:role/front\r\nx-tod-principal: arn:case:role/other\r\n",
        ),
        (
            "two in two letter cases",
            "x-tod-principal: arn:case:role/front\r\nX-Tod-Principal: arn:case:role/other\r\n",
        ),
        (
            "one value that holds a comma",
            "x-tod-principal: arn:case:role/front,arn:case:role/other\r\n",
        ),
    ];

    #[test]
    fn of_the_matrix_by_connection_and_header_one_cell_admits() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        for version in VERSIONS {
            let connections = [
                ("verified", presenting(&keys, version, &front)),
                ("direct", client(&keys, version)),
            ];
            for (method, target, action) in PAIRS {
                let length = if action.bound() > 0 {
                    "Content-Length: 0\r\n"
                } else {
                    ""
                };
                let mut admitted = Vec::new();
                for (connection, config) in &connections {
                    for (row, lines) in ROWS {
                        let probe = request(method, target, &format!("{lines}{length}"), b"");
                        let (answer, read) = talk(served.address, config, &probe);
                        assert_eq!(read, Ok(()), "{version:?} {target} {connection} {row}");
                        if answer == answered() {
                            admitted.push((*connection, row));
                        } else {
                            assert_eq!(answer, REFUSAL, "{version:?} {target} {connection} {row}");
                        }
                    }
                }
                assert_eq!(
                    admitted,
                    [("verified", "one value")],
                    "{version:?} {target}"
                );
            }
        }
        let counts = Refused {
            direct: 56,
            verified: 48,
        };
        assert_eq!(served.refusals.read(), counts);
        let admissions: Vec<(Action, String)> = seen(&served.log)
            .into_iter()
            .map(|seen| (seen.action, seen.principal))
            .collect();
        let each = PAIRS.map(|(_, _, action)| (action, "arn:case:role/front".to_owned()));
        assert_eq!(admissions, [each.clone(), each].concat());

        let six = || {
            ROWS.into_iter()
                .filter(|(row, _)| *row != "identical duplicates")
        };
        assert_eq!(six().count(), 6);
        let served = serve_wired(&keys, &front.pem);
        for version in VERSIONS {
            let connections = [
                ("verified", presenting(&keys, version, &front)),
                ("direct", client(&keys, version)),
            ];
            let mut admitted = Vec::new();
            for (connection, config) in &connections {
                for (row, lines) in six() {
                    let probe = request("GET", "/v1/health", lines, b"");
                    let (answer, read) = talk(served.address, config, &probe);
                    assert_eq!(read, Ok(()), "{version:?} {connection} {row}");
                    if answer == answered() {
                        admitted.push((*connection, row));
                    } else {
                        assert_eq!(answer, REFUSAL, "{version:?} {connection} {row}");
                    }
                }
            }
            assert_eq!(admitted, [("verified", "one value")], "{version:?}");
        }
        let counts = Refused {
            direct: 12,
            verified: 10,
        };
        assert_eq!(served.refusals.read(), counts);
        let principals: Vec<String> = seen(&served.log)
            .into_iter()
            .map(|seen| seen.principal)
            .collect();
        assert_eq!(principals, ["arn:case:role/front"; 2]);

        let served = serve_wired(&keys, &front.pem);
        for version in VERSIONS {
            let connections = [
                ("verified", presenting(&keys, version, &front)),
                ("direct", client(&keys, version)),
            ];
            for (method, target, action) in PAIRS {
                let length = if action.bound() > 0 {
                    "Content-Length: 0\r\n"
                } else {
                    ""
                };
                let mut admitted = Vec::new();
                for (connection, config) in &connections {
                    for (row, lines) in six() {
                        let probe = request(method, target, &format!("{lines}{length}"), b"");
                        let (answer, read) = talk(served.address, config, &probe);
                        assert_eq!(read, Ok(()), "{version:?} {target} {connection} {row}");
                        if answer == answered() {
                            admitted.push((*connection, row));
                        } else {
                            assert_eq!(answer, REFUSAL, "{version:?} {target} {connection} {row}");
                        }
                    }
                }
                assert_eq!(
                    admitted,
                    [("verified", "one value")],
                    "{version:?} {target}"
                );
            }
        }
        let counts = Refused {
            direct: 48,
            verified: 40,
        };
        assert_eq!(served.refusals.read(), counts);
        let admissions: Vec<(Action, String)> = seen(&served.log)
            .into_iter()
            .map(|seen| (seen.action, seen.principal))
            .collect();
        let each = PAIRS.map(|(_, _, action)| (action, "arn:case:role/front".to_owned()));
        assert_eq!(admissions, [each.clone(), each].concat());
    }

    fn with_value(name: &str, value: &[u8]) -> Vec<u8> {
        let start = format!("GET /v1/health HTTP/1.1\r\nHost: localhost\r\n{name}: ");
        [start.as_bytes(), value, b"\r\n\r\n"].concat()
    }

    #[test]
    fn a_value_of_2048_visible_bytes_admits_and_one_of_2049_or_with_another_byte_reads_the_refusal()
    {
        assert_eq!(
            (PRINCIPAL_BYTES, PRINCIPAL_HEADER),
            (2_048, "x-tod-principal")
        );
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let config = presenting(&keys, &TLS13, &front);
        let visible: Vec<u8> = (0x21..=0x7E).filter(|byte| *byte != b',').collect();
        let longest: Vec<u8> = visible
            .iter()
            .copied()
            .cycle()
            .take(PRINCIPAL_BYTES)
            .collect();
        let admitted = [
            ("x-tod-principal", longest.clone()),
            ("x-tod-principal", b"a".to_vec()),
            ("X-TOD-PRINCIPAL", b"arn:case:role/front".to_vec()),
            ("X-Tod-Principal", visible.clone()),
        ];
        for (name, value) in &admitted {
            let (answer, read) = talk(served.address, &config, &with_value(name, value));
            assert_eq!(
                (answer, read),
                (answered(), Ok(())),
                "{name} {} bytes",
                value.len()
            );
        }
        let principals: Vec<Vec<u8>> = seen(&served.log)
            .into_iter()
            .map(|seen| seen.principal.into_bytes())
            .collect();
        let values: Vec<Vec<u8>> = admitted.iter().map(|(_, value)| value.clone()).collect();
        assert_eq!(principals, values, "the handler sees each value sent");
        let refused = [
            [&longest[..], b"a"].concat(),
            b"arn:case:role/a b".to_vec(),
            b"arn:case:role/a\tb".to_vec(),
            b"arn:case:role/a\x80b".to_vec(),
            b"arn:case:role/a\xffb".to_vec(),
            "arn:case:role/caf\u{e9}".as_bytes().to_vec(),
        ];
        for value in &refused {
            let (answer, read) = talk(
                served.address,
                &config,
                &with_value("x-tod-principal", value),
            );
            assert_eq!((answer, read), (REFUSAL.to_vec(), Ok(())), "{value:?}");
        }
        assert_eq!(seen(&served.log).len(), admitted.len());
        assert_eq!(served.refusals.read().verified, 6);
    }

    #[test]
    fn a_header_whose_name_is_one_character_from_the_principals_is_no_principal() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let config = presenting(&keys, &TLS13, &front);
        let (name, value) = (PRINCIPAL_HEADER, b"arn:case:role/front");
        let control = talk(served.address, &config, &with_value(name, value));
        assert_eq!(
            control,
            (answered(), Ok(())),
            "the control: the principal's own name admits"
        );
        let near = [
            format!("{name}s"),
            format!("x{name}"),
            name[..name.len() - 1].to_owned(),
            name[1..].to_owned(),
            name.replacen('-', "_", 1),
            name.replacen('p', "b", 1),
        ];
        for name in &near {
            let sole = talk(served.address, &config, &with_value(name, value));
            assert_eq!(
                sole,
                (REFUSAL.to_vec(), Ok(())),
                "{name} as the head's one candidate"
            );
        }
        assert_eq!(seen(&served.log).len(), 1, "the control's admission alone");
        let refused = Refused {
            direct: 0,
            verified: 6,
        };
        assert_eq!(served.refusals.read(), refused);
    }
}

mod ls_9_client_certificate_requested_not_required {
    use rustls::client::{ClientSessionMemoryCache, Resumption};
    use rustls::pki_types::PrivateKeyDer;
    use rustls::pki_types::pem::PemObject;
    use rustls::server::WebPkiClientVerifier;
    use rustls::{HandshakeKind, ServerConfig, ServerConnection};

    use super::*;

    #[test]
    fn a_client_with_no_certificate_completes_its_handshake_and_reads_the_refusal_on_each_path() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        for version in VERSIONS {
            for (method, target, _) in PAIRS {
                let probe = principal(method, target, "arn:case:role/front", b"");
                let asked = Arc::new(Asked::default());
                let resolver = Arc::clone(&asked);
                let config =
                    Arc::new(versioned(&keys, version).with_client_cert_resolver(resolver));
                let mut stream = handshaken(served.address, &config);
                let spoken = stream.conn.protocol_version();
                assert_eq!(spoken, Some(version.version), "{version:?} {target}");
                assert_eq!(
                    asked.0.load(Ordering::SeqCst),
                    1,
                    "{version:?} {target}: the wired listener asks its client for a certificate"
                );
                stream.write_all(&probe).expect("the probe");
                let mut answer = Vec::new();
                let read = stream.read_to_end(&mut answer);
                read.expect("the refusal ends with the close alert");
                assert_eq!(answer, REFUSAL, "{version:?} {target}");
                let verified = talk(served.address, &presenting(&keys, version, &front), &probe);
                assert_eq!(
                    verified,
                    (answered(), Ok(())),
                    "{version:?} {target}: the control, the same request on a verified connection"
                );
            }
        }
        let direct = Refused {
            direct: 8,
            verified: 0,
        };
        assert_eq!(served.refusals.read(), direct);
        let actions: Vec<Action> = seen(&served.log)
            .into_iter()
            .map(|seen| seen.action)
            .collect();
        let pairs = PAIRS.map(|(_, _, action)| action);
        assert_eq!(actions, [pairs, pairs].concat());
    }

    fn remembering(
        keys: &Keys,
        version: &'static SupportedProtocolVersion,
        front: &Front,
    ) -> Arc<ClientConfig> {
        let key = PrivatePkcs8KeyDer::from(front.key.clone());
        let config =
            versioned(keys, version).with_client_auth_cert(vec![front.der.clone()], key.into());
        let mut config = config.expect("the client's certificate");
        config.resumption = Resumption::store(Arc::new(ClientSessionMemoryCache::new(8)));
        Arc::new(config)
    }

    fn resuming(keys: &Keys, front: &Front) -> Arc<ServerConfig> {
        let mut roots = RootCertStore::empty();
        roots
            .add(front.der.clone())
            .expect("the front's certificate");
        let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), ring())
            .allow_unauthenticated()
            .build()
            .expect("a verifier");
        let chain = CertificateDer::pem_slice_iter(keys.chain.as_bytes())
            .collect::<Result<Vec<_>, _>>()
            .expect("the chain");
        let key = PrivateKeyDer::from_pem_slice(keys.key.as_bytes()).expect("the key");
        let config = ServerConfig::builder_with_provider(ring())
            .with_safe_default_protocol_versions()
            .expect("the versions")
            .with_client_cert_verifier(verifier)
            .with_single_cert(chain, key)
            .expect("a server with its session store and tickets");
        Arc::new(config)
    }

    fn pump(from: &mut rustls::Connection, to: &mut rustls::Connection) -> bool {
        let mut flight = Vec::new();
        while from.wants_write() {
            from.write_tls(&mut flight).expect("a flight");
        }
        let mut rest = &flight[..];
        while !rest.is_empty() {
            to.read_tls(&mut rest).expect("a read");
            to.process_new_packets().expect("the flight");
        }
        !flight.is_empty()
    }

    fn paired(client: &Arc<ClientConfig>, server: &Arc<ServerConfig>) -> Option<HandshakeKind> {
        let name = ServerName::try_from("localhost").expect("a name");
        let client = ClientConnection::new(Arc::clone(client), name).expect("a client");
        let server = ServerConnection::new(Arc::clone(server)).expect("a server");
        let (mut client, mut server) = (client.into(), server.into());
        while pump(&mut client, &mut server) | pump(&mut server, &mut client) {}
        client.handshake_kind()
    }

    #[test]
    fn a_verified_client_makes_full_handshakes_with_and_without_a_stored_offer() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        let mut ordinary = 0;
        for version in VERSIONS {
            let config = remembering(&keys, version, &front);
            let ahead = seen(&served.log).len();
            for round in 0..2 {
                let mut stream = handshaken(served.address, &config);
                let kind = stream.conn.handshake_kind();
                assert_eq!(kind, Some(HandshakeKind::Full), "{version:?} round {round}");
                stream.write_all(&probe).expect("the probe");
                let mut answer = Vec::new();
                let read = stream.read_to_end(&mut answer).map(|_| ());
                let read = read.map_err(|error| error.kind());
                assert_eq!(
                    (answer, read),
                    (answered(), Ok(())),
                    "{version:?} round {round}"
                );
            }
            ordinary += seen(&served.log).len() - ahead;
            let server = resuming(&keys, &front);
            let kinds = [paired(&config, &server), paired(&config, &server)];
            assert_eq!(
                kinds,
                [Some(HandshakeKind::Full), Some(HandshakeKind::Resumed)],
                "{version:?}: the control, a server that keeps sessions, resumes the held session"
            );

            let mut stream = taped(served.address, &config);
            let mut hello = Vec::new();
            while stream.conn.wants_write() {
                stream.conn.write_tls(&mut hello).expect("the client hello");
            }
            stream
                .sock
                .write_all(&hello)
                .expect("send the client hello");
            stream.write_all(&probe).expect("the probe");
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).expect("the close alert");
            assert_eq!(answer, answered(), "{version:?}");
            assert_eq!(stream.conn.handshake_kind(), Some(HandshakeKind::Full));

            // The issuing server recognizes the offer in the exact hello sent to the listener.
            let mut issuer = ServerConnection::new(server).expect("the issuing server");
            let mut flight = hello.as_slice();
            while !flight.is_empty() {
                issuer.read_tls(&mut flight).expect("read the hello");
                issuer.process_new_packets().expect("process the hello");
            }
            assert_eq!(issuer.handshake_kind(), Some(HandshakeKind::Resumed));
        }
        assert_eq!(
            seen(&served.log).len(),
            6,
            "each connection verified and admitted"
        );
        assert_eq!(
            ordinary, 4,
            "each connection of the two rounds verified and admitted"
        );
        assert_eq!(served.refusals.read().verified, 0);
    }
}

mod ls_1_the_wired_row {
    use super::*;

    #[test]
    fn a_wired_gate_binds_the_address_it_is_given() {
        let keys = keys();
        let front = front("case front");
        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        for asked in [Ipv4Addr::new(127, 0, 0, 2), Ipv4Addr::LOCALHOST] {
            let (listener, _) = wired(&keys, &front.pem);
            let bound = listener.bind(IpAddr::V4(asked), 0).expect("a bind");
            assert!(bound.wired(), "{asked}");
            assert_eq!(bound.address().ip(), IpAddr::V4(asked), "{asked}");
            assert_ne!(
                bound.address().port(),
                0,
                "{asked}: the system picks a port"
            );
            let address = bound.address();
            let (handler, log) = recording();
            let _serving = bound.serve(handler).expect("the workers start");
            for version in VERSIONS {
                let answer = talk(address, &presenting(&keys, version, &front), &probe);
                assert_eq!(answer, (answered(), Ok(())), "{asked} {version:?}");
            }
            assert_eq!(seen(&log).len(), 2, "{asked}");
        }
    }

    #[test]
    fn a_wired_gate_refuses_an_address_outside_loopback_and_the_private_ranges() {
        let keys = keys();
        let front = front("case front");
        let refused: [IpAddr; 5] = [
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)),
            IpAddr::V4(Ipv4Addr::new(169, 254, 0, 1)),
            IpAddr::V4(Ipv4Addr::new(172, 32, 0, 1)),
        ];
        for address in refused {
            let (listener, _) = wired(&keys, &front.pem);
            let bound = listener.bind(address, 0);
            assert_eq!(bound.err(), Some(ListenerError::Address), "{address}");
        }
    }
}

mod ls_3_declared_length_on_a_verified_connection {
    use super::*;

    fn counted(length: u64) -> Vec<u8> {
        let length = usize::try_from(length).expect("a length in memory");
        (0..length)
            .map(|at| u8::try_from(at % 251).expect("a byte"))
            .collect()
    }

    fn declared(method: &str, target: &str, length: u64) -> Vec<u8> {
        let lines =
            format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\nContent-Length: {length}\r\n");
        request(method, target, &lines, b"")
    }

    #[test]
    fn a_length_at_each_actions_bound_is_admitted_and_one_past_it_reads_the_refusal() {
        assert_eq!(
            PAIRS.map(|(_, _, action)| action.bound()),
            [1_048_576, 0, 0, 4_096]
        );
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            for (method, target, action) in PAIRS {
                let body = counted(action.bound());
                let at = principal(method, target, "arn:case:role/front", &body);
                let answer = talk(served.address, &config, &at);
                assert_eq!(answer, (answered(), Ok(())), "{version:?} {target}");
                let last = seen(&served.log).pop().expect("an admission");
                let expected = Seen {
                    query: Query::default(),
                    action,
                    principal: "arn:case:role/front".to_owned(),
                    length: action.bound(),
                    body,
                    ended: Ok(()),
                };
                assert_eq!(last, expected, "{version:?} {target}: the body read whole");
                let past = declared(method, target, action.bound() + 1);
                let answer = talk(served.address, &config, &past);
                assert_eq!(answer, (REFUSAL.to_vec(), Ok(())), "{version:?} {target}");
            }
        }
        assert_eq!(seen(&served.log).len(), 8);
        assert_eq!(served.refusals.read().verified, 8);
    }

    #[test]
    fn a_length_one_past_the_bound_reads_the_refusal_with_no_body_byte_read() {
        let keys = keys();
        let front = front("case front");
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            for (method, target, action) in PAIRS {
                let head = declared(method, target, action.bound() + 1);
                let duplex = Duplex::new(&config, &head, usize::MAX, Duration::ZERO);
                duplex.script().on_late = b"marker-body-bytes".to_vec();
                let (listener, refusals) = wired(&keys, &front.pem);
                let outcome = duplex.served(&listener);
                assert_eq!(outcome, Outcome::Refused, "{version:?} {target}");
                let script = duplex.script();
                assert_eq!(
                    script.late, 0,
                    "{version:?} {target}: a read behind the head"
                );
                assert_eq!(script.received, REFUSAL, "{version:?} {target}");
                assert_eq!(refusals.read().verified, 1, "{version:?} {target}");
            }
            let head = declared("POST", "/v1/operator", 4_096);
            let duplex = Duplex::new(&config, &head, usize::MAX, Duration::ZERO);
            duplex.script().on_late = counted(4_096);
            let (listener, _) = wired(&keys, &front.pem);
            let (handler, log) = recording();
            let outcome = duplex.handled(&listener, &handler);
            assert_eq!(outcome, Outcome::Answered(Code::Ok), "{version:?}");
            assert_eq!(
                duplex.script().late,
                1,
                "{version:?}: the control, a body behind the head takes a late read"
            );
            let read = seen(&log).pop().expect("an admission");
            assert_eq!(read.body, counted(4_096), "{version:?}");
        }
    }

    #[test]
    fn an_absent_length_refuses_a_post_and_admits_a_read_and_a_zero_length_admits_each() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let config = presenting(&keys, &TLS13, &front);
        let one = format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\n");
        let zero = format!("{one}Content-Length: 0\r\n");
        let mut admitted = Vec::new();
        for (method, target, action) in PAIRS {
            for (row, lines) in [("absent", &one), ("zero", &zero)] {
                let answer = talk(
                    served.address,
                    &config,
                    &request(method, target, lines, b""),
                );
                let read = answer.1;
                assert_eq!(read, Ok(()), "{target} {row}");
                if answer.0 == answered() {
                    admitted.push((action, row));
                } else {
                    assert_eq!(answer.0, REFUSAL, "{target} {row}");
                }
            }
        }
        let expected = [
            (Action::Intake, "zero"),
            (Action::Health, "absent"),
            (Action::Health, "zero"),
            (Action::Reports, "absent"),
            (Action::Reports, "zero"),
            (Action::Operator, "zero"),
        ];
        assert_eq!(admitted, expected);
        let lengths: Vec<(u64, usize)> = seen(&served.log)
            .into_iter()
            .map(|seen| (seen.length, seen.body.len()))
            .collect();
        assert_eq!(lengths, [(0, 0); 6]);
        assert_eq!(served.refusals.read().verified, 2);
    }

    #[test]
    fn each_framing_fault_on_a_verified_connection_reads_the_refusal_with_no_handler_run() {
        let keys = keys();
        let front = front("case front");
        let one = format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\n");
        let faults = [
            request(
                "POST",
                "/v1/intake",
                &format!("{one}Transfer-Encoding: chunked\r\n"),
                b"2\r\n{}\r\n0\r\n\r\n",
            ),
            request(
                "GET",
                "/v1/health",
                &format!("{one}Transfer-Encoding: chunked\r\n"),
                b"0\r\n\r\n",
            ),
            request(
                "POST",
                "/v1/intake",
                &format!("{one}Transfer-Encoding: chunked\r\nContent-Length: 5\r\n"),
                b"0\r\n\r\n",
            ),
            request(
                "POST",
                "/v1/intake",
                &format!("{one}Content-Length: 2\r\nContent-Length: 2\r\n"),
                b"{}",
            ),
            request(
                "POST",
                "/v1/intake",
                &format!("{one}Content-Length: two\r\n"),
                b"{}",
            ),
            request("GET", "http://localhost/v1/health", &one, b""),
            request("OPTIONS", "*", &one, b""),
        ];
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            for fault in &faults {
                let shown = String::from_utf8_lossy(fault);
                let duplex = Duplex::new(&config, fault, usize::MAX, Duration::ZERO);
                duplex.script().on_late = b"marker-body-bytes".to_vec();
                let (listener, refusals) = wired(&keys, &front.pem);
                assert_eq!(
                    duplex.served(&listener),
                    Outcome::Refused,
                    "{version:?} {shown:?}"
                );
                let script = duplex.script();
                assert_eq!(script.received, REFUSAL, "{version:?} {shown:?}");
                assert_eq!(
                    script.late, 0,
                    "{version:?} {shown:?}: a read behind the head"
                );
                let counts = Refused {
                    direct: 0,
                    verified: 1,
                };
                assert_eq!(refusals.read(), counts, "{version:?} {shown:?}");
            }
        }
        let served = serve_wired(&keys, &front.pem);
        for fault in &faults {
            let answer = talk(served.address, &presenting(&keys, &TLS12, &front), fault);
            assert_eq!(
                answer,
                (REFUSAL.to_vec(), Ok(())),
                "{:?}",
                String::from_utf8_lossy(fault)
            );
        }
        assert_eq!(seen(&served.log), Vec::new(), "the handler count is zero");
    }
}

/// `Latch` receives the principal of each admission that enters the latched handler, and releases one waiting
/// handler for each unit it sends.
struct Latch {
    entered: std::sync::mpsc::Receiver<String>,
    release: std::sync::mpsc::Sender<()>,
    peak: Arc<AtomicUsize>,
}

struct Active<'a>(&'a AtomicUsize);

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Bomb;

static BOMB_DROPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl Drop for Bomb {
    fn drop(&mut self) {
        BOMB_DROPPED.store(true, Ordering::SeqCst);
        panic!("the payload's drop panics");
    }
}

/// The latched handler panics after its release where the principal begins with `panic`.
fn latched() -> (Handler, Latch) {
    let (enter, entered) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Mutex::new(released);
    let active = AtomicUsize::new(0);
    let peak = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&peak);
    let handler: Handler = Box::new(move |admission, _| {
        let count = active.fetch_add(1, Ordering::SeqCst) + 1;
        let _entry = Active(&active);
        observed.fetch_max(count, Ordering::SeqCst);
        let principal = admission.principal().to_owned();
        enter.send(principal.clone()).expect("report the entry");
        let _ = released.lock().expect("the latch").recv();
        if principal.starts_with("panic") {
            panic!("the case's handler panics for {principal}");
        }
        if principal.starts_with("bomb") {
            std::panic::panic_any(Bomb);
        }
        Answer {
            code: Code::Ok,
            body: b"{}".to_vec(),
        }
    });
    let latch = Latch {
        entered,
        release,
        peak,
    };
    (handler, latch)
}

impl Latch {
    fn entries(&self, count: usize) -> Vec<String> {
        let entry = || self.entered.recv_timeout(FIXTURE_GUARD).expect("an entry");
        let mut entries: Vec<String> = (0..count).map(|_| entry()).collect();
        entries.sort_unstable();
        entries
    }

    fn open(&self, count: usize) {
        for _ in 0..count {
            self.release.send(()).expect("a release");
        }
    }
}

fn names(lead: &str, count: usize) -> Vec<String> {
    let mut names: Vec<String> = (0..count).map(|at| format!("{lead}-{at}")).collect();
    names.sort_unstable();
    names
}

mod ls_6_the_pool_and_the_bodys_deadline {
    use std::thread::{self, JoinHandle};

    use super::*;

    type Talk = JoinHandle<(Vec<u8>, Result<(), io::ErrorKind>)>;

    fn latched_listener(keys: &Keys, front: &Front) -> (Serving, SocketAddr, Latch, Refusals) {
        let (listener, refusals) = wired(keys, &front.pem);
        let bound = listener
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let (handler, latch) = latched();
        let serving = bound.serve(handler).expect("the workers start");
        (serving, address, latch, refusals)
    }

    fn talkers(address: SocketAddr, config: &Arc<ClientConfig>, lead: &str) -> Vec<Talk> {
        let start = |at: usize| {
            let config = Arc::clone(config);
            let probe = principal("GET", "/v1/health", &format!("{lead}-{at}"), b"");
            thread::spawn(move || talk(address, &config, &probe))
        };
        (0..WORKERS).map(start).collect()
    }

    fn joined(talkers: Vec<Talk>) -> Vec<(Vec<u8>, Result<(), io::ErrorKind>)> {
        let join = |talker: Talk| talker.join().expect("a client ends");
        talkers.into_iter().map(join).collect()
    }

    #[test]
    fn eight_requests_are_in_service_at_once_and_a_ninth_is_answered_once_one_ends() {
        let keys = keys();
        let front = front("case front");
        let (serving, address, latch, refusals) = latched_listener(&keys, &front);
        let config = presenting(&keys, &TLS13, &front);
        let held = talkers(address, &config, "held");
        let entered = latch.entries(WORKERS);
        assert_eq!(
            entered,
            names("held", WORKERS),
            "eight requests in service at once"
        );
        let name = ServerName::try_from("localhost").expect("a name");
        let mut tls = ClientConnection::new(Arc::clone(&config), name).expect("a client");
        let probe = principal("GET", "/v1/health", "ninth", b"");
        tls.writer().write_all(&probe).expect("the ninth request");
        let mut socket = TcpStream::connect(address).expect("the ninth connection");
        while tls.wants_write() {
            tls.write_tls(&mut socket).expect("the ninth's hello");
        }
        socket
            .set_nonblocking(true)
            .expect("a read that waits for nothing");
        let waiting = socket.read(&mut [0; 1]).map_err(|error| error.kind());
        assert_eq!(
            waiting,
            Err(io::ErrorKind::WouldBlock),
            "no worker answers the ninth hello while eight handlers are held"
        );
        let none = latch.entered.try_recv();
        assert_eq!(none, Err(std::sync::mpsc::TryRecvError::Empty));
        socket.set_nonblocking(false).expect("a blocking socket");
        let guard = Some(FIXTURE_GUARD);
        socket
            .set_read_timeout(guard)
            .expect("the probe's hang guard");
        socket
            .set_write_timeout(guard)
            .expect("the probe's hang guard");
        let ninth = thread::spawn(move || {
            let mut stream = StreamOwned::new(tls, socket);
            let mut answer = Vec::new();
            let read = stream.read_to_end(&mut answer).map(|_| ());
            (answer, read.map_err(|error| error.kind()))
        });
        latch.open(1);
        let entry = latch.entered.recv_timeout(FIXTURE_GUARD);
        assert_eq!(
            entry.as_deref(),
            Ok("ninth"),
            "the ninth enters once one ends"
        );
        latch.open(WORKERS);
        for (at, answer) in joined(held).into_iter().enumerate() {
            assert_eq!(answer, (answered(), Ok(())), "held {at}");
        }
        let ninth = ninth.join().expect("the ninth client ends");
        assert_eq!(ninth, (answered(), Ok(())), "the ninth");
        assert_eq!(latch.peak.load(Ordering::SeqCst), WORKERS);
        let none = Refused {
            direct: 0,
            verified: 0,
        };
        assert_eq!(refusals.read(), none);
        drop(serving);
    }

    #[test]
    fn after_each_workers_handler_panics_eight_are_again_in_service() {
        let keys = keys();
        let front = front("case front");
        let (serving, address, latch, refusals) = latched_listener(&keys, &front);
        let config = presenting(&keys, &TLS13, &front);
        for lead in ["panic", "bomb"] {
            after_panics(address, &config, &latch, lead);
        }
        assert!(
            !BOMB_DROPPED.load(Ordering::SeqCst),
            "no destructor of a payload of another type than text runs on a worker"
        );
        assert_eq!(refusals.read().verified, 0);
        drop(serving);
    }

    fn after_panics(address: SocketAddr, config: &Arc<ClientConfig>, latch: &Latch, lead: &str) {
        let panicking = talkers(address, config, lead);
        let entered = latch.entries(WORKERS);
        assert_eq!(
            entered,
            names(lead, WORKERS),
            "each worker holds a handler that panics"
        );
        latch.open(WORKERS);
        for (at, (answer, read)) in joined(panicking).into_iter().enumerate() {
            assert_eq!(answer, b"", "{lead} {at}: no HTTP byte");
            let closed = matches!(
                read,
                Err(io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset)
            );
            assert!(
                closed,
                "{lead} {at}: the connection closes with no close alert: {read:?}"
            );
        }
        let held = talkers(address, config, "held");
        let entered = latch.entries(WORKERS);
        assert_eq!(
            entered,
            names("held", WORKERS),
            "{lead}: eight requests in service again"
        );
        latch.open(WORKERS);
        for (at, answer) in joined(held).into_iter().enumerate() {
            assert_eq!(answer, (answered(), Ok(())), "{lead}: held {at}");
        }
    }

    #[test]
    fn an_admitted_requests_answer_is_written_in_the_time_left_to_the_answers_deadline() {
        let keys = keys();
        let front = front("case front");
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            let head = principal("GET", "/v1/health", "arn:case:role/front", b"");
            let duplex = Duplex::new(&config, &head, usize::MAX, Duration::from_millis(5));
            duplex.script().per_write = 16;
            duplex.script().write_step = Duration::from_millis(250);
            let (listener, _) = wired(&keys, &front.pem);
            let (handler, log) = recording();
            assert_eq!(
                duplex.handled(&listener, &handler),
                Outcome::Answered(Code::Ok),
                "{version:?}"
            );
            let script = duplex.script();
            assert_eq!(script.received, answered(), "{version:?}");
            let writes = &script.answer_limits;
            assert!(
                writes.len() >= 5,
                "{version:?}: the answer in short writes: {writes:?}"
            );
            for (at, left) in writes {
                assert_eq!(*at + *left, ANSWER, "{version:?}: {writes:?}");
            }
            assert!(
                writes[0].0 < writes[1].0,
                "{version:?}: the writes at distinct times"
            );
            assert_eq!(seen(&log).len(), 1, "{version:?}");
        }
    }

    #[test]
    fn a_body_that_stops_short_fails_at_the_bodys_deadline_under_the_injected_clock() {
        let keys = keys();
        let front = front("case front");
        let lines = format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\nContent-Length: 10\r\n");
        let step = Duration::from_millis(500);
        let rows = [
            (&b"abc"[..], &b""[..], Outcome::Closed(Closed::Deadline)),
            (b"abcdefghij", b"", Outcome::Answered(Code::Ok)),
            (b"abc", b"defghij", Outcome::Answered(Code::Ok)),
        ];
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            for (sent, later, outcome) in rows {
                let shown = String::from_utf8_lossy(sent);
                let head = request("POST", "/v1/intake", &lines, sent);
                let duplex = Duplex::new(&config, &head, usize::MAX, step);
                duplex.script().silent = Some(usize::MAX);
                duplex.script().on_late = later.to_vec();
                let (listener, refusals) = wired(&keys, &front.pem);
                let (handler, log) = recording();
                let served = duplex.handled(&listener, &handler);
                assert_eq!(served, outcome, "{version:?} {shown}");
                let read = seen(&log).pop().expect("an admission");
                assert_eq!(read.body, [sent, later].concat(), "{version:?} {shown}");
                assert_eq!(refusals.read().verified, 0, "{version:?} {shown}");
                let script = duplex.script();
                let body: Vec<Duration> = script
                    .limits
                    .iter()
                    .filter(|&&(at, left)| at + left == BODY)
                    .map(|&(at, _)| at)
                    .collect();
                let ends = |&(at, left): &(Duration, Duration)| at + left;
                assert!(
                    script
                        .limits
                        .iter()
                        .map(ends)
                        .all(|end| [HEAD, BODY, ANSWER].contains(&end)),
                    "{version:?} {shown}: each limit ends at a deadline counted from the accept"
                );
                assert!(
                    body.iter().all(|at| *at > Duration::ZERO),
                    "{version:?} {shown}: the body's reads start after the clock moved"
                );
                if !later.is_empty() {
                    let head = script
                        .limits
                        .iter()
                        .filter(|&&(at, left)| at + left == HEAD);
                    let read = head.map(|&(at, _)| at).max().expect("a read of the head");
                    assert!(
                        body.iter().any(|at| *at > read),
                        "{version:?}: the body's later record arrives after the clock moved past the head"
                    );
                }
                if outcome == Outcome::Answered(Code::Ok) {
                    assert_eq!(read.ended, Ok(()), "{version:?}");
                    assert!(script.elapsed > Duration::ZERO, "{version:?}");
                    assert!(script.elapsed < HEAD, "{version:?}");
                    assert_eq!(script.received, answered(), "{version:?}");
                    continue;
                }
                assert_eq!(read.ended, Err(io::ErrorKind::WouldBlock), "{version:?}");
                assert_eq!(
                    script.elapsed, BODY,
                    "{version:?}: the clock at the body's deadline"
                );
                let (at, left) = *script.limits.last().expect("a limit");
                assert_eq!(
                    at + left,
                    BODY,
                    "{version:?}: the last read takes the time left"
                );
                assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
                assert!(
                    !unframed(&script.wire),
                    "{version:?}: no HTTP byte on the wire"
                );
            }
            let sent = b"abcdefghij";
            let head = request("POST", "/v1/intake", &lines, sent);
            let duplex = Duplex::new(&config, &head, usize::MAX, Duration::ZERO);
            duplex.script().silent = Some(usize::MAX);
            let (listener, refusals) = wired(&keys, &front.pem);
            let (handler, log) = recording();
            let served = duplex.handled(&listener, &handler);
            let answer = Outcome::Answered(Code::Ok);
            assert_eq!(served, answer, "{version:?}: a clock that stands");
            let read = seen(&log).pop().expect("an admission");
            assert_eq!(read.body, sent, "{version:?}: a clock that stands");
            assert_eq!(refusals.read().verified, 0, "{version:?}");
            let script = duplex.script();
            assert_eq!(read.ended, Ok(()), "{version:?}");
            assert_eq!(script.elapsed, Duration::ZERO, "{version:?}");
            assert_eq!(script.received, answered(), "{version:?}");
        }
    }

    #[test]
    fn a_body_held_beside_the_head_reads_timed_out_once_the_clock_reaches_the_bodys_deadline() {
        let keys = keys();
        let front = front("case front");
        let lines = format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\nContent-Length: 10\r\n");
        let head = request("POST", "/v1/intake", &lines, b"abcdefghij");
        let rows = [
            (BODY, Outcome::Closed(Closed::Deadline)),
            (BODY - Duration::from_nanos(1), Outcome::Answered(Code::Ok)),
        ];
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            for (moved, outcome) in rows {
                let duplex = Duplex::new(&config, &head, usize::MAX, Duration::ZERO);
                let (listener, _) = wired(&keys, &front.pem);
                let extra = Arc::new(Mutex::new(Duration::ZERO));
                let (recorded, log) = recording();
                let handler: Handler = {
                    let extra = Arc::clone(&extra);
                    Box::new(move |admission, body| {
                        *extra.lock().expect("the clock") = moved;
                        recorded(admission, body)
                    })
                };
                let base = Instant::now();
                let clock = duplex.clone();
                let now =
                    move || base + clock.0.borrow().elapsed + *extra.lock().expect("the clock");
                let served = listener.connection(duplex.clone(), base, &now, &handler);
                assert_eq!(served, outcome, "{version:?} {moved:?}");
                let read = seen(&log).pop().expect("an admission");
                let script = duplex.script();
                if outcome == Outcome::Answered(Code::Ok) {
                    assert_eq!(read.body, b"abcdefghij", "{version:?}: the control");
                    assert_eq!(read.ended, Ok(()), "{version:?}: the control");
                    assert_eq!(script.received, answered(), "{version:?}: the control");
                    continue;
                }
                assert_eq!(read.body, b"", "{version:?}: no byte after the deadline");
                assert_eq!(read.ended, Err(io::ErrorKind::TimedOut), "{version:?}");
                assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
                assert!(
                    !unframed(&script.wire),
                    "{version:?}: no HTTP byte on the wire"
                );
            }
        }
    }

    #[test]
    fn a_refill_that_ends_at_the_bodys_deadline_reads_timed_out_and_one_just_before_it_reads_the_body()
     {
        let keys = keys();
        let front = front("case front");
        let lines = format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\nContent-Length: 10\r\n");
        let head = request("POST", "/v1/intake", &lines, b"abc");
        let step = Duration::from_millis(1);
        let (at, before) = (Duration::ZERO, Duration::from_nanos(1));
        let (late, read) = (
            Outcome::Closed(Closed::Deadline),
            Outcome::Answered(Code::Ok),
        );
        let rows = [
            (&b"defghij"[..], false, at, late),
            (b"defghij", false, before, read),
            (b"", false, at, late),
            (b"", false, before, read),
            (b"", true, at, late),
            (b"", true, before, read),
        ];
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            for (later, closes, early, outcome) in rows {
                let duplex = Duplex::new(&config, &head, usize::MAX, step);
                duplex.script().on_late = later.to_vec();
                duplex.script().closes = closes;
                let (listener, _) = wired(&keys, &front.pem);
                let extra = Arc::new(Mutex::new(Duration::ZERO));
                let last = Arc::new(Mutex::new(Duration::ZERO));
                type Read = (Vec<u8>, Result<(), io::ErrorKind>, [u8; 16]);
                let log: Arc<Mutex<Option<Read>>> = Arc::default();
                let handler: Handler = {
                    let (extra, last, log) =
                        (Arc::clone(&extra), Arc::clone(&last), Arc::clone(&log));
                    Box::new(move |_, body| {
                        let at = *last.lock().expect("the clock");
                        *extra.lock().expect("the clock") = BODY - at - step - early;
                        let mut read = Vec::new();
                        let (ended, chunk) = loop {
                            let mut chunk = [0; 16];
                            match body.read(&mut chunk) {
                                Ok(0) => break (Ok(()), chunk),
                                Ok(taken) => read.extend_from_slice(&chunk[..taken]),
                                Err(error) => break (Err(error.kind()), chunk),
                            }
                        };
                        *log.lock().expect("the handler's log") = Some((read, ended, chunk));
                        Answer {
                            code: Code::Ok,
                            body: b"{}".to_vec(),
                        }
                    })
                };
                let base = Instant::now();
                let clock = duplex.clone();
                let now = move || {
                    let at = clock.0.borrow().elapsed + *extra.lock().expect("the clock");
                    *last.lock().expect("the clock") = at;
                    base + at
                };
                let served = listener.connection(duplex.clone(), base, &now, &handler);
                assert_eq!(
                    served, outcome,
                    "{version:?} {early:?} {later:?} close alert {closes}"
                );
                let (body, ended, chunk) = log
                    .lock()
                    .expect("the handler's log")
                    .take()
                    .expect("an admission");
                let script = duplex.script();
                assert_eq!(script.late, 1, "{version:?}: one refill behind the head");
                assert_eq!(
                    records(&script.late_out),
                    usize::from(closes || !later.is_empty()),
                    "{version:?}: the refill is one record, of the body or of the close alert, or no byte"
                );
                if outcome == Outcome::Answered(Code::Ok) {
                    let short = Err(io::ErrorKind::UnexpectedEof);
                    let due = if later.is_empty() { short } else { Ok(()) };
                    assert_eq!(
                        body,
                        [&b"abc"[..], later].concat(),
                        "{version:?}: the control"
                    );
                    assert_eq!(ended, due, "{version:?}: the control");
                    assert_eq!(script.received, answered(), "{version:?}: the control");
                    continue;
                }
                assert_eq!(body, b"abc", "{version:?}: no byte of the refill");
                assert_eq!(ended, Err(io::ErrorKind::TimedOut), "{version:?}");
                assert_eq!(
                    chunk, [0; 16],
                    "{version:?}: no byte copied into the handler's buffer"
                );
                assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
            }
        }
    }
}

mod ls_7_an_admitted_requests_outcomes {
    use std::panic::{self, AssertUnwindSafe};

    use super::*;

    fn probe(value: &str) -> Vec<u8> {
        principal("GET", "/v1/health", value, b"")
    }

    #[test]
    fn an_admitted_request_reads_one_handlers_answer_and_then_the_end_of_the_stream() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            let answer = talk(served.address, &config, &probe("arn:case:role/front"));
            assert_eq!(
                answer,
                (answered(), Ok(())),
                "{version:?}: the close alert ends the read"
            );
            let duplex = Duplex::new(
                &config,
                &probe("arn:case:role/front"),
                usize::MAX,
                Duration::ZERO,
            );
            let (listener, _) = wired(&keys, &front.pem);
            let (handler, log) = recording();
            let outcome = duplex.handled(&listener, &handler);
            assert_eq!(outcome, Outcome::Answered(Code::Ok), "{version:?}");
            assert_eq!(duplex.script().received, answered(), "{version:?}");
            assert_eq!(seen(&log).len(), 1, "{version:?}");
        }
        assert_eq!(seen(&served.log).len(), 2);
    }

    #[test]
    fn two_admitted_requests_in_one_write_read_one_answer_and_run_the_handler_once() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let twice = [probe("arn:case:role/first"), probe("arn:case:role/second")].concat();
        for version in VERSIONS {
            let answer = talk(served.address, &presenting(&keys, version, &front), &twice);
            assert_eq!(answer, (answered(), Ok(())), "{version:?}");
        }
        let principals: Vec<String> = seen(&served.log)
            .into_iter()
            .map(|seen| seen.principal)
            .collect();
        assert_eq!(
            principals, ["arn:case:role/first"; 2],
            "one run of the handler a connection"
        );
    }

    #[test]
    fn a_body_that_the_peers_close_alert_ends_short_reads_as_an_error_and_not_as_a_whole_body() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let lines = format!("{PRINCIPAL_HEADER}: arn:case:role/front\r\nContent-Length: 10\r\n");
        let head = request("POST", "/v1/intake", &lines, b"abc");
        for version in VERSIONS {
            let mut stream = handshaken(served.address, &presenting(&keys, version, &front));
            stream.write_all(&head).expect("the head and three bytes");
            stream.conn.send_close_notify();
            while stream.conn.wants_write() {
                stream
                    .conn
                    .write_tls(&mut stream.sock)
                    .expect("the request and the close alert are sent");
            }
            let mut answer = Vec::new();
            let read = stream.read_to_end(&mut answer).map(|_| ());
            assert_eq!(
                (answer, read.map_err(|error| error.kind())),
                (answered(), Ok(())),
                "{version:?}: the handler's answer"
            );
            let last = seen(&served.log).pop().expect("an admission");
            assert_eq!(
                (last.length, last.body, last.ended),
                (10, b"abc".to_vec(), Err(io::ErrorKind::UnexpectedEof)),
                "{version:?}: three of ten declared bytes and then the peer's close alert"
            );
        }
    }

    #[test]
    fn each_code_a_handler_answers_is_the_outcomes_code_and_the_answers_status_line() {
        let keys = keys();
        let front = front("case front");
        let config = presenting(&keys, &TLS13, &front);
        let codes = [
            (Code::Ok, "200 OK"),
            (Code::Accepted, "202 Accepted"),
            (Code::BadRequest, "400 Bad Request"),
            (Code::Unavailable, "503 Service Unavailable"),
        ];
        for (code, line) in codes {
            let handler: Handler = Box::new(move |_, _| Answer {
                code,
                body: Vec::new(),
            });
            let head = probe("arn:case:role/front");
            let duplex = Duplex::new(&config, &head, usize::MAX, Duration::ZERO);
            let (listener, _) = wired(&keys, &front.pem);
            let outcome = duplex.handled(&listener, &handler);
            assert_eq!(outcome, Outcome::Answered(code), "{line}");
            let answer =
                format!("HTTP/1.1 {line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            assert_eq!(duplex.script().received, answer.as_bytes(), "{line}");
        }
    }

    fn panicking() -> Handler {
        Box::new(|admission, _| {
            if admission.principal() == "panic" {
                panic!("the case's handler panics");
            }
            Answer {
                code: Code::Ok,
                body: b"{}".to_vec(),
            }
        })
    }

    #[test]
    fn a_handlers_panic_closes_its_connection_with_no_http_byte() {
        let keys = keys();
        let front = front("case front");
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            let duplex = Duplex::new(&config, &probe("panic"), usize::MAX, Duration::ZERO);
            let (listener, refusals) = wired(&keys, &front.pem);
            let handler = panicking();
            let served =
                panic::catch_unwind(AssertUnwindSafe(|| duplex.handled(&listener, &handler)));
            assert!(
                served.is_err(),
                "{version:?}: the panic passes out of the connection"
            );
            let script = duplex.script();
            assert!(script.received.is_empty(), "{version:?}: no HTTP byte");
            assert!(
                !unframed(&script.wire),
                "{version:?}: no HTTP byte on the wire"
            );
            assert_eq!(refusals.read().verified, 0, "{version:?}");
        }
        let (listener, _) = wired(&keys, &front.pem);
        let bound = listener
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let _serving = bound.serve(panicking()).expect("the workers start");
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            let mut stream = taped(address, &config);
            while stream.conn.is_handshaking() {
                stream
                    .conn
                    .complete_io(&mut stream.sock)
                    .expect("the handshake");
            }
            stream.write_all(&probe("panic")).expect("the request");
            stream.flush().expect("the request");
            let mut answer = Vec::new();
            let read = stream
                .read_to_end(&mut answer)
                .map_err(|error| error.kind());
            assert_eq!(answer, b"", "{version:?}: no HTTP byte");
            let closed = matches!(
                read,
                Err(io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset)
            );
            assert!(
                closed,
                "{version:?}: the connection closes with no close alert: {read:?}"
            );
            assert!(
                !unframed(&stream.sock.read),
                "{version:?}: no HTTP byte on the wire"
            );
            let after = talk(address, &config, &probe("arn:case:role/front"));
            assert_eq!(
                after,
                (answered(), Ok(())),
                "{version:?}: the worker serves on"
            );
        }
    }
}

mod gt_2_the_verified_count {
    use super::*;

    #[test]
    fn one_refusal_on_a_direct_connection_and_two_on_a_verified_one_read_1_and_2() {
        let keys = keys();
        let front = front("case front");
        let served = serve_wired(&keys, &front.pem);
        let admitted = principal("GET", "/v1/health", "arn:case:role/front", b"");
        let unnamed = request("GET", "/v1/health", "", b"");
        let direct = talk(served.address, &client(&keys, &TLS13), &admitted);
        assert_eq!(direct, (REFUSAL.to_vec(), Ok(())));
        for version in VERSIONS {
            let config = presenting(&keys, version, &front);
            assert_eq!(
                talk(served.address, &config, &unnamed),
                (REFUSAL.to_vec(), Ok(()))
            );
            assert_eq!(
                talk(served.address, &config, &admitted),
                (answered(), Ok(()))
            );
        }
        let counts = Refused {
            direct: 1,
            verified: 2,
        };
        assert_eq!(
            served.refusals.read(),
            counts,
            "an admission moves neither count"
        );
    }
}

mod gt_5_admission_through_the_anchor {
    use super::ep_14_no_request_text_and_no_key::{JUNK, UNDECODED, restarted};
    use super::*;

    #[test]
    fn a_request_is_admitted_through_the_gate_that_anchored_builds_over_a_certificate_made_in_memory()
     {
        let keys = keys();
        let anchor = front("case front");
        assert!(!Gate::unwired().wired());
        let gate = Gate::anchored(&anchor.pem).expect("the trust anchor");
        assert!(gate.wired());
        let refusals = gate.refusals();
        let listener = Listener::new(&keys.key, &keys.chain, gate).expect("the wired listener");
        let bound = listener
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let (handler, log) = recording();
        let _serving = bound.serve(handler).expect("the workers start");
        let body = br#"{"case":"gt-5"}"#;
        let probe = principal("POST", "/v1/intake", "arn:case:role/front", body);
        let answer = talk(address, &presenting(&keys, &TLS13, &anchor), &probe);
        assert_eq!(answer, (answered(), Ok(())));
        let admitted = Seen {
            query: Query::default(),
            action: Action::Intake,
            principal: "arn:case:role/front".to_owned(),
            length: 15,
            body: body.to_vec(),
            ended: Ok(()),
        };
        assert_eq!(seen(&log), [admitted]);
        assert_eq!(refusals.read().direct + refusals.read().verified, 0);
    }

    #[test]
    fn a_bundle_with_no_certificate_that_can_be_a_clients_leaf_wires_no_listener() {
        let keys = keys();
        let authority = |name: &str| {
            let mut params = named(name);
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            (params, KeyPair::generate().expect("a key"))
        };
        let (root, root_key) = authority("case root");
        let root_pem = root.self_signed(&root_key).expect("the root").pem();
        let (middle, middle_key) = authority("case intermediate");
        let middle_cert = middle
            .signed_by(&middle_key, &Issuer::new(root, root_key))
            .expect("the intermediate");
        let leaf_key = KeyPair::generate().expect("a key");
        let leaf = named("case leaf")
            .signed_by(&leaf_key, &Issuer::new(middle, middle_key))
            .expect("the leaf");
        let own_key = KeyPair::generate().expect("a key");
        let mut serving = named("case server");
        serving.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
        let serving = serving.self_signed(&own_key).expect("a certificate");
        let mut empty = named("case empty usage");
        empty
            .custom_extensions
            .push(rcgen::CustomExtension::from_oid_content(
                &[2, 5, 29, 37],
                vec![0x30, 0],
            ));
        let empty = empty.self_signed(&own_key).expect("a certificate");
        let mut expired = named("case expired");
        expired.not_after = rcgen::date_time_ymd(2001, 1, 1);
        let expired = expired.self_signed(&own_key).expect("a certificate");
        let ruled_out = [
            ("one authority", root_pem.clone()),
            (
                "an authority and its intermediate",
                format!("{root_pem}{}", middle_cert.pem()),
            ),
            ("a certificate for server authentication", serving.pem()),
            (
                "a certificate with an empty extended key usage",
                empty.pem(),
            ),
            ("a certificate past its last day", expired.pem()),
        ];
        for (row, bundle) in ruled_out {
            let gate = Gate::anchored(&bundle).expect("the bundle parses");
            assert!(gate.wired(), "{row}");
            let error = Listener::new(&keys.key, &keys.chain, gate).err();
            assert_eq!(error, Some(ListenerError::Anchor), "{row}");
        }

        let bundle = format!("{root_pem}{}{}", serving.pem(), leaf.pem());
        let served = serve_wired(&keys, &bundle);
        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        let chain = vec![leaf.der().clone(), middle_cert.der().clone()];
        let key = PrivatePkcs8KeyDer::from(leaf_key.serialize_der());
        let config = versioned(&keys, &TLS13).with_client_auth_cert(chain, key.into());
        let config = Arc::new(config.expect("the client's chain"));
        assert_eq!(
            talk(served.address, &config, &probe),
            (answered(), Ok(())),
            "the control: a leaf of the bundle whose intermediate the client sends"
        );
    }

    #[test]
    fn a_bundle_whose_leaf_the_library_refuses_for_its_path_alone_wires_a_listener() {
        let keys = keys();
        let authority = |name: &str| {
            let mut params = named(name);
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            (params, KeyPair::generate().expect("a key"))
        };
        let (mut issuer, issuer_key) = authority("case constrained issuer");
        issuer.name_constraints = Some(rcgen::NameConstraints {
            permitted_subtrees: vec![rcgen::GeneralSubtree::DnsName(
                "permitted.example".to_owned(),
            )],
            excluded_subtrees: Vec::new(),
        });
        let issuer_pem = issuer.self_signed(&issuer_key).expect("the issuer").pem();
        let leaf_key = KeyPair::generate().expect("a key");
        let mut leaf = named("case leaf");
        let outside = "outside.example".try_into().expect("a name");
        leaf.subject_alt_names = vec![rcgen::SanType::DnsName(outside)];
        let leaf = leaf
            .signed_by(&leaf_key, &Issuer::from_params(&issuer, &issuer_key))
            .expect("the leaf");
        let (second, second_key) = authority("case second root");
        let second_pem = second.self_signed(&second_key).expect("a root").pem();
        let mut crossed = issuer.clone();
        crossed.name_constraints = None;
        let crossed = crossed
            .signed_by(&issuer_key, &Issuer::new(second, second_key))
            .expect("the issuer's certificate under the second root");

        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        let presenting = |chain: Vec<CertificateDer<'static>>| {
            let key = PrivatePkcs8KeyDer::from(leaf_key.serialize_der());
            let config = versioned(&keys, &TLS13).with_client_auth_cert(chain, key.into());
            Arc::new(config.expect("the client's chain"))
        };
        let alone = presenting(vec![leaf.der().clone()]);
        let started = [
            (
                "a constrained issuer and a leaf outside its constraint",
                format!("{issuer_pem}{}", leaf.pem()),
            ),
            (
                "the same two and a second root",
                format!("{issuer_pem}{second_pem}{}", leaf.pem()),
            ),
        ];
        for (row, bundle) in &started {
            let gate = Gate::anchored(bundle).expect("the bundle parses");
            let listener = Listener::new(&keys.key, &keys.chain, gate);
            let listener = listener.unwrap_or_else(|error| panic!("{row}: {error:?}"));
            let duplex = Duplex::new(&alone, &probe, usize::MAX, Duration::ZERO);
            assert_eq!(
                duplex.served(&listener),
                Outcome::Closed(Closed::Handshake),
                "{row}: the library refuses the leaf's one path of the bundle at the handshake"
            );
            assert!(duplex.script().received.is_empty(), "{row}: no HTTP byte");
        }

        let served = serve_wired(&keys, &started[1].1);
        let chain = presenting(vec![leaf.der().clone(), crossed.der().clone()]);
        assert_eq!(
            talk(served.address, &chain, &probe),
            (answered(), Ok(())),
            "the leaf with its issuer's certificate under the second root is admitted"
        );
    }

    #[test]
    fn a_wired_start_judges_each_pinned_certificate_at_one_reading_of_its_clock() {
        let keys = keys();
        let reads = AtomicUsize::new(0);
        let started = |bundle: Option<&str>, reading: SystemTime| {
            let anchored = |bundle| Gate::anchored(bundle).expect("the bundle parses");
            let gate = bundle.map_or_else(Gate::unwired, anchored);
            let before = reads.load(Ordering::SeqCst);
            let clock = || {
                reads.fetch_add(1, Ordering::SeqCst);
                reading
            };
            let error = Listener::new_on(&keys.key, &keys.chain, gate, &clock).err();
            (error, reads.load(Ordering::SeqCst) - before)
        };
        let month = |year, month| {
            let seconds = rcgen::date_time_ymd(year, month, 1).unix_timestamp();
            UNIX_EPOCH + Duration::from_secs(u64::try_from(seconds).expect("a day from 1970 on"))
        };
        let own_key = KeyPair::generate().expect("a key");
        let valid = |name: &str, from: i32, to: i32| {
            let mut params = named(name);
            params.not_before = rcgen::date_time_ymd(from, 1, 1);
            params.not_after = rcgen::date_time_ymd(to, 1, 1);
            params.self_signed(&own_key).expect("a certificate").pem()
        };
        let whole = valid("case from 1970", 1970, 2031);
        let two = valid("case first", 2030, 2031) + &valid("case second", 2040, 2041);
        let before_1970 = UNIX_EPOCH - Duration::from_nanos(1);
        let refused = Some(ListenerError::Anchor);
        let rows = [
            ("the first instant of 1970", &whole, UNIX_EPOCH, None),
            ("one nanosecond before 1970", &whole, before_1970, refused),
            ("before both periods", &two, month(2029, 6), refused),
            ("inside the first period", &two, month(2030, 6), None),
            ("between the two periods", &two, month(2035, 6), refused),
            ("inside the second period", &two, month(2040, 6), None),
            ("past both periods", &two, month(2041, 6), refused),
        ];
        for (row, bundle, reading, due) in rows {
            assert_eq!(started(Some(bundle), reading), (due, 1), "{row}");
        }
        assert_eq!(
            started(None, before_1970),
            (None, 0),
            "an unwired start reads no clock"
        );
    }

    #[test]
    fn anchored_refuses_an_empty_bundle_a_text_with_no_certificate_and_a_bundle_the_parser_refuses()
    {
        let (anchor, second) = (front("case front"), front("case front two"));
        let key_text = KeyPair::generate().expect("a key").serialize_pem();
        let refused = [
            ("an empty bundle", String::new()),
            (
                "a text with no certificate",
                "not a certificate\n".to_owned(),
            ),
            ("a key alone", key_text),
            ("a block the PEM parser refuses", UNDECODED.to_owned()),
            (
                "a certificate and a block the PEM parser refuses",
                format!("{}{UNDECODED}", anchor.pem),
            ),
            ("a block that holds no certificate", JUNK.to_owned()),
            (
                "a certificate and a block that holds no certificate",
                format!("{}{JUNK}", anchor.pem),
            ),
            (
                "a block that holds a second BEGIN line",
                restarted(&anchor.pem, "\n"),
            ),
        ];
        for (row, bundle) in &refused {
            let error = Gate::anchored(bundle).err();
            assert_eq!(error, Some(ListenerError::Anchor), "{row}");
        }
        let held = [
            anchor.pem.clone(),
            format!("{}{}", anchor.pem, second.pem),
            format!("{}\n{}", anchor.pem, second.pem),
            format!("front one\n{}front two\n{}", anchor.pem, second.pem),
            format!(
                "-----BEGIN NOTE-----\nfront one\n-----END NOTE-----\n{}",
                anchor.pem
            ),
        ];
        for bundle in held {
            let gate = Gate::anchored(&bundle);
            assert!(gate.is_ok_and(|gate| gate.wired()), "the control: {bundle}");
        }

        assert_eq!(ANCHOR_BYTES, 16_384);
        let mut at = anchor.pem.repeat(16_384 / anchor.pem.len());
        at.push_str(&"\n".repeat(16_384 - at.len()));
        assert_eq!(at.len(), 16_384, "a bundle at the cap");
        let over = format!("{at}\n");
        let error = Gate::anchored(&over).err();
        assert_eq!(
            error,
            Some(ListenerError::Anchor),
            "a bundle one byte past the cap"
        );
        let keys = keys();
        let probe = principal("GET", "/v1/health", "arn:case:role/front", b"");
        for version in VERSIONS {
            let gate = Gate::anchored(&at).expect("a bundle at the cap");
            assert!(
                gate.wired(),
                "{version:?}: a bundle at the cap wires the gate"
            );
            let listener = Listener::new(&keys.key, &keys.chain, gate).expect("the listener");
            let duplex = Duplex::new(&client(&keys, version), &probe, usize::MAX, Duration::ZERO);
            assert_eq!(
                duplex.served(&listener),
                Outcome::Refused,
                "{version:?}: a client with no certificate completes its handshake"
            );
        }

        let fits = ANCHOR_BYTES / anchor.pem.len();
        let over = anchor.pem.repeat(fits + 1);
        assert!(over.len() > ANCHOR_BYTES, "a bundle past the cap");
        let error = Gate::anchored(&over).err();
        assert_eq!(error, Some(ListenerError::Anchor), "a bundle past the cap");
        let at = anchor.pem.repeat(fits);
        assert!(at.len() <= ANCHOR_BYTES, "a bundle inside the cap");
        for version in VERSIONS {
            let gate = Gate::anchored(&at).expect("a bundle inside the cap");
            let listener = Listener::new(&keys.key, &keys.chain, gate).expect("the listener");
            let duplex = Duplex::new(&client(&keys, version), &probe, usize::MAX, Duration::ZERO);
            assert_eq!(
                duplex.served(&listener),
                Outcome::Refused,
                "{version:?}: a client with no certificate completes its handshake"
            );
        }
    }
}

mod body_bytes_beside_the_head {
    use super::*;

    #[test]
    fn the_connection_uses_the_stream_for_the_head_then_only_to_send_a_refusal() {
        let source = include_str!("../src/server.rs");
        let (_, request) = source
            .split_once("self.gate.connection(stream.conn.peer_certificates());")
            .expect("the verified connection");
        let (request, _) = request.split_once("\n    }\n").expect("the method end");
        let (head, judgment) = request
            .split_once("match self.gate.admit(connection, &head) {")
            .expect("the head judgment");
        let (refusal, admitted) = judgment.split_once("Ok(admission) =>").expect("admission");
        let (_, answer) = admitted.split_once("\n        };").expect("the answer");
        let accesses: Vec<_> = head
            .lines()
            .chain(refusal.lines())
            .chain(answer.lines())
            .map(str::trim)
            .filter(|line| line.contains("stream"))
            .collect();
        assert_eq!(
            accesses,
            [
                "let head = match http::read_head(&mut stream) {",
                "stream.sock.deadline = accepted + ANSWER;",
                "let sent = send(&mut stream, &bytes);",
            ]
        );
    }

    #[test]
    fn a_head_and_its_body_in_one_record_reach_the_handler_whole_and_once() {
        let keys = keys();
        let anchor = front("case front");
        let body: Vec<u8> = (0..=255).collect();
        let sent = principal("POST", "/v1/intake", "arn:case:role/front", &body);
        let trailing = [&sent[..], b"bytes past the declared body"].concat();
        for version in VERSIONS {
            let config = presenting(&keys, version, &anchor);
            for bytes in [&sent, &trailing] {
                let shown = bytes.len();
                let duplex = Duplex::new(&config, b"", usize::MAX, Duration::ZERO);
                duplex.script().on_late = bytes.clone();
                let (listener, refusals) = wired(&keys, &anchor.pem);
                let (handler, log) = recording();
                let outcome = duplex.handled(&listener, &handler);
                assert_eq!(outcome, Outcome::Answered(Code::Ok), "{version:?} {shown}");
                let script = duplex.script();
                let one = (records(&script.late_out), script.late_out.first());
                assert_eq!(
                    one,
                    (1, Some(&23)),
                    "{version:?} {shown}: one application record"
                );
                assert_eq!(
                    script.late, 1,
                    "{version:?} {shown}: one read behind the handshake"
                );
                let expected = Seen {
                    query: Query::default(),
                    action: Action::Intake,
                    principal: "arn:case:role/front".to_owned(),
                    length: 256,
                    body: body.clone(),
                    ended: Ok(()),
                };
                assert_eq!(
                    seen(&log),
                    [expected],
                    "{version:?} {shown}: the body whole and once"
                );
                assert_eq!(script.received, answered(), "{version:?} {shown}");
                assert_eq!(refusals.read().verified, 0, "{version:?} {shown}");
            }
        }
    }

    #[test]
    fn a_refused_requests_body_beside_its_head_reaches_no_handler() {
        let keys = keys();
        let anchor = front("case front");
        let body: Vec<u8> = (0..=255).collect();
        let past: Vec<u8> = vec![b'x'; 4_097];
        for version in VERSIONS {
            let verified = presenting(&keys, version, &anchor);
            let rows = [
                (
                    "no principal",
                    &verified,
                    request("POST", "/v1/intake", "Content-Length: 256\r\n", &body),
                    &body,
                ),
                (
                    "a length past the bound",
                    &verified,
                    principal("POST", "/v1/operator", "arn:case:role/front", &past),
                    &past,
                ),
                (
                    "a direct connection",
                    &client(&keys, version),
                    principal("POST", "/v1/intake", "arn:case:role/front", &body),
                    &body,
                ),
            ];
            for (row, config, bytes, body) in rows {
                let mut plaintext = bytes.as_slice();
                tod_listener_https::read_head(&mut plaintext).expect("a complete head");
                assert_eq!(plaintext, body.as_slice(), "{version:?} {row}");
                let duplex = Duplex::new(config, b"", usize::MAX, Duration::ZERO);
                duplex.script().on_late = bytes;
                let (listener, refusals) = wired(&keys, &anchor.pem);
                assert_eq!(
                    duplex.served(&listener),
                    Outcome::Refused,
                    "{version:?} {row}"
                );
                let script = duplex.script();
                let one = (records(&script.late_out), script.late_out.first());
                assert_eq!(
                    one,
                    (1, Some(&23)),
                    "{version:?} {row}: one application record"
                );
                assert_eq!(script.late, 1, "{version:?} {row}");
                assert_eq!(script.received, REFUSAL, "{version:?} {row}");
                let read = refusals.read();
                assert_eq!(read.direct + read.verified, 1, "{version:?} {row}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod eight_and_more_overlapping_admitted_requests {
    use std::process::Command;

    use super::*;

    const ROLE: &str = "TOD_LISTENER_CASE_ROLE";
    /// The listening socket queues these connections while all eight workers are busy.
    const QUEUED: usize = 2;

    fn tasks() -> usize {
        let tasks = std::fs::read_dir("/proc/self/task").expect("the process's tasks");
        tasks.count()
    }

    fn queued(
        address: SocketAddr,
        config: &Arc<ClientConfig>,
        at: usize,
    ) -> StreamOwned<ClientConnection, TcpStream> {
        let name = ServerName::try_from("localhost").expect("a name");
        let mut tls = ClientConnection::new(Arc::clone(config), name).expect("a client");
        let probe = principal("GET", "/v1/health", &format!("queued-{at}"), b"");
        tls.writer().write_all(&probe).expect("the queued request");
        let mut socket = TcpStream::connect(address).expect("a queued connection");
        let guard = Some(FIXTURE_GUARD);
        socket
            .set_read_timeout(guard)
            .expect("the probe's hang guard");
        socket
            .set_write_timeout(guard)
            .expect("the probe's hang guard");
        while tls.wants_write() {
            tls.write_tls(&mut socket).expect("the queued hello");
        }
        StreamOwned::new(tls, socket)
    }

    fn answer(stream: &mut impl Read) -> (Vec<u8>, Result<(), io::ErrorKind>) {
        let mut answer = Vec::new();
        let read = stream.read_to_end(&mut answer).map(|_| ());
        (answer, read.map_err(|error| error.kind()))
    }

    #[test]
    fn child() {
        if std::env::var(ROLE).as_deref() != Ok("overlap") {
            return;
        }
        let keys = keys();
        let anchor = front("case front");
        let (listener, refusals) = wired(&keys, &anchor.pem);
        let bound = listener
            .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
            .expect("a bind on loopback");
        let address = bound.address();
        let (handler, latch) = latched();
        let before = tasks();
        let serving = bound.serve(handler).expect("the workers start");
        assert_eq!(
            tasks(),
            before + WORKERS,
            "the start adds the eight workers to {before}"
        );
        let config = presenting(&keys, &TLS13, &anchor);
        let mut held = Vec::with_capacity(WORKERS);
        for at in 0..WORKERS {
            let mut stream = handshaken(address, &config);
            let probe = principal("GET", "/v1/health", &format!("held-{at}"), b"");
            stream
                .write_all(&probe)
                .and_then(|()| stream.flush())
                .expect("the held request");
            held.push(stream);
        }
        assert_eq!(
            latch.entries(WORKERS),
            names("held", WORKERS),
            "eight in service at once"
        );
        let mut waiting: Vec<_> = (0..QUEUED).map(|at| queued(address, &config, at)).collect();
        let overlapping = tasks();
        assert_eq!(
            overlapping,
            before + WORKERS,
            "ten overlapping requests, eight in service, add no task to the eight workers"
        );
        println!("\n@overlap {WORKERS} admitted and {QUEUED} queued");
        latch.open(WORKERS + QUEUED);
        for (at, stream) in held.iter_mut().chain(&mut waiting).enumerate() {
            assert_eq!(answer(stream), (answered(), Ok(())), "request {at}");
        }
        assert_eq!(latch.entries(QUEUED), names("queued", QUEUED));
        assert_eq!(latch.peak.load(Ordering::SeqCst), WORKERS);
        let none = Refused {
            direct: 0,
            verified: 0,
        };
        assert_eq!(refusals.read(), none);
        drop(serving);
        while tasks() != before {
            std::thread::yield_now();
        }
        println!("@overlap answered");
    }

    #[test]
    fn eight_admitted_requests_in_service_and_two_queued_add_no_task_to_the_eight_workers() {
        let mut command = Command::new(std::env::current_exe().expect("the test binary"));
        command
            .args([
                "eight_and_more_overlapping_admitted_requests::child",
                "--exact",
            ])
            .args(["--nocapture", "--test-threads=1"])
            .env(ROLE, "overlap");
        let checkpoints = ["@overlap 8 admitted and 2 queued", "@overlap answered"];
        child_case(&mut command, &checkpoints, 0);
    }
}

mod project_intakes {
    use super::*;

    const WORDS: [Option<&str>; 3] = [Some("a-b"), None, Some("a")];
    const PATHS: [&str; 3] = ["/v1/intake/a-b", "/v1/intake", "/v1/intake/a"];
    const PRINCIPAL: &str = "arn:case:role/front";

    fn serve_projects(keys: &Keys, bundle: &str, words: &[Option<&str>]) -> Wired {
        let gate = Gate::for_projects(bundle, words).expect("the trust anchor");
        let refusals = gate.refusals();
        let listener = Listener::new(&keys.key, &keys.chain, gate).expect("the wired listener");
        let bound = listener.bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
        let bound = bound.expect("a bind on loopback");
        let (address, (handler, log)) = (bound.address(), recording());
        Wired {
            _serving: bound.serve(handler).expect("the workers start"),
            address,
            refusals,
            log,
        }
    }

    /// The actions that the handler sees for `targets` in order; every other target reads the one refusal.
    fn admitted(words: &[Option<&str>], targets: &[(&str, &str)]) -> Vec<(usize, Action)> {
        let (keys, front) = (keys(), front("case front"));
        let served = serve_projects(&keys, &front.pem, words);
        let config = presenting(&keys, &TLS13, &front);
        let mut admitted = Vec::new();
        for (at, (method, target)) in targets.iter().enumerate() {
            let sent = principal(method, target, PRINCIPAL, b"");
            let (answer, read) = talk(served.address, &config, &sent);
            assert_eq!(read, Ok(()), "{method} {target}");
            if answer == answered() {
                let last = seen(&served.log).pop().expect("an admission");
                admitted.push((at, last.action));
            } else {
                assert_eq!(answer, REFUSAL, "{method} {target}");
            }
        }
        assert_eq!(
            seen(&served.log).len(),
            admitted.len(),
            "the handler's count"
        );
        let refused = u64::try_from(targets.len() - admitted.len()).expect("a count");
        assert_eq!(served.refusals.read().verified, refused);
        admitted
    }

    #[test]
    fn each_word_s_path_admits_a_post_as_its_place_and_every_near_miss_reads_the_refusal() {
        let mut targets: Vec<_> = PATHS.map(|path| ("POST", path)).into();
        targets.extend(
            PAIRS[1..]
                .iter()
                .map(|(method, target, _)| (*method, *target)),
        );
        targets.extend(PATHS.map(|path| ("GET", path)));
        targets.extend(["post", "PUT", "HEAD"].map(|method| (method, PATHS[2])));
        let near = [
            "/v1/intake/",
            "/v1/intake/a/",
            "/v1/intake/a?x=1",
            "/v1/intake/a?",
            "/v1/intake/a/b",
            "/v1/intake/a-",
            "/v1/intake/ab",
            "/v1/intake/b",
            "/v1/intake/A",
            "/v1/Intake/a",
            "/v1/intake/%61",
            "/v1/intake%2Fa",
            "/v1/intake//a",
            "//v1/intake/a",
            "/v1/intake/./a",
            "/v1/intake/a;x=1",
            "/v1/intake?a",
            "/v1/a",
        ];
        targets.extend(near.map(|target| ("POST", target)));
        let landed = [Action::Health, Action::Reports, Action::Operator];
        let own = [0, 1, 2].map(Action::ProjectIntake);
        let expected: Vec<_> = own.into_iter().chain(landed).enumerate().collect();
        assert_eq!(admitted(&WORDS, &targets), expected);
    }

    #[test]
    fn the_landed_path_is_refused_where_each_project_has_a_word_and_is_the_landed_action_with_none()
    {
        let targets = [("POST", "/v1/intake"), ("POST", "/v1/intake/a")];
        let own = Action::ProjectIntake(0);
        assert_eq!(admitted(&[Some("a")], &targets), [(1, own)]);
        assert_eq!(admitted(&[None], &targets), [(0, own)]);
        assert_eq!(admitted(&[], &targets), [(0, Action::Intake)]);
    }

    #[test]
    fn each_project_s_path_has_the_landed_bound_and_refuses_what_the_landed_path_refuses() {
        assert_eq!(Action::ProjectIntake(7).bound(), Action::Intake.bound());
        let (keys, front) = (keys(), front("case front"));
        let served = serve_projects(&keys, &front.pem, &WORDS);
        let config = presenting(&keys, &TLS13, &front);
        let direct = versioned(&keys, &TLS13).with_no_client_auth();
        let length = usize::try_from(Action::Intake.bound()).expect("a length");
        let body: Vec<u8> = (0..=u8::MAX).cycle().take(length).collect();
        let one = format!("{PRINCIPAL_HEADER}: {PRINCIPAL}\r\n");
        for (at, path) in PATHS.into_iter().enumerate() {
            let whole = principal("POST", path, PRINCIPAL, &body);
            assert_eq!(
                talk(served.address, &config, &whole).0,
                answered(),
                "{path}"
            );
            let last = seen(&served.log).pop().expect("an admission");
            assert_eq!(
                (last.action, last.ended),
                (Action::ProjectIntake(at), Ok(()))
            );
            assert!(last.body == body, "{path}: the body read whole");
            let over = format!("{one}Content-Length: {}\r\n", body.len() + 1);
            let refused = [
                (&config, over.as_str()),
                (&config, &one),
                (&config, "Content-Length: 0\r\n"),
                (&config, &format!("{one}Transfer-Encoding: chunked\r\n")),
                (&config, &format!("{one}{one}Content-Length: 0\r\n")),
                (
                    &Arc::new(direct.clone()),
                    &format!("{one}Content-Length: 0\r\n"),
                ),
            ];
            for (config, lines) in refused {
                let sent = request("POST", path, lines, b"");
                assert_eq!(
                    talk(served.address, config, &sent).0,
                    REFUSAL,
                    "{path} {lines}"
                );
            }
        }
        assert_eq!(seen(&served.log).len(), 3);
        let read = served.refusals.read();
        assert_eq!((read.direct, read.verified), (3, 15));
    }

    #[test]
    fn a_query_on_another_pair_reads_the_refusal_and_no_handler_runs() {
        let targets = [
            ("POST", "/v1/intake?limit=1"),
            ("POST", "/v1/intake/a?limit=1"),
            ("POST", "/v1/intake/a?cursor=0"),
            ("POST", "/v1/operator?limit=1"),
            ("GET", "/v1/health?limit=1"),
            ("POST", "/v1/reports?limit=1"),
            ("GET", "/v1/reports/?limit=1"),
            ("GET", "/v1/other?limit=1"),
            ("GET", "/?limit=1"),
        ];
        for words in [&[][..], &WORDS] {
            assert_eq!(admitted(words, &targets), []);
        }
    }

    #[test]
    fn a_word_with_a_question_mark_admits_no_target_and_the_word_ahead_of_it_admits_its_own() {
        let targets = [("POST", "/v1/intake/a?limit=1"), ("POST", "/v1/intake/a")];
        let (marked, own) = (Some("a?limit=1"), Action::ProjectIntake(1));
        assert_eq!(admitted(&[marked], &targets), []);
        assert_eq!(admitted(&[marked, Some("a")], &targets), [(1, own)]);
    }

    #[test]
    fn a_bundle_that_anchors_no_gate_anchors_none_for_projects() {
        let refused = Gate::for_projects("no certificate", &WORDS).err();
        assert_eq!(refused, Some(ListenerError::Anchor));
    }

    #[test]
    fn a_word_held_twice_is_admitted_as_the_place_of_its_first_entry() {
        let words = [Some("a"), None, Some("a"), None, Some("b")];
        let targets = PATHS.map(|path| ("POST", path));
        let own = [(1, 1), (2, 0)].map(|(at, place)| (at, Action::ProjectIntake(place)));
        assert_eq!(admitted(&words, &targets), own);
        let last = [("POST", "/v1/intake/b")];
        assert_eq!(admitted(&words, &last), [(0, Action::ProjectIntake(4))]);
    }
}

mod queries_of_the_reports {
    use super::*;

    const TABLE: &str = include_str!("../../../fixtures/listener/queries.txt");
    const PRINCIPAL: &str = "arn:case:role/front";

    fn spelled(query: Query) -> Vec<String> {
        let cursor = query.offset.map(|offset| match query.cutoff {
            Some(Cutoff { bytes, lines }) => format!("cursor={offset}.{bytes}.{lines}"),
            None => format!("cursor={offset}"),
        });
        let limit = query.limit.map(|limit| format!("limit={limit}"));
        cursor.into_iter().chain(limit).collect()
    }

    #[test]
    fn each_text_of_the_table_reads_its_verdict_and_an_admitted_one_stands_as_its_numbers() {
        let (keys, front) = (keys(), front("case front"));
        let served = serve_wired(&keys, &front.pem);
        let config = presenting(&keys, &TLS13, &front);
        let direct = Arc::new(versioned(&keys, &TLS13).with_no_client_auth());
        let ask = |config: &Arc<ClientConfig>, target: &str| {
            let sent = principal("GET", target, PRINCIPAL, b"");
            let (answer, read) = talk(served.address, config, &sent);
            assert_eq!(read, Ok(()), "{target}");
            let seen = std::mem::take(&mut *served.log.lock().expect("the log"));
            let queries: Vec<_> = seen.into_iter().map(|seen| seen.query).collect();
            (answer, queries)
        };
        let refusal = || (REFUSAL.to_vec(), vec![]);
        let plain = (answered(), vec![Query::default()]);
        assert_eq!(ask(&config, "/v1/reports"), plain);
        let mut counts = Refused {
            direct: 0,
            verified: 0,
        };
        for row in TABLE.lines() {
            let (verdict, text) = row.split_once(' ').unwrap_or((row, ""));
            let target = format!("/v1/reports?{text}");
            let read = ask(&config, &target);
            if verdict == "admitted" {
                let (answer, queries) = read;
                assert_eq!(answer, answered(), "{row}");
                let mut pairs: Vec<_> = text.split('&').collect();
                pairs.sort_unstable();
                let queries: Vec<_> = queries.into_iter().map(spelled).collect();
                assert_eq!(queries, [pairs], "{row}");
                assert_eq!(ask(&direct, &target), refusal(), "{row}");
                counts.direct += 1;
            } else {
                assert_eq!(verdict, "refused", "{row}");
                assert_eq!(read, refusal(), "{row}");
                counts.verified += 1;
            }
            assert_eq!(served.refusals.read(), counts, "{row}");
        }
        assert!(counts.direct > 0 && counts.verified > 0, "{counts:?}");
    }
}
