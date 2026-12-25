#![cfg(target_os = "linux")]

#[path = "link/agent.rs"]
mod agent;
#[path = "service/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use agent::Act;
use support::{Case, Child, DEADLINE};
use tod::link::{
    BODY_MAX, DOCUMENT_MAX, FrameFault, LinkFrame, TurnEnd, http, read_link, run::result,
    write_answer,
};

const VARIABLE: &str = "TOD_SESSION_TEST_NO_UNIT";
const CANARY: &str = "TOD_LINK_CANARY";
const DOCUMENT: &str = r#"{"act":"quiet"}"#;
const PROMPT: &str = "Read the bundle and say what failed.";
const REFUSED: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"The request is refused."}}"#;
const TOO_LARGE: &str = r#"{"type":"error","error":{"type":"request_too_large","message":"The request is too large."}}"#;

fn started<T: Send + 'static>(act: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(act());
    });
    receiver
}

fn guarded<T>(what: &str, receiver: &Receiver<T>) -> T {
    let received = receiver.recv_timeout(DEADLINE);
    received.unwrap_or_else(|error| panic!("{what}: {error}"))
}

fn within(case: impl FnOnce() + Send + 'static) {
    guarded("the case under its guard", &started(case));
}

fn mkfifo(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status();
    assert!(made.expect("mkfifo runs").success(), "a named pipe");
}

struct Listening {
    port: u16,
    answers: PipeWriter,
    frames: PipeReader,
}

impl Listening {
    fn new() -> Self {
        let (listener, port) = http::link_listener().expect("the listener binds");
        let (input, answers) = io::pipe().expect("a pipe");
        let (frames, output) = io::pipe().expect("a pipe");
        thread::spawn(move || http::serve(&listener, input, &Mutex::new(output), || ()));
        Self {
            port,
            answers,
            frames,
        }
    }

    fn sent(&self, request: Vec<u8>) -> TcpStream {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).expect("a connection");
        let mut writer = stream.try_clone().expect("a second handle");
        thread::spawn(move || writer.write_all(&request).expect("the request"));
        stream
    }

    fn call(&mut self, body: &[u8]) {
        let frame = read_link(&mut self.frames);
        assert!(frame == Ok(LinkFrame::Call(body.to_vec())), "the call");
    }

    fn served(&mut self, body: &[u8], answer: &[u8]) {
        let head = post(body.len());
        let stream = self.sent([head.as_bytes(), body].concat());
        self.call(body);
        write_answer(&mut self.answers, answer).expect("the answer frame");
        assert_answer(&stream, "200", answer);
    }
}

fn post(length: usize) -> String {
    format!("POST /messages HTTP/1.1\r\nx-api-key: a-key\r\ncontent-length: {length}\r\n\r\n")
}

fn assert_answer(mut stream: &TcpStream, status: &str, body: &[u8]) {
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).expect("the answer");
    let (line, headers, found) = support::parts(&answer);
    assert_eq!(line.split(' ').nth(1), Some(status), "{line}");
    let headers = headers.iter().map(|header| header.to_ascii_lowercase());
    let mut headers: Vec<String> = headers.collect();
    headers.sort();
    let length = format!("content-length: {}", body.len());
    let expected = [
        "connection: close",
        &length,
        "content-type: application/json",
    ];
    assert_eq!(headers, expected);
    assert_eq!(found, body, "the answer's body");
}

#[test]
fn a_post_becomes_one_call_frame_and_its_answer_frame_a_200() {
    within(|| Listening::new().served(&[b'b'; 100], &[b'a'; 32]));
}

#[test]
fn every_other_request_reads_400_with_no_frame_and_the_listener_goes_on() {
    within(|| {
        let mut listening = Listening::new();
        for request in [
            "GET /messages HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /other HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /messages HTTP/1.1\r\n\r\n",
            "POST /messages HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n",
            "no head at all\r\n\r\n",
        ] {
            let stream = listening.sent(request.into());
            assert_answer(&stream, "400", REFUSED.as_bytes());
            drop(stream);
            listening.served(request.as_bytes(), b"{}");
        }
    });
}

#[test]
fn a_body_at_the_bound_is_framed_and_one_byte_more_reads_413_on_its_head_alone() {
    within(|| {
        let mut listening = Listening::new();
        listening.served(&vec![b'b'; BODY_MAX], b"{}");
        let mut stream = listening.sent(post(BODY_MAX + 1).into());
        assert_answer(&stream, "413", TOO_LARGE.as_bytes());
        let sending = thread::spawn(move || {
            for part in vec![b'b'; BODY_MAX + 1].chunks(4096) {
                stream.write_all(part).expect("the link takes the body");
            }
            stream.shutdown(Shutdown::Write).expect("the body's end");
        });
        sending.join().expect("every write of the body succeeds");
        listening.served(b"next", b"{}");
    });
}

#[test]
fn a_stated_length_past_32_bits_and_the_greatest_one_read_413_with_no_frame() {
    within(|| {
        let mut listening = Listening::new();
        for length in [(1 << 32) + 100, u64::MAX] {
            let head = format!("POST /messages HTTP/1.1\r\ncontent-length: {length}\r\n\r\n");
            let address = ("127.0.0.1", listening.port);
            let mut stream = TcpStream::connect(address).expect("a connection");
            stream.write_all(head.as_bytes()).expect("the head");
            stream.shutdown(Shutdown::Write).expect("the request's end");
            assert_answer(&stream, "413", TOO_LARGE.as_bytes());
            listening.served(b"next", b"{}");
        }
    });
}

#[test]
fn an_answer_with_no_call_outstanding_ends_the_reader_of_answers() {
    within(|| {
        let (listener, _) = http::link_listener().expect("the listener binds");
        let (input, mut answers) = io::pipe().expect("a pipe");
        let (_frames, output) = io::pipe().expect("a pipe");
        let (sender, ended) = mpsc::channel();
        let outside = move || {
            let _ = sender.send(());
        };
        thread::spawn(move || http::serve(&listener, input, &Mutex::new(output), outside));
        write_answer(&mut answers, b"{}").expect("the answer frame");
        guarded("the reader's end", &ended);
    });
}

#[test]
fn two_listeners_stand_at_once_each_on_a_port_of_its_own() {
    let first = http::link_listener().expect("a listener");
    let second = http::link_listener().expect("a second listener");
    assert_ne!(first.1, second.1);
}

struct Linked {
    case: Case,
    child: Child,
    input: PipeWriter,
    frames: Receiver<Result<LinkFrame, FrameFault>>,
    fifo: Receiver<File>,
}

fn session(case: &Case, acts: &[Act]) -> Command {
    let (session, place) = (case.root().join("session"), case.root().join("place"));
    fs::create_dir(&session).expect("the session directory");
    fs::create_dir(&place).expect("the working place");
    fs::write(session.join("prompt.md"), PROMPT).expect("the prompt");
    let mut link = Command::new(env!("CARGO_BIN_EXE_tod"));
    link.arg("link").args([session, place]);
    link.args(agent::pairs()).arg("--");
    link.args(agent::words("agent", &case.root().join("fifo"), acts));
    link.env_remove(VARIABLE).env(CANARY, "a value of the host");
    link
}

impl Linked {
    fn new(name: &str, acts: &[Act]) -> Self {
        let case = Case::new(name);
        let fifo = case.root().join("fifo");
        mkfifo(&fifo);
        let mut link = session(&case, acts);
        let (given, input) = io::pipe().expect("a pipe");
        let (mut output, taken) = io::pipe().expect("a pipe");
        link.env(VARIABLE, "1").stdin(given).stdout(taken);
        let child = Child::grouped(link, "link");
        let (sender, frames) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let frame = read_link(&mut output);
                let last = frame.is_err();
                if sender.send(frame).is_err() || last {
                    return;
                }
            }
        });
        let fifo = started(move || File::open(fifo).expect("the FIFO opens"));
        Self {
            case,
            child,
            input,
            frames,
            fifo,
        }
    }

    fn frame(&self) -> LinkFrame {
        guarded("a frame of the link", &self.frames).expect("a whole frame")
    }

    fn gone(fifo: File) {
        let rest = started(move || io::read_to_string(fifo));
        let rest = guarded("the program's end", &rest).expect("the FIFO reads");
        assert_eq!(rest, "", "the FIFO's end");
    }
}

#[test]
fn agent() {
    agent::play();
}

#[test]
fn the_link_runs_one_prompt_with_a_program_that_holds_its_pairs_and_pipes_alone() {
    let posts = [("one", "1"), ("two", "22"), ("three", "333")];
    let post = |(body, answer): (&str, &str)| Act::Post {
        body: body.to_owned(),
        answer: answer.to_owned(),
    };
    let mut acts: Vec<Act> = posts.map(post).into();
    acts.push(Act::Result(DOCUMENT.to_owned()));
    acts.push(Act::End("end_turn".to_owned()));
    let held = tod::descriptors::inherited().expect("the descriptor table");
    let mut linked = Linked::new("link-prompt", &acts);
    let fifo = guarded("the program's start", &linked.fifo);
    for (at, (body, answer)) in posts.into_iter().enumerate() {
        assert_eq!(linked.frame(), LinkFrame::Call(body.into()));
        if at == 0 {
            judge(&linked, &held);
        }
        write_answer(&mut linked.input, answer.as_bytes()).expect("the answer frame");
    }
    let end = LinkFrame::End(TurnEnd::EndTurn, DOCUMENT.into());
    assert_eq!(linked.frame(), end);
    let rest = guarded("the output's end", &linked.frames);
    assert_eq!(rest, Err(FrameFault::Cut), "no frame behind the end frame");
    Linked::gone(fifo);
    let ran = linked.child.ended();
    assert_eq!(ran.status.code(), Some(0));
    linked.case.finish();
}

fn judge(linked: &Linked, held: &[u32]) {
    let place = linked.case.root().join("place");
    let report = agent::read_report(&place);
    let mut env = report.env.clone();
    for name in ["PWD", "OLDPWD", "SHLVL", "_"] {
        env.remove(name);
    }
    let address = env.get(agent::ADDRESS).expect("the provider's address");
    let port = address.strip_prefix("127.0.0.1:").expect("the loopback");
    let port: u16 = port.parse().expect("a port in decimal digits");
    let pairs = [
        (agent::ROLE.to_owned(), "agent".to_owned()),
        (agent::ADDRESS.to_owned(), address.clone()),
    ];
    assert_eq!(env, BTreeMap::from(pairs), "the configured pairs alone");
    let word = report.args.last().expect("the program's last word");
    assert_eq!(*word, format!("port={port}"));
    assert_eq!(PathBuf::from(&report.dir), place);
    assert_eq!(PathBuf::from(&report.cwd), place);
    assert_eq!(report.prompt, PROMPT);
    agent::judge_descriptors(&report, held, &linked.case.root().join("fifo"));
    let refused = TcpStream::connect(("127.0.0.2", port)).map(drop);
    let refused = refused.expect_err("the listener stands on 127.0.0.1 alone");
    assert_eq!(refused.kind(), io::ErrorKind::ConnectionRefused);
}

#[test]
fn the_result_file_is_a_regular_file_inside_its_bound() {
    within(|| {
        let case = Case::new("link-result");
        let row = |name: &str| {
            let place = case.root().join(name);
            fs::create_dir(&place).expect("the row's working place");
            let file = place.join("result.json");
            (place, file)
        };
        let (place, file) = row("bound");
        let document = vec![b'd'; DOCUMENT_MAX];
        fs::write(file, &document).expect("a file at the bound");
        assert!(result(&place) == Some(document), "the bound");
        let (place, file) = row("over");
        fs::write(file, vec![b'd'; DOCUMENT_MAX + 1]).expect("a file past the bound");
        assert_eq!(result(&place), None, "one byte over");
        let (place, file) = row("link");
        let target = place.join("target");
        fs::write(&target, DOCUMENT).expect("a valid document");
        std::os::unix::fs::symlink(target, file).expect("a symbolic link");
        assert_eq!(result(&place), None, "a symbolic link");
        let (place, file) = row("directory");
        fs::create_dir(file).expect("a directory");
        assert_eq!(result(&place), None, "a directory");
        let (place, file) = row("fifo");
        mkfifo(&file);
        assert_eq!(result(&place), None, "a FIFO");
        case.finish();
    });
}

#[test]
fn a_failed_turn_ends_the_program_and_hands_no_document() {
    let acts = [
        Act::Result(DOCUMENT.to_owned()),
        Act::Say("a line of plain text".to_owned()),
        Act::Hang,
    ];
    let linked = Linked::new("link-failed", &acts);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::End(TurnEnd::Failed, Vec::new()));
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    linked.case.finish();
}

#[test]
fn the_inputs_end_ends_the_program_and_the_link_in_a_call_and_in_a_bodys_read() {
    let post = Act::Post {
        body: "one".to_owned(),
        answer: String::new(),
    };
    for (name, acts) in [
        ("link-outside-call", vec![post]),
        ("link-outside-body", vec![Act::Withhold, Act::Hang]),
    ] {
        let linked = Linked::new(name, &acts);
        let mut fifo = guarded("the program's start", &linked.fifo);
        if let [Act::Post { .. }] = acts[..] {
            assert_eq!(linked.frame(), LinkFrame::Call(b"one".to_vec()), "{name}");
        } else {
            let byte = started(move || {
                let mut byte = [0];
                fifo.read_exact(&mut byte).map(|()| fifo)
            });
            fifo = guarded("the program's byte", &byte).expect("a byte");
        }
        drop(linked.input);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(1), "{name}");
        linked.case.finish();
    }
}

#[test]
fn the_inputs_end_ends_the_link_while_a_call_frame_waits_on_a_full_output() {
    let case = Case::new("link-outside-full");
    let fifo = case.root().join("fifo");
    mkfifo(&fifo);
    let post = Act::Post {
        body: "b".repeat(100_000),
        answer: String::new(),
    };
    let mut link = session(&case, &[post]);
    let (given, input) = io::pipe().expect("a pipe");
    let (mut output, taken) = io::pipe().expect("a pipe");
    link.env(VARIABLE, "1").stdin(given).stdout(taken);
    let child = Child::grouped(link, "link");
    let fifo = started(move || File::open(fifo).expect("the FIFO opens"));
    let fifo = guarded("the program's start", &fifo);
    let header = started(move || {
        let mut header = [0; 5];
        output.read_exact(&mut header).map(|()| (header, output))
    });
    let header = guarded("the call frame's header", &header);
    let ([kind, length @ ..], output) = header.expect("five bytes");
    assert_eq!((kind, u32::from_le_bytes(length)), (1, 100_000));
    drop(input);
    Linked::gone(fifo);
    assert_eq!(child.ended().status.code(), Some(1));
    drop(output);
    case.finish();
}

#[test]
fn a_body_cut_short_of_its_stated_length_ends_the_link_as_a_failed_turn() {
    let linked = Linked::new("link-cut", &[Act::Cut, Act::Hang]);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::End(TurnEnd::Failed, Vec::new()));
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    linked.case.finish();
}

fn runs_in(place: &Path) -> bool {
    let processes = fs::read_dir("/proc").expect("the process table");
    let mut dirs = processes.map(|process| process.expect("an entry").path().join("cwd"));
    dirs.any(|dir| fs::read_link(dir).is_ok_and(|dir| dir == place))
}

#[test]
fn the_link_starts_nothing_where_the_test_variable_does_not_hold_1() {
    for value in [None, Some("0")] {
        let case = Case::new("link-refused");
        let (fifo, place) = (case.root().join("fifo"), case.root().join("place"));
        mkfifo(&fifo);
        let mut link = session(&case, &[Act::End("end_turn".to_owned())]);
        if let Some(value) = value {
            link.env(VARIABLE, value);
        }
        link.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let ran = Child::grouped(link, "link").ended();
        let program = runs_in(&place);
        if program {
            drop(guarded(
                "the program's start",
                &started(move || File::open(fifo)),
            ));
        }
        assert!(!program, "{value:?}: no program started");
        assert_eq!(ran.stdout, b"", "{value:?}: no frame");
        let line = String::from_utf8(ran.stderr).expect("a text");
        assert_eq!(line, "tod link: no session runs outside a test\n");
        assert_eq!(ran.status.code(), Some(1), "{value:?}");
        assert!(!place.join(agent::REPORT).exists(), "{value:?}: no report");
        case.finish();
    }
}
