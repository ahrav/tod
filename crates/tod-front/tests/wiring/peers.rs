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

pub fn waived(key: &str, arm: &str) {
    let keys = std::env::var("TOD_SERVE_WAIVED_ARMS").unwrap_or_default();
    let listed = keys.split(',').any(|field| field.trim() == key);
    assert!(
        listed,
        "TOD_SERVE_WAIVED_ARMS does not list the key {key}: {arm}"
    );
    eprintln!("passed over: {arm}");
}

#[derive(Default)]
pub struct Scene {
    pub name: &'static str,
    pub unset: &'static str,
    pub events: VecDeque<String>,
    pub answers: VecDeque<Vec<u8>>,
    pub under_the_second_root: bool,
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

fn request(stream: &mut impl Read) -> io::Result<(String, String)> {
    let mut stream = BufReader::new(stream);
    let mut head = Vec::new();
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line)? == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        match line.trim_end_matches("\r\n") {
            "" => break,
            line => head.push(line.to_owned()),
        }
    }
    let length = head
        .iter()
        .find_map(|line| line.strip_prefix("Content-Length: "));
    let length = length.and_then(|length| length.parse().ok()).unwrap_or(0);
    let mut body = vec![0; length];
    stream.read_exact(&mut body)?;
    body.extend(stream.buffer());
    Ok((
        head.join(" | "),
        String::from_utf8_lossy(&body).into_owned(),
    ))
}

pub fn answer(status: &str, lines: &str, body: impl AsRef<[u8]>) -> Vec<u8> {
    let body = body.as_ref();
    let head = format!(
        "HTTP/1.1 {status}\r\n{lines}Content-Length: {}\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

fn runtime(progress: &Shared, socket: &mut TcpStream) -> Option<()> {
    let (head, body) = request(socket).ok()?;
    let address = socket.local_addr().ok()?.to_string();
    let head = head.replace(&address, "RUNTIME");
    let mut progress = progress.lock().unwrap();
    let open = std::fs::read_dir(format!("/proc/{}/fd", progress.program));
    let open = open.ok().map(|open| open.count() as i64);
    if head.starts_with("POST ") {
        let more = open.zip(progress.first_count);
        let more = more.map_or("unread".to_owned(), |(now, first)| {
            format!("{:+}", now - first)
        });
        let row = format!("runtime: {head} || {body} || descriptors {more}");
        progress.rows.push(row);
        drop(progress);
        let _ = socket.write_all(&answer("202 Accepted", "", ""));
        return Some(());
    }
    progress.rows.push(format!("runtime: {head}"));
    if progress.given == 0 {
        progress.first_count = open;
    }
    if let Some(event) = progress.scene.events.pop_front() {
        progress.given += 1;
        let id = format!("Lambda-Runtime-Aws-Request-Id: id-{}\r\n", progress.given);
        drop(progress);
        let _ = socket.write_all(&answer("200 OK", &id, event));
    } else if mem::replace(&mut progress.ended, true) {
        // The first request after event exhaustion returns unanswered. For later non-POST requests, `runtime` releases
        // the `progress` lock before waiting for EOF or a read error.
        drop(progress);
        let _ = socket.read_to_end(&mut Vec::new());
    }
    Some(())
}

type Values = [(&'static str, &'static str, String); 3];

fn reader(
    name: &str,
    values: &Values,
    progress: &Shared,
    socket: &mut (impl Read + Write),
) -> Option<()> {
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
            let parameter = format!("/front/{parameter}");
            let held = json!({ "Parameter": { "Name": parameter, "Type": kind, "Value": value } });
            answer("200 OK", "", held.to_string())
        }
        None => answer("400 Bad Request", "", ""),
    };
    let _ = socket.write_all(&answer);
    Some(())
}

fn host(configs: &[Arc<ServerConfig>; 2], progress: &Shared, socket: &mut TcpStream) -> Option<()> {
    let second = progress.lock().unwrap().scene.under_the_second_root;
    let config = &configs[usize::from(second)];
    let mut session = ServerConnection::new(Arc::clone(config)).ok()?;
    let mut stream = Stream::new(&mut session, socket);
    let (head, body) = request(&mut stream).ok()?;
    let kind = stream.conn.handshake_kind()?;
    let certificate = match stream.conn.peer_certificates() {
        Some(_) => "a client certificate",
        None => "no client certificate",
    };
    let name = stream.conn.server_name().unwrap_or("none");
    let row = format!("host: {kind:?} | {certificate} | SNI {name} | {head} || {body}");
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

fn host_under(root: &str, clients: &Arc<RootCertStore>) -> (String, Arc<ServerConfig>) {
    let mut root = named(root);
    root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let root_key = KeyPair::generate().expect("a key");
    let root_pem = root.self_signed(&root_key).expect("the root").pem();
    let key = KeyPair::generate().expect("a key");
    let leaf = CertificateParams::new(vec![HOST_NAME.to_owned()]).expect("parameters");
    let leaf = leaf
        .signed_by(&key, &Issuer::new(root, root_key))
        .expect("the host's certificate");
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
    (root_pem, Arc::new(config))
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
        let (root, first) = host_under("first root", &clients);
        let (_, second) = host_under("second root", &clients);
        let configs = [first, second];
        let values: Values = [
            ("root", "String", root),
            ("key", "SecureString", front_key.serialize_pem()),
            ("cert", "String", front.pem()),
        ];
        let others = values.clone();
        let progress = Shared::default();
        let free = || TcpListener::bind("127.0.0.1:0").expect("a free loopback port");
        let peers = [
            peer("runtime", free(), &progress, runtime),
            peer("reader", reader_port, &progress, move |progress, socket| {
                reader("reader", &values, progress, socket)
            }),
            peer(
                "another reader",
                free(),
                &progress,
                move |progress, socket| reader("another reader", &others, progress, socket),
            ),
            peer("host", free(), &progress, move |progress, socket| {
                host(&configs, progress, socket)
            }),
        ];
        Self { progress, peers }
    }

    pub fn play(&self, scene: Scene, stated: &[String]) {
        let name = scene.name;
        let rows = self.rows(scene);
        let row = |rows: &[String], at| rows.get(at).map_or("no row", String::as_str).to_owned();
        let differs = (0..rows.len().max(stated.len())).find(|&at| rows.get(at) != stated.get(at));
        if let Some(at) = differs {
            panic!(
                "{name}: row {} reads\n  {}\nand the case states\n  {}\nand the scene's last row reads\n  {}",
                at + 1,
                row(&rows, at),
                row(stated, at),
                row(&rows, rows.len() - 1),
            );
        }
    }

    fn rows(&self, scene: Scene) -> Vec<String> {
        let [log, end] = self.run(scene);
        self.wait_until_each_connection_is_recorded();
        let connections_of_the_wait = 1;
        let progress = mem::take(&mut *self.progress.lock().unwrap());
        let mut rows = progress.rows;
        for (name, _) in &self.peers {
            let silent = progress.silent.iter().filter(|peer| *peer == name).count();
            let row = format!("{name}: a connection with no request");
            rows.extend(iter::repeat_n(row, silent - connections_of_the_wait));
        }
        rows.extend(log.lines().map(|line| format!("log: {line}")));
        rows.push(end);
        rows
    }

    fn wait_until_each_connection_is_recorded(&self) {
        for (_, address) in &self.peers {
            let mut last = TcpStream::connect(address).expect("the peer stands");
            last.shutdown(Shutdown::Write).expect("an empty request");
            last.read_to_end(&mut Vec::new()).expect("the peer's close");
        }
    }

    fn run(&self, scene: Scene) -> [String; 2] {
        let [(_, runtime), _, (_, another_reader), (_, host)] = self.peers;
        let unset = scene.unset;
        let variables = [
            ("AWS_LAMBDA_RUNTIME_API", runtime.to_string()),
            ("AWS_SESSION_TOKEN", TOKEN.to_owned()),
            ("TOD_FRONT_ROOT", "/front/root".to_owned()),
            ("TOD_FRONT_KEY", "/front/key".to_owned()),
            ("TOD_FRONT_CERT", "/front/cert".to_owned()),
            ("TOD_FRONT_HOST", host.to_string()),
            ("TOD_FRONT_HOST_NAME", HOST_NAME.to_owned()),
            ("TOD_FRONT_READER", another_reader.to_string()),
        ];
        let mut progress = self.progress.lock().unwrap();
        let mut program = Command::new(env!("CARGO_BIN_EXE_tod-front"))
            .env_clear()
            .envs(variables.into_iter().filter(|(name, _)| *name != unset))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the program starts");
        *progress = Progress {
            scene,
            program: program.id(),
            ..Progress::default()
        };
        drop(progress);

        let streams = program.stdout.take().zip(program.stderr.take());
        let (log, fault) = streams.expect("the program's two streams");
        let (sender, ended) = mpsc::channel();
        thread::spawn(move || sender.send([io::read_to_string(log), io::read_to_string(fault)]));
        let texts = ended.recv_timeout(BOUND);
        let late = texts.is_err();
        let texts = texts.or_else(|_| {
            program.kill().expect("the target ends the program");
            ended.recv()
        });
        let [log, fault] = texts.expect("the ends of the two streams");
        let [log, fault] = [log, fault].map(|text| text.expect("a text"));
        let status = program.wait().expect("the program's status");
        let end = if late {
            format!("the target's kill at its bound of {BOUND:?}")
        } else {
            status.to_string()
        };
        [log, format!("end: {end} | {}", fault.trim_end())]
    }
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
            if serve(&progress, &mut socket).is_none() {
                // `socket` drops at the end of the iteration, so the client reads EOF behind this push.
                progress.lock().unwrap().silent.push(name);
            }
        }
    });
    (name, address)
}
