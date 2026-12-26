use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const ROLE: &str = "TOD_LINK_ROLE";
pub const ADDRESS: &str = "TOD_LINK_ADDRESS";
pub const REPORT: &str = "report";
const LINE: &str = "exec \"$0\" \"$@\" 9>&1 1>&2";
const FLAGS: [&str; 3] = ["--exact", "--nocapture", "--test-threads=1"];
pub const HANG: Duration = Duration::from_secs(600);
pub const GATE: &str = "gate";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Act {
    Post { body: String, answer: String },
    Ask(usize),
    Withhold,
    Cut,
    Result(String),
    Say(String),
    Hang,
    Wait,
    End(String),
    Last(String),
}

struct Fifo(File);

impl Fifo {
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
    pub env: BTreeMap<String, String>,
    pub args: Vec<String>,
    pub dir: String,
    pub cwd: String,
    pub prompt: String,
    pub descriptors: BTreeMap<u32, String>,
    pub parent: (u32, u64),
    pub grandparent: (u32, u64),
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
    if std::env::var_os(ROLE).is_none() {
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    let [.., fifo, acts, _] = &args[..] else {
        panic!("the script's words: {args:?}");
    };
    let mut fifo = Fifo(File::options().write(true).open(fifo).expect("the FIFO"));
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
    let (link, _) = process(std::process::id());
    let (peer, link_started) = process(link);
    let (_, peer_started) = process(peer);
    let report = Report {
        pid: std::process::id(),
        env: std::env::vars().collect(),
        args,
        dir: shown(&std::env::current_dir().expect("the working directory")),
        cwd: text(&session["params"]["cwd"]),
        prompt: text(&asked["params"]["prompt"][0]["text"]),
        descriptors,
        parent: (link, link_started),
        grandparent: (peer, peer_started),
    };
    let report = serde_json::to_vec(&report).expect("the report encodes");
    fs::write(REPORT, report).expect("the report");
    let mut held = Vec::new();
    for act in acts {
        match act {
            Act::Post { body, answer } => assert_eq!(answered(asked_of(&body)), answer),
            Act::Ask(length) => held.push(asked_of(&"b".repeat(length))),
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
                std::thread::spawn(|| {
                    std::thread::sleep(HANG);
                    std::process::exit(1);
                });
                drop(File::open(GATE).expect("the gate opens"));
            }
            Act::End(reason) => front.result(&asked, json!({"stopReason": reason})),
            Act::Last(reason) => {
                let line = response(&asked, json!({"stopReason": reason}));
                let script = "read -r _; printf '%s\\n' \"$0\" >&9";
                let mut behind = Command::new("/bin/sh");
                behind.args(["-c", script, &line]).stdin(Stdio::piped());
                let _behind = behind.spawn().expect("the last line's writer");
                std::process::exit(0);
            }
        }
    }
    let _ = io::copy(&mut front.input, &mut io::sink());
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

/// `answered` returns the answer's body as `escape_ascii` writes it.
fn answered(mut stream: TcpStream) -> String {
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).expect("the answer");
    let answer = answer.escape_ascii().to_string();
    let head = answer.split_once(r"\r\n\r\n");
    let (head, body) = head.expect("an answer's head");
    assert!(head.starts_with("HTTP/1.1 200 "), "{head}");
    body.to_owned()
}

/// `/proc/<pid>/stat` records the parent's id in field 4 and the start time of `pid` in field 22.
fn process(pid: u32) -> (u32, u64) {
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
    let (listing, fifo) = (format!("/proc/{}/fd", report.pid), shown(fifo));
    for (number, target) in &report.descriptors {
        let expected = match number {
            0 | 9 => target.starts_with("pipe:"),
            1 | 2 => target == "/dev/null",
            _ => held.contains(number) || *target == fifo || *target == listing,
        };
        assert!(expected, "descriptor {number} of the program is {target}");
    }
    let given = [0, 1, 2, 9].map(|number| report.descriptors.contains_key(&number));
    assert_eq!(given, [true; 4], "the program's four streams");
}
