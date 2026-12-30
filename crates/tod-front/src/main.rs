//! The front's forwarder: the gateway calls it with a request that IAM admitted, and it sends that request to the host over TLS.
//!
//! It presents the front's client certificate and accepts a host whose certificate the run's root signed for the host's name. The caller's
//! name is the one that the gateway's own context holds, and it reaches the host as the one line `x-tod-principal`.
//! The front forwards the caller's body and, for `GET /v1/reports`, the optional query parameters `limit` (one number) and `cursor` (one or three dot-separated numbers), and it returns an empty 502 response for an invalid reports query before connecting to the host.
//! A host that cannot be reached or proven gives the caller 502 with no body, and the log one line with the reason.

#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::io::{self, ErrorKind, IoSlice, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, pem::PemObject};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{Value, json};

const HEAD_BYTES: usize = 16 * 1024;
const HEADERS: usize = 64;
/// The greatest length of an answer's body in bytes.
const ANSWER_BYTES: u64 = 4 << 20;
const ROOTS: usize = 2;
const CONNECT: Duration = Duration::from_secs(5);
const READER: Duration = Duration::from_secs(5);
const WAIT: Duration = Duration::from_secs(28);
const KEY: &str = "TOD_FRONT_KEY";

type Fault = Box<dyn std::error::Error>;

fn setting(name: &str) -> Result<String, Fault> {
    std::env::var(name).map_err(|_| format!("{name} is not set").into())
}

struct Answer {
    status: u16,
    head: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Answer {
    fn headers(&self, name: &str) -> impl Iterator<Item = &str> {
        self.head
            .iter()
            .filter(move |(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers(name).next()
    }

    /// `Ok(None)` means connection closure marks the end of the body.
    fn length(&self) -> Result<Option<u64>, Fault> {
        if self.status < 200 || self.header("transfer-encoding").is_some() {
            return Err("the answer has a framing that is not read".into());
        }
        let refused = "the answer states no single length";
        let mut lengths = self.headers("content-length");
        match (lengths.next(), lengths.next()) {
            (None, _) => Ok(None),
            (Some(length), None) if length.bytes().all(|b| b.is_ascii_digit()) => {
                length.parse().map(Some).map_err(|_| refused.into())
            }
            _ => Err(refused.into()),
        }
    }
}

fn opened(stream: &mut (impl Read + Write), head: &str, body: &[u8]) -> Result<Answer, Fault> {
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    let mut read = Vec::new();
    let mut part = [0; HEAD_BYTES];
    loop {
        let mut lines = [httparse::EMPTY_HEADER; HEADERS];
        let mut parsed = httparse::Response::new(&mut lines);
        if let httparse::Status::Complete(at) = parsed.parse(&read)? {
            let status = parsed.code.ok_or("an answer with no status")?;
            let head = parsed
                .headers
                .iter()
                .map(|h| {
                    (
                        h.name.to_string(),
                        String::from_utf8_lossy(h.value).into_owned(),
                    )
                })
                .collect();
            return Ok(Answer {
                status,
                head,
                body: read.split_off(at),
            });
        }
        let room = HEAD_BYTES - read.len();
        if room == 0 {
            return Err("the answer's head is over its bound".into());
        }
        match stream.read(&mut part[..room])? {
            0 => return Err("the connection ended with no answer".into()),
            n => read.extend_from_slice(&part[..n]),
        }
    }
}

/// `whole` stops at the declared length and rejects both a short body and excess bytes already buffered with the head.
/// For a connection-delimited body, `whole` reads to EOF or until it detects a byte beyond `ANSWER_BYTES`.
fn whole(stream: &mut impl Read, mut answer: Answer) -> Result<Answer, Fault> {
    let length = answer.length()?;
    if let Some(length) = length
        && length > ANSWER_BYTES
    {
        return Err(format!("the answer states {length} bytes").into());
    }
    let most = length
        .unwrap_or(ANSWER_BYTES + 1)
        .saturating_sub(answer.body.len() as u64);
    stream.take(most).read_to_end(&mut answer.body)?;
    let read = answer.body.len() as u64;
    if read > ANSWER_BYTES || length.is_some_and(|length| length != read) {
        return Err(format!("the answer has {read} bytes and states {length:?}").into());
    }
    Ok(answer)
}

fn exchange(stream: &mut (impl Read + Write), head: &str, body: &[u8]) -> Result<Answer, Fault> {
    let answer = opened(stream, head, body)?;
    whole(stream, answer)
}

/// `call` runs its operation again on `Interrupted`. On the first `WouldBlock`, `call` returns `TimedOut` for
/// the triggering call and every later call on the same `Limited` instance.
struct Limited<S> {
    stream: S,
    wait: Duration,
    passed: bool,
}

impl<S> Limited<S> {
    fn call<T>(&mut self, mut run: impl FnMut(&mut S) -> io::Result<T>) -> io::Result<T> {
        while !self.passed {
            match run(&mut self.stream) {
                Err(fault) if fault.kind() == ErrorKind::Interrupted => {}
                Err(fault) if fault.kind() == ErrorKind::WouldBlock => self.passed = true,
                done => return done,
            }
        }
        let limit = self.wait.as_secs();
        let says = format!("a read or a write passed its limit of {limit} seconds");
        Err(io::Error::new(ErrorKind::TimedOut, says))
    }
}

impl<S: Read> Read for Limited<S> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        self.call(|stream| stream.read(into))
    }
}

impl<S: Write> Write for Limited<S> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.call(|stream| stream.write(bytes))
    }

    fn write_vectored(&mut self, parts: &[IoSlice<'_>]) -> io::Result<usize> {
        self.call(|stream| stream.write_vectored(parts))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.call(S::flush)
    }
}

fn limited(stream: TcpStream, wait: Option<Duration>) -> Result<Limited<TcpStream>, Fault> {
    stream.set_read_timeout(wait)?;
    stream.set_write_timeout(wait)?;
    Ok(Limited {
        stream,
        wait: wait.unwrap_or_default(),
        passed: false,
    })
}

fn dialed(
    address: impl ToSocketAddrs,
    wait: Option<Duration>,
) -> Result<Limited<TcpStream>, Fault> {
    limited(TcpStream::connect(address)?, wait)
}

fn near<S>(
    all: impl Iterator<Item = SocketAddr>,
    mut dial: impl FnMut(SocketAddr) -> Result<S, Fault>,
) -> Result<S, Fault> {
    let mut last = Err("localhost has no loopback address".into());
    for address in all.filter(|address| address.ip().is_loopback()) {
        last = dial(address);
        if last.is_ok() {
            break;
        }
    }
    last
}

/// A value of the parameter store, by the platform's own reader that runs beside this program.
fn parameter(variable: &str) -> Result<Vec<u8>, Fault> {
    let (name, token) = (setting(variable)?, setting("AWS_SESSION_TOKEN")?);
    let mut reader = "localhost:2773"
        .to_socket_addrs()
        .map_err(Fault::from)
        .and_then(|all| near(all, |address| dialed(address, Some(READER))))
        .map_err(|fault| format!("{variable} does not read: {fault}"))?;
    held(&mut reader, variable, &name, &token)
}

/// `held` returns the UTF-8 bytes of `Parameter.Value`. When `variable == KEY`, `held` requires that
/// `Parameter.Type` equals `SecureString`.
fn held(
    reader: &mut (impl Read + Write),
    variable: &str,
    name: &str,
    token: &str,
) -> Result<Vec<u8>, Fault> {
    let head = format!(
        "GET /systemsmanager/parameters/get?withDecryption=true&name={} HTTP/1.0\r\nHost: localhost\r\nX-Aws-Parameters-Secrets-Token: {token}\r\n\r\n",
        name.replace('/', "%2F"),
    );
    let answer = exchange(reader, &head, &[])
        .map_err(|fault| format!("{variable} does not read: {fault}"))?;
    if answer.status != 200 {
        return Err(format!("{variable} does not read: {}", answer.status).into());
    }
    let answer: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    let parameter = &answer["Parameter"];
    let value = parameter["Value"]
        .as_str()
        .ok_or_else(|| format!("{variable} reads as no value"))?;
    if variable == KEY && parameter["Type"] != "SecureString" {
        return Err(format!("{variable} is no sealed parameter").into());
    }
    Ok(value.into())
}

#[expect(deprecated, reason = "the provider is ring, as in the host's listener")]
fn client() -> rustls::ConfigBuilder<ClientConfig, rustls::WantsVerifier> {
    ClientConfig::builder()
}

fn bad(name: &str) -> Fault {
    format!("{name} holds no value of its form").into()
}

/// `nested` returns `true` for a PEM text in which a `-----BEGIN ` line stands inside an open block. Lines end
/// at `\n` and at `\r`. A `-----BEGIN ` line opens a block under its label, the text up to the first `-` of the
/// line's closing run of `-` and spaces. A line that starts with `-----END `, that label and `-----` closes the
/// block. The body of `nested` equals the body of `nested` in `crates/tod-listener-https/src/gate.rs`.
fn nested(text: &str) -> bool {
    let mut open = None;
    for line in text.split(['\n', '\r']) {
        if let Some(rest) = line.strip_prefix("-----BEGIN ") {
            if open.is_some() {
                return true;
            }
            let body = rest.trim_end_matches(['-', ' ']).len();
            open = Some(&rest[..body + rest[body..].find('-').unwrap_or(0)]);
        } else if open.is_some_and(|label| line.starts_with(&format!("-----END {label}-----"))) {
            open = None;
        }
    }
    false
}

/// `marked` returns `true` when `text` contains exactly `read` occurrences of `-----BEGIN ` followed by `label`,
/// and exactly `read` of `-----END ` followed by `label`, at any position. An empty `label` counts the marks of
/// every label.
fn marked(text: &[u8], label: &str, read: usize) -> bool {
    ["-----BEGIN ", "-----END "].iter().all(|mark| {
        let mark = format!("{mark}{label}");
        let at = text.windows(mark.len());
        at.filter(|at| *at == mark.as_bytes()).count() == read
    })
}

fn certificates(name: &str, text: &[u8]) -> Result<Vec<CertificateDer<'static>>, Fault> {
    if std::str::from_utf8(text).map_or(true, nested) {
        return Err(bad(name));
    }
    let all: Vec<_> = CertificateDer::pem_slice_iter(text)
        .collect::<Result<_, _>>()
        .map_err(|_| bad(name))?;
    if all.is_empty() || !marked(text, "CERTIFICATE-----", all.len()) {
        Err(bad(name))
    } else {
        Ok(all)
    }
}

fn roots(text: &[u8]) -> Result<RootCertStore, Fault> {
    let all = certificates("TOD_FRONT_ROOT", text)?;
    let twice = (1..all.len()).any(|at| all[..at].contains(&all[at]));
    if all.len() > ROOTS || twice || !marked(text, "", all.len()) {
        return Err(bad("TOD_FRONT_ROOT"));
    }
    let mut roots = RootCertStore::empty();
    for root in all {
        roots.add(root).map_err(|_| bad("TOD_FRONT_ROOT"))?;
    }
    Ok(roots)
}

fn way(value: impl Fn(&str) -> Result<Vec<u8>, Fault>) -> Result<Arc<ClientConfig>, Fault> {
    let roots = roots(&value("TOD_FRONT_ROOT")?)?;
    let key = PrivateKeyDer::from_pem_slice(&value(KEY)?).map_err(|_| bad(KEY))?;
    let chain = certificates("TOD_FRONT_CERT", &value("TOD_FRONT_CERT")?)?;
    let mut way = client()
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)
        .map_err(|error| match error {
            rustls::Error::InvalidCertificate(_) => bad("TOD_FRONT_CERT"),
            _ => bad(KEY),
        })?;
    way.resumption = rustls::client::Resumption::disabled();
    Ok(Arc::new(way))
}

/// `decoded` requires an input length divisible by four and permits up to two trailing padding characters.
fn decoded(text: &str) -> Result<Vec<u8>, Fault> {
    let refused = "the body is no base64 text";
    let data = text.trim_end_matches('=');
    if !text.len().is_multiple_of(4) || text.len() - data.len() > 2 {
        return Err(refused.into());
    }
    let mut body = Vec::with_capacity(text.len() / 4 * 3);
    for group in data.as_bytes().chunks(4) {
        let mut bits = 0;
        for byte in group {
            let six = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return Err(refused.into()),
            };
            bits = bits << 6 | u32::from(six);
        }
        let absent = 4 - group.len();
        let [_, bytes @ ..] = (bits << (6 * absent)).to_be_bytes();
        let (held, unused) = bytes.split_at(3 - absent);
        if unused.iter().any(|&byte| byte != 0) {
            return Err(refused.into());
        }
        body.extend_from_slice(held);
    }
    Ok(body)
}

/// For certificate refusals, `logged` reports only the `CertificateError` variant name.
fn logged(fault: Fault) -> Fault {
    let refused = fault
        .downcast_ref::<io::Error>()
        .and_then(io::Error::get_ref)
        .and_then(|error| error.downcast_ref());
    let Some(rustls::Error::InvalidCertificate(error)) = refused else {
        return fault;
    };
    let text = format!("{error:?}");
    let kind = text.split([' ', '(']).next().unwrap_or_default();
    format!("the host's certificate is refused: {kind}").into()
}

/// TLS verifies the host certificate against `name`; TCP connects to the first socket address resolved from `address`.
fn target(name: &str, address: &str) -> Result<(ServerName<'static>, SocketAddr), Fault> {
    let name = ServerName::try_from(name.to_owned()).map_err(|_| bad("TOD_FRONT_HOST_NAME"))?;
    let address = address
        .to_socket_addrs()
        .map_err(|fault| format!("TOD_FRONT_HOST gives no address: {fault}"))?
        .next()
        .ok_or("TOD_FRONT_HOST gives no address")?;
    Ok((name, address))
}

struct Request<'a> {
    principal: &'a str,
    path: &'a str,
    query: String,
    method: &'a str,
    body: Cow<'a, [u8]>,
}

fn number(text: &str) -> bool {
    text.parse::<u64>()
        .is_ok_and(|number| number.to_string() == text)
}

fn query(given: &Value) -> Result<String, Fault> {
    let fault = "the gateway gives the query in no known form";
    let mut text = String::new();
    if given.is_null() {
        return Ok(text);
    }
    for (name, value) in given.as_object().ok_or(fault)? {
        let value = value.as_str().ok_or(fault)?;
        match (name.as_str(), value.split('.').count()) {
            ("limit", 1) | ("cursor", 1 | 3) if value.split('.').all(number) => {}
            _ => return Err(fault.into()),
        }
        text += if text.is_empty() { "?" } else { "&" };
        text += &format!("{name}={value}");
    }
    Ok(text)
}

fn request(event: &Value) -> Result<Request<'_>, Fault> {
    let visible = |text: &&str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic());
    let context = &event["requestContext"];
    let principal = context["identity"]["userArn"].as_str().filter(visible);
    let principal = principal.ok_or("the gateway names no caller")?;
    let path = context["resourcePath"].as_str().filter(visible);
    let path = path.ok_or("the gateway names no path")?;
    let method = event["httpMethod"].as_str().filter(visible);
    let method = method.ok_or("the gateway names no method")?;
    let query = match (method, path) {
        ("GET", "/v1/reports") => query(&event["queryStringParameters"])?,
        _ => String::new(),
    };
    let body = match (&event["body"], &event["isBase64Encoded"]) {
        (Value::Null, Value::Null | Value::Bool(_)) => Cow::default(),
        (Value::String(text), Value::Null | Value::Bool(false)) => text.as_bytes().into(),
        (Value::String(text), Value::Bool(true)) => decoded(text)?.into(),
        _ => return Err("the gateway gives the body in no known form".into()),
    };
    Ok(Request {
        principal,
        path,
        query,
        method,
        body,
    })
}

fn relayed(host: &mut (impl Read + Write), name: &str, request: &Request) -> Result<Value, Fault> {
    let Request {
        principal,
        path,
        query,
        method,
        body,
    } = request;
    let head = format!(
        "{method} {path}{query} HTTP/1.1\r\nHost: {name}\r\nx-tod-principal: {principal}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let answer = exchange(host, &head, body)?;
    let kind = answer
        .header("content-type")
        .map_or(json!({}), |kind| json!({ "Content-Type": kind }));
    Ok(
        json!({ "statusCode": answer.status, "headers": kind, "body": String::from_utf8(answer.body)? }),
    )
}

/// Sends the request of `event` to the host and returns the host's answer in the gateway's form.
fn forward(way: &Arc<ClientConfig>, event: &Value) -> Result<Value, Fault> {
    let request = request(event)?;
    let name = setting("TOD_FRONT_HOST_NAME")?;
    let (verified, address) = target(&name, &setting("TOD_FRONT_HOST")?)?;
    let socket = limited(TcpStream::connect_timeout(&address, CONNECT)?, Some(WAIT))?;
    let session = ClientConnection::new(way.clone(), verified)?;
    relayed(&mut StreamOwned::new(session, socket), &name, &request)
}

/// On an event fault, `turn` sends an empty 502 response and writes one line to `log`.
fn turn<S: Read + Write>(
    runtime: &str,
    mut dial: impl FnMut(Option<Duration>) -> Result<S, Fault>,
    serve: impl FnOnce(&[u8]) -> Result<Value, Fault>,
    mut log: impl FnMut(String),
) -> Result<(), Fault> {
    let head =
        format!("GET /2018-06-01/runtime/invocation/next HTTP/1.0\r\nHost: {runtime}\r\n\r\n");
    let mut socket = dial(None)?;
    let next = opened(&mut socket, &head, &[])?;
    if next.status != 200 {
        return Err(format!("the runtime interface answers {}", next.status).into());
    }
    let id = next
        .header("lambda-runtime-aws-request-id")
        .ok_or("an invocation with no id")?
        .to_string();
    let answer = whole(&mut socket, next)
        .and_then(|event| serve(&event.body))
        .unwrap_or_else(|fault| {
            log(format!("front: {id}: {}", logged(fault)));
            json!({ "statusCode": 502, "headers": {}, "body": "" })
        })
        .to_string();
    drop(socket);
    let head = format!(
        "POST /2018-06-01/runtime/invocation/{id}/response HTTP/1.0\r\nHost: {runtime}\r\nContent-Length: {}\r\n\r\n",
        answer.len()
    );
    let status = opened(&mut dial(Some(WAIT))?, &head, answer.as_bytes())?.status;
    let says = format!("front: {id}: the runtime interface answers {status}");
    match status {
        202 => Ok(()),
        500.. => Err(says.into()),
        _ => {
            log(says);
            Ok(())
        }
    }
}

fn served(
    ready: &mut Option<Arc<ClientConfig>>,
    value: impl Fn(&str) -> Result<Vec<u8>, Fault>,
    send: impl Fn(&Arc<ClientConfig>, &Value) -> Result<Value, Fault>,
    event: &[u8],
) -> Result<Value, Fault> {
    // `served` waits until the first request to read parameters because `parameter` can answer from that point on.
    // If `way` fails, the next `served` call retries initialization.
    let way = match ready {
        Some(way) => way,
        None => ready.insert(way(value)?),
    };
    send(way, &serde_json::from_slice(event)?)
}

fn main() -> Result<(), Fault> {
    let runtime = setting("AWS_LAMBDA_RUNTIME_API")?;
    let mut ready = None;
    loop {
        let dial = |wait| dialed(&runtime, wait);
        let serve = |event: &[u8]| served(&mut ready, parameter, forward, event);
        turn(&runtime, dial, serve, |line| println!("{line}"))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The peer yields `.0` from the offset `.1`, at most `.3` bytes a read, and keeps what it was sent in `.2`.
    struct Peer(Vec<u8>, usize, Vec<u8>, usize);

    impl Read for Peer {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            let n = into.len().min(self.3).min(self.0.len() - self.1);
            into[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
            self.1 += n;
            Ok(n)
        }
    }

    impl Write for Peer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.2.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn an_answer_is_read_whole_or_not_at_all() {
        let ask = |answer: &str| {
            let mut peer = Peer(answer.as_bytes().to_vec(), 0, Vec::new(), 3);
            let read = exchange(&mut peer, "POST /a HTTP/1.1\r\n\r\n", b"body")
                .map(|a| (a.status, String::from_utf8(a.body).unwrap()))
                .map_err(|f| f.to_string());
            assert_eq!(peer.2, b"POST /a HTTP/1.1\r\n\r\nbody");
            read
        };
        assert_eq!(
            ask("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"),
            Ok((200, "hello".into()))
        );
        assert_eq!(
            ask("HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n"),
            Ok((403, String::new()))
        );
        assert_eq!(
            ask("HTTP/1.0 200 OK\r\n\r\nto the end"),
            Ok((200, "to the end".into()))
        );
        assert!(
            ask("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello").is_err(),
            "a cut answer"
        );
        assert!(ask("HTTP/1.1 200 OK\r\nContent-Le").is_err(), "a cut head");
        assert!(ask("").is_err(), "no answer");
    }

    #[test]
    fn a_status_out_of_its_form_is_a_fault() {
        let ask = |head: &str, step: usize| {
            let answer = format!("HTTP/1.1 {head}\r\n\r\n0123456789");
            let mut peer = Peer(answer.into_bytes(), 0, Vec::new(), step);
            exchange(&mut peer, "", &[]).map(|answer| (answer.status, answer.body.len()))
        };
        for step in [3, 1000] {
            let whole = ask("200 OK\r\nContent-Length: 10", step).unwrap();
            assert_eq!(whole, (200, 10));
            for status in ["20", "2000", "2 0", "OK"] {
                let head = format!("{status} OK\r\nContent-Length: 10");
                assert!(ask(&head, step).is_err(), "{status:?}");
            }
        }
    }

    #[test]
    fn a_length_that_differs_from_the_bytes_read_is_named_by_its_counts_alone() {
        let ask = |answer: &str, step: usize| {
            let mut peer = Peer(answer.as_bytes().to_vec(), 0, Vec::new(), step);
            let read = exchange(&mut peer, "", &[]).map(|answer| answer.body);
            read.map_err(|fault| fault.to_string())
        };
        let cut = ask("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello", 3);
        let says = "the answer has 5 bytes and states Some(9)";
        assert_eq!(cut, Err(says.to_owned()));
        let more = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello and more";
        let says = "the answer has 14 bytes and states Some(5)";
        assert_eq!(ask(more, 1000), Err(says.to_owned()));
    }

    #[test]
    fn an_answer_past_a_bound_is_refused_at_the_bound() {
        const STEP: usize = 1000;
        let ask = |head: &str, body: usize, step: usize| {
            let answer = [head.as_bytes(), &vec![b'a'; body]].concat();
            let mut peer = Peer(answer, 0, Vec::new(), step);
            let read = exchange(&mut peer, "", &[]).map(|answer| answer.body.len());
            (read.map_err(|fault| fault.to_string()), peer.1)
        };
        let bound = usize::try_from(ANSWER_BYTES).unwrap();
        let stated = |length: usize| format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n");

        let long = Err("the answer's head is over its bound".to_owned());
        let (read, given) = ask("HTTP/1.1 200 OK\r\nx: ", 4 * HEAD_BYTES, STEP);
        assert_eq!(read, long, "a head with no end");
        assert!((HEAD_BYTES..=HEAD_BYTES + STEP).contains(&given), "{given}");
        let filled = |length: usize| {
            let (start, end) = ("HTTP/1.1 200 OK\r\nx: ", "\r\nContent-Length: 0\r\n\r\n");
            let value = "a".repeat(length - start.len() - end.len());
            format!("{start}{value}{end}")
        };
        assert_eq!(ask(&filled(HEAD_BYTES), 0, STEP).0, Ok(0));
        assert_eq!(ask(&filled(HEAD_BYTES + 1), 0, STEP).0, long);

        let head = stated(bound + 1);
        let (read, given) = ask(&head, bound + 1, STEP);
        assert_eq!(read, Err(format!("the answer states {} bytes", bound + 1)));
        assert!(given <= head.len() + STEP, "{given}");
        assert_eq!(ask(&stated(bound), bound, 64 * 1024).0, Ok(bound));

        let head = "HTTP/1.1 200 OK\r\n\r\n";
        assert_eq!(ask(head, bound, 64 * 1024).0, Ok(bound));
        let (read, given) = ask(head, 2 * bound, 64 * 1024);
        assert!(read.is_err(), "no stated length, past the bound");
        assert!(given <= head.len() + bound + 64 * 1024, "{given}");

        assert_eq!(ask(&stated(5), 9, 1), (Ok(5), stated(5).len() + 5));

        assert_eq!((HEAD_BYTES, bound), (16_384, 4_194_304));
        assert_eq!([CONNECT, READER, WAIT].map(|w| w.as_secs()), [5, 5, 28]);
        let lines = |count: usize| {
            let others = "x: y\r\n".repeat(count - 1);
            format!("HTTP/1.1 200 OK\r\n{others}Content-Length: 5\r\n\r\n")
        };
        assert_eq!(ask(&lines(64), 5, STEP).0, Ok(5));
        assert!(ask(&lines(65), 5, STEP).0.is_err(), "65 header lines");
    }

    #[test]
    fn an_answer_whose_framing_is_not_read_is_a_fault() {
        let ask = |head: &str, body: &str, step: usize| {
            let mut peer = Peer(format!("{head}{body}").into_bytes(), 0, Vec::new(), step);
            let read = exchange(&mut peer, "", &[]).map(|answer| answer.body);
            (read.map_err(|fault| fault.to_string()), peer.1)
        };
        let unread = "the answer has a framing that is not read";
        let lengths = "the answer states no single length";
        for (status, lines, says) in [
            (200, "Transfer-Encoding: chunked\r\n", unread),
            (
                200,
                "transfer-encoding: gzip\r\nContent-Length: 5\r\n",
                unread,
            ),
            (100, "", unread),
            (101, "Content-Length: 5\r\n", unread),
            (199, "Content-Length: 5\r\n", unread),
            (200, "Content-Length: 5\r\ncontent-length: 9\r\n", lengths),
            (200, "Content-Length: 5\r\nContent-Length: 9\r\n", lengths),
            (200, "Content-Length: 5\r\nContent-Length: 5\r\n", lengths),
            (200, "Content-Length: +5\r\n", lengths),
            (200, "Content-Length: 5, 5\r\n", lengths),
            (200, "Content-Length: five\r\n", lengths),
            (200, "Content-Length: 1 0\r\n", lengths),
            (200, "Content-Length: 10.0\r\n", lengths),
            (200, "Content-Length: 1e1\r\n", lengths),
            (200, "Content-Length: -10\r\n", lengths),
            (200, "Content-Length: 0x0a\r\n", lengths),
            (200, "Content-Length:\r\n", lengths),
            (200, "Content-Length: 18446744073709551616\r\n", lengths),
        ] {
            let head = format!("HTTP/1.1 {status} OK\r\n{lines}\r\n");
            for step in [1, 1000] {
                for body in ["hello", "5\r\nhello\r\n0\r\n\r\n"] {
                    let (read, given) = ask(&head, body, step);
                    assert_eq!(read, Err(says.to_owned()), "{lines:?}, step {step}");
                    if step == 1 {
                        assert_eq!(given, head.len(), "refused ahead of the body: {lines:?}");
                    }
                }
            }
        }
        let zeros = "HTTP/1.1 200 OK\r\nContent-Length: 005\r\n\r\n";
        assert_eq!(ask(zeros, "hello", 1).0, Ok(b"hello".to_vec()));
    }

    fn answered(status: &str, lines: &str, body: &str) -> Peer {
        let length = body.len();
        let answer = format!("HTTP/1.1 {status}\r\n{lines}Content-Length: {length}\r\n\r\n{body}");
        Peer(answer.into_bytes(), 0, Vec::new(), 1000)
    }

    #[test]
    fn a_parameter_is_read_by_its_name_and_a_fault_names_its_variable_alone() {
        let ask = |mut peer: Peer| {
            let read = held(&mut peer, KEY, "/tod/key", "a-token");
            let sent = "GET /systemsmanager/parameters/get?withDecryption=true&name=%2Ftod%2Fkey HTTP/1.0\r\nHost: localhost\r\nX-Aws-Parameters-Secrets-Token: a-token\r\n\r\n";
            assert_eq!(String::from_utf8(peer.2).unwrap(), sent);
            read.map_err(|fault| fault.to_string())
        };
        let held = r#"{"Parameter":{"Name":"other","Type":"SecureString","Value":"the value"}}"#;
        assert_eq!(ask(answered("200 OK", "", held)), Ok(b"the value".to_vec()));
        for (status, body, says) in [
            ("400 Bad Request", "a-secret", "does not read: 400"),
            ("400 Bad Request", held, "does not read: 400"),
            ("201 Created", held, "does not read: 201"),
            ("500 Error", held, "does not read: 500"),
            ("200 OK", "a-secret", "reads as no value"),
            (
                "200 OK",
                r#"{"Parameter":{"Value":7}}"#,
                "reads as no value",
            ),
        ] {
            let says = Err(format!("TOD_FRONT_KEY {says}"));
            assert_eq!(ask(answered(status, "", body)), says, "{body}");
        }
        let cut = Peer(b"HTTP/1.1 200 OK\r\n".to_vec(), 0, Vec::new(), 1000);
        let says = "TOD_FRONT_KEY does not read: the connection ended with no answer";
        assert_eq!(ask(cut), Err(says.to_owned()));
    }

    #[test]
    fn the_key_alone_is_a_fault_where_its_parameter_is_not_sealed() {
        let (certificate, key) = identity();
        let ask = |variable: &str, kind: &str, value: &str| {
            let value = json!(value);
            let body = format!(r#"{{"Parameter":{{{kind}"Value":{value}}}}}"#);
            let mut reader = answered("200 OK", "", &body);
            let read = held(&mut reader, variable, "a-name", "a-token");
            read.map_err(|fault| fault.to_string())
        };
        let sealed = r#""Type":"SecureString","#;
        let read = ask("TOD_FRONT_KEY", sealed, &key);
        assert_eq!(read, Ok(key.clone().into_bytes()));
        for kind in [
            r#""Type":"String","#,
            r#""Type":"StringList","#,
            r#""Type":"securestring","#,
            r#""Type":["SecureString"],"#,
            r#""Type":true,"#,
            r#""Type":null,"#,
            "",
        ] {
            let says = "TOD_FRONT_KEY is no sealed parameter";
            assert_eq!(ask("TOD_FRONT_KEY", kind, &key), Err(says.to_owned()));
            for variable in ["TOD_FRONT_ROOT", "TOD_FRONT_CERT"] {
                let read = ask(variable, kind, &certificate);
                assert_eq!(read, Ok(certificate.clone().into_bytes()), "{kind}");
            }
        }
    }

    /// The tuple contains the turn result, the log, and the requests sent to `next` and `posted`, in that order.
    fn turned(
        next: Peer,
        posted: Peer,
        serve: impl FnOnce(&[u8]) -> Result<Value, Fault>,
    ) -> (Result<(), String>, Vec<String>, [String; 2]) {
        let (mut peers, mut waits, mut log) = ([next, posted], Vec::new(), Vec::new());
        let mut given = peers.iter_mut();
        let dial = |wait| {
            waits.push(wait);
            Ok(given.next().unwrap())
        };
        let done = turn("runtime", dial, serve, |line| log.push(line));
        assert!([None, Some(WAIT)].starts_with(&waits), "{waits:?}");
        let sent = peers.map(|peer| String::from_utf8(peer.2).unwrap());
        (done.map_err(|fault| fault.to_string()), log, sent)
    }

    const ID: &str = "Lambda-Runtime-Aws-Request-Id: an-id\r\n";
    const POLL: &str = "GET /2018-06-01/runtime/invocation/next HTTP/1.0\r\nHost: runtime\r\n\r\n";

    fn post(answer: &str) -> String {
        let length = answer.len();
        format!(
            "POST /2018-06-01/runtime/invocation/an-id/response HTTP/1.0\r\nHost: runtime\r\nContent-Length: {length}\r\n\r\n{answer}"
        )
    }

    #[test]
    fn a_fault_of_an_event_gives_an_empty_502_and_one_line_of_the_log() {
        let empty = post(r#"{"body":"","headers":{},"statusCode":502}"#);
        let taken = || answered("202 Accepted", "", "");

        let serve = |event: &[u8]| Ok(json!(String::from_utf8(event.to_vec())?));
        let (done, log, sent) = turned(answered("200 OK", ID, "an event"), taken(), serve);
        assert_eq!((done, log), (Ok(()), vec![]));
        assert_eq!(sent, [POLL.to_owned(), post(r#""an event""#)]);

        let refused = |_: &[u8]| {
            let refused = rustls::CertificateError::NotValidForNameContext {
                expected: ServerName::try_from("host.example")?,
                presented: vec!["DnsName(\"another.example\")".to_owned()],
            };
            Err(std::io::Error::other(rustls::Error::from(refused)).into())
        };
        let (done, log, sent) = turned(answered("200 OK", ID, "{}"), taken(), refused);
        let line = "front: an-id: the host's certificate is refused: NotValidForNameContext";
        assert_eq!((done, log), (Ok(()), vec![line.to_owned()]));
        assert_eq!(sent, [POLL.to_owned(), empty.clone()]);

        let bound = usize::try_from(ANSWER_BYTES).unwrap();
        let stated = format!(
            "HTTP/1.1 200 OK\r\n{ID}Content-Length: {}\r\n\r\n",
            bound + 1
        );
        let unstated = format!("HTTP/1.1 200 OK\r\n{ID}\r\n");
        for (head, says) in [
            (stated, format!("the answer states {} bytes", bound + 1)),
            (
                unstated,
                format!("the answer has {} bytes and states None", bound + 1),
            ),
        ] {
            let event = [head.as_bytes(), &vec![b'a'; bound + 1]].concat();
            let next = Peer(event, 0, Vec::new(), 64 * 1024);
            let (done, log, sent) = turned(next, taken(), |_| unreachable!());
            assert_eq!((done, log), (Ok(()), vec![format!("front: an-id: {says}")]));
            assert_eq!(sent, [POLL.to_owned(), empty.clone()]);
        }
    }

    #[test]
    fn a_status_of_the_runtime_interface_is_named() {
        let served = |_: &[u8]| Ok(json!("an answer"));
        let posted = |status: &str| {
            let next = answered("200 OK", ID, "{}");
            let (done, log, _) = turned(next, answered(status, "", "a-secret"), served);
            (done, log)
        };
        let line = |status| format!("front: an-id: the runtime interface answers {status}");
        assert_eq!(posted("413 Too Large"), (Ok(()), vec![line(413)]));
        assert_eq!(posted("500 Error"), (Err(line(500)), vec![]));
        assert_eq!(posted("200 OK"), (Ok(()), vec![line(200)]));
        assert_eq!(posted("499 Closed"), (Ok(()), vec![line(499)]));
        assert_eq!(posted("503 Unavailable"), (Err(line(503)), vec![]));
        let next = answered("200 OK", ID, "{}");
        let taken = answered("202 Accepted", "Transfer-Encoding: chunked\r\n", "");
        let (done, log, _) = turned(next, taken, served);
        assert_eq!((done, log), (Ok(()), vec![]), "the status alone is read");
        let none = || Peer(Vec::new(), 0, Vec::new(), 1);
        for (next, says) in [
            (
                answered("500 Error", "", "a-secret"),
                "the runtime interface answers 500",
            ),
            (
                answered("403 Forbidden", ID, "{}"),
                "the runtime interface answers 403",
            ),
            (
                answered("201 Created", ID, "{}"),
                "the runtime interface answers 201",
            ),
            (answered("200 OK", "", "{}"), "an invocation with no id"),
        ] {
            let (done, log, _) = turned(next, none(), served);
            assert_eq!((done, log), (Err(says.to_owned()), vec![]));
        }
        let (done, log, _) = turned(answered("200 OK", ID, "{}"), none(), served);
        assert_eq!(
            (done, log),
            (
                Err("the connection ended with no answer".to_owned()),
                vec![]
            )
        );
    }

    struct Cut(Peer);

    impl Read for Cut {
        fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
            match self.0.read(into)? {
                0 => Err(std::io::ErrorKind::UnexpectedEof.into()),
                n => Ok(n),
            }
        }
    }

    impl Write for Cut {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }

    #[test]
    fn an_answer_that_states_no_length_and_is_cut_is_a_fault() {
        let ask = |answer: &str| {
            let mut peer = Cut(Peer(answer.as_bytes().to_vec(), 0, Vec::new(), 3));
            exchange(&mut peer, "", &[]).map(|answer| answer.body)
        };
        assert!(ask("HTTP/1.1 200 OK\r\n\r\npart").is_err());
        let whole = ask("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nwhole");
        assert_eq!(whole.unwrap(), b"whole");
    }

    /// Each call takes the next step of `.0`. The bytes written stand in `.1`, and `.2` counts the calls.
    struct Script(Vec<Result<&'static [u8], ErrorKind>>, Vec<u8>, usize);

    impl Script {
        fn step(&mut self) -> io::Result<&'static [u8]> {
            self.2 += 1;
            self.0.remove(0).map_err(io::Error::from)
        }
    }

    impl Read for Script {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            self.step()?.read(into)
        }
    }

    impl Write for Script {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.step()?;
            self.1.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.step().map(|_| ())
        }
    }

    fn scripted(steps: &[Result<&'static [u8], ErrorKind>]) -> Limited<Script> {
        Limited {
            stream: Script(steps.to_vec(), Vec::new(), 0),
            wait: WAIT,
            passed: false,
        }
    }

    #[test]
    fn an_interrupted_call_is_made_again_and_the_request_is_sent_once() {
        let interrupted = Err(ErrorKind::Interrupted);
        let (head, rest) = (b"HTTP/1.1 200 OK\r\nContent-", b"Length: 5\r\n\r\nhello");
        let ask = |fault| {
            let mut host = scripted(&[
                interrupted,
                Ok(b""),
                Ok(b""),
                interrupted,
                Ok(b""),
                Ok(head),
                Err(fault),
                Ok(rest),
            ]);
            let read = exchange(&mut host, "a head, ", b"a body").map(|answer| answer.body);
            assert_eq!(host.stream.1, b"a head, a body");
            read.map_err(|fault| fault.downcast::<io::Error>().unwrap().kind())
        };
        assert_eq!(ask(ErrorKind::Interrupted), Ok(b"hello".to_vec()));
        let reset = ErrorKind::ConnectionReset;
        assert_eq!(ask(reset), Err(reset));
        assert_eq!(ask(ErrorKind::WouldBlock), Err(ErrorKind::TimedOut));
    }

    #[test]
    fn a_passed_limit_is_named_and_ends_each_later_call() {
        type Call = fn(&mut Limited<Script>) -> io::Result<usize>;
        let calls: [Call; 4] = [
            |host| host.read(&mut [0; 4]),
            |host| host.write(b"more"),
            |host| host.write_vectored(&[IoSlice::new(b"more")]),
            |host| host.flush().map(|()| 0),
        ];
        for first in calls {
            let mut host = scripted(&[Ok(b"part"), Err(ErrorKind::WouldBlock), Ok(b"late")]);
            assert_eq!(host.read(&mut [0; 4]).unwrap(), 4);
            for call in [first].iter().chain(&calls) {
                let fault = call(&mut host).unwrap_err();
                assert_eq!(fault.kind(), ErrorKind::TimedOut);
                let says = "a read or a write passed its limit of 28 seconds";
                assert_eq!(logged(fault.into()).to_string(), says);
            }
            assert_eq!(host.stream.2, 2, "the stream is called no more");
        }
    }

    #[test]
    fn the_reader_is_asked_at_a_loopback_address_alone() {
        let ask = |all: &[&str], taken: &str| {
            let all: Vec<SocketAddr> = all.iter().map(|one| one.parse().unwrap()).collect();
            let mut asked = Vec::new();
            let dial = |address: SocketAddr| {
                asked.push(address.to_string());
                if address.to_string() != taken {
                    return Err(format!("{address} is closed").into());
                }
                Ok(address.to_string())
            };
            let read = near(all.into_iter(), dial).map_err(|fault| fault.to_string());
            (asked, read)
        };
        let (six, four) = ("[::1]:2773", "127.0.0.1:2773");
        let others = ["192.0.2.1:2773", "[2001:db8::1]:2773", "198.51.100.7:2773"];
        let all = [others[0], six, others[1], four, others[2]];
        let both = vec![six.to_owned(), four.to_owned()];
        assert_eq!(ask(&all, six), (both[..1].to_vec(), Ok(six.to_owned())));
        assert_eq!(ask(&all, four), (both.clone(), Ok(four.to_owned())));
        let closed = Err(format!("{four} is closed"));
        assert_eq!(ask(&all, others[0]), (both, closed));
        let none = Err("localhost has no loopback address".to_owned());
        assert_eq!(ask(&others, others[0]), (vec![], none.clone()));
        assert_eq!(ask(&[], six), (vec![], none));
    }

    #[test]
    fn the_host_reads_the_event_s_caller_alone_and_its_answer_goes_back_in_the_gateway_s_form() {
        let ask = |body: Value, encoded: bool, mut host: Peer| {
            let event = json!({
                "httpMethod": "POST", "body": body, "isBase64Encoded": encoded, "path": "/other",
                "headers": { "x-tod-principal": "arn:b", "x": "y" },
                "multiValueHeaders": { "x-tod-principal": ["arn:b"], "x": ["y"] },
                "requestContext": { "resourcePath": "/v1/intake", "identity": { "userArn": "arn:a" } },
            });
            let answer = relayed(&mut host, "host.example", &request(&event).unwrap());
            let sent = String::from_utf8(host.2).unwrap();
            (sent, answer.map_err(|fault| fault.to_string()))
        };
        let sent = |length: usize, body: &str| {
            format!(
                "POST /v1/intake HTTP/1.1\r\nHost: host.example\r\nx-tod-principal: arn:a\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            )
        };
        let kind = "X: y\r\nContent-Type: application/json\r\n";
        let host = answered("202 Accepted", kind, "{\"a\":1}");
        let form = json!({ "statusCode": 202, "headers": { "Content-Type": "application/json" }, "body": "{\"a\":1}" });
        assert_eq!(ask(json!("é"), false, host), (sent(2, "é"), Ok(form)));
        let form = json!({ "statusCode": 403, "headers": {}, "body": "" });
        for (body, length, text) in [(json!("Zm8="), 2, "fo"), (Value::Null, 0, "")] {
            let host = answered("403 Forbidden", "", "");
            let read = ask(body, true, host);
            assert_eq!(read, (sent(length, text), Ok(form.clone())));
        }
        let other = b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n\xff".to_vec();
        let (_, answer) = ask(Value::Null, false, Peer(other, 0, Vec::new(), 1000));
        assert!(answer.unwrap_err().starts_with("invalid utf-8 sequence"));
    }

    #[test]
    fn each_visible_character_stands_in_a_text_of_the_request_head() {
        let every: String = ('!'..='~').collect();
        let event = json!({
            "httpMethod": every,
            "requestContext": { "resourcePath": every, "identity": { "userArn": every } },
        });
        let read = request(&event).unwrap();
        assert_eq!(
            [read.principal, read.path, read.method],
            [every.as_str(); 3]
        );
    }

    #[test]
    fn a_name_that_could_write_a_header_of_its_own_goes_nowhere() {
        let way = Arc::new(
            client()
                .with_root_certificates(RootCertStore::empty())
                .with_no_client_auth(),
        );
        let event = |arn: Value, path: &str| json!({ "httpMethod": "POST", "body": "", "requestContext": { "resourcePath": path, "identity": { "userArn": arn } } });
        for (event, says) in [
            (
                event(json!("arn:a\r\nx-tod-principal: arn:b"), "/v1/operator"),
                "the gateway names no caller",
            ),
            (
                event(json!("arn:a b"), "/v1/operator"),
                "the gateway names no caller",
            ),
            (
                event(json!(""), "/v1/operator"),
                "the gateway names no caller",
            ),
            (
                event(Value::Null, "/v1/operator"),
                "the gateway names no caller",
            ),
            (
                event(json!("arn:a"), "/v1/operator HTTP/1.1\r\nx: y"),
                "the gateway names no path",
            ),
        ] {
            assert_eq!(forward(&way, &event).unwrap_err().to_string(), says);
        }
    }

    #[test]
    fn a_caller_and_a_path_come_from_their_own_members_alone() {
        let event = json!({
            "httpMethod": "POST", "body": "", "path": "/v1/intake",
            "requestContext": {
                "resourcePath": "/v1/intake", "path": "/v1/intake",
                "identity": {
                    "userArn": "arn:a", "caller": "arn:a", "user": "arn:a",
                    "accountId": "arn:a", "cognitoIdentityId": "arn:a",
                },
            },
        });
        for (member, named) in [
            ("/requestContext/identity/userArn", "caller"),
            ("/requestContext/resourcePath", "path"),
        ] {
            for absent in [Value::Null, json!(""), json!("a b")] {
                let mut event = event.clone();
                *event.pointer_mut(member).unwrap() = absent;
                let fault = forward(&trusting_none(), &event).unwrap_err().to_string();
                assert_eq!(fault, format!("the gateway names no {named}"));
            }
        }
    }

    fn trusting_none() -> Arc<ClientConfig> {
        let roots = RootCertStore::empty();
        Arc::new(client().with_root_certificates(roots).with_no_client_auth())
    }

    fn admitted(body: Value, flag: Option<Value>) -> Value {
        let mut event = json!({
            "httpMethod": "POST", "body": body,
            "requestContext": { "resourcePath": "/v1/intake", "identity": { "userArn": "arn:a" } },
        });
        if let Some(flag) = flag {
            event["isBase64Encoded"] = flag;
        }
        event
    }

    #[test]
    fn each_text_of_the_request_head_is_visible_ascii() {
        for (member, named) in [
            ("/requestContext/identity/userArn", "caller"),
            ("/requestContext/resourcePath", "path"),
            ("/httpMethod", "method"),
        ] {
            for text in [
                "",
                "a b",
                "a\tb",
                "a\0b",
                "a\rb",
                "a\nb",
                "a\r\nx-tod-principal:b",
                "a\u{7f}",
                "é",
                "\ta",
                "a\u{1}b",
                "a\u{b}b",
                "a\u{c}b",
                "a\u{1f}b",
            ] {
                let mut event = admitted(json!(""), None);
                *event.pointer_mut(member).unwrap() = json!(text);
                let fault = forward(&trusting_none(), &event).unwrap_err().to_string();
                assert_eq!(fault, format!("the gateway names no {named}"), "{text:?}");
            }
        }
    }

    #[test]
    fn an_encoded_body_is_decoded_whole_or_refused() {
        for (text, body) in [
            ("", ""),
            ("Zg==", "f"),
            ("Zm8=", "fo"),
            ("Zm9v", "foo"),
            ("Zm9vYg==", "foob"),
            ("Zm9vYmE=", "fooba"),
            ("Zm9vYmFy", "foobar"),
        ] {
            assert_eq!(decoded(text).unwrap(), body.as_bytes(), "{text}");
        }
        assert_eq!(decoded("+/+/").unwrap(), [0xfb, 0xff, 0xbf]);
        let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let bytes = [
            0x00, 0x10, 0x83, 0x10, 0x51, 0x87, 0x20, 0x92, 0x8b, 0x30, 0xd3, 0x8f, 0x41, 0x14,
            0x93, 0x51, 0x55, 0x97, 0x61, 0x96, 0x9b, 0x71, 0xd7, 0x9f, 0x82, 0x18, 0xa3, 0x92,
            0x59, 0xa7, 0xa2, 0x9a, 0xab, 0xb2, 0xdb, 0xaf, 0xc3, 0x1c, 0xb3, 0xd3, 0x5d, 0xb7,
            0xe3, 0x9e, 0xbb, 0xf3, 0xdf, 0xbf,
        ];
        assert_eq!(decoded(alphabet).unwrap(), bytes);
        let refused = "the body is no base64 text";
        for text in [
            "Zg",
            "Zg=",
            "Zg==Zm9v",
            "Z=g=",
            "A===",
            "====",
            "Zm9-",
            "Zm9_",
            "Zm9[",
            "Zm9{",
            "Zm9:",
            "Zm9v\r\n\r\n",
            "Zh==",
            "Zm9=",
            "Zm9 ",
            "Zm 9",
            " Zm9",
            "Zm9\t",
            "Zm9v    ",
            "Zg= ",
            "Zg =",
        ] {
            let fault = decoded(text).expect_err(text).to_string();
            assert_eq!(fault, refused, "{text:?}");
        }
        let event = admitted(json!("Zg"), Some(json!(true)));
        let fault = forward(&trusting_none(), &event).unwrap_err().to_string();
        assert_eq!(fault, refused);
    }

    #[test]
    fn a_body_of_another_form_is_refused_and_an_absent_one_is_empty() {
        if std::env::var_os("TOD_FRONT_HOST_NAME").is_some() {
            let test = "tests::a_body_of_another_form_is_refused_and_an_absent_one_is_empty";
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test])
                .env_remove("TOD_FRONT_HOST_NAME")
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert!(
                String::from_utf8(result.stdout)
                    .unwrap()
                    .contains("1 passed")
            );
            return;
        }
        let set = std::env::var_os("TOD_FRONT_HOST_NAME");
        assert_eq!(set, None, "this case reads the fault of the unset variable");
        let says = |event: &Value| forward(&trusting_none(), event).unwrap_err().to_string();
        let refused = "the gateway gives the body in no known form";
        for (body, flag) in [
            (json!({ "a": "a-secret" }), json!(false)),
            (json!(7), Value::Null),
            (json!("Zg=="), json!("true")),
            (json!("Zg=="), json!(1)),
            (Value::Null, json!("true")),
        ] {
            assert_eq!(says(&admitted(body, Some(flag))), refused);
        }
        for (body, flag, sent) in [
            (Value::Null, json!(false), ""),
            (Value::Null, json!(true), ""),
            (json!("Zg"), json!(false), "Zg"),
            (json!("Zg"), Value::Null, "Zg"),
            (json!("Zg=="), json!(true), "f"),
            (json!(""), json!(true), ""),
        ] {
            let event = admitted(body, Some(flag));
            assert_eq!(*request(&event).unwrap().body, *sent.as_bytes(), "{event}");
            assert_eq!(says(&event), "TOD_FRONT_HOST_NAME is not set", "{event}");
        }
    }

    #[test]
    fn each_text_of_the_table_is_relayed_in_its_form_or_ends_as_the_fault_ahead_of_a_connection() {
        let table = include_str!("../../../fixtures/listener/queries.txt");
        let event = |method: &str, path: &str, given: Value| {
            json!({
                "httpMethod": method, "queryStringParameters": given,
                "requestContext": { "resourcePath": path, "identity": { "userArn": "arn:a" } },
            })
        };
        let asked = |event: &Value| {
            let mut host = answered("200 OK", "", "{}");
            let sent = request(event).and_then(|request| relayed(&mut host, "h", &request));
            let sent = sent.map(|_| String::from_utf8(host.2).unwrap());
            let sent = sent.map(|sent| sent.lines().next().unwrap().to_owned());
            sent.map_err(|fault| fault.to_string())
        };
        let refused = "the gateway gives the query in no known form";
        let mut read = [0, 0];
        for row in table.lines() {
            let (verdict, text) = row.split_once(' ').unwrap_or((row, ""));
            let pairs: Option<Vec<_>> = text.split('&').map(|pair| pair.split_once('=')).collect();
            let Some(mut pairs) = pairs else { continue };
            let given: serde_json::Map<_, _> = pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), json!(value)))
                .collect();
            if given.len() < pairs.len() {
                continue;
            }
            pairs.sort_unstable();
            let event = event("GET", "/v1/reports", given.into());
            if verdict == "admitted" {
                let pairs: Vec<_> = pairs.iter().map(|(n, v)| format!("{n}={v}")).collect();
                let line = format!("GET /v1/reports?{} HTTP/1.1", pairs.join("&"));
                assert_eq!(asked(&event), Ok(line), "{row}");
                read[0] += 1;
            } else {
                assert_eq!(asked(&event), Err(refused.to_owned()), "{row}");
                let fault = forward(&trusting_none(), &event).unwrap_err();
                assert_eq!(fault.to_string(), refused, "{row}");
                read[1] += 1;
            }
        }
        assert!(read[0] > 0 && read[1] > 0, "{read:?}");

        let plain = |method: &str, path: &str| Ok(format!("{method} {path} HTTP/1.1"));
        for none in [Value::Null, json!({})] {
            let event = event("GET", "/v1/reports", none);
            assert_eq!(asked(&event), plain("GET", "/v1/reports"));
        }
        for form in [
            json!("limit=1"),
            json!(["limit"]),
            json!(false),
            json!({ "limit": 1 }),
            json!({ "limit": null }),
            json!({ "limit": ["1"] }),
            json!({ "limit": " 1" }),
            json!({ "limit": "1 " }),
            json!({ "cursor": "0\n" }),
            json!({ "limit": "1\r\nx-tod-principal: b" }),
            json!({ "cursor": "0&limit=1" }),
        ] {
            let event = event("GET", "/v1/reports", form);
            assert_eq!(asked(&event), Err(refused.to_owned()), "{event}");
        }
        for (method, path) in [
            ("POST", "/v1/reports"),
            ("GET", "/v1/health"),
            ("POST", "/v1/intake"),
            ("GET", "/v1/reports/"),
        ] {
            for unread in [json!({ "limit": "1" }), json!({ "other": "a b" })] {
                let event = event(method, path, unread);
                assert_eq!(asked(&event), plain(method, path));
            }
        }
    }

    #[test]
    fn a_host_out_of_its_form_is_named_by_its_variable() {
        let says = |name, address| target(name, address).unwrap_err().to_string();
        let (name, address) = target("host.example", "192.0.2.1:443").unwrap();
        assert_eq!(name.to_str(), "host.example");
        assert_eq!(address.to_string(), "192.0.2.1:443");
        assert_eq!(
            says("https://host.example", "192.0.2.1:443"),
            "TOD_FRONT_HOST_NAME holds no value of its form"
        );
        let fault = says("host.example", "192.0.2.1");
        assert!(
            fault.starts_with("TOD_FRONT_HOST gives no address: "),
            "{fault}"
        );
        assert!(!fault.contains("192.0.2.1"), "{fault}");
    }

    fn identity() -> (String, String) {
        let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        (made.cert.pem(), made.signing_key.serialize_pem())
    }

    #[test]
    fn one_root_or_two_are_trusted() {
        let value = |count: usize| (0..count).map(|_| identity().0).collect::<String>();
        let anchor = |text: &str| {
            let mut store = RootCertStore::empty();
            let one = CertificateDer::from_pem_slice(text.as_bytes()).unwrap();
            store.add(one).unwrap();
            store.roots.remove(0)
        };
        let (first, second) = (identity().0, identity().0);
        let (one, other) = (anchor(&first), anchor(&second));
        assert_ne!(one, other);
        let trusted = |text: &str| roots(text.as_bytes()).unwrap().roots;
        assert_eq!(trusted(&first), std::slice::from_ref(&one));
        assert_eq!(trusted(&format!("{first}{second}")), [one, other]);
        for count in [0, 3] {
            let fault = roots(value(count).as_bytes()).unwrap_err().to_string();
            let says = "TOD_FRONT_ROOT holds no value of its form";
            assert_eq!(fault, says, "{count}");
        }
    }

    #[test]
    fn a_chain_is_presented_whole_and_in_its_order() {
        let ((leaf, key), (next, _)) = (identity(), identity());
        for text in [leaf.clone(), format!("{leaf}{next}")] {
            let made = way_of(&next, &key, &text, "").unwrap();
            let held = made.client_auth_cert_resolver.resolve(&[], &[]).unwrap();
            let chain: Result<Vec<_>, _> =
                CertificateDer::pem_slice_iter(text.as_bytes()).collect();
            assert_eq!(held.cert, chain.unwrap());
        }
    }

    fn way_of(
        root: &str,
        key: &str,
        chain: &str,
        unread: &str,
    ) -> Result<Arc<ClientConfig>, Fault> {
        way(|variable| {
            if variable == unread {
                return Err(format!("{variable} does not read: 500").into());
            }
            let value = match variable {
                "TOD_FRONT_ROOT" => root,
                "TOD_FRONT_KEY" => key,
                "TOD_FRONT_CERT" => chain,
                _ => return Err(variable.into()),
            };
            Ok(value.as_bytes().to_vec())
        })
    }

    #[test]
    fn a_fault_of_the_reader_is_the_fault_of_the_way() {
        let (certificate, key) = identity();
        assert!(way_of(&certificate, &key, &certificate, "").is_ok());
        for variable in ["TOD_FRONT_ROOT", "TOD_FRONT_KEY", "TOD_FRONT_CERT"] {
            let fault = way_of(&certificate, &key, &certificate, variable).unwrap_err();
            assert_eq!(fault.to_string(), format!("{variable} does not read: 500"));
        }
    }

    #[test]
    fn the_way_presents_its_certificate_trusts_its_roots_alone_and_resumes_no_session() {
        let ((certificate, key), (other, _)) = (identity(), identity());
        let (off, on) = (
            rustls::client::Resumption::disabled(),
            rustls::client::Resumption::default(),
        );
        assert_ne!(format!("{off:?}"), format!("{on:?}"));
        let (one, two) = (certificate.clone(), format!("{certificate}{other}"));
        let trusted = |value: &str| format!("{:?}", roots(value.as_bytes()).unwrap());
        assert_ne!(trusted(&one), trusted(&two));
        for value in [one, two] {
            let made = way_of(&value, &key, &certificate, "").unwrap();
            assert!(made.client_auth_cert_resolver.has_certs());
            assert_eq!(format!("{:?}", made.resumption), format!("{off:?}"));
            assert!(format!("{made:?}").contains(&trusted(&value)), "{value}");
        }
    }

    #[test]
    fn a_block_that_opens_inside_another_makes_its_value_a_fault() {
        let ((first, key), (second, _)) = (identity(), identity());
        let note = "-----BEGIN NOTE-----\n";
        let encoded = second.split_once('\n').unwrap().1;
        let encoded = encoded.split_once("-----END").unwrap().0;
        let certificate = "-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----\n";
        let inside = format!("{first}{note}{encoded}{certificate}");
        let closed = format!("{first}a line\n{note}{encoded}-----END NOTE-----\n{second}");
        let read = |text: &str| CertificateDer::pem_slice_iter(text.as_bytes()).count();
        assert_eq!(
            (read(&inside), read(&closed)),
            (2, 2),
            "the library's reader"
        );
        let refused = Err(bad("TOD_FRONT_ROOT").to_string());
        assert_eq!(made(&closed, &key, &first), refused);
        assert_eq!(made(&first, &key, &closed), Ok(()));
        for inside in [&inside, &inside.replace('\n', "\r")] {
            let says = |variable| Err(format!("{variable} holds no value of its form"));
            assert_eq!(made(inside, &key, &first), says("TOD_FRONT_ROOT"));
            assert_eq!(made(&first, &key, inside), says("TOD_FRONT_CERT"));
        }
    }

    fn made(root: &str, key: &str, chain: &str) -> Result<(), String> {
        way_of(root, key, chain, "")
            .map(|_| ())
            .map_err(|fault| fault.to_string())
    }

    #[test]
    fn a_damaged_certificate_beside_a_whole_one_is_a_fault_of_each_value() {
        let ((first, key), (second, _)) = (identity(), identity());
        let (begin, rest) = second.split_once('\n').unwrap();
        let indented = second.replace("-----BEGIN", " -----BEGIN");
        let indented = indented.replace("-----END", " -----END");
        let cut = indented.split_once(" -----END").unwrap().0;
        let says = |variable| Err(format!("{variable} holds no value of its form"));
        for (form, damaged) in [
            ("no begin line", format!("{first}{rest}")),
            (
                "a cut begin line",
                format!("{first}{}\n{rest}", &begin[1..]),
            ),
            ("no line end ahead", format!("{}{second}", first.trim_end())),
            ("both lines indented", format!("{first}{indented}")),
            ("indented, no end line", format!("{first}{cut}")),
        ] {
            let read = CertificateDer::pem_slice_iter(damaged.as_bytes());
            let read = read.map(|one| one.is_ok()).collect::<Vec<_>>();
            assert_eq!(read, [true], "the library's reader: {form}");
            let as_root = made(&damaged, &key, &first);
            assert_eq!(as_root, says("TOD_FRONT_ROOT"), "{form}");
            let as_chain = made(&first, &key, &damaged);
            assert_eq!(as_chain, says("TOD_FRONT_CERT"), "{form}");
        }
        let noted = format!("subject: one\n{first}\nsubject: two\n{second}");
        assert_eq!(made(&noted, &key, &noted), Ok(()), "text outside a block");
    }

    #[test]
    fn a_root_under_another_label_or_given_twice_is_a_fault_and_a_chain_carries_both() {
        let ((first, key), (second, _)) = (identity(), identity());
        let relabeled = second.replace(" CERTIFICATE-", " X509 CERTIFICATE-");
        for (form, value) in [
            ("another label", format!("{first}{relabeled}")),
            ("another label ahead", format!("{relabeled}{first}")),
            ("a key's block", format!("{first}{key}")),
            ("one root twice", format!("{first}{first}")),
            (
                "one root twice, its line ends changed",
                format!("{first}{}", first.replace('\n', "\r\n")),
            ),
        ] {
            let refused = Err(bad("TOD_FRONT_ROOT").to_string());
            assert_eq!(made(&value, &key, &first), refused, "{form}");
            assert_eq!(made(&first, &key, &value), Ok(()), "{form}");
        }
        let two = format!("{first}{second}");
        assert_eq!(made(&two, &key, &first), Ok(()));
    }

    #[test]
    fn a_value_out_of_its_form_is_named_by_its_variable_alone() {
        let ((certificate, key), (other, _)) = (identity(), identity());
        let framed =
            |label: &str| format!("-----BEGIN {label}-----\nc2VjcmV0\n-----END {label}-----\n");
        let (no_certificate, no_key) = (framed("CERTIFICATE"), framed("PRIVATE KEY"));
        let broken = "-----BEGIN CERTIFICATE-----\nc2Vj*cmV0\n-----END CERTIFICATE-----\n";
        let made = |root: &str, key: &str, chain: &str| {
            way(|variable| {
                let value = match variable {
                    "TOD_FRONT_ROOT" => root,
                    "TOD_FRONT_KEY" => key,
                    "TOD_FRONT_CERT" => chain,
                    _ => return Err(variable.into()),
                };
                if value == "unread" {
                    return Err("a value is read ahead of its turn".into());
                }
                Ok(value.as_bytes().to_vec())
            })
        };
        let (certificate, key) = (certificate.as_str(), key.as_str());
        assert!(made(certificate, key, certificate).is_ok());
        for (root, key, chain, named) in [
            (no_certificate.as_str(), key, certificate, "TOD_FRONT_ROOT"),
            (certificate, "secret", certificate, "TOD_FRONT_KEY"),
            (certificate, &no_key, certificate, "TOD_FRONT_KEY"),
            (certificate, key, &other, "TOD_FRONT_KEY"),
            (certificate, key, "secret", "TOD_FRONT_CERT"),
            (certificate, key, &no_certificate, "TOD_FRONT_CERT"),
            (broken, key, certificate, "TOD_FRONT_ROOT"),
            (certificate, key, broken, "TOD_FRONT_CERT"),
            ("secret", "unread", "unread", "TOD_FRONT_ROOT"),
            (certificate, "secret", "unread", "TOD_FRONT_KEY"),
        ] {
            let fault = made(root, key, chain).unwrap_err().to_string();
            assert_eq!(fault, format!("{named} holds no value of its form"));
        }
    }

    #[test]
    fn a_client_is_made_at_the_first_whole_values_and_kept() {
        let (certificate, key) = identity();
        let reads = std::cell::Cell::new(0);
        let value = |variable: &str| {
            reads.set(reads.get() + 1);
            match (reads.get(), variable) {
                (1, _) => Err("no value yet".into()),
                (_, "TOD_FRONT_KEY") => Ok(key.as_bytes().to_vec()),
                _ => Ok(certificate.as_bytes().to_vec()),
            }
        };
        let event = admitted(json!(""), None).to_string();
        let large = "a".repeat(usize::try_from(ANSWER_BYTES).unwrap() + 1);
        let sent = "the send";
        let send = |_: &Arc<ClientConfig>, event: &Value| match request(event) {
            Ok(_) => Err(sent.into()),
            Err(fault) => Err(fault),
        };
        let over = "the answer states 4194305 bytes";
        let mut ready = None;
        for (event, says, read) in [
            (event.as_str(), "no value yet", 1),
            (large.as_str(), over, 1),
            (event.as_str(), sent, 4),
            (large.as_str(), over, 4),
            ("{}", "the gateway names no caller", 4),
            (event.as_str(), sent, 4),
        ] {
            let next = answered("200 OK", ID, event);
            let serve = |event: &[u8]| served(&mut ready, value, send, event);
            let (done, log, _) = turned(next, answered("202 Accepted", "", ""), serve);
            assert_eq!((done, log), (Ok(()), vec![format!("front: an-id: {says}")]));
            assert_eq!((reads.get(), ready.is_some()), (read, read == 4), "{says}");
        }
    }

    #[test]
    fn a_refused_certificate_is_logged_by_its_kind_alone() {
        use std::io::{Error, ErrorKind};
        let refused = rustls::CertificateError::NotValidForNameContext {
            expected: ServerName::try_from("host.example").unwrap(),
            presented: vec!["DnsName(\"another.example\")".to_owned()],
        };
        let refused = Error::new(ErrorKind::InvalidData, rustls::Error::from(refused));
        assert_eq!(
            logged(refused.into()).to_string(),
            "the host's certificate is refused: NotValidForNameContext"
        );
        let inner = rustls::OtherError(Arc::new(Error::other("a-secret (of the peer)")));
        for (error, kind) in [
            (rustls::CertificateError::Other(inner), "Other"),
            (rustls::CertificateError::UnknownIssuer, "UnknownIssuer"),
        ] {
            let refused = Error::new(ErrorKind::InvalidData, rustls::Error::from(error));
            let says = format!("the host's certificate is refused: {kind}");
            assert_eq!(logged(refused.into()).to_string(), says);
        }
        let ended = Error::new(ErrorKind::UnexpectedEof, "the peer ended the session");
        assert_eq!(
            logged(ended.into()).to_string(),
            "the peer ended the session"
        );
    }
}
