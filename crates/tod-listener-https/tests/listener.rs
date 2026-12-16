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
    Answer, Closed, Code, Gate, HEAD, Handler, HeadError, Listener, ListenerError, Outcome,
    Serving, Transport,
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

fn client(keys: &Keys, version: &'static SupportedProtocolVersion) -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.add(keys.authority.clone()).expect("the authority");
    #[expect(
        deprecated,
        reason = "the cases' client runs on the listener's one provider"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[version])
        .expect("the version")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Arc::new(config)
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

fn serve(keys: &Keys) -> (Serving, Arc<AtomicUsize>) {
    let bound = listener(keys)
        .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
        .expect("a bind on loopback");
    let (handler, calls) = counting();
    (bound.serve(handler), calls)
}

/// `exchange` returns the plaintext read from the server, including partial data if a read fails.
fn exchange(at: SocketAddr, config: &Arc<ClientConfig>, request: &[u8]) -> Vec<u8> {
    let name = ServerName::try_from("localhost").expect("a name");
    let tls = ClientConnection::new(Arc::clone(config), name).expect("a client");
    let mut stream = StreamOwned::new(tls, TcpStream::connect(at).expect("a connection"));
    let _ = stream.write_all(request).and_then(|()| stream.flush());
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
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

impl Write for Duplex {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut guard = self.0.borrow_mut();
        let script = &mut *guard;
        let mut rest = bytes;
        while !rest.is_empty() && script.client.read_tls(&mut rest)? > 0 {
            if script.client.process_new_packets().is_err() {
                break;
            }
        }
        let mut chunk = [0; 4_096];
        while let Ok(read @ 1..) = script.client.reader().read(&mut chunk) {
            script.received.extend_from_slice(&chunk[..read]);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Transport for Duplex {
    fn limit(&mut self, within: Duration) -> io::Result<()> {
        let mut script = self.0.borrow_mut();
        let elapsed = script.elapsed;
        script.limits.push((elapsed, within));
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
            "127.0.0.1",
            "127.0.0.2",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.1",
        ] {
            let listener =
                Listener::new(&keys.key, &keys.chain, Gate::unwired()).expect("the listener");
            let bound = listener
                .bind(asked.parse().expect("an address"), 0)
                .expect("a bind");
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
        let refused: [IpAddr; 9] = [
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            IpAddr::V6(Ipv6Addr::UNSPECIFIED),
            IpAddr::V6(Ipv6Addr::LOCALHOST),
            "8.8.8.8".parse().expect("an address"),
            "169.254.0.1".parse().expect("an address"),
            "172.32.0.1".parse().expect("an address"),
            "100.64.0.1".parse().expect("an address"),
            "11.0.0.1".parse().expect("an address"),
            "255.255.255.255".parse().expect("an address"),
        ];
        for address in refused {
            let listener =
                Listener::new(&keys.key, &keys.chain, Gate::unwired()).expect("the listener");
            let bound = listener.bind(address, 0);
            assert_eq!(bound.err(), Some(ListenerError::Address), "{address}");
        }
    }

    #[test]
    fn a_port_in_use_fails_the_bind() {
        let keys = keys();
        let (serving, _) = serve(&keys);
        let listener =
            Listener::new(&keys.key, &keys.chain, Gate::unwired()).expect("the listener");
        let taken = listener.bind(IpAddr::V4(Ipv4Addr::LOCALHOST), serving.address().port());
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
        let (serving, calls) = serve(&keys);
        let probes = probes();
        assert_eq!(probes.len(), 8);
        for version in VERSIONS {
            let config = client(&keys, version);
            for probe in &probes {
                let answer = exchange(serving.address(), &config, probe);
                assert_eq!(
                    answer,
                    REFUSAL,
                    "{version:?} {:?}",
                    String::from_utf8_lossy(probe)
                );
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(serving.refusals().read().direct, 16);
    }

    #[test]
    fn two_whole_requests_in_one_write_read_one_answer_then_the_end() {
        let keys = keys();
        let (serving, calls) = serve(&keys);
        let first = b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n";
        let twice = [&first[..], first].concat();
        for version in VERSIONS {
            let answer = exchange(serving.address(), &client(&keys, version), &twice);
            assert_eq!(answer, REFUSAL, "{version:?}");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_framing_fault_and_a_near_miss_read_the_refusal() {
        let keys = keys();
        let (serving, calls) = serve(&keys);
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
            let answer = exchange(serving.address(), &config, request);
            assert_eq!(answer, REFUSAL, "{:?}", String::from_utf8_lossy(request));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_failed_handshake_and_a_head_that_does_not_parse_close_with_no_http_byte() {
        let keys = keys();
        let (serving, calls) = serve(&keys);
        let mut plain = TcpStream::connect(serving.address()).expect("a connection");
        let _ = plain.write_all(b"GET /v1/health HTTP/1.1\r\nHost: localhost\r\n\r\n");
        let mut answer = Vec::new();
        let _ = plain.read_to_end(&mut answer);
        assert!(!answer.starts_with(b"HTTP"), "{answer:?}");
        let config = client(&keys, &TLS13);
        for request in [
            &b"GET /v1/health HTTP/9.9\r\n\r\n"[..],
            b"GET /v1/health HTTP/1.1\r\nX Y: z\r\n\r\n",
        ] {
            let answer = exchange(serving.address(), &config, request);
            assert_eq!(answer, b"", "{:?}", String::from_utf8_lossy(request));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(serving.refusals().read().direct, 0);
    }
}

fn listener(keys: &Keys) -> Listener {
    Listener::new(&keys.key, &keys.chain, Gate::unwired()).expect("the listener")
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
        let (serving, calls) = serve(&keys);
        for version in VERSIONS {
            let config = client(&keys, version);
            let at = exchange(serving.address(), &config, &sized(16_384));
            assert_eq!(at, REFUSAL, "{version:?}: a head of 16 KiB");
            let past = exchange(serving.address(), &config, &sized(16_385));
            assert_eq!(past, b"", "{version:?}: one byte past");
            let at = exchange(serving.address(), &config, &with_headers(64));
            assert_eq!(at, REFUSAL, "{version:?}: 64 headers");
            let past = exchange(serving.address(), &config, &with_headers(65));
            assert_eq!(past, b"", "{version:?}: 65 headers");
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

mod gt_2_the_direct_count {
    use super::*;

    #[test]
    fn a_refusal_moves_the_direct_count_and_a_connection_with_no_request_moves_neither() {
        let keys = keys();
        let (serving, _) = serve(&keys);
        assert_eq!(
            (
                serving.refusals().read().direct,
                serving.refusals().read().verified
            ),
            (0, 0)
        );
        let config = client(&keys, &TLS13);
        let name = ServerName::try_from("localhost").expect("a name");
        let tls = ClientConnection::new(Arc::clone(&config), name).expect("a client");
        let socket = TcpStream::connect(serving.address()).expect("a connection");
        let mut closing = StreamOwned::new(tls, socket);
        while closing.conn.is_handshaking() {
            closing
                .conn
                .complete_io(&mut closing.sock)
                .expect("the handshake");
        }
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
                serving.refusals().read().direct,
                serving.refusals().read().verified
            ),
            (0, 0)
        );
        let probe = b"GET /v1/health HTTP/1.1\r\n\r\n";
        assert_eq!(exchange(serving.address(), &config, probe), REFUSAL);
        assert_eq!(
            (
                serving.refusals().read().direct,
                serving.refusals().read().verified
            ),
            (1, 0)
        );
        let mut silent = TcpStream::connect(serving.address()).expect("a connection");
        silent
            .shutdown(std::net::Shutdown::Write)
            .expect("a half close");
        let mut rest = Vec::new();
        let _ = silent.read_to_end(&mut rest);
        assert_eq!(
            (
                serving.refusals().read().direct,
                serving.refusals().read().verified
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
        let (serving, _) = serve(&keys);
        for version in VERSIONS {
            let config = client(&keys, version);
            for round in 0..2 {
                let name = ServerName::try_from("localhost").expect("a name");
                let tls = ClientConnection::new(Arc::clone(&config), name).expect("a client");
                let socket = TcpStream::connect(serving.address()).expect("a connection");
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
    let empty = Answer {
        code: Code::Unavailable,
        body: Vec::new(),
    }
    .bytes();
    assert_eq!(
        empty,
        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let full = Answer {
        code: Code::Accepted,
        body: b"{\"v\":1}".to_vec(),
    }
    .bytes();
    let expected = b"HTTP/1.1 202 Accepted\r\nContent-Length: 7\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"v\":1}";
    assert_eq!(full, expected);
    let lines = [(Code::Ok, "200 OK"), (Code::BadRequest, "400 Bad Request")];
    for (code, line) in lines {
        let bytes = Answer {
            code,
            body: Vec::new(),
        }
        .bytes();
        assert!(
            bytes.starts_with(format!("HTTP/1.1 {line}\r\n").as_bytes()),
            "{code:?}"
        );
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

    fn needles(key_pem: &str) -> Vec<Vec<u8>> {
        let der = rustls::pki_types::PrivateKeyDer::from_pem_slice(key_pem.as_bytes())
            .map(|key| key.secret_der().to_vec())
            .unwrap_or_default();
        let mut needles = vec![MARKER.as_bytes().to_vec()];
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

    #[test]
    fn no_error_text_of_the_listener_holds_the_marker_or_the_key() {
        let keys = keys();
        let other = keys_of_another_leaf();
        let planted_key =
            format!("-----BEGIN PRIVATE KEY-----\n{MARKER}\n-----END PRIVATE KEY-----\n");
        let mut texts = Vec::new();
        let mut searched = needles(&keys.key);
        searched.extend(needles(&other));
        for (key, chain) in [
            (other.as_str(), keys.chain.as_str()),
            (planted_key.as_str(), keys.chain.as_str()),
            (keys.key.as_str(), MARKER),
            (keys.key.as_str(), ""),
        ] {
            let error = Listener::new(key, chain, Gate::unwired())
                .err()
                .expect("a refusal");
            texts.push((format!("{error:?}"), format!("{error:#?}")));
        }
        let unparsed = format!("GET /v1/health HTTP/1.1\r\nX {MARKER}: v\r\n\r\n");
        let error = tod_listener_https::read_head(&mut unparsed.as_bytes())
            .err()
            .expect("no head");
        texts.push((format!("{error:?}"), format!("{error:?}")));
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
            texts.push((format!("{outcome:?}"), format!("{outcome:?}")));
        }
        assert_eq!(texts.len(), 8);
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
        let (serving, calls) = serve(&keys);
        let mut requests = probes();
        requests.push(b"POST /v1/intake HTTP/1.1\r\nx-tod-principal: arn:case:role/front\r\nContent-Length: 2\r\n\r\n{}".to_vec());
        requests.push(b"POST /v1/intake HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec());
        for version in VERSIONS {
            let config = client(&keys, version);
            for request in &requests {
                let answer = exchange(serving.address(), &config, request);
                assert_eq!(
                    answer,
                    REFUSAL,
                    "{version:?} {:?}",
                    String::from_utf8_lossy(request)
                );
            }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0, "no handler ran");
        println!(
            "\n@gt5 seen {seen} refused {}",
            serving.refusals().read().direct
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
        let output = command.output().expect("the child runs");
        let out = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{output:?}");
        let line = out
            .lines()
            .find(|line| line.starts_with("@gt5 "))
            .expect("the child's line");
        assert_eq!(line, format!("@gt5 seen {} refused 20", SHAPED.len()));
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
        let found = relative(&crates, hits(&files, &needles));
        let expected = vec![(
            "tod-listener-https/src/server.rs".to_owned(),
            "TcpListener::bind".to_owned(),
        )];
        assert_eq!(found, expected);
        let text =
            std::fs::read_to_string(crates.join(&expected[0].0)).expect("the server's source");
        assert_eq!(text.matches("TcpListener::bind").count(), 1);
    }

    #[test]
    fn no_wildcard_address_stands_in_the_workspaces_sources_outside_the_model_lanes_refusal() {
        let (crates, files) = workspace_sources();
        let needles = [
            "\"0.0.0.0\"",
            "\"[::]\"",
            "\"::\"",
            "UNSPECIFIED",
            "INADDR_ANY",
            "Ipv4Addr::new(0, 0, 0, 0)",
            "Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0)",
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
    }
}

#[test]
fn a_tcp_stream_takes_the_time_left_as_its_read_and_write_timeouts() {
    let peer = std::net::TcpListener::bind("127.0.0.1:0").expect("a peer on loopback");
    let mut stream = TcpStream::connect(peer.local_addr().expect("the peer")).expect("a stream");
    let left = Duration::from_millis(3_250);
    stream.limit(left).expect("the limit");
    assert_eq!(stream.read_timeout().expect("a read timeout"), Some(left));
    assert_eq!(stream.write_timeout().expect("a write timeout"), Some(left));
}

#[test]
fn a_dropped_serving_ends_its_workers_and_closes_its_socket() {
    let keys = keys();
    let (serving, _) = serve(&keys);
    let at = serving.address();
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

#[test]
fn a_handle_taken_before_the_workers_start_reads_their_later_refusals() {
    let keys = keys();
    let bound = listener(&keys)
        .bind(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)
        .expect("a bind on loopback");
    let refusals = bound.refusals();
    let (handler, _) = counting();
    let serving = bound.serve(handler);
    assert_eq!(refusals.read().direct, 0);
    let probe = b"GET /v1/health HTTP/1.1\r\n\r\n";
    assert_eq!(
        exchange(serving.address(), &client(&keys, &TLS13), probe),
        REFUSAL
    );
    assert_eq!((refusals.read().direct, refusals.read().verified), (1, 0));
}

#[test]
fn the_refusals_write_takes_the_time_left_to_the_answers_deadline() {
    let keys = keys();
    for version in VERSIONS {
        let head = b"GET /v1/health HTTP/1.1\r\n\r\n";
        let duplex = Duplex::new(&client(&keys, version), head, 1, Duration::from_millis(5));
        assert_eq!(
            duplex.served(&listener(&keys)),
            Outcome::Refused,
            "{version:?}"
        );
        let script = duplex.script();
        assert_eq!(script.received, REFUSAL, "{version:?}");
        let (at, left) = *script.limits.last().expect("the write's limit");
        assert_eq!(at + left, tod_listener_https::ANSWER, "{version:?}");
        assert!(
            at < HEAD,
            "{version:?}: the head arrived inside its deadline"
        );
    }
}
