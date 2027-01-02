use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const ROLE: &str = "TOD_LINK_ROLE";
pub const ADDRESS: &str = "TOD_LINK_ADDRESS";
pub const REPORT: &str = "report";
pub const STREAM_REQUEST: &str =
    r#"{"model":"other","max_tokens":2001,"stream":true,"messages":[]}"#;
// The glob can include the descriptor used to list the directory. Test each link after expansion.
const LINE: &str = r#"fds=
for fd in /proc/$$/fd/*; do
    if [ -L "$fd" ]; then fds="$fds ${fd##*/}"; fi
done
exec "$0" "$@" "$fds" 9>&1 1>&2"#;
const FLAGS: [&str; 3] = ["--exact", "--nocapture", "--test-threads=1"];
pub const HANG: Duration = Duration::from_secs(600);
pub const GATE: &str = "gate";
pub const TRACED: &str = "traced";
pub const ENDED: &str = "ended";
pub const ZOMBIE: &str = "zombie";
const BEHIND: &str = "behind";
const TRACER: &str = "tracer";

#[test]
fn inventory_observes_fd_nine_before_protocol_redirection() {
    for (setup, present) in [
        ("exec 9</dev/null; exec \"$@\"", true),
        ("exec 9<&-; exec \"$@\"", false),
    ] {
        let output = Command::new("/bin/sh")
            .args(["-c", setup, "fixture"])
            .args(["/bin/sh", "-c", LINE, "/bin/sh", "-c"])
            .args(["printf '%s\\n' \"$1\" >&9", "report"])
            .output()
            .expect("the inventory fixture runs");
        assert!(output.status.success());
        let inventory = String::from_utf8(output.stdout).expect("descriptor numbers");
        assert_eq!(
            inventory.split_whitespace().any(|number| number == "9"),
            present,
            "incoming inventory {inventory:?}"
        );
    }
}

unsafe extern "C" {
    fn prctl(option: i32, ...) -> i32;
    fn ptrace(request: i32, ...) -> std::ffi::c_long;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Act {
    Post { body: String, answer: String },
    PostBytes { body: String, answer: Vec<u8> },
    Ask(usize),
    Send(String),
    Withhold,
    Cut,
    Result(String),
    Say(String),
    Hang,
    Wait,
    Traced,
    End(String),
    Last(String),
    Stopped(Option<String>),
    Flood,
    Left,
}

struct Fifo(File);

impl Fifo {
    fn new(path: &str) -> Self {
        Self(File::options().write(true).open(path).expect("the FIFO"))
    }

    fn mark(&mut self) {
        self.0.write_all(b"x").expect("the FIFO takes a byte");
    }
}

impl Drop for Fifo {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = self.0.write_all(b"!");
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Report {
    pub pid: u32,
    pub started: u64,
    pub env: BTreeMap<String, String>,
    pub args: Vec<String>,
    pub dir: String,
    pub cwd: String,
    pub prompt: String,
    pub incoming: Vec<u32>,
    pub descriptors: BTreeMap<u32, String>,
    pub parent: (u32, u64),
    pub grandparent: (u32, u64),
    /// What the link's own streams 0, 1 and 2 are.
    pub link: Vec<String>,
}

pub fn pairs() -> [String; 2] {
    [
        format!("{ROLE}=agent"),
        format!("{ADDRESS}=127.0.0.1:{{port}}"),
    ]
}

pub fn words(case: &str, fifo: &Path, acts: &[Act]) -> Vec<OsString> {
    let exe = std::env::current_exe().expect("the test binary's path");
    let acts = serde_json::to_string(acts).expect("the script encodes");
    let mut words: Vec<OsString> = ["/bin/sh", "-c", LINE].map(OsString::from).into();
    words.extend([exe.into(), case.into()]);
    words.extend(FLAGS.map(OsString::from));
    words.extend([fifo.into(), acts.into(), "port={port}".into()]);
    words
}

pub fn play() {
    let Some(role) = std::env::var_os(ROLE) else {
        return;
    };
    let mut args: Vec<String> = std::env::args().collect();
    match (role.to_str(), &args[..]) {
        (Some(BEHIND), [.., pid, line]) => behind(pid, line),
        (Some(TRACER), [.., pid, fifo]) => trace(pid, fifo),
        _ => {}
    }
    let incoming = args.pop().expect("the shell's descriptor inventory");
    let incoming = incoming
        .split_ascii_whitespace()
        .map(|word| word.parse().expect("a descriptor number"))
        .collect();
    let [.., fifo_path, acts, _] = &args[..] else {
        panic!("the script's words: {args:?}");
    };
    let mut fifo = Fifo::new(fifo_path);
    let fifo_path = fifo_path.clone();
    let descriptors = descriptors();
    let acts: Vec<Act> = serde_json::from_str(acts).expect("the script decodes");
    let mut front = Front {
        input: io::stdin(),
        output: File::options()
            .write(true)
            .open("/proc/self/fd/9")
            .expect("the protocol's stream"),
    };
    front.respond("initialize", json!({"protocolVersion": 1}));
    let session = front.respond("session/new", json!({"sessionId": "s1"}));
    let asked = front.request("session/prompt");
    let (link, started) = process(std::process::id());
    let (peer, link_started) = process(link);
    let (_, peer_started) = process(peer);
    let streams = [0, 1, 2].map(|number| fs::read_link(format!("/proc/{link}/fd/{number}")));
    let report = Report {
        pid: std::process::id(),
        started,
        env: std::env::vars().collect(),
        args,
        dir: shown(&std::env::current_dir().expect("the working directory")),
        cwd: text(&session["params"]["cwd"]),
        prompt: text(&asked["params"]["prompt"][0]["text"]),
        incoming,
        descriptors,
        parent: (link, link_started),
        grandparent: (peer, peer_started),
        link: streams.iter().flatten().map(|to| shown(to)).collect(),
    };
    let report = serde_json::to_vec(&report).expect("the report encodes");
    fs::write(REPORT, report).expect("the report");
    let mut held = Vec::new();
    let mut helpers = Vec::new();
    for act in acts {
        match act {
            Act::Post { body, answer } => assert_eq!(answered(asked_of(&body)), answer.as_bytes()),
            Act::PostBytes { body, answer } => assert_eq!(answered(asked_of(&body)), answer),
            Act::Ask(length) => held.push(asked_of(&"b".repeat(length))),
            Act::Send(body) => held.push(asked_of(&body)),
            Act::Withhold => {
                let mut stream = connected();
                let head = "POST /messages HTTP/1.1\r\ncontent-length: 8\r\n\r\n";
                stream.write_all(head.as_bytes()).expect("the head");
                held.push(stream);
                fifo.mark();
            }
            Act::Cut => {
                let request = "POST /messages HTTP/1.1\r\ncontent-length: 8\r\n\r\ncut";
                let mut stream = connected();
                let sent = stream.write_all(request.as_bytes());
                sent.expect("a request cut short");
                fifo.mark();
            }
            Act::Result(document) => fs::write("result.json", document).expect("the document"),
            Act::Say(line) => front.say(&line),
            Act::Hang => std::thread::sleep(HANG),
            Act::Wait => {
                bounded();
                drop(File::open(GATE).expect("the gate opens"));
            }
            Act::Traced => {
                const SET_PTRACER: i32 = 0x5961_6d61;
                // SAFETY: `SET_PTRACER` takes an integer argument; `usize::MAX` selects Yama's `PR_SET_PTRACER_ANY`.
                unsafe { prctl(SET_PTRACER, usize::MAX) };
                helpers.push(helper(TRACER, &fifo_path));
            }
            Act::End(reason) => front.result(&asked, json!({"stopReason": reason})),
            Act::Last(reason) => {
                let _behind = helper(BEHIND, &response(&asked, json!({"stopReason": reason})));
                std::process::exit(0);
            }
            Act::Flood => io::stderr()
                .write_all(&[b'e'; 2_000_000])
                .expect("the error stream takes the words"),
            Act::Left => {
                // It holds the protocol's stream and ends with the program's input, which the link holds.
                let _left = Command::new("/bin/cat").spawn().expect("cat starts");
                std::process::exit(3);
            }
            Act::Stopped(reason) => {
                let line = reason.map(|reason| response(&asked, json!({"stopReason": reason})));
                helpers.push(helper(BEHIND, &line.unwrap_or_else(|| "plain".to_owned())));
                // SAFETY: Linux ignores the three arguments behind `PTRACE_TRACEME`, `dup` takes an open descriptor, and
                // `signal` takes the system's own ignoring action.
                let traced = unsafe {
                    libc::signal(libc::SIGTRAP, libc::SIG_IGN);
                    libc::dup(fifo.0.as_raw_fd()) > 0 && ptrace(0, 0, 0_usize, 0_usize) == 0
                };
                assert!(traced, "{}", io::Error::last_os_error());
                // A traced program stops at its `exec`, and it runs on once its tracer has left it.
                let mut stays = Command::new("/bin/sh");
                panic!("{}", stays.args(["-c", "exec sleep 600"]).exec());
            }
        }
    }
    let _ = io::copy(&mut front.input, &mut io::sink());
    std::process::exit(0);
}

fn bounded() {
    std::thread::spawn(|| {
        std::thread::sleep(HANG);
        std::process::exit(1);
    });
}

fn helper(role: &str, word: &str) -> std::process::Child {
    let case = std::env::args().nth(1).expect("the role's case");
    let mut helper = Command::new(std::env::current_exe().expect("the test binary's path"));
    helper.arg(case).args(FLAGS);
    helper.args([&std::process::id().to_string(), word]);
    helper.env(ROLE, role).spawn().expect("the helper starts")
}

fn behind(pid: &str, line: &str) -> ! {
    bounded();
    let ended = loop {
        if let Some(ended) = ended(pid) {
            break ended;
        }
        std::thread::yield_now();
    };
    fs::write(ENDED, ended).expect("the program's last state");
    let output = File::options().write(true).open("/proc/self/fd/9");
    let mut output = output.expect("the protocol's stream");
    let line = format!("{line}\n");
    output.write_all(line.as_bytes()).expect("the last line");
    std::process::exit(0);
}

fn ended(pid: &str) -> Option<&'static str> {
    let Ok(status) = fs::read_to_string(format!("/proc/{pid}/status")) else {
        return Some("gone");
    };
    let zombie = status.lines().any(|line| line.starts_with("State:\tZ"));
    let alone = status.lines().any(|line| line == "Threads:\t1");
    let stopped = status.lines().any(|line| line.starts_with("State:\tt"));
    (stopped || zombie && alone).then_some(if stopped { "stopped" } else { ZOMBIE })
}

fn trace(pid: &str, fifo: &str) -> ! {
    const SEIZE: i32 = 0x4206;
    bounded();
    let mut fifo = Fifo::new(fifo);
    let pid: i32 = pid.parse().expect("a process id");
    // SAFETY: `PTRACE_SEIZE` takes a process id and two pointers, and Linux accepts null for both.
    let seized = unsafe { ptrace(SEIZE, pid, 0_usize, 0_usize) };
    assert_eq!(seized, 0, "{}", io::Error::last_os_error());
    fifo.mark();
    drop(fifo);
    drop(File::open(TRACED).expect("the tracer's gate opens"));
    std::process::exit(0);
}

struct Front {
    input: io::Stdin,
    output: File,
}

impl Front {
    fn request(&mut self, method: &str) -> Value {
        let mut line = String::new();
        self.input.lock().read_line(&mut line).expect("a line");
        let request: Value = serde_json::from_str(&line).expect("a request");
        assert_eq!(request["method"], method);
        request
    }

    fn respond(&mut self, method: &str, result: Value) -> Value {
        let request = self.request(method);
        self.result(&request, result);
        request
    }

    fn result(&mut self, request: &Value, result: Value) {
        self.say(&response(request, result));
    }

    fn say(&mut self, line: &str) {
        let line = format!("{line}\n");
        self.output.write_all(line.as_bytes()).expect("a line");
    }
}

fn response(request: &Value, result: Value) -> String {
    json!({"jsonrpc": "2.0", "id": request["id"], "result": result}).to_string()
}

fn shown(path: &Path) -> String {
    path.to_str().expect("a UTF-8 path").to_owned()
}

fn text(value: &Value) -> String {
    value.as_str().expect("a text").to_owned()
}

fn connected() -> TcpStream {
    let address = std::env::var(ADDRESS).expect("the provider's address");
    TcpStream::connect(address).expect("the listener takes a connection")
}

fn asked_of(body: &str) -> TcpStream {
    let mut stream = connected();
    let head = "POST /messages HTTP/1.1\r\nhost: localhost\r\nx-api-key: none\r\n";
    let request = format!("{head}content-length: {}\r\n\r\n{body}", body.len());
    stream.write_all(request.as_bytes()).expect("the request");
    stream
}

fn answered(mut stream: TcpStream) -> Vec<u8> {
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).expect("the answer");
    let end = answer
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("an answer's head");
    let head = std::str::from_utf8(&answer[..end + 2]).expect("HTTP headers");
    assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
    answer.split_off(end + 4)
}

/// `/proc/<pid>/stat` records the parent's id in field 4 and the start time of `pid` in field 22.
pub fn process(pid: u32) -> (u32, u64) {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).expect("a process");
    let (_, fields) = stat.rsplit_once(')').expect("a command in parentheses");
    let fields: Vec<&str> = fields.split_whitespace().collect();
    let field = |at: usize| fields[at].parse::<u64>().expect("a number");
    (u32::try_from(field(1)).expect("a process id"), field(19))
}

fn descriptors() -> BTreeMap<u32, String> {
    let listing = fs::read_dir("/proc/self/fd").expect("the descriptor table");
    let entries = listing.map(|entry| entry.expect("an entry"));
    let read = entries.map(|entry| {
        let target = fs::read_link(entry.path()).expect("a descriptor's target");
        let name = entry.file_name();
        let number = name.to_str().and_then(|name| name.parse().ok());
        (number.expect("a descriptor's number"), shown(&target))
    });
    read.collect()
}

pub fn read_report(place: &Path) -> Report {
    let report = fs::read(place.join(REPORT)).expect("the program's report");
    serde_json::from_slice(&report).expect("the report decodes")
}

pub fn judge_descriptors(report: &Report, held: &[u32], fifo: &Path) {
    for number in &report.incoming {
        assert!(
            *number <= 2 || held.contains(number),
            "unexpected incoming descriptor {number}"
        );
    }
    assert!([0, 1, 2].iter().all(|n| report.incoming.contains(n)));
    let (listing, fifo) = (format!("/proc/{}/fd", report.pid), shown(fifo));
    for (number, target) in &report.descriptors {
        let expected = match number {
            0 | 1 | 2 | 9 => target.starts_with("pipe:"),
            _ => held.contains(number) || *target == fifo || *target == listing,
        };
        assert!(expected, "descriptor {number} of the program is {target}");
    }
    let given = [0, 1, 2, 9].map(|number| report.descriptors.contains_key(&number));
    assert_eq!(given, [true; 4], "the program's four streams");
    // `LINE` gives the program its protocol as 9, and its error stream as 1 too.
    let [input, output, errors, protocol] = [0, 1, 2, 9].map(|number| &report.descriptors[&number]);
    assert_eq!(output, errors, "the two streams of `1>&2`");
    assert_eq!(report.link.len(), 3, "the link's three streams");
    let mut others = [input, protocol].into_iter().chain(&report.link);
    assert!(
        others.all(|other| other != errors),
        "the error stream is a pipe of its own: {report:?}"
    );
}
