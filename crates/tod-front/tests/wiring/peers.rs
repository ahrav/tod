//! See `docs/decisions/574-the-front-s-built-program-is-tested-against-loopback-peers.md`.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use std::{iter, mem, thread};

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use rustls::pki_types::PrivateKeyDer;
use rustls::server::WebPkiClientVerifier;
use rustls::{RootCertStore, ServerConfig, ServerConnection, Stream};
use serde_json::json;

pub const HOST_NAME: &str = "host.example";
const TOKEN: &str = "a-token";
const BOUND: Duration = Duration::from_secs(30);
const SHOWN: usize = 25;
const KEPT: u64 = 64 * 1024;

pub fn waived(key: &str, arm: &str) {
    let keys = std::env::var("TOD_SERVE_WAIVED_ARMS").unwrap_or_default();
    let listed = keys.split(',').any(|field| field.trim() == key);
    assert!(
        listed,
        "TOD_SERVE_WAIVED_ARMS does not list the key {key}: {arm}"
    );
    eprintln!("passed over: {arm}");
}

#[derive(Clone, Copy, Default)]
pub enum Certificate {
    #[default]
    Right,
    UnderTheSecondRoot,
    ForAnotherName,
}

#[derive(Default)]
pub struct Scene {
    pub name: &'static str,
    pub unset: &'static str,
    pub events: VecDeque<String>,
    pub answers: VecDeque<Vec<u8>>,
    pub certificates: VecDeque<Certificate>,
    pub the_first_key_is_plain: bool,
}

#[derive(Default)]
struct Progress {
    scene: Scene,
    program: u32,
    given: usize,
    ended: bool,
    first_count: Option<i64>,
    rows: Vec<String>,
    silent: Vec<&'static str>,
}

type Shared = Arc<Mutex<Progress>>;

fn request(stream: &mut impl Read) -> io::Result<(String, Vec<u8>)> {
    let mut stream = BufReader::new(stream);
    let mut head = Vec::new();
    let mut room = stream.by_ref().take(KEPT);
    loop {
        let mut line = String::new();
        room.read_line(&mut line)?;
        if !line.ends_with("\r\n") {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        line.truncate(line.len() - 2);
        if line.is_empty() {
            break;
        }
        if line.contains(['\\', '|']) {
            line = line.replace('\\', "\\\\").replace('|', "\\|");
        }
        head.push(line);
    }
    let length = head
        .iter()
        .find_map(|line| line.strip_prefix("Content-Length: "));
    let length = length.map_or(Ok(0), str::parse::<usize>).ok();
    let length = length.filter(|&length| length as u64 <= KEPT);
    let mut body = vec![0; length.ok_or(ErrorKind::InvalidData)?];
    stream.read_exact(&mut body)?;
    if (body.len() + stream.buffer().len()) as u64 > KEPT {
        return Err(ErrorKind::InvalidData.into());
    }
    body.extend(stream.buffer());
    Ok((head.join(" | "), body))
}

pub fn answer(status: &str, lines: &str, body: impl AsRef<[u8]>) -> Vec<u8> {
    let body = body.as_ref();
    let head = format!(
        "HTTP/1.1 {status}\r\n{lines}Content-Length: {}\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

fn runtime(shared: &Shared, socket: &mut TcpStream) -> Option<()> {
    let (head, mut body) = request(socket).ok()?;
    let mut progress = shared.lock().unwrap();
    let open = std::fs::read_dir(format!("/proc/{}/fd", progress.program));
    let open = open.and_then(|mut open| open.try_fold(0, |count, entry| entry.map(|_| count + 1)));
    let open: Option<i64> = open.ok();
    if head.starts_with("POST ") {
        let more = open.zip(progress.first_count);
        let more = more.map_or("unread".to_owned(), |(now, first)| {
            format!("{:+}", now - first)
        });
        let row = |body: &[u8]| {
            format!(
                "runtime: {head} || {} || descriptors {more}",
                String::from_utf8_lossy(body)
            )
        };
        let index = progress.rows.len();
        progress.rows.push(row(&body));
        drop(progress);
        socket.write_all(&answer("202 Accepted", "", "")).ok()?;
        // A client waiting for response EOF can then close its write half.
        socket.shutdown(Shutdown::Write).ok()?;
        let room = KEPT - body.len() as u64;
        let seen = match socket.take(room + 1).read_to_end(&mut body) {
            Ok(0) => return Some(()),
            Ok(n) if n as u64 <= room => row(&body),
            Ok(_) => format!("runtime: {head} || post body exceeds {KEPT} bytes"),
            Err(fault) => format!("runtime: {head} || post did not reach EOF: {fault}"),
        };
        shared.lock().unwrap().rows[index] = seen;
        return Some(());
    }
    progress.rows.push(format!("runtime: {head}"));
    if progress.given == 0 {
        progress.first_count = open;
    }
    let Some(event) = progress.scene.events.pop_front() else {
        // The first request after event exhaustion returns unanswered. For later non-POST requests, `runtime` releases
        // the `progress` lock before waiting for EOF or a read error.
        let asked_again = mem::replace(&mut progress.ended, true);
        drop(progress);
        if asked_again {
            let _ = io::copy(socket, &mut io::sink());
        }
        return Some(());
    };
    progress.given += 1;
    let id = format!("Lambda-Runtime-Aws-Request-Id: id-{}\r\n", progress.given);
    drop(progress);
    let _ = socket.write_all(&answer("200 OK", &id, event));
    Some(())
}

type Values = Vec<(&'static str, &'static str, String)>;

fn reader(name: &str, values: &Values, progress: &Shared, socket: &mut TcpStream) -> Option<()> {
    let (head, _) = request(socket).ok()?;
    progress
        .lock()
        .unwrap()
        .rows
        .push(format!("{name}: {head}"));
    let asked = |parameter| head.contains(&format!("&name=%2Ffront%2F{parameter} "));
    let held = values.iter().find(|(parameter, ..)| asked(parameter));
    let held = held.filter(|_| head.ends_with(&format!("Token: {TOKEN}")));
    let answer = match held {
        Some((parameter, kind, value)) => {
            let scene = &mut progress.lock().unwrap().scene;
            let plain = *parameter == "key" && mem::take(&mut scene.the_first_key_is_plain);
            let kind = if plain { "String" } else { kind };
            let parameter = format!("/front/{parameter}");
            let held = json!({ "Parameter": { "Name": parameter, "Type": kind, "Value": value } });
            answer("200 OK", "", held.to_string())
        }
        None => answer("400 Bad Request", "", ""),
    };
    let _ = socket.write_all(&answer);
    Some(())
}

fn host(configs: &[Arc<ServerConfig>; 3], progress: &Shared, socket: &mut TcpStream) -> Option<()> {
    let shown = progress.lock().unwrap().scene.certificates.pop_front();
    let config = &configs[shown.unwrap_or_default() as usize];
    let mut session = ServerConnection::new(Arc::clone(config)).ok()?;
    let mut stream = Stream::new(&mut session, socket);
    let (head, body) = request(&mut stream).ok()?;
    let kind = stream.conn.handshake_kind()?;
    let certificate = match stream.conn.peer_certificates() {
        Some(_) => "a client certificate",
        None => "no client certificate",
    };
    let name = stream.conn.server_name().unwrap_or("none");
    let row = format!(
        "host: {kind:?} | {certificate} | SNI {name} | {head} || {}",
        String::from_utf8_lossy(&body)
    );
    let mut progress = progress.lock().unwrap();
    progress.rows.push(row);
    let answer = progress.scene.answers.pop_front();
    drop(progress);
    let answer = answer.unwrap_or_else(|| self::answer("202 Accepted", "", body));
    let _ = stream.write_all(&answer);
    stream.conn.send_close_notify();
    let _ = stream.flush();
    Some(())
}

fn named(name: &str) -> CertificateParams {
    let mut params = CertificateParams::new(Vec::new()).expect("parameters");
    params.distinguished_name.push(DnType::CommonName, name);
    params
}

fn root_named(name: &str) -> (String, Issuer<'static, KeyPair>) {
    let mut root = named(name);
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let key = KeyPair::generate().expect("a key");
    let pem = root.self_signed(&key).expect("the root").pem();
    (pem, Issuer::new(root, key))
}

fn host_under(
    root: &Issuer<'static, KeyPair>,
    name: &str,
    clients: &Arc<RootCertStore>,
) -> Arc<ServerConfig> {
    let key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec![name.to_owned()]).expect("parameters");
    let leaf = leaf.signed_by(&key, root).expect("the host's certificate");
    let key = PrivateKeyDer::try_from(key.serialize_der()).expect("the host's key");
    #[expect(deprecated, reason = "the host runs on the program's one provider")]
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    let clients = WebPkiClientVerifier::builder_with_provider(clients.clone(), ring.clone())
        .allow_unauthenticated()
        .build()
        .expect("a verifier that asks");
    let config = ServerConfig::builder_with_provider(ring)
        .with_safe_default_protocol_versions()
        .expect("the versions")
        .with_client_cert_verifier(clients)
        .with_single_cert(vec![leaf.der().clone()], key)
        .expect("the host");
    Arc::new(config)
}

pub struct Peers {
    progress: Shared,
    peers: [(&'static str, SocketAddr); 4],
}

impl Peers {
    pub fn new(reader_port: TcpListener) -> Self {
        let front_key = KeyPair::generate().expect("a key");
        let front = named("front").self_signed(&front_key).expect("the front");
        let mut clients = RootCertStore::empty();
        clients.add(front.der().clone()).expect("the front");
        let clients = Arc::new(clients);
        let (root, first) = root_named("first root");
        let (_, second) = root_named("second root");
        let configs = [
            host_under(&first, HOST_NAME, &clients),
            host_under(&second, HOST_NAME, &clients),
            host_under(&first, "other.example", &clients),
        ];
        let values = vec![
            ("root", "String", root),
            ("key", "SecureString", front_key.serialize_pem()),
            ("cert", "String", front.pem()),
        ];
        let progress = Shared::default();
        let free = || TcpListener::bind("127.0.0.1:0").expect("a free loopback port");
        let reader_at = |port, name, values: Values| {
            peer(name, port, &progress, move |progress, socket| {
                reader(name, &values, progress, socket)
            })
        };
        let peers = [
            peer("runtime", free(), &progress, runtime),
            reader_at(reader_port, "reader", values),
            reader_at(free(), "another reader", Vec::new()),
            peer("host", free(), &progress, move |progress, socket| {
                host(&configs, progress, socket)
            }),
        ];
        Self { progress, peers }
    }

    pub fn play(&self, scene: Scene, stated: &[String]) {
        let name = scene.name;
        let rows = self.rows(scene);
        let host = format!("Host: {}", self.address("runtime"));
        let stated: Vec<_> = stated
            .iter()
            .map(|row| row.replacen("Host: RUNTIME", &host, 1))
            .collect();
        let differs = (0..rows.len().max(stated.len())).find(|&at| rows.get(at) != stated.get(at));
        if let Some(at) = differs {
            let stated = stated.get(at).map_or("no row", String::as_str);
            let shown: Vec<&str> = rows
                .iter()
                .skip(at)
                .take(SHOWN)
                .map(String::as_str)
                .collect();
            let (number, shown, end) = (at + 1, shown.join("\n  "), &rows[rows.len() - 1]);
            panic!(
                "{name}: row {number} is stated as\n  {stated}\nand from there the rows read\n  {shown}\nand the last row reads\n  {end}"
            );
        }
    }

    fn rows(&self, scene: Scene) -> Vec<String> {
        let title = scene.name;
        let [log, end] = self.run(scene);
        self.wait_until_each_connection_is_recorded(title);
        let connections_of_the_wait = 1;
        let progress = mem::take(&mut *self.progress.lock().unwrap());
        let mut rows = progress.rows;
        for (name, _) in &self.peers {
            let silent = progress.silent.iter().filter(|peer| *peer == name).count();
            let row = format!("{name}: a connection with no whole request");
            rows.extend(iter::repeat_n(row, silent - connections_of_the_wait));
        }
        rows.extend(log.lines().map(|line| format!("log: {line}")));
        rows.push(end);
        rows
    }

    fn wait_until_each_connection_is_recorded(&self, title: &str) {
        let limit = 2 * BOUND;
        for (name, address) in &self.peers {
            let closed = TcpStream::connect_timeout(address, limit).and_then(|mut last| {
                last.set_read_timeout(Some(limit))?;
                last.shutdown(Shutdown::Write)?;
                last.read_to_end(&mut Vec::new())
            });
            if let Err(fault) = closed {
                panic!("{title}: the wait of {limit:?} for the peer {name} reads: {fault}");
            }
        }
    }

    fn address(&self, peer: &str) -> SocketAddr {
        let found = self.peers.iter().find(|(name, _)| *name == peer);
        let (_, address) = found.unwrap_or_else(|| panic!("no peer has the name {peer}"));
        *address
    }

    fn run(&self, scene: Scene) -> [String; 2] {
        let at = |peer| self.address(peer).to_string();
        let unset = scene.unset;
        let variables = [
            ("AWS_LAMBDA_RUNTIME_API", at("runtime")),
            ("AWS_SESSION_TOKEN", TOKEN.to_owned()),
            ("TOD_FRONT_ROOT", "/front/root".to_owned()),
            ("TOD_FRONT_KEY", "/front/key".to_owned()),
            ("TOD_FRONT_CERT", "/front/cert".to_owned()),
            ("TOD_FRONT_HOST", at("host")),
            ("TOD_FRONT_HOST_NAME", HOST_NAME.to_owned()),
            // `TOD_FRONT_READER` is a test decoy: a build that takes its reader's address from it asks `another reader`.
            ("TOD_FRONT_READER", at("another reader")),
        ];
        let mut progress = self.progress.lock().unwrap();
        *progress = Progress {
            scene,
            ..Progress::default()
        };
        let mut program = Command::new(env!("CARGO_BIN_EXE_tod-front"))
            .env_clear()
            .envs(variables.into_iter().filter(|(name, _)| *name != unset))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the program starts");
        progress.program = program.id();
        drop(progress);

        let deadline = std::time::Instant::now() + BOUND;
        let streams = program.stdout.take().zip(program.stderr.take());
        let (log, fault) = streams.expect("the program's two streams");
        let (sender, ended) = mpsc::channel();
        thread::spawn(move || {
            let fault = thread::spawn(move || text(fault));
            sender.send([text(log), fault.join().expect("the end of standard error")])
        });
        let remaining = || deadline.saturating_duration_since(std::time::Instant::now());
        let texts = ended.recv_timeout(remaining());
        // Both pipes can reach EOF while the program still runs. Its exit shares the pipes' deadline.
        let end = loop {
            if texts.is_ok()
                && let Some(status) = program.try_wait().expect("the program's status")
            {
                break status.to_string();
            }
            if texts.is_err() || remaining().is_zero() {
                program.kill().expect("the target ends the program");
                program.wait().expect("the killed program's status");
                break format!("the target's kill at its bound of {BOUND:?}");
            }
            thread::yield_now();
        };
        let [log, fault] =
            texts.unwrap_or_else(|_| [String::new(), "output streams did not close".into()]);
        [log, format!("end: {end} | {}", fault.trim_end())]
    }
}

fn text(mut stream: impl Read) -> String {
    let mut kept = Vec::new();
    let read = stream.by_ref().take(KEPT).read_to_end(&mut kept);
    let more = read.and_then(|_| io::copy(&mut stream, &mut io::sink()));
    let more = more.expect("the stream's end");
    let mut text = String::from_utf8_lossy(&kept).into_owned();
    if more > 0 {
        text += &format!("\n{more} bytes more than the {KEPT} that are kept");
    }
    text
}

fn peer(
    name: &'static str,
    listener: TcpListener,
    progress: &Shared,
    serve: impl Fn(&Shared, &mut TcpStream) -> Option<()> + Send + 'static,
) -> (&'static str, SocketAddr) {
    let address = listener.local_addr().expect("an address");
    let progress = Arc::clone(progress);
    thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let _ = socket.set_read_timeout(Some(BOUND));
            if serve(&progress, &mut socket).is_none() {
                // Each peer records the connection before dropping `socket` and accepting the next connection.
                progress.lock().unwrap().silent.push(name);
            }
        }
    });
    (name, address)
}
